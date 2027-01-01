use super::super::appearance::{Edition, Side};
use super::{loft::Form, sweep::Shape, *};
use crate::{
    physics::{ColliderGeometry, ColliderShape},
    project::Project,
    scene::Visual,
};
use sha2::{Digest, Sha256};
use std::{collections::btree_map::Entry, fs, path::Path};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Metrics {
    pub slots: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub primitives: usize,
    pub texture_bytes: usize,
    pub file_bytes: usize,
    pub filled_cells: usize,
}

pub struct Baked {
    pub project: Project,
    pub assets: BTreeMap<String, Vec<u8>>,
    pub edition: Edition,
    pub metrics: Metrics,
    /// Local cell address sets for import and provider checks.
    pub cells: BTreeMap<String, Vec<[i16; 3]>>,
}

fn name(bytes: &[u8], ext: &str) -> String {
    format!("assets/creatures/{:x}.{ext}", Sha256::digest(bytes))
}
fn file_error(err: std::io::Error) -> String {
    format!("Cannot read or write creature assets ({err}): check the project folder")
}
pub fn load(dir: &Path) -> Result<Book, String> {
    serde_json::from_slice(&fs::read(dir.join("surfaces.json")).map_err(file_error)?)
        .map_err(|e| format!("Invalid surface data ({e}): restore surfaces.json"))
}

impl Baked {
    /// Only write inside a fresh, private stage.
    pub fn write(&self, book: &Book, stage: &Path) -> Result<(), String> {
        self.edition.write(stage, book)?;
        let dir = stage.join("assets/creatures");
        fs::create_dir_all(&dir).map_err(file_error)?;
        for (path, bytes) in &self.assets {
            let ext = if path.ends_with(".glb") { "glb" } else { "png" };
            if name(bytes, ext) != *path {
                return Err("Changed asset bytes: bake again".into());
            }
            fs::write(stage.join(path), bytes).map_err(file_error)?;
        }
        fs::write(
            stage.join("surfaces.json"),
            serde_json::to_vec_pretty(book).map_err(|e| e.to_string())?,
        )
        .map_err(file_error)?;
        Ok(())
    }
}

impl Book {
    pub fn keys(&self) -> BTreeSet<String> {
        self.parts
            .iter()
            .flat_map(|(part, s)| std::iter::once(part).chain(&s.mate))
            .cloned()
            .collect()
    }

