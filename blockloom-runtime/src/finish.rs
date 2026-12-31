//! Opaque forward material. The base still owns texture sampling and shadows.
use bevy::{
    mesh::MeshVertexBufferLayoutRef,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    prelude::*,
    reflect::TypePath,
    render::{
        render_resource::{AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError},
        storage::ShaderBuffer,
    },
    shader::ShaderRef,
};
use blockloom_core::finish::Finish;

pub type Coated = ExtendedMaterial<StandardMaterial, Coating>;

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct Coating {
    #[uniform(100)]
    low: Vec4,
    #[uniform(100)]
    mid: Vec4,
    #[uniform(100)]
    high: Vec4,
    #[uniform(100)]
    axis: Vec4,
    #[storage(101, read_only)]
    globals: Handle<ShaderBuffer>,
    #[texture(102)]
    pub surface_state: Option<Handle<Image>>,
}

impl MaterialExtension for Coating {
    fn fragment_shader() -> ShaderRef {
        crate::batching::instanced_shader()
    }
    fn specialize(
        _: &MaterialExtensionPipeline,
        d: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(f) = &mut d.fragment {
            f.shader_defs.push("LOOM_FINISH".into());
            #[cfg(any(debug_assertions, feature = "finish-trial"))]
            if std::env::var_os("BLOCKLOOM_COMPARE_COSINE").is_some() {
                f.shader_defs.push("LOOM_COSINE".into());
            }
            if std::env::var_os("BLOCKLOOM_TRACE_FINISH").is_some() {
                info!("Finish pipeline {:?}", f.shader_defs);
            }
        }
        Ok(())
    }
}

// The camera meter reads shaded pixels. Keep gameplay readers on base PBR.
pub fn enabled(project: &blockloom_core::project::Project) -> bool {
    use blockloom_core::value::{Op, Value};
    fn reads(v: &Value) -> bool {
        match v {
            Value::Op {
                op: Op::Ext(name), ..
            } if &**name == "SceneLuminance" => true,
            Value::Op { args, .. } | Value::Call { args, .. } => args.iter().any(reads),
            _ => false,
        }
    }
    if !project.actors.iter().any(|a| {
        a.components
            .material()
            .is_some_and(|m| !m.finishes.is_empty())
    }) {
        return false;
    }
    if project.world.lighting.ray_tracing.enabled
        || project.world.post.ssr.enabled
        || project.world.post.auto_exposure.enabled
        || !project.systems.is_empty()
        || project.actors.iter().any(|a| {
            let mut found = a.components.scripts().next().is_some()
                || a.components.volume().is_some_and(|v| {
                    v.overrides.ssr.get() == Some(true)
                        || v.overrides.auto_exposure.get() == Some(true)
                });
            a.graph.walk_instructions(&mut |instruction| {
                found |= matches!(
                    instruction.kind,
                    blockloom_core::blocks::InstructionKind::SetRayTracing { enabled: true }
                );
            });
            a.graph
                .clone()
                .visit_values_mut(&mut |v, _| found |= reads(v));
            found
        })
    {
        warn!(
            "Using base PBR: preview finishes with fixed exposure, forward lighting and no scripts or scene luminance reporters."
        );
        return false;
    }
    cfg!(any(
        target_os = "linux",
        target_os = "windows",
        target_os = "macos"
    )) && std::env::var_os("BLOCKLOOM_PLAIN_MATERIALS").is_none()
}

pub fn attach(world: &mut World, id: Entity, base: StandardMaterial, mut f: Finish, model: bool) {
    if !world.contains_resource::<Assets<Coated>>() || world.get_entity(id).is_err() {
        return;
    }
    f.normalize();
    let stop = |s: &str, w| {
        LinearRgba::from(crate::world::parse_color(s))
            .to_vec4()
            .truncate()
            .extend(w)
    };
    let (y, x) = f.angle.to_radians().sin_cos();
    if std::env::var_os("BLOCKLOOM_TRACE_FINISH").is_some() {
        info!("Finish slot {:?} on {:?}", f.slot, id);
    }
    let extension = Coating {
        low: stop(&f.low, f.strength),
        mid: stop(&f.middle, f.midpoint),
        high: stop(&f.high, f.grain),
        axis: Vec4::new(x, y, f.lighting, if model { 1. } else { 0. }),
        globals: world
            .resource::<crate::materials::SurfaceGlobals>()
            .buffer
            .clone(),
        surface_state: None,
    };
    let h = world
        .resource_mut::<Assets<Coated>>()
        .add(Coated { base, extension });
    world
        .entity_mut(id)
        .remove::<MeshMaterial3d<StandardMaterial>>()
        .insert(MeshMaterial3d(h));
}

// Convert only the actual loaded primitive, never its stand-in or the shared asset.
pub fn model_slot(world: &mut World, id: Entity, f: Finish) {
    let Some(h) = world.get::<MeshMaterial3d<StandardMaterial>>(id) else {
        return;
    };
    let Some(base) = world
        .resource::<Assets<StandardMaterial>>()
        .get(&h.0)
        .cloned()
    else {
        return;
    };
    if base.alpha_mode == AlphaMode::Opaque
        && !base.unlit
        && base.diffuse_transmission == 0.
        && base.specular_transmission == 0.
    {
        attach(world, id, base, f, true);
    }
}

pub fn patch(source: &str) -> Result<String, &'static str> {
    let line = "        direct_light += light_contrib * shadow;";
    if source.matches(line).count() != 3 {
        return Err("the three shadowed direct lights");
    }
    let mut out = String::with_capacity(source.len() + 5000);
    let mut parts = source.split(line);
    out.push_str(parts.next().unwrap());
    let local = "view_bindings::clustered_lights.data[light_id].position_radius.xyz - in.world_position.xyz";
    for (tail, (dir, local_source)) in parts.zip([
        (local, true),
        (local, true),
        (
            "view_bindings::lights.directional_lights[i].direction_to_light",
            false,
        ),
    ]) {
        out.push_str(&format!("        @if(LOOM_FINISH)\n        direct_light += light_contrib * shadow * loom_response(in, {dir}, {local_source});\n        @else\n{line}"));
        out.push_str(tail);
    }
    out.push_str(include_str!("shaders/finish.wesl"));
    Ok(out)
}
