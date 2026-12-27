//! Run the local game pack with its authoritative simulation and no window.
use super::*;
use crate::player::Launch;
use serde_json::json;
use std::io::{self, BufRead, Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

#[derive(Debug)]
struct Options {
    game: Option<PathBuf>,
    bind: SocketAddr,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut game = None;
        let mut bind = None;
        let mut args = args.iter();
        if args.next().map(String::as_str) != Some("--dedicated") {
            return Err(
                "Conflicting launch modes: put --dedicated first and leave out --join and --play"
                    .into(),
            );
        }
        while let Some(key) = args.next() {
            let value = args.next().filter(|v| !v.is_empty() && !v.starts_with("--"))
                .ok_or_else(|| format!("Missing argument for {key}: use --dedicated [--game folder] [--bind IP:port]"))?;
            match key.as_str() {
                "--game" if game.is_none() => game = Some(PathBuf::from(value)),
                "--bind" if bind.is_none() => {
                    let addr: SocketAddr = value
                        .parse()
                        .map_err(|_| "Invalid bind address: use a numeric IP and port")?;
                    if addr.ip().is_unspecified()
                        || addr.ip().is_multicast()
                        || matches!(addr.ip(), std::net::IpAddr::V4(ip) if ip.is_broadcast())
                    {
                        return Err(
                            "Invalid bind address: choose one local interface or 127.0.0.1:0"
                                .into(),
                        );
                    }
                    bind = Some(addr);
                }
                _ => {
                    return Err(format!(
                        "Unexpected {key}: use --game and --bind at most once each"
                    ));
                }
            }
        }
        Ok(Self {
            game,
            bind: bind.unwrap_or_else(|| ([127, 0, 0, 1], 0).into()),
        })
    }
}

fn lock(dir: &Path) -> Result<std::fs::File, String> {
    std::fs::create_dir_all(dir).map_err(|e| {
        format!(
            "Cannot create {} ({e}): select a writable server directory",
            dir.display()
        )
    })?;
    let file = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("server.lock"))
        .map_err(|e| {
            format!(
                "Cannot open the server lock ({e}): check write access to {}",
                dir.display()
            )
        })?;
    file.try_lock().map_err(|e| format!("Server data unavailable ({e}): stop the other server or choose a separate BLOCKLOOM_DATA_DIR"))?;
    Ok(file)
}

pub fn run(args: &[String]) -> Result<(), String> {
    let options = Options::parse(args)?;
    if std::env::var_os("BLOCKLOOM_DATA_DIR").is_none_or(|dir| dir.is_empty()) {
        return Err(
            "Missing server directory: set BLOCKLOOM_DATA_DIR to a dedicated save folder".into(),
        );
    }
    let _guard = lock(&blockloom_core::project::data_dir())?;
    let path = options.game.or_else(blockloom_core::pack::beside_exe)
        .ok_or("Missing local game: run its exported player or supply --game with the built game folder")?;
    let mut launch = Launch::player(&path);
    let Launch::Player { pack, .. } = &mut launch else {
        return Err("No game pack: supply --game with an exported game".into());
    };
    let settings = &pack.project.multiplayer;
    if !settings.enabled || !(1..=16).contains(&settings.max_guests) {
        return Err(
            "Game is not set up for LAN: enable multiplayer with 1 to 16 guests and rebuild".into(),
        );
    }
    pack.project.active_scene = pack.project.boot_scene_id();
    let scene = pack
        .project
        .scene(&pack.project.active_scene)
        .ok_or("Missing starting scene: choose a boot scene and rebuild")?;
    let mode = scene.world.mode;
    let rate = f64::from(scene.world.fixed_rate);
    if !rate.is_finite() || !(1.0..=1000.0).contains(&rate) {
        return Err("Invalid physics rate: set the boot scene to 1 through 1000 Hz".into());
    }
    let mut app = host(launch.into_engine(), mode, rate);
    app.add_plugins(bevy::app::TerminalCtrlCHandlerPlugin);
    let result = serve(&mut app, options.bind, &commands());
    result.and(shutdown(&mut app))
}

pub(crate) fn host(mut engine: Engine, mode: blockloom_core::scene::Mode, rate: f64) -> App {
    // Register the pack's linked code without installing a renderer.
    crate::api::link_engine_modules();
    engine.lan.dedicated = true;
    let mut app = crate::simulation::headless_server(engine, mode, rate, |_| {});
    #[cfg(feature = "plugins")]
    app.init_resource::<Assets<StandardMaterial>>()
        .add_systems(
            Update,
            crate::plugin_meshes::sync.after(crate::world::RebuildSet),
        )
        .add_systems(Last, step_plugins.before(bevy::app::OnAppExitSystems));
    app
}

