//! cargo run --release --locked -p blockloom-core --example ecology_bench -- examples/coastal-trail
//!
//! Times placing a project's first terrain that has ecology rules: as plain
//! scatter at the same density, with its rules off and on, and after an
//! actor moved or a stroke was painted. `--dump folder` also writes where
//! everything stands each time, as `layer,x,y,z,scale` lines.

use blockloom_core::project::{self, Project};
use blockloom_core::terrain::ecology::stands::{Land, Stands, patch_rect, patches};
use blockloom_core::terrain::ecology::survey::Around;
use blockloom_core::terrain::scatter::{Instance, grass_blades, scatter_instances};
use blockloom_core::terrain::sculpt::{Brush, BrushOp, BrushTarget, Editable, Stroke, set_target};
use blockloom_core::terrain::{TerrainSpec, store};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Instant;

const RUNS: usize = 7;

/// The middle of several runs, in milliseconds.
fn timed<T>(mut run: impl FnMut() -> T) -> (f64, T) {
    let mut out = None;
    let mut all: Vec<f64> = (0..RUNS)
        .map(|_| {
            let began = Instant::now();
            out = Some(run());
            began.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    all.sort_by(f64::total_cmp);
    let middle = (all[RUNS / 2] * 100.0).round() / 100.0;
    (middle, out.expect("a run"))
}

fn grown(land: &Land, before: Option<&Stands>) -> (Value, Stands) {
    let (ms, stands) = timed(|| Stands::grow(&land.site(), before));
    let count: usize = (0..land.spec.scatter.len())
        .map(|k| stands.instances(k).count())
        .sum();
    let said = json!({
        "ms": ms,
        "instances": count,
        "patches_placed": stands.placed,
        "patches_kept": stands.kept,
        "kilobytes": stands.bytes() / 1024,
    });
    (said, stands)
}

struct Scene {
    dir: PathBuf,
    project: Project,
    actor: String,
    spec: TerrainSpec,
}

impl Scene {
    fn open(dir: &Path) -> Result<Scene, String> {
        let project = project::read_project_dir(dir)?;
        let found = project.actors.iter().find_map(|a| {
            let spec = a.components.terrain().filter(|t| t.has_ecology())?;
            Some((a.id.clone(), spec.clone()))
        });
        let (actor, spec) = found.ok_or("No terrain here has ecology rules")?;
        Ok(Scene {
            dir: dir.to_path_buf(),
            project,
            actor,
            spec,
        })
    }

    fn land(&self, spec: &TerrainSpec) -> Land {
        let around = Around::of(&self.project.actors, &self.actor, Some(&self.dir));
        Land::load(Some(&self.dir), spec, around)
    }
}

/// The same layers as a project without ecology has them.
fn plain(land: &Land) -> Value {
    let avoid = land.around.avoid();
    let site = land.site();
    let (ms, count) = timed(|| {
        let layers = land.spec.scatter.iter();
        layers
            .map(|layer| {
                let avoid = if layer.avoid_actors { &avoid[..] } else { &[] };
                scatter_instances(&site.ground, layer, None, avoid, usize::MAX).len()
            })
            .sum::<usize>()
    });
    json!({"ms": ms, "instances": count, "kilobytes": count * size_of::<Instance>() / 1024})
}

/// The slowest square of grass to grow, with its rules and without: a square
/// at a time is what a walk asks for.
fn grass(land: &Land, stands: &Stands) -> Value {
    let site = land.site();
    let [nx, nz] = patches(site.ground.shape);
    let squares: Vec<_> = (0..nx * nz)
        .map(|n| patch_rect(site.ground.shape, [n % nx, n / nx]))
        .collect();
    let slowest = |ruled: bool| {
        let layers = land.spec.grass.iter().enumerate();
        let layers = layers.map(|(k, layer)| {
            let rules = stands.grass_rules(k).filter(|_| ruled);
            let times = squares.iter().map(|&(min, max)| {
                let began = Instant::now();
                let blades =
                    grass_blades(&site.ground, layer, rules, None, min, max, usize::MAX).len();
                (began.elapsed().as_secs_f64() * 1000.0, blades)
            });
            times.fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a })
        });
        let all: Vec<Value> = layers
            .map(|(ms, blades)| json!({"ms": (ms * 100.0_f64).round() / 100.0, "blades": blades}))
            .collect();
        all
    };
    json!({"plain": slowest(false), "ruled": slowest(true)})
}

