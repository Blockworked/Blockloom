//! Cancellation stays on the command thread. One job runs and one draft can wait.
use crate::backend::PanelReply;
use blockloom_app::Backend;
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
    mpsc,
};

pub(crate) struct Worker {
    input: Option<mpsc::SyncSender<(u64, Value)>>,
    live: Arc<AtomicU64>,
    task: Option<std::thread::JoinHandle<()>>,
    backend: Backend,
}

impl Worker {
    pub fn start(backend: Backend, replies: mpsc::Sender<PanelReply>) -> Result<Self, String> {
        let (input, jobs) = mpsc::sync_channel::<(u64, Value)>(1);
        let live = Arc::new(AtomicU64::new(0));
        let current = live.clone();
        let owner = backend.clone();
        let task = std::thread::Builder::new()
            .name("room-preview".into())
            .spawn(move || {
                while let Ok((id, args)) = jobs.recv() {
                    if id != current.load(Ordering::Acquire) {
                        continue;
                    }
                    let result = backend.dispatch("layout_preview", args);
                    if id != current.load(Ordering::Acquire) {
                        if let Ok(v) = result
                            && let Some(token) = v["token"].as_str()
                        {
                            let _ = backend.dispatch("layout_cancel", json!({"token":token}));
                        }
                    } else if replies.send(PanelReply::Layout(id, result)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| format!("Could not start a layout preview ({e}): reopen the editor."))?;
        Ok(Self {
            input: Some(input),
            live,
            task: Some(task),
            backend: owner,
        })
    }

    pub fn submit(&self, id: u64, args: Value) -> Result<(), String> {
        self.live.store(id, Ordering::Release);
        self.input
            .as_ref()
            .unwrap()
            .try_send((id, args))
            .map_err(|_| "Previous preview is still closing: try again in a moment.".into())
    }

    pub fn cancel(&self, id: u64) {
        let _ = self
            .live
            .compare_exchange(id, 0, Ordering::AcqRel, Ordering::Relaxed);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let id = self.live.swap(0, Ordering::AcqRel);
        if id != 0 {
            let _ = self
                .backend
                .dispatch("layout_cancel", json!({"requestId":format!("gpui-{id}")}));
        }
        self.input.take();
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}
