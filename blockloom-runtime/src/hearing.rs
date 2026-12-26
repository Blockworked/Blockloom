//! Evaluate cues once on the authority. Only the local player's caption
//! channel crosses to its drawing world, outside the LAN effects stream.

use crate::engine::{ActorId, Engine, PendingEffects};
use crate::simulation::{SimStep, is_authority};
use bevy::a11y::AccessibilityNode;
use bevy::prelude::*;
use blockloom_core::hearing::{
    Caption, CaptionBoard, Ear, HearingFrame, HearingPlan, MAX_OCCURRENCES,
};
use blockloom_core::vm::Effect;
use blockloom_ui::accesskit::{Live, Node as StatusNode, Role};

#[derive(Default, Resource)]
pub(crate) struct Hearing {
    plan: HearingPlan,
    frame: HearingFrame,
    board: CaptionBoard,
    opening: Vec<Effect>,
    switching: bool,
}

impl Hearing {
    fn reset(&mut self, engine: &Engine) {
        let world = &engine.project.world;
        self.plan = HearingPlan::new(&world.soundscape, world.mode.is_3d());
        self.frame.clear_tick();
        if !std::mem::take(&mut self.switching) || !engine.running || engine.authority {
            self.board.restart();
        }
        self.opening.clear();
    }

    /// A fast server can send the incoming scene's first cue before this client's rebuild.
    pub(crate) fn switching(&mut self) {
        self.board.clear();
        self.switching = true;
    }

    pub(crate) fn rejected(&self, index: usize) -> bool {
        self.frame.rejected(index)
    }

    pub(crate) fn receive(&mut self, captions: Vec<Caption>) {
        for cue in captions {
            self.board.push(cue);
        }
    }

    /// Filter the integrated client's copy after LAN capture, preserving effect order.
    pub(crate) fn for_owner(&mut self, effects: &mut Vec<Effect>) -> Vec<Caption> {
        if !self.plan.is_empty() {
            let mut index = 0;
            effects.retain(|_| {
                let keep = !self.rejected(index);
                index += 1;
                keep
            });
        }
        std::mem::take(&mut self.frame.captions)
    }
}

pub(crate) fn register_simulation(app: &mut App) {
    let mut hearing = Hearing::default();
    hearing.reset(app.world().non_send::<Engine>());
    app.insert_resource(hearing)
        .add_systems(Update, reset.after(crate::world::rebuild_world))
        .add_systems(
            FixedUpdate,
            listen
                .after(SimStep::Lifetimes)
                .before(SimStep::Common)
                .in_set(crate::world::SimulationSet)
                .run_if(is_authority),
        );
}

fn reset(
    mut rebuilt: MessageReader<crate::module::WorldRebuilt>,
    engine: NonSend<Engine>,
    mut hearing: ResMut<Hearing>,
) {
    if rebuilt.read().count() != 0 {
        hearing.reset(&engine);
    }
}

fn locate(
    engine: &Engine,
    transforms: &Query<&Transform, With<ActorId>>,
    name: &str,
) -> Option<Ear> {
    let actor = if engine.entities.contains_key(name) {
        name.to_string()
    } else {
        engine.first_named(name, "")?
    };
    let t = transforms.get(*engine.entities.get(&actor)?).ok()?;
    Some(Ear {
        actor,
        position: t.translation.to_array(),
        right: t.right().to_array(),
    })
}

fn listen(
    mut engine: NonSendMut<Engine>,
    mut hearing: ResMut<Hearing>,
    mut effects: ResMut<PendingEffects>,
    transforms: Query<&Transform, With<ActorId>>,
    queries: crate::queries::PhysicsAccess,
    outgoing: Option<Res<crate::server::Outgoing>>,
) {
    let Hearing {
        plan,
        frame,
        board,
        opening,
        ..
    } = &mut *hearing;
    if plan.is_empty() {
        return;
    }
    let stopped = effects.0.iter().any(|e| matches!(e, Effect::Stopped));
    let active = engine.running && !engine.paused && !engine.rebuild && !stopped;
    if !active {
        opening.clear();
        if !engine.running || stopped || engine.rebuild {
            board.clear();
        }
    } else if engine.contact_ticks == 0 {
        // Before the first Rapier writeback, an empty world looks like an open door.
        defer_opening(plan, opening, &mut effects.0);
    } else if !opening.is_empty() {
        effects.0.splice(..0, opening.drain(..));
    }
    let tick = engine.contact_ticks;
    queries.scope(tick, || {
        frame.listen(
            plan,
            &effects.0,
            active,
            |name| locate(&engine, &transforms, name),
            |key| engine.project.localization.text(key, &engine.language),
            |id, source, observer, answer| {
                tracing::debug!(target: "blockloom::hearing", tick, id, source, observer, ?answer);
            },
        );
    });
    if frame.stats.occurrences != 0 {
        tracing::debug!(target: "blockloom::hearing", tick, counts = ?frame.stats);
    }
    for event in frame.messages.drain(..) {
        engine.fire(event);
    }
    // A server hands its accepted captions to send_tick instead.
    if outgoing.is_none() {
        for caption in frame.captions.drain(..) {
            board.push(caption);
        }
    }
}

