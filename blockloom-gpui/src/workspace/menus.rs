//! Toolbar menus use the same commands, shortcuts and playback rules as search.
use super::{Editor, HEADER, PanelId, PanelKey, TABS, frame, tool};
use crate::sidebar;
use blockstitch_gpui::{
    label::{Elide, elide},
    popups::{MenuEvent, StitchMenu},
};
use blockstitch_view::popups::MenuItem;
use gpui::{prelude::*, *};

type Text = &'static str;
const WIDTH: f64 = 292.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Project,
    Create,
    Actor,
    Tools,
    Window,
}

impl Menu {
    fn title(self) -> Text {
        match self {
            Self::Project => "Project",
            Self::Create => "Create",
            Self::Actor => "Add actor",
            Self::Tools => "Tools",
            Self::Window => "Window",
        }
    }

    fn y(self, window: &Window) -> f32 {
        let lower = matches!(self, Self::Tools | Self::Window);
        (frame::inset(window) + HEADER + if lower { TABS } else { 0. }) as f32
    }
}

enum Choice {
    Command(Text),
    Shape(Text),
    Toggle(PanelId),
    DetachOrDock(PanelId),
    Page(usize),
    Divider,
}

type Row = (Choice, MenuItem);

fn item(choice: Choice, label: String, icon: &str) -> Row {
    (
        choice,
        MenuItem {
            text: label,
            icon_name: icon.into(),
            enabled: true,
            ..Default::default()
        },
    )
}

// StitchMenu doesn't scroll. Keep its final rows reachable even with many plugins.
fn page(rows: Vec<Row>, start: usize, height: f64) -> Vec<Row> {
    let capacity = ((height - 20.) / 34.) as usize;
    if rows.len() <= capacity {
        return rows;
    }
    let count = capacity.saturating_sub(2).max(1);
    let start = start.min(rows.len() - 1);
    let more = start + count < rows.len();
    let mut page: Vec<_> = rows.into_iter().skip(start).take(count).collect();
    if page.first().is_some_and(|(_, row)| row.separator) {
        page.remove(0);
    }
    if page.last().is_some_and(|(_, row)| row.separator) {
        page.pop();
    }
    if start > 0 {
        page.insert(
            0,
            item(
                Choice::Page(start.saturating_sub(count)),
                "Previous".into(),
                "chevron-up",
            ),
        );
    }
    if more {
        page.push(item(
            Choice::Page(start + count),
            "More".into(),
            "chevron-down",
        ));
    }
    page
}

