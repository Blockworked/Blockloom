//! Pure workspace dock tree, normalization, layout solver and v1 migration.
use crate::plugins::PanelKey;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub(crate) const MAX_SPLIT_DEPTH: usize = 6;
pub(crate) const MIN_RATIO: f32 = 0.15;
pub(crate) const MAX_RATIO: f32 = 0.85;
pub(crate) const SPLIT_DIVIDER: f64 = 6.;
pub(crate) const MIN_LEFT_W: f64 = 208.;
pub(crate) const MAX_LEFT_W: f64 = 480.;
pub(crate) const DEFAULT_LEFT_W: f64 = 224.;
pub(crate) const MIN_RIGHT_W: f64 = 240.;
pub(crate) const MAX_RIGHT_W: f64 = 520.;
pub(crate) const DEFAULT_RIGHT_W: f64 = 308.;
pub(crate) const MIN_BOTTOM_H: f64 = 128.;
pub(crate) const MAX_BOTTOM_H: f64 = 560.;
pub(crate) const DEFAULT_BOTTOM_H: f64 = 220.;
pub(crate) const MIN_LEAF_W: f64 = 160.;
pub(crate) const MIN_LEAF_H: f64 = 96.;
pub(crate) const MIN_CENTER_H: f64 = 160.;
pub(crate) const LEGACY_PLUGIN_WIDTH: f64 = 388.;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum PanelId {
    Actors,
    Inspector,
    Assets,
    RunLog,
    Problems,
    Profiler,
    Git,
    Cutscenes,
    Living,
    Machines,
    Planets,
    Systems,
    Captures,
    Creatures,
    Plugin { key: PanelKey },
}

impl PanelId {
    pub(crate) const BUILTINS: [Self; 14] = [
        Self::Actors,
        Self::Inspector,
        Self::Assets,
        Self::RunLog,
        Self::Problems,
        Self::Profiler,
        Self::Git,
        Self::Cutscenes,
        Self::Living,
        Self::Machines,
        Self::Planets,
        Self::Systems,
        Self::Captures,
        Self::Creatures,
    ];

    pub(crate) fn plugin(key: PanelKey) -> Self {
        Self::Plugin { key }
    }

    pub(crate) fn plugin_key(&self) -> Option<&PanelKey> {
        match self {
            Self::Plugin { key } => Some(key),
            _ => None,
        }
    }

    pub(crate) fn default_edge(&self) -> DockEdge {
        match self {
            Self::Actors => DockEdge::Left,
            Self::Inspector => DockEdge::Right,
            _ => DockEdge::Bottom,
        }
    }

    pub(crate) fn is_editor_only(&self) -> bool {
        matches!(self, Self::Actors | Self::Inspector)
    }

