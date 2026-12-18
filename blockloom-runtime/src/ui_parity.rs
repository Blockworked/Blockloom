//! Study 091's drift test: the interface core laid against the player's own
//! layout on every fixture screen, viewport, device scale and text scale.

use crate::engine::{Engine, InsertEngine};
use crate::ui::{UiElementText, UiManager};
use bevy::prelude::*;
use bevy::text::TextLayoutInfo;
use bevy::ui::{ComputedNode, UiGlobalTransform};
use blockloom_core::scene::Mode;
use blockloom_core::ui::UiDocument;
use blockloom_core::ui_tree::UiScreen;
use serde_json::json;

/// What one engine says about one widget.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Seen {
    pub id: String,
    /// Logical x, y, width, height of the box it covers on screen.
    pub rect: [f32; 4],
    pub lines: Option<usize>,
    pub visible: bool,
    /// The fill its own box is painted, straight RGBA, where it was read.
    pub background: Option<[f32; 4]>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Setup {
    pub logical: [u32; 2],
    pub scale_factor: f32,
    pub text_scale: f32,
}

impl Setup {
    fn physical(self) -> [u32; 2] {
        [
            (self.logical[0] as f32 * self.scale_factor) as u32,
            (self.logical[1] as f32 * self.scale_factor) as u32,
        ]
    }
}

fn load(document: &UiDocument, text_scale: f32) -> UiManager {
    let mut manager = UiManager::default();
    manager.load(document);
    if text_scale != 1. {
        for id in manager.ids().to_vec() {
            let node = manager.get(&id).unwrap();
            let size = manager
                .paint(node)
                .text_size
                .unwrap_or(crate::ui::text_size());
            let node = manager.get_mut(&id).unwrap();
            node.style.text_size = Some(size * text_scale);
            node.dirty = true;
        }
    }
    manager
}

/// Runs the player's interface systems headless and reads back every box,
/// laid out by `bevy_ui`'s flex as authored.
pub(crate) fn player(document: &UiDocument, setup: Setup) -> (UiManager, Vec<Seen>) {
    run_player(document, setup, false)
}

/// The same with the player's nodes placed by the core, as the player runs.
pub(crate) fn player_placed(document: &UiDocument, setup: Setup) -> (UiManager, Vec<Seen>) {
    run_player(document, setup, true)
}

fn run_player(document: &UiDocument, setup: Setup, placed: bool) -> (UiManager, Vec<Seen>) {
    let (_sender, receiver) = std::sync::mpsc::channel();
    let engine = Engine::new(receiver, Mode::TwoD);
    let mut app = App::new();
    app.add_plugins((
        bevy::asset::AssetPlugin::default(),
        bevy::time::TimePlugin,
        bevy::text::TextPlugin,
        bevy::ui::UiPlugin,
    ));
    app.init_resource::<bevy::picking::hover::HoverMap>();
    app.init_resource::<bevy::picking::events::PointerState>();
    app.add_message::<bevy::picking::pointer::PointerInput>();
    app.add_message::<bevy::picking::backend::PointerHits>();
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<bevy::input::touch::Touches>();
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.insert_engine(engine);
    app.insert_resource(load(document, setup.text_scale));
    let [w, h] = setup.physical();
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(w, h)
                .with_scale_factor_override(setup.scale_factor),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));
    // No render plugin here to fill in the window's size, so the camera is
    // told directly, as the player's camera system would.
    let mut camera = Camera::default();
    camera.computed.target_info = Some(bevy::camera::RenderTargetInfo {
        physical_size: UVec2::new(w, h),
        scale_factor: setup.scale_factor,
    });
    app.world_mut().spawn((
        Camera2d,
        camera,
        Transform::default(),
        GlobalTransform::default(),
        crate::world::WorldCamera,
    ));
    app.add_systems(
        Update,
        (
            crate::ui_systems::canvas,
            crate::ui_systems::collections,
            crate::overlay::draw_ui,
        )
            .chain(),
    );
    if placed {
        app.add_systems(
            PostUpdate,
            crate::ui_core::place_from_core.before(bevy::ui::UiSystems::Prepare),
        );
    }
    for _ in 0..6 {
        app.update();
    }
    let world = app.world_mut();
    let mut lines = std::collections::HashMap::new();
    let mut texts = world.query::<(&UiElementText, &TextLayoutInfo)>();
    for (owner, info) in texts.iter(world) {
        let count = info
            .glyphs
            .iter()
            .map(|g| g.line_index as usize + 1)
            .max()
            .unwrap_or(0);
        lines.insert(owner.0.clone(), count);
    }
    let manager = world.remove_resource::<UiManager>().unwrap();
    if placed {
        let mut nodes = world.query::<&Node>();
        for id in manager.ids() {
            if let Ok(node) = nodes.get(world, manager.get(id).unwrap().entity) {
                assert_eq!(
                    node.position_type,
                    PositionType::Absolute,
                    "{id} was not placed"
                );
            }
        }
    }
    let mut seen = Vec::new();
    let mut nodes = world.query::<(&ComputedNode, &UiGlobalTransform, Option<&BackgroundColor>)>();
    for id in manager.ids() {
        let node = manager.get(id).unwrap();
        let Ok((computed, transform, background)) = nodes.get(world, node.entity) else {
            continue;
        };
        let size = computed.size().to_array();
        seen.push(Seen {
            id: id.clone(),
            rect: blockloom_ui::aabb(size, transform.to_cols_array(), setup.scale_factor),
            lines: lines.get(id).copied(),
            visible: manager.shown(node) && size[0] > 0. && size[1] > 0.,
            background: background.map(|b| b.0.to_srgba().to_f32_array()),
        });
    }
    (manager, seen)
}

