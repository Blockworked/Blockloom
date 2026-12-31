//! One stand-alone part uses the same surface review and project format as an attached part.
use super::*;
use crate::{
    creature_kit::Function,
    physics::ColliderSpec,
    project::{Actor, Project},
    scene::{Mode, Visual},
};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Template {
    pub name: String,
    pub function: Function,
    pub profile: Profile,
    /// Millimetres in a volume, pixels on paper.
    pub diameter: u16,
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
        let mut face = Surface::plain([r * 2.; 3], [47, 101, 79]);
        face.materials[0].edge = [186, 219, 128];
        face.materials[0].grain = Grain::Scale;
        face.pitch = if flat { 48 } else { 12 };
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
        face.validate()?;
        let mut book = Book::new(uuid::Uuid::new_v4().simple().to_string(), self.profile);
        book.parts.insert("part/1".into(), face);
        Ok(book)
    }
}

impl Book {
    /// The consumer supplies live physics. Keep a matching solid for the editor's own preview.
    pub fn standalone(&self, title: &str, role: Function) -> Result<(Project, Rig), String> {
        if self.parts.len() != 1
            || self.keys().len() != 1
            || !self.seams.is_empty()
            || !self.obstacles.is_empty()
            || !self.contacts.is_empty()
        {
            return Err("Expected one template: save a single surface without a mirror, obstacles or joints".into());
        }
        let flat = self.profile == Profile::Planar;
        let mode = if flat { Mode::TwoD } else { Mode::ThreeD };
        let mut game = Project::starter(title, mode);
        game.physics.stamp();
        game.actors.clear();
        let mut rig = Rig {
            family: self.family.clone(),
            profile: self.profile,
            motion: "template.v1".into(),
            behavior: "inert.v1".into(),
            roles: Default::default(),
        };
        let (path, face) = self.parts.first_key_value().unwrap();
        face.validate()?;
        let form = loft::Form::new(face, false)?;
        let d = (form.max - form.min).max_element().max(1.);
        let colour = "#426658".to_owned();
        let source = if flat {
            Visual::Circle {
                color: colour,
                radius: d * 0.5,
            }
        } else {
            Visual::Sphere {
                color: colour,
                radius: d * 0.005,
            }
        };
        let actor = Actor::new(path, source);
        rig.bind(path, role, None, actor.id.clone())?;
        let library = game.physics.materials.clone();
        let id = game.add_actor(actor);
        game.active_scene_mut()
            .add_collider(&id, ColliderSpec::from_look(), &library)?;
        game.world.camera.position = if flat {
            [0.; 3]
        } else {
            [0., 0., (0.023 * d).max(0.16)]
        };
        game.world.camera.look_at = [0.; 3];
        if flat {
            game.world.camera.zoom = (390. / d).clamp(0.5, 8.);
        }
        game.world.lighting.illuminance = 4800.;
        game.world.lighting.ambient_brightness = 530.;
        game.world.post.exposure_ev = 9.3;
        self.validate(&rig)?;
        Ok((game, rig))
    }
}
