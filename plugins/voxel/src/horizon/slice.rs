//! Workers build whole tiles. Local fallback can yield between rows.
use super::Piece;
#[cfg(not(target_arch = "wasm32"))]
use blockloom_engine::bevy::tasks::{Task, TaskPool};
use blockloom_engine::bevy::{platform::time::Instant, tasks::futures::check_ready};
use std::{cell::Cell, future::Future, pin::Pin, task::Poll, time::Duration};

/// Whether the fallback runs on the game thread.
pub const HERE: bool = cfg!(target_arch = "wasm32");
/// Spend more of the frame filling a missing view, then give time back to play.
pub fn budget(settled: bool, resident: usize, wanted: usize) -> Duration {
    Duration::from_millis(if settled {
        4
    } else if resident * 2 < wanted {
        32
    } else {
        12
    })
}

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

type Build = Pin<Box<dyn Future<Output = Vec<Piece>> + Send>>;

pub enum Job {
    #[cfg(target_arch = "wasm32")]
    Remote(blockloom_engine::compute::Ticket, Build),
    #[cfg(not(target_arch = "wasm32"))]
    Worker(Task<Vec<Piece>>),
    Here(Build),
}
impl Job {
    #[cfg(not(target_arch = "wasm32"))]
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
            #[cfg(not(target_arch = "wasm32"))]
            Self::Worker(task) => task.is_finished(),
            #[cfg(target_arch = "wasm32")]
            Self::Remote(..) => true,
            Self::Here(_) => true,
        }
    }
    /// The finished tile. Without an `end`, a build here runs to completion.
    pub fn poll(&mut self, end: Option<Instant>) -> Option<Vec<Piece>> {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Self::Worker(task) => check_ready(task),
            #[cfg(target_arch = "wasm32")]
            Self::Remote(ticket, build) => match ticket.poll() {
                Poll::Pending => None,
                Poll::Ready(data) => {
                    if let Some(parts) = data.and_then(|bytes| super::wire::decode(&bytes)) {
                        return Some(parts);
                    }
                    poll_local(build, end)
                }
            },
            Self::Here(build) => poll_local(build, end),
        }
    }
}

fn poll_local(build: &mut Build, end: Option<Instant>) -> Option<Vec<Piece>> {
    END.set(end);
    let built = check_ready(build);
    END.set(None);
    built
}
