//! Plays recipes in the game's own runtime, as another program that answers
//! line by line, and hands what it saw to whoever compares it.

use super::fields;
use blockloom_core::pack::GamePack;
use blockloom_core::physics::ContactPhase;
use blockloom_core::physics::watch::{Ask, Cast, Load, Seen, Start, Test};
use blockloom_core::project::Project;
use blockloom_motion::direct::Body;
use blockloom_motion::example::{Follows, Motion, Prop};
use blockloom_motion::hold::Case;
use blockloom_motion::{Recipe, Run, Stage, landings};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

/// The runtime, with one scene in it.
pub(super) struct Player {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    _scene: tempfile::NamedTempFile,
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Player {
    /// Starts it on a copy of the project, written out and read back like any
    /// saved one.
    pub fn start(
        runtime: &Path,
        project: &Project,
        prop: &Prop,
        dir: &Path,
    ) -> Result<Self, String> {
        let mut project = project.clone();
        project.set_active_scene(&prop.scene)?;
        let pack = serde_json::to_string(&GamePack::new(project)).map_err(|e| e.to_string())?;
        let scene = tempfile::Builder::new()
            .prefix("blockloom-motion-")
            .suffix(".json")
            .tempfile()
            .and_then(|file| std::fs::write(file.path(), pack).map(|()| file))
            .map_err(|e| format!("couldn't write the scene to play: {e}"))?;
        let mut child = blockloom_core::process::background_command(runtime)
            .arg("--watch-prop")
            .arg(scene.path())
            .arg(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("couldn't start the game runtime: {e}"))?;
        // Nobody reads what it says along the way, and a full pipe stops it.
        if let Some(mut words) = child.stderr.take() {
            std::thread::spawn(move || {
                let mut all = Vec::new();
                let _ = words.read_to_end(&mut all);
            });
        }
        let (input, output) = child
            .stdin
            .take()
            .zip(child.stdout.take())
            .ok_or("couldn't talk to the game runtime")?;
        Ok(Self {
            child,
            input,
            output: BufReader::new(output),
            _scene: scene,
        })
    }

    pub fn ask(&mut self, ask: &Ask) -> Result<Vec<Vec<Seen>>, String> {
        let gone = "The game runtime stopped while it played: play the scene to see why";
        let line = serde_json::to_string(ask).map_err(|e| e.to_string())?;
        writeln!(self.input, "{line}")
            .and_then(|()| self.input.flush())
            .map_err(|_| gone.to_string())?;
        loop {
            let mut line = String::new();
            let read = self.output.read_line(&mut line);
            if read.map_err(|e| e.to_string())? == 0 {
                return Err(gone.into());
            }
            // Anything else a game prints isn't for us.
            let Ok(mut answer) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            if let Some(why) = answer["trouble"].as_str() {
                return Err(why.into());
            }
            if !answer["seen"].is_null() {
                let seen = serde_json::from_value(answer["seen"].take());
                return seen.map_err(|e| format!("The game runtime is of another version: {e}"));
            }
        }
    }
}

/// How a trial is played again.
pub(super) fn test(case: &Case) -> Test {
    let (at, speed) = (case.start as f32, case.speed as f32);
    let start = match case.follows {
        Follows::Height => Start {
            height: Some(at),
            speed: [0.0, speed, 0.0],
            ..Start::default()
        },
        Follows::Turn => Start {
            turn: at,
            spin: speed,
            ..Start::default()
        },
        Follows::Slide | Follows::Spring => Start {
            out: at,
            run: speed,
            ..Start::default()
        },
    };
    Test {
        start: Some(start),
        load: case.load.map(|load| Load {
            mass: load.mass as f32,
            at: load.at.map(|v| v as f32),
        }),
        ticks: case.last,
        blocks: false,
    }
}

/// What was seen, as the numbers an example has.
pub(super) fn run(seen: &Seen, follows: Follows) -> Run {
    let rate = f64::from(seen.rate);
    let touches: Vec<(u32, bool)> = seen
        .touches
        .iter()
        .filter(|t| !t.trigger && t.phase != ContactPhase::Stay)
        .map(|t| (t.tick, t.phase == ContactPhase::Enter))
        .collect();
    Run {
        values: match follows {
            Follows::Height => seen.places.iter().map(|p| p[1]).collect(),
            Follows::Turn => seen.turns.clone(),
            Follows::Slide | Follows::Spring => seen.outs.clone(),
        },
        landings: match follows {
            Follows::Slide => vec![],
            _ => landings(&touches, rate),
        },
        lost: seen.lost > 0,
        trouble: seen.trouble.clone(),
    }
}

/// The line a prop of this kind is watched along.
pub(super) fn along(motion: &Motion) -> Option<[f32; 3]> {
    let way = motion.way.unwrap_or_default().map(|v| v as f32);
    matches!(motion.follows, Follows::Slide | Follows::Spring).then_some(way)
}

pub(super) fn body(seen: &Seen) -> Body {
    let f = &seen.facts;
    Body {
        mass: f.mass.into(),
        inertia: f.inertia.into(),
        arm: f.arm.into(),
        lean: f.lean.into(),
        load_arm: f.load_arm.into(),
        load_lean: f.load_lean.into(),
        gravity: f.gravity.into(),
        along: f.along.into(),
        press: f.press.into(),
    }
}

/// Plays recipes by putting each on a copy of the prop.
pub(super) struct Game<'a> {
    pub player: &'a mut Player,
    pub project: &'a Project,
    pub motion: &'a Motion,
    pub tests: Vec<Test>,
}

impl Game<'_> {
    fn cast(&self, recipe: &Recipe) -> Result<Cast, String> {
        if recipe.is_empty() {
            return Ok(Cast::default());
        }
        let mut project = self.project.clone();
        let (prop, follows) = (&self.motion.prop, self.motion.follows);
        let puts = fields::put(&mut project, prop, follows, recipe)?;
        let own = fields::actor(&project, prop)?.clone();
        Ok(Cast {
            actors: vec![own],
            physics: puts
                .iter()
                .any(|p| p.component == "Material")
                .then(|| project.physics.clone()),
        })
    }

    pub fn seen(&mut self, recipes: &[Recipe]) -> Result<Vec<Vec<Seen>>, String> {
        let casts: Result<_, String> = recipes.iter().map(|r| self.cast(r)).collect();
        self.player.ask(&Ask {
            actor: self.motion.prop.actor.clone(),
            along: along(self.motion),
            casts: casts?,
            tests: self.tests.clone(),
        })
    }
}

impl Stage for Game<'_> {
    fn play(&mut self, recipes: &[Recipe]) -> Result<Vec<Vec<Run>>, String> {
        let seen = self.seen(recipes)?;
        let follows = self.motion.follows;
        Ok(seen
            .iter()
            .map(|all| all.iter().map(|one| run(one, follows)).collect())
            .collect())
    }
}

/// The runtime a project plays in.
pub(super) fn runtime(s: &crate::state::AppState) -> Result<PathBuf, String> {
    let own = crate::commands::project_runtime_for(s)?;
    Ok(own.unwrap_or_else(blockloom_protocol::runtime_path))
}
