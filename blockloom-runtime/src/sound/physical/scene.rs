//! Optional, presentation-only geometry. Never read or rewrite a scene through this file.
use super::*;
use blockloom_core::{
    acoustics::{MAX_OBSTACLES, MAX_REFLECTORS, Material, Obstacle},
    assets,
    physics::doorway3::Frame3,
};
use serde::Deserialize;
use std::{collections::BTreeMap, io::Read, path::Path};

const MAX_BYTES: u64 = 65536;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    scene: String,
    sounds: BTreeMap<String, Mode>,
    materials: BTreeMap<String, Material>,
    surfaces: Vec<Surface>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Surface {
    actor: Option<String>,
    member: Option<Member>,
    #[serde(default)]
    offset: [f32; 3],
    half: [f32; 3],
    material: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    plugin: String,
    name: String,
    incarnation: u64,
    shape_revision: u64,
}

enum Owner {
    Actor(String),
    Member(Member),
}

pub(super) struct Scene {
    id: String,
    sounds: BTreeMap<String, Mode>,
    local: Vec<(Owner, Obstacle)>,
    previous: Vec<(Entity, u64)>,
    obstacles: Vec<Obstacle>,
    pub(super) epoch: u64,
    revision: u64,
    covered: bool,
}

fn read(root: &Path) -> Result<Option<Vec<u8>>, String> {
    if root.as_os_str().is_empty() {
        return Ok(None);
    }
    let mut path = root.to_owned();
    for part in ["assets", "acoustics.json"] {
        path.push(part);
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Ok(m)
                if !m.is_symlink()
                    && (if part == "assets" {
                        m.is_dir()
                    } else {
                        m.is_file() && m.len() <= MAX_BYTES
                    }) => {}
            _ => return Err("use a regular file of at most 64 KiB without links".into()),
        }
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    Ok(Some(bytes))
}

impl Scene {
    pub(in crate::sound) fn load(engine: &Engine) -> Option<Self> {
        let root = engine.project_dir.as_deref()?;
        if !engine.project.world.mode.is_3d() || !engine.running {
            return None;
        }
        match read(root).and_then(|bytes| bytes.map(|bytes| Self::parse(&bytes)).transpose()) {
            Ok(Some(scene)) if scene.id == engine.project.active_scene().id => Some(scene),
            Ok(_) => None,
            Err(e) => {
                tracing::warn!("Cannot use assets/acoustics.json: {e}. Using ordinary playback");
                None
            }
        }
    }

