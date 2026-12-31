//! Optional assembly operations. The caller owns serialization and native effect dispatch.
mod carving;
pub use carving::{Host, hosts};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const ACTOR_LIMIT: &str = "VOXEL joints require two assembly members: bind an assembly item or use an actor rig until ordinary actor endpoints support socket custody";

/// One actual carved host from contents. This is distinct from a filled CellBlock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subcells {
    pub material: String,
    pub revision: u64,
    layers: [u64; 8],
}

impl Subcells {
    pub fn from_contents(data: &Value) -> Result<Self, String> {
        let invalid =
            || "Missing 8 by 8 by 8 host mask: read a carved cell from the provider".to_string();
        let words = data["host"]
            .as_array()
            .filter(|v| v.len() == 8 && data["carved"] == true)
            .ok_or_else(invalid)?;
        let mut layers = [0; 8];
        for (word, layer) in words.iter().zip(&mut layers) {
            let bits = word
                .as_str()
                .filter(|s| s.len() == 16)
                .ok_or_else(invalid)?;
            *layer = u64::from_str_radix(bits, 16).map_err(|_| invalid())?;
        }
        Ok(Self {
            material: data["block"].as_str().ok_or_else(invalid)?.to_owned(),
            revision: data["revision"].as_u64().ok_or_else(invalid)?,
            layers,
        })
    }
    pub fn occupied(&self, [x, y, z]: [usize; 3]) -> bool {
        x < 8 && y < 8 && z < 8 && (self.layers[z] >> (8 * y + x)) & 1 == 1
    }
    pub fn count(&self) -> u32 {
        self.layers.iter().map(|w| w.count_ones()).sum()
    }
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub name: String,
    pub bearing: [i32; 3],
    pub point: [f32; 3],
    pub axis: [f32; 3],
}

#[derive(Debug, Clone)]
pub struct Socket {
    member: u64,
    name: String,
    anchor: Vec3,
    version: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Custody {
    id: u64,
    name: String,
    version: Value,
    grip: String,
    item: String,
}

/// Pass the host's exclusive call function. Only commands with matching versions can mutate a joint.
pub struct Assemblies<F>(pub F);

fn missing() -> String {
    "Incomplete assembly response: check provider versions and refresh the bindings".into()
}

fn member(list: &Value, id: u64) -> Result<&Value, String> {
    list["assemblies"]
        .as_array()
        .and_then(|v| {
            v.iter()
                .find(|m| m["id"] == id && m["version"]["assembly"] == id)
        })
        .ok_or_else(missing)
}

fn position(socket: &Socket, body: &Value) -> Result<Vec3, String> {
    if socket.version != body["version"] {
        return Err("Socket was replaced: bind the current revision".into());
    }
    let pose = &body["pose"];
    let p: [f32; 3] = serde_json::from_value(pose["position"].clone()).map_err(|_| missing())?;
    let q: [f32; 4] = serde_json::from_value(pose["rotation"].clone()).map_err(|_| missing())?;
    let rotation = Quat::from_array(q);
    if !rotation.is_normalized() {
        return Err(missing());
    }
    let at = Vec3::from_array(p) + rotation * socket.anchor;
    at.is_finite().then_some(at).ok_or_else(missing)
}

impl<F: FnMut(&str, Value) -> Result<Value, String>> Assemblies<F> {
    pub fn carve(
        &mut self,
        cell: [i32; 3],
        from: [u8; 3],
        to: [u8; 3],
        revision: u64,
    ) -> Result<Subcells, String> {
        if (0..3).any(|i| from[i] >= to[i] || to[i] > 8) {
            return Err("Invalid cut: choose a non-empty box within one 8 by 8 by 8 cell".into());
        }
        let [x, y, z] = cell;
        // The native op treats zero as unguarded. Verify the uncarved cell first.
        let prior = (self.0)("contents", json!({"x":x,"y":y,"z":z}))?;
        if prior["revision"] != revision || (revision == 0 && prior["carved"] != false) {
            return Err("Stale subcell selection: reload the host mask".into());
        }
        let result = (self.0)(
            "carve",
            json!({"x":x,"y":y,"z":z,"revision":revision,
            "x0":from[0],"y0":from[1],"z0":from[2],"x1":to[0],"y1":to[1],"z1":to[2]}),
        )?;
        let current = (self.0)("contents", json!({"x":x,"y":y,"z":z}))?;
        if result["revision"] != current["revision"] {
            return Err(missing());
        }
        Subcells::from_contents(&current)
    }

