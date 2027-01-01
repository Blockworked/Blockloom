//! What grows where because of what else is there: rules a terrain's scatter
//! and grass layers carry about rocks, logs, paths, water and wind.
//!
//! - Layers run in order, every scatter layer and then every grass layer. A
//!   rule may only look at scatter layers above its own, so nothing ever
//!   waits on itself.
//! - A layer's rules run top to bottom on the chance a spot has. Each sees
//!   what the ones above it left.
//! - Holes, keep-clear masks, slope, altitude and actors' footprints have the
//!   last word, whatever a rule says.
//!
//! [`survey`] measures the ground and the things on it, [`stands`] places
//! layers a patch at a time and says why a spot is empty.

pub mod edit;
pub mod stands;
pub mod survey;
#[cfg(test)]
mod tests;

use super::TerrainSpec;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

pub use edit::EcologyEdit;
pub use stands::{Explanation, Patch, Stands, Step};
pub use survey::{Around, Water};

/// Farthest a rule looks, metres. What an edit changes is never farther off.
pub const MAX_REACH: f32 = 64.0;
pub const MAX_RULES: usize = 16;
pub const MAX_MASKS: usize = 16;

/// What all of a terrain's rules share.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Ecology {
    /// Off grows every layer as if it had no rules, from the same seeds.
    pub enabled: bool,
    /// Degrees the prevailing wind blows towards, clockwise from north, as
    /// the world's wind counts them. It is its own number so that a change
    /// of weather moves no tree.
    pub wind: f32,
    pub masks: Vec<EcologyMask>,
}

impl Default for Ecology {
    fn default() -> Self {
        Self {
            enabled: true,
            wind: 90.0,
            masks: Vec::new(),
        }
    }
}

impl Ecology {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// A painted area rules can ask about by name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct EcologyMask {
    pub name: String,
    /// Its map in the terrain store. Empty is painted nowhere.
    pub map: String,
    /// Nothing at all grows where it is painted, whatever the rules say.
    pub keep_clear: bool,
}

impl Default for EcologyMask {
    fn default() -> Self {
        Self {
            name: "Mask".to_string(),
            map: String::new(),
            keep_clear: false,
        }
    }
}

/// What a rule measures, in metres unless it says otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default, Schema)]
pub enum RuleSource {
    /// From the edge of the nearest thing of a scatter layer above this one.
    /// A `*` at the end of its name matches any ending.
    #[default]
    Layer,
    /// From the edge of the nearest actor with a name, which may end in `*`
    /// too.
    Actor,
    /// From the edge of a corridor: a road, a path or a river.
    Corridor,
    /// From the nearest ground a paint layer covers.
    Paint,
    /// How much of a mask is painted here, 0 to 1.
    Mask,
    /// Inland from the waterline. Negative is out in the water.
    Shore,
    /// Up from the water, or from the terrain's foot where there is none.
    Height,
    /// How far the land upwind shelters a spot, 0 (open) to 1.
    Shelter,
}

impl RuleSource {
    /// Whether it measures to things that stand somewhere.
    pub fn is_things(self) -> bool {
        matches!(
            self,
            RuleSource::Layer | RuleSource::Actor | RuleSource::Corridor
        )
    }

    /// Whether it measures a share and not metres.
    pub fn is_share(self) -> bool {
        matches!(self, RuleSource::Mask | RuleSource::Shelter)
    }
}

/// Which side of a thing counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default, Schema)]
pub enum RuleSide {
    #[default]
    Around,
    /// The side the prevailing wind doesn't reach.
    Lee,
    /// The side it blows onto.
    Windward,
}

/// What a rule does to the chance a spot has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default, Schema)]
pub enum RuleEffect {
    /// Thins everything outside the range. `amount` 1 leaves nothing there.
    #[default]
    Only,
    /// Times `1 + amount` inside the range.
    More,
    /// Thins inside the range. `amount` 1 clears it.
    Less,
    /// Brings the chance up to `amount` of the layer's density inside the
    /// range, whatever clumping, paint and the rules above left of it.
    Grow,
    /// Changes the size alone.
    Resize,
}

