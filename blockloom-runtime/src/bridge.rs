//! Talking to the editor over this process's own pipes.
//!
//! stdin carries [`EditorMessage`]s, one JSON object per line, read on a
//! background thread so a slow editor never stalls a frame. stdout carries
//! [`RuntimeMessage`]s the same way. Nothing else may print to stdout - a
//! stray `println!` would corrupt the stream, so logs go to stderr.
//!
//! Embedded in the editor, the same messages travel over channels instead:
//! [`attach`] hands [`send`] a sender and the engine is given the receiver.
//!
//! A built game has no editor on the other end: [`listen`] is never called,
//! [`attached`] is false, and the reports the editor would have shown are
//! dropped apart from the ones worth a line on stderr.

#[cfg(not(target_arch = "wasm32"))]
use blockloom_protocol::decode;
use blockloom_protocol::{EditorMessage, RuntimeMessage, encode};
#[cfg(not(target_arch = "wasm32"))]
use std::io::BufRead;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

static ATTACHED: AtomicBool = AtomicBool::new(false);

/// The embedded world's outgoing channel, tagged with which world owns it so
/// a world finishing late can't detach its successor.
static SINK: Mutex<Option<(u64, Sender<RuntimeMessage>)>> = Mutex::new(None);

/// Whether an editor is on the other end of the pipes. False in a built game,
/// which is how the runtime knows not to report, and that nothing can press
/// Play for it.
pub fn attached() -> bool {
    ATTACHED.load(Ordering::Relaxed)
}

/// [`attached`] as a run condition, for the systems that only exist to tell
/// the editor things.
pub fn editor_attached() -> bool {
    attached()
}

/// Starts the reader thread and hands back the channel its lines arrive on.
/// The channel closes when the editor closes the pipe, which is the signal to
/// shut down.
///
/// Web builds have no pipes: the channel stays open but never delivers, so a
/// world without an editor idles instead of exiting on a closed pipe.
pub fn listen() -> Receiver<EditorMessage> {
    let (tx, rx) = channel();
    #[cfg(target_arch = "wasm32")]
    std::mem::forget(tx);
    #[cfg(not(target_arch = "wasm32"))]
    {
        ATTACHED.store(true, Ordering::Relaxed);
        std::thread::Builder::new()
            .name("editor-stdin".to_string())
            .spawn(move || {
                let stdin = std::io::stdin();
                for line in stdin.lock().lines() {
                    let Ok(line) = line else { break };
                    match decode::<EditorMessage>(&line) {
                        Some(Ok(message)) => {
                            #[cfg(all(test, target_os = "linux", feature = "multiplayer"))]
                            if let EditorMessage::PreviewInput {
                                input: blockloom_protocol::PreviewInput::Key { down: true, code },
                            } = &message
                            {
                                eprintln!("092 pipe {} {code}", crate::lan::remote::probe_time());
                            }
                            if tx.send(message).is_err() {
                                break;
                            }
                        }
                        Some(Err(e)) => eprintln!("blockloom-runtime: bad message: {e}"),
                        None => {}
                    }
                }
            })
            .expect("failed to start the editor reader thread");
    }
    rx
}

/// Routes [`send`] into `outgoing` for the embedded world `world`.
#[cfg_attr(any(target_arch = "wasm32", target_os = "android"), allow(dead_code))]
pub fn attach(world: u64, outgoing: Sender<RuntimeMessage>) {
    ATTACHED.store(true, Ordering::Relaxed);
    if let Ok(mut sink) = SINK.lock() {
        *sink = Some((world, outgoing));
    }
}

/// Drops `world`'s sender, which is how the editor hears it has gone.
#[cfg_attr(any(target_arch = "wasm32", target_os = "android"), allow(dead_code))]
pub fn detach(world: u64) {
    if let Ok(mut sink) = SINK.lock()
        && sink.as_ref().is_some_and(|(owner, _)| *owner == world)
    {
        *sink = None;
    }
}

std::thread_local! {
    static SERVER_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Marks this thread as an integrated server's. Its client applies the same
/// effects and tells the editor about them, so the server only reports what
/// no client sees: the LAN session, scripts, what the blocks are doing and
/// fatal errors.
pub fn mark_server_thread() {
    SERVER_THREAD.with(|s| s.set(true));
}

/// Sends one message to the editor. A closed pipe is ignored: the editor is
/// gone and the window is about to follow. With no editor at all, only the
/// messages a player might need to see reach stderr - the devtools console
/// on the web, where printing would panic instead.
pub fn send(message: &RuntimeMessage) {
    if SERVER_THREAD.with(|s| s.get())
        && !matches!(
            message,
            RuntimeMessage::LanSession(_)
                | RuntimeMessage::ScriptLoaded { .. }
                | RuntimeMessage::Fatal { .. }
                | RuntimeMessage::PluginDiagnostics { .. }
                | RuntimeMessage::Workbench(_)
                | RuntimeMessage::Blocks(_)
        )
    {
        return;
    }
    send_here(message);
}

/// [`send`] for what only the authority knows, like whether a living world is
/// being kept: an integrated server's client can't tell the editor for it.
pub fn send_here(message: &RuntimeMessage) {
    if !attached() {
        match message {
            RuntimeMessage::Error { actor, message } if actor.is_empty() => {
                report(&format!("blockloom: {message}"))
            }
            RuntimeMessage::Error { actor, message } => {
                report(&format!("blockloom: {actor}: {message}"))
            }
            RuntimeMessage::Fatal { message } => report(&format!("blockloom: {message}")),
            _ => {}
        }
        return;
    }
    if let Ok(sink) = SINK.lock()
        && let Some((_, outgoing)) = sink.as_ref()
    {
        let _ = outgoing.send(message.clone());
        return;
    }
    let line = encode(message);
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    let _ = stdout.write_all(line.as_bytes());
    let _ = stdout.flush();
}

#[cfg(target_arch = "wasm32")]
fn report(message: &str) {
    crate::web::console_error(message);
}

#[cfg(not(target_arch = "wasm32"))]
fn report(message: &str) {
    eprintln!("{message}");
}
