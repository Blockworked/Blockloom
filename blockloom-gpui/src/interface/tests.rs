use super::{
    Backend, Deserialize, Tree, UiDocument, UiEdit, UiKind, Value, create, dispatch, duplicate,
    edit_request, fields, json,
};
use blockloom_app::AppHandle;
use fields::Property::*;
use std::{env, process::Command, time::Duration};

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
    let document = || UiDocument::deserialize(&state()["project"]["world"]["interface"]).unwrap();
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
    backend.dispatch("close_project", json!({})).unwrap();
    backend
        .dispatch("open_project", json!({"path":root.join("projects/Hud")}))
        .unwrap();
    let saved = document();
    let e = &saved.widgets[0].element;
    assert_eq!(e.content, "Coins");
    assert_eq!(e.offset, [112., 20.]);
    assert_eq!(e.size, [220., 40.]);
    backend.shutdown();
}
