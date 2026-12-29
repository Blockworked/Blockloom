//! A local operator runs the normal authoritative simulation without a player window.
use crate::engine::Engine;
use blockloom_core::pack::GamePack;
use blockloom_net::game::Invite;
use blockloom_protocol::EditorMessage;
use serde_json::json;
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

const HELP: &str = "blockloom-server --game <desktop build> --data <world folder>
  (--bind <IP:port> | --host-pass <private file>)
  [--invite-file <new file>] [--advertise <IP:port>] [--announce]
  [--max-guests <limit>]
Use a specific local interface. Port 0 chooses a free port.
The private invite defaults to <world folder>/join.txt.
Run blockloom-server --relay --help to provide a relay without running a game.
Commands on stdin are status, lock, unlock, kick <guest id> and stop.";

pub struct DedicatedServer {
    pub data: PathBuf,
    game: PathBuf,
    endpoint: Endpoint,
    advertise: Option<SocketAddr>,
    invite: PathBuf,
    announce: bool,
    limit: Option<usize>,
}

enum Endpoint {
    Bind(SocketAddr),
    Relay(PathBuf),
}

impl Endpoint {
    fn request(&self, max_guests: usize) -> Result<EditorMessage, String> {
        match self {
            Self::Bind(bind) => Ok(EditorMessage::OpenLan {
                bind: bind.to_string(),
                max_guests,
            }),
            Self::Relay(path) => {
                let text = blockloom_core::multiplayer::read_code(path)?;
                let pass = blockloom_net::relay::HostPass::decode(&text)?;
                Ok(EditorMessage::OpenRelay {
                    pass: blockloom_protocol::PrivateCode(pass.encode()),
                    max_guests,
                })
            }
        }
    }
}

fn address(s: &str, advertise: bool) -> Result<SocketAddr, String> {
    s.parse::<SocketAddr>()
        .ok()
        .filter(|a| {
            !a.ip().is_multicast()
                && !a.ip().is_unspecified()
                && !matches!(a.ip(), std::net::IpAddr::V4(v) if v.is_broadcast())
                && (!advertise || a.port() != 0)
        })
        .ok_or_else(|| {
            "Invalid endpoint: use a specific numeric interface and port, such as 127.0.0.1:7777"
                .into()
        })
}

impl DedicatedServer {
    pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Option<Self>, String> {
        let (mut game, mut data, mut bind) = (None, None, None);
        let mut pass = None;
        let (mut invite, mut advertise, mut limit) = (None, None, None);
        let mut announce = false;
        while let Some(arg) = args.next() {
            let mut value = || {
                args.next()
                    .filter(|s| !s.starts_with("--") && !s.is_empty())
                    .ok_or_else(|| format!("Missing value for {arg}: run blockloom-server --help"))
            };
            match arg.as_str() {
                "-h" | "--help" => {
                    println!("{HELP}");
                    return Ok(None);
                }
                "--game" => game = Some(PathBuf::from(value()?)),
                "--data" => data = Some(PathBuf::from(value()?)),
                "--bind" => bind = Some(address(&value()?, false)?),
                "--host-pass" => pass = Some(PathBuf::from(value()?)),
                "--advertise" => advertise = Some(address(&value()?, true)?),
                "--max-guests" => {
                    limit = Some(
                        value()?
                            .parse::<usize>()
                            .ok()
                            .filter(|n| (1..=16).contains(n))
                            .ok_or("Invalid guest limit: set --max-guests between 1 and 16")?,
                    )
                }
                "--invite-file" => invite = Some(PathBuf::from(value()?)),
                "--announce" => announce = true,
                _ => {
                    return Err(format!(
                        "Unknown argument {arg}: run blockloom-server --help"
                    ));
                }
            }
        }
        let (Some(game), Some(data)) = (game, data) else {
            return Err(format!("Missing required arguments: {HELP}"));
        };
        let endpoint = match (bind, pass) {
            (Some(address), None) => Endpoint::Bind(address),
            (None, Some(path)) if !announce && advertise.is_none() => Endpoint::Relay(path),
            _ => return Err("Invalid server address: choose --bind or use --host-pass without --announce or --advertise".into()),
        };
        Ok(Some(Self {
            game,
            endpoint,
            advertise,
            limit,
            invite: invite.unwrap_or_else(|| data.join("join.txt")),
            data,
            announce,
        }))
    }

