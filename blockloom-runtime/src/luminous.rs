//! Luminous bodies (`blockloom_core::luminous`) in the world. The simulation
//! keeps one clock in seconds and one history of what started when, turns each
//! body that turns by itself, and writes both to the save. The drawing world
//! gets them with the tick and the bodies' turns with their poses, and draws
//! two things from them: the glows and marks on the body itself
//! (`shaders/luminous.wesl`), and a light for each place with a GlowSite,
//! worked out for where the place is. No camera has a say in either.
//!
//! Everything here asks [`frame_of`] where a body is. It reads the actor's
//! pose, so whatever moves the actor moves the body.
//!
//! A place's light is a narrow spot that stands at the glow, or on the line to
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
use blockloom_core::luminous::{
    Ball, BodyFrame, EVENTS, GlowEvent, GlowSite, History, LuminousBody, LuminousSense, MarkKind,
    SensedBody, SensedGlow, Shape, arriving,
};
use blockloom_core::scene::Visual;
use blockloom_core::sense;
use blockloom_protocol::{RuntimeMessage, SceneTool};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

mod picture;

/// Seconds of play between two writes of the clock.
const WRITE_EVERY: f64 = 2.0;

/// Glows that light one place at once: the brightest there.
pub const LIGHTS: usize = 8;

/// A light stands at most this many site radii away. Farther, its cone would
/// be too thin for the shader to tell middle from edge.
const REACH: f64 = 40.0;

/// How far past the place its light ranges, in distances to it.
const RANGE: f32 = 3.0;

/// The clock every luminous body goes by and what has started on it.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct GlowClock {
    /// Once a run with luminous bodies has told.
    pub history: Option<History>,
    /// Goes up whenever something starts or is forgotten.
    pub revision: u64,
    /// The run and save slot it was begun for.
    run: Option<(u64, u64)>,
    written: f64,
}

impl GlowClock {
    pub fn seconds(&self) -> Option<f64> {
        self.history.as_ref().map(|h| h.clock)
    }
}

/// Every event's shape, worked out when it is first needed and again when it
/// is edited.
#[derive(Resource, Default)]
struct Shapes(HashMap<(String, String), (GlowEvent, Arc<Shape>)>);

impl Shapes {
    fn of(&mut self, body: &str, event: &GlowEvent) -> Arc<Shape> {
        let key = (body.to_string(), event.id.clone());
        match self.0.get(&key) {
            Some((was, shape)) if was.same_shape(event) => shape.clone(),
            _ => {
                let shape = Arc::new(Shape::of(event));
                self.0.insert(key, (event.clone(), shape.clone()));
                shape
            }
        }
    }
}

pub(crate) fn register_simulation(app: &mut App) {
    app.init_resource::<GlowClock>()
        .init_resource::<Shapes>()
        .add_systems(
            FixedUpdate,
            tick.in_set(SimStep::Animation).run_if(is_authority),
        )
        .add_systems(FixedUpdate, publish.in_set(SimStep::ClearEffects));
}

pub(crate) fn register(app: &mut App) {
    bevy::asset::embedded_asset!(app, "shaders/luminous.wesl");
    app.init_resource::<picture::Pictures>();
    app.add_plugins(MaterialPlugin::<GlowMaterial>::default())
        .init_resource::<Lit>()
        .init_resource::<Shapes>()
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

/// The luminous body an actor is right now, if it is round, with the radius of
/// its look and the turn it was placed with.
fn body_of<'a>(engine: &'a Engine, id: &str) -> Option<(&'a LuminousBody, f32, Quat)> {
    if !engine.has_component(id, "LuminousBody") {
        return None;
    }
    let actor = engine.actor(id)?;
    let body = actor.components.luminous()?;
    let Some(Visual::Sphere { radius, .. }) = actor.visual() else {
        return None;
    };
    let rest = transform_of(&actor.components.placement()).rotation;
    Some((body, *radius, rest))
}

