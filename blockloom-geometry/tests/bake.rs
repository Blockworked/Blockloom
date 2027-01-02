mod common;

use blockloom_geometry::bake::{Before, Old, Settings};
use blockloom_geometry::cut::{NONE, covers};
use blockloom_geometry::edit::Stroke;
use blockloom_geometry::measure;
use blockloom_geometry::simplify::Soup;
use common::*;
use std::collections::HashSet;

fn settings() -> Settings {
    Settings {
        cluster: 128,
        ..Settings::default()
    }
}

fn soup<'a>(clusters: impl Iterator<Item = &'a blockloom_geometry::mesh::Cluster>) -> Soup {
    Soup::of(clusters.flat_map(|c| c.triangles().map(|t| (c.material, t))))
}

#[test]
fn any_legal_cut_covers_the_model_once_without_a_crack() {
    let pack = open(&fresh(&boulder(160), &settings()));
    let graph = &pack.head.graph;
    let finest = pack.head.triangles(
        (0..graph.clusters.len() as u32).filter(|&c| graph.clusters[c as usize].maker == NONE),
    );
    let coarsest = pack.head.triangles(0..graph.coarsest);
    println!(
        "{} groups, {finest} triangles down to {coarsest}",
        graph.groups.len()
    );
    assert!(coarsest * 20 < finest, "{coarsest} of {finest}");
    let mut dice = Dice(11);
    let mut mixed = 0;
    for _ in 0..60 {
        let cut = any_cut(graph, &mut dice);
        let drawn = cut.drawn(graph);
        let open: Vec<u32> = cut.opened().collect();
        covers(graph, &open, &drawn).unwrap();
        let loose = loose_edges(drawn.iter().map(|&c| &pack.clusters[c as usize]));
        assert!(loose.is_empty(), "{} edges don't meet", loose.len());
        mixed += (open.len() > 2 && open.len() + 2 < graph.groups.len()) as usize;
    }
    assert!(mixed > 20, "levels were mixed");
}

#[test]
fn a_broken_cut_is_caught() {
    let pack = open(&fresh(&boulder(120), &settings()));
    let graph = &pack.head.graph;
    let mut dice = Dice(5);
    let mut caught = [0; 3];
    for _ in 0..40 {
        let cut = any_cut(graph, &mut dice);
        let (drawn, open): (Vec<u32>, Vec<u32>) = (cut.drawn(graph), cut.opened().collect());
        let edges = |list: &[u32]| {
            !loose_edges(list.iter().map(|&c| &pack.clusters[c as usize])).is_empty()
        };
        // One cluster missing.
        let mut hole = drawn.clone();
        hole.remove(dice.below(hole.len()));
        assert!(covers(graph, &open, &hole).is_err() && edges(&hole));
        caught[0] += 1;
        // A group opened with the one over it still closed.
        if let Some(g) =
            (0..graph.groups.len() as u32).find(|&g| !cut.is_open(g) && !cut.can_open(graph, g))
        {
            let mut wrong = open.clone();
            wrong.push(g);
            let mut both = drawn.clone();
            both.extend(graph.fine_of(g));
            assert!(covers(graph, &wrong, &both).is_err());
            caught[1] += 1;
        }
        // Fine clusters on show with the coarse ones they replace.
        if let Some(g) = (0..graph.groups.len() as u32).find(|&g| cut.can_open(graph, g)) {
            let mut double = drawn.clone();
            double.extend(graph.fine_of(g));
            assert!(covers(graph, &open, &double).is_err());
            caught[2] += 1;
        }
    }
    assert!(caught.iter().all(|&n| n > 10), "{caught:?}");
}

#[test]
fn the_error_of_a_cut_is_no_more_than_it_says() {
    let pack = open(&fresh(&boulder(128), &settings()));
    let graph = &pack.head.graph;
    let finest: HashSet<u32> = (0..graph.clusters.len() as u32)
        .filter(|&c| graph.clusters[c as usize].maker == NONE)
        .collect();
    let model = soup(finest.iter().map(|&c| &pack.clusters[c as usize]));
    let mut dice = Dice(23);
    for round in 0..8 {
        // The cut that a limit on the error asks for.
        let most = graph.groups.iter().map(|g| g.error).fold(0.0, f64::max);
        let limit = most * dice.next().powi(3);
        let mut cut = blockloom_geometry::cut::Cut::coarsest(graph);
        for g in (0..graph.groups.len() as u32).rev() {
            if graph.groups[g as usize].error > limit {
                assert!(cut.open(graph, g), "errors only grow upwards");
            }
        }
        let drawn = cut.drawn(graph);
        let apart = measure::apart(
            &model,
            &soup(drawn.iter().map(|&c| &pack.clusters[c as usize])),
        );
        println!(
            "round {round}: limit {limit:.1}, found {:.1}..{:.1} steps",
            apart.at_least, apart.at_most
        );
        assert!(
            apart.at_least <= limit + 1e-3,
            "{} over {limit}",
            apart.at_least
        );
    }
}

