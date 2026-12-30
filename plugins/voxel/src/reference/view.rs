//! What a drawing or photograph taken from the ground says about land: how
//! its skyline runs and how much of the view each kind of ground fills. A
//! single picture is one place looking one way, so it is held against many
//! such places in a candidate world and counts only as far as those differ
//! among themselves.
//!
//! A picture can't say how big anything is: a hill twice as high and twice
//! as far looks the same. What it leaves open stays open in the answer.

use super::evidence::{Picture, legend};
use super::land::WATER;
use super::measure::{Measure, Part, Sheet};
use super::search::Place;
use crate::graphgen::Graph;
use blockloom_plugin_sdk::serde_json::{Value, json};
use std::collections::BTreeMap;

/// Directions a view is read in, left to right.
pub const RAYS: usize = 24;
/// Places a candidate is looked at from, for each seed.
const STANDS: usize = 8;
/// How far a candidate's view reaches, in blocks.
const FAR: f64 = 420.0;
/// The name a legend gives the sky.
pub const SKY: &str = "sky";

/// A view as numbers: the picture itself is not kept.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// Degrees across the picture and up and down it.
    pub fov: [f64; 2],
    /// Degrees from the horizon up to the picture's top edge.
    pub top: f64,
    /// The eye's height over the ground, in blocks.
    pub eye: f64,
    /// Degrees the skyline stands over the horizon in each direction, or
    /// `None` where the sky could not be told apart.
    pub skyline: Vec<Option<f64>>,
    /// Each cover's share of the ground in view.
    pub shares: BTreeMap<String, f64>,
}

