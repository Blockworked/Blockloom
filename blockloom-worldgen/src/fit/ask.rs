//! The two things a creator asks for: keep this as an example, and match
//! these examples. Both answer with a picture, a few plain lines and the
//! text of one new file, which the editor writes only once it is agreed to.

use super::evidence::{self, Evidence, Frame, Picture, Shown};
use super::keep::{self, Kept, Way};
use super::land::{Land, WATER};
use super::measure::{FINE, Part, Probe};
use super::placing;
use super::recipe::Recipe;
use super::search::{Fit, Ground, Kinds, Place, Search, Sight, UNSEEN, land_of, unsettled};
use super::show::{self, Tile};
use super::stock::{self, Hints};
use super::view::{SKY, View, Watch};
use super::want::{Finished, Gait, Rule, Scope, Verdict, Want, judge};
use crate::graph::Graph;
use crate::graph::prefab::{Prefab, Prefabs};
use crate::{Matter, graph, source};
use serde_json::{self, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// The most examples one match looks at.
const MAX_EXAMPLES: usize = 8;
const MAX_WANTS: usize = 16;
/// The version of a match's record.
const RECORD: u64 = 1;

/// The project's private files, which no game can reach.
pub trait Files {
    fn text(&self, path: &str) -> Result<String, String>;
    fn picture(&self, path: &str) -> Result<Picture, String>;
    /// An asset's text, for a graph to start from.
    fn asset(&self, path: &str) -> Result<String, String>;
    /// The prefabs `paths` name, read for the world they go in.
    fn prefabs(&self, paths: &[String]) -> Result<Prefabs, String>;
}

/// The world land is made for. Each kind of world answers for itself, so
/// taking an example and matching one never have to know what it is.
pub trait World: Sync {
    fn seed(&self) -> i64;
    /// The graph it generates from today, or nothing.
    fn graph_file(&self) -> &str;
    /// What a material's name stands for here.
    fn resolve(&self, name: &str) -> Result<Matter, String>;
    fn kinds(&self) -> Kinds;
    /// How each thing looks from far off, sRGB by name.
    fn colours(&self) -> BTreeMap<String, [u8; 3]>;
    /// The heights it spans, first and one past the last.
    fn within(&self) -> [i32; 2];
    /// An example of the world as it stands, edits by hand included.
    fn take(&self, wish: &Wish) -> Result<Evidence, String>;
    /// Compiles a finished graph the way the world itself will.
    fn compile(&self, text: &str, prefabs: &Prefabs) -> Result<Graph, String>;
    /// The land one seed of a finished graph ends up as, for rules to be
    /// checked on.
    fn finish<'a>(
        &'a self,
        text: &str,
        graph: Graph,
        seed: i64,
        place: &'a Place<'a>,
    ) -> Result<Box<dyn Finished + 'a>, String>;
}

/// The part of a world to look at, and how.
pub struct Wish {
    /// First and last column.
    pub area: [[i32; 2]; 2],
    pub every: i32,
    /// Things that stand on the land rather than being part of it; empty
    /// to have them worked out.
    pub things: Vec<String>,
    pub stamps: Vec<(String, Arc<Prefab>)>,
    pub note: String,
}

fn int(v: &Value, key: &str, default: i64) -> Result<i32, String> {
    let n = match &v[key] {
        Value::Null => default,
        n => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
            .ok_or_else(|| format!("{key} is a whole number"))?,
    };
    i32::try_from(n).map_err(|_| format!("{key} is too large"))
}

fn number(v: &Value, key: &str, default: f64) -> Result<f64, String> {
    match &v[key] {
        Value::Null => Ok(default),
        n => n
            .as_f64()
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("{key} is a number")),
    }
}

fn word<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("").trim()
}

fn words(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}

fn cell(v: &Value, what: &str) -> Result<[i32; 3], String> {
    let a = v.as_array().filter(|a| a.len() == 3);
    let a = a.ok_or_else(|| format!("{what} is a place: x, y and z"))?;
    let mut out = [0; 3];
    for (o, n) in out.iter_mut().zip(a) {
        *o = n
            .as_f64()
            .filter(|n| n.abs() < 1e9)
            .ok_or_else(|| format!("{what} is a place: x, y and z"))?
            .round() as i32;
    }
    Ok(out)
}

fn colour(text: &str) -> Result<[u8; 3], String> {
    let hex = text.trim().trim_start_matches('#');
    let byte = |n: usize| {
        hex.get(n..n + 2)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
    };
    match (byte(0), byte(2), byte(4)) {
        (Some(r), Some(g), Some(b)) if hex.len() == 6 || hex.len() == 8 => Ok([r, g, b]),
        _ => Err(format!("{text} is not a colour: write it as #rrggbb")),
    }
}

fn paint(world: &dyn World, water: Option<&str>) -> impl Fn(&str) -> [u8; 3] {
    let of = world.colours();
    let wet = water
        .and_then(|w| of.get(w).copied())
        .or_else(|| of.get(WATER).copied())
        .unwrap_or([0x3f, 0x76, 0xc4]);
    move |name: &str| match name {
        WATER => wet,
        name => of.get(name).copied().unwrap_or([0xa0, 0x7a, 0xb8]),
    }
}

fn legend(v: &Value, cover: &str) -> Result<Vec<(String, [u8; 3])>, String> {
    list(v, "legend")
        .iter()
        .map(|e| {
            let name = word(e, "block");
            if name.is_empty() {
                return Err(format!(
                    "each colour of a legend names a {cover}, water or sky"
                ));
            }
            Ok((name.to_string(), colour(word(e, "color"))?))
        })
        .collect()
}

fn percent(v: f64) -> String {
    format!("{:.0}%", v * 100.0)
}

