//! Edit a copy of one component. Send one undoable command after validation.
use crate::backend::Command;
use blockloom_core::{
    light2d::Lighting2d, material::SurfaceMaterial, scene::Lighting, terrain::TerrainSpec,
};
use serde_json::{Value, json};
use std::path::{Component, Path};

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Toggle,
    Number(f32, f32),
    Integer(i32, i32),
    Choice(&'static [&'static str]),
    Color,
    Path,
    Text,
}

pub(super) struct Property {
    pub label: &'static str,
    pub path: String,
    pub kind: Kind,
}

pub(super) fn field(label: &'static str, path: &str, kind: Kind) -> Property {
    Property {
        label,
        path: path.into(),
        kind,
    }
}

pub(super) struct Page {
    pub name: String,
    pub fields: Vec<Property>,
    pub actions: Vec<super::operations::Operation>,
    pub note: String,
}

impl Page {
    pub fn new(name: impl Into<String>, fields: Vec<Property>) -> Self {
        Self {
            name: name.into(),
            fields,
            note: String::new(),
            actions: vec![],
        }
    }
    pub fn actions(mut self, actions: Vec<super::operations::Operation>) -> Self {
        self.actions = actions;
        self
    }
    pub fn hint(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }
}

pub(super) fn swatch(value: &str) -> Option<u32> {
    let hex = value.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.as_bytes().iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

impl Property {
    pub fn text(&self, data: &Value) -> String {
        match data.pointer(&self.path) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) if matches!(self.kind, Kind::Number(..)) => {
                (n.as_f64().unwrap_or_default() as f32).to_string()
            }
            Some(v) if !v.is_null() => v.to_string(),
            _ => String::new(),
        }
    }

    pub(super) fn parse(&self, draft: &str, original: &Value) -> Result<Value, String> {
        let text = draft.trim();
        let label = self.label;
        match self.kind {
            Kind::Toggle => text
                .parse::<bool>()
                .map(Value::from)
                .map_err(|_| format!("Choose a value for {label}.")),
            Kind::Integer(lo, hi) => text
                .parse::<i32>()
                .ok()
                .filter(|v| (lo..=hi).contains(v))
                .map(Value::from)
                .ok_or_else(|| format!("{label} needs a whole number from {lo} to {hi}.")),
            Kind::Number(lo, hi) => text
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite() && (lo..=hi).contains(v))
                .map(Value::from)
                .ok_or_else(|| format!("{label} needs a number from {lo} to {hi}.")),
            Kind::Choice(options) if !options.contains(&text) => {
                Err(format!("Choose a value for {label}."))
            }
            Kind::Choice(_) if original.is_number() => text
                .parse::<u32>()
                .map(Value::from)
                .map_err(|_| format!("Choose a size for {label}.")),
            Kind::Color if swatch(text).is_none() => {
                Err(format!("Use a hex color such as #80AACC for {label}."))
            }
            Kind::Path
                if !text.is_empty()
                    && (text.contains(['\\', ':'])
                        || Path::new(text)
                            .components()
                            .any(|p| !matches!(p, Component::Normal(_)))) =>
            {
                Err(format!("Use a project-relative path for {label}."))
            }
            _ => Ok(text.into()),
        }
    }
}

fn prepared(target: &str, source: &Value) -> Value {
    let mut data = source.clone();
    super::operations::defaults(&mut data);
    match target {
        "Material" => super::material::prepare(&mut data),
        "Terrain" => super::terrain::prepare(&mut data),
        "lighting2d" => super::lighting::prepare(&mut data),
        _ => {}
    }
    data
}

pub(super) struct Sheet {
    pub title: String,
    pub pages: Vec<Page>,
    pub drafts: Vec<Vec<String>>,
    pub source: Value,
    pub actor: Option<String>,
    pub target: &'static str,
    pub original: Option<Value>,
    pub scene: Value,
    pub project_path: Value,
    pub look: Option<blockloom_core::scene::Visual>,
    pub three_d: bool,
}

