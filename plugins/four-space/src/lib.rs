//! One opt-in scene owner. Stock meshes carry only the current observation.
pub mod contact;
pub mod edit;
mod interaction;
mod sheet;
pub mod space;
pub mod view;

use blockloom_plugin_sdk::{Error, Host, Plugin, export_plugin};
use contact::{Motion, sweep};
use edit::{decode, number, text, turn, vector};
use glam::DVec4;
use serde_json::{Value, json};
use space::{Result, Role, Space};

#[derive(Default)]
pub struct Domain {
    owner: String,
    source: Space,
    pub scene: Space,
    last: String,
    comparison: bool,
    grip: Option<interaction::Grip>,
    preview: bool,
    slots: [Vec<view::Batch>; 2],
    balls: [view::Balls; 2],
}

fn carrier(args: &Value) -> Result<()> {
    if args["mode"] != "ThreeD" {
        return Err("Four space needs a section viewport: use a 3D scene".into());
    }
    if let Some(names) = args["components"].as_array()
        && let Some(name) = names.iter().filter_map(Value::as_str).find(|name| {
            matches!(
                *name,
                "Parent"
                    | "Persist"
                    | "Body"
                    | "Rigidbody"
                    | "Collider"
                    | "DeformableSurface"
                    | "Joint"
                    | "Constraint"
                    | "CharacterController"
                    | "CharacterMotor"
            )
        })
    {
        return Err(format!(
            "Incompatible owner component {name}: use a top-level actor without physics or Persist"
        ));
    }
    if let Some(p) = args
        .get("placement")
        .or_else(|| args.get("position").map(|_| args))
    {
        for (name, expected) in [
            ("position", 0.),
            ("rotation", 0.),
            ("scale", 1.),
            ("stretch", 1.),
        ] {
            let Some(value) = p.get(name) else {
                continue;
            };
            let ok = if name == "scale" {
                value.as_f64() == Some(expected)
            } else {
                value
                    .as_array()
                    .is_some_and(|v| v.len() == 3 && v.iter().all(|x| x.as_f64() == Some(expected)))
            };
            if !ok {
                return Err(
                    "Unsupported owner transform: reset Place and edit the XYZW objects instead"
                        .into(),
                );
            }
        }
    }
    Ok(())
}

fn ready(args: &Value) -> Result<Space> {
    carrier(args)?;
    decode(args)
}

impl Domain {
    fn start_scene(&mut self, a: &Value) -> Result<Value> {
        *self = Self {
            preview: a["preview"] == true,
            slots: std::mem::take(&mut self.slots),
            balls: std::mem::take(&mut self.balls),
            ..Default::default()
        };
        let rows = a["records"]
            .as_array()
            .ok_or("Missing records: reopen this project")?;
        if rows.is_empty() {
            return self.meshes(true, true);
        }
        let [record] = rows.as_slice() else {
            return Err("Multiple domains: keep one Four space component in this scene".into());
        };
        let mut source = record.clone();
        source["mode"] = a["mode"].clone();
        self.source = ready(&source)?;
        if a["preview"] != true {
            check_clear(&self.source)?;
        }
        self.owner = text(record, "actor")?.into();
        self.scene = self.source.clone();
        self.meshes(true, true)
    }

    fn movement(&self, op: &str, a: &Value) -> Result<Vec<(String, Motion)>> {
        let object = match op {
            "carry" | "twist" => self
                .grip
                .as_ref()
                .map(|grip| grip.root.as_str())
                .ok_or("Empty hand: grab a visible part first")?,
            _ => text(a, "object")?,
        };
        let i = self.scene.find(object)?;
        let n = &self.scene.nodes[i];
        let m = match op {
            "turn" | "twist" | "arc" => {
                let (t, local) = turn(a)?;
                Motion {
                    shift: if op == "arc" {
                        vector(a, "")?
                    } else {
                        DVec4::ZERO
                    },
                    turn: Some(t),
                    local,
                }
            }
            "place" => Motion::slide(vector(a, "")? - n.local.at),
            _ => Motion::slide(vector(a, "")?),
        };
        let mut moves = vec![(n.id.clone(), m)];
        if op == "pair" {
            moves.push((text(a, "other")?.into(), Motion::slide(vector(a, "d")?)));
        }
        Ok(moves)
    }

