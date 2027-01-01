//! The example and the game beside each other at the same moment: the footage
//! where there is any, and the prop with what is around it as the scene has
//! it, both with the way each of them went.
use super::clip::{lie, picture_at, places, second_of, spot};
use super::graph::{self, Shown, Way};
use super::*;

/// Seconds of a way that stay visible behind it.
const TAIL: f64 = 0.8;

/// A prop as it is drawn from the side, in the units of its scene.
#[derive(Clone, Default)]
struct Look {
    prop: Vec<Vec<[f64; 2]>>,
    around: Vec<Vec<[f64; 2]>>,
    pivot: Option<[f64; 2]>,
    way: [f64; 2],
    at: [f64; 2],
    high: bool,
}

impl Look {
    fn read(read: &Value) -> Option<Self> {
        let own = &read["look"];
        let all = |value: &Value| -> Vec<Vec<[f64; 2]>> {
            let all = value.as_array().into_iter().flatten();
            all.map(|o| {
                o.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(spot)
                    .collect()
            })
            .collect()
        };
        Some(Self {
            prop: all(&own["prop"]),
            around: all(&own["around"]),
            pivot: spot(&own["pivot"]),
            way: spot(&own["way"])?,
            at: spot(&own["at"])?,
            high: read["document"]["follows"] == "Height",
        })
    }

    /// Where a spot of the prop is once it has gone so far.
    fn go(&self, p: [f64; 2], v: f64) -> [f64; 2] {
        if let Some(pivot) = self.pivot {
            let (sin, cos) = v.to_radians().sin_cos();
            let by = [p[0] - pivot[0], p[1] - pivot[1]];
            return [
                pivot[0] + by[0] * cos - by[1] * sin,
                pivot[1] + by[0] * sin + by[1] * cos,
            ];
        }
        let v = if self.high { v - self.at[1] } else { v };
        [p[0] + self.way[0] * v, p[1] + self.way[1] * v]
    }

    /// The spot whose way is drawn: the one farthest from what it turns
    /// about, or its middle.
    fn tip(&self) -> [f64; 2] {
        let Some(pivot) = self.pivot else {
            return self.at;
        };
        let far = |p: &[f64; 2]| (p[0] - pivot[0]).hypot(p[1] - pivot[1]);
        let all = self.prop.iter().flatten();
        let most = all.max_by(|a, b| far(a).total_cmp(&far(b)));
        // Straight out through its middle, so it doesn't sit in a corner.
        let middle = [self.at[0] - pivot[0], self.at[1] - pivot[1]];
        let long = middle[0].hypot(middle[1]);
        match most {
            Some(p) if long > 1e-6 => {
                let by = far(p) / long;
                [pivot[0] + middle[0] * by, pivot[1] + middle[1] * by]
            }
            Some(p) => *p,
            None => self.at,
        }
    }

    /// The part of the scene that has to be in view for everything from one
    /// number to another.
    fn view(&self, lo: f64, hi: f64) -> [[f64; 2]; 2] {
        let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
        let all = self.prop.iter().flatten().chain(self.pivot.iter());
        for p in all {
            for n in 0..=12 {
                let q = self.go(*p, lo + (hi - lo) * f64::from(n) / 12.);
                for k in 0..2 {
                    low[k] = low[k].min(q[k]);
                    high[k] = high[k].max(q[k]);
                }
            }
        }
        // And a little of what it hits.
        let more = 0.12 * (high[0] - low[0]).max(high[1] - low[1]).max(1e-3);
        [low.map(|v| v - more), high.map(|v| v + more)]
    }
}

/// What fades behind something that moves.
fn tail(points: &[(f64, Point<Pixels>)], now: f64, wide: f32, tone: Hsla, window: &mut Window) {
    const PARTS: i32 = 6;
    for n in 0..PARTS {
        let from = now - TAIL * f64::from(PARTS - n) / f64::from(PARTS);
        let to = from + TAIL / f64::from(PARTS);
        // One more on either side, so the parts meet.
        let a = points.partition_point(|p| p.0 < from).saturating_sub(1);
        let b = points.partition_point(|p| p.0 <= to.min(now));
        if let Some(own) = points.get(a..b.min(points.len())) {
            let tone = tone.opacity(0.15 + 0.14 * n as f32);
            graph::line(own.iter().map(|p| p.1), wide, tone, window);
        }
    }
}

