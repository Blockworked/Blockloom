// The chart frame and all solids live in the scene. This controller only
// advances the slice, queries the right-hand ray and draws a ruler.
use blockloom::*;
const PLUGIN: &str = "com.blockworked.fourspace";

fn line(me: &Actor, id: &str, text: &str, anchor: UiAnchor, y: f32) {
    me.show(&Ui::label(id, text).at(anchor, 0., y).sized(650., 36.));
    me.set_ui_text(id, UiProp::TextColor, "#E3F1FF");
    me.set_ui_text(id, UiProp::Background, "#1A2C44");
    me.set_ui(id, UiProp::CornerRadius, 0.);
    me.set_ui(id, UiProp::TextSize, 15.);
    me.set_ui(id, UiProp::Padding, 7.);
}
fn reset(me: &Actor) {
    me.set_data("speed", 1.);
    me.set_data("running", 1.);
    me.set_data("hints", 0.);
    me.set_data_text("shown", "");
}
fn start(me: &Actor) {
    reset(me);
    line(
        me,
        "title",
        "Hypersphere       Textured tesseract       Same XYZ, different W",
        UiAnchor::Top,
        25.,
    );
    line(me, "reading", "", UiAnchor::Top, 63.);
    line(
        me,
        "keys",
        "Q E scrub    T Y tilt in YW    A level    Space pause or play",
        UiAnchor::Bottom,
        -67.,
    );
    line(me, "hit", "", UiAnchor::Bottom, -29.);
}
fn event(me: &Actor, event: &Event) {
    let Event::Action(action) = event else {
        return;
    };
    match action.to_ascii_lowercase().as_str() {
        "reset" => reset(me),
        "align" => me.set_data("running", 0.),
        "ghost" => {
            let hints = 1. - me.data("hints");
            me.set_data("hints", hints);
            let offset = me.plugin_number(PLUGIN, "slice", &[]).unwrap();
            me.plugin_call(PLUGIN, "view", &[offset.into(), (hints > 0.).into()]);
        }
        "pause" => me.set_data("running", 1. - me.data("running")),
        _ => {}
    }
}
fn tick(me: &Actor, _dt: f32) {
    let offset = me.plugin_number(PLUGIN, "slice", &[]).unwrap();
    let ny = me.plugin_number(PLUGIN, "normal", &["Y".into()]).unwrap();
    let tilt = (-ny).clamp(-1., 1.).asin().to_degrees().round();
    let axis = |a, b| (me.action_down(a) as i32 - me.action_down(b) as i32) as f64;
    let step = axis("Next", "Previous") * 2.;
    let turn = axis("Tilt", "Untilt");
    if turn != 0. || step != 0. {
        me.set_data("running", 0.);
    }
    let running = me.data("running") > 0.;
    let hints = me.data("hints") > 0.;
    let status = if running { "Sweep" } else { "Paused" };
    let reading = format!("{status}     Offset {offset:+.0} cm     YW {tilt:+.0} deg     R reset");
    if me.data_text("shown") != reading {
        me.set_data_text("shown", &reading);
        me.set_ui_text("reading", UiProp::Text, &reading);
        let ray = [
            2.8.into(),
            0.into(),
            4.into(),
            0.into(),
            0.into(),
            (-1).into(),
            6.into(),
        ];
        let hit = me.plugin_text(PLUGIN, "ray", &ray).unwrap_or_default();
        let answer = if hit.is_empty() { "gap" } else { &hit };
        me.set_ui_text(
            "hit",
            UiProp::Text,
            &format!("Right ray    {answer:<12} G    Toggle blue projections"),
        );
    }
    if turn != 0. {
        let degrees = (tilt + turn).clamp(-55., 55.) - tilt;
        if degrees != 0. {
            me.plugin_call(
                PLUGIN,
                "tilt",
                &[
                    "Tesseract".into(),
                    "YW".into(),
                    degrees.into(),
                    "XZ".into(),
                    0.into(),
                    "World".into(),
                ],
            );
        }
    }
    let speed = me.data("speed");
    let next = (offset + if running { speed } else { step }).clamp(-160., 160.);
    if next.abs() >= 160. {
        me.set_data("speed", -next.signum());
    }
    if next != offset {
        me.plugin_call(PLUGIN, "view", &[next.into(), hints.into()]);
    }
}
blockloom::export!(start = start, tick = tick, event = event);
