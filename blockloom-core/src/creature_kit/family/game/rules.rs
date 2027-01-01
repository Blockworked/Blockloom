//! Emit stock blocks. Only the carried actor can change its parent or commit a delivery.
use super::*;
use crate::blocks::{Body, Instruction, InstructionKind as K, Strand};
use crate::ui::UiProp;
use crate::value::{Op, Value as V};

pub(super) const GLOBALS: &[&str] = &[
    "Pulse",
    "Extension",
    "Path open",
    "Seeking",
    "Holding",
    "Notice",
    "Eye in range",
    "Firm ground",
    "Checkpoint",
    "Last holder",
    "Tap",
    "Exercise",
    "Test key",
    "Test move",
    "Returns",
    "Deliveries",
    "Grasp height",
    "Phase",
    "Transfer count",
];

fn n(v: impl Into<f64>) -> V {
    V::number(v.into())
}
fn var(name: &str) -> V {
    V::Var { name: name.into() }
}
fn bin(op: Op, a: V, b: V) -> V {
    V::op(op, vec![a, b])
}
fn sensor(op: &str, args: Vec<V>) -> V {
    V::op(Op::from_name(op), args)
}
fn key(k: &str) -> V {
    sensor("KeyDown", vec![V::text(k)])
}
fn touching(id: &str) -> V {
    sensor("Touching", vec![V::text(id)])
}
fn at(id: &str, axis: &str) -> V {
    sensor("ActorPosition", vec![V::text(id), V::text(axis)])
}
fn here(axis: &str) -> V {
    sensor("MyPosition", vec![V::text(axis)])
}
fn owns(id: &str) -> V {
    bin(Op::Eq, sensor("MyParent", vec![]), V::text(id))
}
fn eq(a: V, b: V) -> V {
    bin(Op::Eq, a, b)
}
fn is(k: &str, v: i32) -> V {
    eq(var(k), n(v))
}
fn add(a: V, b: V) -> V {
    bin(Op::Add, a, b)
}
fn mul(a: V, b: V) -> V {
    bin(Op::Mul, a, b)
}
fn sub(a: V, b: V) -> V {
    bin(Op::Sub, a, b)
}
fn abs(a: V) -> V {
    bin(Op::Math, V::text("Abs"), a)
}
fn near(a: V, b: V) -> V {
    bin(Op::Lt, abs(sub(a, b)), n(0.05))
}
fn all(xs: impl IntoIterator<Item = V>) -> V {
    xs.into_iter().reduce(|a, b| bin(Op::And, a, b)).unwrap()
}
fn either(a: V, b: V) -> V {
    bin(Op::Or, a, b)
}
fn not(a: V) -> V {
    V::op(Op::Not, vec![a])
}
fn body(steps: Vec<K>) -> Body {
    steps.into_iter().map(Instruction::new).collect()
}
fn strand(a: &mut Actor, steps: Vec<K>) {
    a.graph.push_strand(Strand::with_instructions(
        520 * a.graph.strands.len() as i32,
        0,
        body(steps),
    ));
}
fn on(a: &mut Actor, hat: K, steps: Vec<K>) {
    strand(a, [vec![hat], steps].concat())
}
const SENSE: &str = "Start sensing";
const CARRY: &str = "Start handling";
const BEAT: &str = "Start pulse";
const FOLLOW: &str = "Start moving parts";

fn run(a: &mut Actor, event: &str, steps: Vec<K>) {
    on(a, listen(event), vec![K::Forever { body: body(steps) }])
}
fn set(name: &str, value: V) -> K {
    K::SetVariable {
        name: name.into(),
        value,
    }
}
fn change(name: &str, v: f32) -> K {
    K::ChangeVariable {
        name: name.into(),
        value: n(v),
    }
}
fn when(condition: V, steps: Vec<K>) -> K {
    K::If {
        condition,
        body: body(steps),
    }
}
fn choose(condition: V, yes: Vec<K>, no: Vec<K>) -> K {
    K::IfElse {
        condition,
        then_body: body(yes),
        else_body: body(no),
    }
}
fn go(x: V, y: V, z: V) -> K {
    K::GoTo { x, y, z }
}
fn parent(id: &str) -> K {
    K::SetParent {
        parent: V::text(id),
    }
}
fn press(k: &str) -> K {
    K::WhenKeyPressed { key: k.into() }
}
fn post(message: &str) -> K {
    K::Broadcast {
        name: message.into(),
    }
}
fn listen(message: &str) -> K {
    K::WhenMessage {
        name: message.into(),
    }
}
fn wait(t: f64) -> K {
    K::Wait { duration: n(t) }
}
fn prompt(s: &str) -> K {
    K::SetUiProp {
        prop: UiProp::Text,
        element: V::text("instruction"),
        value: V::text(s),
    }
}
fn switch(scene: &str) -> K {
    K::SwitchScene {
        scene: V::text(scene),
        transition: V::text("none"),
    }
}
fn expect(condition: V, why: &str) -> K {
    K::Verb {
        verb: "expect".into(),
        args: vec![condition, V::text(why)],
    }
}
fn pass() -> K {
    K::Verb {
        verb: "pass_test".into(),
        args: vec![],
    }
}
fn count(name: &str, v: i32) -> V {
    eq(sensor("ActorCount", vec![V::text(name)]), n(v))
}
fn persist() -> K {
    when(
        is("Exercise", 0),
        ["Last holder", "Transfer count", "Checkpoint"]
            .map(|name| K::SaveVariable { name: name.into() })
            .to_vec(),
    )
}

