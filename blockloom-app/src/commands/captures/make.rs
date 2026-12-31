//! Pieces of a capture as ordinary actors: a model and a texture in the
//! assets, a Material that names it, colliders, a body for what is loose,
//! and a Terrain for open land.

use blockloom_capture::land::Land;
use blockloom_capture::score::paint;
use blockloom_capture::spec::{Capture, Role};
use blockloom_capture::work::{LAND, Piece, Proxy};
use blockloom_core::captured::{TEXTURES, Wanted};
use blockloom_core::components::ActorComponent;
use blockloom_core::grab::GrabbableSpec;
use blockloom_core::material::SurfaceMaterial;
use blockloom_core::physics::spec::{ColliderShape, ColliderSpec};
use blockloom_core::physics::{MassSource, RigidbodySpec};
use blockloom_core::project::Actor;
use blockloom_core::scene::{Mode, Placement, Visual};
use blockloom_core::terrain::store::{self, Grid, GridKind};
use blockloom_core::terrain::{Heightfield, TerrainLayer, TerrainSpec};
use glam::{EulerRot, Quat, Vec3};

pub(super) type Files = Vec<(String, Vec<u8>)>;

/// Where the actor that pieces hang off stands.
pub(super) struct Spot {
    at: Vec3,
    turn: Quat,
    scale: f32,
}

impl Spot {
    pub fn of(placement: &Placement) -> Self {
        let [x, y, z] = placement.rotation.map(f32::to_radians);
        Self {
            at: placement.position.into(),
            turn: Quat::from_euler(EulerRot::XYZ, x, y, z),
            scale: placement.scale,
        }
    }

    pub fn world(&self, at: Vec3) -> [f32; 3] {
        (self.at + self.turn * (at * self.scale)).to_array()
    }

    fn put(&self, at: Vec3, turn: Quat) -> Placement {
        let neat = |v: f32| (v * 1e4).round() / 1e4;
        Placement {
            position: (self.at + self.turn * (at * self.scale))
                .to_array()
                .map(neat),
            rotation: degrees(self.turn * turn),
            scale: self.scale,
            ..Placement::default()
        }
    }
}

fn degrees(turn: Quat) -> [f32; 3] {
    let (x, y, z) = turn.to_euler(EulerRot::XYZ);
    // A turn of nothing is 0 and not a hair off it.
    [x, y, z].map(|v| (v.to_degrees() * 1e3).round() / 1e3 + 0.0)
}

fn named(slug: &str, key: &str, bytes: &[u8], ending: &str) -> String {
    let hash = super::files::hash(bytes);
    format!("{TEXTURES}/{slug}/{key}-{}.{ending}", &hash[..10])
}

pub(super) fn jpeg(size: [u32; 2], rgb: &[[u8; 3]]) -> Result<Vec<u8>, String> {
    let raw: Vec<u8> = rgb.iter().flatten().copied().collect();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode(&raw, size[0], size[1], image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("A texture couldn't be saved: {e}"))?;
    Ok(out)
}