    pub(crate) fn icon(&self) -> &'static str {
        match self {
            Self::Actors => "panel-left",
            Self::Inspector => "sliders-horizontal",
            Self::Assets => "folder",
            Self::RunLog => "scroll",
            Self::Problems => "triangle-alert",
            Self::Profiler => "gauge",
            Self::Git => "git-branch",
            Self::Cutscenes => "video",
            Self::Living => "sprout",
            Self::Machines => "cog",
            Self::Planets => "globe",
            Self::Systems => "orbit",
            Self::Captures => "camera",
            Self::Creatures => "dna",
            Self::Plugin { .. } => "puzzle",
        }
    }

    pub(crate) fn builtin_title(&self) -> Option<&'static str> {
        Some(match self {
            Self::Actors => "Actors",
            Self::Inspector => "Inspector",
            Self::Assets => "Assets",
            Self::RunLog => "Run log",
            Self::Problems => "Problems",
            Self::Profiler => "Profiler",
            Self::Git => "Git",
            Self::Cutscenes => "Cutscenes",
            Self::Living => "Living world",
            Self::Machines => "Machines",
            Self::Planets => "Planets",
            Self::Systems => "Star system",
            Self::Captures => "Captures",
            Self::Creatures => "Creatures",
            Self::Plugin { .. } => return None,
        })
    }

    pub(crate) fn title<'a>(&self, state: &'a serde_json::Value) -> Option<&'a str> {
        self.builtin_title()
            .or_else(|| self.plugin_key().and_then(|k| k.title(state)))
    }

    pub(crate) fn window_defaults(&self) -> (f32, f32) {
        match self {
            Self::Actors => (300., 240.),
            Self::Inspector => (300., 240.),
            Self::Captures => (980., 560.),
            Self::Assets
            | Self::Git
            | Self::Cutscenes
            | Self::Living
            | Self::Machines
            | Self::Planets
            | Self::Systems
            | Self::Creatures => (760., 420.),
            Self::RunLog | Self::Problems | Self::Profiler => (680., 360.),
            Self::Plugin { .. } => (640., 420.),
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DockEdge {
    Left,
    Right,
    #[default]
    Bottom,
}

impl DockEdge {
    pub(crate) const ALL: [Self; 3] = [Self::Left, Self::Right, Self::Bottom];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Bottom => "Bottom",
        }
    }

    pub(crate) fn limits(self) -> (f64, f64, f64) {
        match self {
            Self::Left => (DEFAULT_LEFT_W, MIN_LEFT_W, MAX_LEFT_W),
            Self::Right => (DEFAULT_RIGHT_W, MIN_RIGHT_W, MAX_RIGHT_W),
            Self::Bottom => (DEFAULT_BOTTOM_H, MIN_BOTTOM_H, MAX_BOTTOM_H),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SplitAxis {
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DropZone {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Home {
    pub(crate) edge: DockEdge,
    pub(crate) beside: Option<PanelId>,
    pub(crate) axis: Option<SplitAxis>,
    pub(crate) ratio: f32,
    pub(crate) first: bool,
}

impl Default for Home {
    fn default() -> Self {
        Self {
            edge: DockEdge::Bottom,
            beside: None,
            axis: None,
            ratio: 0.5,
            first: false,
        }
    }
}

impl Home {
    pub(crate) fn edge(edge: DockEdge) -> Self {
        Self {
            edge,
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "node", rename_all = "snake_case")]
pub(crate) enum DockNode {
    Tabs {
        panels: Vec<PanelId>,
        active: PanelId,
    },
    Split {
        axis: SplitAxis,
        ratio: f32,
        a: Box<DockNode>,
        b: Box<DockNode>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        prefer_b: bool,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct DockRegion {
    pub(crate) tree: Option<DockNode>,
    pub(crate) size: Option<f64>,
    pub(crate) open: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct FloatingWindow {
    pub(crate) panel: PanelId,
    pub(crate) bounds: [f32; 4],
    pub(crate) home: Home,
}

impl Default for FloatingWindow {
    fn default() -> Self {
        Self {
            panel: PanelId::Actors,
            bounds: [0.; 4],
            home: Home::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PanelLocation {
    Docked {
        edge: DockEdge,
        open: bool,
        active: bool,
    },
    Floating,
    Hidden(DockEdge),
    Unplaced,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct DockState {
    pub(crate) left: DockRegion,
    pub(crate) right: DockRegion,
    pub(crate) bottom: DockRegion,
    pub(crate) floating: Vec<FloatingWindow>,
    pub(crate) hidden: Vec<(PanelId, Home)>,
    pub(crate) auto_actors: bool,
    pub(crate) auto_inspector: bool,
    pub(crate) prefer_left: bool,
}

impl Default for DockState {
    fn default() -> Self {
        Self {
            left: DockRegion {
                tree: Some(DockNode::tabs(vec![PanelId::Actors], PanelId::Actors)),
                size: None,
                open: true,
            },
            right: DockRegion {
                tree: Some(DockNode::tabs(vec![PanelId::Inspector], PanelId::Inspector)),
                size: None,
                open: true,
            },
            bottom: DockRegion::default(),
            floating: vec![],
            hidden: vec![],
            auto_actors: true,
            auto_inspector: true,
            prefer_left: false,
        }
    }
}

fn clamp_ratio(ratio: f32) -> f32 {
    if ratio.is_finite() {
        ratio.clamp(MIN_RATIO, MAX_RATIO)
    } else {
        0.5
    }
}

fn clean_size(edge: DockEdge, size: Option<f64>) -> Option<f64> {
    let (_, min, max) = edge.limits();
    size.filter(|v| v.is_finite() && *v > 0.)
        .map(|v| v.round().clamp(min, max))
}

impl DockNode {
    pub(crate) fn tabs(panels: Vec<PanelId>, active: PanelId) -> Self {
        Self::Tabs { panels, active }
    }

    pub(crate) fn split(axis: SplitAxis, ratio: f32, a: Self, b: Self) -> Self {
        Self::Split {
            axis,
            ratio: clamp_ratio(ratio),
            a: Box::new(a),
            b: Box::new(b),
            prefer_b: false,
        }
    }

    fn collect_panels(&self, out: &mut Vec<PanelId>) {
        match self {
            Self::Tabs { panels, .. } => out.extend(panels.iter().cloned()),
            Self::Split { a, b, .. } => {
                a.collect_panels(out);
                b.collect_panels(out);
            }
        }
    }

    fn first_panel(&self) -> Option<&PanelId> {
        match self {
            Self::Tabs { panels, .. } => panels.first(),
            Self::Split { a, b, .. } => a.first_panel().or_else(|| b.first_panel()),
        }
    }

    fn contains(&self, target: &PanelId) -> bool {
        match self {
            Self::Tabs { panels, .. } => panels.contains(target),
            Self::Split { a, b, .. } => a.contains(target) || b.contains(target),
        }
    }

    fn is_active(&self, target: &PanelId) -> bool {
        match self {
            Self::Tabs { active, panels } => active == target && panels.contains(target),
            Self::Split { a, b, .. } => a.is_active(target) || b.is_active(target),
        }
    }

    fn home_for(&self, edge: DockEdge, target: &PanelId) -> Option<Home> {
        match self {
            Self::Tabs { panels, .. } if panels.contains(target) => {
                let beside = panels.iter().find(|p| *p != target).cloned();
                Some(Home {
                    edge,
                    beside,
                    axis: None,
                    ratio: 0.5,
                    first: false,
                })
            }
            Self::Tabs { .. } => None,
            Self::Split {
                axis, ratio, a, b, ..
            } => {
                if let Some(mut home) = a.home_for(edge, target) {
                    if home.beside.is_none() {
                        home.beside = b.first_panel().cloned();
                        home.axis = Some(*axis);
                        home.ratio = clamp_ratio(*ratio);
                        home.first = true;
                    }
                    Some(home)
                } else if let Some(mut home) = b.home_for(edge, target) {
                    if home.beside.is_none() {
                        home.beside = a.first_panel().cloned();
                        home.axis = Some(*axis);
                        home.ratio = clamp_ratio(*ratio);
                        home.first = false;
                    }
                    Some(home)
                } else {
                    None
                }
            }
        }
    }

    fn normalize(self, seen: &mut HashSet<PanelId>, depth: usize) -> Option<Self> {
        match self {
            Self::Tabs { panels, active } => {
                let mut kept = Vec::with_capacity(panels.len());
                for p in panels {
                    if seen.insert(p.clone()) {
                        kept.push(p);
                    }
                }
                if kept.is_empty() {
                    return None;
                }
                let active = if kept.contains(&active) {
                    active
                } else {
                    kept[0].clone()
                };
                Some(Self::Tabs {
                    panels: kept,
                    active,
                })
            }
            Self::Split {
                axis,
                ratio,
                a,
                b,
                prefer_b,
            } => {
                if depth >= MAX_SPLIT_DEPTH {
                    let mut flat = Vec::new();
                    a.collect_panels(&mut flat);
                    b.collect_panels(&mut flat);
                    let first = flat.first()?.clone();
                    return Self::Tabs {
                        panels: flat,
                        active: first,
                    }
                    .normalize(seen, depth);
                }
                let a = a.normalize(seen, depth + 1);
                let b = b.normalize(seen, depth + 1);
                match (a, b) {
                    (None, None) => None,
                    (Some(only), None) | (None, Some(only)) => Some(only),
                    (Some(a), Some(b)) => Some(Self::Split {
                        axis,
                        ratio: clamp_ratio(ratio),
                        a: Box::new(a),
                        b: Box::new(b),
                        prefer_b,
                    }),
                }
            }
        }
    }

    fn filter_with_paths(
        &self,
        keep: &dyn Fn(&PanelId) -> bool,
        path: &mut Vec<bool>,
    ) -> Option<FilteredNode> {
        match self {
            Self::Tabs { panels, active } => {
                let kept: Vec<_> = panels.iter().filter(|p| keep(p)).cloned().collect();
                if kept.is_empty() {
                    return None;
                }
                let active = if kept.contains(active) {
                    active.clone()
                } else {
                    kept[0].clone()
                };
                Some(FilteredNode::Tabs {
                    panels: kept,
                    active,
                    path: path.clone(),
                })
            }
            Self::Split {
                axis,
                ratio,
                a,
                b,
                prefer_b,
            } => {
                let split_path = path.clone();
                path.push(false);
                let fa = a.filter_with_paths(keep, path);
                path.pop();
                path.push(true);
                let fb = b.filter_with_paths(keep, path);
                path.pop();
                match (fa, fb) {
                    (None, None) => None,
                    (Some(only), None) | (None, Some(only)) => Some(only),
                    (Some(a), Some(b)) => Some(FilteredNode::Split {
                        axis: *axis,
                        ratio: clamp_ratio(*ratio),
                        path: split_path,
                        a: Box::new(a),
                        b: Box::new(b),
                        prefer_b: *prefer_b,
                    }),
                }
            }
        }
    }

    fn remove(self, target: &PanelId) -> Option<Self> {
        match self {
            Self::Tabs { mut panels, active } => {
                let Some(pos) = panels.iter().position(|p| p == target) else {
                    return Some(Self::Tabs { panels, active });
                };
                panels.remove(pos);
                if panels.is_empty() {
                    return None;
                }
                let active = if active == *target {
                    panels[pos.min(panels.len() - 1)].clone()
                } else {
                    active
                };
                Some(Self::Tabs { panels, active })
            }
            Self::Split {
                axis,
                ratio,
                a,
                b,
                prefer_b,
            } => match (a.remove(target), b.remove(target)) {
                (None, None) => None,
                (Some(only), None) | (None, Some(only)) => Some(only),
                (Some(a), Some(b)) => Some(Self::Split {
                    axis,
                    ratio,
                    a: Box::new(a),
                    b: Box::new(b),
                    prefer_b,
                }),
            },
        }
    }

    fn select(&mut self, target: &PanelId) -> bool {
        match self {
            Self::Tabs { panels, active } => {
                if panels.contains(target) {
                    *active = target.clone();
                    true
                } else {
                    false
                }
            }
            Self::Split { a, b, prefer_b, .. } => {
                if a.select(target) {
                    *prefer_b = false;
                    true
                } else if b.select(target) {
                    *prefer_b = true;
                    true
                } else {
                    false
                }
            }
        }
    }

    fn append_tab(&mut self, panel: PanelId) {
        match self {
            Self::Tabs { panels, active } => {
                panels.push(panel.clone());
                *active = panel;
            }
            Self::Split { a, .. } => a.append_tab(panel),
        }
    }

    fn insert_relative(&mut self, anchor: &PanelId, panel: PanelId, zone: DropZone) -> bool {
        match self {
            Self::Tabs { panels, active } => {
                if !panels.contains(anchor) {
                    return false;
                }
                if zone == DropZone::Center {
                    panels.push(panel.clone());
                    *active = panel;
                    return true;
                }
                let leaf = Self::tabs(vec![panel.clone()], panel);
                let existing = std::mem::replace(
                    self,
                    Self::Tabs {
                        panels: vec![],
                        active: PanelId::Actors,
                    },
                );
                *self = match zone {
                    DropZone::Left => Self::split(SplitAxis::Row, 0.5, leaf, existing),
                    DropZone::Right => Self::Split {
                        axis: SplitAxis::Row,
                        ratio: 0.5,
                        a: Box::new(existing),
                        b: Box::new(leaf),
                        prefer_b: true,
                    },
                    DropZone::Top => Self::split(SplitAxis::Column, 0.5, leaf, existing),
                    DropZone::Bottom => Self::Split {
                        axis: SplitAxis::Column,
                        ratio: 0.5,
                        a: Box::new(existing),
                        b: Box::new(leaf),
                        prefer_b: true,
                    },
                    DropZone::Center => unreachable!(),
                };
                true
            }
            Self::Split { a, b, .. } => {
                a.insert_relative(anchor, panel.clone(), zone)
                    || b.insert_relative(anchor, panel, zone)
            }
        }
    }

    fn insert_home(
        &mut self,
        anchor: &PanelId,
        panel: PanelId,
        axis: Option<SplitAxis>,
        ratio: f32,
        first: bool,
    ) -> bool {
        match self {
            Self::Tabs { panels, active } => {
                if !panels.contains(anchor) {
                    return false;
                }
                let Some(axis) = axis else {
                    panels.push(panel.clone());
                    *active = panel;
                    return true;
                };
                let leaf = Self::tabs(vec![panel.clone()], panel);
                let existing = std::mem::replace(
                    self,
                    Self::Tabs {
                        panels: vec![],
                        active: PanelId::Actors,
                    },
                );
                let ratio = clamp_ratio(ratio);
                *self = if first {
                    Self::Split {
                        axis,
                        ratio,
                        a: Box::new(leaf),
                        b: Box::new(existing),
                        prefer_b: false,
                    }
                } else {
                    Self::Split {
                        axis,
                        ratio,
                        a: Box::new(existing),
                        b: Box::new(leaf),
                        prefer_b: true,
                    }
                };
                true
            }
            Self::Split { a, b, .. } => {
                a.insert_home(anchor, panel.clone(), axis, ratio, first)
                    || b.insert_home(anchor, panel, axis, ratio, first)
            }
        }
    }

    fn set_ratio(&mut self, path: &[bool], ratio: f32) -> bool {
        match self {
            Self::Split {
                ratio: current,
                a,
                b,
                ..
            } => {
                if let Some((&go_second, rest)) = path.split_first() {
                    if go_second {
                        b.set_ratio(rest, ratio)
                    } else {
                        a.set_ratio(rest, ratio)
                    }
                } else {
                    let next = clamp_ratio(ratio);
                    if (*current - next).abs() < 1e-4 {
                        return false;
                    }
                    *current = next;
                    true
                }
            }
            Self::Tabs { .. } => false,
        }
    }
}

impl DockState {
    pub(crate) fn region(&self, edge: DockEdge) -> &DockRegion {
        match edge {
            DockEdge::Left => &self.left,
            DockEdge::Right => &self.right,
            DockEdge::Bottom => &self.bottom,
        }
    }

    pub(crate) fn region_mut(&mut self, edge: DockEdge) -> &mut DockRegion {
        match edge {
            DockEdge::Left => &mut self.left,
            DockEdge::Right => &mut self.right,
            DockEdge::Bottom => &mut self.bottom,
        }
    }

    pub(crate) fn normalize(&mut self) {
        let mut seen = HashSet::new();
        self.floating.retain_mut(|win| {
            win.home.ratio = clamp_ratio(win.home.ratio);
            seen.insert(win.panel.clone())
        });
        for edge in DockEdge::ALL {
            let region = self.region_mut(edge);
            region.size = clean_size(edge, region.size);
            region.tree = region.tree.take().and_then(|t| t.normalize(&mut seen, 0));
            if region.tree.is_none() {
                region.open = false;
            }
        }
        self.hidden.retain_mut(|(panel, home)| {
            home.ratio = clamp_ratio(home.ratio);
            seen.insert(panel.clone())
        });
    }

    pub(crate) fn location(&self, panel: &PanelId) -> PanelLocation {
        if self.floating.iter().any(|w| w.panel == *panel) {
            return PanelLocation::Floating;
        }
        for edge in DockEdge::ALL {
            let region = self.region(edge);
            if let Some(tree) = &region.tree
                && tree.contains(panel)
            {
                return PanelLocation::Docked {
                    edge,
                    open: region.open,
                    active: tree.is_active(panel),
                };
            }
        }
        if let Some((_, home)) = self.hidden.iter().find(|(p, _)| p == panel) {
            return PanelLocation::Hidden(home.edge);
        }
        PanelLocation::Unplaced
    }

    fn note_explicit_sidebar(&mut self, panel: &PanelId) {
        match panel {
            PanelId::Actors => self.auto_actors = false,
            PanelId::Inspector => self.auto_inspector = false,
            _ => {}
        }
    }

    fn capture_home(&self, panel: &PanelId) -> Home {
        for edge in DockEdge::ALL {
            if let Some(home) = self
                .region(edge)
                .tree
                .as_ref()
                .and_then(|t| t.home_for(edge, panel))
            {
                return home;
            }
        }
        if let Some(win) = self.floating.iter().find(|w| w.panel == *panel) {
            return win.home.clone();
        }
        if let Some((_, home)) = self.hidden.iter().find(|(p, _)| p == panel) {
            return home.clone();
        }
        Home::edge(panel.default_edge())
    }

    fn remove_everywhere(&mut self, panel: &PanelId) -> Home {
        let home = self.capture_home(panel);
        self.floating.retain(|w| w.panel != *panel);
        self.hidden.retain(|(p, _)| p != panel);
        for edge in DockEdge::ALL {
            let region = self.region_mut(edge);
            region.tree = region.tree.take().and_then(|t| t.remove(panel));
            if region.tree.is_none() {
                region.open = false;
            }
        }
        home
    }

    pub(crate) fn dock_panel(&mut self, panel: PanelId, edge: DockEdge) {
        self.note_explicit_sidebar(&panel);
        self.remove_everywhere(&panel);
        let region = self.region_mut(edge);
        match &mut region.tree {
            Some(tree) => tree.append_tab(panel),
            None => region.tree = Some(DockNode::tabs(vec![panel.clone()], panel)),
        }
        region.open = true;
        self.normalize();
    }

    pub(crate) fn drop_on_panel(
        &mut self,
        panel: PanelId,
        edge: DockEdge,
        anchor: &PanelId,
        zone: DropZone,
    ) {
        if panel == *anchor {
            return;
        }
        self.note_explicit_sidebar(&panel);
        self.remove_everywhere(&panel);
        let region = self.region_mut(edge);
        match &mut region.tree {
            Some(tree) => {
                if !tree.insert_relative(anchor, panel.clone(), zone) {
                    tree.append_tab(panel);
                }
            }
            None => region.tree = Some(DockNode::tabs(vec![panel.clone()], panel)),
        }
        region.open = true;
        self.normalize();
    }

    pub(crate) fn split_panel(&mut self, panel: PanelId, edge: DockEdge, axis: SplitAxis) {
        self.note_explicit_sidebar(&panel);
        self.remove_everywhere(&panel);
        let leaf = DockNode::tabs(vec![panel.clone()], panel);
        let region = self.region_mut(edge);
        region.tree = Some(match region.tree.take() {
            Some(existing) => DockNode::split(axis, 0.5, existing, leaf),
            None => leaf,
        });
        region.open = true;
        self.normalize();
    }

    pub(crate) fn select_panel(&mut self, panel: &PanelId) {
        for edge in DockEdge::ALL {
            let region = self.region_mut(edge);
            if let Some(tree) = &mut region.tree
                && tree.select(panel)
            {
                region.open = true;
                self.note_explicit_sidebar(panel);
                return;
            }
        }
    }

    pub(crate) fn hide_panel(&mut self, panel: &PanelId) {
        self.note_explicit_sidebar(panel);
        let home = self.remove_everywhere(panel);
        self.hidden.push((panel.clone(), home));
        self.normalize();
    }

    pub(crate) fn reveal_panel(&mut self, panel: PanelId) {
        self.note_explicit_sidebar(&panel);
        let location = self.location(&panel);
        match &location {
            PanelLocation::Docked { edge, .. } | PanelLocation::Hidden(edge)
                if *edge != DockEdge::Bottom =>
            {
                self.prefer_left = *edge == DockEdge::Left;
            }
            _ => {}
        }
        match location {
            PanelLocation::Floating => {}
            PanelLocation::Docked { edge, .. } => {
                let region = self.region_mut(edge);
                if let Some(tree) = &mut region.tree {
                    tree.select(&panel);
                }
                region.open = true;
            }
            PanelLocation::Hidden(_) => {
                let home = self.remove_everywhere(&panel);
                self.restore_to_home(panel, home);
            }
            PanelLocation::Unplaced => {
                let edge = panel.default_edge();
                self.dock_panel(panel, edge);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn toggle_panel(&mut self, panel: PanelId) {
        match self.location(&panel) {
            PanelLocation::Docked {
                open: true,
                active: true,
                ..
            } => self.hide_panel(&panel),
            _ => self.reveal_panel(panel),
        }
    }

    pub(crate) fn detach_panel(&mut self, panel: PanelId, bounds: [f32; 4]) {
        self.note_explicit_sidebar(&panel);
        let home = self.remove_everywhere(&panel);
        self.floating.push(FloatingWindow {
            panel,
            bounds,
            home,
        });
        self.normalize();
    }

    pub(crate) fn redock_panel(&mut self, panel: &PanelId) {
        let home = self.remove_everywhere(panel);
        self.restore_to_home(panel.clone(), home);
    }

    fn restore_to_home(&mut self, panel: PanelId, home: Home) {
        let region = self.region_mut(home.edge);
        if let Some(beside) = &home.beside
            && let Some(tree) = &mut region.tree
            && tree.contains(beside)
        {
            tree.insert_home(beside, panel, home.axis, home.ratio, home.first);
            region.open = true;
            self.normalize();
            return;
        }
        self.dock_panel(panel, home.edge);
    }

    pub(crate) fn swap_sidebars(&mut self) {
        std::mem::swap(&mut self.left, &mut self.right);
        self.prefer_left = !self.prefer_left;
        self.left.size = clean_size(DockEdge::Left, self.left.size);
        self.right.size = clean_size(DockEdge::Right, self.right.size);
        let flip = |edge: &mut DockEdge| {
            *edge = match *edge {
                DockEdge::Left => DockEdge::Right,
                DockEdge::Right => DockEdge::Left,
                DockEdge::Bottom => DockEdge::Bottom,
            };
        };
        for win in &mut self.floating {
            flip(&mut win.home.edge);
        }
        for (_, home) in &mut self.hidden {
            flip(&mut home.edge);
        }
        self.normalize();
    }

    pub(crate) fn set_region_size(&mut self, edge: DockEdge, size: Option<f64>) {
        self.region_mut(edge).size = clean_size(edge, size);
    }

    pub(crate) fn set_split_ratio(&mut self, edge: DockEdge, path: &[bool], ratio: f32) -> bool {
        self.region_mut(edge)
            .tree
            .as_mut()
            .is_some_and(|tree| tree.set_ratio(path, ratio))
    }

    pub(crate) fn set_floating_bounds(&mut self, panel: &PanelId, bounds: [f32; 4]) -> bool {
        if let Some(win) = self.floating.iter_mut().find(|w| w.panel == *panel)
            && win.bounds != bounds
        {
            win.bounds = bounds;
            return true;
        }
        false
    }

    pub(crate) fn floating_bounds(&self, panel: &PanelId) -> Option<[f32; 4]> {
        self.floating
            .iter()
            .find(|w| w.panel == *panel)
            .map(|w| w.bounds)
    }

    pub(crate) fn is_floating(&self, panel: &PanelId) -> bool {
        self.floating.iter().any(|w| w.panel == *panel)
    }

    /// Pure frame layout calculation. Never mutates saved layout preferences.
    pub(crate) fn resolve(
        &self,
        viewport_w: f64,
        usable_h: f64,
        editor_shown: bool,
        split_code_game: bool,
        available: &dyn Fn(&PanelId) -> bool,
    ) -> ResolvedDock {
        let min_center_w = if split_code_game { 470. } else { 370. };
        let keep_panel = |panel: &PanelId| {
            if !available(panel) {
                return false;
            }
            if panel.is_editor_only() && !editor_shown {
                return false;
            }
            if *panel == PanelId::Inspector
                && self.auto_inspector
                && viewport_w < if split_code_game { 1320. } else { 980. }
            {
                return false;
            }
            if *panel == PanelId::Actors && self.auto_actors && split_code_game && viewport_w < 920.
            {
                return false;
            }
            true
        };

        let mut filter_path = Vec::new();
        let left_filtered = self
            .left
            .open
            .then(|| {
                self.left
                    .tree
                    .as_ref()
                    .and_then(|t| t.filter_with_paths(&keep_panel, &mut filter_path))
            })
            .flatten();
        filter_path.clear();
        let right_filtered = self
            .right
            .open
            .then(|| {
                self.right
                    .tree
                    .as_ref()
                    .and_then(|t| t.filter_with_paths(&keep_panel, &mut filter_path))
            })
            .flatten();
        filter_path.clear();
        let bottom_filtered = self
            .bottom
            .open
            .then(|| {
                self.bottom
                    .tree
                    .as_ref()
                    .and_then(|t| t.filter_with_paths(&keep_panel, &mut filter_path))
            })
            .flatten();

        let (bottom_h, bottom_limits) =
            if bottom_filtered.is_some() && usable_h >= MIN_CENTER_H + MIN_BOTTOM_H {
                let max_h = (usable_h - MIN_CENTER_H).clamp(MIN_BOTTOM_H, MAX_BOTTOM_H);
                let h = self
                    .bottom
                    .size
                    .unwrap_or(DEFAULT_BOTTOM_H)
                    .clamp(MIN_BOTTOM_H, max_h);
                (h, (MIN_BOTTOM_H, max_h))
            } else {
                (0., (MIN_BOTTOM_H, MIN_BOTTOM_H))
            };
        let row_h = (usable_h - bottom_h).max(1.);

        let mut remaining = viewport_w;
        // When only one side fits, keep the one the user just requested.
        let left_reserve = if left_filtered.is_some()
            && right_filtered.is_some()
            && (self.prefer_left || viewport_w >= min_center_w + MIN_LEFT_W + MIN_RIGHT_W)
        {
            MIN_LEFT_W
        } else {
            0.
        };
        let (right_w, right_limits) = if right_filtered.is_some()
            && remaining >= min_center_w + MIN_RIGHT_W + left_reserve
        {
            let max_w = (remaining - min_center_w - left_reserve).clamp(MIN_RIGHT_W, MAX_RIGHT_W);
            let w = self
                .right
                .size
                .unwrap_or(DEFAULT_RIGHT_W)
                .clamp(MIN_RIGHT_W, max_w);
            remaining -= w;
            (w, (MIN_RIGHT_W, max_w))
        } else {
            (0., (MIN_RIGHT_W, MIN_RIGHT_W))
        };

        let (left_w, left_limits) =
            if left_filtered.is_some() && remaining >= min_center_w + MIN_LEFT_W {
                let max_w = (remaining - min_center_w).clamp(MIN_LEFT_W, MAX_LEFT_W);
                let w = self
                    .left
                    .size
                    .unwrap_or(DEFAULT_LEFT_W)
                    .clamp(MIN_LEFT_W, max_w);
                remaining -= w;
                (w, (MIN_LEFT_W, max_w))
            } else {
                (0., (MIN_LEFT_W, MIN_LEFT_W))
            };

        let center_w = remaining.max(1.);
        let left = if left_w > 0. {
            left_filtered
                .map(|t| resolve_node(&t, DockEdge::Left, (left_w - SPLIT_DIVIDER).max(1.), row_h))
        } else {
            None
        };
        let right = if right_w > 0. {
            right_filtered.map(|t| {
                resolve_node(
                    &t,
                    DockEdge::Right,
                    (right_w - SPLIT_DIVIDER).max(1.),
                    row_h,
                )
            })
        } else {
            None
        };
        let bottom = if bottom_h > 0. {
            bottom_filtered.map(|t| {
                resolve_node(
                    &t,
                    DockEdge::Bottom,
                    viewport_w,
                    (bottom_h - SPLIT_DIVIDER).max(1.),
                )
            })
        } else {
            None
        };

        ResolvedDock {
            left_w,
            left_limits,
            right_w,
            right_limits,
            bottom_h,
            bottom_limits,
            center_w,
            center_h: row_h,
            left,
            right,
            bottom,
        }
    }
}

enum FilteredNode {
    Tabs {
        panels: Vec<PanelId>,
        active: PanelId,
        path: Vec<bool>,
    },
    Split {
        axis: SplitAxis,
        ratio: f32,
        path: Vec<bool>,
        a: Box<FilteredNode>,
        b: Box<FilteredNode>,
        prefer_b: bool,
    },
}

impl FilteredNode {
    fn collect_panels(&self, out: &mut Vec<PanelId>) {
        match self {
            Self::Tabs { panels, .. } => out.extend(panels.iter().cloned()),
            Self::Split { a, b, .. } => {
                a.collect_panels(out);
                b.collect_panels(out);
            }
        }
    }

    fn active_panel(&self) -> Option<&PanelId> {
        match self {
            Self::Tabs { active, .. } => Some(active),
            Self::Split { a, b, prefer_b, .. } => {
                if *prefer_b {
                    b.active_panel().or_else(|| a.active_panel())
                } else {
                    a.active_panel().or_else(|| b.active_panel())
                }
            }
        }
    }
}

fn leaf_key(edge: DockEdge, path: &[bool]) -> String {
    let mut key = match edge {
        DockEdge::Left => "l".to_owned(),
        DockEdge::Right => "r".to_owned(),
        DockEdge::Bottom => "b".to_owned(),
    };
    for &branch in path {
        key.push(if branch { '1' } else { '0' });
    }
    key
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ResolvedNode {
    Tabs {
        leaf_id: String,
        panels: Vec<PanelId>,
        active: PanelId,
        width: f64,
        height: f64,
    },
    Split {
        axis: SplitAxis,
        path: Vec<bool>,
        ratio: f32,
        first_size: f64,
        second_size: f64,
        total_size: f64,
        a: Box<ResolvedNode>,
        b: Box<ResolvedNode>,
    },
}

impl ResolvedNode {
    fn collect_mounted(&self, out: &mut Vec<(PanelId, f64, f64)>) {
        match self {
            Self::Tabs {
                active,
                width,
                height,
                ..
            } => out.push((active.clone(), *width, *height)),
            Self::Split { a, b, .. } => {
                a.collect_mounted(out);
                b.collect_mounted(out);
            }
        }
    }
}

fn resolve_node(node: &FilteredNode, edge: DockEdge, width: f64, height: f64) -> ResolvedNode {
    match node {
        FilteredNode::Tabs {
            panels,
            active,
            path,
        } => ResolvedNode::Tabs {
            leaf_id: leaf_key(edge, path),
            panels: panels.clone(),
            active: active.clone(),
            width,
            height,
        },
        FilteredNode::Split {
            axis,
            ratio,
            path,
            a,
            b,
            prefer_b,
        } => {
            let (total, min_leaf) = match axis {
                SplitAxis::Row => (width, MIN_LEAF_W),
                SplitAxis::Column => (height, MIN_LEAF_H),
            };
            // Collapse cramped splits into tabs visually without altering stored layout.
            if total < min_leaf * 2. + SPLIT_DIVIDER {
                let mut panels = Vec::new();
                a.collect_panels(&mut panels);
                b.collect_panels(&mut panels);
                let preferred = if *prefer_b {
                    b.active_panel().or_else(|| a.active_panel())
                } else {
                    a.active_panel().or_else(|| b.active_panel())
                };
                let active = preferred
                    .filter(|p| panels.contains(*p))
                    .cloned()
                    .or_else(|| panels.first().cloned())
                    .unwrap_or(PanelId::Actors);
                return ResolvedNode::Tabs {
                    leaf_id: leaf_key(edge, path),
                    panels,
                    active,
                    width,
                    height,
                };
            }
            let avail = (total - SPLIT_DIVIDER).max(1.);
            let ratio = clamp_ratio(*ratio);
            let first = (avail * f64::from(ratio))
                .round()
                .clamp(min_leaf, (avail - min_leaf).max(min_leaf));
            let second = (avail - first).max(1.);
            let (wa, ha, wb, hb) = match axis {
                SplitAxis::Row => (first, height, second, height),
                SplitAxis::Column => (width, first, width, second),
            };
            let ra = resolve_node(a, edge, wa, ha);
            let rb = resolve_node(b, edge, wb, hb);
            ResolvedNode::Split {
                axis: *axis,
                path: path.clone(),
                ratio,
                first_size: first,
                second_size: second,
                total_size: avail,
                a: Box::new(ra),
                b: Box::new(rb),
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ResolvedDock {
    pub(crate) left_w: f64,
    pub(crate) left_limits: (f64, f64),
    pub(crate) right_w: f64,
    pub(crate) right_limits: (f64, f64),
    pub(crate) bottom_h: f64,
    pub(crate) bottom_limits: (f64, f64),
    pub(crate) center_w: f64,
    pub(crate) center_h: f64,
    pub(crate) left: Option<ResolvedNode>,
    pub(crate) right: Option<ResolvedNode>,
    pub(crate) bottom: Option<ResolvedNode>,
}

impl ResolvedDock {
    pub(crate) fn mounted_panels(&self) -> Vec<(PanelId, f64, f64)> {
        let mut out = Vec::new();
        for node in [&self.left, &self.right, &self.bottom]
            .into_iter()
            .flatten()
        {
            node.collect_mounted(&mut out);
        }
        out
    }

    #[cfg(test)]
    pub(crate) fn mounted_size(&self, panel: &PanelId) -> Option<(f64, f64)> {
        self.mounted_panels()
            .into_iter()
            .find(|(id, _, _)| id == panel)
            .map(|(_, w, h)| (w, h))
    }

    pub(crate) fn is_mounted(&self, panel: &PanelId) -> bool {
        self.mounted_panels().iter().any(|(id, _, _)| id == panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn plugin(plugin: &str, name: &str) -> PanelId {
        let key: PanelKey =
            serde_json::from_value(json!({"plugin": plugin, "name": name})).unwrap();
        PanelId::plugin(key)
    }

    fn depth(node: &DockNode) -> usize {
        match node {
            DockNode::Tabs { .. } => 0,
            DockNode::Split { a, b, .. } => 1 + depth(a).max(depth(b)),
        }
    }

    #[test]
    fn narrow_sidebars_favor_the_last_requested_panel_and_restore_together() {
        let mut dock = DockState::default();
        for wanted in [PanelId::Inspector, PanelId::Actors, PanelId::Inspector] {
            dock.reveal_panel(wanted.clone());
            let small = dock.resolve(620., 420., true, false, &|_| true);
            assert!(small.is_mounted(&wanted));
            assert!(small.center_w >= 370.);
            let wide = dock.resolve(1120., 760., true, false, &|_| true);
            assert!(wide.is_mounted(&PanelId::Actors));
            assert!(wide.is_mounted(&PanelId::Inspector));
        }
        dock.swap_sidebars();
        assert!(
            dock.resolve(620., 420., true, false, &|_| true)
                .is_mounted(&PanelId::Inspector)
        );
    }

    #[test]
    fn independent_plugin_panels_dock_across_all_edges_and_coexist_with_problems_and_git() {
        let mut state = DockState::default();
        let voxel = plugin("com.blockworked.voxel", "worldgen");
        let audio = plugin("com.example.audio", "mixer");
        state.drop_on_panel(
            voxel.clone(),
            DockEdge::Left,
            &PanelId::Actors,
            DropZone::Bottom,
        );
        state.drop_on_panel(
            audio.clone(),
            DockEdge::Right,
            &PanelId::Inspector,
            DropZone::Center,
        );
        state.dock_panel(PanelId::Assets, DockEdge::Bottom);
        state.drop_on_panel(
            PanelId::Problems,
            DockEdge::Bottom,
            &PanelId::Assets,
            DropZone::Right,
        );
        state.detach_panel(PanelId::Git, [120., 80., 680., 460.]);
        state.set_region_size(DockEdge::Right, Some(340.));
        state.set_region_size(DockEdge::Bottom, Some(260.));

        let resolved = state.resolve(1600., 800., true, true, &|_| true);
        assert_eq!(resolved.right_w, 340.);
        assert_eq!(resolved.bottom_h, 260.);
        assert!(resolved.center_w >= 470.);
        assert!(resolved.center_h >= MIN_CENTER_H);
        assert!(resolved.is_mounted(&PanelId::Actors));
        assert!(resolved.is_mounted(&voxel));
        assert!(resolved.is_mounted(&audio));
        assert!(!resolved.is_mounted(&PanelId::Inspector));
        assert!(resolved.is_mounted(&PanelId::Assets));
        assert!(resolved.is_mounted(&PanelId::Problems));
        assert!(state.is_floating(&PanelId::Git));
        assert!(!resolved.is_mounted(&PanelId::Git));
    }

    #[test]
    fn normalize_is_idempotent_deduplicates_and_caps_depth() {
        let mut state = DockState::default();
        let mut deep = DockNode::tabs(vec![PanelId::Assets], PanelId::Assets);
        for i in 0..(MAX_SPLIT_DEPTH + 4) {
            deep = DockNode::Split {
                axis: if i % 2 == 0 {
                    SplitAxis::Row
                } else {
                    SplitAxis::Column
                },
                ratio: if i % 2 == 0 { f32::NAN } else { 0.99 },
                a: Box::new(deep),
                b: Box::new(DockNode::tabs(vec![PanelId::RunLog], PanelId::RunLog)),
                prefer_b: false,
            };
        }
        state.bottom.tree = Some(deep);
        state.bottom.open = true;
        state.floating.push(FloatingWindow {
            panel: PanelId::Actors,
            bounds: [10., 20., 300., 400.],
            home: Home::edge(DockEdge::Left),
        });
        state.normalize();
        let once = state.clone();
        state.normalize();
        assert_eq!(state, once);
        assert!(state.is_floating(&PanelId::Actors));
        assert!(state.left.tree.is_none());
        assert!(depth(state.bottom.tree.as_ref().unwrap()) <= MAX_SPLIT_DEPTH);
    }

    #[test]
    fn narrow_viewport_folds_without_losing_saved_sizes_or_splits() {
        let mut state = DockState::default();
        let voxel = plugin("com.blockworked.voxel", "worldgen");
        state.drop_on_panel(
            voxel.clone(),
            DockEdge::Left,
            &PanelId::Actors,
            DropZone::Bottom,
        );
        state.dock_panel(PanelId::Assets, DockEdge::Bottom);
        state.set_region_size(DockEdge::Left, Some(360.));
        state.set_region_size(DockEdge::Right, Some(400.));
        state.set_region_size(DockEdge::Bottom, Some(300.));
        let snapshot = state.clone();

        let narrow = state.resolve(620., 300., true, true, &|_| true);
        assert!(narrow.center_w >= 470.);
        assert!(narrow.center_h >= MIN_CENTER_H);
        assert_eq!(state, snapshot);

        let wide = state.resolve(1600., 900., true, true, &|_| true);
        assert_eq!(wide.left_w, 360.);
        assert_eq!(wide.right_w, 400.);
        assert_eq!(wide.bottom_h, 300.);
        assert!(wide.is_mounted(&PanelId::Actors));
        assert!(wide.is_mounted(&voxel));
    }

    #[test]
    fn dormant_plugin_panels_stay_saved_and_restore_when_reinstalled() {
        let mut state = DockState::default();
        let p = plugin("com.example.temp", "tools");
        state.drop_on_panel(
            p.clone(),
            DockEdge::Left,
            &PanelId::Actors,
            DropZone::Bottom,
        );
        let without = state.resolve(1440., 800., true, false, &|id| *id != p);
        assert!(!without.is_mounted(&p));
        assert!(without.is_mounted(&PanelId::Actors));
        assert_eq!(without.mounted_size(&PanelId::Actors).unwrap().1, 800.);

        let restored = state.resolve(1440., 800., true, false, &|_| true);
        assert!(restored.is_mounted(&p));
        assert!(restored.is_mounted(&PanelId::Actors));
    }

    #[test]
    fn randomized_operations_preserve_single_mount_uniqueness() {
        let mut state = DockState::default();
        let panels = [
            PanelId::Actors,
            PanelId::Inspector,
            PanelId::Assets,
            PanelId::RunLog,
            PanelId::Problems,
            PanelId::Profiler,
            PanelId::Git,
            plugin("voxel", "worldgen"),
            plugin("voxel", "blocks"),
            plugin("audio", "mixer"),
        ];
        let zones = [
            DropZone::Center,
            DropZone::Left,
            DropZone::Right,
            DropZone::Top,
            DropZone::Bottom,
        ];
        let mut seed: u32 = 0x5eed_cafe;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed as usize
        };
        for step in 0..300 {
            let p = panels[next() % panels.len()].clone();
            let edge = DockEdge::ALL[next() % 3];
            match next() % 7 {
                0 => state.dock_panel(p, edge),
                1 => {
                    let anchor = panels[next() % panels.len()].clone();
                    state.drop_on_panel(p, edge, &anchor, zones[next() % zones.len()]);
                }
                2 => state.detach_panel(p, [100., 100., 480., 400.]),
                3 => state.redock_panel(&p),
                4 => state.toggle_panel(p),
                5 => state.swap_sidebars(),
                _ => state.hide_panel(&p),
            }
            let resolved = state.resolve(1280., 760., step % 3 != 0, step % 2 == 0, &|_| true);
            let mut seen = HashSet::new();
            for (id, _, _) in resolved.mounted_panels() {
                assert!(seen.insert(id.clone()), "duplicate mounted panel {id:?}");
            }
            for win in &state.floating {
                assert!(
                    seen.insert(win.panel.clone()),
                    "floating+docked {:?}",
                    win.panel
                );
            }
        }
    }

    #[test]
    fn cramped_split_collapses_to_tabs_and_select_switches_active_panel() {
        let mut state = DockState::default();
        let p = plugin("maps", "layers");
        state.drop_on_panel(p.clone(), DockEdge::Left, &PanelId::Actors, DropZone::Right);
        state.set_region_size(DockEdge::Left, Some(240.));
        // 240 - 6 = 234 < 160 * 2 + 6, so the Row split collapses visually to tabs.
        let resolved = state.resolve(1280., 720., true, false, &|_| true);
        assert!(resolved.is_mounted(&p));
        assert!(!resolved.is_mounted(&PanelId::Actors));
        // Selecting Actors switches the active tab even while cramped.
        state.select_panel(&PanelId::Actors);
        let switched = state.resolve(1280., 720., true, false, &|_| true);
        assert!(switched.is_mounted(&PanelId::Actors));
        assert!(!switched.is_mounted(&p));
        // Widening the Left dock restores the side-by-side split cleanly.
        state.set_region_size(DockEdge::Left, Some(360.));
        let expanded = state.resolve(1280., 720., true, false, &|_| true);
        assert!(expanded.is_mounted(&PanelId::Actors));
        assert!(expanded.is_mounted(&p));
    }

    #[test]
    fn filtered_split_preserves_original_path_for_resizing() {
        let mut state = DockState::default();
        let dormant = plugin("maps", "missing");
        state.dock_panel(dormant.clone(), DockEdge::Bottom);
        state.drop_on_panel(PanelId::Assets, DockEdge::Bottom, &dormant, DropZone::Right);
        state.drop_on_panel(
            PanelId::Git,
            DockEdge::Bottom,
            &PanelId::Assets,
            DropZone::Right,
        );
        // Hide the outer branch (dormant); the surviving inner split still has path [true].
        let resolved = state.resolve(1200., 700., true, false, &|id| *id != dormant);
        let Some(super::ResolvedNode::Split { path, .. }) = resolved.bottom else {
            panic!("expected inner split to remain visible");
        };
        assert_eq!(path, vec![true]);
        assert!(state.set_split_ratio(DockEdge::Bottom, &path, 0.75));
        let resized = state.resolve(1200., 700., true, false, &|id| *id != dormant);
        let Some(super::ResolvedNode::Split { ratio, .. }) = resized.bottom else {
            panic!("expected inner split");
        };
        assert!((ratio - 0.75).abs() < 1e-3);
    }

    #[test]
    fn widening_right_dock_never_starves_left_dock() {
        let mut state = DockState::default();
        state.set_region_size(DockEdge::Right, Some(520.));
        let resolved = state.resolve(1000., 700., true, false, &|_| true);
        assert!(resolved.left_w >= MIN_LEFT_W);
        assert!(resolved.right_w >= MIN_RIGHT_W);
        assert!(resolved.center_w >= 370.);
        assert_eq!(
            resolved.left_w + resolved.center_w + resolved.right_w,
            1000.
        );
    }

    #[test]
    fn redocking_restores_original_side_and_split_ratio() {
        let mut state = DockState::default();
        let top = plugin("maps", "layers");
        state.drop_on_panel(top.clone(), DockEdge::Left, &PanelId::Actors, DropZone::Top);
        state.set_split_ratio(DockEdge::Left, &[], 0.3);
        state.detach_panel(top.clone(), [100., 100., 400., 400.]);
        state.redock_panel(&top);
        let Some(DockNode::Split {
            axis, ratio, a, b, ..
        }) = &state.left.tree
        else {
            panic!("expected left split after redock");
        };
        assert_eq!(*axis, SplitAxis::Column);
        assert!((*ratio - 0.3).abs() < 1e-3);
        assert!(a.contains(&top));
        assert!(b.contains(&PanelId::Actors));
    }
}
