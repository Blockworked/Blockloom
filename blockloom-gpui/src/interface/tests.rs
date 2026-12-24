use super::hierarchy::{Action, Flags, selection_edit};
use super::{
    Backend, Deserialize, Tree, UiDocument, UiEdit, UiKind, Value, create, dispatch, duplicate,
    edit_request, fields, json,
};
use blockloom_app::AppHandle;
use fields::Property::*;
use std::{collections::HashSet, env, process::Command, time::Duration};

fn nested_scene() -> UiDocument {
    let mut doc = UiDocument::default();
    doc.apply_edit(&create(&doc, None, UiKind::Canvas)).unwrap();
    doc.apply_edit(&create(&doc, doc.widgets.first(), UiKind::Button))
        .unwrap();
    doc.apply_edit(&create(&doc, None, UiKind::Label)).unwrap();
    doc
}

#[test]
fn hierarchy_search_includes_ancestors_without_changing_fold_or_visibility() {
    let mut doc = nested_scene();
    doc.widgets[1].element.content = "Launch".into();
    let tree = Tree::new(&doc);
    let mut flags = Flags::default();
    flags.folded.insert("canvas1".into());
    flags.hidden.insert("button1".into());
    assert_eq!(flags.visible(&tree, &doc, ""), [0, 2]);
    assert_eq!(flags.visible(&tree, &doc, "aunc"), [0, 1]);
    assert_eq!(flags.visible(&tree, &doc, "button1"), [0, 1]);
    assert!(flags.visible(&tree, &doc, "absent").is_empty());
    assert_eq!(flags.visible(&tree, &doc, ""), [0, 2]);
    flags.unfold("canvas1");
    assert_eq!(flags.visible(&tree, &doc, ""), [0, 1, 2]);
    flags.rename("button1", "start");
    assert!(flags.hidden.contains("start"));
    flags.retain(&tree);
    assert!(flags.hidden.is_empty());
}

#[test]
fn selecting_a_container_and_its_children_edits_each_subtree_once() {
    let doc = nested_scene();
    let tree = Tree::new(&doc);
    let extra = HashSet::from(["canvas1".into(), "label1".into()]);
    let apply = |action| {
        let edit =
            selection_edit(action, &doc, &tree, "button1", &extra, &Flags::default()).unwrap();
        assert!(matches!(&edit, UiEdit::Batch { edits } if edits.len() == 2));
        doc.with_edit(&edit).unwrap()
    };
    let copies = apply(Action::Duplicate);
    assert_eq!(copies.widgets.len(), 6);
    assert_eq!(
        copies
            .widgets
            .iter()
            .filter(|w| w.element.parent == "canvas1-copy")
            .count(),
        1
    );
    let moved = apply(Action::Nudge([1., -2.]));
    assert_eq!(moved.widgets[0].element.offset, [21., 18.]);
    assert_eq!(
        moved.widgets[1].element.offset,
        doc.widgets[1].element.offset
    );
    assert_eq!(moved.widgets[2].element.offset, [33., 66.]);
    assert!(apply(Action::Delete).widgets.is_empty());
    let mut flags = Flags::default();
    flags.locked.insert("label1".into());
    assert!(
        selection_edit(
            Action::Nudge([1., 1.]),
            &doc,
            &tree,
            "button1",
            &extra,
            &flags
        )
        .is_none()
    );
}

#[test]
fn a_container_accepts_children_and_duplicate_preserves_the_subtree() {
    let mut doc = UiDocument::default();
    doc.apply_edit(&create(&doc, None, UiKind::VerticalBox))
        .unwrap();
    doc.apply_edit(&create(&doc, doc.widgets.first(), UiKind::Button))
        .unwrap();
    let tree = Tree::new(&doc);
    assert_eq!(tree.rows[1].depth, 1);
    assert!(tree.free(&doc.widgets[0]));
    assert!(!tree.free(&doc.widgets[1]));
    doc.apply_edit(&duplicate(&doc, &doc.widgets[0], true))
        .unwrap();
    assert!(
        doc.widgets
            .iter()
            .any(|w| w.element.parent == "verticalbox1-copy")
    );
    doc.apply_edit(&UiEdit::Delete {
        id: "verticalbox1".into(),
    })
    .unwrap();
    assert_eq!(doc.widgets.len(), 2);
    assert!(
        doc.widgets
            .iter()
            .all(|w| w.element.id.starts_with("verticalbox1-copy"))
    );
}

