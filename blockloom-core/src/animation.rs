//! Tweens, sprite flipbooks and the animation player.
//!
//! Shared by both dimensions; Phase 6's 2D stack builds on it. Pieces:
//!
//! - [`TweenEasing`]: how a tween gets from here to there. `Glide` and the
//!   `tween ...` blocks all run through [`TweenEasing::apply`], so the VM,
//!   compiled logic and scripts agree on what "ease out" means.
//! - [`AnimationClip`]: a flipbook - image files or a sheet range, played at
//!   `fps` with optional per-frame durations, in a [`LoopMode`], with frame
//!   markers. [`AnimationClip::cursor`] counts steps so markers fire once
//!   per frame shown, however long the tick.
//! - [`AnimationState`]: the player's state machine. Transitions fire on the
//!   clip ending, a marker, a trigger or a variable, with a crossfade, and a
//!   state can hand its clip's motion to the actor (root motion).
//! - [`AnimationSpec::rig`] names a 2D skeleton (see [`crate::rig2d`]) the
//!   clips drive instead of swapping frames.

use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

/// How a tween eases from 0 to 1. Travels as its name, which is what the
/// easing dropdown on the tween blocks writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default, Schema)]
pub enum TweenEasing {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Bounce,
    Elastic,
}

impl TweenEasing {
    /// Every easing, in palette order.
    pub const ALL: &[TweenEasing] = &[
        TweenEasing::Linear,
        TweenEasing::EaseIn,
        TweenEasing::EaseOut,
        TweenEasing::EaseInOut,
        TweenEasing::Bounce,
        TweenEasing::Elastic,
    ];

    pub fn name(self) -> &'static str {
        match self {
            TweenEasing::Linear => "Linear",
            TweenEasing::EaseIn => "EaseIn",
            TweenEasing::EaseOut => "EaseOut",
            TweenEasing::EaseInOut => "EaseInOut",
            TweenEasing::Bounce => "Bounce",
            TweenEasing::Elastic => "Elastic",
        }
    }

    pub fn parse(name: &str) -> Option<TweenEasing> {
        match name.trim().to_lowercase().as_str() {
            "linear" => Some(TweenEasing::Linear),
            "easein" | "ease-in" | "ease_in" => Some(TweenEasing::EaseIn),
            "easeout" | "ease-out" | "ease_out" => Some(TweenEasing::EaseOut),
            "easeinout" | "ease-in-out" | "ease_in_out" => Some(TweenEasing::EaseInOut),
            "bounce" => Some(TweenEasing::Bounce),
            "elastic" => Some(TweenEasing::Elastic),
            _ => None,
        }
    }

    /// Maps a linear 0-1 progress onto the eased one. Clamped, so a stray
    /// overstep never leaves the 0-1 range a lerp expects.
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            TweenEasing::Linear => t,
            TweenEasing::EaseIn => t * t,
            TweenEasing::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            TweenEasing::EaseInOut => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
                }
            }
            TweenEasing::Bounce => bounce_out(t),
            TweenEasing::Elastic => elastic_out(t),
        }
    }
}

fn bounce_out(t: f32) -> f32 {
    const N1: f32 = 7.5625;
    const D1: f32 = 2.75;
    if t < 1.0 / D1 {
        N1 * t * t
    } else if t < 2.0 / D1 {
        let t = t - 1.5 / D1;
        N1 * t * t + 0.75
    } else if t < 2.5 / D1 {
        let t = t - 2.25 / D1;
        N1 * t * t + 0.9375
    } else {
        let t = t - 2.625 / D1;
        N1 * t * t + 0.984375
    }
}

fn elastic_out(t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let c = (2.0 * std::f32::consts::PI) / 3.0;
    2.0_f32.powf(-10.0 * t) * ((t * 10.0 - 0.75) * c).sin() + 1.0
}

/// What a flipbook does at its ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default, Schema)]
pub enum LoopMode {
    /// Stops on the last frame and fires `when animation ends`.
    #[default]
    Once,
    /// Starts over, forever.
    Loop,
    /// Plays forward then back, forever.
    PingPong,
}

impl LoopMode {
    pub const ALL: &[LoopMode] = &[LoopMode::Once, LoopMode::Loop, LoopMode::PingPong];

    pub fn name(self) -> &'static str {
        match self {
            LoopMode::Once => "Once",
            LoopMode::Loop => "Loop",
            LoopMode::PingPong => "PingPong",
        }
    }

    pub fn parse(name: &str) -> Option<LoopMode> {
        match name.trim().to_lowercase().as_str() {
            "once" => Some(LoopMode::Once),
            "loop" => Some(LoopMode::Loop),
            "pingpong" | "ping-pong" | "ping_pong" => Some(LoopMode::PingPong),
            _ => None,
        }
    }
}

/// A run of cells on one sprite sheet: `count` cells from `first`, counted
/// row-major over a `columns` x `rows` grid. A strip is one row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct SheetRange {
    #[serde(default)]
    pub image: String,
    #[serde(default = "one")]
    pub columns: u32,
    #[serde(default = "one")]
    pub rows: u32,
    #[serde(default)]
    pub first: u32,
    #[serde(default = "one")]
    pub count: u32,
}

fn one() -> u32 {
    1
}

impl SheetRange {
    pub fn normalize(&mut self) {
        self.image = self.image.trim().to_string();
        self.columns = self.columns.clamp(1, 256);
        self.rows = self.rows.clamp(1, 256);
        let cells = self.columns * self.rows;
        self.first = self.first.min(cells - 1);
        self.count = self.count.clamp(1, cells - self.first);
    }

    /// How many cells actually fit on the sheet from `first`.
    pub fn len(&self) -> usize {
        let cells = self.columns.max(1) * self.rows.max(1);
        (self.count.max(1)).min(cells.saturating_sub(self.first)) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.image.is_empty() || self.len() == 0
    }
}

/// One frame of a clip, as the renderer needs it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClipFrame<'a> {
    /// A whole image file.
    File(&'a str),
    /// One cell of a sheet, by its row-major index.
    Cell {
        image: &'a str,
        index: u32,
        columns: u32,
        rows: u32,
    },
}

/// A named point on a clip's frames: `when animation reaches marker` fires
/// each time the frame it sits on starts showing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct FrameMarker {
    #[serde(default)]
    pub frame: usize,
    #[serde(default)]
    pub name: String,
}

/// Where a playing clip stands: `step` counts frames shown since the clip
/// started, so markers fire once per step whatever the tick length was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipCursor {
    pub step: u64,
    pub frame: usize,
    pub done: bool,
}

/// One flipbook: frames played at `fps` in a [`LoopMode`]. Frames come from
/// `sheet` when it names an image, otherwise from `frames`, which are
/// project-relative paths (`assets/sprites/walk-1.png`). `durations` holds
/// each frame's seconds; a missing or non-positive entry means `1 / fps`.
///
/// `rig_animation` names the animation to play on the actor's rig instead;
/// empty means the clip's own name. Without a rig that has it, the frames
/// play, which is the flipbook fallback.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct AnimationClip {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub frames: Vec<String>,
    #[serde(default = "default_fps")]
    pub fps: f32,
    #[serde(default)]
    pub loop_mode: LoopMode,
    #[serde(default)]
    pub sheet: Option<SheetRange>,
    #[serde(default)]
    pub durations: Vec<f32>,
    #[serde(default)]
    pub markers: Vec<FrameMarker>,
    /// How far one pass carries the actor when its state has root motion
    /// on, in world units.
    #[serde(default)]
    pub motion: [f32; 2],
    #[serde(default)]
    pub rig_animation: String,
    /// A model clip's length in seconds: a 3D clip has no frames of its own
    /// and plays the model's animation `rig_animation` names (or the clip's
    /// name). Its markers and frames count at `fps`, as a flipbook's do.
    #[serde(default)]
    pub seconds: f32,
}

fn default_fps() -> f32 {
    8.0
}

/// Most steps one advance walks for markers: a huge tick on a tiny clip
/// would otherwise loop for nothing.
const MAX_MARKER_STEPS: u64 = 256;

