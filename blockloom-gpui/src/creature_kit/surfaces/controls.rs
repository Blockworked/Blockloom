use super::*;

impl Panel {
    pub(super) fn paint_button(
        &self,
        label: &'static str,
        selected: bool,
        enabled: bool,
        cx: &Context<Self>,
        change: impl Fn(&mut Surface, &mut Paint) + 'static,
    ) -> Stateful<Div> {
        let can = enabled && self.painting();
        self.button(label, label, selected, can).when(can, |b| {
            b.on_click(
                cx.listener(move |this, _, _, cx| this.apply_paint(cx, |p| p.alter(&change))),
            )
        })
    }
    fn dial(
        &self,
        name: &'static str,
        value: impl std::fmt::Display,
        cx: &Context<Self>,
        change: impl Fn(&mut Surface, &mut Paint, i32) + 'static,
    ) -> Div {
        self.step_paint(name, value, cx, move |p, d| p.alter(|f, p| change(f, p, d)))
    }
    pub(super) fn step_paint(
        &self,
        name: &'static str,
        value: impl std::fmt::Display,
        cx: &Context<Self>,
        change: impl Fn(&mut Paint, i32) -> Result<(), String> + 'static,
    ) -> Div {
        let change = Rc::new(change);
        row()
            .child(div().child(name))
            .child(div().flex_1())
            .child(self.caption(value.to_string()))
            .children(
                [("Decrease", "-", -1), ("Increase", "+", 1)].map(|(verb, label, delta)| {
                    let id = format!("{verb} {name}");
                    let change = change.clone();
                    let can = self.painting();
                    self.button(id.clone(), label, false, can)
                        .aria_label(id)
                        .when(can, |b| {
                            b.on_click(cx.listener(move |this, _, _, cx| {
                                this.apply_paint(cx, |p| change(p, delta))
                            }))
                        })
                }),
            )
    }
    fn layer_picker(&self, cx: &Context<Self>) -> Div {
        let p = self.painter();
        let layers = &p.shown().layers;
        row()
            .child(title(format!(
                "{} of {}  {}",
                p.layer + 1,
                layers.len(),
                layers[p.layer].name
            )))
            .child(div().flex_1())
            .child(
                self.act("Previous", false, self.painting() && p.layer > 0, cx, |p| {
                    p.layer -= 1;
                    p.ring = 0
                }),
            )
            .child(self.act(
                "Next",
                false,
                self.painting() && p.layer + 1 < layers.len(),
                cx,
                |p| {
                    p.layer += 1;
                    p.ring = 0
                },
            ))
    }
    fn form_fields(&self, cx: &Context<Self>) -> Div {
        let p = self.painter();
        let s = p.shown();
        let rings = &s.layers[p.layer].rings;
        stack().child(row().child(title("Proportions")).child(div().flex_1())
            .child(self.paint_button(if s.protect_size{"Unlock size"}else{"Lock size"},s.protect_size,true,cx,|s,_|s.protect_size=!s.protect_size)))
            .child(self.dial("Span",format!("{}%",s.span),cx,|s,p,d|s.span=s.span.saturating_add_signed((d*if p.fine{1}else{5}) as i16)))
            .child(self.dial("Height",format!("{}%",s.height),cx,|s,p,d|s.height=s.height.saturating_add_signed((d*if p.fine{1}else{5}) as i16)))
            .child(self.layer_picker(cx))
            .child(row().child(self.paint_button("Add layer",false,s.layers.len()<32,cx,|s,p|{
                let mut l=s.layers[p.layer].clone();
                l.name=next_name("Layer",|name|s.layers.iter().any(|l|l.name==name));
                for r in &mut l.rings{r[1]+=r[3]*0.5;r[2]+=r[4]*0.35;r[3]*=0.65;r[4]*=0.8;}
                p.layer=s.layers.len();
                s.layers.push(l);
            })).child(self.paint_button("Remove layer",false,s.layers.len()>1,cx,|s,p|{
                s.layers.remove(p.layer);
                p.layer=p.layer.saturating_sub(1);p.ring=0;
            })))
            .child(row().child(title(format!("Section {} of {}",p.ring+1,rings.len())))
            .child(div().flex_1())
            .child(self.act("Left",false,self.painting() && p.ring>0,cx,|p|p.ring-=1))
            .child(self.act("Right",false,self.painting() && p.ring+1<rings.len(),cx,|p|p.ring+=1)))
            .children(["Across","Up","Depth","Half height","Half depth"].into_iter().enumerate().map(|(i,name)|
                self.dial(name,format!("{:.2}",rings[p.ring][i]),cx,move|s,p,d|{
                    s.layers[p.layer].rings[p.ring][i]+=p.amount(d)
                })
            ))
            .child(row().child(self.paint_button("Split",false,rings.len()<32 && p.ring+1<rings.len(),cx,|s,p|{
                let a=&mut s.layers[p.layer].rings;
                let mid=std::array::from_fn(|i| (a[p.ring][i]+a[p.ring+1][i])*0.5);
                p.ring+=1;a.insert(p.ring,mid);
            })).child(self.paint_button("Remove section",false,rings.len()>2,cx,|s,p|{
                s.layers[p.layer].rings.remove(p.ring);p.ring=p.ring.saturating_sub(1)
            })))
            .child(self.caption("Sections follow the horizontal axis in socket space. Edit centre and radii before stretching. Size locks apply to generation."))
    }
    fn rgb_fields(
        &self,
        name: &'static str,
        c: Color,
        cx: &Context<Self>,
        edit: ColorField,
    ) -> Div {
        let [r, g, b] = c;
        let codes = match name {
            "Base" => ["Base red", "Base green", "Base blue"],
            "Edge" => ["Edge red", "Edge green", "Edge blue"],
            _ => ["Ink red", "Ink green", "Ink blue"],
        };
        stack()
            .child(
                row()
                    .child(swatch(c))
                    .child(title(format!("{name}  #{r:02X}{g:02X}{b:02X}"))),
            )
            .children(codes.into_iter().enumerate().map(|(i, label)| {
                self.dial(label, c[i], cx, move |s, p, d| {
                    let value = match edit {
                        ColorField::Mark => &mut s.stencil.as_mut().unwrap().ink,
                        ColorField::Base => &mut s.materials[s.layers[p.layer].region].base,
                        ColorField::Edge => &mut s.materials[s.layers[p.layer].region].edge,
                    };
                    value[i] =
                        value[i].saturating_add_signed((d * if p.fine { 1 } else { 12 }) as i8)
                })
            }))
    }
    fn materials(&self, cx: &Context<Self>) -> Div {
        let p = self.painter();
        let s = p.shown();
        let i = s.layers[p.layer].region;
        let m = &s.materials[i];
        stack().child(self.layer_picker(cx)).child(self.caption(format!("Region {}  {}",i+1,m.name)))
            .child(row().child(self.paint_button("Switch region",false,s.materials.len()>1,cx,|s,p|{
                let id=&mut s.layers[p.layer].region;
                *id=(*id+1)%s.materials.len();
            })).child(self.paint_button("New region",false,s.materials.len()<12,cx,|s,p|{
                let id=&mut s.layers[p.layer].region;
                let mut m=s.materials[*id].clone();
                m.name=next_name("Region",|name|s.materials.iter().any(|m|m.name==name));
                *id=s.materials.len();s.materials.push(m)
            })))
            .child(row().children([(Grain::Satin,"Satin"),(Grain::Keratin,"Keratin"),(Grain::Scale,"Scale"),(Grain::Vane,"Vane"),(Grain::Fold,"Fold"),(Grain::Speckle,"Speckle")].map(|(g,label)|
                self.paint_button(label,g==m.grain,true,cx,move|s,p|s.materials[s.layers[p.layer].region].grain=g))))
            .child(self.dial("Texture scale",format!("{:.1}",s.pitch as f32/10.),cx,|s,p,d|s.pitch=s.pitch.saturating_add_signed((d*if p.fine{1}else{5})as i16)))
            .child(self.dial("Roughness",format!("{}%",m.roughness),cx,|s,p,d|{
                let m=&mut s.materials[s.layers[p.layer].region];
                m.roughness=m.roughness.saturating_add_signed((d*if p.fine{1}else{5})as i8)
            }))
            .child(self.caption("Scale affects this part. Colour, brush and roughness affect every layer sharing this region. Only smooth models use roughness."))
            .child(self.rgb_fields("Base",m.base,cx,ColorField::Base))
            .child(self.rgb_fields("Edge",m.edge,cx,ColorField::Edge))
    }

