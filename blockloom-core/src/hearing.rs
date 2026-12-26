//! One-shot gameplay hearing. Player and actor decisions share an acoustic
//! path and never read the mix, device state, or caption preferences.

use crate::audibility::{Audibility, RAY_BUDGET, Route, try_hear_in_world};
use crate::sound::max_audible_distance;
use crate::soundscape::{Occlusion, Soundscape};
use crate::vm::{Effect, Event};
use blockloom_schema_derive::Schema;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const MAX_RULES: usize = 128;
pub const MAX_LISTENERS: usize = 512;
pub const MAX_TOTAL_LISTENERS: usize = 2048;
pub const MAX_OCCURRENCES: usize = 32;
pub const MAX_RAYS: u32 = 256;
const MAX_CARDS: usize = 3;
const CAPTION_SECONDS: f32 = 3.0;

/// Which acoustic paths can carry a gameplay cue. Never through a wall.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub enum HearingPath {
    Direct,
    #[default]
    Opening,
}

/// An opt-in mapping for one positional asset. Global voices and loops bypass it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct HearingCue {
    pub sound: String,
    /// The actor whose hearing gates local playback and captions. Empty leaves playback alone.
    pub player: String,
    /// Actors whose message hats and scripts can react, by id or name.
    pub listeners: Vec<String>,
    pub message: String,
    /// In world units. Zero uses the normal positional reach.
    pub radius: f32,
    pub path: HearingPath,
    /// A localization key, falling back to the literal caption.
    pub caption: String,
    pub directional: bool,
    /// Higher priorities get the first ray budget and caption slots.
    pub priority: u8,
    /// Group repeated captions of this rule and direction, with a count.
    pub coalesce: bool,
}

impl HearingCue {
    pub fn normalize(&mut self) {
        self.sound = crate::sound::normalize_sound(&self.sound);
        self.player = self.player.trim().to_owned();
        self.message = self.message.trim().to_owned();
        self.caption = self.caption.trim().to_owned();
        for name in &mut self.listeners {
            *name = name.trim().to_owned();
        }
        if !self.radius.is_finite() || self.radius < 0.0 {
            self.radius = 0.0;
        }
    }
}

