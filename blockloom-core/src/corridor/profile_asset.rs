//! Profile assets: a cross-section saved as a `.blockprofile` that any number
//! of corridors follow. As with a material, a corridor carries its own copy,
//! rebuilt from the file except for the parts it overrides.

use super::{Corridor, Profile};
use crate::linked::AssetLink;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const EXTENSION: &str = "blockprofile";
const FORMAT: u32 = 1;

#[derive(Serialize, Deserialize)]
struct ProfileFile {
    #[serde(default)]
    format: u32,
    #[serde(rename = "type", default)]
    kind: String,
    profile: Profile,
}

pub fn is_profile(path: &str) -> bool {
    path.to_lowercase().ends_with(&format!(".{EXTENSION}"))
}

pub fn read(dir: &Path, relative: &str) -> Result<Profile, String> {
    let full = crate::assets::resolve(dir, relative)
        .ok_or_else(|| format!("\"{relative}\" isn't a path in this project"))?;
    let text = crate::vfs::read_to_string(&full).map_err(|e| format!("{relative}: {e}"))?;
    let file: ProfileFile = serde_json::from_str(&text).map_err(|e| format!("{relative}: {e}"))?;
    if file.format > FORMAT {
        return Err(format!(
            "{relative} was saved by a newer Blockloom (profile format {}): update Blockloom to use it",
            file.format
        ));
    }
    let mut profile = file.profile;
    profile.normalize();
    Ok(profile)
}

pub fn write(dir: &Path, relative: &str, profile: &Profile) -> Result<(), String> {
    let full = crate::assets::resolve(dir, relative)
        .ok_or_else(|| format!("\"{relative}\" isn't a path in this project"))?;
    let mut profile = profile.clone();
    profile.normalize();
    let file = ProfileFile {
        format: FORMAT,
        kind: "profile".into(),
        profile,
    };
    let mut text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    text.push('\n');
    crate::files::write_atomic(&full, text)
}

/// Takes the file's profile, except for what the corridor overrides. Answers
/// whether anything changed.
pub fn rebuild(corridor: &mut Corridor, file: &Profile) -> bool {
    let Some(link) = &corridor.follows else {
        return false;
    };
    let next = crate::linked::merged(&corridor.source.profile, file, &link.overrides);
    if next == corridor.source.profile {
        return false;
    }
    let before = corridor.clone();
    corridor.source.profile = next;
    corridor.carry(&before);
    true
}

/// Records which parts an edit from `before` to `now` overrode.
pub fn mark(before: &Profile, now: &Profile, file: &Profile, link: &mut AssetLink) {
    let json = |p: &Profile| {
        let mut p = p.clone();
        p.normalize();
        serde_json::to_value(p).unwrap_or_default()
    };
    crate::linked::mark(&json(before), &json(now), &json(file), &mut link.overrides);
}
