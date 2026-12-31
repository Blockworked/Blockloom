//! Hand the full family to the actual offline Supply reader, in a fresh process per batch.

use super::*;
use serde_json::Value;
use std::path::PathBuf;

fn run(player: &Path, profile: &Path, new: bool, steps: &[&str]) -> Vec<Value> {
    let mut cmd = Command::new(player);
    isolate(&mut cmd, profile);
    cmd.arg("--checkpoint-supply");
    if new {
        cmd.arg("--new");
    }
    let result = cmd.arg("--batch").args(steps).output().unwrap();
    assert!(
        result.status.success(),
        "{steps:?} failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let rows: Vec<Value> = String::from_utf8(result.stdout)
        .unwrap()
        .lines()
        .filter(|line| line.starts_with('{'))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), steps.len() + 1);
    for (row, step) in rows
        .iter()
        .zip(std::iter::once("open").chain(steps.iter().copied()))
    {
        assert_eq!(row["step"], step);
        let controlled = row["controlled"].as_bool().unwrap();
        assert_eq!(row["controls"], u64::from(controlled));
        if !new {
            assert_eq!(row["spendable"], controlled && row["spent"].is_null());
            if controlled {
                assert_eq!(row["holder"], row["branch"]);
            }
            if step == "open" {
                assert!(!controlled);
                assert_eq!(row["ready"], false);
            }
        }
    }
    let last = rows.last().unwrap();
    println!(
        "{steps:?} -> {} on #{}, controls {}, ticket {}, stock {}",
        last["phase"],
        last["branch"],
        last["controls"],
        last["spendable"],
        last["room"]["supply"]["stock"]
    );
    rows
}

#[test]
#[ignore = "set BLOCKLOOM_TEST_PLAYER to the absolute path of the native blockloom-runtime"]
fn supply_full_family_crosses_the_native_player_boundary() {
    let player = PathBuf::from(
        std::env::var_os("BLOCKLOOM_TEST_PLAYER").expect("set BLOCKLOOM_TEST_PLAYER"),
    );
    assert!(player.is_absolute() && player.is_file());
    assert_eq!(player.file_stem().unwrap(), "blockloom-runtime");
    let probe = scratch();
    let initial = run(&player, probe.path(), true, &[]);
    let id = initial[0]["room"]["project"].as_str().unwrap();
    let scratch = scratch();
    let dir = scratch.path().join("blockloom/checkpoints/supply");
    Probe::Departure.prepare(&dir, id, DEPARTURE);
    let batch = |steps: &[&str]| run(&player, scratch.path(), false, steps);
    let rows = batch(&["acknowledge", "depart=1"]);
    assert_eq!(rows[1]["spendable"], true);
    assert_eq!(rows[2]["phase"], "Transit");
    assert_eq!(heads(&dir).len() as u64, DEPARTURE);
    assert_eq!(batch(&["ready"])[1]["ready"], true);
    let rows = batch(&["ready", "activate"]);
    assert_eq!(rows[2]["phase"], "Activated");
    assert_eq!(rows[2]["branch"], ROOT.number());
    let rows = batch(&["acknowledge", "spend"]);
    assert_eq!(rows[1]["spendable"], true);
    assert_eq!(rows[2]["spent"]["point"]["branch"], ROOT.number());
    let first = batch(&[
        "acknowledge",
        "advance",
        "advance",
        "advance",
        "advance",
        "depart=2",
    ]);
    let second = batch(&[
        "ready",
        "activate",
        "acknowledge",
        "advance",
        "advance",
        "advance",
        "advance",
    ]);
    for delivery in [&first[2..6], &second[4..8]] {
        for (row, stock) in delivery.iter().zip([2, 2, 2, 5]) {
            assert_eq!(row["room"]["supply"]["stock"], stock);
            assert_eq!(row["spent"], rows[2]["spent"]);
        }
    }
    let final_state = batch(&["acknowledge"]);
    assert_eq!(final_state[1]["holder"], CHILD.number());
    assert_eq!(final_state[1]["spent"], rows[2]["spent"]);
    assert!(final_state[1]["observation"].is_object());
    let game = open(&dir);
    assert!(
        game.branches()
            .iter()
            .all(|b| b.head().unwrap().state.supply.stock() == 5)
    );
    assert_eq!(
        &game
            .inspect(game.observation().unwrap().source)
            .unwrap()
            .supply,
        calendar(2)
    );
}
