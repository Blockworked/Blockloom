//! A guest beside a living world: it sees the people as actors, and nothing
//! else of it.
use super::oracle::{course, paired_with};
use crate::engine::Engine;
use crate::living::{Living, lock, watch::LivingReport};
use bevy::prelude::*;
use blockloom_core::living::World;
use blockloom_core::living::provider::Providers;
use blockloom_core::project::Actor;
use blockloom_core::scene::{Mode, Visual};
use serde_json::json;

#[test]
fn a_guest_brings_people_near_and_is_told_nothing_more() {
    let (mut project, runner) = course(Mode::ThreeD, 1);
    project.active_scene_mut().add_actor(Actor::new(
        "Farmer",
        Visual::Capsule {
            color: "#58B368".into(),
            radius: 0.4,
            height: 1.8,
        },
    ));
    // The host has nobody of its own here: only the guest is near.
    project.living = serde_json::from_value(json!({
        "enabled": true,
        "clock": {"tick_millis": 50},
        "resources": [{"id": "grain"}],
        "kinds": [{"id": "farmer", "actor": "Farmer"}],
        "regions": [
            {"id": "ashford", "center": [0, 1, 0], "radius": 25, "spread": 3},
            {"id": "far_off", "center": [900, 1, 0], "radius": 25, "spread": 3},
        ],
        "entities": [
            {"id": "mara", "kind": "farmer", "home": "ashford"},
            {"id": "secret_agent", "kind": "farmer", "home": "far_off"},
        ],
        "rules": [{"id": "farm", "trigger": {"on": "every", "ticks": 7}, "each": "farmer",
            "steps": [{"do": "make", "resource": "grain", "amount": "1 + roll(3)"}]}],
    }))
    .unwrap();
    let spec = project.living.clone();
    let (mut authority, mut host, mut guest, mut pace) = paired_with(project);
    host.world_mut().non_send_mut::<Engine>().living_watch.on = true;
    let farmers = |app: &App| {
        let engine = app.world().non_send::<Engine>();
        engine
            .entities
            .keys()
            .filter(|id| engine.actor(id).is_some_and(|a| a.name == "Farmer"))
            .count()
    };
    for _ in 0..90 {
        pace();
        authority.scope(|| host.update());
        guest.update();
    }
    let engine = guest.world().non_send::<Engine>();
    assert!(engine.entities.contains_key(&runner));
    // The one that was drawn there, and Mara.
    assert_eq!((farmers(&host), farmers(&guest)), (2, 2));

    // The host's own editor may look. The guest has no world and no report.
    let living = host.world().resource::<Living>();
    let mut world = lock(living.world().expect("the host runs it"));
    assert!(host.world().resource::<LivingReport>().report.is_some());
    assert!(guest.world().resource::<Living>().world().is_none());
    assert!(guest.world().resource::<LivingReport>().report.is_none());
    let mut alone = World::new(&spec, &Providers::default()).unwrap();
    alone.pass(world.tick());
    alone.catch_up();
    assert!(world.tick() > 20);
    assert_eq!(world.digest(), alone.digest());
}
