//! A field belongs to the living document. Preview starts with fresh stores
//! and reads only the region's authored controls.
use super::*;
use blockloom_core::living::Id;
use blockloom_core::living::spec::{Datum, RegionSpec};
use blockloom_core::matter::{CellSpec, Field as Stores, FieldSpec, Stepper};
use form::slot;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const PAGE: usize = 32;

const RESPONSES: &[(&str, &str)] = &[
    ("wet", "Wet"),
    ("dry", "Dry"),
    ("hot", "Hot"),
    ("cold", "Cold"),
    ("failed", "Failed"),
    ("intact", "Intact"),
];

const PROPERTIES: &[(&str, &str)] = &[
    ("water", "Water"),
    ("heat", "Heat"),
    ("temperature", "Temperature index"),
    ("latent", "Stored latent heat"),
    ("supplied", "Total heat supplied"),
    ("removed", "Total heat removed"),
    ("supported", "Load from above"),
    ("first_wet", "First wet tick"),
    ("wet", "Wet"),
    ("hot", "Hot"),
    ("stress", "Stress"),
    ("failed", "Failed"),
    ("capacity", "Capacity"),
    ("changed", "Changed"),
    ("open", "Open"),
    ("moved", "At second position"),
    ("topology", "Topology"),
];

pub(super) fn slots(group: Group, item: &Value) -> Vec<Slot> {
    match group {
        Group::Materials if !item.is_null() => vec![
            slot(
                "region",
                "Control region",
                Kind::Of(Group::Regions),
                "Select a region",
            ),
            slot("substeps", "Water substeps", Kind::Substeps, "1"),
            slot(
                "checkpoint_plugin",
                "Shared save plugin",
                Kind::Text,
                "No plugin",
            ),
            slot("checkpoint_slot", "Shared save slot", Kind::Text, "Default"),
            slot(
                "carried_cell",
                "Carried cell",
                Kind::Of(Group::Cells),
                "None",
            ),
            slot("grams_per_drop", "Grams per drop", Kind::Number, "Off"),
        ],
        Group::Cells => vec![
            slot("id", "Cell id", Kind::Text, ""),
            slot("capacity", "Water capacity", Kind::Number, "0"),
            slot("water", "Initial water", Kind::Number, "0"),
            slot("wet_at", "Wet at", Kind::Number, "Off"),
            slot("heat", "Initial heat", Kind::Number, "0"),
            slot("latent", "Latent heat", Kind::Number, "0"),
            slot("heater", "Heater field", Kind::Text, "No heater"),
            slot("rests_on", "Rests on", Kind::Of(Group::Cells), "Ground"),
            slot("load", "Dry load", Kind::Number, "0"),
            slot("strength", "Dry strength", Kind::Number, "Off"),
        ],
        Group::Links => vec![
            slot("from", "From", Kind::Endpoint, ""),
            slot("to", "To", Kind::Endpoint, ""),
            slot("valve", "Valve field", Kind::Text, "No valve"),
            slot(
                "watch",
                "Watch cell",
                Kind::Of(Group::Cells),
                "No condition",
            ),
            slot("when", "Open when", Kind::Choice(RESPONSES), "Wet"),
            slot("rate", "Water per tick", Kind::Number, "0"),
            slot("pump", "Pump one way", Kind::Toggle, ""),
            slot("diffuse", "Passive flow", Kind::Number, "125"),
            slot("conduct", "Heat exchange", Kind::Number, "0"),
        ],
        Group::Terrain => vec![slot("", "Terrain actor", Kind::ActorId, "Choose terrain")],
        Group::Sites => vec![
            slot("cell", "Store", Kind::Of(Group::Cells), "Choose a cell"),
            slot("valve", "Requires this site", Kind::Text, "Valve name"),
            slot("from", "First position", Kind::GridPoint, "0, 1, 0"),
            slot("before", "First palette ID", Kind::Number, "1"),
            slot("to", "Second position", Kind::GridPoint, "1, 1, 0"),
            slot("after", "Second palette ID", Kind::Number, "1"),
        ],
        Group::Bindings => vec![
            slot("actor", "3D actor", Kind::ActorId, "Choose an actor"),
            slot("cell", "Read from", Kind::Of(Group::Cells), "Choose a cell"),
            slot("property", "Property", Kind::Choice(PROPERTIES), ""),
            slot("full", "Full value", Kind::Number, "1"),
            slot("travel_mm", "Travel (mm)", Kind::Millimetres, "0, 0, 0"),
        ],
        _ => vec![],
    }
}

