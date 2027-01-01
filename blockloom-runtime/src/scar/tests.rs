//! Impact scars in whole headless worlds: the clock, the turn, the light each
//! place gets, and what a save and a second run make of it. Strength is
//! compared with sums of its own over the cap, never with what is drawn.

use super::*;
use bevy::time::TimeUpdateStrategy;
use blockloom_core::components::{ActorComponent, LightSpec};
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::Mode;
use blockloom_core::vm::Effect;
use std::time::Duration;

#[cfg(target_os = "linux")]
mod pictures;

const AWAY: f32 = 100.0;
const RADIUS: f32 = 2.0;
const NITS: f32 = 1000.0;

/// A moon between two places, one turn in 24 seconds, facing the first at 0.
fn night(edit: impl FnOnce(&mut ImpactScar)) -> Project {
    blockloom_core::init();
    let mut project = Project::starter("Scar", Mode::ThreeD);
    let scene = project.active_scene_mut();
    scene.actors.clear();
    let ball = |name: &str, radius: f32, z: f32| {
        let look = Visual::Sphere {
            color: "#FFFFFF".into(),
            radius,
        };
        let mut actor = Actor::new(name, look);
        actor.components.placement_mut().position = [0.0, 0.0, z];
        actor
    };
    let mut moon = ball("Moon", RADIUS, 0.0);
    let mut scar = ImpactScar {
        period: 24.0,
        radiance: NITS,
        half_life: 24.0,
        ..ImpactScar::default()
    };
    edit(&mut scar);
    moon.components.insert(ActorComponent::ImpactScar { scar });
    scene.add_actor(moon);
    for (name, z) in [("Front", -AWAY), ("Back", AWAY)] {
        let mut place = ball(name, 0.1, z);
        place.components.insert(ActorComponent::ScarSite {
            site: ScarSite {
                radius: 5.0,
                shadows: true,
            },
        });
        scene.add_actor(place);
    }
    let mut lamp = ball("Lamp", 0.1, -AWAY);
    lamp.components.insert(ActorComponent::Light {
        light: LightSpec::default(),
    });
    scene.add_actor(lamp);
    project
}

struct Stage {
    app: App,
}

impl Stage {
    fn of(project: Project) -> Self {
        Self::drawn_at(project, 60.0)
    }

    /// The simulation at its own rate, with a frame drawn `fps` times a second.
    fn drawn_at(project: Project, fps: f64) -> Self {
        Self::saved(project, fps, None)
    }

    fn saved(project: Project, fps: f64, save: Option<&std::path::Path>) -> Self {
        blockloom_core::value::register_blockloom_operators();
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.vm.load(&project);
        engine.project = project;
        if let Some(path) = save {
            engine.save_path = path.to_path_buf();
            engine.save_data = blockloom_core::save::read(path).unwrap_or_default();
        }
        let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
        app.init_resource::<Lit>().add_systems(
            PostUpdate,
            light.after(bevy::transform::TransformSystems::Propagate),
        );
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / fps,
        )));
        app.update();
        // Until the first tick: a frame may come before it.
        for _ in 0..6 {
            if app.world().resource::<ScarClock>().seconds.is_some() {
                break;
            }
            app.update();
        }
        Self { app }
    }

    fn engine(&mut self) -> Mut<'_, Engine> {
        self.app.world_mut().non_send_mut::<Engine>()
    }

    fn id(&mut self, name: &str) -> String {
        let engine = self.engine();
        (engine.entities.keys())
            .find(|id| engine.actor(id).is_some_and(|a| a.name == name))
            .cloned()
            .unwrap_or_else(|| panic!("no {name}"))
    }

    fn clock(&self) -> f64 {
        self.app.world().resource::<ScarClock>().seconds.unwrap()
    }

    fn set(&mut self, seconds: f64) {
        let actor = self.id("Lamp");
        let mut effects = self.app.world_mut().resource_mut::<PendingEffects>();
        effects.0.push(Effect::Verb {
            actor,
            verb: "set_scar_clock".into(),
            args: vec![seconds.into()],
        });
        self.app.update();
        self.app.update();
    }

    fn turn(&mut self) -> Quat {
        let id = self.id("Moon");
        let entity = self.engine().entities[&id];
        self.app.world().get::<Transform>(entity).unwrap().rotation
    }

    /// The spot over a place.
    fn spot(&mut self, place: &str) -> Option<(SpotLight, Transform)> {
        let key = (self.id(place), self.id("Moon"));
        let entity = *self.app.world().resource::<Lit>().0.get(&key)?;
        let world = self.app.world();
        Some((
            *world.get::<SpotLight>(entity).unwrap(),
            *world.get::<Transform>(entity).unwrap(),
        ))
    }

    /// Lux at the middle of a place, by what Bevy makes of its spot.
    fn lux(&mut self, place: &str) -> f64 {
        let Some((light, at)) = self.spot(place) else {
            return 0.0;
        };
        let z = if place == "Front" { -AWAY } else { AWAY };
        let d = at.translation.distance(Vec3::new(0.0, 0.0, z));
        let fade = (1.0 - (d / light.range).powi(4)).max(0.0).powi(2);
        let hue = light.color.to_linear();
        let luminance = 0.2126 * hue.red + 0.7152 * hue.green + 0.0722 * hue.blue;
        f64::from(light.intensity / (4.0 * std::f32::consts::PI * d * d) * fade * luminance)
    }
}

