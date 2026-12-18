//! Keep brush settings in the editor. The runtime supplies cell hits and strokes.
use super::{Editor, Tool, tool};
use crate::assets::thumbnails::{Preview, read_image};
use blockloom_core::tilemap::{BrushTool as Op, TileBrush};
use blockloom_protocol::TileDebug;
use blockstitch_gpui::controls::{ControlEvent, StitchControl};
use gpui::{prelude::*, *};
use serde_json::Value;
use std::{cell::Cell, path::PathBuf, rc::Rc};

#[derive(Default)]
pub(super) struct Tiles {
    pub brush: TileBrush,
    pub overlays: TileDebug,
    pub(super) fields: Vec<Entity<StitchControl>>,
    last_pick: u64,
    show_overlays: bool,
    show_sheet: bool,
    sheet: Option<Sheet>,
}

struct Sheet {
    path: String,
    image: Option<Result<Preview, &'static str>>,
    _load: Task<()>,
}

fn tilemap(state: &Value) -> Option<&Value> {
    let actor = state["project"]["actors"]
        .as_array()?
        .iter()
        .find(|a| a["id"] == state["selected_actor"])?;
    let look = actor["components"]
        .as_array()?
        .iter()
        .find(|c| c["component"] == "Look")?;
    let visual = &look["visual"];
    (visual["shape"] == "Tilemap").then_some(&visual["tilemap"])
}

fn dimensions(map: &Value) -> (i32, i32) {
    let extent = |key: &str| map[key].as_u64().unwrap_or(1).clamp(1, 32767) as i32;
    (extent("sheet_columns"), extent("sheet_rows"))
}

fn sets(map: &Value) -> impl Iterator<Item = &str> {
    map["autotiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s["name"].as_str())
}

fn select(b: &mut TileBrush, tile: i32, shift: bool) {
    b.autotile.clear();
    if !shift {
        b.tiles = vec![tile];
    } else if !b.tiles.contains(&tile) {
        b.tiles.push(tile);
    } else if b.tiles.len() > 1 {
        b.tiles.retain(|v| *v != tile);
    }
    if matches!(b.tool, Op::Pick | Op::Erase) {
        b.tool = Op::Paint;
    }
}

impl Tiles {
    fn sync(&mut self, state: &Value, active: bool) -> bool {
        let pick = &state["picked_tile"];
        let serial = pick["serial"].as_u64().unwrap_or(0);
        let fresh = self.last_pick != serial;
        self.last_pick = serial;
        if !active {
            return false;
        }
        let Some(map) = tilemap(state) else {
            return false;
        };
        let (w, h) = dimensions(map);
        let b = &mut self.brush;
        if fresh
            && b.tool == Op::Pick
            && pick["actor"] == state["selected_actor"]
            && let Some(n) = pick["tile"].as_i64().and_then(|v| i32::try_from(v).ok())
            && (0..w * h).contains(&n)
        {
            select(b, n, false);
            return true;
        }
        let initial = b.tiles.len();
        b.tiles.retain(|n| (0..w * h).contains(n));
        let mut changed = initial != b.tiles.len();
        if b.tiles.is_empty() {
            b.tiles.push(0);
        }
        if !b.autotile.is_empty() && !sets(map).any(|s| s == b.autotile) {
            b.autotile.clear();
            changed = true;
        }
        changed
    }

    fn load(&mut self, state: &Value, cx: &mut Context<Editor>) {
        let path = tilemap(state)
            .and_then(|m| m["tileset"].as_str())
            .unwrap_or("");
        if self.sheet.as_ref().is_some_and(|s| s.path == path) {
            return;
        }
        self.clear_image(cx);
        if path.is_empty() {
            return;
        }
        let root = PathBuf::from(state["project_path"].as_str().unwrap_or_default());
        let relative = path.to_owned();
        let read = cx
            .background_executor()
            .spawn(async move { read_image(&root, &relative) });
        self.sheet = Some(Sheet {
            path: path.to_owned(),
            image: None,
            _load: cx.spawn(async move |editor, cx| {
                let image = read.await;
                let _ = editor.update(cx, |this, cx| {
                    if let Some(sheet) = &mut this.workspace.scene.tiles.sheet {
                        sheet.image = Some(image);
                        cx.notify();
                    }
                });
            }),
        });
    }

    fn clear_image(&mut self, cx: &mut App) {
        if let Some(Ok(image)) = self.sheet.take().and_then(|s| s.image) {
            cx.drop_image(image.pixels, None);
        }
    }
}

#[derive(Clone, Copy)]
enum Param {
    Variants,
    Size,
    Density,
    Jitter,
    Seed,
}
const INPUTS: [(Param, &str, f64); 5] = [
    (Param::Variants, "Tiles", 90.),
    (Param::Size, "Size", 42.),
    (Param::Density, "Density", 50.),
    (Param::Jitter, "Jitter", 50.),
    (Param::Seed, "Seed", 64.),
];

impl Param {
    fn format(self, b: &TileBrush) -> String {
        match self {
            Self::Variants => b
                .tiles
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(", "),
            Self::Size => b.size.to_string(),
            Self::Density => b.density.to_string(),
            Self::Jitter => b.jitter.to_string(),
            Self::Seed => b.seed.to_string(),
        }
    }

    fn edit(self, b: &mut TileBrush, s: &str, limit: i32) {
        let s = s.trim();
        let number = || s.parse::<f32>().ok().filter(|v| v.is_finite());
        match self {
            Self::Variants => {
                let mut values = Vec::new();
                for token in s
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|s| !s.is_empty())
                {
                    let Ok(n) = token.parse::<i32>() else { return };
                    if !(0..limit).contains(&n) {
                        return;
                    }
                    if !values.contains(&n) {
                        values.push(n);
                    }
                    if values.len() > 256 {
                        return;
                    }
                }
                if !values.is_empty() && b.tiles != values {
                    b.tiles = values;
                    b.autotile.clear();
                }
            }
            Self::Size => {
                if let Some(v) = number() {
                    b.size = v.round().clamp(1., 16.) as u32
                }
            }
            Self::Density => {
                if let Some(v) = number() {
                    b.density = v.clamp(0., 1.)
                }
            }
            Self::Jitter => {
                if let Some(v) = number() {
                    b.jitter = v.clamp(0., 1.)
                }
            }
            Self::Seed => {
                if let Ok(v) = s.parse() {
                    b.seed = v
                }
            }
        }
    }
}

