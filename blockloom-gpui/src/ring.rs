//! A slot belongs to the child until Finished, then to the viewer until GPU use ends.
use anyhow::Context;
use blockloom_protocol::frames::{FromView, FromWorld, read_frame, write_frame};
use std::{
    io,
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

#[derive(Default, Clone)]
pub struct Route {
    sink: Arc<Mutex<Option<mpsc::Sender<UnixStream>>>>,
    prefer_linear: bool,
}
impl Route {
    // Keep the backend's sender, but give the new viewer a fresh socket
    // and avoid drawing into the same tiled format that just failed.
    pub fn retry(&self) -> Self {
        Self {
            sink: self.sink.clone(),
            prefer_linear: true,
        }
    }

    pub fn offer(&self, socket: UnixStream) -> bool {
        self.sink
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|send| send.send(socket).is_ok())
    }
    pub fn listen(&self) -> mpsc::Receiver<UnixStream> {
        let (tx, rx) = mpsc::channel();
        *self.sink.lock().unwrap() = Some(tx);
        rx
    }
}

pub type Viewport = (u32, u32, f32);
pub const DEFAULT_VIEWPORT: Viewport = (960, 720, 1.);

pub struct Images {
    slots: Arc<Mutex<Slots>>,
    pub width: u32,
    pub height: u32,
    pub modifier: u64,
    pub planes: Vec<(OwnedFd, u32, u32)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Owner {
    Free,
    Drawing,
    Ready,
    Display,
}
#[derive(Default)]
struct Slots {
    owners: Vec<Owner>,
    ready: Option<usize>,
}
impl Slots {
    fn claim(&mut self) -> Option<usize> {
        let i = self.owners.iter().position(|o| *o == Owner::Free)?;
        self.owners[i] = Owner::Drawing;
        Some(i)
    }
    fn finish(&mut self, i: usize) {
        if self.owners.get(i) != Some(&Owner::Drawing) {
            return;
        }
        if let Some(prev) = self.ready.replace(i) {
            self.owners[prev] = Owner::Free;
        }
        self.owners[i] = Owner::Ready;
    }
    fn present(&mut self) -> Option<usize> {
        let i = self.ready.take()?;
        self.owners[i] = Owner::Display;
        Some(i)
    }
    fn release(&mut self, i: usize) {
        if self.owners.get(i) == Some(&Owner::Display) {
            self.owners[i] = Owner::Free;
        }
    }
}

/// The active ring is replaced atomically with its slot ownership on resize.
pub struct Session {
    sockets: mpsc::Receiver<UnixStream>,
    pub viewport: Viewport,
    pub size: Option<(u32, u32)>,
    pub link: Option<Link>,
    since: Instant,
    installed: bool,
    prefer_linear: bool,
}

impl Session {
    pub fn new(route: &Route) -> Self {
        Self {
            sockets: route.listen(),
            viewport: DEFAULT_VIEWPORT,
            size: None,
            link: None,
            since: Instant::now(),
            installed: false,
            prefer_linear: route.prefer_linear,
        }
    }

