use super::{Document, Target, nodes, preview::Job};
use blockloom_core::simulation::{Graph, Op, Preset};
use blockloom_node_canvas::{Canvas, CanvasDocument, CanvasEdit, Endpoint};
use serde_json::json;

fn board(preset: Preset) -> (Document, Canvas) {
    let doc = Document::new(Graph::preset(preset));
    let canvas = Canvas::new(&doc, (800., 500.));
    (doc, canvas)
}

fn connect(from: (&str, &str), to: (&str, &str)) -> CanvasEdit {
    CanvasEdit::Connect {
        from: Endpoint::new(from.0, from.1),
        to: Endpoint::new(to.0, to.1),
    }
}

#[test]
fn fit_shows_the_whole_feedback_path_above_the_cards() {
    for preset in [Preset::Fireflies, Preset::Ink] {
        let (_, canvas) = board(preset);
        let feedback = canvas.scene.wires.iter().find(|w| w.feedback).unwrap();
        let curves: Vec<_> = feedback.segments().collect();
        assert_eq!(curves.len(), 3);
        assert_eq!(curves[0][0], feedback.from);
        assert_eq!(curves[0][3], curves[1][0]);
        assert_eq!(curves[1][3], curves[2][0]);
        assert_eq!(curves[2][3], feedback.to);
        assert!(
            canvas
                .scene
                .rects
                .iter()
                .all(|card| curves[1][0].1 < card.y)
        );
        for p in curves.into_iter().flatten() {
            let (x, y) = canvas.viewport.to_screen(p);
            assert!((0.0..800.0).contains(&x) && (0.0..500.0).contains(&y));
        }
        let frame = blockloom_node_canvas::Frame::build(&canvas);
        assert_eq!(frame.wires.len(), canvas.view.links.len() + 2);
    }
}

#[test]
fn only_a_delay_can_close_a_loop_and_undo_never_reuses_a_revision() {
    let (mut doc, mut canvas) = board(Preset::Fireflies);
    canvas.add(&mut doc, "drift", (490., 20.)).unwrap();
    let added = canvas.selected.clone().unwrap();
    assert_eq!(doc.graph.output.to_string(), added);
    assert_eq!(doc.node(&added).unwrap().inputs, [2]);
    let feedback = connect((&added, "Points"), ("1", "Next"));
    doc.preview(&feedback).unwrap();
    canvas
        .apply(&mut doc, feedback, Some(added.clone()))
        .unwrap();
    doc.graph.compile().unwrap();
    let valid = doc.graph.clone();
    let revision = doc.revision;
    let cycle = connect((&added, "Points"), ("2", "In"));
    assert!(doc.preview(&cycle).is_err());
    assert!(canvas.apply(&mut doc, cycle, None).is_err());
    assert_eq!(doc.graph, valid);
    assert_eq!(doc.revision, revision);

    canvas
        .disconnect(&mut doc, &Endpoint::new("1", "Next"))
        .unwrap();
    assert_eq!(canvas.view.problems[0].port.as_deref(), Some("Next"));
    assert!(doc.graph.compile().is_err());
    assert!(canvas.undo(&mut doc));
    assert_eq!(doc.graph, valid);
    assert!(doc.revision > revision + 1);
    assert!(canvas.redo(&mut doc));
    assert!(doc.graph.compile().is_err());
    assert!(canvas.undo(&mut doc));

    canvas.add(&mut doc, "terrain", (760., 90.)).unwrap();
    assert!(!canvas.redo(&mut doc));
    let grid = canvas.selected.clone().unwrap();
    let wrong = connect((&grid, "Grid"), ("2", "In"));
    assert!(doc.preview(&wrong).is_err());
    assert!(canvas.apply(&mut doc, wrong, None).is_err());
    canvas.remove_selected(&mut doc).unwrap();
    assert_eq!(valid, doc.graph);
}

#[test]
fn blend_requires_matching_grid_sizes_and_two_explicit_sources() {
    let (mut doc, mut canvas) = board(Preset::Ink);
    let at = doc.placement(Op::Blend { weight: 50 }, Some("2"), (0., 0.));
    assert_eq!(at, (742., 56.));
    canvas.add(&mut doc, "blend", at).unwrap();
    let blend = canvas.selected.clone().unwrap();
    assert_eq!(canvas.view.problems[0].port.as_deref(), Some("B"));
    assert!(doc.graph.compile().is_err());
    let at = doc.placement(
        Op::Terrain {
            width: 96,
            height: 54,
            seed: 42,
        },
        Some(&blend),
        (0., 0.),
    );
    assert_eq!(at, (492., 206.));
    canvas.add(&mut doc, "terrain", at).unwrap();
    let terrain = canvas.selected.clone().unwrap();
    canvas
        .apply(
            &mut doc,
            connect((&terrain, "Grid"), (&blend, "B")),
            Some(terrain.clone()),
        )
        .unwrap();
    assert_eq!(doc.graph.output.to_string(), blend);
    assert_eq!(doc.graph.compile().unwrap().readbacks.len(), 2);
    canvas
        .set_param(&mut doc, &terrain, "Width", json!(128))
        .unwrap();
    assert!(!canvas.view.problems.is_empty());
    assert!(doc.graph.compile().is_err());
    assert!(canvas.undo(&mut doc));
    assert!(canvas.view.problems.is_empty());
    canvas
        .set_param(&mut doc, &blend, "Weight", json!(90))
        .unwrap();
    assert_eq!(doc.node(&blend).unwrap().op, Op::Blend { weight: 90 });
    assert!(
        canvas
            .set_param(&mut doc, &blend, "Weight", json!(90.5))
            .is_err()
    );
    assert!(
        canvas
            .set_param(&mut doc, &blend, "Weight", json!(101))
            .is_err()
    );
    doc.graph.compile().unwrap();
}

