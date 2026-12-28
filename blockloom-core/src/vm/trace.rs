//! What the blocks on a running game's canvases are doing, for the editor:
//! which ran, which a strand is standing at, and which failed and why.
//!
//! A VM keeps a [`Trace`] only while an editor asks for one. Failures are
//! kept for every actor; the rest only for the canvas on show, as one flag
//! per compiled step, so a busy loop costs no more to follow than a quiet one.

use super::lower::Loaded;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use std::rc::Rc;

/// What the blocks did since the last report, by authored block id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlockReport {
    /// The authored actor whose canvas `running` and `waiting` are about. Its
    /// clones run the same canvas, so they count too.
    pub actor: Option<String>,
    /// Blocks that ran and that no strand is waiting at, in canvas order.
    pub running: Vec<String>,
    /// Blocks holding a strand up: a `wait`, a glide, a call whose body is
    /// waiting, or wherever a paused world left it.
    pub waiting: Vec<String>,
    /// Failures on any actor's canvas that no report has carried yet.
    pub failed: Vec<BlockFailure>,
}

/// A block that failed to evaluate, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockFailure {
    /// The authored actor the block belongs to.
    pub actor: String,
    pub block: String,
    pub message: String,
}

/// Which step is running, so a failure can be put on its block.
pub(super) struct Here {
    pub program: Rc<Loaded>,
    pub pc: usize,
}

#[derive(Default)]
pub(super) struct Trace {
    /// The authored actor whose canvas is on show, and its program.
    pub actor: Option<String>,
    program: Option<Rc<Loaded>>,
    /// Which of that program's steps ran, by step index.
    ran: Vec<bool>,
    /// Where the strands and custom blocks that were entered start.
    entered: FxHashSet<usize>,
    pub here: Option<Here>,
    /// How many of the tick's effects have been looked through for errors.
    pub placed: usize,
    /// Each failed block's last message, by actor and block.
    known: FxHashMap<(String, Rc<str>), String>,
    /// The ones in `known` that no report has carried.
    fresh: FxHashSet<(String, Rc<str>)>,
}

impl Trace {
    /// Starts over on `program`, the watched actor's.
    pub fn watch(&mut self, program: Option<Rc<Loaded>>) {
        self.ran.clear();
        self.ran
            .resize(program.as_ref().map_or(0, |p| p.steps.len()), false);
        self.entered.clear();
        self.program = program;
    }

    /// Drops everything the last run left.
    pub fn restart(&mut self) {
        self.known.clear();
        self.fresh.clear();
        self.here = None;
    }

    pub fn watches(&self, program: &Loaded) -> bool {
        self.program
            .as_ref()
            .is_some_and(|watched| std::ptr::eq(Rc::as_ptr(watched), program))
    }

    /// `program` is about to run step `pc`.
    pub fn step(&mut self, program: &Loaded, pc: usize) {
        if let Some(here) = &mut self.here {
            here.pc = pc;
        }
        if self.watches(program)
            && let Some(ran) = self.ran.get_mut(pc)
        {
            *ran = true;
        }
    }

    /// The strand or custom block whose body starts at `pc` began.
    pub fn enter(&mut self, program: &Loaded, pc: usize) {
        if self.watches(program) {
            self.entered.insert(pc);
        }
    }

    /// The running step failed on `actor`'s canvas.
    pub fn fail(&mut self, actor: &str, message: &str) {
        let Some(block) = self
            .here
            .as_ref()
            .and_then(|here| here.program.source(here.pc))
        else {
            return;
        };
        let key = (actor.to_string(), Rc::clone(block));
        // A block failing on every tick of a loop is one failure to show.
        if self.known.get(&key).is_some_and(|known| known == message) {
            return;
        }
        self.known.insert(key.clone(), message.to_string());
        self.fresh.insert(key);
    }

    /// Takes what happened since the last call. `waiting` is where the
    /// watched program's strands stand, as step indices.
    pub fn report(&mut self, waiting: &FxHashSet<usize>) -> BlockReport {
        let mut report = BlockReport {
            actor: self.actor.clone(),
            ..Default::default()
        };
        if let Some(program) = &self.program {
            let mut held: FxHashSet<&Rc<str>> = FxHashSet::default();
            for (pc, block) in program.sources.iter().enumerate() {
                if let Some(block) = block
                    && waiting.contains(&pc)
                    && held.insert(block)
                {
                    report.waiting.push(block.to_string());
                }
            }
            let mut seen = held;
            for (pc, ran) in self.ran.iter_mut().enumerate() {
                if self.entered.contains(&pc)
                    && let Some(header) = program.header(pc)
                {
                    report.running.push(header.to_string());
                }
                if std::mem::take(ran)
                    && let Some(block) = program.source(pc)
                    && seen.insert(block)
                {
                    report.running.push(block.to_string());
                }
            }
        }
        self.entered.clear();
        let mut fresh: Vec<_> = self.fresh.drain().collect();
        fresh.sort();
        report.failed = fresh
            .into_iter()
            .filter_map(|key| {
                let message = self.known.get(&key)?.clone();
                let (actor, block) = key;
                Some(BlockFailure {
                    actor,
                    block: block.to_string(),
                    message,
                })
            })
            .collect();
        report
    }
}
