//! Standalone input qualification. The default fixture never opens a device.

#[cfg(any(target_os = "linux", windows))]
mod device;
mod host;
mod meter;
#[cfg(test)]
mod tests;

use bevy::{
    audio::AudioPlugin,
    input::InputSystems,
    prelude::*,
    window::{AppLifecycle, WindowEvent, WindowResolution},
};
use host::{Fixture, Gesture, Host};
use std::{f32::consts::TAU, sync::Arc};

#[derive(Resource, Default)]
struct Probe {
    host: Host,
    source: Source,
    button: bool,
    inject: bool,
    hidden: bool,
    suspended: bool,
}

#[derive(Default)]
struct Source {
    fixture: Option<Fixture>,
    live: bool,
    #[cfg(any(target_os = "linux", windows))]
    device: device::DeviceInput,
}

impl Source {
    fn start(&mut self, port: Arc<meter::Port>) -> bool {
        #[cfg(any(target_os = "linux", windows))]
        if self.live {
            return self.device.start(port);
        }
        self.fixture = Some(Fixture::new(port));
        true
    }
}

impl Probe {
    fn wake_on_stop(&mut self) {
        if !self.host.active() {
            self.source.fixture = None;
            #[cfg(any(target_os = "linux", windows))]
            self.source.device.stop();
        }
    }
}

const INK: Color = Color::srgb_u8(222, 222, 224);
const DIM: Color = Color::srgb_u8(150, 151, 156);
const BLUE: Color = Color::srgb_u8(21, 151, 255);
const GREEN: Color = Color::srgb_u8(60, 207, 110);

fn main() {
    let live = std::env::args().skip(1).any(|arg| arg == "--device");
    if live && !cfg!(any(target_os = "linux", windows)) {
        eprintln!("Device capture is unavailable here: run without --device for the fixture.");
        return;
    }
    App::new()
        .insert_resource(Probe {
            source: Source { live, ..default() },
            ..default()
        })
        .insert_resource(ClearColor(Color::srgb_u8(29, 30, 32)))
        .insert_resource(Time::<Fixed>::from_hz(meter::WINDOWS_PER_SECOND.into()))
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "Blockloom input test".into(),
                        resolution: WindowResolution::new(620, 380).with_scale_factor_override(1.0),
                        resizable: false,
                        ..default()
                    }),
                    ..default()
                })
                .disable::<AudioPlugin>(),
        )
        .add_systems(Startup, setup)
        .add_systems(PreUpdate, controls.after(InputSystems))
        .add_systems(FixedUpdate, tick)
        .add_systems(Update, display)
        .run();
}

#[derive(Component)]
enum Label {
    Title,
    Progress,
    Controls,
    Status,
    Help,
}

fn setup(mut commands: Commands, mut fonts: ResMut<Assets<Font>>) {
    commands.spawn(Camera2d);
    let font = fonts.add(Font::from_bytes(
        include_bytes!("../../../res/fonts/AtkinsonHyperlegibleNext-Regular.ttf").to_vec(),
    ));
    for (label, line, size, color) in [
        (Label::Title, 20, 18., INK),
        (Label::Progress, 116, 15., INK),
        (Label::Controls, 167, 15., INK),
        (Label::Status, 243, 16., GREEN),
        (Label::Help, 300, 15., INK),
    ] {
        commands.spawn((
            label,
            Text::default(),
            TextColor(color),
            TextFont {
                font: font.clone().into(),
                font_size: FontSize::Px(size),
                ..default()
            },
            Node {
                position_type: PositionType::Absolute,
                left: px(24),
                top: px(line),
                ..default()
            },
        ));
    }
}

