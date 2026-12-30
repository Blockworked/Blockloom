use super::*;
use crate::physics::cook::Source as From;
use std::path::PathBuf;

fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("blockloom-corridor-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn bend(corridor: &mut Corridor, x: f32) {
    let before = corridor.clone();
    corridor.source.path = Path::through([[0.0; 3], [x, 0.0, -20.0], [0.0, 0.0, -40.0]]);
    corridor.carry(&before);
}

/// Every knot past the second folds back within a metre of a road 6 m wide.
fn spoil(corridor: &mut Corridor) {
    let before = corridor.clone();
    corridor.source.path = Path::through([[0.0; 3], [0.4, 0.0, -0.8], [0.8, 0.0, 0.0]]);
    corridor.carry(&before);
}

fn shelved(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir.join(shelf::SHELF)).map_or(0, |d| d.count())
}

#[test]
fn a_bad_edit_keeps_the_last_bake_and_says_why() {
    let dir = temp("last-good");
    let mut road = Corridor::starter(Preset::Road);
    assert_eq!(road.settle(&dir, Look::Source), Settled::Baked);
    assert_eq!(road.settle(&dir, Look::Source), Settled::Same);
    let good = road.clone();

    spoil(&mut road);
    assert_eq!(road.settle(&dir, Look::Source), Settled::Refused);
    let refused = road.refused.clone().unwrap();
    assert!(refused.trouble.message.contains(':'), "{:?}", refused);
    assert_eq!(road.accepted(), Some(&good.source));
    assert_eq!(
        road.baked.as_ref().unwrap().key,
        good.baked.as_ref().unwrap().key
    );
    // A second bad edit doesn't lose the good one either.
    let before = road.clone();
    road.source.path.knots[1].at[0] = 0.41;
    road.carry(&before);
    assert_eq!(road.settle(&dir, Look::Source), Settled::Refused);
    assert_eq!(road.accepted(), Some(&good.source));
    // It survives the document, and still draws and collides.
    let text = serde_json::to_string(&road).unwrap();
    let back: Corridor = serde_json::from_str(&text).unwrap();
    assert_eq!(back, road);
    shelf::solid(&dir, &back, From::Cook).unwrap();

    let mut dropped = road.clone();
    assert!(dropped.discard());
    assert_eq!(dropped, good);
    bend(&mut road, 6.0);
    assert_eq!(road.settle(&dir, Look::Source), Settled::Baked);
    assert!(road.refused.is_none() && !road.is_draft());
}

#[test]
fn an_edit_cannot_write_its_own_receipt() {
    let dir = temp("receipt");
    let mut road = Corridor::starter(Preset::Road);
    road.settle(&dir, Look::Source);
    let before = road.clone();
    // A client sends a whole component: a new source beside an old receipt.
    let mut sent = before.clone();
    sent.source.path.knots[1].at[0] = 9.0;
    sent.baked.as_mut().unwrap().key = "../../../etc/passwd".into();
    sent.carry(&before);
    assert_eq!(sent.accepted(), Some(&before.source));
    assert_eq!(sent.settle(&dir, Look::Source), Settled::Baked);
    assert_ne!(
        sent.baked.as_ref().unwrap().key,
        before.baked.as_ref().unwrap().key
    );
    // And a key that isn't one never becomes a path.
    let mut bad = before.clone();
    bad.baked.as_mut().unwrap().key = "../../../../etc/pass/wd0123456789".into();
    assert!(shelf::track(&temp("elsewhere"), &bad, From::Cook).is_err() || bad.baked.is_some());
    assert_eq!(
        shelf::path(bad.baked.as_ref().unwrap(), shelf::Piece::Track),
        None
    );
}

#[test]
fn a_lost_or_damaged_shelf_comes_back_the_same() {
    let dir = temp("rebuild");
    let mut pipe = Corridor::starter(Preset::Pipe);
    pipe.settle(&dir, Look::Source);
    let read = |piece| shelf::read(&dir, &pipe, piece, From::Cook).unwrap();
    use shelf::Piece::*;
    let was = [Picture, Solid, Track].map(read);
    std::fs::remove_dir_all(dir.join(shelf::SHELF)).unwrap();
    assert!(shelf::read(&dir, &pipe, Picture, From::Shipped).is_err());
    assert_eq!([Picture, Solid, Track].map(read), was);
    let solid = dir.join(shelf::path(pipe.baked.as_ref().unwrap(), Solid).unwrap());
    std::fs::write(&solid, b"nonsense").unwrap();
    let why = shelf::read(&dir, &pipe, Solid, From::Shipped).unwrap_err();
    assert!(why.contains("damaged"), "{why}");
    assert_eq!(read(Solid), was[1]);
}

