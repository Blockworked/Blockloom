//! What the Glows panel shows of an event and how it is written back, with no
//! window about: fields by their path in the event, and the cooling curve as
//! points that can be dragged.

use blockloom_core::luminous::GlowEvent;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    /// From the lowest to the highest it may be.
    Number(f64, f64),
    Text,
    Color,
    Toggle,
    Choice(&'static [(&'static str, &'static str)]),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Field {
    pub label: &'static str,
    /// Where it is in the event.
    pub path: &'static str,
    pub kind: Kind,
    /// What it holds, as it is typed.
    pub value: String,
}

pub(super) const MARKS: &[(&str, &str)] = &[
    ("crater", "Crater"),
    ("crack", "Crack"),
    ("burn", "Burn"),
    ("none", "None"),
];

/// The groups of fields an event has, each under its heading.
pub(super) fn groups(event: &GlowEvent) -> Vec<(&'static str, Vec<Field>)> {
    let whole = serde_json::to_value(event).unwrap_or_default();
    let field = |label, path: &'static str, kind| Field {
        label,
        path,
        kind,
        value: shown(whole.pointer(path).unwrap_or(&Value::Null)),
    };
    use Kind::*;
    let mut times = vec![
        field("Only when a block starts it", "/on_cue", Toggle),
        field(
            if event.on_cue {
                "Shown here from (s)"
            } else {
                "Starts at (s)"
            },
            "/at",
            Number(-1.0e7, 1.0e7),
        ),
        field("Hottest after (s)", "/rise", Number(0.0, 1.0e7)),
    ];
    if event.cooling.is_empty() {
        times.push(field(
            "Half as bright after (s)",
            "/half_life",
            Number(0.0, 1.0e7),
        ));
    }
    let mut mark = vec![field("Leaves", "/mark/kind", Choice(MARKS))];
    use blockloom_core::luminous::MarkKind;
    if matches!(event.mark.kind, MarkKind::Crater | MarkKind::Crack) {
        mark.push(field("Depth (0 to 1)", "/mark/depth", Number(0.0, 1.0)));
    }
    if event.mark.kind != MarkKind::None {
        mark.push(field("Stain", "/mark/tint", Color));
        mark.push(field(
            "Stain strength (0 to 1)",
            "/mark/stain",
            Number(0.0, 1.0),
        ));
    }
    vec![
        ("", vec![field("Name", "/name", Text)]),
        (
            "Light",
            vec![
                field("Color", "/color", Color),
                field("Brightness (nits)", "/nits", Number(0.0, 1.0e9)),
                field("Dimmer edge (0 to 1)", "/falloff", Number(0.0, 1.0)),
                field("Artistic light boost", "/light_boost", Number(0.0, 1000.0)),
            ],
        ),
        ("Time", times),
        ("Mark it leaves", mark),
        (
            "Shape",
            vec![field("Ragged edge (0 to 1)", "/ragged", Number(0.0, 1.0))],
        ),
    ]
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(n) => {
            // Single precision, without the digits it doesn't have.
            let n = n.as_f64().unwrap_or_default() as f32;
            n.to_string()
        }
        Value::Bool(on) => on.to_string(),
        _ => String::new(),
    }
}

/// The change to an event that typing `raw` into a field asks for, or why it
/// can't be.
pub(super) fn write(field: &Field, raw: &str) -> Result<Value, String> {
    let raw = raw.trim();
    let value = match field.kind {
        Kind::Number(low, high) => {
            let number: f64 = (raw.parse().ok())
                .filter(|n: &f64| n.is_finite())
                .ok_or_else(|| format!("{}: write a number, such as 12.5", field.label))?;
            if !(low..=high).contains(&number) {
                return Err(format!("{}: from {low} to {high}", field.label));
            }
            json!(number)
        }
        Kind::Text if raw.is_empty() => return Err(format!("{}: give it one", field.label)),
        Kind::Text => json!(raw),
        Kind::Color => {
            let hex = raw.strip_prefix('#').unwrap_or(raw);
            if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!("{}: write it as #RRGGBB", field.label));
            }
            json!(format!("#{}", hex.to_uppercase()))
        }
        Kind::Toggle => json!(raw == "true"),
        Kind::Choice(all) => {
            if !all.iter().any(|(key, _)| *key == raw) {
                return Err(format!("{}: pick one of the list", field.label));
            }
            json!(raw)
        }
    };
    let mut change = json!({});
    let keys: Vec<&str> = field.path.trim_start_matches('/').split('/').collect();
    match keys[..] {
        [key] => change[key] = value,
        [outer, key] => change[outer] = json!({ key: value }),
        _ => return Err("That can't be changed here".into()),
    }
    Ok(change)
}