    fn read(&mut self, op: &str, a: &Value) -> Result<Value> {
        let s = &self.scene;
        match op {
            "last" => Ok(json!(self.last)),
            "held" => Ok(json!(self.grip.as_ref().map_or("", |g| &g.part))),
            "held_root" => Ok(json!(self.grip.as_ref().map_or("", |g| &g.root))),
            "hold_point" => Ok(json!(self.anchor()?[axis(text(a, "axis")?)?])),
            "dimensions" => Ok(json!(if self.comparison { 3 } else { 4 })),
            "selected" => Ok(json!(s.selected)),
            "slice" => Ok(json!(s.slice)),
            "test_slide" | "test_pair" | "test_turn" | "test_arc" => {
                let moves = self.movement(&op[5..], a)?;
                let hit = self.scene.attempt(&moves, self.comparison, false)?;
                Ok(json!(
                    hit.map_or_else(|| "Clear".to_string(), |h| h.to_string())
                ))
            }
            "normal" => Ok(json!(s.frame.basis.w_axis[axis(text(a, "axis")?)?])),
            "slice_basis" => Ok(json!(
                s.frame.basis.col(axis(text(a, "from")?)?)[axis(text(a, "axis")?)?]
            )),
            "slice_center" => Ok(json!(
                s.frame.point(DVec4::W * s.slice)[axis(text(a, "axis")?)?]
            )),
            // Script statements are queued. Probe the proposed view before
            // submitting its HUD and mesh changes for the same fixed step.
            "probe_at" => {
                let mut view = s.edited("tilt", a)?;
                view.slice = number(a, "slice")?;
                if self.comparison {
                    return Err("3D comparison: use the current ray instead".into());
                }
                let hit = view.probe(ray(a)?)?;
                match text(a, "format")? {
                    "Object" => Ok(json!(hit.map(|h| h.object).unwrap_or_default())),
                    "Label" => Ok(json!(hit.map(|h| h.label()).unwrap_or_default())),
                    "Report" => Ok(json!(json!(hit).to_string())),
                    _ => Err("Unknown hit format: choose Object, Label or Report".into()),
                }
            }
            "hit_coordinate" => {
                let hit = s
                    .probe(ray(a)?)?
                    .ok_or("No hit: check the section pick first")?;
                Ok(json!(hit.point[axis(text(a, "axis")?)?]))
            }
            "probe" => Ok(json!(match s.probe(ray(a)?) {
                Ok(hit) => json!(hit).to_string(),
                Err(e) => e,
            })),
            "ray" => Ok(json!(s.pick(ray(a)?)?.unwrap_or_default())),
            _ => self.read_part(op, a),
        }
    }