fn light(v: f32) -> f32 {
    let v = v / 255.0;
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn middle(rgb: &[[u8; 3]]) -> [f32; 3] {
    let count = rgb.len().max(1) as f64;
    [0, 1, 2].map(|k| (rgb.iter().map(|p| f64::from(p[k])).sum::<f64>() / count) as f32)
}

/// A piece's mesh as a GLB, about its own spot. A model is drawn turned half
/// round, to face the way its actor does, so it is saved turned as well.
fn glb(piece: &Piece, color: [f32; 3]) -> Vec<u8> {
    let back = Quat::from_rotation_y(std::f32::consts::PI) * piece.turn.inverse();
    let model = &piece.model;
    let positions: Vec<Vec3> = model
        .positions
        .iter()
        .map(|p| back * (*p - piece.at))
        .collect();
    let mut bin: Vec<u8> = Vec::new();
    let mut push = |numbers: &mut dyn Iterator<Item = f32>| {
        let start = bin.len();
        numbers.for_each(|v| bin.extend(v.to_le_bytes()));
        (start, bin.len() - start)
    };
    let spots = push(&mut positions.iter().flat_map(|p| p.to_array()));
    let ways = push(
        &mut model
            .normals
            .iter()
            .flat_map(|n| (back * *n).normalize().to_array()),
    );
    let uvs = push(&mut model.uvs.iter().flat_map(|uv| uv.to_array()));
    let start = bin.len();
    for i in model.triangles.iter().flatten() {
        bin.extend(i.to_le_bytes());
    }
    let corners = (start, bin.len() - start);
    let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for p in &positions {
        (lo, hi) = (lo.min(*p), hi.max(*p));
    }
    let count = positions.len();
    let view = |(at, len): (usize, usize), target: u32| serde_json::json!({"buffer": 0, "byteOffset": at, "byteLength": len, "target": target});
    let [r, g, b] = color.map(light);
    let head = serde_json::json!({
        "asset": {"version": "2.0", "generator": "Blockloom"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [{
            "attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2},
            "indices": 3,
            "material": 0,
        }]}],
        "materials": [{"pbrMetallicRoughness": {
            "baseColorFactor": [r, g, b, 1.0],
            "metallicFactor": piece.metal,
            "roughnessFactor": piece.rough,
        }}],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": count, "type": "VEC3",
             "min": lo.to_array(), "max": hi.to_array()},
            {"bufferView": 1, "componentType": 5126, "count": count, "type": "VEC3"},
            {"bufferView": 2, "componentType": 5126, "count": count, "type": "VEC2"},
            {"bufferView": 3, "componentType": 5125, "count": model.triangles.len() * 3, "type": "SCALAR"},
        ],
        "bufferViews": [view(spots, 34962), view(ways, 34962), view(uvs, 34962), view(corners, 34963)],
        "buffers": [{"byteLength": bin.len()}],
    });
    let mut json = serde_json::to_vec(&head).unwrap_or_default();
    json.resize(json.len().next_multiple_of(4), b' ');
    bin.resize(bin.len().next_multiple_of(4), 0);
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend((28 + json.len() as u32 + bin.len() as u32).to_le_bytes());
    for (kind, chunk) in [(b"JSON", &json), (b"BIN\0", &bin)] {
        out.extend((chunk.len() as u32).to_le_bytes());
        out.extend(kind);
        out.extend(chunk);
    }
    out
}

/// Every piece that is in the scene as an actor, and the files they need.
pub(super) fn actors(
    capture: &Capture,
    slug: &str,
    pieces: &[Piece],
    land: Option<&Land>,
    spot: &Spot,
) -> Result<(Vec<Wanted>, Files), String> {
    let (mut wanted, mut files) = (Vec::new(), Files::new());
    for piece in pieces.iter().filter(|p| !p.skip) {
        let actor = match land {
            Some(land) if piece.id == LAND => ground(capture, slug, piece, land, spot, &mut files)?,
            _ if piece.model.triangles.is_empty() => continue,
            _ => thing(capture, slug, piece, spot, &mut files)?,
        };
        wanted.push(Wanted {
            key: piece.id.clone(),
            actor,
        });
    }
    Ok((wanted, files))
}

fn bare(name: &str) -> Actor {
    let mut actor = Actor::blank(name, Mode::ThreeD);
    for part in ["Look", "Body", "Rigidbody", "Collider"] {
        actor.components.remove(part);
    }
    actor
}

