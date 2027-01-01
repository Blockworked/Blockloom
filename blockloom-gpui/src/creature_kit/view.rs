use super::*;
use blockloom_core::creature_kit::family::{
    Action, Call, Ink, Joint, Part, Pattern, Role as PartRole, Socket,
};
use blockstitch_gpui::list_scroll::ListScroll;

pub(super) fn row() -> Div {
    div().flex().flex_wrap().gap_1().items_center()
}
pub(super) fn stack() -> Div {
    div().flex().flex_col().gap_2()
}
pub(super) fn title(label: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).child(label.into())
}

impl Panel {
    pub(super) fn caption(&self, label: impl Into<SharedString>) -> Div {
        div()
            .whitespace_normal()
            .text_size(px(12.))
            .text_color(self.kit.c("textDim"))
            .child(label.into())
    }
    pub(super) fn button(
        &self,
        id: impl Into<SharedString>,
        label: &'static str,
        active: bool,
        enabled: bool,
    ) -> Stateful<Div> {
        frame::action_button(
            &self.kit,
            id,
            label,
            false,
            enabled && self.pending.is_none(),
        )
        .h(px(30.))
        .px_2()
        .aria_selected(active)
        .when(active, |button| {
            button
                .bg(self.kit.c("selection"))
                .border_color(self.kit.c("accent"))
        })
    }
    fn edit_button(
        &self,
        label: &'static str,
        active: bool,
        enabled: bool,
        cx: &Context<Self>,
        edit: impl Fn(&mut Draft) -> Result<(), String> + 'static,
    ) -> Stateful<Div> {
        self.button(label, label, active, enabled)
            .when(enabled, |b| {
                b.on_click(cx.listener(move |this, _, _, cx| this.edit(cx, |d| edit(d))))
            })
    }
    fn step(
        &self,
        label: &'static str,
        value: i32,
        cx: &Context<Self>,
        set: impl Fn(&mut Draft, i32) -> Result<(), String> + Copy + 'static,
    ) -> Div {
        let button = |sign: i32| {
            let id = format!("{label}-{sign}");
            self.button(id, if sign > 0 { "+" } else { "-" }, false, true)
                .w(px(30.))
                .aria_label(format!(
                    "{} {label}",
                    if sign > 0 { "Increase" } else { "Decrease" }
                ))
                .on_click(cx.listener(move |this, _, _, cx| this.edit(cx, |d| set(d, sign))))
        };
        row()
            .child(label)
            .child(div().flex_1())
            .child(button(-1))
            .child(div().w(px(54.)).text_center().child(format!("{value} px")))
            .child(button(1))
    }
    fn new_family(&self, cx: &Context<Self>) -> Div {
        let family=stack().child(title("Build a family")).child(self.caption(
            "Start with an anchor, then attach plates, an eye and a grip. Select parts in the preview to edit them."));
        if self.copy || !self.draft.family.parts.is_empty() {
            return family;
        }
        let start = &self.template;
        let step = |delta: i32| {
            let more = delta > 0;
            self.button(
                if more {
                    "more-diameter"
                } else {
                    "less-diameter"
                },
                if more { "+" } else { "-" },
                false,
                true,
            )
            .aria_label(if more {
                "Increase diameter"
            } else {
                "Decrease diameter"
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                let t = &mut this.template;
                let lo = if t.profile == Profile::Cubic { 100 } else { 10 };
                let hi = if t.profile == Profile::Planar {
                    360
                } else {
                    2000
                };
                t.diameter = (i32::from(t.diameter) + delta).clamp(lo, hi) as u16;
                cx.notify();
            }))
        };
        let unit = if start.profile == Profile::Planar {
            "px"
        } else {
            "mm"
        };
        family.child(title("Single part"))
            .child(self.caption("Use the family name for a reusable visual. Start with a round shape and edit its sections and markings. More parts can join it under Fit."))
            .child(row().children([(Profile::Smooth,"Smooth"),(Profile::Cubic,"Cubic"),(Profile::Planar,"Paper")].map(|(mode,label)|
                self.button(label,label,mode==start.profile,true).on_click(cx.listener(move|this,_,_,cx|{
                    let t=&mut this.template;
                    t.profile=mode;
                    if mode==Profile::Cubic{t.diameter=t.diameter.max(100)}
                    if mode==Profile::Planar{t.diameter=t.diameter.min(360)}
                    cx.notify();
                })))))
            .child(row().children([(Function::Body,"Body"),(Function::Support,"Support"),(Function::Limb,"Limb"),(Function::Contact,"Contact")].map(|(role,label)|
                self.button(label,label,role==start.function,true).on_click(cx.listener(move|this,_,_,cx|{
                    this.template.function=role;
                    cx.notify();
                })))))
            .child(row().child("Diameter").child(div().flex_1()).child(step(-10))
                .child(format!("{} {unit}",start.diameter)).child(step(10)))
            .child(self.button("start-part","Shape this part",false,self.pending.is_none()).on_click(cx.listener(|this,_,_,cx|{
                let mut spec=this.template.clone();
                spec.name=this.draft.family.name.clone();
                this.request(Request::Template(spec),cx);
            })))
    }

    fn parts_list(&self, cx: &Context<Self>) -> Div {
        let d = &self.draft;
        let choose = self.page == Page::Variation;
        let family = d.shown();
        let mut tree = stack()
            .w(px(204.))
            .flex_none()
            .pr_2()
            .child(title(if choose {
                "Parts to regenerate"
            } else {
                "Family name"
            }));
        if choose {
            tree = tree.child(self.caption("Select one or more. Locks still apply."));
        } else if self.page == Page::Review {
            tree = tree.child(family.name.clone());
        } else {
            tree = tree.child(self.inputs[FieldId::Name as usize].clone());
        }
        let mut rows = stack().gap_1();
        for p in &family.parts {
            let id = p.id;
            let selected = if choose {
                d.reroll.contains(&id)
            } else {
                d.selected == Some(id)
            };
            let editable = self.page != Page::Review && self.pending.is_none();
            let summary = if let Some(parent) = p.parent {
                format!("{:?} of #{parent}", p.socket)
            } else {
                "Root".into()
            };
            let swatch = u32::from_str_radix(&p.ink.color()[1..], 16).unwrap();
            let label = format!("#{}  {}", p.id, p.name);
            let hover = self.kit.c("hover");
            let mut part = div()
                .id(("part", id as usize))
                .flex()
                .items_center()
                .gap_2()
                .p_1()
                .min_h(px(41.))
                .border_1()
                .border_color(self.kit.c("borderSoft"))
                .rounded(px(5.))
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .aria_selected(selected)
                .when(selected, |b| {
                    b.bg(self.kit.c("selection"))
                        .border_color(self.kit.c("accent"))
                })
                .when(editable, |b| {
                    b.cursor_pointer()
                        .tab_index(0)
                        .hover(move |b| b.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(cx, |draft| {
                                if choose {
                                    draft.reject();
                                    if !draft.reroll.insert(id) {
                                        draft.reroll.remove(&id);
                                    }
                                } else {
                                    draft.selected = Some(id);
                                }
                                Ok(())
                            })
                        }))
                });
            if choose && selected {
                part = part.child(frame::icon(&self.kit, "check", 14., "text"));
            }
            part = part
                .child(
                    div()
                        .size(px(12.))
                        .flex_none()
                        .rounded(px(3.))
                        .bg(rgb(swatch)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(label))
                        .child(self.caption(summary)),
                );
            if p.lock_mark || p.lock_size {
                part = part.child(frame::icon(&self.kit, "lock", 13., "textDim"));
            }
            rows = rows.child(part);
        }
        tree = tree.child(rows);
        if self.page == Page::Parts {
            if d.family.parts.is_empty() {
                tree = tree.child(
                    frame::action_button(&self.kit, "add-anchor", "Add anchor", true, true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.edit(cx, |d| d.add(PartRole::Anchor, Socket::Top))
                        })),
                );
            } else {
                let host = d
                    .focus()
                    .is_some_and(|p| matches!(p.role, PartRole::Anchor | PartRole::Plate));
                let add = |name, role, socket| {
                    self.edit_button(
                        name,
                        false,
                        host && (role == PartRole::Plate
                            || !family.parts.iter().any(|p| p.role == role)),
                        cx,
                        move |d| d.add(role, socket),
                    )
                };
                tree = tree
                    .child(title("Attach to selection"))
                    .child(
                        row()
                            .children(
                                [
                                    ("Above", Socket::Top),
                                    ("Left", Socket::Left),
                                    ("Right", Socket::Right),
                                    ("Below", Socket::Bottom),
                                ]
                                .map(|(label, socket)| add(label, PartRole::Plate, socket)),
                            )
                            .child(add("Eye", PartRole::Eye, Socket::Front))
                            .child(add("Grip", PartRole::Grip, Socket::Top)),
                    )
                    .child(
                        row()
                            .child(self.edit_button(
                                "Mirror",
                                false,
                                d.focus().is_some_and(|p| {
                                    matches!(p.socket, Socket::Left | Socket::Right)
                                }),
                                cx,
                                Draft::mirror,
                            ))
                            .child(self.edit_button(
                                "Remove",
                                false,
                                d.selected.is_some(),
                                cx,
                                Draft::remove,
                            )),
                    );
            }
        }
        tree
    }

    fn inspector(&self, p: &Part, cx: &Context<Self>) -> Div {
        let mut page = stack()
            .child(row().child(title(format!("{:?}  #{}", p.role, p.id))))
            .child(self.inputs[FieldId::Part as usize].clone());
        if let Some(parent) = p.parent {
            page = page.child(
                row().child("Parent").children(
                    self.draft
                        .family
                        .parts
                        .iter()
                        .filter(|q| {
                            q.id != p.id && matches!(q.role, PartRole::Anchor | PartRole::Plate)
                        })
                        .map(|q| {
                            let id = q.id;
                            self.button(format!("parent-{id}"), "", id == parent, true)
                                .child(format!("#{id}"))
                                .aria_label(format!("Attach to {}", q.name))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.edit(cx, |d| d.part(|p| p.parent = Some(id)))
                                }))
                        }),
                ),
            );
        }
        if p.role == PartRole::Plate {
            page = page
                .child(
                    row().children(
                        [
                            ("Top", Socket::Top),
                            ("Left face", Socket::Left),
                            ("Right face", Socket::Right),
                            ("Bottom", Socket::Bottom),
                        ]
                        .map(|(label, socket)| {
                            self.edit_button(label, p.socket == socket, true, cx, move |d| {
                                d.part(|p| p.socket = socket)
                            })
                        }),
                    ),
                )
                .child(row().child("Joint").children(
                    [("Fixed", Joint::Fixed), ("Pulse", Joint::Pulse)].map(|(label, joint)| {
                        self.edit_button(label, p.joint == joint, true, cx, move |d| {
                            d.part(|p| p.joint = joint)
                        })
                    }),
                ));
            if p.joint == Joint::Pulse {
                page = page.child(self.step("Travel", p.pulse.into(), cx, |d, v| {
                    d.part(|p| p.pulse = (p.pulse as i32 + v * 2).clamp(4, 12) as u8)
                }));
            }
        } else {
            page = page.child(self.caption(match p.role {
                PartRole::Anchor => "Fixed root on the support.",
                PartRole::Grip => "Top socket with a sliding reach joint.",
                _ => "Fixed front socket. Set range in Interaction.",
            }));
        }
        if p.parent.is_some() {
            page = page.child(self.step("Offset", p.offset, cx, |d, v| {
                d.part(|p| p.offset = (p.offset + 4 * v).clamp(-120, 120))
            }));
        }
        page = page.child(self.step("Width", p.width.into(), cx, |d, v| {
            d.part(|p| {
                p.width = (p.width as i32 + 4 * v).clamp(20, 160) as u16;
                if p.role == PartRole::Eye {
                    p.height = p.width;
                }
            })
        }));
        if p.role != PartRole::Eye {
            page = page.child(self.step("Height", p.height.into(), cx, |d, v| {
                d.part(|p| p.height = (p.height as i32 + 4 * v).clamp(20, 160) as u16)
            }));
        }
        page = page.child(
            row().child("Ink").children(
                [
                    Ink::Lagoon,
                    Ink::Rose,
                    Ink::Violet,
                    Ink::Jade,
                    Ink::Amber,
                    Ink::Navy,
                ]
                .map(|ink| {
                    let name = format!("{ink:?}");
                    let color = u32::from_str_radix(&ink.color()[1..], 16).unwrap();
                    self.button(name.clone(), "", p.ink == ink, true)
                        .w(px(31.))
                        .px_0()
                        .aria_label(name)
                        .child(div().size(px(19.)).rounded(px(4.)).bg(rgb(color)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(cx, |d| d.part(|p| p.ink = ink))
                        }))
                }),
            ),
        );
        if p.role != PartRole::Eye {
            page = page.child(
                row().children(
                    [
                        ("Plain", Pattern::Plain),
                        ("Band", Pattern::Band),
                        ("Twin", Pattern::Twin),
                        ("Chevron", Pattern::Chevron),
                    ]
                    .map(|(label, pattern)| {
                        self.edit_button(label, p.pattern == pattern, true, cx, move |d| {
                            d.part(|p| p.pattern = pattern)
                        })
                    }),
                ),
            );
        }
        page = page.child(title("Keep during regeneration"));
        let mut locks =
            row().child(
                self.edit_button("Size and travel", p.lock_size, true, cx, |d| {
                    d.part(|p| p.lock_size = !p.lock_size)
                }),
            );
        if p.role != PartRole::Eye {
            locks = locks.child(
                self.edit_button("Mark and ink", p.lock_mark, true, cx, |d| {
                    d.part(|p| p.lock_mark = !p.lock_mark)
                }),
            );
        }
        page.child(locks)
    }
}
impl Panel {
    fn action_page(&self, cx: &Context<Self>) -> Div {
        let f = &self.draft.family;
        let mut page = stack().child(title("What can the player do?")).child(
            row().children(
                [
                    ("Display", Action::Display),
                    ("Lift", Action::Lift),
                    ("Store", Action::Store),
                ]
                .map(|(label, action)| {
                    self.edit_button(label, f.action == action, true, cx, move |d| {
                        d.edit(|f, _| {
                            f.action = action;
                            Ok(())
                        })
                    })
                }),
            ),
        );
        if f.action == Action::Display {
            return page.child(self.caption("Animate the joints without a pickup. Add one eye and a sliding grip to use Lift or Store."));
        }
        page=page.child(self.caption(f.prompt()))
            .child(title("Call"))
            .child(row().children([("Hold Space",Call::Hold),("Tap F",Call::Tap)].map(|(label,call)|
                self.edit_button(label,f.call==call,true,cx,move|d|d.edit(|f,_|{f.call=call;Ok(())}))
            )))
            .child(title("Senses"))
            .child(self.step("Eye range",f.range.into(),cx,|d,v|d.edit(|f,_|{f.range=(i32::from(f.range)+v*10).clamp(20,480) as u16;Ok(())})))
            .child(self.caption("The grip must touch the seed. The anchor must touch the platform. A blocked path pauses the transfer."))
            .child(title("Habitat"))
            .child(self.step("Opening",f.habitat.gap*2,cx,|d,v|d.edit(|f,_|{f.habitat.gap=(f.habitat.gap+v*4).clamp(12,100);Ok(())})))
            .child(self.step("Shift",f.habitat.shift,cx,|d,v|d.edit(|f,_|{f.habitat.shift=(f.habitat.shift+4*v).clamp(-60,60);Ok(())})))
            .child(self.step("Seed height",f.habitat.target,cx,|d,v|d.edit(|f,_|{f.habitat.target=(f.habitat.target+4*v).clamp(8,32);Ok(())})));
        page.child(self.caption(
            "In Play, M moves the seed, B moves the shutter or nest and D lowers the platform.",
        ))
    }

