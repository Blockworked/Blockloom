//! What blocks do to planets while playing. The game's own world makes each
//! change, numbers it, keeps it for the save and tells every other world,
//! which lays the same changes in the same order.

use super::{Live, News, Planets, outlook::Outlook};
use crate::bridge;
use crate::engine::{Engine, PendingEffects};
use crate::simulation::SimStep;
use crate::verbs::calls;
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use bevy_rapier3d::rapier::math::Pose;
use blockloom_core::planet::Edit;
use blockloom_core::planet::kernel::Ground;
use blockloom_core::planet::kernel::doc::{Act, Dig, Stroke};
use blockloom_core::planet::kernel::edit::MOST_EDITS;
use blockloom_core::vm::Effect;
use blockloom_protocol::RuntimeMessage;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// Fixed steps a change waits for more before the save is written.
const WRITE_EVERY: u32 = 30;
/// A dig may be off a site's own ground by this much and still reach it.
const REACH: f64 = 2.0;

pub(super) fn register(app: &mut App) {
    app.add_systems(
        FixedUpdate,
        (
            change
                .run_if(|engine: NonSend<Engine>| engine.authority)
                .after(SimStep::Verbs)
                .before(SimStep::Lifetimes),
            look.after(SimStep::Verbs).before(SimStep::Lifetimes),
            unbury
                .run_if(|engine: NonSend<Engine>| engine.authority)
                .after(change)
                .before(SimStep::Lifetimes),
        )
            .in_set(crate::world::SimulationSet),
    )
    .add_systems(
        FixedUpdate,
        keep.run_if(|engine: NonSend<Engine>| engine.authority)
            .in_set(SimStep::ClearEffects),
    );
}

fn complain(actor: &str, message: impl Into<String>) {
    bridge::send(&RuntimeMessage::Error {
        actor: actor.to_string(),
        message: message.into(),
    });
}

fn numbers<const N: usize>(args: &[Value]) -> Option<[f64; N]> {
    let mut out = [0.0; N];
    for (k, v) in out.iter_mut().enumerate() {
        *v = args.get(k)?.as_f64().filter(|v| v.is_finite())?;
    }
    Some(out)
}

/// A dig or fill at a place of the scene.
pub fn dig(live: &Live, at: Vec3, size: f64, fill: bool) -> Result<Edit, String> {
    let local = live.local(at);
    let (site, [east, up, north]) = (live.ground.volumes.iter())
        .filter(|v| v.holds(local, size * 0.5))
        .map(|v| (v, v.local(local)))
        .find(|(v, [_, up, _])| {
            let inside = v.reaches(local, size * 0.5 + REACH);
            inside && up.is_finite()
        })
        .ok_or_else(|| {
            format!(
                "There is no dig site of {} there: put one in Planets where the game digs",
                live.authored.name
            )
        })?;
    Ok(Edit::Dig {
        site: site.id.clone(),
        dig: Dig {
            id: live.edits.next(&live.authored),
            fill,
            from: [east, up, north],
            to: [east, up, north],
            size,
        },
    })
}

/// A soft round hill, or a hollow.
pub fn raise(live: &Live, at: Vec3, metres: f64, size: f64) -> Result<Edit, String> {
    let way = (live.local(at).try_normalize()).ok_or("That is the middle of the planet")?;
    Ok(Edit::Stroke(Stroke {
        id: live.edits.next(&live.authored),
        act: Act::Raise,
        size,
        amount: metres,
        along: vec![way.to_array()],
    }))
}

impl Planets {
    /// Makes one change here and has everybody else told.
    pub fn make(&mut self, body: &str, edit: Edit) -> Result<(), String> {
        let live = (self.all.iter().find(|p| p.body == body))
            .ok_or_else(|| format!("no planet {body} in this scene"))?;
        let from = live.edits.all.len();
        if from >= MOST_EDITS {
            return Err(format!(
                "{} has been changed {MOST_EDITS} times, which is the most it keeps",
                live.authored.name
            ));
        }
        let news = News {
            body: body.into(),
            from,
            edits: vec![edit],
        };
        self.take(&news)?;
        self.news.push(news);
        self.unsaved.get_or_insert(0);
        Ok(())
    }
}

fn change(mut planets: ResMut<Planets>, effects: Res<PendingEffects>, engine: NonSend<Engine>) {
    if !engine.running || engine.paused || planets.all.is_empty() {
        return;
    }
    let mut asked: Vec<(String, Result<(String, Edit), String>)> = Vec::new();
    for (actor, args) in calls(&effects, "planet_dig") {
        let fill = args.first().is_some_and(|a| a.as_str() == Some("fill"));
        let Some([size, x, y, z]) = numbers(args.get(1..).unwrap_or_default()) else {
            continue;
        };
        let at = bevy::math::DVec3::new(x, y, z).as_vec3();
        let edit = (planets.nearest(at))
            .ok_or_else(|| "There is no planet here to dig in".to_string())
            .and_then(|(live, _)| {
                Ok((
                    live.body.clone(),
                    dig(live, at, size.clamp(0.5, 40.0), fill)?,
                ))
            });
        asked.push((actor.into(), edit));
    }
    for (actor, args) in calls(&effects, "planet_raise") {
        let Some([x, y, z, metres, size]) = numbers(args) else {
            continue;
        };
        let at = bevy::math::DVec3::new(x, y, z).as_vec3();
        let edit = (planets.nearest(at))
            .ok_or_else(|| "There is no planet here".to_string())
            .and_then(|(live, _)| {
                let most = live.ground.radius() * 0.1;
                let (metres, size) = (metres.clamp(-most, most), size.clamp(1.0, most * 4.0));
                Ok((live.body.clone(), raise(live, at, metres, size)?))
            });
        asked.push((actor.into(), edit));
    }
    for (actor, edit) in asked {
        if let Err(why) = edit.and_then(|(body, edit)| planets.make(&body, edit)) {
            complain(&actor, why);
        }
    }
}