    /// Rebuild visuals and matching collision only. The existing actor owns every track.
    pub fn bake(&self, source: &Project, rig: &Rig) -> Result<Baked, String> {
        self.validate(rig)?;
        self.check_panels(source, rig)?;
        let flat = self.profile == Profile::Planar;
        let mut project = source.clone();
        let mut metrics = Metrics::default();
        let mut shapes = BTreeMap::new();
        let mut assets = BTreeMap::new();
        let mut grids = BTreeMap::new();
        let mut bounds = BTreeMap::new();
        let mut rights = BTreeMap::new();
        for (slot, s) in &self.parts {
            for key in std::iter::once(slot).chain(&s.mate) {
                let role = &rig.roles[key];
                let actor = project
                    .actor_mut(&role.actor)
                    .ok_or_else(|| format!("Missing {key}: restore its actor"))?;
                let form = Form::new(s, key != slot).map_err(|e| format!("{key} {e}"))?;
                form.connected(flat).map_err(|e| format!("{key} {e}"))?;
                let mut min = form.min;
                let mut max = form.max;
                let mut cells = vec![];
                let (visual, solid, rotation, path, data, texture) = if flat {
                    let d = form.draw(Proof::Paint, 1024, true)?;
                    let path = name(&d.data, "png");
                    if d.hull.len() < 3 {
                        return Err(format!("Empty {key}: widen the section"));
                    }
                    (
                        Visual::Image {
                            path: path.clone(),
                            size: d.size,
                        },
                        ColliderShape::Polygon { points: d.hull },
                        [0.; 3],
                        path,
                        d.data,
                        (d.width * d.height * 4) as usize,
                    )
                } else {
                    let grid = self.profile == Profile::Cubic;
                    let m = if grid { form.grid()? } else { form.sculpt()? };
                    let (vertices, triangles) = m.counts();
                    metrics.vertices += vertices;
                    metrics.triangles += triangles;
                    metrics.primitives += m.regions();
                    metrics.filled_cells += m.cells.len();
                    let mm = |p: Vec3| p.to_array().map(|x| (x * 10.).round() as i32);
                    let low = m.points().fold(Vec3::splat(f32::INFINITY), Vec3::min);
                    let high = m.points().fold(Vec3::splat(f32::NEG_INFINITY), Vec3::max);
                    bounds.insert(key.clone(), [mm(low), mm(high)]);
                    let model = |path: &str| Visual::Model {
                        path: path.into(),
                        scale: [1.; 3],
                        tint: "#ffffff".into(),
                        animation: String::new(),
                    };
                    if s.right {
                        // Only a picture. The body that wears it brings the solid.
                        let data = m.mirrored().glb(s)?;
                        let path = name(&data, "glb");
                        metrics.vertices += vertices;
                        metrics.triangles += triangles;
                        let ([x0, y0, z0], [x1, y1, z1]) = (mm(low), mm(high));
                        rights.insert(
                            key.clone(),
                            Side {
                                mm: [[-x1, y0, z0], [-x0, y1, z1]],
                                visual: model(&path),
                            },
                        );
                        if let Entry::Vacant(file) = assets.entry(path) {
                            metrics.file_bytes += data.len();
                            metrics.texture_bytes += (m.atlas.as_ref())
                                .map_or(0, |img| (img.width() * img.height() * 4) as usize);
                            file.insert(data);
                        }
                    }
                    let data = m.glb(s)?;
                    let path = name(&data, "glb");
                    let texture = m
                        .atlas
                        .as_ref()
                        .map_or(0, |img| (img.width() * img.height() * 4) as usize);
                    if grid {
                        min = low;
                        max = high;
                        cells = m.cells;
                        grids.insert(key.clone(), cells.clone());
                    }
                    (
                        model(&path),
                        ColliderShape::TriangleMesh { mesh: path.clone() },
                        [0., 180., 0.],
                        path,
                        data,
                        texture,
                    )
                };
                if let Entry::Vacant(file) = assets.entry(path) {
                    metrics.texture_bytes += texture;
                    metrics.file_bytes += data.len();
                    file.insert(data);
                }
                metrics.slots += 1;
                if metrics.file_bytes > 64 * 1024 * 1024
                    || metrics.triangles > 750_000
                    || metrics.texture_bytes > 96 * 1024 * 1024
                {
                    return Err("Surface budget exceeded: reduce layers or texture area".into());
                }
                let id = actor
                    .components
                    .colliders()
                    .next()
                    .ok_or_else(|| format!("Missing solid on {key}: restore its collider"))?
                    .id
                    .clone();
                let c = actor.components.collider_mut(&id).unwrap();
                c.geometry = ColliderGeometry::Shape { shape: solid };
                c.rotation = rotation;
                c.center = [0.; 3];
                actor.components.set_visual(visual);
                let shape = Shape::new(form, min, max, cells, actor, flat)?;
                shapes.insert(key.clone(), shape);
            }
        }
        sweep::validate(self, &project, rig, &shapes)?;
        add_sensors(self, &mut project, rig)?;
        rig.verify_surfaces(&project, &[], &self.keys())?;
        let edition = Edition::make(&project, rig, self, bounds, rights)?;
        Ok(Baked {
            edition,
            project,
            metrics,
            cells: grids,
            assets,
        })
    }
}

pub(in crate::creature_kit) fn binding(a: &crate::project::Actor, profile: Profile) -> bool {
    let Some(c) = a.components.colliders().next() else {
        return false;
    };
    if c.center != [0.; 3] || !a.visible() {
        return false;
    }
    let ColliderGeometry::Shape { shape } = &c.geometry else {
        return false;
    };
    match (profile, a.visual(), shape) {
        (Profile::Planar, Some(Visual::Image { path, .. }), ColliderShape::Polygon { points }) => {
            c.rotation == [0.; 3] && path.starts_with("assets/creatures/") && points.len() >= 3
        }
        (_, Some(Visual::Model { path, scale, .. }), ColliderShape::TriangleMesh { mesh }) => {
            profile != Profile::Planar
                && path == mesh
                && path.starts_with("assets/creatures/")
                && *scale == [1.; 3]
                && c.rotation == [0., 180., 0.]
        }
        _ => false,
    }
}

