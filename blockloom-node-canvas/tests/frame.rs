//! The frame list a host paints: positions follow the viewport, a dragged
//! link shows whether its target takes it, and text hides when zoomed out.
mod common;

use blockloom_node_canvas::paint::{Dot, Tone};
use blockloom_node_canvas::{Canvas, Frame, Side};
use common::*;

const SIZE: (f32, f32) = (1200., 800.);

#[test]
fn cards_and_sockets_land_where_the_pointer_hits_them() {
    let doc = small();
    let mut canvas = Canvas::new(&doc, SIZE);
    for zoom in [0.5, 1., 2.] {
        canvas.viewport.zoom = zoom;
        let frame = Frame::build(&canvas);
        assert_eq!(frame.cards.len(), 4);
        for card in &frame.cards {
            let i = canvas.scene.card(&card.id).unwrap();
            let r = canvas.scene.rects[i];
            assert_eq!(
                (card.rect.0, card.rect.1),
                canvas.viewport.to_screen((r.x, r.y))
            );
            for s in &card.sockets {
                assert!(matches!(
                    hit(&canvas, s.at),
                    Some(blockloom_node_canvas::Hit::Socket(_))
                ));
            }
        }
        let mix = frame.cards.iter().find(|c| c.id == "m1").unwrap();
        assert_eq!(mix.title, "Mix");
        assert_eq!(mix.rows[0].left.as_deref(), Some("x"));
        assert_eq!(mix.rows[0].right.as_deref(), Some("a"));
        assert_eq!(mix.rows[2].right.as_deref(), Some("0.5"));
        let cut = frame.cards.iter().find(|c| c.id == "c1").unwrap();
        assert!(cut.problem);
        assert_eq!(cut.sockets[0].dot, Dot::Needed);
    }
}

#[test]
fn a_dragged_link_shows_whether_its_target_takes_it() {
    let mut doc = small();
    let mut canvas = Canvas::new(&doc, SIZE);
    let from = socket_point(&canvas, "n2", Side::Output, "a");
    canvas.pointer_down(&mut doc, from);
    let fits = socket_point(&canvas, "m1", Side::Input, "x");
    canvas.pointer_move(&doc, fits);
    let frame = Frame::build(&canvas);
    let link = frame.link.as_ref().unwrap();
    assert_eq!(link.tone, Tone::Accept);
    assert_eq!(link.points[0], from);
    assert_eq!(link.points[3], fits);
    let pending = frame.cards.iter().find(|c| c.id == "n2").unwrap();
    assert!(pending.sockets.iter().any(|s| s.dot == Dot::Pending));

    let refuses = socket_point(&canvas, "c1", Side::Input, "m");
    canvas.pointer_move(&doc, refuses);
    let frame = Frame::build(&canvas);
    assert_eq!(frame.link.unwrap().tone, Tone::Refuse);
    let cut = frame.cards.iter().find(|c| c.id == "c1").unwrap();
    assert_eq!(cut.sockets[0].tone, Tone::Refuse);
    canvas.pointer_up(&mut doc, refuses);
    assert!(Frame::build(&canvas).link.is_none());
}

#[test]
fn zoomed_out_cards_draw_without_text() {
    let doc = small();
    let mut canvas = Canvas::new(&doc, SIZE);
    canvas.viewport.zoom = 0.25;
    let frame = Frame::build(&canvas);
    assert!(!frame.text);
    assert!(frame.cards.iter().all(|c| c.rows.is_empty()));
}
