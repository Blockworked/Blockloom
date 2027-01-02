//! The Detail panel: which models load only the detail on screen, what their
//! packs came to, what the running scene holds of them, and why the thing in
//! the middle of the picture isn't finer.
use crate::{
    Editor,
    workspace::{PanelId, tool_with_id},
};
use blockloom_core::dense::{
    DenseSpec, DetailSettings,
    view::{Coarse, ERRORS, LEVELS, Middle, Paint, Report, WHYS, Watch, say},
};
use blockstitch_gpui::controls::Kit;
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{rc::Rc, time::Duration};

/// Narrower than this, what is picked goes under the list.
const WIDE: f64 = 620.;
/// How much of the model's size a push takes in, and moves it by.
const REACH: [(&str, f32); 3] = [("Small", 0.01), ("Medium", 0.03), ("Large", 0.1)];

/// A command for the project.
pub(super) struct Ask {
    cmd: &'static str,
    args: Value,
}

pub(super) struct DetailPanel {
    kit: Rc<Kit>,
    focus: FocusHandle,
    width: f64,
    shown: bool,
    project: String,
    models: Vec<Model>,
    run: Option<Report>,
    pick: Option<String>,
    watch: Watch,
    limits: DetailSettings,
    reach: usize,
    /// An answer is on its way.
    asked: bool,
    refused: Option<String>,
    poll: Option<Task<()>>,
}

