use super::*;
use blockloom_engine::blockloom_core::{
    ui::{UiAnchor, UiAnchor::*, UiElement, UiKind, UiProp},
    value::Evaluated as Val,
};

const PANEL: &str = "#262A33FA";
const INK: &str = "#111B2C";
const ACCENT: &str = "#A9CCF7";
const WHITE: &str = "#F5F7FA";
const MUTED: &str = "#C1C8D5";
const BUTTON: &str = "#424854";
const CLEAR: &str = "#00000000";
struct Paint {
    ids: Vec<String>,
    skin: bool,
    // Shifts centred nodes sideways, to make room for a side panel.
    dx: i32,
}
fn prop(id: &str, prop: UiProp, value: Val) {
    emit(Effect::SetUiProp {
        id: id.into(),
        prop,
        value,
    });
}
fn focus(id: &str) {
    emit(Effect::SetFocus { id: id.into() });
}
fn word(s: &str) -> Val {
    Val::Text(s.into())
}
fn item_name(id: u16) -> String {
    let mut s = ITEMS[id as usize].to_owned();
    if let Some(first) = s.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    s
}
fn on(b: bool) -> &'static str {
    if b { "On" } else { "Off" }
}
impl Paint {
    fn node(
        &mut self,
        id: &str,
        kind: UiKind,
        content: &str,
        a: UiAnchor,
        xy: [i32; 2],
        wh: [i32; 2],
        bg: &str,
        ink: &str,
        size: i32,
    ) {
        // Texture-backed controls retain native input, focus and hit testing.
        let surface = match kind {
            UiKind::Button if bg == ACCENT => Some("primary"),
            UiKind::Button => Some("button"),
            UiKind::Input => Some("input"),
            UiKind::Label if bg == PANEL => Some(if wh[1] > 120 { "panel" } else { "rim" }),
            _ => None,
        }
        .filter(|_| self.skin);
        if let Some(style) = surface {
            self.art(&format!("bg-{id}"), style, a, xy, wh);
        }
        self.ids.push(id.to_string());
        emit(Effect::ShowElement {
            element: UiElement {
                id: id.into(),
                kind,
                content: content.into(),
                anchor: a,
                offset: [xy[0] + if matches!(a, Center) { self.dx } else { 0 }, xy[1]]
                    .map(|v| v as f32 * SCALE.get()),
                size: wh.map(|v| v as f32 * SCALE.get()),
                ..Default::default()
            },
        });
        prop(id, UiProp::CornerRadius, Val::Number(0.));
        if kind == UiKind::Image {
            return;
        }
        if let Some(style) = surface {
            if style == "button" || style == "primary" || style == "input" {
                prop(
                    id,
                    UiProp::Style,
                    word(
                        r##"{
                    "normal":{"background":"#00000000","border_width":2,"border_color":"#00000000"},
                    "hover":{"background":"#DFEEFF1A","border_color":"#D9E9FE"},
                    "focused":{"border_color":"#98C4FF"},
                    "pressed":{"background":"#12182655","border_color":"#8CBCFB"}
                }"##,
                    ),
                );
            } else {
                prop(id, UiProp::Background, word(CLEAR));
            }
        } else {
            prop(id, UiProp::Background, word(bg));
        }
        prop(id, UiProp::TextColor, word(ink));
        prop(
            id,
            UiProp::TextSize,
            Val::Number(f64::from(size as f32 * SCALE.get())),
        );
        prop(
            id,
            UiProp::Padding,
            Val::Number(if kind == UiKind::Input || kind == UiKind::Button {
                f64::from((if kind == UiKind::Input { 10. } else { 4. }) * SCALE.get())
            } else {
                0.
            }),
        );
    }
    fn label(&mut self, id: &str, val: &str, x: i32, y: i32, w: i32, size: i32, color: &str) {
        self.node(
            id,
            UiKind::Label,
            val,
            Center,
            [x, y],
            [w, size + 12],
            "#00000000",
            color,
            size,
        )
    }
    fn art(&mut self, id: &str, asset: &str, a: UiAnchor, xy: [i32; 2], wh: [i32; 2]) {
        if !self.skin {
            return;
        }
        self.node(
            id,
            UiKind::Image,
            &format!("assets/.local-pack/ui/{asset}.png"),
            a,
            xy,
            wh,
            "",
            "",
            0,
        );
        prop(id, UiProp::Enabled, Val::Bool(false));
        let border = match asset {
            "panel" => 14,
            "rim" => 8,
            "primary" | "button" => 8,
            "input" => 4,
            _ => return,
        };
        let style =
            json!({"normal":{"image_fit":{"Sliced":{"border":[border,border,border,border]}}}});
        prop(id, UiProp::Style, word(&style.to_string()));
    }
    fn image(&mut self, id: &str, asset: &str, a: UiAnchor, x: i32, y: i32, w: i32, h: i32) {
        self.node(
            id,
            UiKind::Image,
            &format!("assets/textures/{asset}.png"),
            a,
            [x, y],
            [w, h],
            "",
            "",
            0,
        );
    }
    fn btn(&mut self, id: usize, text: &str, x: i32, y: i32, w: i32, h: i32, primary: bool) {
        self.node(
            &format!("action{id}"),
            UiKind::Button,
            text,
            Center,
            [x, y],
            [w, h],
            if primary { ACCENT } else { BUTTON },
            if primary { INK } else { WHITE },
            16,
        );
    }
    fn input(&mut self, id: &str, hint: &str, val: &str, x: i32, y: i32, w: i32, limit: i32) {
        self.node(
            id,
            UiKind::Input,
            hint,
            Center,
            [x, y],
            [w, 40],
            INK,
            WHITE,
            16,
        );
        prop(id, UiProp::MaxLength, Val::Number(limit.into()));
        prop(id, UiProp::Value, word(val));
    }
    fn panel(&mut self, w: i32, h: i32, heading: &str) {
        self.node(
            "box",
            UiKind::Label,
            "",
            Center,
            [0, 0],
            [w, h],
            PANEL,
            WHITE,
            12,
        );
        let badge = match heading {
            "Creative inventory" => "creative",
            "Survival inventory" => "bag",
            "New world" => "write",
            "Your worlds" => "maps",
            "Options" => "settings",
            _ => "book",
        };
        self.art("badge", badge, Center, [44 - w / 2, 39 - h / 2], [32, 32]);
        let inset = if self.skin { 68 } else { 28 };
        self.label(
            "heading",
            heading,
            inset - 28,
            -h / 2 + 40,
            w - 56,
            22,
            WHITE,
        );
        self.btn(47, "Back", w / 2 - 67, -h / 2 + 36, 82, 36, false);
    }
    fn slot(&mut self, i: usize, st: Stack, x: i32, y: i32, active: bool, hud: bool) {
        let anchor = if hud { Bottom } else { Center };
        let name = if hud {
            format!("hot{i}")
        } else {
            format!("action{i}")
        };
        if self.skin {
            let item = if st.item == 0 {
                "empty"
            } else {
                ITEMS[st.item as usize]
            };
            self.node(
                &name,
                UiKind::Image,
                &format!("assets/.local-pack/ui/kit-{item}.png"),
                anchor,
                [x, y],
                [48, 48],
                "",
                "",
                0,
            );
            if !hud {
                prop(
                    &name,
                    UiProp::Style,
                    word(
                        r##"{"normal":{"border_width":0},"hover":{"border_width":2,"border_color":"#F5F9FF"},"pressed":{"border_width":3,"border_color":"#AACDF8"}}"##,
                    ),
                );
            }
        } else if st.item > 0 {
            self.image(
                &name,
                &format!("kit-{}", ITEMS[st.item as usize]),
                anchor,
                x,
                y,
                48,
                48,
            );
        } else {
            self.node(
                &name,
                UiKind::Label,
                "",
                anchor,
                [x, y],
                [48, 48],
                "#181D25E8",
                WHITE,
                12,
            );
        }
        if active {
            let id = format!("frame{i}");
            if self.skin {
                self.art(
                    &id,
                    "focus",
                    anchor,
                    [x, if hud { y + 3 } else { y }],
                    [54, 54],
                );
            } else {
                self.image(&id, "focus", anchor, x, if hud { y + 2 } else { y }, 52, 52);
            }
            if !self.skin {
                prop(&id, UiProp::Enabled, Val::Bool(false));
            }
        }
        if st.count > 1 {
            let id = format!("qty{i}");
            self.node(
                &id,
                UiKind::Label,
                &st.count.to_string(),
                anchor,
                [x + 12, if hud { y - 1 } else { y + 14 }],
                [23, 17],
                "#15181DE8",
                WHITE,
                13,
            );
            prop(&id, UiProp::Enabled, Val::Bool(false));
        }
        if !hud {
            prop(&name, UiProp::Tooltip, word(&item_name(st.item)));
        }
    }
}
impl Game {
    fn hud(&self, p: &mut Paint, s: &Sensors, w: &World) {
        let slot = &self.slot;
        if self.book.crosshair && !(self.views.piloting && self.fleet.pilot.is_some()) {
            p.image("sight", "sight", Center, 0, 0, 17, 17);
        }
        p.art("belt", "rim", Bottom, [0, -8], [452, 68]);
        for i in 0..9 {
            p.slot(
                i,
                slot.stack(i),
                (if p.skin { 48 } else { 54 }) * (i as i32 - 4),
                -18,
                slot.selected == i,
                true,
            );
        }
        let lit = slot.fires.iter().filter(|v| **v).count();
        if self.display.debug() {
            for (i, line) in self.diagnostics(s, w).into_iter().enumerate() {
                let width = line.len() as i32 * 9 + 22;
                p.node(
                    &format!("debug-{i}"),
                    UiKind::Label,
                    &format!(" {line}"),
                    TopLeft,
                    [15, 15 + i as i32 * 22],
                    [width, 22],
                    "#10151ED9",
                    if i == 0 { ACCENT } else { WHITE },
                    15,
                );
            }
        } else if self.book.guide {
            let mut target = "Valley restored".to_owned();
            let [px, _, pz] = slot.absolute().map(|v| v as f32);
            if let Some(i) = slot.fires.iter().position(|n| !*n) {
                let (name, x, _, z, _) = TOWERS[i];
                let (dx, dz) = (x as f32 + 0.5 - px, z as f32 + 0.5 - pz);
                let [fx, _, fz] = s.camera.forward;
                let r = dx.hypot(dz);
                let angle = (dz * fx - dx * fz).atan2(dx * fx + dz * fz);
                let way = if angle.abs() > 2.4 {
                    "Behind"
                } else if angle > 0.22 {
                    "Right"
                } else if angle < -0.22 {
                    "Left"
                } else {
                    "Ahead"
                };
                target = if r < 6.5 {
                    format!("Light {name}")
                } else {
                    format!("{name}   {way}   {r:.0} m")
                };
            }
            if p.skin {
                p.art("guide", "rim", TopLeft, [15, 15], [318, 70]);
                p.art("torch", "flame", TopLeft, [30, 34], [32, 32]);
            } else {
                p.image("guide", "field", TopLeft, 18, 18, 316, 62);
            }
            p.node(
                "fires",
                UiKind::Label,
                &format!("Watchfires    {lit} / 3"),
                TopLeft,
                [74, 27],
                [240, 24],
                "#00000000",
                ACCENT,
                16,
            );
            p.node(
                "target",
                UiKind::Label,
                &target,
                TopLeft,
                [74, 50],
                [251, 23],
                "#00000000",
                WHITE,
                15,
            );
        }
        if lit > 0 && self.fleet.pilot.is_none() {
            let ability = if self.cooldown > 0. {
                format!("  Wind leap   {:.1}s", self.cooldown)
            } else {
                format!("  {}   Wind leap", self.book.binds[9].to_uppercase())
            };
            p.art("wind", "rim", BottomRight, [-17, -19], [199, 50]);
            p.art("gust", "leap", BottomRight, [-175, -28], [32, 32]);
            p.node(
                "ability",
                UiKind::Label,
                &ability,
                BottomRight,
                [-21, -29],
                [164, 24],
                if p.skin { CLEAR } else { PANEL },
                ACCENT,
                16,
            );
        }
        let vessel = self.fleet.captain();
        if slot.creative || vessel.is_some() {
            let state = if self.clipped {
                "Noclip"
            } else if slot.flying {
                "Flying"
            } else {
                "Creative"
            };
            p.art("state", "rim", TopRight, [-15, 15], [190, 52]);
            p.art(
                "travel",
                if slot.flying || vessel.is_some() {
                    "flight"
                } else {
                    "creative"
                },
                TopRight,
                [-160, 25],
                [32, 32],
            );
            p.node(
                "mode",
                UiKind::Label,
                &vessel.map_or_else(
                    || format!("  {state}   {}x", SPEED[slot.speed]),
                    |v| format!("  {v}"),
                ),
                TopRight,
                [-22, 31],
                [148, 24],
                if p.skin { CLEAR } else { PANEL },
                WHITE,
                15,
            );
        }
        let name = item_name(slot.stack(slot.selected).item);
        if !name.is_empty() {
            let width = name.len() as i32 * 10;
            p.node(
                "item-shadow",
                UiKind::Label,
                &name,
                Bottom,
                [2, -78],
                [width + 4, 23],
                CLEAR,
                "#10141C",
                16,
            );
            p.node(
                "holding",
                UiKind::Label,
                &name,
                Bottom,
                [0, -80],
                [width + 4, 23],
                "#00000000",
                WHITE,
                16,
            );
        }
    }
    fn inventory(&self, p: &mut Paint) {
        let slot = &self.slot;
        if slot.creative {
            // Main panel left, tools on the right: 760 units across in all.
            p.dx = -104;
            p.panel(552, 530, "Creative inventory");
            p.input("search", "Search blocks", &self.search, -45, -182, 410, 24);
            p.btn(41, "Clear", 210, -182, 80, 40, false);
            for (i, title) in ["All", "Terrain", "Building", "Colour"].iter().enumerate() {
                p.btn(
                    37 + i,
                    title,
                    -189 + 126 * i as i32,
                    -135,
                    120,
                    36,
                    self.category == i,
                );
            }
            let list = self.catalog();
            for i in 0..36 {
                let item = list.get(i).copied().unwrap_or(0);
                if item == 0 {
                    p.art(
                        &format!("blank{i}"),
                        "kit-empty",
                        Center,
                        [(i as i32 % 9 - 4) * 54, -79 + (i as i32 / 9) * 54],
                        [48, 48],
                    );
                    continue;
                }
                p.slot(
                    i,
                    Stack { item, count: 0 },
                    (i as i32 % 9 - 4) * 54,
                    -79 + (i as i32 / 9) * 54,
                    false,
                    false,
                );
            }
            if list.is_empty() {
                p.node(
                    "empty",
                    UiKind::Label,
                    "  No blocks found",
                    Center,
                    [0, 2],
                    [190, 25],
                    INK,
                    WHITE,
                    16,
                );
            }
            p.label(
                "bar",
                &format!("Hotbar   /   {}", item_name(slot.stack(slot.selected).item)),
                -50,
                133,
                390,
                16,
                ACCENT,
            );
            p.btn(42, "Empty", 201, 133, 92, 35, false);
            for i in 0..9 {
                p.slot(
                    28 + i,
                    slot.stack(i),
                    (i as i32 - 4) * 54,
                    184,
                    i == slot.selected,
                    false,
                );
            }
            p.label(
                "info",
                "Choose a slot, then a block to put there.",
                0,
                232,
                492,
                15,
                MUTED,
            );
            p.dx = 0;
            self.tools(p);
        } else {
            p.panel(582, 504, "Survival inventory");
            let desc = self
                .picked
                .map(|i| {
                    format!(
                        "{} selected. Choose a destination.",
                        item_name(slot.bag[i].item)
                    )
                })
                .unwrap_or_else(|| "Mine blocks to collect them. Select two slots to swap.".into());
            p.label("info", &desc, 0, -168, 494, 14, MUTED);
            for i in 9..36 {
                p.slot(
                    i,
                    slot.stack(i),
                    (i as i32 % 9 - 4) * 54,
                    -120 + ((i as i32 - 9) / 9) * 54,
                    self.picked == Some(i),
                    false,
                );
            }
            p.label("bar", "Hotbar", 0, 42, 488, 16, ACCENT);
            p.label("recipes", "Craft", 0, 151, 488, 16, ACCENT);
            for (i, (ingredient, product)) in [
                ("1 wood", "4 boards"),
                ("2 stone", "2 slate"),
                ("3 sand", "2 plaster"),
            ]
            .iter()
            .enumerate()
            {
                let x = (i as i32 - 1) * 168;
                p.btn(
                    44 + i,
                    if p.skin {
                        ["   4 boards", "   2 slate", "   2 plaster"][i]
                    } else {
                        product
                    },
                    x,
                    191,
                    156,
                    40,
                    false,
                );
                p.art(
                    &format!("craft{i}"),
                    ["recipe-boards", "recipe-slate", "recipe-plaster"][i],
                    Center,
                    [x - 55, 190],
                    [32, 32],
                );
                p.label(
                    &format!("cost{i}"),
                    &format!("Uses {ingredient}"),
                    x + 10,
                    227,
                    150,
                    13,
                    MUTED,
                );
            }
            if self.picked.is_some_and(|i| slot.bag[i].count > 1) {
                p.btn(43, "Split stack", 168, 42, 150, 36, false);
            }
            for i in 0..9 {
                p.slot(
                    i,
                    slot.stack(i),
                    (i as i32 - 4) * 54,
                    91,
                    self.picked == Some(i),
                    false,
                );
            }
        }
    }
    // Creative side menu. Reuses survival-only action ids 43 to 45.
    fn tools(&self, p: &mut Paint) {
        let x = 275;
        p.node(
            "side",
            UiKind::Label,
            "",
            Center,
            [x, 0],
            [190, 530],
            PANEL,
            WHITE,
            12,
        );
        p.label("tools", "World tools", x, -225, 160, 18, WHITE);
        for (i, (label, state)) in [
            ("Placement preview", self.book.preview),
            ("Noclip in flight", self.book.noclip),
        ]
        .into_iter()
        .enumerate()
        {
            let y = -170 + i as i32 * 92;
            p.label(&format!("tool{i}"), label, x, y, 160, 15, WHITE);
            p.btn(43 + i, on(state), x, y + 36, 150, 38, state);
        }
        p.label("modetitle", "Game mode", x, 14, 160, 15, WHITE);
        p.btn(45, "Survival", x, 50, 150, 38, false);
        p.label(
            "toolhint",
            &format!("F3 + {}", self.book.binds[19].to_uppercase()),
            x,
            92,
            160,
            14,
            MUTED,
        );
        p.label("flyhint", "Fly: tap jump twice", x, 150, 170, 14, MUTED);
        p.label(
            "speedhint",
            &format!(
                "{} and {} set speed",
                self.book.binds[13].to_uppercase(),
                self.book.binds[14].to_uppercase()
            ),
            x,
            176,
            170,
            14,
            MUTED,
        );
    }
    pub(super) fn draw(&mut self, s: &Sensors, w: &World) {
        let skin = w.registry.pack.ui;
        let mut p = Paint {
            ids: vec![],
            skin,
            dx: 0,
        };
        if self.redraw && self.screen == Chat {
            for id in self.widgets.drain(..) {
                emit(Effect::DeleteElement { id });
            }
        }
        if self.screen != Screen::Game && self.screen != Title {
            p.node(
                "shade",
                UiKind::Label,
                "",
                Center,
                [0, 0],
                [16384, 16384],
                "#070A115C",
                WHITE,
                12,
            );
            prop("shade", UiProp::Enabled, Val::Bool(false));
        }
        match self.screen {
            Title => {
                p.image("logo", "wordmark", Center, 0, -142, 540, 106);
                if !p.skin {
                    p.node(
                        "base",
                        UiKind::Label,
                        "",
                        Center,
                        [0, 62],
                        [
                            354,
                            if self.book.worlds.is_empty() {
                                146
                            } else {
                                202
                            },
                        ],
                        PANEL,
                        WHITE,
                        14,
                    );
                }
                let y = if self.book.worlds.is_empty() { 34 } else { 60 };
                if !self.book.worlds.is_empty() {
                    p.btn(2, "Continue", 0, y - 56, 306, 46, true);
                }
                p.btn(0, "Play", 0, y, 306, 46, self.book.worlds.is_empty());
                p.btn(1, "Options", 0, y + 56, 306, 46, false);
                if !self.book.worlds.is_empty() {
                    p.art("continue-icon", "resume", Center, [-122, y - 56], [32, 32]);
                }
                p.art("map-icon", "maps", Center, [-122, y], [32, 32]);
                p.art("options-icon", "settings", Center, [-122, y + 56], [32, 32]);
            }
            Worlds => {
                p.panel(508, 460, "Your worlds");
                if self.book.worlds.is_empty() {
                    if p.skin {
                        p.art("world-map", "maps", Center, [0, -46], [32, 32]);
                    } else {
                        p.image("crest", "cairnlight", Center, 0, -52, 96, 96);
                    }
                    p.label("empty", "Start a valley of your own", 0, 38, 316, 18, WHITE);
                }
                for (i, name) in self
                    .book
                    .worlds
                    .iter()
                    .skip(self.page * 5)
                    .take(5)
                    .enumerate()
                {
                    p.btn(i + 1, name, 0, -126 + i as i32 * 49, 452, 42, false);
                }
                if self.page > 0 {
                    p.btn(6, "Previous", -156, 121, 140, 36, false);
                }
                if (self.page + 1) * 5 < self.book.worlds.len() {
                    p.btn(7, "Next", 156, 121, 140, 36, false);
                }
                p.btn(0, "Create a world", 0, 179, 452, 46, true);
            }
            New => {
                p.panel(514, 456, "New world");
                p.label("name", "World name", 0, -145, 456, 16, MUTED);
                p.input(
                    "worldname",
                    "Name your world",
                    &self.draft,
                    0,
                    -109,
                    456,
                    29,
                );
                p.label(
                    "seedtitle",
                    "Mountain ranges   /   Terrain seed",
                    0,
                    -63,
                    456,
                    16,
                    MUTED,
                );
                p.input("seed", "Automatic", &self.seed, 0, -28, 456, 24);
                p.btn(1, "Survival", -117, 38, 222, 45, !self.mode);
                p.btn(2, "Creative", 117, 38, 222, 45, self.mode);
                p.label(
                    "explain",
                    if self.mode {
                        "Unlimited blocks, free flight and adjustable speed."
                    } else {
                        "Collect what you mine. Every block placed costs one."
                    },
                    0,
                    93,
                    456,
                    14,
                    WHITE,
                );
                if self.active.is_some() {
                    p.label(
                        "fresh",
                        "Creates a separate world. Your builds stay here.",
                        0,
                        127,
                        456,
                        14,
                        ACCENT,
                    );
                }
                p.btn(0, "Create and play", 0, 173, 456, 46, true);
            }
            Pause => {
                let older = !w.worldgen.foothills();
                let shift = if older { 28 } else { 0 };
                p.node(
                    "box",
                    UiKind::Label,
                    "",
                    Center,
                    [0, 0],
                    [398, 302 + shift * 2],
                    PANEL,
                    WHITE,
                    12,
                );
                p.label("heading", &self.slot.name, 0, -110 - shift, 342, 21, WHITE);
                p.label(
                    "seedinfo",
                    &format!(
                        "{}   /   Seed {}",
                        if self.slot.creative {
                            "Creative"
                        } else {
                            "Survival"
                        },
                        self.slot.seed
                    ),
                    0,
                    -73 - shift,
                    342,
                    14,
                    MUTED,
                );
                for (i, label) in ["Resume", "Options", "Save and return to title"]
                    .iter()
                    .enumerate()
                {
                    if i == 2 && self.room.is_some() {
                        p.label(
                            "temporary",
                            "Use Loom to leave this room",
                            0,
                            92,
                            342,
                            15,
                            MUTED,
                        );
                        continue;
                    }
                    p.btn(i, label, 0, -20 - shift + i as i32 * 56, 342, 46, i == 0);
                }
                if older {
                    p.btn(3, "New terrain with this seed", 0, 120, 342, 46, false);
                }
            }
            Options => {
                p.panel(510, 452, "Options");
                for (i, (label, v)) in [
                    ("Field of view", format!("{} deg", self.book.fov)),
                    ("Distant terrain", format!("{} chunks", self.book.distance)),
                    ("Sound volume", format!("{}%", self.book.volume)),
                ]
                .into_iter()
                .enumerate()
                {
                    let y = -127 + i as i32 * 52;
                    p.label(&format!("setting{i}"), label, -122, y, 208, 16, WHITE);
                    p.btn(i * 2, " -", 23, y, 42, 38, false);
                    p.label(&format!("value{i}"), &v, 111, y, 112, 16, ACCENT);
                    p.btn(i * 2 + 1, " +", 204, y, 42, 38, false);
                }
                for (i, (label, state)) in [
                    ("Watchfire guide", self.book.guide),
                    ("Crosshair", self.book.crosshair),
                ]
                .into_iter()
                .enumerate()
                {
                    let y = 29 + i as i32 * 52;
                    p.label(&format!("toggle{i}"), label, -100, y, 250, 16, WHITE);
                    p.btn(6 + i, on(state), 171, y, 106, 39, state);
                }
                p.btn(8, "Key bindings", 0, 165, 452, 46, true);
            }
            Keys => {
                p.panel(624, 572, "Key bindings");
                for (i, (title, _)) in BINDS.iter().enumerate() {
                    let x = if i < 10 { -146 } else { 150 };
                    let y = -189 + (i % 10) as i32 * 39;
                    p.label(&format!("bind{i}"), title, x - 55, y, 163, 14, WHITE);
                    let waiting = self.keybind == Some(i);
                    p.btn(
                        i,
                        if waiting {
                            "Press key"
                        } else {
                            match self.book.binds[i].as_str() {
                                "mouse left" => "Mouse 1",
                                "mouse right" => "Mouse 2",
                                "mouse middle" => "Mouse 3",
                                "right arrow" => "Right",
                                "left arrow" => "Left",
                                "up arrow" => "Up",
                                "down arrow" => "Down",
                                name => name,
                            }
                        },
                        x + 82,
                        y,
                        110,
                        34,
                        waiting,
                    );
                }
                p.btn(20, "Reset defaults", 0, 206, 268, 34, false);
                p.label(
                    "hint",
                    "F3 toggles debug. F8 cycles HUD and hand visibility.",
                    0,
                    246,
                    568,
                    14,
                    MUTED,
                );
            }
            Bag => self.inventory(&mut p),
            Chat => {
                p.node(
                    "box",
                    UiKind::Label,
                    "",
                    Center,
                    [0, 100],
                    [696, 322],
                    PANEL,
                    WHITE,
                    14,
                );
                p.art("quill", "write", Center, [-304, -27], [32, 32]);
                p.label(
                    "heading",
                    if self.room.is_some() {
                        "Room chat"
                    } else {
                        "Local chat"
                    },
                    44,
                    -25,
                    650,
                    18,
                    ACCENT,
                );
                p.btn(47, "Close", 280, -29, 91, 35, false);
                for (i, line) in self.chat.iter().rev().take(7).enumerate() {
                    p.label(
                        &format!("line{i}"),
                        line,
                        0,
                        165 - i as i32 * 25,
                        648,
                        15,
                        WHITE,
                    );
                }
                p.input(
                    "message",
                    "Type a message or /help",
                    &self.input,
                    -52,
                    217,
                    548,
                    68,
                );
                p.btn(0, "Send", 278, 217, 92, 40, true);
                focus("message");
            }
            Screen::Game => {
                if self.display.hud() {
                    self.hud(&mut p, s, w)
                }
            }
        }
        if !self.note.is_empty()
            && self.screen != Chat
            && (self.screen != Screen::Game || self.display.hud())
        {
            let w = (self.note.chars().count() as i32 * 10 + 30).clamp(176, 708);
            p.node(
                "note",
                UiKind::Label,
                &format!("  {}", self.note),
                Bottom,
                [
                    0,
                    if self.screen == Screen::Game {
                        -115
                    } else {
                        -10
                    },
                ],
                [w, 24],
                "#181C23E8",
                WHITE,
                15,
            );
        }
        for id in self.widgets.drain(..) {
            if !p.ids.contains(&id) {
                emit(Effect::DeleteElement { id });
            }
        }
        self.widgets = p.ids;
    }
}
