//! What one shot saw, ready to be worked with: its photo and its depth in
//! metres, from where it stood in the world.

use crate::camera::{Lens, LensKind, Pose};
use crate::read::Cloud;
use glam::{DVec2, DVec3};
use std::sync::Arc;

/// A spot of a scan and the way it faces.
pub type Loose = ([f32; 3], [f32; 3]);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Photo {
    pub size: [u32; 2],
    /// As the file has them: ready for a screen, not light.
    pub rgb: Vec<[u8; 3]>,
}

impl Photo {
    pub fn at(&self, x: u32, y: u32) -> [u8; 3] {
        self.rgb[(y * self.size[0] + x) as usize]
    }

    /// Between pixels, as numbers from 0 to 255.
    pub fn near(&self, px: DVec2) -> [f32; 3] {
        let [w, h] = self.size;
        let (x, y) = ((px.x - 0.5).max(0.0), (px.y - 0.5).max(0.0));
        let (i, j) = ((x as u32).min(w - 1), (y as u32).min(h - 1));
        let (u, v) = ((x - f64::from(i)) as f32, (y - f64::from(j)) as f32);
        let (u, v) = (u.min(1.0), v.min(1.0));
        let (k, l) = ((i + 1).min(w - 1), (j + 1).min(h - 1));
        let (a, b, c, d) = (self.at(i, j), self.at(k, j), self.at(i, l), self.at(k, l));
        [0, 1, 2].map(|n| {
            let top = f32::from(a[n]) * (1.0 - u) + f32::from(b[n]) * u;
            let low = f32::from(c[n]) * (1.0 - u) + f32::from(d[n]) * u;
            top * (1.0 - v) + low * v
        })
    }

    /// Half as big, each pixel the middle of four.
    pub fn halved(&self) -> Photo {
        let [w, h] = self.size.map(|v| (v / 2).max(1));
        let mut rgb = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let (i, j) = (
                    (2 * x + 1).min(self.size[0] - 1),
                    (2 * y + 1).min(self.size[1] - 1),
                );
                let four = [
                    self.at(2 * x, 2 * y),
                    self.at(i, 2 * y),
                    self.at(2 * x, j),
                    self.at(i, j),
                ];
                rgb.push([0, 1, 2].map(|n| {
                    (four.iter().map(|p| u32::from(p[n])).sum::<u32>() + 2).div_euclid(4) as u8
                }));
            }
        }
        Photo { size: [w, h], rgb }
    }
}

/// Metres to what each pixel saw. 0 is nobody knows, and not nothing there.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Depth {
    pub size: [u32; 2],
    pub metres: Vec<f32>,
}

impl Depth {
    pub fn at(&self, x: u32, y: u32) -> f32 {
        self.metres[(y * self.size[0] + x) as usize]
    }