pub(super) fn rename_cell(draft: &mut Value, at: usize, id: &str) -> Result<(), String> {
    let cells = form::ids(draft, Group::Cells);
    if id.is_empty()
        || cells
            .iter()
            .enumerate()
            .any(|(n, key)| n != at && key == id)
    {
        return Err("Cell name is missing or in use: choose a unique id".into());
    }
    if let Some(old) = cells.get(at) {
        if draft["materials"]["carried_cell"] == *old {
            draft["materials"]["carried_cell"] = json!(id);
        }
        for site in draft["materials"]
            .get_mut("sites")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if site["cell"] == *old {
                site["cell"] = json!(id);
            }
        }
        for cell in Group::Cells
            .items_mut(draft)
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            if cell["rests_on"] == *old {
                cell["rests_on"] = json!(id);
            }
        }
        for link in Group::Links
            .items_mut(draft)
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            if link["watch"] == *old {
                link["watch"] = json!(id);
            }
        }
        for binding in draft["materials"]
            .get_mut("bindings")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if binding["cell"] == *old {
                binding["cell"] = json!(id);
            }
        }
    }
    Ok(())
}

/// Only unused cells can be removed. Keep the other endpoints on the same cells.
pub(super) fn unlink_cell(draft: &mut Value, at: usize) -> Result<(), String> {
    let id = Group::Cells.items(draft)[at]["id"].clone();
    if draft["materials"]["carried_cell"] == id {
        return Err("The cell rides on a body: clear Carried cell and Grams per drop first".into());
    }
    if Group::Sites
        .items(draft)
        .as_array()
        .into_iter()
        .flatten()
        .any(|s| s["cell"] == id)
    {
        return Err("The cell belongs to a terrain site: remove the site first".into());
    }
    if Group::Cells
        .items(draft)
        .as_array()
        .into_iter()
        .flatten()
        .any(|c| c["rests_on"] == id)
    {
        return Err("The cell supports another cell: change its support first".into());
    }
    if Group::Bindings
        .items(draft)
        .as_array()
        .into_iter()
        .flatten()
        .any(|b| b["cell"] == id)
    {
        return Err("The cell drives an actor: remove or change its binding first".into());
    }
    for link in Group::Links
        .items_mut(draft)
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        if link["watch"] == id {
            return Err("A connection watches the cell: change its condition first".into());
        }
        for (key, fallback) in [("from", 0), ("to", 1)] {
            let end = link[key].as_u64().unwrap_or(fallback);
            if end == at as u64 {
                return Err("The cell is connected: remove or change its connections first".into());
            }
            if end > at as u64 {
                link[key] = json!(end - 1);
            }
        }
    }
    Ok(())
}

/// Create missing controls without rewriting an existing field or its spelling.
fn controls(world: &mut LivingSpec, starter: bool) -> Result<(), String> {
    let field = world
        .materials
        .as_ref()
        .ok_or("Missing field: add storage first")?;
    field.validate()?;
    let wanted = Id::parse(&field.region)?;
    let region = match world
        .regions
        .iter_mut()
        .find(|r| Id::parse(&r.id).as_ref() == Ok(&wanted))
    {
        Some(region) => region,
        None => {
            world.regions.push(RegionSpec {
                id: field.region.clone(),
                ..Default::default()
            });
            world.regions.last_mut().unwrap()
        }
    };
    let mut existing: BTreeSet<_> = region
        .fields
        .keys()
        .filter_map(|name| Id::parse(name).ok())
        .collect();
    for (_, name) in field.controls() {
        if existing.insert(Id::parse(name)?) {
            let open = starter && matches!(name, "valve" | "dig");
            region
                .fields
                .insert(name.to_owned(), Datum::Number(i64::from(open)));
        }
    }
    Ok(())
}

