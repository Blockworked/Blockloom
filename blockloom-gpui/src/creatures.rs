//! The Creatures panel: a family's parts, genes and moods, variants of it to
//! look at, edit and turn down, and the ones that are alive while the game
//! runs. Every change of a family goes to the project at once, in one undo
//! step. A variant changes nothing until somebody takes it.
mod form;
mod pages;

use crate::{
    Editor, frame,
    workspace::{PanelId, tool_with_id},
};
use blockloom_core::creature::draw::{Outline, outlines};
use blockloom_core::creature::plan::Plan;
use blockloom_core::creature::recipe::Family;
use blockloom_core::living::view::{CreatureView, FamilyLine};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Combo, Control, Field as TextField};
use form::{Act, Around, Field, Group, Kind, Row};
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::Rc;

/// Narrower than this, what is picked goes under the list.
const WIDE: f64 = 560.;
/// Degrees the drawing turns with one click.
const TURN: f32 = 45.;

/// A command for the project, and what its answer is for.
pub(super) struct Ask {
    cmd: &'static str,
    args: Value,
    token: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Family,
    Variants,
    Alive,
}

/// What an answer is for.
#[derive(Clone, Debug, PartialEq)]
enum Wait {
    Save,
    Made,
    Check(String),
    Offers,
    /// A variant that was edited, by its old id.
    Edited(String),
    Gone(String),
    Taken,
    Placed,
    /// A family on real physics, or one variant of it.
    Tried(Option<String>),
}

struct Input {
    control: Entity<StitchControl>,
    owner: (String, Group, usize),
    value: String,
}

/// What somebody asks of the variants.
#[derive(Clone, Debug)]
struct Wish {
    how: String,
    count: u32,
    seed: u64,
    keep: Vec<String>,
    measure: String,
    least: String,
    most: String,
    prefer: String,
}

pub(super) struct CreaturesPanel {
    kit: Rc<Kit>,
    focus: FocusHandle,
    width: f64,
    shown: bool,
    page: Page,
    /// The open family's id.
    open: Option<String>,
    families: form::Options,
    around: Around,
    /// The project's own document as last read, and the one worked on.
    seen: Value,
    draft: Value,
    family: Family,
    /// Marks that were sent and not seen in the project yet.
    owed: Vec<String>,
    pick: (Group, usize),
    inputs: HashMap<String, Input>,
    refused: Option<String>,
    said: Option<String>,
    running: bool,
    lines: Vec<FamilyLine>,
    /// Whom of the living is looked at, and what they are like.
    whom: String,
    body: Option<Box<CreatureView>>,
    told: Option<(bool, String)>,
    waits: HashMap<u64, Wait>,
    next: u64,
    check: Value,
    wish: Wish,
    offers: Vec<Value>,
    /// What the last ones that weren't offered failed on.
    failed: Option<String>,
    /// The variant whose genes are open.
    editing: Option<String>,
    turn: f32,
}

impl EventEmitter<Ask> for CreaturesPanel {}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

impl Editor {
    pub(crate) fn ensure_creatures(&mut self, cx: &mut Context<Self>) -> Entity<CreaturesPanel> {
        if let Some(panel) = &self.creatures {
            return panel.clone();
        }
        let panel = cx.new(|cx| CreaturesPanel::new(self.kit.clone(), cx));
        cx.subscribe(&panel, move |this, source, ask: &Ask, cx| {
            if this.creatures.as_ref() == Some(&source) {
                let mut args = ask.args.clone();
                if let Some(token) = ask.token {
                    args["_creatures"] = token.into();
                }
                this.request(ask.cmd, args, cx);
            }
        })
        .detach();
        self.creatures = Some(panel.clone());
        self.sync_creatures(cx);
        panel
    }

    pub(super) fn sync_creatures(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.creatures {
            panel.update(cx, |panel, cx| panel.sync(&self.state, cx));
        }
    }

    /// A new look at the running game, several times a second.
    pub(super) fn sync_creatures_run(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.creatures
            && panel.read(cx).shown
        {
            panel.update(cx, |panel, cx| panel.follow(&self.state, cx));
        }
    }

