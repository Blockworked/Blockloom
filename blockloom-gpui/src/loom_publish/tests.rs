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
    fn put_file(&self, path: &str, file: &Path) -> Result<Reply, String> {
        self.request("PUT", path, &json!(hash(&fs::read(file).unwrap())))
    }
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
        Released::Public(format!("{ORIGIN}/?game={GAME}"))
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
    assert_eq!(
        release(&api, &draft, true).unwrap(),
        Released::Public(game_url)
    );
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

const V1: &str = "0b7c6a43-3f54-4d8b-9a8e-4f0f7f9e1c01";
const V2: &str = "0b7c6a43-3f54-4d8b-9a8e-4f0f7f9e1c02";
const V3: &str = "0b7c6a43-3f54-4d8b-9a8e-4f0f7f9e1c03";

type Releases<'a> = &'a [(&'a str, u64, &'a str)];

fn row(kind: &str, revision: u64, releases: &[(&str, u64, &str)]) -> Value {
    let releases: Vec<_> = releases
        .iter()
        .map(|(id, revision, state)| json!({"id":id,"revision":revision,"state":state}))
        .collect();
    json!([{"id":GAME,"kind":kind,"revision":revision,"releases":releases}])
}

fn status_of(kind: &str, revision: u64, releases: &[(&str, u64, &str)]) -> Status {
    let api = Fake::default();
    api.reply(200, row(kind, revision, releases));
    remote_status(&api, GAME).unwrap()
}

#[test]
fn status_names_what_is_public_and_what_waits() {
    let cases: [(&str, u64, Releases, &str); 9] = [
        ("game", 1, &[], "Private draft. Nothing is public."),
        (
            "game",
            2,
            &[(V2, 2, "approved"), (V1, 1, "approved")],
            "Public: v2.",
        ),
        (
            "game",
            3,
            &[(V2, 2, "approved")],
            "Public: v2. The Loom draft has newer changes that aren't public.",
        ),
        (
            "game",
            2,
            &[(V2, 2, "withdrawn"), (V1, 1, "approved")],
            "Public: v1. The Loom draft has newer changes that aren't public.",
        ),
        (
            "game",
            2,
            &[(V2, 2, "rejected"), (V1, 1, "rejected")],
            "Removed from Loom. Its public links no longer work.",
        ),
        (
            "game",
            1,
            &[(V1, 1, "withdrawn")],
            "Withdrawn. The game link no longer works.",
        ),
        (
            "app",
            2,
            &[(V2, 2, "pending"), (V1, 1, "approved")],
            "v2 is waiting for review. v1 stays public.",
        ),
        (
            "app",
            1,
            &[(V1, 1, "pending")],
            "v1 is waiting for review. Nothing is public yet.",
        ),
        (
            "app",
            2,
            &[(V2, 2, "rejected"), (V1, 1, "approved")],
            "v2 wasn't approved. v1 stays public.",
        ),
    ];
    for (kind, revision, releases, expected) in cases {
        assert_eq!(status_of(kind, revision, releases).summary(), expected);
    }
    // Releases arrive in any order and are kept newest first.
    let s = status_of("game", 3, &[(V1, 1, "approved"), (V3, 3, "approved")]);
    assert_eq!(s.live().unwrap().id, V3);
    assert_eq!(s.fallback().unwrap().id, V1);
    assert_eq!(s.url(), format!("{ORIGIN}/?game={GAME}"));
    assert_eq!(
        status_of("app", 3, &[(V2, 2, "pending")])
            .pending()
            .unwrap()
            .id,
        V2
    );
}

#[test]
fn status_refuses_unknown_states_and_missing_games() {
    let api = Fake::default();
    api.reply(200, row("game", 1, &[(V1, 1, "published")]));
    assert_eq!(remote_status(&api, GAME).unwrap_err(), INVALID);
    api.reply(200, row("game", 1, &[("not-an-id", 1, "approved")]));
    assert_eq!(remote_status(&api, GAME).unwrap_err(), INVALID);
    api.reply(200, json!([]));
    assert_eq!(remote_status(&api, GAME).unwrap_err(), CONFLICT);
    api.reply(401, json!({}));
    assert!(remote_status(&api, GAME).unwrap_err().contains("sign in"));
}

