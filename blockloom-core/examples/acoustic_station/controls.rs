//! The comparison and the headless test run the very same block strands.

use super::{FULL, IMPULSE, LOOP, PILOT, STOCK};
use blockloom_core::{
    blocks::{Body, Instruction, InstructionKind as K, Strand, VariableDef},
    hearing::{HearingCue, HearingPath},
    project::{Actor, Project, Scene},
    sound::SoundBus,
    ui::{UiAlign, UiAnchor, UiProp, UiScale},
    ui_tree::{LayoutItem, Placement, UiNode, UiScreen, Widget},
    value::{Evaluated, Op, Value},
};

const BELL: &str = "Bell";
const LAMP: &str = "Signal lamp";
const COUNT: &str = "Bell signals";
const DEMO: &str = "Compare the bell";
const REPEAT: &str = "Repeating bell";
const BUSY: &str = "Comparing bells";

pub fn globals(project: &mut Project) {
    for name in [COUNT, BUSY, REPEAT] {
        project.globals.push(VariableDef {
            name: name.into(),
            value: Evaluated::Number(0.),
        });
    }
}

fn number(n: f64) -> Value {
    Value::number(n)
}

fn count() -> Value {
    Value::Var { name: COUNT.into() }
}

fn position(actor: &str) -> Value {
    Value::op(
        Op::Ext("ActorPosition".into()),
        vec![Value::text(actor), Value::text("Y")],
    )
}

fn body(kinds: Vec<K>) -> Body {
    kinds.into_iter().map(Instruction::new).collect()
}

fn script(actor: &mut Actor, kinds: Vec<K>) {
    let column = actor.graph.strands.len() as i32;
    actor
        .graph
        .push_strand(Strand::with_instructions(column * 430, 0, body(kinds)));
}

fn key(key: &str) -> K {
    K::WhenKeyPressed { key: key.into() }
}

fn manual(button: &str, kinds: Vec<K>) -> Vec<K> {
    vec![
        key(button),
        K::If {
            condition: Value::op(Op::Eq, vec![Value::Var { name: BUSY.into() }, number(0.)]),
            body: body(kinds),
        },
    ]
}

fn send(name: &str) -> K {
    K::Broadcast { name: name.into() }
}

fn wait(seconds: f64) -> K {
    K::Wait {
        duration: number(seconds),
    }
}

fn label(id: &str, value: Value) -> K {
    K::SetUiProp {
        element: Value::text(id),
        prop: UiProp::Text,
        value,
    }
}

fn ring(sound: &str, title: &str) -> [K; 2] {
    [
        label("Cue", Value::text(title)),
        K::PlaySoundAt {
            sound: Value::text(sound),
            target: Value::text(BELL),
            bus: SoundBus::Sfx,
            volume: number(100.),
            pitch: number(1.),
            loop_: false,
        },
    ]
}

// Both the visible mesh and the acoustic box use the actor's pose.
pub fn lift(actor: &mut Actor, button: &str, down: f64, up: f64, captions: [&str; 2]) {
    let name = actor.name.clone();
    let [x, _, z] = actor.placement().position;
    let travel = |y, caption| {
        body(vec![
            K::Glide {
                x: number(x.into()),
                y: number(y),
                z: number(z.into()),
                seconds: number(0.6),
                easing: Default::default(),
            },
            label(&name, Value::text(caption)),
        ])
    };
    script(actor, manual(button, vec![send(&name)]));
    script(
        actor,
        vec![
            K::WhenMessage { name: name.clone() },
            K::IfElse {
                condition: Value::op(Op::Gt, vec![position(&name), number((down + up) / 2.)]),
                then_body: travel(down, captions[0]),
                else_body: travel(up, captions[1]),
            },
        ],
    );
}

fn stop_repeat() -> [K; 2] {
    [
        K::StopSound {
            sound: Value::text(LOOP),
        },
        K::SetVariable {
            name: REPEAT.into(),
            value: number(0.),
        },
    ]
}

fn repeating_bell() -> Vec<K> {
    let mut start = ring(LOOP, "Repeating bell   L  Stop");
    if let K::PlaySoundAt { loop_, .. } = &mut start[1] {
        *loop_ = true;
    }
    let mut on = Vec::from(start);
    on.push(K::SetVariable {
        name: REPEAT.into(),
        value: number(1.),
    });
    let mut off = Vec::from(stop_repeat());
    off.push(label("Cue", Value::text("Bell stopped")));
    manual(
        "l",
        vec![K::IfElse {
            condition: Value::op(
                Op::Eq,
                vec![
                    Value::Var {
                        name: REPEAT.into(),
                    },
                    number(0.),
                ],
            ),
            then_body: body(on),
            else_body: body(off),
        }],
    )
}

fn compare() -> Vec<K> {
    let busy = |value| K::SetVariable {
        name: BUSY.into(),
        value: number(value),
    };
    let mut blocks = vec![K::WhenMessage { name: DEMO.into() }, busy(1.)];
    blocks.extend(stop_repeat());
    for (name, half) in [("Curtain", 4.19), ("Shutter", 2.705)] {
        blocks.push(K::If {
            condition: Value::op(Op::Lt, vec![position(name), number(half)]),
            body: body(vec![send(name), wait(0.8)]),
        });
    }
    for (path, title, gap) in [
        (STOCK, "Stock bell", 1.2),
        (PILOT, "Bell with one reflection", 1.2),
        (FULL, "Bell with full paths", 1.2),
        (IMPULSE, "Pulse with full paths", 0.4),
    ] {
        blocks.extend(ring(path, title));
        blocks.push(wait(gap));
    }
    blocks.extend([send("Curtain"), wait(0.9)]);
    blocks.extend(ring(FULL, "Bell with full paths"));
    blocks.extend([wait(1.2), send("Shutter"), wait(0.9)]);
    blocks.extend(ring(IMPULSE, "Pulse with full paths"));
    blocks.extend([wait(0.4), send("Shutter"), send("Curtain"), wait(0.9)]);
    blocks.push(label("Cue", Value::text("Walk into the office and repeat")));
    blocks.push(busy(0.));
    blocks
}

