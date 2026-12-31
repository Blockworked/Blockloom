use super::*;
use blockloom_core::project;
use recipe::{Mark, Trait};
use rig::{Part, Plan};
use std::collections::HashSet;

#[test]
fn repeatable_named_draws_and_explicit_locks() {
    let mut a = Pair::controls();
    let baseline = a.crawler.clone();
    a.crawler.locks.extend([Trait::Mark, Trait::Width]);
    a.wader.mark = Mark::Pearl;
    a.wader.locks.insert(Trait::Mark);
    let mut b = Pair::controls();
    for seed in 0..24 {
        a.roll(seed);
        b.roll(seed);
        assert_eq!(a.crawler.width, baseline.width);
        assert_eq!(a.crawler.mark, baseline.mark);
        assert_eq!(a.wader.mark, Mark::Pearl);
        assert_eq!(a.crawler.period, b.crawler.period);
        assert_eq!(a.wader.lift, b.wader.lift);
    }
    let mut replay = Pair::controls();
    replay.roll(23);
    assert_eq!(b, replay);
    assert_eq!(
        rig::walk(Wader, &b.wader).unwrap(),
        rig::walk(Wader, &replay.wader).unwrap()
    );
}

#[test]
fn authored_controls_plant_and_keep_every_attachment() {
    let stage = marsh::habitat();
    let pair = Pair::controls();
    for (plan, f, feet) in [(Crawler, pair.crawler, 6), (Wader, pair.wader, 2)] {
        let walk = rig::walk(plan, &f).unwrap();
        marsh::qualify(plan, &walk, &stage).unwrap();
        assert_eq!(
            walk[0]
                .iter()
                .map(|p| p.role.to_lowercase())
                .collect::<HashSet<_>>()
                .len(),
            walk[0].len()
        );
        assert_eq!(
            walk[0].iter().filter(|p| p.role.ends_with(" Toe")).count(),
            feet
        );
        for frames in walk.windows(2) {
            let mut planted = 0;
            for (i, (a, b)) in frames[0].iter().zip(&frames[1]).enumerate() {
                assert_eq!(a.role, b.role);
                assert_eq!(a.half, b.half);
                if a.role.ends_with(" Toe")
                    && (a.at.y - a.half.y).abs() < 1e-5
                    && (b.at.y - b.half.y).abs() < 1e-5
                {
                    assert!(a.at.distance(b.at) < 0.0001);
                    planted += 1;
                }
                if (a.role.ends_with(" Toe")
                    || a.role.contains(" Shin ")
                    || a.role.contains(" Upper "))
                    && !a.role.ends_with(" Upper 0")
                {
                    let prev = &frames[0][i - 1];
                    assert!(a.at.distance(prev.at) < a.half.x + prev.half.x);
                }
            }
            assert!(planted > 0);
        }
        let hit = marsh::obstruction(&walk, &vec![marsh::barrier(plan)]).unwrap();
        assert!(hit.tick > 1 && hit.tick < walk.len());
    }
}

#[test]
fn invisible_between_keys_and_bad_swing_are_refused() {
    let part = |x| Part::brick("Toe", "#000000", [x, 0., 0.], [0.01; 3]);
    let walk = vec![vec![part(-1.)], vec![part(1.)]];
    assert_eq!(marsh::obstruction(&walk, &vec![part(0.)]).unwrap().tick, 1);
    let mut pair = Pair::controls();
    pair.wader.lift = 40;
    pair.validate().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let draft = scratch.path().join("draft");
    let reason = review(&draft, &pair, false, None).unwrap_err().to_string();
    assert!(reason.contains("Toe hits Reef"), "{reason}");
    assert!(!draft.join("game.pack").exists());
    assert!(draft.join("rejected.txt").exists());
    pair.crawler.hip = 305;
    let walk = rig::walk(Plan::Crawler, &pair.crawler).unwrap();
    let hit = marsh::obstruction(&walk, &marsh::habitat()).unwrap();
    assert_eq!(hit.obstacle, "Shelf");
    assert!(hit.tick > 1);
}

#[test]
fn review_is_exact_and_append_only() {
    blockloom_core::init();
    let scratch = tempfile::tempdir().unwrap();
    let draft = scratch.path().join("draft");
    let saved = scratch.path().join("saved");
    let mut pair = Pair::controls();
    pair.crawler.locks.insert(Trait::Mark);
    let stamp = review(&draft, &pair, false, None).unwrap();
    accept(&draft, &stamp, &saved).unwrap();
    let folder = fs::read_dir(&saved)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let source = folder.join("recipe.json");
    assert_eq!(
        serde_json::from_slice::<Pair>(&fs::read(&source).unwrap()).unwrap(),
        pair
    );
    let before = project::read_project_dir(&folder).unwrap();
    fs::write(&source, "artist edit").unwrap();
    assert!(accept(&draft, &stamp, &saved).is_err());
    assert_eq!(fs::read_to_string(&source).unwrap(), "artist edit");
    assert_eq!(
        project::read_project_dir(&folder).unwrap().scenes,
        before.scenes
    );
    fs::write(draft.join("recipe.json"), "{}").unwrap();
    assert!(accept(&draft, &stamp, &scratch.path().join("copy")).is_err());
}