impl Sheet {
    pub fn new(id: &str, state: &Value) -> Result<Self, String> {
        let project = &state["project"];
        let world = &project["world"];
        let three = world["mode"] == "ThreeD";
        let target = match id {
            "editor.material" => "Material",
            "editor.terrain" => "Terrain",
            "editor.lighting" if three => "lighting",
            "editor.lighting" => "lighting2d",
            "editor.space" if three => "geometry",
            "editor.space" => return Err("Open a 3D scene first.".into()),
            _ => return Err("Select Material, Terrain or Lighting.".into()),
        };
        let (title, actor, original, source) = if id == "editor.lighting" {
            let raw = &world[target];
            let data = if raw.is_null() {
                if three {
                    json!(Lighting::default())
                } else {
                    json!(Lighting2d::default())
                }
            } else {
                raw.clone()
            };
            (
                (if three { "3D lighting" } else { "2D lighting" }).to_owned(),
                None,
                Some(raw.clone()),
                data,
            )
        } else if target == "geometry" {
            let raw = world[target].clone();
            (
                "Curved space".to_owned(),
                None,
                Some(raw),
                super::space::source(state),
            )
        } else {
            let selected = selected_actor(state)
                .ok_or("Select an actor in the scene to edit its components.")?;
            let actor = selected["id"]
                .as_str()
                .ok_or("Select an actor in the scene.")?;
            let original = component(selected, target).cloned();
            let source = original.clone().unwrap_or_else(|| match target {
                "Material" => json!({"component":"Material","material":SurfaceMaterial::default()}),
                _ => json!({"component":"Terrain","terrain":TerrainSpec::default()}),
            });
            (
                format!("{target} - {}", selected["name"].as_str().unwrap_or(actor)),
                Some(actor.to_owned()),
                original,
                source,
            )
        };
        let data = prepared(target, &source);
        let mut pages = match target {
            "Material" => super::material::pages(&data),
            "Terrain" => super::terrain::pages(&data),
            "geometry" => {
                let set = serde_json::from_value::<blockloom_core::curved::Geometry>(
                    world[target].clone(),
                );
                super::space::pages(&data, set.is_ok_and(|g| g.is_space()))
            }
            _ => super::lighting::pages(&data, three),
        };
        super::operations::add_pages(target, &data, original.is_some(), &mut pages);
        let drafts = pages
            .iter()
            .map(|p| p.fields.iter().map(|f| f.text(&data)).collect())
            .collect();
        Ok(Self {
            title,
            pages,
            drafts,
            source,
            actor,
            target,
            original,
            scene: project["active_scene"].clone(),
            project_path: state["project_path"].clone(),
            three_d: three,
            look: if target == "Material" {
                selected_actor(state)
                    .and_then(|a| component(a, "Look"))
                    .and_then(|c| serde_json::from_value(c["visual"].clone()).ok())
            } else {
                None
            },
        })
    }

    pub fn check(&self, state: &Value) -> Result<(), String> {
        let project = &state["project"];
        if project.is_null()
            || self.project_path != state["project_path"]
            || self.scene != project["active_scene"]
            || state["running"] == true
            || state["paused"] == true
        {
            return Err("Stop playback and reopen this tool for the current scene.".into());
        }
        let current = if let Some(id) = &self.actor {
            let actor = selected_actor(state)
                .filter(|a| a["id"] == *id)
                .ok_or("Selection changed. Reopen the inspector for this actor.")?;
            component(actor, self.target)
        } else {
            if (self.target != "lighting2d") != (project["world"]["mode"] == "ThreeD") {
                return Err("The scene dimension changed. Reopen this tool.".into());
            }
            Some(&project["world"][self.target])
        };
        if current != self.original.as_ref() {
            return Err("These settings changed. Reopen the tool before editing again.".into());
        }
        Ok(())
    }

    pub fn prepared(&self) -> Value {
        prepared(self.target, &self.source)
    }
    pub fn data(&self) -> Result<Value, (usize, String)> {
        let mut data = self.prepared();
        for (i, page) in self.pages.iter().enumerate() {
            if !page.actions.is_empty() || page.name == super::normals::TITLE {
                continue;
            }
            for (field, draft) in page.fields.iter().zip(&self.drafts[i]) {
                if *draft == field.text(&data) {
                    continue;
                }
                let slot = data.pointer_mut(&field.path).ok_or_else(|| {
                    (
                        i,
                        format!("{} is unavailable. Reopen the tool.", field.label),
                    )
                })?;
                *slot = field.parse(draft, slot).map_err(|e| (i, e))?;
            }
        }
        match self.target {
            "Material" => super::material::finish(&mut data),
            "Terrain" => super::terrain::finish(&mut data),
            "lighting2d" => super::lighting::finish(&mut data),
            _ => {}
        }
        if let Some(object) = data.as_object_mut() {
            object.remove("_tool");
        }
        Ok(data)
    }

    pub fn command(&self, data: Value) -> Option<Command> {
        if self.original.as_ref() == Some(&data) {
            return None;
        }
        Some(self.write_command(data))
    }

    pub(super) fn write_command(&self, data: Value) -> Command {
        match &self.actor {
            Some(id) if self.original.is_some() => (
                "set_actor_component",
                json!({"actorId":id,"name":self.target,"component":data}),
            ),
            Some(id) => (
                "add_actor_component",
                json!({"actorId":id,"component":data}),
            ),
            None if self.target == "lighting" => ("set_lighting", json!({"lighting":data})),
            None => ("set_lighting_2d", json!({"lighting":data})),
        }
    }
}

fn selected_actor(state: &Value) -> Option<&Value> {
    let id = state["selected_actor"].as_str()?;
    state["project"]["actors"]
        .as_array()?
        .iter()
        .find(|a| a["id"] == id)
}

fn component<'a>(actor: &'a Value, target: &str) -> Option<&'a Value> {
    actor["components"]
        .as_array()?
        .iter()
        .find(|v| v["component"] == target)
}