    pub fn run(self) -> Result<(), String> {
        blockloom_core::init();
        let path = crate::player::locate_pack(&self.game)
            .ok_or("No game pack: point --game at a desktop export")?;
        let dir = path.parent().unwrap_or(Path::new("."));
        let pack = GamePack::read(&path)?;
        if pack.requires_workbench() {
            return Err("This build includes Workbench: seal it before hosting".into());
        }
        if let Some(plugin) = pack.plugins.iter().find(|p| p.tier == "adapter") {
            return Err(format!(
                "{} requires a linked engine module: use a server build without engine plugins",
                plugin.id
            ));
        }
        let mut project = pack.project;
        let settings = &project.multiplayer;
        if !settings.enabled {
            return Err(
                "This game has multiplayer disabled: enable it in Project settings and rebuild"
                    .into(),
            );
        }
        if settings.packed_content.is_none() {
            return Err("This game predates multiplayer content checks: rebuild the desktop and guest exports".into());
        }
        let limit = self.limit.unwrap_or(settings.max_guests);
        if limit > settings.max_guests {
            return Err(format!(
                "The game allows at most {} guests: reduce --max-guests",
                settings.max_guests
            ));
        }
        if self.announce && !settings.announce {
            return Err("LAN discovery is disabled for this game: omit --announce or rebuild with Announce on LAN".into());
        }
        let loadout = crate::plugins::shipped_loadout(dir, &pack.plugins)
            .map_err(|errors| errors.join("\n"))?;
        let export = dir
            .ancestors()
            .find(|p| p.join(".blockloom-build").is_file())
            .unwrap_or(dir)
            .canonicalize()
            .map_err(|e| format!("Cannot locate the game ({e}): check --game"))?;
        prepare_private_paths(&export, &self.data, &self.invite)?;
        let _lock = lock_world(&self.data)?;
        let mut invite_file = PrivateInvite::new(&self.invite)?;
        project.active_scene = project.boot_scene_id();
        let mode = project.world.mode;
        let rate = crate::server::tick_rate(project.world.fixed_rate);
        let (tx, rx) = mpsc::channel();
        let mut engine = Engine::new(rx, mode);
        engine.lan.dedicated = Some(self.announce);
        let mut world = crate::simulation::headless_server(engine, mode, rate, |app| {
            app.add_plugins(bevy::app::TerminalCtrlCHandlerPlugin);
        });
        let send = |msg| {
            tx.send(msg)
                .map_err(|_| "Simulation stopped: check the game log".to_string())
        };
        send(EditorMessage::Load {
            project: Box::new(project),
            dir: Some(dir.to_string_lossy().into_owned()),
        })?;
        if !loadout.is_empty() {
            send(EditorMessage::Plugins { loadout })?;
        }
        send(EditorMessage::Start)?;
        let input = console()?;
        let step = Duration::from_secs_f64(1.0 / rate);
        let started = Instant::now();
        let mut next = started;
        let mut opened = false;
        let mut ready = false;
        let mut previous = (false, Vec::new());
        let mut stopping = false;
        while !stopping {
            world.update();
            if world.should_exit().is_some() {
                break;
            }
            let e = world.world().non_send::<Engine>();
            if let Some(error) = &e.lan.lobby.error {
                return Err(format!(
                    "Cannot host ({error}): check the game and server settings"
                ));
            }
            if e.running && !opened {
                send(self.endpoint.request(limit)?)?;
                opened = true;
            }
            if let Some(host) = e.lan.host.as_ref().filter(|h| h.ready()) {
                if !ready {
                    let mut invite = host.invite().clone();
                    if let Some(public) = self.advertise {
                        invite.address = public;
                    }
                    invite_file.write(&invite)?;
                    eprintln!(
                        "Hosting on {}. Share {} privately.",
                        host.invite().address,
                        self.invite.display()
                    );
                    ready = true;
                    status(&world, started);
                }
                let current = (host.locked(), host.seats());
                if previous != current {
                    previous = current;
                    status(&world, started);
                }
            } else if ready {
                break;
            } else if started.elapsed() > Duration::from_secs(60) {
                return Err(
                    "Game did not start in time: check the pack, plugins and game log".into(),
                );
            }
            for command in input.try_iter().take(16) {
                match command.trim() {
                    "stop" => {
                        stopping = true;
                        break;
                    }
                    "status" => status(&world, started),
                    control @ ("lock" | "unlock") => {
                        send(EditorMessage::LockLan {
                            locked: control == "lock",
                        })?;
                    }
                    text => {
                        let id = text
                            .strip_prefix("kick ")
                            .and_then(|s| s.trim().parse::<u64>().ok());
                        if let Some(id) = id.filter(|id| {
                            e.lan.host.as_ref().is_some_and(|h| h.guests().contains(id))
                        }) {
                            send(EditorMessage::KickGuest { id })?;
                        } else {
                            eprintln!(
                                "Unknown command or guest: use status, lock, unlock, kick <guest id> or stop"
                            );
                        }
                    }
                }
            }
            next += step;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else if now - next > step * 10 {
                next = now;
            }
        }
        send(EditorMessage::CloseLan)?;
        send(EditorMessage::Stop)?;
        world.update();
        Ok(())
    }
}