#[test]
fn withdraw_takes_down_one_version_and_confirms_by_reading_back() {
    let api = Fake::default();
    let both = [(V2, 2, "approved"), (V1, 1, "approved")];
    api.reply(200, row("game", 2, &both));
    api.reply(200, json!({"state":"withdrawn"}));
    api.reply(
        200,
        row("game", 2, &[(V2, 2, "withdrawn"), (V1, 1, "approved")]),
    );
    let after = take_down(&api, GAME, V2).unwrap();
    assert_eq!(after.live().unwrap().id, V1);
    assert_eq!(
        api.calls.borrow()[1].1,
        format!("submissions/{V2}/withdraw")
    );

    // A lost reply is settled by the read-back, never by a second withdraw.
    api.reply(200, row("game", 2, &both));
    api.lost();
    api.reply(
        200,
        row("game", 2, &[(V2, 2, "withdrawn"), (V1, 1, "approved")]),
    );
    take_down(&api, GAME, V2).unwrap();
    api.reply(200, row("game", 2, &both));
    api.lost();
    api.reply(200, row("game", 2, &both));
    assert!(
        take_down(&api, GAME, V2)
            .unwrap_err()
            .contains("unconfirmed")
    );
    let withdrawals = api.calls.borrow().iter().filter(|c| c.0 == "POST").count();
    assert_eq!(withdrawals, 3);
}

#[test]
fn withdraw_only_touches_an_active_release_of_this_game() {
    let api = Fake::default();
    // Another game's release, or one already withdrawn, never reaches the server.
    for releases in [vec![(V1, 1, "approved")], vec![(V2, 2, "withdrawn")]] {
        api.reply(200, row("game", 2, &releases));
        assert!(
            take_down(&api, GAME, V2)
                .unwrap_err()
                .contains("no longer shared")
        );
    }
    assert!(api.calls.borrow().iter().all(|c| c.0 == "GET"));
    // A pending review can be withdrawn to unblock a newer revision.
    api.reply(200, row("app", 3, &[(V2, 2, "pending")]));
    api.reply(200, json!({"state":"withdrawn"}));
    api.reply(200, row("app", 3, &[(V2, 2, "withdrawn")]));
    assert!(take_down(&api, GAME, V2).unwrap().pending().is_none());
}

#[test]
fn app_revisions_go_to_review_and_keep_their_kind() {
    let (_dir, j, api) = setup();
    api.reply(201, json!({"id":GAME,"revision":1}));
    send(&api, &j, 1).unwrap();
    // The creator switched the project to App on Loom. A desktop save keeps it.
    api.reply(200, json!([{"id":GAME,"kind":"app","revision":1}]));
    api.reply(200, json!({"id":GAME,"revision":2}));
    let draft = send(&api, &j, 2).unwrap();
    assert_eq!(draft.kind, "app");
    assert_eq!(api.calls.borrow()[2].2["kind"], "app");
    let game_url = format!("{ORIGIN}/?game={GAME}");
    api.reply(201, json!({"id":V2,"state":"pending","gameUrl":game_url}));
    assert_eq!(release(&api, &draft, true).unwrap(), Released::InReview(2));
    assert_eq!(api.calls.borrow()[3].1, format!("projects/{GAME}/submit"));
    // A lost submit reconciles to the pending review instead of resubmitting.
    api.lost();
    api.reply(200, row("app", 2, &[(V2, 2, "pending")]));
    assert_eq!(release(&api, &draft, true).unwrap(), Released::InReview(2));
    // A game must never come back as merely pending.
    let mut game = draft.clone();
    game.kind = "game".into();
    api.reply(201, json!({"state":"pending","gameUrl":game_url}));
    assert!(release(&api, &game, true).is_err());
    // A kind switched on Loom after the save is a conflict, not a wrong request.
    api.lost();
    api.reply(200, row("game", 2, &[]));
    assert_eq!(release(&api, &draft, true).unwrap_err(), CONFLICT);
}