/// One relationship: where something is measured to lie in a range, grow
/// more, less or another size.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct EcologyRule {
    pub name: String,
    pub enabled: bool,
    pub source: RuleSource,
    /// The layer, actor, corridor, paint layer or mask it measures, by name.
    /// Shore and Height take a water actor; empty is the first there is.
    pub of: String,
    pub side: RuleSide,
    /// The range it applies to in full.
    pub from: f32,
    pub to: f32,
    /// How softly it ends past the range.
    pub fade: f32,
    pub effect: RuleEffect,
    pub amount: f32,
    /// Size inside the range, times the layer's own.
    pub size: f32,
}

impl Default for EcologyRule {
    fn default() -> Self {
        Self {
            name: "Rule".to_string(),
            enabled: true,
            source: RuleSource::Layer,
            of: String::new(),
            side: RuleSide::Around,
            from: 0.0,
            to: 2.0,
            fade: 2.0,
            effect: RuleEffect::More,
            amount: 1.0,
            size: 1.0,
        }
    }
}

impl EcologyRule {
    pub fn normalize(&mut self) {
        let finite = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        self.name = self.name.trim().to_string();
        self.of = self.of.trim().to_string();
        let (lo, hi) = match self.source {
            RuleSource::Mask | RuleSource::Shelter => (0.0, 1.0),
            RuleSource::Shore => (-MAX_REACH, MAX_REACH),
            RuleSource::Height => (-100_000.0, 100_000.0),
            _ => (0.0, MAX_REACH),
        };
        self.from = finite(self.from, 0.0).clamp(lo, hi);
        self.to = finite(self.to, 2.0).clamp(lo, hi);
        if self.from > self.to {
            std::mem::swap(&mut self.from, &mut self.to);
        }
        let most = match self.source {
            RuleSource::Mask | RuleSource::Shelter => 1.0,
            RuleSource::Height => 100_000.0,
            _ => MAX_REACH - self.to,
        };
        self.fade = finite(self.fade, 2.0).clamp(0.0, most.max(0.0));
        let amount = match self.effect {
            RuleEffect::More => 50.0,
            _ => 1.0,
        };
        self.amount = finite(self.amount, 1.0).clamp(0.0, amount);
        self.size = finite(self.size, 1.0).clamp(0.05, 20.0);
        if !self.source.is_things() {
            self.side = RuleSide::Around;
        }
    }

    /// How fully it applies where it measures `value`, 0 to 1.
    pub fn weight(&self, value: f32) -> f32 {
        let short = if value < self.from {
            self.from - value
        } else if value > self.to {
            value - self.to
        } else {
            return 1.0;
        };
        // Nothing nearer than touching: a range from 0 has no inner fade.
        let touching = self.source.is_things() || self.source == RuleSource::Paint;
        if short >= self.fade || (value < self.from && touching && self.from <= 0.0) {
            return 0.0;
        }
        let t = 1.0 - short / self.fade;
        t * t * (3.0 - 2.0 * t)
    }

    /// Metres from a spot past which nothing can matter to it.
    pub fn reach(&self) -> f32 {
        (self.to + self.fade).min(MAX_REACH)
    }

    /// The chance it leaves of `chance`, where the layer's own density alone
    /// would give `full`.
    pub fn apply(&self, chance: f32, full: f32, weight: f32) -> f32 {
        match self.effect {
            RuleEffect::Only => chance * (1.0 - self.amount * (1.0 - weight)),
            RuleEffect::More => chance * (1.0 + self.amount * weight),
            RuleEffect::Less => chance * (1.0 - self.amount * weight),
            RuleEffect::Grow => chance.max(full * self.amount * weight),
            RuleEffect::Resize => chance,
        }
    }

    pub fn resize(&self, weight: f32) -> f32 {
        1.0 + (self.size - 1.0) * weight
    }