fn thing(
    capture: &Capture,
    slug: &str,
    piece: &Piece,
    spot: &Spot,
    files: &mut Files,
) -> Result<Actor, String> {
    let mut actor = bare(&piece.name);
    actor
        .components
        .set_placement(spot.put(piece.at, piece.turn));
    let plain = paint(&piece.paint);
    let color = plain.unwrap_or_else(|| middle(&piece.texture.rgb));
    let model = glb(piece, color);
    let path = named(slug, &piece.id, &model, "glb");
    files.push((path.clone(), model));
    actor.components.set_visual(Visual::Model {
        path: path.clone(),
        tint: format!("#{}", color.map(|v| format!("{:02X}", v as u8)).concat()),
        scale: [1.0; 3],
        animation: String::new(),
    });
    let mut material = SurfaceMaterial {
        metallic: piece.metal,
        roughness: piece.rough,
        ..SurfaceMaterial::default()
    };
    if plain.is_none() && !piece.texture.rgb.is_empty() {
        let picture = jpeg(piece.texture.size, &piece.texture.rgb)?;
        let path = named(slug, &piece.id, &picture, "jpg");
        files.push((path.clone(), picture));
        material.albedo_texture = path;
    }
    actor.components.insert(ActorComponent::Material {
        material,
        source: None,
    });
    for proxy in &piece.solids {
        let mut collider = match proxy {
            Proxy::Box { at, turn, size } => {
                let mut collider = ColliderSpec::new(ColliderShape::Box {
                    size: size.to_array(),
                });
                let back = piece.turn.inverse();
                collider.center = (back * (*at - piece.at))
                    .to_array()
                    .map(|v| (v * 1e4).round() / 1e4);
                collider.rotation = degrees(back * *turn);
                collider
            }
            Proxy::Hull | Proxy::Surface => {
                let mesh = path.clone();
                let mut collider = ColliderSpec::new(if matches!(proxy, Proxy::Hull) {
                    ColliderShape::ConvexHull { mesh }
                } else {
                    ColliderShape::TriangleMesh { mesh }
                });
                collider.rotation = [0.0, 180.0, 0.0];
                collider
            }
        };
        collider.name.clone_from(&piece.name);
        actor
            .components
            .insert(ActorComponent::Collider { collider });
    }
    if piece.role == Role::Loose {
        let decided = capture.decisions.get(&piece.id);
        let [lo, hi] = piece.model.mesh().bounds();
        // Mostly air, as crates and tins are.
        let guess = (hi - lo).element_product() * 220.0;
        let mass = decided.and_then(|d| d.mass).map_or(guess, |m| m as f32);
        actor.components.insert(ActorComponent::Rigidbody {
            rigidbody: RigidbodySpec {
                mass: MassSource::Explicit {
                    mass: mass.clamp(0.05, 5000.0),
                },
                ..RigidbodySpec::default()
            },
        });
        if decided.is_some_and(|d| d.grab) {
            actor.components.insert(ActorComponent::Grabbable {
                grabbable: GrabbableSpec::default(),
            });
        }
    }
    Ok(actor)
}

/// The most looks open land is told apart into.
const LOOKS: usize = 3;

fn ground(
    capture: &Capture,
    slug: &str,
    piece: &Piece,
    land: &Land,
    spot: &Spot,
    files: &mut Files,
) -> Result<Actor, String> {
    let [w, h] = land.size;
    let wide = [(w - 1) as f32 * land.step, (h - 1) as f32 * land.step];
    let side = ((w.max(h) - 1).next_power_of_two() as u32 + 1).clamp(129, 1025);
    let fill = capture.decisions.get(LAND).is_some_and(|d| d.fill);
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    for v in &land.heights {
        (lo, hi) = (lo.min(*v), hi.max(*v));
    }
    let tall = (hi - lo).max(0.5);
    let count = (side * side) as usize;
    let at = |n: usize| {
        let share = |v: u32| v as f32 / (side - 1) as f32;
        [share(n as u32 % side), share(n as u32 / side)]
    };
    let samples = (0..count)
        .map(|n| {
            let [u, v] = at(n);
            // Just inside its far rims, where it still has heights.
            let near = |v: f32| v.min(1.0 - 1e-5);
            let (x, z) = (land.lo.x + near(u) * wide[0], land.lo.y + near(v) * wide[1]);
            (land.at(x, z).unwrap_or(lo) - lo) / tall
        })
        .collect();
    let mut terrain = TerrainSpec {
        size: wide,
        height: tall,
        resolution: side,
        ..TerrainSpec::default()
    };
    let mut keep = |grid: &Grid| -> Result<String, String> {
        files.extend(store::files(grid)?);
        Ok(store::name_of(grid))
    };
    terrain.heights = keep(&Grid::from_heights(&Heightfield { side, samples }))?;
    if !fill && land.known.iter().any(|k| !k) {
        let mut holes = Grid::new(GridKind::Mask8, side);
        for (n, hole) in holes.bytes.iter_mut().enumerate() {
            let [u, v] = at(n);
            let (i, j) = (
                (u * (w - 1) as f32).round() as usize,
                (v * (h - 1) as f32).round() as usize,
            );
            *hole = if land.known[j * w + i] { 0 } else { 255 };
        }
        terrain.holes = keep(&holes)?;
    }
    let looks = looks(piece);
    let mut weights = vec![[0u8; 4]; count];
    for (n, weight) in weights.iter_mut().enumerate() {
        let [u, v] = at(n);
        *weight = looks.weights([u, v]);
    }
    terrain.splat = keep(&Grid::from_weights(side, &weights))?;
    terrain.layers = Vec::new();
    for look in &looks.all {
        let picture = jpeg([look.side * 2; 2], &look.tile)?;
        let path = named(
            slug,
            &format!("{LAND}-{}", look.name.to_lowercase().replace(' ', "-")),
            &picture,
            "jpg",
        );
        files.push((path.clone(), picture));
        terrain.layers.push(TerrainLayer {
            name: look.name.clone(),
            color: "#FFFFFF".into(),
            albedo_texture: path,
            roughness: 0.95,
            texel_density: piece.model.size[0] as f32 / wide[0] / (look.side * 2) as f32,
            ..TerrainLayer::default()
        });
    }
    terrain.normalize();
    let mut actor = bare(&piece.name);
    let stand = Vec3::new(land.lo.x + wide[0] / 2.0, lo, land.lo.y + wide[1] / 2.0);
    actor
        .components
        .set_placement(spot.put(stand, Quat::IDENTITY));
    actor.components.insert(ActorComponent::Terrain { terrain });
    Ok(actor)
}