#[test]
fn a_changed_texture_is_noticed_and_a_missing_one_takes_nothing_away() {
    let dir = temp("texture");
    let png = |shade: u8| {
        let mut out = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([shade, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    };
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/tar.png"), png(10)).unwrap();
    let mut road = Corridor::starter(Preset::Road);
    road.source.profile.surfaces[0].texture = "assets/tar.png".into();
    assert_eq!(road.settle(&dir, Look::Source), Settled::Baked);
    let first = road.baked.clone().unwrap();
    std::fs::write(dir.join("assets/tar.png"), png(200)).unwrap();
    // An edit doesn't read every file again; a refresh does.
    assert_eq!(road.settle(&dir, Look::Source), Settled::Same);
    assert_eq!(road.settle(&dir, Look::Files), Settled::Baked);
    assert_ne!(road.baked.as_ref().unwrap().picture, first.picture);
    assert_eq!(road.baked.as_ref().unwrap().solid, first.solid);
    let now = road.clone();
    std::fs::remove_file(dir.join("assets/tar.png")).unwrap();
    assert_eq!(road.settle(&dir, Look::Files), Settled::Same);
    assert_eq!(road, now);
    shelf::picture(&dir, &road, From::Cook).unwrap();
    // A new corridor that never had it is told the file's name.
    let mut other = Corridor { baked: None, ..now };
    assert_eq!(other.settle(&dir, Look::Source), Settled::Refused);
    assert!(other.refused.unwrap().trouble.message.contains("tar.png"));
}

#[test]
fn a_corridor_baked_by_hand_waits() {
    let dir = temp("by-hand");
    let mut road = Corridor::starter(Preset::Road);
    road.by_hand = true;
    assert_eq!(
        road.settle(&dir, Look::Source),
        Settled::Baked,
        "the first one shows something"
    );
    let first = road.baked.clone().unwrap().key;
    bend(&mut road, 5.0);
    assert_eq!(road.settle(&dir, Look::Source), Settled::Waiting);
    assert_eq!(road.settle(&dir, Look::Files), Settled::Waiting);
    assert!(road.is_draft());
    assert_eq!(road.baked.as_ref().unwrap().key, first);
    assert_eq!(road.settle(&dir, Look::Bake), Settled::Baked);
    assert_ne!(road.baked.as_ref().unwrap().key, first);
}

#[test]
fn tidying_leaves_what_is_used() {
    let dir = temp("tidy");
    let mut road = Corridor::starter(Preset::Road);
    road.settle(&dir, Look::Source);
    let first = road.clone();
    bend(&mut road, 5.0);
    road.settle(&dir, Look::Source);
    assert_eq!(shelved(&dir), 6);
    assert_eq!(shelf::tidy(&dir, [&road]), 3);
    assert_eq!(shelf::files(&dir, &road).unwrap().len(), 3);
    // Undo, after its files were cleared.
    shelf::solid(&dir, &first, From::Cook).unwrap();
}

#[test]
fn a_profile_file_reaches_the_corridors_that_follow_it() {
    let dir = temp("profile");
    let file = "assets/profiles/lane.blockprofile";
    profile_asset::write(&dir, file, &Preset::Path.profile()).unwrap();
    let read = || profile_asset::read(&dir, file).unwrap();
    let mut road = Corridor::starter(Preset::Road);
    road.source.profile = read();
    road.follows = Some(AssetLink::default());
    road.settle(&dir, Look::Source);
    // Its own surfaces, the file's shape.
    let mut own = road.clone();
    own.source.profile.surfaces[0].color = "#112233".into();
    let (was, now) = (road.source.profile.clone(), own.source.profile.clone());
    profile_asset::mark(&was, &now, &read(), own.follows.as_mut().unwrap());
    assert_eq!(own.follows.as_ref().unwrap().overrides, ["surfaces"]);
    let mut next = read();
    next.strips[0].points[0][0] -= 0.5;
    next.surfaces[0].color = "#445566".into();
    profile_asset::write(&dir, file, &next).unwrap();
    assert!(profile_asset::rebuild(&mut own, &read()));
    assert!(!profile_asset::rebuild(&mut own, &read()));
    assert_eq!(own.source.profile.strips, read().strips);
    assert_eq!(own.source.profile.surfaces[0].color, "#112233");
    assert_eq!(own.settle(&dir, Look::Source), Settled::Baked);
}

#[test]
fn a_corridor_collider_is_the_corridors_own_bake() {
    use crate::physics::cook::{FolderCollision, NoCollisionData};
    use crate::physics::spec::{ColliderShape, ColliderSpec};
    let dir = temp("collider");
    let mut project = crate::project::Project::starter("Roads", crate::scene::Mode::ThreeD);
    let mut road = Corridor::starter(Preset::Road);
    road.settle(&dir, Look::Source);
    let mut actor = project.scenes[0].actors[0].clone();
    actor.id = "road".into();
    actor.components = Default::default();
    actor
        .components
        .insert(crate::components::ActorComponent::Corridor {
            corridor: Box::new(road),
        });
    actor
        .components
        .insert(crate::components::ActorComponent::Collider {
            collider: ColliderSpec::new(ColliderShape::Corridor),
        });
    project.scenes[0].actors = vec![actor];
    let plan = |project: &crate::project::Project, from| {
        project.scenes[0]
            .physics_plan_with(&project.physics, &FolderCollision::new(&dir, from))
            .errors()
            .map(|e| e.message.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(plan(&project, From::Cook), Vec::<String>::new());
    assert_eq!(plan(&project, From::Shipped), Vec::<String>::new());
    let none = project.scenes[0].physics_plan_with(&project.physics, &NoCollisionData);
    assert_eq!(none.errors().count(), 1);
    let mut wide = project.clone();
    wide.scenes[0].actors[0].components.placement_mut().stretch = [2.0, 1.0, 1.0];
    let why = plan(&wide, From::Cook);
    assert!(why[0].contains("scaled evenly"), "{why:?}");
    let mut bare = project.clone();
    bare.scenes[0].actors[0].components.remove("Corridor");
    assert!(plan(&bare, From::Cook)[0].contains("Corridor component"));
}