impl AnimationClip {
    /// The rig or model animation this clip plays: `rig_animation`, or its
    /// own name.
    pub fn rig_name(&self) -> &str {
        if self.rig_animation.is_empty() {
            &self.name
        } else {
            &self.rig_animation
        }
    }

    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            frames: Vec::new(),
            fps: default_fps(),
            loop_mode: LoopMode::default(),
            sheet: None,
            durations: Vec::new(),
            markers: Vec::new(),
            motion: [0.0, 0.0],
            rig_animation: String::new(),
            seconds: 0.0,
        }
    }

    /// A model clip of `seconds`, playing the model's animation of the same
    /// name.
    pub fn timed(name: impl Into<String>, seconds: f32, loop_mode: LoopMode) -> Self {
        let mut clip = Self::new(name);
        clip.fps = 30.0;
        clip.seconds = seconds;
        clip.loop_mode = loop_mode;
        clip.normalize();
        clip
    }

    /// A model clip: no frames, only a length.
    pub fn is_timed(&self) -> bool {
        self.frame_count() == 0 && self.seconds > 0.0
    }

    /// Steps one pass counts: its frames, or a model clip's length at `fps`.
    fn steps(&self) -> usize {
        match self.frame_count() {
            0 if self.seconds > 0.0 => (self.seconds * self.fps.max(0.1)).ceil().max(1.0) as usize,
            count => count,
        }
    }

    /// Where a model clip's own timeline stands `elapsed` seconds in: held at
    /// the end once, wrapped in a loop, there and back in ping-pong.
    pub fn local_time(&self, elapsed: f32) -> f32 {
        let length = self.duration();
        if length <= 0.0 {
            return 0.0;
        }
        let elapsed = elapsed.max(0.0);
        match self.loop_mode {
            LoopMode::Once => elapsed.min(length),
            LoopMode::Loop => elapsed % length,
            LoopMode::PingPong => {
                let t = elapsed % (2.0 * length);
                if t > length { 2.0 * length - t } else { t }
            }
        }
    }

    pub fn normalize(&mut self) {
        self.name = self.name.trim().to_string();
        self.frames = self
            .frames
            .iter()
            .map(|frame| frame.trim().to_string())
            .filter(|frame| !frame.is_empty())
            .collect();
        if !self.fps.is_finite() {
            self.fps = default_fps();
        }
        self.fps = self.fps.clamp(0.1, 60.0);
        if let Some(sheet) = &mut self.sheet {
            sheet.normalize();
        }
        if self
            .sheet
            .as_ref()
            .is_some_and(|sheet| sheet.image.is_empty())
        {
            self.sheet = None;
        }
        for seconds in &mut self.durations {
            if !seconds.is_finite() || *seconds < 0.0 {
                *seconds = 0.0;
            }
            *seconds = seconds.min(60.0);
        }
        self.markers.retain_mut(|marker| {
            marker.name = marker.name.trim().to_string();
            !marker.name.is_empty()
        });
        for value in &mut self.motion {
            if !value.is_finite() {
                *value = 0.0;
            }
        }
        self.rig_animation = self.rig_animation.trim().to_string();
        if !self.seconds.is_finite() || self.seconds < 0.0 {
            self.seconds = 0.0;
        }
        self.seconds = self.seconds.min(3600.0);
    }

    /// How many frames the clip shows per pass.
    pub fn frame_count(&self) -> usize {
        match &self.sheet {
            Some(sheet) if !sheet.image.is_empty() => sheet.len(),
            _ => self.frames.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.frame_count() == 0
    }

    /// Frame `index`, from the sheet or the file list.
    pub fn frame(&self, index: usize) -> Option<ClipFrame<'_>> {
        if index >= self.frame_count() {
            return None;
        }
        match &self.sheet {
            Some(sheet) if !sheet.image.is_empty() => Some(ClipFrame::Cell {
                image: &sheet.image,
                index: sheet.first + index as u32,
                columns: sheet.columns.max(1),
                rows: sheet.rows.max(1),
            }),
            _ => self.frames.get(index).map(|path| ClipFrame::File(path)),
        }
    }

    /// Seconds frame `index` holds for.
    pub fn frame_duration(&self, index: usize) -> f32 {
        if self.is_timed() {
            // A model clip's last step is whatever of its length is left.
            let step = 1.0 / self.fps.max(0.1);
            let last = self.steps() - 1;
            return if index >= last {
                (self.seconds - last as f32 * step).max(1e-4)
            } else {
                step
            };
        }
        match self.durations.get(index) {
            Some(seconds) if *seconds > 0.0 => *seconds,
            _ => 1.0 / self.fps.max(0.1),
        }
    }

    /// The frames one cycle shows, in order: there and back for ping-pong.
    fn sequence(&self) -> Vec<usize> {
        let count = self.steps();
        let mut order: Vec<usize> = (0..count).collect();
        if self.loop_mode == LoopMode::PingPong && count > 2 {
            order.extend((1..count - 1).rev());
        }
        order
    }

    /// Seconds one pass takes. Zero for a clip with nothing to play.
    pub fn duration(&self) -> f32 {
        (0..self.steps())
            .map(|index| self.frame_duration(index))
            .sum()
    }

    /// Where the clip stands `elapsed` seconds in.
    pub fn cursor(&self, elapsed: f32) -> ClipCursor {
        let order = self.sequence();
        if order.is_empty() {
            return ClipCursor {
                step: 0,
                frame: 0,
                done: true,
            };
        }
        let cycle: f32 = order.iter().map(|&i| self.frame_duration(i)).sum();
        let elapsed = elapsed.max(0.0);
        let (cycles, mut rest) = match self.loop_mode {
            LoopMode::Once if elapsed >= cycle => {
                let last = order.len() - 1;
                return ClipCursor {
                    step: last as u64,
                    frame: order[last],
                    done: true,
                };
            }
            LoopMode::Once => (0, elapsed),
            _ if cycle <= 0.0 => (0, 0.0),
            _ => {
                let cycles = (elapsed / cycle).floor();
                (cycles as u64, elapsed - cycles * cycle)
            }
        };
        for (k, &frame) in order.iter().enumerate() {
            let hold = self.frame_duration(frame);
            if rest < hold {
                return ClipCursor {
                    step: cycles * order.len() as u64 + k as u64,
                    frame,
                    done: false,
                };
            }
            rest -= hold;
        }
        // Rounding left a sliver past the last frame: that is the last frame.
        let last = order.len() - 1;
        ClipCursor {
            step: cycles * order.len() as u64 + last as u64,
            frame: order[last],
            done: false,
        }
    }

    /// Which frame `elapsed` seconds in is showing, and whether a `Once`
    /// clip has run past its end. A looping clip never ends.
    pub fn frame_index(&self, elapsed: f32) -> (usize, bool) {
        let cursor = self.cursor(elapsed);
        (cursor.frame, cursor.done)
    }

    /// The frame showing at `elapsed` seconds.
    pub fn frame_at(&self, elapsed: f32) -> Option<ClipFrame<'_>> {
        if self.is_empty() {
            return None;
        }
        self.frame(self.cursor(elapsed).frame)
    }

    /// The markers on every frame that started after step `after` up to and
    /// including `now`, in order. `None` means the clip just started, so the
    /// first frame's markers count too.
    pub fn markers_reached(&self, after: Option<u64>, now: ClipCursor) -> Vec<&str> {
        if self.markers.is_empty() {
            return Vec::new();
        }
        let order = self.sequence();
        if order.is_empty() {
            return Vec::new();
        }
        let start = after.map_or(0, |step| step + 1);
        if start > now.step {
            return Vec::new();
        }
        let start = start.max(now.step.saturating_sub(MAX_MARKER_STEPS - 1));
        let mut out = Vec::new();
        for step in start..=now.step {
            let frame = order[(step % order.len() as u64) as usize];
            for marker in &self.markers {
                if marker.frame == frame {
                    out.push(marker.name.as_str());
                }
            }
        }
        out
    }
}

/// How a variable transition compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default, Schema)]
pub enum Compare {
    Less,
    LessOrEqual,
    #[default]
    Equal,
    NotEqual,
    Greater,
    GreaterOrEqual,
}

impl Compare {
    /// Numbers compare as numbers; anything else compares as text, ignoring
    /// case, where only equal and not-equal mean anything.
    pub fn holds(self, left: &str, right: &str) -> bool {
        let (l, r) = (left.trim(), right.trim());
        if let (Ok(a), Ok(b)) = (l.parse::<f64>(), r.parse::<f64>()) {
            return match self {
                Compare::Less => a < b,
                Compare::LessOrEqual => a <= b,
                Compare::Equal => a == b,
                Compare::NotEqual => a != b,
                Compare::Greater => a > b,
                Compare::GreaterOrEqual => a >= b,
            };
        }
        let same = l.eq_ignore_ascii_case(r);
        match self {
            Compare::Equal => same,
            Compare::NotEqual => !same,
            _ => false,
        }
    }
}

/// What makes a transition fire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(tag = "kind")]
pub enum TransitionWhen {
    /// The state's clip ran out (a `Once` clip only).
    Ended,
    /// The clip reached a marker by this name.
    Marker { name: String },
    /// `fire animation trigger` named it this tick.
    Trigger { name: String },
    /// A variable, or the motor reading by that name (`speed`, `grounded`),
    /// as the actor reads it, compares true.
    Variable {
        name: String,
        #[serde(default)]
        compare: Compare,
        #[serde(default)]
        value: String,
    },
}

/// A way out of a state. `blend` is the crossfade in seconds; a negative one
/// takes the spec's default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct Transition {
    #[serde(default)]
    pub to: String,
    pub when: TransitionWhen,
    #[serde(default = "default_blend")]
    pub blend: f32,
}

fn default_blend() -> f32 {
    -1.0
}

/// One named state of the animation player: which clip it plays, how fast,
/// and where it goes. `next` is the old shorthand for an `Ended` transition;
/// `transitions` are checked in order on every fixed tick, first match wins.
/// `root_motion` lets the clip move the actor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct AnimationState {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub clip: String,
    #[serde(default = "default_speed")]
    pub speed: f32,
    #[serde(default)]
    pub next: String,
    #[serde(default)]
    pub transitions: Vec<Transition>,
    #[serde(default)]
    pub root_motion: bool,
    /// Mixes several clips by one or two inputs instead of playing `clip`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<BlendSpace>,
}

fn default_speed() -> f32 {
    1.0
}

/// Clips placed along one input (`y` empty) or two, mixed by where the
/// inputs stand. An input is a motor reading such as `speed` or `grounded`,
/// or else a variable. The clips play in step, so a walk and a run share feet.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Schema)]
pub struct BlendSpace {
    #[serde(default)]
    pub x: String,
    #[serde(default)]
    pub y: String,
    #[serde(default)]
    pub points: Vec<BlendPoint>,
    /// Optional positional footsteps on the shared stride, separate from markers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gait_sounds: Vec<GaitSound>,
}

/// Enough for a full gait with several feet or multiple sounds at one plant.
pub const MAX_GAIT_SOUNDS: usize = 8;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct GaitSound {
    /// Stable within this blend, even when two feet play the same file.
    pub id: String,
    /// Fraction of one complete stride. Zero is the wrap into the next cycle.
    pub phase: f32,
    #[schema(asset = "audio")]
    pub sound: String,
}

impl GaitSound {
    pub fn valid(&self) -> bool {
        use crate::assets::{self, AssetKind};
        !self.id.trim().is_empty()
            && (0.0..1.0).contains(&self.phase)
            && assets::kind_of(&self.sound) == AssetKind::Audio
            && assets::normalize(&self.sound).as_deref() == Some(self.sound.as_str())
    }
}

/// One clip of a blend space, and where it sits. `stride` is how far one
/// cycle of the clip carries the body, read against the `x` input as a speed;
/// zero leaves the clip out of the step cycle.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Schema)]
pub struct BlendPoint {
    #[serde(default)]
    pub clip: String,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    /// How far the clip carries the body in one cycle, in metres. Zero
    /// keeps the clip on its own clock.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stride: f32,
    /// Where each foot plants and lifts in the clip's cycle, as fractions of
    /// it. Clips mixed in step are warped so these line up, so a walk and a
    /// run put a foot down together however long each keeps it there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contacts: Vec<[f32; 2]>,
}

/// The shared footfall schedule of a blend's synced clips: marks from the
/// first plant at zero, each clip's own marks and where its first plant is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlendSync {
    marks: Vec<f32>,
    clips: Vec<(String, f32, Vec<f32>)>,
}

