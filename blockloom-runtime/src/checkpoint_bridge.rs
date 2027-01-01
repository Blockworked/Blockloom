//! Stopped native rooms. Only the selected head runs, with no second Play world.

mod art;
mod controls;
pub(crate) mod launch;
mod scene;
use blockloom_core::checkpoint::{
    Access, Event as Accepted, Record,
    custody::{Phase, Transfer},
    living::LivingRoom,
};
#[cfg(test)]
mod tests;
mod view;

use crate::engine::{ActorId, PendingEffects};
use bevy::prelude::*;
use blockloom_core::checkpoint::{BranchId, Change, Origin, Point, Session, Snapshot};
use blockloom_core::checkpoint_room::Binding;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Route {
    Waiting,
    Diverted(Accepted),
    Delivered(Accepted),
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Room {
    project: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    supply: Option<LivingRoom>,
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
    Advance,
    Scene(scene::Action),
}

impl Room {
    fn start() -> Self {
        Self {
            project: String::new(),
            supply: None,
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
            Route::Diverted(p) if self.player <= -2 => (Some(p.point), true, -5, 1),
            Route::Delivered(p) => (Some(p.point), false, 4, 3),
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
        if let Some(supply) = &self.supply {
            supply.validate()?;
            let start = inherited
                .and_then(|s| s.supply.as_ref())
                .map_or(0, LivingRoom::tick);
            if supply.tick() < start || u64::from(supply.tick() - start) > at.turn {
                return Err(invalid.into());
            }
        }
        if inherited.is_some_and(|s| {
            s.project != self.project || s.supply.is_some() != self.supply.is_some()
        }) {
            return Err(invalid.into());
        }
        if inherited.is_none()
            && at.turn == 0
            && (self.player != -2 || self.route != Route::Waiting)
        {
            return Err(invalid.into());
        }
        Ok(())
    }

    fn follows(
        &self,
        earlier: Option<&Self>,
        from: u64,
        to: u64,
        import: Option<u64>,
    ) -> Result<(), String> {
        let bad = "Unreachable bridge history: restore the last verified copy";
        let start = Self::start();
        let last = earlier.unwrap_or(&start);
        let tick = |room: &Room| room.supply.as_ref().map_or(0, LivingRoom::tick);
        let elapsed = tick(self).checked_sub(tick(last)).ok_or(bad)?;
        let moves = (to - from)
            .checked_sub(u64::from(elapsed) + u64::from(import.is_some()))
            .ok_or(bad)?;
        let distance = |a: i8, b: i8| u64::from(a.abs_diff(b));
        let needed = match self.route {
            same if same == last.route => distance(last.player, self.player),
            Route::Diverted(p) | Route::Delivered(p) if last.route == Route::Waiting => {
                let p = p.point;
                let diverted = self.broken;
                let before = if diverted { -2 } else { 1 };
                let after = if diverted { -2 } else { 2 };
                let approach = distance(last.player, before);
                let finish = distance(after, self.player);
                if p.turn <= from || p.turn > to || Some(p.turn) == import {
                    return Err(bad.into());
                }
                let west = p.turn - from - 1 - u64::from(import.is_some_and(|t| t < p.turn));
                let rest = to - p.turn - u64::from(import.is_some_and(|t| t > p.turn));
                let walks = |span: u64, ticks: u64, distance: u64| {
                    span.checked_sub(ticks + distance)
                        .is_some_and(|extra| extra.is_multiple_of(2))
                };
                // At most six supply ticks may sit on either side of this exact event.
                let possible = (0..=u64::from(elapsed)).any(|ticks| {
                    walks(west, ticks, approach) && walks(rest, u64::from(elapsed) - ticks, finish)
                });
                return possible.then_some(()).ok_or_else(|| bad.into());
            }
            _ => return Err(bad.into()),
        };
        if moves < needed || !(moves - needed).is_multiple_of(2) {
            return Err(bad.into());
        }
        Ok(())
    }

    fn observed(&self, fact: &str) -> Result<bool, String> {
        match fact {
            "bridge_intact" => Ok(!self.broken),
            "cart_delivered" => Ok(matches!(self.route, Route::Delivered(_))),
            "depot_full" => self
                .supply
                .as_ref()
                .map(|stock| stock.stock() == 5)
                .ok_or_else(|| "No depot: choose a Supply recording".into()),
            _ => Err("Unrecorded fact: choose an observation this room supports".into()),
        }
    }

    fn can_retire(&self) -> Result<(), String> {
        self.supply.as_ref().map_or(Ok(()), LivingRoom::can_retire)
    }

    fn pending_steps(&self) -> u8 {
        self.supply.as_ref().map_or(0, LivingRoom::pending_steps)
    }

    fn landing(&self) -> Result<(), String> {
        if self.player.abs() < 2 || self.player == self.cart {
            return Err("Landing blocked: cancel and choose a free bank".into());
        }
        Ok(())
    }

    fn effect(&self) -> Option<Accepted> {
        match self.route {
            Route::Waiting => None,
            Route::Diverted(e) | Route::Delivered(e) => Some(e),
        }
    }

    fn advance(&mut self, action: Action, at: Accepted) -> Result<(), String> {
        match action {
            Action::Scene(_) => return Err("Invalid action: use the bridge controls".into()),
            Action::Advance => self
                .supply
                .as_mut()
                .ok_or("No deliveries: open a supply room")?
                .advance()?,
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

// Only this installation can consume a key. Archived sprites never receive this component.
#[derive(Component, Default)]
struct Control(Option<(BranchId, u64)>);

trait Stage: Snapshot<Action = Action> + Send + Sync + Sized + 'static {
    const SCENE: bool;
    fn report(&self, game: &Game<Self>) -> serde_json::Value;
}

impl Stage for Room {
    const SCENE: bool = false;

    fn report(&self, _: &Game<Self>) -> serde_json::Value {
        serde_json::json!(self)
    }
}

const BOUND: &str = "Courier permanently bound: no forks, switching or deletion. Use T to travel.";

#[derive(Resource)]
struct Game<S: Stage = Room> {
    revoked: bool,
    session: Session<S>,
    command: Option<Change<Action>>,
    error: Option<String>,
    bookmark: Option<u64>,
    archive: Option<Record>,
    bindings: std::collections::BTreeMap<String, Binding>,
}

impl<S: Stage> Game<S> {
    fn new(session: Session<S>) -> Self {
        let bookmark = session.active().checkpoints.last().map(|c| c.turn);
        Self {
            revoked: false,
            session,
            command: None,
            error: None,
            bookmark,
            archive: None,
            bindings: Default::default(),
        }
    }

    fn grant(&self) -> Option<(BranchId, u64)> {
        (!self.revoked && self.archive.is_none() && self.session.controlled())
            .then(|| (self.session.active().id, self.session.custody().revision()))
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
        if self.session.custody().bound() {
            return Err(BOUND.into());
        }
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

    #[cfg(test)]
    fn act(&mut self, command: Change<Action>) -> Result<(), String> {
        self.admit(command, None)
    }

    fn admit(
        &mut self,
        command: Change<Action>,
        source: Option<&launch::Source>,
    ) -> Result<(), String> {
        if self.archive.is_some() && !matches!(command, Change::Import(_)) {
            return Err("Read-only recording: close the archive to play".into());
        }
        let reset = !matches!(
            command,
            Change::Play(_) | Change::Decide { .. } | Change::Delete(_)
        );
        self.session
            .commit_if(&self.session.ticket(), command, || {
                source.is_none_or(|s| s.current(true))
            })?;
        self.archive = None;
        if reset {
            self.bookmark = self.session.active().checkpoints.last().map(|c| c.turn);
        }
        Ok(())
    }
}

fn spawn(mut commands: Commands, game: Res<Game>) {
    art::spawn(&mut commands, game.session.head().state.supply.is_some());
}

fn turn(
    mut game: ResMut<Game>,
    effects: Res<PendingEffects>,
    source: Option<Res<launch::Source>>,
    raw: Query<(&ActorId, Option<&ChildOf>)>,
    installed: Res<art::Installation>,
    mut grants: Query<(Option<&ActorId>, &mut Control)>,
    mut actors: Query<(&ActorId, &mut Transform, &mut Visibility)>,
    mut ghosts: Query<(&art::Ghost, &mut Transform, &mut Visibility), Without<ActorId>>,
) {
    if !game.is_changed() || game.revoked {
        return;
    }
    let mut ids: Vec<_> = actors.iter().map(|(id, ..)| id.0.as_str()).collect();
    ids.sort_unstable();
    if raw.iter().count() != 3
        || installed
            .0
            .iter()
            .zip(["bridge", "cart", "player"])
            .any(|(&entity, name)| !matches!(raw.get(entity), Ok((id, None)) if id.0 == name))
        || ids != ["bridge", "cart", "player"]
        || !effects.0.is_empty()
        || !grants
            .single()
            .is_ok_and(|(id, _)| id.is_some_and(|id| id.0 == "player"))
    {
        for (_, mut grant) in &mut grants {
            grant.0 = None;
        }
        art::ghosts(None, &mut ghosts);
        game.archive = None;
        game.command = None;
        game.error =
            Some("Room not settled: clear pending effects and restore the three actors".into());
        return;
    }
    let (_, mut control) = grants.single_mut().expect("one player");
    if let Some(command) = game.command.take() {
        let staged = game.staged();
        let endpoint = staged.unwrap_or(&game.session.head().state);
        let hidden = game.archive.is_some()
            || matches!(
                game.session.custody().phase(),
                Phase::Transit | Phase::Ready
            );
        if control.0 != game.grant()
            || actors.iter().any(|(id, transform, visible)| {
                let (pose, expected) = art::pose(endpoint, &id.0);
                *transform != Transform::from_translation(pose)
                    || *visible != if hidden { Visibility::Hidden } else { expected }
            })
        {
            game.error = Some("Stale actor installation: check the landing again".into());
        } else {
            game.error = game.admit(command, source.as_deref()).err();
        }
    }
    control.0 = game.grant();
    let session = &game.session;
    let staged = game.staged();
    let transit = matches!(session.custody().phase(), Phase::Transit | Phase::Ready);
    for (id, mut transform, mut visible) in &mut actors {
        let (pose, visibility) = art::pose(staged.unwrap_or(&session.head().state), &id.0);
        *transform = Transform::from_translation(pose);
        *visible = if game.archive.is_some() || transit {
            Visibility::Hidden
        } else {
            visibility
        };
    }
    art::ghosts(
        game.archive.and_then(|r| session.inspect(r).ok()),
        &mut ghosts,
    );
}

fn install(app: &mut App, session: Session<Room>) {
    app.insert_resource(Game::new(session))
        .init_resource::<PendingEffects>()
        .add_systems(Startup, spawn)
        .add_systems(Update, (launch::fence::<Room>, turn, art::stock).chain())
        .add_systems(Last, launch::fence::<Room>);
}

fn batch<S: Stage>(app: &mut App, steps: &[String]) -> Result<(), String> {
    for step in std::iter::once("open").chain(steps.iter().map(String::as_str)) {
        let mut game = app.world_mut().resource_mut::<Game<S>>();
        game.error = None;
        game.allow_input(step.split('=').next().unwrap())?;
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
            ("key", key) => {
                let command = game.bindings.get(key).ok_or("Unknown input: use an authored key")?.clone();
                game.bound(key, command)?
            }
            ("depart", n) if !n.is_empty() => Some(game.depart(branch(n)?)?),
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
            (cmd, "") => game.intent(cmd)?,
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
        let controls = world
            .query::<&Control>()
            .iter(world)
            .filter(|c| c.0.is_some())
            .count();
        let game = world.resource::<Game<S>>();
        if let Some(error) = &game.error {
            return Err(error.clone());
        }
        let active = game.session.active();
        let custody = game.session.custody();
        println!(
            "{}",
            serde_json::json!({
                "step":step, "branch":active.id, "name":active.name, "origin":active.origin,
                "turn":game.session.head().turn, "checkpoint":game.bookmark,
                "room":game.session.head().state.report(game), "actors":actors,
                "archive":game.archive, "display":game.display().report(game), "observation":game.session.observation(),
                "phase":custody.phase(), "controlled":game.grant().is_some(), "controls":controls, "holder":custody.holder(),
                "spendable":game.archive.is_none() && game.session.spendable(), "spent":custody.spent_at(),
                "ready":game.session.ready(),
            })
        );
    }
    Ok(())
}
