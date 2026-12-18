//! Study 091's timing bar: a 1,000-widget screen lays out in a millisecond
//! and one changed label in a tenth of one. Run with `--release --ignored`.
//! The gate tree is `ui_framework/scale_tests.rs`'s (absolute chains eight
//! deep) with a word in every widget; `menus` is a wrapping stress case.

use blockloom_core::ui::{UiAnchor, UiKind};
use blockloom_ui::{Frame, Interface, Viewport, Widget};
use std::time::Instant;

/// `scale_tests::tree(n, 8)`, each widget a label so a relayout has words.
fn chains(n: usize) -> Vec<Widget> {
    (0..n)
        .map(|i| Widget {
            id: format!("w{i}"),
            parent: if i.is_multiple_of(8) {
                String::new()
            } else {
                format!("w{}", i - 1)
            },
            kind: UiKind::Label,
            layout: Some(blockloom_core::ui::UiLayout {
                absolute: true,
                ..Default::default()
            }),
            text: format!("Label {i}"),
            ..Widget::default()
        })
        .collect()
}

/// `n` widgets: menus of a title, buttons and labels, side by side.
fn screen(n: usize) -> Vec<Widget> {
    let mut widgets = Vec::with_capacity(n);
    let mut menu = 0;
    while widgets.len() < n {
        let id = format!("menu{menu}");
        widgets.push(Widget {
            id: id.clone(),
            kind: UiKind::Panel,
            anchor: UiAnchor::TopLeft,
            offset: [(menu % 10) as f32 * 120., (menu / 10) as f32 * 40.],
            size: [110., 0.],
            text: format!("Menu {menu}"),
            ..Widget::default()
        });
        for i in 0..9usize {
            if widgets.len() >= n {
                break;
            }
            widgets.push(Widget {
                id: format!("{id}/{i}"),
                parent: id.clone(),
                kind: if i.is_multiple_of(2) {
                    UiKind::Button
                } else {
                    UiKind::Label
                },
                text: format!("Item {i} of menu {menu}"),
                ..Widget::default()
            });
        }
        menu += 1;
    }
    widgets
}

fn viewport() -> Viewport {
    Viewport {
        physical: [1920, 1080],
        scale_factor: 1.,
    }
}

/// Best full layout, best one-label relayout, best placement (rounding and
/// transforms for every widget, which a painter needs each frame it draws).
fn time(tree: fn(usize) -> Vec<Widget>, n: usize, label: &str) -> (f64, f64, f64) {
    let mut interface = Interface::new(tree(n), Frame::default(), viewport());
    interface.compute();
    // Best of a few, so a cold cache or a busy core doesn't decide it.
    let mut full = f64::INFINITY;
    let mut relayout = f64::INFINITY;
    let mut place = f64::INFINITY;
    for round in 0..20 {
        let mut fresh = Interface::new(tree(n), Frame::default(), viewport());
        let start = Instant::now();
        fresh.compute();
        full = full.min(start.elapsed().as_secs_f64() * 1000.);
        let start = Instant::now();
        interface.set_text(label, &format!("Score {round}"));
        interface.compute();
        relayout = relayout.min(start.elapsed().as_secs_f64() * 1000.);
        let start = Instant::now();
        std::hint::black_box(interface.placed());
        place = place.min(start.elapsed().as_secs_f64() * 1000.);
    }
    (full, relayout, place)
}

#[test]
fn a_screen_lays_out_and_a_label_relays_out() {
    let mut interface = Interface::new(screen(100), Frame::default(), viewport());
    interface.compute();
    let before = interface.placed();
    assert!(before.iter().all(|p| p.visible), "{before:?}");
    interface.set_text("menu0/1", "A label much longer than the menu is wide");
    interface.compute();
    let after = interface.placed();
    let label = after.iter().find(|p| p.id == "menu0/1").unwrap();
    assert!(label.lines.unwrap() > 1, "{label:?}");
}

#[test]
#[ignore]
fn timing() {
    for n in [1_000, 10_000] {
        for (name, tree, label) in [
            ("chains", chains as fn(usize) -> Vec<Widget>, "w1"),
            ("menus", screen, "menu0/1"),
        ] {
            let (full, relayout, place) = time(tree, n, label);
            println!(
                "{name}, {n} widgets: full layout {full:.3} ms, one-label relayout {relayout:.4} ms, placement {place:.3} ms"
            );
        }
    }
    let (full, relayout, _) = time(chains, 1_000, "w1");
    assert!(full <= 1. && relayout <= 0.1, "{full} {relayout}");
}
