//! One opt-in scene owner. Stock meshes carry only the current observation.
pub mod contact;
pub mod edit;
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
    slots: [usize; 2],
    balls: [view::Balls; 2],
}

fn ready(args: &Value) -> Result<Space> {
    if args["mode"] != "ThreeD" {
        return Err("Four space needs a section viewport: use a 3D scene".into());
    }
    if let Some(p) = args
        .get("placement")
        .or_else(|| args.get("position").map(|_| args))
    {
        for (name, expected) in [
            ("position", json!([0., 0., 0.])),
            ("rotation", json!([0., 0., 0.])),
            ("scale", json!(1.)),
            ("stretch", json!([1., 1., 1.])),
        ] {
            if p.get(name).is_some_and(|v| v != &expected) {
                return Err(
                    "Unsupported owner transform: reset Place and edit the XYZW objects instead"
                        .into(),
                );
            }
        }
    }
    decode(args)
}

impl Domain {
    fn start_scene(&mut self, a: &Value) -> Result<Value> {
        *self = Self {
            slots: self.slots,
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
        let i = self.scene.find(text(a, "object")?)?;
        let n = &self.scene.nodes[i];
        let m = match op {
            "turn" | "arc" => {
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
        let find = || s.find(text(a, "object")?);
        match op {
            "last" => Ok(json!(self.last)),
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
            _ => {
                let leaves = s.leaves()?;
                let l = leaves[find()?];
                let piece = l.solid;
                let at = piece.pose.at;
                if self.comparison
                    && matches!(op, "contains" | "segment")
                    && (number(a, "w")? != 0. || (op == "segment" && number(a, "dw")? != 0.))
                {
                    return Err("3D comparison: keep the point on W=0".into());
                }
                Ok(match op {
                    "coordinate" => json!(at[axis(text(a, "axis")?)?]),
                    "basis" => json!(
                        piece.pose.basis.col(axis(text(a, "from")?)?)[axis(text(a, "axis")?)?]
                    ),
                    "extent" => json!(piece.support(DVec4::AXES[axis(text(a, "axis")?)?])),
                    "visible" => json!(s.in_view(piece).cut(s.slice).visible()),
                    "contains" => match piece.segment(vector(a, "")?,DVec4::ZERO)? {
                        contact::Sweep::Unknown => return Err("Point on an uncertain boundary: use the segment reporter or move off the edge".into()),
                        hit => json!(hit!=contact::Sweep::Clear),
                    },
                    "segment" => json!(format!("{:?}",piece.segment(vector(a,"")?,vector(a,"d")?)?)),
                    "contact" => {
                        let other = leaves[s.find(text(a, "other")?)?].solid;
                        json!(format!(
                            "{:?}",
                            if self.comparison { contact::comparison(piece,other,DVec4::ZERO) }
                            else { sweep(piece, DVec4::ZERO, other, DVec4::ZERO) }
                        ))
                    }
                    _ => {
                        return Err(format!(
                            "Unknown reporter {op}: check the installed version"
                        ));
                    }
                })
            }
        }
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
                self.scene = self.source.clone();
                if self.comparison {
                    self.scene.slice = 0.;
                    self.scene.hints = false;
                    self.scene.frame = space::Pose::IDENTITY;
                }
            }
            "slide" | "turn" | "place" | "pair" | "arc" => {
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
                    slots: self.slots,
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