    /// The living world is only followed while a panel is open that shows it.
    pub(super) fn show_creatures(&mut self, cx: &mut Context<Self>) {
        let shown = self.panel_visible_anywhere(&PanelId::Creatures);
        if let Some(panel) = &self.creatures
            && panel.read(cx).shown != shown
        {
            panel.update(cx, |panel, cx| {
                panel.shown = shown;
                panel.tell(cx);
                panel.look_again(cx);
            });
        }
    }

    pub(super) fn creatures_reply(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &self.creatures {
            panel.update(cx, |panel, cx| panel.answer(token, result, cx));
        }
    }
}

impl CreaturesPanel {
    fn new(kit: Rc<Kit>, cx: &mut Context<Self>) -> Self {
        let family = Family::default();
        Self {
            kit,
            focus: cx.focus_handle(),
            width: 0.,
            shown: false,
            page: Page::Family,
            open: None,
            families: vec![],
            around: Around::default(),
            seen: Value::Null,
            draft: form::open(&family),
            family,
            owed: vec![],
            pick: (Group::Family, 0),
            inputs: HashMap::new(),
            refused: None,
            said: None,
            running: false,
            lines: vec![],
            whom: String::new(),
            body: None,
            told: None,
            waits: HashMap::new(),
            next: 1,
            check: Value::Null,
            wish: Wish {
                how: "sample".into(),
                count: 4,
                seed: 1,
                keep: vec![],
                measure: "feet".into(),
                least: String::new(),
                most: String::new(),
                prefer: String::new(),
            },
            offers: vec![],
            failed: None,
            editing: None,
            turn: 35.,
        }
    }

    pub(super) fn shown(&self) -> bool {
        self.shown
    }

    /// Whether variants are open here that go for this project as well: its family is the
    /// one they were made from.
    pub(super) fn has_variants_for(&self, state: &Value) -> bool {
        let families = &state["project"]["living"]["creatures"]["families"];
        !self.offers.is_empty()
            && (families.as_array()).is_some_and(|all| all.iter().any(|f| *f == self.seen))
    }

    // ── What the project says ───────────────────────────────────────────

