//! An override belongs to the selected actor. Apply and Unpack affect its whole instance.
use super::{Command, Inspector, Kit, appearance::selected, icon};
use crate::frame;
use blockloom_app::Backend;
use blockloom_core::{
    assets,
    prefab::{self, PrefabLink},
    resources::ResourceIndex,
};
use gpui::{prelude::*, *};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, rc::Rc};

#[derive(PartialEq, Serialize)]
struct Target {
    scope: Value,
    link: PrefabLink,
}

#[derive(Clone, Serialize, Deserialize)]
enum Action {
    Apply,
    Unpack,
    Revert(String),
    RevertAll,
}

impl Target {
    fn read(state: &Value) -> Option<Self> {
        let (scope, parts) = selected(state)?;
        let part = parts.iter().find(|c| c["component"] == "Prefab")?;
        let link = PrefabLink::deserialize(&part["prefab"]).ok()?;
        Some(Self { scope, link })
    }

    fn request(&self, action: Action) -> Command {
        ("_gpui_prefab", json!({"target":self, "action":action}))
    }

    fn check_source(&self, state: &Value) -> Result<(), String> {
        let link = &self.link;
        let dir = Path::new(
            self.scope["folder"]
                .as_str()
                .ok_or("Project closed: reopen it")?,
        );
        let mut source = link.source.clone();
        let index = ResourceIndex::load(dir);
        source.resolve(&index);
        // Applying from a child writes its root's file. Check that it's still the same instance.
        if link.member.is_empty() != link.instance.is_empty() {
            return Err(
                "Incomplete prefab link: restore the original instance before applying".into(),
            );
        }
        if !link.instance.is_empty() {
            let root = state["project"]["actors"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|a| a["id"] == link.instance)
                .and_then(|a| a["components"].as_array())
                .and_then(|c| c.iter().find(|c| c["component"] == "Prefab"))
                .and_then(|c| PrefabLink::deserialize(&c["prefab"]).ok())
                .filter(|root| root.member.is_empty() && root.instance.is_empty())
                .ok_or("Prefab root missing: restore the instance before applying")?;
            let mut parent = root.source;
            parent.resolve(&index);
            if parent != source {
                return Err("Prefab link changed: select the instance again".into());
            }
        }
        let file = assets::resolve(dir, &source.path)
            .filter(|_| prefab::is_prefab(&source.path))
            .ok_or("Invalid prefab link: choose a .blockprefab in this project")?;
        let project = dir.canonicalize().map_err(|e| e.to_string())?;
        let parent = file.parent().and_then(|dir| dir.canonicalize().ok());
        if parent.is_none_or(|p| !p.starts_with(project)) || file.is_symlink() {
            return Err(
                "Invalid prefab location: restore the original file inside this project".into(),
            );
        }
        // Apply can recreate the file from the root, but a part needs a matching source.
        if !link.instance.is_empty()
            && !prefab::read_members(dir, &source.path)?
                .iter()
                .any(|m| m.id == link.member)
        {
            return Err("Prefab part missing: restore the original file before applying".into());
        }
        Ok(())
    }
}

pub(super) struct Panel {
    target: Rc<Target>,
    expanded: bool,
    confirm: Option<Action>,
}

impl Inspector {
    pub(crate) fn edit_prefab(backend: &Backend, request: Value) -> Result<(), String> {
        let state = backend.dispatch("get_state", json!({}))?;
        let target = Target::read(&state)
            .filter(|t| json!(t) == request["target"])
            .ok_or("Prefab changed: stop playback and review the selected actor's overrides")?;
        let actor = &target.scope["actorId"];
        let action = Action::deserialize(&request["action"]).map_err(|e| e.to_string())?;
        let (name, args) = match action {
            Action::Apply => {
                target.check_source(&state)?;
                ("apply_prefab", json!({"actorId":actor}))
            }
            Action::Unpack => ("unpack_prefab", json!({"actorId":actor})),
            Action::Revert(path) if !path.is_empty() && target.link.overrides.contains(&path) => {
                ("revert_prefab", json!({"actorId":actor, "path":path}))
            }
            Action::RevertAll if !target.link.overrides.is_empty() => {
                ("revert_prefab", json!({"actorId":actor}))
            }
            _ => return Err("Override changed: select a current override".into()),
        };
        backend.dispatch(name, args)?;
        Ok(())
    }

    pub(super) fn sync_prefab(&mut self, state: &Value, cx: &mut Context<Self>) {
        let next = Target::read(state);
        if self.prefab.as_ref().map(|p| p.target.as_ref()) == next.as_ref() {
            return;
        }
        self.prefab = next.map(|target| {
            let expanded = self
                .prefab
                .as_ref()
                .is_none_or(|p| p.target.scope != target.scope || p.expanded);
            Panel {
                target: Rc::new(target),
                expanded,
                confirm: None,
            }
        });
        cx.notify();
    }

