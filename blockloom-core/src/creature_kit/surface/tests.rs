use super::{loft::Form, *};
use crate::{
    creature_kit::Function,
    physics::{ColliderSpec, cook::load::load_mesh},
    project::{Actor, Project},
    scene::{Mode, Visual},
};

fn example(profile: Profile) -> (Book, Rig, Project) {
    let mut rig = Rig {
        family: "workshop".into(),
        profile,
        motion: "slide.v1".into(),
        behavior: "test.v1".into(),
        roles: Default::default(),
    };
    let flat = profile == Profile::Planar;
    let mut game = Project::starter("Shapes", if flat { Mode::TwoD } else { Mode::ThreeD });
    game.actors.clear();
    game.physics.stamp();
    let a = Actor::new(
        "Leaf",
        if flat {
            Visual::Rect {
                color: "#AAAABB".into(),
                size: [40., 20.],
            }
        } else {
            Visual::Sphere {
                color: "#aaaaaa".into(),
                radius: 0.2,
            }
        },
    );
    rig.bind("limb", Function::Body, None, a.id.clone())
        .unwrap();
    let lib = game.physics.materials.clone();
    let id = game.add_actor(a);
    game.active_scene_mut()
        .add_collider(&id, ColliderSpec::from_look(), &lib)
        .unwrap();
    let mut s = Surface::plain([40., 20., 16.], [131, 23, 45]);
    s.materials[0].grain = Grain::Vane;
    s.stencil = Some(Stencil {
        ink: [255, 243, 211],
        locked: true,
        points: vec![[-4., -4.], [6., 1.], [-2., 4.], [-1., 1.]],
    });
    let mut book = Book::blank(&rig);
    book.parts.insert("limb".into(), s);
    (book, rig, game)
}

#[test]
fn material_detail_is_seeded_and_physical_stencil_ignores_anisotropic_size() {
    let (book, rig, project) = example(Profile::Smooth);
    let mut b = book.propose("limb", 39, Change::Detail).unwrap();
    let proposed = b.parts.get_mut("limb").unwrap();
    assert_eq!(proposed.layers, book.parts["limb"].layers);
    assert_eq!(proposed.materials, book.parts["limb"].materials);
    proposed.span = 135;
    proposed.height = 93;
    assert_eq!(proposed.stencil, book.parts["limb"].stencil);
    let source = Form::new(&book.parts["limb"], false).unwrap();
    let result = Form::new(proposed, false).unwrap();
    let mut changed = 0;
    let mut marked = 0;
    for x in -120..120 {
        for y in -50..50 {
            let p = Vec2::new(x as f32, y as f32) * 0.1;
            let ink = |form: &Form| form.sample(&form.strips[0], p, false);
            let (a, b) = (ink(&source), ink(&result));
            assert_eq!(a.y > 190., b.y > 190.);
            marked += usize::from(a.y > 190.);
            if a.y < 190. && a.distance(b) > 4. {
                changed += 1
            }
        }
    }
    assert!(changed > 3000 && marked > 2000);
    let a = b.bake(&project, &rig).unwrap();
    assert_eq!(a.assets, b.bake(&project, &rig).unwrap().assets);
    let mut smaller = b;
    smaller
        .parts
        .get_mut("limb")
        .unwrap()
        .stencil
        .as_mut()
        .unwrap()
        .points[1][0] = 100.;
    assert!(
        smaller
            .bake(&project, &rig)
            .err()
            .unwrap()
            .contains("leaves its host")
    );
}

#[test]
fn original_bytes_load_in_each_medium_and_glb_collision_has_the_same_asymmetric_bounds() {
    for profile in [Profile::Planar, Profile::Cubic, Profile::Smooth] {
        let (mut book, rig, game) = example(profile);
        book.parts.get_mut("limb").unwrap().layers[0].rings[4][0] += 8.;
        let bake = book.bake(&game, &rig).unwrap();
        let dir = tempfile::tempdir().unwrap();
        bake.write(&book, dir.path()).unwrap();
        verify(dir.path(), &bake.project, &rig, &load(dir.path()).unwrap()).unwrap();
        let (file, bytes) = bake.assets.first_key_value().unwrap();
        if profile == Profile::Planar {
            let img = image::load_from_memory(bytes).unwrap();
            assert!(img.width() > img.height());
            assert_eq!(
                bake.metrics.texture_bytes,
                (img.width() * img.height() * 4) as usize
            );
        } else {
            let mesh = load_mesh(file, bytes, &|_| None).unwrap();
            assert_eq!(mesh.indices.len(), bake.metrics.triangles * 3);
            let x: Vec<_> = mesh.positions.iter().map(|p| -p[0]).collect();
            assert!(x.iter().all(|&u| (-0.221..=0.291).contains(&u)));
            assert!(x.iter().any(|&u| u > 0.237));
            let (_, stats) = mesh.clean(0.00001).unwrap();
            assert!(stats.input_triangles > 0);
            assert_eq!(bake.metrics.texture_bytes == 0, profile == Profile::Cubic);
            assert_eq!(bake.metrics.filled_cells > 0, profile == Profile::Cubic);
        }
        fs::write(dir.path().join(file), b"replacement").unwrap();
        assert!(verify(dir.path(), &bake.project, &rig, &book).is_err());
    }
}

