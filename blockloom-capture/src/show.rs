//! Pictures of a result, for the editor: how it looks, what it rests on,
//! which piece is which, and what stops a body. Drawn without a graphics
//! card, so a test and an agent see the same as a person.

use crate::calibrate::Standing;
use crate::camera::{Lens, Pose};
use crate::draw::{NOTHING, draw};
use crate::score::{all, color};
use crate::work::{Piece, Proxy, Worked};
use glam::{DVec3, Vec3};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Mode {
    /// The pieces, with their photos on.
    #[default]
    Look,
    /// Every surface that came out, by what it rests on.
    Support,
    /// The pieces, a colour each, and hatched where they are somebody's word.
    Pieces,
    /// What stops a body.
    Solids,
}

/// What each standing is shown in.
pub fn tint(standing: Standing) -> [u8; 3] {
    match standing {
        Standing::Unseen => [120, 120, 130],
        Standing::Conflicted => [214, 72, 62],
        Standing::Thin => [232, 170, 58],
        Standing::Seen => [74, 160, 104],
        Standing::Authored => [92, 128, 214],
    }
}

/// A colour for the `n`th piece, none close to the one before.
pub fn hue(n: usize) -> [u8; 3] {
    let h = (n as f32 * 0.618_034).fract() * 6.0;
    let band = |shift: f32| {
        let v = ((h + shift).rem_euclid(6.0) - 3.0).abs() - 1.0;
        (90.0 + 130.0 * v.clamp(0.0, 1.0)) as u8
    };
    [band(0.0), band(4.0), band(2.0)]
}

pub struct Shown {
    pub size: [u32; 2],
    pub rgb: Vec<[u8; 3]>,
    /// The piece at every pixel, or [`NOTHING`].
    pub piece: Vec<u32>,
    pub deep: Vec<f32>,
}

const EMPTY: [u8; 3] = [30, 32, 36];

/// A box as triangles that face out of it.
pub fn cuboid(at: Vec3, turn: glam::Quat, size: Vec3) -> [[Vec3; 3]; 12] {
    let mut out = [[Vec3::ZERO; 3]; 12];
    for side in 0..6 {
        let axis = side / 2;
        let sign = if side % 2 == 0 { -1.0 } else { 1.0 };
        let mut n = Vec3::ZERO;
        n[axis] = sign;
        let mut u = Vec3::ZERO;
        u[(axis + 1) % 3] = 1.0;
        let v = n.cross(u);
        let p = |a: f32, b: f32| at + turn * ((n + u * a + v * b) * size / 2.0);
        let [a, b, c, d] = [p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0), p(-1.0, 1.0)];
        out[side * 2] = [a, b, c];
        out[side * 2 + 1] = [a, c, d];
    }
    out
}

/// The hull of some points, as triangles that face out of it.
pub fn hull(points: &[Vec3]) -> Vec<[Vec3; 3]> {
    // Only the farthest in a good many ways: near enough to look at.
    let mut few: Vec<Vec3> = Vec::new();
    for n in 0..160 {
        let y = 1.0 - 2.0 * (n as f32 + 0.5) / 160.0;
        let (s, c) = (n as f32 * 2.399_963_2).sin_cos();
        let r = (1.0 - y * y).sqrt();
        let way = Vec3::new(r * c, y, r * s);
        if let Some(p) = points
            .iter()
            .max_by(|a, b| a.dot(way).total_cmp(&b.dot(way)))
            && !few.iter().any(|q| q.distance(*p) < 1e-4)
        {
            few.push(*p);
        }
    }
    let mut out = Vec::new();
    for i in 0..few.len() {
        for j in i + 1..few.len() {
            for k in j + 1..few.len() {
                let (a, b, c) = (few[i], few[j], few[k]);
                let n = (b - a).cross(c - a);
                if n.length() < 1e-9 {
                    continue;
                }
                let n = n.normalize();
                let (mut above, mut below) = (false, false);
                for p in &few {
                    let d = n.dot(*p - a);
                    above |= d > 1e-4;
                    below |= d < -1e-4;
                    if above && below {
                        break;
                    }
                }
                match (above, below) {
                    (false, _) => out.push([a, b, c]),
                    (true, false) => out.push([a, c, b]),
                    _ => {}
                }
            }
        }
    }
    out
}

