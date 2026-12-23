use super::*;

include!("reactive_simulation.rs");

#[path = "../fixtures/reactive_scene.rs"]
mod reactive_scene;

fn replay_vm(project: &Project, scenario: Scenario) -> Vec<String> {
    blockloom_core::init();
    let mut sim = Simulation::new(scenario);
    let mut vm = Vm::new();
    vm.load(project);
    vm.fire(Event::Started);
    vm.fire(Event::Click {
        actor: "watcher".into(),
    });
    let mut trace = Vec::new();
    for _ in 0..FRAMES {
        blockloom_core::sense::publish(Sensors {
            time: sim.time,
            wall_time: sim.wall(),
            paused: sim.paused,
            actors: [
                (
                    ACTOR.into(),
                    ActorSense {
                        name: "Player".into(),
                        position: sim.position,
                        ..Default::default()
                    },
                ),
                (
                    "beacon".into(),
                    ActorSense {
                        name: "Beacon".into(),
                        position: sim.beacon(),
                        ..Default::default()
                    },
                ),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        });
        if let Some(element) = sim.click() {
            vm.fire(Event::UiClicked { id: element.into() });
        }
        let mut effects = Vec::new();
        vm.tick_at(sim.time, sim.wall(), &mut effects);
        for effect in effects {
            let event = match effect {
                Effect::SetVelocity { actor, velocity } => {
                    assert_eq!(actor, ACTOR);
                    sim.velocity = velocity;
                    format!("velocity {velocity:?}")
                }
                Effect::Say { actor, text } => format!("{actor} {text}"),
                Effect::SetPaused { paused } => {
                    sim.paused = paused;
                    format!("paused {paused}")
                }
                Effect::Stopped => "stopped".to_string(),
                _ => panic!("unexpected effect {effect:?}"),
            };
            trace.push(sim.trace(event));
        }
        assert_eq!(sim.paused, vm.is_paused());
        sim.advance();
    }
    assert!(!vm.is_running());
    trace.push(sim.trace(format!("position {:?}", sim.position)));
    trace
}

#[test]
fn reactive_lifecycle_uses_world_state_and_host_effects() {
    let project = reactive_scene::project();
    assert_eq!(FRAME, reactive_scene::STEP_SECONDS);
    let interpreted: Vec<_> = SCENARIOS
        .into_iter()
        .flat_map(|scenario| replay_vm(&project, scenario))
        .collect();
    if toolchain() {
        let source = blockloom_core::codegen::compile(&project).expect("the replay compiles");
        let native = format!(
            "{source}\n{}\n{}",
            include_str!("reactive_simulation.rs"),
            include_str!("reactive_native.rs")
        );
        let compiled = run_native_program(&native, "reactive-lifecycle");
        assert_eq!(compiled, interpreted);
    }
    assert_eq!(
        interpreted.join("\n"),
        include_str!("reactive_trace.txt").trim_end()
    );
}

#[test]
fn reactive_nonrecursive_budget_boundary_preserves_order_but_changes_tick() {
    // Eight call levels triple the work, without a loop or a large canvas.
    let mut blocks = vec![block(
        "leaf",
        &[],
        vec![K::SetVariable {
            name: "work".into(),
            value: number(1.0),
        }],
    )];
    let mut callee = "leaf";
    for id in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        blocks.push(block(id, &[], vec![calling(callee, vec![]); 3]));
        callee = id;
    }
    let globals = [("work", Evaluated::Number(0.0))];
    let project = project_with_blocks(
        vec![vec![say("before"), calling(callee, vec![]), say("after")]],
        blocks,
        &globals,
    );
    assert_eq!(by_vm(&project), ["0 a1|Say before", "2 a1|Say after"]);
    if toolchain() {
        assert_eq!(
            by_compiler(&project, &globals, "reactive-budget"),
            ["0 a1|Say before", "0 a1|Say after"]
        );
    }
}
