//! A swept corridor as a density: how firmly it bears on a column and the
//! height it wants there. The path, the metres and the footprint are
//! `blockloom-corridor`'s own, so land made here meets a road drawn along
//! the same points.

use blockloom_corridor::{
    Ends, Footprint, FootprintRule, Inputs, Path, Preset, Source, compile, path::REACH,
};
use blockloom_plugin_sdk::serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

pub const MAX_POINTS: usize = 256;
const MAX_WIDTH: f64 = 256.0;

/// One corridor's hold on the ground.
#[derive(Debug, Clone)]
pub struct Print {
    footprint: Footprint,
    /// The lowest and highest it wants the ground anywhere.
    pub heights: (f64, f64),
    /// The most blocks it climbs over one.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "only the editor's checks ask")
    )]
    pub steep: f64,
}

#[derive(Debug, Clone)]
pub(super) struct Corridor {
    pub print: Arc<Print>,
    pub height: bool,
}

impl Print {
    /// Through `points` in order, `width` blocks wide at full hold, letting
    /// go over `fade` more on each side.
    pub fn new(points: &[[f64; 3]], width: f64, fade: f64) -> Result<Print, String> {
        if !(2..=MAX_POINTS).contains(&points.len()) {
            return Err(format!("a corridor has 2 to {MAX_POINTS} points"));
        }
        if !(1.0..=MAX_WIDTH).contains(&width) || !(0.0..=MAX_WIDTH).contains(&fade) {
            return Err(format!(
                "a corridor is 1 to {MAX_WIDTH} blocks wide and fades over at most {MAX_WIDTH}"
            ));
        }
        // A bake is only fine near its own origin; worlds go farther.
        let from = points[0];
        let near = points.iter().map(|p| [0, 1, 2].map(|k| p[k] - from[k]));
        if near.clone().flatten().any(|v| v.abs() > f64::from(REACH)) {
            return Err(format!(
                "a corridor reaches at most {REACH} blocks from its first point"
            ));
        }
        let source = Source {
            path: Path::through(near.map(|p| p.map(|v| v as f32))),
            profile: Preset::Path.profile(),
            ..Source::default()
        };
        let bake = compile(&source, &Inputs::default()).map_err(|t| t.message)?;
        let track = &bake.track;
        let stops: Vec<[f64; 3]> = track
            .rings()
            .filter_map(|along| track.at(along, Ends::Clamp))
            .map(|p| p.place.to_array())
            .collect();
        let tall = stops.iter().map(|p| p[1] + from[1]);
        let rule = FootprintRule {
            half: Some(width / 2.0),
            fade,
            height: 0.0,
        };
        Ok(Print {
            footprint: Footprint::new(track, rule, |p| [0, 1, 2].map(|k| p[k] + from[k])),
            heights: (
                tall.clone().fold(f64::MAX, f64::min),
                tall.fold(f64::MIN, f64::max),
            ),
            steep: stops
                .windows(2)
                .map(|w| {
                    (w[1][1] - w[0][1]).abs()
                        / (w[1][0] - w[0][0]).hypot(w[1][2] - w[0][2]).max(1e-6)
                })
                .fold(0.0, f64::max),
        })
    }

    /// How firmly it holds at a column and the height it wants there. Where
    /// it passes over itself the ground follows the lower pass.
    pub fn at(&self, x: f64, z: f64) -> Option<(f64, f64)> {
        let found = self.footprint.at(x, z);
        found.first().map(|f| (f.weight, f.height))
    }

    /// The columns it can bear on, lowest corner first.
    pub fn bounds(&self) -> ([f64; 2], [f64; 2]) {
        self.footprint.bounds()
    }
}