/// A glTF file of the project, as the backend tells of it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Model {
    path: String,
    state: String,
    why: Option<String>,
    spec: DenseSpec,
    progress: Option<Progress>,
    pack: Option<Pack>,
    report: Option<Made>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Progress {
    done: usize,
    all: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Pack {
    bytes: u64,
    triangles: u64,
    low: [f32; 3],
    high: [f32; 3],
    reused: (u32, u32),
    ordinary: Vec<blockloom_core::dense::Refusal>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Made {
    pages: u64,
    clusters: u64,
    coarsest_triangles: u64,
    coarsest_bytes: u64,
    all_bytes: u64,
    bake: Option<Baked>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Baked {
    coarsest_error: f64,
}

impl Model {
    fn name(&self) -> &str {
        let file = self.path.rsplit('/').next().unwrap_or(&self.path);
        file.rsplit_once('.').map_or(file, |(name, _)| name)
    }

    /// What it is doing, in a word or two, and the colour to say it in.
    fn status(&self) -> (String, &'static str) {
        match (self.state.as_str(), &self.progress) {
            ("baking", Some(p)) if p.all > 0 => {
                (format!("Baking {}%", p.done * 100 / p.all), "accent")
            }
            ("baking", _) => ("Waiting to bake".into(), "accent"),
            ("ready", _) => ("Streams".into(), "text"),
            ("refused", _) => ("Can't stream".into(), "danger"),
            ("due", _) => ("Needs a bake".into(), "danger"),
            _ => ("Off".into(), "textDim"),
        }
    }

    fn size(&self) -> f32 {
        let pack = self.pack.clone().unwrap_or_default();
        let sides: [f32; 3] = std::array::from_fn(|i| pack.high[i] - pack.low[i]);
        sides.iter().map(|v| v * v).sum::<f32>().sqrt()
    }
}

impl EventEmitter<Ask> for DetailPanel {}

impl Editor {
    pub(crate) fn ensure_detail(&mut self, cx: &mut Context<Self>) -> Entity<DetailPanel> {
        if let Some(panel) = &self.detail {
            return panel.clone();
        }
        let panel = cx.new(|cx| DetailPanel::new(self.kit.clone(), cx));
        cx.subscribe(&panel, move |this, source, ask: &Ask, cx| {
            if this.detail.as_ref() == Some(&source) {
                let mut args = ask.args.clone();
                args["_detail"] = true.into();
                this.request(ask.cmd, args, cx);
            }
        })
        .detach();
        self.detail = Some(panel.clone());
        self.sync_detail(cx);
        panel
    }

    pub(super) fn sync_detail(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.detail {
            panel.update(cx, |panel, cx| panel.sync(&self.state, cx));
        }
    }

    /// The scene is only asked about its detail while the panel is open.
    pub(super) fn show_detail(&mut self, cx: &mut Context<Self>) {
        let shown = self.panel_visible_anywhere(&PanelId::Detail);
        if let Some(panel) = &self.detail
            && panel.read(cx).shown != shown
        {
            panel.update(cx, |panel, cx| panel.show(shown, cx));
        }
    }

    pub(super) fn detail_reply(&mut self, result: Result<Value, String>, cx: &mut Context<Self>) {
        if let Some(panel) = &self.detail {
            panel.update(cx, |panel, cx| panel.answer(result, cx));
        }
    }
}

impl DetailPanel {
    fn new(kit: Rc<Kit>, cx: &mut Context<Self>) -> Self {
        Self {
            kit,
            focus: cx.focus_handle(),
            width: 0.,
            shown: false,
            project: String::new(),
            models: vec![],
            run: None,
            pick: None,
            watch: Watch::default(),
            limits: DetailSettings::default(),
            reach: 1,
            asked: false,
            refused: None,
            poll: None,
        }
    }

    fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        let project = state["project_path"].as_str().unwrap_or_default();
        if self.project != project {
            self.project = project.to_owned();
            self.models.clear();
            (self.run, self.pick, self.refused) = (None, None, None);
            cx.notify();
        }
        let limits = &state["project"]["settings"]["detail"];
        let limits = DetailSettings::deserialize(limits).unwrap_or_default();
        if self.limits != limits {
            self.limits = limits;
            cx.notify();
        }
    }

    fn show(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.shown = shown;
        self.watch.on = shown;
        self.tell(cx);
        self.poll = shown.then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    let more = this.update(cx, |this, cx| {
                        if !this.asked && !this.project.is_empty() {
                            this.asked = true;
                            this.ask("dense_models", json!({}), cx);
                        }
                    });
                    if more.is_err() {
                        return;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                }
            })
        });
    }

    fn ask(&mut self, cmd: &'static str, args: Value, cx: &mut Context<Self>) {
        cx.emit(Ask { cmd, args });
    }

    fn tell(&mut self, cx: &mut Context<Self>) {
        let watch = serde_json::to_value(&self.watch).unwrap_or_default();
        self.ask("watch_detail", watch, cx);
        cx.notify();
    }

    fn answer(&mut self, result: Result<Value, String>, cx: &mut Context<Self>) {
        match result {
            Ok(value) if value["models"].is_array() => {
                // One model alone is the answer to a change.
                let models = Vec::<Model>::deserialize(&value["models"]).unwrap_or_default();
                if value["all"] == true {
                    self.asked = false;
                    let run = Option::<Report>::deserialize(&value["run"]).unwrap_or_default();
                    if self.models == models && self.run == run {
                        return;
                    }
                    (self.models, self.run) = (models, run);
                    let here = |path: &String| self.models.iter().any(|m| m.path == *path);
                    if !self.pick.as_ref().is_some_and(here) {
                        let on = self.models.iter().find(|m| m.spec.on);
                        self.pick = on.or(self.models.first()).map(|m| m.path.clone());
                    }
                } else {
                    for model in models {
                        if let Some(old) = self.models.iter_mut().find(|m| m.path == model.path) {
                            *old = model;
                        }
                    }
                }
            }
            Ok(_) => return,
            Err(why) => {
                self.asked = false;
                self.refused = Some(why);
            }
        }
        cx.notify();
    }

    pub(super) fn set_width(&mut self, width: f64, cx: &mut Context<Self>) {
        if (self.width - width).abs() >= 1. {
            self.width = width;
            cx.notify();
        }
    }

    pub(super) fn set_kit(&mut self, kit: Rc<Kit>, cx: &mut Context<Self>) {
        self.kit = kit;
        cx.notify();
    }

    fn picked(&self) -> Option<&Model> {
        let pick = self.pick.as_ref()?;
        self.models.iter().find(|m| m.path == *pick)
    }

    // ── Changing things ─────────────────────────────────────────────────

    fn set(&mut self, on: bool, spec: &DenseSpec, cx: &mut Context<Self>) {
        let Some(path) = self.pick.clone() else {
            return;
        };
        self.refused = None;
        let args = json!({"path": path, "on": on, "settings": spec.settings});
        self.ask("set_dense", args, cx);
    }

    /// Moves the surface in the middle of the picture out, or in.
    fn push(&mut self, out: bool, cx: &mut Context<Self>) {
        let (Some(model), Some(middle)) = (
            self.picked(),
            self.run.as_ref().and_then(|run| run.middle.clone()),
        ) else {
            return;
        };
        let radius = (model.size() * REACH[self.reach].1).max(1e-3);
        let far = radius * if out { 0.4 } else { -0.4 };
        let args = json!({
            "path": model.path,
            "at": middle.spot,
            "radius": radius,
            "push": middle.out.map(|v| v * far),
        });
        self.refused = None;
        self.ask("edit_dense", args, cx);
    }

    // ── Drawing ─────────────────────────────────────────────────────────

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        glyph: &str,
        selected: bool,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        tool_with_id(&self.kit, id, label, glyph, selected, true)
            .tab_index(0)
            .when(!selected, |b| b.bg(self.kit.c("panelRaised")))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                run(this, cx);
                cx.notify();
            }))
    }

    fn head(&self, text: &'static str) -> Div {
        div()
            .flex_none()
            .pt_2()
            .font_weight(FontWeight::SEMIBOLD)
            .child(text)
    }

    fn line(&self, text: impl Into<SharedString>, tone: &str) -> Div {
        div()
            .flex_none()
            .text_color(self.kit.c(tone))
            .child(text.into())
    }

    fn row(&self, label: &'static str, value: impl Into<SharedString>) -> Div {
        div()
            .flex()
            .flex_none()
            .gap_2()
            .child(
                div()
                    .w(px(128.))
                    .flex_none()
                    .text_color(self.kit.c("textDim"))
                    .child(label),
            )
            .child(div().flex_1().min_w_0().child(value.into()))
    }

    /// One of a few values, side by side.
    fn choice<T: Copy + PartialEq + 'static>(
        &self,
        label: &'static str,
        options: &[(&'static str, T)],
        now: T,
        cx: &Context<Self>,
        set: impl Fn(&mut DenseSpec, T) + Copy + 'static,
    ) -> Div {
        let buttons = options.iter().map(|&(name, value)| {
            let on = now == value;
            div()
                .id(SharedString::from(format!("{label}-{name}")))
                .role(Role::Button)
                .aria_label(name)
                .tab_index(0)
                .cursor_pointer()
                .px_2()
                .h(px(24.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .bg(self.kit.c(if on { "selection" } else { "panelRaised" }))
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let Some(mut spec) = this.picked().map(|m| m.spec.clone()) else {
                        return;
                    };
                    set(&mut spec, value);
                    this.set(spec.on, &spec, cx);
                }))
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .child(
                div()
                    .w(px(128.))
                    .flex_none()
                    .text_color(self.kit.c("textDim"))
                    .child(label),
            )
            .children(buttons)
    }

    fn limits(&self, cx: &Context<Self>) -> Div {
        let now = self.limits;
        let save = |p: &mut Self, limits: DetailSettings, cx: &mut Context<Self>| {
            p.refused = None;
            p.ask("set_detail", json!({"detail": limits}), cx);
        };
        let steps = |label: &'static str,
                     unit: &'static str,
                     now: f32,
                     low: f32,
                     set: fn(&mut DetailSettings, f32)| {
            let step = |id: String, glyph: &'static str, name: &'static str, to: f32| {
                tool_with_id(&self.kit, SharedString::from(id), name, glyph, false, false)
                    .tab_index(0)
                    .bg(self.kit.c("panelRaised"))
                    .on_click(cx.listener(move |p, _, _, cx| {
                        let mut limits = p.limits;
                        set(&mut limits, to);
                        save(p, limits, cx);
                    }))
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .w(px(128.))
                        .flex_none()
                        .text_color(self.kit.c("textDim"))
                        .child(label),
                )
                .child(step(
                    format!("{label}-less"),
                    "minus",
                    "Less",
                    (now / 2.).max(low),
                ))
                .child(
                    div()
                        .w(px(84.))
                        .text_center()
                        .child(format!("{} {unit}", tidy(now))),
                )
                .child(step(format!("{label}-more"), "plus", "More", now * 2.))
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .child(self.head("Limits for the project"))
            .child(steps(
                "Graphics memory",
                "MiB",
                now.gpu_mb as f32,
                1.,
                |l, v| l.gpu_mb = v as u32,
            ))
            .child(steps(
                "Loading memory",
                "MiB",
                now.cpu_mb as f32,
                1.,
                |l, v| l.cpu_mb = v as u32,
            ))
            .child(steps(
                "Sent per frame",
                "MiB",
                now.upload_mb,
                0.25,
                |l, v| l.upload_mb = v,
            ))
            .child(steps("Error", "px", now.pixels, 0.25, |l, v| l.pixels = v))
    }

    /// How much of a limit is used: what is ready, and what is on its way.
    fn gauge(&self, label: &'static str, ready: u64, moving: u64, limit: u64) -> Div {
        let share = |bytes: u64| (bytes as f64 / limit.max(1) as f64).min(1.) as f32;
        let text = format!("{} of {}", mib(ready + moving), mib(limit));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(128.))
                    .flex_none()
                    .text_color(self.kit.c("textDim"))
                    .child(label),
            )
            .child(
                div()
                    .flex()
                    .w(px(160.))
                    .h(px(8.))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(self.kit.c("panelRaised"))
                    .child(
                        div()
                            .h_full()
                            .w(relative(share(ready)))
                            .bg(self.kit.c("accent")),
                    )
                    .child(
                        div()
                            .h_full()
                            .w(relative(share(moving).min(1. - share(ready))))
                            .bg(self.kit.c("textDim")),
                    ),
            )
            .child(text)
    }

    fn bar(&self, cx: &Context<Self>) -> Div {
        let paints = [
            ("detail-own", "Own look", "image", Paint::Off),
            ("detail-level", "Level", "layers", Paint::Level),
            ("detail-error", "Error", "ruler", Paint::Error),
            ("detail-why", "Why", "circle-question-mark", Paint::Why),
        ];
        let paints = paints.map(|(id, label, glyph, paint)| {
            self.button(
                id,
                label,
                glyph,
                self.watch.paint == paint,
                cx,
                move |p, cx| {
                    p.watch.paint = paint;
                    p.tell(cx);
                },
            )
        });
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .min_h(px(36.))
            .px_2()
            .gap_1()
            .child(
                div()
                    .pr_2()
                    .text_color(self.kit.c("textDim"))
                    .child("Show in the scene"),
            )
            .children(paints)
            .child(self.button(
                "detail-hold",
                "Hold still",
                "lock",
                self.watch.frozen,
                cx,
                |p, cx| {
                    p.watch.frozen = !p.watch.frozen;
                    p.tell(cx);
                },
            ))
    }

    /// What the colours in the scene stand for.
    fn legend(&self) -> Option<Div> {
        let limit = self.run.as_ref().map_or(1., |run| run.limits.pixels);
        let words: Vec<(String, &str)> = match self.watch.paint {
            Paint::Off => return None,
            Paint::Level => (LEVELS.iter().enumerate())
                .map(|(n, colour)| {
                    let name = match n {
                        0 => "Finest".into(),
                        n if n + 1 == LEVELS.len() => format!("{n} and up"),
                        n => n.to_string(),
                    };
                    (name, *colour)
                })
                .collect(),
            Paint::Error => (ERRORS.iter())
                .map(|(share, colour)| {
                    let name = match share.is_finite() {
                        true => format!("to {} px", tidy(share * limit)),
                        false => "more".into(),
                    };
                    (name, *colour)
                })
                .collect(),
            Paint::Why => (WHYS.iter())
                .map(|(why, colour)| (short(*why).into(), *colour))
                .collect(),
        };
        let chips = words.into_iter().map(|(name, colour)| {
            let colour = u32::from_str_radix(&colour[1..], 16).unwrap_or_default();
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().size(px(10.)).rounded(px(2.)).bg(rgb(colour)))
                .child(name)
        });
        Some(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .px_2()
                .pb_1()
                .gap_3()
                .children(chips),
        )
    }

    fn list(&self, cx: &Context<Self>) -> Stateful<Div> {
        let hover = self.kit.c("hover");
        let rows = self.models.iter().map(|model| {
            let (status, tone) = model.status();
            let path = model.path.clone();
            let on = self.pick.as_ref() == Some(&model.path);
            div()
                .id(SharedString::from(model.path.clone()))
                .role(Role::Button)
                .aria_label(SharedString::from(format!("{}, {status}", model.name())))
                .tab_index(0)
                .cursor_pointer()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .h(px(26.))
                .px_2()
                .when(on, |r| r.bg(self.kit.c("selection")))
                .hover(move |r| r.bg(hover))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(model.name().to_owned()),
                )
                .child(div().flex_none().text_color(self.kit.c(tone)).child(status))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pick = Some(path.clone());
                    this.refused = None;
                    cx.notify();
                }))
        });
        div()
            .id("detail-models")
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .children(rows)
    }

    fn about(&self, model: &Model, cx: &Context<Self>) -> Div {
        let on = model.spec.on;
        let (status, tone) = model.status();
        let baking = model.state == "baking";
        let mut out = div().flex().flex_col().flex_none().gap_1().child(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(model.name().to_owned()),
                )
                .child(self.line(status, tone))
                .child(div().flex_1())
                .when(baking, |bar| {
                    bar.child(self.button("detail-stop", "Stop", "x", false, cx, |p, cx| {
                        if let Some(path) = p.pick.clone() {
                            p.ask("cancel_dense", json!({"path": path}), cx);
                        }
                    }))
                })
                .when(on && !baking, |bar| {
                    bar.child(self.button(
                        "detail-bake",
                        "Bake again",
                        "refresh-cw",
                        false,
                        cx,
                        |p, cx| {
                            if let Some(path) = p.pick.clone() {
                                p.ask("bake_dense", json!({"path": path}), cx);
                            }
                        },
                    ))
                })
                .child(self.button(
                    "detail-on",
                    if on {
                        "Stop streaming"
                    } else {
                        "Stream detail"
                    },
                    if on { "power-off" } else { "power" },
                    false,
                    cx,
                    move |p, cx| {
                        if let Some(spec) = p.picked().map(|m| m.spec.clone()) {
                            p.set(!on, &spec, cx);
                        }
                    },
                )),
        );
        if !on {
            return out.child(self.line(
                "Streaming bakes the model into pieces at many levels, and the game loads only the ones on screen. The model file stays as it is.",
                "textDim",
            ));
        }
        if let Some(why) = model.why.clone().filter(|_| !baking) {
            out = out.child(self.line(why, "danger"));
        }
        if let Some(pack) = &model.pack {
            for refusal in &pack.ordinary {
                out = out.child(self.line(format!("Drawn whole: {refusal}"), "danger"));
            }
            let made = model.report.clone().unwrap_or_default();
            out = out
                .child(self.row(
                    "Triangles",
                    format!(
                        "{} at the finest, {} always loaded",
                        count(pack.triangles),
                        count(made.coarsest_triangles)
                    ),
                ))
                .child(self.row(
                    "Size",
                    format!(
                        "{} on disk, {} on the graphics card if all of it were loaded",
                        mib(pack.bytes),
                        mib(made.all_bytes)
                    ),
                ))
                .child(self.row(
                    "Pieces",
                    format!(
                        "{} clusters in {} pages",
                        count(made.clusters),
                        count(made.pages)
                    ),
                ));
            if let Some(bake) = made.bake {
                out = out.child(self.row(
                    "Coarsest level",
                    format!(
                        "off by {} m at most, {}",
                        tidy(bake.coarsest_error as f32),
                        mib(made.coarsest_bytes)
                    ),
                ));
            }
            let (reused, sections) = pack.reused;
            if reused > 0 {
                out = out.child(self.row(
                    "Last bake",
                    format!("kept {reused} of {sections} sections as they were"),
                ));
            }
        }
        let settings = model.spec.settings;
        let weights = [("None", 0.), ("Some", 0.5), ("More", 1.), ("Most", 3.)];
        out = out
            .child(self.head("How it is baked"))
            .child(self.choice(
                "Triangles a cluster",
                &[("128", 128), ("256", 256), ("384", 384), ("768", 768)],
                settings.cluster,
                cx,
                |spec, v| spec.settings.cluster = v,
            ))
            .child(
                self.choice("Keep shading", &weights, settings.normals, cx, |spec, v| {
                    spec.settings.normals = v
                }),
            )
            .child(self.choice(
                "Keep textures",
                &weights,
                settings.textures,
                cx,
                |spec, v| spec.settings.textures = v,
            ))
            .child(self.choice(
                "Keep thin parts",
                &[("Yes", true), ("No", false)],
                settings.thin,
                cx,
                |spec, v| spec.settings.thin = v,
            ));
        let strokes = model.spec.strokes.len();
        let aimed = (self.run.as_ref())
            .and_then(|run| run.middle.as_ref())
            .is_some_and(|middle| middle.source == model.path);
        let edits = match strokes {
            0 => "No edits".into(),
            1 => "1 edit".into(),
            n => format!("{n} edits"),
        };
        out = out
            .child(self.head("Edit the shape"))
            .child(self.line(
                match aimed {
                    true => "Changes the surface in the middle of the picture, and what collides with it.",
                    false => "Point the scene view at this model to change its surface.",
                },
                "textDim",
            ))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .children(REACH.iter().enumerate().map(|(n, &(name, _))| {
                        let ids = ["detail-small", "detail-medium", "detail-large"];
                        self.button(ids[n], name, "circle", self.reach == n, cx, move |p, _| {
                            p.reach = n;
                        })
                    }))
                    .when(aimed && !baking, |bar| {
                        bar.child(self.button("detail-out", "Push out", "arrow-up", false, cx, |p, cx| {
                            p.push(true, cx)
                        }))
                        .child(self.button("detail-in", "Push in", "arrow-down", false, cx, |p, cx| {
                            p.push(false, cx)
                        }))
                    })
                    .when(strokes > 0 && !baking, |bar| {
                        bar.child(self.button("detail-undo", "Undo edit", "undo-2", false, cx, |p, cx| {
                            if let Some(path) = p.pick.clone() {
                                p.ask("undo_dense_edit", json!({"path": path}), cx);
                            }
                        }))
                    })
                    .child(div().pl_1().text_color(self.kit.c("textDim")).child(edits)),
            );
        out
    }

    fn middle(&self, middle: &Middle) -> Div {
        let name = middle.source.rsplit('/').next().unwrap_or_default();
        let at = match middle.level {
            0 => "its finest level".into(),
            n => format!("level {n} of {}", middle.levels),
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .child(self.head("In the middle of the picture"))
            .child(self.row("Model", format!("{name}, {}", middle.material)))
            .child(self.row("Shown at", format!("{at}, {} away", tidy(middle.away))))
            .child(self.row(
                "Error",
                format!(
                    "{} px, which is {} there",
                    tidy(middle.pixels),
                    tidy(middle.error)
                ),
            ))
            .when(middle.finer_bytes > 0, |d| {
                d.child(self.row("Finer takes", mib(middle.finer_bytes)))
            })
            .child(self.row("Why not finer", say(middle.why)))
    }

    fn running(&self) -> Div {
        let out = div().flex().flex_col().flex_none().gap_1();
        let Some(run) = &self.run else {
            return out
                .child(self.head("In the scene"))
                .child(self.line("Open a 3D scene to see what it loads.", "textDim"));
        };
        let (ledger, totals) = (&run.ledger, &run.totals);
        let mut out = out;
        if let Some(middle) = &run.middle {
            out = out.child(self.middle(middle));
        }
        out = out
            .child(self.head("Memory"))
            .child(self.gauge(
                "Graphics",
                ledger.ready,
                ledger.arriving + ledger.leaving,
                run.limits.gpu,
            ))
            .child(self.gauge(
                "Loading",
                ledger.heads,
                ledger.cpu() - ledger.heads,
                run.limits.cpu,
            ))
            .child(self.row(
                "On the card",
                format!(
                    "{} given to detail, {} at most so far",
                    mib(run.held),
                    mib(run.most_held)
                ),
            ));
        if run.whole > 0 {
            out = out.child(self.row(
                "Packs",
                format!(
                    "{} held whole, since there are no files here",
                    mib(run.whole)
                ),
            ));
        }
        out = out
            .child(self.head("Loading"))
            .child(self.row(
                "Pages",
                format!(
                    "{} being read, {} waiting, {} in and {} out so far",
                    run.reading,
                    run.queued,
                    count(totals.pages_in),
                    count(totals.pages_out)
                ),
            ))
            .child(self.row(
                "Traffic",
                format!(
                    "{} read, {} sent to the card",
                    mib(totals.read),
                    mib(totals.sent)
                ),
            ))
            .child(self.row(
                "Stalls",
                format!(
                    "{} frames behind, {} short of memory",
                    count(totals.behind),
                    count(totals.squeezed)
                ),
            ))
            .child(self.row(
                "Trouble",
                format!(
                    "{} unreadable, {} with no place, {} too late",
                    totals.failed, totals.refused, totals.stale
                ),
            ))
            .child(self.row(
                "Choosing",
                format!(
                    "{} ms a frame, {} ms at worst",
                    tidy(run.choosing),
                    tidy(run.longest)
                ),
            ))
            .child(self.head("Models in the scene"));
        for seen in &run.models {
            let name = seen.source.rsplit('/').next().unwrap_or_default();
            let state = match (&seen.behind, seen.starting) {
                (_, true) => "waiting for its coarsest level".into(),
                (Some(why), _) => format!("shows the last bake. {why}"),
                (None, _) if seen.standing.squeezed > 0 => format!(
                    "{} places short of memory",
                    count(seen.standing.squeezed.into())
                ),
                (None, _) => format!("off by {} px at most", tidy(seen.standing.worst)),
            };
            out = out.child(self.line(
                format!(
                    "{name}: {} of {} triangles, {state}",
                    count(seen.triangles),
                    count(seen.finest)
                ),
                "text",
            ));
        }
        for plain in &run.ordinary {
            let name = plain.source.rsplit('/').next().unwrap_or_default();
            out = out.child(self.line(format!("{name} draws whole. {}", plain.why), "danger"));
        }
        out
    }
}

