//! A managed project is created by the editor selected here.
use super::{Job, Launcher, Screen, actions, editor_name, frame, heading, rows, text};
use blockstitch_gpui::controls::{ControlEvent, EditAction, StitchControl};
use blockstitch_view::controls::{Control, Field};
use gpui::{prelude::*, *};

pub(super) struct Draft {
    name: Entity<StitchControl>,
    location: Entity<StitchControl>,
    three_d: bool,
    physics: bool,
    installation: String,
}

impl Launcher {
    fn editor_ready(&self, draft: &Draft) -> bool {
        rows(&self.hub.data["editors"])
            .iter()
            .any(|e| e["status"] == "ready" && e["id"] == draft.installation)
    }

    fn draft_field(
        &self,
        label: &'static str,
        value: &str,
        width: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let input = cx.new(|cx| {
            let mut input = StitchControl::new(
                Control::Field(Field {
                    text: value.into(),
                    placeholder_text: label.into(),
                    enabled: true,
                    ..Default::default()
                }),
                self.kit.clone(),
                window,
                cx,
            );
            input.size = Some((width, 34.));
            input.set_accessible_name(Some(label.into()), cx);
            input
        });
        cx.subscribe(&input, |this, _, event: &ControlEvent, cx| match event {
            ControlEvent::Edited(_) => cx.notify(),
            ControlEvent::Accepted => this.create_managed_project(cx),
            _ => {}
        })
        .detach();
        input
    }

    fn create_managed_project(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.hub.creation.as_ref() else {
            return;
        };
        let name = draft.name.read(cx).text().unwrap_or_default();
        if name.trim().is_empty() || !self.editor_ready(draft) {
            return;
        }
        let job = Job::Create {
            name,
            location: draft.location.read(cx).text().unwrap_or_default(),
            mode: if draft.three_d { "ThreeD" } else { "TwoD" },
            sample: draft.physics.then_some("physics-playground"),
            installation: draft.installation.clone(),
        };
        self.hub_run(job, cx);
    }

    pub(super) fn creation_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.hub.creation.is_none() {
            let name = self.draft_field("Name", "My Game", 460., window, cx);
            let location = self.draft_field("Default projects folder", "", 364., window, cx);
            name.focus_handle(cx).focus(window, cx);
            name.update(cx, |field, cx| field.edit(EditAction::SelectAll, cx));
            self.hub.creation = Some(Draft {
                name,
                location,
                three_d: false,
                physics: false,
                installation: text(&self.hub.data["default"]).into(),
            });
        }
        let draft = self.hub.creation.as_ref().unwrap();
        let label = |name: &'static str| div().pt_2().text_color(self.kit.c("textDim")).child(name);
        let choice = |name, active, setter: fn(&mut Draft)| {
            frame::button(&self.kit, name, active).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(draft) = this.hub.creation.as_mut() {
                    setter(draft);
                    cx.notify();
                }
            }))
        };
        let browse = self.pick_directory(
            "Browse…",
            |this, path, cx| {
                if let Some(draft) = &this.hub.creation {
                    draft
                        .location
                        .update(cx, |field, cx| field.set_text(&path.to_string_lossy(), cx));
                }
            },
            cx,
        );
        let mut form = div()
            .w(px(470.))
            .flex()
            .flex_col()
            .gap_2()
            .child(heading("New project"))
            .child(label("Name"))
            .child(draft.name.clone())
            .child(label("Where to keep it"))
            .child(actions().child(draft.location.clone()).child(browse))
            .child(label("Dimension"))
            .child(
                actions()
                    .child(choice("2D", !draft.three_d, |draft| draft.three_d = false))
                    .child(choice("3D", draft.three_d, |draft| draft.three_d = true)),
            )
            .child(label("Start from"))
            .child(
                actions()
                    .child(choice("Empty", !draft.physics, |draft| {
                        draft.physics = false
                    }))
                    .child(choice("Physics playground", draft.physics, |draft| {
                        draft.physics = true
                    })),
            )
            .child(label("Editor"));
        let ready = self.editor_ready(draft);
        for editor in rows(&self.hub.data["editors"])
            .iter()
            .filter(|e| e["status"] == "ready")
        {
            let id = text(&editor["id"]).to_owned();
            let selected = id == draft.installation;
            let row = self.hub_row(&id, &editor_name(editor), text(&editor["path"]));
            form = form.child(if selected {
                row.child(frame::icon(&self.kit, "check", 16., "accent"))
            } else {
                row.child(
                    frame::button(&self.kit, "Select", false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(draft) = this.hub.creation.as_mut() {
                                draft.installation = id.clone();
                                cx.notify();
                            }
                        },
                    )),
                )
            });
        }
        if !ready {
            form = form.child(
                div()
                    .text_color(self.kit.c("warning"))
                    .child("Select an available editor or add one on the Installations tab."),
            );
        }
        let enabled = ready
            && !draft
                .name
                .read(cx)
                .text()
                .unwrap_or_default()
                .trim()
                .is_empty();
        div().flex().justify_center().child(
            form.child(
                actions()
                    .pt_3()
                    .justify_end()
                    .child(self.hub_button("Cancel", Job::Show(Screen::Projects), cx))
                    .child(
                        frame::button(&self.kit, "Create", true)
                            .when(!enabled, |s| s.opacity(0.45).cursor(CursorStyle::Arrow))
                            .when(enabled, |s| {
                                s.on_click(
                                    cx.listener(|this, _, _, cx| this.create_managed_project(cx)),
                                )
                            }),
                    ),
            ),
        )
    }
}
