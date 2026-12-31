//! A gatehouse where everything in the way is one machine: a gate on a
//! lever, a door held by the right crate, two gates that are never open
//! together, a lift that runs on pumped up charge, a bridge turned by a
//! winch and a cart on rails. All of it is stock kits, joints and bodies
//! wired in one ordinary document, so any of it can be changed in the
//! Machines panel.

use super::super::genres::{actor_at, body, cuboid, finish, num, op, strand};
use super::super::spec::BodyType;
use super::super::{MassSource, MaterialLibrary, RigidbodySpec};
use super::living::{act, join, key, label, read, write};
use super::ways::{begin, solid};
use crate::blocks::InstructionKind as K;
use crate::components::ActorComponent;
use crate::corridor::kernel::{Inputs, compile};
use crate::corridor::{Corridor, Path, Preset};
use crate::machine::MachineSpec;
use crate::machine::kits::{self, Kit, Spot};
use crate::machine::spec::*;
use crate::nav::agent::{DeckStopSpec, MovingDeckSpec};
use crate::project::{Actor, Project, Scene};
use crate::scene::Mode;
use crate::ui::UiAnchor;
use crate::value::{Op, Value};
use glam::Vec3;
use std::sync::Arc;

/// The machine's actor.
pub const MACHINE: &str = "Gatehouse";
/// Half the thickness of a wall.
const HALF: f32 = 0.15;
/// How high the second floor is.
const UP: f32 = 4.0;

pub(super) struct Works<'a> {
    pub(super) scene: &'a mut Scene,
    pub(super) library: &'a MaterialLibrary,
    pub(super) root: String,
    pub(super) machine: MachineSpec,
}

impl Works<'_> {
    /// Adds a kit as a part and answers its id.
    pub(super) fn kit(
        &mut self,
        kit: Kit,
        label: &str,
        at: [f32; 3],
        turn: f32,
    ) -> Result<String, String> {
        let spot = Spot::new(Vec3::from(at), turn);
        let made = kits::add(self.scene, self.library, &self.root, kit, label, spot)?;
        kits::join(&mut self.machine, label, &made).ok_or_else(|| format!("{label} is no part"))
    }

    /// Something to work, from `place`.
    pub(super) fn control(
        &mut self,
        kit: Kit,
        label: &str,
        at: [f32; 3],
        place: &str,
        seconds: f32,
    ) -> Result<String, String> {
        let id = self.kit(kit, label, at, 0.0)?;
        if let Some(Does::Control(control)) = self.does(&id) {
            control.place = place.into();
            control.seconds = seconds;
        }
        Ok(id)
    }

    pub(super) fn does(&mut self, id: &str) -> Option<&mut Does> {
        self.machine.part_mut(id).map(|p| &mut p.does)
    }

    /// A part that is nowhere in the world.
    fn part(&mut self, label: &str, does: Does) -> String {
        let id = self.machine.fresh_id(label);
        self.machine.parts.push(Part::new(&id, label, "", does));
        id
    }

    pub(super) fn logic(&mut self, label: &str, op: LogicOp, inputs: &[(&str, &str)]) -> String {
        let logic = Logic {
            op,
            ..Logic::default()
        };
        let id = self.part(label, Does::Logic(logic));
        for (from, to) in inputs {
            let port = match self.does(from) {
                Some(Does::Logic(_)) => "out",
                _ => "on",
            };
            self.machine.wire((from, port), (&id, to));
        }
        id
    }

    pub(super) fn place(&mut self, label: &str, at: [f32; 3]) -> String {
        let marker = kits::place_marker(&format!("{label} mark"), Vec3::from(at), &self.root);
        let actor = self.scene.add_actor(marker);
        let id = self.machine.fresh_id(label);
        self.machine.places.push(Place {
            id: id.clone(),
            label: label.into(),
            actor,
            on: String::new(),
        });
        id
    }

    /// The floor of something that moves is a place too.
    fn deck(&mut self, label: &str, mover: &str) -> String {
        let id = self.machine.fresh_id(label);
        let actor = (self.machine.part(mover)).map_or(String::new(), |p| p.actor.clone());
        self.machine.places.push(Place {
            id: id.clone(),
            label: label.into(),
            actor,
            on: mover.into(),
        });
        id
    }

    pub(super) fn way(&mut self, from: &str, to: &str, when: &[(&str, &str)]) {
        let id = self.machine.fresh_id(&format!("{from} to {to}"));
        self.machine.ways.push(Way {
            id,
            from: from.into(),
            to: to.into(),
            both: true,
            when: when.iter().map(|(p, is)| Term::new(p, is)).collect(),
            no_cargo: false,
        });
    }

    /// A light over an opening that shows whether it can be walked through.
    pub(super) fn lamp(
        &mut self,
        label: &str,
        at: [f32; 3],
        part: &str,
        port: &str,
    ) -> Result<(), String> {
        let id = self.kit(Kit::Lamp, label, at, 0.0)?;
        self.machine.wire((part, port), (&id, "in"));
        Ok(())
    }

    /// A wall across with an opening in the middle.
    fn wall(&mut self, name: &str, z: f32, wide: f32, high: f32) -> Result<(), String> {
        let (scene, library) = (&mut *self.scene, self.library);
        let tint = "#8D99AE";
        for (side, x) in [("left", [-8.0, -wide / 2.0]), ("right", [wide / 2.0, 8.0])] {
            let (lo, hi) = ([x[0], 0.0, z - HALF], [x[1], 3.4, z + HALF]);
            solid(scene, library, &format!("{name} wall {side}"), tint, lo, hi)?;
        }
        let (lo, hi) = ([-wide / 2.0, high, z - HALF], [wide / 2.0, 3.4, z + HALF]);
        solid(scene, library, &format!("{name} lintel"), tint, lo, hi)
    }
}

