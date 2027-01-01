//! A virtualized project folder. Listing and thumbnail I/O stay off the UI thread.
mod art;
mod art_file;
mod drawing;
mod model_builder;
pub(crate) use art::Art;
use art::ArtEvent;
mod audio;
mod image_info;
mod imports;
pub(crate) mod references;
mod sfx;
pub(crate) mod thumbnails;
pub(crate) mod use_asset;
use crate::{Editor, backend::Command, frame, workspace::tool};
use blockloom_core::assets::{AssetEntry, AssetKind, is_valid_name, parent_of};
use blockloom_core::pipeline::PipelineReport;
use blockstitch_gpui::controls::{ControlEvent, EditAction, Kit, StitchControl};
use blockstitch_view::controls::{Control, Field};
use gpui::{prelude::*, *};
use image_info::ImageAction;
use serde_json::{Value, json};
use std::{
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use thumbnails::Thumbnails;

#[derive(Clone, Copy, PartialEq)]
enum Op {
    List,
    Write,
    ReadRecipe,
    Bake,
    CheckDelete,
    Reveal,
    Image(ImageAction),
    Assign,
    ReadExposure,
    Exposure,
    Imports,
    Reimport,
}

enum Action {
    Art(bool, Option<String>),
    /// The Texture sets panel, on a folder or a material if one is named.
    Textures(Option<String>),
    Request(Command),
    Scene(String),
    Assign(String),
    Close,
}

#[derive(Clone, Copy, PartialEq)]
enum Draft {
    Folder,
    File,
    Scene,
    Lighting,
    Exposure,
    Rename,
    Delete(usize),
}

impl Draft {
    fn command(self, parent: &str, path: &str, text: &str) -> Result<Command, &'static str> {
        if let Self::Delete(_) = self {
            return Ok(("delete_asset", json!({"path":path})));
        }
        if self == Self::Exposure {
            let ev = text
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|v| (-16.0..=16.0).contains(v))
                .ok_or("Enter a number from -16 to 16 EV.")?;
            return Ok(("set_exposure_bias", json!({"path":path,"ev":ev})));
        }
        let mut name = text.trim().to_owned();
        if !is_valid_name(&name) {
            return Err("Enter a file name without slashes or a leading dot.");
        }
        match self {
            Self::Rename => Ok(("rename_asset", json!({"path":path,"name":name}))),
            Self::Folder => Ok(("create_asset_folder", json!({"parent":parent,"name":name}))),
            _ => {
                if self == Self::Scene && !name.to_lowercase().ends_with(".blockscene") {
                    name.push_str(".blockscene");
                }
                if self == Self::Lighting && !name.to_lowercase().ends_with(".blocklighting") {
                    name.push_str(".blocklighting");
                }
                Ok(("create_asset", json!({"parent":parent,"name":name})))
            }
        }
    }
}

fn can_move(path: &str, to: &str) -> bool {
    !path.is_empty() && path != to && parent_of(path) != to && !to.starts_with(&format!("{path}/"))
}

fn listing(folder: &str, query: &str) -> Command {
    let query = query.trim();
    if query.is_empty() {
        ("list_assets", json!({"path":folder}))
    } else {
        ("find_assets", json!({"query":query}))
    }
}

fn scene_command(state: &Value, path: &str) -> Option<Command> {
    if state["running"] == true || state["paused"] == true {
        return None;
    }
    let project = &state["project"];
    let scenes = project["scenes"].as_array()?;
    let stem = path.rsplit('/').next()?.rsplit_once('.')?.0;
    let scene = scenes.iter().find(|s| s["path"] == path).or_else(|| {
        scenes
            .iter()
            .find(|s| s["path"].is_null() && s["name"] == stem)
    });
    match scene {
        Some(s) if s["id"] == project["active_scene"] => None,
        Some(s) => Some(("set_active_scene", json!({"sceneId":s["id"]}))),
        None => Some(("import_scene", json!({"path":path}))),
    }
}