    pub(super) fn dismiss_prefab_prompt(&mut self, cx: &mut Context<Self>) -> bool {
        if self
            .prefab
            .as_mut()
            .and_then(|p| p.confirm.take())
            .is_none()
        {
            return false;
        }
        cx.notify();
        true
    }

    pub(super) fn prefab_controls(
        &self,
        mut body: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(panel) = &self.prefab else {
            return body;
        };
        let kit = &self.kit;
        let dim = kit.c("textDim");
        let hover = kit.c("hover");
        let button = |label, primary| {
            frame::button(kit, label, primary)
                .role(Role::Button)
                .h(px(26.))
                .text_size(px(12.))
                .px_2()
        };
        let row = || div().flex_none().flex().items_center().gap_1();
        let link = &panel.target.link;
        let path = &link.source.path;
        let name = path
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("Missing source");
        let caption = if link.instance.is_empty() {
            "Prefab"
        } else {
            "Prefab part"
        };
        let tip = path.clone();
        let theme = kit.clone();
        body = body.child(
            div()
                .id("prefab-details")
                .role(Role::Button)
                .aria_label(format!("{caption} {path}"))
                .tab_index(0)
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .h(px(28.))
                .rounded(px(5.))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(icon(
                    kit,
                    if panel.expanded {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                ))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex_none()
                        .child(caption),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(dim)
                        .child(name.to_owned()),
                )
                .tooltip(move |_, cx| cx.new(|_| Tip(theme.clone(), tip.clone())).into())
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(p) = &mut this.prefab {
                        p.expanded = !p.expanded;
                        p.confirm = None;
                        cx.notify();
                    }
                })),
        );
        if !panel.expanded {
            return body;
        }

        if let Some(action) = &panel.confirm {
            let (label, message) = match action {
                Action::Apply => (
                    "Apply",
                    "Write the entire instance to the prefab file? Other copies will update and keep their overrides.",
                ),
                Action::Unpack => (
                    "Unpack",
                    "Keep all actors in this instance and stop following the prefab?",
                ),
                _ => unreachable!(),
            };
            let request = panel.target.request(action.clone());
            return body.child(div().flex_none().child(message)).child(
                row()
                    .child(
                        button("Cancel", false).on_click(cx.listener(|this, _, _, cx| {
                            this.dismiss_prefab_prompt(cx);
                        })),
                    )
                    .child(
                        button(label, true).on_click(cx.listener(move |this, _, _, cx| {
                            if this.dismiss_prefab_prompt(cx) {
                                cx.emit(request.clone());
                            }
                        })),
                    ),
            );
        }

        let confirm = |action: Action| {
            cx.listener(move |this, _: &ClickEvent, window, cx| {
                if let Some(p) = &mut this.prefab {
                    p.confirm = Some(action.clone());
                    this.focus.focus(window, cx);
                    cx.notify();
                }
            })
        };
        body = body.child(
            row()
                .child(button("Apply to prefab", false).on_click(confirm(Action::Apply)))
                .child(button("Unpack", false).on_click(confirm(Action::Unpack))),
        );
        let count = link.overrides.len();
        if count == 0 {
            return body.child(
                div()
                    .flex_none()
                    .text_color(dim)
                    .child("No overrides on this actor"),
            );
        }
        let target = panel.target.clone();
        body = body.child(
            row()
                .child(div().flex_1().text_color(dim).child(if count == 1 {
                    "1 override".into()
                } else {
                    format!("{count} overrides")
                }))
                .child(
                    button("Revert all", false)
                        .aria_label("Revert all overrides on this actor")
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(target.request(Action::RevertAll))
                        })),
                ),
        );
        for (index, path) in link.overrides.iter().enumerate() {
            let text = path
                .strip_prefix("removed:")
                .map(|id| format!("Deleted part {id}"))
                .unwrap_or_else(|| path.clone());
            let tip = text.clone();
            let theme = kit.clone();
            let target = panel.target.clone();
            let property = path.clone();
            body = body.child(
                row()
                    .id(("prefab-override", index))
                    .tooltip(move |_, cx| cx.new(|_| Tip(theme.clone(), tip.clone())).into())
                    .child(div().flex_1().min_w_0().truncate().child(text.clone()))
                    .child(
                        button("Revert", false)
                            .aria_label(format!("Revert {text}"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(target.request(Action::Revert(property.clone())))
                            })),
                    ),
            );
        }
        body
    }
}

struct Tip(Rc<Kit>, String);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(420.))
            .bg(self.0.c("panelRaised"))
            .text_color(self.0.c("text"))
            .text_size(px(12.))
            .px_2()
            .py_1()
            .rounded(px(6.))
            .border_1()
            .border_color(self.0.c("border"))
            .child(self.1.clone())
    }
}

#[cfg(test)]
mod tests;