/// The rails the cart runs on, in the world.
fn track() -> Corridor {
    let mut corridor = Corridor::starter(Preset::Rails);
    // The top of a cart that runs on them is level with the floor.
    let y = UP - 0.49;
    let knots = [
        [0.0, y, -54.1],
        [0.4, y, -58.5],
        [3.6, y, -63.5],
        [4.0, y, -68.0],
    ];
    corridor.source.path = Path::through(knots);
    corridor
}

/// Blocks that let a player pick a crate up with F and put it down again.
pub(super) fn carried(name: &str) -> Vec<Arc<crate::blocks::Strand>> {
    let held = || {
        op(
            Op::Eq,
            vec![super::super::genres::var("held"), Value::text(name)],
        )
    };
    let set = |to: Value| K::SetVariable {
        name: "held".into(),
        value: to,
    };
    let near = op(
        Op::Lt,
        vec![
            op(Op::from_name("DistanceTo"), vec![Value::text("Player")]),
            num(2.0),
        ],
    );
    let free = op(
        Op::Eq,
        vec![super::super::genres::var("held"), Value::text("")],
    );
    let grab = key(
        0,
        "f",
        vec![K::IfElse {
            condition: held(),
            then_body: body(vec![
                set(Value::text("")),
                // It is set down, not thrown.
                K::SetVelocity {
                    x: num(0.0),
                    y: num(0.0),
                    z: num(0.0),
                },
            ]),
            else_body: body(vec![K::If {
                condition: op(Op::And, vec![free, near]),
                body: body(vec![set(Value::text(name))]),
            }]),
        }],
    );
    // It is pulled to where it is held, so walls and doors still stop it.
    let toward = |axis: &str, off: f64, ahead: f64| {
        let at = |of: &str, args: Vec<Value>| op(Op::from_name(of), args);
        let player = at(
            "ActorPosition",
            vec![Value::text("Player"), Value::text(axis)],
        );
        let facing = at("CameraDirection", vec![Value::text(axis)]);
        let mine = at("MyPosition", vec![Value::text(axis)]);
        let aim = op(
            Op::Add,
            vec![
                op(Op::Add, vec![player, num(off)]),
                op(Op::Mul, vec![facing, num(ahead)]),
            ],
        );
        op(Op::Mul, vec![op(Op::Sub, vec![aim, mine]), num(12.0)])
    };
    let hold = strand(
        520,
        vec![
            K::WhenStarted,
            K::Forever {
                body: body(vec![K::If {
                    condition: held(),
                    body: body(vec![K::SetVelocity {
                        x: toward("X", 0.0, 1.5),
                        y: toward("Y", 0.3, 0.0),
                        z: toward("Z", 0.0, 1.5),
                    }]),
                }]),
            },
        ],
    );
    vec![Arc::new(grab), Arc::new(hold)]
}

