//! Sheet playback uses the same cursor, loop and marker rules as desktop.
use blockloom_core::{
    animation::AnimationClip,
    project::Actor,
    vm::{Event, Vm},
};

#[derive(Default)]
pub(super) struct Player {
    elapsed: f32,
    last: Option<u64>,
    pub frame: usize,
    pub speed: f32,
    pub name: String,
}

impl Player {
    pub fn clip(actor: &Actor) -> Option<&AnimationClip> {
        actor.components.animation()?.clips.first().filter(|c| {
            c.sheet
                .as_ref()
                .is_some_and(|s| (1..=128).contains(&s.count))
                && c.markers.len() <= 128
                && !c.is_timed()
        })
    }

    pub fn start(clip: &AnimationClip, speed: f32) -> Self {
        Self {
            name: clip.name.clone(),
            speed: speed.clamp(0., 16.),
            ..Default::default()
        }
    }

    pub fn advance(&mut self, actor: &Actor, vm: &mut Vm, dt: f32) {
        if self.speed <= 0. {
            return;
        }
        let Some(clip) = Self::clip(actor) else {
            return;
        };
        self.elapsed += dt * self.speed;
        let cursor = clip.cursor(self.elapsed);
        self.frame = cursor.frame;
        for marker in clip.markers_reached(self.last, cursor) {
            vm.fire(Event::AnimationMarker {
                actor: actor.id.clone(),
                marker: marker.into(),
            });
        }
        self.last = Some(cursor.step);
        if cursor.done {
            self.speed = 0.;
            vm.fire(Event::AnimationEnded {
                actor: actor.id.clone(),
                clip: self.name.clone(),
            });
        }
    }
}