#[test]
fn editing_the_background_keeps_hover_and_other_styles() {
    let mut doc = UiDocument::default();
    doc.apply_edit(&create(&doc, None, UiKind::Button)).unwrap();
    doc.widgets[0].style.hover.text_color = Some("#ffeedd".into());
    assert!(Background.edit(&doc.widgets[0], "#gggggg").is_err());
    assert!(X.edit(&doc.widgets[0], "NaN").is_err());
    for raw in ["#33445580", ""] {
        doc.apply_edit(&Background.edit(&doc.widgets[0], raw).unwrap())
            .unwrap();
        let style = &doc.widgets[0].style;
        assert_eq!(style.normal.background.as_deref().unwrap_or(""), raw);
        assert_eq!(style.hover.text_color.as_deref(), Some("#ffeedd"));
    }
}

#[test]
fn a_touch_control_takes_its_actions_and_pressed_look_a_field_at_a_time() {
    use blockloom_core::ui::{UiPropertyEdit, UiTouch, UiTouchControl};
    let mut doc = UiDocument::default();
    doc.apply_edit(&create(&doc, None, UiKind::Image)).unwrap();
    doc.widgets[0].style.normal.radius = Some(9.);
    let id = doc.widgets[0].element.id.clone();
    let touch = UiTouch {
        control: UiTouchControl::Stick,
        touch_only: true,
        ..Default::default()
    };
    let property = UiPropertyEdit::Touch(touch.clone());
    doc.apply_edit(&UiEdit::SetProperty { id, property })
        .unwrap();
    let fields = [
        (TouchAction, "Move"),
        (TouchLeft, " Left "),
        (TouchRight, "Right"),
        (TouchUp, "Up"),
        (TouchDown, "Down"),
        (PressedFill, "#334455"),
        (PressedImage, "assets/down.png"),
    ];
    for (field, text) in fields {
        doc.apply_edit(&field.edit(&doc.widgets[0], text).unwrap())
            .unwrap();
        assert_eq!(field.text(&doc.widgets[0]), text.trim());
    }
    let w = &doc.widgets[0];
    assert_eq!(w.touch.sides(), ["Left", "Right", "Up", "Down"]);
    assert!(w.touch.touch_only && w.touch.control == UiTouchControl::Stick);
    assert_eq!(w.style.normal.radius, Some(9.));
    doc.apply_edit(&PressedImage.edit(&doc.widgets[0], "").unwrap())
        .unwrap();
    assert_eq!(doc.widgets[0].style.pressed.image, None);
}

#[test]
fn changing_one_broadcast_keeps_the_other_events_and_range() {
    let mut doc = UiDocument::default();
    doc.apply_edit(&create(&doc, None, UiKind::Slider)).unwrap();
    for (field, text) in [
        (OnClick, "click"),
        (OnChange, "slide"),
        (Minimum, "-25"),
        (OnClick, ""),
    ] {
        doc.apply_edit(&field.edit(&doc.widgets[0], text).unwrap())
            .unwrap();
    }
    let w = &doc.widgets[0];
    assert_eq!(w.element.range, [-25., 100.]);
    assert_eq!(w.actions.len(), 1);
    assert!(
        matches!(&w.actions[0].run,blockloom_core::ui::UiDo::Broadcast{message} if message=="slide")
    );
}