/// The triangles that stop a body at a piece.
pub fn solid(piece: &Piece) -> Vec<[Vec3; 3]> {
    let mut out = Vec::new();
    for proxy in &piece.solids {
        match proxy {
            Proxy::Box { at, turn, size } => out.extend(cuboid(*at, *turn, *size)),
            Proxy::Hull => out.extend(hull(&piece.model.positions)),
            Proxy::Surface => {
                out.extend((0..piece.model.triangles.len()).map(|t| piece.model.corners(t)));
            }
        }
    }
    out
}

/// Draws a result from a camera. `picked` stands out.
pub fn show(
    worked: &Worked,
    pieces: &[Piece],
    lens: &Lens,
    pose: &Pose,
    mode: Mode,
    picked: Option<usize>,
) -> Shown {
    let (triangles, of): (Vec<[Vec3; 3]>, Vec<(u32, u32)>) = match mode {
        Mode::Support => {
            let count = worked.mesh.triangles.len();
            (
                (0..count).map(|t| worked.mesh.corners(t)).collect(),
                (0..count).map(|t| (NOTHING, t as u32)).collect(),
            )
        }
        Mode::Solids => {
            let mut out = (Vec::new(), Vec::new());
            for (n, piece) in pieces.iter().enumerate().filter(|(_, p)| !p.skip) {
                for t in solid(piece) {
                    out.0.push(t);
                    out.1.push((n as u32, 0));
                }
            }
            out
        }
        _ => all(pieces),
    };
    let canvas = draw(lens, pose, &triangles, mode == Mode::Support);
    let sun = (pose.turn.as_quat() * Vec3::new(0.35, -0.6, -0.75)).normalize();
    let mut out = Shown {
        size: canvas.size,
        rgb: vec![EMPTY; canvas.which.len()],
        piece: vec![NOTHING; canvas.which.len()],
        deep: canvas.deep.clone(),
    };
    for (n, which) in canvas.which.iter().enumerate() {
        if *which == NOTHING {
            continue;
        }
        let (p, t) = of[*which as usize];
        out.piece[n] = p;
        let [a, b, c] = triangles[*which as usize];
        let light = 0.55 + 0.45 * (b - a).cross(c - a).normalize_or_zero().dot(sun).abs();
        let mut rgb = match mode {
            Mode::Support => {
                tint(worked.support[t as usize].standing()).map(|v| f32::from(v) * light)
            }
            Mode::Look => color(&pieces[p as usize], t as usize, canvas.part[n]),
            Mode::Pieces | Mode::Solids => hue(p as usize).map(|v| f32::from(v) * light),
        };
        let (x, y) = (n as u32 % out.size[0], n as u32 / out.size[0]);
        if mode == Mode::Pieces && pieces[p as usize].model.authored[t as usize] && (x + y) % 8 < 3
        {
            rgb = tint(Standing::Authored).map(|v| f32::from(v) * light);
        }
        if picked == Some(p as usize) {
            rgb = [0, 1, 2].map(|k| rgb[k] * 0.6 + [255.0, 196.0, 84.0][k] * 0.4);
        }
        out.rgb[n] = rgb.map(|v| v.clamp(0.0, 255.0) as u8);
    }
    out
}

/// A camera that looks at a box from `yaw` and `pitch` degrees round it.
pub fn orbit(lo: DVec3, hi: DVec3, yaw: f64, pitch: f64, far: f64) -> Pose {
    let (to, size) = ((lo + hi) / 2.0, (hi - lo).length());
    let (yaw, pitch) = (yaw.to_radians(), pitch.clamp(-89.0, 89.0).to_radians());
    let flat = libm::cos(pitch);
    let way = DVec3::new(
        flat * libm::sin(yaw),
        libm::sin(pitch),
        flat * libm::cos(yaw),
    );
    Pose::looking(to + way * size * far.max(0.02), to)
}
