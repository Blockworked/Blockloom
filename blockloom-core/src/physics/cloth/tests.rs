use super::*;
use crate::components::ActorComponent;
use crate::pack::{
    GamePack, validate_continuous_portals, validate_native_physics, validate_native_physics_target,
};
use crate::physics::{ColliderShape, ColliderSpec, PhysicsPlan};
use crate::project::Project;
use glam::Vec3;

fn curtain_project() -> Project {
    let mut project = Project::starter("Curtain", Mode::ThreeD);
    project.actors.clear();
    let mut rod = Actor::blank("Rod", Mode::ThreeD);
    rod.id = "rail".into();
    project.add_actor(rod);
    let mut curtain = Actor::blank("Canvas", Mode::ThreeD);
    curtain.id = "sheet".into();
    curtain
        .components
        .insert(ActorComponent::DeformableSurface {
            surface: DeformableSurface {
                target: "rail".into(),
                ..Default::default()
            },
        });
    project.add_actor(curtain);
    project
}

fn surface_mut(project: &mut Project) -> &mut DeformableSurface {
    let cloth = &mut project.actor_mut("sheet").unwrap().components;
    let Some(ActorComponent::DeformableSurface { surface }) = cloth.get_mut("DeformableSurface")
    else {
        panic!("missing cloth");
    };
    surface
}

#[test]
fn grid_is_top_centred_column_major_and_uses_rapier_surface_order() {
    let mut cloth = DeformableSurface::default();
    assert_eq!(cloth.pins, vec![0, 10, 20, 30, 40, 50, 60, 70, 80, 90]);
    for grid in [[6, 6], [6, 14], [10, 10], [11, 7], [14, 14]] {
        cloth.grid = grid;
        cloth.pins = cloth.top();
        cloth.validate().unwrap();
        let [cols, rows] = grid;
        assert_eq!(cloth.pins.len(), cols as usize);
        assert_eq!(cloth.rest(0), [-0.475, 0., 0.]);
        assert!(
            Vec3::from(cloth.rest(cols * rows - 1)).distance(Vec3::new(0.475, -0.95, 0.)) < 1e-6
        );
        assert!(cloth.pins.iter().all(|&index| cloth.rest(index)[1] == 0.));
        let faces = cloth.triangles();
        assert_eq!(faces.len(), (2 * (cols - 1) * (rows - 1)) as usize);
        assert_eq!(faces[0], [0, rows, rows + 1]);
        assert_eq!(faces[1], [0, rows + 1, 1]);
        assert_eq!(faces[2], [1, rows + 1, 2]);
        assert_eq!(faces[3], [rows + 1, rows + 2, 2]);
        assert_eq!(faces[(2 * rows - 2) as usize], [rows, rows * 2, rows + 1]);
        let mut area = 0.;
        for face in faces {
            assert!(face.iter().all(|&index| index < cols * rows));
            let [p, q, r] = face.map(|index| Vec3::from(cloth.rest(index)));
            let cross = (q - p).cross(r - p);
            assert!(cross.z < 0.);
            area -= cross.z * 0.5;
        }
        assert!((area - 0.95 * 0.95).abs() < 5e-6);
    }
}

#[test]
fn recipe_rejects_invalid_geometry_mass_pins_and_rates_before_install() {
    let valid = DeformableSurface::default();
    let reject = |change: fn(&mut DeformableSurface)| {
        let mut bad = valid.clone();
        change(&mut bad);
        assert!(bad.validate().is_err(), "{bad:?}");
    };
    reject(|s| s.version = 2);
    reject(|s| s.grid = [5, 10]);
    reject(|s| s.grid = [12, 15]);
    reject(|s| s.grid = [u32::MAX, 0]);
    reject(|s| s.size[0] = -1.);
    reject(|s| s.size[1] = f32::NAN);
    reject(|s| s.density = 0.);
    reject(|s| s.density = f32::INFINITY);
    reject(|s| s.margin = 0.);
    reject(|s| s.margin = f32::NAN);
    reject(|s| s.damping = -0.1);
    reject(|s| s.wind[0] = f32::NAN);
    reject(|s| s.pins = vec![10, 40, 10]);
    reject(|s| s.pins = (0..100).collect());
    reject(|s| s.pins = vec![100]);
    reject(|s| s.layer = 32);
    reject(|s| s.color = "#badXYZ".into());
    reject(|s| s.target = " rail".into());
    let free = DeformableSurface {
        pins: Vec::new(),
        damping: 0.,
        mask: 0,
        ..valid
    };
    free.validate().unwrap();
    let corrupt = DeformableSurface {
        grid: [u32::MAX, 0],
        ..free
    };
    assert!(corrupt.triangles().is_empty());
    assert!(corrupt.top().is_empty());
}

