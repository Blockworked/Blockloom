//! Host declared text, resource forms and command buttons without loading plugin UI code.
use super::{Page, Plugins, Request, frame, preview, records, rows, text, view::heading};
mod scene;
use blockstitch_gpui::property_form::{PropertyEvent, StitchPropertyForm};
use blockstitch_view::property_form::PropertyForm;
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// The widest or tallest picture a command answer may carry.
const MAX_PICTURE_EDGE: u64 = 1024;

/// A picture a command answered with, drawn under its Run button.
pub(super) struct Picture {
    pub(super) caption: Option<String>,
    image: Arc<RenderImage>,
    width: u32,
    height: u32,
}

/// The `picture` in a command's answer, if it has one: `width`, `height` and
/// `rgb`, six hex digits for each pixel, rows top down.
pub(super) fn picture(answer: &Value) -> Result<Option<Picture>, String> {
    let Some((width, height, bgra)) = bgra(&answer["picture"])? else {
        return Ok(None);
    };
    let bad = "The command answered with a picture the editor can't draw.";
    let frame = image::RgbaImage::from_raw(width, height, bgra).ok_or(bad)?;
    let frame = if answer["picture"]["sampling"] == "nearest" {
        cell_image(frame)
    } else {
        frame
    };
    Ok(Some(Picture {
        caption: None,
        image: Arc::new(RenderImage::new(vec![image::Frame::new(frame)])),
        width,
        height,
    }))
}

// GPUI filters enlarged images. Repeat each cell at an integer scale before fitting the panel.
fn cell_image(frame: image::RgbaImage) -> image::RgbaImage {
    let (w, h) = frame.dimensions();
    let scale = MAX_PICTURE_EDGE as u32 / w.max(h);
    if scale < 2 {
        return frame;
    }
    image::imageops::resize(&frame, w * scale, h * scale, image::imageops::Nearest)
}

/// A picture's size and its pixels as GPUI takes them, in BGRA.
fn bgra(picture: &Value) -> Result<Option<(u32, u32, Vec<u8>)>, String> {
    if picture.is_null() {
        return Ok(None);
    }
    let bad = || "The command answered with a picture the editor can't draw.".to_string();
    let edge = |key: &str| {
        picture[key]
            .as_u64()
            .filter(|n| (1..=MAX_PICTURE_EDGE).contains(n))
            .ok_or_else(bad)
    };
    let (width, height) = (edge("width")?, edge("height")?);
    let rgb = picture["rgb"].as_str().ok_or_else(bad)?.as_bytes();
    // Digits only: a parse alone would take a sign as part of a byte.
    if rgb.len() as u64 != width * height * 6 || !rgb.iter().all(u8::is_ascii_hexdigit) {
        return Err(bad());
    }
    let mut pixels = Vec::with_capacity(rgb.len() / 6 * 4);
    for pixel in rgb.as_chunks::<6>().0 {
        let byte = |i: usize| {
            std::str::from_utf8(&pixel[i..i + 2])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or_else(bad)
        };
        pixels.extend([byte(4)?, byte(2)?, byte(0)?, 255]);
    }
    Ok(Some((width as u32, height as u32, pixels)))
}

fn items(panel: &Value) -> &[Value] {
    rows(&panel["panel"]["items"])
}

