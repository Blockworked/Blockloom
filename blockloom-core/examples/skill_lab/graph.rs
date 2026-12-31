//! Lower the finite selector and the two independent routines to ordinary blocks.
use crate::model::*;
use blockloom_core::{
    ai::jobs::JobSpotSpec,
    blocks::{Body, Instruction, InstructionKind as K, Strand, VariableDef},
    components::ActorComponent,
    project::{Actor, Project},
    scene::{BodyKind, Mode, Physics, Visual},
    value::{Evaluated, Op, Value as V},
    verbs::OPERATOR,
};

fn text(s: &str) -> V {
    V::text(s)
}
fn n(t: u16) -> V {
    V::number(t as f64)
}
fn var(s: &str) -> V {
    V::Var { name: s.into() }
}
fn set(s: &str, value: V) -> K {
    K::SetVariable {
        name: s.into(),
        value,
    }
}
fn verb(s: &str, args: Vec<V>) -> K {
    K::Verb {
        verb: s.into(),
        args,
    }
}
fn read(s: &str, args: Vec<V>) -> V {
    V::op(Op::from_name(OPERATOR), [vec![text(s)], args].concat())
}
fn claim() -> V {
    read("my_claim", vec![])
}
fn eq(a: V, b: V) -> V {
    V::op(Op::Eq, vec![a, b])
}
fn is(s: &str, t: &str) -> V {
    eq(var(s), text(t))
}
fn not(v: V) -> V {
    V::op(Op::Not, vec![v])
}
fn all(v: Vec<V>) -> V {
    v.into_iter()
        .reduce(|a, b| V::op(Op::And, vec![a, b]))
        .unwrap()
}
fn clock() -> V {
    V::op(Op::from_name("Timer"), vec![])
}
fn seconds(t: u16) -> V {
    V::number(t as f64 / 60.)
}
fn tick() -> V {
    V::op(Op::Round, vec![V::op(Op::Mul, vec![clock(), n(60)])])
}
fn before(t: u16) -> V {
    V::op(Op::Lt, vec![tick(), n(t)])
}
fn body(v: Vec<K>) -> Body {
    v.into_iter().map(Instruction::new).collect()
}
fn when(condition: V, v: Vec<K>) -> K {
    K::If {
        condition,
        body: body(v),
    }
}
fn strand(a: &mut Actor, x: i32, v: Vec<K>) {
    a.graph.push_strand(Strand::with_instructions(
        x,
        0,
        v.into_iter().map(Instruction::new).collect::<Vec<_>>(),
    ));
}
fn global(p: &mut Project, s: &str, v: &str) {
    p.globals.push(VariableDef {
        name: s.into(),
        value: Evaluated::Text(v.into()),
    });
}
fn disk(id: &str, name: &str, x: f32, y: f32, radius: f32, color: &str) -> Actor {
    let mut a = Actor::new(
        name,
        Visual::Circle {
            radius,
            color: color.into(),
        },
    );
    a.id = id.into();
    a.components.placement_mut().position = [x, y, 0.];
    a
}
fn rect(id: &str, [x, y, w, h]: [i16; 4], trigger: bool) -> Actor {
    let mut a = Actor::new(
        id,
        Visual::Rect {
            size: [w as f32, h as f32],
            color: if trigger { "#223D3A" } else { "#826D54" }.into(),
        },
    );
    a.id = id.into();
    a.components.placement_mut().position = [x as f32, y as f32, 0.];
    a.components.set_physics(Physics {
        body: BodyKind::Static,
        trigger,
        ..Default::default()
    });
    a
}
fn owns() -> V {
    all(vec![not(is("ticket", "")), eq(claim(), var("ticket"))])
}
fn approach(id: &str, speed: u16, limit: u16) -> K {
    verb(
        "approach",
        vec![
            text(id),
            n(speed),
            n(18),
            V::op(Op::Sub, vec![seconds(limit), clock()]),
        ],
    )
}