impl BlendSync {
    /// A clip's own cycle position at the shared `phase`, both counted in
    /// cycles and never stepping back, or `None` for a clip not synced.
    pub fn local(&self, clip: &str, phase: f32) -> Option<f32> {
        let (_, start, own) = self.clips.iter().find(|(name, _, _)| name == clip)?;
        let into = phase.rem_euclid(1.0);
        let k = self
            .marks
            .iter()
            .rposition(|&mark| mark <= into)
            .unwrap_or(0);
        let (from, to) = (self.marks[k], self.marks.get(k + 1).copied().unwrap_or(1.0));
        let (a, b) = (own[k], own.get(k + 1).copied().unwrap_or(1.0));
        let t = if to - from > 1e-6 {
            (into - from) / (to - from)
        } else {
            0.0
        };
        Some(phase.floor() + start + a + t * (b - a))
    }

    /// How much of the shared cycle foot `foot` spends down.
    fn stance(marks: &[f32], foot: usize) -> f32 {
        let next = marks.get(2 * foot + 1).copied().unwrap_or(1.0);
        next - marks[2 * foot]
    }
}

/// A point's marks from its first plant, in order, or `None` when the
/// contacts don't run plant, lift, plant, lift round the cycle.
fn marks_of(contacts: &[[f32; 2]]) -> Option<(f32, Vec<f32>)> {
    let start = contacts.first()?[0];
    let marks: Vec<f32> = contacts
        .iter()
        .flat_map(|&[plant, lift]| [plant, lift])
        .map(|mark| (mark - start).rem_euclid(1.0))
        .collect();
    let rising = marks.windows(2).all(|pair| pair[1] > pair[0]) && marks[0] == 0.0;
    rising.then_some((start, marks))
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

impl BlendSpace {
    pub fn is_2d(&self) -> bool {
        !self.y.is_empty()
    }

    pub fn normalize(&mut self) {
        self.x = self.x.trim().to_string();
        self.y = self.y.trim().to_string();
        self.normalize_gait_sounds();
        self.points.retain_mut(|point| {
            point.clip = point.clip.trim().to_string();
            for v in [&mut point.x, &mut point.y] {
                if !v.is_finite() {
                    *v = 0.0;
                }
            }
            if !point.stride.is_finite() || point.stride < 0.0 {
                point.stride = 0.0;
            }
            point
                .contacts
                .retain(|pair| pair.iter().all(|v| v.is_finite()));
            for pair in &mut point.contacts {
                pair.iter_mut().for_each(|v| *v = v.rem_euclid(1.0));
            }
            !point.clip.is_empty()
        });
    }

    /// Keep valid steps in playback order. A live edit can refuse the whole
    /// change when a malformed entry would otherwise disappear on load.
    pub fn normalize_gait_sounds(&mut self) -> bool {
        let count = self.gait_sounds.len();
        if count == 0 {
            return true;
        }
        self.gait_sounds.truncate(MAX_GAIT_SOUNDS);
        let mut ids = std::collections::HashSet::new();
        self.gait_sounds.retain_mut(|cue| {
            cue.id = cue.id.trim().to_string();
            cue.sound = crate::sound::normalize_sound(&cue.sound);
            cue.valid() && ids.insert(cue.id.clone())
        });
        self.gait_sounds.sort_by(|a, b| a.phase.total_cmp(&b.phase));
        self.gait_sounds.len() == count
    }

    /// Suggest an unused plant, weighting clips by cycle duration so the
    /// phase error costs similar time in a slow walk and a fast run.
    pub fn suggested_gait_phase(&self) -> f32 {
        let Some(first) = self.gait_sounds.first() else {
            return 0.;
        };
        let weights = self
            .points
            .iter()
            .enumerate()
            .filter_map(|(i, point)| {
                let seconds = point.stride / point.x.abs();
                (seconds.is_finite() && seconds > 0.).then_some((i, seconds))
            })
            .collect::<Vec<_>>();
        if let Some(sync) = self.sync(&weights)
            && let Some(&plant) = sync.marks.iter().step_by(2).find(|&&phase| {
                (0.0..1.0).contains(&phase)
                    && self
                        .gait_sounds
                        .iter()
                        .all(|cue| (cue.phase - phase).abs() > 1e-4)
            })
        {
            return plant;
        }
        // Without another measured plant, split the largest remaining gap.
        let mut start = first.phase;
        let mut largest = 0.;
        let mut phase = 0.;
        for end in self
            .gait_sounds
            .iter()
            .skip(1)
            .map(|c| c.phase)
            .chain([first.phase + 1.])
        {
            if end - start > largest {
                largest = end - start;
                phase = (start + largest * 0.5).fract();
            }
            start = end;
        }
        phase
    }

    /// Each crossing in (from, to], in order. Drop discontinuities and
    /// advances over four strides instead of replaying a backlog.
    pub fn gait_sounds_between(
        &self,
        from: f32,
        to: f32,
    ) -> Option<impl Iterator<Item = &GaitSound>> {
        if !from.is_finite() || !to.is_finite() || from < 0. || !(0.0..=4.0).contains(&(to - from))
        {
            return None;
        }
        let cycles = from.floor() as u64..=to.floor() as u64;
        Some(cycles.flat_map(move |cycle| {
            self.gait_sounds
                .iter()
                .take(MAX_GAIT_SOUNDS)
                .filter(move |cue| {
                    // Keep a small offset when the cycle counter grows large.
                    let at = cycle as f64 + f64::from(cue.phase);
                    f64::from(from) < at && at <= f64::from(to) && cue.valid()
                })
        }))
    }

    /// Some point carries a stride, so the blend steps by distance.
    pub fn strided(&self) -> bool {
        self.points.iter().any(|point| point.stride > 0.0)
    }

    /// The point plays on its own clock rather than the step cycle: an idle
    /// in a strided blend, so it neither stretches nor freezes the steps.
    pub fn own_clock(&self, point: usize) -> bool {
        self.strided() && self.points.get(point).is_some_and(|p| p.stride <= 0.0)
    }

    /// The footfall schedule for `weights`: each synced point's marks
    /// averaged by share. `None` when no point with weight has contacts.
    pub fn sync(&self, weights: &[(usize, f32)]) -> Option<BlendSync> {
        let mut clips = Vec::new();
        let mut marks: Vec<f32> = Vec::new();
        let mut share = 0.0;
        for &(i, w) in weights {
            let point = &self.points[i];
            let Some((start, own)) = marks_of(&point.contacts) else {
                continue;
            };
            if !marks.is_empty() && own.len() != marks.len() {
                continue;
            }
            if marks.is_empty() {
                marks = vec![0.0; own.len()];
            }
            marks.iter_mut().zip(&own).for_each(|(m, o)| *m += o * w);
            share += w;
            clips.push((point.clip.clone(), start, own));
        }
        if clips.is_empty() || share <= 1e-6 {
            return None;
        }
        marks.iter_mut().for_each(|m| *m /= share);
        Some(BlendSync { marks, clips })
    }

    /// Seconds per shared cycle for `weights` at input `x`. Without strides
    /// it is each clip's length by its share. With them a cycle carries the
    /// mixed stride at speed `x`, an idle's counting as none since its feet
    /// stay put, so planted feet move with the ground; synced clips count
    /// only the ground their feet cover while down. Zero means nothing steps.
    pub fn cycle(&self, weights: &[(usize, f32)], x: f32, duration: impl Fn(&str) -> f32) -> f32 {
        if !self.strided() {
            return weights
                .iter()
                .map(|&(i, w)| duration(&self.points[i].clip) * w)
                .sum();
        }
        if x.abs() <= 1e-3 {
            return 0.0;
        }
        let sync = self.sync(weights);
        let feet = sync.as_ref().map_or(0, |sync| sync.marks.len() / 2);
        let down: f32 = (0..feet)
            .map(|foot| BlendSync::stance(&sync.as_ref().unwrap().marks, foot))
            .sum();
        let covered: f32 = weights
            .iter()
            .map(|&(i, w)| {
                let point = &self.points[i];
                let own = marks_of(&point.contacts)
                    .map(|(_, own)| own)
                    .filter(|own| feet > 0 && own.len() == feet * 2);
                let fraction = match own {
                    Some(own) => (0..feet).map(|foot| BlendSync::stance(&own, foot)).sum(),
                    None if feet > 0 => down,
                    None => 1.0,
                };
                point.stride * w * fraction
            })
            .sum();
        let down = if feet > 0 { down } else { 1.0 };
        if covered <= 1e-4 || down <= 1e-4 {
            return 0.0;
        }
        covered / down / x.abs()
    }

    /// Each point's share at `(x, y)`, summing to one; points with no share
    /// are left out. One input interpolates between neighbours, two use
    /// gradient bands, so a point standing exactly on the inputs plays alone.
    pub fn weights(&self, x: f32, y: f32) -> Vec<(usize, f32)> {
        let n = self.points.len();
        if n <= 1 {
            return (0..n).map(|i| (i, 1.0)).collect();
        }
        let raw: Vec<f32> = if self.is_2d() {
            let at = |i: usize| (self.points[i].x, self.points[i].y);
            (0..n)
                .map(|i| {
                    let (ix, iy) = at(i);
                    (0..n)
                        .filter(|&j| j != i)
                        .map(|j| {
                            let (jx, jy) = at(j);
                            let (dx, dy) = (jx - ix, jy - iy);
                            let length = dx * dx + dy * dy;
                            if length <= 1e-8 {
                                return 1.0;
                            }
                            (1.0 - ((x - ix) * dx + (y - iy) * dy) / length).clamp(0.0, 1.0)
                        })
                        .fold(1.0, f32::min)
                })
                .collect()
        } else {
            let mut order: Vec<usize> = (0..n).collect();
            order.sort_by(|&a, &b| self.points[a].x.total_cmp(&self.points[b].x));
            let mut raw = vec![0.0; n];
            let first = order[0];
            let last = order[n - 1];
            if x <= self.points[first].x {
                raw[first] = 1.0;
            } else if x >= self.points[last].x {
                raw[last] = 1.0;
            } else {
                for pair in order.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    let (ax, bx) = (self.points[a].x, self.points[b].x);
                    if x >= ax && x <= bx {
                        let t = if bx - ax > 1e-6 {
                            (x - ax) / (bx - ax)
                        } else {
                            0.0
                        };
                        raw[a] = 1.0 - t;
                        raw[b] = t;
                        break;
                    }
                }
            }
            raw
        };
        let total: f32 = raw.iter().sum();
        if total <= 1e-6 {
            return vec![(0, 1.0)];
        }
        raw.into_iter()
            .enumerate()
            .map(|(i, w)| (i, w / total))
            .filter(|&(_, w)| w > 1e-4)
            .collect()
    }
}

