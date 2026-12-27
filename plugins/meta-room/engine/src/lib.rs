//! Local mixed reality pointers. A game must start one before the plugin touches the room.

use blockloom_engine::prelude::*;
use blockloom_plugin_sdk::{Error, Host, Plugin, Value, json};
use std::sync::{Mutex, MutexGuard};

#[cfg(any(windows, target_os = "linux", target_os = "android"))]
mod native;

const ID: &str = "com.blockworked.meta-room";
pub struct MetaRoom;

impl BlockloomModule for MetaRoom {
    fn name(&self) -> &'static str {
        ID
    }

    #[cfg(any(windows, target_os = "linux", target_os = "android"))]
    fn openxr_extensions(&self, world: &World) -> blockloom_engine::xr::openxr::ExtensionSet {
        let mut exts = blockloom_engine::xr::openxr::ExtensionSet::default();
        if !world.contains_resource::<blockloom_engine::xr::RoomSurfacesEnabled>() {
            return exts;
        }
        exts.ext_future = true;
        exts.meta_environment_raycast = true;
        exts.fb_spatial_entity = true;
        exts.fb_scene = true;
        exts.meta_spatial_entity_discovery = true;
        exts
    }

    fn build(&self, app: &mut App) {
        self.link();
        #[cfg(any(windows, target_os = "linux", target_os = "android"))]
        native::register(app);
        let _ = app;
    }

    fn link(&self) {
        blockloom_engine::link_plugin(ID, plugin_entry);
    }
}

blockloom_engine::export_module!(MetaRoom);
blockloom_plugin_sdk::linked_plugin!(Blocks, plugin_entry);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Head,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Request {
    source: Source,
    reach: f32,
    layout: bool,
}

#[derive(Clone, Debug)]
struct Hit {
    point: Vec3,
    normal: Vec3,
    distance: f32,
    label: String,
}

impl Hit {
    #[cfg(any(test, windows, target_os = "linux", target_os = "android"))]
    fn world(mut self, root: Transform) -> Option<Self> {
        self.point = root.transform_point(self.point);
        self.normal = (root.rotation * self.normal).try_normalize()?;
        (self.point.is_finite() && self.distance.is_finite() && self.distance >= 0.0)
            .then_some(self)
    }

    fn read(&self, field: &str) -> f32 {
        match field {
            "x" => self.point.x,
            "y" => self.point.y,
            "z" => self.point.z,
            "normal x" => self.normal.x,
            "normal y" => self.normal.y,
            "normal z" => self.normal.z,
            "distance" => self.distance,
            _ => 0.0,
        }
    }
}

// The SDK calls and the XR schedule share one local player per runtime process.
struct Pointer {
    request: Option<Request>,
    status: &'static str,
    hit: Option<Hit>,
    generation: u64,
}

static POINTER: Mutex<Pointer> = Mutex::new(Pointer {
    request: None,
    status: "off",
    hit: None,
    generation: 0,
});