fn outline(
    all: &[[f64; 2]],
    to: impl Fn([f64; 2]) -> Point<Pixels>,
    tone: Hsla,
    window: &mut Window,
) {
    let mut path = PathBuilder::fill();
    for (n, p) in all.iter().enumerate() {
        match n {
            0 => path.move_to(to(*p)),
            _ => path.line_to(to(*p)),
        }
    }
    path.close();
    if all.len() > 2
        && let Ok(path) = path.build()
    {
        window.paint_path(path, tone);
    }
}

/// One of the props that are drawn: how it went, and whether it is filled.
struct Body {
    points: Vec<[f64; 2]>,
    tone: Hsla,
    full: bool,
    /// Nothing is drawn in between two that are farther apart.
    gap: f64,
}

fn paint(
    look: &Look,
    all: &[Body],
    now: f64,
    kit: &Kit,
    rect: Bounds<Pixels>,
    window: &mut Window,
) {
    let every = || all.iter().flat_map(|b| &b.points).map(|p| p[1]);
    let (lo, hi) = every().fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    if lo > hi {
        return;
    }
    let [low, high] = look.view(lo, hi);
    let size = [high[0] - low[0], high[1] - low[1]];
    let (corner, scale) = lie(rect, size);
    let to = |p: [f64; 2]| {
        corner
            + point(
                px(((p[0] - low[0]) * scale) as f32),
                px(((high[1] - p[1]) * scale) as f32),
            )
    };
    for one in &look.around {
        outline(one, to, kit.c("textDim").opacity(0.45), window);
    }
    let tip = look.tip();
    for body in all {
        let way: Vec<_> = body
            .points
            .iter()
            .map(|p| (p[0], to(look.go(tip, p[1]))))
            .collect();
        tail(
            &way,
            now,
            if body.full { 2.5 } else { 5. },
            body.tone,
            window,
        );
        let Some(v) = seen_at(&body.points, now, body.gap) else {
            continue;
        };
        let to = |p: [f64; 2]| to(look.go(p, v));
        for one in &look.prop {
            if body.full {
                outline(one, to, body.tone.opacity(0.45), window);
            }
            let round = one.iter().chain(one.first());
            graph::line(round.map(|p| to(*p)), 1.5, body.tone, window);
        }
        if let Some(pivot) = look.pivot {
            graph::line([to(pivot), to(look.at)].into_iter(), 1.5, body.tone, window);
            graph::dot(to(pivot), 3., kit.c("text"), kit.c("text"), window);
        }
        graph::dot(to(tip), 3., body.tone, body.tone, window);
    }
}

/// Where a way is at a moment, unless nobody saw it then.
fn seen_at(points: &[[f64; 2]], now: f64, gap: f64) -> Option<f64> {
    let n = points.partition_point(|p| p[0] <= now);
    let around = points.get(n.checked_sub(1)?).zip(points.get(n));
    if around.is_some_and(|(a, b)| b[0] - a[0] > gap) {
        return None;
    }
    graph::at(points, now)
}

/// The footage with where the mark was, and where the game has it.
struct Film {
    size: [f64; 2],
    image: Option<std::sync::Arc<RenderImage>>,
    seen: Vec<(f64, [f64; 2])>,
    game: Vec<(f64, [f64; 2])>,
    pivot: Option<[f64; 2]>,
}

/// Where a number of the example is in the pictures of a clip.
fn back(film: &Value, scale: &Value, follows: &str, v: f64) -> Option<[f64; 2]> {
    let stands = spot(&scale[0])?;
    let (far, grain) = (scale[1].as_f64()?, scale[2].as_f64()?);
    Some(match follows {
        "Turn" => {
            let pivot = spot(&film["pivot"])?;
            let turn = (v - film["hangs"].as_f64().unwrap_or_default()).to_radians();
            let turn = if film["clockwise"] == true {
                -turn
            } else {
                turn
            };
            [pivot[0] + far * turn.sin(), pivot[1] + far * turn.cos()]
        }
        "Height" => [stands[0], stands[1] - v / grain],
        _ => {
            let way = film["way"].as_f64().unwrap_or_default().to_radians();
            [
                stands[0] + v / grain * way.cos(),
                stands[1] - v / grain * way.sin(),
            ]
        }
    })
}