impl AnimationState {
    pub fn normalize(&mut self) {
        self.name = self.name.trim().to_string();
        self.clip = self.clip.trim().to_string();
        self.next = self.next.trim().to_string();
        if !self.speed.is_finite() {
            self.speed = default_speed();
        }
        self.speed = self.speed.clamp(0.0, 8.0);
        if let Some(space) = &mut self.blend {
            space.normalize();
            if self.clip.is_empty()
                && let Some(point) = space.points.first()
            {
                self.clip = point.clip.clone();
            }
        }
        self.transitions.retain_mut(|transition| {
            transition.to = transition.to.trim().to_string();
            if !transition.blend.is_finite() {
                transition.blend = default_blend();
            }
            transition.blend = transition.blend.min(10.0);
            match &mut transition.when {
                TransitionWhen::Ended => {}
                TransitionWhen::Marker { name } | TransitionWhen::Trigger { name } => {
                    *name = name.trim().to_string();
                }
                TransitionWhen::Variable { name, value, .. } => {
                    *name = name.trim().to_string();
                    *value = value.trim().to_string();
                }
            }
            !transition.to.is_empty()
        });
    }
}

/// The state `add_locomotion` makes.
pub const LOCOMOTION: &str = "Locomotion";

/// What happened to a state this tick, for [`AnimationSpec::transition_from`].
#[derive(Default)]
pub struct TransitionInputs<'a> {
    pub ended: bool,
    pub markers: &'a [String],
    pub triggers: &'a [String],
}

/// Where a transition lands: the state, and the crossfade into it.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken<'a> {
    pub state: &'a AnimationState,
    pub blend: f32,
}

/// What the `Animation` component authors: the clips, the states over them,
/// and optionally a 2D rig the clips drive. Empty by default, so an old
/// project loads with nothing to play.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, Schema)]
pub struct AnimationSpec {
    #[serde(default)]
    pub clips: Vec<AnimationClip>,
    #[serde(default)]
    pub states: Vec<AnimationState>,
    /// The state the player starts in when the run does. Empty starts idle.
    #[serde(default)]
    pub initial: String,
    /// Crossfade seconds for a transition that doesn't set its own.
    #[serde(default)]
    pub crossfade: f32,
    /// A skeletal rig file (Spine or DragonBones JSON) under the project's
    /// assets. Empty, or a file that won't load, plays the flipbooks.
    #[serde(default)]
    pub rig: String,
    /// The rig's skin, by name. Empty takes the default skin.
    #[serde(default)]
    pub skin: String,
    /// Tints per rig slot, laid over the slot's own color: `(slot, color)`.
    #[serde(default)]
    pub slot_tints: Vec<SlotTint>,
    /// Bone-masked layers a 3D model plays clips on over the state machine,
    /// such as a wave on the upper body while the legs walk.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<AnimationLayer>,
    /// Pose fixes a 3D model gets after its animation: feet set on the
    /// ground and a head turning toward what `look at` names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ik: Option<ModelIk>,
    /// The bones `go limp` hands to physics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ragdoll: Option<RagdollSpec>,
}

/// A model's ragdoll: one physics body per named bone, shaped as a capsule
/// to its first child bone, each jointed to the nearest named bone above it.
/// Body part names work here as they do in a layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct RagdollSpec {
    #[serde(default)]
    pub bones: Vec<String>,
    /// Each body's radius, in metres.
    #[serde(default = "default_ragdoll_radius")]
    pub radius: f32,
    /// The whole ragdoll's mass in kilograms, shared out evenly.
    #[serde(default = "default_ragdoll_mass")]
    pub mass: f32,
    /// How far each joint swings either way on each axis, in degrees.
    #[serde(default = "default_ragdoll_swing")]
    pub swing: f32,
    /// Seconds getting up takes to blend back to the animation.
    #[serde(default = "default_get_up")]
    pub get_up: f32,
}

fn default_ragdoll_radius() -> f32 {
    0.08
}

fn default_ragdoll_mass() -> f32 {
    60.0
}

fn default_ragdoll_swing() -> f32 {
    60.0
}

fn default_get_up() -> f32 {
    0.4
}

impl RagdollSpec {
    pub fn normalize(&mut self) {
        self.bones.retain_mut(|bone| {
            *bone = bone.trim().to_string();
            !bone.is_empty()
        });
        let clean = |v: f32, default: f32, min: f32, max: f32| {
            if v.is_finite() {
                v.clamp(min, max)
            } else {
                default
            }
        };
        self.radius = clean(self.radius, default_ragdoll_radius(), 0.005, 2.0);
        self.mass = clean(self.mass, default_ragdoll_mass(), 0.01, 10_000.0);
        self.swing = clean(self.swing, default_ragdoll_swing(), 0.0, 180.0);
        self.get_up = clean(self.get_up, default_get_up(), 0.0, 10.0);
    }
}

/// Which of a model's bones are its body's parts, named once, and how the
/// fixes laid over its animation use them. Each foot's leg is the foot and
/// its two parents (shin, thigh), and each hand's arm the hand and its two
/// (forearm, upper arm). `hips` drops so the lower foot can reach the
/// ground; empty leaves it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct ModelIk {
    #[serde(default)]
    pub feet: Vec<String>,
    #[serde(default)]
    pub hips: String,
    /// How far above and below the animated foot the ground is looked for,
    /// in metres.
    #[serde(default = "default_foot_reach")]
    pub foot_reach: f32,
    /// The ankle's height above the sole, in metres.
    #[serde(default)]
    pub foot_height: f32,
    #[serde(default)]
    pub head: String,
    /// The most the head turns from the body's facing, in degrees.
    #[serde(default = "default_look_limit")]
    pub look_limit: f32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub left_eye: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub right_eye: String,
    /// The most an eye turns from where the head faces, in degrees.
    #[serde(
        default = "default_eye_limit",
        skip_serializing_if = "is_default_eye_limit"
    )]
    pub eye_limit: f32,
    /// How much of a look the head does while the eyes do the rest, 0 to 1.
    /// The head always turns far enough for the eyes to reach.
    #[serde(
        default = "default_head_share",
        skip_serializing_if = "is_default_head_share"
    )]
    pub head_share: f32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub left_hand: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub right_hand: String,
    /// What the feet hold to. Follow sets them on the ground under them each
    /// frame, PhaseGated only while they are down, and Locked keeps each
    /// where it touched down until it lifts, riding whatever it stands on.
    #[serde(default)]
    pub plant: crate::foot_plant::PlantMode,
    /// A tail's bones, root first. They sway with no clip, trail the body's
    /// turns and lift when it falls.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tail: Vec<String>,
    /// How far the tail's tip swings to each side at a full wag, in degrees.
    #[serde(default = "default_tail_sway")]
    pub tail_sway: f32,
    /// How hard the tail wags, 0 to 1, until a block sets it.
    #[serde(default = "default_tail_wag")]
    pub tail_wag: f32,
    /// A walk with no clip: the feet step at the body's own speed and turn,
    /// on the same plants and leg IK a clip gets. Four feet walk and trot
    /// as left front, right front, left hind, right hind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gait: Option<GaitSpec>,
    /// The left wing's bones, root first: a shoulder, then the bone that
    /// trails it. They flap with no clip while `flight` is set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_wing: Vec<String>,
    /// The right wing's bones, root first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub right_wing: Vec<String>,
    /// Flight with no clip: the wings flap while the body is off the
    /// ground and fold back when it lands, and the hips bank into turns and
    /// pitch to climb.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flight: Option<FlightSpec>,
    /// The most the hips tip when the body is shoved or speeds up, in
    /// degrees; they rock back upright while the feet step under. 0 holds
    /// them still.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub lean: f32,
}

/// How a clipless creature flies.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
pub struct FlightSpec {
    /// How far the wings swing up and down at full effort, in degrees.
    #[serde(default = "default_flight_flap")]
    pub flap: f32,
    /// Flaps per second at full effort.
    #[serde(default = "default_flight_frequency")]
    pub frequency: f32,
    /// How close below the body the ground must be for it to count as
    /// perched, in metres, when no motor says whether it's grounded.
    #[serde(default = "default_flight_perch")]
    pub perch: f32,
}

impl Default for FlightSpec {
    fn default() -> Self {
        FlightSpec {
            flap: default_flight_flap(),
            frequency: default_flight_frequency(),
            perch: default_flight_perch(),
        }
    }
}

fn default_flight_flap() -> f32 {
    50.0
}

fn default_flight_frequency() -> f32 {
    3.0
}

fn default_flight_perch() -> f32 {
    0.3
}

impl FlightSpec {
    pub fn normalize(&mut self) {
        let clean = |v: f32, default: f32, max: f32| {
            if v.is_finite() {
                v.clamp(0.0, max)
            } else {
                default
            }
        };
        self.flap = clean(self.flap, default_flight_flap(), 90.0);
        self.frequency = clean(self.frequency, default_flight_frequency(), 30.0);
        self.perch = clean(self.perch, default_flight_perch(), 10.0);
    }
}

/// How a clipless walk steps, in metres and metres per second.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
pub struct GaitSpec {
    /// The longest step a foot takes, back to front.
    #[serde(default = "default_gait_stride")]
    pub stride: f32,
    /// How high a foot lifts mid-step.
    #[serde(default = "default_gait_lift")]
    pub lift: f32,
    /// The speed a full stride is reached at.
    #[serde(default = "default_gait_walk")]
    pub walk_speed: f32,
    /// The speed legs move in diagonal pairs from.
    #[serde(default = "default_gait_trot")]
    pub trot_speed: f32,
}

fn default_gait_stride() -> f32 {
    0.35
}

fn default_gait_lift() -> f32 {
    0.08
}

fn default_gait_walk() -> f32 {
    0.8
}

fn default_gait_trot() -> f32 {
    1.6
}

impl Default for GaitSpec {
    fn default() -> Self {
        GaitSpec {
            stride: default_gait_stride(),
            lift: default_gait_lift(),
            walk_speed: default_gait_walk(),
            trot_speed: default_gait_trot(),
        }
    }
}

impl GaitSpec {
    pub fn normalize(&mut self) {
        let clean = |v: f32, default: f32, min: f32, max: f32| {
            if v.is_finite() {
                v.clamp(min, max)
            } else {
                default
            }
        };
        self.stride = clean(self.stride, default_gait_stride(), 0.01, 5.0);
        self.lift = clean(self.lift, default_gait_lift(), 0.0, 2.0);
        self.walk_speed = clean(self.walk_speed, default_gait_walk(), 0.01, 50.0);
        self.trot_speed = clean(self.trot_speed, default_gait_trot(), self.walk_speed, 100.0);
    }
}

