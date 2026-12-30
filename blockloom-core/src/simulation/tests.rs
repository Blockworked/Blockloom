use super::*;
use blockloom_plugin_api::compute::BindingKind;
use serde_json::json;

fn node(id: u32, op: Op, inputs: &[u32]) -> Node {
    Node {
        id,
        op,
        inputs: inputs.to_vec(),
        position: [0; 2],
    }
}

fn graph(nodes: Vec<Node>) -> Graph {
    Graph {
        output: nodes.last().unwrap().id,
        nodes,
        version: VERSION,
        gpu: true,
        fallback: Fallback::Cpu,
    }
}

fn ink(width: u32, height: u32) -> Init {
    Init::Ink {
        width,
        height,
        seed: 17,
    }
}

#[test]
fn simulation_schema_is_closed_and_bounded() {
    let recipe = Graph::preset(Preset::Fireflies);
    let valid = serde_json::to_value(&recipe).unwrap();
    assert_eq!(
        serde_json::from_value::<Graph>(valid.clone()).unwrap(),
        recipe
    );
    let mut wrong = valid.clone();
    wrong["authority"] = json!("game");
    assert!(serde_json::from_value::<Graph>(wrong).is_err());
    let mut wrong = valid.clone();
    wrong["nodes"][0]["op"]["shader"] = json!("source");
    assert!(serde_json::from_value::<Graph>(wrong).is_err());
    let mut wrong = valid.clone();
    wrong["nodes"][0]["op"]
        .as_object_mut()
        .unwrap()
        .remove("init");
    assert!(serde_json::from_value::<Graph>(wrong).is_err());
    let mut wrong = valid.clone();
    wrong["nodes"][1]["inputs"] = json!([1, 2, 3]);
    assert!(serde_json::from_value::<Graph>(wrong).is_err());
    let mut wrong = valid.clone();
    wrong["nodes"] = json!(vec![&recipe.nodes[0]; MAX_NODES + 1]);
    assert!(serde_json::from_value::<Graph>(wrong).is_err());
}

#[test]
fn presets_compile_to_disjoint_ordered_passes_with_reflected_layout() {
    for preset in [Preset::Ink, Preset::Fireflies, Preset::Islands] {
        let plan = Graph::preset(preset).compile().unwrap();
        let mut ready = vec![false; plan.resources.len()];
        for (slot, data) in plan.uploads(&plan.initial()).unwrap() {
            assert_eq!(plan.resources[slot].words() as usize, data.len());
            assert!(!ready[slot]);
            ready[slot] = true;
        }
        let mut names = std::collections::BTreeSet::new();
        for stage in &plan.stages {
            assert!(!ready[stage.output]);
            assert!(stage.inputs.iter().all(|&slot| ready[slot]));
            ready[stage.output] = true;
            let schema = &stage.kernel.schema;
            assert_eq!(stage.kernel.plugin, "simulation");
            assert!(names.insert(&schema.name));
            assert_eq!(schema.bindings.len(), stage.inputs.len() + 1);
            assert_eq!(plan.resource_ids[stage.output], stage.node);
            let info = blockloom_plugin_gpu::check_kernel(schema, &stage.kernel.source).unwrap();
            for (i, binding) in schema.bindings.iter().enumerate() {
                assert_eq!(binding.binding as usize, i);
                assert_eq!(
                    binding.kind,
                    if i < stage.inputs.len() {
                        BindingKind::Read
                    } else {
                        BindingKind::ReadWrite
                    }
                );
                assert_eq!(
                    info.min_sizes[&binding.binding],
                    u64::from(plan.resources[stage.output].words()) * 4
                );
            }
        }
        assert!(ready.iter().all(|&yes| yes));
        assert_eq!(plan.readbacks[0], plan.output);
        let start = plan.initial();
        let frame = plan.reference(&start).unwrap();
        assert_eq!(frame.output.len(), plan.shape.words() as usize);
        assert_eq!(
            plan.accept(&start, std::slice::from_ref(&frame.output))
                .unwrap(),
            frame
        );
        let next = plan.reference(&frame.next).unwrap();
        assert_eq!(frame.output != next.output, plan.has_delay());
    }
}

#[test]
fn revision_includes_semantics_and_policy_but_ignores_canvas_layout() {
    let mut source = Graph::preset(Preset::Ink);
    let original = source.compile().unwrap();
    source.nodes[0].position[0] += 9;
    source.nodes.reverse();
    let moved = source.compile().unwrap();
    assert_eq!(original.revision, moved.revision);
    assert_eq!(original.resource_ids, moved.resource_ids);
    source.gpu = false;
    let disabled = source.compile().unwrap();
    assert_ne!(original.revision, disabled.revision);
    assert!(disabled.reference(&original.initial()).is_err());
    source.gpu = true;
    source.nodes[1].op = Op::Diffuse { divisor: 9 };
    let edited = source.compile().unwrap();
    assert_ne!(original.revision, edited.revision);
    assert!(edited.uploads(&original.initial()).is_err());
}

