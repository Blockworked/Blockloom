use super::{Editor, Pick};
use blockloom_core::{
    checkpoint_room::{Scenario, Spec},
    physics::sample,
    project::folder_name,
    scene::Mode,
};
use blockstitch_gpui::controls::{ControlEvent, EditAction, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Check, Control, Field};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::path::Path;

type Input = Entity<StitchControl>;

pub(super) enum Form {
    New(Draft),
    Delete {
        path: String,
        name: String,
        confirmation: Input,
        permanent: Input,
    },
}

pub(super) struct Draft {
    name: Input,
    location: Input,
    starter: Starter,
    pub busy: bool,
}

#[derive(Default)]
struct Starter {
    mode: Mode,
    sample: &'static str,
}

fn checkpoint(sample: &str) -> Option<Scenario> {
    match sample {
        "checkpoint-bridge" => Some(Scenario::Bridge),
        "checkpoint-supply" => Some(Scenario::Supply),
        _ => None,
    }
}

fn compatible(sample: &str, mode: Mode) -> bool {
    if checkpoint(sample).is_some() {
        mode == Mode::TwoD
    } else {
        sample::modes(sample).contains(&mode)
    }
}

impl Starter {
    fn switch(&mut self, mode: Mode) {
        self.mode = mode;
        if !compatible(self.sample, mode) {
            self.sample = "";
        }
    }

    fn args(&self, name: &str, location: &str) -> Option<Value> {
        let name = name.trim();
        (!name.is_empty()).then(|| {
            if let Some(scenario) = checkpoint(self.sample) {
                let spec = Spec {
                    scenario,
                    archive: true,
                    import: true,
                    travel: true,
                    export_archive: false,
                };
                return json!({"name": name, "location": location.trim(), "spec": spec});
            }
            json!({
                "name": name, "location": location.trim(), "mode": self.mode, "sample": self.sample
            })
        })
    }
}