    fn read_part(&self, op: &str, a: &Value) -> Result<Value> {
        let s = &self.scene;
        let leaves = s.leaves()?;
        let part = &leaves[s.find(text(a, "object")?)?];
        let piece = part.solid;
        if self.comparison
            && matches!(op, "contains" | "segment")
            && (number(a, "w")? != 0. || (op == "segment" && number(a, "dw")? != 0.))
        {
            return Err("3D comparison: keep the point on W=0".into());
        }
        Ok(match op {
            "coordinate" => json!(piece.pose.at[axis(text(a, "axis")?)?]),
            "basis" => {
                json!(piece.pose.basis.col(axis(text(a, "from")?)?)[axis(text(a, "axis")?)?])
            }
            "extent" => json!(piece.support(DVec4::AXES[axis(text(a, "axis")?)?])),
            "extent_along" => {
                let direction = vector(a, "")?.try_normalize().ok_or(
                    "Invalid direction: use a finite nonzero XYZW direction of unit scale",
                )?;
                json!(piece.support(direction))
            }
            "visible" => json!(s.in_view(piece).cut(s.slice).visible()),
            "contains" => match piece.segment(vector(a, "")?, DVec4::ZERO)? {
                contact::Sweep::Unknown => {
                    return Err(
                        "Uncertain boundary: use the segment reporter or move off the edge".into(),
                    );
                }
                hit => json!(hit != contact::Sweep::Clear),
            },
            "segment" => {
                let result = piece.segment(vector(a, "")?, vector(a, "d")?)?;
                json!(format!("{result:?}"))
            }
            "root" => json!(part.root.id),
            "role" => json!(part.root.role),
            "contact" | "sweep" => {
                let other = leaves[s.find(text(a, "other")?)?].solid;
                let (da, db) = if op == "sweep" {
                    (vector(a, "")?, vector(a, "d")?)
                } else {
                    (DVec4::ZERO, DVec4::ZERO)
                };
                for (solid, shift) in [(piece, da), (other, db)] {
                    space::Pose {
                        at: solid.pose.at + shift,
                        ..solid.pose
                    }
                    .check()?;
                    if self.comparison && (shift.w != 0. || shift.round() != shift) {
                        return Err("3D comparison: use whole cm along XYZ".into());
                    }
                }
                let result = if self.comparison {
                    contact::comparison(piece, other, da - db)
                } else {
                    sweep(piece, da, other, db)
                };
                json!(format!("{result:?}"))
            }
            _ => {
                return Err(format!(
                    "Unknown reporter {op}: check the installed version"
                ));
            }
        })
    }

    fn action(&mut self, op: &str, a: &Value) -> Result<Value> {
        match op {
            "reset" | "compare" => {
                if op == "compare" {
                    if !self.comparison {
                        self.source.check_comparison()?;
                    }
                    self.comparison = !self.comparison;
                }
                self.last.clear();
                self.grip = None;
                self.scene = self.source.clone();
                if self.comparison {
                    self.scene.slice = 0.;
                    self.scene.hints = false;
                    self.scene.frame = space::Pose::IDENTITY;
                }
            }
            "grab" | "grab_ray" => {
                match self.grab(a, op == "grab_ray") {
                    Ok(grip) => {
                        self.grip = Some(grip);
                        self.last = "Held".into();
                    }
                    Err(message) => self.last = message,
                }
                return Ok(Value::Null);
            }
            "release" => {
                self.grip = None;
                self.last = "Released".into();
                return Ok(Value::Null);
            }
            "slide" | "turn" | "place" | "pair" | "arc" | "carry" | "twist" => {
                let moves = self.movement(op, a)?;
                let hit = self.scene.attempt(&moves, self.comparison, true)?;
                self.last = hit
                    .as_ref()
                    .map_or_else(|| "Clear".to_string(), ToString::to_string);
                if hit.is_some_and(|h| h.kind.blocks()) {
                    return Ok(Value::Null);
                }
                return self.meshes(false, false);
            }
            "select" => {
                let id = text(a, "object")?;
                if !id.is_empty()
                    && !self
                        .scene
                        .in_view(self.scene.leaves()?[self.scene.find(id)?].solid)
                        .cut(self.scene.slice)
                        .visible()
                {
                    self.last = "Outside slice: focus the object first".into();
                    return Ok(Value::Null);
                }
                self.scene.selected = id.into();
            }
            _ => {
                if self.comparison {
                    return Err("3D comparison: switch back to edit four-space".into());
                }
                if self.grip.is_some()
                    && matches!(op, "parent" | "remove" | "size" | "radius" | "assign")
                {
                    let current = self.scene.leaves()?[self.scene.find(text(a, "object")?)?];
                    if self
                        .grip
                        .as_ref()
                        .is_some_and(|g| g.root == current.root.id)
                    {
                        return Err("Object in use: release it before changing its parts".into());
                    }
                }
                let next = self.scene.edited(op, a)?;
                if !matches!(
                    op,
                    "view" | "tilt" | "align" | "focus" | "paint" | "material"
                ) {
                    check_clear(&next)?;
                }
                self.scene = next;
            }
        }
        self.meshes(true, false)
    }

