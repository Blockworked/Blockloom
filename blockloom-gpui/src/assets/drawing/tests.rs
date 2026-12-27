use super::{
    document::{Board, Kind, MAX_BRUSH, MAX_SHAPES, Shape, Style, TransformShape},
    edit::{Change, Edit, Tool},
    validate,
};
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};

fn shape(kind: Kind) -> Shape {
    let mut shape = Shape::start(kind, [8., 8.], Style::default());
    if kind != Kind::Brush {
        shape.points[1] = [40., 24.];
    }
    shape
}

fn blank() -> Board {
    Board {
        width: 64,
        height: 48,
        shapes: vec![],
    }
}

#[test]
fn close_reshape_and_export_a_concave_polygon() {
    let mut edit = Edit::new(blank());
    edit.choose(Tool::Draw(Kind::Polygon));
    edit.defaults.stroke = None;
    edit.add_corner([4., 4.], 1., false).unwrap();
    edit.add_corner([60., 4.], 1., false).unwrap();
    assert!(edit.finish_polygon().is_err());
    assert!(!edit.dirty());
    edit.add_corner([38., 17.], 1., false).unwrap();
    edit.history(false);
    assert_eq!(edit.corners.len(), 2);
    for at in [[60., 44.], [4., 44.], [4., 4.]] {
        edit.add_corner(at, 1., false).unwrap();
    }
    assert_eq!(edit.tool, Tool::Reshape);
    assert!(edit.corners.is_empty());
    assert_eq!(edit.undo.len(), 1);
    edit.begin([32., 4.], 1.).unwrap();
    edit.drag_to([32., 28.], 1., false).unwrap();
    edit.finish();
    assert_eq!(edit.undo.len(), 2);
    assert_eq!(edit.selected().unwrap().points.len(), 5);
    edit.begin([60., 44.], 1.).unwrap();
    edit.drag_to([46., 44.], 1., false).unwrap();
    edit.finish();
    assert_eq!(edit.selected().unwrap().points[3], [46., 44.]);
    edit.remove_vertex([32., 28.], 1.).unwrap();
    assert_eq!(edit.selected().unwrap().points.len(), 4);
    edit.history(false);
    let board = &edit.current.board;
    assert_eq!(board.top([32., 8.], 1.), None);
    assert_eq!(board.top([32., 40.], 1.), Some(0));
    assert!(board.sample([32., 8.], None).is_none());
    assert!(board.sample([32., 40.], None).is_some());
    assert!(board.svg(None).unwrap().contains("<polygon points="));
    let (mut source, _) = board.as_ref().clone().export(None).unwrap();
    assert_eq!(source["shapes"][0]["kind"], "polygon");
    assert_eq!(Board::load(Some(source.clone()), None).unwrap().0, **board);
    source["shapes"][0]["points"] = json!([[0, 0], [1, 1]]);
    assert!(validate(&source).is_err());
    source["shapes"][0]["points"] = json!(vec![[0, 0]; 513]);
    assert!(validate(&source).is_err());
}

#[test]
fn moving_a_rectangle_corner_with_reshape_is_reversible() {
    let mut board = blank();
    board.shapes.push(shape(Kind::Rect));
    let mut edit = Edit::new(board);
    edit.select(Some(0));
    edit.choose(Tool::Reshape);
    edit.begin([40., 8.], 1.).unwrap();
    edit.drag_to([46., 13.], 1., false).unwrap();
    edit.finish();
    assert_eq!(edit.selected().unwrap().kind, Kind::Polygon);
    assert_eq!(edit.selected().unwrap().points[1], [46., 13.]);
    edit.history(false);
    assert_eq!(edit.selected().unwrap().kind, Kind::Rect);
    assert!(!edit.dirty());
}

