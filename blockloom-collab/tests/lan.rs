//! Co-editing over the LAN transport on loopback: a host and guests.

mod common;

use blockloom_collab::lan::{EditGuest, EditHost, GuestEvent, HostEvent};
use blockloom_core::project::Project;
use common::{Rng, edit, kitchen, mov};
use std::time::{Duration, Instant};

/// What every editor must agree on: not the open scene, and not terrain,
/// which keeps its own sync.
fn shared(p: &Project) -> String {
    let mut p = p.clone();
    p.active_scene.clear();
    for actor in p.scenes.iter_mut().flat_map(|s| &mut s.actors) {
        actor.components.0.retain(|c| c.name() != "Terrain");
    }
    serde_json::to_string(&p).unwrap()
}

/// A guest editor: its project and its link.
struct Remote {
    project: Project,
    link: EditGuest,
    joined: bool,
    closed: Option<String>,
}

impl Remote {
    fn poll(&mut self) {
        for event in self.link.poll() {
            match event {
                GuestEvent::Joined(change) => {
                    change.apply(&mut self.project, true);
                    self.joined = true;
                }
                GuestEvent::Edit(incoming) => {
                    assert!(incoming.merge.read.is_clean(), "{:?}", incoming.merge.read);
                    incoming.change.apply(&mut self.project, true);
                }
                GuestEvent::Closed(reason) => self.closed = Some(reason),
            }
        }
    }
}

struct Host {
    project: Project,
    link: EditHost,
}

impl Host {
    fn poll(&mut self) {
        for event in self.link.poll() {
            if let HostEvent::Edit(incoming) = event {
                incoming.change.apply(&mut self.project, true);
            }
        }
    }
}

fn pump(host: &mut Host, guests: &mut [&mut Remote], done: impl Fn(&Host, &[&mut Remote]) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(host, guests) {
        assert!(Instant::now() < deadline, "timed out");
        host.poll();
        for g in guests.iter_mut() {
            g.poll();
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn open() -> Host {
    let project = kitchen();
    let link = EditHost::open("127.0.0.1:0".parse().unwrap(), &project).unwrap();
    Host { project, link }
}

fn join(host: &mut Host, invite: &str, local: &Project) -> Remote {
    let mut guest = Remote {
        project: local.clone(),
        link: EditGuest::connect(invite, local).unwrap(),
        joined: false,
        closed: None,
    };
    pump(host, &mut [&mut guest], |_, g| {
        g[0].joined || g[0].closed.is_some()
    });
    guest
}

fn settled(host: &Host, guests: &[&mut Remote]) -> bool {
    guests
        .iter()
        .all(|g| shared(&g.project) == shared(&host.project))
}

#[test]
fn a_guest_joins_with_nothing_and_edits_both_ways() {
    let mut host = open();
    let invite = host.link.invite();
    // A guest without the project gets all of it from the host.
    let mut guest = join(
        &mut host,
        &invite,
        &Project::starter("Guest", blockloom_core::scene::Mode::TwoD),
    );
    assert!(guest.joined, "{:?}", guest.closed);
    assert_eq!(host.link.guests(), 1);
    assert_eq!(shared(&guest.project), shared(&host.project));

    let actor = host.project.scenes[0].actors[0].graph.strands[0]
        .instructions
        .len();
    std::sync::Arc::make_mut(&mut host.project.scenes[0].actors[0].graph.strands[0])
        .instructions
        .push(mov("from_host".into(), 1.0));
    host.link.local_edit(&host.project);
    guest.project.scenes[0].world.background = "#123456".into();
    guest.link.local_edit(&guest.project).unwrap();
    pump(&mut host, &mut [&mut guest], settled);
    assert_eq!(
        host.project.scenes[0].actors[0].graph.strands[0]
            .instructions
            .len(),
        actor + 1
    );
    assert_eq!(host.project.scenes[0].world.background, "#123456");
}

#[test]
fn a_wrong_secret_gets_nothing() {
    let mut host = open();
    let invite = host.link.invite();
    let mut parts: Vec<String> = invite.split('|').map(str::to_string).collect();
    parts[3] = "00".repeat(32);
    let forged = parts.join("|");
    let guest = join(
        &mut host,
        &forged,
        &Project::starter("Guest", blockloom_core::scene::Mode::TwoD),
    );
    assert!(!guest.joined);
    assert!(guest.closed.is_some());
    assert_eq!(host.link.guests(), 0);
}

/// Three people edit at once for a while; the host passes each guest's
/// edits to the other. Everyone ends with the same project.
#[test]
fn three_editors_converge() {
    let mut host = open();
    let invite = host.link.invite();
    let local = host.project.clone();
    let mut b = join(&mut host, &invite, &local);
    let mut c = join(&mut host, &invite, &local);
    let mut rng = Rng(0x5851_f42d_4c95_7f2d);
    for n in 0..150 {
        edit(&mut host.project, &mut rng, n);
        host.link.local_edit(&host.project);
        edit(&mut b.project, &mut rng, 10_000 + n);
        b.link.local_edit(&b.project).unwrap();
        edit(&mut c.project, &mut rng, 20_000 + n);
        c.link.local_edit(&c.project).unwrap();
        host.poll();
        b.poll();
        c.poll();
    }
    pump(&mut host, &mut [&mut b, &mut c], settled);
}
