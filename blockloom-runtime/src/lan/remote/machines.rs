//! A guest at a machine: its keys reach the host's blocks, the host's
//! machine answers, and the guest sees the gate move and runs no machine.
use super::oracle::{course, paired_with};
use crate::engine::Engine;
use crate::machines::Machines;
use bevy::prelude::*;
use blockloom_core::blocks::{Instruction, InstructionKind, Strand};
use blockloom_core::input::{ActionSense, InputAction, InputBinding};
use blockloom_core::machine::kits::{self, Kit, Spot};
use blockloom_core::machine::spec::{Does, MachineSpec};
use blockloom_core::physics::PhysicsSettings;
use blockloom_core::scene::Mode;
use blockloom_core::sense::{self, Sensors};
use std::sync::Arc;

#[test]
fn a_guest_works_a_lever_on_the_host_and_only_where_it_may() {
    let (mut project, runner) = course(Mode::ThreeD, 1);
    let mut key = InputAction::new("Use", vec![InputBinding::key("e")]);
    project.settings.input.actions.push(key.clone());
    (key.name, key.player) = ("Use P2".into(), 1);
    key.bindings.clear();
    if !project
        .settings
        .input
        .actions
        .iter()
        .any(|a| a.name == key.name)
    {
        project.settings.input.actions.push(key);
    }
    let library = PhysicsSettings::default().materials;
    let scene = project.active_scene_mut();
    let root = scene.add_actor(kits::root("Way", [0.0; 3].into(), MachineSpec::default()));
    let mut machine = MachineSpec::default();
    let mut add = |kit, label: &str, at| {
        let spot = Spot { at, turn: 0.0 };
        let made = kits::add(scene, &library, &root, kit, label, spot).unwrap();
        kits::join(&mut machine, label, &made).unwrap()
    };
    let lever = add(Kit::Lever, "Lever", [-1.5, 0.0, 0.0]);
    let gate = add(
        Kit::Gate {
            wide: 1.0,
            high: 2.0,
            run: -1.5,
        },
        "Gate",
        [-4.0, 0.0, 0.0],
    );
    machine.wire((&lever, "on"), (&gate, "drive"));
    let gate_actor = machine.part(&gate).unwrap().actor.clone();
    let strand = Strand::with_instructions(
        0,
        0,
        vec![
            Instruction::new(InstructionKind::WhenActionPressed {
                action: "Use P2".into(),
            }),
            Instruction::new(InstructionKind::Verb {
                verb: "use_control".into(),
                args: Vec::new(),
            }),
        ],
    );
    scene.actor_mut(&runner).unwrap().graph.strands = vec![Arc::new(strand)];
    *scene
        .actor_mut(&root)
        .unwrap()
        .components
        .machine_mut()
        .unwrap() = machine.clone();

    // First one only the host's own player may work, then one for anyone.
    for (who, opens) in [("Host", false), ("", true)] {
        let mut project = project.clone();
        let mut mine = machine.clone();
        if let Does::Control(control) = &mut mine.part_mut(&lever).unwrap().does {
            control.who = who.into();
        }
        let scene = project.active_scene_mut();
        *scene
            .actor_mut(&root)
            .unwrap()
            .components
            .machine_mut()
            .unwrap() = mine;
        let (mut authority, mut host, mut guest, mut pace) = paired_with(project);
        let mut turn = |host: &mut App, guest: &mut App, held: bool| {
            pace();
            let mut sensors = Sensors::default();
            if held {
                sensors.actions.insert(
                    "Use".into(),
                    ActionSense {
                        held,
                        value: 1.0,
                        ..Default::default()
                    },
                );
            }
            sense::publish(sensors);
            guest.update();
            authority.scope(|| host.update());
        };
        let x = |app: &App| {
            let entity = app.world().non_send::<Engine>().entities[&gate_actor];
            app.world().get::<Transform>(entity).unwrap().translation.x
        };
        for tick in 0..260 {
            turn(&mut host, &mut guest, (60..70).contains(&tick));
        }
        let word = {
            let (plan, run) = host.world().resource::<Machines>().run(&root).unwrap();
            run.word(plan, plan.part(&gate).unwrap())
        };
        assert_eq!(word, if opens { "open" } else { "closed" });
        let there = if opens { -5.5 } else { -4.0 };
        assert!((x(&host) - there).abs() < 0.06, "host {}", x(&host));
        assert!((x(&guest) - there).abs() < 0.1, "guest {}", x(&guest));
        assert!(guest.world().resource::<Machines>().run(&root).is_none());
    }
}
