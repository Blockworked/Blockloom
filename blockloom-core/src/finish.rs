//! Optional RGB accents on direct lighting. No optical units.
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct Finish {
    /// Empty targets the actor surface or all model materials.
    pub slot: String,
    pub strength: f32,
    /// Local XY axis, in degrees. The axis has no arrow.
    pub angle: f32,
    /// Blend from view/light separation to alignment across the grain.
    pub grain: f32,
    /// Blend from a view ramp to a light-dependent ramp.
    pub lighting: f32,
    pub midpoint: f32,
    /// Three sRGB stops.
    pub low: String,
    pub middle: String,
    pub high: String,
}

impl Default for Finish {
    fn default() -> Self {
        Self {
            slot: String::new(),
            strength: 0.72,
            angle: 0.,
            grain: 0.,
            lighting: 1.,
            midpoint: 0.36,
            low: "#fff6e9".into(),
            middle: "#8ce4ec".into(),
            high: "#ff99bf".into(),
        }
    }
}

impl Finish {
    pub fn normalize(&mut self) {
        let bounded = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { lo };
        self.strength = bounded(self.strength, 0., 1.);
        self.angle = bounded(self.angle, 0., 180.);
        self.grain = bounded(self.grain, 0., 1.);
        self.lighting = bounded(self.lighting, 0., 1.);
        self.midpoint = bounded(self.midpoint, 0.05, 0.95);
        for color in [&mut self.low, &mut self.middle, &mut self.high] {
            if !color
                .strip_prefix('#')
                .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                *color = "#ffffff".into();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        linked::AssetLink,
        material::SurfaceMaterial,
        material_asset::{mark, rebuild},
    };
    #[test]
    fn finish_is_optional_and_overrides_as_one_recipe() {
        let old = SurfaceMaterial::default();
        let json = serde_json::to_value(&old).unwrap();
        assert!(json.get("finishes").is_none());
        assert_eq!(
            serde_json::from_value::<SurfaceMaterial>(json).unwrap(),
            old
        );
        let mut local = old.clone();
        local.finishes.push(Finish::default());
        let mut link = AssetLink::default();
        mark(&old, &local, &old, &mut link);
        assert_eq!(link.overrides, ["finishes"]);
        let mut file = old.clone();
        file.roughness = 0.2;
        assert_eq!(rebuild(&local, &file, &link).finishes, local.finishes);
        assert_eq!(rebuild(&local, &file, &link).roughness, 0.2);
        mark(&local, &old, &old, &mut link);
        assert!(link.overrides.is_empty());
        local.finishes[0].strength = f32::NAN;
        local.normalize();
        assert!(local.finish_for("").is_none());
    }
}
