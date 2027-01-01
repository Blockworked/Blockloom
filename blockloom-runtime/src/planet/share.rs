//! Planets over a network: what was done to each goes into pages that a
//! guest gets once, whenever it joins, and their time goes with every
//! snapshot.

use super::{News, Planets, Told};
use blockloom_core::planet::Edit;
use blockloom_net::game::{MAX_SKY, Region, Snapshot};
use std::collections::BTreeMap;

pub(crate) const PREFIX: &str = "@planets/";
/// Edits in a page. A full one never changes again.
const PAGE: usize = 64;

/// Puts what was done since into pages.
pub(crate) fn share(planets: &Planets, regions: &mut BTreeMap<String, Region>) {
    for live in &planets.all {
        for (page, edits) in live.edits.all.chunks(PAGE).enumerate() {
            let key = format!("{PREFIX}{}/{page:08x}", live.body);
            let revision = edits.len() as u64;
            if regions.get(&key).is_some_and(|r| r.revision == revision) {
                continue;
            }
            let Ok(data) = serde_json::to_vec(edits) else {
                continue;
            };
            let data = data.into();
            regions.insert(key, Region { revision, data });
        }
    }
}

/// The time planets are at, for a snapshot. Empty without any.
pub(crate) fn sky(planets: &Planets) -> Vec<u8> {
    let Some(mut told) = planets.tell_sky() else {
        return Vec::new();
    };
    let write = |told: &Told| serde_json::to_vec(told).unwrap_or_default();
    let bytes = write(&told);
    if bytes.len() <= MAX_SKY {
        return bytes;
    }
    // Better nobody knows than half of it.
    told.sky = Some(Err("there are too many bodies to send".into()));
    told.system = None;
    write(&told)
}

/// How much of each planet's changes a guest has handed on.
#[derive(Default)]
pub(crate) struct Received {
    epoch: u64,
    had: BTreeMap<String, usize>,
}

impl Received {
    /// What is new of the planets in a snapshot. Pages can come over several
    /// snapshots, and only what has all before it is handed on.
    pub(crate) fn read(&mut self, state: &Snapshot) -> Result<Option<Box<Told>>, String> {
        if self.epoch != state.epoch {
            self.epoch = state.epoch;
            self.had.clear();
        }
        if state.sky.is_empty() {
            return Ok(None);
        }
        let wrong = |e: serde_json::Error| format!("Can't read the host's planets: {e}");
        let mut told: Told = serde_json::from_slice(&state.sky).map_err(wrong)?;
        let mut next: BTreeMap<&str, usize> = BTreeMap::new();
        for (key, region) in state.regions.range(PREFIX.to_owned()..) {
            let Some(rest) = key.strip_prefix(PREFIX) else {
                break;
            };
            let Some((body, page)) = rest.rsplit_once('/') else {
                continue;
            };
            let Ok(page) = usize::from_str_radix(page, 16) else {
                continue;
            };
            let (from, count) = (page * PAGE, region.revision as usize);
            let upto = next.entry(body).or_default();
            if *upto != from {
                continue;
            }
            *upto = from + count;
            let had = self.had.entry(body.to_string()).or_default();
            if *upto <= *had {
                continue;
            }
            let edits: Vec<Edit> = serde_json::from_slice(&region.data).map_err(wrong)?;
            if edits.len() != count || count > PAGE {
                return Err("The host's planets came broken: join again".into());
            }
            let fresh = had.saturating_sub(from);
            told.news.push(News {
                body: body.to_string(),
                from: from + fresh,
                edits: edits[fresh..].to_vec(),
            });
            *had = *upto;
        }
        Ok(Some(Box::new(told)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::planet::kernel::motion::Epoch;

    fn edit(id: u64) -> Edit {
        serde_json::from_value(serde_json::json!({
            "do": "stroke", "id": id, "act": "Raise", "size": 3.0, "amount": 1.0,
            "along": [[0.0, 1.0, 0.0]],
        }))
        .unwrap()
    }

    fn page(from: u64, count: u64) -> Region {
        let edits: Vec<Edit> = (0..count).map(|k| edit(from + k + 1)).collect();
        Region {
            revision: count,
            data: serde_json::to_vec(&edits).unwrap().into(),
        }
    }

    #[test]
    fn pages_are_handed_on_in_order_once_and_again_after_a_new_start() {
        let sky = Told {
            epoch: Epoch::new(5, 60),
            sky: None,
            system: None,
            report: None,
            news: Vec::new(),
        };
        let mut state = Snapshot {
            epoch: 1,
            sky: serde_json::to_vec(&sky).unwrap(),
            ..Default::default()
        };
        let mut guest = Received::default();
        let mut read = |state: &Snapshot| -> Vec<(usize, usize)> {
            let told = guest.read(state).unwrap().unwrap();
            told.news.iter().map(|n| (n.from, n.edits.len())).collect()
        };
        // The second page is here before the first.
        let key = |page: usize| format!("{PREFIX}body-a/{page:08x}");
        state.regions.insert(key(1), page(64, 3));
        assert_eq!(read(&state), []);
        state.regions.insert(key(0), page(0, 64));
        assert_eq!(read(&state), [(0, 64), (64, 3)]);
        assert_eq!(read(&state), []);
        state.regions.insert(key(1), page(64, 5));
        assert_eq!(read(&state), [(67, 2)]);
        state.epoch = 2;
        assert_eq!(read(&state), [(0, 64), (64, 5)]);
        state.regions.insert(
            key(1),
            Region {
                revision: 9,
                data: b"nonsense".to_vec().into(),
            },
        );
        assert!(guest.read(&state).is_err());
        state.sky.clear();
        assert_eq!(guest.read(&state), Ok(None));
    }
}