/// Verify the accepted bytes directly. Reimport and Play do not run the brush or links again.
pub fn verify(dir: &Path, game: &Project, rig: &Rig, book: &Book) -> Result<(), String> {
    book.validate(rig)?;
    let keys = book.keys();
    rig.verify_surfaces(game, &[], &keys)?;
    for pad in &book.contacts {
        if !rig
            .roles
            .get(&pad.target)
            .and_then(|r| game.actor(&r.actor))
            .is_some_and(grip_sensor)
        {
            return Err(format!(
                "Lost grip sensor on {}: restore the matching solid and trigger",
                pad.target
            ));
        }
    }
    if dir.join("looks.json").try_exists().map_err(file_error)? {
        return Edition::current(dir)?.check(game, rig, book);
    }
    for key in keys {
        let missing = || format!("Missing or changed {key}: restore the reviewed surface file");
        let a = game.actor(&rig.roles[&key].actor).ok_or_else(missing)?;
        let (file, ext) = match a.visual() {
            Some(Visual::Image { path, .. }) => (path, "png"),
            Some(Visual::Model { path, .. }) => (path, "glb"),
            _ => return Err(missing()),
        };
        let suffix = file.strip_prefix("assets/creatures/").ok_or_else(missing)?;
        if suffix.len() != 68 || suffix.contains(['/', '\\']) {
            return Err(missing());
        }
        let bytes = fs::read(dir.join(file)).map_err(file_error)?;
        if name(&bytes, ext) != *file {
            return Err(missing());
        }
    }
    Ok(())
}

// Kinematic pairs report overlap through a trigger. Retain the unmodified solid alongside it.
fn grip_shape(actor: &crate::project::Actor) -> Option<ColliderShape> {
    match actor.visual()? {
        Visual::Rect { size, .. } => Some(ColliderShape::Rect {
            size: size.map(|x| x + 0.4),
        }),
        Visual::Cuboid { size, .. } => Some(ColliderShape::Box {
            size: size.map(|x| x + 0.004),
        }),
        _ => None,
    }
}

pub(in crate::creature_kit) fn grip_sensor(a: &crate::project::Actor) -> bool {
    let Some(target) = grip_shape(a) else {
        return false;
    };
    let mut colliders = a.components.colliders();
    let Some(solid) = colliders.next() else {
        return false;
    };
    let Some(sensor) = colliders.next() else {
        return false;
    };
    colliders.next().is_none()
        && solid.enabled
        && !solid.trigger
        && matches!(solid.geometry, ColliderGeometry::FromLook)
        && solid.center == [0.; 3]
        && solid.rotation == [0.; 3]
        && sensor.enabled
        && sensor.trigger
        && sensor.center == [0.; 3]
        && sensor.rotation == [0.; 3]
        && sensor.geometry == ColliderGeometry::Shape { shape: target }
}

fn add_sensors(book: &Book, project: &mut Project, rig: &Rig) -> Result<(), String> {
    let library = project.physics.materials.clone();
    for pad in &book.contacts {
        let id = &rig.roles[&pad.target].actor;
        let a = project.actor(id).ok_or("Missing grip: restore its cargo")?;
        if !grip_sensor(a) {
            if a.components.colliders().count() != 1 {
                return Err(format!(
                    "{} has an unexpected trigger: restore the matching contact sensor",
                    pad.target
                ));
            }
            let mut trigger = crate::physics::ColliderSpec::new(
                grip_shape(a).ok_or("Invalid grip: use a box handle")?,
            );
            trigger.name = "Contact tolerance (2 mm)".into();
            trigger.trigger = true;
            project
                .active_scene_mut()
                .add_collider(id, trigger, &library)?;
        }
    }
    Ok(())
}
