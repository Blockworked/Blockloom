//! Meta's native OpenXR features share the player's instance and stereo layer.

use crate::module::BlockloomModule;
use crate::quality::Scaling;
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy_mod_openxr::exts::OxrEnabledExtensions;
use bevy_mod_openxr::resources::OxrProjectionFilter;
use bevy_mod_openxr::session::OxrSession;
use bevy_mod_openxr::spaces::OxrSpaceExt;
use bevy_mod_xr::spaces::XrPrimaryReferenceSpace;
use blockloom_core::quality::VrMode;
use openxr::sys::{self, CompositionLayerSettingsFlagsFB as Filter};

pub(super) struct MetaXr;

impl BlockloomModule for MetaXr {
    fn name(&self) -> &'static str {
        "Meta XR"
    }

    fn openxr_extensions(&self, _: &World) -> openxr::ExtensionSet {
        let mut exts = openxr::ExtensionSet::default();
        exts.fb_passthrough = true;
        exts.meta_performance_metrics = true;
        exts.fb_composition_layer_settings = true;
        exts.meta_touch_controller_plus = true;
        exts.fb_touch_controller_pro = true;
        exts.fb_hand_tracking_aim = true;
        exts
    }

    fn build(&self, app: &mut App) {
        let Some(exts) = app.world().get_resource::<OxrEnabledExtensions>() else {
            return;
        };
        info!(
            "Meta XR: Touch Plus {}, Touch Pro {}, passthrough {}, projection filters {}",
            exts.meta_touch_controller_plus,
            exts.fb_touch_controller_pro,
            exts.fb_passthrough,
            exts.fb_composition_layer_settings
        );
        if exts.fb_composition_layer_settings {
            app.add_plugins(ExtractResourcePlugin::<OxrProjectionFilter>::default())
                .insert_resource(OxrProjectionFilter(Filter::EMPTY))
                .add_systems(Last, filter);
        }
    }
}

/// Take the pointing ray and the finger positions from the same prediction.
pub(super) fn hand(
    session: &OxrSession,
    tracker: &openxr::HandTracker,
    base: &XrPrimaryReferenceSpace,
    time: openxr::Time,
) -> Option<(openxr::HandJointLocations, Option<Transform>)> {
    let fallback = || {
        session
            .locate_hand_joints(tracker, base, time)
            .ok()?
            .map(|joints| (joints, None))
    };
    let extensions = session.instance().exts();
    if extensions.fb_hand_tracking_aim.is_none() {
        return fallback();
    }
    let query = sys::HandJointsLocateInfoEXT {
        ty: sys::HandJointsLocateInfoEXT::TYPE,
        next: std::ptr::null(),
        base_space: base.as_raw_openxr_space(),
        time,
    };
    let mut aim = sys::HandTrackingAimStateFB {
        ty: sys::HandTrackingAimStateFB::TYPE,
        next: std::ptr::null_mut(),
        status: sys::HandTrackingAimFlagsFB::EMPTY,
        aim_pose: sys::Posef::IDENTITY,
        pinch_strength_index: 0.0,
        pinch_strength_middle: 0.0,
        pinch_strength_ring: 0.0,
        pinch_strength_little: 0.0,
    };
    let mut joints = [sys::HandJointLocationEXT::default(); openxr::HAND_JOINT_COUNT];
    let mut output = sys::HandJointLocationsEXT {
        ty: sys::HandJointLocationsEXT::TYPE,
        next: std::ptr::from_mut(&mut aim).cast(),
        is_active: false.into(),
        joint_count: joints.len() as u32,
        joint_locations: joints.as_mut_ptr(),
    };
    let api = extensions.ext_hand_tracking.as_ref()?;
    // SAFETY: the tracker and base belong to this session. Both output buffers outlive the call.
    let result = unsafe { (api.locate_hand_joints)(tracker.as_raw(), &query, &mut output) };
    if result != sys::Result::SUCCESS {
        return fallback();
    }
    if !bool::from(output.is_active) {
        return None;
    }
    let ray = aim
        .status
        .contains(sys::HandTrackingAimFlagsFB::VALID)
        .then(|| pose(aim.aim_pose))
        .flatten();
    Some((joints, ray))
}

fn pose(pose: sys::Posef) -> Option<Transform> {
    let p = pose.position;
    let q = pose.orientation;
    let position = Vec3::new(p.x, p.y, p.z);
    let rotation = Quat::from_xyzw(q.x, q.y, q.z, q.w);
    (position.is_finite() && rotation.is_normalized())
        .then(|| Transform::from_translation(position).with_rotation(rotation))
}

fn sharpening(mode: VrMode) -> Filter {
    match mode {
        VrMode::Clarity => Filter::QUALITY_SHARPENING,
        VrMode::Balanced | VrMode::Performance => Filter::NORMAL_SHARPENING,
        VrMode::Default | VrMode::Battery => Filter::EMPTY,
    }
}

fn filter(scaling: Res<Scaling>, mut filter: ResMut<OxrProjectionFilter>) {
    filter.set_if_neq(OxrProjectionFilter(sharpening(scaling.settings.vr_mode)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_aim_poses_leave_pointing_to_the_hand_model() {
        assert_eq!(pose(sys::Posef::IDENTITY), Some(Transform::IDENTITY));
        let mut bad = sys::Posef::IDENTITY;
        bad.orientation.w = 0.0;
        assert_eq!(pose(bad), None);
        bad = sys::Posef::IDENTITY;
        bad.position.x = f32::NAN;
        assert_eq!(pose(bad), None);
    }

    #[test]
    fn no_meta_runtime_is_required() {
        let mut app = App::new();
        MetaXr.build(&mut app);
        app.update();
        assert!(!app.world().contains_resource::<OxrProjectionFilter>());
        assert!(sharpening(VrMode::Default).is_empty());
        assert!(sharpening(VrMode::Battery).is_empty());
        assert_eq!(sharpening(VrMode::Clarity), Filter::QUALITY_SHARPENING);
        assert_eq!(sharpening(VrMode::Performance), Filter::NORMAL_SHARPENING);
    }
}