#[test]
fn textures_and_normals_stay_where_they_were() {
    let pack = open(&fresh(&boulder(160), &settings()));
    let graph = &pack.head.graph;
    let finest = soup(
        (0..graph.clusters.len())
            .filter(|&c| graph.clusters[c].maker == NONE)
            .map(|c| &pack.clusters[c]),
    );
    let known: HashSet<_> = finest.corners.iter().copied().collect();
    for cluster in &pack.clusters {
        for corner in &cluster.corners {
            assert!(known.contains(corner), "a corner was made up");
        }
    }
    // Every material is still there at the coarsest, and the seam with it.
    let coarsest = soup(pack.clusters[..graph.coarsest as usize].iter());
    let kinds: HashSet<u16> = coarsest.materials.iter().copied().collect();
    assert_eq!(kinds.len(), 2);
    let split = coarsest.corners.len() - coarsest.places.len();
    assert!(split >= 3, "the seam still has two sides: {split}");
}

#[test]
fn the_same_model_bakes_to_the_same_bytes() {
    let source = boulder(128);
    let one = fresh(&source, &settings());
    assert!(one == fresh(&source, &settings()));
    let thin = Settings {
        normals: 0.4,
        ..settings()
    };
    assert!(one != fresh(&source, &thin), "the settings count");
}

#[test]
fn changing_one_place_bakes_only_that_part_again() {
    let source = boulder(300);
    let first = fresh(&source, &settings());
    let old = Old::open(&first).unwrap();
    let same = baked(&source, &[], &settings(), &old);
    assert_eq!(same.report.reused, same.report.sections, "nothing changed");
    assert!(
        packed(&source, &[], &settings(), &old) == first,
        "and nothing moved"
    );

    let stroke = Stroke {
        at: [1.0, 0.1, 0.0],
        radius: 0.25,
        push: [0.1, 0.0, 0.0],
    };
    let changed = baked(&source, &[stroke], &settings(), &old);
    println!(
        "{} of {} sections kept",
        changed.report.reused, changed.report.sections
    );
    assert!(
        changed.report.reused >= changed.report.sections / 2
            && changed.report.reused < changed.report.sections
    );
    let quick = packed(&source, &[stroke], &settings(), &old);
    let slow = packed(
        &source,
        &[stroke],
        &settings(),
        &blockloom_geometry::bake::Fresh,
    );
    let (a, b) = (open(&quick), open(&slow));
    assert!(
        a.head.pages == b.head.pages,
        "the short way comes out the same"
    );
    let before: HashSet<_> = old.head().pages.iter().map(|p| p.digest).collect();
    let kept = a
        .head
        .pages
        .iter()
        .filter(|p| before.contains(&p.digest))
        .count();
    assert!(
        kept * 3 > a.head.pages.len(),
        "{kept} of {} pages are the same",
        a.head.pages.len()
    );
    let loose = loose_edges(a.clusters[..a.head.graph.coarsest as usize].iter());
    assert!(loose.is_empty());
}

#[test]
fn a_thin_wall_keeps_its_two_sides_apart() {
    let source = thin_wall(96, 0.02);
    let count = |thin: bool| {
        let pack = open(&fresh(&source, &Settings { thin, ..settings() }));
        let graph = &pack.head.graph;
        // At the detail where the error is less than the wall is thick.
        let step = pack.head.about.lattice.size();
        let mut cut = blockloom_geometry::cut::Cut::coarsest(graph);
        for g in (0..graph.groups.len() as u32).rev() {
            if graph.groups[g as usize].error * step > 0.01 {
                cut.open(graph, g);
            }
        }
        let drawn = soup(cut.drawn(graph).iter().map(|&c| &pack.clusters[c as usize]));
        (
            measure::Near::new(&drawn).crossings(usize::MAX),
            drawn.triangles.len(),
        )
    };
    let (with, faces) = count(true);
    println!(
        "{with} crossings in {faces} faces, {:?} without the check",
        count(false)
    );
    assert_eq!(with, 0);
}

#[test]
fn a_reused_section_is_what_was_baked() {
    let source = boulder(260);
    let first = fresh(&source, &settings());
    let old = Old::open(&first).unwrap();
    let plain = baked(&source, &[], &settings(), &blockloom_geometry::bake::Fresh);
    for section in &plain.sections {
        let back = old.section(&section.key).expect("it is there");
        let made = &plain.groups[section.groups.start as usize..section.groups.end as usize];
        assert_eq!(back.groups.len(), made.len());
        for (a, b) in back.groups.iter().zip(made) {
            assert_eq!(
                (a.error, a.ball, a.fine.len()),
                (b.error, b.ball, b.fine.len())
            );
        }
    }
    assert!(old.section(&[0; 16]).is_none());
}