fn check() -> Vec<K> {
    let expect = |condition, message| K::Verb {
        verb: "expect".into(),
        args: vec![condition, Value::text(message)],
    };
    vec![
        K::WhenTestRuns {
            name: "Station signals and moving panels".into(),
        },
        send(DEMO),
        wait(5.5),
        expect(
            Value::op(Op::Lt, vec![position("Curtain"), number(2.5)]),
            "Curtain did not cover the wall",
        ),
        wait(1.6),
        expect(
            Value::op(Op::Lt, vec![position("Shutter"), number(1.5)]),
            "Shutter did not close",
        ),
        wait(1.7),
        expect(
            Value::op(Op::Gt, vec![position("Curtain"), number(6.)]),
            "Curtain stayed down",
        ),
        expect(
            Value::op(Op::Gt, vec![position("Shutter"), number(3.9)]),
            "Shutter stayed down",
        ),
        expect(
            Value::op(Op::Eq, vec![count(), number(6.)]),
            "Six cues should trigger six signals",
        ),
        K::Verb {
            verb: "pass_test".into(),
            args: vec![],
        },
    ]
}

fn hud() -> UiScreen {
    let mut screen = UiScreen {
        scale: UiScale::ScaleWithSize,
        reference_size: [1100., 650.],
        ..Default::default()
    };
    for (id, caption, anchor, x, y, width) in [
        (
            "Cue",
            "Press R to compare the bells",
            UiAnchor::TopLeft,
            16.,
            16.,
            380.,
        ),
        ("Signals", "Signals 0", UiAnchor::TopRight, -16., 16., 160.),
        (
            "Curtain",
            "F  Curtain up",
            UiAnchor::TopRight,
            -188.,
            16.,
            180.,
        ),
        (
            "Shutter",
            "E  Shutter open",
            UiAnchor::TopRight,
            -380.,
            16.,
            190.,
        ),
        (
            "Keys",
            "WASD  Walk   Mouse  Look   1  Stock   2  One reflection   3  Full   4  Pulse   L  Repeat   R  Compare",
            UiAnchor::Bottom,
            0.,
            -16.,
            996.,
        ),
    ] {
        let mut node = UiNode {
            name: id.into(),
            widget: Widget::Label {
                text: caption.into(),
            },
            place: LayoutItem {
                mode: Placement::at(anchor, [x, y]),
                size: [width, 40.],
                ..Default::default()
            },
            ..Default::default()
        };
        node.spacing.align = Some(UiAlign::Center);
        node.spacing.padding = Some([12., 0., 12., 0.]);
        node.style.normal.text_size = Some(16.);
        node.style.normal.background = Some("#1d1e20ed".into());
        node.style.normal.text_color = Some("#f3f4f6".into());
        node.style.normal.radius = Some(6.);
        screen.nodes.push(node);
    }
    screen
}

pub fn install(scene: &mut Scene) -> Result<(), String> {
    let find = |name: &str| {
        scene
            .actors
            .iter()
            .position(|actor| actor.name == name)
            .ok_or_else(|| format!("Missing {name}: add the named actor to the station"))
    };
    let lamp = find(LAMP)?;
    let bell = find(BELL)?;
    let sound = &mut scene.world.soundscape;
    sound.occlusion.enabled = true;
    sound.strict_emitters = true;
    sound.reverb_buses.clear();
    scene.world.interface = hud();
    for (button, path, title) in [
        ("1", STOCK, "Stock bell"),
        ("2", PILOT, "Bell with one reflection"),
        ("3", FULL, "Bell with full paths"),
        ("4", IMPULSE, "Pulse with full paths"),
    ] {
        let [caption, play] = ring(path, title);
        script(&mut scene.actors[bell], manual(button, vec![caption, play]));
        sound.hearing.push(HearingCue {
            sound: path.into(),
            listeners: vec![scene.actors[lamp].id.clone()],
            message: "Ring".into(),
            radius: 16.,
            path: HearingPath::Direct,
            ..Default::default()
        });
    }
    script(&mut scene.actors[bell], repeating_bell());
    script(&mut scene.actors[bell], manual("r", vec![send(DEMO)]));
    script(&mut scene.actors[bell], compare());
    script(&mut scene.actors[bell], check());
    // The lamp listens through the existing game rule, even without an audio device.
    script(
        &mut scene.actors[lamp],
        vec![
            K::WhenMessage {
                name: "Ring".into(),
            },
            K::ChangeVariable {
                name: COUNT.into(),
                value: number(1.),
            },
            label(
                "Signals",
                Value::op(Op::Join, vec![Value::text("Signals "), count()]),
            ),
            K::SetEmissiveStrength {
                strength: number(12.),
            },
            wait(0.3),
            K::SetEmissiveStrength {
                strength: number(0.),
            },
        ],
    );
    Ok(())
}
