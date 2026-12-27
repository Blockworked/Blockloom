//! Read existing bounded scene planes. Never request a new scan or save anchor IDs.
use super::{Hit, OxrSession, Ray, Reading, openxr, pose, sys};
use bevy::prelude::*;
use std::ptr::{from_ref, null, null_mut};
use sys::{Handle, Result as Code, SpaceComponentTypeFB as Component};

pub(super) struct Layout {
    session: OxrSession,
    request: sys::AsyncRequestIdFB,
    started: f64,
    complete: Option<Code>,
    loaded: bool,
    planes: Vec<Plane>,
    cursor: usize,
    recenter: Option<sys::Time>,
}

impl Layout {
    pub(super) fn new(session: &OxrSession, now: f64) -> Result<Self, &'static str> {
        let api = session
            .instance()
            .exts()
            .meta_spatial_entity_discovery
            .as_ref()
            .ok_or("unsupported")?;
        let component = sys::SpaceFilterComponentMETA {
            ty: sys::SpaceFilterComponentMETA::TYPE,
            next: null(),
            component_type: Component::BOUNDED_2D,
        };
        let filter: *const sys::SpaceFilterBaseHeaderMETA = from_ref(&component).cast();
        let info = sys::SpaceDiscoveryInfoMETA {
            ty: sys::SpaceDiscoveryInfoMETA::TYPE,
            next: null(),
            filter_count: 1,
            filters: &filter,
        };
        let mut request = sys::AsyncRequestIdFB::from_raw(0);
        // SAFETY: both the filter and output are valid for this session call.
        let result = unsafe { (api.discover_spaces)(session.as_raw(), &info, &mut request) };
        if result != Code::SUCCESS {
            return Err("layout unavailable");
        }
        Ok(Self {
            session: session.clone(),
            request,
            started: now,
            complete: None,
            loaded: false,
            planes: Vec::new(),
            cursor: 0,
            recenter: None,
        })
    }

    pub(super) fn event(&mut self, event: openxr::Event<'_>) {
        if let openxr::Event::SpaceDiscoveryCompleteMETA(done) = event
            && done.request_id() == self.request
        {
            self.complete = Some(done.result());
        } else if let openxr::Event::ReferenceSpaceChangePending(change) = event {
            self.recenter = Some(change.change_time());
        } else if let openxr::Event::SpaceSetStatusCompleteFB(change) = event
            && change.result() == Code::SUCCESS
            && let Some(plane) = self.planes.iter_mut().find(|p| p.handle == change.space())
        {
            // Labels can arrive after the bounds. Re-read them within the per-frame budget.
            plane.refresh_at = 0.0;
            if change.component_type() == Component::SEMANTIC_LABELS || !change.enabled() {
                plane.surface = None;
                plane.at = None;
            }
        }
    }

    fn load(&mut self) -> Result<(), &'static str> {
        let api = self
            .session
            .instance()
            .exts()
            .meta_spatial_entity_discovery
            .as_ref()
            .ok_or("unsupported")?;
        let mut out = sys::SpaceDiscoveryResultsMETA {
            ty: sys::SpaceDiscoveryResultsMETA::TYPE,
            next: null(),
            result_capacity_input: 0,
            result_count_output: 0,
            results: null_mut(),
        };
        let retrieve = |out: &mut sys::SpaceDiscoveryResultsMETA| {
            // SAFETY: this completed request belongs to the active session. Capacity matches the buffer.
            unsafe {
                (api.retrieve_space_discovery_results)(self.session.as_raw(), self.request, out)
            }
        };
        if retrieve(&mut out) != Code::SUCCESS || out.result_count_output > 4096 {
            return Err("layout unavailable");
        }
        if out.result_count_output == 0 {
            return Err("no layout");
        }
        let mut spaces = vec![
            sys::SpaceDiscoveryResultMETA {
                space: sys::Space::NULL,
                uuid: default(),
            };
            out.result_count_output as usize
        ];
        out.result_capacity_input = out.result_count_output;
        out.results = spaces.as_mut_ptr();
        if retrieve(&mut out) != Code::SUCCESS {
            return Err("layout unavailable");
        }
        let mut handles = std::collections::HashSet::new();
        for result in spaces.into_iter().take(out.result_count_output as usize) {
            if result.space == sys::Space::NULL || !handles.insert(result.space) {
                continue;
            }
            let plane = Plane::new(&self.session, result.space);
            if self.planes.len() < 256 {
                self.planes.push(plane)
            }
        }
        self.loaded = true;
        Ok(())
    }

    pub(super) fn read(
        &mut self,
        base: sys::Space,
        time: sys::Time,
        ray: Ray,
        now: f64,
    ) -> Reading {
        if !self.loaded {
            match self.complete {
                None if now - self.started < 15.0 => return Ok(("finding surfaces", None)),
                None => return Err("timed out"),
                Some(Code::SUCCESS) => self.load()?,
                _ => return Err("layout unavailable"),
            }
        }
        if self.planes.is_empty() {
            return Err("no layout");
        }
        if self.recenter.is_some_and(|at| (time - at).as_nanos() >= 0) {
            self.recenter = None;
            self.started = now;
            for plane in &mut self.planes {
                plane.at = None;
                plane.refresh_at = 0.0;
            }
        }
        // Spread component setup and anchor relocation across frames.
        for _ in 0..self.planes.len().min(4) {
            self.planes[self.cursor].refresh(base, time, now);
            self.cursor = (self.cursor + 1) % self.planes.len();
        }
        let hit = self
            .planes
            .iter()
            .filter_map(|plane| plane.surface.as_ref()?.hit(plane.at?, ray))
            .min_by(|a, b| a.distance.total_cmp(&b.distance));
        if hit.is_none() && !self.planes.iter().any(|p| p.at.is_some()) {
            if now - self.started > 20.0 {
                return Err("no layout");
            }
            return Ok(("finding surfaces", None));
        }
        self.started = now;
        Ok(("ready", hit))
    }
}