    pub(super) fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        let project = &state["project"];
        let living = &project["living"];
        let none = vec![];
        let list = |v: &Value| v.as_array().unwrap_or(&none).clone();
        let named = |v: &Value| {
            let (id, name) = (text(&v["id"]), text(&v["name"]));
            let label = if name.trim().is_empty() {
                id.clone()
            } else {
                name
            };
            (id, label)
        };
        let families: form::Options = (list(&living["creatures"]["families"]).iter())
            .map(named)
            .collect();
        let mut actors: Vec<String> = (list(&project["actors"]).iter())
            .map(|a| text(&a["name"]))
            .collect();
        actors.sort_by_key(|a| a.to_lowercase());
        actors.dedup();
        let around = Around {
            regions: list(&living["regions"]).iter().map(named).collect(),
            actors,
        };
        if self.families != families || self.around != around {
            (self.families, self.around) = (families, around);
            cx.notify();
        }
        let there = |id: &String| self.families.iter().any(|(f, _)| f == id);
        if !self.open.as_ref().is_some_and(there) {
            let first = self.families.first().map(|(id, _)| id.clone());
            if self.open != first {
                self.show(first, cx);
            }
        }
        let document = (list(&living["creatures"]["families"]).into_iter())
            .find(|f| Some(&text(&f["id"])) == self.open.as_ref())
            .unwrap_or_default();
        if self.seen != document {
            self.seen = document;
            let mark = self.project_family().mark();
            // One on its way here that another change has overtaken.
            match self.owed.iter().position(|m| *m == mark) {
                Some(place) => {
                    self.owed.drain(..=place);
                }
                None => self.owed.clear(),
            }
            if self.owed.is_empty() {
                self.take_in();
            }
            self.look_again(cx);
            cx.notify();
        }
        let running = state["running"] == true;
        if self.running != running {
            self.running = running;
            (self.lines, self.body) = (vec![], None);
            self.page = match (running, self.page) {
                (true, _) if self.open.is_some() => Page::Alive,
                (false, Page::Alive) => Page::Family,
                (_, page) => page,
            };
            self.tell(cx);
            cx.notify();
        }
        self.follow(state, cx);
    }

    fn project_family(&self) -> Family {
        Family::deserialize(&self.seen).unwrap_or_default()
    }

    /// Works on from the project's own document.
    fn take_in(&mut self) {
        let family = self.project_family();
        if self.family != family {
            let recipe = self.family.recipe.digest() != family.recipe.digest();
            self.draft = form::open(&family);
            self.family = family;
            if recipe {
                self.offers.clear();
                self.editing = None;
            }
        }
        self.settle();
    }

    /// Lets go of what is no longer there.
    fn settle(&mut self) {
        let (group, at) = self.pick;
        match form::count(&self.family, group) {
            0 => self.pick = (Group::Family, 0),
            count => self.pick.1 = at.min(count - 1),
        }
    }

    fn follow(&mut self, state: &Value, cx: &mut Context<Self>) {
        if !self.running {
            return;
        }
        let living = &state["status"]["living"];
        if living.is_null() {
            return;
        }
        let lines = Vec::<FamilyLine>::deserialize(&living["families"]).unwrap_or_default();
        let body = Option::<Box<CreatureView>>::deserialize(&living["person"]["creature"])
            .unwrap_or_default()
            .filter(|b| b.line.id == self.whom);
        if self.lines != lines || (body.is_some() && self.body != body) {
            self.lines = lines;
            if body.is_some() {
                self.body = body;
            }
            cx.notify();
        }
        // Somebody to look at, until one is picked.
        if self.whom.is_empty() {
            let first = (self.lines.iter())
                .find(|l| Some(&l.id) == self.open.as_ref())
                .and_then(|l| l.members.first())
                .map(|m| m.id.clone());
            if let Some(first) = first {
                self.look_at(first, cx);
            }
        }
    }

    fn look_at(&mut self, whom: String, cx: &mut Context<Self>) {
        if self.whom != whom {
            (self.whom, self.body) = (whom, None);
            self.tell(cx);
            cx.notify();
        }
    }

    fn show(&mut self, family: Option<String>, cx: &mut Context<Self>) {
        self.open = family;
        self.seen = Value::Null;
        self.owed.clear();
        self.pick = (Group::Family, 0);
        self.inputs.clear();
        self.offers.clear();
        self.wish.keep.clear();
        self.check = Value::Null;
        (self.refused, self.said, self.failed) = (None, None, None);
        (self.editing, self.body) = (None, None);
        self.whom.clear();
        cx.notify();
    }

    /// Follows the running living world, and one of its creatures.
    fn tell(&mut self, cx: &mut Context<Self>) {
        let wanted = (self.shown && self.running, self.whom.clone());
        // Nothing to stop when nothing was asked for.
        if self.told.as_ref() == Some(&wanted) || (self.told.is_none() && !wanted.0) {
            return;
        }
        self.told = Some(wanted.clone());
        let args = json!({"on": wanted.0, "region": "", "person": wanted.1});
        self.ask("watch_living_world", args, None, cx);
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
        (self.inputs.values()).any(|input| input.control.focus_handle(cx).is_focused(window))
    }

    // ── Asking and being answered ───────────────────────────────────────

    fn ask(&mut self, cmd: &'static str, args: Value, wait: Option<Wait>, cx: &mut Context<Self>) {
        let token = wait.map(|wait| {
            self.next += 1;
            self.waits.insert(self.next, wait);
            self.next
        });
        cx.emit(Ask { cmd, args, token });
    }

    fn waiting(&self, wait: impl Fn(&Wait) -> bool) -> bool {
        self.waits.values().any(wait)
    }

    /// Checks the family anew, one check at a time.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.open.clone().filter(|_| self.shown) else {
            return;
        };
        if !self.waiting(|w| matches!(w, Wait::Check(_))) {
            let wait = Wait::Check(self.family.mark());
            self.ask("check_creature_family", json!({"id": open}), Some(wait), cx);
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
        let place = |all: &[Value], id: &str| all.iter().position(|o| o["id"] == id);
        match (wait, result) {
            (Wait::Check(mark), result) => {
                self.check = result.unwrap_or_default();
                if mark != self.family.mark() && self.owed.is_empty() {
                    self.look_again(cx);
                }
            }
            (Wait::Save, Ok(_)) => {}
            (Wait::Save, Err(why)) => {
                // Back to what the project has.
                self.owed.clear();
                self.family = Family::default();
                self.take_in();
                self.refused = Some(why);
            }
            (Wait::Made | Wait::Taken, Ok(made)) => {
                self.offers.clear();
                (self.editing, self.failed) = (None, None);
                self.show(Some(text(&made["family"])), cx);
                self.page = Page::Family;
            }
            (Wait::Offers, Ok(found)) => {
                self.offers = found["offers"].as_array().cloned().unwrap_or_default();
                let looked = found["looked"].as_u64().unwrap_or_default();
                let most = found["failed"].as_object().and_then(|failed| {
                    let all = failed
                        .iter()
                        .filter_map(|(what, n)| Some((n.as_u64()?, what)));
                    all.max()
                });
                self.failed = match (self.offers.is_empty(), most) {
                    (true, Some((n, what))) => Some(format!(
                        "None of {looked} that were looked at keep to it. {n} fail on {what}: loosen that, or widen a gene"
                    )),
                    (true, None) => Some(format!(
                        "All {looked} that were looked at were the same as before: unlock a gene, or try another number"
                    )),
                    _ => None,
                };
            }
            (Wait::Edited(old), Ok(offer)) => {
                if let Some(at) = place(&self.offers, &old) {
                    if self.editing.as_ref() == Some(&old) {
                        self.editing = Some(text(&offer["id"]));
                    }
                    self.offers[at] = offer;
                    self.inputs.clear();
                }
            }
            (Wait::Gone(id), Ok(_)) => self.offers.retain(|o| o["id"] != *id),
            (Wait::Placed, Ok(_)) => {
                self.said = Some("It stands in the scene as ordinary actors.".into());
            }
            (Wait::Tried(of), Ok(tried)) => {
                let why = text(&tried["why"]);
                let is = if tried["ok"] == true { "pass" } else { "fail" };
                let list = match of {
                    None => Some(&mut self.check),
                    Some(id) => place(&self.offers, &id).map(|at| &mut self.offers[at]),
                };
                let findings = list.and_then(|l| l["findings"].as_array_mut());
                for finding in findings.into_iter().flatten() {
                    if finding["what"] == blockloom_core::creature::propose::REAL {
                        (finding["is"], finding["why"]) = (json!(is), json!(why));
                    }
                }
            }
            (_, Err(why)) => self.refused = Some(why),
        }
        cx.notify();
    }

    // ── Changing the document ───────────────────────────────────────────

    fn change(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Value) -> Result<(), String>,
    ) {
        let mut next = self.draft.clone();
        let done = edit(&mut next).and_then(|()| form::parse(&next));
        match done {
            Err(why) => self.refused = Some(why),
            Ok(family) if family == self.family => self.refused = None,
            Ok(family) => {
                self.refused = None;
                let was = self.family.mark();
                self.owed.push(family.mark());
                self.draft = form::open(&family);
                self.family = family;
                self.settle();
                let args = json!({"id": self.open, "family": self.draft, "was": was});
                self.ask("edit_creature_family", args, Some(Wait::Save), cx);
            }
        }
        cx.notify();
    }

    fn rows(&self) -> Vec<Row> {
        let (group, at) = self.pick;
        form::rows(&self.draft, &self.family, &self.around, group, at)
    }

    fn pick(&mut self, group: Group, at: usize, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        if self.pick != (group, at) {
            self.pick = (group, at);
            self.inputs.clear();
        }
        self.page = Page::Family;
        cx.notify();
    }

    fn add(&mut self, group: Group, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        if let Some(item) = form::new_item(&self.family, group, &self.around) {
            self.pick = (group, form::count(&self.family, group));
            self.inputs.clear();
            self.change(cx, |draft| {
                form::act(draft, &Act::Push(group.path().into(), item));
                Ok(())
            });
        }
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        let (group, at) = self.pick;
        self.inputs.clear();
        self.change(cx, |draft| form::remove(draft, group, at));
    }

    fn act(&mut self, act: &Act, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        self.inputs.clear();
        self.change(cx, |draft| {
            form::act(draft, act);
            Ok(())
        });
    }

    /// Writes any field still being typed in.
    fn finish_fields(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<_> = self.inputs.keys().cloned().collect();
        keys.iter().for_each(|path| self.finish_field(path, cx));
    }

    fn finish_field(&mut self, path: &str, cx: &mut Context<Self>) {
        let owner = self.owner();
        let Some(input) = self.inputs.get_mut(path) else {
            return;
        };
        let Some(raw) = input.control.read(cx).text() else {
            return;
        };
        if raw == input.value || input.owner != owner {
            return;
        }
        // Put back, and filled again from the document if this goes through.
        let was = input.value.clone();
        input.control.update(cx, |c, cx| c.set_text(&was, cx));
        self.put(path, &raw, cx);
    }

    fn owner(&self) -> (String, Group, usize) {
        let open = self.open.clone().unwrap_or_default();
        (open, self.pick.0, self.pick.1)
    }

    fn put(&mut self, path: &str, raw: &str, cx: &mut Context<Self>) {
        if let Some(own) = path.strip_prefix("wish:") {
            self.wish_for(own, raw, cx);
            return;
        }
        if let Some(gene) = path.strip_prefix("gene:") {
            let (Some(editing), Ok(value)) = (self.editing.clone(), raw.trim().parse::<i64>())
            else {
                self.refused = Some("Write a whole number".into());
                cx.notify();
                return;
            };
            self.refused = None;
            let mut genes = serde_json::Map::new();
            genes.insert(gene.to_string(), json!(value));
            let args = json!({"variant": editing, "genes": genes});
            self.ask(
                "edit_creature_variant",
                args,
                Some(Wait::Edited(editing)),
                cx,
            );
            return;
        }
        let rows = self.rows();
        if let Some(field) = form::fields(&rows).into_iter().find(|f| f.path == path) {
            let field = field.clone();
            self.change(cx, |draft| form::write(draft, &field, raw));
        }
    }

    fn wish_for(&mut self, what: &str, raw: &str, cx: &mut Context<Self>) {
        let raw = raw.trim();
        let wish = &mut self.wish;
        let limit = |raw: &str| raw.is_empty() || raw.parse::<i64>().is_ok();
        self.refused = None;
        match what {
            "how" => wish.how = raw.into(),
            "measure" => wish.measure = raw.into(),
            "prefer" => wish.prefer = raw.into(),
            "least" if limit(raw) => wish.least = raw.into(),
            "most" if limit(raw) => wish.most = raw.into(),
            "count" if raw.parse::<u32>().is_ok() => wish.count = raw.parse().unwrap_or(4),
            "seed" if raw.parse::<u64>().is_ok() => wish.seed = raw.parse().unwrap_or(1),
            _ => self.refused = Some("Write a whole number, 0 or more".into()),
        }
        cx.notify();
    }

    fn propose(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let wish = &self.wish;
        let limit = |raw: &str| raw.parse::<i64>().ok();
        let (least, most) = (limit(&wish.least), limit(&wish.most));
        let mut bounds = vec![];
        if least.is_some() || most.is_some() {
            bounds.push(json!({"measure": wish.measure, "least": least, "most": most}));
        }
        let prefer = Some(&wish.prefer).filter(|p| !p.is_empty());
        let asked = json!({
            "how": wish.how, "count": wish.count, "seed": wish.seed,
            "keep": wish.keep, "bounds": bounds, "prefer": prefer,
        });
        self.offers.clear();
        (self.editing, self.failed, self.refused, self.said) = (None, None, None, None);
        let args = json!({"id": self.open, "wish": asked});
        self.ask("propose_creatures", args, Some(Wait::Offers), cx);
        cx.notify();
    }

    fn try_out(&mut self, variant: Option<String>, cx: &mut Context<Self>) {
        self.refused = None;
        let args = match &variant {
            Some(id) => json!({"variant": id}),
            None => json!({"id": self.open}),
        };
        self.ask("try_creature", args, Some(Wait::Tried(variant)), cx);
        cx.notify();
    }

    fn place(&mut self, variant: Option<String>, cx: &mut Context<Self>) {
        (self.refused, self.said) = (None, None);
        let args = match variant {
            Some(id) => json!({"variant": id}),
            None => json!({"id": self.open}),
        };
        self.ask("place_creature", args, Some(Wait::Placed), cx);
    }

    /// The whole grown body, as its recipe makes it now.
    fn picture(&self) -> Vec<Outline> {
        let recipe = &self.family.recipe;
        Plan::grown(recipe, &recipe.genes())
            .map(|plan| outlines(recipe, &plan, None, self.turn))
            .unwrap_or_default()
    }
}

impl Focusable for CreaturesPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