fn command_form(state: &Value, panel: &Value, index: usize) -> Option<PropertyForm> {
    let item = items(panel).get(index)?;
    let command = item["command"].as_str()?;
    let plugin = panel["plugin"].as_str()?;
    if item["kind"] != "command"
        || command.is_empty()
        || command.contains('/')
        || plugin.is_empty()
        || plugin.contains('/')
    {
        return None;
    }
    let mut fields = panel["commands"][command]["args"].as_array()?.clone();
    let mut args = json!({});
    for field in &mut fields {
        if let Some(value) = field.get("default") {
            args[field["name"].as_str()?] = value.clone();
        }
        records::choices(field, state, plugin);
    }
    Some(PropertyForm::new(fields, args))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Restore {
    Undo,
    Discard,
}

#[derive(Debug)]
pub(super) struct Call {
    panel: Value,
    index: usize,
    args: Value,
    scene_drag: Option<u64>,
    pub(super) apply: Option<Value>,
    /// Another command of the same plugin, run for this item's board.
    command: Option<String>,
    scope: Option<Box<preview::Scope>>,
    pub(super) restore: Option<Restore>,
}

impl Call {
    pub(super) fn new(panel: &Value, index: usize, args: Value) -> Self {
        Self {
            panel: panel.clone(),
            index,
            args,
            scene_drag: None,
            apply: None,
            command: None,
            scope: None,
            restore: None,
        }
    }

    /// A call for item `index`'s board that runs `command` of the same
    /// plugin, such as one that sets a card's value; its answer lands on
    /// the item's board as the item's own would.
    pub(super) fn edit(panel: &Value, index: usize, command: &str, args: Value) -> Self {
        Self {
            command: Some(command.to_string()),
            ..Self::new(panel, index, args)
        }
    }

    /// Worked out beside the editor, to be looked at before it changes anything.
    pub(super) fn is_proposal(&self) -> bool {
        self.apply.is_none() && output(&self.panel, self.index)
    }

    pub(super) fn is_scene(&self) -> bool {
        scene::inspector(&self.panel).is_some()
    }

    pub(super) fn is_edit(&self) -> bool {
        self.command.is_some()
    }

    pub(super) fn inherits_draft(&self) -> bool {
        !self.is_edit() && !preview::paired(&self.panel, self.index)
    }

    pub(super) fn board_preview(&self) -> Option<usize> {
        preview::preview_for(&self.panel, self.index)
    }

    pub(super) fn source<'a>(&self, value: &'a Value) -> Result<Option<&'a str>, String> {
        preview::source(&self.args, value)
    }

    pub(super) fn caption(&self, token: u64, answer: &Value) -> Result<Option<String>, String> {
        if preview::board_for(&self.panel, self.index).is_none() {
            return Ok(None);
        }
        let revision = self.scope.as_ref().and_then(|s| s.draft.as_ref());
        preview::caption(token, &self.args, answer, revision).map(Some)
    }

    pub(super) fn origin(&self) -> (Value, usize) {
        (self.panel.clone(), self.index)
    }

    pub(super) fn name(&self) -> String {
        format!(
            "{}/{}",
            text(&self.panel["plugin"]),
            text(&self.panel["panel"]["items"][self.index]["command"])
        )
    }

    pub(super) fn current(&self, state: &Value) -> bool {
        state["running"] != true
            && self
                .scope
                .as_ref()
                .is_none_or(|s| s.project == std::path::Path::new(text(&state["project_path"])))
            && state["paused"] != true
            && rows(&state["plugins"]["panels"]).contains(&self.panel)
            && command_form(state, &self.panel, self.index).is_some()
    }

    pub(super) fn command(&self) -> (&'static str, Value) {
        let name = match &self.command {
            Some(command) => format!("{}/{command}", text(&self.panel["plugin"])),
            None => self.name(),
        };
        if let Some(expected) = &self.apply {
            return (
                "plugin_apply_output",
                json!({"command":name,"args":self.args,"expected":expected}),
            );
        }
        let mut request = json!({"command": name, "args": self.args});
        if let Some(drag) = self.scene_drag {
            request["_scene_drag"] = drag.into();
        }
        ("plugin_call", request)
    }
}

struct Offer {
    summary: String,
    review: Value,
    picture: Option<Picture>,
}

// Keep the confirmation beside the picture when the form can fit both.
fn review_size(available: f32, width: u32, height: u32) -> (bool, f32, f32) {
    // More detail than the small view can show: give it the form's width.
    if width >= height && width > 240 {
        let times = (available / width as f32).floor().clamp(1., 2.);
        let wide = available.min(width as f32 * times);
        return (false, wide, (wide * height as f32 / width as f32).max(1.));
    }
    let paired = available >= 400.;
    let max = if paired { available * 0.4 } else { available };
    let edge = max.min((width.max(height) as f32 * 2.).clamp(144., 240.));
    let scale = edge / width.max(height) as f32;
    (
        paired,
        (width as f32 * scale).max(1.),
        (height as f32 * scale).max(1.),
    )
}

fn output(panel: &Value, j: usize) -> bool {
    let command = text(&panel["panel"]["items"][j]["command"]);
    panel["commands"][command]["editor_output"].is_object()
}

struct Draft {
    preset: Value,
    version: u64,
    latest: u64,
    offer: Option<Offer>,
    view: Entity<StitchPropertyForm>,
    _edits: Subscription,
}

#[derive(Default)]
pub(super) struct Panels {
    scene: scene::Inspector,
    pub(super) selected: usize,
    // Separate drafts for repeated commands, including those in different panels.
    drafts: HashMap<(usize, usize), Draft>,
    pub(super) definitions: Vec<Value>,
    pub(super) playing: bool,
    /// The last picture each `plugin/command` answered with.
    pictures: HashMap<String, Picture>,
    /// The last node board each `plugin/command` answered with.
    pub(super) boards: HashMap<String, super::board::BoardState>,
    pub(super) graphs: super::graphs::Graphs,
    pub(super) solids: HashMap<(usize, usize), super::solids::Slot>,
    scrolls: HashMap<usize, ScrollHandle>,
    /// The review that just arrived, to be brought into view once.
    reveal: Option<((usize, usize), ScrollAnchor)>,
}