fn status(app: &bevy::prelude::App, started: Instant) {
    let e = app.world().non_send::<Engine>();
    let mut guests = Vec::new();
    if let Some(host) = &e.lan.host {
        for (id, seat) in host.seats() {
            let metrics = host.peer_stats(id).map(|m| {
                json!({
                    "rttMs": m.rtt_ms,
                    "lost": m.lost,
                    "sentBytes": m.sent_bytes,
                    "recvBytes": m.recv_bytes,
                    "queuedBytes": m.queued_stream_bytes,
                })
            });
            guests.push(json!({
                "id": id, "player": seat + 1,
                "lastInput": host.input_tick(seat), "metrics": metrics,
            }));
        }
    }
    let report = json!({
        "hosting": e.lan.host.as_ref().is_some_and(|h| h.ready()),
        "locked": e.lan.host.as_ref().is_some_and(|host| host.locked()),
        "uptimeSeconds": started.elapsed().as_secs(),
        "tick": e.lan.tick,
        "guests": guests,
        "livingWorld": crate::living::summary(app.world()),
    });
    println!("{report}");
}

fn console() -> Result<mpsc::Receiver<String>, String> {
    let (tx, rx) = mpsc::sync_channel(16);
    std::thread::Builder::new()
        .name("server-console".into())
        .spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        })
        .map_err(|error| format!("Cannot open the console ({error}): check available threads"))?;
    Ok(rx)
}

fn prepare_private_paths(export: &Path, data: &Path, invite: &Path) -> Result<(), String> {
    fn parent(path: &Path) -> &Path {
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    }
    let check = |option: &str, path: &Path| -> Result<(), String> {
        let folder = path.canonicalize().map_err(|e| {
            format!("Cannot access {option} ({e}): choose a private writable directory")
        })?;
        if folder.starts_with(export) {
            return Err(format!(
                "{option} would ship with the game: choose a private location outside the export"
            ));
        }
        Ok(())
    };
    let folders = [("--data", data), ("--invite-file", parent(invite))];
    // Check the existing ancestors before creating anything, including through symlinks.
    for (option, mut path) in folders {
        while path.file_name().is_some() && !path.exists() {
            path = parent(path);
        }
        check(option, path)?;
    }
    fs::create_dir_all(data)
        .map_err(|e| format!("Cannot create the save folder ({e}): check --data"))?;
    for (option, path) in folders {
        check(option, path)?;
    }
    Ok(())
}

fn lock_world(dir: &Path) -> Result<File, String> {
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("server.lock"))
        .map_err(|e| format!("Cannot open the world lock ({e}): check --data permissions"))?;
    lock.try_lock()
        .map_err(|_| "World already in use: choose a separate --data folder")?;
    Ok(lock)
}

/// Never replace an existing file. Remove our short-lived credential at shutdown.
struct PrivateInvite {
    path: PathBuf,
    file: File,
    content: String,
}