pub(super) fn follow(a: &mut Actor, p: &Piece) {
    let m = p.motion;
    if m.pulse == Vec2::ZERO && !m.reach {
        return;
    }
    let axis = |i: usize| {
        if m.reach && i == 1 {
            add(n(m.centre.y), var("Extension"))
        } else if m.pulse[i] != 0. {
            add(n(m.centre[i]), mul(n(m.pulse[i]), var("Pulse")))
        } else {
            n(m.centre[i])
        }
    };
    run(a, FOLLOW, vec![go(axis(0), axis(1), n(p.depth))]);
}
pub(super) fn animate(a: &mut Actor) {
    // Start readers and writers in explicit phases. Global hats can run in any actor order.
    on(
        a,
        K::WhenSceneStarts,
        [SENSE, CARRY, BEAT, FOLLOW].map(post).to_vec(),
    );
    a.graph.variables.push(VariableDef {
        name: "Beat".into(),
        value: Evaluated::Number(0.),
    });
    run(
        a,
        BEAT,
        vec![
            choose(
                is("Phase", 6),
                vec![change("Beat", 2.)],
                vec![change("Beat", 1.)],
            ),
            set("Beat", bin(Op::Mod, var("Beat"), n(120))),
            set("Pulse", bin(Op::Div, abs(sub(var("Beat"), n(60))), n(60))),
        ],
    );
}
pub(super) fn support(a: &mut Actor, base: &str) {
    run(a, SENSE, vec![set("Firm ground", touching(base))]);
}
pub(super) fn eye(a: &mut Actor, item: &str, range: u16) {
    run(
        a,
        SENSE,
        vec![set(
            "Eye in range",
            bin(Op::Lte, sensor("DistanceTo", vec![V::text(item)]), n(range)),
        )],
    );
}

pub(super) fn obstacle(a: &mut Actor, to: Vec2, k: &str, msg: &str) {
    let [x, y, z] = a.placement().position;
    on(a, press(k), vec![post(msg)]);
    let toggle = choose(
        all([near(here("X"), n(x)), near(here("Y"), n(y))]),
        vec![go(n(to.x), n(to.y), n(z))],
        vec![go(n(x), n(y), n(z))],
    );
    let toggle = if k == "b" {
        when(
            all([
                bin(Op::Lte, var("Extension"), n(HOLD)),
                bin(Op::Lt, var("Phase"), n(5)),
            ]),
            vec![toggle],
        )
    } else {
        toggle
    };
    on(a, listen(msg), vec![toggle]);
}
pub(super) fn return_home(a: &mut Actor, anchor: &str) {
    on(a, press("r"), vec![switch(STAGE)]);
    on(
        a,
        K::WhenSceneStarts,
        vec![when(
            is("Exercise", 2),
            vec![
                wait(0.15),
                expect(
                    all([count(ITEM, 0), count(anchor, 0)]),
                    "The old scene did not unload",
                ),
                change("Returns", 1.),
                switch(STAGE),
            ],
        )],
    );
}

pub(super) struct Plan<'a> {
    pub origin: Vec2,
    pub clearance: f32,
    pub seat: f32,
    pub arm: &'a str,
    pub anchor: &'a str,
    pub dock: &'a str,
    pub gate: &'a str,
    pub platform: &'a str,
    pub end: f32,
    pub call: Call,
    pub ready: &'a str,
    pub target: f32,
}