/// The cap added up on a plain grid of its own, as lux on a plate facing the
/// moon's middle from `z`, with the scar turned `degrees` from facing -Z.
fn by_hand(degrees: f64, z: f64) -> f64 {
    let (r, n) = (f64::from(RADIUS), 400);
    let reach = 12f64.to_radians();
    let turned = bevy::math::DQuat::from_rotation_y(degrees.to_radians());
    let eye = DVec3::new(0.0, 0.0, z);
    let mut sum = DVec3::ZERO;
    for i in 0..n {
        let a = (i as f64 + 0.5) / n as f64 * reach;
        for k in 0..n {
            let b = (k as f64 + 0.5) / n as f64 * std::f64::consts::TAU;
            let normal = turned * DVec3::new(a.sin() * b.cos(), a.sin() * b.sin(), -a.cos());
            let to = normal * r - eye;
            let shown = (-to.normalize()).dot(normal).max(0.0);
            let area = r * r * a.sin() * (reach / n as f64) * (std::f64::consts::TAU / n as f64);
            sum += to.normalize() * shown * area / to.length_squared();
        }
    }
    sum.length() * f64::from(NITS)
}

fn near(a: f64, b: f64, by: f64, what: &str) {
    assert!((a - b).abs() <= by, "{what}: {a} and {b}");
}

#[test]
fn both_places_are_lit_by_what_each_sees_all_the_way_round() {
    let mut stage = Stage::of(night(|s| s.half_life = 0.0));
    let full = by_hand(0.0, f64::from(-AWAY));
    let mut dark = 0;
    for step in 0..=96 {
        // Out past a turn, and back again.
        let seconds = f64::from(if step <= 48 { step } else { 96 - step }) * 0.5;
        stage.set(seconds);
        let degrees = stage.clock() / 24.0 * 360.0;
        for (place, z) in [("Front", -AWAY), ("Back", AWAY)] {
            let (got, want) = (stage.lux(place) / full, by_hand(degrees, z.into()) / full);
            near(got, want, 0.005, &format!("{place} at {degrees}"));
            if want == 0.0 {
                assert!(got <= 0.001, "{place} leaks {got} at {degrees}");
                dark += 1;
            }
        }
    }
    assert!(dark > 60, "the scar hardly ever set: {dark}");
}

#[test]
fn the_limb_keeps_its_crescent() {
    let mut stage = Stage::of(night(|s| s.half_life = 0.0));
    stage.set(0.0);
    let (full, clock) = (stage.lux("Front"), stage.clock());
    assert!(clock < 0.05, "{clock}");
    // Without the two frames the verb took.
    stage.set(6.0 - 1.0 / 60.0);
    let share = stage.lux("Front") / full;
    // 4.47% far off. From 50 radii the limb stands a degree nearer.
    near(
        share,
        by_hand(stage.clock() * 15.0, -100.0) / by_hand(0.0, -100.0),
        2e-3,
        "limb",
    );
    assert!((0.02..0.06).contains(&share), "{share}");
}

