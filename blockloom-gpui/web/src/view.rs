//! Where the game camera looks from and toward, as the page draws it
//! (`gameCamera` in Loom's `src/surface3d.js`). What `camera position` and
//! `camera direction` read. Smoothing and wall clearance stay with the page,
//! so a smoothed or blocked third-person view reads where it is heading.
use blockloom_core::{components::CameraView, project::Project};
use rapier3d::glamx::{EulerRot, Quat, Vec3};

/// The eye and a unit heading. `yaw_of` answers an actor's look yaw in
/// degrees when a look rig turns the view apart from the body.
pub fn sense(project: &Project, yaw_of: impl Fn(&str) -> Option<f32>) -> ([f32; 3], [f32; 3]) {
    let world = &project.world.camera;
    let boom = Vec3::from(world.position) - Vec3::from(world.look_at);
    let Some((owner, spec)) = project
        .actors
        .iter()
        .find_map(|a| a.camera().map(|camera| (a, camera)))
    else {
        return (world.position, (-boom).normalize_or_zero().to_array());
    };
    let placement = owner.placement();
    let [x, y, z] = placement.rotation.map(f32::to_radians);
    let turn = Quat::from_euler(EulerRot::XYZ, x, y, z);
    let pivot = Vec3::from(placement.position) + turn * Vec3::from(spec.offset);
    let (eye, ahead) = match spec.view {
        CameraView::Follow => (pivot + boom, -boom),
        view => {
            let facing = match yaw_of(&owner.id) {
                Some(yaw) => Quat::from_rotation_y(yaw.to_radians()) * Vec3::NEG_Z,
                None => turn * Vec3::NEG_Z,
            };
            let first = view == CameraView::FirstPerson;
            let pitch = if first { spec.pitch } else { -spec.pitch };
            let ahead = Quat::from_rotation_y(f32::atan2(-facing.x, -facing.z))
                * (Quat::from_rotation_x(pitch.to_radians()) * Vec3::NEG_Z);
            if first {
                (pivot, ahead)
            } else {
                (pivot - ahead * spec.distance, ahead)
            }
        }
    };
    (eye.to_array(), ahead.normalize_or_zero().to_array())
}
