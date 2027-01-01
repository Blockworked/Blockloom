//! The graph: what was seen in a trial, how far off still passes, and how
//! the game moves the prop, with the prop itself beside it.
use super::*;
use std::cell::Cell;
use std::time::Instant;

const LEFT: f32 = 52.;
const BELOW: f32 = 22.;
const SIDE: f32 = 150.;

#[derive(Default)]
pub(super) struct Graph {
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Clicks put points down.
    pub drawing: bool,
    /// It runs since then, or stands at this second.
    since: Option<Instant>,
    pub at: f64,
}

/// One way the prop went, ready to draw.
pub(super) struct Way {
    pub name: String,
    pub tone: &'static str,
    pub wide: f32,
    pub points: Vec<[f64; 2]>,
    pub landings: Vec<f64>,
}

/// Everything of a trial that is drawn.
pub(super) struct Shown {
    pub seen: Vec<[f64; 2]>,
    landed: Vec<f64>,
    missed: Vec<[f64; 2]>,
    near: f64,
    pub ways: Vec<Way>,
    pub seconds: f64,
    lo: f64,
    hi: f64,
    turns: bool,
    /// How much room there is beside it for the prop itself.
    side: f32,
}

fn pairs(value: &Value) -> Vec<[f64; 2]> {
    let all = value.as_array().into_iter().flatten();
    all.filter_map(|p| Some([p[0].as_f64()?, p[1].as_f64()?]))
        .collect()
}

fn numbers(value: &Value) -> Vec<f64> {
    let all = value.as_array().into_iter().flatten();
    all.filter_map(Value::as_f64).collect()
}

impl Shown {
    fn x(&self, rect: Bounds<Pixels>, t: f64) -> Pixels {
        let wide = f32::from(rect.size.width) - LEFT - self.side;
        rect.origin.x + px(LEFT + (t / self.seconds) as f32 * wide)
    }

    fn y(&self, rect: Bounds<Pixels>, v: f64) -> Pixels {
        let high = f32::from(rect.size.height) - BELOW - 8.;
        rect.origin.y + px(8. + ((self.hi - v) / (self.hi - self.lo)) as f32 * high)
    }

    /// What is at a spot of the graph.
    fn under(&self, rect: Bounds<Pixels>, at: Point<Pixels>) -> Option<[f64; 2]> {
        let wide = f32::from(rect.size.width) - LEFT - self.side;
        let high = f32::from(rect.size.height) - BELOW - 8.;
        let x = (f32::from(at.x - rect.origin.x) - LEFT) / wide;
        let y = (f32::from(at.y - rect.origin.y) - 8.) / high;
        ((-0.02..=1.0).contains(&x) && (-0.02..=1.02).contains(&y)).then(|| {
            [
                f64::from(x.max(0.)) * self.seconds,
                self.hi - f64::from(y) * (self.hi - self.lo),
            ]
        })
    }
}

/// How far apart its instants usually are. Where something was let go between
/// two pictures, the first of them is closer.
pub(super) fn beat(points: &[[f64; 2]]) -> f64 {
    let mut all: Vec<f64> = points.windows(2).map(|w| w[1][0] - w[0][0]).collect();
    all.sort_by(f64::total_cmp);
    all.get(all.len() / 2).copied().unwrap_or(f64::MAX)
}

/// Where a way is at a time, between two of its points.
pub(super) fn at(points: &[[f64; 2]], t: f64) -> Option<f64> {
    let n = points.partition_point(|p| p[0] <= t);
    let before = points.get(n.checked_sub(1)?)?;
    let Some(after) = points.get(n) else {
        return Some(before[1]);
    };
    let part = (t - before[0]) / (after[0] - before[0]).max(1e-9);
    Some(before[1] + (after[1] - before[1]) * part)
}

impl Graph {
    /// Plays from the start.
    pub fn begin(&mut self, cx: &mut Context<MotionsPanel>) {
        self.since = Some(Instant::now());
        self.at = 0.;
        cx.notify();
    }
}

pub(super) fn line(
    points: impl Iterator<Item = Point<Pixels>>,
    wide: f32,
    tone: Hsla,
    window: &mut Window,
) {
    let mut path = PathBuilder::stroke(px(wide));
    let mut some = 0;
    for p in points {
        if some == 0 {
            path.move_to(p);
        } else {
            path.line_to(p);
        }
        some += 1;
    }
    if some > 1
        && let Ok(path) = path.build()
    {
        window.paint_path(path, tone);
    }
}