struct Plane {
    session: OxrSession,
    handle: sys::Space,
    surface: Option<Surface>,
    at: Option<Transform>,
    requested: bool,
    refresh_at: f64,
}

impl Drop for Plane {
    fn drop(&mut self) {
        // SAFETY: each discovery handle has one owner, dropped before its session.
        unsafe { (self.session.instance().fp().destroy_space)(self.handle) };
    }
}

impl Plane {
    fn new(session: &OxrSession, handle: sys::Space) -> Self {
        Self {
            session: session.clone(),
            handle,
            surface: None,
            at: None,
            requested: false,
            refresh_at: 0.0,
        }
    }

    fn enabled(&self, kind: Component) -> bool {
        let Some(api) = &self.session.instance().exts().fb_spatial_entity else {
            return false;
        };
        let mut status = sys::SpaceComponentStatusFB {
            ty: sys::SpaceComponentStatusFB::TYPE,
            next: null_mut(),
            enabled: false.into(),
            change_pending: false.into(),
        };
        // SAFETY: the handle stays live throughout both calls. Component enablement is asynchronous.
        let result = unsafe { (api.get_space_component_status)(self.handle, kind, &mut status) };
        if result != Code::SUCCESS {
            return false;
        }
        if bool::from(status.enabled) {
            return true;
        }
        if !self.requested && !bool::from(status.change_pending) {
            let info = sys::SpaceComponentStatusSetInfoFB {
                ty: sys::SpaceComponentStatusSetInfoFB::TYPE,
                next: null(),
                component_type: kind,
                enabled: true.into(),
                timeout: sys::Duration::from_nanos(5_000_000_000),
            };
            let mut id = sys::AsyncRequestIdFB::from_raw(0);
            unsafe { (api.set_space_component_status)(self.handle, &info, &mut id) };
        }
        false
    }

    fn refresh(&mut self, base: sys::Space, time: sys::Time, now: f64) {
        if now < self.refresh_at {
            return;
        }
        self.refresh_at = now + 0.25;
        self.at = None;
        if self.surface.is_none() {
            let located = self.enabled(Component::LOCATABLE);
            let bounded = self.enabled(Component::BOUNDED_2D);
            let labels = self.enabled(Component::SEMANTIC_LABELS);
            self.requested = true;
            if !located || !bounded {
                return;
            }
            self.surface = self.description(labels);
            if self.surface.is_none() {
                return;
            }
        }
        let mut location = sys::SpaceLocation {
            ty: sys::SpaceLocation::TYPE,
            next: null_mut(),
            location_flags: sys::SpaceLocationFlags::EMPTY,
            pose: sys::Posef::IDENTITY,
        };
        let valid =
            sys::SpaceLocationFlags::POSITION_VALID | sys::SpaceLocationFlags::ORIENTATION_VALID;
        // SAFETY: both spaces and the predicted time are from this session.
        let result = unsafe {
            (self.session.instance().fp().locate_space)(self.handle, base, time, &mut location)
        };
        if result == Code::SUCCESS && location.location_flags.contains(valid) {
            self.at = pose(location.pose);
        }
    }

