//! Tile building off the frame. Workers build a tile in one go. A browser
//! gives the game one thread, so there each frame builds a short slice.
use super::Piece;
use blockloom_engine::bevy::{
    platform::time::Instant,
    tasks::{Task, TaskPool, futures::check_ready},
};
use std::{cell::Cell, future::Future, pin::Pin, task::Poll, time::Duration};

/// Whether tiles build on the game's own thread.
pub const HERE: bool = cfg!(target_arch = "wasm32");
/// How long a frame spends on tiles the player can wait for.
pub const SLICE: Duration = Duration::from_millis(4);

thread_local! {
    static END: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Leaves the build here until the next frame once its slice has run out.
pub async fn pause() {
    let mut paused = false;
    std::future::poll_fn(|_| {
        if paused || END.get().is_none_or(|end| Instant::now() < end) {
            return Poll::Ready(());
        }
        paused = true;
        Poll::Pending
    })
    .await;
}

pub enum Job {
    Worker(Task<Vec<Piece>>),
    Here(Pin<Box<dyn Future<Output = Vec<Piece>> + Send>>),
}
impl Job {
    pub fn new(pool: &TaskPool, build: impl Future<Output = Vec<Piece>> + Send + 'static) -> Self {
        if HERE {
            Self::here(build)
        } else {
            Self::Worker(pool.spawn(build))
        }
    }
    pub fn here(build: impl Future<Output = Vec<Piece>> + Send + 'static) -> Self {
        Self::Here(Box::pin(build))
    }
    pub fn can_poll(&self) -> bool {
        match self {
            Self::Worker(task) => task.is_finished(),
            Self::Here(_) => true,
        }
    }
    /// The finished tile. Without an `end`, a build here runs to completion.
    pub fn poll(&mut self, end: Option<Instant>) -> Option<Vec<Piece>> {
        match self {
            Self::Worker(task) => check_ready(task),
            Self::Here(build) => {
                END.set(end);
                let built = check_ready(build);
                END.set(None);
                built
            }
        }
    }
}
