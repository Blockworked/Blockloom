//! Stable names. An id is `namespace:name`; plain names belong to `game`.
//! What a creator types is folded to one spelling, so "Oak Wood" and
//! `oak_wood` are the same resource.

use rustc_hash::FxHashMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::sync::Arc;

pub const DEFAULT_NAMESPACE: &str = "game";
const LONGEST: usize = 64;

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(Arc<str>);

fn part(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    for c in text.trim().chars() {
        match c {
            'a'..='z' | '0'..='9' | '_' => out.push(c),
            'A'..='Z' => out.push(c.to_ascii_lowercase()),
            ' ' | '-' | '.' | '/' => out.push('_'),
            _ => return None,
        }
    }
    (!out.is_empty() && out.len() <= LONGEST).then_some(out)
}

impl Id {
    pub fn parse(text: &str) -> Result<Self, String> {
        let bad = || {
            format!(
                "\"{}\" can't be an id: use up to {LONGEST} letters, digits and underscores, with an optional namespace: in front",
                text.trim()
            )
        };
        let (space, name) = match text.split_once(':') {
            Some((space, name)) => (part(space).ok_or_else(bad)?, name),
            None => (DEFAULT_NAMESPACE.to_string(), text),
        };
        let name = part(name).ok_or_else(bad)?;
        Ok(Self(format!("{space}:{name}").into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// `game:old_mill` as `old mill`.
    pub fn lower(&self) -> String {
        self.short().replace('_', " ")
    }

    /// `game:old_mill` as `Old mill`.
    pub fn readable(&self) -> String {
        let text = self.lower();
        let mut chars = text.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => text,
        }
    }

    /// The way a creator writes it: the `game:` in front left out.
    pub fn short(&self) -> &str {
        self.0
            .strip_prefix("game:")
            .unwrap_or_else(|| self.as_str())
    }

    /// A number for keyed draws, the same on every machine and in every save.
    pub fn stable_hash(&self) -> u64 {
        stable_hash(self.as_str())
    }
}

/// FNV-1a, spelled out so no library update can move a saved world's dice.
pub fn stable_hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.short())
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Serialize for Id {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

/// Ids by the order they were first seen. An index is never reused, so saves
/// and events hold the number.
#[derive(Debug, Clone, Default)]
pub struct Names {
    list: Vec<Id>,
    index: FxHashMap<Id, u32>,
}

impl Names {
    pub fn add(&mut self, id: &Id) -> u32 {
        if let Some(at) = self.index.get(id) {
            return *at;
        }
        let at = self.list.len() as u32;
        self.list.push(id.clone());
        self.index.insert(id.clone(), at);
        at
    }

    pub fn find(&self, id: &Id) -> Option<u32> {
        self.index.get(id).copied()
    }

    pub fn get(&self, at: u32) -> &Id {
        &self.list[at as usize]
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (u32, &Id)> {
        self.list.iter().enumerate().map(|(i, id)| (i as u32, id))
    }

    /// Drops names a refused change added past `len`.
    pub(crate) fn truncate(&mut self, len: usize) {
        for id in self.list.drain(len..) {
            self.index.remove(&id);
        }
    }
}

impl Serialize for Names {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.list.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Names {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let list = Vec::<Id>::deserialize(d)?;
        let mut names = Self::default();
        for id in &list {
            names.add(id);
        }
        if names.len() != list.len() {
            return Err(serde::de::Error::custom("a name is listed twice"));
        }
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_fold_and_namespaces_stay_apart() {
        assert_eq!(
            Id::parse("Oak Wood").unwrap(),
            Id::parse("oak_wood").unwrap()
        );
        assert_eq!(Id::parse("oak").unwrap().as_str(), "game:oak");
        assert_ne!(Id::parse("mod:oak").unwrap(), Id::parse("oak").unwrap());
        assert_eq!(Id::parse("mod:oak").unwrap().short(), "mod:oak");
        for bad in ["", "  ", "a:b:c", "caf\u{e9}", ":x"] {
            assert!(Id::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hashes_are_pinned() {
        // Saved worlds roll dice from these: a change here is a new dice version.
        assert_eq!(
            Id::parse("farm").unwrap().stable_hash(),
            stable_hash("game:farm")
        );
        assert_eq!(stable_hash(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(stable_hash("a"), 0xaf63_dc4c_8601_ec8c);
    }
}
