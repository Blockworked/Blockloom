//! The `Corridor` component: a road, rail line, river, path or pipe swept
//! along knots (the kernel is `blockloom-corridor`), and the receipt of the
//! bake in use.
//!
//! What is drawn, collided with and measured is always one bake. The
//! editor bakes when the source changes ([`Corridor::settle`]) and puts the
//! files on a shelf inside the project ([`shelf`]); a built game only reads
//! them. A source that can't be baked keeps the last bake that could.

pub mod ground;
pub mod measure;
pub mod profile_asset;
pub mod shelf;

use crate::linked::AssetLink;
use crate::physics::cook::content_key;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::path::Path as Folder;

pub use blockloom_corridor as kernel;
pub use blockloom_corridor::{
    Attachment, Join, JoinEnd, Knot, KnotMode, Path, Preset, Profile, Source, Stats, Track,
    Trouble, Upright,
};

/// The bake a corridor uses.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Baked {
    /// Names everything it was made from: the source, the bytes of the files
    /// it reads and the compiler. The files on the shelf are called this.
    pub key: String,
    /// Names the source alone.
    pub source_key: String,
    /// What each file holds, so a damaged or foreign one is noticed.
    pub picture: String,
    /// Empty when nothing in the profile is solid.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub solid: String,
    pub track: String,
    pub stats: Stats,
    /// The source it was made from, while the one being edited differs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Box<Source>>,
}

/// An edit that couldn't be baked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Refused {
    /// The [`Baked::source_key`] it would have had.
    pub source_key: String,
    pub trouble: Trouble,
}

/// A corridor on an actor, in the actor's own space.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Corridor {
    #[serde(flatten)]
    pub source: Source,
    /// Corridors its ends lead onto. Crossing one is not joining it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub joins: Vec<Join>,
    /// The `.blockprofile` its profile follows.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(skip)]
    pub follows: Option<AssetLink>,
    /// Edits wait for a bake asked for by hand.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[schema(label = "Bake by hand", advanced)]
    pub by_hand: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(skip)]
    pub baked: Option<Baked>,
    /// Why the edit in `source` isn't in use.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(skip)]
    pub refused: Option<Refused>,
}

/// What [`Corridor::settle`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    /// The bake in use is of this source.
    Same,
    /// A new bake is in use.
    Baked,
    /// The source can't be baked; the last bake stays in use.
    Refused,
    /// The source is waiting for a bake by hand.
    Waiting,
}

/// How hard [`Corridor::settle`] looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Only at the source: an edit.
    Source,
    /// At the files it reads too: they may have changed.
    Files,
    /// As `Files`, and bakes even a corridor baked by hand.
    Bake,
}

/// Names a source, whatever its files hold.
pub fn source_key(source: &Source) -> String {
    let text = serde_json::to_vec(source).unwrap_or_default();
    content_key(&[b"corridor source", &text])
}

impl Corridor {
    /// Two knots and a stock profile: what a new corridor starts as.
    pub fn starter(preset: Preset) -> Self {
        let mut source = Source {
            path: Path::through([[0.0, 0.0, 10.0], [0.0, 0.0, -10.0]]),
            profile: preset.profile(),
            attachments: preset.attachments(),
            ..Default::default()
        };
        if preset == Preset::Pipe {
            source.path.upright = Upright::Carried;
        }
        Self {
            source,
            ..Default::default()
        }
    }

    pub fn normalize(&mut self) {
        self.source.normalize();
        for join in &mut self.joins {
            join.at = if join.at.is_finite() {
                join.at.max(0.0)
            } else {
                0.0
            };
        }
    }

    /// The source of the bake in use.
    pub fn accepted(&self) -> Option<&Source> {
        let baked = self.baked.as_ref()?;
        Some(baked.source.as_deref().unwrap_or(&self.source))
    }

    /// Whether what is baked isn't what the source says. A drag in the scene
    /// view changes the source and leaves the receipt, so the key decides.
    pub fn is_draft(&self) -> bool {
        self.baked
            .as_ref()
            .is_none_or(|b| b.source.is_some() || b.source_key != source_key(&self.source))
    }

    /// Brings the bake up to the source. Files go on the shelf before the
    /// receipt changes, so a receipt never names something unfinished.
    pub fn settle(&mut self, dir: &Folder, look: Look) -> Settled {
        self.source.normalize();
        let want = source_key(&self.source);
        let mut same = false;
        if let Some(baked) = &mut self.baked {
            if baked.source_key == want {
                baked.source = None;
                self.refused = None;
                same = true;
            } else if baked.source.is_none() {
                // Only a hand-edited file gets here: what it was baked from
                // is gone, so the receipt describes nothing.
                self.baked = None;
            }
        }
        if same && look == Look::Source {
            return Settled::Same;
        }
        if !same {
            if self.by_hand && look != Look::Bake && self.baked.is_some() {
                self.refused = None;
                return Settled::Waiting;
            }
            if look == Look::Source && self.refused.as_ref().is_some_and(|r| r.source_key == want) {
                return Settled::Refused;
            }
        }
        let made = shelf::inputs(dir, &self.source).and_then(|inputs| {
            let key = shelf::key(&self.source, &inputs);
            match &self.baked {
                // Asked for by name it is done whatever is there, files and all.
                Some(baked) if same && baked.key == key && look != Look::Bake => Ok(None),
                _ if same && self.by_hand && look != Look::Bake => Ok(None),
                _ => shelf::bake(dir, &self.source, &inputs, key).map(Some),
            }
        });
        match made {
            Ok(None) => Settled::Same,
            Ok(Some(mut baked)) => {
                baked.source_key = want;
                self.baked = Some(baked);
                self.refused = None;
                Settled::Baked
            }
            // A missing texture doesn't take a finished road away.
            Err(_) if same => Settled::Same,
            Err(trouble) => {
                self.refused = Some(Refused {
                    source_key: want,
                    trouble,
                });
                Settled::Refused
            }
        }
    }

    /// After an edit of `before`: takes over its receipt, and the source that
    /// goes with it. An edit never writes the receipt itself.
    pub fn carry(&mut self, before: &Corridor) {
        if self.source == before.source {
            return;
        }
        self.baked = before.baked.clone();
        self.refused = before.refused.clone();
        if let Some(baked) = &mut self.baked {
            baked
                .source
                .get_or_insert_with(|| Box::new(before.source.clone()));
        }
    }

    /// Drops the edit that isn't in use. Answers whether there was one.
    pub fn discard(&mut self) -> bool {
        self.refused = None;
        match self.baked.as_mut().and_then(|b| b.source.take()) {
            Some(source) => {
                self.source = *source;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests;
