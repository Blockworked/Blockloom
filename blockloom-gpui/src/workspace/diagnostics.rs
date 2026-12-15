//! Scene view settings live for the project session and never edit the world.
mod blend;
use super::{Editor, tool};
use blockloom_protocol::{DebugView as View, PathTracerView, PhysicsDebug, SceneView, VolumeDebug};
use blockstitch_gpui::controls::{ControlEvent, StitchControl};
use gpui::{prelude::*, *};

#[derive(Default, Clone, Copy, PartialEq)]
enum Page {
    #[default]
    Rendering,
    Physics,
    Snapping,
    Lighting,
    #[cfg(target_os = "linux")]
    Frame,
}

pub(super) struct Diagnostics {
    pub open: bool,
    page: Page,
    view: View,
    physics: PhysicsDebug,
    volumes: VolumeDebug,
    tracer: PathTracerView,
    bloom: u32,
    grid: [f32; 2],
    angle: f32,
    scale: f32,
    pub(super) fields: Vec<Entity<StitchControl>>,
}

impl Default for Diagnostics {
    fn default() -> Self {
        let view = SceneView::default();
        Self {
            open: false,
            page: Page::Rendering,
            view: view.debug_view,
            physics: view.physics,
            volumes: view.volumes,
            tracer: view.path_tracer,
            bloom: view.bloom_mip,
            grid: [10., 0.5],
            angle: view.angle,
            scale: view.scale,
            fields: Vec::new(),
        }
    }
}

const MODES: [(View, &str); 11] = [
    (View::Lit, "Lit"),
    (View::FalseColor, "False color"),
    (View::Clipping, "Clipping"),
    (View::Histogram, "Histogram"),
    (View::Waveform, "Waveform"),
    (View::Calibration, "Calibration"),
    (View::HdrPreview, "HDR preview"),
    (View::BloomMip, "Bloom level"),
    (View::SurfaceBlend, "Surface blend"),
    (View::CircleOfConfusion, "Blur size"),
    (View::AmbientOcclusion, "AO only"),
];

fn available(view: View, three: bool) -> bool {
    three
        || !matches!(
            view,
            View::SurfaceBlend | View::CircleOfConfusion | View::AmbientOcclusion
        )
}

impl Diagnostics {
    pub fn active(&self) -> bool {
        self.open
            || self.view != View::Lit
            || self.physics.any()
            || self.volumes != VolumeDebug::default()
            || self.tracer.enabled
    }

    pub fn apply(&self, view: &mut SceneView, three: bool) {
        view.grid = self.grid[usize::from(three)];
        view.angle = self.angle;
        view.scale = self.scale;
        view.debug_view = if available(self.view, three) {
            self.view
        } else {
            View::Lit
        };
        view.bloom_mip = self.bloom;
        view.physics = self.physics;
        if three {
            view.volumes = self.volumes;
            view.path_tracer = self.tracer;
        }
    }

    fn sync(&mut self, three: bool, editing: bool) -> bool {
        let mut changed = false;
        if !three {
            if !available(self.view, three) {
                self.view = View::Lit;
                changed = true;
            }
            if self.page == Page::Lighting {
                self.page = Page::Rendering;
            }
        }
        if (!editing || !three) && (self.tracer.enabled || self.volumes.freeze) {
            self.tracer.enabled = false;
            self.volumes.freeze = false;
            changed = true;
        }
        changed
    }
}

#[derive(Clone, Copy)]
enum Number {
    Pixels,
    Metres,
    Angle,
    Scale,
    Bloom,
    Samples,
    Seconds,
}

const FIELDS: [(Number, &str); 7] = [
    (Number::Pixels, "Grid (px)"),
    (Number::Metres, "Grid (m)"),
    (Number::Angle, "Angle (°)"),
    (Number::Scale, "Scale"),
    (Number::Bloom, "Level"),
    (Number::Samples, "Samples"),
    (Number::Seconds, "Seconds"),
];

