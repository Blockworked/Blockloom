//! The exhibit as things to look at.
//!
//! The rail stands at the back and the floor in front of it is the past: a
//! step toward the player is a beat later. All of it is drawn from a [`Log`]
//! and the clocks whose light has come, so a place that has sent nothing yet
//! stays under the fog. Only the creator's own view shows everything.

use crate::exact::{Ratio, TooFine};
use crate::glyph;
use crate::model::{Ask, Chart, Glyph, Model, Trails, show, show_f};
use crate::path::{Event, Path};
use crate::puzzle::{Log, log};
use crate::run::{Run, View};
use base64::Engine;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

const INK: [f32; 3] = [0.9, 0.9, 0.84];
const DIM: [f32; 3] = [0.3, 0.33, 0.4];
const FRAME: [f32; 3] = [0.035, 0.042, 0.065];
const FLOOR: [f32; 3] = [0.075, 0.1, 0.17];
const FOG: [f32; 4] = [0.004, 0.006, 0.012, 0.82];
const LOST: [f32; 4] = [0.3, 0.035, 0.02, 0.6];
/// Where the floor starts, in front of the rail.
const FRONT: f32 = 0.9;
/// How far the back board and the floor reach past the outermost thing.
const SIDE: f32 = 1.4;
/// How far back the board's writing hangs.
const BOARD: f32 = -1.23;

type Point = [f32; 3];

#[derive(Default)]
struct Sheet {
    positions: Vec<f32>,
    normals: Vec<f32>,
    colors: Vec<f32>,
    indices: Vec<u32>,
    glow: Option<[f32; 3]>,
    clear: bool,
}

impl Sheet {
    fn face(&mut self, corners: [Point; 4], color: [f32; 4]) {
        let side = |a: Point, b: Point| [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let (u, v) = (side(corners[0], corners[1]), side(corners[0], corners[2]));
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let long = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if long < 1e-9 {
            return;
        }
        let first = (self.positions.len() / 3) as u32;
        for corner in corners {
            self.positions.extend(corner);
            self.normals.extend(n.map(|c| c / long));
            self.colors.extend(color);
        }
        self.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
    }

    fn effect(&self, name: &str, origin: [f32; 3]) -> Value {
        let mut mesh = json!({
            "effect": "mesh",
            "name": name,
            "origin": origin,
            "roughness": 0.85,
        });
        let indices = self.indices.iter().map(|v| v.to_le_bytes());
        for (name, list) in [
            ("positions", floats(&self.positions)),
            ("normals", floats(&self.normals)),
            ("colors", floats(&self.colors)),
            ("indices", packed(indices)),
        ] {
            mesh[name] = Value::String(list);
        }
        if let Some(glow) = self.glow {
            mesh["emission"] = json!(glow);
        }
        if self.clear {
            mesh["blend"] = json!("translucent");
        }
        mesh
    }

    fn block(&mut self, from: Point, to: Point, color: [f32; 3]) {
        let c = [color[0], color[1], color[2], 1.0];
        let ([x0, y0, z0], [x1, y1, z1]) = (from, to);
        self.face([[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]], c);
        self.face([[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]], c);
        self.face([[x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0]], c);
        self.face([[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]], c);
        self.face([[x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1]], c);
        self.face([[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]], c);
    }
}

/// Which way writing and flat shapes face.
#[derive(Clone, Copy)]
enum Facing {
    /// Standing, read from the front.
    Front,
    /// Lying on the floor, its top away from the player.
    Floor,
}

impl Facing {
    fn at(self, at: Point, right: f32, up: f32) -> Point {
        match self {
            Facing::Front => [at[0] + right, at[1] + up, at[2]],
            Facing::Floor => [at[0] + right, at[1], at[2] - up],
        }
    }
}

struct Pen<'a> {
    model: &'a Model,
    shown: &'a mut Shown,
    /// What is being drawn, and its sheets so far.
    part: String,
    sheets: BTreeMap<String, Sheet>,
    /// What stands this time, with what it was drawn from.
    parts: BTreeMap<String, u64>,
    effects: Vec<Value>,
    left: f32,
    right: f32,
}

fn clear(color: [f32; 3]) -> [f32; 4] {
    [color[0], color[1], color[2], 1.0]
}

fn lighter(color: [f32; 3], by: f32) -> [f32; 3] {
    color.map(|c| c * by)
}

