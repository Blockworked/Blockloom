//! Lower a reviewed graph to native components, physics and editable strands.
mod rules;
use super::{geometry::*, *};
use crate::{
    blocks::VariableDef,
    creature_kit::{Function, Profile, Rig},
    physics::{BodyType, ColliderSpec, Interpolation, RigidbodySpec},
    project::{Actor, Project},
    scene::{Mode, Visual},
    ui::{UiAnchor, UiDocument, UiKind, UiLayout, UiLength, UiRole, UiWidget},
    ui_tree::UiScreen,
    value::Evaluated,
};
use glam::Vec2;
use rules::*;
use std::collections::BTreeMap;

const ITEM: &str = "Sun seed";
const BASE: &str = "Tide platform";
const GATE: &str = "Shutter";
const DOCK: &str = "Receiver";
const OUTSIDE: &str = "Offshore";
const STAGE: &str = "Nursery";
const BACKGROUND: &str = "#10253a";

fn rect(name: &str, at: Vec2, size: Vec2, z: i32, color: &str) -> Actor {
    let mut actor = Actor::new(
        name,
        Visual::Rect {
            size: size.to_array(),
            color: color.into(),
        },
    );
    actor.components.placement_mut().position = at.extend(z as f32).to_array();
    actor
}

fn place(game: &mut Project, actor: Actor, moving: bool, trigger: bool) -> Result<(), String> {
    let lib = game.physics.materials.clone();
    let scene = game.active_scene_mut();
    if scene
        .actors
        .iter()
        .any(|a| a.name.eq_ignore_ascii_case(&actor.name))
    {
        return Err(format!(
            "Duplicate {}: rename that part before saving",
            actor.name
        ));
    }
    let id = scene.add_actor(actor);
    if moving {
        scene.set_rigidbody(
            &id,
            RigidbodySpec {
                body_type: BodyType::Kinematic,
                use_gravity: false,
                interpolation: Interpolation::Interpolate,
                ..Default::default()
            },
            &lib,
        )?;
    }
    let mut shape = ColliderSpec::from_look();
    shape.trigger = trigger;
    scene.add_collider(&id, shape, &lib)?;
    Ok(())
}

fn hud(top: &str, bottom: &str) -> UiScreen {
    let mut doc = UiDocument::default();
    for (id, text, anchor, y, ink) in [
        ("instruction", top, UiAnchor::TopLeft, 12., "#ffe674"),
        ("keys", bottom, UiAnchor::BottomLeft, -12., "#e2f7fc"),
    ] {
        let mut panel = UiWidget::default();
        panel.element.id = format!("{id}-panel");
        panel.element.kind = UiKind::Panel;
        panel.element.anchor = anchor;
        panel.element.offset = [12., y];
        panel.style.normal.background = Some("#112032".into());
        panel.style.normal.radius = Some(7.);
        panel.layout = Some(UiLayout {
            width: UiLength::Percent(94.),
            max_size: [690., 0.],
            padding: [12., 7., 12., 7.],
            ..Default::default()
        });
        let mut label = UiWidget::default();
        label.element.parent = panel.element.id.clone();
        label.element.id = id.into();
        label.element.kind = UiKind::Label;
        label.element.content = text.into();
        label.style.normal.text_color = Some(ink.into());
        label.style.normal.text_size = Some(16.);
        label.access.role = Some(UiRole::Status);
        doc.widgets.push(panel);
        doc.widgets.push(label);
    }
    UiScreen::from_document(&doc)
}