#[test]
fn hub_reads_the_cached_status_for_the_folder_only() {
    let (dir, j, api) = setup();
    let data = dir.path().join("data");
    let root = dir.path().join("project");
    assert!(known_in(&data, &root).is_none());
    api.reply(201, json!({"id":GAME,"revision":1}));
    send(&api, &j, 1).unwrap();
    assert!(known_in(&data, &root).is_none());
    let status = status_of("game", 1, &[(V1, 1, "approved")]);
    remember(&j, &status);
    assert_eq!(known_in(&data, &root).unwrap(), status);
    // A copied folder has a different scope and sees nothing.
    let copy = dir.path().join("copy");
    fs::create_dir(&copy).unwrap();
    assert!(known_in(&data, &copy).is_none());
    // A status for another draft is never cached.
    let mut other = status.clone();
    other.draft = Uuid::new_v4().to_string();
    remember(&j, &other);
    assert_eq!(known_in(&data, &root).unwrap(), status);
    // Linking the folder to a new game drops the old game's status.
    let fresh = Uuid::new_v4().to_string();
    api.reply(201, json!({"id":fresh,"revision":1}));
    save(&api, &j, json!({"value":9}), "Lake", "", true).unwrap();
    assert!(known_in(&data, &root).is_none());
    // Journals written before status existed still load.
    let mut link: Value = serde_json::from_slice(&fs::read(&j.path).unwrap()).unwrap();
    link.as_object_mut().unwrap().remove("status");
    link["saved"].as_object_mut().unwrap().remove("kind");
    fs::write(&j.path, serde_json::to_vec(&link).unwrap()).unwrap();
    assert_eq!(j.read().unwrap().saved.unwrap().kind, "game");
}