#[test]
fn malformed_edges_and_equal_size_incompatible_buffers_fail() {
    let diffuse = Op::Diffuse { divisor: 4 };
    let seed = Op::Seed { init: ink(2, 3) };
    let delay = Op::Delay { init: ink(3, 2) };
    let particles = Op::Seed {
        init: Init::Particles { count: 6, seed: 8 },
    };
    for (nodes, message) in [
        (
            vec![node(1, diffuse, &[2]), node(2, diffuse, &[1])],
            "Cycle",
        ),
        (
            vec![node(1, seed, &[]), node(1, diffuse, &[1])],
            "Invalid node ID",
        ),
        (vec![node(1, diffuse, &[0])], "missing node"),
        (vec![node(1, diffuse, &[])], "connect exactly"),
        (
            vec![
                node(1, seed, &[]),
                node(2, diffuse, &[1]),
                node(3, seed, &[]),
            ],
            "unused",
        ),
        (
            vec![node(1, particles, &[]), node(2, diffuse, &[1])],
            "connect a grid",
        ),
        (
            vec![
                node(1, seed, &[]),
                node(2, delay, &[1]),
                node(3, diffuse, &[2]),
            ],
            "initial type",
        ),
        (
            vec![
                node(1, seed, &[]),
                node(2, Op::Seed { init: ink(3, 2) }, &[]),
                node(3, Op::Blend { weight: 50 }, &[1, 2]),
            ],
            "matching width",
        ),
    ] {
        let error = graph(nodes).compile().unwrap_err();
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn invalid_shapes_parameters_and_whole_graph_overruns_fail_before_codegen() {
    for op in [
        Op::Seed { init: ink(0, 4) },
        Op::Seed {
            init: Init::Particles {
                count: 65_537,
                seed: 0,
            },
        },
        Op::Terrain {
            width: u32::MAX,
            height: u32::MAX,
            seed: 0,
        },
        Op::Diffuse { divisor: 3 },
        Op::Drift {
            dx: i32::MIN,
            dy: 0,
        },
        Op::Flow {
            dx: 0,
            dy: i32::MIN,
        },
        Op::Blend { weight: 101 },
        Op::Terrace { levels: 1 },
    ] {
        let bad = graph(vec![node(1, op, &vec![1; op.arity()])]);
        assert!(bad.validate().unwrap_err().contains(op.label()));
    }
    let terrain = Op::Terrain {
        width: 256,
        height: 256,
        seed: 1,
    };
    let mut chain = vec![node(1, terrain, &[])];
    for id in 2..=17 {
        chain.push(node(id, Op::Terrace { levels: 16 }, &[id - 1]));
    }
    assert!(graph(chain).validate().unwrap_err().contains("storage"));
    let nodes = vec![
        node(1, terrain, &[]),
        node(2, terrain, &[]),
        node(3, Op::Blend { weight: 50 }, &[1, 2]),
    ];
    assert!(graph(nodes).validate().unwrap_err().contains("step budget"));
    let mut nodes = vec![node(
        1,
        Op::Terrain {
            width: 3,
            height: 3,
            seed: 1,
        },
        &[],
    )];
    for id in 2..=5 {
        nodes.push(node(id, Op::Delay { init: ink(3, 3) }, &[id - 1]));
    }
    assert!(
        graph(nodes)
            .validate()
            .unwrap_err()
            .contains("distinct buffers")
    );
}

#[test]
fn multiple_delays_advance_together_and_hidden_history_must_also_match() {
    let delay = Op::Delay { init: ink(3, 2) };
    let recipe = graph(vec![
        node(1, delay, &[3]),
        node(2, delay, &[4]),
        node(3, Op::Flow { dx: 1, dy: 0 }, &[2]),
        node(4, Op::Flow { dx: 0, dy: -1 }, &[1]),
        node(5, Op::Blend { weight: 25 }, &[1, 2]),
    ]);
    let plan = recipe.compile().unwrap();
    let mut state = plan.initial();
    state.history = vec![vec![4, 8, 12, 16, 20, 24], vec![0, 4, 8, 12, 16, 20]];
    let mut reads = vec![
        vec![3, 7, 11, 15, 19, 23],
        vec![8, 0, 4, 20, 12, 16],
        vec![16, 20, 24, 4, 8, 12],
    ];
    let frame = plan.accept(&state, &reads).unwrap();
    assert_eq!(frame.next.tick(), 1);
    assert_eq!(frame.next.history, reads[1..]);
    assert!(plan.accept(&frame.next, &reads).is_err());
    assert!(plan.accept(&state, &reads[..2]).is_err());
    reads[1].swap(0, 1);
    assert!(plan.accept(&state, &reads).unwrap_err().contains("Node 3"));
    reads[1].pop();
    assert!(plan.accept(&state, &reads).is_err());
    assert_eq!(plan.reference(&state).unwrap(), frame);
}

#[test]
fn sealed_diffusion_matches_every_two_by_two_gather_over_0_to_8() {
    let plan = graph(vec![
        node(1, Op::Delay { init: ink(2, 2) }, &[2]),
        node(2, Op::Diffuse { divisor: 4 }, &[1]),
    ])
    .compile()
    .unwrap();
    let mut state = plan.initial();
    for mut code in 0..9u32.pow(4) {
        let old = [(); 4].map(|_| {
            let cell = code % 9;
            code /= 9;
            cell
        });
        let expected = [0, 1, 2, 3].map(|i| {
            let n = old[i] as i32;
            (n + (old[i ^ 1] as i32 - n) / 4 + (old[i ^ 2] as i32 - n) / 4) as u32
        });
        state.history[0].copy_from_slice(&old);
        let actual = plan.reference(&state).unwrap().output;
        assert_eq!(actual, expected);
        assert_eq!(actual.iter().sum::<u32>(), old.iter().sum::<u32>());
    }
}

#[test]
fn the_full_grid_is_exchanged_between_substeps_including_initially_empty_cells() {
    let plan = graph(vec![
        node(1, Op::Delay { init: ink(5, 1) }, &[3]),
        node(2, Op::Diffuse { divisor: 4 }, &[1]),
        node(3, Op::Diffuse { divisor: 4 }, &[2]),
    ])
    .compile()
    .unwrap();
    let mut state = plan.initial();
    state.history[0] = vec![0, 0, 65535, 0, 0];
    let frame = plan.reference(&state).unwrap();
    // First step [0, 16383, 32769, 16383, 0], then 4095 and 4096 cross each side.
    assert_eq!(frame.output, [4095, 16384, 24577, 16384, 4095]);
    assert_eq!(plan.budget.storage_bytes, 96);
    assert_eq!(plan.budget.upload_bytes, 20);
    assert_eq!(plan.budget.readback_bytes, 20);
    assert_eq!(plan.budget.invocations, 128);
}

#[test]
fn negative_drift_wraps_each_axis_separately_and_respects_odd_lengths() {
    let plan = graph(vec![
        node(
            1,
            Op::Delay {
                init: Init::Particles {
                    count: 5,
                    seed: u32::MAX,
                },
            },
            &[2],
        ),
        node(
            2,
            Op::Drift {
                dx: -32768,
                dy: 32767,
            },
            &[1],
        ),
    ])
    .compile()
    .unwrap();
    let mut state = plan.initial();
    for expected in [
        [1265201226, 2594207322, 3615428569, 3249927628, 1356807256],
        [1265182282, 933162074, 2021473753, 246726348, 98434392],
        [3748125770, 1855814746, 997927641, 3383946700, 2463884888],
    ] {
        let frame = plan.reference(&state).unwrap();
        assert_eq!(frame.output, expected);
        state = frame.next;
    }
    for count in [1, 63, 64, 65, 65_536] {
        let plan = graph(vec![
            node(
                1,
                Op::Seed {
                    init: Init::Particles { count, seed: 12 },
                },
                &[],
            ),
            node(2, Op::Drift { dx: 0, dy: 0 }, &[1]),
        ])
        .compile()
        .unwrap();
        let start = plan.initial();
        assert_eq!(plan.stages[0].groups[0], count.div_ceil(64));
        assert_eq!(
            plan.reference(&start).unwrap().output,
            plan.uploads(&start).unwrap()[0].1
        );
    }
}

#[test]
fn terrain_samples_the_center_of_each_cell_and_keeps_the_full_seed() {
    let terrain = Op::Terrain {
        width: 5,
        height: 3,
        seed: u32::MAX,
    };
    let plan = graph(vec![node(u32::MAX, terrain, &[])]).compile().unwrap();
    let frame = plan.reference(&plan.initial()).unwrap();
    assert_eq!(
        frame.output,
        [
            5958, 7130, 26459, 2621, 1642, 13494, 20125, 56155, 28290, 19554, 0, 6833, 22472,
            30225, 249,
        ]
    );
    assert_eq!(plan.color(frame.output[7]), [125, 141, 142, 255]);
}
