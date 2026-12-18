//! Runtime changes are serialized with the frame and discarded on Stop.
use blockloom_core::{components::ActorComponent as C, project::Project, vm::Effect};

pub(super) fn apply(project: &mut Project, effect: &Effect) -> bool {
    use Effect::*;
    let (id, component) = match effect {
        SetRayTracing { enabled } => {
            project.world.lighting.ray_tracing.enabled = *enabled;
            return true;
        }
        SetGiBounces { bounces } => {
            project.world.lighting.ray_tracing.bounces = (bounces.round() as u32).clamp(1, 8);
            return true;
        }
        SetGiSamples { samples } => {
            project.world.lighting.ray_tracing.samples = (samples.round() as u32).clamp(1, 32);
            return true;
        }
        SetExposure { ev } => {
            project.world.post.exposure_ev = ev.clamp(-10., 30.);
            return true;
        }
        SetFogDensity { density } => {
            let fog = &mut project.world.fog.height;
            fog.enabled = *density > 0.;
            if fog.enabled {
                fog.distance = (1. / density).clamp(0.1, 1e7);
            }
            return true;
        }
        SetCameraView { actor, .. } | SetCameraFov { actor, .. } | SetCameraPitch { actor, .. } => {
            (actor, "Camera")
        }
        SetLightIntensity { actor, .. } | SetLightShadows { actor, .. } => (actor, "Light"),
        SetEmissiveStrength { actor, .. } => (actor, "Material"),
        _ => return false,
    };
    let target = if component == "Camera" {
        project.actors.iter_mut().find(|a| a.camera().is_some())
    } else {
        project.actor_mut(id)
    };
    if let Some(part) = target.and_then(|a| a.components.get_mut(component)) {
        match (part, effect) {
            (C::Camera { camera }, SetCameraView { view, .. }) => camera.view = *view,
            (C::Camera { camera }, SetCameraFov { fov, .. }) => camera.fov = fov.clamp(10., 150.),
            (C::Camera { camera }, SetCameraPitch { degrees, .. }) => {
                camera.pitch = degrees.clamp(-89., 89.)
            }
            (C::Light { light }, SetLightIntensity { intensity, .. }) => {
                light.intensity = intensity.clamp(0., 1e6)
            }
            (C::Light { light }, SetLightShadows { enabled, .. }) => light.shadows = *enabled,
            (C::Material { material, .. }, SetEmissiveStrength { strength, .. }) => {
                material.emissive_energy = strength.clamp(0., 100.)
            }
            _ => {}
        }
    }
    true
}
