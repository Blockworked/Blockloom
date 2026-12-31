use super::*;
use crate::blocks::{ListDef, ListItem};

// The declared point stays on the face even if a different region pierces the load.
fn clasp(profile: Profile) -> (Book, Rig, Project) {
    let (mut book, mut rig, mut game) = example(profile);
    rig.roles.get_mut("limb").unwrap().function = Function::Contact;
    let flat = profile == Profile::Planar;
    let mut load = Actor::new(
        "Handle",
        if flat {
            Visual::Rect {
                color: "#aabbcc".into(),
                size: [30., 10.],
            }
        } else {
            Visual::Cuboid {
                color: "#aabbcc".into(),
                size: [0.3, 0.1, 0.1],
            }
        },
    );
    load.components.placement_mut().position[1] = if flat { -15. } else { -0.15 };
    rig.bind("parcel", Function::Cargo, None, load.id.clone())
        .unwrap();
    let lib = game.physics.materials.clone();
    let id = game.add_actor(load);
    game.active_scene_mut()
        .add_collider(&id, ColliderSpec::from_look(), &lib)
        .unwrap();
    book.contacts.push(Contact {
        part: "limb".into(),
        point: [0., -10., 0.],
        target: "parcel".into(),
        face: [0., 5., 0.],
        first: 0,
        last: 0,
    });
    (book, rig, game)
}

#[test]
fn a_contact_point_does_not_license_a_second_layer_to_pierce_the_handle() {
    for profile in [Profile::Smooth, Profile::Planar] {
        let (mut book, rig, game) = clasp(profile);
        book.bake(&game, &rig).unwrap();
        book.parts.get_mut("limb").unwrap().layers.push(Layer {
            name: "Spur".into(),
            bend: None,
            region: 0,
            rings: vec![
                [6., -7., 0., 1.5, 2.],
                [9., -8., 0., 6., 2.],
                [12., -7., 0., 2., 2.],
            ],
        });
        assert!(
            book.bake(&game, &rig)
                .err()
                .unwrap()
                .contains("limb enters the clearance envelope of parcel at key 0")
        );
    }
}

#[test]
fn an_unrelated_link_cannot_cross_the_cargo_between_keys() {
    let (mut book, mut rig, mut game) = clasp(Profile::Smooth);
    let mut edge = Actor::new(
        "Finger",
        Visual::Sphere {
            radius: 0.02,
            color: "#456789".into(),
        },
    );
    edge.components.placement_mut().position = [-0.45, -0.15, 0.];
    edge.graph.lists.push(ListDef {
        name: "X".into(),
        items: vec![ListItem::Number(-0.45), ListItem::Number(0.45)],
        editor_visible: false,
        editor_x: 0,
        editor_y: 0,
    });
    rig.bind("finger", Function::Limb, None, edge.id.clone())
        .unwrap();
    let lib = game.physics.materials.clone();
    let id = game.add_actor(edge);
    game.active_scene_mut()
        .add_collider(&id, ColliderSpec::from_look(), &lib)
        .unwrap();
    book.parts
        .insert("finger".into(), Surface::plain([4.; 3], [40, 50, 60]));
    let reason = book.bake(&game, &rig).err().unwrap();
    assert!(
        reason.contains("finger enters the clearance envelope of parcel at key 0"),
        "{reason}"
    );
    game.actor_mut(&id)
        .unwrap()
        .components
        .placement_mut()
        .position[2] = 0.15;
    book.bake(&game, &rig).unwrap();
}