#[test]
fn revision_covers_all_authored_fields_and_survives_serialization() {
    let original = DeformableSurface::default();
    let bytes = serde_json::to_vec(&original).unwrap();
    let copy: DeformableSurface = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(copy.revision(), original.revision());
    let changed = |edit: fn(&mut DeformableSurface)| {
        let mut other = copy.clone();
        edit(&mut other);
        assert_ne!(other.revision(), original.revision());
    };
    changed(|s| s.version += 1);
    changed(|s| s.size[0] += 0.1);
    changed(|s| s.grid[1] += 1);
    changed(|s| s.density += 0.1);
    changed(|s| s.margin += 0.001);
    changed(|s| s.damping += 0.1);
    changed(|s| s.wind[2] += 0.1);
    changed(|s| s.pins.clear());
    changed(|s| s.target = "rail".into());
    changed(|s| s.layer = 1);
    changed(|s| s.mask = 0);
    changed(|s| s.color = "#abc123".into());
    changed(|s| s.checker = false);
}

#[test]
fn layer_bit_and_mask_preserve_the_project_matrix() {
    let mut layers = crate::physics::LayerSettings::default();
    layers.set_collides(Mode::ThreeD, 1, 32, false).unwrap();
    for index in [0, 31] {
        let cloth = DeformableSurface {
            layer: index,
            mask: 0x8000_0003,
            ..Default::default()
        };
        cloth.validate().unwrap();
        let bits = cloth.filter().groups(&layers, Mode::ThreeD, false);
        assert_eq!(bits.memberships, 1 << index);
        assert_eq!(bits.filter, bits.memberships | 2);
    }
}

#[test]
fn cloth_owns_no_rigid_proxy_and_its_pins_require_a_live_distinct_actor() {
    let mut project = curtain_project();
    validate_continuous_portals(&project).unwrap();
    let plan = PhysicsPlan::build(&project.actors, Mode::ThreeD, &project.physics);
    assert!(plan.is_runnable() && plan.is_empty());
    let reject = |edit: fn(&mut Project)| {
        let mut bad = project.clone();
        edit(&mut bad);
        assert!(validate_native_physics(&bad).is_err(), "{bad:?}");
        assert!(!PhysicsPlan::build(&bad.actors, bad.world.mode, &bad.physics).is_runnable());
    };
    reject(|p| p.world.mode = Mode::TwoD);
    reject(|p| surface_mut(p).target = "Rod".into());
    reject(|p| surface_mut(p).target = "sheet".into());
    reject(|p| {
        p.remove_actor("rail");
    });
    reject(|p| {
        p.actor_mut("rail")
            .unwrap()
            .components
            .insert(ActorComponent::DeformableSurface {
                surface: Default::default(),
            });
    });
    reject(|p| {
        let duplicate = p.actor("rail").unwrap().clone();
        p.actors.push(duplicate);
    });
    reject(|p| {
        p.actor_mut("sheet").unwrap().components.set_parent("rail");
    });
    reject(|p| {
        p.actor_mut("rail").unwrap().components.set_parent("sheet");
    });
    reject(|p| {
        p.actor_mut("rail")
            .unwrap()
            .components
            .placement_mut()
            .stretch[0] = 0.9
    });
    reject(|p| {
        p.actor_mut("sheet")
            .unwrap()
            .components
            .placement_mut()
            .scale = 2.
    });
    reject(|p| {
        p.actor_mut("sheet")
            .unwrap()
            .components
            .placement_mut()
            .rotation[2] = f32::INFINITY
    });
    reject(|p| {
        p.actor_mut("sheet")
            .unwrap()
            .components
            .set_physics(Default::default());
    });
    reject(|p| {
        p.actor_mut("sheet")
            .unwrap()
            .components
            .insert(ActorComponent::Rigidbody {
                rigidbody: Default::default(),
            });
    });
    reject(|p| {
        p.actor_mut("sheet")
            .unwrap()
            .components
            .insert(ActorComponent::Collider {
                collider: ColliderSpec::new(ColliderShape::Sphere { radius: 0.1 }),
            });
    });
    reject(|p| {
        p.actor_mut("sheet")
            .unwrap()
            .components
            .0
            .push(ActorComponent::DeformableSurface {
                surface: Default::default(),
            });
    });
    for kind in [
        crate::scene::BodyKind::Kinematic,
        crate::scene::BodyKind::Dynamic,
    ] {
        project
            .actor_mut("rail")
            .unwrap()
            .components
            .set_physics(crate::scene::Physics {
                body: kind,
                ..Default::default()
            });
        validate_native_physics(&project).unwrap();
    }
}