/// Hold only opted-in startup cues for one physics step. Later controls in
/// the same tick apply to the held request as well as any live voices.
fn defer_opening(plan: &HearingPlan, opening: &mut Vec<Effect>, effects: &mut Vec<Effect>) {
    effects.retain(|effect| {
        if let Some(priority) = plan.priority(effect) {
            if opening.len() == MAX_OCCURRENCES {
                // Drop the latest, least important cue, keeping the play order intact.
                let victim = opening
                    .iter()
                    .enumerate()
                    .rev()
                    .filter_map(|(i, e)| plan.priority(e).map(|p| (i, p)))
                    .min_by_key(|(_, p)| *p);
                let Some((i, _)) = victim.filter(|(_, p)| *p < priority) else {
                    return false;
                };
                opening.remove(i);
            }
            opening.push(effect.clone());
            return false;
        }
        opening.retain_mut(|held| {
            let Effect::PlaySound {
                sound,
                at: Some(at),
                volume,
                pitch,
                ..
            } = held
            else {
                return false;
            };
            match effect {
                Effect::StopSound { sound: s, .. } if s.is_empty() || s == sound => return false,
                Effect::StopEmitterSound { actor, sound: s }
                    if actor == at && (s.is_empty() || s == sound) =>
                {
                    return false;
                }
                Effect::RetuneEmitterSound {
                    actor,
                    sound: s,
                    volume: v,
                    pitch: p,
                } if actor == at && (s.is_empty() || s == sound) => {
                    *volume = *v;
                    *pitch = *p;
                }
                Effect::SetSoundVolume {
                    sound: s,
                    volume: v,
                    ..
                } if s == sound => *volume = *v,
                Effect::SetSoundPitch {
                    sound: s, pitch: p, ..
                } if s == sound => *pitch = *p,
                _ => {}
            }
            true
        });
        true
    });
}

#[derive(Resource)]
struct CaptionsEnabled(bool);

pub(crate) fn register_presentation(app: &mut App) {
    let enabled = std::env::var("BLOCKLOOM_CAPTIONS").as_deref() != Ok("0");
    app.insert_resource(CaptionsEnabled(enabled))
        .add_systems(Update, display.after(reset));
}

#[derive(Component)]
struct CaptionRow(u64);

#[derive(Default)]
struct DisplayState {
    parent: Option<Entity>,
    font: Option<Handle<Font>>,
    text_scale: f32,
}

/// A new live status belongs to an occurrence, even when the words repeat.
fn status(text: &str) -> AccessibilityNode {
    let mut node = StatusNode::new(Role::Status);
    node.set_label(text.to_owned());
    node.set_live(Live::Polite);
    node.set_live_atomic();
    AccessibilityNode::from(node)
}

fn display(
    mut commands: Commands,
    mut hearing: ResMut<Hearing>,
    engine: NonSend<Engine>,
    time: Res<Time>,
    enabled: Res<CaptionsEnabled>,
    mut display: Local<DisplayState>,
    mut fonts: ResMut<Assets<Font>>,
    manager: Res<crate::ui::UiManager>,
    mut labels: Query<(
        &ChildOf,
        &CaptionRow,
        &mut Text,
        &mut AccessibilityNode,
        &mut TextFont,
    )>,
) {
    if !enabled.0 || !engine.running || engine.rebuild {
        hearing.board.clear();
    } else if !engine.paused {
        hearing.board.advance(time.delta_secs());
    }
    let scale = manager.text_scale();
    if display.text_scale != scale {
        display.text_scale = scale;
        for (_, _, _, _, mut font) in &mut labels {
            font.font_size = FontSize::Px(18.0 * scale);
        }
    }
    let Some(lines) = hearing.board.take_update() else {
        return;
    };
    if lines.is_empty() {
        if let Some(parent) = display.parent.take() {
            commands.entity(parent).try_despawn();
        }
        return;
    }
    let parent = *display.parent.get_or_insert_with(|| {
        commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent(7.5),
                    bottom: Val::Percent(8.0),
                    width: Val::Percent(85.0),
                    // Keep the highest-priority row on screen in a short viewport.
                    flex_direction: FlexDirection::ColumnReverse,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(4.0),
                    ..default()
                },
                GlobalZIndex(45),
                bevy::picking::Pickable::IGNORE,
            ))
            .id()
    });
    let font = display
        .font
        .get_or_insert_with(|| {
            let bytes = include_bytes!("../../res/fonts/AtkinsonHyperlegibleNext-SemiBold.ttf");
            fonts.add(Font::from_bytes(bytes.to_vec()))
        })
        .clone();
    let mut children = Vec::new();
    for line in &lines {
        if let Some((child, _, mut text, mut node, _)) =
            labels.iter_mut().find(|(_, row, ..)| row.0 == line.id)
        {
            if text.0 != line.text {
                text.0.clone_from(&line.text);
                *node = status(&line.text);
            }
            children.push(child.parent());
        } else {
            // Bevy measures text without padding. Give the background its own box.
            let row = commands
                .spawn((
                    bevy::picking::Pickable::IGNORE,
                    Node {
                        padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                        border_radius: BorderRadius::all(Val::Px(4.0)),
                        max_width: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba_u8(29, 30, 32, 238)),
                ))
                .id();
            commands.spawn((
                ChildOf(row),
                CaptionRow(line.id),
                bevy::picking::Pickable::IGNORE,
                Text::new(&line.text),
                TextLayout::new(Justify::Center, bevy::text::LineBreak::WordOrCharacter),
                TextFont::from_font_size(FontSize::Px(18.0 * scale)).with_font(font.clone()),
                TextColor(Color::WHITE),
                status(&line.text),
            ));
            children.push(row);
        }
    }
    commands.entity(parent).replace_children(&children);
    for (child, ..) in &labels {
        if !children.contains(&child.parent()) {
            commands.entity(child.parent()).try_despawn();
        }
    }
}

#[cfg(test)]
mod tests;
