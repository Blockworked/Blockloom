//! The ways that were compared beside each other: what each sets, and how far
//! off it is in what it learned from and in what was kept from it.
use super::pages::{passes, short};
use super::*;

/// A number of the worst kind over a few trials.
fn most(held: &Value, of: impl Fn(&Value) -> Option<f64>) -> Option<f64> {
    let all = held.as_array()?.iter().filter_map(of);
    all.max_by(|a, b| a.abs().total_cmp(&b.abs()))
}

fn told(value: Option<f64>) -> String {
    value.map_or_else(|| "?".into(), |v| short(&json!(v)))
}

/// How the game's swings differ from the example's, in words.
pub(super) fn beat(one: &Value, unit: &str) -> Vec<String> {
    let own = &one["beat"];
    let mut out = vec![];
    let count = own["peaks"].as_u64().unwrap_or_default();
    if count > 0 {
        let late = own["late"].as_f64().unwrap_or_default();
        let side = if late < 0. { "early" } else { "late" };
        out.push(format!(
            "Turns back {} s {side} on average and {} s at most, over {count} times",
            short(&json!(late.abs())),
            short(&json!(own["latest"].as_f64().unwrap_or_default().abs())),
        ));
    }
    if let Some([seen, game]) = clip::spot(&own["period"]) {
        out.push(format!(
            "One full swing takes {} s, and {} s in the example",
            short(&json!(game)),
            short(&json!(seen))
        ));
    }
    if let Some([seen, game]) = clip::spot(&own["left"]) {
        out.push(format!(
            "Each swing keeps {:.0} percent of the one before, and {:.0} in the example",
            game * 100.,
            seen * 100.
        ));
    }
    let hits = own["hits"].as_array().map_or(0, Vec::len);
    if hits > 0 {
        let all = own["hits"].as_array().into_iter().flatten();
        let most = all
            .filter_map(clip::spot)
            .map(|[a, b]| (b - a).abs())
            .fold(0., f64::max);
        out.push(format!(
            "Hits come in the same order, {} s apart from the example's at most",
            short(&json!(most))
        ));
    }
    let back = own["back"].as_array().into_iter().flatten();
    let worst = back
        .filter_map(clip::spot)
        .max_by(|a, b| (a[1] - a[0]).abs().total_cmp(&(b[1] - b[0]).abs()));
    if let Some([seen, game]) = worst {
        out.push(format!(
            "After a hit it comes back {} {unit}, and {} in the example, where that differs most",
            short(&json!(game)),
            short(&json!(seen))
        ));
    }
    out
}