#[test]
fn duplicating_a_scene_rebinds_pins_to_the_copy_and_keeps_the_look() {
    let mut project = curtain_project();
    let original = project.active_scene.clone();
    let visual = project.actor("sheet").unwrap().visual().cloned();
    let component = project
        .actor("sheet")
        .unwrap()
        .components
        .get("DeformableSurface")
        .unwrap();
    assert!(
        crate::registry::set_component_property(component, "surface.damping", 0.into()).is_err()
    );
    let duplicate = project.duplicate_scene(&original).unwrap();
    validate_native_physics(&project).unwrap();
    let sheet = project.actors.iter().find(|a| a.name == "Canvas").unwrap();
    let target = &sheet.components.deformable_surface().unwrap().target;
    assert_ne!(target, "rail");
    assert_eq!(project.actor(target).unwrap().name, "Rod");
    assert_eq!(sheet.visual(), visual.as_ref());
    let edited = project
        .scene_mut(&duplicate)
        .unwrap()
        .actors
        .iter_mut()
        .find(|a| a.name == "Canvas")
        .unwrap();
    assert!(edited.components.remove("DeformableSurface"));
    assert_eq!(edited.visual(), visual.as_ref());
    assert_eq!(
        project
            .scene(&original)
            .unwrap()
            .actor("sheet")
            .unwrap()
            .components
            .deformable_surface()
            .unwrap()
            .target,
        "rail"
    );
}

#[test]
fn pack_and_clock_agree_at_the_smallest_affordable_spacing() {
    let mut project = curtain_project();
    project.world.fixed_rate = 30.;
    let spec = surface_mut(&mut project);
    spec.grid = [6, 14];
    spec.size = [0.95, 0.077];
    spec.pins = spec.top();
    assert_eq!(spec.interval_limit(1. / 30.).unwrap(), (1. / 120.) / 12.);
    validate_native_physics(&project).unwrap();
    surface_mut(&mut project).size[1] = 0.07;
    let message = validate_native_physics(&project).unwrap_err();
    assert!(message.contains("Canvas") && message.contains("event budget"));
    let pack = GamePack::new(project.clone());
    let encoded = serde_json::to_string(&pack).unwrap();
    assert!(GamePack::from_json(&encoded, "fine grid").is_err());
    project.world.fixed_rate = 60.;
    validate_native_physics(&project).unwrap();
}

#[test]
fn only_native_cloth_packs_use_eight_and_incompatible_targets_fail_early() {
    let mut project = curtain_project();
    let mut pack = GamePack::new(project.clone());
    assert_eq!(pack.pack, 8);
    let json = serde_json::to_string(&pack).unwrap();
    let loaded = GamePack::from_json(&json, "curtain").unwrap();
    assert_eq!(pack.project, loaded.project);
    let mut living = project.clone();
    living.living.enabled = true;
    let combined = GamePack::new(living);
    assert_eq!(combined.pack, 8);
    let json = serde_json::to_string(&combined).unwrap();
    assert_eq!(
        GamePack::from_json(&json, "living curtain").unwrap(),
        combined
    );
    for version in [1, 5, 6, 7] {
        pack.pack = version;
        assert!(GamePack::from_json(&serde_json::to_string(&pack).unwrap(), "downgrade").is_err());
    }
    pack.pack = 8;
    pack.multiplayer_content = Some("a".repeat(64));
    assert!(GamePack::from_json(&serde_json::to_string(&pack).unwrap(), "network").is_err());
    for hz in [30., 60., 120.] {
        project.world.fixed_rate = hz;
        validate_native_physics(&project).unwrap();
    }
    for hz in [29.99, 120.1, f32::NAN] {
        project.world.fixed_rate = hz;
        assert!(validate_native_physics(&project).is_err());
    }
    project.world.fixed_rate = 60.;
    project.add_scene("Menu", Some(Mode::TwoD));
    assert!(
        validate_native_physics_target(&project, false)
            .unwrap_err()
            .contains("desktop")
    );
    project.multiplayer.enabled = true;
    assert!(
        validate_native_physics(&project)
            .unwrap_err()
            .contains("multiplayer")
    );
}

#[test]
fn cloth_requires_a_continuous_doorway_and_uses_the_higher_guard() {
    let mut project = crate::physics::sample::build("doorways", "Hall", Mode::ThreeD).unwrap();
    project
        .actors
        .extend(curtain_project().actors.iter().cloned());
    assert!(
        validate_native_physics(&project)
            .unwrap_err()
            .contains("doorway")
    );
    let hall = project
        .actors
        .iter_mut()
        .find(|a| a.name == "Hall")
        .unwrap();
    let Some(ActorComponent::Room { room }) = hall.components.get_mut("Room") else {
        panic!("missing room");
    };
    room.doorway_3d.continuous = Some(Default::default());
    validate_native_physics(&project).unwrap();
    assert!(crate::pack::has_continuous_portals(&project));
    assert!(crate::pack::has_native_physics(&project));
}