impl Editor {
    pub(super) fn tiles_active(&self) -> bool {
        self.workspace.game_shown()
            && self.workspace.scene.tool == Tool::Tiles
            && !self.workspace.scene.camera
            && self.state["running"] != true
    }

    pub(super) fn sync_tiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.tiles_active();
        let scene = &mut self.workspace.scene;
        if !active {
            scene.tiles.clear_image(cx);
        }
        let changed = scene.tiles.sync(&self.state, active);
        if !active {
            return;
        }
        if changed {
            self.refresh_variants(cx);
        }
        let tiles = &mut self.workspace.scene.tiles;
        if tiles.show_sheet {
            tiles.load(&self.state, cx);
        }
        if !tiles.fields.is_empty() {
            return;
        }
        for (param, name, width) in INPUTS {
            let text = param.format(&tiles.brush);
            let input = super::scene_field(&self.kit, name, text, width, window, cx);
            cx.subscribe(&input, move |this, field, event: &ControlEvent, cx| {
                if !matches!(
                    event,
                    ControlEvent::Accepted | ControlEvent::EditingFinished
                ) {
                    return;
                }
                let tiles = &mut this.workspace.scene.tiles;
                if !tiles.fields.contains(&field) {
                    return;
                }
                let old = tiles.brush.clone();
                if let Some(map) = tilemap(&this.state) {
                    let (w, h) = dimensions(map);
                    param.edit(
                        &mut tiles.brush,
                        &field.read(cx).text().unwrap_or_default(),
                        w * h,
                    );
                }
                let text = param.format(&tiles.brush);
                field.update(cx, |f, cx| f.set_text(&text, cx));
                if old != tiles.brush {
                    if matches!(param, Param::Variants) {
                        this.refresh_variants(cx);
                    } else {
                        this.apply_scene(cx);
                        cx.notify();
                    }
                }
            })
            .detach();
            tiles.fields.push(input);
        }
    }

    fn refresh_variants(&mut self, cx: &mut Context<Self>) {
        let tiles = &self.workspace.scene.tiles;
        if let Some(&first) = tiles.brush.tiles.first()
            && let Some(actors) = &self.actors
        {
            let inspector = actors.read(cx).inspector.clone();
            inspector.update(cx, |view, _| view.suggest_tile(first));
        }
        if let Some(field) = tiles.fields.first() {
            let text = Param::Variants.format(&tiles.brush);
            field.update(cx, |f, cx| f.set_text(&text, cx));
        }
        self.apply_scene(cx);
        cx.notify();
    }

    pub(super) fn tiles_bar(&self, width: f64, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let tiles = &self.workspace.scene.tiles;
        let b = &tiles.brush;
        let bar = div()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .bg(kit.c("panel"))
            .px_2()
            .py_1()
            .gap_1()
            .text_size(px(12.))
            .border_b_1()
            .border_color(kit.c("borderSoft"));
        let row = || div().flex().flex_wrap().items_center().gap_1();
        let mut tools = row();
        let map = tilemap(&self.state);
        if map.is_some() {
            for (op, label, glyph) in [
                (Op::Paint, "Paint", "pencil"),
                (Op::Erase, "Erase", "eraser"),
                (Op::Fill, "Fill", "palette"),
                (Op::Line, "Line", "trending-up"),
                (Op::Rect, "Rectangle", "square"),
                (Op::Scatter, "Scatter", "sparkles"),
                (Op::Pick, "Pick tile", "pipette"),
            ] {
                tools = tools.child(
                    tool(kit, label, glyph, b.tool == op, width >= 780.).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.workspace.scene.tiles.brush.tool = op;
                            this.apply_scene(cx);
                            cx.notify();
                        },
                    )),
                );
            }
            if map.is_some_and(|m| m["tileset"].as_str().is_some_and(|s| !s.is_empty())) {
                tools = tools.child(
                    tool(kit, "Tile sheet", "image", tiles.show_sheet, width >= 480.).on_click(
                        cx.listener(|this, _, _, cx| {
                            let tiles = &mut this.workspace.scene.tiles;
                            tiles.show_sheet = !tiles.show_sheet;
                            if !tiles.show_sheet {
                                tiles.clear_image(cx);
                            }
                            cx.notify();
                        }),
                    ),
                );
            }
        } else {
            tools = tools.child("Select a tilemap to paint.");
        }
        tools = tools.child(
            tool(
                kit,
                "Overlays",
                "layers",
                tiles.show_overlays,
                width >= 480.,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                let tiles = &mut this.workspace.scene.tiles;
                tiles.show_overlays = !tiles.show_overlays;
                cx.notify();
            })),
        );
        let mut bar = bar.child(tools);
        if tiles.show_overlays {
            let mut options = row();
            let count = if self.state["project"]["world"]["mode"] == "ThreeD" {
                4
            } else {
                OVERLAYS.len()
            };
            for &(label, get) in &OVERLAYS[..count] {
                let mut flags = tiles.overlays;
                let selected = *get(&mut flags);
                options = options.child(
                    tool(
                        kit,
                        label,
                        if selected { "check" } else { "square" },
                        selected,
                        true,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let flag = get(&mut this.workspace.scene.tiles.overlays);
                        *flag = !*flag;
                        this.apply_scene(cx);
                        cx.notify();
                    })),
                );
            }
            bar = bar.child(options);
        }
        let Some(map) = map else {
            return bar;
        };
        let mut settings = row().text_color(kit.c("textDim")).gap_2();
        for ((param, label, _), field) in INPUTS.into_iter().zip(&tiles.fields) {
            let show = match param {
                Param::Variants => !matches!(b.tool, Op::Pick | Op::Erase),
                Param::Size => matches!(b.tool, Op::Paint | Op::Erase | Op::Scatter),
                Param::Density => b.tool == Op::Scatter,
                Param::Jitter => b.tiles.len() > 1 && !matches!(b.tool, Op::Pick | Op::Erase),
                Param::Seed => b.tool == Op::Scatter || (b.tiles.len() > 1 && b.jitter > 0.),
            };
            if show {
                settings = settings.child(
                    div()
                        .flex()
                        .gap_1()
                        .items_center()
                        .child(label)
                        .child(field.clone()),
                );
            }
        }
        if sets(map).next().is_some() {
            let next = std::iter::once("")
                .chain(sets(map))
                .skip_while(|v| *v != b.autotile)
                .nth(1)
                .unwrap_or("")
                .to_owned();
            settings = settings.child(
                div()
                    .id("autotile")
                    .flex()
                    .items_center()
                    .gap_1()
                    .max_w(px(160.))
                    .cursor_pointer()
                    .child(div().truncate().child(if b.autotile.is_empty() {
                        "No autotile".into()
                    } else {
                        b.autotile.clone()
                    }))
                    .child(crate::frame::icon(kit, "chevron-right", 14., "textDim"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.workspace.scene.tiles.brush.autotile = next.clone();
                        this.apply_scene(cx);
                        cx.notify();
                    })),
            );
        }
        if b.tool == Op::Pick {
            settings = settings.child("Click a painted tile to sample it.");
        }
        if tiles.show_sheet
            && let Some(sheet) = &tiles.sheet
        {
            bar = bar.child(self.sheet_view(sheet, dimensions(map), cx));
        }
        bar.child(settings)
    }
}

