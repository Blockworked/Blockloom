use crate::space::{Node, Pose, Result, Role, Shape, Space, Surface, Turn, rotation_product};
use glam::{DMat4, DVec4};
use serde_json::{Value, json};

pub fn text<'a>(a: &'a Value, key: &str) -> Result<&'a str> {
    a[key]
        .as_str()
        .ok_or_else(|| format!("Missing {key}: enter text"))
}

pub fn number(a: &Value, key: &str) -> Result<f64> {
    a[key]
        .as_f64()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("Missing {key}: enter a finite number"))
}

pub fn vector(a: &Value, prefix: &str) -> Result<DVec4> {
    let mut v = DVec4::ZERO;
    for (i, suffix) in ["x", "y", "z", "w"].iter().enumerate() {
        v[i] = number(a, &format!("{prefix}{suffix}"))?;
    }
    Ok(v)
}

fn role(a: &Value) -> Result<Role> {
    serde_json::from_value(a["role"].clone())
        .map_err(|_| "Invalid role: choose Fixed, Moving or Sensor".into())
}

pub fn turn(a: &Value) -> Result<(Turn, bool)> {
    let turn = Turn::new(
        text(a, "plane")?,
        number(a, "angle")?,
        text(a, "second")?,
        number(a, "degrees")?,
    )?;
    let local = match text(a, "frame")? {
        "Local" => true,
        "World" => false,
        _ => return Err("Unknown frame: choose Local or World".into()),
    };
    Ok((turn, local))
}

pub fn decode(source: &Value) -> Result<Space> {
    if source["schema_version"] != 1 {
        return Err("Unknown 4D schema: install the matching plugin".into());
    }
    let mut space: Space =
        serde_json::from_value(source["payload"]["scene"].clone()).map_err(|e| {
            format!("Unsupported 4D data ({e}): use Box or Ball with a unit rigid pose")
        })?;
    if let Some(map) = source["payload"].get("textures") {
        space.textures = serde_json::from_value(map.clone())
            .map_err(|_| "Invalid material map: choose project images for the objects")?;
    }
    space.leaves()?;
    Ok(space)
}

impl Space {
    pub fn inspect(&self) -> Result<Value> {
        let leaves = self.leaves()?;
        let rows: Vec<_> = leaves
            .iter()
            .map(|l| {
                let p = l.solid.pose;
                let r = l.solid.support(DVec4::W);
                let s = self.in_view(l.solid);
                let d = s.support(DVec4::W);
                json!({"id":l.node.id,"root":l.root.id,"world":p,"shape":l.node.shape,
                "parent":l.node.parent,"local":l.node.local,"role":l.node.role,"color":l.node.color,
                "surface":l.node.surface,"texture":self.textures.get(&l.node.id),
                "range":[p.at.w-r,p.at.w+r],"offsetRange":[s.pose.at.w-d,s.pose.at.w+d],
                "visible":s.cut(self.slice).visible()})
            })
            .collect();
        let pick = self
            .picked
            .and_then(|ray| self.probe(ray).ok().flatten())
            .filter(|hit| hit.object == self.selected);
        let sheet = crate::sheet::sheet(self, &leaves, &rows, pick.as_ref());
        Ok(json!({"slice":self.slice,"frame":self.frame,"pick":pick,
                "selected":self.selected,"objects":rows,"sheet":sheet,"revision":self.stamp()}))
    }

    pub fn edited(&self, op: &str, a: &Value) -> Result<Self> {
        if matches!(op, "tilt" | "turn") {
            self.leaves()?;
        }
        let mut next = self.clone();
        next.picked = None;
        next.change(op, a)?;
        if let Some(id) = a["$source"]["next_generation"].as_str() {
            next.generation = id.into();
        }
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or("Revision limit: create another scene")?;
        next.leaves()?;
        Ok(next)
    }

