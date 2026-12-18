//! The draw list a laid-out screen paints, read without a renderer.

use blockloom_core::ui_tree::UiScreen;
use blockloom_ui::{Draw, DrawList, Screen, Viewport};
use serde_json::{Value, json};

fn centre() -> Value {
    json!({"Anchored": {"anchor_min": [0.5, 0.5], "anchor_max": [0.5, 0.5],
        "pivot": [0.5, 0.5], "position": [0., 0.]}})
}

fn draw(screen: Value, scale_factor: f32, edit: impl FnOnce(&mut Screen)) -> DrawList {
    let screen: UiScreen = serde_json::from_value(screen).unwrap();
    let mut screen = Screen::new(&screen).unwrap();
    edit(&mut screen);
    let mut interface = screen.lay_out(
        Viewport {
            physical: [(960. * scale_factor) as u32, (720. * scale_factor) as u32],
            scale_factor,
        },
        [0.; 4],
    );
    screen.draw(&mut interface)
}

fn rects<'a>(list: &'a DrawList, id: &'a str) -> Vec<(&'a [f32; 2], [f32; 4])> {
    list.of(id)
        .filter_map(|d| match d {
            Draw::Rect { at, color, .. } => Some((&at.size, *color)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_slider_fills_as_far_as_its_value() {
    let list = draw(
        json!({"nodes": [
            {"name": "volume", "widget": {"kind": "Slider", "range": [0., 100.], "value": 25.},
             "place": {"mode": centre(), "size": [200., 20.]}}
        ]}),
        1.,
        |_| {},
    );
    let bars = rects(&list, "volume");
    // The slider has no background of its own: the track, then the fill.
    assert_eq!(bars.len(), 2, "{bars:?}");
    let (track, fill) = (bars[0].0, bars[1].0);
    assert!(
        (fill[0] - track[0] * 0.25).abs() <= 0.5,
        "{track:?} {fill:?}"
    );
    assert_eq!(fill[1], track[1]);
}

#[test]
fn a_styled_background_and_border_reach_the_list_in_physical_pixels() {
    let list = draw(
        json!({"nodes": [
            {"name": "card", "widget": {"kind": "Panel"},
             "place": {"mode": centre(), "size": [100., 60.]},
             "style": {"normal": {"background": "#ff0000", "border_width": 2.,
                "border_color": "00ff00", "radius": 6., "shadow": "#00000080"}}}
        ]}),
        2.,
        |_| {},
    );
    let Some(Draw::Rect {
        at,
        color,
        radius,
        border,
        border_color,
        shadow,
        ..
    }) = list.of("card").next()
    else {
        panic!("no box in {list:?}");
    };
    assert_eq!(list.scale_factor, 2.);
    assert_eq!(at.size, [200., 120.]);
    assert_eq!(*color, [1., 0., 0., 1.]);
    assert_eq!((*radius, *border), (12., 4.));
    assert_eq!(*border_color, [0., 1., 0., 1.]);
    let shadow = shadow.as_ref().unwrap();
    assert_eq!((shadow.offset, shadow.blur), ([4., 6.], 16.));
}

#[test]
fn a_scrolling_list_cuts_its_rows_to_its_box() {
    let items: Vec<_> = (0..20)
        .map(|i| {
            json!({"name": format!("level{i}"),
            "widget": {"kind": "Button", "caption": format!("Level {i}")}})
        })
        .collect();
    let list = draw(
        json!({"nodes": [
            {"name": "menu", "widget": {"kind": "List"},
             "place": {"mode": centre(), "size": [200., 150.]},
             "children": items}
        ]}),
        1.,
        |_| {},
    );
    let position = |pick: &dyn Fn(&Draw) -> bool| list.items.iter().position(pick).unwrap();
    let clip = position(&|d| {
        matches!(
            d,
            Draw::Clip {
                y: true,
                x: false,
                ..
            }
        )
    });
    let unclip = position(&|d| matches!(d, Draw::Unclip));
    let first = position(&|d| matches!(d, Draw::Rect { id, .. } if id == "level0"));
    let last = position(&|d| matches!(d, Draw::Text { id, .. } if id == "level19"));
    assert!(
        clip < first && last < unclip,
        "{clip} {first} {last} {unclip}"
    );
    let Draw::Clip { rect, .. } = &list.items[clip] else {
        unreachable!()
    };
    assert!((rect[3] - 150.).abs() <= 1., "{rect:?}");
}

#[test]
fn hidden_widgets_and_their_children_draw_nothing() {
    let list = draw(
        json!({"nodes": [
            {"name": "pause", "widget": {"kind": "Panel", "title": "Paused"},
             "place": {"mode": centre(), "size": [300., 200.]},
             "children": [{"name": "resume", "widget": {"kind": "Button", "caption": "Resume"}}]}
        ]}),
        1.,
        |screen| screen.hide("pause", false),
    );
    assert!(list.of("pause").next().is_none());
    assert!(list.of("resume").next().is_none());
}

#[test]
fn words_come_positioned_with_their_colors() {
    let list = draw(
        json!({"nodes": [
            {"name": "note", "widget": {"kind": "RichText", "text": "plain [b]bold[/b]"},
             "place": {"mode": centre(), "size": [300., 40.]},
             "style": {"normal": {"text_color": "#ffffff"}}}
        ]}),
        1.,
        |_| {},
    );
    let Some(Draw::Text {
        segments, looks, ..
    }) = list.of("note").find(|d| matches!(d, Draw::Text { .. }))
    else {
        panic!("no words in {list:?}");
    };
    let words: String = segments.iter().map(|s| s.text.as_str()).collect();
    assert!(words.contains("plain") && words.contains("bold"), "{words}");
    let bold = segments.iter().find(|s| s.text.contains("bold")).unwrap();
    assert!(looks[bold.run].bold);
    assert!(looks.iter().all(|l| l.color == [1., 1., 1., 1.]));
}
