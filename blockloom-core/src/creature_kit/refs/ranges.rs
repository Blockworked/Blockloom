//! Discrete numeric values a host can propose. No inheritance or sampling here.
use super::*;
use family::Joint;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Pixel,
    Percent,
    Millimetre,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Range {
    pub min: i64,
    pub max: i64,
    pub value: i64,
    pub unit: Unit,
    pub locked: bool,
}

impl Range {
    fn permit(&self, value: i64) -> Result<(), String> {
        if self.locked {
            Err("Protected dimension: keep the approved size or unlock it in the editor".into())
        } else if !(self.min..=self.max).contains(&value) {
            Err(format!(
                "Value out of bounds: choose {} to {}",
                self.min, self.max
            ))
        } else {
            Ok(())
        }
    }
}

impl TraitRef {
    pub fn dimension(&self, family: &Family) -> Result<Range, String> {
        let p = self.part.part(family)?;
        let (min, max, value) =
            match self.field {
                Trait::Width => (20, 160, i64::from(p.width)),
                Trait::Height => (20, 160, i64::from(p.height)),
                Trait::Offset if p.role != Role::Anchor => (-120, 120, i64::from(p.offset)),
                Trait::Travel if p.joint == Joint::Pulse => (4, 12, i64::from(p.pulse)),
                _ => return Err(
                    "No numeric joint trait: choose width, height, mounted offset or pulse travel"
                        .into(),
                ),
            };
        Ok(Range {
            min,
            max,
            value,
            unit: Unit::Pixel,
            locked: p.lock_size,
        })
    }

    pub fn surface_range(&self, rig: &Rig, book: &Book) -> Result<Range, String> {
        let (owner, s) = self.part.surface(rig, book)?;
        if owner != self.part.path {
            return Err(format!("Shared surface: bind the source slot {owner}"));
        }
        let (min, max, value, unit, locked) = match self.field {
            Trait::SpanPercent => (65, 150, s.span, Unit::Percent, s.protect_size),
            Trait::HeightPercent => (65, 150, s.height, Unit::Percent, s.protect_size),
            Trait::TextureScale => (4, 160, s.pitch, Unit::Millimetre, false),
            _ => {
                return Err(
                    "No numeric surface trait: choose span, height percentage or pitch".into(),
                );
            }
        };
        Ok(Range {
            min,
            max,
            value: value.into(),
            unit,
            locked,
        })
    }

    /// Return a proposal. The editor still has to build and review the full encounter.
    pub fn propose_dimension(&self, family: &Family, value: i64) -> Result<Family, String> {
        self.dimension(family)?.permit(value)?;
        let id = self.part.part(family)?.id;
        let mut next = family.clone();
        let part = next
            .parts
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| missing(&self.part.path))?;
        match self.field {
            Trait::Width => part.width = value as u16,
            Trait::Height => part.height = value as u16,
            Trait::Travel => part.pulse = value as u8,
            Trait::Offset => part.offset = value as i32,
            _ => unreachable!(),
        }
        if part.role == Role::Eye && matches!(self.field, Trait::Width | Trait::Height) {
            part.width = value as u16;
            part.height = value as u16;
        }
        next.validate_structure()?;
        Ok(next)
    }

    /// A value is supplied by the consumer. Preserve the stencil in physical coordinates.
    pub fn propose_surface(&self, rig: &Rig, book: &Book, value: i64) -> Result<Book, String> {
        self.surface_range(rig, book)?.permit(value)?;
        let mut next = book.clone();
        let s = next
            .parts
            .get_mut(&self.part.path)
            .ok_or_else(|| missing(&self.part.path))?;
        match self.field {
            Trait::SpanPercent => s.span = value as u16,
            Trait::HeightPercent => s.height = value as u16,
            Trait::TextureScale => s.pitch = value as u16,
            _ => unreachable!(),
        }
        next.validate(rig)?;
        Ok(next)
    }
}