fn routine(w: &Workshop, c: &Case, r: &Routine, id: &str, first: bool) -> Vec<K> {
    let limit = w.budget.min(c.family.window);
    let mut walk = vec![];
    if let Some(open) = r.switch_at {
        let button = format!("{id}-switch");
        walk.push(approach(&button, r.speed, limit));
        walk.push(set("trigger", read("approach_result", vec![])));
        walk.push(when(
            read("arrived_at", vec![text(&button)]),
            vec![
                K::WaitUntil {
                    condition: not(before(open.min(limit))),
                },
                when(
                    before(limit.min(open + 45)),
                    vec![set("switch", text(id)), set("pressed", tick())],
                ),
            ],
        ));
    } else {
        walk.push(set("switch", text(id)))
    }
    walk.push(when(
        all(vec![is("switch", id), before(limit)]),
        vec![
            approach(id, r.speed, limit),
            set("arrival", read("approach_result", vec![])),
            set("walk end", tick()),
        ],
    ));
    // Deliberate disturbances are only compiled into disposable worlds.
    match c.fault {
        Fault::Stale => {
            walk.push(verb("release_job", vec![text("myself")]));
            walk.push(verb("claim_job", vec![text(&r.job), n(0), n(0)]));
        }
        Fault::Interrupt => walk.push(set("custody", text("withdrawn"))),
        Fault::Retry if first => {
            walk = vec![set("switch", text("cancelled"))];
        }
        _ => {}
    }
    let admissible = all(vec![
        owns(),
        is("switch", id),
        is("arrival", "arrived"),
        read("arrived_at", vec![text(id)]),
        is("cargo", &w.parcel),
        is("custody", "helper"),
        is("recipient", id),
        before(limit - 2),
    ]);
    walk.push(when(
        admissible,
        vec![
            set("presented", var("ticket")),
            verb("finish_job", vec![var("ticket")]),
            when(
                read("job_finished", vec![]),
                vec![set("board", text("accepted"))],
            ),
        ],
    ));

    vec![
        verb("claim_job", vec![text(&r.job), n(0), n(0)]),
        set("ticket", claim()),
        when(
            all(vec![
                owns(),
                eq(read("job_spot", vec![text("myself")]), text(id)),
                before(limit),
            ]),
            walk,
        ),
        when(owns(), vec![verb("release_job", vec![text("myself")])]),
    ]
}

fn bit(i: usize, b: usize) -> &'static str {
    if i & b == 0 { "low" } else { "high" }
}

