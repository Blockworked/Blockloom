//! A private dialog. The command worker alone edits the open project.
mod engine;
#[path = "../../blockloom-core/editor/skill.rs"]
mod skill;
use crate::{Editor, backend::Command, dialogs::Content, frame};
use blockloom_core::{
    project::{Actor, Project, data_dir},
    scene::Axis,
};
use blockstitch_gpui::{controls::Kit, popups::StitchDialog};
use blockstitch_view::popups::Dialog;
use engine::routines;
use engine::{Control, Draft, Report, Role};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use skill::Choice;
use std::{
    fs,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::Sender,
    },
};

static SEQ: AtomicU64 = AtomicU64::new(1);
pub(super) struct Panel {
    kit: Rc<Kit>,
    commands: Sender<Command>,
    id: u64,
    base: Value,
    doc: Option<Project>,
    draft: Option<Draft>,
    report: Option<Report>,
    control: Option<Arc<Control>>,
    status: String,
    busy: bool,
    prior: Option<Vec<Actor>>,
    pending: Option<Vec<Actor>>,
    scroll: ScrollHandle,
}

fn row() -> Div {
    div().flex().items_center().gap_2().flex_wrap()
}
fn key(v: &Value) -> String {
    format!("{:x}", Sha256::digest(v.to_string().as_bytes()))
}
fn file(base: &Value) -> PathBuf {
    data_dir().join("skill-lab").join(key(&json!([
        base["path"],
        base["actor"],
        base["project"]["id"]
    ])))
}
fn cycle(c: Choice) -> Choice {
    match c {
        Choice::Left => Choice::Right,
        Choice::Right => Choice::Wait,
        Choice::Wait => Choice::Left,
    }
}
fn label(c: Choice) -> &'static str {
    match c {
        Choice::Left => "A",
        Choice::Right => "B",
        Choice::Wait => "Wait",
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(c) = &self.control {
            c.stop.store(true, Ordering::Release)
        }
    }
}
impl Panel {
    pub(super) fn reply(&mut self, id: u64, result: Result<Value, String>, cx: &mut Context<Self>) {
        if id != self.id {
            return;
        }
        self.busy = false;
        self.report = None;
        let first = self.doc.is_none();
        let res = result.and_then(|base| {
            let p: Project =
                serde_json::from_value(base["project"].clone()).map_err(|e| e.to_string())?;
            let worker = base["actor"].as_str().ok_or("Select a worker")?;
            let mut draft = Draft::new(&p, worker);
            let plan = file(&base).with_extension("draft");
            if let Ok(bytes) = fs::read(plan)
                && let Ok((hash, prior)) = serde_json::from_slice::<(String, Draft)>(&bytes)
                && hash == key(&base["disk"])
                && prior.roles.len() == p.scenes.len()
                && prior.ids[0] == worker
            {
                draft = prior
            }
            if self.pending.as_ref().is_some_and(|old| !old.is_empty()) {
                draft = self.draft.clone().unwrap();
            }
            let bound = draft.binding.is_some();
            self.draft = Some(draft);
            let path = file(&base);
            self.status = if first && bound {
                "Select your existing routines and review their effects before practice.".into()
            } else if first {
                "Choose two station actors. Practice uses copies of the selected layouts only."
                    .into()
            } else {
                "Saved. Use Edit > Undo or restore the prior behavior.".into()
            };
            self.prior = None;
            if let Ok(bytes) = fs::read(&path)
                && let Ok((hash, prior, draft)) =
                    serde_json::from_slice::<(String, Vec<Actor>, Draft)>(&bytes)
                && hash == key(&base["disk"])
            {
                self.status = "Saved skill verified against the current files.".into();
                self.prior = Some(prior);
                self.draft = Some(draft);
            }
            self.doc = Some(p);
            self.base = base;
            if let Some(old) = self.pending.take() {
                if old.is_empty() {
                    self.status = "Restored prior behavior as a new edit.".into();
                    return Ok(());
                }
                self.prior = Some(old.clone());
                let parent = path.parent().unwrap();
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                let bytes =
                    serde_json::to_vec(&(key(&self.base["disk"]), old, &self.draft)).unwrap();
                blockloom_core::files::write_atomic(&path, bytes)?;
            }
            Ok(())
        });
        if let Err(e) = res {
            self.pending = None;
            self.doc = None;
            self.draft = None;
            self.prior = None;
            self.status = e
        }
        cx.notify();
    }
    fn save_results(&self) -> Result<PathBuf, String> {
        let path = data_dir()
            .join("skill-reviews")
            .join(format!("{}.json", uuid::Uuid::new_v4()));
        let p = self.doc.as_ref().unwrap();
        let labels = if self.report.as_ref().unwrap().fit.is_some() {
            5
        } else {
            4
        };
        let record = json!({
            "version":1, "source":self.base["disk"], "draft":self.draft,
            "layouts":p.scenes.iter().map(|scene|&scene.name).collect::<Vec<_>>(),
            "candidates":&engine::ARMS[..labels], "results":self.report
        });
        let bytes = serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?;
        fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        blockloom_core::files::write_atomic(&path, bytes)?;
        Ok(path)
    }