fn controls(
    mut probe: ResMut<Probe>,
    mut events: MessageReader<WindowEvent>,
    windows: Query<&Window>,
    keys: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    time: Res<Time<Real>>,
) {
    let mut lost = false;
    let mut request = false;
    let mut accept = false;
    for event in events.read() {
        match event {
            WindowEvent::WindowOccluded(e) => {
                probe.hidden = e.occluded;
                lost |= e.occluded;
            }
            WindowEvent::AppLifecycle(state) => {
                probe.suspended = !matches!(state, AppLifecycle::Running);
                lost |= probe.suspended;
            }
            WindowEvent::WindowFocused(e) => lost |= !e.focused,
            WindowEvent::KeyboardFocusLost(_)
            | WindowEvent::WindowCloseRequested(_)
            | WindowEvent::WindowDestroyed(_) => lost = true,
            WindowEvent::KeyboardInput(key) if key.state.is_pressed() && !key.repeat => {
                request |= key.key_code == KeyCode::KeyM;
                accept |= key.key_code == KeyCode::Enter;
            }
            _ => {}
        }
    }
    let focused = !lost
        && !probe.hidden
        && !probe.suspended
        && windows.single().is_ok_and(|window| window.focused);
    probe.button = focused
        && (keys.pressed(KeyCode::Space)
            || pads.iter().any(|pad| pad.pressed(GamepadButton::South)));
    probe.inject = focused && keys.pressed(KeyCode::KeyF);
    if focused && keys.just_pressed(KeyCode::KeyT) {
        probe.host.toggle = !probe.host.toggle;
    }
    let gesture = if !focused {
        Gesture::Leave
    } else if keys.just_pressed(KeyCode::KeyR) {
        probe.host.turns = 0;
        Gesture::Leave
    } else if keys.just_pressed(KeyCode::Escape)
        || keys.pressed(KeyCode::Escape)
        || probe.host.turns == 100
    {
        Gesture::Stop
    } else if request {
        if probe.host.active() || probe.host.asking() {
            Gesture::Stop
        } else {
            Gesture::Request
        }
    } else if accept {
        Gesture::Allow
    } else if keys.just_pressed(KeyCode::KeyC) {
        Gesture::Adjust(meter::CALIBRATE)
    } else if let Some(reading) = probe.host.reading {
        if keys.just_pressed(KeyCode::ArrowUp) {
            Gesture::Adjust(reading.threshold + 1)
        } else if keys.just_pressed(KeyCode::ArrowDown) {
            Gesture::Adjust(reading.threshold - 1)
        } else {
            Gesture::None
        }
    } else {
        Gesture::None
    };
    let probe = &mut *probe;
    probe
        .host
        .update(time.elapsed(), gesture, |port| probe.source.start(port));
    probe.wake_on_stop();
}

fn tick(mut probe: ResMut<Probe>, time: Res<Time<Real>>) {
    let probe = &mut *probe;
    if let Some(fixture) = &mut probe.source.fixture {
        fixture.tick(probe.inject);
        probe
            .host
            .update(time.elapsed(), Gesture::None, |_| unreachable!());
    }
    probe.host.tick(probe.button);
    probe.wake_on_stop();
}

