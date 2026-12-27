//! XR_META_environment_raycast owns a single asynchronous raycaster per pointer.
use super::{Hit, OxrSession, Ray, Reading, Vec3, pose, sys};
use std::ptr::{from_ref, null, null_mut};
use sys::{EnvironmentRaycastHitStatusMETA as Status, Handle, Result as ResultCode};

pub(super) struct Depth {
    session: OxrSession,
    pending: Option<sys::FutureEXT>,
    handle: sys::EnvironmentRaycasterMETA,
    started: f64,
}

impl Depth {
    pub(super) fn new(session: &OxrSession, now: f64) -> Result<Self, &'static str> {
        let api = session
            .instance()
            .exts()
            .meta_environment_raycast
            .as_ref()
            .ok_or("unsupported")?;
        let info = sys::EnvironmentRaycasterCreateInfoMETA {
            ty: sys::EnvironmentRaycasterCreateInfoMETA::TYPE,
            next: null(),
        };
        let mut future = sys::FutureEXT::default();
        // SAFETY: this session owns the extension. The output lives through the call.
        let result = unsafe {
            (api.create_environment_raycaster_async)(session.as_raw(), &info, &mut future)
        };
        if result != ResultCode::SUCCESS {
            return Err("depth unavailable");
        }
        Ok(Self {
            session: session.clone(),
            pending: Some(future),
            handle: sys::EnvironmentRaycasterMETA::NULL,
            started: now,
        })
    }

    fn ready(&mut self, now: f64) -> Result<bool, &'static str> {
        let Some(future) = self.pending else {
            return Ok(true);
        };
        if now - self.started > 10.0 {
            return Err("timed out");
        }
        let instance = self.session.instance();
        let api = instance.exts().ext_future.as_ref().ok_or("unsupported")?;
        let query = sys::FuturePollInfoEXT {
            ty: sys::FuturePollInfoEXT::TYPE,
            next: null(),
            future,
        };
        let mut out = sys::FuturePollResultEXT {
            ty: sys::FuturePollResultEXT::TYPE,
            next: null_mut(),
            state: sys::FutureStateEXT::PENDING,
        };
        // SAFETY: only an outstanding future of this session can be polled.
        let result = unsafe { (api.poll_future)(instance.as_raw(), &query, &mut out) };
        if result != ResultCode::SUCCESS {
            return Err("depth unavailable");
        }
        if out.state != sys::FutureStateEXT::READY {
            return Ok(false);
        }
        let api = instance
            .exts()
            .meta_environment_raycast
            .as_ref()
            .ok_or("unsupported")?;
        let mut complete = sys::EnvironmentRaycasterCreateCompletionMETA {
            ty: sys::EnvironmentRaycasterCreateCompletionMETA::TYPE,
            next: null_mut(),
            future_result: ResultCode::ERROR_RUNTIME_FAILURE,
            environment_raycaster: sys::EnvironmentRaycasterMETA::NULL,
        };
        // SAFETY: completion consumes a ready future once and initializes the handle on success.
        let result = unsafe {
            (api.create_environment_raycaster_complete)(
                self.session.as_raw(),
                future,
                &mut complete,
            )
        };
        if result != ResultCode::SUCCESS {
            return Err("depth unavailable");
        }
        self.pending = None;
        if complete.future_result != ResultCode::SUCCESS
            || complete.environment_raycaster == sys::EnvironmentRaycasterMETA::NULL
        {
            return Err("depth unavailable");
        }
        self.handle = complete.environment_raycaster;
        Ok(true)
    }

    pub(super) fn read(
        &mut self,
        base: sys::Space,
        time: sys::Time,
        ray: Ray,
        now: f64,
    ) -> Reading {
        if !self.ready(now)? {
            return Ok(("starting", None));
        }
        let api = self
            .session
            .instance()
            .exts()
            .meta_environment_raycast
            .as_ref()
            .ok_or("unsupported")?;
        let limit = sys::EnvironmentRaycastFilterDistanceMETA {
            ty: sys::EnvironmentRaycastFilterDistanceMETA::TYPE,
            next: null(),
            max_distance: ray.reach,
        };
        let filter: *const sys::EnvironmentRaycastFilterBaseHeaderMETA = from_ref(&limit).cast();
        let xyz = |v: Vec3| sys::Vector3f {
            x: v.x,
            y: v.y,
            z: v.z,
        };
        let query = sys::EnvironmentRaycastHitGetInfoMETA {
            ty: sys::EnvironmentRaycastHitGetInfoMETA::TYPE,
            next: null(),
            base_space: base,
            time,
            origin: xyz(ray.origin),
            direction: xyz(ray.direction),
            filter_count: 1,
            filters: &filter,
        };
        let mut out = sys::EnvironmentRaycastHitMETA {
            ty: sys::EnvironmentRaycastHitMETA::TYPE,
            next: null(),
            status: Status::NO_HIT,
            pose: sys::Posef::IDENTITY,
        };
        // SAFETY: the raycaster, base and time are from this session. The filter outlives the query.
        let result = unsafe { (api.perform_environment_raycast)(self.handle, &query, &mut out) };
        if result != ResultCode::SUCCESS {
            return Err("depth unavailable");
        }
        Ok(("ready", hit(ray, &out)))
    }
}

fn hit(ray: Ray, out: &sys::EnvironmentRaycastHitMETA) -> Option<Hit> {
    if out.status != Status::HIT {
        return None;
    }
    let surface = pose(out.pose)?;
    let point = surface.translation;
    let offset = point - ray.origin;
    let distance = offset.length();
    if distance > ray.reach || offset.dot(ray.direction) <= 0.0 {
        return None;
    }
    Some(Hit {
        point,
        normal: surface.rotation * Vec3::Z,
        distance,
        label: String::new(),
    })
}

impl Drop for Depth {
    fn drop(&mut self) {
        let instance = self.session.instance();
        if let Some(future) = self.pending.take()
            && let Some(api) = &instance.exts().ext_future
        {
            let info = sys::FutureCancelInfoEXT {
                ty: sys::FutureCancelInfoEXT::TYPE,
                next: null(),
                future,
            };
            // SAFETY: dropping the last owner cancels only an unconsumed future.
            unsafe { (api.cancel_future)(instance.as_raw(), &info) };
        }
        if self.handle != sys::EnvironmentRaycasterMETA::NULL
            && let Some(api) = &instance.exts().meta_environment_raycast
        {
            // SAFETY: the owning session is still live and this handle has a single owner.
            unsafe { (api.destroy_environment_raycaster)(self.handle) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_visible_hit_in_reach_has_a_position() {
        let ray = Ray {
            origin: Vec3::ZERO,
            direction: Vec3::NEG_Z,
            reach: 2.0,
        };
        let mut result = sys::EnvironmentRaycastHitMETA {
            ty: sys::EnvironmentRaycastHitMETA::TYPE,
            next: null(),
            status: Status::HIT,
            pose: sys::Posef::IDENTITY,
        };
        result.pose.position.z = -1.5;
        let found = hit(ray, &result).unwrap();
        assert_eq!(found.distance, 1.5);
        assert_eq!(found.normal, Vec3::Z);
        result.status = Status::HIT_POINT_OCCLUDED;
        assert!(hit(ray, &result).is_none());
        result.status = Status::HIT;
        for z in [1.0, -2.1, f32::NAN] {
            result.pose.position.z = z;
            assert!(hit(ray, &result).is_none());
        }
    }
}
