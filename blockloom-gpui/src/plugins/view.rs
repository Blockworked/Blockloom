use super::*;
use blockstitch_gpui::list_scroll::ListScroll;

pub(super) fn heading(value: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .font_weight(FontWeight::SEMIBOLD)
        .child(value.into())
}

impl Plugins {
    pub(super) fn note(&self, message: impl Into<SharedString>, warning: bool) -> Div {
        div()
            .w_full()
            .flex_none()
            .text_size(px(12.))
            .text_color(self.kit.c(if warning { "warning" } else { "textDim" }))
            .child(message.into())
    }

    fn change(&self, change: Change, cx: &Context<Self>) -> Stateful<Div> {
        frame::button(&self.kit, change.label(), false)
            .when(matches!(change, Change::Remove(_)), |b| {
                b.text_color(self.kit.c("danger"))
            })
            .on_click(
                cx.listener(move |this, _, _, cx| this.start(Request::Preview(change.clone()), cx)),
            )
    }

    fn package(&self, package: &Value, row: Option<usize>, cx: &Context<Self>) -> Stateful<Div> {
        let kit = &self.kit;
        let id = text(&package["id"]);
        let title = format!(
            "{}   {}{}",
            text(&package["name"]),
            text(&package["version"]),
            if package["dev"] == true {
                " (local development)"
            } else {
                ""
            }
        );
        let mut head = div().w_full().flex().items_center().gap_1().child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        );
        if row.is_some() {
            head = head.child(self.change(Change::Update(Some(id.into())), cx));
            if self.listing["direct"].get(id).is_some() {
                head = head.child(self.change(Change::Remove(id.into()), cx));
            }
        }
        let components = package["components"]
            .as_u64()
            .unwrap_or_else(|| rows(&package["components"]).len() as u64);
        let mut card = div()
            .id(("plugin-card", row.unwrap_or_default()))
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .border_1()
            .border_color(kit.c("borderSoft"))
            .rounded(px(8.))
            .bg(kit.c("panelRaised"))
            .child(head)
            .child(self.note(
                format!(
                    "{id} · {} · {}",
                    text(&package["tier"]),
                    text(&package["license"])
                ),
                false,
            ));
        if let Some(description) = package["description"].as_str().filter(|d| !d.is_empty()) {
            card = card.child(div().text_size(px(12.)).child(description.to_owned()));
        }
        card = card.child(self.note(
            format!(
                "Components {components}    Blocks {}    Commands {}",
                package["blocks"], package["commands"]
            ),
            false,
        ));
        for (label, key) in [("Needs", "dependencies"), ("Permissions", "capabilities")] {
            let list = names(&package[key]);
            if !list.is_empty() {
                card = card.child(self.note(format!("{label}   {list}"), false));
            }
        }
        let support = &package["support"];
        match text(&support["kind"]) {
            "unsupported" => card.child(self.note(
                format!("Unavailable on this machine. {}", text(&support["reason"])),
                true,
            )),
            "portable" => card.child(self.note("Uses the portable module.", false)),
            _ => card,
        }
    }

    fn installed(&self, mut body: Div, cx: &Context<Self>) -> Div {
        if self.listing.is_null() {
            return body;
        }
        if self.listing["offline"] == true {
            body =
                body.child(self.note("Offline. Packages must be on disk or already cached.", true));
        }
        if self.check["canRun"] == false {
            body = body.child(self.note(
                "Resolve the plugin issues below before using Play or Build.",
                true,
            ));
        }
        for (i, row) in rows(&self.listing["problems"]).iter().enumerate() {
            let id = text(&row["id"]);
            let message = format!("{id} failed to load. {}", text(&row["message"]));
            body = body.child(
                div()
                    .id(("failed-plugin", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(self.note(message, true)))
                    .when(self.listing["direct"].get(id).is_some(), |b| {
                        b.child(self.change(Change::Remove(id.into()), cx))
                    }),
            );
        }
        for issue in rows(&self.check["issues"]) {
            body = body.child(self.note(model::issue(issue), issue["blocks_run"] == true));
        }
        for clash in rows(&self.listing["conflicts"]) {
            body = body.child(self.note(text(&clash["message"]).to_owned(), true));
        }
        let installed = rows(&self.listing["installed"]);
        if installed.is_empty() {
            body = body.child(self.note("This project has no installed plugins.", false));
        }
        for (i, package) in installed.iter().enumerate() {
            body = body.child(self.package(package, Some(i), cx));
        }
        let engine = &self.listing["engine"];
        if !engine.is_null() {
            body = body.child(heading("Engine plugins")).child(self.note(
                "Engine plugins run with full access to this computer. Only trust code you know.",
                true,
            ));
            for plugin in rows(&engine["plugins"]) {
                let status = if plugin["needsTrust"] == true {
                    "Requires trust"
                } else if plugin["local"] == true {
                    "Local folder"
                } else {
                    "Trusted"
                };
                body = body.child(self.note(
                    format!("{}   {status}", text(&plugin["plugin"])),
                    plugin["needsTrust"] == true,
                ));
            }
            body = body.child(self.note(
                match text(&engine["runtime"]) {
                    "current" => "The project runtime is up to date.",
                    "stale" => "Rebuild the project runtime before Play.",
                    _ => "Build the project runtime before Play.",
                },
                engine["runtime"] != "current",
            ));
        }
        body.child(heading("Project packages")).child(
            div()
                .flex_none()
                .flex()
                .flex_wrap()
                .gap_2()
                .when(!installed.is_empty(), |b| {
                    b.child(self.change(Change::Update(None), cx))
                })
                .child(self.change(Change::Sync, cx))
                .when(self.listing["history"].as_u64().unwrap_or(0) > 0, |b| {
                    b.child(self.change(Change::Undo, cx))
                }),
        )
    }

    fn report(&self, mut body: Div) -> Div {
        body = body.child(heading("Plugin activity"));
        if self.diagnostics.is_empty() {
            body = body.child(self.note("No plugin calls recorded yet.", false));
        }
        for item in &self.diagnostics {
            body = body.child(self.note(item.clone(), false));
        }
        if !rows(&self.commands).is_empty() {
            body = body.child(heading("Commands"));
            for command in rows(&self.commands) {
                body = body.child(self.note(
                    format!("{}   {}", text(&command["name"]), text(&command["summary"])),
                    false,
                ));
            }
        }
        body
    }
}

