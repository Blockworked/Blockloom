//! Convert an integer lattice to actual host masks through public carve operations.
use super::*;
use std::collections::BTreeMap;

#[derive(Debug, Default)]
pub struct Host {
    layers: [u64; 8],
}
impl Host {
    pub fn occupied(&self, [x, y, z]: [usize; 3]) -> bool {
        x < 8 && y < 8 && z < 8 && self.layers[z] & (1 << (8 * y + x)) != 0
    }
    pub fn count(&self) -> u32 {
        self.layers.iter().map(|n| n.count_ones()).sum()
    }
    fn cuts(&self) -> Vec<([u8; 3], [u8; 3])> {
        // Cover the complement by disjoint boxes. No edit touches a kept cell.
        let mut seen = Self {
            layers: self.layers,
        };
        let mut cuts = vec![];
        for z in 0..8 {
            for y in 0..8 {
                for x in 0..8 {
                    if seen.occupied([x, y, z]) {
                        continue;
                    }
                    let mut a = x + 1;
                    while a < 8 && !seen.occupied([a, y, z]) {
                        a += 1
                    }
                    let mask = (((1u64 << (a - x)) - 1) << x) << (8 * y);
                    let mut rows = mask;
                    let mut b = y + 1;
                    while b < 8 && seen.layers[z] & (mask << (8 * (b - y))) == 0 {
                        rows |= mask << (8 * (b - y));
                        b += 1;
                    }
                    let mut c = z;
                    while c < 8 && seen.layers[c] & rows == 0 {
                        seen.layers[c] |= rows;
                        c += 1;
                    }
                    cuts.push(([x, y, z].map(|n| n as u8), [a, b, c].map(|n| n as u8)));
                }
            }
        }
        cuts
    }
    pub fn matches(&self, contents: &Value, material: &str) -> bool {
        if contents["block"] != material {
            return false;
        }
        if self.count() == 512 {
            return contents["carved"] == false;
        }
        Subcells::from_contents(contents).is_ok_and(|actual| actual.layers == self.layers)
    }
}

/// Keep the part's own origin. Each host spans eight samples in each axis.
pub fn hosts(cells: &[[i16; 3]]) -> Result<BTreeMap<[i32; 3], Host>, String> {
    if !(1..=48_000).contains(&cells.len()) {
        return Err("Invalid lattice: use 1 to 48000 cells for a single part".into());
    }
    let mut result: BTreeMap<_, Host> = BTreeMap::new();
    for cell in cells {
        let host = result
            .entry(cell.map(|n| i32::from(n).div_euclid(8)))
            .or_default();
        let [x, y, z] = cell.map(|n| n.rem_euclid(8) as usize);
        if host.occupied([x, y, z]) {
            return Err(format!("Repeated cell {cell:?}: import a unique solid set"));
        }
        host.layers[z] |= 1 << (8 * y + x);
    }
    Ok(result)
}

impl<F: FnMut(&str, Value) -> Result<Value, String>> Assemblies<F> {
    /// Use a private staging world. Discard the stage on failure, never carve a live project.
    pub fn sculpt(&mut self, at: [i32; 3], mask: &Host, material: &str) -> Result<usize, String> {
        let [x, y, z] = at;
        let address = json!({"x":x,"y":y,"z":z});
        let current = (self.0)("contents", address.clone())?;
        if mask.count() == 0
            || current["block"] != material
            || current["revision"] != 0
            || current["carved"] != false
        {
            return Err(format!(
                "Unavailable host {at:?}: stage the expected uncarved solid"
            ));
        }
        let cuts = mask.cuts();
        let mut version = 0;
        for &(from, to) in &cuts {
            version = self.carve(at, from, to, version)?.revision;
        }
        if !mask.matches(&(self.0)("contents", address)?, material) {
            return Err(format!("Host mismatch {at:?}: discard this staging world"));
        }
        Ok(cuts.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_mask_plan_preserves_signed_coordinates_and_every_empty_bit() {
        let cells: Vec<_> = (-12i16..9)
            .flat_map(|x| {
                (-7i16..=7).flat_map(move |y| {
                    (0..11)
                        .filter(move |z| (x * y + z) % 3 != 0)
                        .map(move |z| [x, y, z])
                })
            })
            .collect();
        let map = hosts(&cells).unwrap();
        let mut restored = std::collections::BTreeSet::new();
        for (key, host) in &map {
            let mut mask = [u64::MAX; 8];
            for (a, b) in host.cuts() {
                for z in a[2]..b[2] {
                    for y in a[1]..b[1] {
                        for x in a[0]..b[0] {
                            let bit = 1 << (8 * y + x);
                            assert_ne!(mask[z as usize] & bit, 0);
                            mask[z as usize] &= !bit;
                        }
                    }
                }
            }
            assert_eq!(mask, host.layers);
            for (z, word) in mask.into_iter().enumerate() {
                for i in 0..64i16 {
                    if word & (1 << i) != 0 {
                        restored.insert([
                            key[0] as i16 * 8 + i % 8,
                            key[1] as i16 * 8 + i / 8,
                            key[2] as i16 * 8 + z as i16,
                        ]);
                    }
                }
            }
        }
        assert_eq!(restored, cells.into_iter().collect());
        assert!(hosts(&[[0; 3], [0; 3]]).is_err());
    }
}
