//! The Trail component's ghosts: a faded copy of a 2D actor stamped where it
//! stands on the trail's interval, fading from half to nothing over its
//! life, as desktop's `snapshot_trails` and `step_ghosts` do.

use std::collections::HashMap;

use blockloom_core::components::ActorComponent;

/// Desktop's cap on particles and ghosts together; the web player counts
/// ghosts alone, since its particles are capped per emitter.
const MAX_GHOSTS: usize = 1024;

struct Ghost {
    of: String,
    /// x, y, z, rotation about z, scale, stretch x and y.
    place: [f32; 7],
    sprite: Option<usize>,
    clip: Option<usize>,
    color: String,
    age: f32,
    life: f32,
}

/// One actor as the frame draws it, for a snapshot.
pub struct Drawn<'a> {
    pub id: &'a str,
    pub components: &'a [&'a ActorComponent],
    pub sprite: Option<usize>,
    pub clip: Option<usize>,
}

#[derive(Default)]
pub struct Trails {
    /// Each trailed actor's time since its last ghost and whether its
    /// trail is on.
    state: HashMap<String, (f32, bool)>,
    ghosts: Vec<Ghost>,
    /// Whether the page last got any ghosts, so it hears once when the last
    /// one fades.
    shown: bool,
}

impl Trails {
    /// `set trail` turns the actor's trail on or off and restarts its
    /// interval, as desktop does.
    pub fn set_enabled(&mut self, actor: &str, enabled: bool) {
        self.state.insert(actor.to_string(), (0., enabled));
    }

    /// A new scene drops every ghost and trail state, as desktop despawns
    /// them with the scene's entities.
    pub fn clear(&mut self) {
        self.state.clear();
        self.ghosts.clear();
    }

    pub fn forget(&mut self, actor: &str) {
        self.state.remove(actor);
    }

    /// Ages the ghosts, then stamps a new one of each trailed actor whose
    /// interval has passed. Nothing moves while the game is paused.
    pub fn step<'a>(&mut self, dt: f32, paused: bool, actors: impl Iterator<Item = Drawn<'a>>) {
        if paused {
            return;
        }
        self.ghosts.retain_mut(|g| {
            g.age += dt;
            g.age < g.life
        });
        for actor in actors {
            let mut spec = None;
            let mut place = None;
            for c in actor.components {
                match c {
                    ActorComponent::Trail { trail } => spec = Some(trail.clone()),
                    ActorComponent::Place { placement } => place = Some(*placement),
                    _ => {}
                }
            }
            let (Some(mut spec), Some(place)) = (spec, place) else {
                continue;
            };
            spec.normalize();
            let (timer, enabled) = self
                .state
                .entry(actor.id.to_string())
                .or_insert((0., true));
            if !*enabled {
                continue;
            }
            *timer += dt;
            if *timer < spec.interval {
                continue;
            }
            *timer = 0.;
            if self.ghosts.len() >= MAX_GHOSTS {
                break;
            }
            self.ghosts.push(Ghost {
                of: actor.id.to_string(),
                place: [
                    place.position[0],
                    place.position[1],
                    place.position[2],
                    place.rotation[2],
                    place.scale,
                    place.stretch[0],
                    place.stretch[1],
                ],
                sprite: actor.sprite,
                clip: actor.clip,
                color: spec.color,
                age: 0.,
                life: spec.life,
            });
        }
    }

    /// The live ghosts as `[actor, x, y, z, rotation, scale, stretch x,
    /// stretch y, frame or -1, clip or -1, alpha, color]`: one `[]` after the
    /// last fades, then None.
    pub fn snapshot(&mut self) -> Option<String> {
        if self.ghosts.is_empty() {
            return std::mem::take(&mut self.shown).then(|| "[]".into());
        }
        self.shown = true;
        let list: Vec<_> = self
            .ghosts
            .iter()
            .map(|g| {
                // A tuple keeps f32s at their shortest, where json! widens them.
                let index = |v: Option<usize>| v.map_or(-1, |v| v as i64);
                let [x, y, z, angle, scale, sx, sy] = g.place;
                (
                    &g.of,
                    x,
                    y,
                    z,
                    angle,
                    scale,
                    sx,
                    sy,
                    index(g.sprite),
                    index(g.clip),
                    0.5 * (1. - (g.age / g.life).clamp(0., 1.)),
                    &g.color,
                )
            })
            .collect();
        serde_json::to_string(&list).ok()
    }
}