impl Editor {
    pub(crate) fn ensure_assets(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Assets> {
        if let Some(panel) = &self.assets {
            return panel.clone();
        }
        let root = self.state["project_path"]
            .as_str()
            .unwrap_or_default()
            .into();
        let panel = cx.new(|cx| Assets::new(self.kit.clone(), root, window, cx));
        cx.subscribe_in(
            &panel,
            window,
            |this, source, action: &Action, window, cx| {
                if this.assets.as_ref() != Some(source) {
                    return;
                }
                match action {
                    Action::Art(model, path) => {
                        this.open_art(*model, path.clone(), None, window, cx)
                    }
                    Action::Textures(path) => {
                        this.open_textures(path.iter().cloned().collect(), window, cx)
                    }
                    Action::Close => {
                        this.hide_panel(&crate::workspace::PanelId::Assets, window, cx)
                    }
                    Action::Request((name, args)) => this.request(name, args.clone(), cx),
                    Action::Assign(path) => {
                        let request = use_asset::command(&this.state, path);
                        source.update(cx, |panel, cx| match request {
                            Ok(cmd) => panel.send(Op::Assign, cmd, cx),
                            Err(error) => {
                                panel.error = Some(error);
                                cx.notify();
                            }
                        });
                    }
                    Action::Scene(path) => {
                        if let Some((name, args)) = scene_command(&this.state, path) {
                            this.request(name, args, cx);
                        } else if this.state["running"] == true || this.state["paused"] == true {
                            this.error = Some("Stop playback before switching scenes.".into());
                            cx.notify();
                        }
                    }
                }
            },
        )
        .detach();
        self.assets = Some(panel.clone());
        panel.update(cx, |p, cx| p.refresh(cx));
        panel
    }

    pub(super) fn toggle_assets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_dock_panel(crate::workspace::PanelId::Assets, window, cx);
    }
}

pub(super) struct Assets {
    kit: Rc<Kit>,
    search: Entity<StitchControl>,
    name: Entity<StitchControl>,
    folder: String,
    query: String,
    entries: Vec<AssetEntry>,
    references: Option<references::Index>,
    selected: String,
    selected_image: Option<usize>,
    playback: Option<audio::Playback>,
    baker: Option<sfx::Baker>,
    notice: Option<String>,
    imports: Option<imports::Imports>,
    thumbnails: Thumbnails,
    report: Option<PipelineReport>,
    choose_role: bool,
    scroll: UniformListScrollHandle,
    draft: Option<Draft>,
    error: Option<String>,
    pending: Option<(u64, Op)>,
    debounce: Option<Task<()>>,
    picking: bool,
    leaf_width: f64,
}
impl EventEmitter<Action> for Assets {}

fn field(
    kit: Rc<Kit>,
    label: &str,
    width: f64,
    window: &mut Window,
    cx: &mut Context<StitchControl>,
) -> StitchControl {
    let mut field = StitchControl::new(
        Control::Field(Field {
            placeholder_text: label.into(),
            enabled: true,
            ..Default::default()
        }),
        kit,
        window,
        cx,
    );
    field.size = Some((width, 27.));
    field.set_accessible_name(Some(label.into()), cx);
    field
}