    fn pattern(&self, cx: &Context<Self>) -> Div {
        let p = self.painter();
        let s = p.shown();
        let Some(mark) = &s.stencil else {
            return stack()
                .child(title("Marking"))
                .child(self.caption(
                    "Add a shape in the part’s socket plane. Move each point to fit the surface.",
                ))
                .child(self.paint_button("Add marking", false, true, cx, |s, p| {
                    let a = &s.layers[p.layer].rings;
                    let r = a.iter().max_by(|a, b| a[3].total_cmp(&b[3])).unwrap();
                    let w = s.span as f32 * 0.01;
                    let h = s.height as f32 * 0.01;
                    let dx = (a.last().unwrap()[0] - a[0][0]) * w * 0.16;
                    let dy = r[3] * h * 0.55;
                    let x = (r[0] * w).clamp(a[0][0] * w + dx, a.last().unwrap()[0] * w - dx);
                    let y = r[1] * h;
                    s.stencil = Some(Stencil {
                        ink: [255, 237, 181],
                        locked: false,
                        points: vec![[x - dx, y], [x, y + dy], [x + dx, y], [x, y - dy]],
                    });
                    p.point = 0
                }));
        };
        let n = mark.points.len();
        let mut view=stack().child(title("Marking")).child(self.caption("Lock this outline and ink to the socket. The size and texture can change independently."))
            .child(self.paint_button(if mark.locked{"Unlock marking"}else{"Lock marking"},mark.locked,true,cx,|s,_|{
                let a=s.stencil.as_mut().unwrap();
                a.locked=!a.locked
            }));
        if mark.locked {
            return view.child(
                row()
                    .child(swatch(mark.ink))
                    .child(self.caption(format!("{n} protected points"))),
            );
        }
        view = view
            .child(
                row()
                    .child(title(format!("Point {} of {n}", p.point + 1)))
                    .child(div().flex_1())
                    .child(self.act("Previous", false, self.painting(), cx, move |p| {
                        p.point = (p.point + n - 1) % n
                    }))
                    .child(self.act("Next", false, self.painting(), cx, move |p| {
                        p.point = (p.point + 1) % n
                    })),
            )
            .children(
                ["Point X", "Point Y"]
                    .into_iter()
                    .enumerate()
                    .map(|(i, name)| {
                        self.dial(
                            name,
                            format!("{:.2}", mark.points[p.point][i]),
                            cx,
                            move |s, p, d| {
                                s.stencil.as_mut().unwrap().points[p.point][i] += p.amount(d)
                            },
                        )
                    }),
            )
            .child(
                row()
                    .child(
                        self.paint_button("Add point", false, n < 32, cx, move |s, p| {
                            let pp = &mut s.stencil.as_mut().unwrap().points;
                            let mid = std::array::from_fn(|i| {
                                (pp[p.point][i] + pp[(p.point + 1) % n][i]) * 0.5
                            });
                            p.point += 1;
                            pp.insert(p.point, mid);
                        }),
                    )
                    .child(self.paint_button("Remove point", false, n > 3, cx, |s, p| {
                        s.stencil.as_mut().unwrap().points.remove(p.point);
                        p.point = p.point.saturating_sub(1);
                    })),
            )
            .child(self.rgb_fields("Ink", mark.ink, cx, ColorField::Mark))
            .child(
                self.paint_button("Remove marking", false, true, cx, |s, p| {
                    s.stencil = None;
                    p.point = 0
                }),
            );
        view
    }
    fn bend(&self, cx: &Context<Self>) -> Div {
        use blockloom_core::creature_kit::surface::Bend;
        let p = self.painter();
        let layer = &p.shown().layers[p.layer];
        let mut view=stack().child(title("Layer bends")).child(self.layer_picker(cx))
            .child(self.caption("Choose the end to lift or lower. New detail varies that end within the range. The other end stays at its authored position."))
            .child(row().children([("Left tip",true),("Right tip",false)].map(|(name,left)|{
                self.paint_button(name,layer.bend.is_some_and(|b|b.left==left),true,cx,move|s,p|{
                    s.layers[p.layer].bend.get_or_insert(Bend{left,limit:10,offset:0,locked:false}).left=left;
                })
            })));
        if let Some(b) = layer.bend {
            view=view.child(self.dial("Range",format!("{:.1}",f32::from(b.limit)*0.1),cx,|s,p,d|{
                let b=s.layers[p.layer].bend.as_mut().unwrap();
                let amount=if p.fine {1}else{10};
                b.limit=(i32::from(b.limit)+d*amount).clamp(1,500) as u16;
            })).child(self.dial("Tip offset",format!("{:.1}",f32::from(b.offset)*0.1),cx,|s,p,d|{
                let b=s.layers[p.layer].bend.as_mut().unwrap();
                let amount=if p.fine {1}else{10};
                b.offset+=(d*amount) as i16;
            })).child(row().child(self.paint_button(if b.locked{"Unlock bend"}else{"Lock bend"},b.locked,true,cx,|s,p|{
                let b=s.layers[p.layer].bend.as_mut().unwrap();
                b.locked=!b.locked;
            })).child(self.paint_button("Remove bend",false,true,cx,|s,p|s.layers[p.layer].bend=None)))
            .child(self.caption("Lock this bend to keep the current offset. The size lock protects span and height separately."));
        } else {
            view = view.child(self.caption("This layer keeps its original contour."));
        }
        view
    }
    pub(super) fn properties(&self, cx: &Context<Self>) -> Div {
        let p = self.painter();
        let unit = if p.book.profile == blockloom_core::creature_kit::Profile::Planar {
            "px"
        } else {
            "cm"
        };
        stack()
            .child(
                row()
                    .child(self.caption(format!("Units in {unit}")))
                    .child(div().flex_1())
                    .child(self.act("Fine steps", p.fine, self.painting(), cx, |p| {
                        p.fine = !p.fine
                    })),
            )
            .child(match p.tab {
                Tab::Form => self.form_fields(cx),
                Tab::Region => self.materials(cx),
                Tab::Pattern => self.pattern(cx),
                Tab::Bend => self.bend(cx),
                Tab::Fit => self.fit(cx),
            })
    }
}
impl Paint {
    fn amount(&self, d: i32) -> f32 {
        d as f32 * if self.fine { 0.1 } else { 1. }
    }
}
fn next_name(prefix: &str, taken: impl Fn(&str) -> bool) -> String {
    (1..)
        .map(|n| format!("{prefix} {n}"))
        .find(|name| !taken(name))
        .unwrap()
}
#[derive(Clone, Copy)]
enum ColorField {
    Base,
    Edge,
    Mark,
}