/// Keeps an example: `from` says where it comes from.
pub fn capture(world: &dyn World, args: &Value, files: &dyn Files) -> Result<Value, String> {
    let from = &args["from"];
    let ground = world.kinds().ground;
    let unit = ground.unit;
    let note = word(args, "note").to_string();
    let area = || -> Result<[[i32; 2]; 2], String> {
        Ok([
            [int(from, "x0", 0)?, int(from, "z0", 0)?],
            [int(from, "x1", 159)?, int(from, "z1", 159)?],
        ])
    };
    let plain = |source: &str, assumed: Vec<String>, shown: Shown| Evidence {
        source: source.into(),
        note: note.clone(),
        assumed,
        shown,
        soil: BTreeMap::new(),
        rock: None,
        water: None,
        stamps: Vec::new(),
    };
    let frame = |p: &str| -> Result<(Picture, Frame), String> {
        let every = int(from, "every", 2)?.max(1);
        let frame = Frame {
            origin: [int(from, "x0", 0)?, int(from, "z0", 0)?],
            scale: every,
            width: int(from, "width", 256)?,
        };
        Ok((files.picture(p)?, frame))
    };
    let wide = |assumed: &mut Vec<String>| {
        assumed.push(format!(
            "the picture is {} {unit}s wide, north up",
            from["width"].as_i64().unwrap_or(256)
        ));
    };
    let heights = |path: &str, assumed: &mut Vec<String>| -> Result<Land, String> {
        let (p, frame) = frame(path)?;
        let (dark, light) = (from["black"].as_f64(), from["white"].as_f64());
        let relief = number(from, "relief", 32.0)?;
        match (dark, light) {
            (Some(a), Some(b)) => {
                assumed.push(format!("black is height {a} and white is height {b}"));
            }
            _ => assumed.push(format!(
                "white lies {relief} {unit}s over black; how high the land lies is unknown"
            )),
        }
        evidence::from_heights(&p, &frame, dark, light, relief)
    };
    let evidence = match word(from, "kind") {
        "world" => {
            let paths = words(&from["stamps"]);
            let prefabs = files.prefabs(&paths)?;
            world.take(&Wish {
                area: area()?,
                every: int(from, "every", 1)?,
                things: words(&from["things"]),
                stamps: prefabs.into_iter().collect(),
                note: note.clone(),
            })?
        }
        "graph" => {
            let path = word(from, "file");
            let text = files.asset(path)?;
            let prefabs = files.prefabs(&graph::prefab::paths(&text))?;
            let seed = match word(from, "seed") {
                "" => world.seed(),
                s => s.parse().map_err(|_| "the seed is a whole number")?,
            };
            let doc = source::read(&text)?.value;
            let block = |name: &str| world.resolve(name);
            let graph = graph::draft(&doc, seed, &block, &prefabs)?;
            let kinds = world.kinds();
            let place = Place {
                block: &block,
                prefabs: &prefabs,
                kinds: &kinds,
                within: world.within(),
            };
            let [lo, hi] = area()?;
            let size = [0, 1].map(|a| (hi[a] - lo[a] + 1).max(0) as usize);
            if size
                .iter()
                .any(|n| !(16..=super::land::MAX_SIDE).contains(n))
            {
                return Err("an example is 16 to 512 columns on each side".into());
            }
            plain(
                "graph",
                vec![format!("grown from seed {seed}")],
                Shown::Land(land_of(&graph, seed, lo, size, 1, &place)),
            )
        }
        "heights" => {
            let mut assumed = Vec::new();
            wide(&mut assumed);
            let land = heights(word(from, "picture"), &mut assumed)?;
            plain("heights", assumed, Shown::Land(land))
        }
        "map" => {
            let mut assumed = Vec::new();
            wide(&mut assumed);
            let (p, frame) = frame(word(from, "picture"))?;
            let map = evidence::from_map(&p, &frame, &legend(from, ground.cover)?)?;
            let land = match word(from, "heights") {
                "" => map,
                path => evidence::join(heights(path, &mut assumed)?, map)?,
            };
            plain("map", assumed, Shown::Land(land))
        }
        "view" => {
            let across = number(from, "across", 70.0)?;
            let horizon = number(from, "horizon", 50.0)?;
            let eye = number(from, "eye", 2.0)?;
            if !(10.0..=150.0).contains(&across) || !(0.0..=100.0).contains(&horizon) {
                return Err(
                    "a view is 10 to 150 degrees across, its horizon 0 to 100% of the way down"
                        .into(),
                );
            }
            let v = View::from_picture(
                &files.picture(word(from, "picture"))?,
                &legend(from, ground.cover)?,
                across,
                horizon / 100.0,
                eye.clamp(0.1, 500.0),
            )?;
            plain(
                "view",
                vec![
                    format!(
                        "the view is {across} degrees across from {eye} {unit}s up, level at {horizon}% of the way down"
                    ),
                    "the picture's perspective is that of an ordinary lens".into(),
                    "how big anything in it is can't be told from one picture".into(),
                ],
                Shown::View(v),
            )
        }
        other => return Err(format!("no kind of example called {other}")),
    };
    let text = evidence.write();
    let paint = paint(world, evidence.water.as_deref());
    let mut lines = describe(&evidence, ground);
    lines.push("It stays with the project under references and never ships with a game.".into());
    let tile = match &evidence.shown {
        Shown::Land(land) => show::map(land, 256, &paint),
        Shown::View(v) => show::view(v, 192, &paint),
    };
    Ok(json!({
        "picture": show::sheet(&[vec![tile]]),
        "summary": lines.join("\n"),
        "output": text,
    }))
}