impl MotionsPanel {
    fn film(&mut self, shown: &Shown, now: f64, cx: &mut Context<Self>) -> Option<Film> {
        let clip = self.clip_of(&self.trial.clone())?;
        let id = text(&clip["id"]);
        if self.read["clips"][&id]["here"] != true {
            return None;
        }
        let lead = self.read["clips"][&id]["lead"].as_f64().unwrap_or_default();
        let image = self.picture(&clip, picture_at(&clip["film"], now + lead), cx);
        let (film, own) = (&clip["film"], &self.read["clips"][&id]);
        let trials = self.trials();
        let trial = trials.iter().find(|t| t["id"] == *self.trial);
        let lift = trial.and_then(|t| t["lift"].as_f64()).unwrap_or_default();
        let follows = text(&self.read["document"]["follows"]);
        let game = shown.ways.iter().rev().find(|w| w.tone == "accent");
        let game = game.into_iter().flat_map(|w| &w.points);
        Some(Film {
            size: spot(&film["size"])?,
            image,
            seen: places(&own["seen"])
                .into_iter()
                .map(|(n, at)| (second_of(film, n) - lead, at))
                .collect(),
            game: game
                .filter_map(|p| Some((p[0], back(film, &own["scale"], &follows, p[1] - lift)?)))
                .collect(),
            pivot: spot(&film["pivot"]).filter(|_| follows == "Turn"),
        })
    }

    fn pane(&self, name: String, tone: &str, draw: impl IntoElement) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .child(div().size(px(6.)).rounded_full().bg(self.kit.c(tone)))
                    .child(div().truncate().child(name)),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .bg(self.kit.c("window"))
                    .child(draw),
            )
    }

    /// Everything the graph shows, as the prop itself at that moment.
    pub(super) fn aside(&self, shown: &Shown) -> Option<Div> {
        let look = Look::read(&self.read)?;
        let now = self.graph.at.min(shown.seconds);
        let mut all: Vec<Body> = shown
            .ways
            .iter()
            .map(|way| Body {
                points: way.points.clone(),
                tone: self.kit.c(way.tone),
                full: false,
                gap: f64::MAX,
            })
            .collect();
        all.push(Body {
            points: shown.seen.clone(),
            tone: self.kit.c("warning"),
            full: false,
            gap: f64::MAX,
        });
        let kit = self.kit.clone();
        let draw = canvas(
            |_, _, _| (),
            move |rect, (), window, _| {
                window.with_content_mask(Some(ContentMask { bounds: rect }), |window| {
                    paint(&look, &all, now, &kit, rect, window);
                });
            },
        );
        Some(
            div()
                .flex_none()
                .w(px(180.))
                .h_full()
                .bg(self.kit.c("window"))
                .border_l_1()
                .border_color(self.kit.c("borderSoft"))
                .child(draw.size_full()),
        )
    }

    /// Both of them at the moment the graph stands at.
    pub(super) fn beside(&mut self, shown: &Shown, cx: &mut Context<Self>) -> Option<Div> {
        let look = Look::read(&self.read)?;
        let now = self.graph.at.min(shown.seconds);
        let (seen, accent) = (self.kit.c("warning"), self.kit.c("accent"));
        let gap = graph::beat(&shown.seen) * 1.5;
        // One that was drawn by hand is joined up everywhere.
        let gap = if self.drawn_trial() { f64::MAX } else { gap };
        let example = || Body {
            points: shown.seen.clone(),
            tone: seen,
            full: false,
            gap,
        };
        let body = |way: &Way| Body {
            points: way.points.clone(),
            tone: self.kit.c(way.tone),
            full: true,
            gap: f64::MAX,
        };
        let game = shown.ways.iter().rev().find(|w| w.tone != "textDim");
        let game = game.or(shown.ways.last());
        let name = match game {
            Some(way) => format!("The game: {}", lower_first(&way.name)),
            None => "The game: nothing is matched yet".into(),
        };
        let mut both: Vec<Body> = game.map(body).into_iter().collect();
        both.push(example());
        let film = self.film(shown, now, cx);
        let (kit, own) = (self.kit.clone(), look.clone());
        let right = canvas(
            |_, _, _| (),
            move |rect, (), window, _| {
                window.with_content_mask(Some(ContentMask { bounds: rect }), |window| {
                    paint(&own, &both, now, &kit, rect, window);
                });
            },
        )
        .absolute()
        .size_full();
        let kit = self.kit.clone();
        let filmed = film.is_some();
        let alone = [example()];
        let left = canvas(
            |_, _, _| (),
            move |rect, (), window, _| {
                window.with_content_mask(
                    Some(ContentMask { bounds: rect }),
                    |window| match &film {
                        None => paint(&look, &alone, now, &kit, rect, window),
                        Some(film) => {
                            let (corner, scale) = lie(rect, film.size);
                            let to = |at: &[f64; 2]| {
                                corner
                                    + point(px((at[0] * scale) as f32), px((at[1] * scale) as f32))
                            };
                            if let Some(image) = &film.image {
                                let all = Bounds::from_corners(corner, to(&film.size));
                                let _ = window.paint_image(
                                    all,
                                    all,
                                    px(0.).into(),
                                    image.clone(),
                                    0,
                                    false,
                                );
                            }
                            for (way, wide, tone) in
                                [(&film.seen, 5., seen), (&film.game, 2.5, accent)]
                            {
                                let way: Vec<_> = way.iter().map(|(t, at)| (*t, to(at))).collect();
                                tail(&way, now, wide, tone, window);
                                let near = way
                                    .iter()
                                    .min_by(|a, b| (a.0 - now).abs().total_cmp(&(b.0 - now).abs()));
                                let Some((_, at)) =
                                    near.filter(|n| (n.0 - now).abs() < gap.min(0.2))
                                else {
                                    continue;
                                };
                                if let Some(pivot) = &film.pivot {
                                    graph::line([to(pivot), *at].into_iter(), 1.5, tone, window);
                                }
                                graph::dot(*at, 6., gpui::transparent_black(), tone, window);
                            }
                        }
                    },
                );
            },
        )
        .absolute()
        .size_full();
        let first = if filmed {
            "The clip, and the game over it"
        } else {
            "The example"
        };
        let (left, right) = (
            self.pane(first.into(), "warning", left),
            self.pane(name, "accent", right),
        );
        Some(
            div()
                .flex()
                .flex_1()
                .min_h(px(120.))
                .gap_1()
                .child(left)
                .child(right),
        )
    }
}

