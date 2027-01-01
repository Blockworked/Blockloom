//! The Texture sets panel: a folder of maps, or a handful dropped on it, seen
//! as one surface. What each map is can be put right, the picture's size in
//! the world is said in metres, and it is looked at on a ball, a flat piece
//! and the object itself before a material is made of it.
mod stage;

use crate::{
    Editor, frame,
    workspace::{PanelId, tool_with_id},
};
use blockloom_core::texture_set::{
    Channel, Green, MAX_SIZES, Mapping, Role as Map, Set, Slot, file_name,
};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Combo, Control, Field as TextField};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use stage::Stage;
use std::collections::HashMap;
use std::rc::Rc;

/// Narrower than this, the picture goes above the rest.
const WIDE: f64 = 760.;

/// Wider than this, the picture's switches go beside it.
const WIDEST: f64 = 1080.;

/// The maps a material draws, in the order they are listed.
const DRAWN: [Map; 5] = [
    Map::BaseColor,
    Map::Normal,
    Map::Roughness,
    Map::Metallic,
    Map::AmbientOcclusion,
];

/// A command for the project, and what its answer is for.
pub(super) struct Ask {
    cmd: &'static str,
    args: Value,
    token: Option<u64>,
}

/// What an answer is for. A number says which state of the set it is of.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wait {
    Find,
    Read,
    Check(u64),
    View(u64),
    OnObject(u64),
    Make,
    Remake,
    Progress,
    Nothing,
}

struct Input {
    control: Entity<StitchControl>,
    value: String,
}

pub(super) struct TexturesPanel {
    kit: Rc<Kit>,
    focus: FocusHandle,
    width: f64,
    shown: bool,
    project: String,
    /// The sets that were found, and which one is open.
    found: Vec<Value>,
    at: usize,
    set: Option<Set>,
    /// Every file the open set may take a map from.
    files: Vec<String>,
    /// What was last said of the set, and of which state of it.
    said: Value,
    said_of: u64,
    /// Goes up with every change of the set.
    state: u64,
    /// The material that is made again, as last read.
    material: Option<String>,
    read: Value,
    /// What becomes of textures somebody painted on.
    edited: Option<&'static str>,
    selected: Option<(String, String)>,
    running: bool,
    put_on: bool,
    white: bool,
    /// Shows the set on the selected object in the Scene view.
    on_object: bool,
    stage: Stage,
    inputs: HashMap<String, Input>,
    waits: HashMap<u64, Wait>,
    next: u64,
    picking: bool,
    progress: Value,
    refused: Option<String>,
    told: Option<String>,
}

impl EventEmitter<Ask> for TexturesPanel {}

pub(super) fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn number(v: f32) -> String {
    let said = format!("{v:.4}");
    said.trim_end_matches('0').trim_end_matches('.').to_string()
}

impl Editor {
    pub(crate) fn ensure_textures(&mut self, cx: &mut Context<Self>) -> Entity<TexturesPanel> {
        if let Some(panel) = &self.textures {
            return panel.clone();
        }
        let panel = cx.new(|cx| TexturesPanel::new(self.kit.clone(), cx));
        cx.subscribe(&panel, move |this, source, ask: &Ask, cx| {
            if this.textures.as_ref() == Some(&source) {
                let mut args = ask.args.clone();
                if let Some(token) = ask.token {
                    args["_textures"] = token.into();
                }
                this.request(ask.cmd, args, cx);
            }
        })
        .detach();
        self.textures = Some(panel.clone());
        self.sync_textures(cx);
        panel
    }

    /// Opens the panel on a folder, on a few maps, or on a material that was
    /// made from a set.
    pub(super) fn open_textures(
        &mut self,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.ensure_textures(cx);
        self.reveal_dock_panel(PanelId::Textures, window, cx);
        panel.update(cx, |panel, cx| match paths.as_slice() {
            [] => {}
            [one] if blockloom_core::material_asset::is_material(one) => {
                panel.open(one.clone(), cx)
            }
            _ => panel.find(paths, cx),
        });
    }

    pub(super) fn sync_textures(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.textures {
            panel.update(cx, |panel, cx| panel.sync(&self.state, cx));
        }
    }

    /// Nothing is drawn while the panel is out of sight.
    pub(super) fn show_textures(&mut self, cx: &mut Context<Self>) {
        let shown = self.panel_visible_anywhere(&PanelId::Textures);
        if let Some(panel) = &self.textures
            && panel.read(cx).shown != shown
        {
            panel.update(cx, |panel, cx| {
                panel.shown = shown;
                match shown {
                    true => panel.follow(cx),
                    false => panel.leave_object(cx),
                }
            });
        }
    }

    pub(super) fn textures_reply(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &self.textures {
            panel.update(cx, |panel, cx| panel.answer(token, result, cx));
        }
    }
}