/// An example in a few lines.
fn describe(e: &Evidence, words: Ground) -> Vec<String> {
    let unit = words.unit;
    let mut lines = Vec::new();
    match &e.shown {
        Shown::View(v) => {
            let line: Vec<f64> = v.skyline.iter().flatten().copied().collect();
            let mean = line.iter().sum::<f64>() / line.len().max(1) as f64;
            lines.push(format!(
                "A view whose skyline stands {mean:.0} degrees over the horizon."
            ));
            let shares: Vec<String> = v
                .shares
                .iter()
                .map(|(k, s)| format!("{k} {}", percent(*s)))
                .collect();
            lines.push(format!("Ground in view: {}.", shares.join(", ")));
        }
        Shown::Land(land) => {
            let seen = land
                .spots
                .iter()
                .filter(|s| s.height.is_some() || s.cover.is_some())
                .count();
            let known = seen as f64 / land.spots.len() as f64;
            lines.push(format!(
                "{} by {} {unit}s{}.",
                land.size[0] as i32 * land.scale,
                land.size[1] as i32 * land.scale,
                if known < 0.995 {
                    format!(", {} of it known", percent(known))
                } else {
                    String::new()
                }
            ));
            let mut heights: Vec<f64> = land.spots.iter().filter_map(|s| s.height).collect();
            if !heights.is_empty() {
                heights.sort_by(f64::total_cmp);
                let (lo, hi) = (heights[0], heights[heights.len() - 1]);
                lines.push(match land.level {
                    true if words.smooth => {
                        format!("Ground from {lo:.0} to {hi:.0} {unit}s up.")
                    }
                    true => format!("Ground from Y {lo:.0} to {hi:.0}."),
                    false => format!("Ground rises and falls by {:.0}.", hi - lo),
                });
            }
            let mut count = vec![0usize; land.names.len()];
            for c in land.spots.iter().filter_map(|s| s.cover) {
                count[c as usize] += 1;
            }
            let covered: usize = count.iter().sum();
            if covered > 0 {
                let mut order: Vec<usize> = (0..count.len()).collect();
                order.sort_by_key(|n| std::cmp::Reverse(count[*n]));
                let shares: Vec<String> = order
                    .iter()
                    .take(6)
                    .map(|n| {
                        format!(
                            "{} {}",
                            land.names[*n],
                            percent(count[*n] as f64 / covered as f64)
                        )
                    })
                    .collect();
                lines.push(format!("Covered by {}.", shares.join(", ")));
            }
            match &land.marks {
                None => lines.push("What stands on it is unknown.".into()),
                Some(m) if m.is_empty() => lines.push("Nothing stands on it.".into()),
                Some(m) => {
                    let all: Vec<String> = m
                        .iter()
                        .map(|(k, m)| format!("{} {k}", m.at.len()))
                        .collect();
                    lines.push(format!("Standing on it: {}.", all.join(", ")));
                }
            }
        }
    }
    let mut stamps: BTreeMap<&str, usize> = BTreeMap::new();
    for s in &e.stamps {
        *stamps.entry(&s.stamp).or_default() += 1;
    }
    for (path, n) in stamps {
        lines.push(format!(
            "Found {path} {n} time{}.",
            if n == 1 { "" } else { "s" }
        ));
    }
    for a in &e.assumed {
        lines.push(format!("Taken for granted: {a}."));
    }
    lines
}

fn want(v: &Value) -> Result<Want, String> {
    let area = || -> Result<[[i32; 2]; 2], String> {
        Ok([
            [int(v, "x0", 0)?, int(v, "z0", 0)?],
            [int(v, "x1", 127)?, int(v, "z1", 127)?],
        ])
    };
    let range = |most: f64| -> Result<[f64; 2], String> {
        Ok([number(v, "least", 0.0)?, number(v, "most", most)?])
    };
    let rule = match word(v, "rule") {
        "ground" => Rule::Cover {
            block: word(v, "block").to_string(),
            area: area()?,
            share: range(100.0)?,
        },
        "water" => Rule::Water {
            area: area()?,
            share: range(100.0)?,
        },
        "height" => Rule::Height {
            area: area()?,
            between: [number(v, "least", 0.0)?, number(v, "most", 256.0)?],
        },
        "count" => Rule::Count {
            what: word(v, "block").to_string(),
            area: area()?,
            many: range(1e6)?,
        },
        "flat_spot" => Rule::Flat {
            at: [int(v, "x", 0)?, int(v, "z", 0)?],
            near: int(v, "within", 48)?,
            side: int(v, "size", 9)?,
            uneven: int(v, "uneven", 1)?,
        },
        "route" => Rule::Route {
            from: [int(v, "from_x", 0)?, int(v, "from_z", 0)?],
            to: [int(v, "to_x", 64)?, int(v, "to_z", 0)?],
            gait: Gait::default(),
        },
        "clear" => {
            let (a, b) = (cell(&v["from"], "from")?, cell(&v["to"], "to")?);
            Rule::Clear {
                from: [0, 1, 2].map(|n| a[n].min(b[n])),
                to: [0, 1, 2].map(|n| a[n].max(b[n])),
            }
        }
        other => return Err(format!("no rule called {other}")),
    };
    Ok(Want {
        rule,
        must: v["must"].as_bool().unwrap_or(true),
        scope: match word(v, "seeds") {
            "world" => Scope::World,
            _ => Scope::Every,
        },
    })
}

struct Example {
    path: String,
    digest: String,
    evidence: Evidence,
    job: Job,
}

/// What an example is for.
#[derive(Clone, Copy, PartialEq)]
enum Job {
    /// Its land is matched and its stamps are placed the same way.
    Fit,
    /// Only its stamps count.
    Stamps,
    /// Neither: it tells how well the result carries over.
    Check,
}

impl Example {
    fn is(&self, job: Job) -> bool {
        self.job == job
    }
}