impl Plan<'_> {
    fn grounded(&self) -> V {
        all([
            var("Firm ground"),
            near(at(self.platform, "Y"), n(FLOOR - 11.)),
        ])
    }
    fn clear(&self) -> V {
        if self.end == 0. {
            return all([
                near(at(self.dock, "X"), n(self.origin.x)),
                near(at(self.dock, "Y"), n(self.origin.y)),
            ]);
        }
        let length = STROKE;
        either(
            bin(
                Op::Gt,
                abs(sub(at(self.gate, "X"), n(self.origin.x))),
                n(self.clearance),
            ),
            bin(
                Op::Gt,
                abs(sub(at(self.gate, "Y"), n(self.origin.y + length * 0.5))),
                n(length * 0.5 + RADIUS + 5.),
            ),
        )
    }
    fn aligned(&self) -> V {
        all([
            near(here("X"), at(self.arm, "X")),
            near(here("Y"), add(at(self.arm, "Y"), n(self.seat))),
            near(here("Y"), add(n(self.origin.y), var("Extension"))),
        ])
    }
    fn held(&self) -> V {
        all([owns(self.arm), touching(self.arm), self.aligned()])
    }
    fn direction(&self) -> i32 {
        if self.end > 0. { 1 } else { -1 }
    }
    fn move_key(&self) -> V {
        either(
            key(if self.end > 0. { "w" } else { "s" }),
            is("Test move", self.direction()),
        )
    }
    fn one(&self) -> V {
        all([count(ITEM, 1), count(self.anchor, 1), count(DOCK, 1)])
    }
    fn loaded(&self) -> &'static str {
        if self.end > 0. {
            "Seed held and saved. Hold W to raise it to the beacon."
        } else {
            "Seed held and saved. Hold S to draw it into the nest."
        }
    }
    fn finished(&self) -> &'static str {
        if self.end > 0. {
            "Beacon lit. One seed delivered."
        } else {
            "Nest fed. One seed stored."
        }
    }
    fn restore_at(&self, stroke: f32) -> Vec<K> {
        vec![
            set("Extension", n(stroke)),
            go(n(self.origin.x), n(self.origin.y + stroke), n(70)),
        ]
    }
    fn confirmed(&self) -> V {
        all([
            owns(self.dock),
            touching(self.dock),
            near(here("Y"), at(self.dock, "Y")),
            near(here("X"), at(self.dock, "X")),
            self.one(),
        ])
    }

    pub(super) fn charge(&self, seed: &mut Actor) {
        on(seed, press("f"), vec![post("Tap call")]);
        on(seed, listen("Tap call"), vec![set("Tap", n(1))]);
        on(seed, press("m"), vec![post("Move seed")]);
        let y = self.origin.y + self.target;
        on(
            seed,
            listen("Move seed"),
            vec![when(
                all([owns(""), is("Phase", 0)]),
                vec![choose(
                    near(here("Y"), n(y)),
                    vec![go(n(self.origin.x), n(y + 6.), n(70))],
                    vec![go(n(self.origin.x), n(y), n(70))],
                )],
            )],
        );
        on(
            seed,
            press("u"),
            vec![when(
                either(
                    all([is("Phase", 3), self.held()]),
                    all([is("Phase", 6), self.confirmed()]),
                ),
                vec![switch(OUTSIDE)],
            )],
        );
        // Legacy slots have just the checkpoint. Reject a recorded owner from a different rig.
        let known = |id: &str| either(is("Last holder", 0), eq(var("Last holder"), V::text(id)));
        let init = vec![
            K::WhenSceneStarts,
            set("Phase", n(0)),
            set("Extension", n(0)),
            set("Tap", n(0)),
            set("Notice", n(0)),
            set("Deliveries", n(0)),
            set("Grasp height", n(0)),
            set("Eye in range", n(0)),
            set("Firm ground", n(0)),
            when(
                all([is("Checkpoint", 1), known(self.arm)]),
                self.restore_at(HOLD),
            ),
            when(
                either(
                    all([is("Checkpoint", 1), not(known(self.arm))]),
                    all([is("Checkpoint", 2), not(known(self.dock))]),
                ),
                vec![
                    set("Phase", n(9)),
                    prompt("Saved owner changed. Restore the original rig."),
                ],
            ),
            when(
                all([is("Checkpoint", 2), known(self.dock)]),
                [self.restore_at(self.end), vec![set("Phase", n(7))]].concat(),
            ),
        ];
        strand(seed, init);
        on(
            seed,
            listen(CARRY),
            vec![
                wait(0.1),
                K::Forever {
                    body: body(self.tick()),
                },
            ],
        );
        // The visible indication follows observed custody, including after reload.
        on(
            seed,
            K::WhenSceneStarts,
            vec![
                K::WaitUntil {
                    condition: is("Phase", 6),
                },
                K::SetColor {
                    color: V::text("#72ffd2"),
                },
                prompt(self.finished()),
            ],
        );
    }

    fn tick(&self) -> Vec<K> {
        let request = match self.call {
            Call::Hold => either(key("space"), is("Test key", 1)),
            Call::Tap => is("Tap", 1),
        };
        let difference = sub(here("Y"), n(self.origin.y));
        let valid = all([
            var("Eye in range"),
            owns(""),
            near(here("X"), n(self.origin.x)),
            bin(Op::Gte, difference.clone(), n(0)),
            bin(Op::Lte, difference.clone(), n(HOLD)),
        ]);
        let at_end = near(var("Extension"), n(self.end));
        let on_pad = all([
            touching(self.dock),
            near(here("Y"), at(self.dock, "Y")),
            near(here("X"), at(self.dock, "X")),
            self.one(),
        ]);
        let active = |phase| all([is("Phase", phase), var("Path open")]);
        let moving = |phase| all([active(phase), var("Holding")]);
        let notice = |condition: V, id: i32, text: &str| {
            when(
                all([condition, not(is("Notice", id))]),
                vec![prompt(text), set("Notice", n(id))],
            )
        };
        // Evaluate contacts once. Work backwards so only one phase can advance per tick.
        vec![
            set("Path open", all([self.grounded(), self.clear()])),
            set("Holding", self.held()),
            set(
                "Seeking",
                all([active(0), either(request, is("Checkpoint", 1)), valid]),
            ),
            when(
                all([is("Phase", 8), self.confirmed()]),
                vec![set("Deliveries", n(1)), set("Phase", n(6))],
            ),
            when(
                all([is("Phase", 7), owns(""), on_pad.clone()]),
                vec![parent(self.dock), set("Phase", n(8))],
            ),
            notice(
                all([bin(Op::Lt, var("Phase"), n(6)), not(self.grounded())]),
                1,
                "Support lost. Press D to bring it back.",
            ),
            notice(
                all([
                    bin(Op::Lt, var("Phase"), n(6)),
                    self.grounded(),
                    not(self.clear()),
                ]),
                2,
                if self.end == 0. {
                    "Nest missing. Press B to bring it back."
                } else {
                    "Route blocked. Press B to open the shutter."
                },
            ),
            notice(active(0), 3, self.ready),
            notice(either(active(3), active(4)), 4, self.loaded()),
            when(
                all([active(5), self.confirmed()]),
                vec![
                    set("Last holder", sensor("MyParent", vec![])),
                    set("Checkpoint", n(2)),
                    set("Deliveries", n(1)),
                    change("Transfer count", 1.),
                    set("Phase", n(6)),
                    persist(),
                ],
            ),
            when(
                all([moving(4), at_end.clone(), on_pad]),
                vec![parent(self.dock), set("Phase", n(5))],
            ),
            when(
                all([moving(4), not(at_end), self.move_key()]),
                vec![change("Extension", if self.end > 0. { 1. } else { -1. })],
            ),
            when(all([moving(3), self.move_key()]), vec![set("Phase", n(4))]),
            when(
                all([moving(2), near(var("Extension"), n(HOLD))]),
                vec![
                    set("Phase", n(3)),
                    when(
                        is("Checkpoint", 0),
                        vec![
                            set("Last holder", sensor("MyParent", vec![])),
                            set("Checkpoint", n(1)),
                            persist(),
                        ],
                    ),
                ],
            ),
            when(moving(2), vec![change("Extension", 1.)]),
            when(moving(1), vec![set("Phase", n(2))]),
            when(
                all([
                    var("Seeking"),
                    self.aligned(),
                    touching(self.arm),
                    self.one(),
                ]),
                vec![
                    set("Grasp height", var("Extension")),
                    parent(self.arm),
                    set("Phase", n(1)),
                ],
            ),
            when(
                all([
                    var("Seeking"),
                    bin(Op::Lt, var("Extension"), difference.clone()),
                ]),
                vec![change("Extension", 1.)],
            ),
            when(
                all([var("Seeking"), bin(Op::Gt, var("Extension"), difference)]),
                vec![change("Extension", -1.)],
            ),
            when(
                all([
                    active(0),
                    not(var("Seeking")),
                    is("Checkpoint", 0),
                    bin(Op::Gt, var("Extension"), n(0)),
                ]),
                vec![change("Extension", -1.)],
            ),
        ]
    }
}
mod checks;
