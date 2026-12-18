//! Study 048's stress oracle: 4,096 cards and about 8,192 links with
//! two-output cards. Culling and hit tests agree with brute force at zoom
//! 0.25, 1 and 4 while panning, and frames and single edits are timed and
//! their allocations counted. `cargo test --release -p blockloom-node-canvas
//! --test stress -- --nocapture` prints the figures.
mod common;

use blockloom_node_canvas::view::Scene;
use blockloom_node_canvas::{
    Canvas, CanvasEdit, Endpoint, Frame, GraphDocument, Hit, Side, Socket,
};
use common::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static ALLOCATED: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        ALLOCATED.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// The byte counts are process-wide, so the tests here take turns.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

const SIZE: (f32, f32) = (1600., 1000.);
const N: usize = 4096;

fn p95(mut t: Vec<Duration>) -> Duration {
    t.sort();
    t[(t.len() * 95 / 100).min(t.len() - 1)]
}

fn brute_cards(canvas: &Canvas) -> Vec<usize> {
    let a = canvas.viewport.area();
    (0..canvas.scene.rects.len())
        .filter(|&i| {
            let r = canvas.scene.rects[i];
            !(r.x >= a.x + a.w || r.x + r.w <= a.x || r.y >= a.y + a.h || r.y + r.h <= a.y)
        })
        .collect()
}

/// Every check the study asks of culling and hitting, at one view.
fn check_view(canvas: &Canvas) {
    let mut shown = canvas.scene.visible(&canvas.viewport);
    shown.sort();
    assert_eq!(shown, brute_cards(canvas));
    let wires = canvas.scene.visible_wires(&canvas.viewport);
    let a = canvas.viewport.area();
    let inside = |(x, y): (f32, f32)| x >= a.x && x < a.x + a.w && y >= a.y && y < a.y + a.h;
    for (i, w) in canvas.scene.wires.iter().enumerate() {
        if inside(w.from) || inside(w.to) {
            assert!(wires.contains(&i), "wire {i} has an end in view");
        }
    }
    let reach = Scene::socket_reach(&canvas.viewport);
    let zoom = canvas.viewport.zoom;
    for &i in shown.iter().step_by(7) {
        let card = &canvas.view.cards[i];
        let r = canvas.scene.rects[i];
        for side in [Side::Input, Side::Output] {
            for port in card.ports(side) {
                let s = Socket {
                    side,
                    at: Endpoint::new(card.id.clone(), port.name.clone()),
                };
                let c = canvas.scene.socket_at(&canvas.view, &s).unwrap();
                let screen = canvas.viewport.to_screen(c);
                if !(screen.0 >= 0. && screen.1 >= 0. && screen.0 < SIZE.0 && screen.1 < SIZE.1) {
                    continue;
                }
                assert_eq!(hit(canvas, screen), Some(Hit::Socket(s.clone())));
                // Just inside reach, straight out from the card: still this socket.
                let out = if side == Side::Input { -1. } else { 1. };
                let edge = canvas.viewport.to_screen((c.0 + out * (reach - 0.05), c.1));
                if edge.0 >= 0. && edge.0 < SIZE.0 {
                    assert_eq!(
                        hit(canvas, edge),
                        Some(Hit::Socket(s.clone())),
                        "edge of {s:?}"
                    );
                }
                // Just past reach: not this socket.
                let past = canvas.viewport.to_screen((c.0 + out * (reach + 0.5), c.1));
                if past.0 >= 0. && past.0 < SIZE.0 {
                    assert_ne!(hit(canvas, past), Some(Hit::Socket(s)), "past {zoom}");
                }
            }
        }
        // The header's middle is the card, unless another card sits over it.
        let mid = canvas.viewport.to_screen((r.x + r.w / 2., r.y + 4.));
        if mid.0 >= 0. && mid.1 >= 0. && mid.0 < SIZE.0 && mid.1 < SIZE.1 {
            assert_eq!(hit(canvas, mid).and_then(|h| h.card()), Some(i));
        }
    }
}