fn decode(text: &str) -> Result<FieldSpec, String> {
    if text.len() > 1024 * 1024 {
        return Err("Field exceeds 1 MiB: paste a smaller field".into());
    }
    let field: FieldSpec = serde_json::from_str(text)
        .map_err(|e| format!("Invalid field ({e}): copy a finite material field"))?;
    field.validate()?;
    Ok(field)
}

fn preview(world: &LivingSpec) -> Result<Vec<String>, String> {
    let spec = world
        .materials
        .as_ref()
        .ok_or("Missing field: add storage first")?;
    if !spec.sites.is_empty() {
        return Err(
            "Terrain sites need installed colliders: use Play to observe this field".into(),
        );
    }
    if spec.cells.len() > 256 || spec.links.len() > 768 {
        return Err(
            "Preview is limited to 256 cells and 768 connections: use Play for larger fields"
                .into(),
        );
    }
    if let Some(issue) = check(world).into_iter().find(|p| !p.warning) {
        return Err(issue.to_string());
    }
    let region = Id::parse(&spec.region)?;
    let source = world
        .regions
        .iter()
        .find(|r| Id::parse(&r.id).as_ref() == Ok(&region));
    let initial: BTreeMap<_, _> = source
        .into_iter()
        .flat_map(|region| &region.fields)
        .filter_map(|(key, value)| Some((Id::parse(key).ok()?, value)))
        .collect();
    let mut settings = BTreeMap::new();
    for (_, key) in spec.controls() {
        let Some(Datum::Number(n)) = initial.get(&Id::parse(key)?) else {
            return Err(format!(
                "Missing control {key}: set a number in {}",
                spec.region
            ));
        };
        settings.insert(key, *n);
    }
    let mut field = Stores::new(spec)?;
    let mut stepper = Stepper::new(spec)?;
    for _ in 0..60 {
        stepper.step(&mut field, |_, key| settings[key])?;
    }
    field.validate(spec)?;
    let water: u64 = field.inventories().iter().map(|s| u64::from(s.water)).sum();
    let heat: u128 = field.inventories().iter().map(|s| u128::from(s.heat)).sum();
    let mut rows = vec![
        "After 60 ticks with the initial controls held. Rules and actors stay out of the preview."
            .to_string(),
    ];
    if !spec.carried_cell.is_empty() {
        rows.push(
            "Preview assumes the tank is ready. Use Play to check its load and motion.".into(),
        );
    }
    if !settings.is_empty() && settings.len() <= 12 {
        let settings = settings
            .iter()
            .map(|(key, value)| format!("{key} {value}"))
            .collect::<Vec<_>>()
            .join(", ");
        rows.push(format!("{}   {settings}", spec.region));
    }
    rows.push(format!(
        "Water {water}. Heat {heat}, {} supplied, {} removed. Topology revision {}.",
        field.supplied, field.removed, field.topology
    ));
    for (cell, state) in spec.cells.iter().zip(field.inventories()) {
        let id = &cell.id;
        let read = |key| stepper.read(&field, id, key).expect("known property");
        let wet = if cell.wet_at == 0 {
            ""
        } else if read("wet") > 0 {
            ", wet"
        } else {
            ", dry"
        };
        let hot = if read("hot") > 0 { ", hot" } else { "" };
        let support = if read("failed") > 0 { ", failed" } else { "" };
        let first = state
            .first_wet
            .map(|at| format!(", first wet at tick {at}"))
            .unwrap_or_default();
        rows.push(format!(
            "{id}   {} of {} water, {} heat{wet}{hot}{support}{first}",
            read("water"),
            cell.capacity,
            read("heat")
        ));
    }
    Ok(rows)
}