fn scenery(game: &mut Project) {
    // Background and foreground are scenery, not moving collision parts.
    for (name, size, y, ink) in [
        ("Deep water", 104., -223., "#174256"),
        ("Seabed", 66., -236., "#246465"),
    ] {
        game.add_actor(rect(name, Vec2::Y * y, Vec2::new(1500., size), -10, ink));
    }
    for i in 0..23 {
        let x = (if i % 2 == 0 { 1. } else { -1. }) * (137. + (i * 97 % 291) as f32);
        let h = (20 + i * 67 % 96) as f32;
        game.add_actor(rect(
            &format!("Grass {i}"),
            Vec2::new(x, -220. + h / 2.),
            Vec2::new(9., h),
            -5,
            if i % 2 == 0 { "#247b78" } else { "#27858c" },
        ));
        let mut mote = Actor::new(
            format!("Bubble {i}"),
            Visual::Circle {
                radius: (2 + i % 4) as f32,
                color: "#27617a".into(),
            },
        );
        mote.components.placement_mut().position = [x, (i * 79 % 284) as f32 - 95., -8.];
        game.add_actor(mote);
    }
}

pub fn build(f: &Family) -> Result<(Project, Rig), String> {
    let layout = f.qualify()?;
    let mut game = Project::starter(&f.name, Mode::TwoD);
    game.physics.stamp();
    game.actors.clear();
    game.active_scene_mut().name = STAGE.into();
    game.active_scene_mut().path = crate::project::scene_path_for_name(STAGE);
    game.world.background = BACKGROUND.into();
    game.world.camera.position = [0.; 3];
    game.world.camera.zoom = 1.15;
    game.world.fixed_rate = 60.;
    let mut rig = Rig {
        family: f.key.clone(),
        profile: Profile::Planar,
        motion: "socket-slides.v1".into(),
        behavior: format!("{:?}.{:?}.v1", f.action, f.call),
        roles: BTreeMap::new(),
    };
    let mut parts = vec![];
    for p in &layout.pieces {
        let actor = rect(&p.name, p.motion.centre, p.size, p.depth, p.color);
        rig.bind(&p.path, p.function, p.socket.as_deref(), actor.id.clone())?;
        parts.push(actor);
    }
    let active = f.action != Action::Display;
    let mut platform = rect(
        BASE,
        Vec2::Y * (FLOOR - 11.),
        Vec2::new(232., 24.),
        2,
        "#367f94",
    );
    let nest = f.action == Action::Store;
    let mut gate = rect(
        GATE,
        layout.origin + Vec2::new(156., 72.),
        Vec2::new(100., 10.),
        66,
        "#ff7556",
    );
    let end = if f.action == Action::Lift { STROKE } else { 0. };
    let mut dock = rect(
        DOCK,
        layout.origin + Vec2::Y * end,
        Vec2::new(52., 18.),
        4,
        "#41bcbb",
    );
    let mut item = rect(
        ITEM,
        layout.origin + Vec2::Y * f.habitat.target as f32,
        Vec2::splat(2. * RADIUS),
        70,
        "#ffe674",
    );
    let mut clock = Actor::blank("Motion", Mode::TwoD);
    clock.components.remove("Look");
    for key in GLOBALS {
        game.globals.push(VariableDef {
            name: (*key).into(),
            value: Evaluated::Number(0.),
        });
    }
    let mut grip = None;
    let mut anchor = None;
    for (mut actor, p) in parts.drain(..).zip(&layout.pieces) {
        if active {
            match p.function {
                Function::Support => {
                    anchor = Some(actor.name.clone());
                    support(&mut actor, &platform.id);
                }
                Function::Eye => eye(&mut actor, &item.id, f.range),
                Function::Contact => grip = Some((actor.id.clone(), p.size)),
                _ => {}
            }
        }
        follow(&mut actor, p);
        place(&mut game, actor, true, false)?;
    }
    scenery(&mut game);
    animate(&mut clock);
    game.add_actor(clock);
    if active {
        let (arm, size) = grip.as_ref().unwrap();
        let anchor = anchor.unwrap();
        let plan = Plan {
            origin: layout.origin,
            clearance: 50. + RADIUS.max(size.x * 0.5),
            seat: size.y * 0.5 + RADIUS - 1.,
            arm,
            anchor: &anchor,
            dock: &dock.id,
            gate: &gate.id,
            platform: &platform.id,
            end,
            call: f.call,
            ready: f.prompt(),
            target: f.habitat.target as f32,
        };
        plan.charge(&mut item);
        plan.tests(&mut item);
        game.world.interface = hud(
            plan.ready,
            if nest {
                "M  Move seed     B  Nest     D  Support     U  Leave after saving"
            } else {
                "M  Move seed     B  Shutter     D  Support     U  Leave after saving"
            },
        );
        let first = game.active_scene.clone();
        game.add_scene(OUTSIDE, Some(Mode::TwoD));
        game.world.background = BACKGROUND.into();
        game.world.interface = hud("Outside the nursery", "Press R to return");
        let mut exit = Actor::blank("Return", Mode::TwoD);
        exit.components.remove("Look");
        return_home(&mut exit, &anchor);
        game.add_actor(exit);
        game.active_scene = first;
        if nest {
            obstacle(&mut dock, layout.origin + Vec2::X * 132., "b", "Move nest");
        } else {
            obstacle(
                &mut gate,
                layout.origin + Vec2::Y * 72.,
                "b",
                "Toggle shutter",
            );
        }
        obstacle(&mut platform, Vec2::Y * (FLOOR - 91.), "d", "Move support");
        for wall in &layout.walls {
            place(
                &mut game,
                rect(wall.name, wall.centre, wall.size, 5, "#43768b"),
                false,
                false,
            )?;
        }
        place(&mut game, dock, nest, true)?;
        if !nest {
            place(&mut game, gate, true, false)?;
        }
        place(&mut game, item, true, true)?;
    }
    place(&mut game, platform, true, true)?;
    game.normalize();
    review_project(f, &game, &rig)?;
    Ok((game, rig))
}