/// The change that typing into a stroke's `n/width` or `n/taper` asks for.
pub(super) fn stroke(event: &GlowEvent, path: &str, raw: &str) -> Result<Value, String> {
    let (at, what) = path.split_once('/').unwrap_or_default();
    let number = (raw.trim().parse::<f32>().ok()).filter(|n| n.is_finite());
    let number = number.ok_or("A stroke: write a number, such as 2.5")?;
    let mut strokes = event.strokes.clone();
    let stroke = (at.parse::<usize>().ok()).and_then(|at| strokes.get_mut(at));
    let stroke = stroke.ok_or("That stroke is gone")?;
    match what {
        "width" if (0.2..=60.0).contains(&number) => stroke.width = number,
        "width" => return Err("A stroke is 0.2 to 60 degrees wide".into()),
        _ if (0.0..=1.0).contains(&number) => stroke.taper = number,
        _ => return Err("A stroke's ends are 0 to 1 thinner".into()),
    }
    Ok(json!({ "strokes": strokes }))
}

// ── The cooling curve ───────────────────────────────────────────────────

/// Seconds across the chart: until next to nothing is left.
pub(super) fn chart_span(event: &GlowEvent) -> f32 {
    let rise = event.rise;
    match event.cooling.last() {
        Some(last) => rise + (last[0] * 1.15).max(1.0),
        None if event.half_life > 0.0 => rise + event.half_life * 5.0,
        None => rise + 100.0,
    }
}

/// The curve in points across the chart, both 0 to 1.
pub(super) fn trace(event: &GlowEvent, steps: usize) -> Vec<(f32, f32)> {
    let span = chart_span(event);
    (0..=steps)
        .map(|i| {
            let x = i as f32 / steps as f32;
            (x, event.curve(f64::from(x * span)) as f32)
        })
        .collect()
}

/// Points to begin drawing a curve from, on the half-life it had.
pub(super) fn drawn(event: &GlowEvent) -> Vec<[f32; 2]> {
    let half = if event.half_life > 0.0 {
        event.half_life
    } else {
        60.0
    };
    [
        (0.5, 0.707),
        (1.0, 0.5),
        (2.0, 0.25),
        (3.5, 0.088),
        (6.0, 0.0),
    ]
    .map(|(halves, share)| [halves * half, share])
    .to_vec()
}

