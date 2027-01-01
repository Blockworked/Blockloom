//! An editor of its own to do things in, and what the tests ask of it.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;

/// The sample, open in an editor of its own.
pub struct Yard {
    shell: Child,
    pipes: Mutex<(ChildStdin, BufReader<ChildStdout>)>,
    pub home: PathBuf,
    pub dir: PathBuf,
}

impl Drop for Yard {
    fn drop(&mut self) {
        let _ = self.shell.kill();
        let _ = self.shell.wait();
        if std::env::var_os("KEEP").is_none() {
            let _ = std::fs::remove_dir_all(&self.home);
        }
    }
}

/// The sample. None where there is no runtime to play anything in.
pub fn yard(name: &str) -> Option<Yard> {
    open(name, Some("motion-yard"))
}

/// A project with nothing in it.
pub fn blank(name: &str) -> Option<Yard> {
    let yard = open(name, None)?;
    for actor in yard.actors().as_array().unwrap() {
        yard.run("remove_actor", json!({"actorId": actor["id"]}));
    }
    Some(yard)
}

fn open(name: &str, sample: Option<&str>) -> Option<Yard> {
    let exe = Path::new(env!("CARGO_BIN_EXE_blockloom-shell"));
    let runtime = format!("blockloom-runtime{}", std::env::consts::EXE_SUFFIX);
    if !exe.with_file_name(&runtime).is_file() {
        eprintln!("There is no {runtime} beside the shell: build the workspace to run this");
        return None;
    }
    let home =
        std::env::temp_dir().join(format!("blockloom-motions-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let mut shell = Command::new(exe)
        .env("BLOCKLOOM_DATA_DIR", home.join("data"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let pipes = (
        shell.stdin.take().unwrap(),
        BufReader::new(shell.stdout.take().unwrap()),
    );
    let yard = Yard {
        shell,
        pipes: Mutex::new(pipes),
        dir: home.join("Yard"),
        home,
    };
    let mut args = json!({"name": "Yard", "location": yard.home, "mode": "ThreeD"});
    if let Some(sample) = sample {
        args["sample"] = json!(sample);
    }
    yard.run("create_project", args);
    Some(yard)
}

impl Yard {
    fn send(&self, command: &str, args: &Value) -> Value {
        let mut line = command.replace('_', "-");
        for (key, value) in args.as_object().unwrap() {
            line += &format!(" {key}={value}");
        }
        let mut pipes = self.pipes.lock().unwrap();
        writeln!(pipes.0, "{line}").unwrap();
        pipes.0.flush().unwrap();
        let mut answer = String::new();
        pipes.1.read_line(&mut answer).unwrap();
        serde_json::from_str(&answer).unwrap_or_else(|e| panic!("{line}: {e}: {answer}"))
    }

    pub fn ask(&self, command: &str, args: Value) -> Result<Value, String> {
        let mut answer = self.send(command, &args);
        match answer["ok"] == true {
            true => Ok(answer["result"].take()),
            false => Err(answer["error"].as_str().unwrap_or_default().into()),
        }
    }

    pub fn run(&self, command: &str, args: Value) -> Value {
        self.ask(command, args.clone())
            .unwrap_or_else(|e| panic!("{command} {args}: {e}"))
    }

    pub fn actors(&self) -> Value {
        self.send("sync_status", &json!({}))["state"]["project"]["actors"].take()
    }

    pub fn part(&self, actor: &str, part: &str) -> Value {
        let all = self.actors();
        let actor = all.as_array().unwrap().iter().find(|a| a["name"] == actor);
        let parts = actor.unwrap()["components"].as_array().unwrap();
        parts
            .iter()
            .find(|c| c["component"] == part)
            .unwrap()
            .clone()
    }

    pub fn apply(
        &self,
        motion: &str,
        found: &Value,
        id: &Value,
        mine: bool,
    ) -> Result<Value, String> {
        self.ask(
            "apply_motion",
            json!({"motion": motion, "candidate": id, "key": found["key"], "mine": mine}),
        )
    }

    pub fn files(&self, under: &Path) -> Vec<PathBuf> {
        let mut out = vec![];
        for entry in std::fs::read_dir(under).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                out.extend(self.files(&path));
            } else {
                out.push(path);
            }
        }
        out
    }
}

pub fn picked(found: &Value) -> &Value {
    let all = found["candidates"].as_array().unwrap();
    all.iter().find(|c| c["id"] == found["pick"]).unwrap()
}

pub fn near(recipe: &Value, key: &str, to: f64, by: f64) {
    let own = recipe[key].as_f64().unwrap();
    assert!((own / to - 1.0).abs() < by, "{key} is {own} and not {to}");
}

/// A match without everything that was played for it.
pub fn brief(found: &Value) -> String {
    let mut out = found.clone();
    for big in ["curves", "probe"] {
        out[big].take();
    }
    for one in out["candidates"].as_array_mut().into_iter().flatten() {
        one["said"].take();
    }
    out.to_string()
}
