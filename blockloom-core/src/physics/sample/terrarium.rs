//! Three families of made-up creatures in one glass box: mossbacks that grow
//! by segments, stilts on long legs, and lantern reeds that only grow tall
//! in the light. One half of the box is bright and the other is not, so the
//! same genes come out as different bodies. All of it is made with the same
//! kits, rules and blocks the Creatures panel makes.

use super::super::genres::{body, finish, num, op, strand};
use super::living::{act, join, key, label, read, write};
use super::ways::{begin, solid};
use crate::blocks::InstructionKind as K;
use crate::components::ActorComponent;
use crate::creature::kits::{Kit, Stuff};
use crate::creature::recipe::{BodyNeed, Founders};
use crate::creature::settle::settle;
use crate::living::LivingSpec;
use crate::living::spec::{Datum, RegionSpec};
use crate::project::Project;
use crate::scene::Mode;
use crate::ui::UiAnchor;
use crate::value::{Op, Value};
use std::sync::Arc;

/// Its families, by id.
pub const FAMILIES: [&str; 3] = ["mossback", "stilt", "lantern_reed"];

fn ecology() -> Result<LivingSpec, String> {
    let half = |id: &str, name: &str, x: f32, light: i64| RegionSpec {
        id: id.into(),
        name: name.into(),
        center: [x, 0.0, 0.0],
        radius: 40.0,
        spread: 5.0,
        stock: [("nectar".to_string(), 300), ("shell".to_string(), 30)].into(),
        room: [("nectar".to_string(), 600), ("shell".to_string(), 60)].into(),
        fields: [("light".to_string(), Datum::Number(light))].into(),
        ..Default::default()
    };
    let mut spec = LivingSpec {
        regions: vec![
            half("glade", "Glade", -9.0, 70),
            half("hollow", "Hollow", 9.0, 8),
        ],
        ..Default::default()
    };
    (
        spec.clock.tick_millis,
        spec.clock.day_ticks,
        spec.clock.seed,
    ) = (250, 240, 21);
    let stuff = Stuff::default();
    for (kit, name) in [
        (Kit::Crawler, "Mossback"),
        (Kit::Strider, "Stilt"),
        (Kit::Reed, "Lantern reed"),
    ] {
        settle(&mut spec, kit, name, &stuff, None)?;
    }
    for family in &mut spec.creatures.as_mut().ok_or("no families")?.families {
        // The same line on the dark side, where it comes out differently.
        let there = Founders {
            id: "hollow".into(),
            region: "hollow".into(),
            ..family.starts[0].clone()
        };
        match family.id.as_str() {
            "mossback" => {
                family.most = 8;
                family.starts.push(there);
            }
            "lantern_reed" => {
                // A reed is only there once its body stands.
                family.body = BodyNeed::Real;
                family.starts[0].count = 1;
                family.starts.push(Founders { count: 1, ..there });
                family.most = 6;
            }
            _ => family.most = 4,
        }
    }
    // Both halves keep a line of these going.
    for rule in &mut spec.rules {
        if ["mossback_newcomers", "lantern_reed_newcomers"].contains(&rule.id.as_str()) {
            rule.regions.push("hollow".into());
        }
    }
    Ok(spec)
}

/// Its nearest creature to the player, by actor.
fn nearest(within: f64) -> Value {
    let mut args = vec![
        Value::text("living_nearest"),
        Value::text("any"),
        num(within),
    ];
    args.push(Value::text("me"));
    op(Op::from_name(crate::verbs::OPERATOR), args)
}

fn of_near(verb: &str, what: &str) -> Value {
    op(
        Op::from_name(crate::verbs::OPERATOR),
        vec![Value::text(verb), Value::text(what), nearest(4.0)],
    )
}

fn is_near() -> Value {
    op(
        Op::Not,
        vec![op(Op::Eq, vec![nearest(4.0), Value::text("")])],
    )
}