    /// The whole rule in words.
    pub fn says(&self) -> String {
        let m = |v: f32| {
            let text = format!("{v:.2}");
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        let share = |v: f32| format!("{}%", (v * 100.0).round());
        let of = if self.of.is_empty() {
            "the water"
        } else {
            &self.of
        };
        let place = match self.source {
            RuleSource::Mask => format!("where {of} is painted"),
            RuleSource::Shelter => format!(
                "where the land shelters it {} to {}",
                share(self.from),
                share(self.to)
            ),
            RuleSource::Shore => {
                format!("{} to {} m inland from {of}", m(self.from), m(self.to))
            }
            RuleSource::Height => format!("{} to {} m above {of}", m(self.from), m(self.to)),
            _ => {
                let side = match self.side {
                    RuleSide::Around => "of",
                    RuleSide::Lee => "behind",
                    RuleSide::Windward => "on the windy side of",
                };
                if self.from > 0.0 {
                    format!(
                        "{} to {} m from the edge {side} {of}",
                        m(self.from),
                        m(self.to)
                    )
                } else if self.to > 0.0 {
                    format!("within {} m {side} {of}", m(self.to))
                } else {
                    format!("on {of}")
                }
            }
        };
        let fade = if self.fade <= 0.0 {
            String::new()
        } else if self.source.is_share() {
            format!(", fading over {}", share(self.fade))
        } else {
            format!(", fading over {} m", m(self.fade))
        };
        let (does, whole) = match self.effect {
            RuleEffect::Only if self.amount >= 1.0 => ("Grows only", None),
            RuleEffect::Only => (
                "Grows mostly",
                Some(share(1.0 - self.amount) + " elsewhere"),
            ),
            RuleEffect::More => (
                "Grows more",
                Some(format!("{} times", m(1.0 + self.amount))),
            ),
            RuleEffect::Less if self.amount >= 1.0 => ("Nothing", None),
            RuleEffect::Less => ("Grows less", Some(format!("{} gone", share(self.amount)))),
            RuleEffect::Grow => (
                "Grows all the same",
                Some(format!("to {} of its density", share(self.amount))),
            ),
            RuleEffect::Resize => ("Changes size", None),
        };
        let whole = whole.map_or(String::new(), |w| format!(" ({w})"));
        let size = if (self.size - 1.0).abs() < 1e-3 {
            String::new()
        } else {
            format!(", at {} times the size", m(self.size))
        };
        format!("{does} {place}{fade}{whole}{size}")
    }

    /// A ready-made relationship, for the editor's Add menu and samples.
    pub fn preset(preset: RulePreset, of: &str) -> Self {
        let of = of.to_string();
        let rule = |name: &str| Self {
            name: name.to_string(),
            of: of.clone(),
            ..Self::default()
        };
        match preset {
            RulePreset::Shelter => Self {
                side: RuleSide::Lee,
                to: 3.0,
                fade: 3.0,
                effect: RuleEffect::Only,
                amount: 0.95,
                size: 1.25,
                ..rule(&format!("Sheltered behind {of}"))
            },
            RulePreset::Understory => Self {
                from: 0.5,
                to: 4.0,
                fade: 3.0,
                effect: RuleEffect::Only,
                ..rule(&format!("Under {of}"))
            },
            RulePreset::Cluster => Self {
                to: 0.8,
                fade: 1.6,
                effect: RuleEffect::Only,
                amount: 0.95,
                ..rule(&format!("Clustered round {of}"))
            },
            RulePreset::KeepOff => Self {
                to: 0.0,
                fade: 0.3,
                effect: RuleEffect::Less,
                ..rule(&format!("Keep off {of}"))
            },
            RulePreset::Debris => Self {
                source: RuleSource::Height,
                from: 0.5,
                to: 0.8,
                fade: 0.25,
                effect: RuleEffect::Only,
                ..rule("Left by the tide")
            },
            RulePreset::PathEdge => Self {
                source: RuleSource::Paint,
                to: 0.3,
                fade: 3.0,
                effect: RuleEffect::Less,
                size: 0.5,
                ..rule(&format!("Worn down beside {of}"))
            },
            RulePreset::Exposed => Self {
                source: RuleSource::Shelter,
                from: 0.5,
                to: 1.0,
                fade: 0.35,
                effect: RuleEffect::Only,
                of: String::new(),
                ..rule("Out of the wind")
            },
            RulePreset::Painted => Self {
                source: RuleSource::Mask,
                from: 1.0,
                to: 1.0,
                fade: 1.0,
                effect: RuleEffect::Only,
                ..rule(&format!("Where {of} is painted"))
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RulePreset {
    /// Growth in the lee of rocks.
    Shelter,
    /// A layer that lives under another.
    Understory,
    /// Growth round logs and stumps.
    Cluster,
    /// Nothing inside another layer's things.
    KeepOff,
    /// A band of what the sea leaves.
    Debris,
    /// Thinner and shorter beside a path.
    PathEdge,
    /// Gone where the wind has free run.
    Exposed,
    /// Follows a painted mask.
    Painted,
}

impl RulePreset {
    pub const ALL: [RulePreset; 8] = [
        RulePreset::Shelter,
        RulePreset::Understory,
        RulePreset::Cluster,
        RulePreset::KeepOff,
        RulePreset::Debris,
        RulePreset::PathEdge,
        RulePreset::Exposed,
        RulePreset::Painted,
    ];

    /// What it measures, which decides what `of` offers.
    pub fn source(self) -> RuleSource {
        EcologyRule::preset(self, "").source
    }
}

/// A layer by its list and place in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Schema)]
#[serde(tag = "kind")]
pub enum LayerRef {
    Scatter { layer: u32 },
    Grass { layer: u32 },
}

impl TerrainSpec {
    /// Whether any of its layers are placed by rules, patch by patch. A
    /// terrain without any is built as it always was.
    pub fn has_ecology(&self) -> bool {
        !self.ecology.masks.is_empty()
            || self.scatter.iter().any(|l| !l.rules.is_empty())
            || self.grass.iter().any(|l| !l.rules.is_empty())
    }

    pub fn rules_of(&self, layer: LayerRef) -> &[EcologyRule] {
        match layer {
            LayerRef::Scatter { layer } => self.scatter.get(layer as usize).map(|l| &l.rules),
            LayerRef::Grass { layer } => self.grass.get(layer as usize).map(|l| &l.rules),
        }
        .map_or(&[], Vec::as_slice)
    }

    pub fn layer_name(&self, layer: LayerRef) -> &str {
        match layer {
            LayerRef::Scatter { layer } => self.scatter.get(layer as usize).map(|l| &l.name),
            LayerRef::Grass { layer } => self.grass.get(layer as usize).map(|l| &l.name),
        }
        .map_or("", String::as_str)
    }

    /// The scatter layers a rule of `layer` means by `name`: the nearest one
    /// above it, or with a `*` at the end every one above it that starts so.
    /// The refusal says what to do.
    pub fn layers_above(&self, layer: LayerRef, name: &str) -> Result<Vec<usize>, String> {
        let above = match layer {
            LayerRef::Scatter { layer } => (layer as usize).min(self.scatter.len()),
            LayerRef::Grass { .. } => self.scatter.len(),
        };
        let named = |l: &super::scatter::ScatterLayer| survey::matches(name, &l.name);
        let mut found: Vec<usize> = (0..above).filter(|&k| named(&self.scatter[k])).collect();
        if !name.ends_with('*') {
            found.drain(..found.len().saturating_sub(1));
        }
        if !found.is_empty() {
            return Ok(found);
        }
        Err(if self.scatter[above..].iter().any(named) {
            let own = self.layer_name(layer);
            if survey::matches(name, own) {
                format!("{own} can't follow itself: pick a layer above it")
            } else {
                format!("{name} comes after {own}: move {name} above it")
            }
        } else if name.is_empty() {
            "It names no layer: pick one above this layer".to_string()
        } else {
            format!("There is no scatter layer called {name}: pick one above this layer")
        })
    }

    /// Renames a layer, paint layer or mask in every rule that follows it.
    pub fn rename_in_rules(&mut self, source: RuleSource, from: &str, to: &str) {
        let rules = self
            .scatter
            .iter_mut()
            .flat_map(|l| &mut l.rules)
            .chain(self.grass.iter_mut().flat_map(|l| &mut l.rules));
        for rule in rules {
            if rule.source == source && rule.of == from {
                rule.of = to.to_string();
            }
        }
    }
}

pub(super) fn normalize(spec: &mut TerrainSpec) {
    let ecology = &mut spec.ecology;
    ecology.wind = if ecology.wind.is_finite() {
        ecology.wind.rem_euclid(360.0)
    } else {
        90.0
    };
    ecology.masks.truncate(MAX_MASKS);
    for mask in &mut ecology.masks {
        mask.name = mask.name.trim().to_string();
        mask.map = mask.map.trim().to_string();
    }
    let lists = spec
        .scatter
        .iter_mut()
        .map(|l| &mut l.rules)
        .chain(spec.grass.iter_mut().map(|l| &mut l.rules));
    for rules in lists {
        rules.truncate(MAX_RULES);
        for rule in rules {
            rule.normalize();
        }
    }
}