    fn change(&mut self, op: &str, a: &Value) -> Result<()> {
        let find = || self.find(text(a, "object")?);
        match op {
            "box4" | "ball" => {
                let id = text(a, "id")?.to_owned();
                let shape = if op == "box4" {
                    Shape::Box {
                        half: vector(a, "h")?,
                    }
                } else {
                    Shape::Ball {
                        radius: number(a, "radius")?,
                    }
                };
                self.nodes.push(Node {
                    id: id.clone(),
                    parent: text(a, "parent")?.into(),
                    local: Pose {
                        at: vector(a, "")?,
                        ..Pose::IDENTITY
                    },
                    shape,
                    role: role(a)?,
                    color: text(a, "color")?.into(),
                    surface: Surface::default(),
                });
                self.selected = id;
            }
            "select" => self.selected = self.nodes[find()?].id.clone(),
            "duplicate" => {
                let mut node = self.nodes[find()?].clone();
                if let Some(texture) = self.textures.get(&node.id).cloned() {
                    self.textures.insert(text(a, "copy")?.into(), texture);
                }
                node.id = text(a, "copy")?.into();
                node.local.at += vector(a, "")?;
                self.selected = node.id.clone();
                self.nodes.push(node);
            }
            "remove" => {
                let i = find()?;
                if self
                    .nodes
                    .iter()
                    .any(|child| child.parent == self.nodes[i].id)
                {
                    return Err("Parent still in use: reparent or remove its children first".into());
                }
                if self.selected == self.nodes[i].id {
                    self.selected.clear();
                }
                self.textures.remove(&self.nodes[i].id);
                self.nodes.remove(i);
            }
            "place" => {
                let i = find()?;
                self.nodes[i].local.at = vector(a, "")?;
            }
            "paint" => {
                let i = find()?;
                self.nodes[i].color = text(a, "color")?.into();
            }
            "material" => {
                let i = find()?;
                let node = &mut self.nodes[i];
                node.surface = Surface {
                    plane: text(a, "plane")?.into(),
                    period: number(a, "period")?,
                    roughness: number(a, "roughness")? / 100.,
                };
                match text(a, "image")? {
                    "" => {
                        self.textures.remove(&node.id);
                    }
                    path => {
                        self.textures.insert(node.id.clone(), path.into());
                    }
                }
            }
            "assign" => {
                let i = find()?;
                let value = role(a)?;
                let leaves = self.leaves()?;
                let group: Vec<_> = leaves
                    .iter()
                    .enumerate()
                    .filter(|(_, l)| l.root.id == leaves[i].root.id)
                    .map(|(index, _)| index)
                    .collect();
                for index in group {
                    self.nodes[index].role = value;
                }
            }
            "size" | "radius" => {
                let i = find()?;
                self.nodes[i].shape = match (self.nodes[i].shape, op) {
                    (Shape::Box { .. }, "size") => Shape::Box {
                        half: vector(a, "h")?,
                    },
                    (Shape::Ball { .. }, "radius") => Shape::Ball {
                        radius: number(a, "radius")?,
                    },
                    (Shape::Ball { .. }, _) => {
                        return Err("A ball has one radius: use Radius to resize it".into());
                    }
                    (Shape::Box { .. }, _) => {
                        return Err("A box has four half sizes: use Dimensions to resize it".into());
                    }
                };
            }
            "parent" => {
                let i = find()?;
                let id = text(a, "parent")?;
                let world = self.leaves()?;
                let parent = if id.is_empty() {
                    Pose::IDENTITY
                } else {
                    world[self.find(id)?].solid.pose
                };
                let local = parent.inverse().compose(world[i].solid.pose);
                self.nodes[i].local = local;
                self.nodes[i].parent = id.into();
            }
            "turn" => {
                let i = find()?;
                let (t, local) = turn(a)?;
                let r = t.at(1.);
                if r == DMat4::IDENTITY {
                    return Ok(());
                }
                let p = &self.nodes[i];
                let parent = if p.parent.is_empty() {
                    Pose::IDENTITY
                } else {
                    self.leaves()?[self.find(&p.parent)?].solid.pose
                };
                self.nodes[i].local.basis = rotation_product(if local {
                    p.local.basis * r
                } else {
                    parent.basis.transpose() * r * parent.basis * p.local.basis
                });
            }
            "view" => {
                self.slice = number(a, "slice")?;
                self.hints = a["hints"]
                    .as_bool()
                    .ok_or("Missing hints: choose on or off")?;
            }
            "tilt" => {
                let pivot = match text(a, "pivot")? {
                    "" => DVec4::ZERO,
                    id => self.leaves()?[self.find(id)?].solid.pose.at,
                };
                let (t, local) = turn(a)?;
                let r = t.at(1.);
                if r == DMat4::IDENTITY {
                    return Ok(());
                }
                // A transpose feeds the small basis error back into the
                // next pivot. Solve for this frame's pivot only once.
                let q = self.frame.basis.inverse() * (pivot - self.frame.at);
                let basis = rotation_product(if local {
                    self.frame.basis * r
                } else {
                    r * self.frame.basis
                });
                self.frame = Pose {
                    basis,
                    at: pivot - basis * q,
                };
            }
            "align" => {
                self.frame = Pose::IDENTITY;
                self.slice = 0.;
            }
            "focus" => self.slice = self.in_view(self.leaves()?[find()?].solid).pose.at.w,
            "pick" => {
                let ray: [f64; 7] = serde_json::from_str(text(a, "ray")?)
                    .map_err(|_| "Invalid pick: click the slice again")?;
                let id = text(a, "object")?;
                if text(a, "owner")? != a["$source"]["actor"]
                    || text(a, "revision")? != self.stamp()
                    || self.pick(ray)?.as_deref() != Some(id)
                {
                    return Err("Stale pick: click the current slice again".into());
                }
                self.selected = id.into();
                self.picked = Some(ray);
            }
            _ => {
                return Err(format!(
                    "Unknown operation {op}: choose a Four space command"
                ));
            }
        }
        Ok(())
    }
}
