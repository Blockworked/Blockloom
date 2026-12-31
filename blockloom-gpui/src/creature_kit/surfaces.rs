//! Edit material regions and profiles on existing rig roles.
mod controls;
mod fit;
#[cfg(test)]
mod tests;
use super::{
    view::{row, stack, title},
    *,
};
use blockloom_core::creature_kit::surface::{Book, Change, Color, Grain, Proof, Stencil, Surface};
use blockstitch_gpui::list_scroll::ListScroll;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Form,
    Region,
    Pattern,
    Bend,
    Fit,
}
struct Revision {
    book: Book,
    role: String,
}
pub(super) struct Paint {
    pub book: Book,
    pub cost: Value,
    pub copied: bool,
    role: String,
    hints: BTreeMap<String, (String, Surface)>,
    undo: Vec<Revision>,
    redo: Vec<Revision>,
    alternative: Option<Book>,
    before: bool,
    proof: Proof,
    tab: Tab,
    layer: usize,
    ring: usize,
    point: usize,
    fine: bool,
    drawing: Option<(Surface, Proof, Arc<Image>)>,
}

impl Paint {
    pub(super) fn ready(&self) -> bool {
        !self.book.parts.is_empty() && self.alternative.is_none()
    }
    pub fn open(value: &Value) -> Result<Self, String> {
        let book: Book =
            serde_json::from_value(value["family"].clone()).map_err(|e| e.to_string())?;
        let mut hints = BTreeMap::new();
        for hint in value["hints"].as_array().into_iter().flatten() {
            let name = |key: &str| hint[key].as_str().unwrap_or_default().to_owned();
            let face: Surface =
                serde_json::from_value(hint["face"].clone()).map_err(|e| e.to_string())?;
            hints.insert(name("role"), (name("name"), face));
        }
        let role = book
            .parts
            .iter()
            .max_by_key(|(_, f)| (f.stencil.is_some(), f.layers.len()))
            .map(|(k, _)| k)
            .or_else(|| hints.keys().next())
            .cloned()
            .ok_or("No editable roles: open a saved rig with a plate or body")?;
        Ok(Self {
            book,
            role,
            hints,
            cost: Value::Null,
            copied: false,
            undo: vec![],
            redo: vec![],
            alternative: None,
            before: false,
            proof: Proof::Paint,
            tab: Tab::Form,
            layer: 0,
            ring: 0,
            point: 0,
            fine: false,
            drawing: None,
        })
    }
    fn shown(&self) -> &Surface {
        let source = if self.before {
            &self.book
        } else {
            self.alternative.as_ref().unwrap_or(&self.book)
        };
        source
            .parts
            .get(&self.role)
            .unwrap_or_else(|| &self.hints[&self.role].1)
    }
    /// What its author calls a slot.
    fn title(&self, key: &str) -> String {
        let slot = self.book.sheet.as_ref().and_then(|s| s.get(key));
        slot.map(|s| s.name.clone())
            .or_else(|| Some(self.hints.get(key)?.0.clone()))
            .unwrap_or_else(|| key.to_owned())
    }
    fn choose(&mut self, key: String) {
        self.role = key;
        self.layer = 0;
        self.ring = 0;
        self.point = 0;
    }
    fn swap(&mut self, rev: Revision) -> Revision {
        let old = Revision {
            book: std::mem::replace(&mut self.book, rev.book),
            role: self.role.clone(),
        };
        self.choose(rev.role);
        old
    }
    fn travel(&mut self, undo: bool) {
        let entry = if undo {
            self.undo.pop()
        } else {
            self.redo.pop()
        };
        if let Some(rev) = entry {
            let old = self.swap(rev);
            if undo {
                self.redo.push(old)
            } else {
                self.undo.push(old)
            }
        }
    }
    fn save(&mut self, book: Book) {
        if self.book == book {
            return;
        }
        if self.undo.len() >= 40 {
            self.undo.remove(0);
        }
        self.undo.push(Revision {
            role: self.role.clone(),
            book: std::mem::replace(&mut self.book, book),
        });
        self.redo.clear();
    }
    fn alter(&mut self, f: impl FnOnce(&mut Surface, &mut Self)) -> Result<(), String> {
        self.try_alter(|s, p| {
            f(s, p);
            Ok(())
        })
    }
    fn try_alter(
        &mut self,
        f: impl FnOnce(&mut Surface, &mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut s = self.shown().clone();
        let saved = (self.layer, self.ring, self.point);
        if let Err(e) = f(&mut s, self).and_then(|()| s.validate()) {
            (self.layer, self.ring, self.point) = saved;
            return Err(format!("{} {e}", self.title(&self.role)));
        }
        let mut next = self.book.clone();
        next.parts.insert(self.role.clone(), s);
        self.save(next);
        Ok(())
    }
    fn decide(&mut self, keep: bool) {
        if let Some(new) = self.alternative.take()
            && keep
        {
            self.save(new);
        }
        self.before = false;
    }
    fn image(&mut self) -> Result<Arc<Image>, String> {
        let s = self.shown();
        if let Some((old, mode, image)) = &self.drawing
            && *mode == self.proof
            && old == s
        {
            return Ok(image.clone());
        }
        let d = s.drawing(self.proof, 406)?;
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, d.data));
        self.drawing = Some((s.clone(), self.proof, image.clone()));
        Ok(image)
    }
}
impl Panel {
    fn painter(&self) -> &Paint {
        self.paint.as_ref().unwrap()
    }
    fn painting(&self) -> bool {
        self.pending.is_none() && self.page != Page::Review && self.painter().alternative.is_none()
    }
    fn apply_paint(
        &mut self,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Paint) -> Result<(), String>,
    ) {
        if self.pending.is_some() || self.page == Page::Review {
            return;
        }
        self.error = apply(self.paint.as_mut().unwrap())
            .err()
            .unwrap_or_default();
        self.ready = None;
        cx.notify()
    }
    fn act(
        &self,
        label: &'static str,
        selected: bool,
        can: bool,
        cx: &Context<Self>,
        apply: impl Fn(&mut Paint) + 'static,
    ) -> Stateful<Div> {
        self.button(label, label, selected, can).when(can, |b| {
            b.on_click(cx.listener(move |this, _, _, cx| {
                this.apply_paint(cx, |p| {
                    apply(p);
                    Ok(())
                })
            }))
        })
    }
    fn roles(&self, cx: &Context<Self>) -> Div {
        let p = self.painter();
        let mut list = stack().gap_1().child(title("Rig roles"));
        let occupied = p.book.keys();
        for (idx, key) in p
            .book
            .parts
            .keys()
            .chain(p.hints.keys().filter(|k| !occupied.contains(*k)))
            .enumerate()
        {
            let role = key.clone();
            let painted = p.book.parts.get(key);
            let hint = p.hints.get(key);
            let name = p.title(key);
            let face = painted.unwrap_or_else(|| &hint.unwrap().1);
            let hover = self.kit.c("hover");
            let selected = role == p.role;
            list = list.child(
                div()
                    .id(("paint-role", idx))
                    .role(gpui::Role::Button)
                    .aria_label(format!("Edit {name}"))
                    .aria_selected(selected)
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_1()
                    .border_1()
                    .border_color(self.kit.c("borderSoft"))
                    .rounded(px(5.))
                    .when(selected, |b| {
                        b.bg(self.kit.c("selection"))
                            .border_color(self.kit.c("accent"))
                    })
                    .when(self.painting(), |b| {
                        b.cursor_pointer()
                            .tab_index(0)
                            .hover(move |b| b.bg(hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.apply_paint(cx, |p| {
                                    p.choose(role.clone());
                                    Ok(())
                                });
                                this.fill_slot(cx);
                            }))
                    })
                    .child(swatch(face.materials[0].base))
                    .child(
                        stack()
                            .gap_0()
                            .min_w_0()
                            .child(div().truncate().child(name))
                            .child(self.caption(match (&face.mate, painted) {
                                (_, None) => format!("Add on {key}"),
                                (Some(m), _) => format!("With {m}"),
                                _ => format!("{} layers", face.layers.len()),
                            })),
                    ),
            );
        }
        list
    }
    fn regenerate(&self, cx: &Context<Self>) -> Div {
        let p = self.painter();
        if p.alternative.is_some() {
            return stack()
                .child(
                    self.caption("Compare this surface and its mirror. Other surfaces stay fixed."),
                )
                .child(
                    row()
                        .child(self.act("Before", p.before, true, cx, |p| p.before = true))
                        .child(self.act("Proposed", !p.before, true, cx, |p| p.before = false))
                        .child(self.act("Reject", false, true, cx, |p| p.decide(false)))
                        .child(self.act("Keep", false, true, cx, |p| p.decide(true))),
                );
        }
        if !p.book.parts.contains_key(&p.role) {
            return stack().child(self.caption("Preview of the starting shape. Until added, its original look stays in the project."))
            .child(self.act("Add surface",false,true,cx,|p|{
                let mut book=p.book.clone();
                book.parts.insert(p.role.clone(),p.shown().clone());
                p.save(book);
            }));
        }
        stack()
            .child(
                row()
                    .child(title("Seed"))
                    .child(self.inputs[2].clone())
                    .child(self.caption(format!("Current {}", p.shown().seed))),
            )
            .child(
                row().children(
                    [
                        ("New detail", Change::Detail),
                        ("New size", Change::Size),
                        ("Both", Change::Both),
                    ]
                    .map(|(name, change)| {
                        let can = self.painting()
                            && (!p.shown().protect_size || change == Change::Detail);
                        self.button(name, name, false, can).when(can, |b| {
                            b.on_click(cx.listener(move |this, _, _, cx| {
                                let number = this.text(FieldId::Seed, cx);
                                this.apply_paint(cx, move |p| {
                                    let seed = number.trim().parse().map_err(
                                        |_| "Invalid seed: use a whole number from 0 to 4294967295",
                                    )?;
                                    p.alternative = Some(p.book.propose(&p.role, seed, change)?);
                                    Ok(())
                                })
                            }))
                        })
                    }),
                ),
            )
    }

    fn painted_cost(&self, cx: &Context<Self>) -> Div {
        let p = self.painter();
        let cost = &p.cost;
        let n = |k: &str| cost[k].as_u64().unwrap_or_default();
        stack()
            .child(title("Checked project"))
            .child(self.caption(format!(
                "{} roles, {} triangles, {} KiB of base textures",
                n("slots"),
                n("triangles"),
                n("texture_bytes").div_ceil(1024)
            )))
            .children(cost["sizes"][&p.role].as_array().map(|mm| {
                let mm: Vec<_> = mm.iter().map(Value::to_string).collect();
                self.caption(format!("{} is {} mm", p.title(&p.role), mm.join(" x ")))
            }))
            .children(
                (cost["lost"].as_array().into_iter().flatten())
                    .filter_map(Value::as_str)
                    .map(|why| self.caption(why.to_owned())),
            )
            .child(self.caption("Save this edition before using its reference in another project."))
            .child(self.caption(self.ready.as_ref().unwrap().2.clone()))
            .child(
                row()
                    .when(cost["parts"][&p.role].is_object(), |r| {
                        let reference =
                            json!({"kit":cost["kit"],"part":cost["parts"][&p.role]}).to_string();
                        r.child(
                            self.button(
                                "copy-look",
                                if p.copied {
                                    "Reference copied"
                                } else {
                                    "Copy look reference"
                                },
                                false,
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        reference.clone(),
                                    ));
                                    this.paint.as_mut().unwrap().copied = true;
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .child(
                        self.button("edit-surface", "Back to editing", false, true)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.pending.is_none() {
                                    this.ready = None;
                                    this.page = Page::Parts;
                                    cx.notify()
                                }
                            })),
                    ),
            )
    }
    pub(super) fn paint_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        width: f32,
        height: f32,
    ) -> Div {
        let image = self.paint.as_mut().unwrap().image();
        let p = self.painter();
        let s = p.shown();
        let wide = width >= 850.;
        let w = if wide { width - 548. } else { width.min(450.) };
        let h = (height - 57.).max(185.);
        let active = self.painting();
        let mut head = row().children(
            [
                (Tab::Form, "Shape"),
                (Tab::Region, "Material"),
                (Tab::Pattern, "Marking"),
                (Tab::Bend, "Layer bends"),
                (Tab::Fit, "Fit"),
            ]
            .into_iter()
            .filter(|(tab, _)| *tab != Tab::Fit || p.book.sheet.is_some() || !p.flat())
            .map(|(tab, label)| {
                self.act(label, p.tab == tab, active, cx, move |p| p.tab = tab)
                    .when(tab == Tab::Form, |b| b.track_focus(&self.first))
            }),
        );
        head = head
            .child(div().flex_1())
            .child(
                self.act("Undo", false, active && !p.undo.is_empty(), cx, |p| {
                    p.travel(true)
                }),
            )
            .child(
                self.act("Redo", false, active && !p.redo.is_empty(), cx, |p| {
                    p.travel(false)
                }),
            );
        let controls = if self.page == Page::Review {
            self.painted_cost(cx)
        } else {
            self.regenerate(cx)
        };
        let preview = stack()
            .w(px(w))
            .flex_none()
            .child(
                row().children(
                    [
                        (Proof::Paint, "Colour"),
                        (Proof::Silhouette, "Silhouette"),
                        (Proof::Marking, "Mask"),
                    ]
                    .map(|(proof, name)| {
                        self.act(
                            name,
                            p.proof == proof,
                            self.page != Page::Review,
                            cx,
                            move |p| p.proof = proof,
                        )
                    }),
                ),
            )
            .child(
                div()
                    .h(px((h - 220.).clamp(160., 300.)))
                    .flex_none()
                    .rounded(px(6.))
                    .bg(rgb(0xb9c4c8))
                    .flex()
                    .items_center()
                    .justify_center()
                    .map(|b| match image {
                        Ok(img_data) => {
                            b.child(img(img_data).size_full().object_fit(ObjectFit::Contain))
                        }
                        Err(e) => b.child(div().text_color(rgb(0x382524)).p_3().child(e)),
                    }),
            )
            .child(self.caption(format!(
                "{} at {}% by {}%, {:?} side view",
                p.title(&p.role),
                s.span,
                s.height,
                p.book.profile
            )))
            .child(controls);
        let list = div()
            .id("surface-roles")
            .w(px(184.))
            .flex_none()
            .when(wide, |b| {
                b.h(px(h)).tracked_list_scroll(window, cx, 0., None)
            })
            .child(self.roles(cx));
        let inspector = div()
            .id("surface-settings")
            .w(px(width.min(316.)))
            .flex_none()
            .when(wide, |b| {
                b.h(px(h)).tracked_list_scroll(window, cx, 0., None)
            })
            .child(self.properties(cx));
        let body = div()
            .id("surface-view")
            .flex_1()
            .min_h_0()
            .w_full()
            .tracked_list_scroll(window, cx, 0., None)
            .child(
                div()
                    .flex()
                    .gap_3()
                    .items_start()
                    .when(!wide, |b| b.flex_col())
                    .child(list)
                    .child(preview)
                    .child(inspector),
            );
        stack()
            .size_full()
            .tab_group()
            .text_size(px(13.))
            .child(head)
            .child(body)
            .when(!self.error.is_empty(), |b| {
                b.child(
                    div()
                        .id("surface-alert")
                        .role(gpui::Role::Alert)
                        .aria_label(self.error.clone())
                        .text_color(self.kit.c("danger"))
                        .whitespace_normal()
                        .child(self.error.clone()),
                )
            })
            .child(self.footer(cx))
    }
}

fn swatch([r, g, b]: Color) -> Div {
    let [r, g, b] = [r, g, b].map(u32::from);
    div()
        .size(px(18.))
        .flex_none()
        .rounded(px(4.))
        .bg(rgb((r << 16) | (g << 8) | b))
}
