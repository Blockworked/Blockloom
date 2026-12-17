//! The 2D view as desktop Play frames it (`drive_camera` and `follow_2d` in
//! the runtime, then its `camera2d::apply_camera`): the Camera actor's
//! position plus its offset, eased and led by an enabled PlayerCamera, then
//! the world's 2D camera rules for zoom, axis locks, bounds and pixel snap.
//! Roll and shake are refused at export, so they never reach here.
use blockloom_core::{camera2d as cam, project::Project};

#[derive(Default)]
pub struct View2d {
    /// The canvas in CSS pixels, as the page last gave it.
    viewport: [f32; 2],
    /// Where the camera stood after the last frame. Desktop spawns it at the
    /// origin and each frame's follow starts from the pose the last one left.
    at: [f32; 2],
    actor: Option<String>,
    last: Option<[f32; 2]>,
    ahead: [f32; 2],
    anchor: Option<[f32; 2]>,
}

impl View2d {
    pub fn set_viewport(&mut self, width: f32, height: f32) {
        if [width, height].iter().all(|v| v.is_finite() && *v > 0. && *v <= 16384.) {
            self.viewport = [width, height];
        }
    }

    /// A new scene spawns a new camera at the origin.
    pub fn reset(&mut self) {
        *self = Self {
            viewport: self.viewport,
            ..Self::default()
        };
    }

    /// The view's centre and its pixels per world unit, or `None` for a
    /// scene with no Camera actor and no 2D camera rules, which the page
    /// frames itself.
    pub fn frame(&mut self, project: &Project, dt: f32) -> Option<[f32; 3]> {
        if project.world.mode.is_3d() {
            return None;
        }
        let mut settings = project.world.camera2d.clone();
        settings.normalize();
        let owner = project
            .actors
            .iter()
            .find_map(|a| a.camera().map(|rig| (a, rig)));
        if owner.is_none() && !settings.is_on() && project.world.camera.zoom == 1. {
            return None;
        }
        if let Some((actor, rig)) = owner {
            let p = actor.placement().position;
            let aim = [p[0] + rig.offset[0], p[1] + rig.offset[1]];
            match actor.components.player_camera().filter(|s| s.enabled) {
                Some(spec) => {
                    if self.actor.as_deref() != Some(actor.id.as_str()) {
                        self.actor = Some(actor.id.clone());
                        self.last = None;
                        self.ahead = [0.; 2];
                    }
                    let velocity = match self.last {
                        Some(last) if dt > 0. => [(p[0] - last[0]) / dt, (p[1] - last[1]) / dt],
                        _ => [0.; 2],
                    };
                    self.last = Some([p[0], p[1]]);
                    self.ahead = spec.lead(self.ahead, velocity, dt);
                    self.at = spec.follow_2d(self.at, aim, self.ahead, dt);
                }
                None => self.at = aim,
            }
        }

        // View height wins over pixels per unit, which wins over the world's.
        let pixels = self.viewport;
        let mut scale = if settings.zoom_height > 0. && pixels[1] > 0. {
            cam::scale_for_height(settings.zoom_height, pixels[1])
        } else if let Some(zoom) = settings.zoom {
            1. / zoom
        } else {
            1. / project.world.camera.zoom.max(0.05)
        };
        if settings.pixel_snap {
            scale = cam::snap_scale(scale);
        }
        scale = scale.clamp(0.01, 200.);

        let mut at = self.at;
        // Locks hold an axis where it stood when the lock came on.
        if settings.lock_x || settings.lock_y {
            let anchor = *self.anchor.get_or_insert(at);
            if settings.lock_x {
                at[0] = anchor[0];
            }
            if settings.lock_y {
                at[1] = anchor[1];
            }
        } else {
            self.anchor = None;
        }
        if let Some(bounds) = &settings.bounds
            && pixels[0] > 0.
        {
            let half = [pixels[0] * scale * 0.5, pixels[1] * scale * 0.5];
            at = cam::confine(at, half, bounds, settings.soft_edge).0;
        }
        if settings.pixel_snap {
            at = cam::snap_position(at, scale);
        }
        self.at = at;
        Some([at[0], at[1], 1. / scale])
    }
}