impl Corridor {
    pub fn read(v: &Value, made: &mut BTreeMap<String, Arc<Print>>) -> Result<Corridor, String> {
        let height = match v["returns"].as_str().unwrap_or("weight") {
            "weight" => false,
            "height" => true,
            _ => return Err("a corridor returns weight or height".into()),
        };
        let points = v["points"]
            .as_array()
            .ok_or("a corridor lists its points")?
            .iter()
            .map(|p| {
                let n: Option<Vec<f64>> = p.as_array()?.iter().map(Value::as_f64).collect();
                match n?.as_slice() {
                    [x, z] => Some([*x, 0.0, *z]),
                    [x, y, z] => Some([*x, *y, *z]),
                    _ => None,
                }
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("a corridor's point is [x, y, z]")?;
        let (width, fade) = (super::num(v, "width", 3.0)?, super::num(v, "fade", 6.0)?);
        // Its hold and its height are two nodes over one footprint.
        let key = format!("{points:?} {width} {fade}");
        let print = match made.get(&key) {
            Some(print) => print.clone(),
            None => {
                let print = Arc::new(Print::new(&points, width, fade)?);
                made.insert(key, print.clone());
                print
            }
        };
        Ok(Corridor { print, height })
    }

    pub fn eval(&self, x: f64, z: f64) -> f64 {
        match (self.print.at(x, z), self.height) {
            (Some((_, height)), true) => height,
            (Some((weight, _)), false) => weight,
            (None, true) => self.print.heights.0,
            (None, false) => 0.0,
        }
    }

    /// The least and most [`Corridor::eval`] can give over a box of columns.
    pub fn span(&self, x: (f64, f64), z: (f64, f64)) -> (f64, f64) {
        if self.height {
            return self.print.heights;
        }
        let (lo, hi) = self.print.bounds();
        let apart = x.1 < lo[0] || x.0 > hi[0] || z.1 < lo[1] || z.0 > hi[1];
        (0.0, if apart { 0.0 } else { 1.0 })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Graph, draft};
    use super::*;
    use blockloom_plugin_sdk::serde_json::{self, json};

    fn graph(terrain: Value, seed: i64) -> Result<Graph, String> {
        let doc = json!({"version": 2, "climate": {"temperature": 0, "moisture": 0},
            "biomes": [{"name": "all", "terrain": terrain, "materials": "stone"}]});
        draft(&doc, seed, &|_| Ok(1), &Default::default())
    }

    fn road(returns: &str) -> Value {
        json!({"type": "corridor", "points": [[0, 20, 0], [30, 26, 40], [90, 22, 60]],
            "width": 5, "fade": 8, "returns": returns})
    }

    /// Rough land that comes to the road's own height under it.
    fn land() -> Value {
        json!({"type": "mix", "inputs": [
            {"type": "sum", "inputs": [34, {"type": "multiply", "inputs": [9, {"type": "noise2d", "scale": 14, "seed": "n"}]},
                {"type": "multiply", "inputs": [-1, {"type": "y"}]}]},
            {"type": "sum", "inputs": [road("height"), {"type": "multiply", "inputs": [-1, {"type": "y"}]}]},
            road("weight")]})
    }

    #[test]
    fn the_ground_meets_the_corridor_on_every_seed() {
        let points = [[0.0, 20.0, 0.0], [30.0, 26.0, 40.0], [90.0, 22.0, 60.0]];
        let print = Print::new(&points, 5.0, 8.0).unwrap();
        for [x, y, z] in points {
            let (weight, height) = print.at(x, z).unwrap();
            assert!(weight > 0.999 && (height - y).abs() < 1e-3, "{height} {y}");
        }
        for seed in [1, 2, 3] {
            let g = graph(land(), seed).unwrap();
            let (mut on, mut off) = (0, 0);
            for z in -20..80 {
                for x in -20..110 {
                    let top = f64::from(g.ground(x, z, [0, 64]).unwrap().top);
                    match print.at(x.into(), z.into()) {
                        Some((w, h)) if w >= 1.0 => {
                            on += 1;
                            assert!((top - h).abs() <= 1.0, "{x} {z}: {top} for {h}");
                        }
                        None => off += usize::from(!(20.0..=26.0).contains(&top)),
                        _ => {}
                    }
                }
            }
            assert!(on > 400 && off > 2000, "{on} {off}");
        }
    }

    /// A page is cut short where a box of columns can't be solid, so what
    /// the box is told must hold for each of its columns.
    #[test]
    fn a_span_holds_every_column_in_it() {
        let mut made = BTreeMap::new();
        for returns in ["weight", "height"] {
            let node = Corridor::read(&road(returns), &mut made).unwrap();
            for bz in -4..8 {
                for bx in -4..10 {
                    let (x, z) = (f64::from(bx) * 13.0, f64::from(bz) * 13.0);
                    let (lo, hi) = node.span((x, x + 13.0), (z, z + 13.0));
                    for n in 0..169 {
                        let v = node.eval(x + f64::from(n % 13), z + f64::from(n / 13));
                        assert!((lo..=hi).contains(&v), "{returns} {v} {lo} {hi}");
                    }
                }
            }
        }
        assert_eq!(made.len(), 1);
    }

    #[test]
    fn a_corridor_that_cannot_be_made_says_why() {
        for (part, why) in [
            (json!({"points": [[0, 0, 0]]}), "2 to 256 points"),
            (json!({"points": "road"}), "lists its points"),
            (json!({"points": [[0, 0, 0], [0, 0, 0]]}), "same"),
            (
                json!({"points": [[0, 0], [9, 9]], "width": 0}),
                "blocks wide",
            ),
            (
                json!({"points": [[0, 0], [9, 9]], "returns": "bank"}),
                "weight or height",
            ),
            (
                json!({"points": [[0, 0, 0], [40000, 0, 0]]}),
                "from its first point",
            ),
        ] {
            let mut node = json!({"type": "corridor"});
            for (k, v) in part.as_object().unwrap() {
                node[k] = v.clone();
            }
            let got = graph(node, 1).err().unwrap_or_default();
            assert!(got.contains(why), "{got} for {why}");
        }
        let far = json!({"type": "corridor", "points": [[1000000, 5, 0], [1000040, 5, 9]]});
        assert!(graph(far, 1).is_ok());
        let _: Value = serde_json::from_str("{}").unwrap();
    }
}
