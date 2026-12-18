//! Check the plugin ledger on demand. Scanning it hashes source and output files.
use super::{Assets, Command, Op, tool};
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Row {
    source: String,
    plugin: String,
    importer: String,
    state: String,
    #[serde(default)]
    path: String,
}

impl Row {
    fn state_label(&self) -> &'static str {
        match self.state.as_str() {
            "fresh" => "Up to date",
            "source_changed" => "Source changed",
            "source_missing" => "Source missing",
            "dependency_changed" => "Dependency changed",
            "output_missing" => "Output missing",
            "output_edited" => "Output edited",
            _ => "Unknown",
        }
    }

    fn can_update(&self) -> bool {
        matches!(
            self.state.as_str(),
            "source_changed" | "dependency_changed" | "output_missing"
        )
    }

    fn request(&self, confirmed: bool) -> Option<Command> {
        if !confirmed || self.state == "source_missing" {
            return None;
        }
        // A named reimport can replace edited files. Always require an explicit action.
        Some((
            "plugin_import",
            json!({"path":self.source,"importer":format!("{}/{}",self.plugin,self.importer)}),
        ))
    }
}

#[derive(Default)]
pub(super) struct Imports {
    scroll: UniformListScrollHandle,
    rows: Vec<Row>,
    confirm: Option<usize>,
    summary: String,
}

fn summary(v: &Value) -> String {
    if let Some(source) = v["source"].as_str() {
        return format!("Imported {source}");
    }
    let count = |key: &str| v[key].as_array().map_or(0, Vec::len);
    let mut message = format!(
        "{} updated, {} skipped, {} failed",
        count("reimported"),
        count("skipped"),
        count("failed")
    );
    for (key, field) in [("failed", "error"), ("skipped", "reason")] {
        if let Some(reason) = v[key][0][field].as_str() {
            message.push_str(&format!(
                " · {} · {reason}",
                v[key][0]["path"].as_str().unwrap_or_default()
            ));
            break;
        }
    }
    message
}

impl Assets {
    pub(super) fn open_imports(&mut self, cx: &mut Context<Self>) {
        self.playback = None;
        self.imports = Some(Imports::default());
        self.send(Op::Imports, ("plugin_imports", json!({})), cx);
    }

    pub(super) fn close_imports(&mut self, cx: &mut Context<Self>) {
        if let Some(imports) = &mut self.imports
            && imports.confirm.take().is_some()
        {
            cx.notify();
            return;
        }
        self.imports = None;
        self.refresh(cx);
    }

    pub(super) fn import_reply(&mut self, op: Op, mut value: Value, cx: &mut Context<Self>) {
        let Some(imports) = &mut self.imports else {
            return;
        };
        if op == Op::Reimport {
            imports.summary = summary(&value);
            self.send(Op::Imports, ("plugin_imports", json!({})), cx);
            return;
        }
        match serde_json::from_value(value["imports"].take()) {
            Ok(rows) => imports.rows = rows,
            Err(_) => self.error = Some("Could not read plugin imports. Try refreshing.".into()),
        }
    }

    fn import_row(&self, i: usize, cx: &Context<Self>) -> Div {
        let row = &self.imports.as_ref().unwrap().rows[i];
        let kit = &self.kit;
        div()
            .h(px(32.))
            .flex()
            .items_center()
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(kit.c("borderSoft"))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .child(row.source.clone()),
            )
            .child(
                div()
                    .max_w(px(200.))
                    .truncate()
                    .text_color(kit.c("textDim"))
                    .child(row.plugin.clone()),
            )
            .child(
                div()
                    .w(px(134.))
                    .text_color(kit.c(if row.state == "fresh" {
                        "textDim"
                    } else {
                        "text"
                    }))
                    .child(row.state_label()),
            )
            .when(row.state != "source_missing", |r| {
                r.child(
                    tool(kit, "Reimport", "refresh-cw", false, true)
                        .id(("reimport", i))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(imports) = &mut this.imports {
                                imports.confirm = Some(i);
                                cx.notify();
                            }
                        })),
                )
            })
    }

    pub(super) fn import_view(
        &self,
        imports: &Imports,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let kit = &self.kit;
        let mut body = div().flex().flex_col().flex_1().min_h_0();
        if self.busy() {
            return body.p_2().child("Checking plugin imports…");
        }
        if let Some(row) = imports.confirm.and_then(|i| imports.rows.get(i)) {
            let warning = if row.state == "output_edited" {
                format!("This will replace your edits to {}.", row.path)
            } else {
                "This replaces the generated files for this source.".to_string()
            };
            return body
                .p_2()
                .gap_2()
                .child(format!("Reimport {} with {}?", row.source, row.plugin))
                .child(warning)
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            tool(kit, "Cancel", "x", false, true)
                                .on_click(cx.listener(|this, _, _, cx| this.close_imports(cx))),
                        )
                        .child(tool(kit, "Reimport", "refresh-cw", true, true).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(imports) = &mut this.imports
                                    && let Some(i) = imports.confirm.take()
                                    && let Some(command) = imports.rows[i].request(true)
                                {
                                    this.send(Op::Reimport, command, cx);
                                }
                            }),
                        )),
                );
        }
        body = body.child(
            div()
                .flex()
                .items_center()
                .flex_none()
                .gap_2()
                .px_2()
                .h(px(38.))
                .child(
                    tool(kit, "Assets", "chevron-left", false, true)
                        .on_click(cx.listener(|this, _, _, cx| this.close_imports(cx))),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Plugin imports"),
                )
                .child(div().flex_1())
                .when(imports.rows.iter().any(Row::can_update), |bar| {
                    bar.child(
                        tool(kit, "Update stale imports", "refresh-cw", false, true).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.send(Op::Reimport, ("plugin_reimport", json!({})), cx);
                            }),
                        ),
                    )
                })
                .child(
                    tool(kit, "Refresh imports", "refresh-cw", false, false)
                        .on_click(cx.listener(|this, _, _, cx| this.open_imports(cx))),
                ),
        );
        if !imports.summary.is_empty() {
            body = body.child(div().px_2().truncate().child(imports.summary.clone()));
        }
        if imports.rows.is_empty() {
            return body.child(
                div()
                    .p_2()
                    .text_color(kit.c("textDim"))
                    .child("No files imported by plugins in this project."),
            );
        }
        body.child(
            blockstitch_gpui::list_scroll::vertical_list(
                uniform_list(
                    "plugin-imports",
                    imports.rows.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range.map(|i| this.import_row(i, cx)).collect()
                    }),
                ),
                &imports.scroll,
                window,
                cx,
            )
            .min_h_0()
            .flex_1(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Row, json, summary};
    #[test]
    fn only_stale_inputs_are_offered_for_batch_updates() {
        let mut row: Row = serde_json::from_value(json!({"source":"colors.pal","plugin":"example.colors","importer":"palette","state":"output_edited","path":"sheet.png"})).unwrap();
        assert!(!row.can_update());
        assert_eq!(row.request(false), None);
        assert_eq!(
            row.request(true),
            Some((
                "plugin_import",
                json!({"path":"colors.pal","importer":"example.colors/palette"})
            ))
        );
        row.state = "source_missing".into();
        assert_eq!(row.request(true), None);
        row.state = "dependency_changed".into();
        assert!(row.can_update());
        let msg = summary(
            &json!({"reimported":["a"],"skipped":[{"path":"b","reason":"edited"}],"failed":[]}),
        );
        assert!(msg.contains("1 skipped") && msg.contains("edited"));
    }
}
