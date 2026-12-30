//! Project opt-in for native LAN multiplayer.
pub mod cohort;
pub mod players;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MultiplayerSettings {
    pub enabled: bool,
    pub max_guests: usize,
    /// The UDP port `open game to LAN` listens on (0 picks a free one).
    pub port: u16,
    /// Tell the local network about an open game, invite and all, so the
    /// same game elsewhere can list and join it without typing an invite.
    pub announce: bool,
    /// A game with its own lobby can hide the built-in multiplayer menu.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_touch_menu: bool,
    /// Only a closed rule domain may opt into exact simulation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cohort: Option<cohort::Rules>,
    /// Restored from a game pack, never written to an editable project.
    #[serde(skip)]
    pub packed_content: Option<String>,
}

impl Default for MultiplayerSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            max_guests: 8,
            port: 7777,
            announce: false,
            hide_touch_menu: false,
            cohort: None,
            packed_content: None,
        }
    }
}

impl MultiplayerSettings {
    pub fn require_standard_player(&self) -> Result<(), String> {
        if self.cohort.is_some() {
            return Err("This arena needs the Linux x64 match player: use blockloom-runtime --cohort-host PROJECT SESSION and --cohort-join PROJECT INVITE".into());
        }
        Ok(())
    }

    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=16).contains(&self.max_guests) {
            return Err("The LAN guest limit must be between 1 and 16".into());
        }
        if let Some(rules) = &self.cohort {
            if !self.enabled {
                return Err(
                    "An arena needs multiplayer: enable multiplayer or choose server authority"
                        .into(),
                );
            }
            rules.arena.validate()?;
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for MultiplayerSettings {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(default, deny_unknown_fields)]
        struct Fields {
            enabled: bool,
            max_guests: usize,
            port: u16,
            announce: bool,
            hide_touch_menu: bool,
            cohort: Option<cohort::Rules>,
        }
        impl Default for Fields {
            fn default() -> Self {
                let d = MultiplayerSettings::default();
                Self {
                    enabled: d.enabled,
                    max_guests: d.max_guests,
                    port: d.port,
                    announce: d.announce,
                    hide_touch_menu: d.hide_touch_menu,
                    cohort: None,
                }
            }
        }
        let fields = Fields::deserialize(deserializer)?;
        let settings = Self {
            enabled: fields.enabled,
            max_guests: fields.max_guests,
            port: fields.port,
            announce: fields.announce,
            hide_touch_menu: fields.hide_touch_menu,
            cohort: fields.cohort,
            packed_content: None,
        };
        settings.validate().map_err(serde::de::Error::custom)?;
        Ok(settings)
    }
}

/// Read one private invite or host pass without putting it in a command line.
pub fn read_code(path: &Path) -> Result<String, String> {
    use std::io::Read;
    const BAD: &str = "Invalid multiplayer file: select a complete game invite or relay host pass";
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= 512) {
        return Err(BAD.into());
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(513).read_to_string(&mut text))
        .map_err(|_| BAD)?;
    if text.len() > 512 || text.trim().is_empty() || text.trim().chars().any(char::is_control) {
        return Err(BAD.into());
    }
    Ok(text.trim().into())
}

/// Hash original content before platform-specific compilation and baking.
pub fn source_digest(root: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    #[derive(Deserialize)]
    struct Lock {
        #[serde(default)]
        packages: Vec<Package>,
    }
    #[derive(Deserialize, Serialize, Eq, Ord, PartialEq, PartialOrd)]
    struct Package {
        id: String,
        version: String,
        hash: String,
    }

    let mut digest = Sha256::new();
    digest.update(b"blockloom-multiplayer-content-v1\0");
    let lock = root.join("plugins.lock");
    if lock.try_exists().map_err(|e| e.to_string())? {
        let data = std::fs::read(&lock).map_err(|e| format!("{}: {e}", lock.display()))?;
        let mut plugins: Lock = serde_json::from_slice(&data)
            .map_err(|e| format!("Invalid plugins.lock ({e}): resolve the project's plugins"))?;
        plugins.packages.sort();
        for plugin in plugins.packages {
            digest.update(serde_json::to_vec(&plugin).map_err(|e| e.to_string())?);
        }
    }
    // Sort by the portable spelling. Never follow links into other directories.
    let mut files = std::collections::BTreeMap::new();
    let mut pending = vec![
        crate::project::ASSETS_DIR.to_string(),
        "terrain".to_string(),
    ];
    while let Some(name) = pending.pop() {
        let path = root.join(&name);
        let info = match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !name.contains('/') => continue,
            result => result.map_err(|e| format!("{name}: {e}"))?,
        };
        if info.is_dir() {
            for entry in std::fs::read_dir(path).map_err(|e| format!("{name}: {e}"))? {
                let child = entry
                    .map_err(|e| e.to_string())?
                    .file_name()
                    .into_string()
                    .map_err(|_| format!("Invalid asset name in {name}: use UTF-8 filenames"))?;
                pending.push(format!("{name}/{child}"));
            }
        } else if !info.is_file() {
            return Err(format!(
                "Unsupported asset {name}: use a regular file inside the project"
            ));
        } else if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case(crate::project::SCENE_EXTENSION))
        {
            files.insert(name, path);
        }
    }
    let mut buffer = vec![0u8; 64 * 1024];
    for (name, path) in files {
        digest.update((name.len() as u64).to_le_bytes());
        digest.update(name.as_bytes());
        let mut file = std::fs::File::open(path).map_err(|e| format!("{name}: {e}"))?;
        let mut bytes = Sha256::new();
        loop {
            crate::build_control::check()?;
            let n = file.read(&mut buffer).map_err(|e| format!("{name}: {e}"))?;
            if n == 0 {
                break;
            }
            bytes.update(&buffer[..n]);
        }
        digest.update(bytes.finalize());
    }
    Ok(format!("{:x}", digest.finalize()))
}