impl Panels {
    pub(super) fn scroll(&mut self) -> ScrollHandle {
        self.scrolls.entry(self.selected).or_default().clone()
    }

    pub(super) fn take_reveal(&mut self) -> Option<ScrollAnchor> {
        self.reveal.take().map(|(_, anchor)| anchor)
    }

    pub(super) fn scroll_scale(&self) -> f64 {
        // A pending preview or review can collapse the list mid-glide. Scroll these forms directly.
        if self.definitions.get(self.selected).is_some_and(|panel| {
            (0..items(panel).len())
                .any(|i| output(panel, i) || preview::board_for(panel, i).is_some())
        }) {
            0.
        } else {
            1.
        }
    }

    pub(super) fn answered(
        &mut self,
        call: &Call,
        token: u64,
        answer: &Value,
    ) -> Result<(), String> {
        if self.scene.is_current(call, token) {
            self.scene.set(&answer["sheet"]);
        }
        let mut picture = picture(answer)?;
        if let Some(image) = &mut picture {
            image.caption = call.caption(token, answer)?;
        }
        if output(&call.panel, call.index) {
            // Repeated controls must each show the picture that belongs to their own review.
            if let Some(scope) = &call.scope
                && let Some(form) = self.drafts.get_mut(&(scope.panel, call.index))
            {
                form.offer = Some(Offer {
                    summary: text(&answer["summary"]).to_owned(),
                    review: answer["review"].clone(),
                    picture,
                });
                if scope.draft.is_none() {
                    let anchor = ScrollAnchor::for_handle(self.scroll());
                    self.reveal = Some(((scope.panel, call.index), anchor));
                }
            }
        } else if let Some(image) = picture {
            self.pictures.insert(call.name(), image);
        } else {
            self.pictures.remove(&call.name());
        }
        Ok(())
    }

    pub(super) fn submitted(&mut self, call: &Call, token: u64) {
        self.scene.submitted(call, token);
        if let Some(scope) = &call.scope
            && let Some(draft) = self.drafts.get_mut(&(scope.panel, call.index))
        {
            draft.latest = token;
            draft.offer = None;
            self.pictures.remove(&call.name());
        }
    }

    pub(super) fn accepts(&self, call: &Call, token: u64, folder: &std::path::Path) -> bool {
        if scene::is_read(call) {
            return !self.playing && self.scene.is_current(call, token);
        }
        let Some(scope) = &call.scope else {
            return true;
        };
        let Some(form) = self.drafts.get(&(scope.panel, call.index)) else {
            return false;
        };
        !self.playing
            && self.selected == scope.panel
            && self.definitions.get(scope.panel) == Some(&call.panel)
            && scope.matches(folder, form.version, form.latest, token, |rev| {
                self.boards
                    .get(&rev.board)
                    .is_some_and(|board| board.matches(rev))
            })
    }

    pub(super) fn views(&self) -> impl Iterator<Item = &Entity<StitchPropertyForm>> {
        self.drafts
            .values()
            .map(|draft| &draft.view)
            .chain(self.boards.values().flat_map(|b| b.values()))
            .chain(self.graphs.values().filter_map(|slot| match slot {
                super::graphs::Slot::Ready(graph) => graph.params.as_ref(),
                super::graphs::Slot::Broken(_) => None,
            }))
            .chain(self.solids.values().filter_map(super::solids::Slot::form))
    }

    /// An unsaved draft on a board of `plugin` other than `own`'s, which a
    /// sibling command with an empty `text` argument runs on instead.
    pub(super) fn draft_of(&self, plugin: &str, own: &str) -> Option<String> {
        let prefix = format!("{plugin}/");
        self.boards
            .iter()
            .filter(|(key, _)| key.starts_with(&prefix) && key.as_str() != own)
            .find_map(|(_, board)| board.draft.clone())
    }
}