#[test]
fn frames_are_only_looks_at_the_ticks() {
    let mut ends = Vec::new();
    for fps in [30.0, 60.0, 120.0] {
        let mut stage = Stage::drawn_at(night(|_| {}), fps);
        let mut last = f64::MAX;
        for _ in 0..(7.0 * fps) as usize {
            stage.app.update();
            let clock = stage.clock();
            // Every tick is there once: the clock is a whole number of them.
            near((clock * 60.0).round() / 60.0, clock, 1e-6, "ticks");
            let want = by_hand_quick(clock);
            let lux = stage.lux("Front");
            near(lux, want, want.max(0.01) * 0.02 + 1e-3, "drawn light");
            assert!(
                lux <= last + 1e-6,
                "{fps}: it came back from {last} to {lux}"
            );
            last = lux;
        }
        while stage.clock() < 7.0 - 1e-6 {
            stage.app.update();
        }
        let extra = stage.clock() - 7.0;
        assert!(extra < 0.06, "{fps} fps ran {extra} over");
        stage.set(7.0);
        ends.push((stage.clock(), stage.lux("Front"), stage.turn()));
    }
    for end in &ends[1..] {
        near(end.1, ends[0].1, 2e-3, "light after seven seconds");
    }
}

/// `by_hand` through the core's sum, which its own tests hold to the study.
fn by_hand_quick(clock: f64) -> f64 {
    let degrees = clock * 15.0;
    let turned = bevy::math::DQuat::from_rotation_y(degrees.to_radians());
    let ball = Ball {
        center: [0.0; 3].into(),
        radius: RADIUS.into(),
    };
    let scar = ImpactScar::default();
    let towards = (turned * DVec3::NEG_Z).to_array().into();
    let light = arriving(ball, scar.cap(), towards, [0.0, 0.0, -100.0].into(), &[]);
    light.lux * f64::from(NITS) * (-clock / 24.0).exp2()
}

#[test]
fn a_turn_later_it_is_half_as_hot() {
    let mut stage = Stage::of(night(|_| {}));
    stage.set(1.0);
    let (first, turn) = (stage.lux("Front"), stage.turn());
    let clock = stage.clock();
    stage.set(25.0);
    near(stage.clock(), clock + 24.0, 1e-9, "one turn");
    near(stage.lux("Front") / first, 0.5, 1e-4, "cooled");
    assert!(stage.turn().angle_between(turn) < 1e-3);
}

#[test]
fn a_paused_game_holds_the_scar_still() {
    let mut stage = Stage::of(night(|_| {}));
    stage.set(3.0);
    stage.engine().paused = true;
    stage.app.update();
    let (clock, turn, lux) = (stage.clock(), stage.turn(), stage.lux("Front"));
    for _ in 0..90 {
        stage.app.update();
    }
    assert_eq!(stage.clock(), clock);
    assert_eq!(stage.turn(), turn);
    assert_eq!(stage.lux("Front"), lux);
    stage.engine().paused = false;
    for _ in 0..60 {
        stage.app.update();
    }
    near(stage.clock(), clock + 1.0, 0.04, "after the pause");
}

#[test]
fn cameras_have_no_say() {
    let mut stage = Stage::of(night(|_| {}));
    stage.set(5.5);
    stage.engine().paused = true;
    stage.app.update();
    let before = [stage.lux("Front"), stage.lux("Back")];
    assert!(before[0] > 0.0);
    for z in [-99.0, 0.0, 99.0, 5000.0, -99.0] {
        let camera = (Camera3d::default(), Transform::from_xyz(0.0, 0.0, z));
        let camera = stage.app.world_mut().spawn(camera).id();
        // The very next frame, and the one after.
        for _ in 0..2 {
            stage.app.update();
            assert_eq!([stage.lux("Front"), stage.lux("Back")], before);
        }
        stage.app.world_mut().despawn(camera);
    }
}