pub(super) fn dot(at: Point<Pixels>, half: f32, fill: Hsla, edge: Hsla, window: &mut Window) {
    window.paint_quad(quad(
        Bounds::new(
            at - point(px(half), px(half)),
            size(px(half * 2.), px(half * 2.)),
        ),
        px(half),
        fill,
        px(1.5),
        edge,
        BorderStyle::Solid,
    ));
}

/// A mark under the graph where something landed.
fn landing(x: Pixels, y: Pixels, up: bool, tone: Hsla, window: &mut Window) {
    let by = if up { -6. } else { 6. };
    let mut path = PathBuilder::fill();
    path.move_to(point(x, y));
    path.line_to(point(x - px(4.), y - px(by)));
    path.line_to(point(x + px(4.), y - px(by)));
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, tone);
    }
}

pub(super) fn word(what: String, at: Point<Pixels>, tone: Hsla, window: &mut Window, cx: &mut App) {
    let run = TextRun {
        len: what.len(),
        font: window.text_style().font(),
        color: tone,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(what.into(), px(10.), &[run], None);
    let _ = line.paint(at, px(13.), TextAlign::Left, None, window, cx);
}

/// Round steps for a scale.
fn steps(lo: f64, hi: f64, about: f64) -> Vec<f64> {
    let rough = (hi - lo) / about;
    let ten = 10f64.powf(rough.log10().floor());
    let step = [1., 2., 5., 10.]
        .iter()
        .map(|s| s * ten)
        .find(|s| *s >= rough)
        .unwrap_or(ten);
    let first = (lo / step).ceil() as i64;
    let last = (hi / step).floor() as i64;
    (first..=last).map(|n| n as f64 * step).collect()
}

impl MotionsPanel {
    fn curve(&self, curves: &Value, name: &str, tone: &'static str, wide: f32) -> Option<Way> {
        let own = &curves[&self.trial];
        let rate = self.read["rate"].as_f64().unwrap_or(60.);
        let values = own["values"].as_array()?;
        Some(Way {
            name: name.into(),
            tone,
            wide,
            points: values
                .iter()
                .enumerate()
                .filter_map(|(n, v)| Some([n as f64 / rate, v.as_f64()?]))
                .collect(),
            landings: numbers(&own["landings"]).iter().map(|n| n / rate).collect(),
        })
    }

    fn shown(&self) -> Shown {
        let case = &self.read["trials"][&self.trial]["case"];
        let seen = pairs(&case["points"]);
        let mut ways = vec![];
        if self.page == Page::Match {
            let curves = &self.found()["curves"];
            let now = (self.pick != "now")
                .then(|| self.curve(&curves["now"], "As it is now", "textDim", 1.));
            ways.extend(now.flatten());
            if self.pick == "tried" {
                ways.extend(self.curve(&self.tried["curves"], "By hand", "accent", 2.));
            } else if let Some(one) = self.candidate(&self.pick) {
                let name = text(&one["name"]);
                ways.extend(self.curve(&curves[&self.pick], &name, "accent", 2.));
            }
            ways.extend(self.curve(&self.checked["curves"], "In the project", "running", 2.));
        } else if self.trial.is_empty() && !self.graph.drawing {
            let tones = ["warning", "accent", "running", "textDim"];
            for (one, tone) in self.trials().iter().zip(tones.iter().cycle()) {
                let case = &self.read["trials"][text(&one["id"]).as_str()]["case"];
                ways.push(Way {
                    name: text(&one["name"]),
                    tone,
                    wide: 1.5,
                    points: pairs(&case["points"]),
                    landings: vec![],
                });
            }
        }
        let turns = self.read["document"]["follows"] == "Turn";
        let out = ["Slide", "Spring"]
            .iter()
            .any(|f| self.read["document"]["follows"] == *f);
        let usual = match (turns, self.read["unit"] == "px") {
            (true, _) => [-45., 45.],
            (_, true) => [0., 300.],
            _ if out => [-0.5, 1.5],
            _ => [0., 3.],
        };
        let all = || {
            ways.iter()
                .flat_map(|w| &w.points)
                .chain(&seen)
                .map(|p| p[1])
        };
        let (mut lo, mut hi) =
            all().fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        if lo > hi || self.graph.drawing {
            (lo, hi) = (lo.min(usual[0]), hi.max(usual[1]));
        }
        let pad = ((hi - lo) * 0.06).max(1e-3);
        let mut seconds = case["seconds"].as_f64().unwrap_or(0.);
        if case.is_null() {
            let last = ways.iter().filter_map(|w| w.points.last());
            seconds = last.map(|p| p[0]).fold(0., f64::max);
        }
        if self.graph.drawing {
            seconds = (seconds * 1.25).max(3.);
        } else if seconds <= 0. {
            seconds = 3.;
        }
        Shown {
            seen,
            landed: numbers(&case["landed"]),
            missed: pairs(&case["missed"]),
            near: self.read["near"].as_f64().unwrap_or_default(),
            ways,
            seconds,
            lo: lo - pad,
            hi: hi + pad,
            turns,
            // On this page both are drawn large above the graph.
            side: if self.look() && (self.page == Page::Match || !self.graph.drawing) {
                16.
            } else {
                SIDE
            },
        }
    }

    /// Whether the prop can be drawn as the scene has it.
    fn look(&self) -> bool {
        !self.read["look"].is_null() && !self.read["look"]["prop"].is_null()
    }

    pub(super) fn drawn_trial(&self) -> bool {
        self.read["trials"][&self.trial]["track"]["made"]["how"] == "Drawn"
    }

    /// Puts a point down, takes one away that is there, or marks a landing.
    fn press(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown();
        let rect = self.graph.bounds.get();
        let Some([t, v]) = shown.under(rect, event.position) else {
            return;
        };
        if !self.graph.drawing || self.page != Page::Example {
            (self.graph.since, self.graph.at) = (None, t);
            cx.notify();
            return;
        }
        if self.waiting(|w| *w == Wait::Trial) {
            return;
        }
        let own = self.drawn_trial();
        let (mut points, mut landings) = if own {
            (shown.seen.clone(), shown.landed.clone())
        } else {
            (vec![], vec![])
        };
        let over = |p: &[f64; 2]| {
            let by = point(shown.x(rect, p[0]), shown.y(rect, p[1])) - event.position;
            f32::from(by.x).hypot(f32::from(by.y)) < 8.
        };
        if event.modifiers.shift {
            let near = landings
                .iter()
                .position(|at| f32::from(shown.x(rect, *at) - event.position.x).abs() < 6.);
            match near {
                Some(n) => {
                    landings.remove(n);
                }
                None => landings.push(t),
            }
        } else if let Some(n) = points.iter().position(over) {
            points.remove(n);
        } else {
            let fine = if shown.turns { 10. } else { 1000. };
            points.push([t, (v * fine).round() / fine]);
        }
        points.sort_by(|a, b| a[0].total_cmp(&b[0]));
        if points.is_empty() {
            self.refused = Some("Put a point down first".into());
            cx.notify();
            return;
        }
        // Landings that were marked are all there are. With none marked,
        // nothing is said of them.
        let landings = (!landings.is_empty()).then_some(landings);
        let mut drawn = json!({"points": points, "landings": landings});
        if own {
            drawn["trial"] = json!(self.trial);
        }
        (self.refused, self.told) = (None, None);
        self.ask_open(
            "draw_motion",
            json!({"drawn": drawn}),
            Some(Wait::Trial),
            cx,
        );
    }

    /// What each line is, in its color.
    fn key(&self, shown: &Shown) -> Div {
        let mut all = div().flex().flex_none().flex_wrap().gap_3().px_2().py_1();
        let one = |name: String, tone: &str| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().w(px(12.)).h(px(3.)).bg(self.kit.c(tone)))
                .child(name)
        };
        if !shown.seen.is_empty() {
            all = all.child(one("The example, and how far off passes".into(), "warning"));
        }
        for way in &shown.ways {
            all = all.child(one(way.name.clone(), way.tone));
        }
        if !shown.landed.is_empty() {
            all = all.child(self.line("Triangles are landings", "textDim"));
        }
        if !shown.missed.is_empty() {
            all = all.child(self.line("Nobody listened for landings in the grey part", "textDim"));
        }
        all
    }

    pub(super) fn stage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let shown = self.shown();
        let moves = !shown.ways.is_empty() || shown.seen.len() > 1;
        if let Some(since) = self.graph.since {
            self.graph.at = since.elapsed().as_secs_f64();
            if self.graph.at >= shown.seconds || !moves {
                (self.graph.since, self.graph.at) = (None, shown.seconds);
            } else {
                window.request_animation_frame();
            }
        }
        let playing = self.graph.since.is_some();
        let mut tools = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_1()
            .p_1();
        if self.page == Page::Match {
            let trials = self.trials();
            let name = |t: &Value| match t["role"] == "Check" {
                true => format!("{} (to check with)", text(&t["name"])),
                false => text(&t["name"]),
            };
            let all: Options = trials.iter().map(|t| (text(&t["id"]), name(t))).collect();
            if !all.is_empty() {
                let own = self.trial.clone();
                tools = tools.child(self.combo("shown", "Trial", &own, all, 190., window, cx));
            }
        } else {
            let on = self.graph.drawing;
            tools = tools.child(
                tool_with_id(&self.kit, "motions-draw", "Draw", "pencil", on, true)
                    .tab_index(0)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.graph.drawing = !on;
                        cx.notify();
                    })),
            );
        }
        if moves {
            tools = tools.child(self.button(
                "motions-play",
                if playing { "Stop" } else { "Play it" },
                if playing { "square" } else { "play" },
                cx,
                |this, cx| {
                    if this.graph.since.take().is_none() {
                        this.graph.begin(cx);
                    }
                    cx.notify();
                },
            ));
        }
        let hint = match (self.graph.drawing && self.page == Page::Example, moves) {
            (true, _) if self.drawn_trial() || self.trial.is_empty() => {
                "Click to put a point down or take one away. Shift and click where it lands."
            }
            (true, _) => "What was seen stays as it is: a click begins a trial of its own.",
            (_, true) => "Click a moment to see it there.",
            _ => "",
        };
        tools = tools.child(self.line(hint, "textDim"));
        let key = self.key(&shown);
        let aside = (self.page == Page::Example && shown.side < SIDE && moves)
            .then(|| self.aside(&shown))
            .flatten();
        let beside = (self.page == Page::Match)
            .then(|| self.beside(&shown, cx))
            .flatten();
        let label = format!(
            "{} as a graph over {:.1} seconds",
            match self.read["document"]["follows"].as_str() {
                Some("Turn") => "Turn",
                Some("Height") => "Height",
                _ => "Way",
            },
            shown.seconds
        );
        let (bounds, kit, now) = (self.graph.bounds.clone(), self.kit.clone(), self.graph.at);
        let drawing = self.graph.drawing && self.page == Page::Example;
        let unit = text(&self.read["unit"]);
        let draw = canvas(
            move |rect, _, _| bounds.set(rect),
            move |rect, (), window, cx| {
                window.with_content_mask(Some(ContentMask { bounds: rect }), |window| {
                    paint(&shown, &kit, rect, now, &unit, drawing, window, cx);
                });
            },
        )
        .absolute()
        .size_full();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h(px(190.))
            .child(tools)
            .children(beside)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("motions-stage")
                            .role(Role::Image)
                            .aria_label(label)
                            .relative()
                            .flex_1()
                            .h_full()
                            .overflow_hidden()
                            .bg(self.kit.c("window"))
                            .cursor(if drawing {
                                CursorStyle::Crosshair
                            } else {
                                CursorStyle::PointingHand
                            })
                            .child(draw)
                            .on_mouse_down(MouseButton::Left, cx.listener(Self::press)),
                    )
                    .children(aside),
            )
            .child(key)
    }
}