impl Editor {
    pub(super) fn menu_button(&self, menu: Menu, cx: &Context<Self>) -> Stateful<Div> {
        let title = menu.title();
        let open = self
            .workspace
            .dock
            .menu
            .as_ref()
            .is_some_and(|view| view.read(cx).accessible_name.as_deref() == Some(title));
        let glyph = match menu {
            Menu::Create => "plus",
            Menu::Tools => "hammer",
            _ => "chevron-down",
        };
        tool(&self.kit, title, glyph, open, true)
            .when(glyph == "chevron-down", |b| b.flex_row_reverse())
            .tab_index(0)
            .aria_expanded(open)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let at = point(event.position().x - px(24.), px(menu.y(window)));
                this.toolbar_menu(menu, at, 0, window, cx);
            }))
    }

    pub(crate) fn choose_actor_shape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let x = (window.viewport_size().width - px(WIDTH as f32)) / 2.;
        self.toolbar_menu(
            Menu::Actor,
            point(x, px(Menu::Actor.y(window))),
            0,
            window,
            cx,
        );
    }

    fn toolbar_rows(&self, menu: Menu) -> Vec<Row> {
        let mut rows = vec![];
        let mut group = |commands: &[Text]| {
            if !rows.is_empty() {
                rows.push((Choice::Divider, MenuItem::separator()));
            }
            for &id in commands {
                if id == "editor.publish" && !crate::publish::enabled() {
                    continue;
                }
                rows.push((Choice::Command(id), self.command_item(id)));
            }
        };
        let checkpoint = !self.state["project"]["checkpoint"].is_null();
        match menu {
            Menu::Project if checkpoint => {
                group(&["editor.projectSettings", "editor.appSettings"]);
                group(&["save_project", "editor.export", "editor.build"]);
                group(&["close_project"]);
            }
            Menu::Project => {
                group(&["editor.projectSettings", "editor.appSettings"]);
                group(&["editor.multiplayer"]);
                group(&[
                    "save_project",
                    "editor.import",
                    "editor.export",
                    "editor.build",
                    "editor.publish",
                ]);
                let shared = &self.state["coedit"];
                if shared.is_null() {
                    group(&["editor.shareEdit", "editor.joinEdit"]);
                } else if shared["invite"].is_string() {
                    group(&["editor.shareEdit", "stop_edit"]);
                } else {
                    group(&["stop_edit"]);
                }
                group(&["close_project"]);
            }
            Menu::Actor | Menu::Create => {
                if menu == Menu::Create && !checkpoint {
                    group(&["editor.newImage", "editor.newModel"]);
                    group(&["editor.new2DScene", "editor.new3DScene"]);
                    rows.push((Choice::Divider, MenuItem::separator()));
                }
                let three = self.state["project"]["world"]["mode"] == "ThreeD";
                for &(name, shape) in sidebar::shapes(three, sidebar::checkpoint_scene(&self.state))
                {
                    let icon = match shape {
                        "Rect" => "square",
                        "Cuboid" => "box",
                        "Sphere" | "Circle" => "circle-dot",
                        "Image" => "image",
                        "Model" => "boxes",
                        "Tilemap" => "layout-grid",
                        "Plane" => "layers",
                        shape if shape.starts_with("corridor:") => "route",
                        _ => "plus",
                    };
                    rows.push(item(Choice::Shape(shape), format!("{name} actor"), icon));
                }
            }
            Menu::Tools if checkpoint => {
                group(&["editor.projectSettings", "editor.shortcuts"]);
            }
            Menu::Tools => {
                group(&[
                    "editor.scripts",
                    "editor.material",
                    "editor.terrain",
                    "editor.lighting",
                    "editor.simulation",
                    "editor.roomLayout",
                    "editor.creatureKit",
                    "editor.creatureSurfaces",
                    "editor.skillLab",
                ]);
                group(&["editor.plugins", "editor.ai"]);
                group(&["editor.blockRun", "run_tests", "close_runtime"]);
                group(&["editor.shortcuts"]);
            }
            Menu::Window => {
                group(&["editor.resetLayout", "editor.swapSidebars"]);
                rows.push((Choice::Divider, MenuItem::separator()));
                let plugins = PanelKey::declared(&self.state)
                    .into_iter()
                    .map(PanelId::plugin);
                let panels: Vec<_> = PanelId::BUILTINS
                    .into_iter()
                    .chain(plugins)
                    .filter(|panel| self.panel_available(panel))
                    .collect();
                for panel in &panels {
                    if let Some(title) = panel.title(&self.state)
                        && !self.workspace.dock.windows.contains_key(panel)
                    {
                        let verb = if self.panel_visible_anywhere(panel) {
                            "Hide"
                        } else {
                            "Show"
                        };
                        rows.push(item(
                            Choice::Toggle(panel.clone()),
                            format!("{verb} {title}"),
                            panel.icon(),
                        ));
                    }
                }
                rows.push((Choice::Divider, MenuItem::separator()));
                for panel in panels {
                    if let Some(title) = panel.title(&self.state) {
                        let (verb, icon) = if self.workspace.dock.windows.contains_key(&panel) {
                            ("Dock", "panel-left")
                        } else {
                            ("Detach", "external-link")
                        };
                        rows.push(item(
                            Choice::DetachOrDock(panel),
                            format!("{verb} {title}"),
                            icon,
                        ));
                    }
                }
            }
        }
        rows
    }

    fn toolbar_menu(
        &mut self,
        kind: Menu,
        at: Point<Pixels>,
        start: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let height = f64::from(window.viewport_size().height) - 2. * frame::inset(window);
        let (choices, mut items): (Vec<_>, Vec<_>) = page(self.toolbar_rows(kind), start, height)
            .into_iter()
            .unzip();
        let measure = self.kit.painter().measure;
        for item in &mut items {
            let room = WIDTH - 72. - measure.advance(&item.shortcut_text, 11., 400);
            item.text = elide(&item.text, room, Elide::Middle, |text| {
                measure.advance(text, 12., 400)
            });
        }
        let previous = window.focused(cx);
        let menu = cx.new(|cx| {
            let mut menu = StitchMenu::new(self.kit.clone(), items, at, window, cx);
            menu.width = WIDTH;
            menu.accessible_name = Some(kind.title().into());
            menu
        });
        cx.subscribe_in(
            &menu,
            window,
            move |this, source, event: &MenuEvent, window, cx| {
                if this.workspace.dock.menu.as_ref() != Some(source) {
                    return;
                }
                this.workspace.dock.menu = None;
                if let MenuEvent::Triggered(i) = event
                    && let Some(choice) = choices.get(*i)
                {
                    this.focus.focus(window, cx);
                    match choice {
                        Choice::Command(id) => this.run_action(id, window, cx),
                        Choice::Page(next) => this.toolbar_menu(kind, at, *next, window, cx),
                        Choice::Shape(shape) => {
                            let three = this.state["project"]["world"]["mode"] == "ThreeD";
                            if crate::commands::enabled(
                                "editor.addActor",
                                &this.state,
                                this.game.is_some(),
                            ) && sidebar::shapes(three, sidebar::checkpoint_scene(&this.state))
                                .iter()
                                .any(|(_, current)| current == shape)
                            {
                                if let Some(actors) = &this.actors {
                                    actors.update(cx, |actors, cx| actors.clear_search(cx));
                                }
                                if !this.workspace.editor_shown() {
                                    this.show_tab(super::Tab::Code, window, cx);
                                }
                                let (command, args) = sidebar::add_shape(shape);
                                this.request(command, args, cx);
                            }
                        }
                        Choice::Toggle(panel) => this.toggle_dock_panel(panel.clone(), window, cx),
                        Choice::DetachOrDock(panel) => {
                            if this.workspace.dock.windows.contains_key(panel) {
                                this.redock_dock_panel(panel, window, cx);
                            } else {
                                this.detach_dock_panel(panel.clone(), window, cx);
                            }
                        }
                        Choice::Divider => {}
                    }
                } else if let Some(focus) = &previous {
                    focus.focus(window, cx);
                }
                cx.notify();
            },
        )
        .detach();
        self.workspace.dock.menu_x = f64::from(at.x);
        self.workspace.dock.menu = Some(menu);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Choice, item, page};
    use blockstitch_view::popups::MenuItem;

    #[test]
    fn window_menu_keeps_every_panel_accessible_on_short_screens() {
        for height in [420., 572., 760., 1200.] {
            let mut at = 0;
            let mut found = vec![];
            loop {
                let mut rows = vec![];
                for i in 0..100 {
                    if i % 10 == 0 {
                        rows.push((Choice::Divider, MenuItem::separator()));
                    }
                    rows.push(item(
                        Choice::Toggle(super::PanelId::Assets),
                        i.to_string(),
                        "folder",
                    ));
                }
                let shown = page(rows, at, height);
                assert!(shown.len() as f64 * 34. + 10. <= height);
                let mut next = None;
                for (choice, row) in shown {
                    match choice {
                        Choice::Toggle(_) => found.push(row.text.parse::<usize>().unwrap()),
                        Choice::Page(index) if index > at => next = Some(index),
                        _ => {}
                    }
                }
                let Some(index) = next else { break };
                at = index;
            }
            assert_eq!(found, (0..100).collect::<Vec<_>>());
        }
    }
}
