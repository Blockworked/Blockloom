//! Draft-only surface controls. Shader validation uses the same wrapper as Play.
use super::{Form, graph::storage, model::Sheet, normals};
use crate::frame;
use blockloom_core::{material::check_surface_wesl, scene::Visual};
use blockstitch_gpui::controls::{ControlEvent, StitchControl};
use blockstitch_view::controls::{Control, Slider};
use gpui::{prelude::*, *};
use std::path::Path;

#[derive(Default)]
pub(super) struct Tools {
    slots: Vec<String>,
    glow: Option<Entity<StitchControl>>,
    shader: Option<Result<(), String>>,
    check: Option<Task<()>>,
    pub normals: normals::Preview,
    pub baking: bool,
    pub confirm_apply: bool,
    pub swatches: Option<usize>,
}

const MIN: f64 = -4.;
const MAX: f64 = 14.;

fn energy(stops: f64) -> f32 {
    if stops <= MIN {
        0.
    } else {
        stops.exp2() as f32
    }
}

fn stops(text: &str) -> Option<f64> {
    let n = text.trim().parse::<f32>().ok()?;
    (n.is_finite() && n >= 0.).then(|| f64::from(n).log2())
}

fn slider_value(text: &str) -> f64 {
    stops(text).unwrap_or(MIN).clamp(MIN, MAX)
}

impl Tools {
    pub fn changed(&mut self, path: &str, value: &str, cx: &mut Context<Form>) {
        match path {
            "/material/emissive_energy" => {
                if let Some(slider) = &self.glow {
                    slider.update(cx, |s, cx| {
                        if let Control::Slider(control) = &mut s.control {
                            control.value = slider_value(value);
                            cx.notify();
                        }
                    })
                }
            }
            "/_effect/settings/source" => {
                self.check = None;
                self.shader = None;
            }
            "/_tool/height_image" | "/_tool/bump" => self.normals = Default::default(),
            _ => {}
        }
    }
}

impl Sheet {
    pub(super) fn location(&self, path: &str) -> Option<(usize, usize)> {
        self.pages.iter().enumerate().find_map(|(page, p)| {
            p.fields
                .iter()
                .position(|f| f.path == path)
                .map(|i| (page, i))
        })
    }

    pub(super) fn draft(&self, path: &str) -> &str {
        self.location(path)
            .map(|(p, i)| self.drafts[p][i].trim())
            .unwrap_or_default()
    }

    fn default_height_image(&self) -> String {
        let albedo = self.draft("/material/albedo_texture");
        match &self.look {
            Some(Visual::Image { path, .. }) if !self.three_d || albedo.is_empty() => path.clone(),
            _ => albedo.to_owned(),
        }
    }
}

fn check(root: &Path, path: &str, three: bool) -> Result<(), String> {
    let source = storage::read_shader(root, path)?;
    check_surface_wesl(&source, three)
}

impl Form {
    pub(super) fn begin_authoring(
        &mut self,
        page: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.authoring.glow = None;
        self.authoring.confirm_apply = false;
        self.authoring.swatches = None;
        let p = &self.sheet.pages[page];
        self.authoring.slots.clear();
        if p.fields.iter().any(|f| f.path.starts_with("/_finishes/"))
            && let Some(Visual::Model { path, .. }) = &self.sheet.look
            && let Ok(bytes) = crate::assets::thumbnails::source(&self.folder, path)
        {
            self.authoring.slots = slot_names(&bytes).unwrap_or_default();
        }
        if p.name == normals::TITLE && self.sheet.drafts[page][0].is_empty() {
            self.sheet.drafts[page][0] = self.sheet.default_height_image();
        }
        let Some(i) = p
            .fields
            .iter()
            .position(|f| f.path == "/material/emissive_energy")
        else {
            return;
        };
        let slider = cx.new(|cx| {
            let mut s = StitchControl::new(
                Control::Slider(Slider {
                    value: slider_value(&self.sheet.drafts[page][i]),
                    from: MIN,
                    to: MAX,
                    step_size: 0.1,
                    ..Default::default()
                }),
                self.kit.clone(),
                window,
                cx,
            );
            s.set_accessible_name(Some("Glow exposure in stops".into()), cx);
            let available = self.width - 172.;
            let field = if available < 340. {
                available
            } else {
                available - 154.
            };
            s.size = Some(((field - 78.).min(280.), 26.));
            s
        });
        cx.subscribe(&slider, move |this, source, event: &ControlEvent, cx| {
            if this.authoring.glow.as_ref() == Some(&source)
                && let ControlEvent::Moved(value) = event
            {
                let text = energy(*value).to_string();
                this.controls[i].update(cx, |v, cx| v.set_text(&text, cx));
                this.sheet.drafts[page][i] = text;
                this.error.clear();
                cx.notify();
            }
        })
        .detach();
        self.authoring.glow = Some(slider);
    }

