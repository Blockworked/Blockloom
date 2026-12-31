// The plugin owns every pose. This script maps actions, draws the XW plan
// and checks each puzzle's goal against accepted world geometry.
use blockloom::*;

const PLUGIN: &str = "com.blockworked.fourspace";
const TOOL: &str = if PASSAGES { "Key" } else { "Shaft" };
const GRIP: &str = if PASSAGES { "Handle" } else { "Grip" };
const INK: &str = "#152237F5";

fn read(me: &Actor, name: &str, args: &[PluginArg]) -> f64 {
    me.plugin_number(PLUGIN, name, args)
        .expect("Load the Four space plugin")
}
fn at(me: &Actor, id: &str, axis: &str) -> f64 {
    read(me, "coordinate", &[id.into(), axis.into()])
}
fn half(me: &Actor, id: &str, axis: &str) -> f64 {
    read(me, "extent", &[id.into(), axis.into()])
}
fn words(me: &Actor, name: &str, args: &[PluginArg]) -> String {
    me.plugin_text(PLUGIN, name, args).unwrap_or_default()
}
fn view(me: &Actor, w: f64) {
    me.plugin_call(PLUGIN, "view", &[w.into(), false.into()]);
}
fn label(
    me: &Actor,
    id: &str,
    anchor: UiAnchor,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    bg: &str,
    text: &str,
) {
    me.show(&Ui::label(id, text).at(anchor, x, y).sized(w, h));
    me.set_ui_text(id, UiProp::Background, bg);
    me.set_ui_text(id, UiProp::TextColor, "#F3F7FF");
    me.set_ui(
        id,
        UiProp::Padding,
        if text.is_empty() && !matches!(id, "readout" | "note") {
            0.
        } else {
            6.
        },
    );
    me.set_ui(id, UiProp::TextSize, if id == "note" { 16. } else { 15. });
    me.set_ui(id, UiProp::CornerRadius, 0.);
}
fn mark(me: &Actor, id: &str, color: &str, x: f64, w: f64, hx: f64, hw: f64) {
    let scale = if PASSAGES { 0.175 } else { 0.27 };
    let height = (hw * scale * 2.).max(2.);
    label(
        me,
        id,
        UiAnchor::Top,
        (x * 0.48) as f32,
        (100. - w * scale - height * 0.5) as f32,
        (hx * 0.96) as f32,
        height as f32,
        color,
        "",
    );
}
fn projected(me: &Actor, id: &str, color: &str) {
    mark(
        me,
        id,
        color,
        at(me, id, "X"),
        at(me, id, "W"),
        half(me, id, "X"),
        half(me, id, "W"),
    );
}
fn init(me: &Actor) {
    me.set_data("follow", if PASSAGES { 1. } else { 0. });
    me.set_data("won", 0.);

    me.set_data_text("frame", "");
    me.set_data_text("hint", "");
}
fn start(me: &Actor) {
    init(me);
    label(
        me,
        "title",
        UiAnchor::Top,
        0.,
        10.,
        520.,
        30.,
        INK,
        if PASSAGES {
            "Twin passages    /    X-W bounds    /    +W up"
        } else {
            "The clamp    /    X-W bounds    /    +W up"
        },
    );
    label(
        me,
        "chart",
        UiAnchor::Top,
        0.,
        40.,
        520.,
        120.,
        "#23344B",
        "",
    );
    if PASSAGES {
        projected(me, "Divider", "#627A92");
        projected(me, "DeadEnd", "#EC6953");
        projected(me, "Dock", "#42D9BA");
        projected(me, "UpperGate", "#B85C4D");
        projected(me, "Receiver", "#95F5D8");
    } else {
        projected(me, "Peg", "#F55E3D");
        projected(me, "Seat", "#42D9BA");
        projected(me, "LowW", "#308A83");
        projected(me, "HighW", "#308A83");
    }
    label(me, "readout", UiAnchor::Top, 0., 160., 520., 32., INK, "");
    label(me, "note", UiAnchor::Bottom, 0., -93., 650., 36., INK, "");
    label(
        me,
        "keys",
        UiAnchor::Bottom,
        0.,
        -53.,
        650.,
        34.,
        INK,
        if PASSAGES {
            "AD slide    QE W axis    TY turn in YW    Space W 0"
        } else {
            "AD slide    QE W axis    WS height    ZX depth    Space center"
        },
    );
    label(
        me,
        "more",
        UiAnchor::Bottom,
        0.,
        -17.,
        650.,
        34.,
        INK,
        if PASSAGES {
            "F follow slice    G grip / release    R reset"
        } else {
            "F follow    G grip / release    C 3D or 4D    R reset"
        },
    );
}
fn event(me: &Actor, event: &Event) {
    let Event::Action(action) = event else { return };
    match action.to_ascii_lowercase().as_str() {
        "reset" => init(me),
        "compare" if !PASSAGES => init(me),
        "follow" if read(me, "dimensions", &[]) == 4. => {
            me.set_data("follow", 1. - me.data("follow"));
        }
        "grip" => {
            let target = if !matches!(words(me, "selected", &[]).as_str(), TOOL | GRIP) {
                GRIP
            } else {
                ""
            };
            me.plugin_call(PLUGIN, "select", &[target.into()]);
        }
        _ => {}
    }
}