/// Where a body is: the one place a pose becomes the frame its light is worked
/// out in. What moves the actor (its own turning, physics, an orbit) is none
/// of this module's business.
fn frame_of(id: &str, at: &Transform, radius: f32, seconds: f64) -> BodyFrame {
    BodyFrame::new(
        id,
        at.translation.as_dvec3().to_array(),
        f64::from(at.scale.abs().max_element() * radius),
        at.rotation.as_dquat().to_array(),
        seconds,
    )
}

/// Everything that carries `component`, with its entity. Nothing here walks
/// the other actors, so a world without luminous bodies pays for none.
fn carriers<'a>(engine: &'a Engine, component: &str) -> impl Iterator<Item = (&'a String, Entity)> {
    (engine.attached.carriers(component))
        .filter_map(|id| Some((id, *engine.entities.get(id.as_str())?)))
}

/// Moves the clock on, turns the bodies to it and writes it down.
fn tick(
    mut clock: ResMut<GlowClock>,
    mut engine: NonSendMut<Engine>,
    effects: Res<PendingEffects>,
    fixed: Res<Time<Fixed>>,
    mut bodies: Query<&mut Transform, With<ActorId>>,
) {
    if !engine.running {
        if *clock != GlowClock::default() {
            *clock = GlowClock::default();
        }
        return;
    }
    if engine.rebuild {
        return;
    }
    if clock.run.is_none() && !engine.attached.any("LuminousBody") {
        return;
    }
    let run = (engine.started_at.to_bits(), engine.save_serial);
    let begun = clock.run != Some(run);
    if begun {
        let kept = engine.save_data.luminous.clone().unwrap_or_default();
        *clock = GlowClock {
            written: kept.clock,
            history: Some(kept),
            revision: clock.revision + 1,
            run: Some(run),
        };
    }
    let Some(mut history) = clock.history.take() else {
        return;
    };
    if !engine.paused && !begun {
        history.clock += fixed.timestep().as_secs_f64();
    }
    let mut news = false;
    let mut write = false;
    for (_, args) in crate::verbs::calls(&effects, "set_glow_clock") {
        if let Some(seconds) = args.first().and_then(|v| v.as_f64())
            && seconds.is_finite()
        {
            history.clock = seconds.clamp(-1.0e9, 1.0e9);
            write = true;
        }
    }
    for verb in ["forget_glow", "start_glow"] {
        for (actor, args) in crate::verbs::calls(&effects, verb) {
            let text = |i: usize| args.get(i).and_then(|v| v.as_str()).unwrap_or_default();
            let (glow, id) = (text(0).trim(), text(1));
            match call(&engine, &mut history, verb, id, glow) {
                Ok(()) => news = true,
                Err(message) => crate::bridge::send(&RuntimeMessage::Error {
                    actor: actor.to_string(),
                    message,
                }),
            }
        }
    }
    let mut keep = false;
    for (id, entity) in carriers(&engine, "LuminousBody") {
        let Some((body, _, rest)) = body_of(&engine, id) else {
            continue;
        };
        let Ok(mut transform) = bodies.get_mut(entity) else {
            continue;
        };
        keep |= body.saves;
        news |= history.reach(id, body);
        let Some(turned) = body.turned(history.clock) else {
            continue;
        };
        let turned = rest * Quat::from_rotation_y(turned.to_radians() as f32);
        if transform.rotation != turned {
            transform.rotation = turned;
        }
    }
    clock.revision += u64::from(news);
    if keep && (write || news || history.clock - clock.written >= WRITE_EVERY) {
        clock.written = history.clock;
        engine.save_data.luminous = Some(saved(&engine, &history));
        if let Err(why) = crate::world::persist_save_data(&engine) {
            crate::bridge::send(&RuntimeMessage::Error {
                actor: String::new(),
                message: format!("What glows couldn't be saved: {why}"),
            });
        }
    }
    clock.history = Some(history);
}