#[cfg(feature = "plugins")]
fn step_plugins(
    mut e: NonSendMut<Engine>,
    time: Res<Time<Fixed>>,
    queries: crate::queries::QueryAccess,
) {
    if !e.running
        || e.rebuild
        || e.starting
        || e.plugins.start_error.is_some()
        || e.lan.failure.is_some()
    {
        return;
    }
    if !e.plugins.gpu.is_empty() {
        e.lan.failure =
            Some("GPU compute requested on a dedicated host: select the plugin's CPU path".into());
        return;
    }
    if let Err(why) = queries.scope(e.contact_ticks, || {
        crate::plugins::server_step(&mut e, time.timestep().as_secs_f64())
    }) {
        e.lan.failure = Some(why);
    }
}

pub(super) fn valid_batch(value: &serde_json::Value, last: Option<(u64, u64)>) -> bool {
    let (Some(generation), Some(revision), Some(sections)) = (
        value["generation"].as_u64(),
        value["revision"].as_u64(),
        value["sections"].as_array(),
    ) else {
        return false;
    };
    value["atomic"] == true
        && value["identity"].is_object()
        && last.is_none_or(|prior| (generation, revision) >= prior)
        && value["identity"]
            .get("generation")
            .is_none_or(|g| *g == generation)
        && value["identity"]
            .get("revision")
            .is_none_or(|r| *r == revision)
        && sections.iter().all(|section| {
            section["key"].as_str().is_some_and(|key| !key.is_empty())
                && section["revision"].as_u64().is_some_and(|n| {
                    n <= revision
                        && last.is_none_or(|(prior, since)| generation != prior || n > since)
                })
                && section.get("data").is_some()
        })
}

fn commands() -> Receiver<String> {
    let (tx, rx) = mpsc::sync_channel(8);
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        loop {
            let mut line = String::new();
            match input.by_ref().take(257).read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(n) if n > 256 => {
                    if !line.ends_with('\n') && input.skip_until(b'\n').is_err() {
                        break;
                    }
                    eprintln!("Command too long: enter at most 256 bytes per line");
                    continue;
                }
                Ok(_) => {}
            }
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

fn write_status(engine: &Engine, ready: bool) -> Result<(), String> {
    let session = status(engine);
    let seats = engine
        .lan
        .host
        .as_ref()
        .map(|h| h.seats())
        .unwrap_or_default()
        .into_iter()
        .map(|(guest, seat)| json!({"guest":guest,"player":seat + 1}))
        .collect::<Vec<_>>();
    let mut value = json!({
        "event": if ready { "ready" } else { "status" },
        "address": session.address, "build": own_build(engine),
        "guests": session.guests, "players": guest_players(engine), "seats": seats,
        "tick": engine.lan.tick, "scene": engine.lan.scene, "paused": engine.paused,
        "regions": engine.lan.regions.len(), "revisions": engine.lan.synced,
    });
    if ready {
        value["invite"] = json!(session.invite);
    }
    let mut output = io::stdout().lock();
    writeln!(output, "{value}")
        .and_then(|_| output.flush())
        .map_err(|e| format!("Server console closed ({e}): keep the output stream open"))
}

fn check(engine: &Engine) -> Result<(), String> {
    if let Some(why) = engine
        .plugins
        .start_error
        .as_ref()
        .or(engine.lan.failure.as_ref())
    {
        return Err(why.clone());
    }
    if !engine.running {
        return Err(
            "Game stopped before the server closed: check the startup scripts and the game pack"
                .into(),
        );
    }
    Ok(())
}

fn serve(app: &mut App, bind: SocketAddr, commands: &Receiver<String>) -> Result<(), String> {
    app.update();
    {
        let mut e = app.world_mut().non_send_mut::<Engine>();
        check(&e)?;
        let max = e.lan.settings.max_guests;
        open(&mut e, &bind.to_string(), max);
        if e.lan.requested.is_none() {
            return Err("Cannot start LAN: check the guest limit and bind address".into());
        }
    }
    let mut ready = false;
    let mut next = Instant::now();
    loop {
        let step = app.world().resource::<Time<Fixed>>().timestep();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(step));
        app.update();
        if app.should_exit().is_some() {
            return Ok(());
        }
        let mut e = app.world_mut().non_send_mut::<Engine>();
        check(&e)?;
        if e.lan.host.is_some() && !ready {
            write_status(&e, true)?;
            ready = true;
        } else if e.lan.host.is_none() && e.lan.requested.is_none() {
            return Err("LAN closed: check the interface and the replicated world size".into());
        }
        for line in commands.try_iter().take(8) {
            let parts: Vec<_> = line.split_whitespace().collect();
            match parts.as_slice() {
                ["stop"] => return Ok(()),
                ["status"] => write_status(&e, false)?,
                ["kick", guest] if let Ok(id) = guest.parse::<u64>() => kick(&mut e, id),
                [] => {}
                _ => eprintln!("Unknown server command: use status, kick ID or stop"),
            }
        }
        crate::server::pace(&mut next, step);
    }
}

