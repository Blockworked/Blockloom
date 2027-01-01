//! The whole exhibit on one sheet for the editor's panel: every signal and
//! every journey on a chart, and under it what each question comes to.

use crate::exact::{Ratio, TooFine};
use crate::glyph;
use crate::model::{Model, Problem, show};
use crate::path::Event;
use crate::puzzle::{Review, wording};
use crate::space::course::Way;
use crate::space::setup::{Moves, Place, Setup};
use crate::space::vector::V3;
use serde_json::{Value, json};

const WIDE: i32 = 720;
const PAPER: [u8; 3] = [18, 21, 30];
const INK: [u8; 3] = [232, 232, 222];
const DIM: [u8; 3] = [62, 68, 84];
const WARN: [u8; 3] = [240, 170, 80];

struct Sheet {
    wide: i32,
    tall: i32,
    /// Which color each dot is, so a dot costs one byte until the end.
    dots: Vec<u8>,
    colors: Vec<[u8; 3]>,
}

impl Sheet {
    fn new(wide: i32, tall: i32) -> Sheet {
        Sheet {
            wide,
            tall,
            dots: vec![0; (wide * tall) as usize],
            colors: vec![PAPER],
        }
    }

    fn fill(&mut self, x: i32, y: i32, wide: i32, tall: i32, color: [u8; 3]) {
        let ink = match self.colors.iter().position(|c| *c == color) {
            Some(ink) => ink,
            None => {
                self.colors.push(color);
                self.colors.len() - 1
            }
        };
        let (from, to) = (x.clamp(0, self.wide), (x + wide).clamp(0, self.wide));
        for row in y.max(0)..(y + tall).min(self.tall) {
            let start = (row * self.wide) as usize;
            self.dots[start + from as usize..start + to as usize].fill(ink as u8);
        }
    }

    fn line(&mut self, a: (f64, f64), b: (f64, f64), thick: i32, color: [u8; 3]) {
        let steps = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().max(1.0);
        for i in 0..=steps as i32 {
            let share = f64::from(i) / steps;
            let x = a.0 + (b.0 - a.0) * share;
            let y = a.1 + (b.1 - a.1) * share;
            self.fill(
                x.round() as i32 - thick / 2,
                y.round() as i32 - thick / 2,
                thick,
                thick,
                color,
            );
        }
    }

    fn write(&mut self, x: i32, y: i32, size: i32, text: &str, color: [u8; 3]) {
        glyph::blocks(text, |column, row, long, tall| {
            self.fill(
                x + column * size,
                y + row * size,
                long * size,
                tall * size,
                color,
            );
        });
    }

    /// Writes and breaks between words. Answers how tall it came out.
    fn paragraph(&mut self, x: i32, y: i32, size: i32, text: &str, color: [u8; 3]) -> i32 {
        let rows = wrapped(text, (self.wide - x - 16) / (glyph::STEP * size));
        for (i, row) in rows.iter().enumerate() {
            self.write(x, y + i as i32 * 10 * size, size, row, color);
        }
        rows.len() as i32 * 10 * size
    }

    fn answer(self) -> Value {
        let inks: Vec<String> = (self.colors.iter())
            .map(|[r, g, b]| format!("{r:02x}{g:02x}{b:02x}"))
            .collect();
        let mut rgb = String::with_capacity(self.dots.len() * 6);
        for dot in &self.dots {
            rgb.push_str(&inks[usize::from(*dot)]);
        }
        let mut answer = json!({"width": self.wide, "height": self.tall});
        answer["rgb"] = Value::String(rgb);
        answer
    }
}

fn wrapped(text: &str, room: i32) -> Vec<String> {
    let mut rows: Vec<String> = vec![String::new()];
    for word in text.split_whitespace() {
        let last = rows.last_mut().expect("there is always a row");
        let long = last.chars().count() + word.chars().count() + 1;
        if last.is_empty() {
            last.push_str(word);
        } else if long <= room.max(1) as usize {
            last.push(' ');
            last.push_str(word);
        } else {
            rows.push(word.to_string());
        }
    }
    rows
}

fn srgb(color: [f32; 3]) -> [u8; 3] {
    color.map(|c| {
        let c = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (c.clamp(0.0, 1.0) * 255.0).round() as u8
    })
}