#[test]
fn scene_interface_round_trips_through_transactions_undo_and_disk() {
    const CHILD: &str = "BLOCKLOOM_GPUI_INTERFACE_TEST";
    if env::var_os(CHILD).is_none() {
        let root = tempfile::tempdir().unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .current_dir(root.path())
            .env(CHILD, "1")
            .env("HOME", root.path())
            .env("BLOCKLOOM_DATA_DIR", root.path().join("data"))
            .status()
            .unwrap();
        assert!(status.success());
        assert!(root.path().join("projects/Hud/project.blockloom").is_file());
        return;
    }
    let root = env::current_dir().unwrap();
    assert_eq!(
        blockloom_core::project::data_dir(),
        root.join("data/blockloom")
    );
    let backend = Backend::start(AppHandle::new(|_| {}));
    backend.save_when_idle(Duration::from_secs(30));
    let state = || {
        serde_json::from_str::<Value>(&backend.frontend_state().unwrap()).unwrap()["full"].clone()
    };
    let document = || {
        blockloom_core::ui_tree::UiScreen::deserialize(&state()["project"]["world"]["interface"])
            .unwrap()
            .lower()
            .unwrap()
    };
    backend
        .dispatch(
            "create_project",
            json!({"name":"Hud","mode":"TwoD","location":root.join("projects")}),
        )
        .unwrap();
    let send = |edit: UiEdit| dispatch(&backend, edit_request(&state(), &edit));
    send(create(&UiDocument::default(), None, UiKind::Label)).unwrap();
    let doc = document();
    let w = &doc.widgets[0];
    assert!(send(Width.edit(w, "-1").unwrap()).is_err());
    send(Content.edit(w, "Coins").unwrap()).unwrap();
    // Save advances the on-disk revision without changing the edited document.
    let before = state();
    let change = edit_request(&before, &X.edit(w, "112").unwrap());
    backend.dispatch("save_project", json!({})).unwrap();
    assert_ne!(before["sync"]["revision"], state()["sync"]["revision"]);
    dispatch(&backend, change.clone()).unwrap();
    assert!(dispatch(&backend, change).is_err());
    send(Width.edit(&document().widgets[0], "220").unwrap()).unwrap();
    send(UiEdit::Delete {
        id: w.element.id.clone(),
    })
    .unwrap();
    backend.dispatch("undo", json!({})).unwrap();
    assert_eq!(document().widgets[0].element.content, "Coins");
    send(create(&document(), None, UiKind::Button)).unwrap();
    let doc = document();
    send(
        selection_edit(
            Action::Duplicate,
            &doc,
            &Tree::new(&doc),
            "label1",
            &HashSet::from(["button1".into()]),
            &Flags::default(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(document().widgets.len(), 4);
    backend.dispatch("undo", json!({})).unwrap();
    assert_eq!(document().widgets.len(), 2);
    backend.dispatch("redo", json!({})).unwrap();
    assert_eq!(document().widgets.len(), 4);
    backend.dispatch("close_project", json!({})).unwrap();
    backend
        .dispatch("open_project", json!({"path":root.join("projects/Hud")}))
        .unwrap();
    let saved = document();
    assert_eq!(saved.widgets.len(), 4);
    let e = &saved.widgets[0].element;
    assert_eq!(e.content, "Coins");
    assert_eq!(e.offset, [112., 20.]);
    assert_eq!(e.size, [220., 40.]);
    use blockloom_core::ui::{UiAnimation, UiEase, UiKey, UiKeyValue, UiProp, UiTrack};
    let animation = UiAnimation {
        duration: 2.,
        looping: true,
        tracks: vec![UiTrack {
            widget: "label1".into(),
            property: UiProp::Opacity,
            keys: vec![UiKey {
                time: 0.,
                value: UiKeyValue::Number(0.5),
                ease: UiEase::EaseInOut,
            }],
        }],
    };
    send(UiEdit::SetAnimation {
        name: "Pulse".into(),
        animation: Some(animation.clone()),
    })
    .unwrap();
    let path = backend
        .dispatch("save_interface_asset", json!({"name":"hud.json"}))
        .unwrap();
    assert_eq!(path, "assets/ui/hud.json");
    let entries = backend
        .dispatch("list_assets", json!({"path":"assets/ui"}))
        .unwrap();
    assert_eq!(entries[0]["path"], path);
    send(UiEdit::SetAnimation {
        name: "Pulse".into(),
        animation: None,
    })
    .unwrap();
    assert!(document().animations.is_empty());
    backend
        .dispatch("load_interface_asset", json!({"path":path}))
        .unwrap();
    assert_eq!(document().animations["Pulse"], animation);
    backend.dispatch("undo", json!({})).unwrap();
    assert!(document().animations.is_empty());
    backend.dispatch("redo", json!({})).unwrap();
    assert_eq!(document().animations["Pulse"], animation);
    // A completed rotated gesture is one resize transaction for both axes
    // and the adjusted anchor, regardless of how many pointer moves preceded it.
    let widget = document().widgets.remove(0);
    let id = widget.element.id;
    let mut fx = widget.fx;
    fx.rotation = 90.;
    send(UiEdit::SetProperty {
        id: id.clone(),
        property: blockloom_core::ui::UiPropertyEdit::Fx(fx),
    })
    .unwrap();
    let original = document();
    send(UiEdit::Resize {
        id,
        offset: [87., 35.],
        size: [260., 50.],
    })
    .unwrap();
    let resized = document();
    assert_eq!(resized.widgets[0].element.size, [260., 50.]);
    backend.dispatch("undo", json!({})).unwrap();
    assert_eq!(document(), original);
    backend.dispatch("redo", json!({})).unwrap();
    assert_eq!(document(), resized);
    backend.shutdown();
}
