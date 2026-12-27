//! Operator commands for running a relay separately or from a server export.
use super::{MAX_ROOMS, Relay};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{BufRead, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

const HELP: &str = "blockloom-relay --bind <IP:port> --passes <new private folder>
  [--advertise <reachable IP:port>] [--rooms 1..32]
A host needs one private host-N.txt. Give guests only the invite from the game.
Use status and stop on standard input. All passes expire when the relay exits.";

struct Passes {
    folder: PathBuf,
    paths: Vec<(PathBuf, String)>,
}

impl Passes {
    fn write(relay: &Relay, folder: &Path, address: SocketAddr) -> Result<Self, String> {
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(folder).map_err(|e| format!("Cannot create host pass directory ({e}): choose a new folder under a private directory"))?;
        let mut files = Self {
            folder: folder.to_owned(),
            paths: Vec::new(),
        };
        for i in 0..relay.slots.len() {
            let path = folder.join(format!("host-{}.txt", i + 1));
            let data = format!("{}\n", relay.pass(i, address)?.encode());
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .open(&path)
                .map_err(|e| format!("Cannot create host pass ({e}): check folder access"))?;
            if let Err(e) = file.write_all(data.as_bytes()) {
                drop(file);
                let _ = fs::remove_file(path);
                return Err(format!(
                    "Cannot save host pass ({e}): check available space"
                ));
            }
            files.paths.push((path, data));
        }
        Ok(files)
    }
}

impl Drop for Passes {
    fn drop(&mut self) {
        for (path, expected) in &self.paths {
            if fs::symlink_metadata(path)
                .is_ok_and(|m| m.is_file() && m.len() == expected.len() as u64)
                && fs::read_to_string(path).is_ok_and(|s| s == *expected)
            {
                let _ = fs::remove_file(path);
            }
        }
        let _ = fs::remove_dir(&self.folder);
    }
}

pub fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut bind = None;
    let mut advertise = None;
    let mut folder = None;
    let mut rooms = 1;
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .filter(|v| !v.starts_with("--") && !v.is_empty())
                .ok_or_else(|| format!("Missing value: {HELP}"))
        };
        let endpoint = |v: String| {
            v.parse::<SocketAddr>()
                .map_err(|_| "Invalid endpoint: specify a numeric IP and UDP port")
        };
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(());
            }
            "--bind" => bind = Some(endpoint(value()?)?),
            "--advertise" => advertise = Some(endpoint(value()?)?),
            "--passes" => folder = Some(PathBuf::from(value()?)),
            "--rooms" => {
                rooms = value()?
                    .parse::<usize>()
                    .map_err(|_| format!("Invalid room count: choose 1 to {MAX_ROOMS}"))?
            }
            _ => return Err(format!("Unknown relay option: {HELP}")),
        }
    }
    let (Some(bind), Some(folder)) = (bind, folder) else {
        return Err(format!("Missing relay options: {HELP}"));
    };
    if bind.ip().is_multicast() || (bind.ip().is_unspecified() && advertise.is_none()) {
        return Err("Missing relay address: bind a specific interface or use --advertise".into());
    }
    let mut relay = Relay::bind(bind, rooms)?;
    let shutdown = Arc::new(AtomicBool::new(false));
    #[cfg(all(any(unix, windows), not(target_os = "android")))]
    {
        let stop = shutdown.clone();
        ctrlc::try_set_handler(move || stop.store(true, Ordering::Relaxed)).map_err(|e| {
            format!("Cannot handle shutdown ({e}): launch the relay as a separate process")
        })?;
    }
    let address = advertise.unwrap_or_else(|| relay.local_addr());
    let _passes = Passes::write(&relay, &folder, address)?;
    eprintln!(
        "Relay listening on {}. Host passes in {} for {address}.",
        relay.local_addr(),
        folder.display()
    );
    let (tx, rx) = mpsc::sync_channel(4);
    std::thread::Builder::new()
        .name("relay-console".into())
        .spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    return;
                }
            }
        })
        .map_err(|e| format!("Cannot start relay console ({e}): check process limits"))?;
    while !shutdown.load(Ordering::Relaxed) {
        relay.poll();
        for command in rx.try_iter().take(4) {
            match command.trim() {
                "status" => {
                    let (hosts, guests) = relay.occupancy();
                    println!("{{\"hosts\":{hosts},\"guests\":{guests},\"rooms\":{rooms}}}");
                }
                "stop" => shutdown.store(true, Ordering::Relaxed),
                _ => eprintln!("Unknown command: use status or stop"),
            }
        }
        let delay = relay
            .next_deadline()
            .map(|at| at.saturating_duration_since(Instant::now()))
            .unwrap_or(Duration::from_millis(10));
        std::thread::sleep(delay.min(Duration::from_millis(2)));
    }
    for id in relay.peers.keys() {
        relay.server.kick(*id, "Relay stopped");
    }
    relay.server.poll();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pass_files_are_exclusive_and_edited_files_survive_cleanup() {
        let relay = Relay::bind("127.0.0.1:0".parse().unwrap(), 2).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "blockloom-passes-{}-{}",
            std::process::id(),
            relay.local_addr().port()
        ));
        let files = Passes::write(&relay, &dir, relay.local_addr()).unwrap();
        assert!(Passes::write(&relay, &dir, relay.local_addr()).is_err());
        let path = dir.join("host-1.txt");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::write(&path, "user edit").unwrap();
        drop(files);
        assert!(!dir.join("host-2.txt").exists());
        assert_eq!(fs::read_to_string(&path).unwrap(), "user edit");
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
