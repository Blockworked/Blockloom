//! The Ecology panel: a terrain's layers in the order they grow, the rules
//! each grows by, its masks, and why one spot is full or empty. Every change
//! goes to the project at once, in one undo step.
mod controls;
mod pages;

use crate::{Editor, workspace::PanelId};
use blockloom_core::terrain::TerrainSpec;
use blockloom_core::terrain::ecology::{
    EcologyEdit, EcologyRule, Explanation, LayerRef, RuleEffect, RulePreset, RuleSide, RuleSource,
};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::Rc;

/// Narrower than this, what is picked goes under the list.
const WIDE: f64 = 620.;

/// A command for the project, or something for the editor around the panel.
pub(super) enum Ask {
    Command {
        cmd: &'static str,
        args: Value,
        token: Option<u64>,
    },
    /// Turns the scene view's Probe tool on or off.
    Probe(String),
    /// Takes up the brush to paint a mask.
    Paint(String, u8),
}

/// What an answer is for.
#[derive(Clone, Debug, PartialEq)]
enum Wait {
    Change,
    /// A report on this actor as it was at this change.
    Report(String, u64),
    Spot,
    Mark,
}

struct Input {
    control: Entity<StitchControl>,
    /// The layer, rule and terrain it was filled from.
    owner: (String, LayerRef, Option<usize>),
    value: String,
}

pub(super) struct EcologyPanel {
    kit: Rc<Kit>,
    focus: FocusHandle,
    width: f64,
    shown: bool,
    open: Option<String>,
    terrains: Vec<(String, String)>,
    spec: TerrainSpec,
    /// Goes up with every change seen of the project that could matter here.
    changes: u64,
    seen: Value,
    pick: LayerRef,
    /// The rule whose settings are out.
    rule: Option<usize>,
    /// What the next rule added will be.
    preset: RulePreset,
    inputs: HashMap<String, Input>,
    report: Value,
    /// The spot picked, and what every layer does nearest to it.
    spot: Option<[f32; 2]>,
    probed: u64,
    said: Vec<Explanation>,
    probing: bool,
    refused: Option<String>,
    sorry: Option<String>,
    running: bool,
    waits: HashMap<u64, Wait>,
    next: u64,
}

impl EventEmitter<Ask> for EcologyPanel {}

impl Editor {
    pub(crate) fn ensure_ecology(&mut self, cx: &mut Context<Self>) -> Entity<EcologyPanel> {
        if let Some(panel) = &self.ecology {
            return panel.clone();
        }
        let panel = cx.new(|cx| EcologyPanel::new(self.kit.clone(), cx));
        cx.subscribe(&panel, move |this, source, ask: &Ask, cx| {
            if this.ecology.as_ref() != Some(&source) {
                return;
            }
            match ask {
                Ask::Command { cmd, args, token } => {
                    let mut args = args.clone();
                    if let Some(token) = token {
                        args["_ecology"] = (*token).into();
                    }
                    this.request(cmd, args, cx);
                }
                Ask::Probe(actor) => {
                    this.request("select_actor", json!({"actorId": actor}), cx);
                    this.toggle_probe(cx);
                }
                Ask::Paint(actor, mask) => {
                    this.request("select_actor", json!({"actorId": actor}), cx);
                    this.paint_mask(*mask, cx);
                }
            }
        })
        .detach();
        self.ecology = Some(panel.clone());
        self.sync_ecology(cx);
        panel
    }

    /// Opens a terrain's ecology, wherever the panel is.
    pub(super) fn open_ecology(
        &mut self,
        actor: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.ensure_ecology(cx);
        self.reveal_dock_panel(PanelId::Ecology, window, cx);
        panel.update(cx, |panel, cx| {
            panel.finish_fields(cx);
            panel.show(Some(actor), cx);
        });
        self.sync_ecology(cx);
    }

    pub(super) fn sync_ecology(&mut self, cx: &mut Context<Self>) {
        let probing = self.probing();
        if let Some(panel) = &self.ecology {
            panel.update(cx, |panel, cx| panel.sync(&self.state, probing, cx));
        }
    }

