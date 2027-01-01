//! Impact scars (`blockloom_core::scar`) in the world. The simulation keeps
//! one clock in seconds, turns each scarred body to where it stands by then
//! and writes the clock to the save. The drawing world gets that clock with
//! the tick and the bodies' turns with their poses, and draws two things from
//! them: the scar on the body itself (`shaders/scar.wesl`), and a light for
//! each place with a ScarSite, worked out for where the place is. No camera
//! has a say in either.
//!
//! A place's light is a narrow spot that stands at the scar, or on the line to
//! it when that is too far off for a shadow map, as strong as the true one is
//! at the place's middle.

use crate::engine::{ActorId, Engine, PendingEffects};
use crate::simulation::{SimStep, is_authority};
use crate::world::{parse_color, transform_of};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::math::DVec3;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use blockloom_core::scar::{Ball, Body, ImpactScar, ScarSense, ScarSite, arriving};
use blockloom_core::scene::Visual;
use blockloom_core::sense;
use blockloom_protocol::RuntimeMessage;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Seconds of play between two writes of the clock.
const WRITE_EVERY: f64 = 2.0;

/// Scars that light one place at once: the brightest there.
pub const LIGHTS: usize = 8;

/// A light stands at most this many site radii away. Farther, its cone would
/// be too thin for the shader to tell middle from edge.
const REACH: f64 = 40.0;

/// How far past the place its light ranges, in distances to it.
const RANGE: f32 = 3.0;

/// The clock every impact scar goes by.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct ScarClock {
    /// Seconds, once a run with scars has told.
    pub seconds: Option<f64>,
    /// The run and save slot it was begun for.
    run: Option<(u64, u64)>,
    written: f64,
}

pub(crate) fn register_simulation(app: &mut App) {
    app.init_resource::<ScarClock>()
        .add_systems(
            FixedUpdate,
            tick.in_set(SimStep::Animation).run_if(is_authority),
        )
        .add_systems(FixedUpdate, publish.in_set(SimStep::ClearEffects));
}

pub(crate) fn register(app: &mut App) {
    bevy::asset::embedded_asset!(app, "shaders/scar.wesl");
    app.add_plugins(MaterialPlugin::<ScarMaterial>::default())
        .init_resource::<Lit>()
        .add_systems(
            PostUpdate,
            dress
                .before(crate::culling::select_lod)
                .run_if(crate::is_3d),
        )
        .add_systems(
            PostUpdate,
            (paint, light)
                .chain()
                .after(bevy::transform::TransformSystems::Propagate)
                .before(bevy::camera::visibility::VisibilitySystems::CheckVisibility)
                .before(bevy::light::SimulationLightSystems::UpdateBounds)
                .before(bevy::light::SimulationLightSystems::AssignLightsToClusters)
                .before(bevy::light::SimulationLightSystems::UpdateLightFrusta)
                .run_if(crate::is_3d),
        );
}

/// The scar an actor carries right now, if it is on a round body.
fn scar_of<'a>(engine: &'a Engine, id: &str) -> Option<(&'a ImpactScar, f32, Quat)> {
    if !engine.has_component(id, "ImpactScar") {
        return None;
    }
    let actor = engine.actor(id)?;
    let scar = actor.components.impact_scar()?;
    let Some(Visual::Sphere { radius, .. }) = actor.visual() else {
        return None;
    };
    Some((
        scar,
        *radius,
        transform_of(&actor.components.placement()).rotation,
    ))
}

fn has_scars(engine: &Engine) -> bool {
    (engine.entities.keys()).any(|id| engine.has_component(id, "ImpactScar"))
}