impl LivingPanel {
    pub(super) fn material_pager(
        &self,
        group: Group,
        start: usize,
        end: usize,
        count: usize,
        cx: &Context<Self>,
    ) -> Div {
        let page = |label, glyph: &str, at| {
            tool_with_id(
                &self.kit,
                (label, group as usize),
                label,
                glyph,
                false,
                false,
            )
            .h(px(22.))
            .tab_index(0)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page_start.insert(group, at);
                cx.notify();
            }))
        };
        div()
            .flex()
            .flex_none()
            .px_1()
            .items_center()
            .when(start > 0, |d| {
                d.child(page("Previous", "chevron-left", start.saturating_sub(PAGE)))
            })
            .child(
                div()
                    .flex_1()
                    .text_center()
                    .child(format!("{} to {end}", start + 1)),
            )
            .when(end < count, |d| d.child(page("Next", "chevron-right", end)))
    }

    pub(super) fn item_title(&self, group: Group, item: &Value) -> String {
        match group {
            Group::Links => {
                let cell = |key: &str, fallback| {
                    let i = item[key].as_u64().unwrap_or(fallback) as usize;
                    Group::Cells.items(&self.draft)[i]["id"]
                        .as_str()
                        .unwrap_or("Missing")
                };
                let (a, b) = (cell("from", 0), cell("to", 1));
                if item["pump"] == true {
                    format!("Pump {a} to {b}")
                } else {
                    format!("{a} and {b}")
                }
            }
            Group::Terrain => self
                .actor_ids
                .iter()
                .find(|(id, _)| item.as_str() == Some(id.as_str()))
                .map_or_else(|| "Choose terrain".into(), |(_, name)| name.clone()),
            Group::Sites => format!(
                "{} controls {}",
                item["cell"].as_str().unwrap_or("Store"),
                item["valve"].as_str().unwrap_or("valve")
            ),
            Group::Bindings => {
                let actor = self
                    .actor_ids
                    .iter()
                    .find(|(id, _)| item["actor"] == *id)
                    .map(|(_, name)| name.as_str())
                    .unwrap_or("Choose actor");
                let cell = item["cell"].as_str().unwrap_or("Choose cell");
                format!("{actor} from {cell}")
            }
            _ => form::title(item, group),
        }
    }

    pub(super) fn apply_materials(&mut self, cx: &mut Context<Self>) {
        self.refused = None;
        self.finish_fields(cx);
        if self.refused.is_some() {
            return;
        }
        if let Some(fault) = self.problems.iter().find(|p| !p.warning) {
            self.refused = Some(fault.to_string());
        } else if form::parse(&self.draft).ok()
            == Some(serde_json::from_value(self.seen.clone()).unwrap_or_default())
        {
            self.drop_draft(cx);
        } else {
            self.save(cx);
        }
        cx.notify();
    }

    fn import_field(
        &mut self,
        field: Result<FieldSpec, String>,
        starter: bool,
        cx: &mut Context<Self>,
    ) {
        self.finish_fields(cx);
        self.change(cx, |draft| {
            let mut world = form::parse(draft)?;
            world.materials = Some(field?);
            controls(&mut world, starter)?;
            *draft = json!(world);
            Ok(())
        });
    }

    fn one_cell(&mut self, cx: &mut Context<Self>) {
        let region = form::ids(&self.draft, Group::Regions)
            .into_iter()
            .filter_map(|id| Id::parse(&id).ok())
            .find(|id| !id.short().contains(':'))
            .map_or_else(|| "yard".into(), |id| id.short().to_owned());
        let spec = FieldSpec {
            region,
            cells: vec![CellSpec {
                id: "cell".into(),
                capacity: 1000,
                ..Default::default()
            }],
            ..Default::default()
        };
        self.import_field(Ok(spec), false, cx);
    }

    fn copy_field(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let json = self.draft["materials"].to_string();
        match decode(&json) {
            Err(error) => self.refused = Some(error),
            Ok(_) => {
                self.refused = None;
                cx.write_to_clipboard(ClipboardItem::new_string(json));
            }
        }
        cx.notify();
    }

    fn paste_field(&mut self, cx: &mut Context<Self>) {
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        self.import_field(decode(&text), false, cx);
    }

    fn edit_controls(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        let region = self.draft["materials"]["region"]
            .as_str()
            .and_then(|s| Id::parse(s).ok());
        let index = region.and_then(|wanted| {
            Group::Regions
                .items(&self.draft)
                .as_array()?
                .iter()
                .position(|r| {
                    r["id"].as_str().and_then(|s| Id::parse(s).ok()).as_ref() == Some(&wanted)
                })
        });
        if let Some(at) = index {
            self.inputs.clear();
            self.pick = (Group::Regions, at);
        } else {
            self.refused =
                Some("Control region missing: select a region or add missing controls".into());
        }
        cx.notify();
    }

    fn preview_field(&mut self, cx: &mut Context<Self>) {
        self.finish_fields(cx);
        self.material_preview.clear();
        self.refused = match form::parse(&self.draft).and_then(|world| preview(&world)) {
            Ok(rows) => {
                self.material_preview = rows;
                None
            }
            Err(error) => Some(error),
        };
        cx.notify();
    }

    pub(super) fn material_tools(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let note = |text| {
            div()
                .flex_none()
                .text_color(self.kit.c("textDim"))
                .child(text)
                .into_any_element()
        };
        let mut rows = vec![];
        if self.running {
            rows.push(note("Stop Play to edit the field."));
            return rows;
        }
        if self.arena {
            rows.push(note(
                "Arenas cannot run materials: choose Server authoritative in Multiplayer.",
            ));
            return rows;
        }
        let loaded = !self.draft["materials"].is_null();
        let mut controls_row = div().flex().flex_none().flex_wrap().gap_1();
        if loaded {
            controls_row = controls_row
                .child(self.button(
                    "preview-field",
                    "Preview 60 ticks",
                    "play",
                    cx,
                    Self::preview_field,
                ))
                .child(self.button(
                    "edit-controls",
                    "Edit controls",
                    "settings",
                    cx,
                    Self::edit_controls,
                ))
                .child(self.button(
                    "add-controls",
                    "Add missing controls",
                    "plus",
                    cx,
                    |this, cx| {
                        this.finish_fields(cx);
                        this.change(cx, |draft| {
                            let mut world = form::parse(draft)?;
                            controls(&mut world, false)?;
                            *draft = json!(world);
                            Ok(())
                        })
                    },
                ))
                .child(self.button("copy-field", "Copy field", "copy", cx, Self::copy_field))
                .child(
                    self.button("remove-field", "Remove field", "trash", cx, |this, cx| {
                        this.change(cx, |draft| {
                            draft["materials"] = Value::Null;
                            Ok(())
                        })
                    }),
                );
        } else {
            controls_row = controls_row
                .child(self.button(
                    "one-cell",
                    "Start with one cell",
                    "plus",
                    cx,
                    Self::one_cell,
                ))
                .child(self.button(
                    "demo-field",
                    "Add two vessels and a bank",
                    "plus",
                    cx,
                    |this, cx| this.import_field(Ok(FieldSpec::demo()), true, cx),
                ));
        }
        controls_row = controls_row.child(self.button(
            "paste-field",
            "Paste field",
            "clipboard",
            cx,
            Self::paste_field,
        ));
        rows.push(controls_row.into_any_element());
        for (at, row) in self.material_preview.iter().enumerate() {
            rows.push(
                div()
                    .id(("material-preview", at))
                    .role(Role::Label)
                    .aria_value(row.clone())
                    .flex_none()
                    .child(row.clone())
                    .into_any_element(),
            );
        }
        if !self.on() {
            rows.push(note("Turn on the living world to run materials in Play."));
        }
        if loaded {
            rows.push(note("Choose a cell, connection or binding in the list. Set the controls under Regions. Apply saves the whole draft in one undo step."));
            rows.push(note(
                "Extra substeps require a closed field with passive water and equal capacities.",
            ));
            rows.push(note("A different field or clock needs a fresh world. Choose another save slot to keep your old save."));
        } else {
            rows.push(note("The example adds missing controls to yard. New valve and dig controls start open. Paste imports a copied field with its own control names."));
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Datum, FieldSpec, Group, LivingSpec, Value, controls, decode, form, preview, rename_cell,
        slots, unlink_cell,
    };
    use blockloom_core::matter::Binding;
    use serde_json::json;

    fn example() -> LivingSpec {
        let mut world = LivingSpec {
            enabled: true,
            materials: Some(FieldSpec::demo()),
            ..Default::default()
        };
        controls(&mut world, true).unwrap();
        world
    }

    #[test]
    fn preview_and_clipboard_leave_controls_and_stores_alone() {
        let mut world = example();
        let before = world.clone();
        let rows = preview(&world).unwrap();
        assert!(
            rows.iter()
                .any(|row| row.contains("bank") && row.contains("first wet at tick"))
        );
        assert_eq!(before, world);
        let encoded = serde_json::to_string(world.materials.as_ref().unwrap()).unwrap();
        assert_eq!(Some(decode(&encoded).unwrap()), before.materials);
        let mut bad = json!(before.materials);
        bad["version"] = json!(2);
        assert!(decode(&bad.to_string()).is_err());
        bad["version"] = json!(1);
        bad["cells"][0]["extra"] = json!(true);
        assert!(decode(&bad.to_string()).is_err());

        let yard = &mut world.regions[0];
        yard.fields.remove("valve");
        yard.fields.insert("Valve".into(), Datum::Number(-1));
        controls(&mut world, true).unwrap();
        assert_eq!(world.regions[0].fields.len(), 4);
        assert_eq!(world.regions[0].fields["Valve"], Datum::Number(-1));
        let closed = preview(&world).unwrap();
        assert!(
            closed
                .iter()
                .any(|row| row.contains("left") && row.contains("10000 of 10000"))
        );
        assert_ne!(rows, closed);
    }

    #[test]
    fn renaming_without_bindings_and_changing_substeps_keep_a_typed_document() {
        let mut draft = json!(example());
        draft["materials"]["links"] = json!([{"from": 0, "to": 1, "watch": "bank", "when": "hot"}]);
        assert!(unlink_cell(&mut draft.clone(), 2).is_err());
        rename_cell(&mut draft, 2, "clay").unwrap();
        draft["materials"]["cells"][2]["id"] = json!("clay");
        assert_eq!(draft["materials"]["links"][0]["watch"], "clay");
        assert!(
            form::parse(&draft)
                .unwrap()
                .materials
                .unwrap()
                .bindings
                .is_empty()
        );
        let substeps = slots(Group::Materials, &draft["materials"])
            .into_iter()
            .find(|s| s.path == "substeps")
            .unwrap();
        assert_eq!(form::text(&draft["materials"], &substeps), "1");
        form::write(&mut draft["materials"], &substeps, "4").unwrap();
        let spec = form::parse(&draft).unwrap().materials.unwrap();
        assert_eq!(spec.substeps, 4);
        assert!(
            spec.validate().is_err(),
            "Controlled fields require one interval"
        );
    }

    #[test]
    fn editing_a_carried_cell_preserves_the_unit_and_clears_the_binding_explicitly() {
        let mut draft = json!(example());
        let fields = slots(Group::Materials, &draft["materials"]);
        let slot = |key: &str| fields.iter().find(|s| s.path == key).copied().unwrap();
        for (name, input) in [
            ("checkpoint_plugin", "com.blockworked.voxel"),
            ("checkpoint_slot", "island-two"),
            ("carried_cell", "right"),
            ("grams_per_drop", "500"),
        ] {
            form::write(&mut draft["materials"], &slot(name), input).unwrap();
            assert_eq!(form::text(&draft["materials"], &slot(name)), input);
        }
        rename_cell(&mut draft, 1, "barrel").unwrap();
        draft["materials"]["cells"][1]["id"] = json!("barrel");
        assert!(
            unlink_cell(&mut draft, 1)
                .unwrap_err()
                .contains("rides on a body")
        );
        let spec = form::parse(&draft).unwrap().materials.unwrap();
        assert_eq!(spec.carried_cell, "barrel");
        assert_eq!(spec.grams_per_drop, 500);
        for name in [
            "checkpoint_plugin",
            "checkpoint_slot",
            "carried_cell",
            "grams_per_drop",
        ] {
            form::write(&mut draft["materials"], &slot(name), "").unwrap();
        }
        let spec = form::parse(&draft).unwrap().materials.unwrap();
        assert_eq!(spec.grams_per_drop, 0);
        assert!(
            spec.checkpoint_plugin.is_empty()
                && spec.checkpoint_slot.is_empty()
                && spec.carried_cell.is_empty()
        );
        spec.validate().unwrap();
    }

    #[test]
    fn deleting_an_unused_cell_never_retargets_a_connection() {
        let mut world = example();
        let spec = world.materials.as_mut().unwrap();
        spec.bindings.push(Binding {
            actor: "lift".into(),
            cell: "bank".into(),
            ..Default::default()
        });
        spec.cells.insert(
            1,
            blockloom_core::matter::CellSpec {
                id: "unused".into(),
                capacity: 1,
                ..Default::default()
            },
        );
        for link in &mut spec.links {
            link.from += u32::from(link.from >= 1);
            link.to += u32::from(link.to >= 1);
        }
        spec.cells[0].rests_on = "bank".into();
        let mut draft = json!(world);
        assert!(unlink_cell(&mut draft.clone(), 0).is_err());
        assert!(unlink_cell(&mut draft.clone(), 3).is_err());
        unlink_cell(&mut draft, 1).unwrap();
        Group::Cells
            .items_mut(&mut draft)
            .as_array_mut()
            .unwrap()
            .remove(1);
        assert_eq!(Group::Links.items(&draft), &json!(FieldSpec::demo().links));
        assert!(rename_cell(&mut draft, 2, "left").is_err());
        rename_cell(&mut draft, 2, "clay").unwrap();
        let id = &slots(Group::Cells, &Value::Null)[0];
        form::write(&mut Group::Cells.items_mut(&mut draft)[2], id, "clay").unwrap();
        let final_spec = form::parse(&draft).unwrap().materials.unwrap();
        assert_eq!(final_spec.bindings[0].cell, "clay");
        assert_eq!(final_spec.cells[0].rests_on, "clay");
        final_spec.validate().unwrap();
    }

    #[test]
    fn site_bindings_require_play_and_follow_a_renamed_cell() {
        let mut world = example();
        let field = world.materials.as_mut().unwrap();
        field.checkpoint_plugin = "org.example.cubes".into();
        field.sites.push(blockloom_core::matter::Site {
            cell: "bank".into(),
            valve: "dig".into(),
            from: [1, 1, 0],
            to: [0, 1, 0],
            before: 2,
            after: 3,
        });
        let field = decode(&serde_json::to_string(field).unwrap()).unwrap();
        assert!(preview(&world).unwrap_err().contains("installed colliders"));
        let mut draft = json!(world);
        assert!(
            unlink_cell(&mut draft, 2)
                .unwrap_err()
                .contains("terrain site")
        );
        rename_cell(&mut draft, 2, "loam").unwrap();
        draft["materials"]["cells"][2]["id"] = json!("loam");
        let spec = form::parse(&draft).unwrap().materials.unwrap();
        assert_eq!(spec.sites[0].cell, "loam");
        assert_eq!(spec.sites[0].from, field.sites[0].from);
        spec.validate().unwrap();
    }

    #[test]
    fn material_slots_keep_integer_travel_and_stable_keys() {
        let mut world = example();
        world.materials.as_mut().unwrap().bindings.push(Binding {
            actor: "stable-id".into(),
            cell: "bank".into(),
            travel_mm: [-1000, 12, 100_000],
            ..Default::default()
        });
        world.materials.as_mut().unwrap().terrain_supports = vec!["ground".into()];
        let field = world.materials.as_mut().unwrap();
        field.checkpoint_plugin = "org.example.solid".into();
        field.sites.push(blockloom_core::matter::Site {
            cell: "bank".into(),
            valve: "dig".into(),
            from: [-7, 3, 1],
            to: [-8, 3, 1],
            before: 2,
            after: 3,
        });
        let mut draft = json!(world);
        for group in Group::MATERIAL_LISTS {
            for item in group.items_mut(&mut draft).as_array_mut().unwrap() {
                let fields = slots(group, item);
                if let Some(map) = item.as_object() {
                    assert!(map.keys().all(|key| fields.iter().any(|s| s.path == key)));
                } else {
                    assert_eq!(group, Group::Terrain);
                }
                for slot in fields {
                    let value = form::text(item, &slot);
                    form::write(item, &slot, &value).unwrap();
                }
            }
        }
        assert_eq!(form::parse(&draft).unwrap(), world);
        let movement = slots(Group::Bindings, &Value::Null)
            .into_iter()
            .find(|s| s.path == "travel_mm")
            .unwrap();
        for invalid in ["2, 7", "3.0, 0, 5", "1, 4, 99999999999"] {
            assert!(form::write(&mut json!({}), &movement, invalid).is_err());
        }
    }
}