type Overlay = (&'static str, fn(&mut TileDebug) -> &mut bool);
const OVERLAYS: [Overlay; 9] = [
    ("Collision", |t| &mut t.collision),
    ("Regions", |t| &mut t.regions),
    ("Rooms", |t| &mut t.rooms),
    ("Parallax", |t| &mut t.parallax),
    ("Pixel grid", |t| &mut t.pixel_grid),
    ("Lights", |t| &mut t.light_radius),
    ("Camera", |t| &mut t.camera_bounds),
    ("Parallax ruler", |t| &mut t.parallax_ruler),
    ("Onion skin", |t| &mut t.onion_skin),
];

fn cell(bounds: Bounds<Pixels>, p: Point<Pixels>, (cols, rows): (i32, i32)) -> Option<i32> {
    let pt = p - bounds.origin;
    let x = pt.x / bounds.size.width;
    let y = pt.y / bounds.size.height;
    if !(0.0..1.0).contains(&x) || !(0.0..1.0).contains(&y) {
        return None;
    }
    Some((y * rows as f32) as i32 * cols + (x * cols as f32) as i32)
}

impl Editor {
    fn sheet_view(&self, sheet: &Sheet, dims: (i32, i32), cx: &Context<Self>) -> Div {
        let image = match &sheet.image {
            Some(Ok(image)) => image,
            Some(Err(reason)) => return div().child(*reason),
            None => return div().child("Loading tile sheet…"),
        };
        let (cols, rows) = dims;
        let scale = (185. / image.width as f32).min(128. / image.height as f32);
        let area = Rc::new(Cell::new(Bounds::default()));
        let frame = area.clone();
        let chosen = self.workspace.scene.tiles.brush.tiles.clone();
        let accent = self.kit.c("accent");
        let grid = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                frame.set(bounds);
                let w = bounds.size.width / cols as f32;
                let h = bounds.size.height / rows as f32;
                if w >= px(5.) && h >= px(5.) {
                    for x in 1..cols {
                        window.paint_quad(fill(
                            Bounds::new(
                                bounds.origin + point(w * x as f32, px(0.)),
                                size(px(1.), bounds.size.height),
                            ),
                            rgba(0xffffff50),
                        ));
                    }
                    for y in 1..rows {
                        window.paint_quad(fill(
                            Bounds::new(
                                bounds.origin + point(px(0.), h * y as f32),
                                size(bounds.size.width, px(1.)),
                            ),
                            rgba(0xffffff50),
                        ));
                    }
                }
                for n in chosen {
                    let top = bounds.origin + point(w * (n % cols) as f32, h * (n / cols) as f32);
                    let mut edge =
                        outline(Bounds::new(top, size(w, h)), accent, BorderStyle::Solid);
                    edge.border_widths = (2.).into();
                    window.paint_quad(edge);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id("sheet-picker")
                    .relative()
                    .flex_none()
                    .cursor_pointer()
                    .w(px(image.width as f32 * scale))
                    .h(px(image.height as f32 * scale))
                    .child(
                        img(image.pixels.clone())
                            .size_full()
                            .object_fit(ObjectFit::Fill),
                    )
                    .child(grid)
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        if let Some(n) = cell(area.get(), e.position(), dims) {
                            select(
                                &mut this.workspace.scene.tiles.brush,
                                n,
                                e.modifiers().shift,
                            );
                            this.refresh_variants(cx);
                        }
                    })),
            )
            .child(
                div()
                    .text_color(self.kit.c("textDim"))
                    .child("Shift-click to toggle variants."),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{OVERLAYS, Op, Param, TileBrush, Tiles, cell, select};
    use crate::workspace::{Scene, Tool};
    use blockloom_protocol::{SceneTool, SceneView};
    use gpui::{Bounds, point, px, size};
    use serde_json::json;

    #[test]
    fn picking_requires_a_fresh_hit_on_the_active_map() {
        let mut state = json!({"selected_actor":"room","project":{"actors":[{"id":"room","components":[
            {"component":"Look","visual":{"shape":"Tilemap","tilemap":{"sheet_columns":3,"sheet_rows":2}}}
        ]}]},"picked_tile":{"actor":"room","serial":1,"tile":4}});
        let mut tiles = Tiles::default();
        tiles.brush.tool = Op::Pick;
        assert!(!tiles.sync(&state, false));
        assert!(!tiles.sync(&state, true));
        for (serial, id, n) in [(2, "other", 4), (3, "room", -1), (4, "room", 6)] {
            state["picked_tile"] = json!({"actor":id,"serial":serial,"tile":n});
            assert!(!tiles.sync(&state, true));
            assert_eq!(tiles.brush.tool, Op::Pick);
        }
        state["picked_tile"] = json!({"actor":"room","serial":5,"tile":4});
        assert!(tiles.sync(&state, true));
        assert_eq!(tiles.brush.tiles, [4]);
        assert_eq!(tiles.brush.tool, Op::Paint);
        tiles.brush.autotile = "gone".into();
        state["project"]["actors"][0]["components"][0]["visual"]["tilemap"]["sheet_rows"] =
            json!(1);
        assert!(tiles.sync(&state, true));
        assert!(tiles.brush.autotile.is_empty());
        assert_eq!(tiles.brush.tiles, [0]);
    }

    #[test]
    fn sheet_uses_local_top_down_coordinates_and_shift_keeps_one_variant() {
        let frame = Bounds::new(point(px(50.), px(125.)), size(px(150.), px(100.)));
        let hit = |x, y| cell(frame, point(px(x), px(y)), (3, 2));
        assert_eq!(hit(50., 125.), Some(0));
        assert_eq!(hit(100., 175.), Some(4));
        assert_eq!(hit(199., 224.), Some(5));
        assert_eq!(hit(200., 224.), None);
        assert_eq!(hit(100., 124.), None);
        let mut b = TileBrush {
            tool: Op::Erase,
            autotile: "water".into(),
            ..Default::default()
        };
        select(&mut b, 4, false);
        select(&mut b, 5, true);
        assert_eq!(b.tiles, [4, 5]);
        assert_eq!(b.tool, Op::Paint);
        assert!(b.autotile.is_empty());
        select(&mut b, 4, true);
        select(&mut b, 5, true);
        assert_eq!(b.tiles, [5]);
    }

    #[test]
    fn variants_and_overlays_reach_the_runtime_without_invalid_numbers() {
        let mut scene = Scene {
            tool: Tool::Tiles,
            ..Default::default()
        };
        let b = &mut scene.tiles.brush;
        b.tool = Op::Scatter;
        Param::Variants.edit(b, "2, 4 5,2", 6);
        Param::Variants.edit(b, "1, 6", 6);
        Param::Size.edit(b, "900", 6);
        Param::Jitter.edit(b, "1.5", 6);
        Param::Density.edit(b, "NaN", 6);
        Param::Seed.edit(b, "123456789", 6);
        assert_eq!(b.tiles, [2, 4, 5]);
        assert_eq!(
            (b.size, b.jitter, b.density, b.seed),
            (16, 1., 0.3, 123456789)
        );
        for (_, flag) in OVERLAYS {
            let v = flag(&mut scene.tiles.overlays);
            *v = !*v;
        }
        let view: SceneView = serde_json::from_value(scene.settings(false)["view"].take()).unwrap();
        assert_eq!(view.tool, SceneTool::Tiles);
        assert_eq!(view.tile_brush, scene.tiles.brush);
        assert_eq!(view.tiles, scene.tiles.overlays);
        assert_eq!(scene.settings(true)["view"]["tool"], "tiles");
    }
}
