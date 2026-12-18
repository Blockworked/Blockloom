//! Keyed animations on the screen model, and transitions on the draw list.

use blockloom_core::ui::UiProp;
use blockloom_core::ui_tree::UiScreen;
use blockloom_core::value::Evaluated;
use blockloom_ui::{Draw, DrawList, Motion, Screen, Viewport};
use serde_json::json;

fn card(transition: f32) -> Screen {
    let screen: UiScreen = serde_json::from_value(json!({
        "nodes": [
            {"name": "card", "widget": {"kind": "Panel"}, "transition": transition,
             "place": {"mode": {"Anchored": {"anchor_min": [0.5, 0.5], "anchor_max": [0.5, 0.5],
                "pivot": [0.5, 0.5], "position": [0., 0.]}}, "size": [100., 60.]},
             "style": {"normal": {"background": "#000000"}}}
        ],
        "animations": {"fade": {"duration": 1.0, "tracks": [
            {"widget": "card", "property": "Opacity",
             "keys": [{"time": 0.0, "value": 1.0}, {"time": 1.0, "value": 0.0}]}
        ]}}
    }))
    .unwrap();
    Screen::new(&screen).unwrap()
}

fn frame(screen: &mut Screen, motion: &mut Motion, dt: f32) -> DrawList {
    let mut interface = screen.lay_out(
        Viewport {
            physical: [960, 720],
            scale_factor: 1.,
        },
        [0.; 4],
    );
    let mut list = screen.draw(&mut interface);
    motion.apply(screen, &mut list, dt);
    list
}

fn own(list: &DrawList) -> Option<([f32; 4], f32)> {
    list.of("card").find_map(|d| match d {
        Draw::Rect { color, at, .. } => Some((*color, at.transform[0])),
        _ => None,
    })
}

#[test]
fn an_animation_writes_its_keys_and_stops_at_the_end() {
    let mut screen = card(0.);
    screen.play_animation("fade");
    screen.play_animation("nothing");
    assert!(screen.animating());
    screen.step_animations(0.25);
    assert!((screen.opacity_of("card") - 0.75).abs() < 1e-4);
    screen.step_animations(1.0);
    assert_eq!(screen.opacity_of("card"), 0.);
    assert!(!screen.animating());
    screen.sample_animation("fade", 0.5);
    assert!((screen.opacity_of("card") - 0.5).abs() < 1e-4);
}

#[test]
fn a_transition_eases_a_new_fill_in() {
    let mut screen = card(1.);
    let mut motion = Motion::default();
    frame(&mut screen, &mut motion, 0.);
    screen.set(
        "card",
        UiProp::Background,
        &Evaluated::Text("#ffffff".into()),
    );
    let list = frame(&mut screen, &mut motion, 0.5);
    let (color, _) = own(&list).unwrap();
    assert!((color[0] - 0.5).abs() < 1e-4, "{color:?}");
    assert!(motion.running());
    let list = frame(&mut screen, &mut motion, 0.6);
    assert_eq!(own(&list).unwrap().0, [1., 1., 1., 1.]);
    assert!(!motion.running());
}

#[test]
fn a_transition_shrinks_a_widget_out_and_grows_it_back() {
    let mut screen = card(1.);
    let mut motion = Motion::default();
    frame(&mut screen, &mut motion, 0.);
    screen.set("card", UiProp::Visible, &Evaluated::Bool(false));
    let list = frame(&mut screen, &mut motion, 0.5);
    assert!((own(&list).unwrap().1 - 0.5).abs() < 1e-4);
    let list = frame(&mut screen, &mut motion, 0.6);
    assert!(own(&list).is_none());
    screen.set("card", UiProp::Visible, &Evaluated::Bool(true));
    let list = frame(&mut screen, &mut motion, 0.5);
    assert!((own(&list).unwrap().1 - 0.5).abs() < 1e-4);
    let list = frame(&mut screen, &mut motion, 0.6);
    assert_eq!(own(&list).unwrap().1, 1.);
}
