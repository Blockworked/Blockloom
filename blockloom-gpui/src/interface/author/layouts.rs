//! Reusable subtrees and saved interface documents.
use super::*;
use blockloom_core::assets::{self, AssetEntry, AssetKind};
use std::sync::atomic::{AtomicU64, Ordering};

const FILE: &str = "Layout name";
const PATH: &str = "Project path";
const COMPONENT: &str = "Component name";

#[derive(Clone, Copy, PartialEq)]
enum Operation {
    List,
    Save,
    Load,
}

#[derive(Default)]
pub(super) struct Layouts {
    pending: Option<(u64, Operation)>,
    pub(super) confirm: Option<String>,
    paths: Vec<String>,
    notice: String,
}

fn layout_file(name: &str) -> Result<String, String> {
    let name = name.trim();
    if !assets::is_valid_name(name) {
        return Err("Enter a layout name without slashes or a leading dot.".into());
    }
    Ok(if name.to_lowercase().ends_with(".json") {
        name.to_owned()
    } else {
        format!("{name}.json")
    })
}

fn insert(doc: &UiDocument, name: &str, parent: &str) -> Result<(UiEdit, String), String> {
    let widgets = doc
        .prefabs
        .get(name)
        .ok_or("Choose an existing component.")?;
    let root = widgets
        .iter()
        .find(|w| w.element.parent.is_empty())
        .ok_or("This component has no root. Save it again.")?;
    let taken: std::collections::HashSet<_> =
        doc.widgets.iter().map(|w| w.element.id.as_str()).collect();
    let prefix = (1..)
        .map(|i| format!("i{i}."))
        .find(|prefix| {
            widgets
                .iter()
                .all(|w| !taken.contains(format!("{prefix}{}", w.element.id).as_str()))
        })
        .unwrap();
    let id = format!("{prefix}{}", root.element.id);
    Ok((
        UiEdit::InstantiatePrefab {
            name: name.into(),
            prefix,
            parent: parent.into(),
        },
        id,
    ))
}

fn reset_field(instance: &str, description: &str) -> Option<UiEdit> {
    let (widget, path) = description.rsplit_once(": ")?;
    (!matches!(path, "added" | "removed")).then(|| UiEdit::ResetField {
        instance: instance.into(),
        widget: widget.into(),
        path: path.into(),
    })
}

impl Interface {
    pub(crate) fn reply(&self, token: u64, result: Result<Value, String>, cx: &mut App) {
        if let Some(view) = &self.0 {
            view.update(cx, |this, cx| {
                let panel = &mut this.author.layouts;
                let Some((expected, op)) = panel.pending else {
                    return;
                };
                if token != expected {
                    return;
                }
                panel.pending = None;
                match result {
                    Err(e) => this.problem = Some(e),
                    Ok(value) => match op {
                        Operation::List => match serde_json::from_value::<Vec<AssetEntry>>(value) {
                            Ok(files) => {
                                panel.paths = files
                                    .into_iter()
                                    .filter(|f| {
                                        f.kind != AssetKind::Folder
                                            && f.name.to_lowercase().ends_with(".json")
                                    })
                                    .map(|f| f.path)
                                    .collect();
                                if panel.paths.is_empty() {
                                    panel.notice = "No saved layouts in assets/ui.".into();
                                }
                            }
                            Err(_) => {
                                this.problem = Some(
                                    "Could not read the layout list. Refresh and try again.".into(),
                                )
                            }
                        },
                        Operation::Save => {
                            if let Some(path) = value.as_str() {
                                panel.notice = format!("Saved {path}");
                                panel.paths.retain(|p| p != path);
                                panel.paths.insert(0, path.into());
                                fill(&this.author.inputs, PATH, path, cx);
                            }
                        }
                        Operation::Load => {
                            panel.notice =
                                "Layout loaded. Undo restores the previous layout.".into();
                            this.selected.clear();
                            this.hierarchy.extra.clear();
                            this.hierarchy.flags = Default::default();
                            this.refresh_tree();
                        }
                    },
                }
                cx.notify();
            });
        }
    }
}