fn neat(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

impl View {
    pub fn write(&self) -> String {
        let shares: BTreeMap<&str, f64> = self
            .shares
            .iter()
            .map(|(k, v)| (k.as_str(), neat(*v)))
            .collect();
        let sky: Vec<Option<f64>> = self.skyline.iter().map(|s| s.map(neat)).collect();
        json!({"fov": self.fov.map(neat), "top": neat(self.top), "eye": neat(self.eye),
            "skyline": sky, "shares": shares})
        .to_string()
    }

    pub fn read(v: &Value) -> Result<View, String> {
        let num = |v: &Value, what: &str, lo: f64, hi: f64| {
            v.as_f64()
                .filter(|n| (lo..=hi).contains(n))
                .ok_or_else(|| format!("a view's {what} is {lo} to {hi}"))
        };
        let skyline = v["skyline"]
            .as_array()
            .filter(|s| s.len() == RAYS)
            .ok_or_else(|| format!("a view's skyline has {RAYS} directions"))?
            .iter()
            .map(|s| match s {
                Value::Null => Ok(None),
                s => num(s, "skyline", -90.0, 90.0).map(Some),
            })
            .collect::<Result<_, _>>()?;
        let mut shares = BTreeMap::new();
        for (name, share) in v["shares"].as_object().into_iter().flatten() {
            shares.insert(name.clone(), num(share, "share", 0.0, 1.0)?);
        }
        Ok(View {
            fov: [
                num(&v["fov"][0], "field of view", 5.0, 170.0)?,
                num(&v["fov"][1], "field of view", 5.0, 170.0)?,
            ],
            top: num(&v["top"], "top edge", -90.0, 90.0)?,
            eye: num(&v["eye"], "eye", 0.1, 500.0)?,
            skyline,
            shares,
        })
    }

    /// Reads `p` through a legend that names the sky and the ground. `wide`
    /// is the degrees across the picture and `horizon` how far down it the
    /// horizon lies, 0 to 1.
    pub fn from_picture(
        p: &Picture,
        key: &[(String, [u8; 3])],
        wide: f64,
        horizon: f64,
        eye: f64,
    ) -> Result<View, String> {
        if !key.iter().any(|(n, _)| n == SKY) || key.iter().all(|(n, _)| n == SKY) {
            return Err(
                "a view needs a legend with the sky's colour and at least one kind of ground"
                    .into(),
            );
        }
        // Pixels from the eye to the picture's plane.
        let flat = p.width as f64 / 2.0 / (wide.to_radians() / 2.0).tan();
        let up = |row: f64| {
            ((horizon * p.height as f64 - row) / flat)
                .atan()
                .to_degrees()
        };
        let at = |x: usize, y: usize| {
            let c = &p.rgba[(y * p.width + x) * 4..][..4];
            [0, 1, 2].map(|k| f64::from(c[k]))
        };
        let mut skyline = Vec::with_capacity(RAYS);
        let mut shares: BTreeMap<String, f64> = BTreeMap::new();
        let (mut known, mut all) = (0.0, 0.0);
        for ray in 0..RAYS {
            // Equal angles, not equal pixels.
            let turn = (((ray as f64 + 0.5) / RAYS as f64) - 0.5) * wide;
            let x = (p.width as f64 / 2.0 + turn.to_radians().tan() * flat) as usize;
            let x = x.min(p.width - 1);
            let what: Vec<Option<usize>> = (0..p.height).map(|y| legend(at(x, y), key)).collect();
            let sky = |y: &usize| what[*y].is_some_and(|n| key[n].0 == SKY);
            // The first row where ground starts and stays for a while:
            // a bird or a branch is not a hill.
            let deep = (p.height / 40).max(2);
            let edge = (0..p.height).find(|y| {
                let run = (*y..(*y + deep).min(p.height)).collect::<Vec<_>>();
                run.iter().filter(|y| !sky(y)).count() * 4 >= run.len() * 3
            });
            let clear = edge.unwrap_or(p.height);
            let seen = (0..clear).filter(sky).count();
            // Sky must be what lies over it for the edge to be a skyline.
            skyline.push(match edge {
                Some(e) if e > 0 && seen * 4 >= e * 3 => Some(up(e as f64)),
                None => Some(up(p.height as f64)),
                _ => None,
            });
            for n in &what[clear..] {
                all += 1.0;
                if let Some(n) = n.filter(|n| key[*n].0 != SKY) {
                    *shares.entry(key[n].0.clone()).or_default() += 1.0;
                    known += 1.0;
                }
            }
        }
        if skyline.iter().flatten().count() * 2 < RAYS {
            return Err("the sky can't be told from the ground here: add the sky's colours to the legend, light and dark".into());
        }
        if known * 4.0 < all {
            return Err(format!(
                "the legend explains only {:.0}% of the ground in this picture: add the colours it is missing",
                known / all * 100.0
            ));
        }
        for s in shares.values_mut() {
            *s /= known;
        }
        Ok(View {
            fov: [wide, up(0.0) - up(p.height as f64)],
            top: up(0.0),
            eye,
            skyline,
            shares,
        })
    }
}

/// How a view is held against candidate worlds.
#[derive(Clone, Debug)]
pub struct Watch {
    view: View,
    covers: Vec<String>,
    pub sheet: Sheet,
}

struct Seen {
    skyline: Vec<Option<f64>>,
    shares: Vec<f64>,
}

impl Watch {
    pub fn new(view: &View) -> Watch {
        let covers: Vec<String> = view.shares.keys().cloned().collect();
        let mut measures = vec![
            Measure::new("how high the skyline stands", Part::Height, 1.0),
            Measure::new("how much the skyline rises and falls", Part::Roughness, 0.1),
            Measure::new("how jagged the skyline is", Part::Roughness, 0.1),
            Measure::new("how far peaks stand out of the skyline", Part::Bend, 0.12),
        ];
        for c in &covers {
            measures.push(Measure::new(&format!("{c} in view"), Part::Cover, 0.05));
        }
        let mut watch = Watch {
            view: view.clone(),
            covers,
            sheet: Sheet::default(),
        };
        let own = Seen {
            skyline: view.skyline.clone(),
            shares: view.shares.values().copied().collect(),
        };
        let target = watch.read(&own);
        watch.sheet = Sheet::new(measures, target);
        watch
    }

    fn read(&self, seen: &Seen) -> Vec<Option<f64>> {
        let line: Vec<f64> = seen.skyline.iter().flatten().copied().collect();
        let n = line.len() as f64;
        let mut out = vec![None; 4];
        if line.len() * 2 >= RAYS {
            let mean = line.iter().sum::<f64>() / n;
            let sd = (line.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt();
            let steps: Vec<f64> = seen
                .skyline
                .windows(2)
                .filter_map(|w| Some((w[1]? - w[0]?).abs()))
                .collect();
            let jag = steps.iter().sum::<f64>() / steps.len().max(1) as f64;
            let peak = line.iter().copied().fold(f64::MIN, f64::max) - mean;
            out = vec![
                Some(mean),
                Some((sd + 0.3).ln()),
                Some((jag + 0.2).ln()),
                Some((peak + 0.5).ln()),
            ];
        }
        out.extend(seen.shares.iter().map(|s| Some(s.sqrt())));
        out
    }

    /// Columns one seed costs.
    pub fn cost(&self) -> usize {
        STANDS * RAYS * steps().len()
    }

    /// The view from several places in `graph`, each measured on its own.
    pub fn look(&self, graph: &Graph, seed: i64, place: &Place) -> Vec<Vec<Option<f64>>> {
        let mut out = Vec::with_capacity(STANDS);
        let mut roll = seed as u64 ^ 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            roll ^= roll << 13;
            roll ^= roll >> 7;
            roll ^= roll << 17;
            roll
        };
        let steps = steps();
        for _ in 0..STANDS * 3 {
            if out.len() == STANDS {
                break;
            }
            let x = (next() % 1024) as i32 - 512;
            let z = (next() % 1024) as i32 - 512;
            let heading = (next() % 3600) as f64 / 10.0;
            let Some(under) = graph.ground(x, z, place.within) else {
                continue;
            };
            if under.deep > 0 {
                continue;
            }
            let eye = f64::from(under.top) + 0.5 + self.view.eye;
            let mut skyline = Vec::with_capacity(RAYS);
            let mut shares = vec![0.0; self.covers.len()];
            let mut all = 0.0;
            let low = self.view.top - self.view.fov[1];
            for ray in 0..RAYS {
                let turn = heading + ((ray as f64 + 0.5) / RAYS as f64 - 0.5) * self.view.fov[0];
                let (dx, dz) = turn.to_radians().sin_cos();
                let mut most = low;
                for far in &steps {
                    let (gx, gz) = (x + (dx * far).round() as i32, z + (dz * far).round() as i32);
                    let Some(g) = graph.ground(gx, gz, place.within) else {
                        continue;
                    };
                    let wet = g.deep > 0 && place.kinds.flows(g.over);
                    let top = f64::from(g.top) + 0.5 + if wet { f64::from(g.deep) } else { 0.0 };
                    let up = ((top - eye) / far).atan().to_degrees().min(self.view.top);
                    if up > most {
                        let name = if wet {
                            WATER
                        } else {
                            place.kinds.name(g.block)
                        };
                        all += up - most;
                        if let Some(n) = self.covers.iter().position(|c| c == name) {
                            shares[n] += up - most;
                        }
                        most = up;
                    }
                }
                skyline.push(Some(most));
            }
            for s in &mut shares {
                *s /= f64::max(all, 1e-9);
            }
            out.push(self.read(&Seen { skyline, shares }));
        }
        out
    }
}

/// Distances a ray is read at: close together near the eye, where a block
/// fills more of the view.
fn steps() -> Vec<f64> {
    let mut out = Vec::new();
    let mut at = 2.0;
    while at < FAR {
        out.push(at);
        at = (at * 1.17).max(at + 1.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drawn ridge: sky over a green slope over a sandy foreground.
    fn drawing(bird: bool) -> Picture {
        let (w, h) = (240usize, 160usize);
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let ridge = 70.0 - 20.0 * (x as f64 / 40.0).sin();
                let c = if bird && (100..103).contains(&x) && (20..22).contains(&y) {
                    [10, 10, 10]
                } else if (y as f64) < ridge {
                    [130, 180, 240]
                } else if y < 120 {
                    [60, 150, 60]
                } else {
                    [220, 200, 120]
                };
                rgba.extend([c[0], c[1], c[2], 255]);
            }
        }
        Picture {
            width: w,
            height: h,
            rgba,
        }
    }

    fn key() -> Vec<(String, [u8; 3])> {
        vec![
            (SKY.to_string(), [130, 180, 240]),
            ("grass".to_string(), [60, 150, 60]),
            ("sand".to_string(), [220, 200, 120]),
        ]
    }

    #[test]
    fn a_drawing_gives_its_skyline_and_ground() {
        let v = View::from_picture(&drawing(true), &key(), 70.0, 0.5, 2.0).unwrap();
        assert_eq!(v.skyline.iter().flatten().count(), RAYS);
        let line: Vec<f64> = v.skyline.iter().flatten().copied().collect();
        // The ridge runs 30 rows over the horizon at its highest and 10
        // under it at its lowest, with 171 pixels to the picture's plane.
        let top = line.iter().copied().fold(f64::MIN, f64::max);
        let low = line.iter().copied().fold(f64::MAX, f64::min);
        assert!(
            (top - 9.9).abs() < 0.6 && (low + 3.3).abs() < 0.6,
            "{top} {low}"
        );
        assert!((v.shares["sand"] - 0.45).abs() < 0.03, "{:?}", v.shares);
        assert_eq!(
            View::from_picture(&drawing(false), &key(), 70.0, 0.5, 2.0).unwrap(),
            v
        );
        let back: Value = blockloom_plugin_sdk::serde_json::from_str(&v.write()).unwrap();
        let back = View::read(&back).unwrap();
        assert!((back.top - v.top).abs() < 0.001 && back.skyline.len() == RAYS);
    }

    #[test]
    fn a_view_without_a_sky_is_refused() {
        let p = drawing(false);
        assert!(
            View::from_picture(&p, &key()[1..], 70.0, 0.5, 2.0)
                .unwrap_err()
                .contains("sky")
        );
        let wrong = vec![
            (SKY.to_string(), [255, 0, 0]),
            ("grass".into(), [60, 150, 60]),
        ];
        assert!(
            View::from_picture(&p, &wrong, 70.0, 0.5, 2.0)
                .unwrap_err()
                .contains("can't be told")
        );
    }
}