    /// Whether a pixel saw one thing, as two or more beside it did, and not
    /// something between a near edge and what is behind it.
    pub fn steady(&self, px: DVec2) -> bool {
        let (x, y) = (px.x as i64, px.y as i64);
        let [w, h] = self.size.map(i64::from);
        if px.x < 0.0 || px.y < 0.0 || x >= w || y >= h {
            return false;
        }
        let mid = self.at(x as u32, y as u32);
        let near = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)];
        let like = near.iter().filter(|(i, j)| {
            let inside = *i >= 0 && *j >= 0 && *i < w && *j < h;
            inside && (self.at(*i as u32, *j as u32) - mid).abs() < mid * 0.06
        });
        mid > 0.0 && like.count() >= 2
    }

    /// At a pixel and around it: how deep, and how much that jumps about.
    pub fn around(&self, px: DVec2) -> Option<(f32, f32)> {
        if px.x < 0.0 || px.y < 0.0 {
            return None;
        }
        let (x, y) = (px.x as u32, px.y as u32);
        let [w, h] = self.size;
        if x >= w || y >= h {
            return None;
        }
        let mid = self.at(x, y);
        if mid <= 0.0 {
            return None;
        }
        let (mut lo, mut hi) = (mid, mid);
        for (i, j) in [
            (x.wrapping_sub(1), y),
            (x + 1, y),
            (x, y.wrapping_sub(1)),
            (x, y + 1),
        ] {
            if i < w && j < h {
                let v = self.at(i, j);
                if v > 0.0 {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
        }
        Some((mid, hi - lo))
    }
}

#[derive(Debug, Clone)]
pub struct View {
    pub id: String,
    /// Which go it was taken in, as a small number.
    pub pass: u8,
    pub pose: Pose,
    /// Over the photo's pixels.
    pub lens: Lens,
    pub photo: Option<Arc<Photo>>,
    /// Over the depth map's own pixels.
    pub deep: Lens,
    pub depth: Option<Arc<Depth>>,
    /// How far off depth is a metre away. It grows with the square.
    pub off: f64,
    pub held: bool,
}

impl View {
    /// How far off depth may be, that deep.
    pub fn doubt(&self, deep: f64) -> f64 {
        match self.deep.kind {
            LensKind::Flat => self.off * (deep * deep).max(0.25),
            LensKind::Round => self.off.max(deep * self.step()),
        }
    }

    /// How wide a depth pixel is, a metre away.
    pub fn step(&self) -> f64 {
        match self.deep.kind {
            LensKind::Flat => 1.0 / self.deep.focal[0],
            LensKind::Round => std::f64::consts::TAU / f64::from(self.deep.size[0]),
        }
    }

    /// The spot a pixel of the depth map saw.
    pub fn spot(&self, x: u32, y: u32) -> Option<DVec3> {
        let deep = self.depth.as_ref()?.at(x, y);
        if deep <= 0.0 {
            return None;
        }
        let px = DVec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
        Some(self.pose.out(self.deep.ray(px)? * f64::from(deep)))
    }
}

/// A cloud from a scanner that stood at `from`, as a round depth map: what it
/// saw each way, and so what was empty on the way there. `points` and `from`
/// are in the world.
pub fn round(id: &str, pass: u8, points: &[DVec3], from: DVec3, off: f64) -> View {
    // As fine as the points are, so few pixels stay empty between them.
    let around = (points.len() as f64 * 1.6).sqrt() as u32;
    let wide = (around.clamp(64, 2048) / 2) * 2;
    let lens = Lens::round(id, [wide, wide / 2]);
    let mut metres = vec![0.0f32; (wide * (wide / 2)) as usize];
    for p in points {
        let to = *p - from;
        let Some(px) = lens.see(to) else { continue };
        let x = (px.x as u32).min(wide - 1);
        let y = (px.y as u32).min(wide / 2 - 1);
        let cell = &mut metres[(y * wide + x) as usize];
        let far = to.length() as f32;
        if *cell == 0.0 || far < *cell {
            *cell = far;
        }
    }
    View {
        id: id.into(),
        pass,
        pose: Pose {
            at: from,
            ..Pose::default()
        },
        deep: lens.clone(),
        lens: lens.clone(),
        photo: None,
        depth: Some(Arc::new(Depth {
            size: lens.size,
            metres,
        })),
        off,
        held: false,
    }
}

/// The spots of a cloud, and which way each faces if it says. Triangles are
/// turned into spots `gap` apart.
pub fn spots(cloud: &Cloud, gap: f32) -> Result<Vec<Loose>, String> {
    if !cloud.triangles.is_empty() {
        let mut out = Vec::new();
        for t in &cloud.triangles {
            let [a, b, c] = t.map(|i| glam::Vec3::from(cloud.points[i as usize]));
            let way = (b - a).cross(c - a);
            let normal = way.normalize_or_zero();
            if normal == glam::Vec3::ZERO {
                continue;
            }
            let long = a.distance(b).max(b.distance(c)).max(c.distance(a));
            let n = ((long / gap).ceil() as u32).clamp(1, 512);
            for i in 0..n {
                for j in 0..n - i {
                    let (u, v) = ((i as f32 + 0.33) / n as f32, (j as f32 + 0.33) / n as f32);
                    let p = a + (b - a) * u + (c - a) * v;
                    out.push((p.to_array(), normal.to_array()));
                }
            }
            if out.len() > crate::read::MAX_POINTS {
                return Err("That mesh is too fine for this detail: make it coarser first".into());
            }
        }
        return Ok(out);
    }
    if cloud.normals.len() == cloud.points.len() {
        let pairs = cloud.points.iter().zip(&cloud.normals);
        return Ok(pairs.map(|(p, n)| (*p, *n)).collect());
    }
    Err("Say where the scanner stood, or save the points with their normals: without either, nobody can tell which side of them was empty".into())
}

/// Splits work over the cores there are. The answer doesn't hang on how many.
pub fn each<T: Send, R: Send>(work: Vec<T>, job: impl Fn(T) -> R + Sync) -> Vec<R> {
    #[cfg(target_arch = "wasm32")]
    {
        work.into_iter().map(job).collect()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let cores = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(16);
        if cores < 2 || work.len() < 2 {
            return work.into_iter().map(job).collect();
        }
        let count = work.len();
        let queue = std::sync::Mutex::new(work.into_iter().enumerate());
        let done = std::sync::Mutex::new(Vec::with_capacity(count));
        std::thread::scope(|scope| {
            for _ in 0..cores.min(count) {
                scope.spawn(|| {
                    loop {
                        let next = queue.lock().ok().and_then(|mut q| q.next());
                        let Some((n, item)) = next else { return };
                        let made = job(item);
                        if let Ok(mut done) = done.lock() {
                            done.push((n, made));
                        }
                    }
                });
            }
        });
        let mut done = done.into_inner().unwrap_or_default();
        done.sort_by_key(|(n, _)| *n);
        done.into_iter().map(|(_, made)| made).collect()
    }
}