fn lower_first(name: &str) -> String {
    let mut all = name.chars();
    all.next().map_or_else(String::new, |c| {
        c.to_lowercase().collect::<String>() + all.as_str()
    })
}

#[cfg(test)]
mod tests {
    use super::{Look, back, seen_at};
    use serde_json::json;

    #[test]
    fn a_prop_turns_about_its_pivot_and_goes_along_its_way() {
        let turning = Look {
            pivot: Some([0., 1.]),
            at: [0., 0.],
            ..Look::default()
        };
        let [x, y] = turning.go([0., 0.], 90.);
        assert!((x - 1.).abs() < 1e-9 && (y - 1.).abs() < 1e-9, "{x} {y}");
        let falling = Look {
            way: [0., 1.],
            at: [2., 3.],
            high: true,
            ..Look::default()
        };
        assert_eq!(falling.go([2., 3.], 1.), [2., 1.]);
        let sliding = Look {
            way: [1., 0.],
            ..Look::default()
        };
        assert_eq!(sliding.go([2., 3.], 1.5), [3.5, 3.]);
    }

    #[test]
    fn what_nobody_saw_isnt_drawn() {
        let all = [[0., 1.], [0.1, 1.2], [0.6, 2.]];
        assert!(seen_at(&all, 0.05, 0.15).is_some());
        assert!(seen_at(&all, 0.3, 0.15).is_none());
    }

    #[test]
    fn the_game_lies_over_the_footage_the_way_the_mark_was_read() {
        let film = json!({"pivot": [100.0, 50.0], "hangs": 0.0, "clockwise": false});
        let at = back(&film, &json!([[0, 0], 80.0, 0.7]), "Turn", 90.).unwrap();
        assert!((at[0] - 180.).abs() < 1e-9 && (at[1] - 50.).abs() < 1e-9);
    }
}