/// The stone that can be put in the way of the first gate.
fn stone(scene: &mut Scene, library: &MaterialLibrary) -> Result<(), String> {
    let aside = [6.0, 0.41, 3.0];
    let mut actor = actor_at("Stone", cuboid("#6B7280", [0.8; 3]), aside);
    let there = |at: [f32; 3]| K::GoTo {
        x: num(at[0].into()),
        y: num(at[1].into()),
        z: num(at[2].into()),
    };
    let set = |n: f64| K::SetVariable {
        name: "stone in the way".into(),
        value: num(n),
    };
    let lies = op(
        Op::Eq,
        vec![super::super::genres::var("stone in the way"), num(1.0)],
    );
    let toggle = key(
        0,
        "b",
        vec![K::IfElse {
            condition: lies,
            then_body: body(vec![there(aside), set(0.0)]),
            else_body: body(vec![there([2.7, 0.41, -0.7]), set(1.0)]),
        }],
    );
    actor.graph.strands = vec![Arc::new(toggle)];
    let id = scene.add_actor(actor);
    let heavy = RigidbodySpec {
        body_type: BodyType::Dynamic,
        mass: MassSource::Explicit { mass: 900.0 },
        ..RigidbodySpec::default()
    };
    scene.set_rigidbody(&id, heavy, library)?;
    let collider = super::super::ColliderSpec::from_look();
    scene.add_collider(&id, collider, library)?;
    Ok(())
}

pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    let (mut project, library) = begin(name, mode, "gatehouse", [0.0, 0.9, 8.0])?;
    super::super::genres::global(&mut project, "stone in the way", 0.0);
    super::super::genres::global(&mut project, "held", 0.0);
    if let Some(held) = project.globals.iter_mut().find(|v| v.name == "held") {
        held.value = crate::value::Evaluated::Text(String::new());
    }
    let scene = project.active_scene_mut();
    let library = &library;
    if let Some(ActorComponent::Camera { camera }) = (scene.actors.iter_mut())
        .find(|a| a.name == "Player")
        .and_then(|a| a.components.get_mut("Camera"))
    {
        (camera.distance, camera.pitch) = (6.5, 22.0);
    }

    for (what, color, lo, hi) in [
        ("Ground", "#5B7F5E", [-8.0, -1.0, -36.0], [8.0, 0.0, 12.0]),
        (
            "West wall",
            "#7C8592",
            [-8.3, 0.0, -36.0],
            [-8.0, 1.4, 12.0],
        ),
        ("East wall", "#7C8592", [8.0, 0.0, -36.0], [8.3, 1.4, 12.0]),
        (
            "Upper floor",
            "#B8BFC9",
            [-8.0, 0.0, -42.0],
            [8.0, UP, -35.25],
        ),
        ("Far ledge", "#C9B8A0", [-4.0, 0.0, -54.0], [4.0, UP, -49.0]),
        ("Lookout", "#A9C0B4", [0.0, 0.0, -77.0], [8.0, UP, -68.0]),
        (
            "Flagpole",
            "#F2C14E",
            [6.9, UP, -75.1],
            [7.1, UP + 3.0, -74.9],
        ),
        (
            "Flag",
            "#E2574C",
            [5.7, UP + 2.2, -75.03],
            [6.9, UP + 2.9, -74.97],
        ),
    ] {
        solid(scene, library, what, color, lo, hi)?;
    }
    let root = scene.add_actor(kits::root(
        MACHINE,
        Vec3::new(0.0, 0.0, 9.0),
        MachineSpec::default(),
    ));
    let mut works = Works {
        scene,
        library,
        root: root.clone(),
        machine: MachineSpec::default(),
    };
    let w = &mut works;
    w.wall("Gate", 0.0, 2.0, 2.5)?;
    w.wall("Door", -10.0, 1.4, 2.3)?;
    w.wall("Outer", -17.0, 2.0, 2.5)?;
    w.wall("Inner", -23.0, 2.0, 2.5)?;

    let yard = w.place("Yard", [0.0, 0.0, 6.0]);
    let store = w.place("Crate room", [0.0, 0.0, -5.0]);
    let hall = w.place("Hall", [0.0, 0.0, -13.5]);
    let lock = w.place("Between the gates", [0.0, 0.0, -20.0]);
    let power = w.place("Lift room", [0.0, 0.0, -28.0]);
    let upper = w.place("Upper floor", [0.0, UP, -38.7]);
    let ledge = w.place("Far ledge", [0.0, UP, -51.5]);
    let lookout = w.place("Lookout", [4.0, UP, -72.0]);

    // One lever, one gate.
    let sliding = |wide: f32, run: f32| Kit::Gate {
        wide,
        high: 2.5,
        run,
    };
    let behind = |z: f32| z - HALF - 0.11;
    let lever = w.control(Kit::Lever, "Gate lever", [2.3, 0.0, 1.7], &yard, 3.0)?;
    let gate = w.kit(sliding(2.3, 2.25), "Gate", [0.0, 0.0, behind(0.0)], 0.0)?;
    w.machine.wire((&lever, "on"), (&gate, "drive"));
    w.lamp("Gate lamp", [0.0, 3.4, 0.0], &gate, "at:open")?;
    // From the other side it can be opened again.
    let inside = w.control(Kit::Lever, "Inner lever", [2.3, 0.0, -2.6], &store, 3.0)?;
    let either = w.logic(
        "Either lever",
        LogicOp::Any,
        &[(&lever, "in"), (&inside, "in")],
    );
    w.machine
        .wires
        .retain(|wire| wire.to != End::new(&gate, "drive"));
    w.machine.wire((&either, "out"), (&gate, "drive"));
    w.way(&yard, &store, &[(&gate, "open")]);

    // Only the red crate holds the door open.
    let plate = w.kit(Kit::Plate { wide: 1.3 }, "Plate", [-3.2, 0.0, -6.5], 0.0)?;
    if let Some(Does::Plate(spec)) = w.does(&plate) {
        (spec.takes, spec.place) = ("Red crate".into(), store.clone());
    }
    let swing = Kit::Door {
        wide: 1.4,
        high: 2.3,
        open: 88.0,
    };
    let door = w.kit(swing, "Crate door", [0.0, 0.0, -10.0], 0.0)?;
    w.machine.wire((&plate, "on"), (&door, "drive"));
    w.lamp("Door lamp", [0.0, 3.4, -10.0], &door, "at:open")?;
    w.way(&store, &hall, &[(&door, "open")]);
    for (crate_, color, at) in [
        ("Red crate", "#D1495B", [3.6, 0.0, -4.2]),
        ("Blue crate", "#4C97FF", [4.8, 0.0, -6.4]),
    ] {
        let spot = Spot::new(Vec3::from(at), 0.0);
        let made = kits::add(w.scene, w.library, &w.root, Kit::Crate, crate_, spot)?;
        if let Some(actor) = w.scene.actor_mut(&made.actor) {
            actor.components.set_visual(cuboid(color, [kits::CRATE; 3]));
            actor.graph.strands = carried(crate_);
        }
        let id = w.machine.fresh_id(crate_);
        w.machine.cargo.push(Cargo {
            id,
            label: crate_.into(),
            actor: made.actor,
            place: store.clone(),
            counts_as: String::new(),
        });
    }

    // Two gates that are never open together. The buttons of one also send
    // the other shut, and it only opens once that one is.
    let (mut shut, mut asks) = (Vec::new(), Vec::new());
    for (name, z, outside, within) in [
        ("Outer", -17.0, &hall, &lock),
        ("Inner", -23.0, &lock, &power),
    ] {
        let label = |what: &str| format!("{name} {what}");
        let near = [2.0, 0.0, z + 1.5];
        let far = [-2.0, 0.0, z - 1.5];
        let a = w.control(Kit::Button, &label("button"), near, outside, 0.5)?;
        let b = w.control(Kit::Button, &label("button back"), far, within, 0.5)?;
        let any = w.logic(&label("buttons"), LogicOp::Any, &[(&a, "in"), (&b, "in")]);
        let stays = w.logic(&label("stays open"), LogicOp::Latch, &[(&any, "set")]);
        let gate = sliding(2.3, 2.25);
        let id = w.kit(gate, &label("gate"), [0.0, 0.0, behind(z)], 0.0)?;
        w.machine.wire((&stays, "out"), (&id, "drive"));
        w.lamp(&label("lamp"), [0.0, 3.4, z], &id, "at:open")?;
        w.way(outside, within, &[(&id, "open")]);
        shut.push(Term {
            not: true,
            ..Term::new(&id, "closed")
        });
        asks.push((any, stays));
    }
    w.machine.wire((&asks[0].0, "out"), (&asks[1].1, "reset"));
    w.machine.wire((&asks[1].0, "out"), (&asks[0].1, "reset"));
    w.machine.rules.push(Rule {
        id: "one_gate_at_a_time".into(),
        label: "One gate at a time".into(),
        never: shut,
    });

    // A pump fills a tank, and each ride up takes two from it.
    let tank = w.kit(Kit::Tank, "Tank", [-5.6, 0.0, -29.0], 0.0)?;
    let pump = w.control(Kit::Button, "Pump", [-4.0, 0.0, -28.0], &power, 2.5)?;
    if let Some(Does::Store(store)) = w.does(&tank) {
        store.capacity = 4;
    }
    let mains = w.part(
        "Mains",
        Does::Store(Store {
            endless: true,
            ..Store::default()
        }),
    );
    let pipe = w.part("Pipe", Does::Flow(Flow::default()));
    w.machine.wire((&pump, "on"), (&pipe, "run"));
    w.machine.wire((&mains, "take"), (&pipe, "from"));
    w.machine.wire((&pipe, "to"), (&tank, "fill"));
    let rise = UP - 0.2;
    let lift = Kit::Lift {
        wide: 2.4,
        deep: 2.4,
        rise,
    };
    let lift = w.kit(lift, "Lift", [0.0, 0.0, -34.0], 180.0)?;
    w.machine.wire((&tank, "take"), (&lift, "power"));
    if let Some(Does::Mover(mover)) = w.does(&lift) {
        mover.cost = Cost {
            amount: 2,
            to: vec!["up".into()],
        };
    }
    let on_lift = w.deck("Lift floor", &lift);
    let mut calls = Vec::new();
    for (label, at, place) in [
        ("Call down", [2.2, 0.0, -31.6], &power),
        ("Call up", [2.2, UP, -36.4], &upper),
        ("Ride down", [0.9, 0.2, -34.5], &on_lift),
        ("Ride up", [0.9, 0.2, -33.5], &on_lift),
    ] {
        calls.push(w.control(Kit::Button, label, at, place, 0.5)?);
    }
    let floor = (w.machine.part(&lift)).map_or(String::new(), |p| p.actor.clone());
    for name in ["Ride down", "Ride down cap", "Ride up", "Ride up cap"] {
        if let Some(button) = w.scene.actors.iter_mut().find(|a| a.name == name) {
            button.components.set_parent(&floor);
        }
    }
    let down = w.logic(
        "Down",
        LogicOp::Any,
        &[(&calls[0], "in"), (&calls[2], "in")],
    );
    let up = w.logic("Up", LogicOp::Any, &[(&calls[1], "in"), (&calls[3], "in")]);
    let where_to = w.logic("Where the lift goes", LogicOp::Latch, &[]);
    w.machine.wire((&up, "out"), (&where_to, "set"));
    w.machine.wire((&down, "out"), (&where_to, "reset"));
    w.machine.wire((&where_to, "out"), (&lift, "drive"));
    w.way(&power, &on_lift, &[(&lift, "down")]);
    w.way(&on_lift, &upper, &[(&lift, "up")]);

    // The winch turns the bridge, half as far as it turns itself.
    let winch = Kit::Turntable {
        long: 1.3,
        wide: 0.5,
        open: 180.0,
    };
    let winch = w.kit(winch, "Winch", [3.4, UP + 0.5, -40.6], 0.0)?;
    if let Some(Does::Mover(mover)) = w.does(&winch) {
        (mover.speed, mover.pickup) = (70.0, 120.0);
    }
    let bridge = Kit::Turntable {
        long: 6.7,
        wide: 1.8,
        open: 90.0,
    };
    let bridge = w.kit(bridge, "Bridge", [0.0, UP, -45.5], 0.0)?;
    w.machine.wire((&winch, "shaft"), (&bridge, "follow"));
    if let Some(wire) = w.machine.wires.last_mut() {
        wire.ratio = 0.5;
    }
    let near = w.control(Kit::Lever, "Winch lever", [2.2, UP, -40.4], &upper, 3.0)?;
    let far = w.control(Kit::Lever, "Far winch lever", [2.2, UP, -50.6], &ledge, 3.0)?;
    let turn = w.logic(
        "Either winch lever",
        LogicOp::Any,
        &[(&near, "in"), (&far, "in")],
    );
    w.machine.wire((&turn, "out"), (&winch, "drive"));
    w.way(&upper, &ledge, &[(&bridge, "across")]);

    // The cart comes and goes by itself and waits a while at each end.
    let rails = track();
    let long = compile(&rails.source, &Inputs::default())
        .map_err(|e| format!("Cart track: {e}"))?
        .track
        .length() as f32;
    let mut actor = Actor::new("Cart track", cuboid("#7C8592", [1.0; 3]));
    actor.components.remove("Look");
    actor.components.remove("Body");
    actor.components.insert(ActorComponent::Corridor {
        corridor: Box::new(rails),
    });
    let rails = w.scene.add_actor(actor);
    let mut cart = actor_at(
        "Cart",
        cuboid("#3D8D7A", [2.0, 0.2, 2.3]),
        [0.0, UP - 0.1, -55.35],
    );
    cart.components.insert(ActorComponent::MovingDeck {
        moving_deck: MovingDeckSpec {
            riders: 2,
            seconds: 6.0,
        },
    });
    let cart =
        super::super::genres::place(w.scene, w.library, cart, Some(BodyType::Kinematic), false)?;
    for (name, at) in [
        ("Cart near stop", [0.0, UP + 0.02, -53.4]),
        ("Cart far stop", [4.0, UP + 0.02, -68.6]),
    ] {
        let mut stop = actor_at(name, cuboid("#F2C14E", [0.5, 0.02, 0.5]), at);
        stop.components.insert(ActorComponent::DeckStop {
            deck_stop: DeckStopSpec {
                deck: "Cart".into(),
                closed: false,
            },
        });
        w.scene.add_actor(stop);
    }
    let ends = [("near", 1.25), ("far", long - 1.25)];
    let runs = Mover {
        drive: Drive::Rail {
            corridor: rails,
            up: 0.12,
        },
        stops: ends.map(|(id, at)| Stop { id: id.into(), at }).to_vec(),
        start: "near".into(),
        speed: 2.5,
        pickup: 2.0,
        ..Mover::default()
    };
    let id = w.machine.fresh_id("Cart");
    let part = Part::new(&id, "Cart", &cart, Does::Mover(Box::new(runs)));
    w.machine.parts.push(part);
    for (at, to) in [("near", "far"), ("far", "near")] {
        let wait = Logic {
            op: LogicOp::Delay,
            seconds: 5.0,
        };
        let wait = w.part(&format!("Wait at the {at} end"), Does::Logic(wait));
        w.machine.wire((&id, &format!("at:{at}")), (&wait, "in"));
        w.machine.wire((&wait, "out"), (&id, &format!("go:{to}")));
    }
    let on_cart = w.deck("Cart floor", &id);
    w.way(&ledge, &on_cart, &[(&id, "near")]);
    w.way(&on_cart, &lookout, &[(&id, "far")]);

    let machine = &mut w.machine;
    machine.saves = true;
    machine.start = yard;
    machine.goal = vec![Term::new(&lookout, "here")];
    machine.wants = vec![
        Want::NeverStuck,
        Want::Needs { part: plate },
        Want::Before {
            first: Term::new(&outer(machine), "open"),
            then: Term::new(&lookout, "here"),
        },
    ];
    machine.normalize();
    let Works { scene, machine, .. } = works;
    if let Some(slot) = (scene.actor_mut(&root)).and_then(|a| a.components.machine_mut()) {
        *slot = machine;
    }
    stone(scene, library)?;

    if let Some(player) = scene.actors.iter_mut().find(|a| a.name == "Player") {
        let mut told = vec![K::WhenStarted];
        told.extend(label("hint", UiAnchor::TopLeft, 16.0, 16.0, 380.0, 118.0));
        told.extend(label(
            "board",
            UiAnchor::TopRight,
            -16.0,
            16.0,
            330.0,
            172.0,
        ));
        told.extend(label("prompt", UiAnchor::Bottom, 0.0, -40.0, 340.0, 44.0));
        let lines = "Gatehouse\nReach the flag. E works what is near, F lifts and drops a crate.\nB puts a stone in the way of the first gate, or takes it away.";
        told.push(write("hint", Value::text(lines)));
        let state = |part: &str| read("part_state", &[part, MACHINE]);
        let line = |title: &str, part: &str| {
            let mut words = vec![Value::text(format!("{title}: ")), state(part)];
            words.push(Value::text("\n"));
            words
        };
        let mut board = Vec::new();
        for (title, part) in [
            ("Gate", "Gate"),
            ("Crate door", "Crate door"),
            ("Outer gate", "Outer gate"),
            ("Inner gate", "Inner gate"),
            ("Charge", "Tank"),
            ("Lift", "Lift"),
            ("Bridge", "Bridge"),
            ("Cart", "Cart"),
        ] {
            board.extend(line(title, part));
        }
        board.push(read("part_why", &["Gate", MACHINE]));
        let prompt = read("control_in_reach", &[]);
        told.push(K::Forever {
            body: body(vec![
                write("board", join(board)),
                K::IfElse {
                    condition: op(Op::Eq, vec![prompt.clone(), Value::text("")]),
                    then_body: body(vec![write("prompt", Value::text("Nothing to work here"))]),
                    else_body: body(vec![write(
                        "prompt",
                        join(vec![Value::text("E: "), prompt]),
                    )]),
                },
                K::Wait { duration: num(0.1) },
            ]),
        });
        player.graph.strands.push(Arc::new(strand(0, told)));
        let work = key(760, "e", vec![act("use_control", Vec::new())]);
        player.graph.strands.push(Arc::new(work));
    }
    Ok(finish(project, library.clone()))
}

/// The first gate of the pair, by id.
fn outer(machine: &MachineSpec) -> String {
    let part = machine.parts.iter().find(|p| p.label == "Outer gate");
    part.map_or(String::new(), |p| p.id.clone())
}
