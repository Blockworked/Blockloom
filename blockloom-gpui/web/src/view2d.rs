//! The 2D view as desktop Play frames it (`drive_camera` and `follow_2d` in
//! the runtime, then its `camera2d::apply_camera`): the Camera actor's
//! position plus its offset, eased and led by an enabled PlayerCamera, then
//! the world's 2D camera rules for zoom, axis locks, bounds and pixel snap.
//! `set [look] to` camera dials lay over those rules for the rest of the
//! run, as desktop's `Look2d` does. Roll is refused at export, so shake moves
//! the view without turning it.
use blockloom_core::{
    blocks::Look2dDial, camera2d as cam, project::Project, sense::Camera2dSense,
};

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
    /// Camera dials blocks set this run, in order, latest per dial.
    post: Vec<(Look2dDial, String)>,
    /// Trauma and hitstop asked for since the last frame.
    shake: f32,
    hitstop: f32,
    trauma: f32,
    /// Seconds of real time this run, for the shake and the hitstop.
    clock: f64,
    hitstop_until: Option<f64>,
    sense: Camera2dSense,
}

impl View2d {
    pub fn set_viewport(&mut self, width: f32, height: f32) {
        if [width, height].iter().all(|v| v.is_finite() && *v > 0. && *v <= 16384.) {
            self.viewport = [width, height];
        }
    }

    /// A new scene spawns a new camera at the origin. What blocks set lasts
    /// the whole run, as on desktop.
    pub fn reset(&mut self) {
        self.at = [0.; 2];
        self.actor = None;
        self.last = None;
        self.ahead = [0.; 2];
        self.anchor = None;
    }

    /// One `set [look] to` block. Desktop takes these only while the world
    /// runs, so the caller skips them while paused.
    pub fn set(&mut self, dial: Look2dDial, value: &str) {
        let number = value.trim().parse::<f32>().ok().filter(|n| n.is_finite());
        match dial {
            Look2dDial::Shake => {
                if let Some(n) = number {
                    self.shake = (self.shake + n).clamp(0., 1.);
                }
            }
            Look2dDial::Hitstop => {
                if let Some(n) = number {
                    self.hitstop = self.hitstop.max(n.clamp(0., 5.));
                }
            }
            _ => match self.post.iter_mut().find(|(d, _)| *d == dial) {
                Some(entry) => entry.1 = value.to_string(),
                None => self.post.push((dial, value.to_string())),
            },
        }
    }

    /// Advances the real clock and says whether a hitstop starts (`true`)
    /// or ends (`false`) this frame. A hitstop thaws the world when it ends,
    /// as desktop's does, even over a `pause game`.
    pub fn hitstop(&mut self, seconds: f64, paused: bool) -> Option<bool> {
        self.clock += seconds.clamp(0., 1.);
        let asked = std::mem::take(&mut self.hitstop);
        let mut change = None;
        if asked > 0. {
            let until = self.clock + asked as f64;
            self.hitstop_until = Some(self.hitstop_until.map_or(until, |u| u.max(until)));
            if !paused {
                change = Some(true);
            }
        }
        if let Some(until) = self.hitstop_until
            && self.clock >= until
        {
            self.hitstop_until = None;
            change = Some(false);
        }
        change
    }

    /// The camera as `camera zoom`, `is camera at bounds?` and `is the
    /// screen shaking?` read it.
    pub fn sense(&self) -> Camera2dSense {
        self.sense
    }

    /// The view's centre and its pixels per world unit, or `None` for a
    /// scene with no Camera actor and no 2D camera rules, which the page
    /// frames itself.
    pub fn frame(&mut self, project: &Project, dt: f32) -> Option<[f32; 3]> {
        if project.world.mode.is_3d() {
            self.sense = Camera2dSense::default();
            return None;
        }
        let mut settings = project.world.camera2d.clone();
        settings.normalize();
        // `set` normalizes again but keeps a bound left open on one side.
        for (dial, value) in &self.post {
            settings.set(*dial, value);
        }
        // Trauma comes in from `shake camera`, and goes out over time.
        let added = std::mem::take(&mut self.shake);
        self.trauma = cam::decay((self.trauma + added).min(1.), dt, settings.shake.decay);
        let owner = project
            .actors
            .iter()
            .find_map(|a| a.camera().map(|rig| (a, rig)));
        if owner.is_none()
            && !settings.is_on()
            && project.world.camera.zoom == 1.
            && self.trauma == 0.
        {
            self.sense = Camera2dSense {
                zoom: 1.,
                ..Default::default()
            };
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
        let mut at_bounds = false;
        if let Some(bounds) = &settings.bounds
            && pixels[0] > 0.
        {
            let half = [pixels[0] * scale * 0.5, pixels[1] * scale * 0.5];
            (at, at_bounds) = cam::confine(at, half, bounds, settings.soft_edge);
        }
        if settings.pixel_snap {
            at = cam::snap_position(at, scale);
        }
        self.at = at;
        // The shake is drawn only, so the follow never eases toward it.
        let (mut offset, _) = cam::shake_at(self.trauma, self.clock as f32, &settings.shake);
        if settings.pixel_snap {
            offset = cam::snap_position(offset, scale);
        }
        self.sense = Camera2dSense {
            zoom: 1. / scale,
            rotation: 0.,
            at_bounds,
            shaking: self.trauma > 0.01,
            cover: 0.,
        };
        Some([at[0] + offset[0], at[1] + offset[1], 1. / scale])
    }
}

