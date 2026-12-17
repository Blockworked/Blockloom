use super::*;
use std::cell::RefCell;

const GAME: &str = "efecbdf8-24e4-4424-9f84-414c436bc168";
const UPLOAD: &str = "cd0c29ae-6055-4bd0-8e8d-21dc7238d354";
const ORIGIN: &str = "https://loom.canary.blockworked.com";

#[derive(Default)]
struct Fake {
    calls: RefCell<Vec<(String, String, Value)>>,
    replies: RefCell<std::collections::VecDeque<Result<Reply, String>>>,
}

impl Fake {
    fn reply(&self, status: u16, value: Value) {
        self.replies
            .borrow_mut()
            .push_back(Ok(Reply(status, value)));
    }
    fn lost(&self) {
        self.replies
            .borrow_mut()
            .push_back(Err("lost reply".into()));
    }
    fn rows(&self, revision: u64) {
        self.reply(200, json!([{"id":GAME,"kind":"game","revision":revision}]));
    }
}

impl Api for Fake {
    fn origin(&self) -> &str {
        ORIGIN
    }

    fn request(&self, method: &str, path: &str, data: &Value) -> Result<Reply, String> {
        self.calls
            .borrow_mut()
            .push((method.into(), path.into(), data.clone()));
        self.replies
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| panic!("Unexpected {method} {path}"))
    }
}

fn setup() -> (tempfile::TempDir, Journal, Fake) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir(&root).unwrap();
    let j = Journal::new(ORIGIN, "owner", &root, dir.path().join("data")).unwrap();
    (dir, j, Fake::default())
}

fn send(api: &Fake, j: &Journal, n: u64) -> Result<Draft, String> {
    save(api, j, json!({"value":n}), " Pond ", " demo ", false)
}

#[test]
fn create_replays_exact_request_and_keeps_preview_private() {
    let (dir, j, api) = setup();
    api.lost();
    assert!(send(&api, &j, 1).is_err());
    api.reply(200, json!({"id":GAME,"revision":1}));
    api.rows(1);
    let draft = send(&api, &j, 1).unwrap();
    assert_eq!(draft.preview_url, format!("{ORIGIN}/?draft={GAME}"));
    api.rows(1);
    assert_eq!(send(&api, &j, 1).unwrap().revision, 1);
    let calls = api.calls.borrow();
    assert_eq!(calls.len(), 4);
    assert_eq!(calls[0], calls[1]);
    assert_eq!(calls[0].1, "projects");
    assert_eq!(calls[0].2["project"]["name"], "Pond");
    assert!(id(&calls[0].2["requestId"]).is_ok());
    assert_eq!(calls[2].0, "GET");
    assert_eq!(fs::read_dir(dir.path().join("project")).unwrap().count(), 0);
}

#[test]
fn links_are_scoped_and_fail_closed() {
    let (dir, j, api) = setup();
    let lock = j.lock().unwrap();
    assert!(send(&api, &j, 1).is_err());
    drop(lock);
    api.reply(201, json!({"id":GAME,"revision":1}));
    send(&api, &j, 1).unwrap();
    let copy = dir.path().join("copy");
    fs::create_dir(&copy).unwrap();
    for (owner, path) in [("other", dir.path().join("project")), ("owner", copy)] {
        let other = Journal::new(ORIGIN, owner, &path, dir.path().join("data")).unwrap();
        assert!(other.read().unwrap().saved.is_none());
        let _lock = other.lock().unwrap();
        fs::copy(&j.path, &other.path).unwrap();
        assert!(other.read().is_err());
    }
    // The same folder and account on another server is a separate link.
    let root = dir.path().join("project");
    let production = Journal::new(
        "https://loom.blockworked.com",
        "owner",
        &root,
        dir.path().join("data"),
    )
    .unwrap();
    assert_ne!(production.path, j.path);
    assert!(production.read().unwrap().saved.is_none());
    fs::write(&j.path, "{").unwrap();
    assert!(send(&api, &j, 1).is_err());
}

