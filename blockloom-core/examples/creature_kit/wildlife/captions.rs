//! Text cue on the same broadcasts as the crest. No timer on the listener.
use super::*;
use blockloom_core::{
    ui::{UiAnchor, UiDocument, UiKind, UiLayout, UiLength, UiProp, UiRole, UiWidget},
    ui_tree::UiScreen,
    value::Value,
};

pub(super) fn attach(game: &mut Project, rig: &Rig, original: bool) {
    let guide = if original {
        "Space   Hide the key"
    } else {
        "M   Move key      B   Raise sill      Space   Hide key"
    };
    let mut bar = UiWidget::default();
    bar.element.id = "field-guide".into();
    bar.element.kind = UiKind::Panel;
    bar.element.anchor = UiAnchor::BottomLeft;
    bar.element.offset = [16., -16.];
    bar.style.normal.background = Some("#102636".into());
    bar.style.normal.radius = Some(7.);
    bar.layout = Some(UiLayout {
        width: UiLength::Percent(94.),
        max_size: [if original { 252. } else { 490. }, 0.],
        padding: [12., 8., 12., 8.],
        ..Default::default()
    });
    let mut caption = UiWidget::default();
    caption.element.parent = bar.element.id.clone();
    caption.element.id = "observation".into();
    caption.element.kind = UiKind::Label;
    caption.element.content = guide.into();
    caption.style.normal.text_color = Some("#fff5d2".into());
    caption.style.normal.text_size = Some(15.);
    caption.access.role = Some(UiRole::Status);
    let mut doc = UiDocument::default();
    doc.widgets.extend([bar, caption]);
    game.world.interface = UiScreen::from_document(&doc);
    let observer = game.actor_mut(&rig.roles["eye"].actor).unwrap();
    for (message, text) in [
        ("Keywing call", "Keywing calling"),
        ("Call ends", "Call ended"),
    ] {
        play::strand(
            observer,
            vec![
                K::WhenMessage {
                    name: message.into(),
                },
                K::SetUiProp {
                    prop: UiProp::Text,
                    element: Value::text("observation"),
                    value: Value::text(text),
                },
            ],
        );
    }
}
