//! Number lists packed as base64 little-endian bytes.
//!
//! A mesh's vertex arrays are most of a plugin's answer. Written as JSON
//! numbers, each float costs a formatted decimal on the way out and a parsed
//! one on the way in; packed, they cost a byte copy. A field read through
//! these functions takes either form, so a plugin may keep sending plain
//! arrays.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserializer;
use serde::de::{self, SeqAccess, Visitor};
use std::fmt;
use std::marker::PhantomData;

/// `values` as base64 of their little-endian bytes.
pub fn f32s_to_string(values: &[f32]) -> String {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for v in values {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    STANDARD.encode(bytes)
}

/// `values` as base64 of their little-endian bytes.
pub fn u32s_to_string(values: &[u32]) -> String {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for v in values {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    STANDARD.encode(bytes)
}

trait Word: Sized + Copy {
    const WHAT: &'static str;
    fn from_le(bytes: [u8; 4]) -> Self;
}

impl Word for f32 {
    const WHAT: &'static str = "a list of numbers or base64 of little-endian f32s";
    fn from_le(bytes: [u8; 4]) -> Self {
        f32::from_le_bytes(bytes)
    }
}

impl Word for u32 {
    const WHAT: &'static str = "a list of whole numbers or base64 of little-endian u32s";
    fn from_le(bytes: [u8; 4]) -> Self {
        u32::from_le_bytes(bytes)
    }
}

struct Words<T>(PhantomData<T>);

impl<'de, T> Visitor<'de> for Words<T>
where
    T: Word + de::Deserialize<'de>,
{
    type Value = Vec<T>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(T::WHAT)
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Vec<T>, E> {
        let bytes = STANDARD
            .decode(text)
            .map_err(|e| E::custom(format!("packed numbers: {e}")))?;
        if !bytes.len().is_multiple_of(4) {
            return Err(E::custom("packed numbers: length is not a multiple of 4"));
        }
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| T::from_le(*c))
            .collect())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
        let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(1 << 20));
        while let Some(v) = seq.next_element()? {
            out.push(v);
        }
        Ok(out)
    }
}

/// Reads a list of f32s written either way.
pub fn f32s<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<f32>, D::Error> {
    d.deserialize_any(Words::<f32>(PhantomData))
}

/// Reads a list of u32s written either way.
pub fn u32s<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u32>, D::Error> {
    d.deserialize_any(Words::<u32>(PhantomData))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Both {
        #[serde(deserialize_with = "f32s")]
        floats: Vec<f32>,
        #[serde(deserialize_with = "u32s")]
        words: Vec<u32>,
    }

    #[test]
    fn packed_and_plain_lists_read_the_same() {
        let floats = [0.0, -1.5, 3.25e-7, f32::MAX, 1.0 / 3.0];
        let words = [0, 1, 7, u32::MAX];
        let plain: Both =
            serde_json::from_str(&format!(r#"{{"floats":{floats:?},"words":{words:?}}}"#)).unwrap();
        let packed: Both = serde_json::from_value(serde_json::json!({
            "floats": f32s_to_string(&floats),
            "words": u32s_to_string(&words),
        }))
        .unwrap();
        assert_eq!(plain.floats, floats);
        assert_eq!(packed.floats, floats);
        assert_eq!(plain.words, words);
        assert_eq!(packed.words, words);
    }

    #[test]
    fn packed_lists_reject_broken_text() {
        for bad in [r#""not base64!""#, r#""AAA=""#] {
            let text = format!(r#"{{"floats":{bad},"words":[]}}"#);
            assert!(serde_json::from_str::<Both>(&text).is_err(), "{bad}");
        }
    }
}