fn sample_info(key: &'static str) -> (&'static str, &'static str) {
    match key {
        "checkpoint-bridge" => (
            "Checkpoint bridge",
            "Fork an intact bridge and choose the cart's route in each branch. Offline turns, no physics.",
        ),
        "checkpoint-supply" => (
            "Checkpoint supply",
            "Advance deliveries one turn at a time. Fork a branch while cargo is on the way. Offline only.",
        ),
        "physics-playground" => (
            "Physics playground",
            "Experiment with crates, a pendulum, a motor wheel, a breakable joint and a trigger zone.",
        ),
        "platformer" => (
            "Platformer",
            "Jump between platforms, collect coins and reach the flag.",
        ),
        "top-down" => (
            "Top down",
            "Collect gems in an arena while avoiding a patrolling guard.",
        ),
        "third-person" => (
            "Third person",
            "Walk, run and jump with a rigged character. A rolling boulder knocks the character limp.",
        ),
        "first-person" => (
            "First person",
            "Climb the stairs and collect every orb to open the door.",
        ),
        "vr-starter" => (
            "VR starter",
            "Throw things, shoot cans, climb a frame and pick your comfort on a wrist menu. Plays flat too.",
        ),
        "vr-co-op" => (
            "VR co-op",
            "The VR starter for up to four players on one network, each in a headset or at a desk. Press H to host or J to join.",
        ),
        "ui-puzzle" => (
            "Interface puzzle",
            "Turn on nine lights. Pressing a light flips it and its neighbours.",
        ),
        "lan-co-op" => (
            "LAN co-op",
            "Find four gems together in 2D or 3D. Press H to host or J to join a nearby game.",
        ),
        "doorways" => (
            "Doorways",
            "Move the crate with A and D, then W and S. In 3D, press 1, 2 or 3 to switch views.",
        ),
        "lily-pad-launch" => (
            "Lily Pad Launch",
            "Edit a frog drawing and a rocket model. Click them in Play to switch between 2D and 3D.",
        ),
        "two-villages" => (
            "Two villages",
            "Five people farm, forge and trade. Press M to leave: their world goes on without you, and while the game is closed.",
        ),
        "wild-meadows" => (
            "Wild meadows",
            "Grass, rabbits and foxes keep each other in check across three meadows.",
        ),
        "thaw-valley" => (
            "Thaw valley",
            "Snow melts into a river that two fields share. Work the dam, take water for the town and mind the flood.",
        ),
        "gatehouse" => (
            "Gatehouse",
            "Get past linked gates, a crate door, a charged lift, a bridge and a rail cart. Open Machines to rewire them.",
        ),
        "captured-workshop" => (
            "Captured workshop",
            "A room worked out from photos and depth maps, which takes a while to make. Carry its crate to the plate to get out. Open Captures to correct it.",
        ),
        "captured-outcrop" => (
            "Captured outcrop",
            "Ground, a ledge and boulders worked out from photos and a few depth maps, which takes a while to make. Find three stakes, or open Captures to correct it.",
        ),
        "terrarium" => (
            "Terrarium",
            "Made-up creatures grow, breed and change over generations in a glass box. Open Creatures to design your own.",
        ),
        "round-worlds" => (
            "Round worlds",
            "Walk a mountain coast on a small planet, pull the view out until all of it is in the picture, and visit its moon. Open Planets to change them or make another.",
        ),
        "star-system" => (
            "Star system",
            "A planet and its moon move by their own gravity. Watch the moon cover the sun from the landing, dim the star, and fly a pod to the moon and back. Open Star system to change it.",
        ),
        "sluice-yard" => (
            "Sluice yard",
            "Lift a parcel with a finite supply of water. Cut the bank, soak the clay and fire the kiln.",
        ),
        "lift-tower" => (
            "Lift tower",
            "Couriers share one lift between three floors. Ride with them, or press 1, 2 or 3 to send it.",
        ),
        "shifting-ground" => (
            "Shifting ground",
            "Raise the bridge with B, bury the road with R, and watch people find another way or wait.",
        ),
        "ferry-crossing" => (
            "Ferry crossing",
            "Travellers queue for a turning ferry while a goat takes the stepping stones.",
        ),
        "firefly-trail" => (
            "Firefly trail",
            "Visit every light once with the arrow keys. A simulation graph moves the fireflies.",
        ),
        "ink-drift" => (
            "Ink drift",
            "Find a path through ten drops. A simulation graph spreads ink behind the puzzle.",
        ),
        "island-hopper" => (
            "Island hopper",
            "Visit each port once. Change the simulation graph's seed to redraw the islands.",
        ),
        "corridor-valley" => (
            "Corridor valley",
            "Walk, ride and reshape a road with a bridge, a railway, a river and a path through a pipe. Drag their knots to redraw them.",
        ),
        "sketched-valley" => (
            "Sketched valley",
            "Find the inn at the end of the road, in a new valley every time. The land, woods, houses and road grow from a graph matched to two pictures.",
        ),
        "" => ("Empty", ""),
        _ => (key, ""),
    }
}

fn can_delete(entry: &Value, name: &str, confirmation: &str) -> bool {
    entry["available"] == true
        && entry["in_use"] == false
        && entry["name"] == name
        && !name.is_empty()
        && confirmation == name
}

fn text(field: &Input, cx: &App) -> String {
    field.read(cx).text().unwrap_or_default()
}

impl Editor {
    pub(super) fn library_field(
        &self,
        label: &'static str,
        value: &str,
        width: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Input {
        cx.new(|cx| {
            let mut field = StitchControl::new(
                Control::Field(Field {
                    text: value.into(),
                    placeholder_text: label.into(),
                    enabled: true,
                    ..Default::default()
                }),
                self.kit.clone(),
                window,
                cx,
            );
            field.size = Some((width, 34.));
            field.set_accessible_name(Some(label.into()), cx);
            field
        })
    }

    pub(crate) fn new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let default = self.state["default_project_location"]
            .as_str()
            .unwrap_or_default();
        let name = self.library_field("Name", "My Game", 460., window, cx);
        let location = self.library_field("Where to keep it", default, 368., window, cx);
        name.focus_handle(cx).focus(window, cx);
        name.update(cx, |field, cx| field.edit(EditAction::SelectAll, cx));
        for field in [&name, &location] {
            cx.subscribe(field, |this, _, event: &ControlEvent, cx| match event {
                ControlEvent::Edited(_) => cx.notify(),
                ControlEvent::Accepted => this.create_project(cx),
                _ => {}
            })
            .detach();
        }
        self.error = None;
        self.library.form = Some(Form::New(Draft {
            name,
            location,
            starter: Starter::default(),
            busy: false,
        }));
        cx.notify();
    }