/// Which of the finished fits a creator is shown.
struct Match {
    fit: Fit,
    text: String,
    /// Against the examples it was fitted to, on seeds it was not.
    near: (f64, Vec<(Part, f64)>),
    /// Against examples it never saw.
    held: Option<f64>,
    verdicts: Vec<Verdict>,
    counts: Vec<f64>,
}

impl Match {
    fn passes(&self, wants: &[Want]) -> bool {
        self.verdicts
            .iter()
            .zip(wants)
            .all(|(v, w)| !w.must || matches!(v, Verdict::Held(_)))
    }
}

/// The columns a match may read, by how hard it is asked to look.
fn budget(effort: &str) -> u64 {
    match effort {
        "quick" => 1_500_000,
        "thorough" => 16_000_000,
        _ => 5_000_000,
    }
}

/// Fits a recipe to the examples and rules `args` names.
pub fn fit(world: &dyn World, args: &Value, files: &dyn Files) -> Result<Value, String> {
    let again = match word(args, "again") {
        "" => None,
        path => Some(record(&files.text(path)?)?),
    };
    // An earlier match's own ask, with only which match to write new.
    let ask = match &again {
        Some(old) => {
            let mut ask = old["ask"].clone();
            ask["pick"] = args["pick"].clone();
            ask["name"] = args["name"].clone();
            ask
        }
        None => args.clone(),
    };
    let kinds = world.kinds();
    let mut notes: Vec<String> = Vec::new();
    let mut examples = Vec::new();
    let listed = list(&ask, "examples");
    if listed.len() > MAX_EXAMPLES {
        return Err(format!("a match looks at up to {MAX_EXAMPLES} examples"));
    }
    let renames: Vec<(String, String)> = list(&ask, "blocks")
        .iter()
        .map(|b| (word(b, "example").to_string(), word(b, "use").to_string()))
        .filter(|(a, b)| !a.is_empty() && !b.is_empty())
        .collect();
    for (n, e) in listed.iter().enumerate() {
        let path = word(e, "file");
        if path.is_empty() {
            return Err(format!("example {} names no file: pick a .blockref", n + 1));
        }
        let text = files.text(path)?;
        let digest = format!("{:016x}", crate::revision(&text));
        if let Some(old) = &again
            && list(old, "examples")
                .iter()
                .any(|o| word(o, "file") == path && word(o, "digest") != digest)
        {
            notes.push(format!("{path} changed since that match was made"));
        }
        let mut evidence = Evidence::read(&text).map_err(|e| format!("{path}: {e}"))?;
        rename(&mut evidence, &renames, &kinds);
        examples.push(Example {
            path: path.to_string(),
            digest,
            evidence,
            job: match word(e, "use") {
                "check" => Job::Check,
                "stamps" => Job::Stamps,
                _ => Job::Fit,
            },
        });
    }
    let mut wants = list(&ask, "wants")
        .iter()
        .map(want)
        .collect::<Result<Vec<_>, _>>()?;
    let kept = list(&ask, "hold")
        .iter()
        .map(|k| {
            let (a, b) = (cell(&k["from"], "from")?, cell(&k["to"], "to")?);
            Ok(Kept {
                from: [0, 1, 2].map(|n| a[n].min(b[n])),
                to: [0, 1, 2].map(|n| a[n].max(b[n])),
                ease: int(k, "ease", 12)?.clamp(1, 256),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let ways = list(&ask, "ways")
        .iter()
        .map(|w| {
            let points = list(w, "points")
                .iter()
                .map(|p| cell(p, "points"))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Way {
                points,
                width: int(w, "width", 3)?.clamp(1, 64),
                ease: int(w, "ease", 8)?.clamp(1, 256),
                block: Some(word(w, "block").to_string()).filter(|b| !b.is_empty()),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    wants.extend(kept.iter().map(Kept::want));
    wants.extend(ways.iter().map(Way::want));
    if wants.len() > MAX_WANTS {
        return Err(format!("a match keeps up to {MAX_WANTS} rules and places"));
    }
    if examples.iter().all(|e| e.is(Job::Check)) && wants.is_empty() {
        return Err("give it an example to match or a rule to keep".into());
    }

    let within = world.within();
    let block = |name: &str| world.resolve(name);
    let start = word(&ask, "start");
    let file = word(&ask, "file");
    let mut paths: Vec<String> = Vec::new();
    let base = match start {
        "file" => {
            let path = match file {
                "" => world.graph_file(),
                path => path,
            };
            if path.is_empty() {
                return Err(
                    "pick the .blockgen to start from: this world has none of its own".into(),
                );
            }
            let text = files.asset(path)?;
            paths.extend(graph::prefab::paths(&text));
            Some((path.to_string(), text))
        }
        _ => None,
    };
    let stamps_wanted = ask["stamps"].as_bool().unwrap_or(true);
    if stamps_wanted {
        for e in examples.iter().filter(|e| !e.is(Job::Check)) {
            paths.extend(e.evidence.stamps.iter().map(|s| s.stamp.clone()));
        }
    }
    paths.sort();
    paths.dedup();
    let prefabs = files.prefabs(&paths)?;
    let place = Place {
        block: &block,
        prefabs: &prefabs,
        kinds: &kinds,
        within,
    };
    for w in &wants {
        w.rule.check(&place)?;
    }

    // Land to fit and land to check with, never the same columns.
    let (mut fitted, mut held): (Vec<Sight>, Vec<Sight>) = (Vec::new(), Vec::new());
    let mut finer: Vec<Sight> = Vec::new();
    let any_check = examples.iter().any(|e| e.is(Job::Check));
    let mut split = false;
    for e in examples.iter().filter(|e| !e.is(Job::Stamps)) {
        let sight = |land: &Land, side: Option<usize>| -> Result<Sight, String> {
            let probe = match side {
                Some(side) => Probe::with(land, side),
                None => Probe::new(land),
            };
            Ok(Sight::Land(Box::new(
                probe.map_err(|why| format!("{}: {why}", e.path))?,
            )))
        };
        match &e.evidence.shown {
            Shown::View(v) => {
                let watch = Sight::View(Box::new(Watch::new(v)));
                match e.is(Job::Check) {
                    true => held.push(watch),
                    false => {
                        finer.push(watch.clone());
                        fitted.push(watch);
                    }
                }
            }
            Shown::Land(land) if e.is(Job::Check) => held.push(sight(land, Some(FINE))?),
            Shown::Land(land) => match land.hold_back().filter(|_| !any_check) {
                Some((near, far)) => {
                    split = true;
                    fitted.push(sight(&near, None)?);
                    finer.push(sight(&near, Some(FINE))?);
                    held.push(sight(&far, Some(FINE))?);
                }
                None => {
                    fitted.push(sight(land, None)?);
                    finer.push(sight(land, Some(FINE))?);
                }
            },
        }
        if let Some(land) = e.evidence.land().filter(|_| e.is(Job::Fit))
            && leans(land) > 0.5
        {
            notes.push(format!(
                "{} slopes one way from end to end; a recipe repeats in every direction and can't hold that slope",
                e.path
            ));
        }
    }
    if split {
        notes.push(
            "a third of each example was held back to check with, since none was given for that"
                .into(),
        );
    }
    fitted.extend(wants.iter().filter_map(|w| Sight::wish(w, kinds.ground)));

    let keep_names = words(&ask["keep"]);
    let recipes = match &base {
        Some((path, text)) => {
            let recipe = Recipe::read(path, text, &keep_names, &block, &prefabs)
                .map_err(|why| format!("{path}: {why}"))?;
            if recipe.knobs.is_empty() {
                return Err(format!(
                    "{path} has no number to turn: expose one on the graph board, or leave fewer under keep"
                ));
            }
            vec![recipe]
        }
        None => stocked(start, &examples, &kinds, &place, &keep_names)?,
    };

    let mut search = Search::new(&place, &recipes, &fitted, budget(word(&ask, "effort")));
    let mut fits = match fitted.is_empty() {
        // Nothing pulls at the land, so there is nothing to look for.
        true => vec![Fit {
            recipe: 0,
            at: recipes[0].start(),
            miss: 0.0,
            span: vec![[0.0, 1.0]; recipes[0].knobs.len()],
        }],
        false => search.run(),
    };
    search.pick(&mut fits);
    if fits.is_empty() {
        return Err(
            "none of the recipes made land in this world: check its blocks and height".into(),
        );
    }

    // Rules for stamps come from the example, not from the fit.
    let shown: Vec<(&Land, &[evidence::Stamped])> = examples
        .iter()
        .filter(|e| !e.is(Job::Check) && stamps_wanted)
        .filter_map(|e| Some((e.evidence.land()?, e.evidence.stamps.as_slice())))
        .collect();
    let (mut rules, left) = placing::infer(&shown, &prefabs, kinds.ground);
    for rule in &mut rules {
        // A village from other land knows nothing of how high this one is.
        let here = |e: &&Example| e.evidence.stamps.iter().any(|s| s.stamp == rule.stamp);
        if !examples.iter().filter(|e| e.is(Job::Fit)).any(|e| here(&e)) {
            rule.floor = None;
        }
    }
    notes.extend(left);
    let size = shown
        .iter()
        .max_by_key(|(_, s)| s.len())
        .map(|(l, _)| l.size.map(|n| n as i32 * l.scale));

    let finish = |fit: Fit| -> Result<Match, String> {
        let recipe = &recipes[fit.recipe];
        let mut text = recipe.write(&fit.at)?;
        text = placing::write(&text, &rules, within)?;
        text = keep::write(&text, &kept, &ways)?;
        let doc = source::read(&text)?.value;
        let make = |seed: i64| graph::draft(&doc, seed, &block, &prefabs);
        let near = search
            .check((fit.recipe, &fit.at), &finer, &UNSEEN)
            .unwrap_or_default();
        let held = search
            .check((fit.recipe, &fit.at), &held, &UNSEEN)
            .filter(|_| !held.is_empty())
            .map(|h| h.0);
        let verdicts = wants
            .iter()
            .map(|w| {
                let finish = |seed: i64| world.finish(&text, make(seed)?, seed, &place);
                judge(w, world.seed(), &finish, &place)
            })
            .collect();
        let counts = match size {
            Some(size) if !rules.is_empty() => {
                placing::counts(&make, &rules, size, &UNSEEN, &place)?
            }
            _ => Vec::new(),
        };
        Ok(Match {
            fit,
            text,
            near,
            held,
            verdicts,
            counts,
        })
    };
    // Fits that came out much the same are one answer.
    let mut distinct: Vec<Fit> = Vec::new();
    for f in fits {
        let same = distinct
            .iter()
            .any(|d| d.recipe == f.recipe || recipes[d.recipe].name == recipes[f.recipe].name);
        if !same && distinct.len() < 3 {
            distinct.push(f);
        }
    }
    let mut matches = Vec::new();
    for f in distinct {
        matches.push(finish(f)?);
    }
    // One that keeps every must comes before one that measures closer.
    matches.sort_by_key(|m| !m.passes(&wants));

    let picked = (int(&ask, "pick", 1)?.max(1) as usize - 1).min(matches.len() - 1);
    let best = &matches[picked];
    let passes = best.passes(&wants);
    let plain = {
        let recipe = &recipes[best.fit.recipe];
        search
            .check((best.fit.recipe, &recipe.start()), &finer, &UNSEEN)
            .map(|p| p.0)
    };

    let compiled = {
        let prefabs = files.prefabs(&graph::prefab::paths(&best.text))?;
        world.compile(&best.text, &prefabs)?
    };
    let generator = format!("{:016x}", compiled.generator_id());
    let water = examples.iter().find_map(|e| e.evidence.water.as_deref());
    let paint = paint(world, water);
    let picture = sheet(&examples, &matches, picked, world.seed(), &place, &paint)?;
    let title = |m: &Match| title(&recipes[m.fit.recipe], &base);

    let has_examples = fitted.iter().any(Sight::is_example);
    let mut lines = Vec::new();
    if !passes {
        lines.push("No match keeps every rule, so there is nothing to create.".to_string());
    }
    if has_examples {
        lines.push(format!(
            "{}: {} on seeds it was not fitted on.",
            title(best),
            close(best.near.0)
        ));
        let parts: Vec<String> = best
            .near
            .1
            .iter()
            .map(|(p, m)| format!("{} {m:.1}", p.name()))
            .collect();
        lines.push(format!(
            "How far off, where 1 is what another seed of the same land would be: {}.",
            parts.join(", ")
        ));
        if let Some(h) = best.held {
            lines.push(format!("Against the land held back: {h:.1}."));
        }
        if let Some(p) = plain {
            lines.push(format!("Before fitting: {p:.1}."));
        }
    } else {
        lines.push(match fitted.is_empty() {
            true => format!("{}, its numbers as they were.", title(best)),
            false => format!("{}, fitted to the rules alone.", title(best)),
        });
    }
    for (w, v) in wants.iter().zip(&best.verdicts) {
        let rule = w.rule.say(kinds.ground);
        lines.push(match v {
            Verdict::Held(n) => format!("Kept on {n} of {n} seeds looked at: {rule}."),
            Verdict::Failed { seed, why } => format!(
                "{} on seed {seed}: {rule}; {why}.",
                if w.must { "BROKEN" } else { "Missed" }
            ),
            Verdict::Untold(why) => format!("UNKNOWN: {rule}; {why}."),
        });
    }
    let recipe = &recipes[best.fit.recipe];
    let (mut turned, mut open) = (Vec::new(), Vec::new());
    for ((k, u), s) in recipe.knobs.iter().zip(&best.fit.at).zip(&best.fit.span) {
        let v = k.at(*u);
        if unsettled(*s) && has_examples {
            open.push(k.name.clone());
        }
        if v != k.value || recipe.stock {
            turned.push(match recipe.stock {
                true => format!("{} {}", k.name, k.spell(v)),
                false => format!("{} {} to {}", k.name, k.spell(k.value), k.spell(v)),
            });
        }
    }
    if !turned.is_empty() {
        lines.push(format!("Numbers: {}.", turned.join(", ")));
    }
    if !open.is_empty() {
        lines.push(format!(
            "The examples don't settle {}: tune by eye.",
            open.join(", ")
        ));
    }
    let guessed: Vec<&str> = recipe
        .knobs
        .iter()
        .filter(|k| k.guessed && !recipe.stock && !fitted.is_empty())
        .map(|k| k.name.as_str())
        .collect();
    if !guessed.is_empty() {
        lines.push(format!(
            "Taken for granted: how far {} may turn, since the graph gives no range.",
            guessed.join(", ")
        ));
    }
    for (n, r) in rules.iter().enumerate() {
        lines.push(format!("Placed: {}.", r.say(kinds.ground)));
        if let Some(got) = best.counts.get(n) {
            let fits = (r.likely.0..=r.likely.1).contains(got);
            lines.push(format!(
                "That gives {got:.1} in land as big as the example, {} the {:.0} to {:.0} its {} make likely.",
                if fits { "within" } else { "outside" },
                r.likely.0,
                r.likely.1,
                r.seen
            ));
        }
    }
    for (n, m) in matches.iter().enumerate().filter(|(n, _)| *n != picked) {
        lines.push(format!(
            "Match {} instead: {}, {}{}.",
            n + 1,
            title(m),
            close(m.near.0),
            if m.passes(&wants) {
                ""
            } else {
                ", breaks a rule"
            }
        ));
    }
    let assumed: BTreeSet<&String> = examples.iter().flat_map(|e| &e.evidence.assumed).collect();
    for a in assumed {
        lines.push(format!("Taken for granted: {a}."));
    }
    for n in &notes {
        lines.push(format!("Note: {n}."));
    }
    let tried = search.ledger.tried.load(Ordering::Relaxed);
    let columns = search.ledger.columns.load(Ordering::Relaxed);
    lines.push(format!(
        "Looked at {columns} columns in {tried} tries; the same ask gives the same answer."
    ));

    let mut asked = ask.clone();
    if let Some(map) = asked.as_object_mut() {
        map.remove("$project");
        map.remove("again");
        map.remove("name");
    }
    let record = json!({
        "version": RECORD,
        "ask": asked,
        "examples": examples.iter().map(|e| json!({"file": e.path, "digest": e.digest})).collect::<Vec<_>>(),
        "generator": generator,
        "seed": world.seed().to_string(),
        "result": lines,
    });
    let record =
        serde_json::to_string_pretty(&crate::sorted(record)).map_err(|e| e.to_string())? + "\n";
    let mut answer = json!({
        "picture": picture,
        "summary": lines.join("\n"),
        "generator": generator,
        "matches": matches.iter().map(|m| json!({
            "kind": recipes[m.fit.recipe].name,
            "off": (m.near.0 * 1000.0).round() / 1000.0,
            "held": m.held.map(|h| (h * 1000.0).round() / 1000.0),
            "keeps": m.passes(&wants),
        })).collect::<Vec<_>>(),
        "output": Value::Null,
    });
    if passes {
        answer["output"] = best.text.clone().into();
        answer["record"] = record.into();
    }
    Ok(answer)
}

fn title(recipe: &Recipe, base: &Option<(String, String)>) -> String {
    match base {
        Some((path, _)) => path.clone(),
        None => stock::KINDS.iter().find(|(k, _)| *k == recipe.name).map_or(
            recipe.name.clone(),
            |(_, say)| {
                let mut say = say.to_string();
                say[..1].make_ascii_uppercase();
                say
            },
        ),
    }
}

/// How close `miss` is, in words.
fn close(miss: f64) -> String {
    let word = match miss {
        m if m < 1.1 => "as close as another seed of the same land",
        m if m < 1.8 => "close",
        m if m < 3.0 => "only roughly alike",
        _ => "not alike",
    };
    format!("{word} ({miss:.1})")
}

/// Reads an earlier match's record.
fn record(text: &str) -> Result<Value, String> {
    let doc = source::read(text)
        .map_err(|e| format!("not a match record ({e})"))?
        .value;
    if doc["version"].as_u64() != Some(RECORD) || !doc["ask"].is_object() {
        return Err("this match record is from another version: ask again by hand".into());
    }
    Ok(doc)
}

/// Gives what an example shows the names this world has for it: the ones
/// asked for, then its own spelling of the rest.
fn rename(e: &mut Evidence, renames: &[(String, String)], kinds: &Kinds) {
    let to = |name: &mut String| {
        if let Some((_, new)) = renames.iter().find(|(old, _)| old == name) {
            *name = new.clone();
        }
        if name != WATER
            && let Some(own) = kinds.called(name)
        {
            *name = own.to_string();
        }
    };
    if let Shown::Land(land) = &mut e.shown {
        land.names.iter_mut().for_each(to);
        // Two names may have become one.
        let mut first: BTreeMap<String, u16> = BTreeMap::new();
        let into: Vec<u16> = land
            .names
            .iter()
            .enumerate()
            .map(|(n, name)| *first.entry(name.clone()).or_insert(n as u16))
            .collect();
        for s in &mut land.spots {
            s.cover = s.cover.map(|c| into[c as usize]);
        }
        if let Some(marks) = &mut land.marks {
            *marks = std::mem::take(marks)
                .into_iter()
                .map(|(mut name, mut m)| {
                    to(&mut name);
                    if let Some((c, _)) = &mut m.crown {
                        to(c);
                    }
                    (name, m)
                })
                .collect();
        }
    }
    if let Shown::View(v) = &mut e.shown {
        let mut shares: BTreeMap<String, f64> = BTreeMap::new();
        for (mut name, s) in std::mem::take(&mut v.shares) {
            to(&mut name);
            *shares.entry(name).or_default() += s;
        }
        v.shares = shares;
    }
    e.soil = std::mem::take(&mut e.soil)
        .into_iter()
        .map(|(mut k, (mut b, n))| {
            to(&mut k);
            to(&mut b);
            (k, (b, n))
        })
        .collect();
    e.rock.iter_mut().for_each(to);
    e.water.iter_mut().for_each(to);
}

/// How much of the land's rise and fall one straight slope explains.
fn leans(land: &Land) -> f64 {
    let mut n = 0.0;
    let mut s = [0.0; 3];
    let step = (land.size[0] / 48).max(1);
    let points = || {
        (0..land.size[1]).step_by(step).flat_map(move |z| {
            (0..land.size[0])
                .step_by(step)
                .filter_map(move |x| Some([x as f64, z as f64, land.at(x, z).height?]))
        })
    };
    for p in points() {
        n += 1.0;
        for (s, v) in s.iter_mut().zip(p) {
            *s += v;
        }
    }
    if n < 64.0 {
        return 0.0;
    }
    let m = s.map(|s| s / n);
    let (mut xx, mut zz, mut xz, mut xh, mut zh, mut hh) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for p in points() {
        let [x, z, h] = [0, 1, 2].map(|k| p[k] - m[k]);
        xx += x * x;
        zz += z * z;
        xz += x * z;
        xh += x * h;
        zh += z * h;
        hh += h * h;
    }
    let det = xx * zz - xz * xz;
    if det <= 0.0 || hh / n < 1.0 {
        return 0.0;
    }
    let (a, b) = ((xh * zz - zh * xz) / det, (zh * xx - xh * xz) / det);
    (a * xh + b * zh) / hh
}

/// The kinds of land that ship with the tool, dressed in what the examples
/// show.
fn stocked(
    start: &str,
    examples: &[Example],
    kinds: &Kinds,
    place: &Place,
    keep: &[String],
) -> Result<Vec<Recipe>, String> {
    let kind = |k: &str| start.is_empty() || start == "any" || start == k;
    if !stock::KINDS.iter().any(|(k, _)| kind(k)) {
        return Err(format!("no kind of land called {start}"));
    }
    let known = |name: &str| kinds.called(name).is_some();
    let lands: Vec<&Example> = examples
        .iter()
        .filter(|e| e.is(Job::Fit) && e.evidence.land().is_some())
        .collect();
    // Heights and covers may come from two pictures; each speaks for what
    // it shows.
    let covered = lands.iter().find(|e| {
        e.evidence
            .land()
            .is_some_and(|l| l.spots.iter().any(|s| s.cover.is_some()))
    });
    let risen = lands.iter().find(|e| {
        e.evidence
            .land()
            .is_some_and(|l| l.spots.iter().any(|s| s.height.is_some()))
    });
    let empty = Land {
        size: [0, 0],
        scale: 1,
        ..Land::default()
    };
    let solid = |name: &str, or: usize| -> Result<String, String> {
        if let Some(own) = kinds.called(name) {
            return Ok(own.to_string());
        }
        let solids = kinds
            .of
            .iter()
            .filter(|(n, wet)| !n.is_empty() && !wet && n != "air");
        solids
            .clone()
            .nth(or)
            .or_else(|| solids.clone().next())
            .map(|k| k.0.clone())
            .ok_or_else(|| format!("this world has no {} to make land of", kinds.ground.cover))
    };
    let mut blocks = Vec::new();
    if let Some(e) = covered {
        let land = e.evidence.land().unwrap_or(&empty);
        blocks = stock::blocks(land, &e.evidence.soil, e.evidence.rock.as_deref());
        if let Some(water) = &e.evidence.water {
            for b in &mut blocks {
                b.water = b.water.as_ref().map(|_| water.clone());
            }
        }
    }
    if blocks.is_empty() {
        // A view, or bare heights: the commonest ground in view, or the
        // world's own usual blocks.
        let mut seen: Vec<(&String, f64)> = examples
            .iter()
            .filter_map(|e| match &e.evidence.shown {
                Shown::View(v) if e.is(Job::Fit) => Some(v),
                _ => None,
            })
            .flat_map(|v| v.shares.iter().map(|(k, s)| (k, *s)))
            .filter(|(k, _)| k.as_str() != SKY && k.as_str() != WATER)
            .collect();
        seen.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
        let ground = match seen.first() {
            Some((name, _)) => (*name).clone(),
            None => solid("grass", 0)?,
        };
        let mut others = Vec::new();
        for ((name, _), role) in
            seen.iter()
                .skip(1)
                .zip([stock::Role::Low, stock::Role::High, stock::Role::Patch])
        {
            others.push((role, (*name).clone()));
        }
        blocks.push(stock::Blocks {
            ground,
            others,
            soil: None,
            rock: solid("stone", 0)?,
            water: None,
        });
    }
    // Land that is only a surface shows nothing under it.
    let deep = !kinds.ground.smooth;
    for b in &mut blocks {
        if !deep {
            (b.soil, b.rock) = (None, String::new());
            continue;
        }
        if !known(&b.rock) {
            b.rock = solid("stone", 0)?;
        }
        b.soil = match b.soil.take() {
            Some((soil, n)) if known(&soil) => Some((soil, n)),
            // Grass on bare rock looks wrong, and nobody said otherwise.
            _ if b.ground == "grass" && known("dirt") => Some(("dirt".into(), 3)),
            _ => None,
        };
    }
    let mut out = Vec::new();
    for (n, b) in blocks.iter().enumerate() {
        for name in std::iter::once(&b.ground)
            .chain(b.others.iter().map(|o| &o.1))
            .chain(&b.water)
        {
            if !known(name) {
                return Err(format!(
                    "the example shows {name}, which this world has no {} for: name a stand-in under {}",
                    kinds.ground.cover,
                    if deep { "blocks" } else { "names" }
                ));
            }
        }
        let map = covered.and_then(|e| e.evidence.land()).unwrap_or(&empty);
        let land = risen.and_then(|e| e.evidence.land()).unwrap_or(map);
        let mut hints = Hints::new(land, map, b);
        hints.settle(place.within);
        for (k, _) in stock::KINDS.iter().filter(|(k, _)| kind(k)) {
            // A second reading of the blocks is tried on one kind only.
            if n > 0 && *k != "hills" && start != *k {
                continue;
            }
            let text = stock::write(k, b, &hints, kinds.ground);
            let mut recipe = Recipe::stock(k, text, place.block)?;
            for name in keep {
                recipe.knobs.retain(|knob| knob.name != *name);
            }
            out.push(recipe);
        }
    }
    Ok(out)
}

/// The example beside the picked match on two seeds, then the others.
fn sheet(
    examples: &[Example],
    matches: &[Match],
    picked: usize,
    seed: i64,
    place: &Place,
    paint: &dyn Fn(&str) -> [u8; 3],
) -> Result<Value, String> {
    const EDGE: usize = 144;
    let shown = examples.iter().filter(|e| !e.is(Job::Check));
    let land = shown.clone().find_map(|e| e.evidence.land());
    let (origin, size, scale) =
        land.map_or(([0, 0], [160, 160], 1), |l| (l.origin, l.size, l.scale));
    let first: Vec<Tile> = shown
        .take(2)
        .map(|e| match &e.evidence.shown {
            Shown::Land(l) => show::map(l, EDGE, paint),
            Shown::View(v) => show::view(v, EDGE, paint),
        })
        .collect();
    let draw = |m: &Match, seed: i64| -> Result<Tile, String> {
        let doc = source::read(&m.text)?.value;
        let graph = graph::draft(&doc, seed, place.block, place.prefabs)?;
        let land = land_of(&graph, seed, origin, size, scale, place);
        let mut tile = show::map(&land, EDGE, paint);
        // Stamps that stand there, as somebody would look for them.
        let step = size[0].max(size[1]).div_ceil(EDGE).max(1);
        let end = land.end().map(|e| e - 1);
        for p in graph.placed(origin, end, place.within) {
            let at = [0, 1]
                .map(|a| (p.at[a * 2] - i64::from(origin[a])) as usize / scale as usize / step);
            for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (x, z) = (at[0] + dx, at[1] + dz);
                if x < tile.width && z < tile.height {
                    tile.pixels[z * tile.width + x] = [0xe8, 0x4a, 0x3c];
                }
            }
        }
        Ok(tile)
    };
    let best = &matches[picked];
    let second = vec![draw(best, seed)?, draw(best, UNSEEN[0])?];
    let others = matches
        .iter()
        .enumerate()
        .filter(|(n, _)| *n != picked)
        .map(|(_, m)| draw(m, seed))
        .collect::<Result<Vec<_>, _>>()?;
    let mut rows = if first.len() < 2 {
        vec![first.into_iter().chain(second).collect::<Vec<_>>()]
    } else {
        vec![first, second]
    };
    rows.push(others);
    Ok(show::sheet(&rows))
}