    pub fn poll(
        &mut self,
        modifiers: &[u64],
        shown: bool,
        hidden: bool,
    ) -> anyhow::Result<Option<Images>> {
        if let Ok(socket) = self.sockets.try_recv() {
            anyhow::ensure!(self.link.is_none(), "runtime replaced its frame socket");
            let tiled = if self.prefer_linear && modifiers.contains(&0) {
                Vec::new()
            } else {
                modifiers.iter().copied().filter(|&m| m != 0).collect()
            };
            self.link = Some(Link::start(socket, tiled, self.viewport)?);
            self.since = Instant::now();
        }
        if let Some(link) = &mut self.link {
            link.tick(self.viewport);
            match link.images.try_recv() {
                Ok(Ok(images)) => {
                    self.size = Some((images.width, images.height));
                    link.slots = images.slots.clone();
                    self.installed = true;
                    self.since = Instant::now();
                    return Ok(Some(images));
                }
                Ok(Err(e)) => return Err(e),
                Err(mpsc::TryRecvError::Disconnected) => anyhow::bail!("frame reader stopped"),
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        // A hidden Game tab can import its ring before it ever presents a frame.
        if self.installed && hidden {
            self.since = Instant::now();
        }
        // Bevy compiles 3D pipelines synchronously after installing the ring.
        // Keep the short connection watchdog separate from cold shader startup.
        let timeout = if self.installed { 45 } else { 12 };
        anyhow::ensure!(
            shown || self.since.elapsed() < Duration::from_secs(timeout),
            "no {} within {timeout}s",
            if self.installed {
                "first GPU frame"
            } else {
                "frame buffers"
            }
        );
        Ok(None)
    }
}

pub struct Link {
    socket: UnixStream,
    slots: Arc<Mutex<Slots>>,
    images: mpsc::Receiver<anyhow::Result<Images>>,
    pace: mpsc::SyncSender<Viewport>,
}

impl Link {
    pub fn start(
        mut stream: UnixStream,
        modifiers: Vec<u64>,
        initial: Viewport,
    ) -> io::Result<Self> {
        stream.set_write_timeout(Some(Duration::from_millis(250)))?;
        let socket = stream.try_clone()?;
        let output = Arc::new(Mutex::new(stream.try_clone()?));
        let tell = move |msg| write_frame(&mut output.lock().unwrap(), &msg, &[], &[]);
        let resize = |(width, height, scale)| FromView::Viewport {
            width,
            height,
            scale,
        };
        tell(resize(initial))?;
        tell(FromView::Offer {
            version: 1,
            modifiers,
        })?;
        let (tx, images) = mpsc::channel();
        let (pace, rx) = mpsc::sync_channel(1);
        let tick = tell.clone();
        std::thread::Builder::new()
            .name("preview-pace".into())
            .spawn(move || {
                let mut sent = initial;
                while let Ok(viewport) = rx.recv() {
                    if sent != viewport {
                        if tick(resize(viewport)).is_err() {
                            break;
                        }
                        sent = viewport;
                    }
                    if tick(FromView::Presented).is_err() {
                        break;
                    }
                }
            })?;
        let slots = Arc::new(Mutex::new(Slots::default()));
        std::thread::Builder::new()
            .name("preview-ring".into())
            .spawn(move || {
                let result = receive_ring(&mut stream, &tx, tell);
                if let Err(e) = result {
                    let _ = tx.send(Err(e));
                }
            })?;
        Ok(Self {
            socket,
            slots,
            images,
            pace,
        })
    }
    pub fn present(&self) -> Option<usize> {
        self.slots.lock().unwrap().present()
    }
    pub fn release(&self, i: usize) {
        self.slots.lock().unwrap().release(i);
    }
    pub fn tick(&self, viewport: Viewport) {
        let _ = self.pace.try_send(viewport);
    }
}
// Each install gets a fresh slot table. The UI may still be presenting the
// previous generation while this thread starts accepting frames for the next.
fn receive_ring(
    stream: &mut UnixStream,
    tx: &mpsc::Sender<anyhow::Result<Images>>,
    tell: impl Fn(FromView) -> io::Result<()>,
) -> anyhow::Result<()> {
    let mut current = 0;
    let mut ring = Arc::new(Mutex::new(Slots::default()));
    loop {
        let (msg, fds, _) =
            read_frame::<FromWorld>(stream).context("reading the runtime frame socket")?;
        let reply = match msg {
            FromWorld::Install {
                width,
                height,
                modifier,
                offsets,
                strides,
            } => {
                anyhow::ensure!(
                    (16..=8192).contains(&width)
                        && (16..=8192).contains(&height)
                        && !fds.is_empty()
                        && offsets.len() == fds.len()
                        && strides.len() == fds.len(),
                    "invalid GPU ring ({width}x{height}, {} buffers)",
                    fds.len()
                );
                current += 1;
                ring = Arc::new(Mutex::new(Slots {
                    owners: vec![Owner::Free; fds.len()],
                    ready: None,
                }));
                let planes = fds
                    .into_iter()
                    .zip(offsets)
                    .zip(strides)
                    .map(|((fd, o), s)| (fd, o, s))
                    .collect();
                if tx
                    .send(Ok(Images {
                        slots: ring.clone(),
                        width,
                        height,
                        modifier,
                        planes,
                    }))
                    .is_err()
                {
                    return Ok(());
                }
                FromView::Installed {
                    generation: current,
                }
            }
            FromWorld::Claim { generation } if current != 0 => FromView::Claimed {
                index: if generation == current {
                    ring.lock().unwrap().claim()
                } else {
                    None
                },
            },
            FromWorld::Finished {
                generation, index, ..
            } if current != 0 => {
                if generation == current {
                    ring.lock().unwrap().finish(index);
                }
                continue;
            }
            FromWorld::Clear if current == 0 => continue,
            FromWorld::Clear => anyhow::bail!("runtime cleared its GPU buffers"),
            FromWorld::Shm { .. } => anyhow::bail!("runtime switched to read-back frames"),
            _ => anyhow::bail!("unknown frame generation"),
        };
        tell(reply).context("replying to the runtime frame socket")?;
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_reuse_a_displayed_buffer_before_release() {
        let mut slots = Slots {
            owners: vec![Owner::Free; 3],
            ready: None,
        };
        for i in 0..3 {
            assert_eq!(slots.claim(), Some(i));
            slots.finish(i);
            assert_eq!(slots.present(), Some(i));
        }
        assert_eq!(slots.claim(), None);
        slots.release(1);
        assert_eq!(slots.claim(), Some(1));
        slots.release(1);
        assert_eq!(slots.claim(), None);
        slots.finish(1);
        slots.release(0);
        slots.claim();
        slots.finish(0);
        assert_eq!(slots.present(), Some(0));
        assert_eq!(slots.claim(), Some(1));
    }

    #[test]
    fn direct_session_offers_tiled_modifiers_and_stops_before_fallback() {
        let route = Route::default();
        let mut session = Session::new(&route);
        let (socket, mut child) = UnixStream::pair().unwrap();
        child
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        assert!(route.offer(socket));
        assert!(session.poll(&[0, 42], false, false).unwrap().is_none());
        let receive = |s: &mut UnixStream| read_frame::<FromView>(s).unwrap().0;
        assert!(matches!(receive(&mut child), FromView::Viewport { .. }));
        assert!(
            matches!(receive(&mut child), FromView::Offer { modifiers, .. } if modifiers == [42])
        );
        assert!(matches!(receive(&mut child), FromView::Presented));
        session.since -= Duration::from_secs(13);
        assert!(session.poll(&[], true, false).is_ok());
        assert!(session.poll(&[], false, false).is_err());
        assert!(route.offer(UnixStream::pair().unwrap().0));
        assert!(session.poll(&[], true, false).is_err());
        drop(session);
        assert!(!route.offer(UnixStream::pair().unwrap().0));
    }

    #[test]
    fn startup_retry_uses_a_new_connection_and_only_offers_supported_buffers() {
        let route = Route::default();
        let old = Session::new(&route);
        for (modifiers, expected) in [(vec![0, 42], vec![]), (vec![42], vec![42])] {
            let mut session = Session::new(&route.retry());
            let (socket, mut child) = UnixStream::pair().unwrap();
            child
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            assert!(route.offer(socket));
            assert!(old.sockets.try_recv().is_err());
            assert!(session.poll(&modifiers, false, false).unwrap().is_none());
            let receive = |s: &mut UnixStream| read_frame::<FromView>(s).unwrap().0;
            assert!(matches!(receive(&mut child), FromView::Viewport { .. }));
            assert!(
                matches!(receive(&mut child), FromView::Offer { modifiers, .. } if modifiers == expected)
            );
            assert!(matches!(receive(&mut child), FromView::Presented));
            drop(child);
            let error = session
                .link
                .as_ref()
                .unwrap()
                .images
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .err()
                .unwrap();
            assert!(error.is::<io::Error>());
        }
    }

    #[test]
    fn cold_shader_compilation_gets_a_separate_bounded_first_frame_timeout() {
        use std::os::fd::AsRawFd;
        let route = Route::default();
        let mut session = Session::new(&route);
        let (socket, mut child) = UnixStream::pair().unwrap();
        child
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        assert!(route.offer(socket));
        assert!(session.poll(&[42], false, false).unwrap().is_none());
        let file = std::fs::File::open("/dev/null").unwrap();
        let install = FromWorld::Install {
            width: 960,
            height: 720,
            modifier: 42,
            offsets: vec![0],
            strides: vec![3840],
        };
        write_frame(&mut child, &install, &[file.as_raw_fd()], &[]).unwrap();
        while !matches!(
            read_frame::<FromView>(&mut child).unwrap().0,
            FromView::Installed { .. }
        ) {}
        // Even a late UI poll must consume the queued buffers before timing out.
        session.since -= Duration::from_secs(13);
        assert!(session.poll(&[], false, false).unwrap().is_some());
        session.since -= Duration::from_secs(13);
        assert!(session.poll(&[], false, false).is_ok());
        session.since -= Duration::from_secs(33);
        assert!(session.poll(&[], false, true).is_ok());
        assert!(session.poll(&[], false, false).is_ok());
        session.since -= Duration::from_secs(46);
        assert!(session.poll(&[], false, false).is_err());
        assert!(session.poll(&[], true, false).is_ok());
        write_frame(&mut child, &FromWorld::Clear, &[], &[]).unwrap();
        let error = session
            .link
            .as_ref()
            .unwrap()
            .images
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .err()
            .unwrap();
        assert!(error.to_string().contains("cleared its GPU buffers"));
    }

    #[test]
    fn socket_handshake_and_teardown() {
        use std::os::fd::AsRawFd;
        let route = Route::default();
        let receiver = route.listen();
        let (a, mut child) = UnixStream::pair().unwrap();
        child
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        assert!(route.offer(a));
        let mut link = Link::start(receiver.recv().unwrap(), vec![42], DEFAULT_VIEWPORT).unwrap();
        let receive = |s: &mut UnixStream| read_frame::<FromView>(s).unwrap().0;
        assert!(matches!(
            receive(&mut child),
            FromView::Viewport {
                width: 960,
                height: 720,
                ..
            }
        ));
        assert!(matches!(receive(&mut child), FromView::Offer{modifiers,..} if modifiers==[42]));
        let file = std::fs::File::open("/dev/null").unwrap();
        let install = FromWorld::Install {
            width: 960,
            height: 720,
            modifier: 42,
            offsets: vec![0],
            strides: vec![3840],
        };
        write_frame(&mut child, &install, &[file.as_raw_fd()], &[]).unwrap();
        assert!(matches!(
            receive(&mut child),
            FromView::Installed { generation: 1 }
        ));
        let images = link.images.try_recv().unwrap().unwrap();
        assert_eq!(images.planes.len(), 1);
        link.slots = images.slots;
        let claim = |s: &mut UnixStream| {
            write_frame(s, &FromWorld::Claim { generation: 1 }, &[], &[]).unwrap();
            let FromView::Claimed { index } = receive(s) else {
                panic!("missing claim")
            };
            index
        };
        assert_eq!(claim(&mut child), Some(0));
        write_frame(
            &mut child,
            &FromWorld::Finished {
                generation: 1,
                index: 0,
                layout: None,
            },
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(claim(&mut child), None);
        assert_eq!(link.present(), Some(0));
        link.tick(DEFAULT_VIEWPORT);
        assert!(matches!(receive(&mut child), FromView::Presented));
        assert_eq!(claim(&mut child), None);
        link.release(0);
        assert_eq!(claim(&mut child), Some(0));

        // Resize with a frame still being drawn. The previous generation can
        // neither complete nor release the new generation's identically numbered slot.
        link.tick((1280, 720, 1.5));
        assert!(matches!(
            receive(&mut child),
            FromView::Viewport {
                width: 1280,
                height: 720,
                scale: 1.5
            }
        ));
        assert!(matches!(receive(&mut child), FromView::Presented));
        let install = FromWorld::Install {
            width: 1280,
            height: 720,
            modifier: 42,
            offsets: vec![0],
            strides: vec![5120],
        };
        write_frame(&mut child, &install, &[file.as_raw_fd()], &[]).unwrap();
        assert!(matches!(
            receive(&mut child),
            FromView::Installed { generation: 2 }
        ));
        let next = link.images.try_recv().unwrap().unwrap();
        assert_eq!((next.width, next.height), (1280, 720));
        assert_eq!(claim(&mut child), None);
        write_frame(&mut child, &FromWorld::Claim { generation: 2 }, &[], &[]).unwrap();
        assert!(matches!(
            receive(&mut child),
            FromView::Claimed { index: Some(0) }
        ));
        let finish = |s: &mut UnixStream, generation| {
            write_frame(
                s,
                &FromWorld::Finished {
                    generation,
                    index: 0,
                    layout: None,
                },
                &[],
                &[],
            )
            .unwrap();
            assert_eq!(claim(s), None);
        };
        finish(&mut child, 1);
        assert!(next.slots.lock().unwrap().ready.is_none());
        finish(&mut child, 2);
        assert_eq!(link.present(), None);
        let previous = std::mem::replace(&mut link.slots, next.slots);
        assert_eq!(link.present(), Some(0));
        previous.lock().unwrap().release(0);
        write_frame(&mut child, &FromWorld::Claim { generation: 2 }, &[], &[]).unwrap();
        assert!(matches!(
            receive(&mut child),
            FromView::Claimed { index: None }
        ));
        drop(link);
        assert_eq!(
            read_frame::<FromView>(&mut child).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        drop(receiver);
        assert!(!route.offer(UnixStream::pair().unwrap().0));
    }
}