    fn create_project(&mut self, cx: &mut Context<Self>) {
        let Some(Form::New(draft)) = &mut self.library.form else {
            return;
        };
        if draft.busy {
            return;
        }
        if let Some(args) = draft
            .starter
            .args(&text(&draft.name, cx), &text(&draft.location, cx))
        {
            draft.busy = true;
            let command = if checkpoint(draft.starter.sample).is_some() {
                "create_checkpoint_project"
            } else {
                "create_project"
            };
            self.request(command, args, cx);
        } else {
            self.error = Some("Give the project a name".into());
        }
        cx.notify();
    }

    pub(super) fn confirm_delete(
        &mut self,
        entry: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let confirmation = self.library_field("Project name", "", 460., window, cx);
        let permanent = cx.new(|cx| {
            StitchControl::new(
                Control::Check(Check {
                    enabled: true,
                    text: "Delete permanently instead of moving to the trash".into(),
                    ..Default::default()
                }),
                self.kit.clone(),
                window,
                cx,
            )
        });
        for field in [&confirmation, &permanent] {
            cx.subscribe(field, |_, _, _: &ControlEvent, cx| cx.notify())
                .detach();
        }
        confirmation.focus_handle(cx).focus(window, cx);
        self.error = None;
        self.library.form = Some(Form::Delete {
            path: entry["path"].as_str().unwrap_or_default().into(),
            name: entry["name"].as_str().unwrap_or_default().into(),
            confirmation,
            permanent,
        });
        cx.notify();
    }