    pub(super) fn show_ecology(&mut self, cx: &mut Context<Self>) {
        let shown = self.panel_visible_anywhere(&PanelId::Ecology);
        if let Some(panel) = &self.ecology
            && panel.read(cx).shown != shown
        {
            panel.update(cx, |panel, cx| {
                panel.shown = shown;
                panel.look_again(cx);
            });
        }
    }

    pub(super) fn ecology_reply(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &self.ecology {
            panel.update(cx, |panel, cx| panel.answer(token, result, cx));
        }
    }
}

/// The terrains of the open scene, by id and name.
fn terrains(project: &Value) -> Vec<(String, String)> {
    let actors = project["actors"].as_array().into_iter().flatten();
    actors
        .filter(|a| terrain(a).is_some())
        .map(|a| (text(&a["id"]), text(&a["name"])))
        .collect()
}

fn terrain(actor: &Value) -> Option<&Value> {
    let mut all = actor["components"].as_array()?.iter();
    Some(&all.find(|c| c["component"] == "Terrain")?["terrain"])
}

/// What of a project decides what grows on a terrain: the terrain, and every
/// actor its rules might measure to.
fn matters(project: &Value, open: &str) -> Value {
    let actors = project["actors"].as_array().into_iter().flatten();
    actors
        .map(|a| {
            if a["id"] == open {
                json!([terrain(a), a["components"][0]])
            } else {
                json!([a["id"], a["name"], a["components"]])
            }
        })
        .collect()
}

impl EcologyPanel {
    fn new(kit: Rc<Kit>, cx: &mut Context<Self>) -> Self {
        Self {
            kit,
            focus: cx.focus_handle(),
            width: 0.,
            shown: false,
            open: None,
            terrains: vec![],
            spec: TerrainSpec::default(),
            changes: 0,
            seen: Value::Null,
            pick: LayerRef::Scatter { layer: 0 },
            rule: None,
            preset: RulePreset::Shelter,
            inputs: HashMap::new(),
            report: Value::Null,
            spot: None,
            probed: 0,
            said: vec![],
            probing: false,
            refused: None,
            sorry: None,
            running: false,
            waits: HashMap::new(),
            next: 1,
        }
    }

    pub(super) fn sync(&mut self, state: &Value, probing: bool, cx: &mut Context<Self>) {
        let project = &state["project"];
        let running = state["running"] == true;
        if self.running != running || self.probing != probing {
            (self.running, self.probing) = (running, probing);
            cx.notify();
        }
        let all = terrains(project);
        if self.terrains != all {
            self.terrains = all;
            cx.notify();
        }
        let is_there = |id: &str| self.terrains.iter().any(|(own, _)| own == id);
        let selected = state["selected_actor"].as_str().unwrap_or_default();
        if is_there(selected) && self.open.as_deref() != Some(selected) {
            self.show(Some(selected.to_string()), cx);
        } else if !self.open.as_deref().is_some_and(is_there) {
            let first = self.terrains.first().map(|(id, _)| id.clone());
            if self.open != first {
                self.show(first, cx);
            }
        }
        let Some(open) = self.open.clone() else {
            return;
        };
        let now = matters(project, &open);
        if self.seen != now {
            let actors = project["actors"].as_array().into_iter().flatten();
            let own = actors.into_iter().find(|a| a["id"] == open.as_str());
            let spec = own.and_then(terrain).map(TerrainSpec::deserialize);
            if let Some(Ok(spec)) = spec {
                self.spec = spec;
            }
            self.seen = now;
            self.changes += 1;
            self.settle();
            self.look_again(cx);
            cx.notify();
        }
        let probe = &state["terrain_probe"];
        let serial = probe["serial"].as_u64().unwrap_or_default();
        if serial != self.probed {
            self.probed = serial;
            if probe["actor"] == open.as_str() {
                self.spot = <[f32; 2]>::deserialize(&probe["at"]).ok();
                self.look_at_spot(cx);
            }
        }
    }

