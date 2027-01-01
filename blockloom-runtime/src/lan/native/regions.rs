//! Keep a plugin's region changes together when a join spans several frames.
use blockloom_net::game::{MAX_REGION, MAX_REGIONS, Region, build_hash};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

type Regions = BTreeMap<String, Region>;
type Calls = Vec<(String, Value)>;
const BATCH: &str = "!batch";
const TAG: &[u8] = b"\xffBL1";
const PIECE: &str = "@/";
const SLICE: usize = MAX_REGION - 8;

pub(super) fn valid_batch(value: &serde_json::Value, last: Option<(u64, u64)>) -> bool {
    let (Some(generation), Some(revision), Some(sections)) = (
        value["generation"].as_u64(),
        value["revision"].as_u64(),
        value["sections"].as_array(),
    ) else {
        return false;
    };
    value["atomic"] == true
        && value["identity"].is_object()
        && last.is_none_or(|prior| (generation, revision) >= prior)
        && value["identity"]
            .get("generation")
            .is_none_or(|g| *g == generation)
        && value["identity"]
            .get("revision")
            .is_none_or(|r| *r == revision)
        && sections.iter().all(|section| {
            section["key"].as_str().is_some_and(|key| !key.is_empty())
                && section["revision"].as_u64().is_some_and(|n| {
                    n <= revision
                        && last.is_none_or(|(prior, since)| generation != prior || n > since)
                })
                && section.get("data").is_some()
        })
}

fn group<'a>(
    regions: &'a Regions,
    prefix: &'a str,
) -> impl Iterator<Item = (&'a String, &'a Region)> {
    regions
        .range(prefix.to_owned()..)
        .take_while(move |(k, _)| k.starts_with(prefix))
}

// Only names and transport revisions are needed. Unchanged payloads stay shared.
fn manifest(regions: &Regions, prefix: &str) -> [u8; 32] {
    let mut names = Vec::new();
    for (key, region) in group(regions, prefix) {
        names.extend_from_slice(&(key.len() as u32).to_le_bytes());
        names.extend_from_slice(key.as_bytes());
        names.extend_from_slice(&region.revision.to_le_bytes());
    }
    build_hash(&names)
}

/// The batch number changes on every publication. The logical revision stays inside each piece.
pub(super) fn publish(
    regions: &mut Regions,
    plugin: &str,
    answer: &Value,
    reset: bool,
) -> Result<(), String> {
    let prefix = format!("{plugin}/");
    let marker = format!("{prefix}{BATCH}");
    let parts = format!("{prefix}{PIECE}");
    let batch = regions
        .get(&marker)
        .map_or(1, |r| r.revision.wrapping_add(1));
    let mut pending = Regions::new();
    let mut touched = BTreeSet::new();
    let mut add = |name: &str, revision: u64, value: &Value| -> Result<(), String> {
        if name.is_empty() || !touched.insert(name.to_owned()) {
            return Err("Missing or repeated region key: send one record per name".into());
        }
        let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
        for (i, chunk) in bytes.chunks(SLICE).enumerate() {
            let key = format!("{parts}{name}/{i:04x}");
            if key.len() > 256 || i >= MAX_REGIONS {
                return Err("Oversized region: shorten its name or send less data".into());
            }
            let mut data = Vec::with_capacity(8 + chunk.len());
            data.extend_from_slice(&revision.to_le_bytes());
            data.extend_from_slice(chunk);
            pending.insert(
                key,
                Region {
                    revision: batch,
                    data: data.into(),
                },
            );
        }
        Ok(())
    };
    add(
        "identity",
        answer["generation"].as_u64().unwrap_or(0),
        &answer["identity"],
    )?;
    for section in answer["sections"].as_array().into_iter().flatten() {
        add(
            section["key"].as_str().unwrap_or_default(),
            section["revision"].as_u64().unwrap_or(0),
            &section["data"],
        )?;
    }
    let stale: Vec<_> = group(regions, &prefix)
        .filter(|(key, _)| {
            reset
                || *key == &marker
                || key
                    .strip_prefix(&parts)
                    .and_then(|s| s.rsplit_once('/'))
                    .is_some_and(|(name, _)| touched.contains(name))
        })
        .map(|(key, _)| key.clone())
        .collect();
    if regions.len() - stale.len() + pending.len() + 1 > MAX_REGIONS {
        return Err(format!(
            "Too many plugin regions: keep the session within {MAX_REGIONS} records"
        ));
    }
    for key in stale {
        regions.remove(&key);
    }
    regions.append(&mut pending);
    let data = [TAG, &manifest(regions, &parts)].concat();
    regions.insert(
        marker,
        Region {
            revision: batch,
            data: data.into(),
        },
    );
    Ok(())
}