pub(crate) use crate::ui_core::widgets;

/// The core's own screen model, run from the document alone, with the same
/// text scale the player's harness writes.
pub(crate) fn screen_model(document: &UiDocument, setup: Setup) -> blockloom_ui::Screen {
    let mut screen = blockloom_ui::Screen::default();
    screen.load(document);
    if setup.text_scale != 1. {
        for id in screen.ids().to_vec() {
            let node = screen.get(&id).unwrap();
            let size = screen
                .paint(node)
                .text_size
                .unwrap_or(blockloom_ui::widget::TEXT_SIZE);
            screen.set(
                &id,
                blockloom_core::ui::UiProp::TextSize,
                &blockloom_core::value::Evaluated::Number((size * setup.text_scale) as f64),
            );
        }
    }
    screen
}

/// Lays a document out with the core alone: its screen model, then layout.
pub(crate) fn core_alone(document: &UiDocument, setup: Setup) -> Vec<Seen> {
    let mut screen = screen_model(document, setup);
    let mut interface = screen.lay_out(
        blockloom_ui::Viewport {
            physical: setup.physical(),
            scale_factor: setup.scale_factor,
        },
        [0.; 4],
    );
    interface
        .placed()
        .into_iter()
        .map(|p| Seen {
            id: p.id,
            rect: p.rect,
            lines: p.lines,
            visible: p.visible,
            background: None,
        })
        .collect()
}

fn anchored(anchor: &str, position: [f32; 2]) -> serde_json::Value {
    let point = match anchor {
        "TopLeft" => [0., 0.],
        "Top" => [0.5, 0.],
        "TopRight" => [1., 0.],
        "Left" => [0., 0.5],
        "Right" => [1., 0.5],
        "BottomLeft" => [0., 1.],
        "Bottom" => [0.5, 1.],
        "BottomRight" => [1., 1.],
        _ => [0.5, 0.5],
    };
    json!({"Anchored": {"anchor_min": point, "anchor_max": point, "pivot": point, "position": position}})
}

fn screen(value: serde_json::Value) -> UiDocument {
    let screen: UiScreen = serde_json::from_value(value).unwrap();
    screen.lower().unwrap()
}

