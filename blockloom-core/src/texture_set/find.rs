//! Which files belong together, and what each of them most likely is.

use super::look::Facts;
use super::names::{self, Named, Sure};
use super::{Channel, Green, Kept, NormalPick, Pick, Role, Set, file_name, stem};
use serde::Serialize;
use std::collections::BTreeMap;

/// One file of a candidate, as it was read.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub source: String,
    pub role: Role,
    pub sure: Sure,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub green: Option<Green>,
    /// The order of a packed map's channels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<[Role; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facts: Option<Facts>,
    /// Why it can't be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trouble: Option<String>,
}

/// Files that look like one surface.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Candidate {
    pub set: Set,
    pub files: Vec<Found>,
    /// What was decided between files that say the same.
    pub notes: Vec<String>,
}

/// `rusty_metal_02` as somebody would write it.
fn title(raw: &str) -> String {
    let words: Vec<&str> = raw
        .split(['_', '-', ' ', '.'])
        .filter(|w| !w.is_empty())
        .collect();
    let mut out = words.join(" ");
    if let Some(first) = out.get(..1) {
        let first = first.to_uppercase();
        out.replace_range(..1, &first);
    }
    out
}

fn parent(path: &str) -> &str {
    path.rfind(['/', '\\']).map_or("", |cut| &path[..cut])
}

struct Entry {
    found: Found,
    said: Named,
}

/// Sorts files into sets. What a file is comes from its name, and a name
/// that settles nothing leaves it out of the picture until somebody says.
pub fn find(files: &[(String, Result<Facts, String>)]) -> Vec<Candidate> {
    let mut groups: BTreeMap<(String, String), Vec<Entry>> = BTreeMap::new();
    let mut files = files.to_vec();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files.dedup_by(|a, b| a.0 == b.0);
    for (source, read) in files {
        let said = names::read(stem(&source));
        let key = (parent(&source).to_string(), said.set.clone());
        let (facts, trouble) = match read {
            Ok(facts) => (Some(facts), None),
            Err(why) => (None, Some(why)),
        };
        groups.entry(key).or_default().push(Entry {
            found: Found {
                order: (said.role == Role::Packed)
                    .then(|| names::packing(stem(&source)))
                    .flatten(),
                source,
                role: said.role,
                sure: said.sure,
                green: said.green,
                facts,
                trouble,
            },
            said,
        });
    }
    let mut out: Vec<Candidate> = groups
        .into_iter()
        .map(|((folder, _), entries)| candidate(&folder, entries))
        .collect();
    // What nobody can name goes last.
    out.sort_by_key(|c| (c.set.slots().is_empty(), c.set.name.to_lowercase()));
    out
}

/// The better of two files for the same thing comes first.
fn better(e: &Entry) -> impl Ord + use<> {
    let size = e.found.facts.as_ref().map_or([0, 0], |f| f.size);
    let bits = e.found.facts.as_ref().map_or(0, |f| f.bits);
    std::cmp::Reverse((
        e.found.trouble.is_none(),
        e.found.green != Some(Green::DirectX),
        u64::from(size[0]) * u64::from(size[1]),
        // Never one that was squeezed, where there is another.
        ![".jpg", ".jpeg"]
            .iter()
            .any(|ext| e.found.source.to_lowercase().ends_with(ext)),
        bits,
        e.found.sure,
    ))
}

