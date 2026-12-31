//! Perturb the live scene after launch. No changes to the authored tracks.
use super::*;

pub(super) const SLIPPED: &str = "Contact lost";
const MOVE: &str = "Move target";
const BLOCK: &str = "Narrow gate";
const BREAK: &str = "Dislodge handle";

fn key(k: &str) -> K {
    K::WhenKeyPressed { key: k.into() }
}
fn run(name: &str) -> K {
    K::WhenTestRuns { name: name.into() }
}
fn wait(t: f32) -> K {
    K::Wait { duration: n(t) }
}
fn go(p: Vec3) -> K {
    K::GoTo {
        x: n(p.x),
        y: n(p.y),
        z: n(p.z),
    }
}
fn pass() -> K {
    K::Verb {
        verb: "pass_test".into(),
        args: vec![],
    }
}

pub(super) struct Channel {
    clear: Value,
    before: Value,
    raise: K,
    key_start: Vec3,
    unit: f32,
}
impl Channel {
    pub(super) fn new(b: &Bird, rig: &Rig, clip: &Clip, bottom: &Actor) -> Self {
        let key = &rig.roles["key"].actor;
        let unit = if b.profile == Planar { 100. } else { 1. };
        let centre = Vec3::from(bottom.placement().position);
        let start = clip[0].iter().find(|p| p.key == "key").unwrap();
        let bottom_edge = op(
            Op::Add,
            pos(&bottom.id, "Y"),
            n((5. + start.size.y * 0.5) * unit / 8.),
        );
        let clear = op(Op::Lt, bottom_edge, pos(key, "Y"));
        // The jaw fits over this sill. The loaded jaw needs another 1.25 cm.
        let raise = go(Vec3::new(centre.x, -0.925 * unit, centre.z));
        let before = op(Op::Gt, pos(key, "X"), n(centre.x + 0.6 * unit));
        Self {
            clear,
            before,
            raise,
            key_start: at(b.profile, start.at),
            unit,
        }
    }
    pub(super) fn guard(&self, eligible: Value) -> Value {
        op(Op::And, eligible, self.clear.clone())
    }
    pub(super) fn install(&self, game: &mut Project, rig: &Rig, lower: &str) {
        let jaw = &rig.roles["jaw"].actor;
        let bottom = game.actor_mut(lower).unwrap();
        // Both controls use the same player-facing action and its time window.
        for event in [key("b"), K::WhenMessage { name: BLOCK.into() }] {
            strand(
                bottom,
                vec![event, when(self.before.clone(), vec![self.raise.clone()])],
            );
        }
        let id = &rig.roles["key"].actor;
        let parcel = game.actor_mut(id).unwrap();
        let moved = self.key_start + Vec3::Y * self.unit * 0.75;
        let free = eq(parent(), Value::text(""));
        let owns = eq(parent(), Value::text(jaw));
        let drop = when(
            owns.clone(),
            vec![K::SetParent {
                parent: Value::text(""),
            }],
        );
        let early = op(
            Op::And,
            free.clone(),
            op(Op::Lt, tick(), n((GRAB - 4) as f64)),
        );
        for event in [key("m"), K::WhenMessage { name: MOVE.into() }] {
            strand(parcel, vec![event, when(early.clone(), vec![go(moved)])]);
        }
        let shut = Value::op(Op::Not, vec![self.clear.clone()]);
        strand(
            parcel,
            vec![
                K::WhenStarted,
                K::Repeat {
                    count: n(END as f64),
                    body: body(vec![when(shut, vec![drop.clone()])]),
                },
            ],
        );
        strand(
            parcel,
            vec![
                K::WhenMessage {
                    name: SLIPPED.into(),
                },
                drop,
            ],
        );
        strand(
            parcel,
            vec![
                run(MOVE),
                wait(0.6),
                K::Broadcast { name: MOVE.into() },
                wait(1.),
                expect(free.clone(), "Grabbed an absent target"),
                wait(3.9),
                near(pos(id, "X"), n(moved.x), "Delivered a displaced target"),
                near(pos(id, "Y"), n(moved.y), "Target never moved"),
                pass(),
            ],
        );
        for case in [BLOCK, BREAK] {
            let mut test = vec![
                run(case),
                wait(1.62),
                expect(owns.clone(), "No live pickup before interference"),
                K::Broadcast { name: case.into() },
                wait(0.5),
                expect(free.clone(), "Lost custody without releasing"),
            ];
            if case == BLOCK {
                test.push(near(
                    pos(lower, "Y"),
                    n(-0.925 * self.unit),
                    "Sill never moved",
                ));
            }
            test.extend([
                wait(3.35),
                expect(free.clone(), "Load was taken again"),
                expect(self.before.clone(), "Cancelled load crossed the gate"),
                pass(),
            ]);
            strand(parcel, test);
        }
        let handle = game.actor_mut(&rig.roles["handle"].actor).unwrap();
        strand(
            handle,
            vec![
                K::WhenMessage { name: BREAK.into() },
                K::SetParent {
                    parent: Value::text(""),
                },
                go(moved),
            ],
        );
    }
}
