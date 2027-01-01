use super::*;
use std::process::Command;

const BOOKS: [&str; 4] = ["keywing-smooth", "keywing-grid", "keywing-paper", "crawler"];

fn source(name: &str) -> String {
    format!(
        "{}/examples/creature_kit/books/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    )
}

#[test]
fn painted_controls_have_distinct_topology_and_stable_reproducible_pins() {
    let mut profiles = vec![];
    for name in BOOKS {
        let book: Book = serde_json::from_slice(&fs::read(source(name)).unwrap()).unwrap();
        assert!(!profiles.contains(&book.profile));
        profiles.push(book.profile);
        let (key, part) = book
            .parts
            .iter()
            .find(|(_, p)| p.stencil.is_some())
            .unwrap();
        assert!(part.stencil.as_ref().unwrap().locked);
        assert!(part.layers.iter().any(|l| l.bend.is_some()));
        let candidate = book.propose(key, 25, Change::Both).unwrap();
        assert_eq!(candidate, book.propose(key, 25, Change::Both).unwrap());
        assert_eq!(part.stencil, candidate.parts[key].stencil);
        assert_ne!(part.layers, candidate.parts[key].layers);
        assert_eq!(book.seams, candidate.seams);
        assert_eq!(book.contacts, candidate.contacts);
        assert_eq!(book.keys(), candidate.keys());
        if name != "crawler" {
            assert!(
                flight(book.profile, false, true)
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("key strikes gate")
            );
        }
    }
}

#[test]
#[ignore = "build a native player and set BLOCKLOOM_KIT_PLAYER"]
fn every_reference_plays_with_its_real_contacts_and_rejects_interruptions() -> Result<()> {
    let player = std::env::var_os("BLOCKLOOM_KIT_PLAYER").ok_or("Supply BLOCKLOOM_KIT_PLAYER")?;
    let scratch = tempfile::tempdir()?;
    for name in BOOKS {
        let dir = scratch.path().join(name);
        run(&[source(name), dir.to_str().unwrap().into(), "play".into()])?;
        let path = dir.join("game.pack");
        let game = GamePack::read(&path)?.project;
        let rig = serde_json::from_slice(&fs::read(dir.join("rig.json"))?)?;
        surface::verify(&dir, &game, &rig, &surface::load(&dir)?)?;
        let result = Command::new(&player)
            .env("BLOCKLOOM_DATA_DIR", scratch.path().join("profile"))
            .arg("--test")
            .arg(path)
            .arg("--project-dir")
            .arg(dir)
            .args(["--ticks", "1000"])
            .output()?;
        let stdout = String::from_utf8(result.stdout)?;
        assert!(
            result.status.success(),
            "{name} {stdout} {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let mut tests = Vec::new();
        for line in stdout.lines().filter(|s| s.starts_with('{')) {
            let case: Value = serde_json::from_str(line)?;
            assert!(
                case["passed"] == true && case["ticks"].as_u64().is_some_and(|n| n > 0),
                "{case}"
            );
            tests.push(case["name"].as_str().unwrap().to_owned());
        }
        tests.sort();
        if name == "crawler" {
            assert_eq!(tests, ["Marsh crossing"]);
        } else {
            assert_eq!(
                tests,
                [
                    "Dislodge handle",
                    "Key delivery",
                    "Move target",
                    "Narrow gate"
                ]
            );
        }
    }
    Ok(())
}

#[test]
fn centred_pins_do_not_excuse_a_patch_that_tears_during_motion() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut book: Book = serde_json::from_slice(&fs::read(source("keywing-smooth"))?)?;
    for (child, anchor, error) in [
        (
            "crest",
            [-12., -21., 0.],
            "Open seam crest to head at key 136:",
        ),
        ("wing", [6., 10., 0.], "Open seam wing to breast at key 14:"),
    ] {
        assert!(book.seams.iter().filter(|pin| pin.child == child).count() >= 5);
        book.seams.push(surface::Seam {
            child: child.into(),
            anchor,
            other: None,
        });
        let input = dir.path().join("source.json");
        fs::write(&input, serde_json::to_vec(&book)?)?;
        let out = dir.path().join(child);
        let why = run(&[
            input.to_str().unwrap().into(),
            out.to_str().unwrap().into(),
            "play".into(),
            "bare".into(),
        ])
        .unwrap_err();
        assert!(why.to_string().starts_with(error), "{why}");
        assert!(!out.join("game.pack").exists());
        book.seams.pop();
    }
    Ok(())
}

#[test]
fn grid_faces_do_not_share_planes_across_the_cheek_and_crest() -> Result<()> {
    let (game, rig, _) = flight(Cubic, false, false)?;
    let phase = |key: &str| {
        let actor = game.actor(&rig.roles[key].actor).unwrap();
        actor.placement().position.map(|m| m * 32.)
    };
    for (a, b) in [
        ("breast", "head"),
        ("breast", "tail"),
        ("head", "crest"),
        ("head", "jaw"),
        ("head", "eye"),
        ("head", "far.eye"),
        ("breast", "eye"),
        ("breast", "far.eye"),
    ] {
        for (x, y) in phase(a).into_iter().zip(phase(b)) {
            let gap = x - y;
            assert!(
                (gap - gap.round()).abs() > 0.025,
                "{a} and {b} share a face plane"
            );
        }
    }
    assert_eq!(phase("eye")[2], -phase("far.eye")[2]);
    assert_eq!(phase("iris")[2], -phase("far.iris")[2]);
    Ok(())
}