#[test]
fn loom_copy_rebuilds_the_draft_with_its_media_and_stays_outside_the_folder() {
    let (dir, _j, api) = setup();
    let project = json!({"name":"Pond","plugin_resources":[
        {"type_id":"Meshes","payload":{"mesh":{"positions":["xyz"],"clips":[{"frames":[["frame"]]}]}}},
        {"type_id":"Library","payload":{"image-z":{"pixels":["rgba1","abc"]},"audio-a":{"audio":vec!["a".repeat(8192);1024]}}}
    ]});
    let mut packed = project.clone();
    let media = Media::pack(&mut packed).unwrap();
    assert!(media.parts.len() > 1);
    let reply = json!({"id":GAME,"kind":"game","revision":4,"project":packed,"media":media.parts});
    api.reply(200, reply.clone());
    let copy: Value = serde_json::from_slice(&loom_copy(&api, GAME).unwrap()).unwrap();
    assert_eq!(copy, project);
    assert_eq!(api.calls.borrow()[0].1, format!("projects/{GAME}"));
    // A small draft comes back whole, with no media list.
    api.reply(200, json!({"id":GAME,"project":{"name":"Pond"}}));
    assert_eq!(loom_copy(&api, GAME).unwrap(), br#"{"name":"Pond"}"#);
    // Missing or extra chunks, or another draft, never produce a file.
    let mut short = reply.clone();
    short["media"].as_array_mut().unwrap().pop();
    api.reply(200, short);
    assert!(loom_copy(&api, GAME).is_err());
    let mut extra = reply.clone();
    extra["media"][0]
        .as_array_mut()
        .unwrap()
        .push(json!("more"));
    api.reply(200, extra);
    assert!(loom_copy(&api, GAME).is_err());
    let mut other = reply;
    other["id"] = json!(UPLOAD);
    api.reply(200, other);
    assert!(loom_copy(&api, GAME).is_err());
    api.reply(409, json!({"error":"Conflict"}));
    assert!(loom_copy(&api, GAME).is_err());
    let root = dir.path().join("project");
    fs::create_dir(root.join("assets")).unwrap();
    assert!(outside(&root, &dir.path().join("Pond.blockloom")));
    assert!(!outside(&root, &root.join("Pond.blockloom")));
    assert!(!outside(&root, &root.join("assets/Pond.blockloom")));
    assert!(!outside(&root, &dir.path().join("missing/Pond.blockloom")));
}

#[test]
fn reviewer_reasons_show_only_for_the_rejection_the_summary_names() {
    let noted = |kind: &str, note: Value, rows: &[(&str, u64, &str)]| {
        let mut reply = row(kind, 3, rows);
        reply[0]["releases"][0]["review_note"] = note;
        let api = Fake::default();
        api.reply(200, reply);
        remote_status(&api, GAME)
    };
    let removed = noted(
        "game",
        json!("Uses someone\u{7}else's art.\n  Ask first."),
        &[(V2, 2, "rejected"), (V1, 1, "rejected")],
    )
    .unwrap();
    assert!(removed.removed());
    assert_eq!(
        removed.reason(),
        Some("Uses someone else's art. Ask first.")
    );
    let app = noted(
        "app",
        json!("Menu does nothing."),
        &[(V3, 3, "rejected"), (V1, 1, "approved")],
    );
    assert_eq!(app.unwrap().reason(), Some("Menu does nothing."));
    // A newer review in progress replaces the old verdict.
    let waiting = noted(
        "app",
        json!(null),
        &[(V3, 3, "pending"), (V2, 2, "rejected")],
    )
    .unwrap();
    assert_eq!(waiting.reason(), None);
    let long = noted("app", json!("x".repeat(900)), &[(V3, 3, "rejected")]).unwrap();
    assert_eq!(long.reason().unwrap().len(), 500);
    assert!(
        noted("app", json!("   "), &[(V3, 3, "rejected")])
            .unwrap()
            .reason()
            .is_none()
    );
    assert!(noted("app", json!(5), &[(V3, 3, "rejected")]).is_err());
    // Older journals and servers without reasons still read.
    let status: Status = serde_json::from_value(json!({"draft":GAME,"kind":"game","revision":1,
        "releases":[{"id":V1,"revision":1,"state":"approved"}],"checked_at":0}))
    .unwrap();
    assert_eq!(status.releases[0].note, None);
}

#[test]
fn hosted_export_sends_only_game_packs_and_requires_build_consent() {
    let (dir, journal, api) = setup();
    let part = |kind: &str, bytes: &[u8]| json!({"file":format!("{kind}-{}.pack",hash(bytes)),"bytes":bytes.len()});
    let opening = part("opening", b"game");
    let scene = part("scene", b"lake");
    let manifest = json!({"version":1,"player":part("player",b"engine"),"opening":opening,
        "scenes":{"lake":{"part":scene,"files":{"assets/tree.png":4},"name":"Lake"}},"boot":"start"});
    fs::write(
        dir.path().join("scenes.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let file = |p: &Value| dir.path().join(p["file"].as_str().unwrap());
    fs::write(file(&opening), b"game").unwrap();
    fs::write(file(&scene), b"oops").unwrap();
    assert!(Hosted::open(dir.path()).is_err());
    fs::write(file(&scene), b"lake").unwrap();
    let build = Hosted::open(dir.path()).unwrap();
    api.reply(201, json!({"upload":UPLOAD}));
    api.reply(200, json!({"saved":true}));
    api.reply(200, json!({"saved":true}));
    api.reply(201, json!({"id":GAME,"revision":1}));
    let send = || {
        save_inner(
            &api,
            &journal,
            json!({"id":"local"}),
            "Lake",
            "",
            false,
            Some(&build),
        )
    };
    let draft = send().unwrap();
    api.reply(
        200,
        json!([{"id":GAME,"kind":"game","revision":1,"hosted":1}]),
    );
    assert_eq!(send().unwrap().revision, 1);
    api.reply(
        201,
        json!({"state":"approved","gameUrl":format!("{ORIGIN}/?game={GAME}")}),
    );
    assert!(release_format(&api, &draft, true, true).is_ok());
    let calls = api.calls.borrow();
    assert_eq!(calls.len(), 6);
    assert!(calls[1].1.contains("/opening-"));
    assert!(calls[2].1.contains("/scene-"));
    assert_eq!(calls[3].2["build"], manifest);
    assert!(calls[3].2.get("project").is_none());
    assert_eq!(calls[5].2, json!({"revision":1,"shareBuild":true}));
}