/// The five Phase 5 gate screens, the design spike, and the stress screens.
pub(crate) fn fixtures() -> Vec<(&'static str, UiDocument)> {
    let mut all = Vec::new();
    all.push((
        "hud",
        screen(json!({"nodes": [
            {"name": "score", "widget": {"kind": "Label", "text": "Score 0"},
             "place": {"mode": anchored("TopLeft", [16., 16.]), "size": [120., 24.]}},
            {"name": "health", "widget": {"kind": "Progress", "value": 70.0},
             "place": {"mode": anchored("TopRight", [-16., 16.]), "size": [200., 20.]}},
            {"name": "ammo", "widget": {"kind": "Label", "text": "Ammo 24 / 120"},
             "place": {"mode": anchored("BottomRight", [-16., -16.])}},
            {"name": "hotbar", "widget": {"kind": "HorizontalBox"},
             "place": {"mode": anchored("Bottom", [0., -12.])},
             "children": (1..=6).map(|i| json!({"name": format!("slot{i}"),
                "widget": {"kind": "Button", "caption": format!("{i}")}})).collect::<Vec<_>>()},
            {"name": "boss", "widget": {"kind": "RadialProgress", "value": 40.0},
             "place": {"mode": anchored("Left", [24., 0.]), "size": [64., 64.]}}
        ]})),
    ));
    all.push((
        "modal",
        screen(json!({"nodes": [
            {"name": "pause", "widget": {"kind": "Panel", "title": "Paused", "modal": true},
             "place": {"mode": anchored("Center", [0., 0.]), "size": [300., 200.]},
             "children": [
                {"name": "resume", "widget": {"kind": "Button", "caption": "Resume"}},
                {"name": "settings", "widget": {"kind": "Button", "caption": "Settings"}},
                {"name": "quit", "widget": {"kind": "Button", "caption": "Quit"}}
             ]}
        ]})),
    ));
    let cells: Vec<_> = (0..8)
        .map(|i| {
            json!({"name": format!("cell{i}"),
            "instance": {"component": "slot", "inputs": {"count": format!("{i}")}}})
        })
        .collect();
    all.push((
        "inventory",
        screen(json!({
            "components": {"slot": {
                "nodes": [{"name": "slot", "widget": {"kind": "Panel"}, "place": {"size": [64., 64.]},
                    "children": [{"name": "count", "widget": {"kind": "Label", "text": "0"}}]}],
                "exports": [{"name": "count", "widget": "count", "path": "element.content"}]
            }},
            "nodes": [{"name": "bag", "widget": {"kind": "Grid"}, "spacing": {"columns": 4},
                "place": {"mode": anchored("Center", [0., 0.])}, "children": cells}]
        })),
    ));
    let levels: Vec<_> = (0..20)
        .map(|i| {
            json!({"name": format!("level{i}"),
            "widget": {"kind": "Button", "caption": format!("Level {i}")}})
        })
        .collect();
    all.push((
        "scroll-menu",
        screen(json!({"nodes": [
            {"name": "menu", "widget": {"kind": "List"},
             "place": {"mode": anchored("Center", [0., 0.]), "size": [200., 150.]},
             "children": levels}
        ]})),
    ));
    all.push((
        "shared-menu",
        screen(json!({"reference_size": [960., 720.], "nodes": [
            {"name": "menu", "widget": {"kind": "Panel", "modal": true},
             "place": {"mode": anchored("Center", [0., 0.]), "size": [240., 160.]},
             "children": [{"name": "resume", "widget": {"kind": "Button", "caption": "Resume"}}]}
        ]})),
    ));
    all.push((
        "design-spike",
        serde_json::from_str(include_str!(
            "../tests/fixtures/interface/design-spike.json"
        ))
        .unwrap(),
    ));
    all.push((
        "settings",
        screen(json!({"nodes": [
            {"name": "column", "widget": {"kind": "VerticalBox"},
             "place": {"mode": anchored("Left", [24., 0.]), "size": [280., 0.]},
             "children": [
                {"name": "de-title", "widget": {"kind": "Label",
                    "text": "Bildschirmauflösung und Bildwiederholfrequenz"}},
                {"name": "de-body", "widget": {"kind": "Label",
                    "text": "Die Einstellungen werden nach einem Neustart des Spiels übernommen, sofern die Grafikkarte sie unterstützt."}},
                {"name": "ja-title", "widget": {"kind": "Label", "text": "画面の解像度とリフレッシュレート"}},
                {"name": "ja-body", "widget": {"kind": "Label",
                    "text": "設定はゲームを再起動した後に適用されます。グラフィックカードが対応している場合のみ有効です。"}},
                {"name": "vsync", "widget": {"kind": "Toggle", "caption": "Vertikale Synchronisierung aktivieren", "on": true}},
                {"name": "volume", "widget": {"kind": "Slider", "value": 40.0}},
                {"name": "quality", "widget": {"kind": "Select", "placeholder": "Grafikqualität wählen",
                    "items": ["Niedrig", "Mittel", "Hoch"]}},
                {"name": "nick", "widget": {"kind": "Input", "placeholder": "Spielername"}},
                {"name": "row", "widget": {"kind": "HorizontalBox"}, "children": [
                    {"name": "row-label", "widget": {"kind": "Label", "text": "Sprache"}},
                    {"name": "row-gap", "widget": {"kind": "Spacer"}},
                    {"name": "row-button", "widget": {"kind": "Button", "caption": "Deutsch"}}
                ]},
                {"name": "chips", "widget": {"kind": "WrapBox"}, "children":
                    (["Untertitel", "Farbenblindmodus", "Großer Text", "字幕", "Kamerawackeln", "Bewegungsunschärfe"]
                        .iter().enumerate().map(|(i, t)| json!({"name": format!("chip{i}"),
                            "widget": {"kind": "Button", "caption": t}})).collect::<Vec<_>>())},
                {"name": "apply", "widget": {"kind": "Button", "caption": "Übernehmen und zurück zum Hauptmenü"}}
             ]}
        ]})),
    ));
    all.push((
        "rich-text",
        screen(json!({"nodes": [
            {"name": "card", "widget": {"kind": "Panel", "title": "Quest"},
             "place": {"mode": anchored("TopRight", [-24., 24.]), "size": [260., 0.]},
             "children": [
                {"name": "story", "widget": {"kind": "RichText",
                    "text": "[b]Find the lantern[/b] before the [color=#ff8800]storm[/color] reaches the [i]old mill by the river[/i], then return it to [b][i]Mara[/i][/b]."}},
                {"name": "reward", "widget": {"kind": "RichText", "text": "Reward: [color=#ffd700]120 gold[/color]"}},
                {"name": "hint", "widget": {"kind": "Tooltip", "text": "Press E to open the map"}}
             ]}
        ]})),
    ));
    let items: Vec<String> = (0..200).map(|i| format!("Save slot {i}")).collect();
    all.push((
        "list-view",
        screen(json!({"nodes": [
            {"name": "saves", "widget": {"kind": "ListView", "items": items},
             "place": {"mode": anchored("Center", [0., 0.]), "size": [320., 400.]}}
        ]})),
    ));
    all.push((
        "every-kind",
        screen(json!({"nodes": [
            {"name": "board", "widget": {"kind": "Canvas"},
             "place": {"mode": anchored("TopLeft", [0., 0.]), "size": [420., 300.]},
             "children": [
                {"name": "corner", "widget": {"kind": "Label", "text": "Corner"},
                 "place": {"mode": anchored("BottomRight", [-4., -4.])}},
                {"name": "middle", "widget": {"kind": "Button", "caption": "Middle"},
                 "place": {"mode": anchored("Center", [0., 0.])}}
             ]},
            {"name": "tabs", "widget": {"kind": "Tabs", "items": ["Video", "Audio", "Controls"]},
             "place": {"mode": anchored("Right", [-24., 0.]), "size": [300., 0.]},
             "children": [
                {"name": "page0", "widget": {"kind": "Label", "text": "Video settings"}, "page": 0},
                {"name": "page1", "widget": {"kind": "Label", "text": "Audio settings"}, "page": 1}
             ]},
            {"name": "sized", "widget": {"kind": "SizeBox"},
             "place": {"mode": anchored("Bottom", [0., -80.]), "size": [180., 60.]},
             "children": [{"name": "inside", "widget": {"kind": "Label", "text": "Inside a size box"}}]},
            {"name": "bar", "widget": {"kind": "Scrollbar", "value": 20.0},
             "place": {"mode": anchored("TopRight", [-8., 120.]), "size": [12., 200.]}},
            {"name": "picture", "widget": {"kind": "Image"},
             "place": {"mode": anchored("BottomLeft", [8., -8.]), "size": [48., 48.]}}
        ]})),
    ));
    all
}