/// A word for the colour of a reason.
fn short(why: Coarse) -> &'static str {
    match why {
        Coarse::Finest => "Finest there is",
        Coarse::Enough => "Fine enough",
        Coarse::Loading => "On its way",
        Coarse::Queued => "Waiting",
        Coarse::Budget => "No room",
        Coarse::Broken => "Unreadable",
    }
}

fn mib(bytes: u64) -> String {
    let mib = bytes as f64 / f64::from(1 << 20);
    match mib {
        m if m >= 100. => format!("{m:.0} MiB"),
        m if m >= 1. => format!("{m:.1} MiB"),
        m => format!("{:.0} KiB", m * 1024.),
    }
}

/// With a comma every three digits.
fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Three digits that matter.
fn tidy(v: f32) -> String {
    match v.abs() {
        0. => "0".into(),
        a if a >= 100. => format!("{v:.0}"),
        a if a >= 10. => format!("{v:.1}"),
        a if a >= 0.1 => format!("{v:.2}"),
        a if a >= 0.001 => format!("{v:.4}"),
        _ => "under 0.001".into(),
    }
}

impl Focusable for DetailPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DetailPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = self.width >= WIDE;
        let soft = self.kit.c("borderSoft");
        let body = if self.models.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .text_color(self.kit.c("textDim"))
                .child("Import a .glb or .gltf model to stream its detail.")
                .into_any_element()
        } else {
            let about = self.picked().map(|model| self.about(model, cx));
            let pages = div()
                .id("detail-page")
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .gap_1()
                .p_2()
                .overflow_y_scroll()
                .children(about)
                .child(self.limits(cx))
                .child(self.running());
            let list = self.list(cx).flex_none().border_color(soft);
            let body = div().flex().flex_1().min_h_0();
            match wide {
                true => body.child(list.w(px(230.)).h_full().border_r_1()),
                false => body
                    .flex_col()
                    .child(list.w_full().max_h(px(112.)).border_b_1()),
            }
            .child(pages)
            .into_any_element()
        };
        let refused = self.refused.clone();
        div()
            .track_focus(&self.focus)
            .size_full()
            .bg(self.kit.c("panel"))
            .text_size(px(12.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.bar(cx))
            .children(self.legend())
            .children(refused.map(|why| self.line(why, "danger").px_2().py_1()))
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{DenseSpec, Model, Report, count, mib, tidy};
    use serde::Deserialize;
    use serde_json::json;

    #[test]
    fn numbers_are_short_and_exact_enough() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(3_036_342), "3,036,342");
        assert_eq!(mib(48 << 20), "48.0 MiB");
        assert_eq!(mib(2048), "2 KiB");
        assert_eq!(tidy(0.0123), "0.0123");
        assert_eq!(tidy(12.34), "12.3");
    }

    #[test]
    fn what_the_backend_says_is_understood() {
        let model: Model = serde_json::from_value(json!({
            "path": "assets/coast/cliff.glb",
            "state": "baking",
            "progress": {"done": 3, "all": 12},
            "spec": DenseSpec { on: true, ..DenseSpec::default() },
            "pack": null,
            "report": null,
            "why": null,
        }))
        .unwrap();
        assert_eq!(model.name(), "cliff");
        assert_eq!(model.status().0, "Baking 25%");
        let report = serde_json::to_value(Report::default()).unwrap();
        assert!(Report::deserialize(&report).is_ok());
    }
}