fn display(
    probe: Res<Probe>,
    mut labels: Query<(&Label, &mut Text, &mut TextColor)>,
    mut gizmos: Gizmos,
) {
    let host = &probe.host;
    let source = if probe.source.live {
        "Microphone"
    } else {
        "Simulated input"
    };
    for (label, mut text, mut color) in &mut labels {
        let line = match label {
            Label::Title => "Turn the windmill to open the gate".to_owned(),
            Label::Progress if host.turns == 100 => "Gate open. R to restart.".into(),
            Label::Progress => format!("Gate {}% open", host.turns),
            Label::Controls => format!(
                "Hold Space or the bottom gamepad button. T toggles the same action ({}).\nR restarts the puzzle and turns off input.",
                if host.toggle { "on" } else { "off" }
            ),
            Label::Status => {
                let ink = if host.active() { GREEN } else { INK };
                if color.0 != ink { color.0 = ink; }
                if host.unavailable {
                    format!("{source} unavailable: use Space or press M to retry.")
                } else if host.asking() {
                    format!("Allow {} for this puzzle? Enter allows, Esc cancels.", source.to_lowercase())
                } else if let Some(r) = host.reading {
                    format!("{source} on     Level {}%     Threshold {}%", r.level, r.threshold)
                } else if host.active() {
                    format!("{source} starting. Esc stops it.")
                } else {
                    format!("{source} off")
                }
            }
            Label::Help if host.active() => {
                let help = match host.reading {
                    Some(r) if r.noisy => "Too loud: quiet the room and press C to retry.",
                    Some(r) if r.calibrating => "Measuring background noise. Stay quiet for one second.",
                    _ if probe.source.live => "Blow to turn the windmill. Any loud sound can trigger it.",
                    _ => "Hold F to simulate a loud sound. No microphone is used.",
                };
                format!("{help}\nC calibrates. Up and Down set the threshold. Esc stops input.")
            }
            Label::Help if host.turns == 100 => String::new(),
            Label::Help if probe.source.live => "M requests the default microphone for the windmill.\nOnly loudness is measured. Nothing is saved, sent or played back.".into(),
            Label::Help => "M requests the simulated input.\nNo microphone is used. Nothing is played back.".into(),
        };
        if **text != line {
            **text = line;
        }
    }

    let hub = Vec2::new(-65., 95.);
    gizmos.line_2d(hub, hub - Vec2::Y * 53., DIM);
    for i in 0..4 {
        let dir = Vec2::from_angle(TAU * (i as f32 * 0.25 - host.turns as f32 * 0.02));
        let tip = hub + dir * 42.;
        gizmos.linestrip_2d(
            [hub, tip, tip + dir.perp() * 10., hub + dir * 12., hub],
            BLUE,
        );
    }
    let lift = host.turns as f32 * 0.78;
    gizmos.rect_2d(Vec2::new(68., 82.), Vec2::new(64., 80.), DIM);
    for i in 0..5 {
        let x = 44. + i as f32 * 12.;
        gizmos.line_2d(Vec2::new(x, 43. + lift), Vec2::new(x, 121.), INK);
    }
    if let Some(r) = host.reading {
        let start = Vec2::new(-286., -91.);
        let axis = Vec2::X * 5.72;
        gizmos.line_2d(start, start + axis * 100., DIM);
        gizmos.line_2d(start, start + axis * r.level as f32, BLUE);
        let threshold = start + axis * r.threshold as f32;
        gizmos.line_2d(threshold - Vec2::Y * 4., threshold + Vec2::Y * 4., INK);
    }
}

#[test]
fn controls_require_distinct_gestures_and_revoke_before_the_next_gate_tick() {
    use bevy::{
        input::{
            ButtonState,
            keyboard::{Key, KeyboardInput},
        },
        window::WindowFocused,
    };

    let mut app = App::new();
    app.init_resource::<Probe>()
        .init_resource::<Time<Real>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_message::<WindowEvent>()
        .add_systems(Update, (controls, tick).chain());
    let window = app
        .world_mut()
        .spawn(Window {
            focused: true,
            ..default()
        })
        .id();
    let key = |app: &mut App, key_code, repeat| {
        app.world_mut()
            .write_message(WindowEvent::KeyboardInput(KeyboardInput {
                key_code,
                logical_key: Key::Enter,
                state: ButtonState::Pressed,
                text: None,
                repeat,
                window,
            }));
    };
    key(&mut app, KeyCode::KeyM, false);
    key(&mut app, KeyCode::Enter, false);
    app.update();
    assert!(app.world().resource::<Probe>().host.asking());
    key(&mut app, KeyCode::Enter, true);
    app.update();
    assert!(!app.world().resource::<Probe>().host.active());

    key(&mut app, KeyCode::Enter, false);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::KeyF);
    app.update();
    app.update();
    assert_eq!(app.world().resource::<Probe>().host.turns, 1);

    for focused in [false, true] {
        app.world_mut()
            .write_message(WindowEvent::WindowFocused(WindowFocused {
                window,
                focused,
            }));
    }
    key(&mut app, KeyCode::KeyM, false);
    app.update();
    key(&mut app, KeyCode::Enter, false);
    app.update();
    let probe = app.world().resource::<Probe>();
    assert!(!probe.host.active() && !probe.host.asking());
    assert_eq!(probe.host.turns, 1);

    let mut pad = Gamepad::default();
    pad.digital_mut().press(GamepadButton::South);
    app.world_mut().spawn(pad);
    app.update();
    assert_eq!(app.world().resource::<Probe>().host.turns, 2);
}
