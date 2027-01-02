//! The panel drawn: its bar, the layers and masks, and what is picked.
use super::controls::PRESETS;
use super::*;
use blockstitch_gpui::list_scroll::ListScroll;

impl EcologyPanel {
    fn bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let soft = self.kit.c("borderSoft");
        let picker = (self.terrains.len() > 1).then(|| {
            let (open, all) = (self.open.clone().unwrap_or_default(), self.terrains.clone());
            self.combo("open", "Which terrain", &open, all, window, cx)
        });
        let wind = controls::number(self.spec.ecology.wind);
        let wind = self.input("wind", "Wind blows towards", &wind, 52., window, cx);
        let on = self.spec.ecology.enabled;
        let grown = &self.report["grown"];
        let told = grown["patches_placed"].as_u64().map(|placed| {
            let kept = grown["patches_kept"].as_u64().unwrap_or_default();
            format!(
                "{placed} patches grown, {kept} kept, {} ms",
                grown["ms"].as_f64().unwrap_or_default()
            )
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .min_h(px(34.))
            .px_2()
            .when(self.width < WIDE, |d| d.flex_wrap().gap_y_1().py_1())
            .border_b_1()
            .border_color(soft)
            .child(
                self.mark("ecology-on", "Rules on", on, cx, move |this, cx| {
                    let (enabled, wind) = (Some(!on), None);
                    this.change(EcologyEdit::Settings { enabled, wind }, cx);
                }),
            )
            .child("Rules on")
            .child(self.line("Wind towards", "textDim"))
            .child(wind)
            .child(self.line("degrees", "textDim"))
            .when(self.width >= WIDE, |d| d.child(div().flex_1()))
            .when(self.width >= WIDE, |d| {
                d.children(told.map(|told| self.line(told, "textDim")))
            })
            .children(picker)
            .child(self.button(
                "ecology-probe",
                "Ask why here",
                "crosshair",
                (self.probing, true),
                cx,
                |this, cx| {
                    if let Some(open) = this.open.clone() {
                        cx.emit(Ask::Probe(open));
                    }
                },
            ))
    }

    /// What the report says of a layer.
    fn told(&self, layer: LayerRef) -> &Value {
        let all = self.report["layers"].as_array().into_iter().flatten();
        let layer = json!(layer);
        all.into_iter()
            .find(|l| l["layer"] == layer)
            .unwrap_or(&Value::Null)
    }

    fn layer_row(&self, layer: LayerRef, cx: &Context<Self>) -> Stateful<Div> {
        let (kit, told) = (&self.kit, self.told(layer));
        let (key, at, count) = match layer {
            LayerRef::Scatter { layer } => (layer as usize, layer, self.spec.scatter.len()),
            LayerRef::Grass { layer } => (1000 + layer as usize, layer, self.spec.grass.len()),
        };
        let (at, picked) = (at as usize, self.pick == layer);
        let name = match self.spec.layer_name(layer) {
            "" => "Unnamed".to_string(),
            name => name.to_string(),
        };
        let rules = self.spec.rules_of(layer).len();
        let wrong = told["rules"].as_array().into_iter().flatten();
        let wrong = wrong.into_iter().any(|r| r["problem"].is_string());
        let here = self.said.iter().find(|s| s.layer == layer);
        let count_there = told["standing"].as_u64();
        let said = match (count_there, rules) {
            (Some(n), 0) => n.to_string(),
            (Some(n), 1) => format!("{n}, 1 rule"),
            (Some(n), r) => format!("{n}, {r} rules"),
            (None, 0) => String::new(),
            (None, 1) => "1 rule".to_string(),
            (None, r) => format!("{r} rules"),
        };
        let hover = kit.c("hover");
        let step = |id: &'static str, label, glyph: &str, to: usize, cx: &Context<Self>| {
            self.button(
                (id, key),
                label,
                glyph,
                (false, false),
                cx,
                move |this, cx| {
                    this.pick = match layer {
                        LayerRef::Scatter { .. } => LayerRef::Scatter { layer: to as u32 },
                        LayerRef::Grass { .. } => LayerRef::Grass { layer: to as u32 },
                    };
                    this.change(EcologyEdit::MoveLayer { layer, to }, cx);
                },
            )
            .h(px(20.))
        };
        div()
            .id(("ecology-layer", key))
            .role(Role::ListItem)
            .aria_label(name.clone())
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(26.))
            .px_2()
            .rounded(px(4.))
            .cursor_pointer()
            .when(picked, |d| d.bg(kit.c("selection")))
            .hover(move |d| d.bg(hover))
            .children(here.map(|said| {
                let tone = if said.stands { "running" } else { "textDim" };
                div()
                    .size(px(7.))
                    .flex_none()
                    .rounded_full()
                    .border_1()
                    .border_color(kit.c(tone))
                    .when(said.stands, |d| d.bg(kit.c(tone)))
            }))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .when(wrong, |d| {
                d.child(
                    div()
                        .size(px(6.))
                        .flex_none()
                        .rounded_full()
                        .bg(kit.c("warning")),
                )
            })
            .child(self.line(said, "textDim"))
            .when(picked && at > 0, |d| {
                d.child(step(
                    "ecology-layer-up",
                    "Grow it earlier",
                    "chevron-up",
                    at - 1,
                    cx,
                ))
            })
            .when(picked && at + 1 < count, |d| {
                d.child(step(
                    "ecology-layer-down",
                    "Grow it later",
                    "chevron-down",
                    at + 1,
                    cx,
                ))
            })
            .on_click(cx.listener(move |this, _, _, cx| this.pick(layer, None, cx)))
    }

    fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let heading = |this: &Self, text: &'static str| {
            div()
                .flex_none()
                .px_2()
                .pt_1p5()
                .text_color(this.kit.c("textDim"))
                .child(text)
        };
        let mut list = div()
            .id("ecology-list")
            .flex()
            .flex_col()
            .p_1()
            .child(heading(self, "Scatter, first to last"));
        let mut grass = false;
        for layer in self.layers() {
            if matches!(layer, LayerRef::Grass { .. }) && !grass {
                grass = true;
                list = list.child(heading(self, "Grass, after all scatter"));
            }
            list = list.child(self.layer_row(layer, cx));
        }
        list = list.child(heading(self, "Masks"));
        for (at, mask) in self.spec.ecology.masks.clone().into_iter().enumerate() {
            let path = format!("mask:{at}");
            let name = self.input(&path, "Name of the mask", &mask.name, 92., window, cx);
            let clear = mask.keep_clear;
            let painted = !mask.map.is_empty();
            list = list.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .h(px(28.))
                    .child(name)
                    .child(self.mark(
                        ("ecology-clear", at),
                        "Keep it clear",
                        clear,
                        cx,
                        move |this, cx| {
                            let (name, keep_clear) = (None, Some(!clear));
                            let edit = EcologyEdit::SetMask {
                                mask: at,
                                name,
                                keep_clear,
                            };
                            this.change(edit, cx);
                        },
                    ))
                    .child(self.line("Keep clear", "textDim"))
                    .child(div().flex_1())
                    .child(self.button(
                        ("ecology-paint", at),
                        if painted {
                            "Paint it"
                        } else {
                            "Paint it (empty)"
                        },
                        "pencil",
                        (false, false),
                        cx,
                        move |this, cx| {
                            if let Some(open) = this.open.clone() {
                                cx.emit(Ask::Paint(open, at as u8));
                            }
                        },
                    ))
                    .child(self.button(
                        ("ecology-mask-cut", at),
                        "Remove the mask",
                        "trash",
                        (false, false),
                        cx,
                        move |this, cx| {
                            this.inputs.clear();
                            this.change(EcologyEdit::RemoveMask { mask: at }, cx);
                        },
                    )),
            );
        }
        let add = self.button(
            "ecology-mask-add",
            "Add a mask",
            "plus",
            (false, true),
            cx,
            |this, cx| {
                let taken = |name: &String| this.spec.ecology.masks.iter().any(|m| m.name == *name);
                let mut names = (1..).map(|n| match n {
                    1 => "Mask".to_string(),
                    n => format!("Mask {n}"),
                });
                let name = names.find(|n| !taken(n)).unwrap_or_default();
                let keep_clear = false;
                this.change(EcologyEdit::AddMask { name, keep_clear }, cx);
            },
        );
        list.child(div().flex().flex_none().p_1().child(add))
            .list_scroll_y(window, cx)
    }

    fn rule_card(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (kit, layer) = (self.kit.clone(), self.pick);
        let rules = self.spec.rules_of(layer);
        let (rule, count) = (rules[at].clone(), rules.len());
        let out = self.rule == Some(at);
        let problem = text(&self.told(layer)["rules"][at]["problem"]);
        let here = self.said.iter().find(|s| s.layer == layer);
        let decided = here.is_some_and(|s| {
            let mut steps = s.steps.iter();
            steps.any(|step| step.decided && step.rule == Some(at as u32))
        });
        let on = rule.enabled;
        let mark = self.mark(
            ("ecology-rule-on", at),
            "Rule on",
            on,
            cx,
            move |this, cx| {
                if let Some(mut value) = this.spec.rules_of(layer).get(at).cloned() {
                    value.enabled = !on;
                    let edit = EcologyEdit::SetRule {
                        layer,
                        rule: at,
                        value,
                    };
                    this.change(edit, cx);
                }
            },
        );
        let shift = |id: &'static str, label, glyph: &str, to: usize, cx: &Context<Self>| {
            self.button(
                (id, at),
                label,
                glyph,
                (false, false),
                cx,
                move |this, cx| {
                    this.rule = this.rule.map(|open| if open == at { to } else { open });
                    this.change(
                        EcologyEdit::MoveRule {
                            layer,
                            rule: at,
                            to,
                        },
                        cx,
                    );
                },
            )
        };
        let up = (at > 0).then(|| {
            shift(
                "ecology-rule-up",
                "Run it earlier",
                "chevron-up",
                at - 1,
                cx,
            )
        });
        let down = (at + 1 < count).then(|| {
            shift(
                "ecology-rule-down",
                "Run it later",
                "chevron-down",
                at + 1,
                cx,
            )
        });
        let cut = self.button(
            ("ecology-rule-cut", at),
            "Remove the rule",
            "trash",
            (false, false),
            cx,
            move |this, cx| {
                this.rule = None;
                this.inputs.clear();
                this.change(EcologyEdit::RemoveRule { layer, rule: at }, cx);
            },
        );
        let head = div()
            .id(("ecology-rule", at))
            .role(Role::Button)
            .aria_label(format!("Rule {}: {}", at + 1, rule.name))
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .child(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{}. {}", at + 1, rule.name)),
            )
            .children(up)
            .children(down)
            .child(cut)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.finish_fields(cx);
                this.inputs.clear();
                this.rule = if this.rule == Some(at) {
                    None
                } else {
                    Some(at)
                };
                cx.notify();
            }));
        let mut card = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .p_1p5()
            .rounded(px(5.))
            .border_1()
            .border_color(kit.c(if decided { "accent" } else { "borderSoft" }))
            .child(head)
            .child(self.line(rule.says(), "textDim"))
            .when(!problem.is_empty(), |d| {
                d.child(self.line(problem, "warning"))
            });
        if out {
            for (path, label, value, list) in self.settings() {
                let control = match list {
                    Some(list) => self.combo(path, label, &value, list, window, cx),
                    None => self.input(path, label, &value, 200., window, cx),
                };
                card = card.child(self.labeled(label, control));
            }
        }
        card
    }

    fn details(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let layer = self.pick;
        let sheet = div()
            .id("ecology-details")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap_1p5()
            .p_2()
            .list_scroll_y(window, cx);
        if self.layers().is_empty() {
            return sheet.child(self.line(
                "This terrain has no scatter or grass yet: add a layer in the inspector, then say here where it grows.",
                "textDim",
            ));
        }
        let name = self.spec.layer_name(layer).to_string();
        let name = self.input("layer-name", "Name of the layer", &name, 200., window, cx);
        let rules: Vec<_> = (0..self.spec.rules_of(layer).len())
            .map(|at| self.rule_card(at, window, cx))
            .collect();
        let none = rules.is_empty();
        let list = PRESETS.iter().enumerate();
        let list = list.map(|(n, (_, label))| (n.to_string(), label.to_string()));
        let at = PRESETS.iter().position(|(p, _)| *p == self.preset);
        let at = at.unwrap_or_default().to_string();
        let preset = self.combo("preset", "What to add", &at, list.collect(), window, cx);
        let add = self.button(
            "ecology-rule-add",
            "Add a rule",
            "plus",
            (false, true),
            cx,
            Self::add_rule,
        );
        sheet
            .children(self.refused.clone().map(|why| self.line(why, "danger")))
            .child(self.labeled("Layer", name))
            .children(self.spot_card(cx))
            .when(none, |d| {
                d.child(self.line(
                    "No rules: it grows by its density, clumping, paint and slope alone.",
                    "textDim",
                ))
            })
            .children(rules)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(preset)
                    .child(add),
            )
    }

    /// Why the picked layer's spot is full or empty, step by step.
    fn spot_card(&self, cx: &Context<Self>) -> Option<Div> {
        let kit = &self.kit;
        if let Some(why) = &self.sorry {
            return Some(self.line(why.clone(), "warning"));
        }
        let Some(said) = self.said.iter().find(|s| s.layer == self.pick) else {
            return self
                .probing
                .then(|| self.line("Click the ground in the scene view.", "textDim"));
        };
        // A chance over 1 grows everywhere, so the bars stop there.
        let most = said.steps.iter().map(|s| s.chance).fold(0.0, f32::max);
        let most = most.clamp(1e-4, 1.0);
        let narrow = self.width < WIDE;
        let steps = said.steps.iter().enumerate().map(|(n, step)| {
            let wide = (step.chance.min(1.0) / most).clamp(0.0, 1.0);
            let tone = if step.decided { "accent" } else { "textDim" };
            let (layer, rule) = (said.layer, step.rule.map(|k| k as usize));
            div()
                .id(("ecology-step", n))
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .when(narrow, |d| d.flex_wrap().gap_y(px(2.)))
                .when(rule.is_some(), |d| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.pick(layer, rule, cx)))
                })
                .child(
                    div()
                        .w(px(130.))
                        .flex_none()
                        .truncate()
                        .when(step.decided, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(step.name.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(60.))
                        .h(px(6.))
                        .rounded(px(3.))
                        .bg(kit.c("panelRaised"))
                        .child(
                            div()
                                .h_full()
                                .rounded(px(3.))
                                .w(relative(wide))
                                .bg(kit.c(tone)),
                        ),
                )
                .child(
                    div()
                        .w(px(48.))
                        .flex_none()
                        .child(format!("{:.1}%", step.chance * 100.0)),
                )
                .child(
                    div()
                        .min_w_0()
                        .map(|d| {
                            if narrow {
                                d.w_full().pb_1()
                            } else {
                                d.flex_1()
                            }
                        })
                        .text_color(kit.c("textDim"))
                        .child(step.says.clone()),
                )
        });
        let steps: Vec<_> = steps.collect();
        let size = (said.stands && matches!(said.layer, LayerRef::Scatter { .. })).then(|| {
            self.line(
                format!("{:.2} times its model's size", said.size),
                "textDim",
            )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap_1()
                .p_2()
                .rounded(px(5.))
                .bg(kit.c("panelRaised"))
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(said.verdict.clone()),
                )
                .children(size)
                .children(steps),
        )
    }
}

impl Render for EcologyPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = self.kit.clone();
        let base = div()
            .id("ecology")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(kit.c("panel"))
            .text_color(kit.c("text"))
            .text_size(px(12.));
        if self.open.is_none() {
            return base.child(div().p_3().child(self.line(
                "Nothing in this scene has a Terrain: add one, give it scatter or grass, then say here where each layer grows.",
                "textDim",
            )));
        }
        let wide = self.width >= WIDE;
        let bar = self.bar(window, cx);
        let list = self.list(window, cx);
        let details = self.details(window, cx);
        let soft = kit.c("borderSoft");
        let body = if wide {
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(
                    list.w(px(280.))
                        .h_full()
                        .flex_none()
                        .border_r_1()
                        .border_color(soft),
                )
                .child(details)
        } else {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    list.max_h(relative(0.45))
                        .flex_none()
                        .border_b_1()
                        .border_color(soft),
                )
                .child(details)
        };
        base.child(bar).child(body)
    }
}
