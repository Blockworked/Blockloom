//! Loom's public/media.js defines the field order and wire format.
use super::{Value, hash, json};

const DOCUMENT: usize = 8 << 20;
const PART: usize = 4 << 20;
const INVALID: &str = "Invalid project media: reimport the original assets.";

#[derive(Default)]
pub(super) struct Media {
    pub parts: Vec<Vec<Value>>,
    size: usize,
}

impl Media {
    pub fn pack(project: &mut Value) -> Result<Self, String> {
        let bytes = serde_json::to_vec(project).unwrap().len();
        if bytes > 128 << 20 {
            return Err("Project exceeds 128 MiB: remove unused assets.".into());
        }
        let mut media = Self::default();
        if bytes <= DOCUMENT {
            return Ok(media);
        }
        if let Some(records) = project
            .get_mut("plugin_resources")
            .and_then(Value::as_array_mut)
        {
            for kind in ["Library", "Meshes"] {
                let Some(entries) = records
                    .iter_mut()
                    .find(|r| r["type_id"] == kind)
                    .and_then(|r| r.get_mut("payload"))
                    .and_then(Value::as_object_mut)
                else {
                    continue;
                };
                let mut entries: Vec<_> = entries.iter_mut().collect();
                entries.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
                for (id, item) in entries {
                    if kind == "Meshes" {
                        for key in ["positions", "indices", "colors", "normals"] {
                            if !item[key].is_null() {
                                media.take(&mut item[key])?;
                            }
                        }
                        if let Some(texture) = item.get_mut("texture").filter(|t| !t.is_null()) {
                            for key in ["pixels", "uv"] {
                                media.take(texture.get_mut(key).ok_or(INVALID)?)?;
                            }
                        }
                        if let Some(clips) = item.get_mut("clips").and_then(Value::as_array_mut) {
                            for clip in clips {
                                for frame in clip
                                    .get_mut("frames")
                                    .and_then(Value::as_array_mut)
                                    .ok_or(INVALID)?
                                {
                                    media.take(frame)?;
                                }
                            }
                        }
                    } else if id.starts_with("audio-") {
                        media.take(item.get_mut("audio").ok_or(INVALID)?)?;
                    } else if id.starts_with("image-") && item["pixels"][0] == "rgba1" {
                        media.take(&mut item["pixels"])?;
                    }
                }
            }
        }
        if serde_json::to_vec(project).unwrap().len() > DOCUMENT {
            return Err("Scene and script data exceeds 8 MiB: simplify the project.".into());
        }
        if media.parts.len() > 33 {
            return Err(INVALID.into());
        }
        Ok(media)
    }

    fn take(&mut self, field: &mut Value) -> Result<(), String> {
        let Value::Array(chunks) = field.take() else {
            return Err(INVALID.into());
        };
        let count = chunks.len();
        if !(1..=12000).contains(&count) || chunks[0] == "media1" {
            return Err(INVALID.into());
        }
        let mut chars = 0;
        for chunk in chunks {
            let s = chunk.as_str().ok_or(INVALID)?;
            if !(1..=8192).contains(&s.len())
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+.=".contains(&b))
            {
                return Err(INVALID.into());
            }
            chars += s.len();
            let size = s.len() + 3;
            if self.parts.last().is_none_or(|p| p.len() == 16384) || self.size + size > PART {
                self.parts.push(Vec::new());
                self.size = 2;
            }
            self.size += size;
            self.parts.last_mut().unwrap().push(chunk);
        }
        *field = json!(["media1", count, chars]);
        Ok(())
    }

    pub fn hashes(&self) -> Vec<String> {
        self.parts
            .iter()
            .map(|p| hash(&serde_json::to_vec(p).unwrap()))
            .collect()
    }
}
