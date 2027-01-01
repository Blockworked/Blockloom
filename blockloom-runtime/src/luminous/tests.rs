//! Luminous bodies in whole headless worlds: the clock, the turn, the light each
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

/// What [`night`] lets a test change: the body and its one glow.
struct Scar {
    body: LuminousBody,
    event: GlowEvent,
}

/// A moon between two places, one turn in 24 seconds, facing the first at 0.
fn night(edit: impl FnOnce(&mut Scar)) -> Project {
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
    let mut scar = Scar {
        body: LuminousBody {
            period: 24.0,
            ..LuminousBody::default()
        },
        event: GlowEvent {
            nits: NITS,
            half_life: 24.0,
            ..GlowEvent::default()
        },
    };
    edit(&mut scar);
    scar.body.events.insert(0, scar.event);
    scar.body.normalize();
    moon.components.insert(ActorComponent::LuminousBody {
        body: Box::new(scar.body),
    });
    scene.add_actor(moon);
    for (name, z) in [("Front", -AWAY), ("Back", AWAY)] {
        let mut place = ball(name, 0.1, z);
        place.components.insert(ActorComponent::GlowSite {
            site: GlowSite {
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
            if app.world().resource::<GlowClock>().history.is_some() {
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
        self.app.world().resource::<GlowClock>().seconds().unwrap()
    }

    fn set(&mut self, seconds: f64) {
        self.tell("set_glow_clock", vec![seconds.into()]);
    }

    fn tell(&mut self, verb: &str, args: Vec<serde_json::Value>) {
        let actor = self.id("Lamp");
        let mut effects = self.app.world_mut().resource_mut::<PendingEffects>();
        effects.0.push(Effect::Verb {
            actor,
            verb: verb.into(),
            args,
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
        self.spot_of(place, "Moon", "glow1")
    }

    fn spot_of(&mut self, place: &str, body: &str, glow: &str) -> Option<(SpotLight, Transform)> {
        let key = (self.id(place), self.id(body), glow.to_string());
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
    let mut stage = Stage::of(night(|s| s.event.half_life = 0.0));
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
    let mut stage = Stage::of(night(|s| s.event.half_life = 0.0));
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
    let turned = bevy::math::DQuat::from_rotation_y((clock * 15.0).to_radians());
    let frame = BodyFrame::new("", [0.0; 3], RADIUS.into(), turned.to_array(), clock);
    let shape = Shape::of(&GlowEvent::default());
    let light = arriving(&frame, &shape, [0.0, 0.0, -100.0].into(), &[]);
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
    let dir = std::env::temp_dir().join(format!("blockloom-glow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, seconds) in [("limb", 6.0), ("behind", 12.0)] {
        let file = dir.join(format!("{name}.json"));
        let mut stage = Stage::saved(night(|_| {}), 60.0, Some(&file));
        stage.set(seconds);
        let left = [stage.lux("Front"), stage.lux("Back")];
        let (turn, heat) = (stage.turn(), stage.clock());
        drop(stage);
        let kept = blockloom_core::save::read(&file).unwrap();
        near(
            kept.luminous.as_ref().unwrap().clock,
            seconds,
            0.02,
            "written",
        );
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
    let dir = std::env::temp_dir().join(format!("blockloom-glow-over-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("slot.json");
    let mut stage = Stage::saved(night(|s| s.body.saves = false), 60.0, Some(&file));
    stage.set(9.0);
    drop(stage);
    let kept = blockloom_core::save::read(&file).unwrap_or_default();
    assert!(kept.luminous.is_none());
    let stage = Stage::saved(night(|s| s.body.saves = false), 60.0, Some(&file));
    assert!(stage.clock() < 0.1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn it_lights_nothing_before_it_hits_and_hits_once() {
    let mut stage = Stage::of(night(|s| s.event.at = 0.5));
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
        actor.components.remove("LuminousBody");
    }
    let mut stage = Stage::of(project);
    for _ in 0..30 {
        stage.app.update();
    }
    let world = stage.app.world_mut();
    assert_eq!(*world.resource::<GlowClock>(), GlowClock::default());
    let mut lights = world.query_filtered::<(), With<GlowLight>>();
    assert_eq!(lights.iter(world).count(), 0);
    assert!(stage.engine().save_data.luminous.is_none());
}

#[test]
fn a_scar_nobody_marked_a_place_for_lights_nothing() {
    let mut project = night(|_| {});
    for actor in &mut project.active_scene_mut().actors {
        actor.components.remove("GlowSite");
    }
    let mut stage = Stage::of(project);
    stage.set(0.0);
    let world = stage.app.world_mut();
    let mut lights = world.query_filtered::<(), With<GlowLight>>();
    assert_eq!(lights.iter(world).count(), 0);
}

/// Another round body in the scene, with nothing on it.
fn companion(project: &mut Project, name: &str, radius: f32, at: [f32; 3]) {
    let look = Visual::Sphere {
        color: "#FFFFFF".into(),
        radius,
    };
    let mut actor = Actor::new(name, look);
    actor.components.placement_mut().position = at;
    actor.components.insert(ActorComponent::LuminousBody {
        body: Box::new(LuminousBody {
            period: 0.0,
            ..LuminousBody::default()
        }),
    });
    project.active_scene_mut().add_actor(actor);
}

fn ask(stage: &mut Stage, ask: blockloom_core::luminous::Ask, place: &str) -> f64 {
    let (body, place) = (stage.id("Moon"), stage.id(place));
    blockloom_core::luminous::answer(ask, &body, "", &place).unwrap()
}

fn hidden(stage: &mut Stage, place: &str) -> &'static str {
    let (body, place) = (stage.id("Moon"), stage.id(place));
    blockloom_core::luminous::hidden_by(&body, "Impact", &place).unwrap()
}

#[test]
fn a_body_in_between_eclipses_one_place_and_not_the_other() {
    let still = |s: &mut Scar| (s.body.period, s.event.half_life) = (0.0, 0.0);
    let mut stage = Stage::of(night(still));
    stage.set(0.0);
    let open = stage.lux("Front");
    drop(stage);
    for (x, radius, want) in [(0.0, 3.0, 0.0), (0.2, 0.2, 0.5), (9.0, 3.0, 1.0)] {
        let mut project = night(still);
        companion(&mut project, "Other", radius, [x, 0.0, -50.0]);
        let mut stage = Stage::of(project);
        stage.set(0.0);
        let share = stage.lux("Front") / open;
        if want == 0.5 {
            assert!((0.05..0.95).contains(&share), "partly: {share}");
        } else {
            near(share, want, 1e-3, "eclipsed");
        }
        // The body itself goes on as hot as it was.
        use blockloom_core::luminous::Ask;
        near(ask(&mut stage, Ask::Heat, "Front"), 100.0, 1e-9, "heat");
        let why = hidden(&mut stage, "Front");
        assert_eq!(
            why,
            if want == 0.0 {
                "another body"
            } else {
                "nothing"
            }
        );
        assert_eq!(hidden(&mut stage, "Back"), "its own body");
    }
}

#[test]
fn many_glows_light_together_and_cool_apart() {
    let more = |s: &mut Scar| {
        s.body.period = 0.0;
        s.event.half_life = 0.0;
        s.body.events = vec![
            GlowEvent {
                name: "Crack".into(),
                strokes: vec![blockloom_core::luminous::Stroke {
                    points: vec![[8.0, -20.0], [-3.0, 0.0], [6.0, 25.0]],
                    width: 2.0,
                    ..Default::default()
                }],
                nits: NITS,
                half_life: 10.0,
                ..GlowEvent::default()
            },
            GlowEvent {
                name: "Cue".into(),
                nits: NITS,
                on_cue: true,
                rise: 2.0,
                half_life: 0.0,
                ..GlowEvent::default()
            },
        ];
    };
    let mut stage = Stage::of(night(more));
    stage.set(0.0);
    let strength = |stage: &mut Stage, glow: &str| {
        let (light, _) = stage.spot_of("Front", "Moon", glow)?;
        Some(f64::from(light.intensity))
    };
    let first = [
        strength(&mut stage, "glow1").unwrap(),
        strength(&mut stage, "glow2").unwrap(),
    ];
    assert!(strength(&mut stage, "glow3").is_none());
    let moon = stage.id("Moon");
    let at = stage.clock();
    stage.tell("start_glow", vec!["Cue".into(), moon.as_str().into()]);
    stage.set(at + 10.0);
    near(
        strength(&mut stage, "glow1").unwrap(),
        first[0],
        1e-3 * first[0],
        "steady",
    );
    near(
        strength(&mut stage, "glow2").unwrap() / first[1],
        0.5,
        2e-3,
        "halved",
    );
    near(
        strength(&mut stage, "glow3").unwrap(),
        first[0],
        1e-3 * first[0],
        "told",
    );
    // Put out again, it is as if it never was.
    stage.tell("forget_glow", vec!["Cue".into(), moon.as_str().into()]);
    assert!(strength(&mut stage, "glow3").is_none());
}

#[test]
fn a_great_jump_lands_where_waiting_would_have() {
    let late = |s: &mut Scar| {
        s.event.at = 30.0;
        s.event.half_life = 24.0e5;
    };
    let mut stage = Stage::of(night(late));
    stage.set(10.0);
    assert!(stage.spot("Front").is_none());
    // A hundred thousand turns on: it started on the way, at its own time.
    stage.set(24.0e5);
    let id = stage.id("Moon");
    let clock = stage.app.world().resource::<GlowClock>().clone();
    let started = &clock.history.as_ref().unwrap().started[&id];
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].at, 30.0);
    near(
        stage.lux("Front") / by_hand(0.0, f64::from(-AWAY)),
        0.5,
        2e-3,
        "then",
    );
    // And back before it, nothing has happened yet.
    stage.set(5.0);
    assert!(stage.spot("Front").is_none());
    stage.set(48.0);
    assert!(stage.spot("Front").is_some());
}

#[test]
fn a_cold_glow_leaves_its_mark() {
    let mut stage = Stage::of(night(|s| s.event.half_life = 0.5));
    stage.set(24.0);
    assert!(stage.spot("Front").is_none());
    let id = stage.id("Moon");
    let engine = stage.app.world().non_send::<Engine>();
    let clock = stage.app.world().resource::<GlowClock>();
    let at = GlobalTransform::IDENTITY;
    let now = now(engine, clock, None, &id, &at).unwrap();
    let cold = Look {
        heat: 0.0,
        marked: 1.0,
    };
    assert_eq!(now.glows[0].1, cold);
}

#[test]
fn a_body_that_goes_and_comes_back_remembers() {
    let project = night(|_| {});
    let moon = (project.actors.iter())
        .find(|a| a.name == "Moon")
        .cloned()
        .unwrap();
    let mut stage = Stage::of(project);
    stage.set(3.0);
    let (lux, clock) = (stage.lux("Front"), stage.clock());
    // Taken out of the world, as a part of it that is left behind is.
    let entity = stage.engine().entities[&moon.id];
    stage.app.world_mut().despawn(entity);
    stage.engine().entities.remove(&moon.id);
    for _ in 0..30 {
        stage.app.update();
    }
    let history = stage.app.world().resource::<GlowClock>().history.clone();
    assert_eq!(history.as_ref().unwrap().started[&moon.id].len(), 1);
    let at = Transform::from_translation(Vec3::from(moon.components.placement().position));
    let bundle = (ActorId(moon.id.clone()), at, GlobalTransform::from(at));
    let entity = stage.app.world_mut().spawn(bundle).id();
    stage.engine().entities.insert(moon.id.clone(), entity);
    stage.set(clock - 1.0 / 60.0);
    near(stage.lux("Front"), lux, lux * 2e-3, "back again");
    let history = stage.app.world().resource::<GlowClock>().history.clone();
    assert_eq!(history.unwrap().started[&moon.id].len(), 1, "started twice");
}

#[test]
fn a_place_inside_a_bigger_one_is_not_lit_twice() {
    let mut project = night(|_| {});
    let front = (project.actors.iter())
        .find(|a| a.name == "Front")
        .cloned()
        .unwrap();
    let mut walker = Actor::new("Walker", front.visual().unwrap().clone());
    walker.components = front.components.clone();
    walker.components.placement_mut().position = [3.0, 0.0, -AWAY];
    walker.components.insert(ActorComponent::GlowSite {
        site: GlowSite {
            radius: 2.0,
            shadows: false,
        },
    });
    project.active_scene_mut().add_actor(walker);
    let mut stage = Stage::of(project);
    stage.set(0.0);
    assert!(stage.spot("Front").is_some());
    assert!(stage.spot_of("Walker", "Moon", "glow1").is_none());
    // Out on its own it gets a light of its own.
    let id = stage.id("Walker");
    let entity = stage.engine().entities[&id];
    stage.engine().paused = true;
    (stage.app.world_mut().get_mut::<Transform>(entity).unwrap())
        .translation
        .x = 30.0;
    stage.app.update();
    stage.app.update();
    assert!(stage.spot_of("Walker", "Moon", "glow1").is_some());
}

#[test]
fn whatever_turns_the_body_turns_its_glows() {
    let mut stage = Stage::of(night(|s| {
        (s.body.period, s.event.half_life) = (0.0, 0.0);
    }));
    stage.set(0.0);
    let full = stage.lux("Front");
    let id = stage.id("Moon");
    let entity = stage.engine().entities[&id];
    for degrees in [60.0f32, 90.0, 120.0, 180.0] {
        let turn = Quat::from_rotation_y(degrees.to_radians());
        let world = stage.app.world_mut();
        world.get_mut::<Transform>(entity).unwrap().rotation = turn;
        (world.get_mut::<crate::engine::PhysicsPose>(entity).unwrap())
            .0
            .rotation = turn;
        stage.app.update();
        stage.app.update();
        let want = by_hand(degrees.into(), f64::from(-AWAY)) / by_hand(0.0, f64::from(-AWAY));
        near(
            stage.lux("Front") / full,
            want,
            0.005,
            "turned from outside",
        );
    }
}

/// What a frame and a tick of it cost here, for more bodies, more glows on each
/// and more places that see them. `cargo test -p blockloom-runtime --release
/// -- --ignored --nocapture glows_cost`.
#[test]
#[ignore = "a measurement, not a check"]
fn glows_cost() {
    use bevy::ecs::system::RunSystemOnce;
    println!("bodies glows places: first frame, median, p95 ms; tick median ms; spots");
    for (bodies, glows, places) in [
        (0, 0, 2),
        (1, 1, 1),
        (1, 1, 2),
        (1, 8, 2),
        (8, 1, 1),
        (8, 1, 2),
        (8, 1, 8),
        (64, 1, 2),
        (64, 1, 8),
    ] {
        let mut project = night(|_| {});
        let scene = project.active_scene_mut();
        let named = |name: &str| scene.actors.iter().find(|a| a.name == name).cloned();
        let (mut moon, front) = (named("Moon").unwrap(), named("Front").unwrap());
        scene.actors.clear();
        if let Some(body) = moon.components.luminous_mut() {
            for i in 1..glows {
                let mut more = body.events[0].clone();
                (more.id, more.name) = (format!("more{i}"), format!("More {i}"));
                more.strokes[0].points[0] = [0.0, i as f32 * 8.0];
                body.events.push(more);
            }
        }
        // All on rings about the middle, so that most see most.
        let ring = |mut actor: Actor, i: usize, of: usize, name: &str, away: f32, up: f32| {
            let turn = i as f32 / of as f32 * std::f32::consts::TAU;
            (actor.id, actor.name) = (format!("{name}{i}"), format!("{name} {i}"));
            actor.components.placement_mut().position =
                [away * turn.sin(), i as f32 * up, away * turn.cos()];
            actor
        };
        for i in 0..bodies {
            scene.add_actor(ring(moon.clone(), i, bodies, "moon", 400.0, 5.0));
        }
        for i in 0..places {
            scene.add_actor(ring(front.clone(), i, places, "place", 60.0, 0.0));
        }
        let mut stage = Stage::of(project);
        let world = stage.app.world_mut();
        let (frame, step) = (world.register_system(light), world.register_system(tick));
        let (mut first, mut frames, mut ticks) = (None, vec![], vec![]);
        for _ in 0..300 {
            let started = std::time::Instant::now();
            world.run_system(step).unwrap();
            ticks.push(started.elapsed().as_secs_f64() * 1e3);
            let started = std::time::Instant::now();
            world.run_system(frame).unwrap();
            frames.push(started.elapsed().as_secs_f64() * 1e3);
            first.get_or_insert(frames[0]);
        }
        frames.sort_by(f64::total_cmp);
        ticks.sort_by(f64::total_cmp);
        let spots = world
            .run_system_once(|spots: Query<&SpotLight>| spots.iter().count())
            .unwrap();
        println!(
            "{bodies:>6} {glows:>5} {places:>6}: {:.3}, {:.3}, {:.3}; {:.4}; {spots}",
            first.unwrap(),
            frames[150],
            frames[285],
            ticks[150],
        );
    }
}