/// Moves the clock on, turns the bodies to it and writes it down.
fn tick(
    mut clock: ResMut<ScarClock>,
    mut engine: NonSendMut<Engine>,
    effects: Res<PendingEffects>,
    fixed: Res<Time<Fixed>>,
    mut bodies: Query<(&ActorId, &mut Transform)>,
) {
    if !engine.running {
        if *clock != ScarClock::default() {
            *clock = ScarClock::default();
        }
        return;
    }
    if engine.rebuild {
        return;
    }
    let scars = has_scars(&engine);
    if !scars && clock.run.is_none() {
        return;
    }
    let run = (engine.started_at.to_bits(), engine.save_serial);
    let begun = clock.run != Some(run);
    if begun {
        let kept = engine.save_data.scar_clock.unwrap_or(0.0);
        *clock = ScarClock {
            seconds: Some(kept),
            run: Some(run),
            written: kept,
        };
    }
    let mut now = clock.seconds.unwrap_or(0.0);
    let mut write = false;
    if !engine.paused && !begun {
        now += fixed.timestep().as_secs_f64();
    }
    for (_, args) in crate::verbs::calls(&effects, "set_scar_clock") {
        if let Some(seconds) = args.first().and_then(|v| v.as_f64())
            && seconds.is_finite()
        {
            now = seconds.clamp(-1.0e9, 1.0e9);
            write = true;
        }
    }
    clock.seconds = Some(now);
    let mut keep = false;
    for (id, mut transform) in &mut bodies {
        let Some((scar, _, rest)) = scar_of(&engine, &id.0) else {
            continue;
        };
        keep |= scar.saves;
        let turned = rest * Quat::from_rotation_y(scar.turned(now).to_radians() as f32);
        if transform.rotation != turned {
            transform.rotation = turned;
        }
    }
    if keep && (write || now - clock.written >= WRITE_EVERY) {
        clock.written = now;
        engine.save_data.scar_clock = Some(now);
        if let Err(why) = crate::world::persist_save_data(&engine) {
            crate::bridge::send(&RuntimeMessage::Error {
                actor: String::new(),
                message: format!("The impact clock couldn't be saved: {why}"),
            });
        }
    }
}

/// Tells the blocks where every scar stands.
fn publish(
    clock: Res<ScarClock>,
    engine: NonSend<Engine>,
    bodies: Query<(&ActorId, &Transform)>,
    mut told: Local<bool>,
) {
    let Some(seconds) = clock.seconds.filter(|_| engine.running) else {
        // No run, or one without a scar.
        if *told != engine.running {
            *told = engine.running;
            sense::publish_scars(Arc::new(ScarSense {
                told: *told,
                ..ScarSense::default()
            }));
        }
        return;
    };
    *told = true;
    let mut found: Vec<Body> = bodies
        .iter()
        .filter_map(|(id, at)| {
            let (scar, radius, _) = scar_of(&engine, &id.0)?;
            Some(Body {
                id: id.0.clone(),
                ball: ball(at.translation, at.scale, radius),
                towards: (at.rotation * Vec3::from(scar.local()))
                    .as_dvec3()
                    .to_array()
                    .into(),
                scar: scar.clone(),
            })
        })
        .collect();
    found.sort_by(|a, b| a.id.cmp(&b.id));
    sense::publish_scars(Arc::new(ScarSense {
        told: true,
        clock: seconds,
        bodies: found,
    }));
}

fn ball(at: Vec3, scale: Vec3, radius: f32) -> Ball {
    Ball {
        center: at.as_dvec3().to_array().into(),
        radius: f64::from(scale.abs().max_element() * radius),
    }
}

pub type ScarMaterial = ExtendedMaterial<StandardMaterial, ScarSurface>;

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct ScarSurface {
    #[uniform(100)]
    pub scar: ScarUniform,
}

/// `Scar` in `shaders/scar.wesl`, field for field.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct ScarUniform {
    pub body: Vec4,
    pub towards: Vec4,
    pub glow: Vec4,
    pub crater: Vec4,
}

impl MaterialExtension for ScarSurface {
    fn vertex_shader() -> ShaderRef {
        shader()
    }

    fn fragment_shader() -> ShaderRef {
        shader()
    }
}

fn shader() -> ShaderRef {
    ShaderRef::Path(
        bevy::asset::AssetPath::from_path_buf(bevy::asset::embedded_path!("shaders/scar.wesl"))
            .with_source("embedded"),
    )
}

/// A body drawn with its scar. Its surface is its own from then on.
#[derive(Component)]
struct Scarred;

type Plain = MeshMaterial3d<crate::batching::InstancedMaterial>;