pub(crate) fn setups() -> Vec<Setup> {
    let mut all = Vec::new();
    for logical in [[1280, 720], [1920, 1080], [390, 844]] {
        for scale_factor in [1., 2.] {
            for text_scale in [1., 2.] {
                all.push(Setup {
                    logical,
                    scale_factor,
                    text_scale,
                });
            }
        }
    }
    all
}

/// How far apart two engines put one widget, in logical pixels, and
/// whether their line counts differ.
pub(crate) fn drift(a: &Seen, b: &Seen) -> (f32, bool) {
    if !a.visible && !b.visible {
        return (0., false);
    }
    if a.visible != b.visible {
        return (f32::INFINITY, false);
    }
    let apart = (0..4)
        .map(|i| (a.rect[i] - b.rect[i]).abs())
        .fold(0., f32::max);
    let lines = match (a.lines, b.lines) {
        (Some(x), Some(y)) if x > 0 && y > 0 => x != y,
        _ => false,
    };
    (apart, lines)
}

/// How many visible widgets the player and the core agree on within 1 px
/// with equal line counts, over every fixture and setup, and the line misses.
fn agreement(
    player: fn(&UiDocument, Setup) -> (UiManager, Vec<Seen>),
    label: &str,
) -> (f32, usize, usize) {
    let mut total = 0;
    let mut agree = 0;
    let mut line_misses = 0;
    let mut worst: Vec<(f32, String)> = Vec::new();
    for (name, document) in fixtures() {
        for setup in setups() {
            let (_, player) = player(&document, setup);
            let core = core_alone(&document, setup);
            let core: std::collections::HashMap<_, _> =
                core.into_iter().map(|s| (s.id.clone(), s)).collect();
            for seen in &player {
                let Some(other) = core.get(&seen.id) else {
                    if seen.visible {
                        total += 1;
                        worst.push((
                            f32::INFINITY,
                            format!("{name} {setup:?} {} missing", seen.id),
                        ));
                    }
                    continue;
                };
                if !seen.visible && !other.visible {
                    continue;
                }
                total += 1;
                let (apart, lines) = drift(seen, other);
                if lines {
                    line_misses += 1;
                }
                if apart <= 1. && !lines {
                    agree += 1;
                } else {
                    worst.push((
                        apart,
                        format!(
                            "{name} {:?}@{}x text {}x {}: player {:?} {:?} core {:?} {:?}",
                            setup.logical,
                            setup.scale_factor,
                            setup.text_scale,
                            seen.id,
                            seen.rect,
                            seen.lines,
                            other.rect,
                            other.lines
                        ),
                    ));
                }
            }
        }
    }
    worst.sort_by(|a, b| b.0.total_cmp(&a.0));
    let share = agree as f32 / total.max(1) as f32;
    println!(
        "core vs {label}: {agree}/{total} widgets agree ({:.2}%), {line_misses} line count misses",
        share * 100.
    );
    for (apart, what) in worst.iter().take(10) {
        println!("  {apart:.1}px {what}");
    }
    (share, line_misses, total)
}