fn dump(stands: &Stands, path: &Path) -> Result<(), String> {
    let mut text = String::new();
    for k in 0..stands.scatter.len() {
        for i in stands.instances(k) {
            let [x, y, z] = i.position;
            text += &format!("{k},{x},{y},{z},{}\n", i.scale);
        }
    }
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or("Say which project folder to read")?;
    blockloom_core::init();
    let mut scene = Scene::open(Path::new(&dir))?;
    let land = scene.land(&scene.spec);
    let mut off = scene.spec.clone();
    off.ecology.enabled = false;
    let (rules_off, bare) = grown(&scene.land(&off), None);
    let (rules_on, stands) = grown(&land, None);
    let (unchanged, _) = grown(&land, Some(&stands));

    let (stroke, repainted) = {
        // Four metres of trail beside the old one, painted over what is there.
        let layer = scene.spec.layers.iter().position(|l| l.name == "Trail");
        let brush = Brush {
            op: BrushOp::Paint,
            target: BrushTarget::Layer {
                layer: layer.unwrap_or(0) as u8,
            },
            radius: 1.2,
            strength: 1.0,
            falloff: 0.3,
            ..Brush::default()
        };
        let stamps = (0..12).map(|n| [-6.0 + n as f32 * 0.5, -22.0]).collect();
        let mut maps = Editable::load(Some(&scene.dir), &scene.spec);
        maps.apply(&scene.spec.shape(), &Stroke { brush, stamps });
        let mut painted = scene.spec.clone();
        let out = std::env::temp_dir().join("ecology-bench");
        // The stroke goes to a copy, so the project stays as it is.
        let mut copied = Vec::new();
        for name in store::names(&scene.spec) {
            store::save(&out, &store::load(&scene.dir, &name)?)?;
            copied.push(name);
        }
        if let Some(grid) = maps.grid(brush.target) {
            let name = store::save(&out, &grid)?;
            set_target(&mut painted, brush.target, name);
        }
        let around = Around::of(&scene.project.actors, &scene.actor, Some(&scene.dir));
        let land = Land::load(Some(&out), &painted, around);
        let said = grown(&land, Some(&stands));
        let _ = std::fs::remove_dir_all(&out);
        said
    };

    let mut actors = scene.project.actors.iter_mut();
    let moved = actors
        .find(|a| a.name.starts_with("Boulder"))
        .map(|boulder| {
            boulder.components.placement_mut().position[0] += 3.0;
        });
    let moved = moved.map(|()| grown(&scene.land(&scene.spec), Some(&stands)));
    let (moved, shifted) = moved.unzip();

    let layers: Vec<Value> = (0..scene.spec.scatter.len())
        .map(|k| {
            json!([
                scene.spec.scatter[k].name,
                bare.instances(k).count(),
                stands.instances(k).count(),
            ])
        })
        .collect();
    let report = json!({
        "plain_scatter": plain(&land),
        "rules_off": rules_off,
        "rules_on": rules_on,
        "nothing_changed": unchanged,
        "boulder_moved": moved,
        "trail_repainted": stroke,
        "slowest_grass_square": grass(&land, &stands),
        "layers_off_and_on": layers,
    });
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    println!("{text}");

    if args.next().as_deref() == Some("--dump") {
        let folder = PathBuf::from(args.next().ok_or("Say which folder to write to")?);
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let all = [
            ("rules_off", Some(&bare)),
            ("rules_on", Some(&stands)),
            ("boulder_moved", shifted.as_ref()),
            ("trail_repainted", Some(&repainted)),
        ];
        for (name, stands) in all {
            if let Some(stands) = stands {
                dump(stands, &folder.join(name).with_extension("csv"))?;
            }
        }
    }
    Ok(())
}
