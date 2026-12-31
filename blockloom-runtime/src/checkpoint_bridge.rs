//! A stopped, turn-based native room. Only Room is authoritative. No Play world runs alongside it.

mod art;
#[cfg(test)]
mod tests;
mod view;

use crate::engine::{ActorId, PendingEffects};
use bevy::prelude::*;
use blockloom_core::checkpoint::{BranchId, Change, Origin, Point, Session, Snapshot};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Route {
    Waiting,
    Diverted(Point),
    Delivered(Point),
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Room {
    player: i8,
    broken: bool,
    cart: i8,
    route: Route,
    coins: u8,
}

#[derive(Serialize)]
enum Action {
    Left,
    Right,
    Break,
}

impl Room {
    fn start() -> Self {
        Self {
            player: -2,
            broken: false,
            cart: -3,
            route: Route::Waiting,
            coins: 0,
        }
    }
}

impl Snapshot for Room {
    const PROFILE: &'static str = "blockloom/bridge/1";
    type Action = Action;

    fn validate(&self, at: Point, inherited: Option<&Self>) -> Result<(), String> {
        let invalid = "Inconsistent bridge save: restore a verified copy";
        let (receipt, broken, cart, coins) = match self.route {
            Route::Waiting if self.player < 2 => (None, false, -3, 0),
            Route::Diverted(p) if self.player <= -2 => (Some(p), true, -5, 1),
            Route::Delivered(p) => (Some(p), false, 4, 3),
            _ => return Err(invalid.into()),
        };
        if !(-5..=5).contains(&self.player)
            || (self.broken, self.cart, self.coins) != (broken, cart, coins)
        {
            return Err(invalid.into());
        }
        if let Some(parent) = inherited.filter(|s| s.route != Route::Waiting) {
            if self.route != parent.route {
                return Err(invalid.into());
            }
        } else if let Some(p) = receipt
            && (p.branch != at.branch || p.turn == 0 || p.turn > at.turn)
        {
            return Err(invalid.into());
        }
        if inherited.is_none() && at.turn == 0 && self != &Self::start() {
            return Err(invalid.into());
        }
        Ok(())
    }

    fn advance(&mut self, action: Action, at: Point) -> Result<(), String> {
        match action {
            Action::Break => {
                if self.route != Route::Waiting || self.player != -2 {
                    return Err(
                        "Cannot cut the ropes: stand at the west post before dispatch".into(),
                    );
                }
                self.broken = true;
                self.cart = -5;
                self.route = Route::Diverted(at);
                self.coins += 1;
            }
            Action::Right if self.broken && self.player == -2 => {
                return Err("Bridge out: walk west or switch branches".into());
            }
            Action::Left | Action::Right => {
                let step = if matches!(action, Action::Right) {
                    1
                } else {
                    -1
                };
                self.player += step;
                if !(-5..=5).contains(&self.player) {
                    return Err("End of the path: turn around".into());
                }
                if self.player == 2 && self.route == Route::Waiting {
                    self.cart = 4;
                    self.route = Route::Delivered(at);
                    self.coins += 3;
                }
            }
        }
        Ok(())
    }
}

#[derive(Resource)]
struct Game {
    session: Session<Room>,
    command: Option<Change<Action>>,
    error: Option<String>,
    bookmark: Option<u64>,
}

impl Game {
    fn new(session: Session<Room>) -> Self {
        let bookmark = session.active().checkpoints.last().map(|c| c.turn);
        Self {
            session,
            command: None,
            error: None,
            bookmark,
        }
    }

    fn other(&self, after: BranchId) -> Option<BranchId> {
        let branches = self.session.branches();
        branches
            .iter()
            .cycle()
            .skip(after.number() as usize)
            .take(branches.len())
            .find(|b| b.head().is_some() && b.id != self.session.active().id)
            .map(|b| b.id)
    }

    fn fork(&self, name: String) -> Result<Change<Action>, String> {
        let turn = self
            .bookmark
            .ok_or("No checkpoint: press S to save one first")?;
        Ok(Change::Fork {
            from: Point {
                branch: self.session.active().id,
                turn,
            },
            name,
        })
    }

    fn act(&mut self, command: Change<Action>) -> Result<(), String> {
        let reset = !matches!(command, Change::Play(_) | Change::Delete(_));
        self.session.commit(&self.session.ticket(), command)?;
        if reset {
            self.bookmark = self.session.active().checkpoints.last().map(|c| c.turn);
        }
        Ok(())
    }
}

fn spawn(mut commands: Commands) {
    art::spawn(&mut commands);
}

fn turn(
    mut game: ResMut<Game>,
    effects: Res<PendingEffects>,
    raw: Query<&ActorId>,
    mut actors: Query<(&ActorId, &mut Transform, &mut Visibility)>,
) {
    if !game.is_changed() {
        return;
    }
    let mut ids: Vec<_> = actors.iter().map(|(id, ..)| id.0.as_str()).collect();
    ids.sort_unstable();
    if raw.iter().count() != 3 || ids != ["bridge", "cart", "player"] || !effects.0.is_empty() {
        game.command = None;
        game.error =
            Some("Room not settled: clear pending effects and restore the three actors".into());
        return;
    }
    if let Some(command) = game.command.take() {
        game.error = game.act(command).err();
    }
    art::project(&game.session.head().state, &mut actors);
}

fn install(app: &mut App, session: Session<Room>) {
    app.insert_resource(Game::new(session))
        .init_resource::<PendingEffects>()
        .add_systems(Startup, spawn)
        .add_systems(Update, turn);
}

pub(super) fn run(args: &[String]) -> Result<(), String> {
    if !std::env::var_os("BLOCKLOOM_DATA_DIR").is_some_and(|p| Path::new(&p).is_absolute()) {
        return Err("Bridge needs a separate profile: set BLOCKLOOM_DATA_DIR to an absolute scratch directory".into());
    }
    let dir = blockloom_core::project::data_dir().join("checkpoints/bridge");
    let create = args.first().is_some_and(|s| s == "--new");
    let args = &args[usize::from(create)..];
    if !args.is_empty() && args[0] != "--batch" {
        return Err(
            "Unsupported bridge option: use --checkpoint-bridge [--new] [--batch commands...]"
                .into(),
        );
    }
    let session = if create {
        Session::create(&dir, "Crossing", Room::start())?
    } else {
        Session::open(&dir).map_err(|e| format!("{e}. For a new profile use --new"))?
    };
    let mut app = App::new();
    if args.is_empty() {
        view::install(&mut app);
    }
    install(&mut app, session);
    if args.is_empty() {
        if !app.run().is_success() {
            return Err("Bridge player stopped: check the display and GPU".into());
        }
    } else {
        batch(&mut app, &args[1..])?;
    }
    Ok(())
}

fn batch(app: &mut App, steps: &[String]) -> Result<(), String> {
    for step in std::iter::once("open").chain(steps.iter().map(String::as_str)) {
        let mut game = app.world_mut().resource_mut::<Game>();
        let branch = |n: &str| {
            game.session
                .branches()
                .iter()
                .find(|b| b.id.number().to_string() == n)
                .map(|b| b.id)
                .ok_or("Unknown branch: use its number")
        };
        game.command = match step.split_once('=').unwrap_or((step, "")) {
            ("open", "") => None,
            ("left", "") => Some(Change::Play(Action::Left)),
            ("right", "") => Some(Change::Play(Action::Right)),
            ("break", "") => Some(Change::Play(Action::Break)),
            ("save", "") => Some(Change::Save),
            ("fork", name) => Some(game.fork(name.into())?),
            ("switch", n) => Some(Change::Select(branch(n)?)),
            ("delete", n) => Some(Change::Delete(branch(n)?)),
            ("point", n) => {
                let turn = n.parse().map_err(|_| "Invalid turn: use a checkpoint number")?;
                if !game.session.active().checkpoints.iter().any(|c| c.turn == turn) {
                    return Err("Unknown checkpoint: choose a saved turn".into());
                }
                game.bookmark = Some(turn);
                None
            }
            _ => return Err("Invalid step: use left, right, break, save, fork=NAME, switch=N, point=N or delete=N".into()),
        };
        app.update();
        let world = app.world_mut();
        let mut actors = std::collections::BTreeMap::new();
        for (id, pose, visibility) in world
            .query::<(&ActorId, &Transform, &Visibility)>()
            .iter(world)
        {
            actors.insert(
                id.0.clone(),
                (pose.translation.x, *visibility != Visibility::Hidden),
            );
        }
        let game = world.resource::<Game>();
        if let Some(error) = &game.error {
            return Err(error.clone());
        }
        let active = game.session.active();
        println!(
            "{}",
            serde_json::json!({
                "step":step, "branch":active.id, "name":active.name, "origin":active.origin,
                "turn":game.session.head().turn, "checkpoint":game.bookmark,
                "room":game.session.head().state, "actors":actors,
            })
        );
    }
    Ok(())
}
