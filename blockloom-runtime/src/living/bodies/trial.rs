//! `blockloom-runtime --try-creature <recipe file>`: one body on real
//! physics in a world of its own. It stands on a flat floor, walks about,
//! loses a part and grows it back, and every part of it is held against
//! what physics has.

use super::*;
use crate::simulation::headless;
use blockloom_core::components::ActorComponent;
use blockloom_core::creature::mind::{Cue, MindSpec, Mood, Until};
use blockloom_core::creature::recipe::{BodyNeed, CreatureSpec, Family, Founders};
use blockloom_core::living::spec::{KindSpec, LivingSpec, RegionSpec, ResourceSpec};
use blockloom_core::physics::spec::{ColliderShape, ColliderSpec};
use blockloom_core::project::Project;
use blockloom_core::scene::Visual;
use serde::Serialize;

/// Seconds it is given to stand, to walk and to grow back.
const STANDS: usize = 1;
const WALKS: usize = 8;
const GROWS: usize = 3;

#[derive(Debug, Default, Serialize)]
pub(crate) struct Tried {
    pub ok: bool,
    /// What came of it, in a sentence.
    pub why: String,
    pub parts: usize,
    /// Metres it walked in so many seconds, and what its parts promise.
    pub walked: f32,
    pub seconds: usize,
    pub promised: f32,
    /// Fixed steps in which some joint had come apart or a part was lost.
    pub loose: usize,
    /// The part that was taken off, and whether it came back.
    pub lost: String,
    pub regrew: Option<bool>,
}