/// Does what a block asks of a glow.
fn call(
    engine: &Engine,
    history: &mut History,
    verb: &str,
    id: &str,
    glow: &str,
) -> Result<(), String> {
    let (body, ..) = body_of(engine, id)
        .ok_or_else(|| format!("\"{id}\" is no luminous body: pick a sphere that is one"))?;
    let event = body.event(glow);
    if event.is_none() && !(glow.is_empty() && verb == "forget_glow") {
        return Err(format!("nothing called \"{glow}\" glows there"));
    }
    match event {
        Some(event) if verb == "start_glow" => history.start(id, event),
        event => history.forget(id, event.map(|e| e.id.as_str())),
    }
    Ok(())
}

/// The history without the bodies that don't remember.
fn saved(engine: &Engine, history: &History) -> History {
    let mut kept = history.clone();
    kept.started.retain(|id, _| {
        let actor = engine.actor(id);
        (actor.and_then(|a| a.components.luminous())).is_none_or(|body| body.saves)
    });
    kept
}

/// Tells the blocks where every body stands and how hot its glows are.
fn publish(
    clock: Res<GlowClock>,
    engine: NonSend<Engine>,
    bodies: Query<&Transform, With<ActorId>>,
    mut shapes: ResMut<Shapes>,
    mut told: Local<bool>,
) {
    let Some(history) = clock.history.as_ref().filter(|_| engine.running) else {
        // No run, or one without a luminous body.
        if *told != engine.running {
            *told = engine.running;
            sense::publish_luminous(Arc::new(LuminousSense {
                told: *told,
                ..LuminousSense::default()
            }));
        }
        return;
    };
    *told = true;
    // In the order of their ids, as the carriers are.
    let found: Vec<SensedBody> = carriers(&engine, "LuminousBody")
        .filter_map(|(id, entity)| {
            let at = bodies.get(entity).ok()?;
            let (body, radius, _) = body_of(&engine, id)?;
            let glows = body.events.iter().map(|event| SensedGlow {
                id: event.id.clone(),
                name: event.name.clone(),
                nits: event.nits.into(),
                heat: history.heat(id, event),
                shape: shapes.of(id, event),
            });
            Some(SensedBody {
                frame: frame_of(id, at, radius, history.clock),
                glows: glows.collect(),
            })
        })
        .collect();
    sense::publish_luminous(Arc::new(LuminousSense {
        told: true,
        clock: history.clock,
        bodies: found,
    }));
}

pub type GlowMaterial = ExtendedMaterial<StandardMaterial, GlowSurface>;

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct GlowSurface {
    #[uniform(100)]
    pub glows: GlowsUniform,
    /// How far every point of the body is from each event's edge, a layer an
    /// event (`blockloom_core::luminous::Region::picture`).
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    pub regions: Option<Handle<Image>>,
}

/// `Glows` in `shaders/luminous.wesl`, field for field.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct GlowsUniform {
    /// The body's middle and radius.
    pub body: Vec4,
    /// From the world to the body's own frame, and how many events there are.
    pub x: Vec4,
    pub y: Vec4,
    pub z: Vec4,
    pub glows: [GlowUniform; EVENTS],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct GlowUniform {
    /// Nits per channel, and how much dimmer the edge is.
    pub given: Vec4,
    /// Towards its middle in the body's frame, and the radians that hold it.
    pub middle: Vec4,
    /// The mark's kind, how deep and how stained it looks, and the half width
    /// of the thinnest stroke.
    pub mark: Vec4,
    pub tint: Vec4,
}

impl MaterialExtension for GlowSurface {
    fn vertex_shader() -> ShaderRef {
        shader()
    }

    fn fragment_shader() -> ShaderRef {
        shader()
    }
}

fn shader() -> ShaderRef {
    ShaderRef::Path(
        bevy::asset::AssetPath::from_path_buf(bevy::asset::embedded_path!("shaders/luminous.wesl"))
            .with_source("embedded"),
    )
}

/// A body drawn with what glows on it. Its surface is its own from then on.
#[derive(Component)]
struct Dressed;

type Plain = MeshMaterial3d<crate::batching::InstancedMaterial>;