#[test]
fn opens_loom_source_and_rasterizes_each_kind_over_transparency() {
    let source = json!({
        "version":1, "width":64, "height":48,
        "shapes":[
            {"kind":"rect","points":[[20,20],[2,2]],"fill":"#ff0000","stroke":null,"opacity":1,"width":2},
            {"kind":"ellipse","points":[[24,2],[44,22]],"fill":"#00ff00","stroke":null,"opacity":0.5,"width":1},
            {"kind":"line","points":[[4,38],[40,38]],"fill":null,"stroke":"#0000ff","opacity":1,"width":6},
            {"kind":"brush","points":[[56,28]],"fill":null,"stroke":"#ff00ff","opacity":1,"width":8},
            {"kind":"brush","points":[[50,6],[60,14],[52,18]],"fill":null,"stroke":"#007777","opacity":1,"width":6}
        ]
    });
    let (board, base) = Board::load(Some(source), None).unwrap();
    assert!(base.is_none());
    assert_eq!(board.sample([56., 28.], None).as_deref(), Some("#FF00FF"));
    assert!(board.sample([62., 46.], None).is_none());
    let (source, png) = board.clone().export(None).unwrap();
    assert!(source.get("background").is_none());
    assert_eq!(source["shapes"][0]["kind"], "rect");
    assert_eq!(source["shapes"][1]["opacity"], 0.5);
    assert_eq!(source["shapes"][3]["fill"], Value::Null);
    assert_eq!(Board::load(Some(source), None).unwrap().0, board);
    let out = image::load_from_memory(&png).unwrap().into_rgba8();
    assert_eq!(out.dimensions(), (64, 48));
    assert_eq!(out.get_pixel(10, 10).0, [255, 0, 0, 255]);
    assert_eq!(out.get_pixel(34, 12).0, [0, 255, 0, 128]);
    assert_eq!(out.get_pixel(24, 2).0, [0; 4]);
    assert_eq!(out.get_pixel(3, 38).0, [0, 0, 255, 255]);
    assert_eq!(out.get_pixel(56, 28).0, [255, 0, 255, 255]);
    assert_eq!(out.get_pixel(55, 10).0, [0, 119, 119, 255]);
    assert_eq!(out.get_pixel(62, 46).0, [0; 4]);
}