/// What the screen says, and what the keys do.
fn board() -> Vec<crate::blocks::Strand> {
    let half = |id: &str, name: &str| {
        let count = |kind: &str| read("living_count", &[kind, id]);
        write(
            id,
            join(vec![
                Value::text(name),
                Value::text(": light "),
                read("living_field", &["light", id]),
                Value::text(", "),
                count("mossback"),
                Value::text(" mossbacks, "),
                count("stilt"),
                Value::text(" stilts, "),
                count("lantern_reed"),
                Value::text(" reeds"),
            ]),
        )
    };
    let mut show = vec![K::WhenSceneStarts];
    for (at, id) in ["glade", "hollow", "near", "news"].into_iter().enumerate() {
        let y = 16.0 + 44.0 * at as f64;
        show.extend(label(id, UiAnchor::TopLeft, 16.0, y, 560.0, 38.0));
    }
    show.extend(label("keys", UiAnchor::Bottom, 0.0, -18.0, 900.0, 38.0));
    show.push(write(
        "keys",
        Value::text(
            "E Knock a leg off the nearest    F Feed it    L Turn the hollow's lamp on or off",
        ),
    ));
    show.push(write(
        "news",
        Value::text("They grow, wander, eat and have young by themselves."),
    ));
    show.push(K::Forever {
        body: body(vec![
            half("glade", "Glade"),
            half("hollow", "Hollow"),
            K::IfElse {
                condition: is_near(),
                then_body: body(vec![write(
                    "near",
                    join(vec![
                        of_near("living_about", "name"),
                        Value::text(": "),
                        of_near("living_field", "grown"),
                        Value::text(" percent grown, "),
                        of_near("living_field", "parts"),
                        Value::text(" parts, generation "),
                        of_near("living_field", "generation"),
                    ]),
                )]),
                else_body: body(vec![write("near", Value::text("Walk up to one of them"))]),
            },
            K::Wait { duration: num(0.2) },
        ]),
    });
    let ask = |then: Vec<K>, done: &str| {
        let mut steps = then;
        steps.push(K::Wait { duration: num(0.1) });
        steps.push(K::IfElse {
            condition: op(Op::Eq, vec![read("living_answer", &[]), Value::text("")]),
            then_body: body(vec![write("news", Value::text(done))]),
            else_body: body(vec![write("news", read("living_answer", &[]))]),
        });
        vec![K::IfElse {
            condition: is_near(),
            then_body: body(steps),
            else_body: body(vec![write("news", Value::text("Nobody is near enough"))]),
        }]
    };
    let hurt = act(
        "living_hurt",
        vec![nearest(4.0), Value::text("limb"), num(99.0)],
    );
    let feed = act(
        "living_move",
        vec![
            num(20.0),
            Value::text("nectar"),
            of_near("living_about", "region"),
            nearest(4.0),
        ],
    );
    let light = |to: f64, news: &str| {
        body(vec![
            act(
                "living_set",
                vec![Value::text("light"), Value::text("hollow"), num(to)],
            ),
            write("news", Value::text(news)),
        ])
    };
    vec![
        strand(0, show),
        key(
            620,
            "e",
            ask(vec![hurt], "It lost a limb. Watch it grow back."),
        ),
        key(1360, "f", ask(vec![feed], "It took 20 nectar.")),
        key(
            2100,
            "l",
            vec![K::IfElse {
                condition: op(
                    Op::Lt,
                    vec![read("living_field", &["light", "hollow"]), num(20.0)],
                ),
                then_body: light(
                    70.0,
                    "The hollow is lit. Spikes and leaves grow there.",
                ),
                else_body: light(8.0, "The hollow is dark again. What grew stays."),
            }],
        ),
    ]
}

pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    let (mut project, library) = begin(name, mode, "terrarium", [-5.0, 1.0, 7.5])?;
    let scene = project.active_scene_mut();
    let library = &library;
    let mut put = |name: &str, color: &str, lo: [f32; 3], hi: [f32; 3]| {
        solid(scene, library, name, color, lo, hi)
    };
    // Two floors that meet in the middle, bright and dark.
    put(
        "Glade floor",
        "#7DA453",
        [-19.0, -1.0, -11.0],
        [0.0, 0.0, 11.0],
    )?;
    put(
        "Hollow floor",
        "#3F5A4C",
        [0.0, -1.0, -11.0],
        [19.0, 0.0, 11.0],
    )?;
    for (lo, hi) in [
        ([-19.4, -1.0, -11.4], [19.4, 0.7, -11.0]),
        ([-19.4, -1.0, 11.0], [19.4, 0.7, 11.4]),
        ([-19.4, -1.0, -11.0], [-19.0, 0.7, 11.0]),
        ([19.0, -1.0, -11.0], [19.4, 0.7, 11.0]),
    ] {
        put("Rim", "#C2B280", lo, hi)?;
    }
    for (color, lo, hi) in [
        ("#8D99AE", [-14.0, 0.0, -8.0], [-11.6, 1.1, -6.2]),
        ("#8D99AE", [-3.2, 0.0, -9.6], [-1.6, 1.6, -7.8]),
        ("#6C757D", [6.0, 0.0, -9.0], [8.6, 1.3, -7.2]),
        ("#6C757D", [13.4, 0.0, 6.4], [15.6, 0.9, 8.4]),
        ("#7F5539", [-15.6, 0.0, 5.6], [-10.8, 0.5, 6.3]),
    ] {
        put("Rock", color, lo, hi)?;
    }
    // What minds look for when they are hungry.
    for [x, z] in [[-9.0, 2.5], [-4.6, -3.0], [9.0, 2.5], [5.0, -3.4]] {
        put(
            "Feeder",
            "#F2CC8F",
            [x - 0.25, 0.0, z - 0.25],
            [x + 0.25, 0.45, z + 0.25],
        )?;
    }
    if let Some(player) = scene.actors.iter_mut().find(|a| a.name == "Player") {
        if let Some(ActorComponent::Camera { camera }) = player.components.get_mut("Camera") {
            (camera.distance, camera.pitch) = (7.0, 26.0);
        }
        player
            .graph
            .strands
            .extend(board().into_iter().map(Arc::new));
    }
    project.living = ecology()?;
    Ok(finish(project, library.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::living::provider::Providers;
    use crate::living::state::Place;
    use crate::living::{Id, World, rules};

    #[test]
    fn the_terrarium_lasts_and_light_makes_the_difference() {
        let project = build("Terrarium", Mode::ThreeD).unwrap();
        let problems = rules::check(&project.living);
        assert!(problems.iter().all(|p| p.warning), "{problems:?}");
        // Bodies wait for physics, which isn't here.
        let mut spec = project.living.clone();
        for family in &mut spec.creatures.as_mut().unwrap().families {
            family.body = BodyNeed::Record;
        }
        let mut world = World::new(&spec, &Providers::default()).unwrap();
        for _ in 0..80 {
            world.pass(100);
            world.catch_up();
        }
        world.audit().unwrap();
        let s = world.state();
        let all = world.creatures().unwrap();
        for (at, line) in all.lines.iter().enumerate() {
            assert_eq!(line.id, FAMILIES[at]);
            let kin = || all.all.iter().filter(|(_, c)| c.family == at as u32);
            let alive = kin()
                .filter(|(who, _)| !matches!(s.entities[**who as usize].place, Place::Gone(_)));
            assert!(alive.count() > 0, "{} died out", line.id);
            let oldest = kin().map(|(_, c)| c.generation).max().unwrap();
            assert!(oldest >= 4, "{} got to generation {oldest}", line.id);
        }
        // Whoever grew up in the dark has nothing that wants light.
        let hollow = s.region(&Id::parse("hollow").unwrap()).unwrap();
        let mut seen = [0, 0];
        for (who, creature) in &all.all {
            let recipe = &all.version(creature).recipe;
            let shows = creature.has().any(|at| {
                let role = recipe.parts[creature.plan.parts[at].part].role;
                matches!(
                    role,
                    crate::creature::recipe::Role::Leaf | crate::creature::recipe::Role::Mark
                )
            });
            let place = s.entities[*who as usize].home;
            if place == hollow {
                assert!(!shows, "{who} grew a leaf in the dark");
                seen[1] += 1;
            } else {
                seen[0] += u32::from(shows);
            }
        }
        assert!(seen[0] > 5 && seen[1] > 5, "{seen:?}");
        assert!(s.refused.values().all(|r| !r.why.is_fault()));
    }
}