fn ground(recipe: &Recipe) -> Project {
    let mut project = Project::starter("Try", Mode::ThreeD);
    let eye = Visual::Sphere {
        color: "#FFFFFF".into(),
        radius: 0.1,
    };
    let mut player = Actor::new("Player", eye);
    player.components.insert(
        blockloom_core::registry::default_component("Camera", Mode::ThreeD).expect("a camera"),
    );
    player.components.placement_mut().position = [0.0, 8.0, 20.0];
    let size = [80.0, 1.0, 80.0];
    let color = "#888888".to_string();
    let mut floor = Actor::new("Floor", Visual::Cuboid { color, size });
    floor.components.placement_mut().position = [0.0, -0.5, 0.0];
    floor.components.insert(ActorComponent::Collider {
        collider: ColliderSpec::new(ColliderShape::Box { size }),
    });
    project.actors = vec![player, floor];
    let mut recipe = recipe.clone();
    // Nothing it grows waits for anything here.
    let mut resources = std::collections::BTreeSet::new();
    for part in &mut recipe.parts {
        resources.extend(part.cost.keys().cloned());
        part.cost.clear();
        for slot in &mut part.slots {
            slot.when.clear();
        }
    }
    let on = |cue, then: &str| Until {
        cue,
        then: then.into(),
        tell: String::new(),
    };
    let mood = |id: &str, does, until| Mood {
        id: id.into(),
        does,
        speed: 100,
        until,
    };
    recipe.mind = MindSpec {
        moods: vec![
            mood(
                "rest",
                Does::Rest,
                vec![on(Cue::After { seconds: 1 }, "walk")],
            ),
            mood(
                "walk",
                Does::Wander { reach: 12 },
                vec![
                    on(Cue::Arrived, "again"),
                    on(Cue::Stuck { seconds: 2 }, "again"),
                ],
            ),
            mood(
                "again",
                Does::Rest,
                vec![on(Cue::After { seconds: 0 }, "walk")],
            ),
        ],
    };
    project.living = LivingSpec {
        enabled: true,
        resources: (resources.into_iter())
            .map(|id| ResourceSpec {
                id,
                ..Default::default()
            })
            .collect(),
        kinds: vec![KindSpec {
            id: "one".into(),
            ..Default::default()
        }],
        regions: vec![RegionSpec {
            id: "place".into(),
            ..Default::default()
        }],
        creatures: Some(Box::new(CreatureSpec {
            families: vec![Family {
                id: "one".into(),
                kind: "one".into(),
                body: BodyNeed::Real,
                recipe,
                starts: vec![Founders {
                    id: "first".into(),
                    region: "place".into(),
                    grown: 999,
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        })),
        ..Default::default()
    };
    project.living.clock.tick_millis = 250;
    project.physics.stamp();
    project
}

/// Lets one body live for a dozen seconds and says how it went.
pub(crate) fn play(recipe: &Recipe) -> Result<Tried, String> {
    if let Some((place, why)) = recipe.check().into_iter().next() {
        return Err(format!("{place}: {why}"));
    }
    let plan = Plan::grown(recipe, &recipe.genes())?;
    let all: Vec<usize> = (0..plan.parts.len()).collect();
    let mut tried = Tried {
        parts: plan.parts.len(),
        seconds: WALKS,
        promised: body::speed(&plan, recipe, &all),
        ..Default::default()
    };
    blockloom_core::init();
    let project = ground(recipe);
    let (_sender, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::ThreeD);
    engine.vm.load(&project);
    engine.project = project;
    // Nothing of a try is kept.
    engine.save_path = std::path::PathBuf::new();
    let mut app = headless(engine, Mode::ThreeD, true);
    fn one(app: &App) -> Option<Shown> {
        let open = app.world().resource::<Living>().open.as_ref()?;
        open.bodies.shown().into_iter().next()
    }
    let trouble = app.world().resource::<Living>().trouble.clone();
    app.update();
    for _ in 0..STANDS * 60 {
        app.update();
    }
    let Some(stood) = one(&app) else {
        return Err(if trouble.is_empty() {
            "It never got a body".into()
        } else {
            trouble
        });
    };
    if !stood.sound {
        tried.why = format!("It doesn't stand: {}", stood.trouble);
        return Ok(tried);
    }
    for _ in 0..WALKS * 60 {
        app.update();
        if one(&app).is_none_or(|s| !s.sound || s.actors.len() < plan.parts.len()) {
            tried.loose += 1;
        }
    }
    let walked = one(&app).map_or(0.0, |s| s.walked) - stood.walked;
    tried.walked = walked;
    // The first limb that may come back.
    let tried_part = (plan.parts.iter()).find(|p| {
        let spec = &recipe.parts[p.part];
        p.parent.is_some() && spec.regrows > 0
    });
    if let Some(part) = tried_part {
        tried.lost = recipe.parts[part.part].title().to_string();
        let ask = |app: &App, steps: Vec<StepSpec>| {
            let living = app.world().resource::<Living>();
            let world = living.world().ok_or("its world is gone")?;
            said(&lock(world).ask(CommandSpec {
                from: "try".into(),
                region: "place".into(),
                who: "one_1".into(),
                steps,
                ..Default::default()
            }))
        };
        ask(
            &app,
            vec![StepSpec::Hurt {
                who: "them".into(),
                part: part.path.clone(),
                amount: "1000000".into(),
                why: String::new(),
            }],
        )?;
        for step in 0..GROWS * 60 {
            app.update();
            if step % 15 == 0 {
                // It is refused while a part waits for its body, or none is
                // missing.
                let _ = ask(
                    &app,
                    vec![StepSpec::Mend {
                        who: "them".into(),
                        health: "1".into(),
                    }],
                );
            }
        }
        let back =
            one(&app).is_some_and(|s| s.sound && s.actors.iter().any(|(p, _)| *p == part.path));
        tried.regrew = Some(back);
    }
    let walks = tried.promised <= 0.0 || walked > tried.promised * WALKS as f32 * 0.2;
    tried.ok = walks && tried.loose == 0 && tried.regrew != Some(false);
    tried.why = if tried.loose > 0 {
        format!(
            "Its body came apart for {} of {} steps",
            tried.loose,
            WALKS * 60
        )
    } else if !walks {
        format!("It only walked {walked:.1} m in {WALKS} seconds")
    } else if tried.regrew == Some(false) {
        format!("{} didn't grow back", tried.lost)
    } else {
        let back = match tried.regrew {
            Some(_) => format!(", and {} grew back", tried.lost.to_lowercase()),
            None => String::new(),
        };
        format!("Every part held while it walked {walked:.1} m in {WALKS} seconds{back}")
    };
    Ok(tried)
}

pub(crate) fn main(args: &[String]) -> i32 {
    let Some(file) = args.get(2) else {
        eprintln!("--try-creature needs a recipe file");
        return 2;
    };
    let tried = std::fs::read_to_string(file)
        .map_err(|e| format!("couldn't read the creature to try: {e}"))
        .and_then(|text| {
            serde_json::from_str::<Recipe>(&text)
                .map_err(|e| format!("that creature can't be read: {e}"))
        })
        .and_then(|recipe| play(&recipe));
    match tried {
        Ok(tried) => {
            println!("{}", serde_json::to_string(&tried).unwrap_or_default());
            0
        }
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}
