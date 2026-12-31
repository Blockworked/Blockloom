//! Dimensions in mm. One independent draw per named trait, even when locked.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    Bars,
    Pearl,
    Ladder,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Trait {
    Hip,
    Width,
    Length,
    Lift,
    Period,
    Mark,
}

#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Form {
    pub hip: u16,
    pub width: u16,
    pub length: u16,
    pub lift: u16,
    pub period: u16,
    pub mark: Mark,
    pub locks: BTreeSet<Trait>,
}

#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    pub version: u32,
    pub seed: Option<u64>,
    pub crawler: Form,
    pub wader: Form,
}

impl Pair {
    pub fn controls() -> Self {
        Self {
            version: 1,
            seed: None,
            crawler: Form {
                hip: 215,
                width: 790,
                length: 1120,
                lift: 68,
                period: 29,
                mark: Mark::Ladder,
                locks: BTreeSet::new(),
            },
            wader: Form {
                hip: 940,
                width: 370,
                length: 640,
                lift: 305,
                period: 60,
                mark: Mark::Bars,
                locks: BTreeSet::new(),
            },
        }
    }

    pub fn roll(&mut self, seed: u64) {
        self.seed = Some(seed);
        for (family, f, ranges) in [
            (
                "crawler",
                &mut self.crawler,
                [(170, 290), (660, 930), (990, 1240), (45, 95), (23, 35)],
            ),
            (
                "wader",
                &mut self.wader,
                [(800, 1060), (300, 460), (540, 790), (115, 370), (50, 78)],
            ),
        ] {
            let draw = |field: Trait, (min, max): (u16, u16)| {
                let hash = Sha256::digest(format!("kit1/{seed}/{family}/{field:?}"));
                min + u16::from_le_bytes([hash[0], hash[1]]) % (max - min + 1)
            };
            use Trait::*;
            for ((field, value), range) in [
                (Hip, &mut f.hip),
                (Width, &mut f.width),
                (Length, &mut f.length),
                (Lift, &mut f.lift),
                (Period, &mut f.period),
            ]
            .into_iter()
            .zip(ranges)
            {
                if !f.locks.contains(&field) {
                    *value = draw(field, range);
                }
            }
            if !f.locks.contains(&Mark) {
                f.mark = [self::Mark::Pearl, self::Mark::Bars, self::Mark::Ladder]
                    [draw(Mark, (0, 2)) as usize];
            }
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(
                "Unsupported recipe: use version 1 or open the saved project directly".into(),
            );
        }
        for (name, f, limits) in [
            (
                "crawler",
                &self.crawler,
                [(150, 310), (650, 950), (960, 1280), (30, 100), (22, 36)],
            ),
            (
                "wader",
                &self.wader,
                [(780, 1100), (290, 480), (530, 810), (30, 390), (48, 80)],
            ),
        ] {
            for ((key, v), (lo, hi)) in [
                ("hip", f.hip),
                ("width", f.width),
                ("length", f.length),
                ("lift", f.lift),
                ("period", f.period),
            ]
            .into_iter()
            .zip(limits)
            {
                if !(lo..=hi).contains(&v) {
                    return Err(format!("{name}.{key} = {v}: choose {lo} to {hi}"));
                }
            }
        }
        Ok(())
    }
}
