//! What preview and Play share: one generator id per graph, request tokens
//! so a late reply never lands on a newer view, and box sampling built from
//! the same cubic pages Play reads.

use super::Graph;
use super::cubic::Page;
use crate::grid::{Block, SECTION};
use blockloom_plugin_sdk::serde_json::Value;
use std::collections::BTreeMap;

/// Bump on any change to sampling, blending, carving, prop reach or
/// material resolution, so old ids stop matching.
pub const EVALUATOR: u32 = 1;

/// The most cells one box sample may cover.
const MAX_BOX: i64 = 1 << 22;

/// A hash of everything that decides the cells: evaluator, graph (key
/// order and whitespace aside), seed and the blocks its names resolved to.
pub(super) fn digest(doc: &Value, seed: i64, blocks: &BTreeMap<String, Block>) -> u64 {
    let mut text = format!("blockgen\0{EVALUATOR}\0{seed}\0");
    canonical(doc, &mut text);
    for (name, id) in blocks {
        text.push_str(&format!("\0{name}={id}"));
    }
    // FNV-1a: stable across builds and platforms, unlike the std hasher.
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// JSON with object keys sorted and no whitespace.
fn canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (n, k) in keys.into_iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                out.push_str(&Value::from(k.as_str()).to_string());
                out.push(':');
                canonical(&map[k], out);
            }
            out.push('}');
        }
        Value::Array(list) => {
            out.push('[');
            for (n, item) in list.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// One ask from a live view: the generator it expects and its token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub generator: u64,
    pub token: u64,
}

/// A live view (a node preview, a map, Play's streamer). Every edit, undo
/// or teleport takes a new token; only a reply to the newest one installs.
#[derive(Debug, Default)]
pub struct View {
    generator: u64,
    token: u64,
}

impl View {
    /// A new ask against `generator`. Undo back to an earlier graph still
    /// takes a fresh token, so the earlier ask's late reply stays out.
    pub fn ask(&mut self, generator: u64) -> Request {
        self.generator = generator;
        self.token += 1;
        Request {
            generator,
            token: self.token,
        }
    }

    /// Whether a reply to `request` may replace what the view shows.
    pub fn accepts(&self, request: Request) -> bool {
        request.token == self.token && request.generator == self.generator
    }
}

impl Graph {
    /// The id that pins these cells: same graph, seed and blocks, same id.
    pub fn generator_id(&self) -> u64 {
        self.id
    }

    /// Cells in `[from, to)`, x fastest then z then y, stitched from the
    /// same pages Play generates, so preview and Play agree cell for cell.
    pub fn sample_box(
        &self,
        seed: u32,
        from: [i32; 3],
        to: [i32; 3],
    ) -> Result<Vec<Block>, String> {
        let size = [0, 1, 2].map(|i| i64::from(to[i]) - i64::from(from[i]));
        if size.iter().any(|&s| s <= 0) || size.iter().product::<i64>() > MAX_BOX {
            return Err(format!(
                "a preview box of {size:?} cells is empty or too big: keep it under {MAX_BOX} cells"
            ));
        }
        let [sx, sy, sz] = size.map(|s| s as usize);
        let mut out = vec![0; sx * sy * sz];
        let page_of = |c: i32| c.div_euclid(SECTION);
        let mut pages: BTreeMap<[i32; 3], Page> = BTreeMap::new();
        for py in page_of(from[1])..=page_of(to[1] - 1) {
            for pz in page_of(from[2])..=page_of(to[2] - 1) {
                for px in page_of(from[0])..=page_of(to[0] - 1) {
                    pages.insert([px, py, pz], self.page(seed, [px, py, pz])?);
                }
            }
        }
        for y in from[1]..to[1] {
            for z in from[2]..to[2] {
                for x in from[0]..to[0] {
                    let page = &pages[&[page_of(x), page_of(y), page_of(z)]];
                    let i = ((y - from[1]) as usize * sz + (z - from[2]) as usize) * sx
                        + (x - from[0]) as usize;
                    out[i] = page.get([x, y, z]).unwrap_or(0);
                }
            }
        }
        Ok(out)
    }