struct Look {
    name: String,
    /// One tile that runs on into itself, four times over.
    side: u32,
    tile: Vec<[u8; 3]>,
}

struct Looks {
    all: Vec<Look>,
    size: [usize; 2],
    /// How much of each there is, on a coarse grid over the land.
    shares: Vec<[f32; LOOKS]>,
}

impl Looks {
    fn weights(&self, [u, v]: [f32; 2]) -> [u8; 4] {
        let p = [u * (self.size[0] - 1) as f32, v * (self.size[1] - 1) as f32];
        let (i, j) = (p[0] as usize, p[1] as usize);
        let (k, l) = ((i + 1).min(self.size[0] - 1), (j + 1).min(self.size[1] - 1));
        let (s, t) = (p[0].fract(), p[1].fract());
        let at = |i: usize, j: usize, n: usize| self.shares[j * self.size[0] + i][n];
        let mut out = [0u8; 4];
        for (n, share) in out.iter_mut().enumerate().take(self.all.len()) {
            let top = at(i, j, n) * (1.0 - s) + at(k, j, n) * s;
            let low = at(i, l, n) * (1.0 - s) + at(k, l, n) * s;
            *share = ((top * (1.0 - t) + low * t) * 255.0).round() as u8;
        }
        out
    }
}

/// How ground of this color is usually called.
fn called([r, g, b]: [f32; 3]) -> &'static str {
    let high = r.max(g).max(b);
    let low = r.min(g).min(b);
    if high > 215.0 && high - low < 30.0 {
        "Snow"
    } else if high - low < high * 0.14 {
        "Rock"
    } else if g >= r * 0.96 && g > b {
        "Grass"
    } else if high > 190.0 {
        "Sand"
    } else {
        "Earth"
    }
}