fn default_tail_sway() -> f32 {
    35.0
}

fn default_tail_wag() -> f32 {
    0.5
}

fn default_foot_reach() -> f32 {
    0.4
}

fn default_look_limit() -> f32 {
    70.0
}

fn default_eye_limit() -> f32 {
    30.0
}

fn is_default_eye_limit(value: &f32) -> bool {
    *value == default_eye_limit()
}

fn default_head_share() -> f32 {
    0.7
}

fn is_default_head_share(value: &f32) -> bool {
    *value == default_head_share()
}

/// `serde`'s own defaults, so a fresh one and a loaded one are the same.
impl Default for ModelIk {
    fn default() -> Self {
        serde_json::from_str("{}").expect("every IK field has a default")
    }
}

impl ModelIk {
    /// The bone named as one of the two hands, empty for none.
    pub fn hand(&self, hand: crate::grab::Hand) -> &str {
        match hand {
            crate::grab::Hand::Left => &self.left_hand,
            crate::grab::Hand::Right => &self.right_hand,
        }
    }

    /// What a layer or a ragdoll means by a body part's name (`head`, `hips`,
    /// `left hand`, `right arm`): the bone that names it here, and how many
    /// bones above that it starts. An arm starts at its upper arm.
    pub fn part(&self, word: &str) -> Option<(&str, usize)> {
        let (bone, up) = match word.trim().to_ascii_lowercase().as_str() {
            "hips" => (&self.hips, 0),
            "head" => (&self.head, 0),
            "left hand" => (&self.left_hand, 0),
            "right hand" => (&self.right_hand, 0),
            "left arm" => (&self.left_hand, 2),
            "right arm" => (&self.right_hand, 2),
            _ => return None,
        };
        (!bone.is_empty()).then_some((bone.as_str(), up))
    }

    /// Every part that has a bone, as people say it, with the bone's name.
    pub fn named_parts(&self) -> Vec<(&'static str, &str)> {
        let mut out = vec![
            ("hips", self.hips.as_str()),
            ("head", &self.head),
            ("left eye", &self.left_eye),
            ("right eye", &self.right_eye),
            ("left hand", &self.left_hand),
            ("right hand", &self.right_hand),
        ];
        let lists = [
            ("foot", &self.feet),
            ("tail", &self.tail),
            ("left wing", &self.left_wing),
            ("right wing", &self.right_wing),
        ];
        for (part, bones) in lists {
            out.extend(bones.iter().map(|bone| (part, bone.as_str())));
        }
        out.retain(|(_, bone)| !bone.is_empty());
        out
    }

    pub fn normalize(&mut self) {
        self.feet.retain_mut(|foot| {
            *foot = foot.trim().to_string();
            !foot.is_empty()
        });
        self.hips = self.hips.trim().to_string();
        for bone in [
            &mut self.head,
            &mut self.left_eye,
            &mut self.right_eye,
            &mut self.left_hand,
            &mut self.right_hand,
        ] {
            *bone = bone.trim().to_string();
        }
        for bones in [&mut self.tail, &mut self.left_wing, &mut self.right_wing] {
            bones.retain_mut(|bone| {
                *bone = bone.trim().to_string();
                !bone.is_empty()
            });
        }
        let clean = |v: f32, default: f32, max: f32| {
            if v.is_finite() {
                v.clamp(0.0, max)
            } else {
                default
            }
        };
        self.foot_reach = clean(self.foot_reach, default_foot_reach(), 5.0);
        self.foot_height = clean(self.foot_height, 0.0, 1.0);
        self.look_limit = clean(self.look_limit, default_look_limit(), 180.0);
        self.eye_limit = clean(self.eye_limit, default_eye_limit(), 90.0);
        self.head_share = clean(self.head_share, default_head_share(), 1.0);
        self.tail_sway = clean(self.tail_sway, default_tail_sway(), 180.0);
        self.tail_wag = clean(self.tail_wag, default_tail_wag(), 1.0);
        self.lean = clean(self.lean, 0.0, 60.0);
        if let Some(gait) = &mut self.gait {
            gait.normalize();
        }
        if let Some(flight) = &mut self.flight {
            flight.normalize();
        }
    }
}

/// The most layers a spec keeps: each is a mask group beside the base.
pub const MAX_LAYERS: usize = 32;

/// A layer: the bones it owns (each with everything under it) and how much
/// of them a clip played on it takes from the base. A bone two layers name
/// belongs to the later one. A name no bone has can be a body part the IK
/// names, such as `left arm` (see [`ModelIk::part`]), so the same layer fits
/// any model whose parts are named.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct AnimationLayer {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub bones: Vec<String>,
    #[serde(default = "default_layer_weight")]
    pub weight: f32,
}

fn default_layer_weight() -> f32 {
    1.0
}

/// A skin tint for one rig slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct SlotTint {
    #[serde(default)]
    pub slot: String,
    #[serde(default)]
    pub color: String,
}

/// Names that read as one-shot moves: a clip called this plays once and
/// hands back to the initial state.
const ONE_SHOTS: &[&str] = &[
    "jump", "attack", "hit", "die", "death", "land", "shoot", "punch", "kick", "roll", "dodge",
];

impl AnimationSpec {
    /// Adds a clip and a state for every model animation this spec doesn't
    /// already name, answering how many it added. A one-shot name plays once
    /// and returns to the initial state, which is the first clip that reads as
    /// idle when none was set.
    pub fn add_model_clips(&mut self, clips: &[crate::pipeline::ModelClip]) -> usize {
        let mut added = 0;
        for model in clips {
            if model.seconds <= 0.0 || self.find_clip(&model.name).is_some() {
                continue;
            }
            let lower = model.name.to_lowercase();
            let once = ONE_SHOTS.iter().any(|word| lower.contains(word));
            let mode = if once { LoopMode::Once } else { LoopMode::Loop };
            self.clips.push(AnimationClip::timed(
                model.name.clone(),
                model.seconds,
                mode,
            ));
            if self.state_for(&model.name).is_none() {
                self.states.push(AnimationState {
                    name: model.name.clone(),
                    clip: model.name.clone(),
                    speed: 1.0,
                    next: String::new(),
                    transitions: Vec::new(),
                    root_motion: false,
                    blend: None,
                });
            }
            added += 1;
        }
        if self.initial.is_empty() {
            self.initial = self
                .clips
                .iter()
                .find(|clip| clip.name.to_lowercase().contains("idle"))
                .or_else(|| self.clips.first())
                .map(|clip| clip.name.clone())
                .unwrap_or_default();
        }
        if self.crossfade <= 0.0 && added > 0 {
            self.crossfade = 0.2;
        }
        let initial = self.initial.clone();
        for state in &mut self.states {
            let once = self
                .clips
                .iter()
                .find(|clip| clip.name.eq_ignore_ascii_case(&state.clip))
                .is_some_and(|clip| clip.loop_mode == LoopMode::Once);
            if once && state.next.is_empty() && !state.name.eq_ignore_ascii_case(&initial) {
                state.next = initial.clone();
            }
        }
        added
    }

    /// Puts looping idle, walk and run clips on one `Locomotion` blend state
    /// over the motor's `speed` (walk at `walk_speed`, run at `sprint_speed`),
    /// and sends a jump state there and back on `grounded`. Answers whether it
    /// added one: it needs two of the three, and no `Locomotion` state yet.
    pub fn add_locomotion(&mut self, walk_speed: f32, sprint_speed: f32) -> bool {
        if self.find_state(LOCOMOTION).is_some() {
            return false;
        }
        let named = |words: &[&str], once: bool| {
            self.clips
                .iter()
                .find(|clip| {
                    let lower = clip.name.to_lowercase();
                    (clip.loop_mode == LoopMode::Once) == once
                        && words.iter().any(|word| lower.contains(word))
                })
                .map(|clip| clip.name.clone())
        };
        let points: Vec<BlendPoint> = [
            (named(&["idle"], false), 0.0),
            (named(&["walk"], false), walk_speed),
            (named(&["run", "sprint"], false), sprint_speed),
        ]
        .into_iter()
        .filter_map(|(clip, x)| {
            clip.map(|clip| BlendPoint {
                clip,
                x,
                ..Default::default()
            })
        })
        .collect();
        if points.len() < 2 {
            return false;
        }
        let ground = |to: &str, on: &str| Transition {
            to: to.to_string(),
            when: TransitionWhen::Variable {
                name: "grounded".to_string(),
                compare: Compare::Equal,
                value: on.to_string(),
            },
            blend: default_blend(),
        };
        let jump = named(&["jump"], true)
            .and_then(|clip| self.state_for(&clip).map(|state| state.name.clone()));
        let old = std::mem::take(&mut self.initial);
        let mut transitions = Vec::new();
        if let Some(jump) = &jump {
            transitions.push(ground(jump, "0"));
            if let Some(state) = self.states.iter_mut().find(|s| s.name == *jump) {
                state.next.clear();
                state.transitions.retain(|t| t.to != LOCOMOTION);
                state.transitions.push(ground(LOCOMOTION, "1"));
            }
        }
        self.states.insert(
            0,
            AnimationState {
                name: LOCOMOTION.to_string(),
                clip: points[0].clip.clone(),
                speed: 1.0,
                next: String::new(),
                transitions,
                root_motion: false,
                blend: Some(BlendSpace {
                    gait_sounds: Vec::new(),
                    x: "speed".to_string(),
                    y: String::new(),
                    points,
                }),
            },
        );
        // What used to return to the old idle comes back to the blend.
        for state in &mut self.states {
            if !old.is_empty() && state.next.eq_ignore_ascii_case(&old) {
                state.next = LOCOMOTION.to_string();
            }
        }
        self.initial = LOCOMOTION.to_string();
        true
    }

