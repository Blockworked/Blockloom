//! Immutable, column-major rest grid for a native Rapier cloth instance.

use super::{ColliderFilter, spec::LAYER_SLOTS};
use crate::project::Actor;
use crate::scene::Mode;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

/// Stiff canvas. The actor's placement is the top centre of the rest sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(deny_unknown_fields)]
pub struct DeformableSurface {
    pub version: u32,
    /// Width and height in metres.
    pub size: [f32; 2],
    /// Particle counts along local +X and -Y.
    pub grid: [u32; 2],
    /// Mass in kilograms per square metre.
    pub density: f32,
    /// Collision margin in metres.
    pub margin: f32,
    /// Damping per second.
    pub damping: f32,
    /// Constant world acceleration in metres per second squared.
    pub wind: [f32; 3],
    /// The Pins group, in particle order. An empty set leaves the sheet free.
    pub pins: Vec<u32>,
    /// Stable actor ID. An empty ID binds the pins to the world.
    #[schema(actor)]
    pub target: String,
    /// Zero-based bit index in the project collision matrix.
    pub layer: u32,
    pub mask: u32,
    pub color: String,
    pub checker: bool,
}

impl Default for DeformableSurface {
    fn default() -> Self {
        let mut surface = Self {
            version: 1,
            size: [0.95; 2],
            grid: [10; 2],
            density: 0.35,
            margin: 0.005,
            damping: 2.,
            wind: [0.; 3],
            pins: Vec::new(),
            target: String::new(),
            layer: 0,
            mask: u32::MAX,
            color: "#3180CB".into(),
            checker: true,
        };
        surface.pins = surface.top();
        surface
    }
}

impl DeformableSurface {
    fn valid_grid(&self) -> bool {
        self.grid.iter().all(|n| (6..=14).contains(n))
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err("Unsupported cloth recipe: use version 1".into());
        }
        if !self.valid_grid() {
            return Err("Invalid cloth grid: use 6 to 14 particles along each axis".into());
        }
        let [cols, rows] = self.grid;
        let [width, height] = self.size;
        let pitch = [width / (cols - 1) as f32, height / (rows - 1) as f32];
        if pitch.iter().any(|&d| d <= 0. || !(d * d).is_normal()) {
            return Err(
                "Invalid cloth dimensions: use a positive finite width and height in metres".into(),
            );
        }
        let mass = self.density * width * height / (cols * rows) as f32;
        if self.density <= 0. || !mass.is_normal() || !mass.recip().is_normal() {
            return Err(
                "Invalid cloth density: use a positive finite mass per square metre".into(),
            );
        }
        if self.margin <= 0. || !self.margin.is_finite() {
            return Err("Invalid cloth margin: use a positive finite distance in metres".into());
        }
        if self.damping < 0. || !self.damping.is_finite() {
            return Err("Invalid cloth damping: use a finite value of zero or more".into());
        }
        if !self.wind.iter().all(|v| v.is_finite()) {
            return Err("Invalid cloth wind: use finite world acceleration on all axes".into());
        }
        if self.layer >= u32::from(LAYER_SLOTS) {
            return Err("Invalid cloth collision layer: use a layer index from 0 to 31".into());
        }
        if self.color.len() != 7
            || !self.color.starts_with('#')
            || !self.color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
        {
            return Err("Invalid cloth color: enter six hexadecimal digits after #".into());
        }
        if self.target.trim() != self.target {
            return Err("Invalid cloth target: select a pin actor or the world".into());
        }
        let mut marked = [false; 14 * 14];
        for &pin in &self.pins {
            if pin >= cols * rows {
                return Err(format!(
                    "Pin {pin} lies outside the cloth: select a point on the current grid"
                ));
            }
            if std::mem::replace(&mut marked[pin as usize], true) {
                return Err(format!("Pin {pin} is repeated: select each point once"));
            }
        }
        if self.pins.len() == (cols * rows) as usize {
            return Err("Every cloth point is pinned: leave at least one point free".into());
        }
        Ok(())
    }

    /// Positions use the same origin and increments as Rapier's cloth builder.
    pub fn rest(&self, particle: u32) -> [f32; 3] {
        let [cols, rows] = self.grid;
        if !self.valid_grid() || particle >= cols * rows {
            return [0.; 3];
        }
        let du = self.size[0] / (cols - 1) as f32;
        let dv = self.size[1] / (rows - 1) as f32;
        [
            -0.5 * self.size[0] + du * (particle / rows) as f32,
            -dv * (particle % rows) as f32,
            0.,
        ]
    }

    pub fn top(&self) -> Vec<u32> {
        if !self.valid_grid() {
            return Vec::new();
        }
        let [cols, rows] = self.grid;
        (0..cols).map(|i| i * rows).collect()
    }

    /// Rapier's two alternating diagonals, in its surface element order.
    pub fn triangles(&self) -> Vec<[u32; 3]> {
        if !self.valid_grid() {
            return Vec::new();
        }
        let [cols, rows] = self.grid;
        let mut faces = Vec::with_capacity((2 * (cols - 1) * (rows - 1)) as usize);
        for i in 0..cols - 1 {
            for j in 0..rows - 1 {
                let a = i * rows + j;
                let b = a + rows;
                faces.extend(if (i + j) % 2 == 0 {
                    [[a, b, b + 1], [a, b + 1, a + 1]]
                } else {
                    [[a, b, a + 1], [b, b + 1, a + 1]]
                });
            }
        }
        faces
    }

    /// Translate the bit index to the engine's one-based layer slot.
    pub fn filter(&self) -> ColliderFilter {
        ColliderFilter {
            layer: self.layer.min(u32::from(LAYER_SLOTS) - 1) as u8 + 1,
            overrides: Default::default(),
            legacy_mask: Some(self.mask),
        }
    }

    /// FNV-1a over canonical little-endian values. Variable fields carry lengths.
    pub fn revision(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        let mut write = |bytes: &[u8]| {
            for &byte in bytes {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
            }
        };
        for n in [
            self.version,
            self.grid[0],
            self.grid[1],
            self.layer,
            self.mask,
        ] {
            write(&n.to_le_bytes());
        }
        for n in self
            .size
            .into_iter()
            .chain([self.density, self.margin, self.damping])
            .chain(self.wind)
        {
            write(&n.to_le_bytes());
        }
        write(&(self.pins.len() as u64).to_le_bytes());
        for pin in &self.pins {
            write(&pin.to_le_bytes());
        }
        for text in [&self.target, &self.color] {
            write(&(text.len() as u64).to_le_bytes());
            write(text.as_bytes());
        }
        write(&[u8::from(self.checker)]);
        hash
    }
}