impl Number {
    fn value(self, d: &Diagnostics) -> String {
        match self {
            Self::Pixels => d.grid[0].to_string(),
            Self::Metres => d.grid[1].to_string(),
            Self::Angle => d.angle.to_string(),
            Self::Scale => d.scale.to_string(),
            Self::Bloom => d.bloom.to_string(),
            Self::Samples => d.tracer.samples.to_string(),
            Self::Seconds => d.tracer.seconds.to_string(),
        }
    }

    fn set(self, d: &mut Diagnostics, raw: &str) {
        let Some(value) = raw.trim().parse::<f32>().ok().filter(|v| v.is_finite()) else {
            return;
        };
        match self {
            Self::Pixels => d.grid[0] = value.max(0.001),
            Self::Metres => d.grid[1] = value.max(0.001),
            Self::Angle => d.angle = value.max(0.1),
            Self::Scale => d.scale = value.max(0.001),
            Self::Bloom => d.bloom = value.round().clamp(0., 4.) as u32,
            Self::Samples => d.tracer.samples = value.round().max(1.) as u32,
            Self::Seconds => d.tracer.seconds = value.max(0.),
        }
    }

    fn shown(self, d: &Diagnostics, three: bool) -> bool {
        match self {
            Self::Pixels => d.page == Page::Snapping && !three,
            Self::Metres => d.page == Page::Snapping && three,
            Self::Angle | Self::Scale => d.page == Page::Snapping,
            Self::Bloom => d.page == Page::Rendering && d.view == View::BloomMip,
            Self::Samples | Self::Seconds => d.page == Page::Lighting && d.tracer.enabled,
        }
    }
}