    fn description(&self, labelled: bool) -> Option<Surface> {
        let api = self.session.instance().exts().fb_scene.as_ref()?;
        let session = self.session.as_raw();
        let mut rect = sys::Rect2Df::default();
        // SAFETY: this plane has an enabled 2D bounds component.
        if unsafe { (api.get_space_bounding_box2_d)(session, self.handle, &mut rect) }
            != Code::SUCCESS
        {
            return None;
        }
        let min = Vec2::new(rect.offset.x, rect.offset.y);
        let max = min + Vec2::new(rect.extent.width, rect.extent.height);
        if !min.is_finite() || !max.is_finite() || !max.cmpgt(min).all() {
            return None;
        }
        let mut vertices = [sys::Vector2f::default(); 512];
        let mut boundary = sys::Boundary2DFB {
            ty: sys::Boundary2DFB::TYPE,
            next: null(),
            vertex_capacity_input: vertices.len() as u32,
            vertex_count_output: 0,
            vertices: vertices.as_mut_ptr(),
        };
        // SAFETY: the fixed output arrays match the declared capacities.
        let result = unsafe { (api.get_space_boundary2_d)(session, self.handle, &mut boundary) };
        let outline = if result == Code::SUCCESS {
            vertices
                .get(..boundary.vertex_count_output as usize)?
                .iter()
                .map(|v| Vec2::new(v.x, v.y))
                .collect()
        } else if result == Code::ERROR_SIZE_INSUFFICIENT {
            return None;
        } else {
            Vec::new()
        };
        let mut text = [0u8; 256];
        let mut labels = sys::SemanticLabelsFB {
            ty: sys::SemanticLabelsFB::TYPE,
            next: null(),
            buffer_capacity_input: text.len() as u32,
            buffer_count_output: 0,
            buffer: text.as_mut_ptr().cast(),
        };
        let label = if labelled
            && unsafe { (api.get_space_semantic_labels)(session, self.handle, &mut labels) }
                == Code::SUCCESS
        {
            String::from_utf8_lossy(text.split(|b| *b == 0).next().unwrap_or_default()).into_owned()
        } else {
            String::new()
        };
        Some(Surface {
            min,
            max,
            outline,
            label,
        })
    }
}

struct Surface {
    min: Vec2,
    max: Vec2,
    outline: Vec<Vec2>,
    label: String,
}

impl Surface {
    fn contains(&self, point: Vec2) -> bool {
        if !point.cmpge(self.min).all() || !point.cmple(self.max).all() {
            return false;
        }
        if self.outline.len() < 3 {
            return self.outline.is_empty();
        }
        let mut inside = false;
        let mut a = *self.outline.last().unwrap();
        for &b in &self.outline {
            if (a.y > point.y) != (b.y > point.y)
                && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
            {
                inside = !inside;
            }
            a = b;
        }
        inside
    }

    fn hit(&self, at: Transform, ray: Ray) -> Option<Hit> {
        let inverse = at.rotation.conjugate();
        let origin = inverse * (ray.origin - at.translation);
        let direction = inverse * ray.direction;
        if direction.z.abs() < 0.00001 {
            return None;
        }
        let distance = -origin.z / direction.z;
        if !(0.0..=ray.reach).contains(&distance)
            || !self.contains((origin + direction * distance).truncate())
        {
            return None;
        }
        Some(Hit {
            point: ray.origin + ray.direction * distance,
            normal: at.rotation * Vec3::Z * -direction.z.signum(),
            distance,
            label: self.label.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_surfaces_use_their_local_bounds_and_cut_out_missing_corners() {
        let surface = Surface {
            min: Vec2::ZERO,
            max: Vec2::splat(2.0),
            outline: vec![Vec2::ZERO, Vec2::X * 2.0, Vec2::Y * 2.0],
            label: "TABLE".into(),
        };
        let at = Transform::from_xyz(2.0, 0.8, 3.0)
            .with_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2));
        let ray = Ray {
            origin: Vec3::new(2.5, 1.8, 2.5),
            direction: Vec3::NEG_Y,
            reach: 1.5,
        };
        let hit = surface.hit(at, ray).unwrap();
        assert!(hit.normal.distance(Vec3::Y) < 0.0001);
        assert!((hit.distance - 1.0).abs() < 0.0001);
        assert_eq!(hit.label, "TABLE");
        assert!(
            surface
                .hit(
                    at,
                    Ray {
                        origin: Vec3::new(3.5, 1.8, 1.5),
                        ..ray
                    }
                )
                .is_none()
        );
        assert!(
            surface
                .hit(
                    at,
                    Ray {
                        direction: Vec3::Y,
                        ..ray
                    }
                )
                .is_none()
        );
        assert!(
            surface
                .hit(
                    at,
                    Ray {
                        direction: Vec3::X,
                        ..ray
                    }
                )
                .is_none()
        );
        assert!(surface.hit(at, Ray { reach: 0.2, ..ray }).is_none());
    }
}