impl Plugins {
    pub(super) fn load_panels(&mut self, state: &Value, cx: &mut Context<Self>) {
        let solo_key = self.solo_key().cloned();
        let is_host = self.is_panel_host();
        let panels = &mut self.panels;
        panels.playing = state["running"] == true || state["paused"] == true;
        let definitions = rows(&state["plugins"]["panels"]);
        let definitions = if let Some(key) = &solo_key {
            definitions
                .iter()
                .find(|p| key.matches(p))
                .map(std::slice::from_ref)
                .unwrap_or_default()
        } else {
            definitions
        };
        // Only independent panel hosts build editable forms. The manager renders status cards.
        if !is_host {
            panels.selected = 0;
            panels.definitions = definitions.to_vec();
            cx.notify();
            return;
        }
        let inspect = panels.scene.refresh(state, definitions, panels.playing);
        let mut previous = std::mem::take(&mut panels.drafts);
        for (i, panel) in definitions.iter().enumerate() {
            let before = panels.definitions.iter().position(|p| p == panel);
            for j in 0..items(panel).len() {
                let Some(mut form) = command_form(state, panel, j) else {
                    continue;
                };
                let preset = panels.scene.preset(panel, j);
                if let Some(draft) = before.and_then(|n| previous.remove(&(n, j))) {
                    let old = &draft.view.read(cx).form;
                    if old.fields == form.fields && draft.preset == preset {
                        panels.drafts.insert((i, j), draft);
                        continue;
                    }
                    if draft.preset == preset {
                        form.value = old.value.clone();
                    }
                }
                if let Some(values) = preset.as_object() {
                    for (k, v) in values {
                        if form.value.get(k).is_some() {
                            form.value[k] = v.clone();
                        }
                    }
                }
                let view = cx.new(|_| {
                    super::picker::form(
                        &self.picker,
                        self.kit.clone(),
                        form,
                        self.records.width - 28.,
                    )
                });
                let edits = cx.subscribe(&view, |this, source, event: &PropertyEvent, cx| {
                    let PropertyEvent::Changed(after) = event;
                    // Leaving a vector field can commit an unchanged coordinate.
                    if source.read(cx).form.value == *after {
                        return;
                    }
                    if let Some(form) = this
                        .panels
                        .drafts
                        .values_mut()
                        .find(|form| form.view == source)
                    {
                        form.version = preview::next_version();
                        form.offer = None;
                        cx.notify();
                    }
                    source.update(cx, |view, cx| {
                        view.form.value = after.clone();
                        cx.notify();
                    });
                });
                panels.drafts.insert(
                    (i, j),
                    Draft {
                        preset,
                        version: preview::next_version(),
                        latest: 0,
                        offer: None,
                        view,
                        _edits: edits,
                    },
                );
            }
        }
        panels.selected = panels
            .definitions
            .get(panels.selected)
            .and_then(|old| definitions.iter().position(|p| p == old))
            .unwrap_or(0);
        panels.definitions = definitions.to_vec();
        if let Some(call) = inspect {
            self.send(Request::Panel(call), cx);
        }
        self.load_graphs(cx);
        self.load_solids(state, cx);
        cx.notify();
    }

    fn run_panel(&mut self, i: usize, j: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.run_form(i, j, None, None, window, cx);
    }

    pub(super) fn preview_draft(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(board) = self.panels.boards.get(key) else {
            return;
        };
        let i = self.panels.selected;
        let Some(panel) = self.panels.definitions.get(i) else {
            return;
        };
        if let Some((j, rev)) = board.preview(key, panel) {
            self.run_form(i, j, Some(rev), None, window, cx);
        }
    }