/// Gives each luminous body a surface that can glow, out of the plain one it
/// was spawned with, and a round enough ball.
#[allow(clippy::type_complexity)]
fn dress(
    mut commands: Commands,
    engine: NonSend<Engine>,
    fresh: Query<&Plain, With<Mesh3d>>,
    others: Query<(), (With<Mesh3d>, Without<Plain>, Without<Dressed>)>,
    plain: Res<Assets<crate::batching::InstancedMaterial>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut balls: Local<HashMap<u32, Handle<Mesh>>>,
    mut warned: Local<HashSet<String>>,
) {
    for (id, entity) in carriers(&engine, "LuminousBody") {
        if others.contains(entity) && warned.insert(id.clone()) {
            let name = engine.actor(id).map_or("", |a| a.name.as_str());
            crate::bridge::send(&RuntimeMessage::Error {
                actor: name.to_string(),
                message: "What glows can't be drawn here: give the actor a Sphere look and a material without an effect or a projection".into(),
            });
        }
        let Ok(surface) = fresh.get(entity) else {
            continue;
        };
        let Some((_, radius, _)) = body_of(&engine, id) else {
            continue;
        };
        let Some(found) = plain.get(&surface.0) else {
            continue;
        };
        let mut base = found.base.clone();
        base.opaque_render_method = bevy::material::OpaqueRendererMethod::Forward;
        let record = engine.actor(id).map(|actor| {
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
                Dressed,
                Mesh3d(ball.clone()),
                // Bodies stand past the camera's far plane.
                NoFrustumCulling,
                NotShadowCaster,
                MeshMaterial3d(materials.add(GlowMaterial {
                    base,
                    extension: GlowSurface {
                        glows: GlowsUniform::default(),
                        regions: None,
                    },
                })),
            ));
    }
}

/// What a body looks like this frame.
struct Now<'a> {
    frame: BodyFrame,
    glows: Vec<(&'a GlowEvent, Look)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    /// The share of its hottest it gives off.
    heat: f64,
    /// How much of its mark is there.
    marked: f64,
}

/// Reads a body as it is drawn. Away from a run it stands as it would at the
/// time the editor looks at, or with everything at its hottest.
fn now<'a>(
    engine: &'a Engine,
    clock: &GlowClock,
    preview: Option<f64>,
    id: &str,
    at: &GlobalTransform,
) -> Option<Now<'a>> {
    let (body, radius, _) = body_of(engine, id)?;
    let mut at = at.compute_transform();
    let mut seconds = 0.0;
    let looks: Vec<Look> = if engine.running {
        let history = clock.history.as_ref();
        seconds = history.map_or(0.0, |h| h.clock);
        let look = |event| Look {
            heat: history.map_or(0.0, |h| h.heat(id, event)),
            marked: history.map_or(0.0, |h| h.marked(id, event)),
        };
        body.events.iter().map(look).collect()
    } else {
        // The world stands still, so nothing else has turned the actor.
        seconds = preview.unwrap_or(seconds);
        if let Some(turned) = body.turned(seconds) {
            at.rotation *= Quat::from_rotation_y(turned.to_radians() as f32);
        }
        let look = |event: &GlowEvent| match preview {
            Some(seconds) => {
                // One that waits for a block shows from its own time on here.
                let age = seconds - f64::from(event.at);
                let risen = age / f64::from(event.rise).max(1e-9);
                Look {
                    heat: event.curve(age),
                    marked: if age < 0.0 { 0.0 } else { risen.min(1.0) },
                }
            }
            None => Look {
                heat: 1.0,
                marked: 1.0,
            },
        };
        body.events.iter().map(look).collect()
    };
    Some(Now {
        frame: frame_of(id, &at, radius, seconds),
        glows: body.events.iter().zip(looks).collect(),
    })
}

/// The time the editor looks at while nothing runs.
fn preview(editor: &Option<Res<crate::edit::SceneEditor>>) -> Option<f64> {
    editor.as_ref().and_then(|e| e.view.glow.clock)
}

