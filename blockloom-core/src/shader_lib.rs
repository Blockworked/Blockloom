//! Blockloom's own WESL modules: hashes, noise, FBM, scattering, the
//! standard per-view uniform and the sky. The runtime registers each as
//! `blockloom::<name>`, so the built-in passes and a project's surface files
//! import them the way they import Bevy's (`import blockloom::fbm::fbm3;`).
//! Kept here rather than in the runtime so the editor's shader check
//! resolves them too.

use std::borrow::Cow;
use wesl::syntax::{ModulePath, PathOrigin};

/// The package every module lives under.
pub const PACKAGE: &str = "blockloom";

/// Every module, by name under [`PACKAGE`].
pub const MODULES: &[(&str, &str)] = &[
    ("hash", include_str!("shaders/hash.wesl")),
    ("noise", include_str!("shaders/noise.wesl")),
    ("fbm", include_str!("shaders/fbm.wesl")),
    ("scattering", include_str!("shaders/scattering.wesl")),
    ("frame", include_str!("shaders/frame.wesl")),
    ("sky", include_str!("shaders/sky.wesl")),
    ("fog", include_str!("shaders/fog.wesl")),
    ("blue_noise", include_str!("shaders/blue_noise.wesl")),
    ("clouds", include_str!("shaders/clouds.wesl")),
    ("space", include_str!("shaders/space.wesl")),
    ("planet", include_str!("shaders/planet.wesl")),
    ("texturing", include_str!("shaders/texturing.wesl")),
    ("water", include_str!("shaders/water.wesl")),
    ("vfx", include_str!("shaders/vfx.wesl")),
];

/// Modules plugins ship, by name under [`PACKAGE`]. Set by whoever loaded the
/// plugins (the editor, the world) so [`link`] resolves what a surface file
/// imports from them.
static EXTRA: std::sync::RwLock<Vec<(String, String)>> = std::sync::RwLock::new(Vec::new());

/// Replaces the plugin modules. A name that is one of the built-in modules is
/// ignored: a plugin can add to the library but never override it.
pub fn set_extra(modules: Vec<(String, String)>) {
    let kept = modules
        .into_iter()
        .filter(|(name, _)| module(name).is_none())
        .collect();
    if let Ok(mut extra) = EXTRA.write() {
        *extra = kept;
    }
}

/// The plugin modules as last set.
pub fn extra() -> Vec<(String, String)> {
    EXTRA.read().map(|e| e.clone()).unwrap_or_default()
}

pub fn module(name: &str) -> Option<&'static str> {
    MODULES
        .iter()
        .find(|(module, _)| *module == name)
        .map(|(_, source)| *source)
}

/// Link `source` against the library into one WGSL module, with `features`
/// deciding its `@if`s (anything unnamed is off). Only `blockloom::` imports
/// resolve here; Bevy's modules exist on the GPU side alone.
pub fn link(source: &str, features: &[(&str, bool)]) -> Result<String, String> {
    let mut resolver = wesl::resolver::VirtualResolver::new();
    let root = ModulePath::new(PathOrigin::Absolute, vec!["root".to_string()]);
    resolver.add_module(root.clone(), Cow::Borrowed(source));
    for (name, text) in MODULES {
        resolver.add_module(
            ModulePath::new(
                PathOrigin::Package(PACKAGE.to_string()),
                vec![name.to_string()],
            ),
            Cow::Borrowed(*text),
        );
    }
    let options = wesl::CompileOptions {
        // Keep everything, so every function gets type-checked, called or not.
        strip: false,
        validate: false,
        // Bevy compiles with visibility off, so an item is as importable here as there.
        visibility: false,
        features: wesl::Features {
            default: wesl::Feature::Disable,
            flags: features
                .iter()
                .map(|(name, on)| (name.to_string(), wesl::Feature::from(*on)))
                .collect(),
        },
        ..Default::default()
    };
    for (name, text) in extra() {
        resolver.add_module(
            ModulePath::new(PathOrigin::Package(PACKAGE.to_string()), vec![name]),
            Cow::Owned(text),
        );
    }
    wesl::compile(&root, &options, &resolver)
        .map(|result| result.to_string())
        .map_err(|error| error.to_string())
}

