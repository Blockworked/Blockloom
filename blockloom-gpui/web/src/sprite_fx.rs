//! The two timed 2D sprite effects `set sprite [dial] to` starts: a
//! squash-and-stretch pop and a floating number, stepped on the drawn-frame
//! clock as desktop steps them each rendered frame.

use std::collections::HashMap;

use blockloom_core::{
    project::Actor,
    scene::Visual,
    sprite2d::{FLOAT_SECONDS, POP_SECONDS, float_label, float_state, pop_scale},
};

struct Floater {
    anchor: [f32; 2],
    age: f32,
    label: String,
    tone: i8,
}

#[derive(Default)]
pub struct SpriteFx {
    /// Strength and age of each actor's running pop.
    pops: HashMap<String, (f32, f32)>,
    floaters: Vec<Floater>,
    /// Whether the page last got any floaters, so it hears once when the
    /// last one ends.
    shown: bool,
}

impl SpriteFx {
    /// A new pop replaces one still running, as desktop reinserts it.
    pub fn pop(&mut self, actor: &str, strength: f32) {
        self.pops.insert(actor.to_string(), (strength, 0.));
    }

    /// A number rising from the top of `actor` where it stands now.
    pub fn float(&mut self, actor: &Actor, value: f32) {
        let label = float_label(value);
        if label.is_empty() || self.floaters.len() >= 64 {
            return;
        }
        let place = actor.placement();
        let half = match actor.visual() {
            Some(Visual::Rect { size, .. } | Visual::Image { size, .. }) => size[1] / 2.,
            Some(Visual::Circle { radius, .. }) => *radius,
            Some(Visual::Tilemap { tilemap }) => tilemap.size()[1] / 2.,
            _ => 0.,
        };
        let tall = (place.scale * place.stretch[1]).abs();
        self.floaters.push(Floater {
            anchor: [place.position[0], place.position[1] + half * tall],
            age: 0.,
            label,
            tone: if value < 0. {
                -1
            } else if value > 0. {
                1
            } else {
                0
            },
        });
    }

    pub fn step(&mut self, dt: f32) {
        self.pops.retain(|_, (_, age)| {
            *age += dt;
            *age < POP_SECONDS
        });
        self.floaters.retain_mut(|f| {
            f.age += dt;
            f.age < FLOAT_SECONDS
        });
    }

    /// The scale a running pop multiplies into the actor's drawn size.
    pub fn pop_of(&self, actor: &str) -> Option<[f32; 2]> {
        self.pops
            .get(actor)
            .map(|(strength, age)| pop_scale(*strength, *age))
    }

    /// `[x, y, rise in pixels, alpha, label, tone]` for each floater, an
    /// empty list once when the last ends, and None after.
    pub fn floaters(&mut self) -> Option<String> {
        let any = !self.floaters.is_empty();
        if !any && !std::mem::replace(&mut self.shown, false) {
            return None;
        }
        self.shown = any;
        let list: Vec<_> = self
            .floaters
            .iter()
            .map(|f| {
                let (rise, alpha) = float_state(f.age);
                (f.anchor[0], f.anchor[1], rise, alpha, &f.label, f.tone)
            })
            .collect();
        serde_json::to_string(&list).ok()
    }

    pub fn forget(&mut self, actor: &str) {
        self.pops.remove(actor);
    }
}