fn tick(me: &Actor, _dt: f32) {
    let [x, y, z, w] = ["X", "Y", "Z", "W"].map(|axis| at(me, TOOL, axis));
    let flat = read(me, "dimensions", &[]) == 3.;
    let follow = me.data("follow") != 0.;
    let held = matches!(words(me, "selected", &[]).as_str(), TOOL | GRIP);
    let slice = read(me, "slice", &[]);
    let desired = if follow {
        w
    } else if PASSAGES {
        -200.
    } else {
        0.
    };
    if slice != desired {
        view(me, desired);
    }
    let last = words(me, "last", &[]);
    let blocked = last.contains("Interior");
    let turn = if PASSAGES {
        read(me, "basis", &[TOOL.into(), "Y".into(), "W".into()])
    } else {
        0.
    };
    let contact = if PASSAGES {
        ["Key", "Receiver"]
    } else {
        ["Tip", "Seat"]
    };
    let won = words(me, "contact", &[contact[0].into(), contact[1].into()])
        == (if PASSAGES { "Interior" } else { "Touch" })
        && if PASSAGES {
            w == 200. && turn.abs() > 0.95
        } else {
            w == 0. && y == 0. && z == 0.
        };
    if won && me.data("won") == 0. {
        me.set_data("won", 1.);
        me.log(&format!("Seated at {x} {y} {z} {w}"));
    }
    let mode = if flat { "3D" } else { "4D" };
    let state = if held { "held" } else { "free" };
    let frame = format!("{mode} {state}   X {x}  Y {y}  Z {z}  W {w}   Slice {slice}");
    let key = format!("{frame}/{turn}");
    if me.data_text("frame") != key {
        me.set_data_text("frame", &key);
        me.set_ui_text("readout", UiProp::Text, &frame);
        mark(me, "cut", "#CFDFFF", 0., slice, 470., 1.);
        projected(me, TOOL, "#FFC158");
        projected(me, GRIP, "#BD9DFF");
        if !PASSAGES {
            projected(me, "Tip", "#FFFFFF");
        }
    }
    let note = if won {
        "Seated!   R to try again".into()
    } else if !held {
        if (slice - w).abs() <= half(me, GRIP, "W") {
            "G to grab the visible handle".into()
        } else {
            "Press F to follow the handle, then G to grab it".into()
        }
    } else if flat {
        "3D only. Try the peg. Press C to restart in 4D.".into()
    } else if last.contains("Unknown") {
        "Clearance uncertain. Back up before trying again.".into()
    } else if blocked {
        format!(
            "{} blocked   /   {}",
            last.split(':').next().unwrap_or("Move"),
            if PASSAGES {
                "Back up left, lift, then turn with T"
            } else if x > 150. {
                "Hold Space to center, then slide right"
            } else {
                "Lift farther with E, then slide right"
            }
        )
    } else if PASSAGES {
        if w < 200. {
            "At the left end, hold E to reach the blue passage.".into()
        } else if turn.abs() < 0.95 {
            "Hold T to turn the key from Y into W before the gate.".into()
        } else {
            "Slide right through the opening to the green dock".into()
        }
    } else if x > 150. {
        "Hold Space for W 0, then D to seat the tip.".into()
    } else if w.abs() < half(me, "Peg", "W") + half(me, GRIP, "W").max(half(me, TOOL, "W")) {
        "Try D against the peg. Hold E to lift in W.".into()
    } else {
        "Clear in W. Hold D to cross. Press F to follow the tool.".into()
    };
    if me.data_text("hint") != note {
        me.set_data_text("hint", &note);
        me.set_ui_text("note", UiProp::Text, &note);
    }
    if !held || won {
        return;
    }
    let axis = |neg, pos| (me.action_down(pos) as i32 - me.action_down(neg) as i32) as f64;
    let direction = axis("Reverse", "Turn");
    if PASSAGES && direction != 0. {
        let cosine = read(me, "basis", &[TOOL.into(), "Y".into(), "Y".into()]);
        let current = turn.atan2(cosine).to_degrees().round();
        let angle = (current + direction * 5.).clamp(0., 90.) - current;
        if angle != 0. {
            me.plugin_call(
                PLUGIN,
                "turn",
                &[
                    TOOL.into(),
                    "YW".into(),
                    angle.into(),
                    "XZ".into(),
                    0.into(),
                    "World".into(),
                ],
            );
        }
        return;
    }
    let step = |v: f64, d: f64, min: f64, max: f64| (v + d * 5.).clamp(min, max) - v;
    let center = me.action_down("Center");
    let dx = step(
        x,
        axis("Slide left", "Slide right"),
        -350.,
        if PASSAGES { 352. } else { 356. },
    );
    let travel = if PASSAGES { 200. } else { 120. };
    let home = |v: f64| -v.clamp(-5., 5.);
    let dw = if flat {
        0.
    } else if center {
        home(w)
    } else {
        step(w, axis("Lower W", "Lift W"), -travel, travel)
    };
    let dy = if PASSAGES {
        0.
    } else if center {
        home(y)
    } else {
        step(y, axis("Drop", "Raise"), -35., 35.)
    };
    let dz = if PASSAGES {
        0.
    } else if center {
        home(z)
    } else {
        step(z, axis("Back", "Forward"), -35., 35.)
    };
    if [dx, dy, dz, dw] != [0.; 4] {
        me.plugin_call(
            PLUGIN,
            "slide",
            &[TOOL.into(), dx.into(), dy.into(), dz.into(), dw.into()],
        );
    }
}
blockloom::export!(start = start, tick = tick, event = event);