pub fn build(w: &Workshop, c: &Case, p: Policy) -> Project {
    let f = &c.family;
    let mut doc = Project::starter(format!("{} workshop v1", w.helper), Mode::TwoD);
    doc.actors = vec![rect("floor", [0, 0, 720, 420], true)];
    doc.world.gravity = [0.; 3];
    doc.world.fixed_rate = 60.;
    doc.world.navigation.agent_radius = f.radius as f32 + 1.;
    for (i, &wall) in f.walls.iter().enumerate() {
        doc.actors.push(rect(&format!("wall{i}"), wall, false));
    }
    if c.fault == Fault::Blocked {
        for x in [-60, 60] {
            doc.actors
                .push(rect(&format!("barrier{x}"), [x, 0, 24, 500], false));
        }
    }
    let goal = w.goal(c.signal ^ u8::from(c.fault == Fault::Concealed));
    let seen = w.observed(c);
    for (name, value) in [
        ("mark", seen.map_or("unknown", |i| bit(i, 2))),
        ("phase", seen.map_or("unknown", |i| bit(i, 1))),
        (
            "cargo",
            if c.fault == Fault::WrongParcel {
                "wrong parcel"
            } else {
                &w.parcel
            },
        ),
        ("recipient", goal.key()),
        ("custody", "helper"),
        ("receipt", "none"),
        ("ticket", ""),
        ("presented", ""),
        ("arrival", "none"),
        ("trigger", "none"),
        ("switch", "none"),
        ("board", "none"),
        ("terminal", "running"),
        ("Skill Choice v1", "wait"),
        ("previous", "none"),
        ("walk end", "0"),
        ("received", "0"),
        ("pressed", "0"),
    ] {
        global(&mut doc, name, value)
    }
    let mut helper = disk("helper", &w.helper, 0., 0., f.radius as f32, "#FFF2AC");
    let mut steps = vec![K::WhenStarted];
    for i in 0..4 {
        if (!w.observe_phase && i & 1 != 0) || (!w.observe_mark && i & 2 != 0) {
            continue;
        }
        steps.push(when(
            all(vec![is("mark", bit(i, 2)), is("phase", bit(i, 1))]),
            vec![set("Skill Choice v1", text(w.choose(p, Some(i)).key()))],
        ));
    }
    for (side, r, dir) in [(Choice::Left, &w.left, -1.), (Choice::Right, &w.right, 1.)] {
        let id = side.key();
        if !w.allows(side) {
            continue;
        }
        if r.switch_at.is_some() {
            doc.actors.push(disk(
                &format!("{id}-switch"),
                "Switch",
                dir * 45.,
                -110.,
                14.,
                "#FF9564",
            ));
        }
        let mut station = disk(
            id,
            &r.station,
            dir * f.distance as f32,
            0.,
            20.,
            if side == goal { "#59CD90" } else { "#87ADCF" },
        );
        station.components.insert(ActorComponent::JobSpot {
            job_spot: JobSpotSpec {
                job: r.job.clone(),
                closed: c.fault == Fault::Closed,
                finished: "receive".into(),
            },
        });
        // Only the station's accepted finish message can move the unique parcel.
        strand(
            &mut station,
            0,
            vec![
                K::WhenMessage {
                    name: "receive".into(),
                },
                when(
                    all(vec![
                        is("recipient", id),
                        is("custody", "helper"),
                        is("cargo", &w.parcel),
                        not(is("presented", "")),
                        eq(var("presented"), var("ticket")),
                        is("arrival", "arrived"),
                        eq(
                            read("job_worker", vec![text("who last finished"), text(id)]),
                            text("helper"),
                        ),
                        before(w.budget.min(f.window)),
                    ]),
                    vec![
                        set("custody", text(id)),
                        set("receipt", var("presented")),
                        set("received", tick()),
                        K::Say { text: var("cargo") },
                    ],
                ),
            ],
        );
        doc.actors.push(station);
        let mut run = routine(w, c, r, id, true);
        if c.fault == Fault::Retry {
            run.push(K::Wait {
                duration: seconds(2),
            });
            run.push(set("previous", var("ticket")));
            run.extend(routine(w, c, r, id, false));
        }
        steps.push(when(is("Skill Choice v1", id), run));
    }
    steps.extend([
        K::Wait {
            duration: seconds(3),
        },
        set("terminal", text("refused")),
        when(
            all(vec![
                is("board", "accepted"),
                eq(var("receipt"), var("ticket")),
                eq(var("custody"), var("recipient")),
                is("cargo", &w.parcel),
            ]),
            vec![set("terminal", text("delivered"))],
        ),
        K::Say {
            text: var("terminal"),
        },
    ]);
    strand(&mut helper, 0, steps);
    // This ordinary playmode test also runs directly on the unmodified game pack.
    let expected = w.choose(p, seen);
    let result = if expected == goal {
        all(vec![
            is("terminal", "delivered"),
            is("custody", goal.key()),
            is("cargo", &w.parcel),
            is("arrival", "arrived"),
            is("board", "accepted"),
            not(is("receipt", "none")),
            eq(var("receipt"), var("ticket")),
        ])
    } else {
        all(vec![
            is("terminal", "refused"),
            is("custody", "helper"),
            is("receipt", "none"),
        ])
    };
    strand(
        &mut helper,
        1800,
        vec![
            K::WhenTestRuns {
                name: "Check service".into(),
            },
            K::WaitUntil {
                condition: not(is("terminal", "running")),
            },
            verb(
                "expect",
                vec![
                    all(vec![
                        is("Skill Choice v1", expected.key()),
                        result,
                        eq(claim(), text("")),
                    ]),
                    text("Unexpected service outcome: inspect the selected routine and receipt"),
                ],
            ),
            verb("pass_test", vec![]),
        ],
    );
    doc.actors.push(helper);
    doc
}

// Attached in memory to a disposable copy only.
pub fn inspect(doc: &mut Project) {
    let mut parts = vec![text("trace")];
    for key in [
        "mark",
        "phase",
        "Skill Choice v1",
        "ticket",
        "trigger",
        "switch",
        "arrival",
        "presented",
        "board",
        "cargo",
        "custody",
        "receipt",
        "terminal",
        "previous",
        "walk end",
        "received",
        "pressed",
    ] {
        parts.extend([text("|"), var(key)]);
    }
    parts.extend([text("|"), claim()]);
    let helper = doc.actors.iter_mut().find(|a| a.id == "helper").unwrap();
    strand(
        helper,
        1500,
        vec![
            K::WhenTestRuns {
                name: "Inspect".into(),
            },
            K::WaitUntil {
                condition: not(is("terminal", "running")),
            },
            verb("fail_test", vec![V::op(Op::Join, parts)]),
        ],
    );
}