impl<'a> Pen<'a> {
    fn new(model: &'a Model, shown: &'a mut Shown) -> Pen<'a> {
        let m = model.metres;
        let mut ends = (0.0f32, 0.0f32);
        let mut reach = |x: Ratio| {
            let x = x.approx() as f32 * m;
            ends = (ends.0.min(x), ends.1.max(x));
        };
        for lamp in &model.lamps {
            reach(lamp.x);
        }
        for observer in &model.observers {
            reach(observer.path.place(Ratio::ZERO).unwrap_or(Ratio::ZERO));
            for leg in observer.path.legs() {
                reach(leg.to.x);
            }
        }
        Pen {
            model,
            shown,
            part: String::new(),
            sheets: BTreeMap::new(),
            parts: BTreeMap::new(),
            effects: Vec::new(),
            left: ends.0 - SIDE,
            right: ends.1 + SIDE,
        }
    }

    /// Starts on a part of the picture, which is drawn again only when what
    /// it is `drawn from` has changed. Answers whether it has.
    fn part(&mut self, name: impl Into<String>, drawn_from: impl Hash) -> bool {
        self.put_down();
        self.part = name.into();
        let mut sum = DefaultHasher::new();
        drawn_from.hash(&mut sum);
        let sum = sum.finish();
        self.parts.insert(self.part.clone(), sum);
        self.shown.parts.get(&self.part) != Some(&sum)
    }

    /// Sends the sheets of the part just drawn.
    fn put_down(&mut self) {
        for (name, sheet) in std::mem::take(&mut self.sheets) {
            if !sheet.indices.is_empty() {
                self.effects.push(sheet.effect(&name, self.model.origin));
                self.shown.fresh.insert(name, self.part.clone());
            }
        }
    }

    fn sheet(&mut self, name: &str) -> &mut Sheet {
        self.sheets
            .entry(format!("{}-{name}", self.part))
            .or_default()
    }

    /// Things lit by the scene.
    fn plain(&mut self) -> &mut Sheet {
        self.sheet("plain")
    }

    /// Things that shine in one color, whatever the light.
    fn lit(&mut self, name: &str, color: [f32; 3], strength: f32) -> &mut Sheet {
        let sheet = self.sheet(name);
        sheet.glow = Some(lighter(color, strength));
        sheet
    }

    fn lamp_ink(&mut self, lamp: usize) -> &mut Sheet {
        let color = self.model.lamps[lamp].color;
        self.lit(&format!("lamp-{lamp}"), color, 1.4)
    }

    fn observer_ink(&mut self, observer: usize) -> &mut Sheet {
        let color = self.model.observers[observer].color;
        self.lit("observer", color, 0.9)
    }

    fn ink(&mut self) -> &mut Sheet {
        self.lit("ink", INK, 0.55)
    }

    fn faint(&mut self) -> &mut Sheet {
        self.lit("faint", DIM, 0.3)
    }

    fn x(&self, x: Ratio) -> f32 {
        x.approx() as f32 * self.model.metres
    }

    fn z(&self, t: Ratio) -> f32 {
        FRONT + t.approx() as f32 * self.model.depth
    }

    fn spot(&self, event: Event, above: f32) -> Point {
        [self.x(event.x), above, self.z(event.t)]
    }

    /// A strip between two places on the floor.
    fn strip(sheet: &mut Sheet, a: Point, b: Point, wide: f32, color: [f32; 3]) {
        let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
        let long = (dx * dx + dz * dz).sqrt();
        if long < 1e-5 {
            return;
        }
        let (px, pz) = (dz / long * wide * 0.5, -dx / long * wide * 0.5);
        let at = |p: Point, side: f32| [p[0] + px * side, p[1], p[2] + pz * side];
        sheet.face(
            [at(a, 1.0), at(a, -1.0), at(b, -1.0), at(b, 1.0)],
            clear(color),
        );
    }

    fn write(sheet: &mut Sheet, text: &str, at: Point, tall: f32, facing: Facing, color: [f32; 3]) {
        let dot = tall / glyph::TALL as f32;
        let left = glyph::width(text) as f32 * dot * -0.5;
        glyph::blocks(text, |x, row, long, rows| {
            let (x0, x1) = (left + x as f32 * dot, left + (x + long) as f32 * dot);
            let y1 = tall * 0.5 - row as f32 * dot;
            let y0 = y1 - dot * rows as f32;
            sheet.face(
                [
                    facing.at(at, x0, y0),
                    facing.at(at, x1, y0),
                    facing.at(at, x1, y1),
                    facing.at(at, x0, y1),
                ],
                clear(color),
            );
        });
    }

    /// A lamp's shape, flat.
    fn shape(sheet: &mut Sheet, shape: Glyph, at: Point, r: f32, facing: Facing, color: [f32; 3]) {
        let c = clear(color);
        let p = |x: f32, y: f32| facing.at(at, x * r, y * r);
        match shape {
            Glyph::Square => {
                sheet.face([p(-0.8, -0.8), p(0.8, -0.8), p(0.8, 0.8), p(-0.8, 0.8)], c);
            }
            Glyph::Diamond => sheet.face([p(0.0, -1.1), p(1.1, 0.0), p(0.0, 1.1), p(-1.1, 0.0)], c),
            Glyph::Triangle => {
                sheet.face([p(-1.0, -0.8), p(1.0, -0.8), p(0.0, 1.0), p(0.0, 1.0)], c);
            }
            Glyph::Bar => sheet.face(
                [p(-0.35, -1.1), p(0.35, -1.1), p(0.35, 1.1), p(-0.35, 1.1)],
                c,
            ),
            Glyph::Cross => {
                sheet.face([p(-1.0, -0.3), p(1.0, -0.3), p(1.0, 0.3), p(-1.0, 0.3)], c);
                sheet.face([p(-0.3, 0.3), p(0.3, 0.3), p(0.3, 1.0), p(-0.3, 1.0)], c);
                sheet.face(
                    [p(-0.3, -1.0), p(0.3, -1.0), p(0.3, -0.3), p(-0.3, -0.3)],
                    c,
                );
            }
            Glyph::Circle => Self::ring(sheet, at, 0.0, r, facing, color, 14),
        }
    }

    fn ring(
        sheet: &mut Sheet,
        at: Point,
        inner: f32,
        outer: f32,
        facing: Facing,
        color: [f32; 3],
        sides: usize,
    ) {
        let turn = |i: usize, r: f32| {
            let a = i as f32 / sides as f32 * std::f32::consts::TAU;
            facing.at(at, a.cos() * r, a.sin() * r)
        };
        // A full circle takes two sides to a face. `sides` is even for one.
        if inner <= 0.0 {
            for i in (0..sides).step_by(2) {
                let edge = [turn(i, outer), turn(i + 1, outer), turn(i + 2, outer)];
                sheet.face([at, edge[0], edge[1], edge[2]], clear(color));
            }
            return;
        }
        let mut last = (turn(0, inner), turn(0, outer));
        for i in 1..=sides {
            let next = (turn(i, inner), turn(i, outer));
            sheet.face([last.0, last.1, next.1, next.0], clear(color));
            last = next;
        }
    }

    /// The hall itself: rail, floor, lanes, beats and the back board.
    fn hall(&mut self) {
        let (l, r) = (self.left, self.right);
        let end = self.z(self.model.length);
        let plain = self.plain();
        plain.block([l, 0.0, -0.25], [r, 0.12, 0.25], FRAME);
        plain.block([l, 0.12, -0.03], [r, 0.16, 0.03], DIM);
        plain.block([l, 0.0, FRONT - 0.2], [r, 0.02, end + 0.3], FLOOR);
        plain.block([l, 3.35, -1.35], [r, 5.5, -1.25], FRAME);
        for x in [l, r - 0.12] {
            plain.block([x, 0.0, -1.35], [x + 0.12, 3.35, -1.25], FRAME);
        }
        let whole = self.model.length.approx() as i64;
        // Few enough numbers to read from the far end.
        let every = [1, 2, 5, 10, 20]
            .into_iter()
            .find(|n| whole / n <= 12)
            .unwrap_or(25);
        for beat in 0..=whole {
            let z = self.z(Ratio::whole(beat));
            let strong = beat % every == 0;
            let wide = if strong { 0.022 } else { 0.008 };
            let sheet = self.faint();
            Self::strip(sheet, [l + 0.5, 0.024, z], [r, 0.024, z], wide, DIM);
            if strong {
                let tall = (0.3f32).min(self.model.depth * every as f32 * 0.8);
                let at = [l + 0.22, 0.026, z];
                let text = beat.to_string();
                Self::write(self.ink(), &text, at, tall, Facing::Floor, INK);
            }
        }
        let model = self.model;
        for (i, lamp) in model.lamps.iter().enumerate() {
            let x = self.x(lamp.x);
            let plain = self.plain();
            plain.block([x - 0.05, 0.12, -0.72], [x + 0.05, 1.55, -0.62], DIM);
            let color = lighter(lamp.color, 0.35);
            Self::strip(
                self.plain(),
                [x, 0.027, FRONT],
                [x, 0.027, end],
                0.05,
                color,
            );
            Self::write(
                self.ink(),
                &lamp.name,
                [x, 2.85, -0.66],
                0.32,
                Facing::Front,
                INK,
            );
            let _ = i;
        }
    }

    /// A lamp's head: dark glass, or shining.
    fn lamp(&mut self, lamp: usize, shines: bool) {
        let (x, shape, color) = {
            let l = &self.model.lamps[lamp];
            (self.x(l.x), l.glyph, l.color)
        };
        let at = [x, 2.1, -0.6];
        Self::ring(
            self.plain(),
            [x, 2.1, -0.63],
            0.0,
            0.54,
            Facing::Front,
            FRAME,
            20,
        );
        if shines {
            let sheet = self.lamp_ink(lamp);
            Self::shape(sheet, shape, at, 0.38, Facing::Front, color);
            Self::ring(sheet, at, 0.48, 0.56, Facing::Front, color, 20);
        } else {
            let sheet = self.plain();
            Self::shape(sheet, shape, at, 0.38, Facing::Front, lighter(color, 0.3));
        }
    }

    /// A clock on the rail: its own count, and whether this is the clock
    /// itself or only the light from it.
    fn clock(&mut self, observer: usize, at: Ratio, reads: f64, own: bool, aside: f32) {
        let color = self.model.observers[observer].color;
        let name = &self.model.observers[observer].name;
        let (x, y, z) = (self.x(at), 1.3 + aside, 0.3);
        let place = (own, x.to_bits(), aside.to_bits());
        if self.part(format!("clock-{observer}"), place) {
            let plain = self.plain();
            plain.block([x - 0.3, 0.16, -0.16], [x + 0.3, 0.3, 0.16], DIM);
            plain.block([x - 0.03, 0.3, 0.0], [x + 0.03, y - 0.5, 0.06], DIM);
            let back = [x, y, z - 0.03];
            Self::ring(plain, back, 0.0, 0.64, Facing::Front, FRAME, 24);
            let inner = if own { 0.53 } else { 0.6 };
            let sheet = self.observer_ink(observer);
            Self::ring(sheet, [x, y, z], inner, 0.64, Facing::Front, color, 24);
            let ticks = self.faint();
            for hour in 0..12 {
                let a = hour as f32 / 12.0 * std::f32::consts::TAU;
                let p = [x + a.sin() * 0.46, y + a.cos() * 0.46, z];
                Self::shape(ticks, Glyph::Diamond, p, 0.028, Facing::Front, INK);
            }
            let words = if own { "OWN" } else { "SEEN" };
            let sheet = self.ink();
            Self::write(sheet, words, [x, y - 0.24, z], 0.14, Facing::Front, INK);
            Self::write(sheet, name, [x, y + 0.82, z], 0.24, Facing::Front, INK);
        }
        let tenths = (reads * 10.0).round() as i64;
        if self.part(format!("reading-{observer}"), (place, tenths)) {
            let text = format!("{:.1}", tenths as f64 / 10.0);
            let at = [x, y - 0.84, z];
            Self::write(self.ink(), &text, at, 0.3, Facing::Front, INK);
        }
        if self.part(format!("hand-{observer}"), (place, reads.to_bits())) {
            // Once round is twelve beats.
            let a = (reads / 12.0).fract() as f32 * std::f32::consts::TAU;
            let (sin, cos) = a.sin_cos();
            let tip = |along: f32, side: f32| {
                [
                    x + sin * along + cos * side,
                    y + cos * along - sin * side,
                    z + 0.01,
                ]
            };
            let hand = [
                tip(-0.07, -0.028),
                tip(-0.07, 0.028),
                tip(0.42, 0.028),
                tip(0.42, -0.028),
            ];
            // Both ways round, so it shows whichever way it has turned.
            let sheet = self.ink();
            sheet.face(hand, clear(INK));
            sheet.face([hand[3], hand[2], hand[1], hand[0]], clear(INK));
        }
    }

    /// Where someone went, up to one moment, with a bead for each beat of
    /// their own clock.
    fn way(&mut self, observer: usize, until: Ratio, own: bool) -> Result<(), TooFine> {
        let model = self.model;
        let wide = if own { 0.09 } else { 0.04 };
        let path = &model.observers[observer].path;
        let color = model.observers[observer].color;
        let ticks = path.gained(Ratio::ZERO, until)?.approx().floor() as i64;
        if self.part(format!("ticks-{observer}"), (own, ticks)) {
            for bead in beads(path, until) {
                let p = self.spot(path.event(bead)?, 0.042);
                let sheet = self.observer_ink(observer);
                Self::shape(sheet, Glyph::Diamond, p, wide, Facing::Floor, color);
            }
        }
        if !self.part(format!("way-{observer}"), (own, until)) {
            return Ok(());
        }
        let mut turns = vec![Ratio::ZERO];
        for leg in path.legs() {
            turns.extend([leg.from.t, leg.to.t]);
        }
        turns.push(until);
        turns.retain(|t| t.sign() >= 0 && *t <= until);
        turns.sort();
        turns.dedup();
        for pair in turns.windows(2) {
            let (a, b) = (path.event(pair[0])?, path.event(pair[1])?);
            let (a, b) = (self.spot(a, 0.034), self.spot(b, 0.034));
            Self::strip(self.observer_ink(observer), a, b, wide, color);
        }
        Ok(())
    }

    /// The line a signal took, its leaving marked with the lamp's shape and
    /// its coming with a ring.
    fn trail(&mut self, signal: usize, came: Event, full: bool) -> Result<(), TooFine> {
        let model = self.model;
        let lamp = model.signals[signal].lamp;
        let (color, shape, x) = {
            let l = &model.lamps[lamp];
            (l.color, l.glyph, l.x)
        };
        let end = self.spot(came, 0.05);
        if full {
            // From what came: the place of the lamp and how far off it is.
            let left = Event::new(came.t.minus(came.x.minus(x)?.abs())?, x);
            let start = self.spot(left, 0.046);
            let sheet = self.lamp_ink(lamp);
            Self::strip(sheet, start, end, 0.045, color);
            Self::shape(
                sheet,
                shape,
                [start[0], 0.056, start[2]],
                0.17,
                Facing::Floor,
                color,
            );
        }
        let sheet = self.lamp_ink(lamp);
        Self::ring(sheet, end, 0.13, 0.19, Facing::Floor, color, 16);
        Ok(())
    }

    /// Lines of "the same moment" in a chart. They lie straight across for
    /// the hall and slant for someone on the move.
    fn same_moments(&mut self, chart: Chart, through: &[Event]) -> Result<(), TooFine> {
        let model = self.model;
        let slope = chart.speed.approx() as f32 * model.depth / model.metres;
        let (l, r) = (self.left + 0.5, self.right);
        let (top, bottom) = (self.z(Ratio::ZERO), self.z(model.length));
        for event in through {
            let p = self.spot(*event, 0.03);
            let at = |x: f32| [x, 0.03, p[2] + (x - p[0]) * slope];
            // Cut to the floor.
            let (mut a, mut b) = (l, r);
            if slope.abs() > 1e-6 {
                let (s, t) = (p[0] + (top - p[2]) / slope, p[0] + (bottom - p[2]) / slope);
                a = a.max(s.min(t));
                b = b.min(s.max(t));
            }
            let dashes = ((b - a) / 0.3).clamp(0.0, 120.0) as i32;
            for i in 0..dashes {
                let x = a + i as f32 * 0.3;
                Self::strip(self.ink(), at(x), at((x + 0.17).min(b)), 0.024, INK);
            }
        }
        Ok(())
    }

    /// Lays a veil over everything on one side of an observer's view.
    fn veil(&mut self, color: [f32; 4], eye: Event, after: bool) {
        let bottom = self.z(self.model.length) + 0.3;
        let top = FRONT - 0.2;
        let (x0, z0) = (self.x(eye.x), self.z(eye.t));
        let slope = self.model.depth / self.model.metres;
        let edge = |x: f32| z0 - (x - x0).abs() * slope;
        let (l, r) = (self.left, self.right);
        // Where the edge runs off the back of the floor.
        let off = (z0 - top) / slope;
        let mut xs = vec![l, x0, r, x0 - off, x0 + off];
        xs.retain(|x| (l..=r).contains(x));
        xs.sort_by(f32::total_cmp);
        let sheet = self.sheet("veil");
        sheet.clear = true;
        let y = 0.07;
        for pair in xs.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let (ea, eb) = (edge(a).clamp(top, bottom), edge(b).clamp(top, bottom));
            let (near, far) = if after {
                ((bottom, bottom), (ea, eb))
            } else {
                ((ea, eb), (top, top))
            };
            sheet.face(
                [[a, y, near.0], [b, y, near.1], [b, y, far.1], [a, y, far.0]],
                color,
            );
        }
    }

    /// What the board is headed with, and the beat beside it. The beat is a
    /// part of its own, since it changes most.
    fn title(&mut self, title: &str, count: &str) {
        let room = self.right - self.left - 0.6;
        let tall = fit(&format!("{title}00000"), 0.42, room);
        let dot = tall / glyph::TALL as f32;
        let wide = |text: &str| glyph::width(text) as f32 * dot;
        let space = if count.is_empty() { 0.0 } else { wide("00000") };
        let middle = (self.left + self.right - space) / 2.0;
        if self.part("title", title) {
            let at = [middle, 5.16, BOARD];
            Self::write(self.ink(), title, at, tall, Facing::Front, INK);
        }
        if !count.is_empty() && self.part("count", (title, count)) {
            let from = middle + (wide(title) + wide("  ")) / 2.0;
            let at = [from + wide(count) / 2.0, 5.16, BOARD];
            Self::write(self.ink(), count, at, tall, Facing::Front, INK);
        }
    }

    /// The board over the rail.
    fn board(&mut self, rows: &[(String, Vec<Token>)]) {
        let z = BOARD;
        let room = self.right - self.left;
        for (i, (label, tokens)) in rows.iter().enumerate() {
            let y = 4.3 - i as f32 * 0.68;
            // In from the edge, clear of a screen's panels.
            let (edge, space) = (self.left + 0.3 + room * 0.07, room * 0.27);
            let tall = fit(label, 0.26, space);
            let wide = glyph::width(label) as f32 * tall / glyph::TALL as f32;
            let at = [edge + wide / 2.0, y, z];
            Self::write(self.ink(), label, at, tall, Facing::Front, INK);
            let start = edge + space + 0.3;
            let places = tokens.iter().map(|t| t.place).max().unwrap_or(0) + 1;
            let step = ((self.right - 0.4 - start) / places as f32).min(1.5);
            for token in tokens {
                let x = start + (token.place as f32 + 0.5) * step;
                // Two that share a place stand one over the other.
                let up = token.nth as f32 * 0.32;
                let (shape, color) = {
                    let l = &self.model.lamps[token.lamp];
                    (l.glyph, l.color)
                };
                Self::shape(
                    self.lamp_ink(token.lamp),
                    shape,
                    [x - 0.24, y + up, z],
                    0.15,
                    Facing::Front,
                    color,
                );
                if !token.note.is_empty() {
                    let half = glyph::width(&token.note) as f32 * 0.22 / glyph::TALL as f32 / 2.0;
                    let at = [x + half, y + up, z];
                    Self::write(self.ink(), &token.note, at, 0.22, Facing::Front, INK);
                }
            }
        }
    }

    /// What to send the scene: what was drawn again, and what is gone.
    fn finish(mut self) -> Vec<Value> {
        self.put_down();
        let Shown {
            parts,
            sheets,
            fresh,
        } = self.shown;
        sheets.retain(|name, part| {
            // A part left as it was keeps its sheets.
            let drawn = self.parts.get(part) != parts.get(part);
            let kept = !drawn || fresh.contains_key(name);
            if !kept {
                self.effects
                    .push(json!({"effect": "remove_mesh", "name": name}));
            }
            kept
        });
        sheets.append(fresh);
        *parts = self.parts;
        self.effects
    }
}