    /// An overhead map of `[x0, x1) by [z0, z1)`: each column's highest
    /// non-air cell between `y0` and `y1`, with its height, or none.
    pub fn sample_map(
        &self,
        seed: u32,
        [x0, z0]: [i32; 2],
        [x1, z1]: [i32; 2],
        [y0, y1]: [i32; 2],
    ) -> Result<Vec<Option<(i32, Block)>>, String> {
        let cells = self.sample_box(seed, [x0, y0, z0], [x1, y1, z1])?;
        let (w, d) = ((x1 - x0) as usize, (z1 - z0) as usize);
        Ok((0..d)
            .flat_map(|z| (0..w).map(move |x| (x, z)))
            .map(|(x, z)| {
                (0..(y1 - y0) as usize).rev().find_map(|y| {
                    let b = cells[(y * d + z) * w + x];
                    (b != 0).then_some((y0 + y as i32, b))
                })
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse;
    use super::super::tests::blocks;
    use super::*;

    /// Rolling hills over stone, no props: full columns are the reference.
    const HILLS: &str = r#"{
      "constants": {"base": 20},
      "exports": {"hills": {"type": "noise2d", "scale": 30, "seed": "hills"}},
      "biomes": [{"name": "plains",
        "terrain": {"type": "sum", "inputs": [
          {"type": "multiply", "inputs": [{"type": "import", "name": "hills"}, 6]},
          {"type": "curve", "points": [[-16, 16], [16, -16]],
           "input": {"type": "base_height", "name": "base"}}]},
        "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
          {"type": "depth", "layers": [{"thickness": 1, "material": "grass"}]}, "stone"]}}}]
    }"#;

    fn id(text: &str, seed: i64) -> u64 {
        parse(text, seed, &blocks).unwrap().generator_id()
    }

