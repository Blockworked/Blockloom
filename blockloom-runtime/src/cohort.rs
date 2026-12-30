//! Native two-seat matches use a separate protocol and never start the general simulation.
use bevy::prelude::*;
use blockloom_core::multiplayer::{
    cohort::{self as sim, Arena, Cell, Effect, Input, Profile, Rules, State, store},
    read_code,
};
use blockloom_core::project::{self, Project};
use blockloom_net::cohort::{Guest, Host, HostEvent};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    time::{Duration, Instant},
};

mod client;
mod host;
mod local;
#[cfg(test)]
mod tests;
mod view;

const STEP: Duration = Duration::from_nanos(16_666_667);
const HELP: &str = "Choose a match action: --cohort-create PROJECT [confirmed|rollback] [cooperative|sluice], --cohort-local PROJECT SESSION, --cohort-host PROJECT SESSION [IP:port], --cohort-join PROJECT INVITE or --cohort-verify PROJECT SESSION";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Request {
    Installed {
        lease: sim::Lease,
        anchor: sim::Hash,
    },
    Move(sim::Command),
    Refresh(sim::Lease),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Rejection {
    Conflict,
    Expired,
    Denied,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Reply {
    Install(sim::Baseline),
    Ready(sim::Lease),
    Tick(sim::Receipt),
    Historical(sim::Receipt),
    Rejected {
        id: sim::CommandId,
        reason: Rejection,
    },
}

const PACKET: usize = 512;

fn encode(message: &impl Serialize) -> Result<Vec<u8>, String> {
    let mut bytes = [0; PACKET];
    postcard::to_slice(message, &mut bytes)
        .map(|s| s.to_vec())
        .map_err(|_| "Oversized arena message: check the profile limits".into())
}

fn decode<T: serde::de::DeserializeOwned>(data: &[u8]) -> Result<T, String> {
    if data.len() <= PACKET
        && let Ok((message, [])) = postcard::take_from_bytes(data)
    {
        return Ok(message);
    }
    Err("Invalid arena message: use the same build as the host".into())
}

fn create(path: &Path, args: &[String]) -> Result<(), String> {
    let profile = match args.first().map(String::as_str) {
        None | Some("rollback") => Profile::Rollback,
        Some("confirmed") => Profile::Confirmed,
        _ => return Err(HELP.into()),
    };
    if args.len() > 2
        || args
            .get(1)
            .is_some_and(|v| v != "cooperative" && v != "sluice")
    {
        return Err(HELP.into());
    }
    let mut project = Project::starter("Star ferry", blockloom_core::scene::Mode::TwoD);
    project.actors.clear();
    project.multiplayer.enabled = true;
    project.multiplayer.cohort = Some(Rules {
        profile,
        arena: match args.get(1).map(String::as_str) {
            Some("sluice") => Arena {
                sluice_ticks: 18,
                ..Arena::relay()
            },
            Some(_) => Arena::relay(),
            None => Arena::default(),
        },
    });
    std::fs::create_dir(path)
        .map_err(|e| format!("Cannot create the arena ({e}): choose a new project folder"))?;
    project::save_project(&project, path)?;
    Ok(())
}

fn load(root: &Path) -> Result<(Rules, sim::Hash), String> {
    let project = project::read_project_dir(root)?;
    let rules = project
        .multiplayer
        .cohort
        .as_ref()
        .ok_or("Standard project: select a confirmed or rollback arena first")?
        .clone();
    if root
        .join("plugins.lock")
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        return Err("Arena plugins are unsupported: use a project without a plugin lock".into());
    }
    let manifest = rules.manifest(
        &project,
        store::executable()?,
        &blockloom_core::multiplayer::source_digest(root)?,
    )?;
    Ok((rules, manifest))
}

pub(super) fn run(args: &[String]) -> Result<(), String> {
    let [action, root, rest @ ..] = args else {
        return Err(HELP.into());
    };
    let root = Path::new(root);
    if action == "--cohort-create" {
        return create(root, rest);
    }
    let (rules, manifest) = load(root)?;
    // The preview belongs to the host so it can also clean up after the editor exits.
    let preview;
    let temporary;
    let file = if action == "--cohort-preview" && rest.is_empty() {
        preview = tempfile::tempdir()
            .map_err(|e| format!("Cannot create a match ({e}): check the temporary folder"))?;
        temporary = preview.path().join("session");
        temporary.as_path()
    } else {
        Path::new(rest.first().ok_or(HELP)?)
    };
    match (action.as_str(), rest.len()) {
        ("--cohort-host", 1 | 2) | ("--cohort-local", 1) | ("--cohort-preview", 0) => {
            use std::sync::{
                Arc,
                atomic::{AtomicBool, Ordering},
            };
            let quit = Arc::new(AtomicBool::new(false));
            let stop = quit.clone();
            // A host launched in the background can inherit SIG_IGN from the shell.
            bevy::app::ctrlc::set_handler(move || stop.store(true, Ordering::Release))
                .map_err(|e| format!("Cannot install shutdown handler ({e}): restart the host"))?;
            let bind = rest
                .get(1)
                .map_or("127.0.0.1:0", String::as_str)
                .parse()
                .map_err(|_| HELP)?;
            let link = Host::open(bind, manifest, default())?;
            let mut room = host::Room::open(file, link, rules.arena, manifest)?;
            for i in 0..2 {
                blockloom_core::files::write_atomic(
                    &file.join(format!("player{}.invite", i + 1)),
                    room.invite(i),
                )?;
            }
            let mut clients = local::Clients::default();
            if action == "--cohort-host" {
                eprintln!("Give each player their private invite file.");
            } else {
                if action == "--cohort-preview" {
                    local::stop_on_close(quit.clone());
                }
                clients.launch(root, file).map_err(|e| {
                    format!("Cannot open both players ({e}): check the runtime installation")
                })?;
            }
            eprintln!(
                "Star ferry {:?} ready at tick {}.",
                rules.profile,
                room.tick()
            );
            while !quit.load(Ordering::Acquire) {
                if clients.closed()? {
                    break;
                }
                room.poll()?;
                std::thread::sleep(Duration::from_millis(1));
            }
            eprintln!("Star ferry stopped at tick {}.", room.tick());
            Ok(())
        }
        ("--cohort-verify", 1) => {
            let cp = store::verify(file, rules.arena, manifest)?;
            println!("{}", serde_json::to_string(&cp).map_err(|e| e.to_string())?);
            Ok(())
        }
        ("--cohort-join", 1 | 2) => {
            let position = match rest.get(1).map(String::as_str) {
                None => bevy::window::WindowPosition::Automatic,
                Some("--shared-keys") => {
                    let second = file.file_name().is_some_and(|n| n == "player2.invite");
                    bevy::window::WindowPosition::At(IVec2::new(if second { 930 } else { 12 }, 60))
                }
                _ => return Err(HELP.into()),
            };
            let link = Guest::connect(&read_code(file)?, manifest, default())?;
            let game = MatchView::new(&rules)?;
            let mut app = App::new();
            if rest.len() == 2 {
                view::shared_keys(&mut app)?;
            }
            app.add_plugins(
                DefaultPlugins
                    .set(WindowPlugin {
                        primary_window: Some(Window {
                            title: "Star ferry".into(),
                            resolution: (900, 650).into(),
                            position,
                            ..default()
                        }),
                        ..default()
                    })
                    .set(crate::asset_plugin())
                    .disable::<bevy::audio::AudioPlugin>(),
            )
            .insert_resource(game)
            .insert_non_send(client::Player::new(link, rules, manifest))
            .add_systems(Update, poll);
            view::install(&mut app);
            app.run();
            Ok(())
        }
        _ => Err(HELP.into()),
    }
}

#[derive(Resource)]
struct MatchView {
    arena: Arena,
    seat: Option<usize>,
    lease: sim::Lease,
    rearm: bool,
    confirmed: State,
    local: Option<Cell>,
    status: String,
    effects: Vec<Effect>,
    input: Input,
    rollback: bool,
}

impl MatchView {
    fn new(rules: &Rules) -> Result<Self, String> {
        Ok(Self {
            arena: rules.arena.clone(),
            seat: None,
            lease: default(),
            rearm: true,
            confirmed: sim::Checkpoint::new(&rules.arena, [0; 32], [0; 16])?.state,
            local: None,
            status: "Connecting".into(),
            effects: Vec::new(),
            input: Input::default(),
            rollback: rules.profile == Profile::Rollback,
        })
    }
}

fn poll(mut player: NonSendMut<client::Player>, mut game: ResMut<MatchView>) {
    game.effects.clear();
    if player.failed {
        return;
    }
    if let Err(reason) = player.poll(&mut game) {
        eprintln!("Star ferry: {reason}");
        player.failed = true;
        game.status = "Disconnected. Rejoin with your invite.".into();
        game.local = None;
        game.seat = None;
        game.input = Input::default();
    }
}