    pub(super) fn glow_row(&self, i: usize, stack: bool) -> Div {
        let text = match stops(&self.sheet.drafts[self.page][i]) {
            Some(n) if n.is_finite() => format!("{n:+.1} EV"),
            Some(_) => "Off".to_string(),
            None => "Invalid".to_string(),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .when(!stack, |row| row.pl(px(154.)))
            .children(self.authoring.glow.clone())
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(self.kit.c("textDim"))
                    .child(text),
            )
    }

    pub(super) fn swatches(&self, field: usize, stack: bool, cx: &Context<Self>) -> Div {
        use blockstitch_view::definition::COLOR_PRESETS;
        let accent = self.kit.c("accent");
        let border = self.kit.c("border");
        let current = self.sheet.drafts[self.page][field].trim();
        let mut row = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .gap_1()
            .when(!stack, |r| r.pl(px(154.)));
        for (i, color) in COLOR_PRESETS
            .into_iter()
            .chain(["#FFFFFF", "#000000"])
            .enumerate()
        {
            row = row.child(
                div()
                    .id(("material-color", i))
                    .size(px(24.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if color.eq_ignore_ascii_case(current) {
                        accent
                    } else {
                        border
                    })
                    .bg(blockstitch_gpui::color(color, 1.))
                    .cursor_pointer()
                    .tab_index(0)
                    .role(Role::Button)
                    .aria_label(color)
                    .hover(move |s| s.border_color(accent))
                    .focus_visible(move |s| s.border_color(accent))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sheet.drafts[this.page][field] = color.into();
                        this.controls[field].update(cx, |v, cx| v.set_text(color, cx));
                        this.authoring.swatches = None;
                        this.error.clear();
                        cx.notify();
                    })),
            );
        }
        row
    }

    fn check_shader(&mut self, cx: &mut Context<Self>) {
        let path = self.sheet.draft("/_effect/settings/source").to_owned();
        let root = self.folder.clone();
        let three = self.sheet.three_d;
        self.authoring.shader = None;
        let read = cx.background_spawn(async move { check(&root, &path, three) });
        self.authoring.check = Some(cx.spawn(async move |form, cx| {
            let result = read.await;
            let _ = form.update(cx, |this, cx| {
                this.authoring.shader = Some(result);
                this.authoring.check = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn shader_tools(&self, cx: &Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_2().flex_none();
        if self.sheet.draft("/_effect/settings/source").is_empty() {
            return panel.child(div().text_size(px(12.)).text_color(self.kit.c("textDim"))
                .child("Choose a WESL file to check it, or open Node graph to export the current motion."));
        }
        let mut row = div().flex().items_center().gap_2();
        if self.authoring.check.is_some() {
            row = row.child("Checking shader…");
        } else {
            row = row.child(
                frame::button(&self.kit, "Check shader", false)
                    .on_click(cx.listener(|this, _, _, cx| this.check_shader(cx))),
            );
        }
        panel = panel.child(row);
        if let Some(verdict) = &self.authoring.shader {
            panel = panel.child(match verdict {
                Ok(()) => div()
                    .text_color(self.kit.c("textDim"))
                    .child("Shader check passed. Play checks types that depend on Bevy imports."),
                Err(e) => div().text_color(self.kit.c("danger")).child(e.clone()),
            });
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::{MIN, check, energy, slider_value, stops};
    use blockloom_core::material::GraphEffect;
    #[test]
    fn glow_attenuates_and_doubles_and_preserves_precision_in_the_number_field() {
        assert_eq!(energy(MIN), 0.);
        assert_eq!(energy(0.), 1.);
        assert_eq!(energy(2.), 4.);
        assert_eq!(energy(-2.), 0.25);
        assert_eq!(slider_value("0"), MIN);
        assert_eq!(slider_value("65536"), 14.);
        assert_eq!(stops("65536"), Some(16.));
        for s in ["NaN", "-1", "inf", ""] {
            assert!(stops(s).is_none());
        }
    }

    #[test]
    fn check_reads_draft_external_shader_again_after_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("motion.wesl");
        let shader = GraphEffect::default()
            .starter_graph()
            .to_wesl_asset()
            .unwrap();
        std::fs::write(&file, &shader).unwrap();
        for three in [true, false] {
            check(root, "motion.wesl", three).unwrap();
        }
        std::fs::write(&file, "fn broken(").unwrap();
        assert!(check(root, "motion.wesl", true).is_err());
        assert!(check(root, "../motion.wesl", true).is_err());
        assert_eq!(std::fs::read_to_string(file).unwrap(), "fn broken(");
    }
}

// Treat names as hints. The loaded primitives decide what can actually draw.
fn slot_names(data: &[u8]) -> Option<Vec<String>> {
    let json = if data.starts_with(b"glTF") {
        let size = u32::from_le_bytes(data.get(12..16)?.try_into().ok()?) as usize;
        data.get(20..20usize.checked_add(size)?)?
    } else {
        data
    };
    let model: serde_json::Value = serde_json::from_slice(json).ok()?;
    let mut names = std::collections::BTreeMap::new();
    for m in model["materials"].as_array()? {
        if let Some(name) = m["name"]
            .as_str()
            .filter(|s| !s.is_empty() && s.trim() == *s)
        {
            *names.entry(name.to_owned()).or_insert(0) += 1;
        }
    }
    Some(
        names
            .into_iter()
            .filter_map(|(k, v)| (v == 1).then_some(k))
            .collect(),
    )
}

impl Form {
    pub(super) fn slot_choices(&self, i: usize, cx: &Context<Self>) -> Div {
        let mut row = div().flex().flex_none().flex_wrap().gap_1();
        for (j, name) in self.authoring.slots.iter().enumerate() {
            let value = name.clone();
            row = row.child(
                div()
                    .id(("finish-slot", j))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .tab_index(0)
                    .cursor_pointer()
                    .rounded(px(4.))
                    .px_2()
                    .py_1()
                    .bg(self.kit.c("hover"))
                    .child(name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sheet.drafts[this.page][i] = value.clone();
                        this.controls[i].update(cx, |v, cx| v.set_text(&value, cx));
                        cx.notify();
                    })),
            );
        }
        row
    }

    pub(super) fn finish_strip(&self) -> Option<Div> {
        let page = &self.sheet.pages[self.page];
        let prefix = page.fields.first()?.path.strip_suffix("/keep")?;
        let value = |key: &str| self.sheet.draft(&format!("{prefix}/{key}"));
        let num = |key: &str| value(key).parse::<f32>().ok().filter(|x| x.is_finite());
        let (strength, angle, grain, light, mid) = (
            num("strength")?,
            num("angle")?.to_radians(),
            num("grain")?,
            num("lighting")?,
            num("midpoint")?.clamp(0.05, 0.95),
        );
        let colors = [
            super::model::swatch(value("low"))?,
            super::model::swatch(value("middle"))?,
            super::model::swatch(value("high"))?,
        ];
        let mut bar = div().flex().flex_none().h(px(22.)).w_full();
        let v = 30f32.to_radians();
        for i in 0..48 {
            let l = (-80. + 160. * i as f32 / 47.).to_radians();
            let h = (v + l) * 0.5;
            let sep = 1. - v.cos() * (1. - light) - (v - h).cos() * light;
            let d = angle.cos() * (v.sin() * (1. - light) + h.sin() * light);
            let t = (1. - grain) * sep + grain * (3. * d * d).min(1.);
            let (a, b, w) = if t < mid {
                (0, 1, t / mid)
            } else {
                (1, 2, (t - mid) / (1. - mid))
            };
            let mut result = 0u32;
            for shift in [16u32, 8, 0] {
                let channel = |idx: usize| {
                    let c = ((colors[idx] >> shift) & 255) as f32 / 255.;
                    if c <= 0.04045 {
                        c / 12.92
                    } else {
                        ((c + 0.055) / 1.055).powf(2.4)
                    }
                };
                let x = (1. - strength + strength * ((1. - w) * channel(a) + w * channel(b)))
                    .clamp(0., 1.);
                let c = if x <= 0.0031308 {
                    12.92 * x
                } else {
                    1.055 * x.powf(1. / 2.4) - 0.055
                };
                result |= ((255. * c).round() as u32) << shift;
            }
            bar = bar.child(div().flex_1().h_full().bg(rgb(result)));
        }
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_1()
                .child(bar)
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(self.kit.c("textDim"))
                        .child("Tint only, smooth plane at 30°. Lamp from -80° to 80°."),
                ),
        )
    }
}