#[test]
fn lost_save_requires_exact_remote_content_and_never_rebases() {
    let (_dir, j, api) = setup();
    api.reply(201, json!({"id":GAME,"revision":1}));
    send(&api, &j, 1).unwrap();
    api.rows(1);
    api.lost();
    assert!(send(&api, &j, 2).is_err());
    assert_eq!(api.calls.borrow()[2].2["revision"], 1);
    for n in [9, 2] {
        api.rows(2);
        api.reply(200,json!({"id":GAME,"revision":2,"kind":"game","title":"Pond","description":"demo","project":{"name":"Pond","value":n}}));
        assert_eq!(send(&api, &j, 2).is_ok(), n == 2);
    }
    api.rows(3);
    assert_eq!(send(&api, &j, 3).unwrap_err(), CONFLICT);
    assert_eq!(j.read().unwrap().saved.unwrap().revision, 2);
    assert_eq!(
        api.calls.borrow().iter().filter(|c| c.0 == "PUT").count(),
        1
    );
}

#[test]
fn packed_media_resumes_by_digest_replays_sealed_create_and_reuses() {
    let (_dir, j, api) = setup();
    let project = json!({"plugin_resources":[
        {"type_id":"Meshes","payload":{"mesh":{"positions":["xyz"],"clips":[{"frames":[["frame"]]}]}}},
        {"type_id":"Library","payload":{"image-z":{"pixels":["rgba1","abc"]},"audio-a":{"audio":vec!["a".repeat(8192);1024]}}}
    ]});
    let upload = |title| save(&api, &j, project.clone(), title, "", false);
    api.reply(201, json!({"upload":UPLOAD}));
    api.lost();
    assert!(upload("Pond").is_err());
    let digest = hash(&serde_json::to_vec(&api.calls.borrow()[1].2["chunks"]).unwrap());
    api.reply(
        200,
        json!({"upload":UPLOAD,"details":[{"index":0,"sha256":digest}]}),
    );
    api.reply(200, json!({"saved":true}));
    api.reply(200, json!({"saved":true}));
    api.lost();
    assert!(upload("Pond").is_err());
    api.reply(200, json!({"id":GAME,"revision":1}));
    api.rows(1);
    upload("Pond").unwrap();
    api.rows(1);
    api.reply(200, json!({"id":GAME,"revision":2}));
    upload("Lake").unwrap();
    let calls = api.calls.borrow();
    assert_eq!(calls[3].1, format!("uploads/{UPLOAD}/1"));
    let tail = calls[4].2["chunks"].as_array().unwrap();
    assert_eq!(
        &tail[tail.len() - 4..],
        json!(["rgba1", "abc", "xyz", "frame"]).as_array().unwrap()
    );
    assert_eq!(calls[5], calls[6]);
    assert_eq!(calls[5].2["parts"], 3);
    assert_eq!(calls[9].2["reuse"], true);
    assert!(calls[9].2.get("upload").is_none());
}

#[test]
fn public_link_requires_approved_exact_revision() {
    let (_dir, j, api) = setup();
    api.reply(201, json!({"id":GAME,"revision":1}));
    let draft = send(&api, &j, 1).unwrap();
    assert!(release(&api, &draft, false).is_err());
    assert_eq!(api.calls.borrow().len(), 1);
    api.reply(201, json!({"state":"pending"}));
    assert!(release(&api, &draft, true).is_err());
    api.lost();
    api.reply(200,json!([{"kind":"game","id":GAME,"revision":1,"releases":[{"revision":1,"state":"approved"}]}]));
    assert_eq!(
        release(&api, &draft, true).unwrap(),
        format!("{ORIGIN}/?game={GAME}")
    );
    assert_eq!(
        api.calls.borrow()[1].2,
        json!({"shareSource":true,"revision":1})
    );
    api.reply(409, json!({}));
    api.rows(2);
    assert_eq!(release(&api, &draft, true).unwrap_err(), CONFLICT);
}