    fn variations(&self, cx: &Context<Self>) -> Div {
        let draft = &self.draft;
        let candidate = draft.alternative.as_ref();
        let mut page=stack().child(title("Seed"))
            .child(row().child(self.inputs[FieldId::Seed as usize].clone())
                .child(self.button("next","Next seed",false,true).on_click(cx.listener(|this,_,_,cx|{
                    if let Ok(n)=this.text(FieldId::Seed,cx).parse::<u32>() {
                        this.fill(FieldId::Seed,&n.wrapping_add(1).to_string(),cx);
                        this.edit(cx,|d|{d.reject();Ok(())});
                    } else {this.error="Invalid seed: enter a whole number from 0 to 4294967295".into();cx.notify();}
                }))))
            .child(self.button("regenerate","Regenerate selection",false,!draft.reroll.is_empty())
                .when(!draft.reroll.is_empty(),|b|b.on_click(cx.listener(|this,_,_,cx|{
                    let seed=this.text(FieldId::Seed,cx).parse::<u32>();
                    this.edit(cx,|d|{
                        d.reject();
                        d.propose(seed.map_err(|_|"Invalid seed: enter a whole number from 0 to 4294967295")?)
                    });
                }))))
            .child(self.caption("Only size, pulse travel, pattern and ink can change. You choose every part, attachment, sense and action."));
        if let Some(other) = candidate {
            let permitted = other.qualify().is_ok();
            page = page
                .child(title(format!(
                    "Seed {} vs {}",
                    other.seed, draft.family.seed
                )))
                .when(!permitted, |v| {
                    v.child(
                        self.button("seek", "Try up to 8 more", false, true)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit(cx, Draft::find_fit);
                                if this.error.is_empty() {
                                    this.fill(
                                        FieldId::Seed,
                                        &this.draft.shown().seed.to_string(),
                                        cx,
                                    );
                                }
                            })),
                    )
                })
                .when(draft.attempts > 0, |v| {
                    v.child(self.caption(format!(
                        "First fit on try {}. Check contact in Play.",
                        draft.attempts
                    )))
                })
                .child(
                    row().children([("Original", true), ("Proposal", false)].map(
                        |(label, before)| {
                            self.edit_button(label, draft.before == before, true, cx, move |d| {
                                d.before = before;
                                Ok(())
                            })
                        },
                    )),
                )
                .children(
                    draft
                        .family
                        .changes(other)
                        .into_iter()
                        .map(|s| self.caption(s)),
                )
                .child(
                    row()
                        .child(self.edit_button(
                            "Use variant",
                            false,
                            permitted,
                            cx,
                            Draft::use_variant,
                        ))
                        .child(self.edit_button("Reject", false, true, cx, |d| {
                            d.reject();
                            Ok(())
                        })),
                );
        } else {
            page=page.child(self.caption("Use a variant to keep editing, or reject it to return to your draft. Review also works on a fully hand-made family."));
        }
        page
    }

    fn review(&self) -> Div {
        let mut page = stack().child(title("Save a new project"));
        if let Some((_, _, path)) = &self.ready {
            let f = &self.draft.family;
            page=page.child(div().whitespace_normal().child(path.clone()))
                .child(self.caption(format!("{} parts, seed {}, {:?}.",f.parts.len(),f.seed,f.action)))
                .child(self.caption(f.prompt()))
                .child(self.caption("Includes the recipe, rig and ordinary editable actors and blocks. Open Tools > Creature kit to make another version."));
            if self.copy {
                page=page.child(self.caption("Your original project stays intact. Edits outside the recipe, including block and scenery changes, stay in that project."));
            }
        }
        page
    }

    fn change_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.draft.editable() && self.pending.is_none() {
            self.ready = None;
            self.error.clear();
            self.page = page;
            cx.notify();
        }
    }

    fn header(&self, cx: &Context<Self>) -> Div {
        let ok = self.draft.editable() && self.pending.is_none() && !self.review.is_empty();
        row()
            .children(
                [
                    (Page::Parts, "Parts"),
                    (Page::Action, "Interaction"),
                    (Page::Variation, "Variation"),
                ]
                .map(|(page, label)| {
                    self.button(label, label, page == self.page, ok)
                        .when(page == Page::Parts, |b| b.track_focus(&self.first))
                        .when(ok, |b| {
                            b.on_click(
                                cx.listener(move |this, _, _, cx| this.change_page(page, cx)),
                            )
                        })
                }),
            )
            .child(div().flex_1())
            .children(
                [
                    ("Undo", self.draft.can_undo(), true),
                    ("Redo", self.draft.can_redo(), false),
                ]
                .map(|(label, can, undo)| {
                    let enabled = ok && can && self.page != Page::Review;
                    self.button(label, label, false, enabled)
                        .when(enabled, |b| {
                            b.on_click(cx.listener(move |this, _, _, cx| {
                                this.edit(cx, |d| {
                                    if undo {
                                        d.undo();
                                    } else {
                                        d.redo();
                                    }
                                    Ok(())
                                });
                                this.load_fields(cx);
                            }))
                        })
                }),
            )
    }

    pub(super) fn footer(&self, cx: &Context<Self>) -> Div {
        let verifying = self.page == Page::Review;
        let can = self.pending.is_none()
            && self
                .paint
                .as_ref()
                .map_or_else(|| self.draft.editable(), |p| p.ready())
            && !self.review.is_empty()
            && if verifying {
                self.ready.is_some()
            } else {
                self.paint.is_some() || !self.draft.family.parts.is_empty()
            };
        let label = if verifying {
            "Accept and save"
        } else {
            "Review project"
        };
        let text = if let Some((_, r)) = &self.pending {
            match r {
                Request::Load(_) => "Reading project...",
                Request::Template(_) => "Preparing part...",
                Request::Renew | Request::Preview(_) => "Checking parts and blocks...",
                Request::Apply => "Saving project...",
            }
        } else if self.copy {
            "A new version keeps the original project intact."
        } else {
            "Save a project to play or edit its blocks."
        };
        row()
            .border_t_1()
            .pt_2()
            .border_color(self.kit.c("borderSoft"))
            .child(self.caption(text))
            .child(div().flex_1())
            .when(!self.applying(), |b| {
                b.child(
                    self.button("cancel", "Cancel", false, true)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Close))),
                )
            })
            .child(
                frame::action_button(&self.kit, "save-creature", label, true, can).when(can, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        let request = if verifying {
                            Request::Apply
                        } else if this.base.is_some() {
                            Request::Renew
                        } else {
                            Request::Preview(this.recipe())
                        };
                        this.request(request, cx);
                    }))
                }),
            )
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (w, h) = super::size(window);
        let width = (w as f32 - 48.).max(266.);
        let height = (h as f32 - 124.).max(200.);
        if self.paint.is_some() {
            return self.paint_view(window, cx, width, height);
        }
        let shown = self.draft.shown();
        let mut frame = stack()
            .size_full()
            .tab_group()
            .text_size(px(13.))
            .child(self.header(cx));
        if !self.review.is_empty() {
            let panel = match self.page {
                Page::Parts => self
                    .draft
                    .focus()
                    .map(|p| self.inspector(p, cx))
                    .unwrap_or_else(|| self.new_family(cx)),
                Page::Action => self.action_page(cx),
                Page::Variation => self.variations(cx),
                Page::Review => self.review(),
            };
            let wide = width >= 814.;
            let preview_width = if wide {
                width - 526.
            } else {
                (width - 8.).min(430.)
            };
            let preview_height = if wide {
                (height - 93.).clamp(210., 444.)
            } else {
                260.
            };
            let valid = self
                .draft
                .alternative
                .as_ref()
                .unwrap_or(&self.draft.family)
                .qualify();
            let message = match valid {
                Ok(plan) => self.caption(format!(
                    "{} parts, {} surfaces. Preview only. Test contact in Play.",
                    shown.parts.len(),
                    plan.pieces.len()
                )),
                Err(_) if shown.parts.is_empty() => self.caption("Choose the body plan by hand."),
                Err(error) => div().child(
                    div()
                        .id("diagnostic")
                        .role(gpui::Role::Alert)
                        .aria_label(error.clone())
                        .whitespace_normal()
                        .text_color(self.kit.c("danger"))
                        .child(error),
                ),
            };
            let mut preview = stack()
                .w(px(preview_width))
                .flex_none()
                .child(
                    row()
                        .child(title(if !self.draft.editable() && !self.draft.before {
                            "Proposed"
                        } else {
                            "Motion preview"
                        }))
                        .child(div().flex_1())
                        .child(
                            self.button(
                                "stop",
                                if self.stopped.is_some() {
                                    "Play motion"
                                } else {
                                    "Pause"
                                },
                                false,
                                true,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(t) = this.stopped.take() {
                                    this.started =
                                        Instant::now() - std::time::Duration::from_secs_f32(t);
                                } else {
                                    this.stopped = Some(this.started.elapsed().as_secs_f32());
                                }
                                cx.notify();
                            })),
                        )
                        .child(
                            self.button("far", "Far", self.far, true)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.far = !this.far;
                                    cx.notify();
                                })),
                        ),
                )
                .child(self.stage(preview_width, preview_height, window, cx));
            preview = preview.child(message);
            let body = div()
                .id("creature-fields")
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
                        .child(self.parts_list(cx))
                        .child(preview)
                        .child(panel.w(px(282_f32.min(width))).flex_none()),
                );
            frame = frame.child(body);
        } else {
            frame = frame.child(div().flex_1());
        }
        frame
            .when(!self.error.is_empty(), |b| {
                b.child(
                    div()
                        .id("creature-error")
                        .role(gpui::Role::Alert)
                        .aria_label(self.error.clone())
                        .whitespace_normal()
                        .text_color(self.kit.c("danger"))
                        .child(self.error.clone()),
                )
            })
            .child(self.footer(cx))
    }
}