#[test]
fn catalog_and_fields_match_the_closed_node_definitions() {
    let (doc, _) = board(Preset::Fireflies);
    for schema in doc.catalog() {
        schema.check_definition().unwrap();
    }
    for (_, mut op) in nodes::catalog() {
        assert_eq!(nodes::inputs(op).len(), op.arity());
        for field in nodes::params(op) {
            assert_eq!(field.parse(&field.value.to_string()).unwrap(), field.value);
            for text in ["", "abc", "0.5", "4294967296"] {
                assert!(field.parse(text).is_err());
            }
            nodes::set(&mut op, field.name, field.value).unwrap();
            assert!(nodes::set(&mut op, field.name, i64::MAX).is_err());
        }
    }
}

#[test]
fn previews_start_from_seed_and_advance_the_checked_plan() {
    for preset in [Preset::Fireflies, Preset::Ink, Preset::Islands] {
        let start = Job::Check(Graph::preset(preset)).run().unwrap();
        assert_eq!(start.image.as_bytes(0).unwrap().len(), 320 * 180 * 4);
        assert_eq!(start.frame.next.tick(), 1);
        assert_eq!(start.frame.output.len(), start.plan.shape.words() as usize);
        if start.plan.has_delay() {
            let next = Job::Advance(start.plan.clone(), start.frame.next.clone(), 10)
                .run()
                .unwrap();
            assert_eq!(next.frame.next.tick(), 11);
            assert_ne!(next.frame.output, start.frame.output);
            let reset = Job::Advance(start.plan.clone(), start.plan.initial(), 0)
                .run()
                .unwrap();
            assert_eq!(reset.frame, start.frame);
        } else {
            assert_eq!(preset, Preset::Islands);
        }
    }
}

#[test]
fn editor_applies_one_undoable_edit_and_rejects_a_stale_dialog() {
    const CHILD: &str = "BLOCKLOOM_SIMULATION_EDIT_TEST";
    let Some(root) = std::env::var_os(CHILD) else {
        let folder = tempfile::tempdir().unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, folder.path())
            .env("HOME", folder.path())
            .env("BLOCKLOOM_DATA_DIR", folder.path())
            .status()
            .unwrap();
        assert!(result.success());
        return;
    };
    let backend = blockloom_app::Backend::start(blockloom_app::AppHandle::new(|_| {}));
    backend
        .dispatch(
            "create_project",
            json!({"location":std::path::Path::new(&root), "name":"Simulation", "mode":"TwoD"}),
        )
        .unwrap();
    let target = || {
        let message = serde_json::from_str(&backend.frontend_state().unwrap()).unwrap();
        let crate::updates::Message::Full(state) = message else {
            panic!("Missing full state")
        };
        Target::read(&state).unwrap()
    };
    let apply = |target: &Target, graph| {
        let token = crate::scene_tools::request_id();
        let (name, mut args) = target.edit(graph, token);
        assert_eq!(
            args.as_object_mut().unwrap().remove("_scene_tool"),
            Some(json!(token))
        );
        crate::scene_tools::dispatch(&backend, name, args)
    };
    let original = target();
    assert!(original.original.is_none() && !original.three);
    assert!(!original.draft().gpu);
    let graph = Graph::preset(Preset::Ink);
    apply(&original, Some(&graph)).unwrap();
    assert_eq!(target().draft(), graph);
    assert!(apply(&original, None).is_err());
    assert_eq!(target().original.as_ref(), Some(&graph));
    backend.dispatch("undo", json!({})).unwrap();
    assert!(target().original.is_none());
    backend.dispatch("redo", json!({})).unwrap();
    assert_eq!(target().original.as_ref(), Some(&graph));
    backend.dispatch("save_project", json!({})).unwrap();
    backend.dispatch("close_project", json!({})).unwrap();
    backend
        .dispatch("open_project", json!({"path":original.path}))
        .unwrap();
    assert_eq!(target().original.as_ref(), Some(&graph));
    apply(&target(), None).unwrap();
    assert!(target().original.is_none());
    backend.dispatch("undo", json!({})).unwrap();
    assert_eq!(target().original, Some(graph));
}

#[test]
fn simulation_preview_inspects_a_cell_or_the_closest_stable_particle_slot() {
    let ink = Job::Check(Graph::preset(Preset::Ink)).run().unwrap();
    let last = ink.frame.output.len() - 1;
    assert_eq!(ink.pick(1., 1.), Some(last));
    assert_eq!(ink.pick(0., 0.), Some(0));
    assert_eq!(ink.pick(f32::NAN, 0.), None);
    assert!(ink.inspect(last + 1).is_none());
    let ([x, y], label) = ink.inspect(last).unwrap();
    assert_eq!(ink.pick(x, y), Some(last));
    assert_eq!(label, format!("Cell (95, 53) = {}", ink.frame.output[last]));

    let particles = Job::Check(Graph::preset(Preset::Fireflies)).run().unwrap();
    let ([x, y], label) = particles.inspect(18).unwrap();
    assert_eq!(particles.pick(x, y), Some(18));
    let moved = Job::Advance(particles.plan, particles.frame.next, 10)
        .run()
        .unwrap();
    let (_, next) = moved.inspect(18).unwrap();
    assert_ne!(label, next);
    assert!(next.starts_with("Point 18 at "));
}