#[allow(clippy::too_many_arguments)]
fn paint(
    shown: &Shown,
    kit: &Kit,
    rect: Bounds<Pixels>,
    now: f64,
    unit: &str,
    drawing: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let spot = |p: &[f64; 2]| point(shown.x(rect, p[0]), shown.y(rect, p[1]));
    let (left, right) = (shown.x(rect, 0.), shown.x(rect, shown.seconds));
    let base = rect.origin.y + rect.size.height - px(BELOW);
    let (soft, dim) = (kit.c("borderSoft"), kit.c("textDim"));
    for [a, b] in &shown.missed {
        let (a, b) = (shown.x(rect, *a), shown.x(rect, *b));
        let own = Bounds::from_corners(point(a, rect.origin.y), point(b.max(a + px(2.)), base));
        window.paint_quad(fill(own, dim.opacity(0.15)));
    }
    for v in steps(shown.lo, shown.hi, 5.) {
        let y = shown.y(rect, v);
        line(
            [point(left, y), point(right, y)].into_iter(),
            1.,
            soft,
            window,
        );
        let v = (v * 1e4).round() / 1e4;
        word(
            match shown.turns {
                true => format!("{v}°"),
                false => format!("{v} {unit}"),
            },
            point(rect.origin.x + px(4.), y - px(6.)),
            dim,
            window,
            cx,
        );
    }
    for t in steps(0., shown.seconds, 6.) {
        let x = shown.x(rect, t);
        line(
            [point(x, rect.origin.y), point(x, base)].into_iter(),
            1.,
            soft,
            window,
        );
        let t = (t * 1e3).round() / 1e3;
        word(
            format!("{t} s"),
            point(x + px(2.), base + px(6.)),
            dim,
            window,
            cx,
        );
    }
    // What was seen, with how far off still passes as a band around it.
    // Only joined where nothing between was left unseen.
    let seen = kit.c("warning");
    let gap = beat(&shown.seen);
    let mut from = 0;
    for n in 1..=shown.seen.len() {
        let whole = n < shown.seen.len()
            && (drawing || shown.seen[n][0] - shown.seen[n - 1][0] < gap * 1.5);
        if whole {
            continue;
        }
        let part = &shown.seen[from..n];
        from = n;
        if part.len() > 1 && !drawing {
            let mut band = PathBuilder::fill();
            let over = part.iter().map(|p| [p[0], p[1] + shown.near]);
            let under = part.iter().rev().map(|p| [p[0], p[1] - shown.near]);
            for (n, p) in over.chain(under).enumerate() {
                match n {
                    0 => band.move_to(spot(&p)),
                    _ => band.line_to(spot(&p)),
                }
            }
            band.close();
            if let Ok(band) = band.build() {
                window.paint_path(band, seen.opacity(0.22));
            }
        }
        line(part.iter().map(spot), 1.5, seen, window);
    }
    if shown.seen.len() < 60 {
        for p in &shown.seen {
            dot(spot(p), 3.5, kit.c("window"), seen, window);
        }
    }
    for at in &shown.landed {
        landing(shown.x(rect, *at), base, false, seen, window);
    }
    for way in &shown.ways {
        let tone = kit.c(way.tone);
        line(way.points.iter().map(spot), way.wide, tone, window);
        for at in &way.landings {
            landing(shown.x(rect, *at), base + px(1.), true, tone, window);
        }
    }
    let x = shown.x(rect, now.min(shown.seconds));
    line(
        [point(x, rect.origin.y), point(x, base)].into_iter(),
        1.,
        kit.c("text").opacity(0.5),
        window,
    );

    if shown.side < SIDE {
        return;
    }
    // The prop itself at that moment, seen from the side.
    let side = Bounds {
        origin: point(right + px(24.), rect.origin.y),
        size: size(px(SIDE - 28.), rect.size.height),
    };
    line(
        [
            side.origin,
            point(side.origin.x, side.origin.y + side.size.height),
        ]
        .into_iter(),
        1.,
        soft,
        window,
    );
    let middle = side.origin.x + side.size.width / 2.;
    let example = Way {
        name: String::new(),
        tone: "warning",
        wide: 1.,
        points: shown.seen.clone(),
        landings: vec![],
    };
    for (n, way) in std::iter::once(&example).chain(&shown.ways).enumerate() {
        let Some(v) = at(&way.points, now) else {
            continue;
        };
        let tone = kit.c(way.tone);
        if shown.turns {
            let pin = point(middle, side.origin.y + px(24.));
            let (sin, cos) = (v.to_radians() as f32).sin_cos();
            let long = f32::from(side.size.height).min(150.) - 40.;
            let turned = |along: f32, out: f32| {
                pin + point(px(sin * along + cos * out), px(cos * along - sin * out))
            };
            let half = long * 0.28;
            line(
                [pin, turned(long * 0.45, 0.)].into_iter(),
                1.5,
                tone,
                window,
            );
            let corners = [
                turned(long * 0.45, -half),
                turned(long * 0.45, half),
                turned(long, half),
                turned(long, -half),
                turned(long * 0.45, -half),
            ];
            line(
                corners.into_iter(),
                if n == 0 { 1. } else { way.wide },
                tone,
                window,
            );
            dot(pin, 3., kit.c("text"), kit.c("text"), window);
        } else {
            let fill = if n == 0 {
                gpui::transparent_black()
            } else {
                tone.opacity(0.35)
            };
            dot(point(middle, shown.y(rect, v)), 8., fill, tone, window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{at, beat, steps};

    #[test]
    fn scales_have_round_steps() {
        assert_eq!(steps(0., 3., 6.), [0., 0.5, 1., 1.5, 2., 2.5, 3.]);
        assert_eq!(steps(-45., 45., 5.), [-40., -20., 0., 20., 40.]);
        assert_eq!(at(&[[0., 1.], [1., 3.]], 0.5), Some(2.));
        assert_eq!(at(&[[0.5, 1.]], 0.), None);
        assert_eq!(beat(&[[0., 1.], [0.1, 1.], [1.1, 1.], [2.1, 1.]]), 1.);
    }
}