#[test]
fn a_cold_start_in_the_middle_goes_on_from_there() {
    let dir = std::env::temp_dir().join(format!("blockloom-scar-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, seconds) in [("limb", 6.0), ("behind", 12.0)] {
        let file = dir.join(format!("{name}.json"));
        let mut stage = Stage::saved(night(|_| {}), 60.0, Some(&file));
        stage.set(seconds);
        let left = [stage.lux("Front"), stage.lux("Back")];
        let (turn, heat) = (stage.turn(), stage.clock());
        drop(stage);
        let kept = blockloom_core::save::read(&file).unwrap();
        near(kept.scar_clock.unwrap(), seconds, 0.02, "written");
        let mut again = Stage::saved(night(|_| {}), 60.0, Some(&file));
        near(again.clock(), heat, 0.05, "clock");
        assert!(again.turn().angle_between(turn) < 0.02, "{name}");
        for (place, was) in ["Front", "Back"].into_iter().zip(left) {
            near(again.lux(place), was, 5e-3 * by_hand_quick(0.0), place);
        }
        // It hit before the save, and doesn't again.
        let ran = again.clock();
        let front = again.lux("Front");
        again.app.update();
        assert!(again.clock() > ran);
        assert!(again.lux("Front") <= front, "{name} flared up");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_run_begun_again_starts_the_clock_over_unless_it_is_kept() {
    let dir = std::env::temp_dir().join(format!("blockloom-scar-over-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("slot.json");
    let mut stage = Stage::saved(night(|s| s.saves = false), 60.0, Some(&file));
    stage.set(9.0);
    drop(stage);
    let kept = blockloom_core::save::read(&file).unwrap_or_default();
    assert!(kept.scar_clock.is_none());
    let stage = Stage::saved(night(|s| s.saves = false), 60.0, Some(&file));
    assert!(stage.clock() < 0.1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn it_lights_nothing_before_it_hits_and_hits_once() {
    let mut stage = Stage::of(night(|s| s.impact_at = 0.5));
    assert!(stage.spot("Front").is_none());
    let mut lit = 0;
    let mut last = 0.0;
    for _ in 0..120 {
        stage.app.update();
        let lux = stage.lux("Front");
        if last == 0.0 && lux > 0.0 {
            lit += 1;
        } else if last > 0.0 {
            assert!(lux < last, "hit again");
        }
        last = lux;
    }
    assert_eq!(lit, 1);
}

#[test]
fn another_lamp_never_changes() {
    let project = night(|_| {});
    let lamp = |actor: &Actor| serde_json::to_string(actor).unwrap();
    let before = lamp(project.actors.iter().find(|a| a.name == "Lamp").unwrap());
    let mut stage = Stage::of(project);
    for seconds in [0.0, 6.0, 12.0, 24.0] {
        stage.set(seconds);
        let id = stage.id("Lamp");
        assert_eq!(lamp(stage.engine().actor(&id).unwrap()), before);
    }
}

#[test]
fn a_world_without_scars_has_no_clock_and_no_light() {
    let mut project = night(|_| {});
    for actor in &mut project.active_scene_mut().actors {
        actor.components.remove("ImpactScar");
    }
    let mut stage = Stage::of(project);
    for _ in 0..30 {
        stage.app.update();
    }
    let world = stage.app.world_mut();
    assert_eq!(*world.resource::<ScarClock>(), ScarClock::default());
    let mut lights = world.query_filtered::<(), With<ScarLight>>();
    assert_eq!(lights.iter(world).count(), 0);
    assert!(stage.engine().save_data.scar_clock.is_none());
}

#[test]
fn a_scar_nobody_marked_a_place_for_lights_nothing() {
    let mut project = night(|_| {});
    for actor in &mut project.active_scene_mut().actors {
        actor.components.remove("ScarSite");
    }
    let mut stage = Stage::of(project);
    stage.set(0.0);
    let world = stage.app.world_mut();
    let mut lights = world.query_filtered::<(), With<ScarLight>>();
    assert_eq!(lights.iter(world).count(), 0);
}

/// What working the light out costs here. `cargo test -p blockloom-runtime
/// --release -- --ignored --nocapture scars_cost`.
#[test]
#[ignore = "a measurement, not a check"]
fn scars_cost() {
    for count in [1usize, 8, 64] {
        let mut project = night(|_| {});
        let moon = (project.actors.iter())
            .find(|a| a.name == "Moon")
            .cloned()
            .unwrap();
        for i in 1..count {
            let mut more = Actor::new(format!("Moon {i}"), moon.visual().unwrap().clone());
            more.components = moon.components.clone();
            let turn = i as f32 * 0.35;
            more.components.placement_mut().position =
                [60.0 * turn.sin(), i as f32 * 5.0, 60.0 * turn.cos()];
            project.active_scene_mut().add_actor(more);
        }
        let mut stage = Stage::of(project);
        stage.engine().paused = true;
        let system = stage.app.world_mut().register_system(light);
        let mut first = None;
        let mut took: Vec<f64> = (0..400)
            .map(|_| {
                let started = std::time::Instant::now();
                stage.app.world_mut().run_system(system).unwrap();
                let took = started.elapsed().as_secs_f64() * 1e3;
                first.get_or_insert(took);
                took
            })
            .collect();
        took.sort_by(f64::total_cmp);
        println!(
            "{count} bodies, 2 places: first {:.3} ms, median {:.3} ms, p95 {:.3} ms",
            first.unwrap(),
            took[200],
            took[380]
        );
    }
}