#[test]
fn reflected_mesh_and_column_samples_are_symmetric_and_triangles_point_out() {
    let (mut book, _, _) = example(Profile::Smooth);
    let s = book.parts.get_mut("limb").unwrap();
    s.layers[0].rings[2][2] = 4.;
    let a = Form::new(s, false).unwrap().sculpt().unwrap();
    let b = Form::new(s, true).unwrap().sculpt().unwrap();
    let mut near: Vec<_> = a
        .points()
        .map(|p| (p * 100.).round().as_ivec3().to_array())
        .collect();
    let mut far: Vec<_> = b
        .points()
        .map(|p| {
            (p * Vec3::new(100., 100., -100.))
                .round()
                .as_ivec3()
                .to_array()
        })
        .collect();
    near.sort();
    far.sort();
    assert!(near == far);
    assert!(a.facets(1.) == b.facets(-1.));
    assert!(a.outward() && b.outward());
    let mesh = load_mesh("slot.glb", &a.glb(s).unwrap(), &|_| None).unwrap();
    for index in mesh.indices.as_chunks::<3>().0 {
        let p = |i: usize| Vec3::from_array(mesh.positions[index[i] as usize]);
        let normal = (p(1) - p(0)).cross(p(2) - p(0));
        assert!(normal.length_squared() > 0.);
    }
    let grid = Form::new(s, false).unwrap().grid().unwrap();
    assert!(grid.outward());
    let cells: BTreeSet<_> = grid.cells.iter().copied().collect();
    let mut faces = 0;
    for key in &cells {
        for i in 0..3 {
            for sign in [-1, 1] {
                let mut k = *key;
                k[i] += sign;
                faces += usize::from(!cells.contains(&k))
            }
        }
    }
    assert_eq!(grid.counts().1, faces * 2);
}
use std::{fs, path::Path};

#[test]
fn disconnected_layers_and_an_off_host_stencil_cannot_replace_the_accepted_look() {
    let (mut book, rig, game) = example(Profile::Smooth);
    let face = book.parts.get_mut("limb").unwrap();
    let mut layer = face.layers[0].clone();
    layer.name = "Loose spur".into();
    for r in &mut layer.rings {
        r[2] += 30.;
    }
    face.layers.push(layer);
    assert!(
        book.bake(&game, &rig)
            .err()
            .unwrap()
            .contains("floating layer Loose spur")
    );
    let face = book.parts.get_mut("limb").unwrap();
    face.layers.pop();
    face.stencil.as_mut().unwrap().points[1][0] = 111.;
    assert!(
        book.bake(&game, &rig)
            .err()
            .unwrap()
            .contains("leaves its host")
    );
    rig.verify(&game, &[]).unwrap();
}

#[test]
fn a_draw_moves_only_enabled_tips_without_baking_the_change_into_the_sections() {
    let (mut book, rig, game) = example(Profile::Smooth);
    let face = book.parts.get_mut("limb").unwrap();
    let original = face.layers[0].rings.clone();
    face.layers[0].bend = Some(Bend {
        left: true,
        limit: 36,
        offset: 0,
        locked: false,
    });
    face.protect_size = true;
    let before = book.bake(&game, &rig).unwrap();
    let draw = |b: &Book, seed| b.propose("limb", seed, Change::Detail).unwrap();
    let edited = (1..50)
        .map(|n| draw(&book, n))
        .find(|b| b.parts["limb"].layers[0].bend.unwrap().offset != 0)
        .unwrap();
    let s = &edited.parts["limb"];
    let offset = s.layers[0].bend.unwrap().offset;
    assert!(offset.unsigned_abs() <= 36);
    assert_eq!(s.stencil, book.parts["limb"].stencil);
    assert_eq!((s.span, s.height), (100, 100));
    assert_eq!(s.layers[0].rings, original);
    assert_eq!(edited, draw(&book, s.seed));
    assert_eq!(edited, draw(&draw(&book, 88), s.seed));
    let model = Form::new(s, false).unwrap();
    let knots = &model.strips[0].knots;
    assert_eq!(knots[0][1], offset as f32 * 0.1);
    assert_eq!(knots.last().unwrap(), original.last().unwrap());
    let after = edited.bake(&game, &rig).unwrap();
    assert_ne!(before.assets, after.assets);
    let mut locked = edited.clone();
    locked.parts.get_mut("limb").unwrap().layers[0]
        .bend
        .as_mut()
        .unwrap()
        .locked = true;
    assert_eq!(
        draw(&locked, 1234).parts["limb"].layers,
        locked.parts["limb"].layers
    );
    let mut wrong = locked;
    wrong.parts.get_mut("limb").unwrap().layers[0]
        .bend
        .as_mut()
        .unwrap()
        .offset = 37;
    assert!(wrong.validate(&rig).unwrap_err().contains("invalid bend"));
}

mod edition;
mod payload;
mod worn;
