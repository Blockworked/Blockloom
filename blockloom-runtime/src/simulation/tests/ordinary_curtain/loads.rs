//! A frame-time result is only meaningful if the authored workload stayed live.
use super::*;

#[test]
#[ignore = "generate cloth_lab --loads and set BLOCKLOOM_CLOTH_LOADS"]
fn each_profile_pack_drives_all_its_actors() {
    blockloom_core::init();
    let dir = PathBuf::from(std::env::var_os("BLOCKLOOM_CLOTH_LOADS").unwrap());
    for n in [1, 10, 50] {
        let mut reference = None;
        for mode in ["empty", "flat", "rigid", "6", "10", "14"] {
            let file = format!("curtain-{n}-{mode}.pack");
            let pack = GamePack::read(&dir.join(&file)).unwrap();
            let rail = pack
                .project
                .actors
                .iter()
                .find(|a| a.name == "Rail")
                .unwrap()
                .id
                .clone();
            let ids: Vec<_> = pack
                .project
                .actors
                .iter()
                .filter(|a| a.name.starts_with("Sheet "))
                .map(|a| a.id.clone())
                .collect();
            assert_eq!(ids.len(), if mode == "empty" { 0 } else { n });
            let mut app = play(pack.project);
            let side = mode.parse::<usize>().ok();
            let soft = if side.is_some() { n } else { 0 };
            let solid = if mode == "rigid" { n } else { soft };
            let mut trajectory = Vec::new();
            let mut moved = vec![false; soft];
            for tick in 1..=128 {
                advance(&mut app);
                let z = pose(&app, &rail).translation.z;
                trajectory.push(z);
                assert_eq!(app.world().non_send::<Engine>().contact_ticks, tick);
                for (i, id) in ids.iter().enumerate() {
                    let actual = if let Some(side) = side {
                        let f = frame(&app, id);
                        assert_eq!(f.tick, tick);
                        assert_eq!(f.current.len(), side * side);
                        let s = &surface(&app, id).spec;
                        assert_eq!(s.pins.len(), side);
                        assert!(
                            s.pins
                                .iter()
                                .all(|&pin| (f.current[pin as usize].z - z).abs() < 1e-4)
                        );
                        moved[i] |= f.current[side - 1].z.abs() > 0.001;
                        continue;
                    } else if mode == "rigid" {
                        let entity = who(&app, id);
                        let bodies = physical(&mut app);
                        let handle = bodies.entity2body()[&entity];
                        bodies.bodies[handle].translation().z
                    } else {
                        pose(&app, id).translation.z
                    };
                    let expected = if mode == "rigid" { z } else { 0. };
                    assert!(
                        (actual - expected).abs() < 1e-4,
                        "{file} sheet {i} at {tick} has z {actual}, expected {expected}"
                    );
                }
                if tick == 1 || tick == 128 {
                    assert_eq!(counts(&mut app), [soft, solid, solid], "{file}");
                }
            }
            assert!(moved.into_iter().all(|yes| yes), "{file}");
            assert!(trajectory.iter().copied().fold(0., f32::max) > 0.059);
            assert_eq!(
                &trajectory,
                reference.get_or_insert_with(|| trajectory.clone())
            );
            eprintln!("{file} completed 128 fixed steps with {soft} soft bodies");
        }
    }
}