impl MotionsPanel {
    /// Every way that was played, in columns: as it is, by hand, read off
    /// and searched.
    pub(super) fn compared(&self, out: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let found = self.found();
        let all: Vec<Value> = found["candidates"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["from"] != "Other")
            .cloned()
            .collect();
        if all.len() < 2 {
            return;
        }
        let unit = text(&self.read["unit"]);
        out.push(self.head("Compared").into_any_element());
        let row = |name: String, cells: Vec<(String, &'static str)>| {
            let mut line = div().flex().flex_none().gap_1().child(
                div()
                    .w(px(104.))
                    .flex_none()
                    .text_color(self.kit.c("textDim"))
                    .child(name),
            );
            for (what, tone) in cells {
                line = line.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(self.kit.c(tone))
                        .child(what),
                );
            }
            line
        };
        let pick = &self.pick;
        let names = all.iter().map(|c| {
            let name = match c["from"].as_str() {
                Some("Now") => "Before",
                Some("Hand") => "By hand",
                Some("Direct") => "Read off",
                _ => "Searched",
            };
            (
                name.to_string(),
                if c["id"] == **pick { "accent" } else { "text" },
            )
        });
        out.push(row(String::new(), names.collect()).into_any_element());
        for setting in self.read["settings"].as_array().into_iter().flatten() {
            let key = text(&setting["quantity"]);
            if all.iter().all(|c| c["recipe"][&key].is_null()) {
                continue;
            }
            let cells = all.iter().map(|c| match c["recipe"][&key].as_f64() {
                Some(v) => (short(&json!(v)), "text"),
                None => (short(&found["was"][&key]), "textDim"),
            });
            let (name, unit) = (text(&setting["name"]), text(&setting["unit"]));
            let name = if unit.is_empty() {
                name
            } else {
                format!("{name}, {unit}")
            };
            out.push(row(name, cells.collect()).into_any_element());
        }
        for (key, name) in [("learn", "Learned from"), ("check", "Kept from it")] {
            let some = |c: &Value| c[key].as_array().is_some_and(|a| !a.is_empty());
            if !all.iter().any(some) {
                continue;
            }
            let cells = all.iter().map(|c| {
                let good = c[key].as_array().into_iter().flatten().all(passes);
                let worst = most(&c[key], |h| h["worst"].as_f64());
                (told(worst), if good { "text" } else { "danger" })
            });
            out.push(row(format!("{name}, {unit}"), cells.collect()).into_any_element());
            let late = |h: &Value| h["beat"]["latest"].as_f64();
            if all
                .iter()
                .any(|c| most(&c[key], late).is_some_and(|v| v != 0.))
            {
                let cells = all.iter().map(|c| (told(most(&c[key], late)), "text"));
                out.push(row("Late at most, s".into(), cells.collect()).into_any_element());
            }
        }
        let open = self.meaning;
        out.push(
            div()
                .flex()
                .flex_none()
                .child(self.button(
                    "motions-meaning",
                    if open {
                        "Hide what these mean"
                    } else {
                        "What these mean"
                    },
                    "info",
                    cx,
                    |this, cx| {
                        this.meaning = !this.meaning;
                        cx.notify();
                    },
                ))
                .into_any_element(),
        );
        if open {
            let near = short(&self.read["near"]);
            for one in [
                format!(
                    "Learned from and Kept from it: the farthest the game's path is off from the example's at any moment that was seen, in {unit}. Up to {near} {unit} passes. A percent of this would say nothing, as it depends on how far the prop goes."
                ),
                "Late: how many seconds after the example the game turns back or hits, where that is most. Less than nothing is early.".into(),
                "Keeps: how much of a swing is left in the next one, in percent. It is how fast the motion dies down.".into(),
                "None of these say how near a setting is to the true one. That can only be known where somebody made the example with known settings, as in the two samples, and then it is said as a percent of that setting.".into(),
            ] {
                out.push(self.line(one, "textDim").into_any_element());
            }
        }
    }

    /// What ways that match alike do once something new happens.
    pub(super) fn pushed(&self, out: &mut Vec<AnyElement>) {
        let found = self.found();
        let (probe, unit) = (&found["probe"], text(&self.read["unit"]));
        let Some(what) = probe["what"].as_str().filter(|w| !w.is_empty()) else {
            return;
        };
        out.push(self.head("Where they differ").into_any_element());
        out.push(
            self.line(
                format!(
                    "{what} that no trial shows takes them up to {} {unit} apart, after {} s.",
                    short(&probe["gap"]),
                    short(&probe["when"])
                ),
                "warning",
            )
            .into_any_element(),
        );
        for way in probe["ways"].as_array().into_iter().flatten() {
            let one = self.candidate(&text(&way["id"]));
            let Some(one) = one else { continue };
            let said: Vec<String> = one["said"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| format!("{} {}", text(&p[0]), text(&p[1])))
                .collect();
            out.push(
                self.line(
                    format!(
                        "Goes {} {unit} with {}.",
                        short(&way["most"]),
                        said.join(", ")
                    ),
                    "text",
                )
                .into_any_element(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::beat;
    use serde_json::json;

    #[test]
    fn a_difference_in_time_is_said_with_its_side() {
        let one = json!({"beat": {
            "peaks": 4, "late": -0.01, "latest": 0.02, "period": [1.5, 1.52],
            "left": [0.8, 0.79], "hits": [[0.4, 0.42]], "back": [[10.0, 9.5]],
        }});
        let all = beat(&one, "°");
        assert!(all[0].contains("0.01 s early"), "{all:?}");
        assert!(all[2].contains("79 percent") && all[2].contains("80 in"));
        assert!(all[3].contains("0.02 s"), "{all:?}");
        assert!(all[4].contains("9.5 °, and 10"), "{all:?}");
        assert!(beat(&json!({}), "m").is_empty());
    }
}