#[test]
fn edit_and_pin_before_drawing_again() {
    let args = [
        "3",
        "-",
        "crawler.mark=lock",
        "wader.lift=307",
        "crawler.width=790",
    ]
    .map(String::from);
    let draft = propose(&args).unwrap();
    assert_eq!(draft.crawler.mark, Mark::Ladder);
    assert_eq!(draft.crawler.width, 790);
    assert!(draft.crawler.locks.contains(&Trait::Width));
    assert_eq!(draft.wader.lift, 307);
    let scratch = tempfile::tempdir().unwrap();
    let source = scratch.path().join("recipe.json");
    fs::write(&source, serde_json::to_vec(&draft).unwrap()).unwrap();
    let next = propose(&[
        "8".into(),
        source.display().to_string(),
        "crawler.width=unlock".into(),
    ])
    .unwrap();
    assert_eq!(next.wader.lift, 307);
    assert_eq!(next.crawler.mark, Mark::Ladder);
    assert!(!next.crawler.locks.contains(&Trait::Width));
    assert_ne!(next.crawler.width, draft.crawler.width);
    assert!(propose(&["1", "-", "crawler.marking=lock"].map(String::from)).is_err());
}

#[test]
fn all_profiles_require_the_payload_and_both_jaws() {
    use super::keywing::*;
    use blockloom_core::creature_kit::Profile::*;
    for profile in [Smooth, Cubic, Planar] {
        let control = Bird::authored(profile);
        let clip = compile(&control).unwrap();
        assert_eq!(clip, compile(&control).unwrap());
        clearance(&clip, &Port::new(false), profile).unwrap();
        let narrow = Port::new(true);
        let reason = clearance(&clip, &narrow, profile).unwrap_err();
        assert!(reason.starts_with("key strikes"), "{reason}");
        let mut empty = clip.clone();
        for pose in &mut empty {
            pose.retain(|p| p.key != "key");
        }
        clearance(&empty, &narrow, profile).unwrap();
        for (t, pose) in clip.iter().enumerate() {
            let part = |role: &str| pose.iter().find(|p| p.key == role).unwrap();
            let delta = part("crest").at.y - part("head").at.y;
            assert_eq!(delta > 3., (CALL..QUIET).contains(&t));
            for (key, sign) in [("upper.tip", 1.), ("lower.tip", -1.)] {
                let diff = part(key).at - part("handle").at;
                if (GRAB..=RELEASE).contains(&t) {
                    assert!((diff - glam::Vec3::Y * sign).length() < 1e-4);
                } else if t == 38 || t == 268 {
                    assert!(diff.y.abs() > 1.3);
                }
            }
        }
        let (game, rig) = encounter::bake(&control, &clip, &Port::new(false), false).unwrap();
        let mut wrong = rig.clone();
        wrong.roles.remove("jaw");
        assert!(wrong.verify(&game, REQUIRED).is_err());
        let mut aliased = rig.clone();
        aliased.roles.get_mut("upper.tip").unwrap().actor = rig.roles["lower.tip"].actor.clone();
        assert!(aliased.verify(&game, REQUIRED).is_err());
        if profile == Cubic {
            let mut cut = rig.clone();
            let grid = cut.roles.get_mut("key").unwrap().cells.as_mut().unwrap();
            assert!(grid.occupied([4; 3]) && !grid.occupied([5; 3]));
            grid.dimensions[1] -= 1;
            assert!(cut.verify(&game, REQUIRED).is_err());
        }
    }
}

#[test]
fn selective_draw_and_revision_guard() {
    use super::keywing::*;
    use blockloom_core::creature_kit::Profile::*;
    blockloom_core::init();
    let mut b = Bird::authored(Smooth);
    b.locks.insert("badge".into());
    for seed in 0..24 {
        b.roll(seed, &["span", "badge"]).unwrap();
        assert_eq!(b.badge, "sun");
        assert_eq!(b.load, 5);
        assert_eq!(b.bill, 10);
    }
    assert!(b.roll(9, &["missing"]).is_err());
    let scratch = tempfile::tempdir().unwrap();
    let src = scratch.path().join("src");
    let next = scratch.path().join("next");
    let undone = scratch.path().join("undo");
    studio::run(&["smooth".into(), src.display().to_string()]).unwrap();
    let base = src.join("recipe.json");
    studio::run(&[
        "smooth".into(),
        next.display().to_string(),
        format!("from={}", base.display()),
        "badge=bar".into(),
    ])
    .unwrap();
    history::undo(&next, &undone).unwrap();
    assert_eq!(
        fs::read(undone.join("game.pack")).unwrap(),
        fs::read(src.join("game.pack")).unwrap()
    );
    let observed = Base::read(&base).unwrap();
    fs::write(&base, "edited").unwrap();
    assert!(history::seal(&next, Some(observed), "{}").is_err());
    history::reject(&next).unwrap();
    assert!(accept(&next, "", &scratch.path().join("stale")).is_err());
}