/// [`link`], then naga's full parse and validation of the result.
pub fn validate(source: &str, features: &[(&str, bool)]) -> Result<(), String> {
    let wgsl = link(source, features)?;
    let module =
        naga::front::wgsl::parse_str(&wgsl).map_err(|error| error.emit_to_string(&wgsl))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
    .validate(&module)
    .map_err(|error| error.emit_to_string(&wgsl))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_module_links_and_validates() {
        // As the root, so every declaration is kept and checked.
        for (name, source) in MODULES {
            validate(source, &[]).unwrap_or_else(|error| panic!("{name}: {error}"));
        }
    }

    #[test]
    fn a_plugin_module_is_importable_but_cannot_replace_a_built_in() {
        set_extra(vec![
            (
                "plugin_test_glow".to_string(),
                "fn glow(x: f32) -> f32 { return x * 2.0; }".to_string(),
            ),
            ("hash".to_string(), "fn hash21() {}".to_string()),
        ]);
        let root = "\
import blockloom::plugin_test_glow::glow;
import blockloom::hash::hash21;

@fragment
fn main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(glow(hash21(position.xy)));
}
";
        let verdict = validate(root, &[]);
        set_extra(Vec::new());
        verdict.unwrap();
        assert!(validate(root, &[]).is_err(), "gone once cleared");
    }

    #[test]
    fn modules_are_usable_from_an_entry_point() {
        let root = "\
import blockloom::fbm::{fbm2, fbm3, ridged3, turbulence2};
import blockloom::noise::{value2, value3, worley2, worley3};
import blockloom::hash::{hash21, hash33};
import blockloom::scattering::{henyey_greenstein, scatter_step, beer_powder};
import blockloom::frame::{FrameUniforms, exposure_scale, luminance, full_texel};

@group(0) @binding(0) var<uniform> frame: FrameUniforms;

@fragment
fn main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = position.xy * frame.target_texel;
    let p = vec3<f32>(uv, frame.time);
    let density = fbm3(p, 5u, 2.0, 0.5) + ridged3(p, 3u, 2.0, 0.5) + turbulence2(uv, 4u, 2.0, 0.5)
        + fbm2(uv, 4u, 2.0, 0.5) + value2(uv) + value3(p) + worley2(uv).x + worley3(p).y
        + hash21(uv) + hash33(p).z + f32(full_texel(vec2<i32>(position.xy)).x);
    let phase = henyey_greenstein(dot(normalize(p), frame.sun_direction), 0.6);
    let light = scatter_step(frame.sun_color.rgb * phase, vec3<f32>(density), 0.5);
    let shade = light * exposure_scale(frame.exposure) * beer_powder(density, 1.0);
    return vec4<f32>(shade, luminance(shade));
}
";
        validate(root, &[]).unwrap();
    }

    #[test]
    fn texturing_samples_from_a_fragment() {
        let root = "\
import blockloom::texturing::{SurfaceGlobals, MaskUniforms, DetailUniforms, triplanar_weights,
    triplanar, triplanar_array, triplanar_normal, triplanar_normal_array, sample_uv, macro_noise,
    macro_tint, blend_detail, apply_masks, blend_debug, slope_degrees};

@group(0) @binding(0) var<storage, read> globals: SurfaceGlobals;
@group(0) @binding(1) var<uniform> masks: MaskUniforms;
@group(0) @binding(2) var<uniform> detail: DetailUniforms;
@group(0) @binding(3) var albedo: texture_2d<f32>;
@group(0) @binding(4) var layers: texture_2d_array<f32>;
@group(0) @binding(5) var linear: sampler;

@fragment
fn main(@location(0) pos: vec3<f32>, @location(1) n: vec3<f32>) -> @location(0) vec4<f32> {
    let gx = dpdx(pos);
    let gy = dpdy(pos);
    let w = triplanar_weights(n, 4.0);
    let stochastic = detail.tiling.x > 0.5;
    var color = triplanar(albedo, linear, pos, gx, gy, w, 0.5, stochastic, detail.tiling.y);
    color += triplanar_array(layers, linear, 2, pos, gx, gy, w, 0.5, stochastic, 0.5);
    color += sample_uv(albedo, linear, pos.xz, gx.xz, gy.xz, true, 0.5);
    let bumped = triplanar_normal(albedo, linear, pos, gx, gy, n, w, 1.0, stochastic, 0.5);
    let layered = triplanar_normal_array(layers, linear, 1, pos, gx, gy, n, w, 1.0, false, 0.5);
    let tint = macro_tint(macro_noise(pos.xz, detail.tiling.w), detail.tiling.z);
    let normal = blend_detail(bumped, layered, n, detail.detail.x, length(pos), detail.detail.z);
    let masked = apply_masks(color.rgb * tint, 0.5, slope_degrees(normal), pos.y, 0.5, masks, globals);
    let debug = blend_debug(vec4<f32>(1.0, 0.0, 0.0, 0.0), masked.coverage);
    return vec4<f32>(mix(masked.albedo, debug, globals.weather.z), masked.roughness);
}
";
        validate(root, &[]).unwrap();
    }

    #[test]
    fn features_pick_a_branch() {
        let root = "\
@if(WIDE) const WIDTH: f32 = 2.0;
@else const WIDTH: f32 = 1.0;
";
        assert!(link(root, &[("WIDE", true)]).unwrap().contains("2.0"));
        assert!(link(root, &[]).unwrap().contains("1.0"));
    }

    #[test]
    fn an_unknown_module_is_an_error() {
        let root = "import blockloom::nothing::here;\nfn f() -> f32 { return here(); }\n";
        assert!(validate(root, &[]).is_err());
    }
}
