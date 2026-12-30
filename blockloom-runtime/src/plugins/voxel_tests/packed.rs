//! Read a real exported game and feed its project bindings through Bevy.
use super::*;
use bevy::input::gamepad::GamepadButton as Button;
use std::path::PathBuf;

pub(super) fn controller(app: &mut App) -> Entity {
    app.init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<bevy::input::touch::Touches>()
        .add_message::<bevy::input::mouse::MouseMotion>()
        .add_message::<bevy::window::WindowFocused>()
        // Both clients share a thread. Refresh each pad before that client's fixed input sample.
        .add_systems(PreUpdate, crate::world::publish_sensors);
    let world = app.world_mut();
    world.non_send_mut::<Engine>().window_focused = true;
    world.spawn((Window::default(), bevy::window::PrimaryWindow));
    world.spawn(Gamepad::default()).id()
}

pub(super) fn hold(app: &mut App, pad: Entity, buttons: &[Button]) {
    let mut gamepad = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
    // Headless worlds lack Bevy's input plugin. Clear old edges so a release cannot replay a tap.
    gamepad.digital_mut().clear();
    for button in Button::all() {
        if buttons.contains(&button) {
            gamepad.digital_mut().press(button);
        } else {
            gamepad.digital_mut().release(button);
        }
    }
}

pub(super) fn launch(path: &str) -> crate::player::Launch {
    let directory = PathBuf::from(std::env::var_os("BLOCKLOOM_DATA_DIR").unwrap());
    assert!(
        !directory.as_os_str().is_empty()
            && (!directory.exists() || directory.read_dir().unwrap().next().is_none())
    );
    let pack = PathBuf::from(std::env::var_os(path).unwrap());
    assert!(pack.join("game.pack").is_file());
    crate::api::link_plugin(ID, blockloom_voxel::blockloom_plugin_entry_v1);
    blockloom_core::value::register_blockloom_operators();
    crate::player::Launch::player(&pack)
}

#[test]
#[ignore = "needs a native Hex crossing export and an empty BLOCKLOOM_DATA_DIR"]
fn exported_crossing_accepts_one_move_per_pad_press() {
    use Button::{
        DPadLeft, DPadRight, East, LeftThumb, North, RightThumb, RightTrigger, South, West,
    };
    use blockloom_core::value::Evaluated;
    use std::time::Duration;

    let engine = launch("BLOCKLOOM_CROSSING_GAME").into_engine();
    let mut app = crate::simulation::headless_server(engine, Mode::ThreeD, 60., |_| {});
    app.init_resource::<Assets<StandardMaterial>>().add_systems(
        Update,
        crate::plugin_meshes::sync.after(crate::world::RebuildSet),
    );
    let pad = controller(&mut app);
    for _ in 0..5 {
        app.update();
    }
    let log = |app: &App| {
        let e = app.world().non_send::<Engine>();
        assert_eq!(e.plugins.start_error, None);
        let value = e.save_data.actors.values().find_map(|a| a.get("Crossing"));
        match value {
            Some(Evaluated::Text(s)) => s.clone(),
            _ => panic!("missing board save {value:?}"),
        }
    };
    let tap = |app: &mut App, button| {
        // Vary the number of fixed steps sharing an input frame.
        for (held, ms) in [(true, 7), (true, 39), (true, 18), (false, 25)] {
            app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(ms),
            ));
            hold(
                app,
                pad,
                if held {
                    std::slice::from_ref(&button)
                } else {
                    &[]
                },
            );
            app.update();
        }
    };
    for key in [
        RightTrigger,
        South,
        DPadRight,
        RightThumb,
        LeftThumb,
        East,
        West,
        West,
        South,
    ] {
        tap(&mut app, key);
    }
    let prefix = "crossing/1|0 move 1 -4 2 -3 1|1 paint -2 1 0|2 paint -2 1 1|3 paint -2 1 2|4 bridge|5 bridge";
    assert_eq!(log(&app), prefix);
    for key in [North, DPadRight, East, South, North] {
        tap(&mut app, key);
    }
    assert_eq!(log(&app), prefix);
    for key in [
        DPadLeft,
        DPadRight,
        DPadRight,
        South,
        DPadRight,
        DPadRight,
        South,
        RightTrigger,
        RightTrigger,
        South,
        RightTrigger,
        South,
    ] {
        tap(&mut app, key);
    }
    assert_eq!(
        log(&app),
        format!(
            "{prefix}|6 move 3 -3 1 -3 2 -2 2 -1 1|7 move 3 -1 1 0 1 1 1|8 move 2 1 1 2 0 3 -1|9 move 1 3 -1 4 -2"
        )
    );
}
