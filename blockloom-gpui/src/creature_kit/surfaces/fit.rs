//! The parts of one look, and what a body can wear them on.
use super::*;
use blockloom_core::creature_kit::{
    Profile,
    surface::{SheetSlot, Stretch},
};

impl Paint {
    pub(super) fn flat(&self) -> bool {
        self.book.profile == Profile::Planar
    }
    pub(super) fn add_part(&mut self, name: &str, function: Function) -> Result<(), String> {
        let mut book = self.book.clone();
        let slot = SheetSlot {
            name: name.trim().into(),
            function,
        };
        let taken = |s: &SheetSlot| s.name.eq_ignore_ascii_case(&slot.name);
        if book.sheet.iter().flat_map(|s| s.values()).any(taken) {
            return Err(format!(
                "There is a {} already: type another name",
                slot.name
            ));
        }
        let key = book.add_slot(slot, [140; 3])?;
        self.save(book);
        self.choose(key);
        Ok(())
    }
    pub(super) fn remove_part(&mut self) -> Result<(), String> {
        let mut book = self.book.clone();
        book.remove_slot(&self.role)?;
        let next = book.parts.keys().next().cloned().unwrap_or_default();
        self.save(book);
        self.choose(next);
        Ok(())
    }
    pub(super) fn rename_part(&mut self, name: &str) -> Result<(), String> {
        let mut book = self.book.clone();
        let slot = (book.sheet.as_mut())
            .and_then(|s| s.get_mut(&self.role))
            .ok_or("No part here: select one in the list")?;
        slot.name = name.trim().into();
        if slot.name.is_empty() {
            return Err("Unnamed part: type a name first".into());
        }
        self.save(book);
        Ok(())
    }
    /// One axis at a time, in whole millimetres.
    pub(super) fn size_part(&mut self, axis: usize, by: i32) -> Result<(), String> {
        let by = by * if self.fine { 1 } else { 10 };
        self.try_alter(|s, _| {
            let mut mm = s.size_mm()?;
            mm[axis] += by;
            s.resize(mm.map(|n| n.clamp(0, 9999) as u16))
        })
    }
    fn stretch_part(&mut self, axis: usize, up: bool, by: i32) -> Result<(), String> {
        let by = by * if self.fine { 1 } else { 5 };
        self.alter(|s, _| {
            let limits = s.stretch.get_or_insert(Stretch::NONE);
            let (side, least, most) = if up {
                (&mut limits.high, 100, 200)
            } else {
                (&mut limits.low, 50, 100)
            };
            side[axis] = (i32::from(side[axis]) + by).clamp(least, most) as u16;
        })
    }
}

impl Panel {
    pub(in super::super) fn fill_slot(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.paint.as_ref().filter(|p| p.book.sheet.is_some()) {
            let name = p.title(&p.role);
            self.fill(FieldId::Part, &name, cx);
        }
    }

    fn part_button(
        &self,
        label: &'static str,
        can: bool,
        cx: &Context<Self>,
        change: impl Fn(&mut Paint, &str) -> Result<(), String> + 'static,
    ) -> Stateful<Div> {
        let can = can && self.painting();
        self.button(label, label, false, can).when(can, |b| {
            b.on_click(cx.listener(move |this, _, _, cx| {
                let name = this.text(FieldId::Part, cx);
                this.apply_paint(cx, |p| change(p, &name));
                if this.error.is_empty() {
                    this.fill_slot(cx);
                }
            }))
        })
    }

    fn sheet_fields(&self, cx: &Context<Self>) -> Option<Div> {
        let p = self.painter();
        let sheet = p.book.sheet.as_ref()?;
        let slot = sheet.get(&p.role)?;
        let kinds = [
            (Function::Body, "Body"),
            (Function::Limb, "Limb"),
            (Function::Support, "Support"),
            (Function::Contact, "Contact"),
            (Function::Eye, "Eye"),
            (Function::Wing, "Wing"),
            (Function::Signal, "Signal"),
            (Function::Hinge, "Hinge"),
        ];
        let next = self.template.function;
        Some(
            stack()
                .child(title(format!("{}  {:?}", slot.name, slot.function)))
                .child(self.inputs[FieldId::Part as usize].clone())
                .child(
                    row()
                        .child(self.part_button("Rename", true, cx, Paint::rename_part))
                        .child(self.part_button("Remove part", sheet.len() > 1, cx, |p, _| {
                            p.remove_part()
                        })),
                )
                .child(title("Add a part"))
                .child(self.caption(
                    "Type its name above and choose what it is for. A part keeps that use for good.",
                ))
                .child(row().children(kinds.map(|(kind, label)| {
                    self.button(label, label, kind == next, self.painting())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.template.function = kind;
                            cx.notify();
                        }))
                })))
                .child(self.part_button("Add part", sheet.len() < 32, cx, move |p, name| {
                    p.add_part(name, next)
                })),
        )
    }

    pub(super) fn fit(&self, cx: &Context<Self>) -> Div {
        let p = self.painter();
        let s = p.shown();
        let page = stack().children(self.sheet_fields(cx));
        if p.flat() {
            return page;
        }
        let mm = s.size_mm().unwrap_or_default();
        let axes = ["Width", "Height", "Depth"].into_iter().enumerate();
        let mut page = page
            .child(title("Size"))
            .children(axes.map(|(i, name)| {
                self.step_paint(name, format!("{} mm", mm[i]), cx, move |p, d| {
                    p.size_part(i, d)
                })
            }))
            .child(self.caption(if p.book.profile == Profile::Cubic {
                "Cells are 31.25 mm, so the checked size can differ. The review shows it."
            } else {
                "A body wears this only at its own size. Height runs along a limb. A locked marking keeps its place."
            }))
            .child(
                row()
                    .child(title("Right side"))
                    .child(div().flex_1())
                    .child(self.paint_button(
                        if s.right { "Remove right side" } else { "Make right side" },
                        s.right,
                        true,
                        cx,
                        |s, _| s.right = !s.right,
                    )),
            )
            .child(self.caption("Also makes the mirror image for the right side of a body."))
            .child(
                row()
                    .child(title("Stretch"))
                    .child(div().flex_1())
                    .child(self.paint_button(
                        if s.stretch.is_some() { "Stop stretching" } else { "Allow stretching" },
                        s.stretch.is_some(),
                        true,
                        cx,
                        |s, _| {
                            s.stretch = if s.stretch.is_some() { None } else { Some(Stretch::NONE) }
                        },
                    )),
            );
        let Some(limits) = s.stretch else {
            return page.child(self.caption("Off. Other sizes show the body's plain solid."));
        };
        let names = [
            ("Narrowest", "Widest"),
            ("Shortest", "Tallest"),
            ("Thinnest", "Deepest"),
        ];
        for (i, (low, high)) in names.into_iter().enumerate() {
            for (name, up, now) in [(low, false, limits.low[i]), (high, true, limits.high[i])] {
                let size = mm[i] * i32::from(now) / 100;
                page = page.child(self.step_paint(
                    name,
                    format!("{now}%, {size} mm"),
                    cx,
                    move |p, d| p.stretch_part(i, up, d),
                ));
            }
        }
        page.child(self.caption("Paint and markings stretch with the part, locked ones too."))
    }
}
