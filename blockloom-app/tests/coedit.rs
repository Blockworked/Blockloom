//! Share for editing and Join between two editors over loopback, and undo
//! that takes back only the person's own edits.

use blockloom_app::{AppHandle, Backend};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

struct Editor(Backend);

impl Editor {
    fn start() -> Self {
        let backend = Backend::start(AppHandle::new(|_| {}));
        backend.save_when_idle(Duration::from_millis(300));
        Self(backend)
    }

    fn run(&self, command: &str, args: Value) -> Value {
        self.0
            .dispatch(command, args.clone())
            .unwrap_or_else(|e| panic!("{command} {args}: {e}"))
    }

    fn state(&self) -> Value {
        serde_json::from_str(&self.0.state_json().unwrap()).unwrap()
    }

    /// The open scene's actors as (id, name, visible).
    fn actors(&self) -> Vec<(String, String, bool)> {
        let state = self.state();
        state["project"]["actors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                (
                    a["id"].as_str().unwrap().to_owned(),
                    a["name"].as_str().unwrap().to_owned(),
                    a["components"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .all(|c| c["visible"] != false),
                )
            })
            .collect()
    }

    fn actor(&self, id: &str) -> Option<(String, bool)> {
        self.actors()
            .into_iter()
            .find(|(i, ..)| i == id)
            .map(|(_, n, v)| (n, v))
    }

    fn wait(&self, what: &str, ok: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !ok(self) {
            assert!(start.elapsed() < Duration::from_secs(20), "never {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[test]
fn two_editors_share_and_undo_only_their_own_edits() {
    let data = std::env::temp_dir().join(format!("blockloom-coedit-{}", uuid::Uuid::new_v4()));
    let projects = data.join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", &data);
    }
    let a = Editor::start();
    let b = Editor::start();
    a.run(
        "create_project",
        json!({"name": "Shared", "location": projects, "mode": "TwoD"}),
    );
    b.run(
        "create_project",
        json!({"name": "Mine", "location": projects, "mode": "TwoD"}),
    );
    a.run("add_actor", json!({"shape": "Circle", "name": "Ball"}));

    let shared = a.run("share_edit", json!({"bind": "127.0.0.1:0"}));
    assert_eq!(shared["role"], "host");
    let invite = shared["invite"].as_str().unwrap().to_owned();
    b.run("join_edit", json!({"invite": invite}));
    b.wait("joined", |b| b.state()["coedit"]["joined"] == true);
    b.wait("got the shared project", |b| {
        b.actors().iter().any(|(_, n, _)| n == "Ball")
    });
    a.wait("saw the guest", |a| a.state()["coedit"]["peers"] == 1);
    let ball = a
        .actors()
        .into_iter()
        .find(|(_, n, _)| n == "Ball")
        .unwrap()
        .0;
    assert_eq!(b.actor(&ball).map(|(n, _)| n).as_deref(), Some("Ball"));

    // A renames the ball; B hides the same ball.
    a.run("rename_actor", json!({"actorId": ball, "name": "Renamed"}));
    b.wait("got the rename", |b| {
        b.actor(&ball).is_some_and(|(n, _)| n == "Renamed")
    });
    b.run(
        "set_actor_visible",
        json!({"actorId": ball, "visible": false}),
    );
    a.wait("got the hide", |a| a.actor(&ball).is_some_and(|(_, v)| !v));

    // A's undo takes back only the rename: the ball stays hidden.
    assert_eq!(a.state()["can_undo"], true);
    a.run("undo", json!({}));
    assert_eq!(a.actor(&ball), Some(("Ball".into(), false)));
    b.wait("got the undo", |b| {
        b.actor(&ball) == Some(("Ball".into(), false))
    });

    // B's undo takes back only the hide.
    b.run("undo", json!({}));
    assert_eq!(b.actor(&ball), Some(("Ball".into(), true)));
    a.wait("got their undo", |a| {
        a.actor(&ball) == Some(("Ball".into(), true))
    });

    // A redoes the rename; both see it, the ball still shown.
    a.run("redo", json!({}));
    b.wait("got the redo", |b| {
        b.actor(&ball) == Some(("Renamed".into(), true))
    });

    b.run("stop_edit", json!({}));
    assert!(b.state()["coedit"].is_null());
    a.wait("saw the guest leave", |a| a.state()["coedit"]["peers"] == 0);
    a.run("stop_edit", json!({}));
}
