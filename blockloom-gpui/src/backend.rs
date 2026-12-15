use blockloom_app::{AppHandle, Backend, Event};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub type Command = (&'static str, Value);
pub struct Reply {
    pub state: Result<Value, String>,
    pub can_paste: bool,
    pub error: Option<String>,
}

// Keep fragments on the command worker so a cut finishes before the next actor selection.
pub(crate) fn dispatch(
    backend: &Backend,
    copied: &mut Option<Value>,
    name: &str,
    mut args: Value,
) -> Result<(), String> {
    match name {
        "show_game" => {
            backend.dispatch("set_preview_headless", json!({"headless":true}))?;
            backend.dispatch("set_preview_enabled", json!({"enabled":true}))?;
            backend.dispatch("open_world", json!({}))?;
        }
        "copy_instructions" | "cut_instruction" | "cut_strand" => {
            let fragment = backend.dispatch("copy_instructions", args.clone())?;
            *copied = Some(fragment);
            if name == "cut_strand" {
                backend.dispatch("remove_strand", args)?;
            } else if name == "cut_instruction" {
                backend.dispatch("remove_instruction", args)?;
            }
        }
        "paste_fragment" => {
            args["fragment"] = copied
                .clone()
                .ok_or("No blocks copied: copy a block first")?;
            backend.dispatch(name, args)?;
        }
        _ => {
            backend.dispatch(name, args)?;
            if name == "close_project" {
                *copied = None;
            }
        }
    }
    Ok(())
}

pub fn start(
    _route: crate::ring::Route,
) -> (
    mpsc::Sender<Command>,
    async_channel::Receiver<Reply>,
    std::thread::JoinHandle<()>,
) {
    let (commands, jobs) = mpsc::channel::<Command>();
    let (send, replies) = async_channel::unbounded();
    let worker = std::thread::spawn(move || {
        let changed = Arc::new(AtomicBool::new(true));
        let flag = changed.clone();
        let handle = AppHandle::new(move |event| {
            if matches!(event, Event::State(_)) {
                flag.store(true, Ordering::Release);
            }
        })
        .with_offscreen_preview();
        #[cfg(target_os = "linux")]
        let handle = handle.with_frame_sink(move |socket| _route.offer(socket));
        let backend = Backend::start(handle);
        let mut error = None;
        let mut copied = None;
        let mut last_sync = Instant::now();
        loop {
            if changed.swap(false, Ordering::AcqRel) || error.is_some() {
                let state = backend
                    .state_json()
                    .and_then(|data| serde_json::from_str(&data).map_err(|e| e.to_string()));
                if send
                    .send_blocking(Reply {
                        state,
                        can_paste: copied.is_some(),
                        error: error.take(),
                    })
                    .is_err()
                {
                    break;
                }
            }
            if last_sync.elapsed() >= Duration::from_secs(3) {
                let _ = backend.dispatch("sync_status", json!({}));
                last_sync = Instant::now();
            }
            match jobs.recv_timeout(Duration::from_millis(100)) {
                Ok(("quit", _)) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok((name, args)) => {
                    error = dispatch(&backend, &mut copied, name, args).err();
                    if name != "preview_input" {
                        changed.store(true, Ordering::Release);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        backend.shutdown();
    });
    (commands, replies, worker)
}