    #[test]
    fn ids_follow_the_cells_not_the_text() {
        let a = id(HILLS, 5);
        // Whitespace and key order change nothing.
        let squeezed: String = HILLS.split_whitespace().collect();
        assert_eq!(id(&squeezed, 5), a);
        let reordered = HILLS.replace(r#""constants": {"base": 20},"#, "").replace(
            r#""biomes": ["#,
            r#""constants": {"base": 20}, "biomes": ["#,
        );
        assert_eq!(id(&reordered, 5), a);
        // Moving a hill, another seed or another block map does.
        let steeper = HILLS.replace(r#"}, 6]}"#, r#"}, 12]}"#);
        assert_ne!(id(&steeper, 5), a);
        assert_ne!(id(HILLS, 6), a);
        let remapped = parse(HILLS, 5, &|n| if n == "grass" { Ok(9) } else { blocks(n) }).unwrap();
        assert_ne!(remapped.generator_id(), a);
        // Undo is just the old text again.
        assert_eq!(id(HILLS, 5), a);
    }

    #[test]
    fn ids_skip_members_that_change_no_cell() {
        let a = id(HILLS, 5);
        // A note on a biome, an unknown field on a node and an export nobody
        // imports: same cells, same id, so saved worlds still load.
        let noted = HILLS
            .replace(
                r#""name": "plains","#,
                r#""name": "plains", "note": "first pass","#,
            )
            .replace(r#""scale": 30,"#, r#""scale": 30, "x_color": "teal","#)
            .replace(
                r#""exports": {"#,
                r#""exports": {"spare": {"type": "noise2d", "scale": 9},"#,
            );
        assert_eq!(id(&noted, 5), a);
        // An unknown field is still a field: the text keeps it.
        assert!(parse(&noted, 5, &blocks).is_ok());
        // A seed spelled 1 and one spelled 1.0 fold differently.
        let one = HILLS.replace(r#""seed": "hills""#, r#""seed": 1"#);
        let one_point = HILLS.replace(r#""seed": "hills""#, r#""seed": 1.0"#);
        assert_ne!(id(&one, 5), id(&one_point, 5));
        assert_ne!(id(&one, 5), a);
        // A shared export changes every import of it.
        assert_ne!(id(&HILLS.replace(r#""scale": 30"#, r#""scale": 31"#), 5), a);
    }

    #[test]
    fn imports_report_their_copies_and_a_cap_names_the_export() {
        let sample = include_str!("../../samples/mini-survival/assets/worlds/survival.blockgen");
        let g = parse(sample, 5, &|n: &str| Ok(n.len() as Block)).unwrap();
        let hills = g.fanout()["hills"];
        assert_eq!(hills.imports, 2);
        // One noise node per copy.
        assert_eq!(hills.nodes, 2);
        assert_eq!(g.fanout()["ground"].imports, 2);
        // An export of 30 nodes imported 200 times passes the cap, and the
        // refusal says which export did it.
        let big: Vec<String> = (0..30).map(|n| format!("{n}")).collect();
        let many: Vec<&str> = (0..200)
            .map(|_| r#"{"type":"import","name":"heavy"}"#)
            .collect();
        let text = format!(
            r#"{{"exports":{{"heavy":{{"type":"sum","inputs":[{}]}}}},
            "biomes":[{{"name":"a","terrain":{{"type":"sum","inputs":[{}]}},"materials":"stone"}}]}}"#,
            big.join(","),
            many.join(",")
        );
        let refusal = parse(&text, 5, &blocks).unwrap_err();
        assert!(refusal.contains("export heavy"), "{refusal}");
    }

    #[test]
    fn unknown_members_are_listed_by_pointer() {
        let noted = HILLS.replace(
            r#""name": "plains","#,
            r#""name": "plains", "note": "first pass","#,
        );
        let g = parse(&noted, 5, &blocks).unwrap();
        // `"name": "base"` is the default, so it changes no cell either.
        assert_eq!(
            g.ignored(),
            ["/biomes/0/note", "/biomes/0/terrain/inputs/1/input/name"]
        );
    }

    #[test]
    fn a_late_reply_never_replaces_a_newer_view() {
        let (a, b) = (
            id(HILLS, 5),
            id(&HILLS.replace(r#"}, 6]}"#, r#"}, 12]}"#), 5),
        );
        let mut view = View::default();
        let first = view.ask(a);
        assert!(view.accepts(first));
        let edit = view.ask(b);
        let undo = view.ask(a);
        // B's slow reply arrives last: out. So is the first ask for A,
        // though it names the same generator.
        assert!(!view.accepts(edit));
        assert!(!view.accepts(first));
        assert!(view.accepts(undo));
        assert!(!view.accepts(Request {
            generator: b,
            token: undo.token
        }));
    }

    #[test]
    fn a_map_and_a_slice_match_the_columns_play_uses() {
        let g = parse(HILLS, 5, &blocks).unwrap();
        // Across page seams on both sides of zero.
        let map = g.sample_map(4, [-40, -20], [40, 20], [0, 64]).unwrap();
        for z in -20..20 {
            for x in -40..40 {
                let col = g.terrain_column(4, x, z, 64);
                let i = ((z + 20) * 80 + x + 40) as usize;
                assert_eq!(
                    map[i],
                    Some((col.top, col.blocks[col.top as usize])),
                    "{x} {z}"
                );
            }
        }
        // A vertical slice at z = 7.
        let slice = g.sample_box(4, [-40, 0, 7], [40, 64, 8]).unwrap();
        for y in 0..64 {
            for x in -40..40 {
                let col = g.terrain_column(4, x, 7, 64);
                assert_eq!(slice[(y * 80 + x + 40) as usize], col.blocks[y as usize]);
            }
        }
    }

    #[test]
    fn a_box_says_when_it_is_too_big() {
        let g = parse(HILLS, 5, &blocks).unwrap();
        assert!(
            g.sample_box(1, [0, 0, 0], [0, 4, 4])
                .unwrap_err()
                .contains("empty")
        );
        assert!(
            g.sample_box(1, [0, 0, 0], [4096, 4096, 1])
                .unwrap_err()
                .contains("too big")
        );
    }
}