#[test]
fn cloth_autosave_round_trips_and_removal_restores_exact_original_versions() {
    use crate::project::{
        create_project, export_project, project_file, read_project, read_project_dir,
        save_project_parts,
    };
    for (portal, base) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
        let mut project = curtain_project();
        let cloth = project
            .actor("sheet")
            .unwrap()
            .components
            .get("DeformableSurface")
            .unwrap()
            .clone();
        project
            .actor_mut("sheet")
            .unwrap()
            .components
            .remove("DeformableSurface");
        if portal {
            let mut hall = crate::physics::sample::build("doorways", "Hall", Mode::ThreeD)
                .unwrap()
                .active_scene()
                .clone();
            let source = hall.actors.iter_mut().find(|a| a.name == "Hall").unwrap();
            let Some(ActorComponent::Room { room }) = source.components.get_mut("Room") else {
                panic!("missing hall");
            };
            room.doorway_3d.continuous = Some(Default::default());
            hall.name = "Hall".into();
            hall.path = "assets/scenes/Hall.blockscene".into();
            project.scenes.push(hall);
        }
        project.physics.schema_version = base;
        project.normalize();
        let temp = tempfile::tempdir().unwrap();
        let dir = create_project(&project, temp.path()).unwrap();
        let path = project_file(&dir);
        let bytes = std::fs::read(&path).unwrap();
        let original = serde_json::to_string(&project).unwrap();
        let original_pack = serde_json::to_string(&GamePack::new(project.clone())).unwrap();
        assert_eq!(
            GamePack::new(project.clone()).pack,
            if portal { 7 } else { 1 }
        );
        let save_delta = |before: &Project, after: &Project, index| {
            let change = crate::change::diff(before, after);
            assert_eq!(change.touches_index(), index);
            let mut undone = after.clone();
            change.apply(&mut undone, false);
            assert_eq!(&undone, before);
            change.apply(&mut undone, true);
            assert_eq!(&undone, after);
            let touched = change.touched_scenes().unwrap();
            save_project_parts(after, &dir, index, |scene| touched.contains(&scene.id)).unwrap();
            assert_eq!(&read_project_dir(&dir).unwrap(), after);
        };
        let mut enabled = project.clone();
        enabled.actor_mut("sheet").unwrap().components.insert(cloth);
        save_delta(&project, &enabled, true);
        let mut edited = enabled.clone();
        surface_mut(&mut edited).wind = [0., 0., 3.5];
        surface_mut(&mut edited).pins = vec![0, 90];
        save_delta(&enabled, &edited, false);
        let pack = GamePack::new(edited.clone());
        assert_eq!(pack.pack, 8);
        let built = temp.path().join("cloth.pack");
        pack.write(&built).unwrap();
        assert_eq!(GamePack::read(&built).unwrap(), pack);
        let export = temp.path().join("cloth.blockloom");
        export_project(&edited, &export).unwrap();
        assert_eq!(read_project(&export).unwrap(), edited);
        for file in [&path, &export] {
            let json: serde_json::Value =
                serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
            assert_eq!(json["physics"]["schema_version"], 3);
            assert_eq!(json["physics"]["portal_base_schema"], base);
        }
        let mut removed = edited.clone();
        removed
            .actor_mut("sheet")
            .unwrap()
            .components
            .remove("DeformableSurface");
        save_delta(&edited, &removed, true);
        assert_eq!(removed, project);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(serde_json::to_string(&removed).unwrap(), original);
        assert_eq!(
            serde_json::to_string(&GamePack::new(removed)).unwrap(),
            original_pack
        );
    }
}

#[test]
fn a_first_cloth_scene_cannot_outlive_an_unguarded_index() {
    use crate::project::{create_project, project_file, read_project_dir, save_scene_file};
    let mut project = curtain_project();
    project.physics.stamp();
    let temp = tempfile::tempdir().unwrap();
    let mut plain = project.clone();
    plain
        .actor_mut("sheet")
        .unwrap()
        .components
        .remove("DeformableSurface");
    let dir = create_project(&plain, temp.path()).unwrap();
    let path = project_file(&dir);
    let read =
        || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap();
    let mut expected = read();
    expected["physics"]["schema_version"] = 3.into();
    expected["physics"]["portal_base_schema"] = 1.into();
    // Simulate interruption after the scene write and before the final index.
    save_scene_file(&dir, project.active_scene()).unwrap();
    assert_eq!(read(), expected);
    assert_eq!(read_project_dir(&dir).unwrap(), project);
}