/// Gives each scarred body a surface that can glow, out of the plain one it
/// was spawned with, and a round enough ball.
#[allow(clippy::type_complexity)]
fn dress(
    mut commands: Commands,
    engine: NonSend<Engine>,
    fresh: Query<(Entity, &ActorId, &Plain), With<Mesh3d>>,
    others: Query<&ActorId, (With<Mesh3d>, Without<Plain>, Without<Scarred>)>,
    plain: Res<Assets<crate::batching::InstancedMaterial>>,
    mut materials: ResMut<Assets<ScarMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut balls: Local<HashMap<u32, Handle<Mesh>>>,
    mut warned: Local<HashSet<String>>,
) {
    for (entity, id, surface) in &fresh {
        let Some((_, radius, _)) = scar_of(&engine, &id.0) else {
            continue;
        };
        let Some(found) = plain.get(&surface.0) else {
            continue;
        };
        let mut base = found.base.clone();
        base.opaque_render_method = bevy::material::OpaqueRendererMethod::Forward;
        let record = engine.actor(&id.0).map(|actor| {
            let color = (actor.visual()).and_then(|v| v.color().map(parse_color));
            let material = actor.components.material();
            crate::batching::InstanceRecord::of(material, color.unwrap_or(Color::WHITE))
        });
        if let Some(record) = record {
            base.base_color =
                LinearRgba::from_vec4(record.tint * base.base_color.to_linear().to_vec4()).into();
            base.uv_transform = record.uv_transform();
        }
        let ball = balls.entry(radius.to_bits()).or_insert_with(|| {
            let ball = Sphere::new(radius).mesh().uv(160, 80);
            // Tangents, for a material's bumps.
            let bumpy = ball.clone().with_generated_tangents();
            meshes.add(bumpy.unwrap_or(ball))
        });
        commands
            .entity(entity)
            .remove::<(
                Plain,
                bevy::mesh::MeshTag,
                crate::batching::InstanceSlot,
                crate::culling::LodGroup,
            )>()
            .insert((
                Scarred,
                Mesh3d(ball.clone()),
                // Bodies stand past the camera's far plane.
                NoFrustumCulling,
                NotShadowCaster,
                MeshMaterial3d(materials.add(ScarMaterial {
                    base,
                    extension: ScarSurface {
                        scar: ScarUniform::default(),
                    },
                })),
            ));
    }
    for id in &others {
        if engine.has_component(&id.0, "ImpactScar") && warned.insert(id.0.clone()) {
            let name = engine.actor(&id.0).map_or("", |a| a.name.as_str());
            crate::bridge::send(&RuntimeMessage::Error {
                actor: name.to_string(),
                message: "The impact scar can't be drawn here: give the actor a Sphere look and a material without an effect or a projection".into(),
            });
        }
    }
}

/// What a scarred body looks like this frame.
struct Now<'a> {
    scar: &'a ImpactScar,
    ball: Ball,
    towards: Vec3,
    heat: f64,
    formed: bool,
}

/// Reads a body as it is drawn. Away from a run it shows the scar fresh, where
/// it hits.
fn now<'a>(
    engine: &'a Engine,
    clock: &ScarClock,
    id: &str,
    at: &GlobalTransform,
) -> Option<Now<'a>> {
    let (scar, radius, rest) = scar_of(engine, id)?;
    let (scale, turned, place) = at.to_scale_rotation_translation();
    let local = Vec3::from(scar.local());
    let (towards, seconds) = match clock.seconds.filter(|_| engine.running) {
        Some(seconds) => (turned * local, seconds),
        None => {
            let shown = if engine.running {
                0.0
            } else {
                f64::from(scar.impact_at).max(0.0)
            };
            let turn = Quat::from_rotation_y(scar.turned(shown).to_radians() as f32);
            let rest = if engine.running { rest } else { turned };
            (rest * turn * local, shown)
        }
    };
    let heat = if engine.running {
        scar.heat(seconds)
    } else {
        1.0
    };
    Some(Now {
        scar,
        ball: ball(place, scale, radius),
        towards: towards.normalize_or(Vec3::NEG_Z),
        heat,
        formed: !engine.running || scar.formed(seconds),
    })
}

fn nits(scar: &ImpactScar) -> Vec3 {
    let color = parse_color(&scar.color).to_linear();
    let color = Vec3::new(color.red, color.green, color.blue);
    // The color says the hue: the brightness is the scar's own.
    color / color.dot(Vec3::new(0.2126, 0.7152, 0.0722)).max(1e-4)
}

/// Draws each scar where its body has turned to, as hot as it is.
fn paint(
    clock: Res<ScarClock>,
    engine: NonSend<Engine>,
    bodies: Query<(&ActorId, &GlobalTransform, &MeshMaterial3d<ScarMaterial>)>,
    mut materials: ResMut<Assets<ScarMaterial>>,
) {
    for (id, at, surface) in &bodies {
        let next = now(&engine, &clock, &id.0, at).map_or_else(ScarUniform::default, |now| {
            let center = DVec3::from_array(now.ball.center.to_array()).as_vec3();
            let given = nits(now.scar) * now.scar.radiance * now.heat as f32;
            let deep = if now.formed { now.scar.relief } else { 0.0 };
            ScarUniform {
                body: center.extend(now.ball.radius as f32),
                towards: now.towards.extend(now.scar.extent.to_radians()),
                glow: given.extend(now.scar.falloff),
                crater: Vec4::new(deep, 0.0, 0.0, 0.0),
            }
        });
        let stale = materials
            .get(&surface.0)
            .is_some_and(|m| m.extension.scar != next);
        if stale && let Some(mut material) = materials.get_mut(&surface.0) {
            material.extension.scar = next;
        }
    }
}

