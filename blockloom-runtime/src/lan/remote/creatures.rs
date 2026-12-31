//! A guest beside creatures: it sees every part of their bodies where the
//! host has them, and only the host says what they are.
use super::oracle::{course, paired_with};
use crate::engine::Engine;
use crate::living::{Living, lock, watch::LivingReport};
use bevy::prelude::*;
use blockloom_core::creature::kits::{Kit, Stuff};
use blockloom_core::creature::settle::settle;
use blockloom_core::living::spec::CommandSpec;
use blockloom_core::project::Project;
use blockloom_core::scene::Mode;
use serde_json::json;
use std::collections::BTreeMap;

/// Actors of creatures, by id, and where each stands.
fn bodies(app: &App, project: &Project) -> BTreeMap<String, Vec3> {
    let engine = app.world().non_send::<Engine>();
    let authored = |id: &str| project.active_scene().actors.iter().any(|a| a.id == id);
    (engine.entities.iter())
        .filter(|(id, _)| !authored(id))
        .filter_map(|(id, entity)| {
            Some((
                id.clone(),
                app.world().get::<Transform>(*entity)?.translation,
            ))
        })
        .collect()
}

#[test]
fn a_guest_sees_whole_bodies_and_decides_nothing_about_them() {
    let (mut project, _) = course(Mode::ThreeD, 1);
    let id = settle(
        &mut project.living,
        Kit::Crawler,
        "Moss",
        &Stuff::default(),
        None,
    )
    .unwrap();
    project.living.clock.tick_millis = 100;
    let region = &mut project.living.regions[0];
    (region.radius, region.spread) = (25.0, 2.0);
    let families = &mut project.living.creatures.as_mut().unwrap().families;
    families[0].starts[0].grown = 99;
    families[0].starts[0].count = 1;
    families[0].recipe.mind.moods.clear();
    let shown = project.clone();
    let (mut authority, mut host, mut guest, mut pace) = paired_with(project);
    let mut turns = |host: &mut App, guest: &mut App, many: usize| {
        for _ in 0..many {
            pace();
            authority.scope(|| host.update());
            guest.update();
        }
    };
    turns(&mut host, &mut guest, 120);
    let parts = |host: &App| {
        let living = host.world().resource::<Living>();
        let world = lock(living.world().expect("the host runs it"));
        world.creatures().unwrap().all[&0].parts.len()
    };
    let whole = parts(&host);
    assert!(whole > 10);
    let (there, here) = (bodies(&host, &shown), bodies(&guest, &shown));
    assert!(here.len() >= whole, "{} of {whole}", here.len());
    assert_eq!(
        there.keys().collect::<Vec<_>>(),
        here.keys().collect::<Vec<_>>()
    );
    for (actor, at) in &there {
        assert!(
            (*at - here[actor]).length() < 0.6,
            "{actor} {at} {}",
            here[actor]
        );
    }

    // Every part looks the same there and can be bumped into. What moves it
    // stayed with the host.
    let looks = |app: &App| {
        let engine = app.world().non_send::<Engine>();
        let mut seen = Vec::new();
        for id in there.keys() {
            let actor = engine.actor(id).unwrap();
            seen.push((id.clone(), actor.visual().cloned().unwrap()));
        }
        seen
    };
    assert_eq!(looks(&host), looks(&guest));
    let engine = guest.world().non_send::<Engine>();
    for id in there.keys() {
        let made = &engine.actor(id).unwrap().components;
        assert_eq!(made.colliders().count(), 1);
        assert_eq!(made.constraints().count(), 0);
        assert!(made.character_motor().is_none());
    }

    // The host's world takes a leg off. The guest's own process has no world
    // to ask, and is told nothing of it.
    {
        let living = host.world().resource::<Living>();
        lock(living.world().unwrap()).ask(CommandSpec {
            from: "game".into(),
            region: "glade".into(),
            who: format!("{id}_1"),
            steps: serde_json::from_value(
                json!([{"do": "hurt", "part": "leg.0l", "amount": "99"}, {"do": "salvage", "heaps": "9"}]),
            )
            .unwrap(),
            ..Default::default()
        });
    }
    turns(&mut host, &mut guest, 60);
    assert!(parts(&host) < whole);
    let (there, here) = (bodies(&host, &shown), bodies(&guest, &shown));
    assert_eq!(
        there.keys().collect::<Vec<_>>(),
        here.keys().collect::<Vec<_>>()
    );
    assert!(guest.world().resource::<Living>().world().is_none());
    assert!(guest.world().resource::<LivingReport>().report.is_none());
}