impl Family {
    pub fn prompt(&self) -> &'static str {
        match (self.action, self.call) {
            (Action::Display, _) => "Watch the joints move",
            (Action::Lift, Call::Tap) => "Tap F to catch the seed, then hold W to lift it",
            (Action::Lift, Call::Hold) => "Hold Space to catch the seed, then hold W to lift it",
            (Action::Store, Call::Tap) => "Tap F to catch the seed, then hold S to store it",
            (Action::Store, Call::Hold) => "Hold Space to catch the seed, then hold S to store it",
        }
    }
}

pub fn review_project(f: &Family, game: &Project, rig: &Rig) -> Result<(), String> {
    let layout = f.qualify()?;
    if rig.motion != "socket-slides.v1"
        || rig.behavior != format!("{:?}.{:?}.v1", f.action, f.call)
        || rig.family != f.key
        || rig.profile != Profile::Planar
        || rig.roles.len() != layout.pieces.len()
        || game.active_scene != game.default_scene
        || game.world.fixed_rate != 60.
    {
        return Err("Mismatched family, stage or clock: restore the reviewed project".into());
    }
    rig.verify(game, &[])?;
    for p in layout.pieces {
        let bad = || {
            format!(
                "{} changed: restore its named socket, face and matching solid",
                p.name
            )
        };
        let link = rig.roles.get(&p.path).ok_or_else(bad)?;
        let a = game.actor(&link.actor).ok_or_else(bad)?;
        let pose = a.placement();
        if a.name != p.name
            || link.socket != p.socket
            || link.function != p.function
            || !a.visible()
            || pose.rotation != [0.; 3]
            || pose.scale3() != [1.; 3]
            || pose.position != p.motion.centre.extend(p.depth as f32).to_array()
            || a.components
                .rigidbody()
                .is_none_or(|b| !b.simulated || b.body_type != BodyType::Kinematic)
            || !a
                .components
                .colliders()
                .all(|c| c.center == [0.; 3] && c.rotation == [0.; 3])
            || !matches!(a.visual(),Some(Visual::Rect{size,color}) if *size==p.size.to_array() && color==p.color)
        {
            return Err(bad());
        }
    }
    if let Some(e) = game
        .active_scene()
        .physics_plan(&game.physics)
        .errors()
        .next()
    {
        return Err(e.message.clone());
    }
    Ok(())
}