    pub(super) fn cancel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(&self.library.form, Some(Form::New(draft)) if draft.busy) {
            return;
        }
        self.library.form = None;
        self.error = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn new_project_fields(&self, draft: &Draft, cx: &Context<Self>) -> impl IntoElement {
        let starter = &draft.starter;
        let name = text(&draft.name, cx);
        let location = text(&draft.location, cx);
        let parent = if location.trim().is_empty() {
            self.state["default_project_location"]
                .as_str()
                .unwrap_or_default()
        } else {
            location.trim()
        };
        let preview = Path::new(parent).join(folder_name(name.trim()));
        let location = draft.location.clone();
        let caption = |label: &'static str| {
            div()
                .text_size(px(12.))
                .text_color(self.kit.c("textDim"))
                .child(label)
        };
        let mut modes = div().flex().gap_2();
        for (mode, label) in [(Mode::TwoD, "2D"), (Mode::ThreeD, "3D")] {
            modes = modes.child(self.library_button(label, starter.mode == mode).on_click(
                cx.listener(move |this, _, _, cx| {
                    if let Some(Form::New(d)) = &mut this.library.form {
                        d.starter.switch(mode);
                        cx.notify();
                    }
                }),
            ));
        }
        let mut choices = div().flex().flex_wrap().gap_2();
        for sample in std::iter::once("")
            .chain(["checkpoint-bridge", "checkpoint-supply"])
            .chain(sample::SAMPLES)
            .filter(|s| compatible(s, starter.mode))
        {
            choices = choices.child(
                self.library_button(sample_info(sample).0, starter.sample == sample)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Form::New(d)) = &mut this.library.form {
                            d.starter.sample = sample;
                            cx.notify();
                        }
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .flex_none()
            .child(caption("Name"))
            .child(draft.name.clone())
            .child(caption("Where to keep it"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(draft.location.clone())
                    .child(self.library_button("Browse", false).on_click(cx.listener(
                        move |this, _, _, cx| this.pick(Pick::Parent(location.clone()), cx),
                    ))),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(self.kit.c("textDim"))
                    .child(format!("Project folder: {}", preview.display())),
            )
            .child(caption("Dimension"))
            .child(modes)
            .child(caption(if checkpoint(starter.sample).is_some() {
                "A fixed 2D room. Set archive and travel permissions in Project settings."
            } else if starter.mode.is_3d() {
                "Meshes and 3D physics, measured in metres. You can switch later."
            } else {
                "Sprites and flat physics, measured in pixels. You can switch later."
            }))
            .child(caption("Start from"))
            .child(choices)
            .when(!starter.sample.is_empty(), |d| {
                d.child(caption(sample_info(starter.sample).1))
            })
    }

    pub(super) fn render_form(
        &self,
        form: &Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let kit = &self.kit;
        let busy = matches!(form, Form::New(d) if d.busy);
        let mut footer = div()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .flex_none()
            .child(
                self.library_button("Cancel", false)
                    .when(busy, |b| b.opacity(0.4).tab_stop(false))
                    .on_click(cx.listener(|this, _, window, cx| this.cancel_form(window, cx))),
            );
        let mut body = div()
            .id("library-fields")
            .list_scroll_y(window, cx)
            .min_h_0();
        let title = match form {
            Form::New(draft) => {
                body = body.child(self.new_project_fields(draft, cx));
                footer = footer.child(
                    self.library_button(if busy { "Creating" } else { "Create" }, true)
                        .when(busy, |b| b.opacity(0.4).tab_stop(false))
                        .on_click(cx.listener(|this, _, _, cx| this.create_project(cx))),
                );
                "New project"
            }
            Form::Delete {
                path,
                name,
                confirmation,
                permanent,
            } => {
                let entry = self.state["library"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|e| e["path"] == *path)
                    .unwrap_or(&Value::Null);
                let forever = matches!(&permanent.read(cx).control, Control::Check(c) if c.checked);
                let enabled = can_delete(entry, name, &text(confirmation, cx));
                let label = if forever {
                    "Delete permanently"
                } else {
                    "Move to trash"
                };
                body = body.child(div().flex().flex_col().gap_2()
                    .child(format!("Delete “{name}” and everything in its folder?"))
                    .child(div().text_color(kit.c("textDim")).child(path.clone()))
                    .child(if forever {"This cannot be undone."} else {"You can restore the folder from the trash."})
                    .when(entry["in_use"] == true, |d| d.child(div().text_color(kit.c("warning"))
                        .child("This project is open in another editor. Close it there before deleting it.")))
                    .when(entry["name"] != *name || entry["available"] != true, |d| d.child(div().text_color(kit.c("warning"))
                        .child("The project changed or moved. Cancel and check the project list.")))
                    .child(permanent.clone()).child("Type the project name to confirm")
                    .child(confirmation.clone()));
                let path = path.clone();
                footer = footer.child(
                    self.library_button(label, false)
                        .text_color(kit.c("danger"))
                        .border_color(kit.c("danger"))
                        .when(!enabled, |b| {
                            b.opacity(0.4).tab_stop(false).cursor_default()
                        })
                        .when(enabled, |b| {
                            b.on_click(cx.listener(move |this, _, window, cx| {
                                this.cancel_form(window, cx);
                                this.request(
                                    "delete_project",
                                    json!({"path":path, "permanent":forever}),
                                    cx,
                                );
                            }))
                        }),
                );
                "Delete project?"
            }
        };
        div()
            .flex()
            .size_full()
            .items_center()
            .justify_center()
            .text_size(px(13.))
            .child(
                div()
                    .tab_group()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .w(px(506.))
                    .max_h(window.viewport_size().height - px(32.))
                    .bg(kit.c("panel"))
                    .p(px(22.))
                    .border_1()
                    .border_color(kit.c("borderSoft"))
                    .rounded(px(12.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(body)
                    .children(self.error.as_ref().map(|e| {
                        div()
                            .id("form-error")
                            .list_scroll_y(window, cx)
                            .max_h(px(65.))
                            .text_color(kit.c("danger"))
                            .child(e.clone())
                    }))
                    .child(footer),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Mode, Starter, can_delete, sample, sample_info};
    use blockloom_app::{AppHandle, Backend};
    use blockloom_core::{hub, project};
    use serde_json::{Value, json};
    use std::{env, fs, path::Path, process::Command};

    #[test]
    fn checkpoint_rooms_are_explicit_2d_starters() {
        for (sample, scenario) in [
            ("checkpoint-bridge", "Bridge"),
            ("checkpoint-supply", "Supply"),
        ] {
            let mut starter = Starter {
                sample,
                mode: Mode::TwoD,
            };
            assert!(super::compatible(sample, Mode::TwoD));
            assert!(!super::compatible(sample, Mode::ThreeD));
            assert_eq!(
                starter.args(" Test ", " /games ").unwrap(),
                json!({"name":"Test","location":"/games","spec":{"scenario":scenario,
                    "archive":true,"import":true,"travel":true,"export_archive":false}})
            );
            starter.switch(Mode::ThreeD);
            assert_eq!(starter.sample, "");
            assert!(starter.args("Test", "").unwrap().get("spec").is_none());
        }
    }

    #[test]
    fn dimension_changes_keep_only_compatible_templates() {
        let mut starter = Starter::default();
        assert_eq!(
            starter.args(" My Game ", " /games ").unwrap(),
            json!({"name":"My Game", "location":"/games", "mode":"TwoD", "sample":""})
        );
        assert!(starter.args("   ", "").is_none());
        for key in sample::SAMPLES {
            assert!(!sample_info(key).1.is_empty());
            starter.sample = key;
            starter.switch(Mode::ThreeD);
            let allowed = matches!(
                key,
                "physics-playground"
                    | "lan-co-op"
                    | "ui-puzzle"
                    | "third-person"
                    | "first-person"
                    | "vr-starter"
                    | "vr-co-op"
                    | "doorways"
                    | "lily-pad-launch"
                    | "two-villages"
                    | "sluice-yard"
                    | "lift-tower"
                    | "shifting-ground"
                    | "ferry-crossing"
                    | "corridor-valley"
                    | "sketched-valley"
                    | "gatehouse"
                    | "captured-workshop"
                    | "captured-outcrop"
                    | "terrarium"
                    | "round-worlds"
                    | "star-system"
            );
            assert_eq!(starter.sample, if allowed { key } else { "" });
            starter.sample = key;
            starter.switch(Mode::TwoD);
            assert_eq!(
                starter.sample,
                if matches!(
                    key,
                    "third-person"
                        | "first-person"
                        | "vr-starter"
                        | "vr-co-op"
                        | "two-villages"
                        | "sluice-yard"
                        | "lift-tower"
                        | "shifting-ground"
                        | "ferry-crossing"
                        | "corridor-valley"
                        | "sketched-valley"
                        | "gatehouse"
                        | "captured-workshop"
                        | "captured-outcrop"
                        | "terrarium"
                        | "round-worlds"
                        | "star-system"
                ) {
                    ""
                } else {
                    key
                }
            );
        }
    }

    #[test]
    fn deletion_needs_the_exact_current_name_and_an_idle_folder() {
        let mut entry = json!({"name":"Pond","available":true,"in_use":false});
        assert!(can_delete(&entry, "Pond", "Pond"));
        for typed in ["", "pond", "Pond "] {
            assert!(!can_delete(&entry, "Pond", typed));
        }
        assert!(!can_delete(&entry, "Before", "Before"));
        entry["in_use"] = true.into();
        assert!(!can_delete(&entry, "Pond", "Pond"));
        entry["in_use"] = false.into();
        entry["available"] = false.into();
        assert!(!can_delete(&entry, "Pond", "Pond"));
        assert!(!can_delete(&Value::Null, "Pond", "Pond"));
    }

    #[test]
    fn create_relocate_reopen_forget_and_import() {
        const CHILD: &str = "BLOCKLOOM_LIBRARY_TEST";
        if env::var_os(CHILD).is_none() {
            let root = tempfile::tempdir().unwrap();
            let mut child = Command::new(env::current_exe().unwrap());
            child.env_clear();
            for key in ["PATH", "LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "SystemRoot"] {
                if let Some(value) = env::var_os(key) {
                    child.env(key, value);
                }
            }
            let status = child
                .current_dir(root.path())
                .args(["--exact", std::thread::current().name().unwrap()])
                .env("HOME", root.path())
                .env("BLOCKLOOM_DATA_DIR", root.path().join("data"))
                .env("BLOCKLOOM_INSTALLATION", "dev-preview")
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success() && project::is_project_dir(&root.path().join("Moved")));
            return;
        }

        let root = env::current_dir().unwrap();
        assert_eq!(project::data_dir(), root.join("data/blockloom"));
        let backend = Backend::start(AppHandle::new(|_| {}));
        let run = |cmd: &str, args| {
            backend
                .dispatch(cmd, args)
                .unwrap_or_else(|e| panic!("{cmd}: {e}"))
        };
        let state = || run("get_state", json!({}));
        let starter = Starter {
            mode: Mode::ThreeD,
            sample: "third-person",
        };
        let args = starter.args(" Sky/Game ", root.to_str().unwrap()).unwrap();
        run("create_project", args);
        let dir = root.join("Sky-Game");
        assert!(dir.join(sample::FIGURE).is_file());
        assert_eq!(state()["project"]["world"]["mode"], "ThreeD");
        let export = root.join("Export.blockloom");
        run("export_project", json!({"path":export}));
        let zip = root.join("Export.zip");
        run("export_project", json!({"path":zip}));
        run("close_project", json!({}));
        let moved = root.join("Moved");
        fs::rename(&dir, &moved).unwrap();
        run("refresh_library", json!({}));
        assert_eq!(state()["library"][0]["available"], false);
        run("locate_project", json!({"path":dir,"folder":moved}));
        assert_eq!(state()["library"][0]["name"], "Sky/Game");
        fs::write(
            moved.join(".blockloom/hub.json"),
            r#"{"installation":"release-other"}"#,
        )
        .unwrap();
        assert!(
            backend
                .dispatch("open_project", json!({"path":moved}))
                .unwrap_err()
                .starts_with("wrong-editor:")
        );
        run("open_project", json!({"path":moved,"other_editor":true}));
        assert_eq!(
            hub::bound_installation(&moved).as_deref(),
            Some("release-other")
        );
        assert!(
            moved
                .join(".blockloom/backups")
                .read_dir()
                .unwrap()
                .next()
                .is_some()
        );
        run("close_project", json!({}));
        run(
            "open_project",
            json!({"path":moved,"other_editor":true,"rebind":true}),
        );
        assert_eq!(
            hub::bound_installation(&moved).as_deref(),
            Some("dev-preview")
        );
        run("close_project", json!({}));
        run("forget_project", json!({"path":moved}));
        assert_eq!(state()["library"], json!([]));
        assert!(project::is_project_dir(&moved));
        run("import_project", json!({"path":export}));
        assert_eq!(state()["project"]["name"], "Sky/Game");
        let imported = state()["project_path"].as_str().unwrap().to_owned();
        assert!(project::is_project_dir(Path::new(&imported)));
        run("close_project", json!({}));
        run("import_project", json!({"path":zip}));
        assert_eq!(state()["project"]["name"], "Sky/Game");
        let unzipped = state()["project_path"].as_str().unwrap().to_owned();
        assert_ne!(unzipped, imported);
        assert!(Path::new(&unzipped).join(sample::FIGURE).is_file());
        assert!(!Path::new(&unzipped).join(".blockloom/runtime").exists());
        run("close_project", json!({}));
        run("import_project", json!({"path":moved}));
        assert_eq!(state()["project"]["name"], "Sky/Game");
        let copied = state()["project_path"].as_str().unwrap().to_owned();
        assert!(Path::new(&copied).join(sample::FIGURE).is_file());
        assert!(project::is_project_dir(&moved));
        run("close_project", json!({}));
        backend.shutdown();
    }
}