/// What the panel says, a line each, with whether it needs a fix. `reviews`
/// holds one for each of the model's questions.
pub fn lines(model: &Model, reviews: &[Review]) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for (question, found) in model.questions.iter().zip(reviews) {
        if let Some(wrong) = &found.wrong {
            out.push((wrong.clone(), true));
            continue;
        }
        let when = match found.settles.known {
            Some((at, _)) => format!(
                "{} can tell from beat {}",
                model.observers[question.at].name,
                show(at)
            ),
            None => format!("{} never can", model.observers[question.at].name),
        };
        out.push((
            format!(
                "{}: {} {}. {when}.",
                found.title,
                wording(model, question),
                found.answer
            ),
            false,
        ));
        for note in &found.notes {
            out.push((format!("  {note}"), false));
        }
    }
    if model.questions.is_empty() {
        out.push((
            "No question yet: add Signal question to an actor".into(),
            false,
        ));
    }
    out
}

pub fn problems(problems: &[Problem]) -> Value {
    let mut sheet = Sheet::new(WIDE, 60 + problems.len().min(12) as i32 * 40);
    sheet.write(16, 16, 2, "Needs a fix before it can run", WARN);
    let mut y = 48;
    for problem in problems.iter().take(12) {
        y += sheet.paragraph(16, y, 1, &problem.text, INK) + 8;
    }
    sheet.answer()
}

pub fn chart(model: &Model, said: &[(String, bool)]) -> Result<Value, TooFine> {
    let room = (WIDE - 32) / glyph::STEP;
    let under: i32 = said
        .iter()
        .map(|(line, _)| wrapped(line, room).len() as i32 * 10 + 6)
        .sum();
    let (top, tall) = (54, 360);
    let mut sheet = Sheet::new(WIDE, (top + tall + 40 + under).min(1024));
    let title = if model.variant == 0 {
        "As placed".to_string()
    } else {
        format!("Puzzle {}", model.variant)
    };
    sheet.write(16, 14, 2, &title, INK);

    let mut ends: Vec<f64> = model.lamps.iter().map(|lamp| lamp.x.approx()).collect();
    for observer in &model.observers {
        ends.push(observer.path.place(Ratio::ZERO)?.approx());
        ends.extend(observer.path.legs().iter().map(|leg| leg.to.x.approx()));
    }
    let low = ends.iter().copied().fold(f64::INFINITY, f64::min);
    let high = ends.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let across = f64::from(WIDE - 120) / (high - low).max(0.1);
    let down = f64::from(tall) / model.length.approx();
    let spot = |event: Event| {
        (
            70.0 + (event.x.approx() - low) * across,
            f64::from(top) + event.t.approx() * down,
        )
    };
    let whole = model.length.approx() as i64;
    let every = (1..).find(|n| whole / n <= 20).unwrap_or(1);
    for beat in (0..=whole).step_by(every as usize) {
        let y = (f64::from(top) + beat as f64 * down).round() as i32;
        sheet.fill(44, y, WIDE - 60, 1, DIM);
        sheet.write(16, y - 3, 1, &beat.to_string(), INK);
    }
    for (o, observer) in model.observers.iter().enumerate() {
        let color = srgb(observer.color);
        let mut knots = vec![Ratio::ZERO, model.length];
        for leg in observer.path.legs() {
            knots.extend([leg.from.t, leg.to.t]);
        }
        knots.retain(|t| *t <= model.length);
        knots.sort();
        for pair in knots.windows(2) {
            let (a, b) = (observer.path.event(pair[0])?, observer.path.event(pair[1])?);
            sheet.line(spot(a), spot(b), 3, color);
        }
        for signal in &model.signals {
            let lamp = srgb(model.lamps[signal.lamp].color);
            let (from, to) = (spot(signal.sent), spot(signal.arrives[o]));
            sheet.line(from, to, 1, lamp);
            sheet.fill(from.0 as i32 - 4, from.1 as i32 - 4, 9, 9, lamp);
            sheet.fill(to.0 as i32 - 2, to.1 as i32 - 2, 5, 5, INK);
        }
        let end = spot(observer.path.event(model.length)?);
        let left = end.0 as i32 - glyph::width(&observer.name) / 2;
        sheet.write(left, top + tall + 8, 1, &observer.name, color);
    }
    for lamp in &model.lamps {
        let (x, _) = spot(Event::new(Ratio::ZERO, lamp.x));
        let left = x as i32 - glyph::width(&lamp.name) / 2;
        sheet.write(left, top - 14, 1, &lamp.name, srgb(lamp.color));
    }
    let mut y = top + tall + 30;
    for (line, wrong) in said {
        y += sheet.paragraph(16, y, 1, line, if *wrong { WARN } else { INK }) + 6;
    }
    Ok(sheet.answer())
}