fn validate_transform(actor: &Actor, actors: &[Actor]) -> Result<(), String> {
    if actor.id.is_empty()
        || actor.id.trim() != actor.id
        || actors.iter().filter(|a| a.id == actor.id).count() != 1
    {
        return Err(format!(
            "{} has an invalid cloth actor ID: assign a unique nonempty ID",
            actor.name
        ));
    }
    let pose = actor.placement();
    if actor.parent().is_some()
        || pose.scale != 1.
        || pose.stretch != [1.; 3]
        || !pose
            .position
            .iter()
            .chain(&pose.rotation)
            .all(|v| v.is_finite())
    {
        return Err(format!(
            "{} has an invalid cloth transform: use a finite position and rotation, no parent, and scale and stretch of 1",
            actor.name
        ));
    }
    Ok(())
}

impl DeformableSurface {
    /// The cloth and its pins name distinct, stable actor IDs in this scene.
    pub(crate) fn validate_owner(
        &self,
        owner: &Actor,
        actors: &[Actor],
        mode: Mode,
    ) -> Result<(), String> {
        if !mode.is_3d() {
            return Err(format!(
                "{} has cloth in 2D: switch the scene to 3D or remove the cloth",
                owner.name
            ));
        }
        self.validate()
            .map_err(|message| format!("{}: {message}", owner.name))?;
        validate_transform(owner, actors)?;
        let components = &owner.components;
        if components.count("DeformableSurface") != 1 {
            return Err(format!(
                "{} has duplicate cloth components: keep one DeformableSurface",
                owner.name
            ));
        }
        if components.contains("Body")
            || components.rigidbody().is_some()
            || components.colliders().next().is_some()
            || components.character_controller().is_some()
            || components.character_motor().is_some()
            || components.constraints().next().is_some()
            || components.joint().is_some()
            || components.room().is_some()
        {
            return Err(format!(
                "{} has incompatible cloth components: remove bodies, colliders, controllers, joints and rooms from the cloth actor",
                owner.name
            ));
        }
        if !self.target.is_empty() {
            let Some(target) = actors.iter().find(|actor| actor.id == self.target) else {
                return Err(format!(
                    "{} has a missing pin target: select a live actor in this scene or the world",
                    owner.name
                ));
            };
            if target.components.deformable_surface().is_some() {
                return Err(format!(
                    "{} pins to cloth: select a different actor without a DeformableSurface",
                    owner.name
                ));
            }
            validate_transform(target, actors)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
