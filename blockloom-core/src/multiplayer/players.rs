//! Project edits shared by the multiplayer setup panel and the co-op sample.
use super::MultiplayerSettings;
use crate::blocks::{Instruction, InstructionKind as K, Strand};
use crate::components::ActorComponent;
use crate::input::{InputAction, InputConfig};
use crate::physics::{
    ComponentId,
    controller::ControllerProperty,
    motor::{CharacterMotorSpec, MotorOwner},
};
use crate::project::{Actor, Project};
use crate::value::{Op, Value};
use serde::Serialize;

pub const MAX_ACTIONS: usize = 64;
pub const MAX_ACTION_NAME: usize = 64;

/// The action a guest sends for this seat's copy, such as Jump for Jump P2.
pub fn base_action(name: &str, player: u8) -> &str {
    let suffix = format!(" P{}", u16::from(player) + 1);
    if let Some((base, end)) = name.split_at_checked(name.len().saturating_sub(suffix.len()))
        && !base.is_empty()
        && end.eq_ignore_ascii_case(&suffix)
    {
        base
    } else {
        name
    }
}

pub fn is_player_copy(name: &str) -> bool {
    name.rsplit_once(" P")
        .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

/// The wire carries only the guest's own actions by base name.
pub fn check_inputs(input: &InputConfig) -> Result<(), String> {
    let mut count = 0;
    for action in input.actions.iter().filter(|a| a.player == 0) {
        let name = &action.name;
        if name.is_empty() || name.len() > MAX_ACTION_NAME || is_player_copy(name) {
            return Err(format!(
                "Unsupported multiplayer action '{name}': use 1 to {MAX_ACTION_NAME} bytes and reserve endings like P2 for other players"
            ));
        }
        count += 1;
    }
    if count > MAX_ACTIONS {
        return Err(format!(
            "Too many multiplayer actions: keep at most {MAX_ACTIONS} base actions"
        ));
    }
    Ok(())
}

fn copies(input: &InputConfig, seat: u8) -> Result<Vec<InputAction>, String> {
    let mut add = Vec::new();
    for base in input.actions.iter().filter(|a| a.player == 0) {
        let name = format!("{} P{}", base.name, seat + 1);
        if let Some(existing) = input.find(&name) {
            if existing.player != seat || existing.kind != base.kind {
                return Err(format!(
                    "Conflicting action '{name}': rename it or assign the matching type and player"
                ));
            }
        } else if let Some(copy) = input.player_copy(&base.name, seat) {
            add.push(copy);
        }
    }
    Ok(add)
}

fn guest_limit(settings: &MultiplayerSettings, input: &InputConfig) -> Result<u8, String> {
    settings.require_standard_player()?;
    if !settings.enabled {
        return Err("Multiplayer is off: enable LAN multiplayer in Project settings".into());
    }
    settings.validate()?;
    check_inputs(input)?;
    Ok(settings.max_guests as u8)
}

fn owner(actor: &Actor) -> Option<u8> {
    actor
        .components
        .character_motor()
        .filter(|m| m.enabled && m.owner == MotorOwner::Player)
        .map(|m| m.player)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Seat {
    pub player: u8,
    pub motors: Vec<String>,
    pub missing: usize,
}

pub fn seats<'a>(
    settings: &MultiplayerSettings,
    input: &InputConfig,
    motors: impl IntoIterator<Item = (&'a str, CharacterMotorSpec)>,
) -> Result<Vec<Seat>, String> {
    let mut seats = Vec::new();
    for seat in 0..=guest_limit(settings, input)? {
        seats.push(Seat {
            player: seat + 1,
            motors: Vec::new(),
            missing: if seat == 0 {
                0
            } else {
                copies(input, seat)?.len()
            },
        });
    }
    for (name, motor) in motors {
        if motor.enabled
            && motor.owner == MotorOwner::Player
            && let Some(row) = seats.get_mut(usize::from(motor.player))
        {
            row.motors.push(name.to_owned());
        }
    }
    Ok(seats)
}

/// Compute all copies first so a collision leaves the input map untouched.
pub fn add_actions(project: &mut Project) -> Result<usize, String> {
    let mut actions = Vec::new();
    for seat in 1..=guest_limit(&project.multiplayer, &project.settings.input)? {
        actions.extend(copies(&project.settings.input, seat)?);
    }
    let count = actions.len();
    project.settings.input.actions.extend(actions);
    Ok(count)
}

fn control_blocks(actor: &mut Actor, player: u8) {
    let controller = |enabled| K::SetController {
        property: ControllerProperty::Enabled,
        value: Value::number(if enabled { 1. } else { 0. }),
    };
    let show = |visible| K::SetVisible { visible };
    let strand = |x, blocks: Vec<K>| {
        Strand::with_instructions(
            x,
            0,
            blocks.into_iter().map(Instruction::new).collect::<Vec<_>>(),
        )
        .into()
    };
    actor.graph.strands = vec![
        strand(
            0,
            vec![
                K::WhenSceneStarts,
                K::IfElse {
                    condition: Value::op(
                        Op::from_name("PlayerConnected"),
                        vec![Value::number(player.into())],
                    ),
                    then_body: [controller(true), show(true)]
                        .into_iter()
                        .map(Instruction::new)
                        .collect(),
                    else_body: [show(false), controller(false)]
                        .into_iter()
                        .map(Instruction::new)
                        .collect(),
                },
            ],
        ),
        strand(
            320,
            vec![
                K::WhenPlayerJoins {
                    player: player.to_string(),
                },
                controller(true),
                show(true),
            ],
        ),
        strand(
            640,
            vec![
                K::WhenPlayerLeaves {
                    player: player.to_string(),
                },
                show(false),
                controller(false),
            ],
        ),
    ];
}

/// Give a fresh actor a look and motion, leaving scripts, identity and camera with the host.
pub(crate) fn guest_actor(host: &Actor, seat: u8) -> Result<Actor, String> {
    let Some(mut look) = host.components.visual().cloned() else {
        return Err("Player 1 has no appearance: add a look or create the guest manually".into());
    };
    let mut controller = host
        .components
        .character_controller()
        .cloned()
        .filter(|c| c.enabled)
        .ok_or("Missing controller: enable Player 1's character controller")?;
    let mut motor = host
        .components
        .character_motor()
        .cloned()
        .ok_or("No player motor: apply a player preset first")?;
    let colors = [
        "#FFD166", "#06D6A0", "#EF476F", "#B799FF", "#32B6FF", "#FC995A",
    ];
    look.set_color(colors[(usize::from(seat) - 1) % colors.len()].into());
    let mut actor = Actor::new(format!("Player {}", seat + 1), look);
    let mut placement = host.components.placement();
    let side = if seat.is_multiple_of(2) { -1. } else { 1. };
    placement.position[0] += side * 3.5 * controller.radius * f32::from(seat.div_ceil(2));
    actor.components.set_placement(placement);
    controller.id = ComponentId::generate();
    motor.id = ComponentId::generate();
    motor.player = seat;
    actor
        .components
        .insert(ActorComponent::CharacterController { controller });
    actor
        .components
        .insert(ActorComponent::CharacterMotor { motor });
    Ok(actor)
}

pub fn add_player(project: &mut Project, player: u8) -> Result<String, String> {
    let limit = guest_limit(&project.multiplayer, &project.settings.input)?;
    if !(2..=limit + 1).contains(&player) {
        return Err(format!(
            "Unavailable player: choose Player 2 through {}",
            limit + 1
        ));
    }
    let seat = player - 1;
    if project.actors.iter().any(|a| {
        a.components
            .character_motor()
            .is_some_and(|m| m.player == seat && m.owner == MotorOwner::Player)
    }) {
        return Err(format!(
            "Player {player} already has a motor: edit that actor or choose an unused player"
        ));
    }
    let mut sources = project.actors.iter().filter(|a| owner(a) == Some(0));
    let host = sources
        .next()
        .ok_or("No Player 1 motor: apply a player preset in this scene first")?;
    if sources.next().is_some() {
        return Err(
            "Several Player 1 motors: assign one actor to Player 1 before adding guests".into(),
        );
    }
    let actions = copies(&project.settings.input, seat)?;
    let mut actor = guest_actor(host, seat)?;
    control_blocks(&mut actor, player);
    let id = project.active_scene_mut().add_actor(actor);
    if let Some(issue) = project
        .active_scene()
        .physics_issues(&project.physics.materials)
        .into_iter()
        .find(|issue| issue.is_error() && issue.actor.as_deref() == Some(&id))
    {
        project.active_scene_mut().actors.pop();
        return Err(format!("Cannot add Player {player}: {}", issue.message));
    }
    project.settings.input.actions.extend(actions);
    project.physics.stamp();
    Ok(id)
}
