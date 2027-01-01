//! Apply replaces a shared asset. Resolve its resource ID again before writing.
use super::{Action, Form, Operation};
use crate::{assets::thumbnails, frame};
use blockloom_app::Backend;
use blockloom_core::{linked::AssetLink, material_asset, resources::ResourceIndex};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::path::Path;

pub(super) const COMMAND: &str = "_gpui_linked_material";

pub(super) fn dispatch(backend: &Backend, args: Value) -> Result<Value, String> {
    let state = backend.dispatch("get_state", json!({}))?;
    let sheet = super::Sheet::new("editor.material", &state)?;
    if state["project_path"] != args["project"]
        || sheet.scene != args["scene"]
        || state["selected_actor"] != args["actorId"]
        || sheet.original.as_ref() != Some(&args["before"])
        || state["running"] == true
        || state["paused"] == true
    {
        return Err("The material changed. Stop playback and reopen Material.".into());
    }
    let root = Path::new(
        state["project_path"]
            .as_str()
            .ok_or("Reopen your project.")?,
    );
    let mut link: AssetLink = serde_json::from_value(sheet.source["source"].clone())
        .map_err(|_| "Choose a linked material file.")?;
    if link.source.resolve(&ResourceIndex::load(root))
        || !material_asset::is_material(&link.source.path)
    {
        return Err("The material moved. Reopen the project to refresh its link.".into());
    }
    thumbnails::source(root, &link.source.path)
        .map_err(|_| "Choose a readable material file inside this project.")?;
    let file = material_asset::read(root, &link.source.path)?;
    let actor = &args["actorId"];
    if args["reload"] == true {
        let mut next = sheet.source.clone();
        let own = serde_json::from_value(next["material"].clone())
            .map_err(|_| "Reopen Material to refresh its properties.")?;
        next["material"] = json!(material_asset::rebuild(&own, &file, &link));
        let (name, args) = sheet.write_command(next);
        return backend.dispatch(name, args);
    }
    if args["apply"] == true {
        let own = serde_json::from_value(sheet.source["material"].clone())
            .map_err(|_| "Reopen the material to refresh its properties.")?;
        if material_asset::rebuild(&own, &file, &link) != own {
            return Err(
                "The file changed outside this editor. Reopen the project before replacing it."
                    .into(),
            );
        }
        return backend.dispatch("apply_material", json!({"actorId":actor}));
    }
    let key = &args["path"];
    if !key.is_null() && !link.overrides.iter().any(|k| key == k.as_str()) {
        return Err("Reopen Material to refresh the overrides.".into());
    }
    backend.dispatch("revert_material", json!({"actorId":actor,"path":key}))
}

impl Form {
    pub(super) fn material_overrides(&self, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let mut panel = div().flex_none().flex().flex_col().gap_2();
        let confirm = self.authoring.confirm_apply;
        let button = frame::button(
            kit,
            if confirm {
                "Replace asset"
            } else {
                "Apply to asset"
            },
            false,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.authoring.confirm_apply = !confirm;
            if confirm {
                cx.emit(Action::Submit(Some(Operation::ApplyMaterial)));
            }
            cx.notify();
        }));
        let mut row = div().flex().flex_wrap().gap_2().child(button);
        if confirm {
            let warning = "Replace the file for all linked actors? Undo cannot restore it.";
            panel = panel.child(warning);
            row = row.child(frame::button(kit, "Keep file", false).on_click(cx.listener(
                |this, _, _, cx| {
                    this.authoring.confirm_apply = false;
                    cx.notify();
                },
            )));
        }
        panel = panel.child(row).child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Local overrides"),
        );
        for (i, key) in self.sheet.source["source"]["overrides"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let Some(path) = key.as_str() else { continue };
            panel = panel.child(
                div()
                    .id(("material-override", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(path.replace('_', " ")))
                    .child(frame::button(kit, "Revert", false).on_click(cx.listener(
                        move |_, _, _, cx| {
                            cx.emit(Action::Submit(Some(Operation::RevertField(i))));
                        },
                    ))),
            );
        }
        panel
    }
}