type Toggle = (&'static str, fn(&mut Diagnostics) -> &mut bool);
const PHYSICS: [Toggle; 5] = [
    ("Collider shapes", |d| &mut d.physics.shapes),
    ("Bounding boxes", |d| &mut d.physics.aabbs),
    ("Contacts", |d| &mut d.physics.contacts),
    ("Joints", |d| &mut d.physics.joints),
    ("Body axes", |d| &mut d.physics.axes),
];
const LIGHTING: [Toggle; 4] = [
    ("Volume bounds", |d| &mut d.volumes.bounds),
    ("Heat map", |d| &mut d.volumes.heatmap),
    ("Freeze blend", |d| &mut d.volumes.freeze),
    ("Path tracing", |d| &mut d.tracer.enabled),
];

impl Editor {
    pub(super) fn sync_diagnostics(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let three = self.state["project"]["world"]["mode"] == "ThreeD";
        let editing =
            self.workspace.game_shown() && self.game.is_some() && self.state["running"] != true;
        if self.workspace.scene.diagnostics.sync(three, editing) {
            self.apply_scene(cx);
        }
        let d = &mut self.workspace.scene.diagnostics;
        if !editing || !d.open || !d.fields.is_empty() {
            return;
        }
        for (number, label) in FIELDS {
            let text = number.value(d);
            let field = super::scene_field(&self.kit, label, text, 64., window, cx);
            cx.subscribe(&field, move |this, field, event: &ControlEvent, cx| {
                if !matches!(
                    event,
                    ControlEvent::Accepted | ControlEvent::EditingFinished
                ) {
                    return;
                }
                let d = &mut this.workspace.scene.diagnostics;
                if !d.fields.contains(&field) {
                    return;
                }
                let old = number.value(d);
                if let Some(raw) = field.read(cx).text() {
                    number.set(d, &raw);
                }
                let text = number.value(d);
                field.update(cx, |f, cx| f.set_text(&text, cx));
                if text != old {
                    this.apply_scene(cx);
                    cx.notify();
                }
            })
            .detach();
            d.fields.push(field);
        }
    }

    #[cfg(target_os = "linux")]
    fn frame_settings(&self, cx: &Context<Self>) -> Div {
        use crate::game::viewport::{ASPECTS, RESOLUTIONS, Sizing};

        let kit = &self.kit;
        let Some(game) = self
            .game
            .as_ref()
            .map(|game| game.read(cx))
            .filter(|g| g.direct())
        else {
            return div()
                .text_color(kit.c("textDim"))
                .child("The MJPEG preview uses the runtime’s own frame size.");
        };
        let sizing = game.viewport.sizing;
        let chip = |id: usize, label: String, selected: bool, next: Sizing| {
            let hover = kit.c("hover");
            div()
                .id(("frame-size", id))
                .role(Role::Button)
                .aria_label(label.clone())
                .flex_none()
                .cursor_pointer()
                .rounded(px(5.))
                .px_2()
                .py_1()
                .when(selected, |s| {
                    s.bg(kit.c("selection")).text_color(kit.c("accent"))
                })
                .when(!selected, |s| s.hover(move |h| h.bg(hover)))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(game) = &this.game {
                        game.update(cx, |game, cx| {
                            game.viewport.sizing = next;
                            cx.notify();
                        });
                        cx.notify();
                    }
                }))
        };
        let row = |title: &'static str| {
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_1()
                .child(div().text_color(kit.c("textDim")).child(title))
        };
        let mut aspect = row("Aspect");
        for (i, &(label, ratio)) in ASPECTS.iter().enumerate() {
            aspect = aspect.child(chip(
                i,
                label.into(),
                sizing.aspect == ratio,
                sizing.with_aspect(ratio),
            ));
        }
        let mut sizes = row("Resolution").child(chip(
            ASPECTS.len(),
            "Free".into(),
            sizing.fixed.is_none(),
            Sizing {
                fixed: None,
                ..sizing
            },
        ));
        for (i, &(w, h)) in RESOLUTIONS.iter().enumerate() {
            if sizing.matches((w, h)) {
                let next = Sizing {
                    fixed: Some((w, h)),
                    ..sizing
                };
                sizes = sizes.child(chip(
                    ASPECTS.len() + 1 + i,
                    format!("{w} × {h}"),
                    sizing == next,
                    next,
                ));
            }
        }
        if let Some((w, h)) = game.render_size() {
            aspect = aspect.child(
                div()
                    .ml_auto()
                    .text_color(kit.c("textDim"))
                    .child(format!("Drawing {w} × {h}")),
            );
        }
        div().flex().flex_col().gap_1().child(aspect).child(sizes)
    }

    pub(super) fn diagnostics_bar(&self, cx: &Context<Self>) -> Div {
        let d = &self.workspace.scene.diagnostics;
        let three = self.state["project"]["world"]["mode"] == "ThreeD";
        let kit = &self.kit;
        let row = || div().flex().flex_wrap().items_center().gap_1();
        let mut tabs = row();
        for (page, name, icon) in [
            (Page::Rendering, "Display", "monitor"),
            (Page::Physics, "Physics", "box"),
            (Page::Snapping, "Snapping", "layout-grid"),
            (Page::Lighting, "Lighting", "sun"),
            #[cfg(target_os = "linux")]
            (Page::Frame, "Frame", "maximize"),
        ] {
            if page == Page::Lighting && !three {
                continue;
            }
            tabs = tabs.child(
                tool(kit, name, icon, d.page == page, true).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.workspace.scene.diagnostics.page = page;
                        cx.notify();
                    },
                )),
            );
        }
        tabs = tabs.child(
            tool(kit, "Save EXR", "camera", false, true).on_click(cx.listener(|this, _, _, cx| {
                this.request("capture_exr", serde_json::json!({}), cx);
            })),
        );
        let mut options = row();
        match d.page {
            #[cfg(target_os = "linux")]
            Page::Frame => options = self.frame_settings(cx),
            Page::Rendering => {
                for (mode, label) in MODES {
                    if !available(mode, three) {
                        continue;
                    }
                    let hover = kit.c("hover");
                    options = options.child(
                        div()
                            .id(label)
                            .role(Role::Button)
                            .aria_label(label)
                            .cursor_pointer()
                            .rounded(px(5.))
                            .px_2()
                            .py_1()
                            .when(mode == d.view, |s| {
                                s.bg(kit.c("selection")).text_color(kit.c("accent"))
                            })
                            .when(mode != d.view, |s| s.hover(move |h| h.bg(hover)))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.workspace.scene.diagnostics.view = mode;
                                this.apply_scene(cx);
                                cx.notify();
                            })),
                    );
                }
            }
            Page::Physics | Page::Lighting => {
                let toggles: &[Toggle] = if d.page == Page::Physics {
                    &PHYSICS
                } else {
                    &LIGHTING
                };
                let mut values = Diagnostics {
                    physics: d.physics,
                    volumes: d.volumes,
                    tracer: d.tracer,
                    ..Default::default()
                };
                for &(name, get) in toggles {
                    let active = *get(&mut values);
                    options = options.child(
                        tool(
                            kit,
                            name,
                            if active { "check" } else { "square" },
                            active,
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let flag = get(&mut this.workspace.scene.diagnostics);
                            *flag = !*flag;
                            this.apply_scene(cx);
                            cx.notify();
                        })),
                    );
                }
            }
            Page::Snapping => {
                options = options.child(
                    tool(
                        kit,
                        "Snap to grid",
                        "layout-grid",
                        self.workspace.scene.snap,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let scene = &mut this.workspace.scene;
                        scene.snap = !scene.snap;
                        this.apply_scene(cx);
                        cx.notify();
                    })),
                );
            }
        }
        for ((number, label), input) in FIELDS.into_iter().zip(&d.fields) {
            if number.shown(d, three) {
                options = options.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_color(kit.c("textDim"))
                        .child(label)
                        .child(input.clone()),
                );
            }
        }
        let mut bar = div()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .bg(kit.c("panel"))
            .px_2()
            .py_1()
            .text_size(px(12.))
            .border_b_1()
            .border_color(kit.c("borderSoft"))
            .child(tabs)
            .child(options);
        if d.tracer.enabled {
            let trace = &self.state["ray_tracing"];
            let status = if trace["available"] == false {
                trace["reason"]
                    .as_str()
                    .unwrap_or("Path tracing unavailable on this device.")
                    .to_owned()
            } else if trace["path_tracing"] == true {
                format!(
                    "{} samples in {:.1} s{}",
                    trace["samples"],
                    trace["seconds"].as_f64().unwrap_or(0.),
                    if trace["converged"] == true {
                        " (converged)"
                    } else {
                        ""
                    }
                )
            } else {
                "Starting path tracer…".into()
            };
            bar = bar.child(div().text_color(kit.c("textDim")).child(status));
        }
        if d.page == Page::Lighting {
            bar = bar.child(self.blend_details(d.volumes.freeze));
        }
        bar
    }
}