    pub(super) fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_BYTES {
            return Err("limit the profile to 64 KiB".into());
        }
        let file: File = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let valid = |s: &str| !s.is_empty() && s.len() <= 512;
        if file.version != 1
            || !valid(&file.scene)
            || file.sounds.is_empty()
            || file.sounds.len() > 128
            || !file
                .sounds
                .keys()
                .all(|p| valid(p) && assets::is_audio_asset(p) && p.ends_with(".wav"))
        {
            return Err("use version 1, a scene ID and 1 to 128 WAV paths under assets/".into());
        }
        if file.surfaces.len() > MAX_OBSTACLES
            || file
                .surfaces
                .iter()
                .filter(|s| s.material.is_some())
                .count()
                > MAX_REFLECTORS
            || file.materials.len() > MAX_OBSTACLES
            || !file
                .materials
                .iter()
                .all(|(n, m)| valid(n) && m.validate().is_ok())
        {
            return Err(
                "use up to 32 boxes, 8 reflectors and 32 materials with absorption between 0 and 1"
                    .into(),
            );
        }
        let mut local = Vec::new();
        for (index, surface) in file.surfaces.into_iter().enumerate() {
            let owner = match (surface.actor, surface.member) {
                (Some(id), None) if valid(&id) => Owner::Actor(id),
                (None, Some(m)) if valid(&m.plugin) && valid(&m.name) && m.incarnation > 0 => {
                    Owner::Member(m)
                }
                _ => {
                    return Err("supply one actor ID or versioned moving member per surface".into());
                }
            };
            let material = surface
                .material
                .map(|n| {
                    file.materials
                        .get(&n)
                        .copied()
                        .ok_or_else(|| format!("define material {n}"))
                })
                .transpose()?;
            let obstacle = Obstacle {
                id: index as u64 + 1,
                center: surface.offset.into(),
                rotation: acoustics::Quat::IDENTITY,
                half: surface.half.into(),
                material,
            };
            obstacle
                .validate()
                .map_err(|_| "check box offsets and positive half extents")?;
            local.push((owner, obstacle));
        }
        Ok(Self {
            id: file.scene,
            sounds: file.sounds,
            local,
            previous: vec![],
            obstacles: vec![],
            epoch: 1,
            revision: 0,
            covered: false,
        })
    }

    pub(super) fn mode(&self, path: &str) -> Option<Mode> {
        self.sounds.get(path).copied()
    }

    pub(super) fn snapshot(&self) -> Snapshot<'_> {
        Snapshot {
            revision: self.revision,
            covered: self.covered,
            obstacles: &self.obstacles,
        }
    }
    pub(super) fn refresh(
        &mut self,
        engine: &Engine,
        transforms: &Query<&Transform, Without<VoiceTag>>,
        env: &Environment,
    ) {
        let supported = engine.running
            && !engine.rebuild
            && self.id == engine.project.active_scene().id
            && engine.project.world.mode.is_3d()
            && env.level.as_ref().is_some_and(|level| {
                !level
                    .rooms
                    .values()
                    .any(|room| !room.doorway_3d.to.is_empty())
            });
        self.update(supported, |owner| match owner {
            Owner::Actor(id) => {
                let entity = *engine.entities.get(id)?;
                Some((entity, 0, *transforms.get(entity).ok()?))
            }
            Owner::Member(m) => {
                #[cfg(feature = "plugins")]
                if engine.authority {
                    return crate::mesh_installation::acoustic_pose(
                        env.meshes.as_deref()?,
                        &(m.plugin.clone(), m.name.clone()),
                        m.incarnation,
                        m.shape_revision,
                    );
                }
                let _ = m;
                None
            }
        })
    }

    // Resolve every owner again, including blockers that missed the last ray.
    fn update(
        &mut self,
        supported: bool,
        mut lookup: impl FnMut(&Owner) -> Option<(Entity, u64, Transform)>,
    ) {
        // Reopening the same scene must not reuse a prior snapshot's identity.
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.revision = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut reset = false;
        let mut complete = supported;
        if supported {
            for (i, (owner, local)) in self.local.iter().enumerate() {
                let Some((entity, generation, pose)) = lookup(owner) else {
                    complete = false;
                    break;
                };
                if !pose.rotation.is_normalized()
                    || !pose.scale.is_finite()
                    || pose.scale.min_element() <= 0.
                {
                    complete = false;
                    break;
                }
                let scale = acoustics::Vec3::from_array(pose.scale.to_array());
                let resized = Obstacle {
                    center: local.center * scale,
                    half: local.half * scale,
                    ..*local
                };
                let Ok(placed) = resized.in_frame(Frame3 {
                    translation: pose.translation.to_array().into(),
                    rotation: acoustics::Mat3::from_quat(acoustics::Quat::from_array(
                        pose.rotation.to_array(),
                    )),
                }) else {
                    complete = false;
                    break;
                };
                let identity = (entity, generation);
                if let Some(old) = self.obstacles.get_mut(i) {
                    reset |= self.previous[i] != identity
                        || old.half != placed.half
                        || old.center.distance_squared(placed.center) > 1.0
                        || old.rotation.dot(placed.rotation).abs() < 0.96;
                    *old = placed;
                    self.previous[i] = identity;
                } else {
                    self.obstacles.push(placed);
                    self.previous.push(identity);
                }
            }
        }
        if reset || complete != self.covered {
            self.epoch = self.epoch.wrapping_add(1);
            tracing::debug!(target:"blockloom::acoustics", covered=complete,epoch=self.epoch,"acoustic geometry");
        }
        self.covered = complete;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn profile() -> serde_json::Value {
        json!({"version":1,"scene":"depot","sounds":{"assets/a.wav":"Full"},
            "materials":{"wood":{"absorption":[0.3,0.4,0.5]}},
            "surfaces":[{"actor":"shutter","half":[0.2,1.0,1.0],"material":"wood"}]})
    }

    #[test]
    fn incomplete_profiles_are_never_an_empty_room() {
        let mut value = profile();
        for (path, bad) in [
            ("/version", json!(2)),
            ("/materials/wood/absorption/1", json!(1.01)),
            ("/surfaces/0/material", json!("lost")),
            ("/surfaces/0/actor", json!("")),
            ("/surfaces/0/half/2", json!(0)),
            ("/sounds", json!({"../a.wav":"Full"})),
            ("/sounds", json!({"assets/a.wav":"Required"})),
            (
                "/surfaces",
                serde_json::Value::Array(vec![profile()["surfaces"][0].clone(); 9]),
            ),
        ] {
            let mut invalid = value.clone();
            *invalid.pointer_mut(path).unwrap() = bad;
            assert!(
                Scene::parse(&serde_json::to_vec(&invalid).unwrap()).is_err(),
                "{path}"
            );
        }
        value["required"] = json!(true);
        assert!(Scene::parse(&serde_json::to_vec(&value).unwrap()).is_err());
    }

    #[test]
    fn moving_actor_and_members_reset_history_on_coverage_and_owner_changes() {
        let mut scene = Scene::parse(&serde_json::to_vec(&profile()).unwrap()).unwrap();
        let resolve = |s: &Scene| {
            acoustics::solve(
                s.snapshot(),
                acoustics::Vec3::NEG_X,
                acoustics::Vec3::X,
                Mode::Full,
            )
        };
        let owner = |x, generation, z| {
            Some((
                Entity::from_raw_u32(x).unwrap(),
                generation,
                Transform::from_xyz(0., 0., z),
            ))
        };
        scene.update(true, |_| owner(2, 1, 0.));
        let closed = resolve(&scene).unwrap();
        assert!(closed.direct.is_none());
        scene.update(true, |_| owner(2, 1, 1.2));
        assert!(resolve(&scene).unwrap().direct.is_some());
        assert!(!closed.is_current(scene.snapshot(), closed.source, closed.listener, Mode::Full));
        let epoch = scene.epoch;
        scene.update(true, |_| owner(2, 1, 1.25));
        assert_eq!(scene.epoch, epoch);
        scene.update(true, |_| owner(2, 2, 1.25));
        assert_ne!(scene.epoch, epoch);
        let epoch = scene.epoch;
        scene.update(true, |_| owner(3, 2, 1.25));
        assert_ne!(scene.epoch, epoch);
        scene.update(true, |_| None);
        assert_eq!(resolve(&scene), Err(acoustics::Unavailable::Incomplete));
        scene.update(false, |_| owner(3, 2, 1.25));
        assert!(resolve(&scene).is_err());
        scene.update(true, |_| owner(3, 2, 1.25));
        assert!(resolve(&scene).unwrap().direct.is_some());
    }

    #[cfg(feature = "plugins")]
    #[test]
    fn installed_deck_turns_an_offset_reflector_into_a_blocker() {
        use crate::plugin_meshes::tests::{deck, push};
        use crate::plugins::MeshOp;
        use bevy::ecs::system::RunSystemOnce;
        use blockloom_core::scene::Mode::ThreeD;
        use blockloom_plugin_api::mesh::MeshPose;

        let (_, rx) = std::sync::mpsc::channel();
        let mut app = crate::simulation::headless(Engine::new(rx, ThreeD), ThreeD, false);
        app.init_resource::<Assets<StandardMaterial>>()
            .init_resource::<crate::tiles::Level>()
            .add_systems(Update, crate::plugin_meshes::sync);
        app.update();
        crate::mesh_installation::begin();
        let solve = |app: &mut App, revision: u64| {
            app.world_mut().run_system_once(
                move |env: Environment, engine: NonSend<Engine>,
                      transforms: Query<&Transform, Without<VoiceTag>>| {
                    let mut file = profile();
                    file["scene"] = json!(engine.project.active_scene().id);
                    file["surfaces"][0] = json!({
                        "member":{"plugin":"p","name":"deck","incarnation":7,"shape_revision":revision},
                        "offset":[0.,0.,1.], "half":[0.2,2.,0.6], "material":"wood"
                    });
                    let mut scene = Scene::parse(&serde_json::to_vec(&file).unwrap()).unwrap();
                    scene.refresh(&engine, &transforms, &env);
                    acoustics::solve(scene.snapshot(), acoustics::Vec3::NEG_X, acoustics::Vec3::X * 3., Mode::Full)
                },
            ).unwrap()
        };
        let unknown = Err(acoustics::Unavailable::Incomplete);
        push(&mut app, vec![deck(1)]);
        assert_eq!(solve(&mut app, 1), unknown);
        app.update();
        let open = solve(&mut app, 1).unwrap();
        assert!(open.direct.is_some());
        assert_eq!(open.reflected.len(), 1);
        let contact = open.reflected[0].bounces[0].unwrap().point;
        assert!(contact.abs_diff_eq([1., 0., 0.4].into(), 1e-5));
        app.world_mut().non_send_mut::<Engine>().authority = false;
        assert_eq!(solve(&mut app, 1), unknown);
        app.world_mut().non_send_mut::<Engine>().authority = true;
        push(
            &mut app,
            vec![MeshOp::Pose {
                plugin: "p".into(),
                pose: MeshPose {
                    name: "deck".into(),
                    position: [1., 0., 0.],
                    rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2).to_array(),
                    velocity: [0.; 3],
                    angular_velocity: [0.; 3],
                },
            }],
        );
        app.update();
        let closed = solve(&mut app, 1).unwrap();
        assert!(closed.direct.is_none() && closed.reflected.is_empty());
        push(&mut app, vec![deck(2)]);
        assert_eq!(solve(&mut app, 1), unknown);
        assert_eq!(solve(&mut app, 2), unknown);
        app.update();
        assert_eq!(solve(&mut app, 1), unknown);
        assert!(solve(&mut app, 2).is_ok());
    }
}