fn pointer() -> MutexGuard<'static, Pointer> {
    POINTER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Pointer {
    fn set(&mut self, request: Option<Request>) {
        self.generation = self.generation.wrapping_add(1);
        self.status = if request.is_some() {
            "unavailable"
        } else {
            "off"
        };
        self.request = request;
        self.hit = None;
    }

    fn call(&mut self, op: &str, args: &Value) -> Result<Value, Error> {
        match op {
            "start" => {
                let source = match args["source"].as_str() {
                    Some("head") => Source::Head,
                    Some("left hand") => Source::Left,
                    Some("right hand") => Source::Right,
                    _ => {
                        return Err(Error::bad_argument(
                            "Unknown pointer: choose a hand or the head",
                        ));
                    }
                };
                let layout = match args["geometry"].as_str() {
                    Some("room layout") => true,
                    Some("live depth") => false,
                    _ => {
                        return Err(Error::bad_argument(
                            "Unknown room source: choose live depth or room layout",
                        ));
                    }
                };
                let reach = args["reach"]
                    .as_f64()
                    .filter(|r| (0.1..=10.0).contains(r))
                    .ok_or_else(|| Error::bad_argument("Invalid reach: use 0.1 to 10 metres"))?
                    as f32;
                let request = Request {
                    source,
                    reach,
                    layout,
                };
                if self.request != Some(request) {
                    self.set(Some(request));
                }
            }
            "stop" | "world.start" | "world.stop" => self.set(None),
            "status" => return Ok(json!({"value": self.status})),
            "hit" => return Ok(json!({"value": self.hit.is_some()})),
            "read" => {
                let field = args["field"].as_str().unwrap_or_default();
                return Ok(json!({"value": self.hit.as_ref().map_or(0.0, |h| h.read(field))}));
            }
            "label" => {
                return Ok(json!({"value": self.hit.as_ref().map_or("", |h| h.label.as_str())}));
            }
            _ => return Err(Error::unsupported(op)),
        }
        Ok(Value::Null)
    }
}

struct Blocks;

impl Plugin for Blocks {
    fn start(_: &Host) -> Result<Self, Error> {
        Ok(Self)
    }

    fn call_json(&mut self, _: &Host, op: &str, args: Value) -> Result<Value, Error> {
        pointer().call(op, &args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(windows, target_os = "linux", target_os = "android"))]
    #[test]
    fn installing_the_plugin_alone_requests_no_room_extensions() {
        let exts = MetaRoom.openxr_extensions(&World::new());
        assert!(!exts.ext_future);
        assert!(!exts.meta_environment_raycast);
        assert!(!exts.meta_spatial_entity_discovery);
        assert!(!exts.fb_spatial_entity);
        assert!(!exts.fb_scene);
    }

    #[test]
    fn room_blocks_match_the_packaged_engine() {
        use blockloom_engine::plugin_api::{manifest::PluginManifest, schema::Contributions};
        let manifest = PluginManifest::from_json(include_str!("../../plugin.json")).unwrap();
        assert_eq!(manifest.id, MetaRoom.name());
        let schema: Contributions =
            blockloom_plugin_sdk::serde_json::from_str(include_str!("../../schemas/room.json"))
                .unwrap();
        schema.check_definition().unwrap();
        assert_eq!(schema.blocks.len(), 6);
        assert_eq!(schema.commands.len(), 6);
    }

    #[test]
    fn live_readings_are_local_and_a_stopped_game_forgets_them() {
        let mut pointer = Pointer {
            request: None,
            status: "off",
            hit: None,
            generation: 0,
        };
        let start = json!({"source": "right hand", "reach": 2, "geometry": "live depth"});
        pointer.call("start", &start).unwrap();
        pointer.call("start", &start).unwrap();
        assert_eq!(pointer.generation, 1);
        assert!(
            pointer
                .call(
                    "start",
                    &json!({"source":"head", "reach": 100, "geometry":"live depth"})
                )
                .is_err()
        );
        pointer.hit = Hit {
            point: Vec3::NEG_Z,
            normal: Vec3::Z,
            distance: 1.0,
            label: "wall".into(),
        }
        .world(
            Transform::from_xyz(3.0, 0.0, 0.0)
                .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)),
        );
        let hit = pointer.hit.as_ref().unwrap();
        assert!((hit.read("x") - 2.0).abs() < 0.0001);
        assert!((hit.read("normal x") - 1.0).abs() < 0.0001);
        assert_eq!(
            pointer.call("label", &Value::Null).unwrap()["value"],
            "wall"
        );
        pointer.call("world.stop", &Value::Null).unwrap();
        assert_eq!(pointer.call("hit", &Value::Null).unwrap()["value"], false);
        assert_eq!(pointer.call("label", &Value::Null).unwrap()["value"], "");
        assert_eq!(
            pointer.call("read", &json!({"field":"x"})).unwrap()["value"],
            0.0
        );
    }
}