fn parse(bytes: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(bytes)
        .map_err(|e| format!("Invalid plugin region ({e}): rejoin a compatible host"))
}

fn atomic(
    old: Option<&Regions>,
    regions: &Regions,
    plugin: &str,
    marker: &Region,
) -> Result<Option<Value>, String> {
    let prefix = format!("{plugin}/{PIECE}");
    if marker.data.strip_prefix(TAG) != Some(manifest(regions, &prefix).as_slice()) {
        return Ok(None);
    }
    let mut logical: BTreeMap<&str, (u64, Vec<u8>)> = BTreeMap::new();
    let bad = || format!("Incomplete region from {plugin}: reconnect to the host");
    for (key, region) in group(regions, &prefix) {
        let (name, number) = key[prefix.len()..].rsplit_once('/').ok_or_else(bad)?;
        if name != "identity" && old.is_some_and(|o| o.get(key) == Some(region)) {
            continue;
        }
        let (head, data) = region.data.split_first_chunk::<8>().ok_or_else(bad)?;
        let revision = u64::from_le_bytes(*head);
        let (version, bytes) = logical.entry(name).or_insert((revision, Vec::new()));
        let index = usize::from_str_radix(number, 16).map_err(|_| bad())?;
        if *version != revision || index.checked_mul(SLICE) != Some(bytes.len()) {
            return Err(bad());
        }
        bytes.extend_from_slice(data);
    }
    let (_, identity) = logical.remove("identity").ok_or_else(bad)?;
    let mut sections = Vec::with_capacity(logical.len());
    for (key, (revision, bytes)) in logical {
        sections.push(json!({"key":key,"revision":revision,"data":parse(&bytes)?}));
    }
    Ok(Some(
        json!({"identity":parse(&identity)?,"sections":sections,"reset":old.is_none()}),
    ))
}

