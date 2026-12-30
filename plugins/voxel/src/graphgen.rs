//! The cubes of a worldgen graph. The graph itself, and everything about it
//! that isn't a cube world's business, is `blockloom_worldgen`; what is
//! here reads hand-built worlds and stamps as its prefabs.

#[cfg(test)]
use blockloom_worldgen::Matter;
pub use blockloom_worldgen::graph::*;

#[cfg(test)]
mod gates;
#[cfg(test)]
mod pinned;

/// Refuses a graph that asks for what a world of cubes can't make.
pub fn for_cubes(graph: &Graph) -> Result<(), String> {
    if let Some(name) = graph.objects().first() {
        return Err(format!(
            "the prop {name} is an object, which stands on a Terrain: give a cube world a tree, a column or a prefab"
        ));
    }
    if let Some(route) = graph.routes().first() {
        return Err(format!(
            "route {} is laid over a Terrain: in a cube world draw a corridor in the graph",
            route.id
        ));
    }
    if graph.levels_ground() {
        return Err(
            "a structure's bed levels a Terrain: cubes are already level, so leave it out".into(),
        );
    }
    Ok(())
}

pub mod prefab {
    use crate::blockworld;
    use crate::grid::{KEEP, SECTION};
    pub use blockloom_worldgen::graph::prefab::*;

    /// Reads the bytes of a `.blockworld` as a prefab.
    pub fn read_world(bytes: &[u8]) -> Result<Prefab, String> {
        let (header, regions) = blockworld::decode(bytes)?;
        if header.get("registry").is_some() {
            return Err(
                "A named-state world cannot be a prefab yet: use it as the world file".into(),
            );
        }
        if !regions.shapes.is_empty() || !regions.densities.is_empty() {
            return Err("a prefab holds whole blocks: remove its shaped or smooth cells".into());
        }
        let mut cells = Vec::new();
        for page in &regions.pages {
            let mut at = 0;
            for (count, block) in &page.runs {
                if *block != KEEP {
                    for i in at..at + i32::from(*count) {
                        let local = [i % SECTION, i / SECTION % SECTION, i / (SECTION * SECTION)];
                        let cell = [0, 1, 2].map(|a| page.chunk[a] * SECTION + local[a]);
                        cells.push((cell, *block));
                    }
                }
                at += i32::from(*count);
            }
        }
        Prefab::of(cells)
    }
}