/// The lights standing now, by place and body.
#[derive(Resource, Default)]
struct Lit(HashMap<(String, String), Entity>);

/// Marks a light that is an impact scar's.
#[derive(Component)]
pub struct ScarLight;

/// The spot that lights a place of `radius` as `lux` from `towards` would, for
/// a scar `distance` off.
pub fn spot(
    site: &ScarSite,
    middle: Vec3,
    towards: Vec3,
    distance: f64,
    lux: f32,
) -> (SpotLight, Transform) {
    let far = distance.min(f64::from(site.radius) * REACH) as f32;
    // Bevy dims a light towards the end of its range: undo that here.
    let fade = (1.0 - RANGE.powi(-4)).powi(2);
    let outer = (site.radius / far).atan().min(1.5);
    let light = SpotLight {
        intensity: lux * far * far * 4.0 * std::f32::consts::PI / fade,
        range: far * RANGE,
        inner_angle: outer * 0.8,
        outer_angle: outer,
        shadow_maps_enabled: site.shadows,
        shadow_map_near_z: (far * 0.05).max(0.1),
        ..default()
    };
    let up = if towards.y.abs() > 0.99 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let at = Transform::from_translation(middle + towards * far).looking_to(-towards, up);
    (light, at)
}

/// Keeps a light over every place for each scar that shows there.
#[allow(clippy::type_complexity)]
fn light(
    mut commands: Commands,
    clock: Res<ScarClock>,
    engine: NonSend<Engine>,
    actors: Query<(&ActorId, &GlobalTransform), Without<ScarLight>>,
    mut lights: Query<(&mut SpotLight, &mut Transform, &mut GlobalTransform), With<ScarLight>>,
    mut lit: ResMut<Lit>,
) {
    let mut sites = Vec::new();
    let mut bodies = Vec::new();
    for (id, at) in &actors {
        if engine.has_component(&id.0, "ScarSite")
            && let Some(site) = engine.actor(&id.0).and_then(|a| a.components.scar_site())
        {
            sites.push((id, site, at.translation()));
        }
        if let Some(now) = now(&engine, &clock, &id.0, at) {
            bodies.push((id, now));
        }
    }
    if sites.is_empty() && lit.0.is_empty() {
        return;
    }
    bodies.sort_by(|a, b| a.0.0.cmp(&b.0.0));
    let balls: Vec<Ball> = bodies.iter().map(|(_, now)| now.ball).collect();
    let mut wanted = HashSet::new();
    for (site_id, site, middle) in sites {
        let eye = middle.as_dvec3().to_array().into();
        let mut found: Vec<_> = (bodies.iter().enumerate())
            .filter(|(_, (_, now))| now.heat > 0.0 && now.scar.radiance > 0.0)
            .filter_map(|(i, (id, now))| {
                let others: Vec<Ball> = (balls.iter().enumerate())
                    .filter(|(k, _)| *k != i)
                    .map(|(_, ball)| *ball)
                    .collect();
                let towards = now.towards.as_dvec3().to_array().into();
                let light = arriving(now.ball, now.scar.cap(), towards, eye, &others);
                let lux =
                    light.lux as f32 * now.scar.radiance * now.heat as f32 * now.scar.light_boost;
                (lux > 0.0).then_some((id, now, light, lux))
            })
            .collect();
        found.sort_by(|a, b| b.3.total_cmp(&a.3));
        found.truncate(LIGHTS);
        for (id, now, light, lux) in found {
            let towards = DVec3::from_array(light.towards.to_array()).as_vec3();
            let (mut next, at) = spot(site, middle, towards.normalize(), light.distance, lux);
            let hue = nits(now.scar);
            // A light's color is the hue and its strength the rest.
            next.color = LinearRgba::rgb(hue.x, hue.y, hue.z).into();
            let key = (site_id.0.clone(), id.0.clone());
            let standing = lit.0.get(&key).copied();
            match standing.and_then(|entity| lights.get_mut(entity).ok()) {
                Some((mut spot, mut place, mut global)) => {
                    *spot = next;
                    *place = at;
                    *global = at.into();
                }
                None => {
                    let bundle = (ScarLight, next, at, GlobalTransform::from(at));
                    let entity = commands
                        .spawn((bundle, Name::new("impact scar light")))
                        .id();
                    lit.0.insert(key.clone(), entity);
                }
            }
            wanted.insert(key);
        }
    }
    lit.0.retain(|key, entity| {
        let keep = wanted.contains(key);
        if !keep && let Ok(mut light) = commands.get_entity(*entity) {
            light.despawn();
        }
        keep
    });
}

#[cfg(test)]
mod tests;