/// Lifts whoever stood on the ground when it rose over their feet: under a
/// raise, and where a run begins on ground that was raised in an earlier one.
fn unbury(
    planets: Res<Planets>,
    engine: NonSend<Engine>,
    mut effects: ResMut<PendingEffects>,
    mut seen: Local<(u64, HashMap<String, Arc<Ground>>)>,
    actors: Query<(&Transform, Option<&rp::RigidBody>, Option<&Children>)>,
    colliders: Query<&rp::Collider>,
) {
    if !engine.running {
        seen.1.clear();
        return;
    }
    if seen.0 != engine.document {
        *seen = (engine.document, HashMap::new());
    }
    for live in planets.here() {
        let was = match seen.1.get(&live.body) {
            Some(was) if Arc::ptr_eq(was, &live.ground) => continue,
            Some(was) => was.clone(),
            None if live.edits.all.is_empty() => live.ground.clone(),
            None => Arc::new(live.ground.edited(live.authored.clone())),
        };
        seen.1.insert(live.body.clone(), live.ground.clone());
        if Arc::ptr_eq(&was, &live.ground) {
            continue;
        }
        for (id, entity) in &engine.entities {
            let Ok((at, body, children)) = actors.get(*entity) else {
                continue;
            };
            let moves = body == Some(&rp::RigidBody::Dynamic)
                || blockloom_core::physics::controller::spec_of(id).is_some();
            if !moves || engine.actor(id).is_none_or(|a| a.parent().is_some()) {
                continue;
            }
            let local = live.local(at.translation);
            let Some(way) = local.try_normalize() else {
                continue;
            };
            let (old, new) = (was.height(way), live.ground.height(way));
            if new <= old {
                continue;
            }
            let Some(collider) = (std::iter::once(*entity))
                .chain(children.into_iter().flatten().copied())
                .find_map(|e| colliders.get(e).ok())
            else {
                continue;
            };
            let up = live.frame.turn.mul_vec3(way).as_vec3();
            let level = Quat::from_rotation_arc(up, Vec3::Y) * at.rotation;
            let shape = (collider.raw).compute_aabb(&Pose::from_parts(Vec3::ZERO, level));
            let foot = local.length() + f64::from(shape.mins.y);
            // Who was further in than it can sink stood in a dig site or a
            // cellar, and stays there.
            if foot + 0.2 < live.ground.radius() + old || foot >= live.ground.radius() + new {
                continue;
            }
            let lift = live.ground.radius() + new - foot + 0.02;
            effects.0.push(Effect::GoTo {
                actor: id.clone(),
                position: (at.translation + up * lift as f32).to_array(),
            });
        }
    }
}

/// The view goes out and back wherever it is drawn.
fn look(effects: Res<PendingEffects>, outlook: Option<ResMut<Outlook>>, engine: NonSend<Engine>) {
    let Some(mut outlook) = outlook.filter(|_| engine.running) else {
        return;
    };
    for (_, args) in calls(&effects, "planet_view") {
        let out = args
            .first()
            .is_some_and(|a| a.as_str().is_some_and(|s| s.starts_with("out")));
        outlook.to = f32::from(out);
        if let Some([seconds]) = numbers(args.get(1..).unwrap_or_default()) {
            outlook.seconds = (seconds as f32).clamp(0.1, 600.0);
        }
    }
}

/// Puts what was changed in the run's save, a moment after the last change.
fn keep(mut planets: ResMut<Planets>, mut engine: NonSendMut<Engine>) {
    let Some(waited) = planets.unsaved else {
        return;
    };
    if waited < WRITE_EVERY {
        planets.unsaved = Some(waited + 1);
        return;
    }
    save(&mut planets, &mut engine);
}

/// Writes what was changed since the last time, if anything was.
pub(super) fn save(planets: &mut Planets, engine: &mut Engine) {
    if planets.unsaved.take().is_none() {
        return;
    }
    let mut write = false;
    for live in &planets.all {
        if live.saves && !live.edits.all.is_empty() {
            (engine.save_data.planets).insert(live.body.clone(), live.edits.clone());
            write = true;
        }
    }
    if write && let Err(why) = crate::world::persist_save_data(engine) {
        complain("", format!("The ground couldn't be saved: {why}"));
    }
}