/// Check authoring limits before accepting a settings edit or web export.
pub fn validate(cues: &[HearingCue], is_3d: bool) -> Result<(), String> {
    if cues.len() > MAX_RULES {
        return Err(format!(
            "Too many hearing rules: keep up to {MAX_RULES} positional sounds"
        ));
    }
    let mut seen = HashSet::new();
    let mut total = 0;
    for (i, cue) in cues.iter().enumerate() {
        let error = |fix: &str| format!("Invalid hearing rule {}: {fix}", i + 1);
        let sound = cue.sound.trim();
        if sound.is_empty() || sound.len() > 512 || sound.chars().any(char::is_control) {
            return Err(error("choose a sound path up to 512 bytes long"));
        }
        if !seen.insert(sound) {
            return Err(error("use one rule per sound and combine its listeners"));
        }
        if cue.listeners.len() > MAX_LISTENERS {
            return Err(error("keep up to 512 listeners per sound"));
        }
        total += cue.listeners.len();
        if total > MAX_TOTAL_LISTENERS {
            return Err(error("keep up to 2048 listeners across all hearing rules"));
        }
        if [&cue.player, &cue.message, &cue.caption]
            .into_iter()
            .chain(cue.listeners.iter())
            .any(|s| s.len() > 128 || s.chars().any(char::is_control))
        {
            return Err(error(
                "use one line of up to 128 bytes per name, message or caption",
            ));
        }
        if cue.listeners.iter().any(|name| name.trim().is_empty()) {
            return Err(error("fill in or remove empty listener names"));
        }
        if !cue.listeners.is_empty() && cue.message.trim().is_empty() {
            return Err(error("choose the message that listeners receive"));
        }
        if !cue.caption.trim().is_empty() && cue.player.trim().is_empty() {
            return Err(error("choose a player actor to hear this caption"));
        }
        let reach = max_audible_distance(is_3d);
        if !(0.0..=reach).contains(&cue.radius) {
            return Err(error(&format!("set the radius between 0 and {reach}")));
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct HearingPlan {
    rules: HashMap<String, (usize, HearingCue)>,
    is_3d: bool,
    occlusion: Occlusion,
}

impl HearingPlan {
    /// Compile once per scene. A duplicate asset cannot announce the same event twice.
    pub fn new(soundscape: &Soundscape, is_3d: bool) -> Self {
        let mut rules = HashMap::new();
        for (index, row) in soundscape.hearing.iter().enumerate() {
            if !row.sound.trim().is_empty() {
                let mut cue = row.clone();
                cue.normalize();
                rules.entry(cue.sound.clone()).or_insert((index, cue));
            }
        }
        Self {
            rules,
            is_3d,
            occlusion: soundscape.occlusion,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn priority(&self, effect: &Effect) -> Option<u8> {
        match effect {
            Effect::PlaySound {
                sound,
                at: Some(_),
                loop_: false,
                ..
            } => self.rules.get(sound).map(|(_, cue)| cue.priority),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Ear {
    pub actor: String,
    pub position: [f32; 3],
    /// Local +X for 3D direction labels.
    pub right: [f32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Decision {
    Heard(Audibility),
    Blocked,
    OutOfRange,
    Missing,
    Unavailable,
    Budget,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Stats {
    pub occurrences: usize,
    pub skipped: usize,
    pub candidates: usize,
    pub rays_reserved: u32,
    pub accepted: usize,
    pub unevaluated: usize,
}

/// The private caption channel carries no actor identities or positions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caption {
    pub id: u64,
    pub text: String,
    pub priority: u8,
    pub group: Option<usize>,
}

/// Only the current tick's decisions, indexed by the original effect order.
#[derive(Default)]
pub struct HearingFrame {
    next: u64,
    rejected: Vec<bool>,
    pub messages: Vec<Event>,
    pub captions: Vec<Caption>,
    pub stats: Stats,
}

impl HearingFrame {
    /// Discard the tick while keeping occurrence IDs unique across scene changes.
    pub fn clear_tick(&mut self) {
        self.rejected.clear();
        self.messages.clear();
        self.captions.clear();
        self.stats = Stats::default();
    }

    pub fn rejected(&self, index: usize) -> bool {
        self.rejected.get(index).copied().unwrap_or(false)
    }

    /// Run inside the simulation's query scope. Resolve an actor id before a name.
    pub fn listen(
        &mut self,
        plan: &HearingPlan,
        effects: &[Effect],
        active: bool,
        mut locate: impl FnMut(&str) -> Option<Ear>,
        mut translate: impl FnMut(&str) -> String,
        mut trace: impl FnMut(u64, &str, &str, Decision),
    ) {
        self.clear_tick();
        if plan.is_empty() {
            return;
        }
        let mut selected: Vec<(usize, usize, &HearingCue, &str)> = Vec::new();
        for (index, effect) in effects.iter().enumerate() {
            let Effect::PlaySound {
                sound,
                at: Some(at),
                loop_: false,
                ..
            } = effect
            else {
                continue;
            };
            let Some((rule, cue)) = plan.rules.get(sound) else {
                continue;
            };
            // Denied by default, including paused or over-budget occurrences.
            if !cue.player.is_empty() {
                self.rejected.resize(index + 1, false);
                self.rejected[index] = true;
            }
            if !active {
                continue;
            }
            let slot = selected.partition_point(|(_, _, other, _)| other.priority >= cue.priority);
            if slot < MAX_OCCURRENCES {
                selected.insert(slot, (index, *rule, cue, at));
                selected.truncate(MAX_OCCURRENCES);
            }
            self.stats.occurrences += 1;
        }
        self.stats.skipped = self.stats.occurrences - selected.len();

        let mut slots = MAX_LISTENERS;
        for (index, rule, cue, at) in selected {
            self.next += 1;
            let id = self.next;
            let Some(source) = locate(at).filter(|ear| ear.actor == at) else {
                trace(id, at, "", Decision::Missing);
                continue;
            };
            let mut paths = Paths {
                plan,
                cue,
                source: point(source.position, plan.is_3d),
                cache: HashMap::new(),
                stats: &mut self.stats,
            };
            if !cue.player.is_empty() {
                let ear = locate(&cue.player);
                let answer = paths.listen(ear.as_ref());
                trace(id, at, &cue.player, answer);
                if let (Some(ear), Decision::Heard(heard)) = (ear, answer) {
                    self.rejected[index] = false;
                    if !cue.caption.is_empty() {
                        let key = &cue.caption[..cue.caption.floor_char_boundary(128)];
                        let body = translate(key);
                        let mut suffix = String::new();
                        if cue.directional {
                            let right = if plan.is_3d {
                                Vec3::from_array(ear.right)
                            } else {
                                Vec3::X
                            };
                            let pan = right.dot(Vec3::from_array(heard.direction));
                            if pan.abs() > 0.25 {
                                let side = translate(if pan < 0.0 { "Left" } else { "Right" });
                                let side = side.chars().take(48).collect::<String>();
                                suffix = format!(" [{side}]");
                            }
                        }
                        // Opposite directions must stay distinct even after truncation.
                        let mut text: String =
                            body.chars().take(240 - suffix.chars().count()).collect();
                        text.push_str(&suffix);
                        self.captions.push(Caption {
                            id,
                            text,
                            priority: cue.priority,
                            group: cue.coalesce.then_some(rule),
                        });
                    }
                }
            }
            if cue.message.is_empty() {
                continue;
            }
            let mut addressed = HashSet::new();
            let count = cue.listeners.len().min(slots);
            slots -= count;
            paths.stats.unevaluated += cue.listeners.len() - count;
            for name in cue.listeners[..count].iter().filter(|s| !s.is_empty()) {
                let ear = locate(name);
                if let Some(ear) = &ear
                    && !addressed.insert(ear.actor.clone())
                {
                    continue;
                }
                let answer = paths.listen(ear.as_ref());
                trace(id, at, name, answer);
                if let (Some(ear), Decision::Heard(_)) = (ear, answer) {
                    self.messages.push(Event::Heard {
                        actor: ear.actor,
                        message: cue.message.clone(),
                    });
                }
            }
        }
    }
}

fn point(p: [f32; 3], is_3d: bool) -> Vec3 {
    let p = Vec3::from_array(p);
    if is_3d { p } else { p.with_z(0.0) }
}

/// The same observer pose in one occurrence always gets the same result.
struct Paths<'a> {
    plan: &'a HearingPlan,
    cue: &'a HearingCue,
    source: Vec3,
    cache: HashMap<[u32; 3], Decision>,
    stats: &'a mut Stats,
}

impl Paths<'_> {
    fn listen(&mut self, ear: Option<&Ear>) -> Decision {
        self.stats.candidates += 1;
        let Some(ear) = ear else {
            return Decision::Missing;
        };
        let at = point(ear.position, self.plan.is_3d);
        let key = at.to_array().map(f32::to_bits);
        let answer = match self.cache.get(&key) {
            Some(&answer) => answer,
            None => {
                let answer = self.query(at);
                self.cache.insert(key, answer);
                answer
            }
        };
        match answer {
            Decision::Heard(_) => self.stats.accepted += 1,
            Decision::Budget | Decision::Unavailable => self.stats.unevaluated += 1,
            _ => {}
        }
        answer
    }

    fn query(&mut self, at: Vec3) -> Decision {
        if !self.source.is_finite() || !at.is_finite() {
            return Decision::Unavailable;
        }
        let is_3d = self.plan.is_3d;
        let radius = if self.cue.radius > 0.0 {
            self.cue.radius
        } else {
            max_audible_distance(is_3d)
        };
        if self.source.distance_squared(at) > radius * radius {
            return Decision::OutOfRange;
        }
        let mut walls = self.plan.occlusion;
        walls.enabled = true;
        // No leakage through a sealed door, even with mixer occlusion off.
        walls.wall_gain = 0.0;
        if self.cue.path == HearingPath::Direct {
            walls.obstruction = 0.0;
        }
        let reserve = if walls.obstruction > 0.0 {
            RAY_BUDGET
        } else {
            1
        };
        if self.stats.rays_reserved + reserve > MAX_RAYS {
            return Decision::Budget;
        }
        self.stats.rays_reserved += reserve;
        let Some(heard) = try_hear_in_world(self.source.to_array(), at.to_array(), is_3d, &walls)
        else {
            return Decision::Unavailable;
        };
        self.stats.rays_reserved -= reserve - heard.rays;
        match heard.route {
            Route::Through => Decision::Blocked,
            Route::Silent => Decision::OutOfRange,
            _ if heard.path_length > radius || heard.gain <= 0.0 => Decision::OutOfRange,
            _ => Decision::Heard(heard),
        }
    }
}

/// Visible occurrences, including a count only for explicitly grouped repeats.
#[derive(Default)]
pub struct CaptionBoard {
    last: u64,
    rows: Vec<Card>,
    changed: bool,
}

struct Card {
    cue: Caption,
    count: u32,
    left: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CaptionLine {
    pub id: u64,
    pub text: String,
}

impl CaptionBoard {
    /// Reconnect to a fresh authority, whose occurrence IDs may start at one.
    pub fn restart(&mut self) {
        self.clear();
        self.last = 0;
    }

    pub fn clear(&mut self) {
        self.changed |= !self.rows.is_empty();
        self.rows.clear();
    }

    pub fn push(&mut self, mut cue: Caption) {
        if cue.id <= self.last {
            return;
        }
        self.last = cue.id;
        let mut count = 1;
        if cue.group.is_some()
            && let Some(index) = self
                .rows
                .iter()
                .position(|card| card.cue.group == cue.group && card.cue.text == cue.text)
        {
            // Keep the live row's identity but rank the group by its latest occurrence.
            let previous = self.rows.remove(index);
            cue.id = previous.cue.id;
            count = previous.count.saturating_add(1);
        }
        let slot = self
            .rows
            .partition_point(|card| card.cue.priority > cue.priority);
        if slot < MAX_CARDS {
            self.changed = true;
            self.rows.insert(
                slot,
                Card {
                    cue,
                    count,
                    left: CAPTION_SECONDS,
                },
            );
            self.rows.truncate(MAX_CARDS);
        }
    }

    pub fn advance(&mut self, seconds: f32) {
        let before = self.rows.len();
        self.rows.retain_mut(|card| {
            card.left -= seconds.max(0.0);
            card.left > 0.0
        });
        self.changed |= self.rows.len() != before;
    }

    /// Avoid cloning or formatting text again until the visible rows change.
    pub fn take_update(&mut self) -> Option<Vec<CaptionLine>> {
        std::mem::take(&mut self.changed).then(|| self.lines())
    }

    pub fn lines(&self) -> Vec<CaptionLine> {
        self.rows
            .iter()
            .map(|card| CaptionLine {
                id: card.cue.id,
                text: if card.count == 1 {
                    card.cue.text.clone()
                } else {
                    format!("{} ({})", card.cue.text, card.count)
                },
            })
            .collect()
    }
}