#[cfg(test)]
pub mod tests {
    #[test]
    fn what_only_smooth_land_has_is_refused_by_name() {
        let graph = |more: &str, props: &str| {
            let text = format!(
                r#"{{"version": 2, "climate": {{"temperature": 0, "moisture": 0}}, {more}
                "biomes": [{{"name": "a", "terrain": 1, "materials": "stone", "props": [{props}]}}]}}"#
            );
            super::parse(&text, 1, &blocks).unwrap()
        };
        assert!(super::for_cubes(&graph("", "")).is_ok());
        let pine = r#"{"positions": {"type": "grid", "spacing": 8}, "prop": {"type": "object", "name": "Pine"}}"#;
        let road = r#""routes": [{"id": "road", "through": [[0, 0], [90, 0]]}],"#;
        let hut = r#""structures": [{"points": [[0, 0]], "y": [0, 0], "bed": 4,
            "pieces": [{"type": "box", "from": [0, 0, 0], "to": [1, 1, 1], "material": "stone"}]}],"#;
        for (graph, part) in [
            (graph("", pine), "Pine"),
            (graph(road, ""), "route road"),
            (graph(hut, ""), "bed"),
        ] {
            let why = super::for_cubes(&graph).unwrap_err();
            assert!(why.contains(part), "{why}");
        }
    }

    #[cfg(feature = "engine")]
    use super::Graph;
    use super::prefab::{Prefab, Prefabs, paths, read_world};
    use super::{Matter, parse, parse_with};
    use crate::blockworld;
    use crate::grid::{KEEP, Page, SECTION_CELLS};
    use std::sync::Arc;

    pub fn blocks(name: &str) -> Result<Matter, String> {
        let names = [
            "stone", "dirt", "grass", "sand", "wood", "leaves", "snow", "moss", "basalt",
        ];
        match names.iter().position(|n| *n == name) {
            Some(n) => Ok(n as Matter + 1),
            None if name == "water" => Ok(20),
            None => Err(format!("no block called {name}")),
        }
    }

    /// Rocks around loose points, some with a hut of a hand-built world.
    pub fn rocks_text() -> (String, Prefabs) {
        let hut = (0..4)
            .flat_map(|y| [([0, y, 0], 9), ([2, y, 1], 9)])
            .collect();
        (
            include_str!("../tests/worlds/rocks.blockgen").to_string(),
            Prefabs::from([(
                "hut.blockworld".to_string(),
                Arc::new(Prefab::of(hut).unwrap()),
            )]),
        )
    }

    #[cfg(feature = "engine")]
    pub fn rocks() -> Graph {
        let (text, prefabs) = rocks_text();
        parse_with(&text, 5, &blocks, &prefabs).unwrap()
    }

    fn file(cells: &[(usize, Matter)]) -> Vec<u8> {
        let mut page = vec![KEEP; SECTION_CELLS];
        for (i, block) in cells {
            page[*i] = *block;
        }
        let regions = blockworld::Regions {
            pages: vec![Page {
                chunk: [-1, 4, 0],
                runs: blockworld::runs(&page),
            }],
            ..Default::default()
        };
        blockworld::encode(&regions, &blockworld::header([0; 3], [32; 3], "empty", 0))
    }

    #[test]
    fn a_blockworld_reads_from_its_bottom_centre_with_cleared_cells_kept() {
        // Cells 3..=5 across, two high, one of them cleared by hand.
        let bytes = file(&[(3, 1), (4, 2), (5, 1), (36, 0)]);
        let prefab = read_world(&bytes).unwrap();
        assert_eq!((prefab.lo, prefab.hi), ([-1, 0, 0], [1, 1, 0]));
        assert!(prefab.cells.contains(&([0, 0, 0], 2)));
        assert!(prefab.cells.contains(&([0, 1, 0], 0)));
        assert_eq!(prefab.cells.len(), 4);
        assert_eq!(prefab.highest(), 2);
        assert!(
            read_world(&file(&[]))
                .err()
                .unwrap()
                .contains("at least one block")
        );
    }

    #[test]
    fn a_prefab_prop_follows_its_file_and_names_what_is_missing() {
        let text = r#"{"biomes": [{"name": "a", "terrain": {"type": "less", "inputs": [{"type": "y"}, 5]}, "materials": {"type": "solidity", "solid": "stone"},
          "props": [{"positions": {"type": "list", "points": [[8, 8]]}, "prop": {"type": "prefab", "files": [{"file": "a.blockworld", "weight": 2}]}}]}]}"#;
        assert_eq!(paths(text), ["a.blockworld"]);
        let missing = parse(text, 1, &blocks).err().unwrap();
        assert!(missing.contains("a.blockworld isn't loaded"), "{missing}");
        let graph = |cells: &[(usize, Matter)]| {
            let prefab = Arc::new(read_world(&file(cells)).unwrap());
            parse_with(
                text,
                1,
                &blocks,
                &Prefabs::from([("a.blockworld".into(), prefab)]),
            )
            .unwrap()
        };
        let (one, two) = (graph(&[(0, 9)]), graph(&[(0, 9), (32, 9)]));
        assert_ne!(one.generator_id(), two.generator_id());
        let page = two.page(1, [0, 0, 0]).unwrap();
        assert_eq!([4, 5, 6, 7].map(|y| page.local([8, y, 8])), [1, 9, 9, 0]);
    }
}