impl Assets {
    fn new(
        kit: Rc<Kit>,
        root: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this, cx| this.thumbnails.reset(cx)).detach();
        let search = cx.new(|cx| field(kit.clone(), "Search all assets", 180., window, cx));
        let name = cx.new(|cx| field(kit.clone(), "Name", 222., window, cx));
        cx.subscribe(&search, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Edited(query) = event {
                if this.query == *query {
                    return;
                }
                this.query = query.clone();
                if this.references.is_some() {
                    this.filter_references(cx);
                    return;
                }
                this.pending = None;
                this.clear_listing(cx);
                this.selected.clear();
                this.error = None;
                this.debounce = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(180))
                        .await;
                    let _ = this.update(cx, |p, cx| p.refresh(cx));
                }));
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&name, |this, _, event: &ControlEvent, cx| {
            if matches!(event, ControlEvent::Accepted) {
                this.submit(cx);
            }
        })
        .detach();
        Self {
            kit,
            search,
            name,
            folder: String::new(),
            query: String::new(),
            entries: vec![],
            references: None,
            selected: String::new(),
            selected_image: None,
            playback: None,
            baker: None,
            notice: None,
            imports: None,
            thumbnails: Thumbnails::new(root),
            report: None,
            choose_role: false,
            scroll: UniformListScrollHandle::new(),
            draft: None,
            error: None,
            pending: None,
            debounce: None,
            picking: false,
            leaf_width: 0.,
        }
    }

    pub(crate) fn set_width(&mut self, width: f64, cx: &mut Context<Self>) {
        if (self.leaf_width - width).abs() >= 1. {
            self.leaf_width = width;
            cx.notify();
        }
    }

    pub(super) fn view_width(&self, window: &Window) -> f64 {
        if self.leaf_width > 0. {
            self.leaf_width
        } else {
            f64::from(window.viewport_size().width)
        }
    }

    pub(crate) fn stop_audio(&mut self) {
        self.playback = None;
    }

    pub(crate) fn editing(&self, window: &Window, cx: &App) -> bool {
        self.search.focus_handle(cx).is_focused(window)
            || self.name.focus_handle(cx).is_focused(window)
            || self
                .baker
                .as_ref()
                .is_some_and(|baker| baker.editing(window, cx))
    }

    pub(crate) fn set_kit(&mut self, kit: Rc<Kit>, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().unwrap_or_default();
        let name_text = self.name.read(cx).text().unwrap_or_default();
        if let Some(baker) = &mut self.baker {
            baker.set_kit(kit.clone(), window, cx);
        }
        self.kit = kit.clone();
        self.search = cx.new(|cx| {
            let mut control = field(kit.clone(), "Search all assets", 180., window, cx);
            control.set_text(&query, cx);
            control
        });
        self.name = cx.new(|cx| {
            let mut control = field(kit, "Name", 222., window, cx);
            control.set_text(&name_text, cx);
            control
        });
        cx.subscribe(&self.search, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Edited(query) = event {
                if this.query == *query {
                    return;
                }
                this.query = query.clone();
                if this.references.is_some() {
                    this.filter_references(cx);
                    return;
                }
                this.pending = None;
                this.clear_listing(cx);
                this.selected.clear();
                this.error = None;
                this.debounce = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(180))
                        .await;
                    let _ = this.update(cx, |p, cx| p.refresh(cx));
                }));
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&self.name, |this, _, event: &ControlEvent, cx| {
            if matches!(event, ControlEvent::Accepted) {
                this.submit(cx);
            }
        })
        .detach();
        cx.notify();
    }

    fn clear_listing(&mut self, cx: &mut Context<Self>) {
        self.entries.clear();
        self.thumbnails.reset(cx);
        self.select_image(None);
    }

    fn select_image(&mut self, selected: Option<usize>) {
        self.playback = None;
        self.selected_image = selected.filter(|&i| self.entries[i].kind == AssetKind::Image);
        self.report = None;
        self.choose_role = false;
    }

    fn busy(&self) -> bool {
        self.picking || self.pending.is_some_and(|(_, op)| op != Op::List)
    }

    fn send(&mut self, op: Op, (cmd, mut args): Command, cx: &mut Context<Self>) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if self.busy() {
            return;
        }
        self.debounce = None;
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        args["_assets"] = token.into();
        self.pending = Some((token, op));
        self.notice = None;
        self.error = None;
        let request = Action::Request((cmd, args));
        if matches!(op, Op::Image(_)) {
            let check = self
                .thumbnails
                .verify(self.selected_image, self.selected.clone(), cx);
            cx.spawn(async move |view, cx| {
                let result = check.await;
                let _ = view.update(cx, |this, cx| {
                    if this.pending != Some((token, op)) {
                        return;
                    }
                    match result {
                        Ok(()) => cx.emit(request),
                        Err(error) => this.receive(token, Err(error.into()), cx),
                    }
                });
            })
            .detach();
        } else {
            cx.emit(request);
        }
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.send(Op::List, listing(&self.folder, &self.query), cx);
    }

    pub(super) fn receive(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let Some((current, op)) = self.pending else {
            return;
        };
        if current != token {
            return;
        }
        self.pending = None;
        match result {
            Err(e) => {
                if op == Op::ReadRecipe {
                    self.baker = None;
                }
                if op == Op::List {
                    self.clear_listing(cx);
                    if !self.folder.is_empty() && self.query.trim().is_empty() {
                        self.go(String::new(), cx);
                        return;
                    }
                }
                self.error = Some(e);
            }
            Ok(value) => match op {
                Op::List => match serde_json::from_value::<Vec<AssetEntry>>(value) {
                    Ok(rows) => {
                        self.thumbnails.reset(cx);
                        self.entries = rows;
                        let selected = self.entries.iter().position(|e| e.path == self.selected);
                        self.select_image(selected);
                        if selected.is_none() {
                            self.selected.clear();
                        } else if selected.is_some_and(|i| self.entries[i].kind == AssetKind::Hdr) {
                            self.send(
                                Op::ReadExposure,
                                ("inspect_asset", json!({"path":self.selected})),
                                cx,
                            );
                        }
                        self.scroll
                            .scroll_to_item(selected.unwrap_or(0), ScrollStrategy::Top);
                    }
                    Err(e) => self.error = Some(format!("Cannot read this folder: {e}")),
                },
                Op::Write => {
                    self.selected = value
                        .as_str()
                        .or_else(|| value[0].as_str())
                        .unwrap_or_default()
                        .into();
                    self.draft = None;
                    self.refresh(cx);
                }
                Op::CheckDelete => {
                    if let Some(uses) = value.as_array() {
                        self.draft = Some(Draft::Delete(uses.len()));
                    } else {
                        self.error =
                            Some("Could not check references. Refresh and try again.".into());
                    }
                }
                Op::Image(action) => match action.report(value, &self.selected) {
                    Ok(report) => {
                        self.report = Some(report);
                        self.choose_role = false;
                    }
                    Err(error) => self.error = Some(error),
                },
                Op::Assign => {
                    self.refresh(cx);
                    if self.selected.ends_with(".sfx.json") {
                        self.notice = Some("Sound block added to My blocks.".into());
                    }
                }
                Op::ReadRecipe | Op::Bake => self.sound_reply(op, value, cx),
                Op::ReadExposure | Op::Exposure => {
                    self.draft = None;
                    if let Ok(report) = serde_json::from_value::<PipelineReport>(value) {
                        self.report = Some(report);
                    }
                }
                Op::Imports | Op::Reimport => self.import_reply(op, value, cx),
                Op::Reveal => {}
            },
        }
        cx.notify();
    }

    fn go(&mut self, folder: String, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.folder = folder;
        self.search.update(cx, |s, cx| s.set_text("", cx));
        self.query.clear();
        self.clear_listing(cx);
        self.selected.clear();
        self.draft = None;
        self.refresh(cx);
    }

    fn begin(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        self.playback = None;
        let exposure = self
            .report
            .as_ref()
            .filter(|r| r.path == self.selected)
            .map(|r| r.exposure_bias)
            .unwrap_or_default()
            .to_string();
        let text = match draft {
            Draft::Lighting => "New Lighting",
            Draft::Exposure => &exposure,
            Draft::Folder => "New folder",
            Draft::Scene => "New Scene",
            Draft::File => "notes.txt",
            Draft::Rename => self.selected.rsplit('/').next().unwrap_or_default(),
            Draft::Delete(_) => return,
        };
        self.draft = Some(draft);
        self.notice = None;
        self.error = None;
        self.name.update(cx, |field, cx| {
            field.set_text(text, cx);
            field.focus_handle(cx).focus(window, cx);
            field.edit(EditAction::SelectAll, cx);
        });
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.draft else {
            return;
        };
        let text = self.name.read(cx).text().unwrap_or_default();
        match draft.command(&self.folder, &self.selected, &text) {
            Ok(command) => self.send(
                if draft == Draft::Exposure {
                    Op::Exposure
                } else {
                    Op::Write
                },
                command,
                cx,
            ),
            Err(e) => {
                self.error = Some(e.into());
                cx.notify();
            }
        }
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import assets".into()),
        });
        self.picking = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let paths = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = this.update(cx, |p, cx| {
                p.picking = false;
                match paths {
                    Ok(Some(paths)) if !paths.is_empty() => p.send(
                        Op::Write,
                        ("import_assets", json!({"parent":p.folder,"paths":paths})),
                        cx,
                    ),
                    Err(e) => p.error = Some(format!("Couldn't select files: {e}")),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[derive(Clone)]
pub(crate) struct Drag {
    entry: AssetEntry,
    kit: Rc<Kit>,
    source: WeakEntity<Assets>,
    index: usize,
}

impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(self.kit.c("panelRaised"))
            .text_color(self.kit.c("text"))
            .text_size(px(13.))
            .rounded(px(6.))
            .px_3()
            .py_1()
            .child(self.entry.name.clone())
    }
}

fn glyph(kind: AssetKind) -> &'static str {
    use AssetKind::*;
    match kind {
        Folder => "folder",
        Image => "image",
        Audio => "music",
        Script => "file-code",
        Text => "file-text",
        Model => "box",
        Scene => "map",
        Lighting | Hdr => "sun",
        Light => "zap",
        Prefab => "package",
        Material => "palette",
        Environment => "cloud",
        Profile => "route",
        Screen => "app-window",
        Font => "file-type",
        Shader => "sparkles",
        _ => "file",
    }
}