    /// Lets go of what is no longer there.
    fn settle(&mut self) {
        let (scatter, grass) = (self.spec.scatter.len() as u32, self.spec.grass.len() as u32);
        self.pick = match self.pick {
            LayerRef::Scatter { layer } if layer < scatter => self.pick,
            LayerRef::Grass { layer } if layer < grass => self.pick,
            LayerRef::Scatter { .. } if scatter > 0 => LayerRef::Scatter { layer: scatter - 1 },
            _ if grass > 0 && scatter == 0 => LayerRef::Grass { layer: grass - 1 },
            _ => LayerRef::Scatter { layer: 0 },
        };
        let rules = self.spec.rules_of(self.pick).len();
        self.rule = self.rule.filter(|k| *k < rules);
    }

    /// Every layer, in the order they grow.
    fn layers(&self) -> Vec<LayerRef> {
        let scatter = (0..self.spec.scatter.len() as u32).map(|layer| LayerRef::Scatter { layer });
        let grass = (0..self.spec.grass.len() as u32).map(|layer| LayerRef::Grass { layer });
        scatter.chain(grass).collect()
    }

    fn show(&mut self, terrain: Option<String>, cx: &mut Context<Self>) {
        self.open = terrain;
        self.seen = Value::Null;
        self.report = Value::Null;
        (self.rule, self.spot) = (None, None);
        self.said.clear();
        self.inputs.clear();
        (self.refused, self.sorry) = (None, None);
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

    fn ask(&mut self, cmd: &'static str, mut args: Value, wait: Wait, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            return;
        };
        args["actorId"] = json!(open);
        self.next += 1;
        self.waits.insert(self.next, wait);
        cx.emit(Ask::Command {
            cmd,
            args,
            token: Some(self.next),
        });
    }

    fn change(&mut self, edit: EcologyEdit, cx: &mut Context<Self>) {
        self.refused = None;
        // Refused here already if it can't be, before anything is sent.
        if let Err(why) = self.spec.clone().edit_ecology(&edit) {
            self.refused = Some(why);
            cx.notify();
            return;
        }
        self.ask("edit_ecology", json!({"edit": edit}), Wait::Change, cx);
    }