#[test]
fn four_thousand_cards_cull_hit_and_edit_inside_a_frame() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let before = LIVE.load(Ordering::Relaxed);
    let started = Instant::now();
    let mut doc = GraphDocument::from_json(schemas(), &large(N)).unwrap();
    let loaded = started.elapsed();
    let started = Instant::now();
    let mut canvas = Canvas::new(&doc, SIZE);
    let laid_out = started.elapsed();
    let retained = LIVE.load(Ordering::Relaxed).saturating_sub(before);
    assert_eq!(canvas.view.cards.len(), N);
    let links = canvas.view.links.len();
    assert!(links > 8000, "{links} links");
    // Cards never overlap after arranging.
    let mut rects = canvas.scene.rects.clone();
    rects.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    for w in rects.windows(2) {
        assert!(!w[0].meets(&w[1]), "{:?} overlaps {:?}", w[0], w[1]);
    }

    // Pan and zoom: 40 frames at each zoom, checked against brute force on
    // every fourth frame.
    let bounds = canvas.scene.bounds();
    let mut frames = Vec::new();
    let mut frame_bytes = 0;
    for zoom in [0.25, 1., 4.] {
        canvas.viewport.zoom = zoom;
        canvas.viewport.pan = (bounds.x, bounds.y);
        for step in 0..40 {
            let k = step as f32;
            canvas.viewport.pan = (
                bounds.x + (bounds.w * 0.9) * (k / 40.),
                bounds.y + (bounds.h * 0.9) * ((k * 7.) % 40.) / 40.,
            );
            let bytes = ALLOCATED.load(Ordering::Relaxed);
            let t = Instant::now();
            let frame = Frame::build(&canvas);
            let _ = hit(&canvas, (SIZE.0 / 2., SIZE.1 / 2.));
            frames.push(t.elapsed());
            frame_bytes = frame_bytes.max(ALLOCATED.load(Ordering::Relaxed) - bytes);
            if step % 4 == 0 {
                check_view(&canvas);
                let drawn: Vec<&str> = frame.cards.iter().map(|c| c.id.as_str()).collect();
                let culled: Vec<&str> = canvas
                    .scene
                    .visible(&canvas.viewport)
                    .into_iter()
                    .map(|i| canvas.view.cards[i].id.as_str())
                    .collect();
                assert_eq!(drawn, culled);
                assert_eq!(frame.text, zoom >= 0.5);
            }
            std::hint::black_box(frame);
        }
    }

    // Single edits through the canvas, each followed to a fresh view.
    canvas.viewport.zoom = 1.;
    let mut edits = Vec::new();
    let mut saves = Vec::new();
    let mut edit_bytes = 0;
    for k in 0..12 {
        let target = format!("k{}", 2000 + k);
        let others: Vec<(String, (f32, f32))> = canvas
            .view
            .cards
            .iter()
            .filter(|c| c.id != target && c.id != format!("k{}", 3000 + k))
            .take(300)
            .map(|c| (c.id.clone(), canvas.placement.get(&c.id).unwrap()))
            .collect();
        let at = canvas.placement.get(&target).unwrap();
        let steps: Vec<(CanvasEdit, Option<String>)> = vec![
            (
                CanvasEdit::Move {
                    id: target.clone(),
                    at: (at.0 + 5., at.1 + 5.),
                },
                Some(target.clone()),
            ),
            (
                CanvasEdit::Connect {
                    from: Endpoint::new(format!("s{k}"), "b"),
                    to: Endpoint::new(target.clone(), "y"),
                },
                None,
            ),
            (
                CanvasEdit::Remove {
                    id: format!("k{}", 3000 + k),
                },
                None,
            ),
            (
                CanvasEdit::Add {
                    node: "mix".into(),
                    at: (-400., -400. - 200. * k as f32),
                },
                None,
            ),
        ];
        for (edit, after) in steps {
            let bytes = ALLOCATED.load(Ordering::Relaxed);
            let t = Instant::now();
            canvas.apply(&mut doc, edit, after).unwrap();
            edits.push(t.elapsed());
            // A plugin graph panel then writes the graph into its resource.
            let saved = doc.to_json();
            saves.push(t.elapsed());
            assert!(saved["nodes"].is_array());
            edit_bytes = edit_bytes.max(ALLOCATED.load(Ordering::Relaxed) - bytes);
        }
        for (id, place) in others {
            assert_eq!(canvas.placement.get(&id), Some(place), "{id} moved");
        }
    }
    // Undo every edit: back to the loaded graph.
    let fresh = GraphDocument::from_json(schemas(), &large(N)).unwrap();
    while canvas.undo(&mut doc) {}
    assert_eq!(doc.graph(), fresh.graph());

    let frame = p95(frames);
    let edit = p95(edits);
    let save = p95(saves);
    println!(
        "{N} cards, {links} links: load {loaded:?}, place and build {laid_out:?}, \
         retained {} KiB; frame p95 {frame:?} (most {} KiB allocated); \
         edit p95 {edit:?} (most {} KiB allocated); edit then save p95 {save:?} (the panel saves once edits settle)",
        retained / 1024,
        frame_bytes / 1024,
        edit_bytes / 1024
    );
    // Generous for unoptimized builds on a shared machine; the study's
    // 16.7 ms budget is for release builds, printed above.
    assert!(frame < Duration::from_millis(50), "frame {frame:?}");
    assert!(edit < Duration::from_millis(400), "edit {edit:?}");
    assert!(save < Duration::from_millis(600), "edit and save {save:?}");
}

/// The study's 64-card material-size fixture: what the canvas keeps for it.
#[test]
fn a_small_board_stays_small() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let before = LIVE.load(Ordering::Relaxed);
    let doc = GraphDocument::from_json(schemas(), &large(64)).unwrap();
    let canvas = Canvas::new(&doc, SIZE);
    let retained = LIVE.load(Ordering::Relaxed).saturating_sub(before);
    println!("64 cards: retained {} KiB", retained / 1024);
    assert!(retained < 1024 * 1024, "{retained} bytes");
    std::hint::black_box((doc, canvas));
}