fn size_label(bytes: u64) -> String {
    match bytes {
        ..1024 => format!("{bytes} B"),
        ..1048576 => format!("{:.0} KB", bytes as f64 / 1024.),
        _ => format!("{:.1} MB", bytes as f64 / 1048576.),
    }
}

impl Assets {
    fn target(&self, element: Stateful<Div>, path: String, cx: &Context<Self>) -> Stateful<Div> {
        let highlight = self.kit.c("selection");
        let folder = path.clone();
        element
            .drag_over::<Drag>(move |style, drag, _, _| {
                if can_move(&drag.entry.path, &folder) {
                    style.bg(highlight)
                } else {
                    style
                }
            })
            .on_drop(cx.listener(move |this, drag: &Drag, _, cx| {
                if drag.source.entity_id() == cx.entity_id()
                    && !drag.entry.protected
                    && can_move(&drag.entry.path, &path)
                {
                    this.send(
                        Op::Write,
                        ("move_asset", json!({"path":drag.entry.path,"parent":path})),
                        cx,
                    );
                }
            }))
    }

    fn row(&self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let kit = &self.kit;
        let entry = &self.entries[index];
        let path = entry.path.clone();
        let folder = entry.kind == AssetKind::Folder;
        let scene = entry.kind == AssetKind::Scene;
        let selected = path == self.selected;
        let kind = entry.kind;
        let hover = kit.c("hover");
        let name = if self.query.trim().is_empty() {
            entry.name.clone()
        } else {
            path.clone()
        };
        let editable = kind == AssetKind::Image
            || (kind == AssetKind::Model && matches!(self.thumbnails.get(index), Some(Ok(_))));
        let icon = match self.thumbnails.get(index) {
            Some(Ok(preview)) => img(preview.pixels.clone())
                .object_fit(ObjectFit::Contain)
                .size(px(24.))
                .into_any_element(),
            _ => frame::icon(
                kit,
                glyph(entry.kind),
                16.,
                if folder || selected {
                    "text"
                } else {
                    "textDim"
                },
            ),
        };
        let mut row = div()
            .id(("asset", index))
            .h(px(32.))
            .flex()
            .w_full()
            .px_2()
            .items_center()
            .border_b_1()
            .border_color(kit.c("borderSoft"))
            .gap_2()
            .cursor_pointer()
            .when(selected, |row| row.bg(kit.c("hover")))
            .when(!selected, |row| row.hover(move |s| s.bg(hover)))
            .child(
                div()
                    .size(px(24.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon),
            )
            .child(if self.references.is_some() {
                div()
                    .flex_1()
                    .min_w_0()
                    .line_height(px(14.))
                    .child(div().truncate().child(entry.name.clone()))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(kit.c("textDim"))
                            .child(parent_of(&entry.path)),
                    )
            } else {
                div().flex_1().min_w_0().truncate().child(name)
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if this.busy() || this.draft.is_some() {
                    return;
                }
                if this.selected != path {
                    this.notice = None;
                    this.select_image(Some(index));
                    this.selected = path.clone();
                    this.error = None;
                    if kind == AssetKind::Hdr && this.references.is_none() {
                        this.send(
                            Op::ReadExposure,
                            ("inspect_asset", json!({"path":path})),
                            cx,
                        );
                    }
                }
                if event.click_count() == 2 && this.references.is_none() {
                    if folder {
                        this.go(path.clone(), cx);
                    } else if scene {
                        cx.emit(Action::Scene(path.clone()));
                    } else if editable {
                        cx.emit(Action::Art(kind == AssetKind::Model, Some(path.clone())));
                    } else if kind == AssetKind::Audio {
                        this.toggle_audio(cx);
                    }
                }
                cx.notify();
            }));
        if self.busy() || self.draft.is_some() {
            return row;
        }
        if !entry.protected {
            row = row.on_drag(
                Drag {
                    entry: entry.clone(),
                    kit: kit.clone(),
                    source: cx.weak_entity(),
                    index,
                },
                |drag, _, window, cx| drag.begin(window, cx),
            );
        }
        if self.references.is_some() {
            return row;
        }
        if folder {
            row = self.target(row, entry.path.clone(), cx);
        }
        if !selected {
            if entry.uses > 0 {
                row = row.child(div().text_color(kit.c("textDim")).child(format!(
                    "{} reference{}",
                    entry.uses,
                    if entry.uses == 1 { "" } else { "s" }
                )));
            }
            return row.child(if folder {
                frame::icon(kit, "chevron-right", 14., "textDim")
            } else {
                div()
                    .text_color(kit.c("textDim"))
                    .child(size_label(entry.size))
                    .into_any_element()
            });
        }
        let recipe = kind == AssetKind::Text && entry.path.ends_with(".sfx.json");
        if recipe {
            let text = self.leaf_width == 0. || self.leaf_width >= 480.;
            row = row.child(
                tool(kit, "Edit a copy", "copy", false, text).on_click(cx.listener(
                    |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_baker(true, window, cx);
                    },
                )),
            );
        }
        let model = kind == AssetKind::Model;
        let width = if self.leaf_width > 0. {
            self.leaf_width
        } else {
            900.
        };
        let text = width
            >= match kind {
                AssetKind::Image => 1000.,
                _ if recipe => 480.,
                _ => 620.,
            };
        if editable {
            let (title, icon) = if model {
                ("Edit model", "box")
            } else {
                ("Edit drawing", "brush")
            };
            row = row.child(tool(kit, title, icon, false, text).on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(Action::Art(model, Some(this.selected.clone())));
                },
            )));
        }
        let material = blockloom_core::material_asset::is_material(&entry.path);
        if folder || material {
            let title = if folder {
                "Find texture sets"
            } else {
                "Texture set"
            };
            row = row.child(tool(kit, title, "image", false, text).on_click(cx.listener(
                |this, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(Action::Textures(Some(this.selected.clone())));
                },
            )));
        }
        if let Some((title, icon)) = use_asset::button(kind, &entry.path) {
            row = row.child(tool(kit, title, icon, false, text).on_click(cx.listener(
                |this, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(Action::Assign(this.selected.clone()));
                },
            )));
        } else if kind == AssetKind::Audio {
            let playing = self.playback.is_some();
            let (label, icon) = if playing {
                ("Stop preview", "square")
            } else {
                ("Play sound", "play")
            };
            row = row.child(tool(kit, label, icon, playing, true).on_click(cx.listener(
                |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_audio(cx);
                },
            )));
        } else if kind == AssetKind::Hdr && self.report.is_some() {
            row = row.child(
                tool(kit, "Exposure bias", "sun", false, true).on_click(cx.listener(
                    |this, _, window, cx| {
                        cx.stop_propagation();
                        this.begin(Draft::Exposure, window, cx);
                    },
                )),
            );
        } else if folder || scene {
            row = row.child(
                tool(
                    kit,
                    if folder { "Open folder" } else { "Open scene" },
                    "arrow-right",
                    false,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if folder {
                        this.go(this.selected.clone(), cx);
                    } else {
                        cx.emit(Action::Scene(this.selected.clone()));
                    }
                })),
            );
        }
        row = row
            .child(
                tool(kit, "Copy path", "copy", false, false).on_click(cx.listener(
                    |this, _, _, cx| {
                        cx.stop_propagation();
                        cx.write_to_clipboard(ClipboardItem::new_string(this.selected.clone()));
                    },
                )),
            )
            .child(
                tool(kit, "Show in file manager", "external-link", false, false).on_click(
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.send(
                            Op::Reveal,
                            ("open_asset_location", json!({"path":this.selected})),
                            cx,
                        );
                    }),
                ),
            );
        if !entry.protected {
            row = row
                .child(
                    tool(kit, "Rename", "pencil", false, false).on_click(cx.listener(
                        |this, _, window, cx| {
                            cx.stop_propagation();
                            this.begin(Draft::Rename, window, cx);
                        },
                    )),
                )
                .child(
                    tool(kit, "Delete", "trash-2", false, false).on_click(cx.listener(
                        |this, _, _, cx| {
                            cx.stop_propagation();
                            this.send(
                                Op::CheckDelete,
                                ("asset_used_by", json!({"path":this.selected})),
                                cx,
                            );
                        },
                    )),
                );
        }
        row
    }

    fn toolbar(&self, window: &Window, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let wide = self.view_width(window) > 1290.;
        let mut bar = div()
            .h(px(38.))
            .flex_none()
            .px_2()
            .gap_1()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(kit.c("borderSoft"));
        if self.busy() {
            return bar.child(if self.picking {
                "Choose files to import…"
            } else {
                "Working…"
            });
        }
        if let Some(draft) = self.draft {
            let delete = matches!(draft, Draft::Delete(_));
            if let Draft::Delete(uses) = draft {
                let folder = self
                    .entries
                    .iter()
                    .any(|e| e.path == self.selected && e.kind == AssetKind::Folder);
                bar = bar.child(div().flex_1().min_w_0().truncate().child(format!(
                    "Delete {}{}?",
                    self.selected,
                    if folder { " and all contents" } else { "" }
                )));
                if uses > 0 {
                    bar = bar.child(div().text_color(kit.c("danger")).child(format!(
                        "{uses} reference{} will break",
                        if uses == 1 { "" } else { "s" }
                    )));
                }
            } else {
                bar = bar
                    .child(match draft {
                        Draft::Folder => "New folder",
                        Draft::Scene => "New scene",
                        Draft::Exposure => "Exposure bias (EV)",
                        Draft::Lighting => "New lighting",
                        Draft::Rename => "Rename",
                        _ => "New file",
                    })
                    .child(self.name.clone())
                    .child(div().flex_1());
            }
            let accept = if delete {
                "Delete"
            } else if draft == Draft::Exposure {
                "Apply"
            } else if draft == Draft::Rename {
                "Rename"
            } else {
                "Create"
            };
            return bar
                .child(
                    frame::button(kit, "Cancel", false)
                        .h(px(28.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.draft = None;
                            this.error = None;
                            cx.notify();
                        })),
                )
                .child(
                    frame::button(kit, accept, !delete)
                        .h(px(28.))
                        .when(delete, |s| {
                            s.bg(kit.c("dangerBackground")).text_color(kit.c("danger"))
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                );
        }
        bar = bar.child(
            self.target(
                tool(kit, "Project root", "folder", false, false)
                    .on_click(cx.listener(|this, _, _, cx| this.go(String::new(), cx))),
                String::new(),
                cx,
            ),
        );
        if !self.folder.is_empty() {
            bar =
                bar.child(self.target(
                    tool(kit, "Up one folder", "chevron-up", false, false).on_click(
                        cx.listener(|this, _, _, cx| this.go(parent_of(&this.folder), cx)),
                    ),
                    parent_of(&self.folder),
                    cx,
                ));
        }
        let label = if !self.query.trim().is_empty() {
            format!(
                "{} result{}",
                self.entries.len(),
                if self.entries.len() == 1 { "" } else { "s" }
            )
        } else if self.folder.is_empty() {
            "Assets".into()
        } else {
            self.folder.clone()
        };
        bar = bar.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(label),
        );
        if self.query.trim().is_empty() {
            for (model, title, icon) in
                [(false, "New drawing", "brush"), (true, "New model", "box")]
            {
                bar = bar.child(
                    tool(kit, title, icon, false, self.view_width(window) > 730.).on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(Action::Art(model, None))),
                    ),
                );
            }
            for (mode, title, icon) in [
                (Draft::Folder, "New folder", "folder-plus"),
                (Draft::File, "New file", "file-plus"),
                (Draft::Scene, "New scene", "map"),
                (Draft::Lighting, "New lighting", "sun"),
            ] {
                bar = bar.child(tool(kit, title, icon, false, wide).on_click(
                    cx.listener(move |this, _, window, cx| this.begin(mode, window, cx)),
                ));
            }
            bar = bar.child(
                tool(kit, "Sound effects", "volume-2", false, wide).on_click(
                    cx.listener(|this, _, window, cx| this.open_baker(false, window, cx)),
                ),
            );
            bar = bar.child(
                tool(kit, "Texture sets", "image", false, wide)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Textures(None)))),
            );
            bar = bar.child(
                tool(
                    kit,
                    "Import",
                    "upload",
                    false,
                    self.view_width(window) > 760.,
                )
                .on_click(cx.listener(|this, _, _, cx| this.import(cx))),
            );
        } else {
            bar = bar.child(
                tool(kit, "Clear search", "x", false, true)
                    .on_click(cx.listener(|this, _, _, cx| this.go(this.folder.clone(), cx))),
            );
        }
        bar.child(
            tool(kit, "Plugin imports", "plug-zap", false, wide)
                .on_click(cx.listener(|this, _, _, cx| this.open_imports(cx))),
        )
        .child(self.search.clone())
        .child(
            tool(kit, "Refresh assets", "refresh-cw", false, false)
                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
        )
    }
}