    /// Measures how far one cycle of each looping clip on a `speed` blend
    /// carries the body, from the model's feet while they are down, sets
    /// those strides and moves each clip to the speed it was animated at, so
    /// steps keep pace with the ground and play near their own rate. A clip
    /// whose feet barely move, an idle, keeps no stride. Answers how many it
    /// set.
    pub fn measure_strides(&mut self, glb: &[u8], feet: &[&str]) -> Result<usize, String> {
        use crate::foot_plant::{StanceBand, find_stance, stance_speed, trace_bone};
        const SAMPLES: usize = 120;
        const TOLERANCE: f32 = 0.035;
        const STILL: f32 = 0.2;
        let up = glam::Vec3::Y;
        let mut set = 0;
        let clips = self.clips.clone();
        for state in &mut self.states {
            let Some(space) = state.blend.as_mut().filter(|space| space.x == "speed") else {
                continue;
            };
            for point in &mut space.points {
                let Some(clip) = clips
                    .iter()
                    .find(|clip| clip.name.eq_ignore_ascii_case(&point.clip))
                    .filter(|clip| clip.loop_mode != LoopMode::Once)
                else {
                    continue;
                };
                let mut speeds = Vec::new();
                let mut contacts = Vec::new();
                let mut duration = 0.0;
                for foot in feet {
                    let trace = trace_bone(glb, clip.rig_name(), foot, SAMPLES)?;
                    duration = trace.duration;
                    if let Some(band) = find_stance(&trace, up, TOLERANCE)
                        .filter(|band| *band != StanceBand::ALWAYS)
                    {
                        speeds.push(stance_speed(&trace, band, up));
                        contacts.push([band.start, band.end]);
                    }
                }
                let speed = if speeds.is_empty() {
                    0.0
                } else {
                    speeds.iter().sum::<f32>() / speeds.len() as f32
                };
                point.stride = if speed > STILL { speed * duration } else { 0.0 };
                if point.stride > 0.0 {
                    point.x = speed;
                    // Every foot or none, so synced clips agree on the count.
                    point.contacts = if contacts.len() == feet.len() {
                        contacts
                    } else {
                        Vec::new()
                    };
                    set += 1;
                } else {
                    point.contacts.clear();
                }
            }
        }
        Ok(set)
    }

    /// `measure_strides` for the feet `ik` names, all or nothing: a model
    /// that won't trace (not a GLB, a clip missing a foot) leaves the spec
    /// as it was. How many points it set.
    pub fn measure_ik_strides(&mut self, glb: &[u8]) -> usize {
        let Some(feet) = self.ik.as_ref().map(|ik| ik.feet.clone()) else {
            return 0;
        };
        if feet.is_empty() {
            return 0;
        }
        let feet: Vec<&str> = feet.iter().map(String::as_str).collect();
        let mut measured = self.clone();
        match measured.measure_strides(glb, &feet) {
            Ok(set) => {
                *self = measured;
                set
            }
            Err(_) => 0,
        }
    }

    pub fn find_clip(&self, name: &str) -> Option<&AnimationClip> {
        let wanted = name.trim();
        if wanted.is_empty() {
            return None;
        }
        self.clips
            .iter()
            .find(|clip| clip.name.eq_ignore_ascii_case(wanted))
    }

    pub fn find_state(&self, name: &str) -> Option<&AnimationState> {
        let wanted = name.trim();
        if wanted.is_empty() {
            return None;
        }
        self.states
            .iter()
            .find(|state| state.name.eq_ignore_ascii_case(wanted))
    }

    /// What `play animation` means by `name`: a state by that name, or else
    /// the first state over a clip by that name. `None` plays the clip bare.
    pub fn state_for(&self, name: &str) -> Option<&AnimationState> {
        self.find_state(name).or_else(|| {
            let wanted = name.trim();
            self.states
                .iter()
                .find(|state| state.clip.eq_ignore_ascii_case(wanted))
        })
    }

    pub fn normalize(&mut self) {
        for clip in &mut self.clips {
            clip.normalize();
        }
        for state in &mut self.states {
            state.normalize();
        }
        self.clips.retain(|clip| !clip.name.is_empty());
        self.states.retain(|state| !state.name.is_empty());
        self.initial = self.initial.trim().to_string();
        if !self.crossfade.is_finite() {
            self.crossfade = 0.0;
        }
        self.crossfade = self.crossfade.clamp(0.0, 10.0);
        self.rig = self.rig.trim().to_string();
        self.skin = self.skin.trim().to_string();
        self.slot_tints.retain_mut(|tint| {
            tint.slot = tint.slot.trim().to_string();
            tint.color = tint.color.trim().to_string();
            !tint.slot.is_empty()
        });
        self.layers.retain_mut(|layer| {
            layer.name = layer.name.trim().to_string();
            layer.bones.retain_mut(|bone| {
                *bone = bone.trim().to_string();
                !bone.is_empty()
            });
            layer.weight = if layer.weight.is_finite() {
                layer.weight.clamp(0.0, 1.0)
            } else {
                1.0
            };
            !layer.name.is_empty()
        });
        self.layers.truncate(MAX_LAYERS);
        if let Some(ik) = &mut self.ik {
            ik.normalize();
        }
        if let Some(ragdoll) = &mut self.ragdoll {
            ragdoll.normalize();
        }
    }

    pub fn find_layer(&self, name: &str) -> Option<&AnimationLayer> {
        let wanted = name.trim();
        self.layers
            .iter()
            .find(|layer| layer.name.eq_ignore_ascii_case(wanted))
    }