impl Render for Plugins {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.dialog.is_none() {
            return self.dock_view(window, cx);
        }
        if !matches!(self.page, Page::Panels | Page::Data) {
            self.assets = None;
        }
        self.resize_forms(self.form_width(self.dialog_width), cx);
        let kit = &self.kit;
        let busy = !self.pending.is_empty();
        let mut top = div().flex_none().flex().flex_wrap().gap_2();
        if self.review.is_some() {
            top = top.child(heading("Review package changes"));
        } else {
            for (page, name) in [
                (Page::Installed, "Installed"),
                (Page::Add, "Add plugin"),
                (Page::Diagnostics, "Diagnostics"),
                (Page::Data, "Project data"),
                (Page::New, "New plugin"),
                (Page::Panels, "Panels"),
            ] {
                top = top.child(
                    frame::button(kit, name, false)
                        .when(page == self.page, |b| {
                            b.bg(kit.c("selection")).text_color(kit.c("accent"))
                        })
                        .when(!busy, |b| {
                            b.on_click(cx.listener(move |this, _, _, cx| {
                                if this.page == page {
                                    return;
                                }
                                this.page = page;
                                if matches!(page, Page::Data | Page::Panels) {
                                    cx.emit(Action::ShowData);
                                }
                                this.message.clear();
                                this.error.clear();
                                cx.notify();
                            }))
                        }),
                );
            }
        }
        let mut footer = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .children(self.assets_button(cx));
        let mut body = div().w_full().flex().flex_col().gap_2();
        if !self.error.is_empty() {
            body = body.child(div().text_color(kit.c("danger")).child(self.error.clone()));
        }
        if !self.message.is_empty() {
            body = body.child(self.note(self.message.clone(), false));
        }
        if busy {
            let label = if self
                .pending
                .values()
                .any(|q| matches!(q, Request::Panel(_)))
            {
                "Running plugin command…"
            } else if self.applying() {
                "Applying changes…"
            } else if self
                .pending
                .values()
                .any(|q| matches!(q, Request::Inspect { .. } | Request::Preview(_)))
            {
                "Checking package changes…"
            } else {
                "Checking project plugins…"
            };
            body = body.child(self.note(label, false));
        } else if let Some(review) = &self.review {
            body = body.child(heading(review.change.description()));
            if let Change::Install { package, .. } = &review.change {
                if let Some(package) = package {
                    body = body.child(self.package(package, None, cx));
                }
                body = body.child(self.note(
                    "Plugins may run code on this computer. Install only from sources you trust.",
                    true,
                ));
            }
            if review.change != Change::Undo {
                for line in model::changes(&review.result) {
                    body = body.child(line);
                }
                let kept = names(&review.result["keptRecords"]);
                if !kept.is_empty() {
                    body = body.child(self.note(format!("These records will remain in the project without their plugin. Play and Build may stop working.\n{kept}"),true));
                }
            }
            footer = footer
                .child(
                    frame::button(kit, "Back", false).on_click(cx.listener(|this, _, _, cx| {
                        this.review = None;
                        cx.notify();
                    })),
                )
                .child(
                    frame::button(kit, review.change.label(), true)
                        .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                );
        } else {
            body = match self.page {
                Page::Data => self.data_view(body, cx),
                Page::Panels => self.panels_view(body, None, cx),
                Page::New => self.create_view(body, cx),
                Page::Installed => self.installed(body,cx),
                Page::Diagnostics => self.report(body),
                Page::Add => body.child(heading("Package source"))
                    .child(self.note("Choose a folder containing plugin.json to read the plugin ID and preview its permissions.",false))
                    .child(div().flex().gap_2().items_center().child(self.source.clone()).child(frame::button(kit,"Browse…",false).on_click(cx.listener(|this,_,_,cx| this.browse(cx)))))
                    .child(heading("Other sources"))
                    .child(self.note("For archive:<zip>, git:<url>#<commit> or registry:<name>, enter the plugin ID below. Leave the source blank to search the project registries.",false))
                    .child(self.id.clone()),
            };
            if self.page == Page::Panels && !rows(&self.listing["panels"]).is_empty() {
                footer = footer.child(
                    frame::button(kit, "Dock", true)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Dock))),
                );
            }
            footer = footer.child(if self.page == Page::New {
                frame::button(kit, "Create plugin", true)
                    .on_click(cx.listener(|this, _, _, cx| this.create(cx)))
            } else if self.page == Page::Add {
                frame::button(kit, "Preview", true)
                    .on_click(cx.listener(|this, _, _, cx| this.add(cx)))
            } else {
                frame::button(kit, "Refresh", false)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
            });
        }
        if self.review.is_none() && !self.applying() {
            footer = footer.child(
                frame::button(kit, "Close", false)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Close))),
            );
        }
        let id = if self.review.is_some() {
            "plugins-review"
        } else {
            match self.page {
                Page::Installed => "plugins-installed",
                Page::Data => "plugins-data",
                Page::Panels => "plugins-panels",
                Page::Add => "plugins-add",
                Page::New => "plugins-new",
                Page::Diagnostics => "plugins-diagnostics",
            }
        };
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .gap_3()
            .text_size(px(13.))
            .child(top)
            .child(
                self.with_assets(
                    div()
                        .id(id)
                        .flex_1()
                        .min_h_0()
                        .list_scroll_y(window, cx)
                        .child(body),
                ),
            )
            .child(footer)
            .child(self.picker.clone())
    }
}