impl PrivateInvite {
    fn new(path: &Path) -> Result<Self, String> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path).map_err(|e| {
            format!(
                "Cannot create {} ({e}): choose a new --invite-file in a private directory",
                path.display()
            )
        })?;
        Ok(Self {
            path: path.to_owned(),
            file,
            content: String::new(),
        })
    }

    fn write(&mut self, invite: &Invite) -> Result<(), String> {
        self.content = invite.encode();
        self.file
            .write_all(self.content.as_bytes())
            .and_then(|_| self.file.sync_all())
            .map_err(|e| {
                format!("Cannot write the invite ({e}): check --invite-file space and permissions")
            })
    }
}

impl Drop for PrivateInvite {
    fn drop(&mut self) {
        if fs::read_to_string(&self.path).as_ref().ok() == Some(&self.content) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_needs_an_explicit_interface_and_defaults_to_private() {
        let parse = |flags: &str| {
            DedicatedServer::parse(
                format!("--game test --data saves {flags}")
                    .split_whitespace()
                    .map(str::to_owned),
            )
        };
        for bad in [
            "",
            "--bind 0.0.0.0:7000",
            "--bind 255.255.255.255:9000",
            "--bind [::]:0",
            "--bind 127.0.0.1:0 --advertise [ff02::1]:9000",
            "--bind 127.0.0.1:0 --advertise 10.0.0.1:0",
            "--bind 127.0.0.1:0 --max-guests 17",
            "--bind 127.0.0.1:0 --max-guests 0",
            "--bind 127.0.0.1:0 --invite-file",
            "--bind 127.0.0.1:0 --host-pass host.txt",
            "--announce --host-pass host.txt",
            "--advertise 127.0.0.1:9000 --host-pass host.txt",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        let config = parse("--bind 127.0.0.1:0").unwrap().unwrap();
        assert!(matches!(
            parse("--host-pass host.txt").unwrap().unwrap().endpoint,
            Endpoint::Relay(_)
        ));
        assert!(!config.announce);
        assert_eq!(config.invite, Path::new("saves").join("join.txt"));
        assert!(config.advertise.is_none());
        let config =
            parse("--bind [::1]:7000 --max-guests 2 --announce --advertise 192.168.0.1:9000")
                .unwrap()
                .unwrap();
        assert_eq!(config.limit, Some(2));
        assert_eq!(config.advertise.unwrap().port(), 9000);
        assert!(config.announce);
    }

    #[test]
    fn a_single_world_writer_owns_only_its_own_invite() {
        let path = std::env::temp_dir().join(format!(
            "blockloom-world-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        let export = path.join("export");
        fs::create_dir(&export).unwrap();
        let export = export.canonicalize().unwrap();
        let nested = export.join("saves/world");
        let world = path.join("saves/world");
        assert!(prepare_private_paths(&export, &export, &path.join("join.txt")).is_err());
        assert!(prepare_private_paths(&export, &nested, &nested.join("join.txt")).is_err());
        assert!(!export.join("saves").exists());
        assert!(prepare_private_paths(&export, &world, &export.join("join.txt")).is_err());
        assert!(!path.join("saves").exists());
        #[cfg(unix)]
        {
            let link = path.join("other");
            std::os::unix::fs::symlink(&export, &link).unwrap();
            assert!(
                prepare_private_paths(&export, &link.join("data"), &path.join("join.txt")).is_err()
            );
            assert!(!export.join("data").exists());
        }
        prepare_private_paths(&export, &world, &world.join("join.txt")).unwrap();
        assert!(world.is_dir());
        let first = lock_world(&path).unwrap();
        assert!(lock_world(&path).is_err());
        drop(first);
        let second = lock_world(&path).unwrap();
        let output = path.join("invite");
        let mut owned = PrivateInvite::new(&output).unwrap();
        let hash = "aa".repeat(32);
        let invite = Invite::decode(&format!(
            "blockloom-lan/1|127.0.0.1:7777|{hash}|{hash}|{hash}"
        ))
        .unwrap();
        owned.write(&invite).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&output).unwrap().permissions().mode() & 0o077,
                0
            );
        }
        assert!(PrivateInvite::new(&output).is_err());
        drop(owned);
        assert!(!output.exists());
        let replaced = PrivateInvite::new(&output).unwrap();
        fs::write(&output, b"mine").unwrap();
        drop(replaced);
        assert_eq!(fs::read(&output).unwrap(), b"mine");
        drop(second);
        fs::remove_dir_all(path).unwrap();
    }
}