fn hue(color: &str) -> Vec3 {
    let color = parse_color(color).to_linear();
    let color = Vec3::new(color.red, color.green, color.blue);
    // The color says the hue: the brightness is the event's own.
    color / color.dot(Vec3::new(0.2126, 0.7152, 0.0722)).max(1e-4)
}

/// Draws each glow where its body has turned to, as hot as it is.
#[allow(clippy::too_many_arguments)]
fn paint(
    clock: Res<GlowClock>,
    engine: NonSend<Engine>,
    editor: Option<Res<crate::edit::SceneEditor>>,
    bodies: Query<(&ActorId, &GlobalTransform, &MeshMaterial3d<GlowMaterial>)>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut shapes: ResMut<Shapes>,
    mut pictures: ResMut<picture::Pictures>,
    mut images: ResMut<Assets<Image>>,
) {
    let drawn_on = (editor.as_ref())
        .filter(|e| !engine.running && e.view.enabled && e.view.tool == SceneTool::Glow)
        .map(|e| e.view.glow.event.as_str());
    // What the camera shows as white, in nits.
    let white = 1.2 * engine.project.world.post.exposure_ev.exp2();
    for (id, at, surface) in &bodies {
        let mut next = GlowsUniform::default();
        let mut regions = None;
        if let Some(now) = now(&engine, &clock, preview(&editor), &id.0, at) {
            let center = DVec3::from_array(now.frame.at.to_array()).as_vec3();
            next.body = center.extend(now.frame.radius as f32);
            let turn = now.frame.turn.inverse().normalize().as_quat();
            let turn = Mat3::from_quat(Quat::from_array(turn.to_array())).transpose();
            let count = now.glows.len().min(EVENTS) as f32;
            next.x = turn.x_axis.extend(count);
            next.y = turn.y_axis.extend(0.0);
            next.z = turn.z_axis.extend(0.0);
            let shaped: Vec<_> = (now.glows.iter().take(EVENTS))
                .map(|(event, _)| shapes.of(&id.0, event))
                .collect();
            for (i, ((event, look), shape)) in now.glows.iter().zip(&shaped).enumerate() {
                let region = &shape.region;
                // Under a brush it is a drawing: no brighter than the lines over
                // it, and the others fainter. What it lights stays as it is.
                let nits = match drawn_on {
                    Some(picked) if event.id == picked || event.name == picked => {
                        event.nits.min(white * 0.5)
                    }
                    Some(_) => event.nits.min(white * 0.12),
                    None => event.nits,
                };
                let kind = match event.mark.kind {
                    MarkKind::None => 0.0,
                    MarkKind::Crater => 1.0,
                    MarkKind::Crack => 2.0,
                    MarkKind::Burn => 3.0,
                };
                let marked = look.marked as f32;
                let tint = parse_color(&event.mark.tint).to_linear();
                next.glows[i] = GlowUniform {
                    given: (hue(&event.color) * nits * look.heat as f32).extend(event.falloff),
                    middle: Vec3::from(region.middle.as_vec3().to_array()).extend(
                        if region.is_empty() {
                            -1.0
                        } else {
                            region.reach as f32
                        },
                    ),
                    mark: Vec4::new(
                        kind,
                        event.mark.depth * marked,
                        event.mark.stain * marked,
                        region.thin as f32,
                    ),
                    tint: Vec4::new(tint.red, tint.green, tint.blue, 1.0),
                };
            }
            regions = pictures.of(&id.0, &shaped, &mut images);
        }
        let stale = materials
            .get(&surface.0)
            .is_some_and(|m| m.extension.glows != next || m.extension.regions != regions);
        if stale && let Some(mut material) = materials.get_mut(&surface.0) {
            material.extension.glows = next;
            material.extension.regions = regions;
        }
    }
}

/// The lights standing now, by place, body and event.
#[derive(Resource, Default)]
struct Lit(HashMap<(String, String, String), Entity>);

/// Marks a light that is a glow's.
#[derive(Component)]
pub struct GlowLight;

