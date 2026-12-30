//! Exercise the exported project's bindings through Bevy, a guest and the LAN host.
use super::super::packed;
use super::*;
use bevy::input::gamepad::GamepadButton as Button;

const HOST_HZ: u32 = 60;

fn controller(guest: &mut Guest) -> Entity {
    packed::controller(&mut guest.app)
}

fn hold(guest: &mut Guest, pad: Entity, buttons: &[Button]) {
    packed::hold(&mut guest.app, pad, buttons);
}

#[track_caller]
fn advance(host: &mut App, guests: &mut [Guest], until: impl Fn(&App) -> bool) {
    // The headless host advances one fixed tick per update. Bound the simulated action and real I/O separately.
    let started = Instant::now();
    let mut ticks = 0;
    loop {
        for guest in &mut *guests {
            guest.update();
        }
        blockloom_core::sense::publish(Default::default());
        host.update();
        ticks += 1;
        if until(host) {
            return;
        }
        let elapsed = started.elapsed();
        assert!(
            ticks < 12 * HOST_HZ && elapsed < Duration::from_secs(60),
            "guest action timed out after {ticks} ticks in {elapsed:?}, pilot {}, joints {}, edit {}",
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

fn workshop(path: &str, shoulder_action: &str) -> App {
    let launch = packed::launch(path);
    let mut host =
        crate::lan::plugin_server::host(launch.into_engine(), Mode::ThreeD, f64::from(HOST_HZ));
    host.update();
    let e = host.world().non_send::<Engine>();
    assert_eq!(e.plugins.start_error, None);
    assert!(e.project.multiplayer.enabled && e.project.multiplayer.max_guests == 2);
    let actions = &e.project.settings.input.actions;
    let action = |name| actions.iter().find(|a| a.name == name).unwrap();
    let shoulder = blockloom_core::input::InputBinding::GamepadButton {
        button: "righttrigger".into(),
    };
    assert!(action(shoulder_action).bindings.contains(&shoulder));
    assert!(!action("Fire").bindings.contains(&shoulder));
    open(&mut host);
    host
}

#[test]
#[ignore = "needs a fresh signed-dock --lan --lift export and an empty BLOCKLOOM_DATA_DIR"]
fn exported_guest_controllers_drive_and_release_one_lift() {
    let mut host = workshop("BLOCKLOOM_DOCK_GAME", "Edit lift boards");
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

#[test]
#[ignore = "needs a fresh signed-dock --lan --stepper export and an empty BLOCKLOOM_DATA_DIR"]
fn exported_walker_stops_at_a_wall_and_changes_pilots_over_lan() {
    let mut host = workshop("BLOCKLOOM_STEPPER_GAME", "Block runner");
    let mut guests = vec![Guest::join(&host)];
    let a = controller(&mut guests[0]);
    wait_for(&mut host, &mut guests, |gs| gs[0].ready());
    let first = crate::lan::status(host.world().non_send::<Engine>()).guests[0];
    guests.push(Guest::join(&host));
    let b = controller(&mut guests[1]);
    wait_for(&mut host, &mut guests, |gs| gs.iter().all(Guest::ready));

    let x = |h: &App| {
        query(h, "assemblies", json!({}))["assemblies"][0]["position"][0]
            .as_f64()
            .unwrap()
    };
    let parked = |h: &App| {
        let live = query(h, "assembly_joints", json!({}));
        let drives = live["joints"].as_array().unwrap();
        drives.len() == 4
            && drives.iter().all(|j| {
                j["motor"]["mode"] == "off" && j["motor"]["max_force"].as_f64().unwrap() > 0.
            })
    };
    hold(&mut guests[0], a, &[Button::Select]);
    advance(&mut host, &mut guests, parked);
    hold(&mut guests[0], a, &[Button::North, Button::RightTrigger]);
    advance(&mut host, &mut guests, |h| pilot(h)["seated"] == true);
    let driver = pilot(&host);
    assert_eq!(driver["links"], json!([2, 3, 4]));
    let actor_id = |name: &str| {
        let e = host.world().non_send::<Engine>();
        e.project
            .actors
            .iter()
            .find(|actor| actor.name == name)
            .unwrap()
            .id
            .clone()
    };
    assert_eq!(driver["actor"], actor_id("Walker 2"));
    let second = actor_id("Walker 3");
    hold(&mut guests[0], a, &[Button::RightTrigger2]);
    hold(&mut guests[1], b, &[Button::North, Button::LeftTrigger2]);
    advance(&mut host, &mut guests, |h| !parked(h));
    advance(&mut host, &mut guests, parked);
    let stopped = pilot(&host);
    assert_eq!(stopped["actor"], driver["actor"]);
    assert_eq!(stopped["lease"], driver["lease"]);
    assert_eq!(stopped["timed_out"], false);
    assert!((x(&host) - 5.5).abs() < 0.1);

    hold(&mut guests[1], b, &[]);
    hold(&mut guests[0], a, &[Button::LeftTrigger]);
    let clear = stopped["tick"].as_u64().unwrap() + 18;
    advance(&mut host, &mut guests, |h| {
        pilot(h)["tick"].as_u64().unwrap() >= clear
    });
    hold(&mut guests[0], a, &[Button::RightTrigger2]);
    advance(&mut host, &mut guests, |h| x(h) > 6.25);
    assert!(!parked(&host));
    crate::lan::kick(&mut host.world_mut().non_send_mut::<Engine>(), first);
    guests.remove(0);
    advance(&mut host, &mut guests, |h| {
        parked(h) && pilot(h)["seated"] == false
    });

    guests.push(Guest::join(&host));
    // Give the returning guest an idle pad so it cannot sample the other client's buttons.
    controller(&mut guests[1]);
    wait_for(&mut host, &mut guests, |gs| {
        gs.iter_mut().all(|g| {
            g.ready()
                && g.member("assembly/1").is_some_and(|(_, _, p)| p.x > 6.)
                && (2..=5).all(|id| g.member(&format!("assembly/{id}")).is_some())
        })
    });
    hold(&mut guests[0], b, &[Button::North]);
    advance(&mut host, &mut guests, |h| pilot(h)["seated"] == true);
    let other = pilot(&host);
    assert_eq!(other["actor"], second);
    assert_ne!(other["lease"], driver["lease"]);
    hold(&mut guests[0], b, &[Button::LeftTrigger2]);
    let start = x(&host);
    advance(&mut host, &mut guests, |h| x(h) < start - 0.55);
    hold(&mut guests[0], b, &[]);
    advance(&mut host, &mut guests, parked);
    assert_eq!(pilot(&host)["timed_out"], false);
    hold(&mut guests[0], b, &[Button::RightThumb]);
    advance(&mut host, &mut guests, |h| pilot(h)["seated"] == false);
    crate::lan::close(&mut host.world_mut().non_send_mut::<Engine>());
}