/// The point of the curve within `near` of a place on the chart, both as
/// shares of it.
pub(super) fn grab(event: &GlowEvent, at: (f32, f32), near: (f32, f32)) -> Option<usize> {
    let span = chart_span(event);
    let off = |p: &[f32; 2]| {
        let x = ((p[0] + event.rise) / span - at.0) / near.0;
        let y = (p[1] - at.1) / near.1;
        x * x + y * y
    };
    let points = event.cooling.iter().map(off).enumerate();
    points
        .filter(|(_, off)| *off <= 1.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// A point that is let go at a place on the chart, between its neighbours.
pub(super) fn moved(event: &GlowEvent, held: usize, at: (f32, f32)) -> Vec<[f32; 2]> {
    let mut points = event.cooling.clone();
    let low = held.checked_sub(1).map_or(0.0, |i| points[i][0]);
    let high = points.get(held + 1).map_or(1.0e7, |p| p[0]);
    if let Some(point) = points.get_mut(held) {
        *point = at_place(event, at);
        point[0] = point[0].clamp(low, high);
    }
    points
}

/// One more point, and which it is.
pub(super) fn added(event: &GlowEvent, at: (f32, f32)) -> (Vec<[f32; 2]>, usize) {
    let new = at_place(event, at);
    let mut points = event.cooling.clone();
    let place = points.partition_point(|p| p[0] < new[0]);
    points.insert(place, new);
    (points, place)
}

fn at_place(event: &GlowEvent, at: (f32, f32)) -> [f32; 2] {
    let seconds = (at.0 * chart_span(event) - event.rise).max(0.0);
    let round = |v: f32, by: f32| (v * by).round() / by;
    [round(seconds, 10.0), round(at.1.clamp(0.0, 1.0), 100.0)]
}

/// Seconds the time slider goes over: two turns, and every event until it is
/// all but out.
pub(super) fn reel(period: f32, events: &[GlowEvent]) -> (f32, f32) {
    let first = events.iter().map(|e| e.at).fold(0.0, f32::min);
    let ends = events.iter().map(|e| e.at + chart_span(e));
    let last = ends.fold(period.abs() * 2.0, f32::max);
    (first, last.max(first + 60.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::luminous::GlowKind;

    fn all(event: &GlowEvent) -> Vec<Field> {
        groups(event).into_iter().flat_map(|(_, f)| f).collect()
    }

    /// What `edit-glow` makes of a change.
    fn merged(event: &GlowEvent, change: &Value) -> GlowEvent {
        let mut whole = serde_json::to_value(event).unwrap();
        for (key, value) in change.as_object().unwrap() {
            if let Some(inner) = value.as_object() {
                for (k, v) in inner {
                    whole[key][k] = v.clone();
                }
            } else {
                whole[key] = value.clone();
            }
        }
        serde_json::from_value(whole).unwrap()
    }

    #[test]
    fn every_field_writes_back_what_it_reads() {
        for kind in [GlowKind::Impact, GlowKind::Fissure, GlowKind::Patch] {
            let event = kind.about([10.0, 20.0]);
            let fields = all(&event);
            assert!(fields.len() > 10);
            for field in fields {
                let change = write(&field, &field.value).unwrap();
                let back = merged(&event, &change);
                assert_eq!(back, event, "{} changed by itself", field.path);
            }
        }
    }

    #[test]
    fn a_wrong_value_is_refused_in_words() {
        let event = GlowKind::Impact.about([0.0, 0.0]);
        let field = |path: &str| (all(&event).into_iter()).find(|f| f.path == path).unwrap();
        assert!(
            write(&field("/nits"), "bright")
                .unwrap_err()
                .contains("number")
        );
        assert!(
            write(&field("/falloff"), "3")
                .unwrap_err()
                .contains("0 to 1")
        );
        assert!(
            write(&field("/color"), "red")
                .unwrap_err()
                .contains("#RRGGBB")
        );
        let change = write(&field("/mark/depth"), "0.25").unwrap();
        let next = merged(&event, &change);
        assert_eq!(next.mark.depth, 0.25);
        assert_eq!(next.mark.tint, event.mark.tint);
        let change = write(&field("/color"), "ff8800").unwrap();
        assert_eq!(merged(&event, &change).color, "#FF8800");
    }

    #[test]
    fn a_curve_is_drawn_from_the_half_life_and_dragged() {
        let mut event = GlowEvent {
            half_life: 100.0,
            ..GlowEvent::default()
        };
        let before = event.curve(100.0);
        event.cooling = drawn(&event);
        assert!((event.curve(100.0) - before).abs() < 1e-6);
        assert_eq!(event.curve(600.0), 0.0);
        let span = chart_span(&event);
        let at = |p: [f32; 2]| (p[0] / span, p[1]);
        let second = at(event.cooling[1]);
        assert_eq!(grab(&event, second, (0.02, 0.05)), Some(1));
        assert_eq!(grab(&event, (0.9, 0.9), (0.02, 0.05)), None);
        // It doesn't go past the next one.
        let next = moved(&event, 1, (0.99, 0.9));
        assert_eq!(next[1], [event.cooling[2][0], 0.9]);
        let (next, place) = added(&event, (120.0 / span, 0.9));
        assert_eq!((next.len(), place), (6, 2));
        assert!((next[2][0] - 120.0).abs() < 0.11);
        let points = trace(&event, 50);
        assert_eq!(points.len(), 51);
        assert!(
            points
                .iter()
                .all(|(x, y)| (0.0..=1.0).contains(x) && (0.0..=1.0).contains(y))
        );
    }

    #[test]
    fn the_time_slider_holds_every_event() {
        let early = GlowEvent {
            at: -40.0,
            ..GlowEvent::default()
        };
        let late = GlowEvent {
            at: 5000.0,
            half_life: 10.0,
            ..GlowEvent::default()
        };
        assert_eq!(reel(100.0, &[]), (0.0, 200.0));
        let (from, to) = reel(-100.0, &[early, late]);
        assert_eq!((from, to), (-40.0, 5050.0));
    }
}
