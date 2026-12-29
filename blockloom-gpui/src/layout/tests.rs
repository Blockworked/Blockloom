use super::{Review, Status, worker::Worker};
use crate::backend::PanelReply;
use blockloom_app::{AppHandle, Backend};
use serde_json::json;
use std::{env, path::PathBuf, process::Command, sync::mpsc, time::Duration};

#[test]
fn the_worker_can_only_create_the_reviewed_project() {
    const CHILD: &str = "BLOCKLOOM_LAYOUT_WORKER_TEST";
    let Some(home) = env::var_os(CHILD) else {
        let tmp = tempfile::tempdir().unwrap();
        let mut child = Command::new(env::current_exe().unwrap());
        child.env_clear();
        for key in ["PATH", "LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "SystemRoot"] {
            if let Some(value) = env::var_os(key) {
                child.env(key, value);
            }
        }
        let status = child
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env(CHILD, tmp.path())
            .env("HOME", tmp.path())
            .env("BLOCKLOOM_DATA_DIR", tmp.path().join("data"))
            .current_dir(tmp.path())
            .status()
            .unwrap();
        assert!(status.success());
        assert!(tmp.path().join("Test/.blockloom/layout.json").is_file());
        return;
    };
    let root = PathBuf::from(home);
    assert_eq!(
        root.canonicalize().unwrap(),
        env::current_dir().unwrap().canonicalize().unwrap()
    );
    let backend = Backend::start(AppHandle::new(|_| {}));
    let response = backend
        .dispatch("layout_status", json!({"expectedProject":""}))
        .unwrap();
    let status: Status = serde_json::from_value(response).unwrap();
    let (tx, rx) = mpsc::channel();
    let worker = Worker::start(backend.clone(), tx).unwrap();
    let draft = (status.spec, "Test".to_owned());
    let preview = |id| {
        worker.submit(id,json!({
            "expectedProject":"", "expectedRevision":status.revision, "requestId":format!("gpui-{id}"),
            "spec":draft.0, "name":draft.1, "location":root
        })).unwrap();
        let PanelReply::Layout(got, result) = rx.recv_timeout(Duration::from_secs(30)).unwrap()
        else {
            panic!("wrong panel")
        };
        assert_eq!(got, id);
        let mut review: Review = serde_json::from_value(result.unwrap()).unwrap();
        assert!(review.issue.is_none(), "{:?}", review.issue);
        review.request = Some(draft.clone());
        review
    };
    let first = preview(10);
    let cancelled = first.approval(&draft, status.revision).unwrap();
    backend
        .dispatch("layout_cancel", json!({"token":cancelled}))
        .unwrap();
    let checked = preview(11);
    assert!(!root.join("Test").exists());
    let mut alternate = draft.clone();
    alternate.0.seed += 1;
    assert!(checked.approval(&alternate, status.revision).is_none());
    assert!(checked.approval(&draft, status.revision + 1).is_none());
    assert!(
        backend
            .dispatch("layout_apply", json!({"token":cancelled}))
            .is_err()
    );
    let token = checked.approval(&draft, status.revision).unwrap();
    let project = backend
        .dispatch("layout_apply", json!({"token":token}))
        .unwrap();
    let analyze: Review = serde_json::from_value(
        backend
            .dispatch("layout_analyze", json!({"expectedProject":project["path"]}))
            .unwrap(),
    )
    .unwrap();
    assert!(analyze.report.is_some());
    assert!(analyze.approval(&draft, status.revision).is_none());
    drop(worker);
    backend.shutdown();
}