    pub fn bind(&mut self, id: u64, frame: Frame) -> Result<Socket, String> {
        let list = (self.0)("assemblies", json!({}))?;
        let prior = member(&list, id)?;
        let [x, y, z] = frame.bearing;
        let [px, py, pz] = frame.point;
        let [ax, ay, az] = frame.axis;
        if !frame
            .point
            .iter()
            .chain(frame.axis.iter())
            .all(|v| v.is_finite())
            || frame.axis == [0.; 3]
        {
            return Err("Invalid socket: choose a finite point and a nonzero axis".into());
        }
        let result = (self.0)(
            "assembly_socket",
            json!({"id":id,"expected":prior["version"],"expected_pose":prior["pose"],
            "name":frame.name,"x":x,"y":y,"z":z,"px":px,"py":py,"pz":pz,"ax":ax,"ay":ay,"az":az}),
        )?;
        if result["socket"] != frame.name || result["version"]["assembly"] != id {
            return Err(missing());
        }
        let anchor = serde_json::from_value(result["anchor"].clone()).map_err(|_| missing())?;
        Ok(Socket {
            member: id,
            name: frame.name,
            anchor: Vec3::from_array(anchor),
            version: result["version"].clone(),
        })
    }

    fn joints(&mut self) -> Result<Vec<Value>, String> {
        (self.0)("assembly_joints", json!({}))?["joints"]
            .as_array()
            .cloned()
            .ok_or_else(missing)
    }

    /// A fixed constraint request at coincident frames. Check solved_tick before crediting a carry.
    pub fn attach(&mut self, name: &str, grip: &Socket, item: &Socket) -> Result<Custody, String> {
        if grip.member == item.member
            || name.trim().is_empty()
            || self.joints()?.iter().any(|j| {
                j["name"] == name
                    || [("a", "socket_a"), ("b", "socket_b")]
                        .into_iter()
                        .any(|(k, s)| {
                            j[k] == item.member || j[k] == grip.member && j[s] == grip.name
                        })
            })
        {
            return Err("Joint or item already in use: release it before attaching again".into());
        }
        let list = (self.0)("assemblies", json!({}))?;
        let a = member(&list, grip.member)?;
        let b = member(&list, item.member)?;
        if position(grip, a)?.distance(position(item, b)?) > 1e-4 {
            return Err("Socket gap: bring the grip and item into contact".into());
        }
        let result = (self.0)(
            "assembly_join",
            json!({"name":name,"kind":"fixed","a":grip.member,"b":item.member,
            "socket_a":grip.name,"socket_b":item.name,"expected":{"a":grip.version,"b":item.version},
            "expected_pose":{"a":a["pose"],"b":b["pose"]}}),
        )?;
        let id = result["id"].as_u64().ok_or_else(missing)?;
        let receipt = Custody {
            id,
            name: name.into(),
            grip: grip.name.clone(),
            item: item.name.clone(),
            version: result["version"].clone(),
        };
        self.verify(&receipt)?;
        Ok(receipt)
    }

    fn verify(&mut self, c: &Custody) -> Result<(), String> {
        let joints = self.joints()?;
        let valid = joints.iter().any(|j| {
            j["id"] == c.id
                && j["version"] == c.version
                && j["enabled"] == true
                && j["name"] == c.name
                && j["kind"] == "fixed"
                && j["socket_a"] == c.grip
                && j["socket_b"] == c.item
        });
        let item = &c.version["b"]["assembly"];
        if !valid
            || !item.is_u64()
            || joints
                .iter()
                .filter(|j| &j["a"] == item || &j["b"] == item)
                .count()
                != 1
        {
            return Err("Stale or ambiguous custody: reconcile the current provider joints".into());
        }
        Ok(())
    }

    pub fn solved_tick(&mut self, c: &Custody) -> Result<Option<u64>, String> {
        self.verify(c)?;
        let state = (self.0)("assembly_joint_state", json!({"name":c.name,"end":"b"}))?;
        Ok(state["value"]["tick"]
            .as_u64()
            .filter(|&v| v > 0 && state["value"]["ready"] == true))
    }
    pub fn release(&mut self, c: &Custody) -> Result<(), String> {
        self.verify(c)?;
        (self.0)(
            "assembly_joint_remove",
            json!({"id":c.id,"expected":c.version}),
        )?;
        if self.joints()?.iter().any(|j| j["id"] == c.id) {
            return Err(missing());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_solid_run_does_not_supply_a_host_mask() {
        assert!(Subcells::from_contents(&json!({"carved":false,"filled":1})).is_err());
        let mut layers = vec!["0000000000000000"; 8];
        layers[5] = "0000000000000200";
        let cell = Subcells::from_contents(
            &json!({"block":"stone","revision":5,"host":layers,"carved":true}),
        )
        .unwrap();
        assert_eq!(cell.count(), 1);
        assert!(cell.occupied([1, 1, 5]));
        assert!(!cell.occupied([5, 1, 1]));
        assert!(!cell.occupied([1, 1, 8]));
    }
}