    fn export(&self) -> anyhow::Result<PathBuf> {
        use blockloom_core::pack::{GamePack, prepare_for_export};
        let base = self.base["path"].as_str().unwrap();
        let mut project = blockloom_core::project::read_project_dir(PathBuf::from(base).as_path())
            .map_err(anyhow::Error::msg)?;
        let active = &self.doc.as_ref().unwrap().active_scene;
        project
            .set_active_scene(active)
            .map_err(anyhow::Error::msg)?;
        let mut disk = Sha256::new();
        for path in std::iter::once(blockloom_core::project::project_file(
            PathBuf::from(base).as_path(),
        ))
        .chain(
            project
                .scenes
                .iter()
                .map(|scene| PathBuf::from(base).join(scene.asset_path())),
        ) {
            disk.update(Sha256::digest(fs::read(path)?));
        }
        anyhow::ensure!(
            self.base["disk"] == format!("{:x}", disk.finalize()),
            "Project changed: reopen before exporting"
        );
        project.default_scene = active.clone();
        project.scenes.retain(|s| s.id == *active);
        let pack = GamePack::new(prepare_for_export(&project, true));
        let folder = data_dir()
            .join("skill-exports")
            .join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(&folder)?;
        let dest = folder.join("game.pack");
        pack.write(&dest).map_err(anyhow::Error::msg)?;
        GamePack::read(&dest).map_err(anyhow::Error::msg)?;
        Ok(dest)
    }
    fn send(&mut self, actors: Vec<Actor>) {
        self.busy = true;
        self.status = "Checking saved revision and ownership".into();
        let _ = self.commands.send((
            "_skill",
            json!({"id":self.id,"base":self.base,"actors":actors}),
        ));
    }
    fn apply(&mut self, fit: bool) {
        let Some(report) = &self.report else { return };
        let d = self.draft.as_ref().unwrap();
        let p = self.doc.as_ref().unwrap();
        let rows = if fit {
            if report.veto.is_some() {
                return;
            }
            let Some(rows) = report.fit else { return };
            rows
        } else {
            d.rows
        };
        let i = if fit { 4 } else { 3 };
        if !report
            .pairs
            .iter()
            .any(|r| p.scenes[r.scene].id == p.active_scene && r.traces[i].won)
        {
            self.status =
                "Current layout did not complete: revise the route before applying.".into();
            return;
        }
        match engine::changes(p, d, rows) {
            Ok(actors) => {
                let mut applied = d.clone();
                applied.rows = rows;
                self.pending = Some(
                    actors
                        .iter()
                        .map(|a| p.actor(&a.id).unwrap().clone())
                        .collect(),
                );
                self.draft = Some(applied);
                self.send(actors)
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    fn run(&mut self, replay: bool, cx: &mut Context<Self>) {
        let p = self.doc.clone().unwrap();
        let d = self.draft.clone().unwrap();
        let ctl = Arc::new(Control::default());
        self.control = Some(ctl.clone());
        let expected = self
            .report
            .take()
            .filter(|_| replay)
            .map(|r| serde_json::to_value(r).unwrap());
        self.status = "Preparing private worlds".into();
        let (tx, rx) = async_channel::unbounded();
        std::thread::spawn(move || {
            let progress = tx.clone();
            let result = engine::compare(
                &p,
                &d,
                ctl,
                Box::new(move |line| {
                    let _ = progress.try_send(Ok(line));
                }),
            );
            let _ = tx.try_send(Err(result));
        });
        cx.spawn(async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                if this
                    .update(cx, |panel, cx| {
                        match msg {
                            Ok(line) => panel.status = line,
                            Err(result) => {
                                let stopped = panel
                                    .control
                                    .take()
                                    .is_some_and(|c| c.stop.load(Ordering::Acquire));
                                panel.status =
                                    match result {
                                        _ if stopped => {
                                            "Cancelled. Private world retired. No edits applied."
                                                .into()
                                        }
                                        Err(e) => format!("{e:#}"),
                                        Ok(report)
                                            if expected.as_ref().is_some_and(|v| {
                                                *v != serde_json::to_value(&report).unwrap()
                                            }) =>
                                        {
                                            "Replay changed: compare again.".into()
                                        }
                                        Ok(report) => {
                                            let mut line = if replay {
                                                "Replay matched. ".to_string()
                                            } else {
                                                String::new()
                                            };
                                            line.push_str(report.veto.as_deref().unwrap_or(
                                                "Review both outcomes before applying.",
                                            ));
                                            panel.report = Some(report);
                                            line
                                        }
                                    }
                            }
                        }
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    fn button(
        &self,
        name: &'static str,
        primary: bool,
        cx: &Context<Self>,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        frame::button(&self.kit, name, primary).on_click(cx.listener(move |this, _, _, cx| {
            if !this.busy {
                f(this, cx);
                cx.notify()
            }
        }))
    }
    fn edit(
        &self,
        title: &'static str,
        cx: &Context<Self>,
        f: impl Fn(&mut Draft, &Project) + 'static,
    ) -> Stateful<Div> {
        self.button(title, false, cx, move |s, _| {
            if s.control.is_some() {
                return;
            }
            s.report = None;
            s.status = "Draft changed. Run a fresh comparison before applying.".into();
            let draft = s.draft.as_mut().unwrap();
            if let Some(b) = &mut draft.binding {
                b.approved = false
            }
            f(draft, s.doc.as_ref().unwrap());
        })
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut content = div()
            .id("lab-scroll")
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        let mut actions = row();
        if let (Some(p), Some(d)) = (&self.doc, &self.draft) {
            let observation = if d.binding.as_ref().is_some_and(|b| b.proximity) {
                "Audience range".to_string()
            } else {
                format!("Own {:?}", d.axis)
            };
            let name = |i: usize| {
                if i > 0
                    && let Some(b) = &d.binding
                {
                    return b.names[i - 1].clone();
                }
                p.actor(&d.ids[i])
                    .map_or("Choose an actor", |a| a.name.as_str())
                    .to_string()
            };
            content = content.child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                "{}  /  {}",
                name(0),
                p.name
            )));
            if self.busy {
                content = content.child("Saving the reviewed edit...");
            } else if self.prior.is_some() {
                content = content
                    .child(
                        "This helper has an accepted skill. Roll back to edit the original actor.",
                    )
                    .child(format!("Bound actions   A  {}     B  {}", name(1), name(2)))
                    .child(format!(
                        "{}     negative {}     positive {}     zero {}     {} ticks",
                        observation,
                        label(d.rows[0]),
                        label(d.rows[1]),
                        label(d.fallback),
                        d.budget
                    ));
                actions = actions
                    .child(self.button("Roll back", false, cx, |s, _| {
                        s.pending = Some(vec![]);
                        s.send(s.prior.clone().unwrap())
                    }))
                    .child(self.button("Export scene pack", true, cx, |s, _| {
                        s.status = match s.export() {
                            Ok(p) => format!("Exported {}", p.display()),
                            Err(e) => e.to_string(),
                        }
                    }));
            } else if self.control.is_some() {
                content = content
                    .child(format!(
                        "A   {}        B   {}       Budget   {} ticks",
                        name(1),
                        name(2),
                        d.budget
                    ))
                    .child("Running isolated native worlds. Closing this review cancels practice.")
                    .child(
                        div()
                            .mt_4()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.status.clone()),
                    );
                actions = actions.child(self.button("Cancel run", false, cx, |s, _| {
                    s.control
                        .as_ref()
                        .unwrap()
                        .stop
                        .store(true, Ordering::Release)
                }));
                if self.status.starts_with("Holding ") {
                    actions = actions.child(self.button("Continue", true, cx, |s, _| {
                        s.control
                            .as_ref()
                            .unwrap()
                            .resume
                            .store(true, Ordering::Release)
                    }))
                }
            } else if let Some(report) = &self.report {
                content = content.child(format!(
                    "Manual   negative {}   positive {}   zero {}     /     {} ticks",
                    label(d.rows[0]),
                    label(d.rows[1]),
                    label(d.fallback),
                    d.budget
                ));
                if let Some(b) = &d.binding {
                    content = content.child(format!(
                        "A  {}   B  {}    {}   Range < {} m    Side uses A below zero, B above",
                        name(1),
                        name(2),
                        observation,
                        b.radius
                    ));
                } else {
                    content = content.child(format!(
                        "{}   A  {} at {}    B  {} at {}    Side chooses A below zero and B above.",
                        if d.raise { "Raise" } else { "Lower" },
                        name(1),
                        d.speeds[0],
                        name(2),
                        d.speeds[1]
                    ));
                }
                if let Some(t) = report.fit {
                    content = content.child(format!(
                        "Fit   negative {} to {}     positive {} to {}",
                        label(d.rows[0]),
                        label(t[0]),
                        label(d.rows[1]),
                        label(t[1])
                    ))
                }
                for pair in &report.pairs {
                    content = content.child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(p.scenes[pair.scene].name.clone()),
                    );
                    for (i, t) in pair.traces.iter().enumerate() {
                        if let Some(out) = &t.routine {
                            let action = match t.choice.as_str() {
                                "left" => name(1),
                                "right" => name(2),
                                _ => "Wait".into(),
                            };
                            let proof = if t.choice == "left" {
                                format!("{:.2} m from target", out.remaining)
                            } else {
                                out.receipts.join(", ")
                            };
                            content = content.child(div().flex_none().child(format!(
                                "{}   {:.2}   {}   {}   {}   {}   {} ticks",
                                engine::ARMS[i],
                                t.observed,
                                if out.near { "near" } else { "far" },
                                action,
                                out.terminal,
                                proof,
                                t.ticks
                            )));
                            continue;
                        }
                        let k = usize::from(t.choice == "right");
                        content = content.child(div().flex_none().child(format!(
                            "{}   {} = {:.2}   {}   {}   {}   Y {:.2} to {:.2}   {} ticks   {}",
                            engine::ARMS[i],
                            format!("{:?}", d.axis),
                            t.observed,
                            match t.choice.as_str() {
                                "left" => name(1),
                                "right" => name(2),
                                _ => "Wait".into(),
                            },
                            t.arrival,
                            t.board,
                            t.before[k],
                            t.after[k],
                            t.ticks,
                            if t.won {
                                "Completed"
                            } else if t.choice == "wait" {
                                "Abstained"
                            } else {
                                "No service"
                            }
                        )));
                    }
                }
                actions = actions
                    .child(self.button("Replay pairs", false, cx, |s, cx| s.run(true, cx)))
                    .child(self.button("Edit", false, cx, |s, _| {
                        s.report = None;
                        s.status = "Editing this draft.".into()
                    }))
                    .child(self.button("Reject", false, cx, |s, _| {
                        s.report = None;
                        s.draft = Some(Draft::new(
                            s.doc.as_ref().unwrap(),
                            s.base["actor"].as_str().unwrap(),
                        ));
                        s.status = "Rejected. Original project unchanged.".into()
                    }))
                    .child(self.button("Apply manual", true, cx, |s, _| s.apply(false)));
                if report.fit.is_some() && report.veto.is_none() {
                    actions =
                        actions.child(self.button("Accept fit", true, cx, |s, _| s.apply(true)))
                }
                actions = actions.child(self.button("Save results", false, cx, |s, _| {
                    s.status = match s.save_results() {
                        Ok(path) => format!("Saved {}", path.display()),
                        Err(e) => e,
                    }
                }));
            } else {
                let mut ready = true;
                if let Some(b) = &d.binding {
                    let mut entries = row();
                    for (i, title) in [(0, "Walk A"), (1, "Send B")] {
                        let values = routines::options(p.actor(&d.ids[0]).unwrap(), i);
                        let shown = if values.is_empty() {
                            "Missing".to_string()
                        } else {
                            b.names[i].clone()
                        };
                        entries = entries
                            .child(self.edit(title, cx, move |d, _| {
                                let b = d.binding.as_mut().unwrap();
                                if !values.is_empty() {
                                    let n = values
                                        .iter()
                                        .position(|name| name == &b.names[i])
                                        .map_or(0, |n| (n + 1) % values.len());
                                    b.names[i] = values[n].clone();
                                }
                            }))
                            .child(shown);
                    }
                    let inputs = row()
                        .child(self.edit("Observe", cx, |d, _| {
                            let b = d.binding.as_mut().unwrap();
                            if b.proximity {
                                b.proximity = false;
                                d.axis = Axis::X
                            } else if d.axis == Axis::X {
                                d.axis = Axis::Z
                            } else {
                                b.proximity = true
                            }
                        }))
                        .child(observation)
                        .child(self.edit("Range", cx, |d, _| {
                            let b = d.binding.as_mut().unwrap();
                            b.radius = b.radius % 12 + 1
                        }))
                        .child(format!("< {} m", b.radius))
                        .child(self.edit("Budget", cx, |d, _| {
                            d.budget = if d.budget >= 300 { 60 } else { d.budget + 60 }
                        }))
                        .child(format!("{} ticks", d.budget));
                    let rules = row()
                        .child(self.edit(
                            if b.proximity { "Far" } else { "Negative" },
                            cx,
                            |d, _| d.rows[0] = cycle(d.rows[0]),
                        ))
                        .child(label(d.rows[0]))
                        .child(self.edit(
                            if b.proximity { "Near" } else { "Positive" },
                            cx,
                            |d, _| d.rows[1] = cycle(d.rows[1]),
                        ))
                        .child(label(d.rows[1]))
                        .child(self.edit("Zero or tied", cx, |d, _| d.fallback = cycle(d.fallback)))
                        .child(label(d.fallback))
                        .child(self.edit(
                            if b.cancel_key {
                                "X stops walk"
                            } else {
                                "No stop key"
                            },
                            cx,
                            |d, _| {
                                let b = d.binding.as_mut().unwrap();
                                b.cancel_key = !b.cancel_key
                            },
                        ));
                    content = content
                        .child(entries.flex_none())
                        .child(inputs.flex_none())
                        .child(rules.flex_none())
                        .child(div().flex_none().child("All recipients must be in range or sending is skipped. Failed or stopped walks end without a retry."));
                    match routines::preview(p, d) {
                        Err(e) => {
                            ready = false;
                            content = content.child(div().flex_none().child(format!("{e:#}")));
                        }
                        Ok(lines) => {
                            for line in lines {
                                content = content.child(div().flex_none().child(line));
                            }
                            ready = b.approved;
                            let consent = if ready {
                                "Revoke approval"
                            } else {
                                "Allow listed actions"
                            };
                            actions = actions.child(self.button(consent, false, cx, |s, _| {
                                let binding = s.draft.as_mut().unwrap().binding.as_mut().unwrap();
                                binding.approved = !binding.approved;
                                s.status = if binding.approved {
                                    "Actions and completion checks approved. Compare on private copies."
                                } else {
                                    "Approval removed."
                                }.into();
                            }));
                        }
                    }
                } else {
                    let mut binds = row();
                    for (i, title) in [(1, "Station A"), (2, "Station B")] {
                        binds = binds
                            .child(self.edit(title, cx, move |d, p| {
                                let start =
                                    p.actors.iter().position(|a| a.id == d.ids[i]).unwrap_or(0);
                                if let Some(a) = p
                                    .actors
                                    .iter()
                                    .cycle()
                                    .skip(start + 1)
                                    .take(p.actors.len())
                                    .find(|a| a.id != d.ids[0] && engine::marker(a))
                                {
                                    d.ids[i] = a.id.clone()
                                }
                            }))
                            .child(name(i));
                    }
                    let options = row()
                        .child(self.edit("Observe", cx, |d, p| {
                            d.axis = match d.axis {
                                Axis::X if p.world.mode.is_3d() => Axis::Z,
                                Axis::X => Axis::Y,
                                _ => Axis::X,
                            }
                        }))
                        .child(format!("Own {:?} position", d.axis))
                        .child(self.edit("Goal", cx, |d, _| d.raise = !d.raise))
                        .child(if d.raise {
                            "Raise station"
                        } else {
                            "Lower station"
                        })
                        .child(self.edit("Budget", cx, |d, _| {
                            d.budget = if d.budget == 300 { 60 } else { d.budget + 60 }
                        }))
                        .child(format!("{} ticks", d.budget));
                    let rules = row()
                        .child(self.edit("Negative", cx, |d, _| d.rows[0] = cycle(d.rows[0])))
                        .child(label(d.rows[0]))
                        .child(self.edit("Positive", cx, |d, _| d.rows[1] = cycle(d.rows[1])))
                        .child(label(d.rows[1]))
                        .child(
                            self.edit("Zero fallback", cx, |d, _| d.fallback = cycle(d.fallback)),
                        )
                        .child(label(d.fallback));
                    let speeds = row()
                        .child(self.edit("Speed A", cx, |d, _| d.speeds[0] = d.speeds[0] % 8 + 1))
                        .child(d.speeds[0].to_string())
                        .child(self.edit("Speed B", cx, |d, _| d.speeds[1] = d.speeds[1] % 8 + 1))
                        .child(d.speeds[1].to_string())
                        .child(if p.world.mode.is_3d() {
                            "metres per second"
                        } else {
                            "units of 60 pixels per second"
                        });
                    let pause = if d.pause {
                        "Pause on claim: on"
                    } else {
                        "Pause on claim: off"
                    };
                    content=content.child(binds)
                    .child("Each routine claims its own job, walks to the station and requests service on arrival.")
                    .child(options).child(rules).child(speeds)
                    .child(self.edit(pause,cx,|d,_|d.pause=!d.pause))
                    .child("Use only your own scenes. Match actor names across independent practice and check layouts.");
                }
                let mut roles = row();
                for (i, scene) in p.scenes.iter().enumerate() {
                    let mut line = row().child(scene.name.clone());
                    if scene.id == p.active_scene {
                        line = line.child("Current check")
                    } else {
                        let role = match d.roles[i] {
                            Role::Skip => "Skip",
                            Role::Check => "Check",
                            Role::Practice => "Practice",
                        };
                        line = line.child(
                            frame::action_button(&self.kit, format!("role{i}"), role, false, true)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    let draft = s.draft.as_mut().unwrap();
                                    if let Some(b) = &mut draft.binding {
                                        b.approved = false
                                    }
                                    s.status =
                                        "Layout selection changed. Review before comparing.".into();
                                    let r = &mut draft.roles[i];
                                    *r = match r {
                                        Role::Skip => Role::Practice,
                                        Role::Practice => Role::Check,
                                        Role::Check => Role::Skip,
                                    };
                                    cx.notify()
                                })),
                        );
                    }
                    if d.binding.is_some() {
                        roles = roles.child(line.flex_none())
                    } else {
                        content = content.child(line.flex_none())
                    }
                }
                if d.binding.is_some() {
                    content = content.child(roles.flex_none())
                }
                if ready {
                    actions = actions
                        .child(self.button("Run comparison", true, cx, |s, cx| s.run(false, cx)))
                }
                actions = actions.child(self.button("Save draft", false, cx, |s, _| {
                    let path = file(&s.base).with_extension("draft");
                    let data = serde_json::to_vec(&(key(&s.base["disk"]), &s.draft)).unwrap();
                    s.status = match fs::create_dir_all(path.parent().unwrap())
                        .map_err(|e| e.to_string())
                        .and_then(|_| blockloom_core::files::write_atomic(&path, data))
                    {
                        Ok(_) => "Draft saved locally for this scene revision.".into(),
                        Err(e) => e,
                    }
                }));
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(14.))
            .gap_3()
            .child(content)
            .child(
                div()
                    .text_color(self.kit.c("textDim"))
                    .child(if self.control.is_some() {
                        String::new()
                    } else {
                        self.status.clone()
                    }),
            )
            .child(actions)
    }
}
impl Editor {
    pub(super) fn open_skill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.checkout_pending.is_some() {
            return;
        }
        self.focus.focus(window, cx);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let body = cx.new(|_| Panel {
            kit: self.kit.clone(),
            commands: self.commands.clone(),
            id,
            base: Value::Null,
            doc: None,
            draft: None,
            report: None,
            control: None,
            status: "Checking saved project".into(),
            busy: true,
            prior: None,
            pending: None,
            scroll: ScrollHandle::new(),
        });
        let (width, content_height) = crate::layout::size(window);
        let spec = Dialog {
            title: "Skill Lab".into(),
            width,
            content_height,
            buttons: vec![],
            show_close: true,
        };
        let view =
            cx.new(|cx| StitchDialog::new(self.kit.clone(), spec, body.clone().into(), window, cx));
        self.show_dialog(view, Content::Skill(body), window, cx);
        let _ = self.commands.send(("_skill", json!({"id":id})));
    }
}