    fn run_form(
        &mut self,
        i: usize,
        j: usize,
        revision: Option<preview::Revision>,
        apply: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush_graphs(cx);
        let Some(draft) = self.panels.drafts.get(&(i, j)) else {
            return;
        };
        let form = draft.view.clone();
        let panel = &self.panels.definitions[i];
        let scene_args = if scene::inspector(panel).is_some() && !output(panel, j) {
            match form.update(cx, scene::arguments) {
                Ok(args) => Some(args),
                Err(error) => {
                    self.message.clear();
                    self.error = error;
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        // Commit pending edits to the underlying draft, as for resource saves.
        self.records.focus.focus(window, cx);
        let handle = cx.entity().downgrade();
        window.on_next_frame(move |_, cx| {
            let _ = handle.update(cx, |this, cx| {
                let panels = &this.panels;
                if this.page != Page::Panels
                    || panels.playing
                    || panels.selected != i
                    || !panels
                        .drafts
                        .get(&(i, j))
                        .is_some_and(|draft| draft.view == form)
                {
                    return;
                }
                let panel = &panels.definitions[i];
                if let Some(name) = this.records.unsaved_record(text(&panel["plugin"]), cx) {
                    this.message.clear();
                    this.error =
                        format!("Save {name} in Project data before running this command.");
                    cx.notify();
                    return;
                }
                let args = scene_args.unwrap_or_else(|| form.read(cx).form.value.clone());
                let mut call = Call::new(panel, j, args);
                if let Some(expected) = apply {
                    let offer = panels.drafts[&(i, j)].offer.as_ref();
                    if !offer.is_some_and(|o| o.review == expected) {
                        this.message.clear();
                        this.error = "Inputs changed: preview again before applying.".into();
                        cx.notify();
                        return;
                    }
                    call.apply = Some(expected);
                }
                if call.board_preview().is_some()
                    && let Some(board) = panels.boards.get(&call.name())
                    && let Some(file) = board.unsaved_file()
                {
                    this.message.clear();
                    this.error = format!(
                        "Unsaved changes to {file}: save or discard the draft before opening a graph."
                    );
                    cx.notify();
                    return;
                }
                if let Some(rev) = &revision {
                    let Some(board) = panels.boards.get(&rev.board).filter(|board| board.matches(rev))
                    else {
                        return;
                    };
                    call.args["file"] = rev.file.clone().into();
                    call.args["text"] = board.draft.clone().into();
                } else if call.inherits_draft()
                    && call.args["text"] == ""
                    && let Some(draft) = panels.draft_of(text(&panel["plugin"]), &call.name())
                {
                    call.args["text"] = draft.into();
                }
                if preview::paired(panel, j) || output(panel, j) {
                    call.scope = Some(Box::new(preview::Scope {
                        project: this.folder.clone(),
                        panel: i,
                        form: panels.drafts[&(i, j)].version,
                        draft: revision,
                    }));
                }
                this.start(Request::Panel(call), cx);
            });
        });
        cx.notify();
    }

    /// Only answers to look at are on their way, so the forms stay usable.
    pub(super) fn only_proposals(&self) -> bool {
        self.pending
            .values()
            .all(|r| matches!(r, Request::Panel(call) if call.is_proposal() || call.is_scene()))
    }

    fn working(&self, panel: &Value, j: usize) -> bool {
        self.pending
            .values()
            .any(|r| matches!(r, Request::Panel(call) if call.index == j && call.panel == *panel))
    }

    fn review_view(
        &self,
        offer: &Offer,
        create: bool,
        i: usize,
        j: usize,
        cx: &Context<Self>,
    ) -> Div {
        let mut row = div().flex().flex_none().gap_2();
        let mut info = div().flex().flex_col().flex_1().min_w_0().gap_1();
        if let Some(picture) = &offer.picture {
            let (paired, width, height) = review_size(
                (self.records.width - 28.).max(64.) as f32,
                picture.width,
                picture.height,
            );
            row = row.when(!paired, |r| r.flex_col()).child(
                img(picture.image.clone())
                    .object_fit(ObjectFit::Contain)
                    .flex_none()
                    .w(px(width))
                    .h(px(height)),
            );
            info = info.when_some(picture.caption.clone(), |r, label| {
                r.child(self.note(label, false))
            });
        }
        info = info.child(self.note(offer.summary.clone(), false));
        if offer.review.is_object() {
            let review = offer.review.clone();
            let target = text(&review["target"]);
            let (caption, button) = if create {
                (target.to_owned(), "Create file")
            } else {
                (format!("{} to {target}", text(&review["label"])), "Apply")
            };
            info = info
                .child(self.note(caption, false))
                .child(
                    div()
                        .flex()
                        .child(frame::button(&self.kit, button, true).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.run_form(i, j, None, Some(review.clone()), window, cx);
                            },
                        ))),
                );
        }
        row.child(info)
    }