fn shutdown(app: &mut App) -> Result<(), String> {
    app.world_mut()
        .resource_scope(|world, mut ui: Mut<crate::ui::UiManager>| {
            let mut e = world.non_send_mut::<Engine>();
            close(&mut e);
            crate::world::end_run(&mut e, &mut ui);
            e.lan.failure.take().map_or(Ok(()), Err)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::{project::Project, scene::Mode};
    use blockloom_protocol::EditorMessage;

    #[test]
    fn dedicated_requires_unambiguous_options_and_defaults_to_loopback() {
        let parse =
            |s: &str| Options::parse(&s.split_whitespace().map(str::to_owned).collect::<Vec<_>>());
        let local = parse("--dedicated").unwrap();
        assert_eq!(local.bind, SocketAddr::from(([127, 0, 0, 1], 0)));
        assert!(local.game.is_none());
        let explicit = parse("--dedicated --bind [::1]:4211 --game build").unwrap();
        assert_eq!(explicit.game, Some(PathBuf::from("build")));
        assert_eq!(explicit.bind.port(), 4211);
        for invalid in [
            "--join x --dedicated",
            "--dedicated --join x",
            "--dedicated --game",
            "--dedicated --game x --game y",
            "--dedicated --bind localhost:77",
            "--dedicated --bind 0.0.0.0:80",
            "--dedicated --bind [::]:80",
            "--dedicated --bind 224.0.0.1:80",
            "--dedicated --bind 255.255.255.255:80",
            "--dedicated --bind --game",
        ] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn an_atomic_publisher_cannot_switch_protocols_or_rewind() {
        let batch = json!({"atomic":true,"generation":1,"revision":8,"identity":{},
            "sections":[{"key":"a","revision":7,"data":{}}]});
        assert!(valid_batch(&batch, None));
        assert!(valid_batch(&batch, Some((0, 12))));
        assert!(!valid_batch(&batch, Some((2, 1))));
        assert!(!valid_batch(&batch, Some((1, 7))));
        assert!(!valid_batch(&batch, Some((1, 12))));
        let mut idle = batch.clone();
        idle["sections"] = json!([]);
        assert!(valid_batch(&idle, Some((1, 8))));
        for field in ["revision", "generation"] {
            let mut mismatch = batch.clone();
            mismatch["identity"][field] = json!(9);
            assert!(!valid_batch(&mismatch, None));
        }
        for (field, value) in [
            ("/atomic", json!(false)),
            ("/identity", json!(null)),
            ("/generation", json!(-1)),
            ("/sections/0/revision", json!(9)),
            ("/sections/0/key", json!("")),
            ("/sections", json!({})),
        ] {
            let mut bad = batch.clone();
            *bad.pointer_mut(field).unwrap() = value;
            assert!(!valid_batch(&bad, None), "{bad}");
        }
    }

    #[test]
    fn one_writer_per_server_directory() {
        let path = std::env::temp_dir().join(format!("blockloom-dedicated-{}", std::process::id()));
        let guard = lock(&path).unwrap();
        assert!(lock(&path).is_err());
        drop(guard);
        drop(lock(&path).unwrap());
        std::fs::remove_file(path.join("server.lock")).unwrap();
        std::fs::remove_dir(path).unwrap();
    }

    fn setup(mode: Mode) -> App {
        let (tx, rx) = mpsc::channel();
        let mut engine = Engine::new(rx, mode);
        let mut project = Project::starter("Dedicated", mode);
        project.multiplayer.enabled = true;
        project.multiplayer.max_guests = 2;
        project.multiplayer.announce = true;
        tx.send(EditorMessage::Load {
            project: Box::new(project),
            dir: None,
        })
        .unwrap();
        tx.send(EditorMessage::Start).unwrap();
        engine.link = Some(tx);
        host(engine, mode, 60.)
    }

    #[test]
    fn a_headless_host_serves_without_discovery_and_releases_the_port() {
        for mode in [Mode::TwoD, Mode::ThreeD] {
            let mut app = setup(mode);
            let (tx, rx) = mpsc::channel();
            tx.send("stop".into()).unwrap();
            serve(&mut app, ([127, 0, 0, 1], 0).into(), &rx).unwrap();
            let e = app.world().non_send::<Engine>();
            let address = status(e).address.unwrap();
            assert!(e.lan.tick > 0);
            assert!(e.lan.listener.is_none() && e.lan.announcer.is_none());
            assert!(
                !app.world()
                    .contains_resource::<bevy::render::renderer::RenderDevice>()
            );
            assert!(std::net::UdpSocket::bind(&address).is_err());
            shutdown(&mut app).unwrap();
            let e = app.world().non_send::<Engine>();
            assert!(!status(e).open && !e.running);
            drop(app);
            assert!(std::net::UdpSocket::bind(&address).is_ok());
        }
    }

    #[test]
    fn bind_failure_propagates_to_the_server_console() {
        let occupied = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut app = setup(Mode::ThreeD);
        let (tx, rx) = mpsc::channel();
        tx.send("stop".into()).unwrap();
        let error = serve(&mut app, occupied.local_addr().unwrap(), &rx).unwrap_err();
        assert!(!error.is_empty());
        assert!(!status(app.world().non_send::<Engine>()).open);
        assert_eq!(shutdown(&mut app).unwrap_err(), error);
    }
}