impl TexturesPanel {
    fn new(kit: Rc<Kit>, cx: &mut Context<Self>) -> Self {
        Self {
            kit,
            focus: cx.focus_handle(),
            width: 0.,
            shown: false,
            project: String::new(),
            found: vec![],
            at: 0,
            set: None,
            files: vec![],
            said: Value::Null,
            said_of: 0,
            state: 0,
            material: None,
            read: Value::Null,
            edited: None,
            selected: None,
            running: false,
            put_on: true,
            white: true,
            on_object: false,
            stage: Stage::default(),
            inputs: HashMap::new(),
            waits: HashMap::new(),
            next: 1,
            picking: false,
            progress: Value::Null,
            refused: None,
            told: None,
        }
    }

    pub(super) fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        let project = text(&state["project_path"]);
        if self.project != project {
            self.project = project;
            self.clear(cx);
        }
        let id = text(&state["selected_actor"]);
        let mut actors = state["project"]["actors"].as_array().into_iter().flatten();
        let own = actors.find(|a| a["id"] == id.as_str());
        let drawn = own.filter(|a| {
            let parts = a["components"].as_array();
            parts.is_some_and(|all| all.iter().any(|c| c["component"] == "Look"))
        });
        let selected = drawn.map(|a| (id, text(&a["name"])));
        let running = state["running"] == true;
        if self.selected != selected || self.running != running {
            (self.selected, self.running) = (selected, running);
            if self.on_object {
                self.show_on_object(cx);
            }
            cx.notify();
        }
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.leave_object(cx);
        self.found.clear();
        self.files.clear();
        (self.set, self.material, self.edited) = (None, None, None);
        (self.said, self.read) = (Value::Null, Value::Null);
        self.inputs.clear();
        self.stage.clear(cx);
        self.state += 1;
        (self.refused, self.told) = (None, None);
        cx.notify();
    }

    pub(super) fn set_width(&mut self, width: f64, cx: &mut Context<Self>) {
        if (self.width - width).abs() >= 1. {
            self.width = width;
            cx.notify();
        }
    }

    pub(super) fn set_kit(&mut self, kit: Rc<Kit>, cx: &mut Context<Self>) {
        self.kit = kit;
        self.inputs.clear();
        cx.notify();
    }

    pub(super) fn editing(&self, window: &Window, cx: &App) -> bool {
        self.inputs
            .values()
            .any(|input| input.control.focus_handle(cx).is_focused(window))
    }

    // ── Asking and being answered ───────────────────────────────────────

    fn ask(&mut self, cmd: &'static str, args: Value, wait: Wait, cx: &mut Context<Self>) {
        self.next += 1;
        self.waits.insert(self.next, wait);
        let token = Some(self.next);
        cx.emit(Ask { cmd, args, token });
        cx.notify();
    }

    fn waiting(&self, wait: impl Fn(&Wait) -> bool) -> bool {
        self.waits.values().any(wait)
    }

    /// Whether something runs that can be called off.
    fn busy(&self) -> bool {
        self.waiting(|w| matches!(w, Wait::Find | Wait::Make | Wait::Remake))
    }

    /// Asks how far along the work is, as long as there is some.
    fn watch(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let timer = cx.background_executor();
                timer.timer(std::time::Duration::from_millis(200)).await;
                let busy = this.update(cx, |p, cx| {
                    let busy = p.busy();
                    if busy && !p.waiting(|w| *w == Wait::Progress) {
                        p.ask("texture_set_progress", json!({}), Wait::Progress, cx);
                    }
                    busy
                });
                if !busy.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    pub(super) fn find(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        (self.refused, self.told) = (None, None);
        self.progress = Value::Null;
        self.ask("find_texture_sets", json!({"paths": paths}), Wait::Find, cx);
        self.watch(cx);
    }

    /// Opens a material that was made from a set, to make it again.
    pub(super) fn open(&mut self, material: String, cx: &mut Context<Self>) {
        self.clear(cx);
        self.material = Some(material);
        self.read_again(cx);
    }

    fn read_again(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = &self.material {
            self.ask("read_texture_set", json!({"path": path}), Wait::Read, cx);
        }
    }

    fn take(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(one) = self.found.get(at).cloned() else {
            return;
        };
        self.at = at;
        self.set = serde_json::from_value(one["set"].clone()).ok();
        let files = one["files"].as_array().into_iter().flatten();
        self.files = files.map(|f| text(&f["source"])).collect();
        self.inputs.clear();
        self.stage.clear(cx);
        self.changed(cx);
    }

    /// The set isn't what it was: everything said and drawn of it is old.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.state += 1;
        self.told = None;
        self.follow(cx);
        cx.notify();
    }

    fn edit(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Set)) {
        if let Some(set) = &mut self.set {
            let before = set.clone();
            edit(set);
            if *set != before {
                self.refused = None;
                self.changed(cx);
            }
        }
    }

    /// Asks for whatever is shown and doesn't fit the set as it stands. One
    /// at a time: what is asked last is what counts.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(set) = self.set.clone().filter(|_| self.shown) else {
            return;
        };
        if self.said_of != self.state && !self.waiting(|w| matches!(w, Wait::Check(_))) {
            let wait = Wait::Check(self.state);
            self.ask("check_texture_set", json!({"set": set}), wait, cx);
        }
        self.look_again(cx);
        if self.on_object && self.stage.object_of != self.state {
            self.show_on_object(cx);
        }
    }

    fn show_on_object(&mut self, cx: &mut Context<Self>) {
        if self.waiting(|w| matches!(w, Wait::OnObject(_))) {
            return;
        }
        let Some((set, (actor, _))) = self.set.clone().zip(self.selected.clone()) else {
            return;
        };
        if self.running {
            return;
        }
        self.stage.object_of = self.state;
        let args = json!({"set": set, "actorId": actor, "white": self.white});
        self.ask("preview_texture_set", args, Wait::OnObject(self.state), cx);
    }

    fn leave_object(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.on_object) {
            self.ask("stop_texture_preview", json!({}), Wait::Nothing, cx);
        }
    }

    pub(super) fn answer(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(wait) = self.waits.remove(&token) else {
            return;
        };
        cx.notify();
        let answer = match result {
            Ok(answer) => answer,
            Err(why) => {
                match wait {
                    Wait::Progress => return,
                    Wait::View(_) => self.stage.failed(),
                    Wait::OnObject(_) => self.on_object = false,
                    Wait::Read => self.material = None,
                    // Said again with every change, so it isn't asked twice.
                    Wait::Check(of) => self.said_of = of,
                    _ => {}
                }
                self.refused = Some(why);
                return;
            }
        };
        match wait {
            Wait::Find => {
                self.clear(cx);
                let told = answer["full"].as_str().map(String::from);
                self.found = answer["sets"].as_array().cloned().unwrap_or_default();
                self.take(0, cx);
                self.told = told;
            }
            Wait::Read => {
                self.set = serde_json::from_value(answer["set"].clone()).ok();
                let files = answer["sources"].as_array().into_iter().flatten();
                self.files = files.map(|f| text(&f["file"])).collect();
                self.read = answer;
                self.edited = None;
                self.inputs.clear();
                self.changed(cx);
            }
            Wait::Check(of) => {
                (self.said, self.said_of) = (answer, of);
                self.follow(cx);
            }
            Wait::View(of) => {
                self.stage.seen(&answer, of, cx);
                self.look_again(cx);
            }
            Wait::OnObject(_) => {
                if answer["shown"] != true {
                    self.on_object = false;
                    self.refused =
                        Some("Open the Scene view to see it on the object itself".into());
                }
                self.follow(cx);
            }
            Wait::Make => {
                let path = text(&answer["material"]);
                let on = answer["actor"].is_string();
                self.open(path.clone(), cx);
                self.told = Some(match (on, &self.selected) {
                    (true, Some((_, name))) => {
                        format!("Made {} and put it on {name}", file_name(&path))
                    }
                    _ => format!("Made {}", file_name(&path)),
                });
            }
            Wait::Remake => {
                let list = |key: &str| {
                    let all = answer[key].as_array().into_iter().flatten();
                    all.map(|v| file_name(v.as_str().unwrap_or_default()).to_string())
                        .collect::<Vec<_>>()
                };
                let mut said = vec!["Brought up to date".to_string()];
                if !list("kept").is_empty() {
                    said.push(format!(
                        "What you changed by hand stays: {}",
                        list("kept").join(", ")
                    ));
                }
                if !list("keptTextures").is_empty() {
                    said.push(format!(
                        "Left as painted: {}",
                        list("keptTextures").join(", ")
                    ));
                }
                if !list("unused").is_empty() {
                    said.push(format!("No longer used: {}", list("unused").join(", ")));
                }
                self.read_again(cx);
                self.told = Some(said.join(". "));
            }
            Wait::Progress => self.progress = answer,
            Wait::Nothing => {}
        }
    }

    // ── What its author decides ─────────────────────────────────────────

    /// Lets somebody pick a folder, or maps, in the system's own window.
    fn pick(&mut self, folder: bool, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: !folder,
            prompt: Some(if folder { "Look in here" } else { "Use these" }.into()),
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
                    Ok(Some(paths)) if !paths.is_empty() => p.bring(&paths, cx),
                    Err(e) => p.refused = Some(format!("Couldn't select files: {e}")),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Files from outside: new sets, or more maps for the one being updated.
    fn bring(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        let paths: Vec<String> = paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if self.material.is_some() && paths.iter().all(|p| !std::path::Path::new(p).is_dir()) {
            for path in paths {
                if !self.files.contains(&path) {
                    self.files.push(path);
                }
            }
            self.told = Some("Say below what each of them is for".into());
            cx.notify();
            return;
        }
        self.find(paths, cx);
    }

    /// Takes every original that changed outside the project.
    fn refresh_originals(&mut self, cx: &mut Context<Self>) {
        let sources = self.read["sources"].as_array().cloned().unwrap_or_default();
        let moved: HashMap<String, String> = sources
            .iter()
            .filter(|s| s["originStanding"] == "changed")
            .map(|s| (text(&s["file"]), text(&s["origin"])))
            .collect();
        for path in moved.values() {
            if !self.files.contains(path) {
                self.files.push(path.clone());
            }
        }
        self.edit(cx, |set| {
            set.rename(|source| moved.get(source).cloned().unwrap_or_else(|| source.into()));
        });
    }

    /// The ids of what still has to be answered with yes.
    fn open_questions(&self) -> Vec<Value> {
        let all = self.said["issues"].as_array().into_iter().flatten();
        all.filter(|i| i["level"] != "note").cloned().collect()
    }

    fn ready(&self) -> bool {
        self.set.is_some() && self.said_of == self.state && self.said["ready"] == true
    }

    fn make(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let Some(set) = self.set.clone().filter(|_| !self.busy()) else {
            return;
        };
        (self.refused, self.told) = (None, None);
        self.progress = Value::Null;
        self.on_object = false;
        match &self.material {
            Some(path) => {
                let args = json!({"path": path, "set": set, "edited": self.edited});
                self.ask("reimport_texture_set", args, Wait::Remake, cx);
            }
            None => {
                let on = self.selected.as_ref().filter(|_| self.put_on).map(|s| &s.0);
                let args = json!({"set": set, "actorId": on, "white": on.is_some() && self.white});
                self.ask("create_texture_set", args, Wait::Make, cx);
            }
        }
        self.watch(cx);
    }

    fn finish_fields(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<_> = self.inputs.keys().cloned().collect();
        keys.iter().for_each(|key| self.finish_field(key, cx));
    }

    fn finish_field(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(input) = self.inputs.get_mut(key) else {
            return;
        };
        let Some(raw) = input.control.read(cx).text() else {
            return;
        };
        if raw == input.value {
            return;
        }
        input.value.clone_from(&raw);
        if key == "name" {
            self.edit(cx, |set| set.name = raw.trim().into());
            return;
        }
        let read = raw.trim().replace(',', ".").parse::<f32>().ok();
        let Some(metres) = read.filter(|m| m.is_finite() && *m > 0.0) else {
            self.inputs.remove(key);
            self.refused = Some(format!("{raw} is no size: write metres, such as 1.5"));
            cx.notify();
            return;
        };
        self.edit(cx, |set| match key {
            // The picture keeps its shape, unless its height is said too.
            "wide" => {
                let shape = set.coverage[1] / set.coverage[0];
                set.coverage = [metres, (metres * shape * 1e4).round() / 1e4];
            }
            _ => set.coverage[1] = metres,
        });
    }

    /// Acts on the choice `index` of a list.
    fn chosen(&mut self, key: &str, index: usize, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        if key == "sets" {
            self.take(index, cx);
            return;
        }
        let (kind, at) = key.split_once(':').unwrap_or((key, ""));
        let role = at.parse().ok().and_then(|n: usize| DRAWN.get(n).copied());
        match (kind, role) {
            ("file", Some(role)) => {
                let source = index
                    .checked_sub(1)
                    .and_then(|n| self.files.get(n))
                    .cloned();
                self.edit(cx, |set| set.assign(role, source.as_deref()));
            }
            ("channel", Some(role)) => self.edit(cx, |set| {
                if let Some(lane) = set.lane(role) {
                    lane.channel = Channel::ALL[index.min(3)];
                    let file = file_name(&lane.source).to_string();
                    let word = role.label().to_lowercase();
                    set.confirmed.push(format!("channel:{word}:{file}"));
                }
            }),
            ("green", _) => self.edit(cx, |set| {
                if let Some(normal) = &mut set.normal {
                    normal.green = match index {
                        1 => Some(Green::OpenGl),
                        2 => Some(Green::DirectX),
                        _ => None,
                    };
                }
            }),
            ("mapping", _) => self.edit(cx, |set| {
                set.mapping = [Mapping::Object, Mapping::World, Mapping::Unwrapped][index.min(2)];
            }),
            ("size", _) => self.edit(cx, |set| set.max_size = MAX_SIZES[index.min(4)]),
            ("edited", _) => {
                self.edited = [None, Some("keep"), Some("replace")][index.min(2)];
                cx.notify();
            }
            _ => {}
        }
    }

    // ── Controls ────────────────────────────────────────────────────────

    fn input(
        &mut self,
        key: &'static str,
        label: &'static str,
        value: String,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let kit = self.kit.clone();
        let mut new = false;
        let input = self.inputs.entry(key.into()).or_insert_with(|| {
            new = true;
            let control = cx.new(|cx| {
                let field = TextField {
                    enabled: true,
                    font_size: Some(12.),
                    ..Default::default()
                };
                let mut field = StitchControl::new(Control::Field(field), kit, window, cx);
                field.size = Some((width.into(), 26.));
                field.set_accessible_name(Some(label.into()), cx);
                field
            });
            cx.subscribe_in(
                &control,
                window,
                move |this, _, event: &ControlEvent, window, cx| {
                    if matches!(
                        event,
                        ControlEvent::Accepted | ControlEvent::EditingFinished
                    ) {
                        this.finish_field(key, cx);
                    }
                    if matches!(event, ControlEvent::Accepted) {
                        this.focus.focus(window, cx);
                    }
                },
            )
            .detach();
            Input {
                control,
                value: String::new(),
            }
        });
        if new || input.value != value {
            input.value = value;
            let (control, value) = (input.control.clone(), input.value.clone());
            control.update(cx, |field, cx| field.set_text(&value, cx));
        }
        input.control.clone()
    }

    /// A list to choose from. What was chosen goes to [`Self::chosen`].
    #[allow(clippy::too_many_arguments)]
    fn combo(
        &mut self,
        key: String,
        label: String,
        options: Vec<String>,
        index: usize,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let next = Combo {
            enabled: true,
            model: options,
            current_index: index,
            font_size: Some(12.),
            ..Default::default()
        };
        let kit = self.kit.clone();
        let input = self.inputs.entry(key.clone()).or_insert_with(|| {
            let control = cx.new(|cx| {
                let mut view = StitchControl::new(Control::Combo(next.clone()), kit, window, cx);
                view.set_accessible_name(Some(label.into()), cx);
                view.size = Some((width.into(), 26.));
                view
            });
            cx.subscribe(&control, move |this, _, event: &ControlEvent, cx| {
                if let ControlEvent::Selected(index) = event {
                    this.chosen(&key, *index, cx);
                }
            })
            .detach();
            Input {
                control,
                value: String::new(),
            }
        });
        let stale = matches!(&input.control.read(cx).control, Control::Combo(old)
            if old.model != next.model || old.current_index != next.current_index);
        if stale {
            input.control.update(cx, |view, cx| {
                view.control = Control::Combo(next);
                cx.notify();
            });
        }
        input.control.clone()
    }

    /// A box to tick, with its words.
    fn tick(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        on: bool,
        cx: &Context<Self>,
        flip: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let (accent, label) = (self.kit.c("accent"), label.into());
        div()
            .id(id.into())
            .role(Role::CheckBox)
            .aria_label(label.clone())
            .tab_index(0)
            .cursor_pointer()
            .flex()
            .flex_none()
            .items_center()
            .gap_1p5()
            .min_h(px(24.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(16.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if on { accent } else { self.kit.c("textDim") })
                    .when(on, |d| {
                        d.bg(accent)
                            .child(frame::icon(&self.kit, "check", 11., "window"))
                    }),
            )
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.finish_fields(cx);
                flip(this, cx);
                cx.notify();
            }))
    }

    fn button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        glyph: &str,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        tool_with_id(&self.kit, id, label, glyph, false, true)
            .tab_index(0)
            .bg(self.kit.c("panelRaised"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                run(this, cx);
            }))
    }

    fn head(&self, text: impl Into<SharedString>) -> Div {
        div()
            .flex_none()
            .pt_2()
            .text_color(self.kit.c("textDim"))
            .child(text.into())
    }

    fn line(&self, text: impl Into<SharedString>, tone: &str) -> Div {
        div()
            .flex_none()
            .text_color(self.kit.c(tone))
            .child(text.into())
    }

    fn row(&self, label: impl Into<SharedString>) -> Div {
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .min_h(px(28.))
            .gap_2()
            .child(
                div()
                    .w(px(112.))
                    .flex_none()
                    .text_color(self.kit.c("textDim"))
                    .child(label.into()),
            )
    }

    // ── The panel drawn ─────────────────────────────────────────────────

    fn bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let many = self.found.len() > 1 && self.material.is_none();
        let sets = many.then(|| {
            let names = self.found.iter().enumerate().map(|(n, one)| {
                let count = one["files"].as_array().map_or(0, Vec::len);
                let name = text(&one["set"]["name"]);
                let files = if count == 1 { "file" } else { "files" };
                format!(
                    "{} of {}: {name} ({count} {files})",
                    n + 1,
                    self.found.len()
                )
            });
            let names = names.collect();
            let at = self.at;
            self.combo(
                "sets".into(),
                "Which set".into(),
                names,
                at,
                260.,
                window,
                cx,
            )
        });
        let title = match &self.material {
            Some(path) => format!("Updating {}", file_name(path)),
            None if self.found.len() == 1 => "One texture set".into(),
            None => String::new(),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(34.))
            .px_2()
            .border_b_1()
            .border_color(self.kit.c("borderSoft"))
            .child(self.button(
                "textures-folder",
                "Pick a folder",
                "folder",
                cx,
                |this, cx| {
                    this.pick(true, cx);
                },
            ))
            .child(
                self.button("textures-files", "Pick maps", "image", cx, |this, cx| {
                    this.pick(false, cx);
                }),
            )
            .children(sets)
            .child(self.line(title, "textDim").px_1().truncate())
    }

    fn nothing(&self) -> Div {
        let says = "Drop the maps of a surface here, or a folder of them: color, normal, roughness or gloss, metal, occlusion, or several packed in one. They are sorted by name and looked over. Whatever isn't sure is asked, and nothing is made before you say so.";
        div()
            .flex()
            .flex_col()
            .flex_1()
            .gap_2()
            .p_3()
            .child(self.line("No texture set is open.", "text"))
            .child(self.line(says, "textDim"))
    }

    /// Everything that can be decided of the set.
    fn decisions(
        &mut self,
        set: &Set,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut out: Vec<AnyElement> = vec![];
        if self.material.is_some() {
            out.extend(self.standing(window, cx));
        } else {
            let name = self.input("name", "Name", set.name.clone(), 220., window, cx);
            out.push(self.row("Name").child(name).into_any_element());
        }
        // How big, and how it is laid on.
        let [w, h] = set.coverage.map(number);
        let own = set.mapping == Mapping::Unwrapped;
        if !own {
            let wide = self.input("wide", "Metres across", w, 64., window, cx);
            let high = self.input("high", "Metres from top to bottom", h, 64., window, cx);
            out.push(
                self.row("One picture is")
                    .child(wide)
                    .child("by")
                    .child(high)
                    .child("metres")
                    .into_any_element(),
            );
            let guess = self.found.get(self.at).map(|one| &one["set"]["coverage"]);
            if self.material.is_none() && guess == Some(&json!(set.coverage)) {
                let line = "A guess: nothing in the files says how big the real surface is. Measure it, or look it up where the maps came from.";
                out.push(
                    self.line(line, "warning")
                        .pl(px(120.))
                        .pb_1()
                        .into_any_element(),
                );
            }
        }
        let ways = [
            "In metres, on the object",
            "In metres, on the world",
            "By the object's own UVs",
        ];
        let at = set.mapping as usize;
        let ways = ways.map(String::from).to_vec();
        let ways = self.combo(
            "mapping".into(),
            "Laid on".into(),
            ways,
            at,
            220.,
            window,
            cx,
        );
        out.push(self.row("Laid on").child(ways).into_any_element());
        out.push(
            self.line(
                match set.mapping {
                    Mapping::Object => "Every side has its own upright picture, which moves, turns and grows with the object. A bending character needs its own UVs.",
                    Mapping::World => "The picture stays put in the world while the object moves. Pieces side by side run on into each other.",
                    Mapping::Unwrapped => "For a picture painted for one model: it fills the model's UVs once. A box or a flat piece shows one to a metre.",
                },
                "textDim",
            )
            .into_any_element(),
        );
        let sizes = MAX_SIZES.map(|s| format!("{s} pixels")).to_vec();
        let at = MAX_SIZES
            .iter()
            .position(|s| *s == set.max_size)
            .unwrap_or(1);
        let sizes = self.combo("size".into(), "At most".into(), sizes, at, 120., window, cx);
        out.push(self.row("At most").child(sizes).into_any_element());

        out.push(self.head("Maps").into_any_element());
        for (n, role) in DRAWN.into_iter().enumerate() {
            out.extend(self.map_row(n, role, set, window, cx));
        }
        self.rest(set, &mut out);
        self.questions(&mut out, cx);
        div()
            .id("textures-decisions")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap_1()
            .p_2()
            .list_scroll_y(window, cx)
            .children(out)
    }

    fn map_row(
        &mut self,
        n: usize,
        role: Map,
        set: &Set,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let source = set.source(role);
        let mut names = vec!["None".to_string()];
        names.extend(self.files.iter().map(|f| file_name(f).to_string()));
        let at = source.and_then(|s| self.files.iter().position(|f| f == s));
        let at = at.map_or(0, |n| n + 1);
        let label = role.label();
        let file = self.combo(
            format!("file:{n}"),
            label.into(),
            names,
            at,
            220.,
            window,
            cx,
        );
        let mut row = self.row(label).child(file);
        if role == Map::Normal
            && let Some(normal) = &set.normal
        {
            let ways = [
                "Say which way",
                "OpenGL, green is up",
                "DirectX, green is down",
            ];
            let at = match normal.green {
                None => 0,
                Some(Green::OpenGl) => 1,
                Some(Green::DirectX) => 2,
            };
            let ways = ways.map(String::from).to_vec();
            let key = "green".to_string();
            row = row.child(self.combo(key, "Green points".into(), ways, at, 170., window, cx));
        }
        let lane = match role {
            Map::Roughness => &set.roughness,
            Map::Metallic => &set.metallic,
            Map::AmbientOcclusion => &set.occlusion,
            _ => &None,
        };
        if let Some(lane) = lane {
            let all = ["Red", "Green", "Blue", "Alpha"].map(String::from).to_vec();
            let key = format!("channel:{n}");
            let word = format!("{label} from channel");
            let at = lane.channel.index();
            row = row.child(self.combo(key, word, all, at, 84., window, cx));
            let word = match role {
                Map::Roughness => "White is smooth",
                Map::Metallic => "Black is metal",
                _ => "White is hollow",
            };
            let tick = self.tick(
                format!("invert:{n}"),
                word,
                lane.invert,
                cx,
                move |this, cx| {
                    this.edit(cx, |set| {
                        if let Some(lane) = set.lane(role) {
                            lane.invert = !lane.invert;
                        }
                    });
                },
            );
            row = row.child(tick);
        }
        let mut out = vec![row.into_any_element()];
        let word = serde_json::to_value(role).unwrap_or_default();
        let mut all = self.said["drawn"].as_array().into_iter().flatten();
        if let Some(line) =
            all.find(|d| d["role"] == word && (d["draws"] == true || source.is_none()))
        {
            let line = self
                .line(text(&line["text"]), "textDim")
                .pl(px(120.))
                .pb_1();
            out.push(line.into_any_element());
        }
        out
    }

    /// The files nothing is drawn from, and why.
    fn rest(&self, set: &Set, out: &mut Vec<AnyElement>) {
        if set.kept.is_empty() {
            return;
        }
        out.push(self.head("Kept, and not drawn").into_any_element());
        let all = self.said["drawn"].as_array().cloned().unwrap_or_default();
        for kept in &set.kept {
            let said = all
                .iter()
                .find(|d| d["draws"] == false && d["source"] == kept.source.as_str());
            let why = said.map(|d| text(&d["text"])).unwrap_or_default();
            out.push(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .child(format!(
                        "{} ({})",
                        file_name(&kept.source),
                        kept.role.label().to_lowercase()
                    ))
                    .child(self.line(why, "textDim"))
                    .into_any_element(),
            );
        }
    }

    /// What stops it, what is asked, and what is good to know.
    fn questions(&self, out: &mut Vec<AnyElement>, cx: &Context<Self>) {
        let issues = self.said["issues"].as_array().cloned().unwrap_or_default();
        let level = |level: &str| {
            issues
                .iter()
                .filter(|i| i["level"] == level)
                .cloned()
                .collect::<Vec<_>>()
        };
        let (stop, ask, note) = (level("stop"), level("ask"), level("note"));
        if !stop.is_empty() || !ask.is_empty() {
            out.push(self.head("Before it can be made").into_any_element());
        }
        for one in stop {
            out.push(self.line(text(&one["text"]), "danger").into_any_element());
        }
        for (n, one) in ask.into_iter().enumerate() {
            let id = text(&one["id"]);
            let yes = self.button(("textures-yes", n), "Yes", "check", cx, move |this, cx| {
                let id = id.clone();
                this.edit(cx, |set| set.confirmed.push(id));
            });
            out.push(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(self.line(text(&one["text"]), "warning").flex_1().min_w_0())
                    .child(yes)
                    .into_any_element(),
            );
        }
        let notes = self.found.get(self.at).filter(|_| self.material.is_none());
        let notes = notes
            .and_then(|f| f["notes"].as_array())
            .cloned()
            .unwrap_or_default();
        let notes: Vec<String> = notes
            .iter()
            .map(text)
            .chain(note.iter().map(|n| text(&n["text"])))
            .collect();
        if !notes.is_empty() {
            out.push(self.head("Good to know").into_any_element());
        }
        for note in notes {
            out.push(self.line(note, "textDim").into_any_element());
        }
    }

    /// Of a material that was made before: what changed since.
    fn standing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![];
        let sources = self.read["sources"].as_array().cloned().unwrap_or_default();
        let has = |key: &str, word: &str| -> Vec<String> {
            let all = sources.iter().filter(|s| s[key] == word);
            all.map(|s| text(&s["name"])).collect()
        };
        let newer = has("originStanding", "changed");
        if !newer.is_empty() {
            let line = format!("Changed where they came from: {}", newer.join(", "));
            out.push(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(self.line(line, "warning").flex_1().min_w_0())
                    .child(self.button(
                        "textures-newer",
                        "Take the new ones",
                        "refresh-cw",
                        cx,
                        Self::refresh_originals,
                    ))
                    .into_any_element(),
            );
        }
        let changed = has("standing", "changed");
        if !changed.is_empty() {
            let line = format!(
                "Changed in the project: {}. Update to draw them",
                changed.join(", ")
            );
            out.push(self.line(line, "warning").into_any_element());
        }
        let gone = has("standing", "missing");
        if !gone.is_empty() {
            let line = format!(
                "The project's copy is gone: {}. What is drawn stays as it is",
                gone.join(", ")
            );
            out.push(self.line(line, "danger").into_any_element());
        }
        let own = self.read["changed"].as_array().cloned().unwrap_or_default();
        if !own.is_empty() {
            let own: Vec<String> = own.iter().map(|k| text(k).replace('_', " ")).collect();
            let line = format!("Yours, and staying as you set it: {}", own.join(", "));
            out.push(self.line(line, "textDim").into_any_element());
        }
        let painted = self.read["textures"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let painted: Vec<String> = painted
            .iter()
            .filter(|t| t["standing"] == "changed")
            .map(|t| file_name(t["file"].as_str().unwrap_or_default()).to_string())
            .collect();
        if !painted.is_empty() {
            let line = format!("Changed by hand since it was made: {}", painted.join(", "));
            out.push(self.line(line, "warning").into_any_element());
            let ways = ["Say what to do", "Keep it as it is", "Make it anew"];
            let at = match self.edited {
                None => 0,
                Some("keep") => 1,
                Some(_) => 2,
            };
            let ways = ways.map(String::from).to_vec();
            let word = "What becomes of it".to_string();
            let ways = self.combo("edited".into(), word, ways, at, 160., window, cx);
            out.push(self.row("Those").child(ways).into_any_element());
        }
        let users = self.read["users"].as_u64().unwrap_or_default();
        let line = match users {
            0 => "No object wears it yet".to_string(),
            1 => "1 object wears it and follows".into(),
            n => format!("{n} objects wear it and follow"),
        };
        out.push(self.line(line, "textDim").into_any_element());
        out
    }

    /// The last row: where it goes, and the button that does it.
    fn foot(&mut self, cx: &mut Context<Self>) -> Div {
        let foot = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_2()
            .py_1p5()
            .border_t_1()
            .border_color(self.kit.c("borderSoft"));
        if self.busy() {
            let share = self.progress["share"].as_f64().unwrap_or_default();
            let what = self.progress["what"].as_str().unwrap_or("Starting");
            let line = format!("{what}, {:.0} percent", share * 100.);
            return foot
                .child(self.line(line, "text").flex_1())
                .child(self.button("textures-stop", "Stop", "x", cx, |this, cx| {
                    this.ask("cancel_texture_set", json!({}), Wait::Nothing, cx);
                }));
        }
        if self.running {
            return foot.child(self.line("Stop the game to make or update a material.", "textDim"));
        }
        let again = self.material.is_some();
        let mut foot = foot;
        if !again && let Some((_, name)) = self.selected.clone() {
            let (on, white) = (self.put_on, self.white);
            foot = foot.child(self.tick(
                "textures-put",
                format!("Put it on {name}"),
                on,
                cx,
                |this, _| {
                    this.put_on = !this.put_on;
                },
            ));
            if on {
                let word = format!("Make {name}'s own color white, so it doesn't tint it");
                foot = foot.child(self.tick("textures-white", word, white, cx, |this, cx| {
                    this.white = !this.white;
                    if this.on_object {
                        this.show_on_object(cx);
                    }
                }));
            }
        } else if !again {
            foot = foot.child(self.line(
                "Select an object to put it on, or make the material alone.",
                "textDim",
            ));
        }
        let waits = self.open_questions().len();
        let painted = again
            && self.edited.is_none()
            && self.read["textures"]
                .as_array()
                .is_some_and(|all| all.iter().any(|t| t["standing"] == "changed"));
        let why = match (self.ready(), painted, waits) {
            (true, true, _) => Some("Say what becomes of the texture changed by hand".to_string()),
            (true, false, _) => None,
            (_, _, 0) => Some("Looking it over".into()),
            (_, _, 1) => Some("One thing to settle first".into()),
            (_, _, n) => Some(format!("{n} things to settle first")),
        };
        let put = self.put_on && self.selected.is_some();
        let label = match (again, put) {
            (true, _) => "Update the material",
            (false, true) => "Create and apply",
            (false, false) => "Create the material",
        };
        foot = foot.child(div().flex_1());
        match why {
            Some(why) => foot.child(self.line(why, "textDim")),
            None => foot.child(
                self.button("textures-make", label, "check", cx, Self::make)
                    .bg(self.kit.c("selection")),
            ),
        }
    }
}

