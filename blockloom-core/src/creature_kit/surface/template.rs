//! One separate part uses the same surface review and project format as an attached part.
use super::*;
use crate::creature_kit::Function;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Template {
    pub name: String,
    pub function: Function,
    pub profile: Profile,
    /// Millimetres in a volume, pixels on paper.
    pub diameter: u16,
}

/// The shape every new part starts from. Radius in centimetres or pixels.
pub(super) fn round(profile: Profile, r: f32) -> Surface {
    let mut face = Surface::plain([r * 2.; 3], [47, 101, 79]);
    face.materials[0].edge = [186, 219, 128];
    face.materials[0].grain = Grain::Scale;
    face.pitch = if profile == Profile::Planar { 48 } else { 12 };
    face.layers[0].rings = (-12..=12)
        .map(|i| {
            let (s, c) = (std::f32::consts::PI * i as f32 / 24.).sin_cos();
            let d = (r * c).max(r * 0.008);
            [r * s, 0., 0., d, d]
        })
        .collect();
    // Keep the shortest cap interval above the editor's minimum spacing.
    if r < 1.2 {
        face.layers[0]
            .rings
            .retain(|a| a[0].abs() < r * 0.98 || a[0].abs() == r);
    }
    face
}

impl Template {
    pub fn begin(&self) -> Result<Book, String> {
        let name = self.name.trim();
        if name.is_empty()
            || name.chars().count() > 40
            || name != self.name
            || name.chars().any(char::is_control)
            || self.profile == Profile::Blocks
            || matches!(self.function, Function::Cargo | Function::Mark)
        {
            return Err(
                "Invalid template: choose a body part, a medium and a name up to 40 characters"
                    .into(),
            );
        }
        let flat = self.profile == Profile::Planar;
        let lower = if self.profile == Profile::Cubic {
            100
        } else {
            10
        };
        let upper = if flat { 360 } else { 2000 };
        if !(lower..=upper).contains(&self.diameter) {
            return Err(format!("Unsupported diameter: choose {lower} to {upper}"));
        }
        let r = self.diameter as f32 / if flat { 2. } else { 20. };
        let mut face = round(self.profile, r);
        face.right = !flat && self.function != Function::Body;
        face.validate()?;
        let mut book = Book::new(uuid::Uuid::new_v4().simple().to_string(), self.profile);
        let slot = SheetSlot {
            name: self.name.clone(),
            function: self.function,
        };
        book.sheet = Some([("part/1".into(), slot)].into());
        book.parts.insert("part/1".into(), face);
        Ok(book)
    }
}