/// Tells the ground's looks apart by color, and cuts a tile of each out of
/// what was seen.
fn looks(piece: &Piece) -> Looks {
    const CELL: usize = 8;
    let [w, h] = piece.texture.size.map(|v| v as usize);
    let size = [w / CELL, h / CELL];
    let mut cells = Vec::with_capacity(size[0] * size[1]);
    for j in 0..size[1] {
        for i in 0..size[0] {
            let mut sum = [0.0f32; 3];
            let mut seen = 0;
            for y in j * CELL..(j + 1) * CELL {
                for x in i * CELL..(i + 1) * CELL {
                    let p = piece.texture.rgb[y * w + x];
                    (0..3).for_each(|k| sum[k] += f32::from(p[k]) / (CELL * CELL) as f32);
                    seen += usize::from(piece.texture.seen[y * w + x]);
                }
            }
            cells.push((sum, seen * 2 > CELL * CELL));
        }
    }
    let far = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>();
    let known: Vec<[f32; 3]> = cells.iter().filter(|c| c.1).map(|c| c.0).collect();
    let mut centres: Vec<[f32; 3]> = known.first().copied().into_iter().collect();
    if centres.is_empty() {
        centres.push([128.0; 3]);
    }
    // Each next one is the color that is farthest from those before it,
    // while that is still another color.
    for _ in 0..LOOKS * 6 {
        if centres.len() < LOOKS && known.len() > 8 {
            let mut offs: Vec<(f32, [f32; 3])> = known
                .iter()
                .map(|c| {
                    (
                        centres
                            .iter()
                            .map(|d| far(*c, *d))
                            .fold(f32::INFINITY, f32::min),
                        *c,
                    )
                })
                .collect();
            offs.sort_by(|a, b| a.0.total_cmp(&b.0));
            // Not the very farthest, which is a speck.
            let next = offs[offs.len() * 97 / 100];
            if next.0 > 26.0 * 26.0 {
                centres.push(next.1);
            }
        }
        let mut sums = vec![([0.0f32; 3], 0.0f32); centres.len()];
        for c in &known {
            let n = nearest(&centres, *c);
            (0..3).for_each(|k| sums[n].0[k] += c[k]);
            sums[n].1 += 1.0;
        }
        for (centre, (sum, count)) in centres.iter_mut().zip(sums) {
            if count > 0.0 {
                *centre = sum.map(|v| v / count);
            }
        }
    }
    let of: Vec<usize> = cells.iter().map(|(c, _)| nearest(&centres, *c)).collect();
    let mut all = Vec::new();
    for (n, centre) in centres.iter().enumerate() {
        let mut name = called(*centre).to_string();
        let same = all
            .iter()
            .filter(|l: &&Look| l.name.starts_with(&name))
            .count();
        if same > 0 {
            name = format!("{name} {}", same + 1);
        }
        let (side, tile) = tile(piece, &of, &cells, size, n, CELL);
        all.push(Look { name, side, tile });
    }
    // Soft at the rims, a cell to each side.
    let shares = (0..of.len())
        .map(|n| {
            let (i, j) = (n % size[0], n / size[0]);
            let mut out = [0.0; LOOKS];
            let mut whole = 0.0;
            for y in j.saturating_sub(1)..(j + 2).min(size[1]) {
                for x in i.saturating_sub(1)..(i + 2).min(size[0]) {
                    out[of[y * size[0] + x]] += 1.0;
                    whole += 1.0;
                }
            }
            out.map(|v| v / whole)
        })
        .collect();
    Looks { all, size, shares }
}

fn nearest(centres: &[[f32; 3]], c: [f32; 3]) -> usize {
    let far = |d: &[f32; 3]| (0..3).map(|k| (c[k] - d[k]).powi(2)).sum::<f32>();
    let all = centres.iter().enumerate();
    all.min_by(|a, b| far(a.1).total_cmp(&far(b.1)))
        .map_or(0, |(n, _)| n)
}

/// The square that shows most of one look, mirrored so it runs on into
/// itself.
fn tile(
    piece: &Piece,
    of: &[usize],
    cells: &[([f32; 3], bool)],
    size: [usize; 2],
    look: usize,
    cell: usize,
) -> (u32, Vec<[u8; 3]>) {
    let mut best = (0.0f32, 2usize, [0usize; 2]);
    for side in [16usize, 12, 8, 6, 4, 2] {
        if side > size[0] || side > size[1] {
            continue;
        }
        for j in (0..=size[1] - side).step_by((side / 4).max(1)) {
            for i in (0..=size[0] - side).step_by((side / 4).max(1)) {
                let good = (0..side * side)
                    .filter(|n| {
                        let k = (j + n / side) * size[0] + i + n % side;
                        of[k] == look && cells[k].1
                    })
                    .count();
                let share = good as f32 / (side * side) as f32;
                // A big one that is nearly all of it beats a small clean one.
                let worth = share.powi(4) * (side as f32).sqrt();
                if worth > best.0 {
                    best = (worth, side, [i, j]);
                }
            }
        }
    }
    let (_, side, [i, j]) = best;
    let side = (side * cell) as u32;
    let wide = piece.texture.size[0];
    let mut out = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side * 2 {
        for x in 0..side * 2 {
            let fold = |v: u32| if v < side { v } else { 2 * side - 1 - v };
            let (x, y) = (fold(x) + (i * cell) as u32, fold(y) + (j * cell) as u32);
            out.push(piece.texture.rgb[(y * wide + x) as usize]);
        }
    }
    (side, out)
}