#[test]
fn the_core_lays_every_fixture_out_where_the_player_does() {
    let (share, line_misses, total) = agreement(player, "player's flex");
    assert!(total > 1000, "{total}");
    assert!(share >= 0.98 && line_misses == 0, "{share}");
}

/// What the player runs: every node placed at the core's box. Bevy rounds
/// from the same unrounded numbers, so nothing should be off.
#[test]
fn the_player_placed_by_the_core_lands_where_the_core_says() {
    let (share, line_misses, total) = agreement(player_placed, "player placed by the core");
    assert!(total > 1000, "{total}");
    assert!(share >= 0.999 && line_misses == 0, "{share}");
}

#[test]
fn the_core_screen_model_holds_what_the_player_holds() {
    for (name, document) in fixtures() {
        for setup in setups() {
            let (manager, _) = player(&document, setup);
            let mut screen = screen_model(&document, setup);
            screen.lay_out(
                blockloom_ui::Viewport {
                    physical: setup.physical(),
                    scale_factor: setup.scale_factor,
                },
                [0.; 4],
            );
            let ours = screen.widgets();
            let theirs = widgets(&manager);
            assert_eq!(
                ours.iter().map(|w| &w.id).collect::<Vec<_>>(),
                theirs.iter().map(|w| &w.id).collect::<Vec<_>>(),
                "{name} {setup:?}: widget order"
            );
            for (a, b) in ours.iter().zip(&theirs) {
                assert_eq!(a, b, "{name} {setup:?}");
            }
            for id in manager.ids() {
                let (node, other) = (manager.get(id).unwrap(), screen.get(id).unwrap());
                assert_eq!(
                    manager.paint(node),
                    screen.paint(other),
                    "{name} {id} paint"
                );
                assert_eq!(
                    manager.shown(node),
                    screen.shown(other),
                    "{name} {id} shown"
                );
                assert_eq!(node.value, other.value, "{name} {id} value");
            }
        }
    }
}