    /// Reads the report anew, one at a time, and the spot with it.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.open.clone().filter(|_| self.shown) else {
            return;
        };
        if self.waits.values().any(|w| matches!(w, Wait::Report(..))) {
            return;
        }
        let wait = Wait::Report(open, self.changes);
        self.ask("ecology_report", json!({}), wait, cx);
        self.look_at_spot(cx);
    }

    fn look_at_spot(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.spot.filter(|_| self.shown) else {
            return;
        };
        if !self.spec.has_ecology() {
            self.said.clear();
            return;
        }
        if !self.waits.values().any(|w| *w == Wait::Spot) {
            self.ask("explain_terrain", json!({"at": at}), Wait::Spot, cx);
        }
        self.mark_spot(cx);
    }

    /// Marks the picked layer's own spot in the scene.
    fn mark_spot(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.spot
            && self.spec.has_ecology()
        {
            let args = json!({"at": at, "layer": self.pick});
            self.ask("explain_terrain", args, Wait::Mark, cx);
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
        match (wait, result) {
            (Wait::Report(of, changes), result) => {
                if self.open.as_ref() == Some(&of) {
                    match result {
                        Ok(report) => self.report = report,
                        Err(why) => self.sorry = Some(why),
                    }
                    if changes != self.changes {
                        self.look_again(cx);
                    }
                }
            }
            (Wait::Change, Err(why)) => self.refused = Some(why),
            (Wait::Spot, Ok(said)) => {
                self.sorry = None;
                self.said = Vec::deserialize(&said).unwrap_or_default();
            }
            (Wait::Spot, Err(why)) => {
                self.said.clear();
                self.sorry = Some(why);
            }
            (Wait::Change | Wait::Mark, _) => {}
        }
        cx.notify();
    }

    // ── What is picked ──────────────────────────────────────────────────

    fn pick(&mut self, layer: LayerRef, rule: Option<usize>, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        if self.pick != layer {
            self.pick = layer;
            self.inputs.clear();
            self.mark_spot(cx);
        }
        self.rule = rule;
        cx.notify();
    }

    fn picked_rule(&self) -> Option<&EcologyRule> {
        self.spec.rules_of(self.pick).get(self.rule?)
    }

    /// Changes the rule that is out.
    fn edit_rule(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut EcologyRule)) {
        if let Some(mut value) = self.picked_rule().cloned()
            && let Some(rule) = self.rule
        {
            change(&mut value);
            value.normalize();
            let layer = self.pick;
            self.change(EcologyEdit::SetRule { layer, rule, value }, cx);
        }
    }

    /// What a rule can follow by what it measures, as names.
    fn can_follow(&self, source: RuleSource) -> Vec<String> {
        let named = |key: &str| {
            let all = self.report["can_follow"][key].as_array();
            all.into_iter().flatten().map(text).collect::<Vec<_>>()
        };
        match source {
            RuleSource::Layer => {
                let above = match self.pick {
                    LayerRef::Scatter { layer } => layer as usize,
                    LayerRef::Grass { .. } => self.spec.scatter.len(),
                };
                let names = self.spec.scatter[..above].iter().map(|l| l.name.clone());
                let mut names: Vec<String> = names.collect();
                // "Trees: tall" and "Trees: low" together are "Trees*".
                let kinds = names.iter().filter_map(|n| n.split_once(": "));
                let mut kinds: Vec<String> = kinds.map(|(k, _)| k.to_string()).collect();
                kinds.sort();
                kinds.dedup_by(|a, b| a == b);
                let many = |kind: &String| {
                    let start = format!("{kind}: ");
                    names.iter().filter(|n| n.starts_with(&start)).count() > 1
                };
                let kinds: Vec<String> = kinds.iter().filter(|k| many(k)).cloned().collect();
                names.extend(kinds.into_iter().map(|k| format!("{k}*")));
                names
            }
            RuleSource::Actor => named("actors"),
            RuleSource::Corridor => named("corridors"),
            RuleSource::Paint => named("paint"),
            RuleSource::Mask => {
                let masks = self.spec.ecology.masks.iter();
                masks.map(|m| m.name.clone()).collect()
            }
            RuleSource::Shore | RuleSource::Height => named("waters"),
            RuleSource::Shelter => vec![],
        }
    }

    fn add_rule(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let (layer, preset) = (self.pick, self.preset);
        let of = self.can_follow(preset.source());
        let source = preset.source();
        if of.is_empty() && !matches!(source, RuleSource::Shelter) {
            let what = match source {
                RuleSource::Layer => "a scatter layer above this one",
                RuleSource::Paint => "a paint layer",
                RuleSource::Mask => "a mask",
                _ => "water in this scene",
            };
            self.refused = Some(format!("That rule follows {what}: add one first"));
            cx.notify();
            return;
        }
        self.rule = Some(self.spec.rules_of(layer).len());
        let of = match preset {
            // The path is what people mean, and it is seldom the first paint.
            RulePreset::PathEdge => of
                .iter()
                .find(|n| n.to_lowercase().contains("path"))
                .or(of.last()),
            _ => of.first(),
        };
        let of = of.cloned().unwrap_or_default();
        let at = None;
        let edit = EcologyEdit::AddRule {
            layer,
            preset,
            of,
            at,
        };
        self.change(edit, cx);
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

impl Focusable for EcologyPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{matters, terrains};
    use serde_json::json;

    #[test]
    fn the_panel_looks_again_only_when_something_it_reads_changed() {
        let project = json!({"actors": [
            {"id": "land", "name": "Coast", "components": [
                {"component": "Transform", "x": 0},
                {"component": "Terrain", "terrain": {"scatter": []}},
                {"component": "Script"},
            ]},
            {"id": "b", "name": "Boulder", "components": [{"component": "Transform", "x": 3}]},
        ]});
        assert_eq!(terrains(&project), [("land".into(), "Coast".into())]);
        let was = matters(&project, "land");
        let mut scripted = project.clone();
        scripted["actors"][0]["components"][2]["path"] = "a.py".into();
        assert_eq!(matters(&scripted, "land"), was);
        let mut moved = project.clone();
        moved["actors"][1]["components"][0]["x"] = 4.into();
        assert_ne!(matters(&moved, "land"), was);
    }
}
