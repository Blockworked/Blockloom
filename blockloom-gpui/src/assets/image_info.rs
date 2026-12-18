//! The image inspector acts on a single selected project file.
use super::{Assets, Command, Op, frame, size_label};
use blockloom_core::assets::AssetKind;
use blockloom_core::pipeline::{ImportRole, PipelineReport};
use blockstitch_gpui::list_scroll::ListScroll;
use gpui::{prelude::*, *};
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ImageAction {
    Inspect,
    Role(ImportRole),
    Reimport,
}

impl ImageAction {
    fn command(self, path: &str) -> Command {
        match self {
            Self::Inspect => ("inspect_asset", json!({"path":path})),
            Self::Role(role) => {
                let role = if role == ImportRole::Texture {
                    "auto"
                } else {
                    role.name()
                };
                ("set_import_role", json!({"path":path,"role":role}))
            }
            Self::Reimport => ("reimport_assets", json!({"paths":[path]})),
        }
    }

    pub fn report(self, mut value: Value, path: &str) -> Result<PipelineReport, String> {
        if self == Self::Reimport {
            value = value.get_mut(0).map(Value::take).unwrap_or_default();
        }
        let report: PipelineReport = serde_json::from_value(value).map_err(|error| {
            format!("Could not read import details. Refresh the assets and try again. {error}")
        })?;
        if report.path != path || report.kind != AssetKind::Image {
            return Err("The selection changed. Refresh the assets and try again.".into());
        }
        Ok(report)
    }
}

fn role_label(role: ImportRole) -> &'static str {
    match role {
        ImportRole::Texture => "Texture",
        ImportRole::Heightmap => "Heightmap",
        ImportRole::Cookie => "Light cookie",
        ImportRole::Volume => "Volume strip",
        ImportRole::Hdr => "HDR",
        ImportRole::Ies => "Light profile",
    }
}

impl Assets {
    fn image_button(
        &self,
        label: &'static str,
        action: ImageAction,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        frame::button(&self.kit, label, false)
            .h(px(26.))
            .px_2()
            .text_size(px(12.))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.draft.is_some() || this.pending.is_some() || this.picking {
                    return;
                }
                this.send(Op::Image(action), action.command(&this.selected), cx);
            }))
    }

    pub(super) fn image_info(
        &self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let entry = &self.entries[index];
        let kit = &self.kit;
        let width = f32::from(window.viewport_size().width);
        let pane = div()
            .w(px((width * 0.4).min(515.)))
            .flex_none()
            .border_l_1()
            .border_color(kit.c("border"))
            .flex()
            .gap_2()
            .p_2()
            .overflow_hidden();
        let mut info = div()
            .id(("asset-preview", index))
            .list_scroll_y(window, cx)
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(entry.name.clone()),
            );
        let preview = match self.thumbnails.get(index) {
            Some(Ok(preview)) => preview,
            other => {
                let message = match other {
                    Some(Err(message)) => *message,
                    _ => "Loading preview…",
                };
                return pane.child(info.child(div().text_color(kit.c("textDim")).child(message)));
            }
        };
        let pane = pane.child(
            div()
                .w(px((width * 0.1).clamp(60., 165.)))
                .flex_none()
                .bg(kit.c("panelRaised"))
                .rounded(px(5.))
                .p_1()
                .child(
                    img(preview.pixels.clone())
                        .object_fit(ObjectFit::Contain)
                        .size_full(),
                ),
        );
        let description = format!(
            "{} × {} px · {}",
            preview.width,
            preview.height,
            size_label(entry.size)
        );
        info = info.child(div().text_color(kit.c("textDim")).child(description));
        if self.draft.is_some() || self.pending.is_some() || self.picking || entry.protected {
            return pane.child(info);
        }
        // Long import warnings scroll independently of the actions. Changing
        // roles must leave Reimport visible even in the collapsed tray.
        let details = div().flex_1().min_w_0().flex().flex_col();
        let buttons = div()
            .flex_none()
            .mt_1()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1();
        let Some(report) = &self.report else {
            return pane.child(details.child(info).child(buttons.child(self.image_button(
                "Inspect import",
                ImageAction::Inspect,
                cx,
            ))));
        };
        let role = report.role.unwrap_or(ImportRole::Texture);
        info = info.child(
            div()
                .when(report.warnings.contains(&report.summary), |s| {
                    s.text_color(kit.c("warning"))
                })
                .child(format!("{} · {}", role_label(role), report.summary)),
        );
        for warning in &report.warnings {
            if warning != &report.summary {
                info = info.child(div().text_color(kit.c("warning")).child(warning.clone()));
            }
        }
        if self.choose_role {
            let mut roles = buttons;
            for choice in [
                ImportRole::Texture,
                ImportRole::Heightmap,
                ImportRole::Cookie,
                ImportRole::Volume,
            ] {
                if role != choice {
                    roles = roles.child(self.image_button(
                        role_label(choice),
                        ImageAction::Role(choice),
                        cx,
                    ));
                }
            }
            return pane.child(
                details.child(info).child(
                    roles.child(
                        frame::button(kit, "Cancel", false)
                            .h(px(26.))
                            .px_2()
                            .text_size(px(12.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.choose_role = false;
                                cx.notify();
                            })),
                    ),
                ),
            );
        }
        let buttons = buttons.child(
            frame::button(kit, "Change role", false)
                .h(px(26.))
                .px_2()
                .text_size(px(12.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.choose_role = true;
                    cx.notify();
                })),
        );
        pane.child(details.child(info).child(if report.dirty {
            buttons.child(self.image_button("Reimport", ImageAction::Reimport, cx))
        } else {
            buttons.child(div().text_color(kit.c("textDim")).child("Up to date"))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{ImageAction, ImportRole};
    use serde_json::json;

    #[test]
    fn image_roles_and_reimports_target_only_the_selected_file() {
        let path = "assets/light.png";
        assert_eq!(
            ImageAction::Role(ImportRole::Cookie).command(path),
            ("set_import_role", json!({"path":path, "role":"cookie"}))
        );
        assert_eq!(
            ImageAction::Role(ImportRole::Texture).command(path).1["role"],
            "auto"
        );
        assert_eq!(
            ImageAction::Reimport.command(path),
            ("reimport_assets", json!({"paths":[path]}))
        );
    }

    #[test]
    fn single_image_report_tracks_role_and_reimport_with_backend_shapes() {
        let dir = tempfile::tempdir().unwrap();
        let path = "icon.png";
        image::RgbaImage::new(4, 4)
            .save(dir.path().join(path))
            .unwrap();
        let initial = blockloom_core::pipeline::inspect_asset(dir.path(), path).unwrap();
        assert!(
            ImageAction::Inspect
                .report(json!(initial), "other.png")
                .is_err()
        );
        let change = ImageAction::Role(ImportRole::Heightmap);
        let changed =
            blockloom_core::pipeline::set_role(dir.path(), path, Some(ImportRole::Heightmap))
                .unwrap();
        let report = change.report(json!(changed), path).unwrap();
        assert_eq!(report.role, Some(ImportRole::Heightmap));
        assert!(report.dirty);
        let updated = blockloom_core::pipeline::reimport(dir.path(), &[path.into()]).unwrap();
        assert!(
            !ImageAction::Reimport
                .report(json!(updated), path)
                .unwrap()
                .dirty
        );
        assert!(ImageAction::Reimport.report(json!([]), path).is_err());
    }
}