#[test]
fn the_core_palette_matches_the_players() {
    use blockloom_core::ui::{UiKind, UiTheme, UiTokens};
    let rgba = |c: Color| c.to_srgba().to_f32_array();
    let close = |a: [f32; 4], b: [f32; 4]| (0..4).all(|i| (a[i] - b[i]).abs() < 1e-6);
    let tokens = UiTokens {
        panel: Some("#123456".into()),
        input_focused: Some("#abc".into()),
        text: Some("#ffffff80".into()),
        track: Some("nonsense".into()),
        accent: Some("#00ff00".into()),
        ..Default::default()
    };
    for base in [UiTheme::Dark, UiTheme::Light, UiTheme::HighContrast] {
        let player = crate::ui::Palette::new(base, tokens.clone());
        let core = blockloom_ui::paint::Palette::new(base, tokens.clone());
        for theme in [UiTheme::Dark, UiTheme::Light, UiTheme::HighContrast] {
            for kind in (0..23).map(UiKind::from_index) {
                for focused in [false, true] {
                    assert!(close(
                        rgba(player.background(theme, kind, focused)),
                        core.background(theme, kind, focused)
                    ));
                }
            }
            assert!(close(rgba(player.text(theme)), core.text(theme)));
            assert!(close(rgba(player.track(theme)), core.track(theme)));
            assert!(close(rgba(player.accent(theme)), core.accent(theme)));
            for on in [false, true] {
                assert!(close(
                    rgba(player.toggle(theme, on)),
                    core.toggle(theme, on)
                ));
            }
        }
    }
}

#[test]
fn the_core_hits_what_the_player_hits() {
    let mut checked = 0;
    for (name, document) in fixtures() {
        let setup = setups()[0];
        let (manager, seen) = player(&document, setup);
        let mut screen = screen_model(&document, setup);
        screen.lay_out(
            blockloom_ui::Viewport {
                physical: setup.physical(),
                scale_factor: setup.scale_factor,
            },
            [0.; 4],
        );
        // The same boxes for both, so only the rules are compared.
        let rects: std::collections::HashMap<String, [f32; 4]> = seen
            .iter()
            .filter(|s| s.rect[2] > 0. && s.rect[3] > 0.)
            .map(|s| (s.id.clone(), s.rect))
            .collect();
        let boxes = blockloom_ui::Boxes::from_rects(rects.clone(), [0.; 2], 1.);
        let rect_of = |n: &crate::ui::UiNode| {
            rects
                .get(&n.spec.id)
                .map(|[x, y, w, h]| Rect::new(*x, *y, x + w, y + h))
        };
        let [w, h] = setup.logical;
        for gx in 0..48 {
            for gy in 0..36 {
                let point = [
                    (gx as f32 + 0.5) * w as f32 / 48.,
                    (gy as f32 + 0.5) * h as f32 / 36.,
                ];
                let theirs = manager
                    .hit(Vec2::from_array(point), rect_of)
                    .map(|n| n.spec.id.as_str());
                assert_eq!(screen.hit(point, &boxes), theirs, "{name} at {point:?}");
                checked += 1;
            }
        }
    }
    assert!(checked > 10_000);
}

#[test]
fn the_core_draws_the_fills_the_player_paints() {
    let close = |a: [f32; 4], b: [f32; 4]| (0..4).all(|i| (a[i] - b[i]).abs() < 1e-3);
    let mut checked = 0;
    for (name, document) in fixtures() {
        for setup in setups() {
            let (_, seen) = player(&document, setup);
            let mut screen = screen_model(&document, setup);
            let mut interface = screen.lay_out(
                blockloom_ui::Viewport {
                    physical: setup.physical(),
                    scale_factor: setup.scale_factor,
                },
                [0.; 4],
            );
            let list = screen.draw(&mut interface);
            let sizes: std::collections::HashMap<String, [f32; 2]> = interface
                .placed()
                .into_iter()
                .map(|p| (p.id, p.size))
                .collect();
            for theirs in &seen {
                let Some(fill) = theirs.background.filter(|c| c[3] > 0.) else {
                    continue;
                };
                if !theirs.visible {
                    continue;
                }
                // A widget's own box is its first rect the size it was placed at.
                let size = sizes[&theirs.id];
                let ours = list.of(&theirs.id).find_map(|d| match d {
                    blockloom_ui::Draw::Rect { at, color, .. } if at.size == size => Some(*color),
                    _ => None,
                });
                assert!(
                    ours.is_some_and(|c| close(c, fill)),
                    "{name} {}: player {fill:?}, core {ours:?}",
                    theirs.id
                );
                checked += 1;
            }
        }
    }
    eprintln!("core vs player fills: {checked} boxes agree");
    assert!(checked > 100);
}