#[cfg(test)]
mod tests {
    use super::{Diagnostics, Number, SceneView, View};

    #[test]
    fn snap_units_are_independent_and_budgets_reject_nonfinite_input() {
        let mut d = Diagnostics::default();
        Number::Metres.set(&mut d, "0.25");
        Number::Pixels.set(&mut d, "12");
        Number::Angle.set(&mut d, "30");
        Number::Scale.set(&mut d, "NaN");
        Number::Samples.set(&mut d, "0");
        Number::Seconds.set(&mut d, "inf");
        Number::Bloom.set(&mut d, "5");
        let mut view = SceneView::default();
        d.apply(&mut view, true);
        assert_eq!(
            (view.grid, view.angle, view.scale, view.bloom_mip),
            (0.25, 30., 0.1, 4)
        );
        assert_eq!(
            (view.path_tracer.samples, view.path_tracer.seconds),
            (1, 60.)
        );
        d.apply(&mut view, false);
        assert_eq!(view.grid, 12.);
    }

    #[test]
    fn leaving_edit_mode_releases_reference_rendering_and_frozen_blends() {
        let mut d = Diagnostics {
            view: View::SurfaceBlend,
            ..Default::default()
        };
        d.physics.contacts = true;
        d.tracer.enabled = true;
        d.volumes.freeze = true;
        assert!(!d.sync(true, true));
        assert!(d.sync(true, false));
        assert!(!d.tracer.enabled && !d.volumes.freeze);
        assert!(d.sync(false, true));
        assert_eq!(d.view, View::Lit);
        assert!(d.physics.contacts);
    }
}
