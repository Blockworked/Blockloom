//! A family with sliding sockets keeps the same bearing faces and painted inlays.
use super::{loft::Form, *};
use crate::{
    creature_kit::{
        Function,
        family::{self, Family},
    },
    physics::ColliderGeometry,
    project::Project,
    scene::Visual,
};

impl Surface {
    pub fn panel(size: [f32; 2], base: Color) -> Self {
        let [w, h] = size.map(|a| a * 0.5);
        let mut s = Self::plain([size[0], size[1], 1.], base);
        s.protect_size = true;
        s.layers[0].rings = vec![[-w, 0., 0., h, 1.], [w, 0., 0., h, 1.]];
        s.materials[0].grain = Grain::Scale;
        s.pitch = 47;
        s
    }

    fn covers(&self, path: &str, size: [f32; 2]) -> Result<(), String> {
        let f = Form::new(self, false)?;
        let half = v(size) * 0.5;
        let ok = f.strips.iter().any(|strip| {
            strip.min.x == -half.x
                && strip.max.x == half.x
                && strip.knots.iter().all(|r| r[1] == 0. && r[3] == half.y)
        });
        if !ok || f.min.truncate() != -half || f.max.truncate() != half {
            return Err(format!(
                "{path} changes a sliding bearing: keep its full rectangular backing and fit the detail inside"
            ));
        }
        Ok(())
    }
}

impl Book {
    pub(super) fn check_panels(&self, p: &Project, rig: &Rig) -> Result<(), String> {
        if rig.motion != "socket-slides.v1" {
            return Ok(());
        }
        for (key, face) in &self.parts {
            let role = &rig.roles[key];
            if !matches!(
                role.function,
                Function::Body | Function::Support | Function::Contact
            ) {
                return Err(format!(
                    "Working lens or inlay {key}: choose its host plate"
                ));
            }
            if let Some(Visual::Rect { size, .. }) = p.actor(&role.actor).and_then(|a| a.visual()) {
                face.covers(key, *size)?;
            }
        }
        Ok(())
    }
    /// Check the certified geometry independently of the project file and surface bytes.
    pub fn review_family(&self, family: &Family, p: &Project, rig: &Rig) -> Result<(), String> {
        self.validate(rig)?;
        self.check_panels(p, rig)?;
        rig.verify_surfaces(p, &[], &self.keys())?;
        let mut restored = p.clone();
        let plan = family.qualify()?;
        for (path, face) in &self.parts {
            let piece = plan
                .pieces
                .iter()
                .find(|p| &p.path == path)
                .ok_or("Missing host: restore its part before editing the face")?;
            let size = piece.size.to_array();
            face.covers(path, size)?;
            let a = restored.actor_mut(&rig.roles[path].actor).unwrap();
            let id = a.components.colliders().next().unwrap().id.clone();
            a.components.collider_mut(&id).unwrap().geometry = ColliderGeometry::FromLook;
            a.components.set_visual(Visual::Rect {
                size,
                color: piece.color.into(),
            });
        }
        family::review_project(family, &restored, rig)
    }
}