const HOLE: [u8; 3] = [0, 0, 0];
const EDGE: [u8; 3] = [110, 150, 235];

fn goes_round(place: &Place) -> bool {
    matches!(place.moves, Moves::Set(c) if c.way != Way::Still)
}

/// A scene's space from above, and under it what it comes to.
pub fn space(setup: &Setup, said: &[String]) -> Value {
    let (top, tall) = (46, 340);
    let deep = |size: i32| -> i32 {
        let room = (WIDE - 32) / (glyph::STEP * size);
        let rows = said.iter().map(|line| wrapped(line, room).len() as i32);
        top + tall + 20 + rows.map(|n| n * 10 * size + 8).sum::<i32>()
    };
    // A crowded scene is written smaller, as the panel takes 1024 at most.
    let letters = if deep(2) <= 1024 { 2 } else { 1 };
    let mut sheet = Sheet::new(WIDE, deep(letters).min(1024));
    sheet.write(16, 14, 2, "From above, +x to the right", INK);
    let mut marks: Vec<(V3, &str, [u8; 3])> = (setup.places.iter())
        .map(|p| (p.at, p.name.as_str(), INK))
        .collect();
    marks.extend(setup.ship.iter().map(|s| (s.at, s.name.as_str(), WARN)));
    let size = setup.space.hole.map_or(0.0, |h| h.size);
    let mut ends = [(0.0f64, 0.0f64); 2];
    for (n, axis) in [0, 2].into_iter().enumerate() {
        let of = |v: V3| v.0[axis];
        let mut all: Vec<f64> = marks.iter().map(|(at, ..)| of(*at)).collect();
        for place in &setup.places {
            if goes_round(place) {
                let far = (place.at - setup.middle).length();
                all.extend([of(setup.middle) - far, of(setup.middle) + far]);
            }
        }
        if setup.space.hole.is_some() {
            all.extend([of(setup.middle) - 3.0 * size, of(setup.middle) + 3.0 * size]);
        }
        ends[n] = (
            all.iter().copied().fold(f64::INFINITY, f64::min),
            all.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        );
    }
    let long = |n: usize| (ends[n].1 - ends[n].0).max(1.0);
    let scale = (f64::from(WIDE - 160) / long(0)).min(f64::from(tall - 60) / long(1));
    let spot = |x: f64, z: f64| {
        (
            f64::from(WIDE) / 2.0 + (x - (ends[0].0 + ends[0].1) / 2.0) * scale,
            f64::from(top + tall / 2) + (z - (ends[1].0 + ends[1].1) / 2.0) * scale,
        )
    };
    let middle = setup.middle;
    let mut ring = |far: f64, color: [u8; 3], filled: bool| {
        let (x, y) = spot(middle.0[0], middle.0[2]);
        let r = far * scale;
        if filled {
            for row in -(r as i32)..=r as i32 {
                let half = (r * r - f64::from(row * row)).max(0.0).sqrt() as i32;
                sheet.fill(x as i32 - half, y as i32 + row, 2 * half, 1, color);
            }
        }
        let at = |i: i32| {
            let (sin, cos) = (f64::from(i) * std::f64::consts::TAU / 96.0).sin_cos();
            (x + r * cos, y + r * sin)
        };
        for i in 0..96 {
            sheet.line(at(i), at(i + 1), 1, if filled { EDGE } else { color });
        }
    };
    if setup.space.hole.is_some() {
        ring(3.0 * size, DIM, false);
        ring(1.5 * size, DIM, false);
        ring(size, HOLE, true);
    }
    for place in &setup.places {
        if goes_round(place) {
            ring((place.at - middle).length(), DIM, false);
        }
    }
    // Names that would run into each other go one under the other.
    let mut taken: Vec<(i32, i32, i32)> = Vec::new();
    for (at, name, color) in marks {
        let (x, y) = spot(at.0[0], at.0[2]);
        let (x, y) = (x as i32, y as i32);
        sheet.fill(x - 3, y - 3, 7, 7, color);
        let wide = glyph::width(name);
        let left = (x + 8).min(WIDE - wide - 8);
        let mut row = y - 3;
        while (taken.iter())
            .any(|(l, w, r)| (*r - row).abs() < 10 && left < l + w && *l < left + wide)
        {
            row += 10;
        }
        taken.push((left, wide, row));
        sheet.write(left, row, 1, name, color);
    }
    let mut y = top + tall + 14;
    for line in said {
        y += sheet.paragraph(16, y, letters, line, INK) + 8;
    }
    sheet.answer()
}