/// The spot that lights a place of `radius` as `lux` from `towards` would, for
/// a glow `distance` off.
pub fn spot(
    site: &GlowSite,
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

/// Keeps a light over every place for each glow that shows there.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn light(
    mut commands: Commands,
    clock: Res<GlowClock>,
    engine: NonSend<Engine>,
    editor: Option<Res<crate::edit::SceneEditor>>,
    actors: Query<&GlobalTransform, (With<ActorId>, Without<GlowLight>)>,
    mut lights: Query<(&mut SpotLight, &mut Transform, &mut GlobalTransform), With<GlowLight>>,
    mut lit: ResMut<Lit>,
    mut shapes: ResMut<Shapes>,
) {
    let sites: Vec<_> = carriers(&engine, "GlowSite")
        .filter_map(|(id, entity)| {
            let site = engine.actor(id)?.components.glow_site()?;
            Some((id, site, actors.get(entity).ok()?.translation()))
        })
        .collect();
    if sites.is_empty() && lit.0.is_empty() {
        return;
    }
    let bodies: Vec<_> = carriers(&engine, "LuminousBody")
        .filter_map(|(id, entity)| {
            let at = actors.get(entity).ok()?;
            now(&engine, &clock, preview(&editor), id, at)
        })
        .collect();
    let sites = apart(sites);
    let mut wanted = HashSet::new();
    for (site_id, site, middle) in sites {
        let eye = middle.as_dvec3().to_array().into();
        let mut found = Vec::new();
        for now in &bodies {
            let others: Vec<Ball> = (bodies.iter())
                .filter(|other| other.frame.body != now.frame.body)
                .map(|other| other.frame.ball())
                .collect();
            for (event, look) in &now.glows {
                let given = event.nits * look.heat as f32 * event.light_boost;
                if given <= 0.0 {
                    continue;
                }
                let shape = shapes.of(&now.frame.body, event);
                let light = arriving(&now.frame, &shape, eye, &others);
                let lux = light.lux as f32 * given;
                if lux > 0.0 {
                    found.push((&now.frame.body, *event, light, lux));
                }
            }
        }
        found.sort_by(|a, b| b.3.total_cmp(&a.3));
        found.truncate(LIGHTS);
        for (body, event, light, lux) in found {
            let towards = DVec3::from_array(light.towards.to_array()).as_vec3();
            let (mut next, at) = spot(site, middle, towards.normalize(), light.distance, lux);
            let hue = hue(&event.color);
            // A light's color is the hue and its strength the rest.
            next.color = LinearRgba::rgb(hue.x, hue.y, hue.z).into();
            // Some phones can't hold shadow maps of lamps.
            next.shadow_maps_enabled &= !engine.no_point_shadow_maps;
            let key = (site_id.clone(), body.clone(), event.id.clone());
            let standing = lit.0.get(&key).copied();
            match standing.and_then(|entity| lights.get_mut(entity).ok()) {
                Some((mut spot, mut place, mut global)) => {
                    *spot = next;
                    *place = at;
                    *global = at.into();
                }
                None => {
                    let bundle = (GlowLight, next, at, GlobalTransform::from(at));
                    let entity = commands.spawn((bundle, Name::new("glow light"))).id();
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

/// The places that get lights of their own. One that stands inside a bigger
/// one is lit by that, or what is in both would be lit twice.
fn apart<'a>(
    mut sites: Vec<(&'a String, &'a GlowSite, Vec3)>,
) -> Vec<(&'a String, &'a GlowSite, Vec3)> {
    sites.sort_by(|a, b| (b.1.radius.total_cmp(&a.1.radius)).then(a.0.cmp(b.0)));
    let mut kept: Vec<(&String, &GlowSite, Vec3)> = Vec::new();
    for site in sites {
        if !(kept.iter()).any(|big| big.2.distance(site.2) < big.1.radius) {
            kept.push(site);
        }
    }
    kept
}

#[cfg(test)]
mod tests;