    pub fn call(&mut self, op: &str, a: &Value) -> Result<Value> {
        match op {
            "world.start" => self.start_scene(a),
            "world.stop" => {
                *self = Self {
                    slots: std::mem::take(&mut self.slots),
                    balls: std::mem::take(&mut self.balls),
                    ..Default::default()
                };
                self.meshes(true, true)
            }
            "editor.validate" => {
                check_clear(&ready(a)?)?;
                Ok(json!({"valid":true}))
            }
            "cast" => {
                let r = ray(a)?;
                let Some(hit) = self.scene.probe(r)? else {
                    return Ok(json!({"hit":false}));
                };
                let mut out = json!(hit);
                out["hit"] = json!(true);
                out["ray"] = json!(serde_json::to_string(&r).unwrap());
                out["owner"] = json!(self.owner);
                out["revision"] = json!(self.scene.stamp());
                Ok(out)
            }
            _ if op.starts_with("edit.") => {
                if let Some(context) = a["$source"].get("context") {
                    carrier(context)?;
                }
                let source = decode(&a["$source"])?;
                if op == "edit.inspect" {
                    return source.inspect();
                }
                let next = source.edited(&op[5..], a)?;
                let mut result = next.inspect()?;
                result["payload"] = json!({"scene":next,"textures":next.textures});
                Ok(result)
            }
            _ if self.owner.is_empty() => Err("No 4D scene: add Four space to one actor".into()),
            _ if op.starts_with("read.") => Ok(json!({"value":self.read(&op[5..],a)?})),
            _ if op.starts_with("run.") => self.action(&op[4..], a),
            _ => Err(format!(
                "Unsupported operation {op}: check the plugin version"
            )),
        }
    }
}

fn check_clear(scene: &Space) -> Result<()> {
    let leaves = scene.leaves()?;
    for a in &leaves {
        if a.root.role != Role::Moving {
            continue;
        }
        for b in &leaves {
            if a.root.id != b.root.id
                && b.root.role != Role::Sensor
                && sweep(a.solid, DVec4::ZERO, b.solid, DVec4::ZERO).blocks()
            {
                return Err(format!(
                    "{} lacks clearance from {}: separate the shapes",
                    a.node.id, b.node.id
                ));
            }
        }
    }
    Ok(())
}

fn axis(name: &str) -> Result<usize> {
    ["X", "Y", "Z", "W"]
        .iter()
        .position(|s| s == &name)
        .ok_or("Invalid axis: use X, Y, Z or W".into())
}

fn ray(a: &Value) -> Result<[f64; 7]> {
    Ok([
        number(a, "x")?,
        number(a, "y")?,
        number(a, "z")?,
        number(a, "dx")?,
        number(a, "dy")?,
        number(a, "dz")?,
        number(a, "reach")?,
    ])
}

impl Plugin for Domain {
    fn start(_: &Host) -> std::result::Result<Self, Error> {
        Ok(Self::default())
    }

    fn call_json(&mut self, _: &Host, op: &str, args: Value) -> std::result::Result<Value, Error> {
        if !matches!(
            op,
            "world.start" | "world.stop" | "editor.validate" | "cast"
        ) && !["edit.", "run.", "read."].iter().any(|p| op.starts_with(p))
        {
            return Err(Error::unsupported(op));
        }
        match self.call(op, &args) {
            Err(message) if op == "editor.validate" || op.starts_with("edit.") => {
                Ok(json!({"error":message}))
            }
            Err(message) => {
                self.last = message.clone();
                Err(Error::bad_argument(message))
            }
            Ok(value) => Ok(value),
        }
    }
}

export_plugin!(Domain);