    pub(super) fn panels_view(
        &self,
        mut body: Div,
        column: Option<f64>,
        cx: &Context<Self>,
    ) -> Div {
        let panels = &self.panels;
        let kit = &self.kit;
        if panels.playing {
            return body.child(self.note("Stop the game to use plugin panels.", true));
        }
        if panels.definitions.is_empty() {
            return body.child(self.note("No installed plugins provide panels.", false));
        }
        if self.dialog.is_some() {
            body = body.track_focus(&self.records.focus);
        }
        for (i, panel) in panels.definitions.iter().enumerate() {
            let owner = text(&panel["plugin"]);
            let selected = panels.selected == i;
            if self.is_panel_host() && !selected {
                continue;
            }
            let title = text(&panel["panel"]["title"]);
            let mut group = div()
                .id(("plugin-panel", i))
                .flex_none()
                .flex()
                .flex_col()
                .gap_2()
                .p_2()
                .rounded(px(6.))
                .bg(kit.c("panelRaised"))
                .when(column.is_some(), |group| {
                    group.w_full().flex_row().flex_wrap().gap_1().py_1()
                });
            if !self.is_panel_host() {
                use crate::workspace::{DockEdge, PanelLocation};
                let key = super::PanelKey::of(panel);
                let loc = self
                    .panel_locations
                    .get(&key)
                    .cloned()
                    .unwrap_or(PanelLocation::Unplaced);
                let status = match &loc {
                    PanelLocation::Docked {
                        edge, open: true, ..
                    } => format!("Docked in {}", edge.label()),
                    PanelLocation::Docked {
                        edge, open: false, ..
                    } => format!("Collapsed in {}", edge.label()),
                    PanelLocation::Floating => "In separate window".into(),
                    PanelLocation::Hidden(edge) => format!("Hidden (home: {})", edge.label()),
                    PanelLocation::Unplaced => "Closed".into(),
                };
                let floating = matches!(loc, PanelLocation::Floating);
                let description = text(&panel["panel"]["description"]);
                let mut actions = div().flex().flex_wrap().items_center().gap_1();
                let focus_key = key.clone();
                actions = actions.child(
                    frame::button(
                        kit,
                        if matches!(
                            loc,
                            PanelLocation::Docked { open: true, .. } | PanelLocation::Floating
                        ) {
                            "Focus"
                        } else {
                            "Open"
                        },
                        true,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(super::Action::FocusPanel(focus_key.clone()))
                    })),
                );
                for edge in DockEdge::ALL {
                    let dock_key = key.clone();
                    let here = matches!(loc, PanelLocation::Docked { edge: e, .. } if e == edge);
                    actions = actions.child(
                        frame::button(kit, edge.label(), false)
                            .when(here, |b| b.border_color(kit.c("accent")))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(super::Action::DockAt(dock_key.clone(), edge))
                            })),
                    );
                }
                let win_key = key.clone();
                actions = actions.child(
                    frame::button(kit, if floating { "Dock" } else { "Detach" }, false).on_click(
                        cx.listener(move |_, _, _, cx| {
                            cx.emit(if floating {
                                super::Action::Return(win_key.clone())
                            } else {
                                super::Action::Detach(win_key.clone())
                            });
                        }),
                    ),
                );
                group = group
                    .child(
                        div().flex().items_center().justify_between().gap_2().child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(heading(title.to_owned()))
                                .child(self.note(format!("{owner}  -  {status}"), false)),
                        ),
                    )
                    .when(!description.is_empty(), |g| {
                        g.child(self.note(description.to_owned(), false))
                    })
                    .child(actions);
                body = body.child(group);
                continue;
            }
            if selected {
                if let Some(sheet) = self.scene_panel(panel, column, cx) {
                    group = group.child(sheet);
                }
                let description = text(&panel["panel"]["description"]);
                if !description.is_empty() {
                    group = group.child(self.note(description.to_owned(), false));
                }
                let mut resources = HashSet::new();
                for (j, item) in items(panel).iter().enumerate() {
                    if !panels.scene.shows(panel, j) {
                        continue;
                    }
                    let mut row = div()
                        .id(("panel-item", j))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap_2();
                    if let Some(width) = column {
                        row = if item["kind"] == "text" {
                            row.w_full()
                        } else {
                            row.w(px(width as f32)).gap_1()
                        };
                    }
                    row = match text(&item["kind"]) {
                        "text" => row.child(text(&item["text"]).to_owned()),
                        "resource" => {
                            let name = format!("{owner}/{}", text(&item["resource"]));
                            // A single GPUI form can be mounted only once per frame.
                            if !resources.insert(name.clone()) {
                                continue;
                            }
                            if let Some((index, view, conflict)) = self.records.resource(&name) {
                                let mut controls = div().flex().flex_wrap().gap_2();
                                if conflict {
                                    controls = controls
                                        .child(frame::button(kit, "Overwrite", true).on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                this.write_data(index, false, true, window, cx)
                                            }),
                                        ))
                                        .child(
                                            frame::button(kit, "Revert to latest", false).on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    this.revert_data(index, cx)
                                                }),
                                            ),
                                        );
                                } else {
                                    controls = controls.child(
                                        frame::button(kit, "Save resource", true).on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                this.write_data(index, false, false, window, cx)
                                            }),
                                        ),
                                    );
                                }
                                row.child(heading(text(&item["resource"]).to_owned()))
                                    .when(conflict, |row| {
                                        row.child(self.note(
                                            "Changed elsewhere while you had unsaved edits. Overwrite or revert to latest.",
                                            true,
                                        ))
                                    })
                                    .child(view)
                                    .child(controls)
                            } else {
                                row.child(self.note(
                                    format!("Cannot edit {name}. Check Project data for details."),
                                    true,
                                ))
                            }
                        }
                        "asset" => row.w_full().child(self.solid_view((i, j), cx)),
                        "graph" => row
                            .when(column.is_none(), |row| row.w_full())
                            .child(self.graph_view((i, j), text(&item["resource"]).to_owned(), cx)),
                        "command" if panels.drafts.contains_key(&(i, j)) => {
                            let form = &panels.drafts[&(i, j)].view;
                            let proposal = output(panel, j);
                            let offer = panels.drafts[&(i, j)].offer.as_ref();
                            let name = text(&item["command"]);
                            let label = item["label"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .unwrap_or(name);
                            let summary = text(&panel["commands"][name]["summary"]);
                            // Keep Apply in reach when the dock is shorter than a scene form.
                            let inspect = !proposal && scene::inspector(panel).is_some();
                            let run = |title| {
                                div()
                                    .id(("panel-run", j))
                                    .anchor_scroll(
                                        panels
                                            .reveal
                                            .as_ref()
                                            .filter(|(at, _)| *at == (i, j))
                                            .map(|(_, anchor)| anchor.clone()),
                                    )
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(frame::button(kit, title, true).on_click(cx.listener(
                                        move |this, _, window, cx| this.run_panel(i, j, window, cx),
                                    )))
                            };
                            let mut header = div()
                                .flex()
                                .flex_none()
                                .gap_2()
                                .when(column.is_none(), |h| h.flex_col())
                                .when(inspect, |h| h.items_center().child(run("Apply")))
                                .child(heading(label.to_owned()));
                            if !summary.is_empty() && (!inspect || summary != label) {
                                header = header.child(
                                    div().min_w_0().child(self.note(summary.to_owned(), false)),
                                );
                            }
                            row.child(header)
                                .when(!form.read(cx).form.fields.is_empty(), |row| {
                                    row.child(form.clone())
                                })
                                .when(!inspect, |row| {
                                    row.child(
                                        run(if proposal { "Preview" } else { "Run" }).child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(self.note(format!("{owner}/{name}"), false)),
                                        ),
                                    )
                                })
                                .when(proposal && self.working(panel, j), |row| {
                                    row.child(self.note(
                                        "Working on it. After a change above, preview again.",
                                        false,
                                    ))
                                })
                                .when_some(
                                    if proposal {
                                        None
                                    } else {
                                        panels.pictures.get(&format!("{owner}/{name}"))
                                    },
                                    |row, picture| {
                                        // As wide as the form, and never taller than wide.
                                        let width = (self.records.width - 28.).max(64.) as f32;
                                        let height =
                                            width * picture.height as f32 / picture.width as f32;
                                        row.when_some(picture.caption.clone(), |row, label| {
                                            row.child(self.note(label, false))
                                        })
                                        .child(
                                            img(picture.image.clone())
                                                .object_fit(ObjectFit::Contain)
                                                .w(px(width))
                                                .h(px(height.min(width))),
                                        )
                                    },
                                )
                                .when_some(offer, |row, offer| {
                                    let create = panel["commands"][name]["editor_output"]["kind"]
                                        == "create_text";
                                    row.child(self.review_view(offer, create, i, j, cx))
                                })
                                .when_some(
                                    self.board_view(format!("{owner}/{name}"), cx),
                                    |row, board| row.child(board),
                                )
                        }
                        _ => row.child(
                            self.note("Panel item unavailable. Refresh plugin details.", true),
                        ),
                    };
                    group = group.child(row);
                }
            }
            body = body.child(group);
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::{Call, bgra, cell_image, command_form};
    use serde_json::json;

    #[test]
    fn a_cell_picture_keeps_crisp_boundaries_at_an_integer_scale() {
        let mut input = image::RgbaImage::new(3, 2);
        for (x, y, pixel) in input.enumerate_pixels_mut() {
            *pixel = image::Rgba([x as u8, y as u8, 0, 255]);
        }
        let frame = cell_image(input);
        assert_eq!(frame.dimensions(), (1023, 682));
        for (x, y, pixel) in frame.enumerate_pixels() {
            assert_eq!(pixel.0, [(x / 341) as u8, (y / 341) as u8, 0, 255]);
        }
        let tall = image::RgbaImage::new(1, 513);
        assert_eq!(cell_image(tall).dimensions(), (1, 513));
    }

    #[test]
    fn a_command_answer_can_carry_a_picture_to_draw() {
        assert!(bgra(&json!(null)).unwrap().is_none());
        assert_eq!(
            bgra(&json!({"width":2,"height":1,"rgb":"ff0000102030"})).unwrap(),
            Some((2, 1, vec![0, 0, 255, 255, 0x30, 0x20, 0x10, 255]))
        );
        for bad in [
            json!({"width":2,"height":1,"rgb":"ff0000"}),
            json!({"width":1,"height":1,"rgb":"gg0000"}),
            json!({"width":1,"height":1,"rgb":"+f0000"}),
            json!({"width":0,"height":1,"rgb":""}),
            json!({"width":2000,"height":1,"rgb":"00"}),
            json!({"width":1,"height":1}),
            json!("picture"),
        ] {
            assert!(bgra(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_graph_answer_can_resize_the_form_without_resuming_a_stale_scroll() {
        let panel = json!({"panel":{"items":[
            {"command":"sample","preview_of":"graph"}, {"command":"graph"}
        ]}});
        let mut forms = super::Panels {
            definitions: vec![panel, json!({"panel":{"items":[{"command":"other"}]}})],
            ..Default::default()
        };
        assert_eq!(forms.scroll_scale(), 0.);
        forms.selected = 1;
        assert_eq!(forms.scroll_scale(), 1.);
    }

    #[test]
    fn applying_a_review_sends_only_the_original_arguments_and_receipt() {
        let panel = json!({"plugin":"org.example.tools","panel":{"items":[
            {"kind":"command","command":"sketch"},{"kind":"command","command":"read"}
        ]},"commands":{"sketch":{"args":[{"type":"text","name":"name","default":"gate"}],
            "editor_output":{"kind":"create_text","folder":"stamps","extension":"blockstamp"}},
            "read":{"args":[]}}});
        assert!(super::output(&panel, 0));
        assert!(!super::output(&panel, 1));
        let mut forms = super::Panels {
            definitions: vec![panel.clone(), json!({"panel":{"items":[]}})],
            ..Default::default()
        };
        assert_eq!(forms.scroll_scale(), 0.);
        forms.selected = 1;
        assert_eq!(forms.scroll_scale(), 1.);
        let mut state = json!({"project_path":"/project","plugins":{"panels":[panel]}});
        let mut call = Call::new(&panel, 0, json!({"name":"gate"}));
        assert_eq!(call.command().0, "plugin_call");
        // Only what changes nothing by itself may run beside later edits.
        for (index, beside) in [(0, json!(true)), (1, json!(null))] {
            let request = super::Request::Panel(Call::new(&panel, index, json!({})));
            let (_, args) = super::super::tagged(&mut Default::default(), request);
            assert_eq!(args["_proposal"], beside);
        }
        let review = json!({"target":"assets/stamps/gate.blockstamp","revision":"a1"});
        call.apply = Some(review.clone());
        call.scope = Some(Box::new(super::preview::Scope {
            project: "/project".into(),
            panel: 0,
            form: 1,
            draft: None,
        }));
        assert_eq!(
            call.command(),
            (
                "plugin_apply_output",
                json!({"command":"org.example.tools/sketch","args":{"name":"gate"},"expected":review})
            )
        );
        assert!(call.current(&state));
        state["project_path"] = json!("/another");
        assert!(!call.current(&state));
        state["project_path"] = json!("/project");
        state["running"] = json!(true);
        assert!(!call.current(&state));
    }

    #[test]
    fn a_review_keeps_a_readable_picture_and_room_for_confirmation() {
        assert_eq!(super::review_size(596., 80, 80), (true, 160., 160.));
        assert_eq!(super::review_size(240., 4, 1024), (false, 1., 240.));
        assert_eq!(super::review_size(400., 240, 120), (true, 160., 80.));
        assert_eq!(super::review_size(400., 512, 256), (false, 400., 200.));
        assert_eq!(super::review_size(770., 292, 194), (false, 584., 388.));
        assert_eq!(super::review_size(110., 32, 32), (false, 110., 110.));
    }

    #[test]
    fn panel_commands_bind_arguments_to_the_owner_and_reject_stale_controls() {
        let panel = json!({
            "plugin":"org.example.tools",
            "panel":{"items":[
                {"kind":"text","text":"Hello"},
                {"kind":"command","command":"apply"},
                {"kind":"command","command":"apply"},
                {"kind":"command","command":"missing"},
                {"kind":"command","command":"other/run"},
                {"kind":"command","command":"reset"}
            ]},
            "commands":{
                "apply":{"args":[
                    {"type":"actor","name":"actor"},
                    {"type":"choice","source":"modes","name":"mode","default":"light"}
                ]},
                "other/run":{"args":[]},
                "reset":{"args":[]}
            }
        });
        let mut state = json!({
            "plugins":{"panels":[panel],"choices":{"org.example.tools":{"modes":["light","dark"]}}},
            "project":{"actors":[{"id":"hero"}]}
        });
        let mut form = command_form(&state, &panel, 1).unwrap();
        assert_eq!(form.fields[0]["options"], json!(["", "hero"]));
        assert_eq!(form.fields[1]["options"], json!(["light", "dark"]));
        form.value["mode"] = "dark".into();
        assert_eq!(
            command_form(&state, &panel, 2).unwrap().value["mode"],
            "light"
        );
        assert_eq!(command_form(&state, &panel, 5).unwrap().value, json!({}));
        for index in [0, 3, 4, 10] {
            assert!(command_form(&state, &panel, index).is_none());
        }
        let call = Call::new(&panel, 1, form.value);
        assert!(call.current(&state));
        assert_eq!(
            call.command().1,
            json!({"command":"org.example.tools/apply","args":{"mode":"dark"}})
        );
        state["paused"] = json!(true);
        assert!(!call.current(&state));
        state["paused"] = json!(false);
        state["plugins"]["panels"][0]["commands"]["apply"]["args"] = json!([]);
        assert!(!call.current(&state));
        state["plugins"]["panels"] = json!([]);
        assert!(!call.current(&state));
    }
}
