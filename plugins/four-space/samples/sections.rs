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
fn bar(me: &Actor, id: &str, x: f32, y: f32, w: f32, color: &str) {
    me.show(&Ui::label(id, "").at(UiAnchor::Top, x, y).sized(w, 7.));
    me.set_ui_text(id, UiProp::Background, color);
    me.set_ui(id, UiProp::Padding, 0.);
    me.set_ui(id, UiProp::CornerRadius, 0.);
}
fn ray_label(me: &Actor, offset: f64, tilt: &[PluginArg]) -> String {
    let mut ray = vec![offset.into()];
    ray.extend_from_slice(tilt);
    ray.extend([
        2.8.into(),
        0.into(),
        4.into(),
        0.into(),
        0.into(),
        (-1).into(),
        6.into(),
        "Label".into(),
    ]);
    match me.plugin_text(PLUGIN, "probe_at", &ray) {
        Some(hit) if hit.is_empty() => "Gap".into(),
        Some(hit) => hit,
        None => "Ambiguous".into(),
    }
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
    bar(me, "range", 0., 102., 650., "#344F6A");
    bar(me, "origin", 0., 102., 2., "#BAD6E6");
    bar(me, "turnrange", 0., 111., 650., "#293F54");
    bar(me, "level", 0., 111., 2., "#BAD6E6");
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
fn angle(me: &Actor) -> f64 {
    let ny = me.plugin_number(PLUGIN, "normal", &["Y".into()]).unwrap();
    (-ny).clamp(-1., 1.).asin().to_degrees().round() + 0.
}
fn tick(me: &Actor, _dt: f32) {
    let offset = me.plugin_number(PLUGIN, "slice", &[]).unwrap();
    let tilt = angle(me);
    let axis = |a, b| (me.action_down(a) as i32 - me.action_down(b) as i32) as f64;
    let step = axis("Next", "Previous") * 2.;
    let turn = axis("Tilt", "Untilt");
    if turn != 0. || step != 0. {
        me.set_data("running", 0.);
    }
    let running = me.data("running") > 0.;
    let hints = me.data("hints") > 0.;
    let degrees = (tilt + turn).clamp(-55., 55.) - tilt;
    let rotation = [
        "Tesseract".into(),
        "YW".into(),
        degrees.into(),
        "XZ".into(),
        0.into(),
        "World".into(),
    ];
    let speed = me.data("speed");
    let next = (offset + if running { speed } else { step }).clamp(-160., 160.);
    if next.abs() >= 160. {
        me.set_data("speed", -next.signum());
    }
    let status = if running { "Sweep" } else { "Paused" };
    let angle = tilt + degrees;
    let reading = format!("{status}     Offset {next:+.0} cm     YW {angle:+.0} deg     R reset");
    if me.data_text("shown") != reading {
        me.set_data_text("shown", &reading);
        me.set_ui_text("reading", UiProp::Text, &reading);
        bar(me, "cursor", next as f32 * 2., 102., 5., "#FCB937");
        bar(me, "turncursor", angle as f32 * 5., 111., 5., "#43E4CE");
        let answer = ray_label(me, next, &rotation);
        me.set_ui_text(
            "hit",
            UiProp::Text,
            &format!("Ray  XYZW    {answer}    G blue hints"),
        );
    }
    if degrees != 0. {
        me.plugin_call(PLUGIN, "tilt", &rotation);
    }
    if next != offset {
        me.plugin_call(PLUGIN, "view", &[next.into(), hints.into()]);
    }
}
blockloom::export!(start = start, tick = tick, event = event);