fn candidate(folder: &str, entries: Vec<Entry>) -> Candidate {
    let raw = entries
        .iter()
        .map(|e| e.said.title.as_str())
        .find(|t| !t.is_empty());
    let raw = raw.unwrap_or_else(|| file_name(folder));
    let mut set = Set {
        name: title(if raw.is_empty() { "Texture set" } else { raw }),
        ..Set::default()
    };
    let mut notes = Vec::new();
    let tiles: Vec<u32> = entries.iter().filter_map(|e| e.said.udim).collect();
    if !tiles.is_empty() {
        notes.push(
            "These are UDIM tiles. A material draws one picture, so only the first tile is used"
                .into(),
        );
    }
    let mut order: Vec<&Entry> = entries.iter().collect();
    order.sort_by_key(|e| (e.said.udim, better(e)));
    let mut used: Vec<&str> = Vec::new();
    let first = |role: &[Role]| {
        let mut all = order.iter().filter(|e| role.contains(&e.found.role));
        let found = all.next().map(|e| &e.found);
        (found, all.next().map(|e| &e.found))
    };
    let mut choose = |role: &[Role]| {
        let (found, next) = first(role);
        if let (Some(found), Some(next)) = (found, next) {
            notes.push(format!(
                "{} and {} are both {}. The first is used",
                file_name(&found.source),
                file_name(&next.source),
                found.role.label().to_lowercase()
            ));
        }
        found
    };
    let plain = |f: &Found| Pick {
        source: f.source.clone(),
        channel: Channel::R,
        invert: f.role == Role::Gloss,
    };
    let color = choose(&[Role::BaseColor]);
    set.base_color = color.map(&plain);
    let normal = choose(&[Role::Normal]);
    set.normal = normal.map(|f| NormalPick {
        source: f.source.clone(),
        green: f.green,
    });
    // Roughness itself before gloss, and a map of its own before a packed one.
    let rough = choose(&[Role::Roughness]).or_else(|| choose(&[Role::Gloss]));
    set.roughness = rough.map(&plain);
    let metal = choose(&[Role::Metallic]);
    set.metallic = metal.map(&plain);
    let occlusion = choose(&[Role::AmbientOcclusion]);
    set.occlusion = occlusion.map(&plain);
    let packed = choose(&[Role::Packed]);
    if let Some((packed, order)) = packed.and_then(|p| Some((p, p.order?))) {
        let lane = |role: Role| {
            names::channel_of(&order, role).map(|channel| Pick {
                source: packed.source.clone(),
                channel,
                invert: role == Role::Gloss,
            })
        };
        let rough = lane(Role::Roughness).or_else(|| lane(Role::Gloss));
        let mut takes = false;
        for (slot, lane) in [
            (&mut set.roughness, rough),
            (&mut set.metallic, lane(Role::Metallic)),
            (&mut set.occlusion, lane(Role::AmbientOcclusion)),
        ] {
            if slot.is_none() && lane.is_some() {
                *slot = lane;
                takes = true;
            }
        }
        if !takes {
            notes.push(format!(
                "{} is packed, and each of its maps is there on its own too. Those are used",
                file_name(&packed.source)
            ));
        }
    }
    let sources = set.sources();
    used.extend(sources.iter().map(String::as_str));
    set.kept = entries
        .iter()
        .filter(|e| !used.contains(&e.found.source.as_str()))
        .map(|e| Kept {
            source: e.found.source.clone(),
            role: e.found.role,
        })
        .collect();
    // A picture keeps its shape: one metre across unless somebody knows better.
    let size = set.sources().iter().find_map(|s| {
        let found = entries.iter().find(|e| e.found.source == *s)?;
        found.found.facts.as_ref().map(|f| f.size)
    });
    if let Some([w, h]) = size.filter(|[w, h]| w != h) {
        set.coverage = [
            1.0,
            (f64::from(h) / f64::from(w) * 1000.0).round() as f32 / 1000.0,
        ];
    }
    Candidate {
        set,
        files: entries.into_iter().map(|e| e.found).collect(),
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(size: u32) -> Result<Facts, String> {
        Ok(Facts {
            size: [size, size],
            bits: 8,
            channels: 3,
            gray: false,
            alpha: false,
            low: [0.0; 4],
            high: [1.0; 4],
            mean: [0.5; 4],
            normals: 0.0,
            flat_blue: false,
            green_up: None,
            profile: false,
        })
    }

    fn found(names: &[(&str, u32)]) -> Vec<Candidate> {
        let files: Vec<_> = names
            .iter()
            .map(|(n, s)| ((*n).to_string(), facts(*s)))
            .collect();
        find(&files)
    }

    #[test]
    fn a_folder_of_two_sets_comes_apart() {
        let all = found(&[
            ("/t/rusty_metal_02_diff_1k.jpg", 1024),
            ("/t/rusty_metal_02_nor_gl_1k.jpg", 1024),
            ("/t/rusty_metal_02_nor_dx_1k.jpg", 1024),
            ("/t/rusty_metal_02_arm_1k.jpg", 1024),
            ("/t/rusty_metal_02_disp_1k.png", 1024),
            ("/t/Bricks097_1K-JPG_Color.jpg", 1024),
            ("/t/Bricks097_1K-JPG_Roughness.jpg", 1024),
            ("/t/Bricks097.png", 1024),
        ]);
        assert_eq!(all.len(), 2);
        let (bricks, metal) = (&all[0].set, &all[1].set);
        assert_eq!(
            (bricks.name.as_str(), metal.name.as_str()),
            ("Bricks097", "Rusty metal 02")
        );
        assert_eq!(
            bricks.kept.len(),
            1,
            "a picture nobody named is kept, not used"
        );
        assert_eq!(bricks.kept[0].role, Role::Unknown);
        let normal = metal.normal.as_ref().unwrap();
        assert!(normal.source.contains("nor_gl") && normal.green == Some(Green::OpenGl));
        assert_eq!(metal.roughness.as_ref().unwrap().channel, Channel::G);
        assert_eq!(metal.metallic.as_ref().unwrap().channel, Channel::B);
        assert_eq!(metal.occlusion.as_ref().unwrap().channel, Channel::R);
        let kept: Vec<Role> = metal.kept.iter().map(|k| k.role).collect();
        assert_eq!(kept, [Role::Height, Role::Normal]);
        assert_eq!(all[1].notes.len(), 1, "{:?}", all[1].notes);
    }

    #[test]
    fn bare_names_take_their_folders_name_and_maps_of_their_own_win() {
        let all = found(&[
            ("/maps/Old wall/color.png", 64),
            ("/maps/Old wall/gloss.png", 64),
            ("/maps/Old wall/roughness.png", 64),
            ("/maps/Old wall/rma.png", 64),
        ]);
        assert_eq!(all.len(), 1);
        let set = &all[0].set;
        assert_eq!(set.name, "Old wall");
        let rough = set.roughness.as_ref().unwrap();
        assert!(rough.source.ends_with("roughness.png") && !rough.invert);
        assert_eq!(set.metallic.as_ref().unwrap().channel, Channel::G);
        assert_eq!(set.occlusion.as_ref().unwrap().channel, Channel::B);
        assert_eq!(
            set.kept.iter().map(|k| k.role).collect::<Vec<_>>(),
            [Role::Gloss]
        );
    }

    #[test]
    fn the_order_files_come_in_changes_nothing() {
        let names = [
            ("/t/a_color_1k.png", 1024),
            ("/t/a_color_2k.png", 2048),
            ("/t/a_n.png", 1024),
        ];
        let back: Vec<_> = names.iter().rev().copied().collect();
        assert_eq!(found(&names), found(&back));
        let set = &found(&names)[0].set;
        assert!(set.base_color.as_ref().unwrap().source.contains("2k"));
        assert_eq!(set.normal.as_ref().unwrap().green, None);
    }

    #[test]
    fn a_long_picture_is_not_squeezed() {
        let mut wide = facts(1024).unwrap();
        wide.size = [2048, 1024];
        let set = find(&[("plank_color.png".into(), Ok(wide))]).remove(0).set;
        assert_eq!(set.coverage, [1.0, 0.5]);
    }
}
