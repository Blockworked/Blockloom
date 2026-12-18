use super::*;
use blockstitch_gpui::list_scroll::ListScroll;

pub(super) fn heading(value: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .font_weight(FontWeight::SEMIBOLD)
        .child(value.into())
}

fn action_button(
    kit: &Kit,
    id: impl Into<SharedString>,
    label: &'static str,
    primary: bool,
    enabled: bool,
) -> Stateful<Div> {
    let hover = kit.c(if primary { "accentHover" } else { "hover" });
    let accent = kit.c("accent");
    let id: SharedString = id.into();
    div()
        .id(id)
        .role(Role::Button)
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .flex_none()
        .h(px(34.))
        .px_3()
        .text_size(px(13.))
        .rounded(px(6.))
        .border_1()
        .border_color(kit.c(if primary { "accent" } else { "border" }))
        .bg(kit.c(if primary { "accent" } else { "panelRaised" }))
        .when(primary, |b| b.text_color(gpui::white()))
        .when(enabled, |b| {
            b.cursor_pointer()
                .hover(move |s| s.bg(hover))
                .focus_visible(move |s| {
                    s.border_color(if primary { gpui::white() } else { accent })
                })
                .tab_index(0)
        })
        .when(!enabled, |b| b.opacity(0.4).cursor(CursorStyle::Arrow))
        .child(label)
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

    fn catalog_row(
        &self,
        item: &Value,
        index: usize,
        busy: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let kit = &self.kit;
        let id = text(&item["id"]).to_owned();
        let name = text(&item["name"]).trim();
        let title = if name.is_empty() {
            id.clone()
        } else {
            name.to_owned()
        };
        let version = text(&item["version"]).trim();
        let heading_text = if version.is_empty() {
            title.clone()
        } else {
            format!("{title}   {version}")
        };
        let description = text(&item["description"]).trim();
        let publisher = model::catalog_publisher(item);
        let installed = model::catalog_installed(item);
        let update = model::catalog_update_available(item);
        let supported = model::catalog_supported(item);
        let tier = model::catalog_tier(text(&item["tier"]));
        let perms = model::catalog_permissions_summary(item);

        let open_id = id.clone();
        let mut left = div()
            .id(("catalog-open", index))
            .role(Role::Button)
            .aria_label(format!("Open {title}"))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(open_id.clone());
                this.error.clear();
                cx.notify();
            }))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(heading_text))
            .child(self.note(format!("By {publisher}"), false));
        if !description.is_empty() {
            left = left.child(div().text_size(px(12.)).child(description.to_owned()));
        }
        left = left.child(self.note(format!("{tier} · {perms}"), false));
        if let Some(ver) = installed {
            let status = if ver.is_empty() {
                "Installed".to_owned()
            } else {
                format!("Installed {ver}")
            };
            let status = if update {
                format!("{status}. Update available.")
            } else {
                status
            };
            left = left.child(self.note(status, false));
        }
        if !supported {
            left = left.child(self.note(
                format!(
                    "Unavailable on this machine. {}",
                    model::catalog_support_reason(item)
                ),
                true,
            ));
        }

        let can_act = supported && !busy;
        let action = if installed.is_some() && update {
            let click_id = id.clone();
            let button = action_button(
                kit,
                SharedString::from(format!("catalog-update-{index}")),
                "Update",
                false,
                can_act,
            );
            if can_act {
                button
                    .on_click(cx.listener(move |this, _, _, cx| this.catalog_update(&click_id, cx)))
            } else {
                button
            }
        } else if installed.is_some() {
            action_button(
                kit,
                SharedString::from(format!("catalog-installed-{index}")),
                "Installed",
                false,
                false,
            )
        } else {
            let click_id = id.clone();
            let button = action_button(
                kit,
                SharedString::from(format!("catalog-install-{index}")),
                "Install",
                true,
                can_act,
            );
            if can_act {
                button.on_click(
                    cx.listener(move |this, _, _, cx| this.catalog_install(&click_id, cx)),
                )
            } else {
                button
            }
        };

        div()
            .id(("catalog-card", index))
            .flex_none()
            .w_full()
            .flex()
            .items_start()
            .gap_2()
            .p_2()
            .border_1()
            .border_color(kit.c("borderSoft"))
            .rounded(px(8.))
            .bg(kit.c("panelRaised"))
            .child(left)
            .child(action)
    }

    fn catalog_detail(&self, item: &Value, busy: bool, cx: &Context<Self>) -> Stateful<Div> {
        let kit = &self.kit;
        let id = text(&item["id"]).to_owned();
        let name = text(&item["name"]).trim();
        let title = if name.is_empty() {
            id.clone()
        } else {
            name.to_owned()
        };
        let version = text(&item["version"]).trim();
        let publisher = model::catalog_publisher(item);
        let license = text(&item["license"]).trim();
        let license = if license.is_empty() {
            "Not listed"
        } else {
            license
        };
        let description = text(&item["description"]).trim();
        let tier = model::catalog_tier(text(&item["tier"]));
        let perms = model::catalog_permissions_summary(item);
        let capabilities = names(&item["capabilities"]);
        let capabilities = if capabilities.is_empty() {
            "None".to_owned()
        } else {
            capabilities
        };
        let categories = names(&item["categories"]);
        let categories = if categories.is_empty() {
            "None".to_owned()
        } else {
            categories
        };
        let installed = model::catalog_installed(item);
        let update = model::catalog_update_available(item);
        let supported = model::catalog_supported(item);
        let installed_line = match installed {
            Some(ver) if ver.is_empty() => "Installed".to_owned(),
            Some(ver) if update => format!("Installed {ver}. Update available."),
            Some(ver) => format!("Installed {ver}"),
            None => "Not installed".to_owned(),
        };

        let back = action_button(kit, SharedString::from("catalog-back"), "Back", false, true)
            .on_click(cx.listener(|this, _, _, cx| {
                this.selected = None;
                cx.notify();
            }));
        let title_row = div().flex().items_center().gap_2().child(back).child(
            div()
                .flex_1()
                .min_w_0()
                .font_weight(FontWeight::SEMIBOLD)
                .child(if version.is_empty() {
                    title.clone()
                } else {
                    format!("{title}   {version}")
                }),
        );
        let mut detail = div()
            .id("catalog-detail")
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .border_1()
            .border_color(kit.c("borderSoft"))
            .rounded(px(8.))
            .bg(kit.c("panelRaised"))
            .child(title_row)
            .child(heading("Description"));
        if description.is_empty() {
            detail = detail.child(self.note("No description.", false));
        } else {
            detail = detail.child(div().text_size(px(12.)).child(description.to_owned()));
        }
        detail = detail
            .child(self.note(format!("Publisher   {publisher}"), false))
            .child(self.note(format!("License   {license}"), false))
            .child(self.note(format!("Categories   {categories}"), false))
            .child(self.note(format!("Installed state   {installed_line}"), false))
            .child(heading("Permissions"))
            .child(self.note(capabilities, false))
            .child(self.note(format!("{tier} · {perms}"), false));
        if !supported {
            detail = detail.child(self.note(
                format!(
                    "Unavailable on this machine. {}",
                    model::catalog_support_reason(item)
                ),
                true,
            ));
        }

        let can_act = supported && !busy;
        let action = if installed.is_some() && update {
            let click_id = id.clone();
            let button = action_button(
                kit,
                SharedString::from("catalog-detail-action"),
                "Update",
                true,
                can_act,
            );
            if can_act {
                button
                    .on_click(cx.listener(move |this, _, _, cx| this.catalog_update(&click_id, cx)))
            } else {
                button
            }
        } else if installed.is_some() {
            action_button(
                kit,
                SharedString::from("catalog-detail-action"),
                "Installed",
                false,
                false,
            )
        } else {
            let click_id = id.clone();
            let button = action_button(
                kit,
                SharedString::from("catalog-detail-action"),
                "Install",
                true,
                can_act,
            );
            if can_act {
                button.on_click(
                    cx.listener(move |this, _, _, cx| this.catalog_install(&click_id, cx)),
                )
            } else {
                button
            }
        };
        detail.child(div().flex().justify_end().child(action))
    }

    fn catalog_view(&self, mut body: Div, busy: bool, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let loading = self
            .pending
            .values()
            .any(|request| matches!(request, Request::Catalog(_)));
        body = body.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .child(self.search.clone())
                .child(
                    action_button(
                        kit,
                        SharedString::from("catalog-refresh"),
                        "Refresh",
                        false,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.fetch_catalog(cx))),
                ),
        );
        if loading {
            body = body.child(self.note(
                if self.catalog.loaded {
                    "Refreshing the plugin catalog…"
                } else {
                    "Loading the plugin catalog…"
                },
                false,
            ));
        }
        if let Some(notice) = model::catalog_notice(&self.catalog, &self.catalog_error) {
            let mut row = div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(self.note(notice, true)));
            if !self.catalog_error.is_empty() {
                row = row.child(
                    action_button(
                        kit,
                        SharedString::from("catalog-retry"),
                        "Refresh",
                        false,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.fetch_catalog(cx))),
                );
            }
            body = body.child(row);
        }
        if let Some(item) = self
            .selected
            .as_deref()
            .and_then(|id| self.catalog.find(id))
        {
            return body.child(self.catalog_detail(item, busy, cx));
        }
        if !self.catalog.loaded {
            if !loading && self.catalog_error.is_empty() {
                body = body.child(self.note("Choose Refresh to load the plugin catalog.", false));
            }
            return body;
        }
        let matches = self.catalog.matching(&self.catalog_query);
        if matches.is_empty() {
            body = body.child(self.note(
                if self.catalog_query.trim().is_empty() {
                    "No plugins are available in the catalog."
                } else {
                    "No plugins match this search."
                },
                false,
            ));
        }
        for (index, item) in matches.into_iter().enumerate() {
            body = body.child(self.catalog_row(item, index, busy, cx));
        }
        body
    }

    fn engine_plan(&self) -> Option<model::EnginePlan> {
        let engine = &self.listing["engine"];
        if !engine.is_object() {
            return None;
        }
        if rows(&engine["plugins"]).is_empty() && text(&engine["runtime"]).trim().is_empty() {
            return None;
        }
        Some(model::engine_plan(
            engine,
            self.building_runtime(),
            &self.runtime_error,
        ))
    }

    fn engine_section(&self, mut body: Div, busy: bool, cx: &Context<Self>) -> Div {
        let Some(plan) = self.engine_plan() else {
            return body;
        };
        debug_assert!(
            plan.invariant_holds(),
            "engine plan warns without a build action or reason: {plan:?}"
        );
        let kit = &self.kit;
        body = body.child(heading("Engine plugins")).child(self.note(
            "Engine plugins run with full access to this computer. Only trust code you know.",
            true,
        ));
        if let Some(summary) = &plan.kit_summary {
            body = body.child(self.note(summary.clone(), false));
        }
        if let Some(warning) = &plan.kit_warning {
            body = body.child(self.note(warning.clone(), true));
        }
        for (i, plugin) in rows(&self.listing["engine"]["plugins"]).iter().enumerate() {
            let plugin_id = text(&plugin["plugin"]).to_owned();
            let needs = plugin["needsTrust"] == true;
            let status = if needs {
                "Requires trust"
            } else if plugin["local"] == true {
                "Local folder"
            } else {
                "Trusted"
            };
            let mut row = div()
                .id(("engine-plugin", i))
                .flex()
                .flex_none()
                .flex_wrap()
                .w_full()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.note(format!("{plugin_id}   {status}"), needs)),
                );
            if needs {
                let can_trust = !busy;
                let click_id = plugin_id.clone();
                let button = action_button(
                    kit,
                    SharedString::from(format!("engine-trust-{i}")),
                    "Trust",
                    false,
                    can_trust,
                );
                let button = if can_trust {
                    button.on_click(cx.listener(move |this, _, _, cx| this.trust(&click_id, cx)))
                } else {
                    button
                };
                row = row.child(button);
            }
            body = body.child(row);
        }
        if let Some(warning) = &plan.warning {
            body = body.child(self.note(warning.clone(), true));
        }
        if let Some(error) = &plan.error {
            body = body.child(
                div()
                    .w_full()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(kit.c("danger"))
                    .child(error.clone()),
            );
        }
        match &plan.action {
            model::EngineAction::Build { label } => {
                body = body.child(
                    div().flex().flex_none().child(
                        action_button(kit, SharedString::from("engine-build"), *label, true, true)
                            .on_click(cx.listener(|this, _, _, cx| this.build_runtime(cx))),
                    ),
                );
            }
            model::EngineAction::Blocked { label, reason } => {
                let mut row = div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(action_button(
                        kit,
                        SharedString::from("engine-build"),
                        *label,
                        false,
                        false,
                    ));
                if plan.kit_warning.as_deref() != Some(reason.as_str()) {
                    row = row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.note(reason.clone(), true)),
                    );
                }
                body = body.child(row);
            }
            model::EngineAction::Building { label } => {
                let progress = if self.runtime_step.trim().is_empty() {
                    model::BUILDING_RUNTIME.to_owned()
                } else if self.runtime_detail.trim().is_empty() {
                    self.runtime_step.clone()
                } else {
                    format!("{} · {}", self.runtime_step, self.runtime_detail)
                };
                body = body.child(
                    div()
                        .flex()
                        .flex_none()
                        .w_full()
                        .items_center()
                        .gap_2()
                        .child(action_button(
                            kit,
                            SharedString::from("engine-build"),
                            *label,
                            true,
                            false,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(kit.c("textDim"))
                                .child(progress),
                        ),
                );
            }
            model::EngineAction::UpToDate => {
                body = body.child(self.note("The project runtime is up to date.", false));
            }
        }
        body
    }

    fn installed(&self, mut body: Div, cx: &Context<Self>) -> Div {
        if self.listing.is_null() {
            return body;
        }
        let busy = self.action_pending();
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
        body = self.engine_section(body, busy, cx);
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
        body = body
            .child(heading("Diagnostics"))
            .child(heading("Plugin activity"));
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

    fn developer(&self, mut body: Div, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let browse = frame::button(kit, "Browse…", false)
            .on_click(cx.listener(|this, _, _, cx| this.browse(false, cx)));
        body = body
            .child(heading("Add plugin"))
            .child(self.note(
                "Local folder and path: plugins are for development and do not need trust. Choose a folder containing plugin.json to read the plugin ID and preview its permissions.",
                false,
            ))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(self.source.clone())
                    .child(browse),
            )
            .child(heading("Other sources"))
            .child(self.note(
                "Archive, Git or registry sources need a plugin ID. Enter archive:<zip>, git:<url>#<commit> or registry:<name>; leave the source blank to search the project registries.",
                false,
            ))
            .child(self.id.clone())
            .child(heading("New plugin"));
        let create = self.create_view(div().flex_none().flex().flex_col().gap_2(), cx);
        self.report(body.child(create))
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
        let busy = self.action_pending();
        let building_runtime = self.building_runtime();
        let trusting = self
            .pending
            .values()
            .any(|request| matches!(request, Request::Trust(_)));
        let keep_installed = matches!(self.page, Page::Installed) && (building_runtime || trusting);
        let mut top = div().flex_none().flex().flex_wrap().gap_2();
        if self.review.is_some() {
            top = top.child(heading("Review package changes"));
        } else {
            for (page, name) in [
                (Page::Browse, "Browse"),
                (Page::Installed, "Installed"),
                (Page::Panels, "Panels"),
                (Page::Data, "Project data"),
                (Page::Developer, "Developer"),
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
        if busy && !keep_installed {
            let label = if self
                .pending
                .values()
                .any(|q| matches!(q, Request::Panel(_)))
            {
                "Running plugin command…"
            } else if building_runtime {
                model::BUILDING_RUNTIME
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
            if busy && trusting && !building_runtime {
                body = body.child(self.note("Trusting plugin…", false));
            }
            body = match self.page {
                Page::Browse => self.catalog_view(body, busy, cx),
                Page::Installed => self.installed(body, cx),
                Page::Panels => self.panels_view(body, None, cx),
                Page::Data => self.data_view(body, cx),
                Page::Developer => self.developer(body, cx),
            };
            if self.page == Page::Panels && !rows(&self.listing["panels"]).is_empty() {
                footer = footer.child(
                    frame::button(kit, "Dock", true)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Dock))),
                );
            }
            if self.page == Page::Developer {
                footer = footer
                    .child(
                        frame::button(kit, "Refresh", false)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    )
                    .child(
                        frame::button(kit, "Create plugin", false)
                            .on_click(cx.listener(|this, _, _, cx| this.create(cx))),
                    )
                    .child(
                        frame::button(kit, "Preview", true)
                            .on_click(cx.listener(|this, _, _, cx| this.add(cx))),
                    );
            } else {
                footer = footer.child(
                    frame::button(kit, "Refresh", false)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                );
            }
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
                Page::Browse => "plugins-browse",
                Page::Installed => "plugins-installed",
                Page::Data => "plugins-data",
                Page::Panels => "plugins-panels",
                Page::Developer => "plugins-developer",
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
