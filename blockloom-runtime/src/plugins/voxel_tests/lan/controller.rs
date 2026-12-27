//! Exercise the exported project's bindings through Bevy, a guest and the LAN host.
use super::*;
use bevy::input::gamepad::GamepadButton as Button;
use std::path::PathBuf;

fn controller(guest: &mut Guest) -> Entity {
    let app = &mut guest.app;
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

fn hold(guest: &mut Guest, pad: Entity, buttons: &[Button]) {
    let mut gamepad = guest.app.world_mut().get_mut::<Gamepad>(pad).unwrap();
    for button in Button::all() {
        if buttons.contains(&button) {
            gamepad.digital_mut().press(button);
        } else {
            gamepad.digital_mut().release(button);
        }
    }
}

#[track_caller]
fn advance(host: &mut App, guests: &mut [Guest], until: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(12);
    loop {
        for guest in &mut *guests {
            guest.update();
        }
        blockloom_core::sense::publish(Default::default());
        host.update();
        if until(host) {
            return;
        }
        assert!(
            Instant::now() < end,
            "guest action timed out, pilot {}, joints {}, edit {}",
            pilot(host),
            query(host, "assembly_joints", json!({})),
            query(host, "last_edit", json!({}))
        );
        std::thread::sleep(Duration::from_millis(3));
    }
}

fn pilot(host: &App) -> Value {
    query(host, "pilot_status", json!({}))
}

#[test]
#[ignore = "needs a fresh signed-dock --lan --lift export and an empty BLOCKLOOM_DATA_DIR"]
fn exported_guest_controllers_drive_and_release_one_lift() {
    let directory = PathBuf::from(std::env::var_os("BLOCKLOOM_DATA_DIR").unwrap());
    assert!(
        !directory.as_os_str().is_empty()
            && (!directory.exists() || directory.read_dir().unwrap().next().is_none())
    );
    let pack = PathBuf::from(std::env::var_os("BLOCKLOOM_DOCK_GAME").unwrap());
    assert!(pack.join("game.pack").is_file());
    crate::api::link_plugin(ID, blockloom_voxel::blockloom_plugin_entry_v1);
    blockloom_core::value::register_blockloom_operators();
    let launch = crate::player::Launch::player(&pack);
    let mut host = crate::lan::dedicated::host(launch.into_engine(), Mode::ThreeD, 60.);
    host.update();
    let e = host.world().non_send::<Engine>();
    assert_eq!(e.plugins.start_error, None);
    assert!(e.project.multiplayer.enabled && e.project.multiplayer.max_guests == 2);
    let actions = &e.project.settings.input.actions;
    let action = |name| actions.iter().find(|a| a.name == name).unwrap();
    let shoulder = blockloom_core::input::InputBinding::GamepadButton {
        button: "righttrigger".into(),
    };
    assert!(action("Edit lift boards").bindings.contains(&shoulder));
    assert!(!action("Fire").bindings.contains(&shoulder));
    open(&mut host);
    let mut guests = [Guest::join(&host), Guest::join(&host)];
    let a = controller(&mut guests[0]);
    let b = controller(&mut guests[1]);
    wait_for(&mut host, &mut guests, |gs| gs.iter().all(Guest::ready));
    hold(&mut guests[0], a, &[Button::Select]);
    advance(&mut host, &mut guests, |h| {
        query(h, "world.save", json!({}))["state"]["assemblies"][1]["seats"][0]["joint"] == 1
    });
    hold(&mut guests[0], a, &[Button::North]);
    advance(&mut host, &mut guests, |h| pilot(h)["seated"] == true);
    let driver = pilot(&host);
    hold(&mut guests[0], a, &[Button::RightTrigger2]);
    hold(&mut guests[1], b, &[Button::North, Button::LeftTrigger2]);
    let settled = driver["tick"].as_u64().unwrap() + 90;
    advance(&mut host, &mut guests, |h| {
        let status = pilot(h);
        status["tick"].as_u64().is_some_and(|t| t >= settled) && status["blocked"] == true
    });
    let stopped = pilot(&host);
    assert_eq!(stopped["actor"], driver["actor"]);
    assert_eq!(stopped["lease"], driver["lease"]);
    assert!(
        (10.0..21.0).contains(&stopped["position"].as_f64().unwrap()),
        "{stopped}"
    );
    hold(&mut guests[1], b, &[]);
    hold(
        &mut guests[0],
        a,
        &[
            Button::RightTrigger2,
            Button::RightTrigger,
            Button::LeftTrigger,
        ],
    );
    advance(&mut host, &mut guests, |h| {
        pilot(h)["position"].as_f64().unwrap_or_default() > 42.
    });
    let state = query(&host, "world.save", json!({}));
    assert_eq!(state["state"]["assemblies"][1]["shape_revision"], 3);
    hold(&mut guests[0], a, &[Button::LeftTrigger2]);
    advance(&mut host, &mut guests, |h| {
        pilot(h)["position"].as_f64().is_some_and(|p| p < 2.)
    });
    hold(&mut guests[0], a, &[Button::RightThumb]);
    advance(&mut host, &mut guests, |h| pilot(h)["seated"] == false);
    hold(&mut guests[0], a, &[]);
    hold(&mut guests[1], b, &[Button::North]);
    advance(&mut host, &mut guests, |h| pilot(h)["seated"] == true);
    let other = pilot(&host);
    assert_ne!(other["actor"], driver["actor"]);
    assert_ne!(other["lease"], driver["lease"]);
    hold(&mut guests[1], b, &[Button::RightTrigger2]);
    advance(&mut host, &mut guests, |h| {
        pilot(h)["position"].as_f64().unwrap_or_default() > 12.
    });
    hold(&mut guests[1], b, &[]);
    advance(&mut host, &mut guests, |h| pilot(h)["timed_out"] == true);
    assert_eq!(pilot(&host)["mode"], "off");
    crate::lan::close(&mut host.world_mut().non_send_mut::<Engine>());
}