/// None means a later network frame still has to deliver part of this snapshot.
pub(crate) fn sync_apply_calls(
    old: Option<&Regions>,
    regions: &Regions,
) -> Result<Option<Calls>, String> {
    let mut calls = BTreeMap::new();
    let mut atomic_plugins = BTreeSet::new();
    for (key, region) in regions {
        if let Some((plugin, BATCH)) = key.split_once('/')
            && region.data.starts_with(TAG)
        {
            let Some(call) = atomic(old, regions, plugin, region)? else {
                return Ok(None);
            };
            calls.insert(plugin.to_owned(), call);
            atomic_plugins.insert(plugin);
        }
    }
    for (key, region) in regions {
        if key.starts_with(crate::tiles::replica::PREFIX)
            || key.starts_with(crate::planet::share::PREFIX)
        {
            continue;
        }
        let Some((plugin, rest)) = key.split_once('/') else {
            continue;
        };
        if atomic_plugins.contains(plugin) {
            continue;
        }
        let call = calls
            .entry(plugin.to_owned())
            .or_insert_with(|| json!({"identity":null,"sections":[]}));
        if rest == "identity" {
            call["identity"] = parse(&region.data)?;
        } else if old.is_none_or(|o| o.get(key) != Some(region)) {
            call["sections"]
                .as_array_mut()
                .unwrap()
                .push(json!({"key":rest,"revision":region.revision,"data":parse(&region.data)?}));
        }
    }
    Ok(Some(calls.into_iter().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(n: u64, text: &str) -> Value {
        json!({"generation":1,"revision":n,"identity":{"id":"demo","revision":n},
            "sections":[{"key":"section/-1/0/0","revision":n,"data":{"text":text}}]})
    }

    #[test]
    fn binary_tile_pages_do_not_become_plugin_updates() {
        let mut regions = Regions::new();
        regions.insert(
            format!("{}ground/0", crate::tiles::replica::PREFIX),
            Region {
                revision: 1,
                data: vec![255, 0, 42].into(),
            },
        );
        assert!(
            sync_apply_calls(None, &regions)
                .unwrap()
                .unwrap()
                .is_empty()
        );
        publish(&mut regions, "vox", &state(1, "edit"), true).unwrap();
        let calls = sync_apply_calls(None, &regions).unwrap().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "vox");
        assert_eq!(calls[0].1["sections"][0]["data"]["text"], "edit");
    }

    #[test]
    fn incomplete_join_and_mixed_replacements_never_reach_the_plugin() {
        let mut regions = Regions::new();
        let full = state(17, &"x".repeat(MAX_REGION * 3));
        publish(&mut regions, "vox", &full, true).unwrap();
        let mut staged = Regions::new();
        for (key, part) in &regions {
            assert!(part.data.len() <= MAX_REGION);
            staged.insert(key.clone(), part.clone());
            let calls = sync_apply_calls(None, &staged).unwrap();
            if staged.len() < regions.len() {
                assert!(calls.is_none());
            } else {
                let input = &calls.unwrap()[0].1;
                assert_eq!(input["sections"], full["sections"]);
                assert_eq!(input["identity"], full["identity"]);
                assert_eq!(input["reset"], true);
            }
        }
        let old = regions.clone();
        let small = state(23, "short");
        publish(&mut regions, "vox", &small, false).unwrap();
        assert_eq!(regions.len(), 3);
        staged.retain(|k, _| regions.contains_key(k));
        for (key, part) in &regions {
            staged.insert(key.clone(), part.clone());
            let calls = sync_apply_calls(Some(&old), &staged).unwrap();
            if staged != regions {
                assert!(calls.is_none());
            } else {
                assert_eq!(calls.unwrap()[0].1["sections"], small["sections"]);
            }
        }
        let mut duplicate = small;
        duplicate["sections"] = json!([duplicate["sections"][0], duplicate["sections"][0]]);
        assert!(publish(&mut regions, "vox", &duplicate, false).is_err());
        assert_eq!(regions, staged);
    }

    #[test]
    fn logical_revisions_survive_alongside_an_ordinary_plugin() {
        let mut old = Regions::new();
        publish(&mut old, "vox", &state(8, "old"), true).unwrap();
        let mut next = old.clone();
        let mut update = state(10, "new");
        update["sections"][0]["key"] = json!("section/0/0/0");
        update["sections"][0]["revision"] = json!(9);
        publish(&mut next, "vox", &update, false).unwrap();
        for key in ["demo/!batch", "demo/@/key"] {
            next.insert(
                key.into(),
                Region {
                    revision: 77,
                    data: b"true".as_slice().into(),
                },
            );
        }
        let calls = sync_apply_calls(Some(&old), &next).unwrap().unwrap();
        assert_eq!(calls[0].1["sections"][0]["revision"], 77);
        assert_eq!(calls[0].1["sections"][1]["key"], "@/key");
        assert_eq!(calls[1].1["sections"], update["sections"]);
        let joined = sync_apply_calls(None, &next).unwrap().unwrap();
        assert_eq!(joined[1].1["sections"].as_array().unwrap().len(), 2);
    }
}