/// A lamp's shape on the board: which place in the order, and how many share
/// that place before it.
#[derive(Hash)]
struct Token {
    lamp: usize,
    place: usize,
    nth: usize,
    note: String,
}

/// Places for things in the order of their keys, equal ones sharing one.
fn placed(mut items: Vec<(Ratio, usize, String)>) -> Vec<Token> {
    items.sort();
    let mut tokens: Vec<Token> = Vec::new();
    let mut last: Option<Ratio> = None;
    for (key, lamp, note) in items {
        let (place, nth) = match (tokens.last(), last) {
            (Some(t), Some(k)) if k == key => (t.place, t.nth + 1),
            (Some(t), _) => (t.place + 1, 0),
            _ => (0, 0),
        };
        last = Some(key);
        tokens.push(Token {
            lamp,
            place,
            nth,
            note,
        });
    }
    tokens
}

fn fit(text: &str, tall: f32, room: f32) -> f32 {
    let wide = glyph::width(text).max(1) as f32 / glyph::TALL as f32;
    tall.min(room.max(0.1) / wide)
}

fn packed(words: impl Iterator<Item = [u8; 4]>) -> String {
    let mut bytes = Vec::with_capacity(words.size_hint().0 * 4);
    words.for_each(|word| bytes.extend_from_slice(&word));
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn floats(list: &[f32]) -> String {
    packed(list.iter().map(|v| v.to_le_bytes()))
}

/// The beats at which a carried clock ticks over, up to `until`.
fn beads(path: &Path, until: Ratio) -> Vec<Ratio> {
    let mut found = Vec::new();
    let (mut t, mut reads) = (0.0f64, 0.0f64);
    let end = until.approx();
    let mut next = 1.0;
    while t < end - 1e-9 && found.len() < 400 {
        // Every stretch runs at one rate, so the next tick is a division.
        let here = Ratio::millionths((t * 1e6).round() as i64);
        let leg = path.leg_at(here);
        let rate = leg.map_or(1.0, |leg| leg.rate.approx());
        let stop = leg
            .map(|leg| leg.to.t.approx())
            .or_else(|| {
                path.legs()
                    .iter()
                    .map(|leg| leg.from.t.approx())
                    .find(|from| *from > t + 1e-6)
            })
            .unwrap_or(f64::INFINITY)
            .min(end);
        let tick = t + (next - reads) / rate;
        if tick <= stop + 1e-9 {
            found.push(Ratio::millionths((tick * 1e6).round() as i64));
            reads = next;
            next += 1.0;
            t = tick.max(t + 1e-6);
        } else {
            reads += (stop - t) * rate;
            t = stop.max(t + 1e-6);
        }
    }
    found.retain(|t| *t <= until);
    found
}

/// Which chart the floor's slanting lines are for: the one picked, or the
/// one this observer's open question goes by, or how they move now.
pub fn chart_on_show(model: &Model, run: &Run, view: &View) -> Chart {
    if let Some(chart) = view.chart {
        return chart;
    }
    let asked = |q: &&crate::model::Question| q.at == view.from && q.ask == Ask::SentFirst;
    let open = model
        .questions
        .iter()
        .filter(asked)
        .find(|q| !run.is_solved(&q.title))
        .or_else(|| model.questions.iter().rev().find(asked));
    if let Some(question) = open {
        return question.chart;
    }
    let speed = model.observers[view.from].path.speed_at(view.beat(run));
    Chart {
        of: (speed.sign() != 0).then_some((view.from, 0)),
        speed,
    }
}

/// What the player sees: only what has reached the observer they look from.
pub fn play(
    model: &Model,
    run: &Run,
    view: &View,
    shown: &mut Shown,
) -> Result<Vec<Value>, TooFine> {
    let beat = view.beat(run);
    let record = view.log(model, run)?;
    let who = &model.observers[view.from];
    let eye = who.path.event(beat)?;
    let mut pen = Pen::new(model, shown);
    if pen.part("hall", ()) {
        pen.hall();
    }
    let trails = model.trails == Trails::Always
        || model
            .questions
            .iter()
            .filter(|q| q.at == view.from)
            .all(|q| run.is_solved(&q.title));
    // A lamp shines here while its light is arriving, not when it flashed.
    let shines: Vec<bool> = (model.lamps.iter().enumerate())
        .map(|(i, lamp)| {
            record.seen.iter().any(|(signal, came)| {
                model.signals[*signal].lamp == i
                    && beat.minus(came.t).is_ok_and(|ago| ago < lamp.glow)
            })
        })
        .collect();
    if pen.part("lamps", &shines) {
        for (i, shines) in shines.iter().enumerate() {
            pen.lamp(i, *shines);
        }
    }
    let crowd = |i: usize, x: Ratio, seen: &[(usize, Ratio)]| {
        seen.iter().filter(|(j, at)| *j < i && *at == x).count() as f32 * 2.0
    };
    let mut stood: Vec<(usize, Ratio)> = Vec::new();
    for (i, other) in model.observers.iter().enumerate() {
        let own = i == view.from;
        let seen = if own { eye } else { other.path.seen_from(eye)? };
        // Before beat 0 there was nothing to send its light.
        if seen.t.sign() < 0 {
            continue;
        }
        let reads = other.path.gained(Ratio::ZERO, seen.t)?.approx();
        pen.clock(i, seen.x, reads, own, crowd(i, seen.x, &stood));
        stood.push((i, seen.x));
        pen.way(i, seen.t, own)?;
    }
    let mut left = Vec::new();
    for (signal, came) in &record.seen {
        let x = model.lamps[model.signals[*signal].lamp].x;
        left.push(Event::new(came.t.minus(came.x.minus(x)?.abs())?, x));
    }
    let seen: Vec<usize> = record.seen.iter().map(|(signal, _)| *signal).collect();
    if pen.part("trails", (&seen, view.from, trails)) {
        for (signal, came) in &record.seen {
            pen.trail(*signal, *came, trails)?;
        }
    }
    if trails {
        let chart = chart_on_show(model, run, view);
        if pen.part("moments", (&seen, view.from, chart.speed)) {
            pen.same_moments(chart, &left)?;
        }
    }
    if pen.part("fog", (view.from, beat)) {
        pen.veil(FOG, eye, true);
    }
    if record.from.sign() > 0 && record.from <= beat && pen.part("lost", view.from) {
        pen.veil(LOST, who.path.event(record.from)?, false);
    }
    // Now, as this observer has it.
    if pen.part("now", (view.from, beat)) {
        let now = pen.spot(eye, 0.08);
        Pen::ring(pen.ink(), now, 0.2, 0.26, Facing::Floor, INK, 12);
    }
    // A running beat is written in tenths, a stopped one as it is.
    let count = if view.running {
        format!("{:.1}", beat.approx())
    } else {
        show(beat)
    };
    let replay = if view.replay.is_some() {
        "REPLAY  "
    } else {
        ""
    };
    pen.title(&format!("{replay}FROM {}  BEAT", who.name), &count);
    let came = placed(
        record
            .seen
            .iter()
            .map(|(signal, at)| (at.t, model.signals[*signal].lamp, show(at.t)))
            .collect(),
    );
    let mut rows = vec![(format!("REACHED {}", who.name), came)];
    // The order they left is the answer, so it goes up once that is solved.
    if let Some(question) = model
        .questions
        .iter()
        .find(|q| q.at == view.from && q.ask == Ask::SentFirst && run.is_solved(&q.title))
        && view.replay.is_none()
    {
        let mut order = Vec::new();
        for (signal, event) in seen.iter().zip(&left) {
            if question.about.contains(signal) {
                let key = question.chart.key(*event)?;
                order.push((key, model.signals[*signal].lamp, String::new()));
            }
        }
        rows.push((
            format!("LEFT, FOR {}", model.chart_name(question.chart)),
            placed(order),
        ));
    }
    if pen.part("board", &rows) {
        pen.board(&rows);
    }
    Ok(pen.finish())
}

/// The creator's own view: everything that will happen, all at once.
pub fn plan(model: &Model, shown: &mut Shown) -> Result<Vec<Value>, TooFine> {
    let mut pen = Pen::new(model, shown);
    if pen.part("hall", ()) {
        pen.hall();
    }
    if pen.part("lamps", "all") {
        for i in 0..model.lamps.len() {
            pen.lamp(i, true);
        }
    }
    for (i, observer) in model.observers.iter().enumerate() {
        pen.way(i, model.length, true)?;
        let x = observer.path.place(Ratio::ZERO)?;
        let under = (model.observers[..i].iter())
            .filter(|o| o.path.place(Ratio::ZERO) == Ok(x))
            .count();
        pen.clock(i, x, 0.0, true, under as f32 * 2.0);
    }
    if pen.part("trails", "all") {
        for (signal, s) in model.signals.iter().enumerate() {
            for came in &s.arrives {
                pen.trail(signal, *came, true)?;
            }
        }
    }
    let mut rows = Vec::new();
    let mut asked: Vec<usize> = model.questions.iter().map(|q| q.at).collect();
    asked.sort();
    asked.dedup();
    for at in asked.into_iter().take(2) {
        let record: Log = log(model, at, model.length)?;
        let came = (record.seen.iter())
            .map(|(s, at)| (at.t, model.signals[*s].lamp, show(at.t)))
            .collect();
        rows.push((
            format!("REACHES {}", model.observers[at].name),
            placed(came),
        ));
    }
    let title = format!(
        "CREATOR VIEW  {} BEATS, SIGNAL {} TILES A BEAT",
        show(model.length),
        show_f(model.speed.approx())
    );
    pen.title(&title, "");
    if pen.part("board", &rows) {
        pen.board(&rows);
    }
    Ok(pen.finish())
}

/// What stands in the scene, so only what changed is drawn and sent again.
#[derive(Debug, Default)]
pub struct Shown {
    /// What each part was last drawn from.
    parts: BTreeMap<String, u64>,
    /// Each mesh that stands and the part it belongs to.
    sheets: BTreeMap<String, String>,
    /// The meshes of the picture being drawn.
    fresh: BTreeMap<String, String>,
}

impl Shown {
    /// Nothing it drew stands any more: a scene started, or was opened.
    pub fn forget(&mut self) {
        *self = Shown::default();
    }

    /// Everything is drawn again over what stands: another puzzle is open.
    pub fn redraw(&mut self) {
        self.parts.clear();
    }
}