impl Designer {
    fn layout_request(&mut self, op: Operation, cx: &mut Context<Self>) -> Result<(), String> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if self.author.layouts.pending.is_some() {
            return Ok(());
        }
        let (cmd, args) = match op {
            Operation::Save => (
                "save_interface_asset",
                json!({"name":layout_file(&self.author.text(FILE,cx))?}),
            ),
            Operation::List => ("list_assets", json!({"path":"assets/ui"})),
            Operation::Load => {
                let path = assets::normalize(&self.author.text(PATH, cx))
                    .filter(|s| !s.is_empty())
                    .ok_or("Enter a layout file path inside this project.")?;
                if !self.document.widgets.is_empty()
                    && self.author.layouts.confirm.as_ref() != Some(&path)
                {
                    self.author.layouts.confirm = Some(path);
                    return Ok(());
                }
                ("load_interface_asset", json!({"path":path}))
            }
        };
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        self.author.layouts.confirm = None;
        self.author.layouts.pending = Some((token, op));
        self.author.layouts.notice.clear();
        cx.emit(Request(json!({"cmd":cmd,"token":token,"args":args})));
        Ok(())
    }

    pub(super) fn layout_controls(
        &mut self,
        mut panel: Stateful<Div>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel = panel
            .child(title("Scene layout"))
            .child(self.hint("Save a copy in assets/ui or load a layout from the project."));
        let pending = self.author.layouts.pending.is_some();
        if pending {
            panel = panel.child(self.hint("Updating layouts…"));
        } else {
            let input = self.entry(FILE, 142., "", window, cx);
            let path = self.entry(PATH, 212., "", window, cx);
            panel = panel
                .child(
                    row()
                        .child(input)
                        .child(self.tool_button("Save", cx, |this, cx| {
                            this.layout_request(Operation::Save, cx)
                        })),
                )
                .child(path);
            if let Some(confirm) = &self.author.layouts.confirm {
                panel = panel
                    .child(self.hint(format!("Replace the current layout with {confirm}?")))
                    .child(
                        row()
                            .child(self.tool_button("Replace", cx, |this, cx| {
                                this.layout_request(Operation::Load, cx)
                            }))
                            .child(self.tool_button("Cancel", cx, |this, _| {
                                this.author.layouts.confirm = None;
                                Ok(())
                            })),
                    );
            } else {
                panel = panel.child(
                    row()
                        .child(self.tool_button("Load", cx, |this, cx| {
                            this.layout_request(Operation::Load, cx)
                        }))
                        .child(self.tool_button("List layouts", cx, |this, cx| {
                            this.layout_request(Operation::List, cx)
                        })),
                );
            }
            if !self.author.layouts.paths.is_empty() {
                let mut list = div()
                    .id("saved-ui-layouts")
                    .flex_none()
                    .max_h(px(90.))
                    .overflow_y_scroll();
                for (index, file) in self.author.layouts.paths.iter().enumerate() {
                    let path = file.clone();
                    let hover = self.kit.c("hover");
                    list = list.child(
                        div()
                            .id(("choose-layout", index))
                            .cursor_pointer()
                            .p_1()
                            .truncate()
                            .hover(move |s| s.bg(hover))
                            .child(file.trim_start_matches("assets/ui/").to_owned())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                fill(&this.author.inputs, PATH, &path, cx);
                                this.author.layouts.confirm = None;
                                cx.notify();
                            })),
                    );
                }
                panel = panel.child(list);
            }
        }
        if !self.author.layouts.notice.is_empty() {
            panel = panel.child(self.hint(self.author.layouts.notice.clone()));
        }
        panel = panel.child(title("Components").mt_2());
        if self.selected().is_some_and(|w| w.world_actor.is_empty()) {
            let field = self.entry(COMPONENT, 142., "", window, cx);
            panel = panel
                .child(self.hint(format!("Save {} and its children.", self.selected)))
                .child(
                    row()
                        .child(field)
                        .child(self.tool_button("Save", cx, |this, cx| {
                            let name = this.author.text(COMPONENT, cx);
                            if name.is_empty() || this.document.prefabs.contains_key(&name) {
                                return Err(
                                    "Enter an unused component name or update an existing one."
                                        .into(),
                                );
                            }
                            this.submit(
                                UiEdit::SavePrefab {
                                    name,
                                    root: this.selected.clone(),
                                    update_instances: false,
                                },
                                cx,
                            );
                            Ok(())
                        }))
                        .id("save-ui-component"),
                );
        } else {
            panel = panel.child(self.hint("Select a widget to save it as a component."));
        }
        let parent = self
            .selected()
            .filter(|w| super::super::can_parent(w))
            .map(|w| w.element.id.as_str())
            .unwrap_or_default();
        if !self.document.prefabs.is_empty() {
            panel = panel.child(self.hint(if parent.is_empty() {
                "Insert at the root of the scene.".into()
            } else {
                format!("Insert inside {parent}.")
            }));
        }
        for (index, (name, members)) in self.document.prefabs.iter().enumerate() {
            let key = name.clone();
            let mut actions = row().child(self.tool_button("Insert", cx, move |this, cx| {
                let parent = this
                    .selected()
                    .filter(|w| super::super::can_parent(w))
                    .map(|w| w.element.id.as_str())
                    .unwrap_or_default();
                let (edit, id) = insert(&this.document, &key, parent)?;
                let parent = parent.to_string();
                this.submit(edit, cx);
                if this.problem.is_none() {
                    this.selected = id;
                    this.hierarchy.extra.clear();
                    this.hierarchy.flags.unfold(&parent);
                }
                Ok(())
            }));
            if members
                .iter()
                .any(|w| w.element.parent.is_empty() && w.element.id == self.selected)
            {
                let name = name.clone();
                actions =
                    actions.child(self.tool_button("Update instances", cx, move |this, cx| {
                        this.submit(
                            UiEdit::SavePrefab {
                                name: name.clone(),
                                root: this.selected.clone(),
                                update_instances: true,
                            },
                            cx,
                        );
                        Ok(())
                    }));
            }
            let key = name.clone();
            actions = actions.child(
                self.tool_button("Delete", cx, move |this, cx| {
                    this.submit(UiEdit::DeletePrefab { name: key.clone() }, cx);
                    Ok(())
                })
                .text_color(self.kit.c("danger")),
            );
            panel = panel.child(
                div()
                    .id(("saved-component", index))
                    .flex_none()
                    .border_t_1()
                    .border_color(self.kit.c("borderSoft"))
                    .py_1()
                    .child(div().truncate().child(name.clone()))
                    .child(actions),
            );
        }
        if let Some(w) = self.selected().filter(|w| !w.instance_of.is_empty()) {
            panel = panel
                .child(title("Instance").mt_2())
                .child(self.hint(w.instance_of.clone()));
            match self.document.instance_overrides(&self.selected) {
                Ok(rows) if rows.is_empty() => {
                    panel = panel.child(self.hint("Matches its component."))
                }
                Ok(rows) => {
                    for (i, description) in rows.iter().enumerate() {
                        let mut line = row()
                            .id(("ui-override", i))
                            .child(div().flex_1().min_w_0().child(description.clone()));
                        if let Some(edit) = reset_field(&self.selected, description) {
                            line = line.child(self.tool_button("Reset", cx, move |this, cx| {
                                this.submit(edit.clone(), cx);
                                Ok(())
                            }));
                        }
                        panel = panel.child(line);
                    }
                }
                Err(error) => panel = panel.child(self.hint(error)),
            }
            panel = panel.child(
                row()
                    .child(self.tool_button("Reset instance", cx, |this, cx| {
                        this.submit(
                            UiEdit::ResetInstance {
                                id: this.selected.clone(),
                            },
                            cx,
                        );
                        Ok(())
                    }))
                    .child(self.tool_button("Detach", cx, |this, cx| {
                        this.submit(
                            UiEdit::DetachInstance {
                                id: this.selected.clone(),
                            },
                            cx,
                        );
                        Ok(())
                    })),
            );
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::{UiDocument, UiEdit, insert, layout_file, reset_field};
    use crate::interface::{UiKind, create};
    use blockloom_core::ui::UiPropertyEdit;
    #[test]
    fn component_instances_avoid_child_collisions_and_reset_individual_overrides() {
        let mut doc = UiDocument::default();
        doc.apply_edit(&create(&doc, None, UiKind::Canvas)).unwrap();
        doc.apply_edit(&create(&doc, doc.widgets.first(), UiKind::Button))
            .unwrap();
        doc.apply_edit(&UiEdit::SavePrefab {
            name: "Menu".into(),
            root: "canvas1".into(),
            update_instances: false,
        })
        .unwrap();
        doc.apply_edit(&UiEdit::Rename {
            id: "button1".into(),
            new_id: "i1.button1".into(),
        })
        .unwrap();
        let (edit, root) = insert(&doc, "Menu", "").unwrap();
        assert_eq!(root, "i2.canvas1");
        doc.apply_edit(&edit).unwrap();
        assert!(doc.instance_overrides(&root).unwrap().is_empty());
        doc.apply_edit(&UiEdit::SetProperty {
            id: "i2.button1".into(),
            property: UiPropertyEdit::Content("Play".into()),
        })
        .unwrap();
        let overrides = doc.instance_overrides(&root).unwrap();
        assert_eq!(overrides, ["i2.button1: element.content"]);
        doc.apply_edit(&reset_field(&root, &overrides[0]).unwrap())
            .unwrap();
        assert!(doc.instance_overrides(&root).unwrap().is_empty());
        assert!(reset_field(&root, "x: added").is_none());
        assert!(reset_field(&root, "x: removed").is_none());
        doc.apply_edit(&UiEdit::DetachInstance { id: root.clone() })
            .unwrap();
        assert!(doc.instance_overrides(&root).is_err());
    }

    #[test]
    fn new_layout_names_stay_in_the_ui_folder() {
        assert_eq!(layout_file(" Start menu ").unwrap(), "Start menu.json");
        assert_eq!(layout_file("Menu.json").unwrap(), "Menu.json");
        for name in ["", "../ui/menu", ".hidden", "menu/play"] {
            assert!(layout_file(name).is_err());
        }
    }
}