impl Focusable for TexturesPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TexturesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = self.width >= WIDE;
        let soft = self.kit.c("borderSoft");
        let bar = self.bar(window, cx);
        let body = match self.set.clone() {
            None if self.busy() => div()
                .flex_1()
                .p_3()
                .child(self.line("Looking the files over", "textDim"))
                .into_any_element(),
            None => self.nothing().into_any_element(),
            Some(set) => {
                let beside = self.width >= WIDEST;
                let stage = self.stage_view(beside, cx);
                let decisions = self.decisions(&set, window, cx);
                let body = div().flex().flex_1().min_h_0();
                if wide {
                    body.child(decisions)
                        .child(
                            stage
                                .w(px(if beside { 560. } else { 340. }))
                                .flex_none()
                                .h_full()
                                .border_l_1()
                                .border_color(soft),
                        )
                        .into_any_element()
                } else {
                    body.flex_col()
                        .child(
                            stage
                                .h(px(210.))
                                .flex_none()
                                .border_b_1()
                                .border_color(soft),
                        )
                        .child(decisions)
                        .into_any_element()
                }
            }
        };
        let foot = (self.set.is_some() || self.busy()).then(|| self.foot(cx));
        let refused = self.refused.clone();
        let refused = refused.map(|why| self.line(why, "danger").px_2().py_1());
        let told = self.told.clone();
        let told = told.map(|what| self.line(what, "text").px_2().py_1());
        let hover = self.kit.c("selection");
        div()
            .id("textures-panel")
            .track_focus(&self.focus)
            .size_full()
            .bg(self.kit.c("panel"))
            .text_size(px(12.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(hover))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.bring(paths.paths(), cx);
            }))
            .child(bar)
            .children(refused)
            .children(told)
            .child(body)
            .children(foot)
    }
}