impl Render for Assets {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let body = div().flex_1().min_w_0().min_h_0().overflow_hidden();
        let body = if self.entries.is_empty() {
            body.flex()
                .items_center()
                .justify_center()
                .text_color(kit.c("textDim"))
                .child(if self.pending.is_some() || self.debounce.is_some() {
                    "Loading…"
                } else if self.query.trim().is_empty() {
                    "This folder is empty."
                } else {
                    "No matching assets."
                })
        } else {
            body.child(
                blockstitch_gpui::list_scroll::vertical_list(
                    uniform_list(
                        "asset-rows",
                        self.entries.len(),
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            this.thumbnails.load_visible(
                                &this.entries,
                                this.selected_image,
                                range.clone(),
                                cx,
                            );
                            range.map(|i| this.row(i, cx)).collect()
                        }),
                    ),
                    &self.scroll,
                    window,
                    cx,
                )
                .size_full(),
            )
        };
        if self.references.is_some() {
            return self.reference_view(body, cx);
        }
        div()
            .id("assets-panel")
            .size_full()
            .flex()
            .flex_col()
            .bg(kit.c("panel"))
            .text_size(px(12.))
            .overflow_hidden()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && !this.busy() {
                    if this.imports.is_some() {
                        this.close_imports(cx);
                    } else if this.playback.take().is_some() {
                        cx.notify();
                    } else if this.baker.take().is_some() || this.draft.take().is_some() {
                        this.error = None;
                        cx.notify();
                    } else if !this.query.is_empty() {
                        this.go(this.folder.clone(), cx);
                    } else {
                        cx.emit(Action::Close);
                    }
                    cx.stop_propagation();
                }
            }))
            .when_some(self.imports.as_ref(), |panel, imports| {
                panel.child(self.import_view(imports, window, cx))
            })
            .when_some(self.baker.as_ref(), |panel, baker| {
                panel.child(self.baker_view(baker, window, cx))
            })
            .when(self.imports.is_none() && self.baker.is_none(), |panel| {
                panel.child(
                    div()
                        .id("assets-tools")
                        .flex()
                        .flex_none()
                        .w_full()
                        .overflow_x_scroll()
                        .child(self.toolbar(window, cx).min_w_full()),
                )
            })
            .when_some(self.error.as_ref(), |s, msg| {
                s.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_color(kit.c("danger"))
                        .child(msg.clone()),
                )
            })
            .when_some(self.notice.as_ref(), |s, msg| {
                s.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_color(kit.c("textDim"))
                        .child(msg.clone()),
                )
            })
            .when(self.imports.is_none() && self.baker.is_none(), |panel| {
                panel.child(
                    div().flex().flex_1().min_h_0().child(body).when_some(
                        self.selected_image
                            .filter(|_| self.view_width(window) >= 640.),
                        |row, index| row.child(self.image_info(index, window, cx)),
                    ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Draft, can_move, listing, scene_command};
    use serde_json::json;

    #[test]
    fn lighting_and_exposure_drafts_preserve_names_and_require_finite_stops() {
        assert_eq!(
            Draft::Lighting.command("assets", "", "Dawn").unwrap(),
            (
                "create_asset",
                json!({"parent":"assets","name":"Dawn.blocklighting"})
            )
        );
        assert_eq!(
            Draft::Exposure.command("", "sky.exr", "-1.5").unwrap(),
            ("set_exposure_bias", json!({"path":"sky.exr","ev":-1.5}))
        );
        for invalid in ["NaN", "inf", "17", ""] {
            assert!(Draft::Exposure.command("", "sky.exr", invalid).is_err());
        }
    }

    #[test]
    fn moves_reject_current_folder_and_descendants_but_allow_similar_names() {
        assert!(!can_move("assets/ui", "assets"));
        assert!(!can_move("assets/ui", "assets/ui"));
        assert!(!can_move("assets/ui", "assets/ui/icons"));
        assert!(can_move("assets/ui", "assets/ui2"));
        assert!(can_move("assets/ui", ""));
        assert!(!can_move("assets", ""));
    }

    #[test]
    fn search_and_drafts_use_the_right_folder() {
        assert_eq!(
            listing("art", "  hero  "),
            ("find_assets", json!({"query":"hero"}))
        );
        assert_eq!(listing("art", " "), ("list_assets", json!({"path":"art"})));
        assert!(Draft::File.command("art", "", "../bad").is_err());
        for name in [" Cave ", "Cave.blockscene"] {
            assert_eq!(
                Draft::Scene.command("levels", "", name).unwrap(),
                (
                    "create_asset",
                    json!({"parent":"levels","name":"Cave.blockscene"})
                )
            );
        }
        assert_eq!(
            Draft::Rename
                .command("art", "other/test.png", "new.png")
                .unwrap(),
            (
                "rename_asset",
                json!({"path":"other/test.png","name":"new.png"})
            )
        );
    }

    #[test]
    fn scene_files_respect_playback_and_resolve_by_path_before_name() {
        let mut state = json!({"project":{"active_scene":"a","scenes":[{"name":"Cave","id":"a"},{"name":"Cave","id":"b","path":"maps/Cave.blockscene"}]}});
        let path = "maps/Cave.blockscene";
        assert_eq!(
            scene_command(&state, path),
            Some(("set_active_scene", json!({"sceneId":"b"})))
        );
        assert!(scene_command(&state, "Cave.blockscene").is_none());
        assert_eq!(
            scene_command(&state, "Beach.blockscene").unwrap().0,
            "import_scene"
        );
        for lock in ["paused", "running"] {
            state[lock] = true.into();
            assert!(scene_command(&state, path).is_none());
            state[lock] = false.into();
        }
    }
}
