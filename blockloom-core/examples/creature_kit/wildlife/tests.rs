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
