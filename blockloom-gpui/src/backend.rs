use blockloom_app::{AppHandle, Backend, Event};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

pub type Command = (&'static str, Value);
pub struct Reply {
    pub state: Result<Value, String>,
    pub error: Option<String>,
}

pub fn start() -> (
    mpsc::Sender<Command>,
    async_channel::Receiver<Reply>,
    std::thread::JoinHandle<()>,
) {
    let (commands, jobs) = mpsc::channel::<Command>();
    let (send, replies) = async_channel::unbounded();
    let worker = std::thread::spawn(move || {
        let changed = Arc::new(AtomicBool::new(true));
        let flag = changed.clone();
        let backend = Backend::start(AppHandle::new(move |event| {
            if matches!(event, Event::State(_)) {
                flag.store(true, Ordering::Release);
            }
        }));
        let mut error = None;
        loop {
            if changed.swap(false, Ordering::AcqRel) || error.is_some() {
                let state = backend
                    .state_json()
                    .and_then(|data| serde_json::from_str(&data).map_err(|e| e.to_string()));
                if send
                    .send_blocking(Reply {
                        state,
                        error: error.take(),
                    })
                    .is_err()
                {
                    break;
                }
            }
            match jobs.recv_timeout(Duration::from_secs(3)) {
                Ok(("quit", _)) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok((name, args)) => {
                    error = backend.dispatch(name, args).err();
                    changed.store(true, Ordering::Release);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // Refresh the project lock and follow saves from other editors.
                    let _ = backend.dispatch("sync_status", json!({}));
                }
            }
        }
        backend.shutdown();
    });
    (commands, replies, worker)
}