#[test]
fn raster_background_is_preserved_separately_from_editable_overlay() {
    let pixels = RgbaImage::from_pixel(64, 48, Rgba([17, 41, 63, 77]));
    let (mut board, base) = Board::load(None, Some(pixels.clone())).unwrap();
    board.shapes.push(shape(Kind::Ellipse));
    let (source, png) = board.clone().export(base.as_deref()).unwrap();
    let out = image::load_from_memory(&png).unwrap().into_rgba8();
    assert_eq!(out.get_pixel(0, 0), pixels.get_pixel(0, 0));
    assert_eq!(out.get_pixel(24, 16).0, [76, 151, 255, 255]);
    assert!(
        source["background"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    let mut wrong_size = source.clone();
    wrong_size["width"] = 32.into();
    assert!(validate(&wrong_size).is_err());
    let (mut restored, base) = Board::load(Some(source), None).unwrap();
    assert_eq!(restored, board);
    restored.shapes.clear();
    let (_, png) = restored.export(base.as_deref()).unwrap();
    assert_eq!(image::load_from_memory(&png).unwrap().into_rgba8(), pixels);
}

#[test]
fn untrusted_sources_are_bounded_before_rendering() {
    let mut board = blank();
    board.shapes.push(shape(Kind::Brush));
    let (source, _) = board.export(None).unwrap();
    validate(&source).unwrap();
    for (path, value) in [
        ("/version", json!(2)),
        ("/width", json!(0)),
        ("/height", json!(8193)),
        ("/shapes/0/kind", json!("path")),
        ("/shapes/0/points", json!([])),
        ("/shapes/0/points", json!([[0, -65537]])),
        ("/shapes/0/points", json!(vec![[1, 2]; MAX_BRUSH + 1])),
        ("/shapes/0/fill", json!("#fff000")),
        ("/shapes/0/stroke", Value::Null),
        ("/shapes/0/stroke", json!("#zzzzzz")),
        ("/shapes/0/stroke", json!("#+00000")),
        ("/shapes/0/opacity", json!(0)),
        ("/shapes/0/width", json!(257)),
    ] {
        let mut invalid = source.clone();
        *invalid.pointer_mut(path).unwrap() = value;
        assert!(validate(&invalid).is_err(), "Should reject {path}");
    }
    let mut invalid = source;
    invalid["background"] = json!("data:image/png;base64,AAAA");
    assert!(validate(&invalid).is_err());
    assert!(Board::default().resize(8192, 8192).is_err());
}

#[test]
fn select_finds_visible_paint_in_stacking_order() {
    let mut board = blank();
    let mut circle = shape(Kind::Ellipse);
    circle.style.fill = None;
    circle.style.width = 2.;
    board.shapes = vec![shape(Kind::Rect), circle];
    assert_eq!(board.top([24., 16.], 0.), Some(0));
    assert_eq!(board.top([24., 9.], 0.5), Some(1));
    assert_eq!(board.top([9., 9.], 0.), Some(0));
    assert_eq!(board.top([46., 16.], 0.), None);
    board.shapes.push(shape(Kind::Line));
    assert_eq!(board.top([24., 16.], 1.), Some(2));
    board.shapes.push(shape(Kind::Brush));
    assert_eq!(board.top([8., 8.], 0.), Some(3));
}

#[test]
fn move_resize_duplicate_reorder_and_delete_are_separate_history_items() {
    let mut edit = Edit::new(blank());
    edit.choose(Tool::Draw(Kind::Rect));
    edit.begin([4., 4.], 1.).unwrap();
    edit.drag_to([28., 20.], 1., true).unwrap();
    edit.finish();
    assert_eq!(edit.tool, Tool::Select);
    assert_eq!(edit.selected().unwrap().points, [[4., 4.], [28., 28.]]);
    edit.begin([16., 16.], 1.).unwrap();
    edit.drag_to([20., 20.], 1., false).unwrap();
    edit.drag_to([24., 24.], 1., false).unwrap();
    edit.finish();
    assert_eq!(edit.selected().unwrap().points, [[12., 12.], [36., 36.]]);
    edit.begin([36., 36.], 1.).unwrap();
    edit.drag_to([48., 40.], 1., false).unwrap();
    edit.finish();
    assert_eq!(edit.selected().unwrap().points, [[12., 12.], [48., 40.]]);
    edit.duplicate().unwrap();
    assert_eq!(edit.current.selected, Some(1));
    let mut style = edit.style().clone();
    style.fill = Some("#FFFFFF".to_string());
    edit.set_style(style, None);
    edit.reorder(false);
    assert_eq!(edit.current.selected, Some(0));
    assert_eq!(
        edit.current.board.shapes[0].style.fill.as_deref(),
        Some("#FFFFFF")
    );
    edit.remove();
    assert!(edit.selected().is_none());
    assert_eq!(edit.current.board.shapes.len(), 1);
    assert_eq!(edit.undo.len(), 7);
    for _ in 0..7 {
        edit.history(false);
    }
    assert!(!edit.dirty());
    for _ in 0..7 {
        edit.history(true);
    }
    assert_eq!(edit.current.board.shapes.len(), 1);
    assert!(edit.dirty());
}

#[test]
fn brush_gesture_cancel_erase_and_slider_history() {
    let mut edit = Edit::new(blank());
    edit.begin([5., 2.], 1.).unwrap();
    for x in 1..8 {
        edit.drag_to([x as f32 * 5., 12.], 1., false).unwrap();
    }
    edit.finish();
    assert_eq!(edit.undo.len(), 1);
    assert!(edit.selected().is_none());
    edit.begin([50., 12.], 1.).unwrap();
    edit.finish();
    assert_eq!(edit.current.board.shapes[1].points, [[50., 12.]]);
    edit.choose(Tool::Erase);
    edit.begin([50., 12.], 1.).unwrap();
    edit.drag_to([15., 12.], 1., false).unwrap();
    assert!(edit.current.board.shapes.is_empty());
    assert!(edit.cancel_drag());
    assert_eq!(edit.current.board.shapes.len(), 2);
    edit.choose(Tool::Select);
    edit.select(Some(1));
    for width in [8., 9., 10.] {
        let mut style = edit.style().clone();
        style.width = width;
        edit.set_style(style, Some(Change::Width));
    }
    assert_eq!(edit.undo.len(), 3);
    edit.history(false);
    assert_eq!(edit.style().width, 6.);
    edit.nudge([1., 0.]);
    assert!(edit.redo.is_empty());
    assert_eq!(edit.selected().unwrap().points, [[51., 12.]]);
}

#[test]
fn transforms_keep_the_center_and_canvas_rescaling_includes_stroke_width() {
    let mut board = blank();
    board.shapes.push(shape(Kind::Line));
    let mut edit = Edit::new(board);
    edit.select(Some(0));
    edit.transform(TransformShape::FlipX);
    assert_eq!(edit.selected().unwrap().points, [[40., 8.], [8., 24.]]);
    edit.transform(TransformShape::FlipY);
    assert_eq!(edit.selected().unwrap().points, [[40., 24.], [8., 8.]]);
    edit.transform(TransformShape::Rotate);
    assert_eq!(edit.selected().unwrap().points, [[16., 32.], [32., 0.]]);
    edit.resize(128, 96).unwrap();
    assert_eq!(edit.selected().unwrap().points, [[32., 64.], [64., 0.]]);
    assert_eq!(edit.style().width, 12.);
    edit.history(false);
    assert_eq!(edit.current.board.width, 64);
    assert_eq!(edit.style().width, 6.);
}

#[test]
fn empty_gestures_and_limit_failures_do_not_create_history() {
    let mut edit = Edit::new(blank());
    edit.choose(Tool::Draw(Kind::Ellipse));
    edit.begin([4., 4.], 1.).unwrap();
    edit.finish();
    assert!(!edit.dirty());
    assert!(edit.undo.is_empty());
    let mut board = blank();
    board.shapes = vec![shape(Kind::Brush); MAX_SHAPES];
    let mut edit = Edit::new(board);
    edit.select(Some(0));
    assert!(edit.duplicate().is_err());
    assert!(edit.begin([6., 4.], 1.).is_err());
    assert!(!edit.dirty());
    assert!(edit.undo.is_empty());
}

#[test]
fn svg_keeps_layers_in_order_and_embeds_only_the_raster_base() {
    let (mut board, base) = Board::load(None, Some(RgbaImage::new(64, 48))).unwrap();
    let mut rect = shape(Kind::Rect);
    rect.points.reverse();
    rect.style.opacity = 0.5;
    board.shapes = vec![
        rect,
        shape(Kind::Ellipse),
        shape(Kind::Brush),
        shape(Kind::Line),
    ];
    let svg = board.svg(base.as_deref()).unwrap();
    assert!(svg.contains(r#"viewBox="0 0 64 48""#));
    assert!(svg.contains("href=\"data:image/png;base64,"));
    assert!(svg.contains(r#"<rect x="8" y="8" width="32" height="16""#));
    assert!(svg.contains(r#"fill-opacity="0.5" stroke-opacity="0.5""#));
    assert!(svg.contains(r#"<ellipse cx="24" cy="16" rx="16" ry="8""#));
    assert!(svg.contains(r#"<circle cx="8" cy="8" r="3""#));
    assert!(svg.contains("<polyline points=\"8,8 40,24 "));
    assert!(svg.find("<rect ").unwrap() < svg.find("<ellipse ").unwrap());
    assert!(!board.svg(None).unwrap().contains("<image"));
    board.shapes[0].style.fill = Some("red\" onclick=\"".into());
    assert!(board.svg(None).is_err());
}