    /// The transition `state` takes this tick, if any. `variable` answers a
    /// variable's value as text, the way the actor reads it.
    pub fn transition_from<'a>(
        &'a self,
        state: &str,
        inputs: &TransitionInputs<'_>,
        variable: &dyn Fn(&str) -> Option<String>,
    ) -> Option<Taken<'a>> {
        let from = self.find_state(state)?;
        let blend = |own: f32| if own < 0.0 { self.crossfade } else { own };
        for transition in &from.transitions {
            let fires = match &transition.when {
                TransitionWhen::Ended => inputs.ended,
                TransitionWhen::Marker { name } => inputs
                    .markers
                    .iter()
                    .any(|marker| marker.eq_ignore_ascii_case(name)),
                TransitionWhen::Trigger { name } => inputs
                    .triggers
                    .iter()
                    .any(|trigger| trigger.eq_ignore_ascii_case(name)),
                TransitionWhen::Variable {
                    name,
                    compare,
                    value,
                } => variable(name).is_some_and(|current| compare.holds(&current, value)),
            };
            if !fires {
                continue;
            }
            // Re-entering the state you're in only restarts it on an event,
            // or a held variable would pin it to frame one.
            let to = self.find_state(&transition.to)?;
            if to.name.eq_ignore_ascii_case(&from.name)
                && matches!(transition.when, TransitionWhen::Variable { .. })
            {
                continue;
            }
            return Some(Taken {
                state: to,
                blend: blend(transition.blend),
            });
        }
        if inputs.ended && !from.next.is_empty() {
            let to = self.state_for(&from.next)?;
            return Some(Taken {
                state: to,
                blend: self.crossfade,
            });
        }
        None
    }

    /// The tint for rig slot `slot`, if the spec sets one.
    pub fn slot_tint(&self, slot: &str) -> Option<&str> {
        self.slot_tints
            .iter()
            .find(|tint| tint.slot.eq_ignore_ascii_case(slot.trim()))
            .map(|tint| tint.color.as_str())
    }

    /// An unused clip name based on `base`, never colliding with another.
    pub fn unique_clip_name(&self, base: &str) -> String {
        let base = base.trim();
        let base = if base.is_empty() { "Clip" } else { base };
        if self.find_clip(base).is_none() {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base} {n}"))
            .find(|candidate| self.find_clip(candidate).is_none())
            .expect("an unused name always exists")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(frames: &[&str], fps: f32, loop_mode: LoopMode) -> AnimationClip {
        AnimationClip {
            name: "Walk".to_string(),
            frames: frames.iter().map(|f| f.to_string()).collect(),
            fps,
            loop_mode,
            ..AnimationClip::new("Walk")
        }
    }

    #[test]
    fn a_models_animations_become_clips_and_states() {
        let clips = [
            crate::pipeline::ModelClip {
                name: "Walk".to_string(),
                seconds: 0.8,
            },
            crate::pipeline::ModelClip {
                name: "Idle".to_string(),
                seconds: 2.0,
            },
            crate::pipeline::ModelClip {
                name: "Jump".to_string(),
                seconds: 0.6,
            },
        ];
        let mut spec: AnimationSpec = serde_json::from_str("{}").unwrap();
        assert_eq!(spec.add_model_clips(&clips), 3);
        assert_eq!(spec.initial, "Idle");
        let jump = spec.find_clip("jump").unwrap();
        assert!(jump.is_timed() && jump.loop_mode == LoopMode::Once);
        assert_eq!(spec.find_clip("walk").unwrap().loop_mode, LoopMode::Loop);
        assert_eq!(spec.state_for("Jump").unwrap().next, "Idle");
        // Running it again adds nothing and keeps what was authored.
        spec.states[0].speed = 2.0;
        assert_eq!(spec.add_model_clips(&clips), 0);
        assert_eq!(spec.states[0].speed, 2.0);
    }

    #[test]
    fn a_model_clip_counts_its_length_in_steps() {
        let mut once = AnimationClip::timed("Jump", 1.05, LoopMode::Once);
        once.markers = vec![FrameMarker {
            frame: 15,
            name: "push".to_string(),
        }];
        assert!(once.is_timed() && once.is_empty());
        assert!((once.duration() - 1.05).abs() < 1e-5);
        assert!(!once.cursor(1.0).done);
        assert!(once.cursor(1.06).done);
        assert_eq!(once.local_time(2.0), once.duration());
        // A marker on step 15 is half a second in at 30 fps.
        let early = once.cursor(0.49);
        assert!(once.markers_reached(None, early).is_empty());
        assert_eq!(
            once.markers_reached(Some(early.step), once.cursor(0.51)),
            vec!["push"]
        );
        let walk = AnimationClip::timed("Walk", 0.8, LoopMode::Loop);
        assert!(!walk.cursor(100.0).done);
        assert!((walk.local_time(1.0) - 0.2).abs() < 1e-4);
        let sway = AnimationClip::timed("Sway", 1.0, LoopMode::PingPong);
        assert!((sway.local_time(1.25) - 0.75).abs() < 1e-4);
    }

    #[test]
    fn easings_start_stop_and_stay_inside() {
        for easing in TweenEasing::ALL {
            assert_eq!(easing.apply(0.0), 0.0, "{easing:?}");
            assert!((easing.apply(1.0) - 1.0).abs() < 1e-5, "{easing:?}");
            for step in 0..=20 {
                let value = easing.apply(step as f32 / 20.0);
                // Bounce and elastic overshoot by design; the rest stay close.
                let bound = match easing {
                    TweenEasing::Bounce => 0.15,
                    TweenEasing::Elastic => 0.4,
                    _ => 0.001,
                };
                assert!(
                    (-bound..=1.0 + bound).contains(&value),
                    "{easing:?} at {step}/20 is {value}"
                );
            }
        }
        // Quad easings are exact halves at the midpoint.
        assert_eq!(TweenEasing::EaseIn.apply(0.5), 0.25);
        assert_eq!(TweenEasing::EaseOut.apply(0.5), 0.75);
        assert_eq!(TweenEasing::EaseInOut.apply(0.5), 0.5);
    }

    #[test]
    fn easing_names_round_trip() {
        for easing in TweenEasing::ALL {
            assert_eq!(TweenEasing::parse(easing.name()), Some(*easing));
        }
        assert_eq!(TweenEasing::parse("ease-in"), Some(TweenEasing::EaseIn));
        assert_eq!(TweenEasing::parse("nope"), None);
        // Serde keeps old documents reading: a missing easing is linear.
        let easing: TweenEasing = serde_json::from_str("null").unwrap_or_default();
        assert_eq!(easing, TweenEasing::Linear);
    }

    #[test]
    fn a_once_clip_ends_and_a_loop_never_does() {
        let once = clip(&["a", "b"], 2.0, LoopMode::Once);
        assert_eq!(once.duration(), 1.0);
        assert_eq!(once.frame_index(0.0), (0, false));
        assert_eq!(once.frame_index(0.6), (1, false));
        assert_eq!(once.frame_index(5.0), (1, true));
        let looping = clip(&["a", "b"], 2.0, LoopMode::Loop);
        assert_eq!(looping.frame_index(1.0), (0, false));
        assert_eq!(looping.frame_at(0.6), Some(ClipFrame::File("b")));
        let ping = clip(&["a", "b", "c"], 2.0, LoopMode::PingPong);
        assert_eq!(ping.frame_index(0.0).0, 0);
        assert_eq!(ping.frame_index(1.0).0, 2);
        assert_eq!(ping.frame_index(1.5).0, 1);
        assert_eq!(ping.frame_index(2.0).0, 0);
    }

    #[test]
    fn per_frame_durations_hold_their_frames() {
        let mut held = clip(&["a", "b", "c"], 10.0, LoopMode::Loop);
        // b holds for half a second; a and c take the fps.
        held.durations = vec![0.0, 0.5];
        assert!((held.duration() - 0.7).abs() < 1e-6);
        assert_eq!(held.frame_index(0.05).0, 0);
        assert_eq!(held.frame_index(0.15).0, 1);
        assert_eq!(held.frame_index(0.55).0, 1);
        assert_eq!(held.frame_index(0.65).0, 2);
        assert_eq!(held.frame_index(0.75).0, 0);
        assert_eq!(held.cursor(0.75).step, 3);
    }

    #[test]
    fn sheet_ranges_count_cells_row_major() {
        let mut strip = AnimationClip::new("Run");
        strip.sheet = Some(SheetRange {
            image: "assets/run.png".to_string(),
            columns: 4,
            rows: 2,
            first: 5,
            count: 10,
        });
        strip.normalize();
        // Only three cells are left on the sheet after the fifth.
        assert_eq!(strip.frame_count(), 3);
        assert_eq!(
            strip.frame(1),
            Some(ClipFrame::Cell {
                image: "assets/run.png",
                index: 6,
                columns: 4,
                rows: 2
            })
        );
        assert_eq!(strip.frame(3), None);
    }

    #[test]
    fn markers_fire_once_per_frame_shown_even_across_a_long_tick() {
        let mut steps = clip(&["a", "b", "c"], 10.0, LoopMode::Loop);
        steps.markers = vec![
            FrameMarker {
                frame: 0,
                name: "start".to_string(),
            },
            FrameMarker {
                frame: 2,
                name: "step".to_string(),
            },
        ];
        let start = steps.cursor(0.0);
        assert_eq!(steps.markers_reached(None, start), vec!["start"]);
        // Nothing new shown, nothing fires.
        let same = steps.cursor(0.05);
        assert!(steps.markers_reached(Some(start.step), same).is_empty());
        // One tick that skips from frame 0 of cycle one to frame 1 of cycle
        // two passes c, a and lands on b.
        let far = steps.cursor(0.45);
        assert_eq!(far.step, 4);
        assert_eq!(
            steps.markers_reached(Some(same.step), far),
            vec!["step", "start"]
        );
    }

    #[test]
    fn transitions_fire_on_events_and_variables_in_order() {
        let state = |name: &str, transitions: Vec<Transition>| AnimationState {
            name: name.to_string(),
            clip: name.to_string(),
            speed: 1.0,
            next: String::new(),
            transitions,
            root_motion: false,
            blend: None,
        };
        let spec = AnimationSpec {
            states: vec![
                state(
                    "Idle",
                    vec![
                        Transition {
                            to: "Run".to_string(),
                            when: TransitionWhen::Variable {
                                name: "speed".to_string(),
                                compare: Compare::Greater,
                                value: "2".to_string(),
                            },
                            blend: 0.2,
                        },
                        Transition {
                            to: "Jump".to_string(),
                            when: TransitionWhen::Trigger {
                                name: "jump".to_string(),
                            },
                            blend: -1.0,
                        },
                    ],
                ),
                state("Run", Vec::new()),
                AnimationState {
                    next: "Idle".to_string(),
                    ..state("Jump", Vec::new())
                },
            ],
            crossfade: 0.1,
            ..AnimationSpec::default()
        };
        let slow = |_: &str| Some("1".to_string());
        let fast = |_: &str| Some("3".to_string());
        let quiet = TransitionInputs::default();
        assert!(spec.transition_from("Idle", &quiet, &slow).is_none());
        let run = spec.transition_from("Idle", &quiet, &fast).unwrap();
        assert_eq!((run.state.name.as_str(), run.blend), ("Run", 0.2));
        let triggers = vec!["JUMP".to_string()];
        let jumped = TransitionInputs {
            triggers: &triggers,
            ..TransitionInputs::default()
        };
        let jump = spec.transition_from("Idle", &jumped, &slow).unwrap();
        assert_eq!((jump.state.name.as_str(), jump.blend), ("Jump", 0.1));
        // `next` is still the Ended shorthand.
        let ended = TransitionInputs {
            ended: true,
            ..TransitionInputs::default()
        };
        assert_eq!(
            spec.transition_from("Jump", &ended, &slow)
                .unwrap()
                .state
                .name,
            "Idle"
        );
    }

    #[test]
    fn compare_reads_numbers_then_text() {
        assert!(Compare::Greater.holds("10", "9"));
        assert!(!Compare::Greater.holds("apple", "9"));
        assert!(Compare::Equal.holds("Walk", "walk"));
        assert!(Compare::NotEqual.holds("walk", "run"));
    }

    #[test]
    fn old_documents_still_load() {
        let spec: AnimationSpec = serde_json::from_str(
            r#"{"clips":[{"name":"Walk","frames":["a"],"fps":4,"loop_mode":"Loop"}],
                "states":[{"name":"Moving","clip":"Walk","speed":1,"next":""}]}"#,
        )
        .unwrap();
        assert!(spec.clips[0].sheet.is_none());
        assert!(spec.states[0].transitions.is_empty());
        assert!(spec.rig.is_empty());
    }

    #[test]
    fn clips_normalize_and_answer_by_name() {
        let mut spec = AnimationSpec {
            clips: vec![AnimationClip {
                name: "  Walk ".to_string(),
                frames: vec!["a".to_string(), String::new(), "b".to_string()],
                fps: f32::NAN,
                loop_mode: LoopMode::Loop,
                ..AnimationClip::new("")
            }],
            states: vec![AnimationState {
                name: "Moving".to_string(),
                clip: " walk ".to_string(),
                speed: f32::INFINITY,
                next: String::new(),
                transitions: Vec::new(),
                root_motion: false,
                blend: None,
            }],
            ..AnimationSpec::default()
        };
        spec.normalize();
        assert_eq!(spec.clips[0].frames.len(), 2);
        assert!(spec.find_clip("walk").is_some());
        assert!(spec.find_state("moving").is_some());
        assert_eq!(spec.state_for("walk").unwrap().name, "Moving");
        assert_eq!(spec.unique_clip_name("Walk"), "Walk 2");
    }

    #[test]
    fn ik_feet_measure_strides_all_or_nothing() {
        let mut spec = AnimationSpec::default();
        spec.add_model_clips(&crate::human::clips());
        assert!(spec.add_locomotion(5.0, 8.0));
        // No feet named, nothing to measure.
        assert_eq!(spec.measure_ik_strides(crate::human::GLB), 0);
        spec.ik =
            Some(serde_json::from_value(serde_json::json!({"feet": crate::human::FEET})).unwrap());
        let before = spec.clone();
        // A file that isn't a GLB changes nothing.
        assert_eq!(spec.measure_ik_strides(b"not a model"), 0);
        assert_eq!(spec, before);
        // A foot no clip has changes nothing either.
        let mut wrong = spec.clone();
        wrong.ik.as_mut().unwrap().feet.push("Tail".to_string());
        assert_eq!(wrong.measure_ik_strides(crate::human::GLB), 0);
        assert_eq!(wrong.states, before.states);
        assert_eq!(spec.measure_ik_strides(crate::human::GLB), 2);
        assert_ne!(spec, before);
    }

    #[test]
    fn strides_keep_steps_with_the_ground_and_idle_on_its_own_clock() {
        let mut spec = AnimationSpec::default();
        spec.add_model_clips(&crate::human::clips());
        assert!(spec.add_locomotion(5.0, 8.0));
        let set = spec
            .measure_strides(crate::human::GLB, &crate::human::FEET)
            .unwrap();
        assert_eq!(set, 2);
        let space = spec.find_state(LOCOMOTION).unwrap().blend.clone().unwrap();
        let stride = |name: &str| {
            space
                .points
                .iter()
                .find(|p| p.clip == name)
                .map_or(-1.0, |p| p.stride)
        };
        // Walk plants at about 1.7 m/s over a 1 s loop, Run at about 5.4 over 0.625 s.
        assert!(
            (1.5..2.0).contains(&stride("Walk")),
            "walk {}",
            stride("Walk")
        );
        assert!((3.0..3.8).contains(&stride("Run")), "run {}", stride("Run"));
        assert_eq!(stride("Idle"), 0.0);
        let idle = space.points.iter().position(|p| p.clip == "Idle").unwrap();
        assert!(space.own_clock(idle));
        let duration = |name: &str| spec.find_clip(name).map_or(0.0, AnimationClip::duration);

        // Each clip now sits at the speed its feet were animated at.
        let at = |name: &str| space.points.iter().find(|p| p.clip == name).unwrap().x;
        assert!((at("Walk") - stride("Walk") / duration("Walk")).abs() < 1e-4);
        assert!((at("Run") - stride("Run") / duration("Run")).abs() < 1e-4);
        // Between Idle and Walk the steps keep Walk's own rate, whatever the
        // speed, and Idle never stretches the cycle.
        let slow = at("Walk") * 0.5;
        let cycle = space.cycle(&space.weights(slow, 0.0), slow, duration);
        assert!((cycle - duration("Walk")).abs() < 1e-3, "cycle {cycle}");
        // Alone, a clip's stride over one cycle is the speed.
        for name in ["Walk", "Run"] {
            let speed = at(name);
            let cycle = space.cycle(&space.weights(speed, 0.0), speed, duration);
            assert!((stride(name) / cycle - speed).abs() < 1e-3, "{name}");
        }
        // Mixed, both clips put each foot down and lift it together.
        let between = space.weights(3.5, 0.0);
        assert_eq!(between.len(), 2);
        let sync = space.sync(&between).unwrap();
        let contacts = |name: &str| {
            space
                .points
                .iter()
                .find(|p| p.clip == name)
                .unwrap()
                .contacts
                .clone()
        };
        assert_eq!(contacts("Walk").len(), 2);
        assert!(contacts("Idle").is_empty());
        for step in 0..200 {
            let phase = step as f32 / 50.0;
            let down = |name: &str| {
                let local = sync.local(name, phase).unwrap().rem_euclid(1.0);
                contacts(name)
                    .iter()
                    .map(|&[plant, lift]| {
                        let band = crate::foot_plant::StanceBand {
                            start: plant,
                            end: lift,
                        };
                        band.contains(local)
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(down("Walk"), down("Run"), "at {phase}");
        }
        // The shared clock never steps back.
        let mut last = f32::MIN;
        for step in 0..400 {
            let local = sync.local("Run", step as f32 / 100.0).unwrap();
            assert!(local >= last - 1e-5, "stepped back at {step}");
            last = local;
        }
        assert!(sync.local("Idle", 0.5).is_none());
        // Faster than Run plays it quicker; standing still steps nowhere.
        assert!(space.cycle(&space.weights(8.0, 0.0), 8.0, duration) < duration("Run"));
        assert_eq!(space.cycle(&space.weights(0.0, 0.0), 0.0, duration), 0.0);

        // Strides survive a save, and a blend without them is unchanged.
        let json = serde_json::to_string(&space).unwrap();
        assert!(json.contains("stride"));
        let mut plain = space.clone();
        plain.points.iter_mut().for_each(|p| p.stride = 0.0);
        assert!(!serde_json::to_string(&plain).unwrap().contains("stride"));
        assert!(!plain.own_clock(idle));
        let mixed = plain.weights(2.5, 0.0);
        let old: f32 = mixed
            .iter()
            .map(|&(i, w)| duration(&plain.points[i].clip) * w)
            .sum();
        assert_eq!(plain.cycle(&mixed, 2.5, duration), old);
    }

    #[test]
    fn gait_sounds_use_exclusive_start_and_inclusive_end_across_wraps() {
        let mut space: BlendSpace = serde_json::from_str(
            r#"{
            "gait_sounds":[
                {"id":"right","phase":0.5,"sound":"assets/boots.wav"},
                {"id":"left","phase":0,"sound":"assets/boots.wav"},
                {"id":"jingle","phase":0.5,"sound":"assets/jingle.ogg"}
            ]
        }"#,
        )
        .unwrap();
        space.normalize();
        let hits = |from, to| {
            space
                .gait_sounds_between(from, to)
                .unwrap()
                .map(|cue| cue.id.as_str())
                .collect::<Vec<_>>()
        };
        assert!(hits(0., 0.).is_empty());
        assert_eq!(hits(0.375, 0.5), ["right", "jingle"]);
        assert_eq!(hits(0.5, 1.), ["left"]);
        assert_eq!(hits(1., 2.), ["right", "jingle", "left"]);
        assert!(space.gait_sounds_between(1., 0.5).is_none());
        assert!(space.gait_sounds_between(0., f32::NAN).is_none());
        assert!(space.gait_sounds_between(0., f32::MAX).is_none());
        let splits = [0., 0.125, 0.375, 0.5, 0.75, 1., 1.125, 1.375, 1.5, 2.];
        for (i, &a) in splits.iter().enumerate() {
            for (j, &b) in splits.iter().enumerate().skip(i + 1) {
                for &c in &splits[j + 1..] {
                    assert_eq!(hits(a, c), [hits(a, b), hits(b, c)].concat());
                }
            }
        }
    }

    #[test]
    fn gait_sounds_preserve_old_blends_and_keep_only_valid_unique_steps() {
        let mut space: BlendSpace = serde_json::from_str(r#"{"x":"speed"}"#).unwrap();
        assert!(
            serde_json::to_value(&space)
                .unwrap()
                .get("gait_sounds")
                .is_none()
        );
        for (id, phase, sound) in [
            (" foot ", 0.25, " assets/step.wav "),
            ("foot", 0.75, "assets/repeat.wav"),
            ("", 0., "assets/missing-id.wav"),
            ("late", 1., "assets/late.wav"),
            ("bad", f32::NAN, "assets/bad.wav"),
            ("outside", 0., "../outside.wav"),
            ("image", 0., "assets/mist.png"),
        ] {
            space.gait_sounds.push(GaitSound {
                id: id.into(),
                phase,
                sound: sound.into(),
            });
        }
        assert!(!space.normalize_gait_sounds());
        assert_eq!(space.gait_sounds.len(), 1);
        assert_eq!(space.gait_sounds[0].id, "foot");
        assert_eq!(space.gait_sounds[0].sound, "assets/step.wav");
        for i in 0..MAX_GAIT_SOUNDS {
            space.gait_sounds.push(GaitSound {
                id: format!("extra-{i}"),
                ..space.gait_sounds[0].clone()
            });
        }
        assert!(!space.normalize_gait_sounds());
        assert_eq!(
            space.gait_sounds_between(0., 4.).unwrap().count(),
            MAX_GAIT_SOUNDS * 4
        );
        let loaded: BlendSpace =
            serde_json::from_value(serde_json::to_value(&space).unwrap()).unwrap();
        assert_eq!(loaded, space);
    }

    #[test]
    fn a_blend_space_mixes_its_neighbours() {
        let point = |clip: &str, x: f32, y: f32| BlendPoint {
            clip: clip.to_string(),
            x,
            y,
            ..Default::default()
        };
        let line = BlendSpace {
            gait_sounds: Vec::new(),
            x: "speed".to_string(),
            y: String::new(),
            points: vec![
                point("Run", 6.0, 0.0),
                point("Idle", 0.0, 0.0),
                point("Walk", 2.0, 0.0),
            ],
        };
        assert_eq!(line.weights(-1.0, 0.0), vec![(1, 1.0)]);
        assert_eq!(line.weights(9.0, 0.0), vec![(0, 1.0)]);
        let mid = line.weights(4.0, 0.0);
        assert_eq!(mid, vec![(0, 0.5), (2, 0.5)]);
        let near_walk = line.weights(1.5, 0.0);
        assert!((near_walk[0].1 - 0.25).abs() < 1e-5 && near_walk[0].0 == 1);

        let square = BlendSpace {
            gait_sounds: Vec::new(),
            x: "x".to_string(),
            y: "y".to_string(),
            points: vec![
                point("Idle", 0.0, 0.0),
                point("Forward", 0.0, 1.0),
                point("Left", -1.0, 0.0),
                point("Right", 1.0, 0.0),
            ],
        };
        // Standing on a point plays it alone; between two shares them.
        assert_eq!(square.weights(0.0, 1.0), vec![(1, 1.0)]);
        let between = square.weights(0.5, 0.0);
        let share = |i| between.iter().find(|w| w.0 == i).map_or(0.0, |w| w.1);
        assert!((share(0) - 0.5).abs() < 1e-5 && (share(3) - 0.5).abs() < 1e-5);
        assert_eq!(share(1) + share(2), 0.0);

        let mut state: AnimationState = serde_json::from_value(serde_json::json!({
            "name": "Move",
            "blend": {"x": " speed ", "points": [{"clip": " Walk "}, {"clip": ""}]}
        }))
        .unwrap();
        state.normalize();
        assert_eq!(state.clip, "Walk");
        let space = state.blend.unwrap();
        assert_eq!((space.x.as_str(), space.points.len()), ("speed", 1));
    }

    #[test]
    fn a_models_locomotion_clips_become_one_blend_with_a_jump() {
        let clip = |name: &str, seconds: f32| crate::pipeline::ModelClip {
            name: name.to_string(),
            seconds,
        };
        let mut spec: AnimationSpec = serde_json::from_str("{}").unwrap();
        spec.add_model_clips(&[
            clip("Idle", 2.0),
            clip("Walk", 1.0),
            clip("Run", 0.6),
            clip("Jump", 0.8),
        ]);
        assert!(spec.add_locomotion(5.0, 8.0));
        assert!(!spec.add_locomotion(5.0, 8.0), "once");
        assert_eq!(spec.initial, LOCOMOTION);
        let moving = spec.find_state(LOCOMOTION).unwrap();
        let space = moving.blend.as_ref().unwrap();
        let at: Vec<(&str, f32)> = space
            .points
            .iter()
            .map(|p| (p.clip.as_str(), p.x))
            .collect();
        assert_eq!(at, vec![("Idle", 0.0), ("Walk", 5.0), ("Run", 8.0)]);
        assert_eq!(moving.transitions[0].to, "Jump");
        let jump = spec.find_state("Jump").unwrap();
        assert!(jump.next.is_empty());
        assert_eq!(jump.transitions.last().unwrap().to, LOCOMOTION);
        let mut lone: AnimationSpec = serde_json::from_str("{}").unwrap();
        lone.add_model_clips(&[clip("Idle", 2.0), clip("Wave", 1.0)]);
        assert!(!lone.add_locomotion(5.0, 8.0));
    }
}