#[test]
fn conflict_preserves_link_until_explicit_new_game_succeeds() {
    let (_dir, j, api) = setup();
    api.reply(201, json!({"id":GAME,"revision":1}));
    send(&api, &j, 1).unwrap();
    api.rows(1);
    api.reply(409, json!({"error":"conflict"}));
    assert_eq!(send(&api, &j, 2).unwrap_err(), CONFLICT);
    assert_eq!(j.read().unwrap().saved.unwrap().revision, 1);
    let new_game = || save(&api, &j, json!({"value":2}), "Lake", "", true);
    api.lost();
    assert!(new_game().is_err());
    assert_eq!(j.read().unwrap().saved.unwrap().id, GAME);
    let fresh = Uuid::new_v4().to_string();
    api.reply(201, json!({"id":fresh,"revision":1}));
    let draft = new_game().unwrap();
    assert_eq!(draft.id, fresh);
    assert_eq!(api.calls.borrow()[3], api.calls.borrow()[4]);
    let game_url = format!("{ORIGIN}/?game={fresh}");
    api.reply(201, json!({"state":"approved","gameUrl":game_url}));
    assert_eq!(release(&api, &draft, true).unwrap(), game_url);
}

#[test]
fn expired_or_corrupt_upload_is_replaced_without_reusing_bytes() {
    for expired in [false, true] {
        let (_dir, j, api) = setup();
        let mut link = j.read().unwrap();
        link.pending = Some(Attempt {
            upload: Some(UPLOAD.into()),
            snapshot: "fixture".into(),
            request_id: Some(Uuid::new_v4().to_string()),
            committing: false,
        });
        if expired {
            api.reply(404, json!({}));
        } else {
            api.reply(
                200,
                json!({"upload":UPLOAD,"details":[{"index":0,"sha256":"wrong"}]}),
            );
            api.reply(200, json!({"cancelled":true}));
        }
        api.reply(201, json!({"upload":GAME}));
        api.reply(200, json!({"saved":true}));
        let mut media = Media::default();
        media.parts.push(vec![json!("abc")]);
        let hashes = media.hashes();
        transfer(&api, &j, &mut link, media, &hashes).unwrap();
        assert_eq!(
            j.read().unwrap().pending.unwrap().upload.as_deref(),
            Some(GAME)
        );
        let calls = api.calls.borrow();
        assert_eq!(calls.iter().any(|c| c.0 == "DELETE"), !expired);
        assert_eq!(calls.last().unwrap().1, format!("uploads/{GAME}/0"));
    }
}

#[test]
fn duplicate_binding_blocks_both_folders() {
    let (dir, j, api) = setup();
    api.reply(201, json!({"id":GAME,"revision":1}));
    send(&api, &j, 1).unwrap();
    let copy = dir.path().join("copy");
    fs::create_dir(&copy).unwrap();
    let other = Journal::new(ORIGIN, "owner", &copy, dir.path().join("data")).unwrap();
    let mut link = j.read().unwrap();
    link.scope = other.scope.clone();
    other.write(&link).unwrap();
    for journal in [&j, &other] {
        assert!(
            send(&api, journal, 2)
                .unwrap_err()
                .contains("Two project folders")
        );
    }
    assert_eq!(api.calls.borrow().len(), 1);
}

#[test]
fn reopening_a_private_draft_is_not_a_public_update() {
    let api = Fake::default();
    for (states, expected) in [
        (vec![], false),
        (vec!["rejected"], false),
        (vec!["pending", "approved"], true),
    ] {
        let releases: Vec<_> = states.iter().map(|state| json!({"state":state})).collect();
        api.reply(200, json!([{"id":GAME,"kind":"game","releases":releases}]));
        assert_eq!(public_release(&api, GAME).unwrap(), expected);
    }
    api.reply(200, json!([]));
    assert_eq!(public_release(&api, GAME).unwrap_err(), CONFLICT);
}
