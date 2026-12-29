//! One live view for each visible opening. Only the world camera sees the panels.
mod history;
pub(crate) use history::{CrossingPose, PortalInterval};
#[cfg(test)]
mod tests;
mod window;

use super::*;
use crate::engine::Dimension;
use crate::sky::SkyView;
use crate::world::WorldCamera;
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{Exposure, Hdr, RenderTarget};
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::light::{EnvironmentMapLight, NotShadowCaster};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use window::Window;

const PANEL_LAYER: usize = 1;
const MAX_VIEWS: usize = 4;
const SIZE_STEP: u32 = 128;

pub(crate) fn world_layers() -> RenderLayers {
    RenderLayers::layer(0).with(PANEL_LAYER)
}

pub(crate) fn register_history(app: &mut App) {
    app.init_resource::<RoomViews>().add_systems(
        FixedPostUpdate,
        history::capture
            .after(crate::dim3::record_poses)
            .after(crate::doorways3::follow_crossings)
            .run_if(crate::is_3d),
    );
}

pub(crate) fn register(app: &mut App) {
    register_history(app);
    app.add_systems(
        Update,
        read_rooms
            .after(crate::world::interpolate_poses)
            .before(crate::world::drive_camera),
    )
    .add_systems(
        Update,
        render_windows
            .after(read_rooms)
            .after(crate::edit::apply_view)
            .before(crate::streaming::update_streaming_cells),
    );
}

#[derive(Resource, Default)]
pub(crate) struct RoomViews {
    pub geometry: RoomLinks,
    motion_scene: Option<u64>,
    pub(crate) history: history::History,
    pub eye_room: Option<RoomBounds>,
    pub exits: Vec<Vec3>,
}

impl RoomViews {
    pub(crate) fn turn(&self, entity: Entity) -> Option<Frame3> {
        self.history.turn(entity)
    }

    pub(crate) fn moving_geometry(&self) -> Option<&RoomLinks> {
        self.motion_scene.map(|_| &self.geometry)
    }

    pub(crate) fn continuous(&self) -> bool {
        self.geometry.links.iter().any(|link| link.continuous)
    }

    // A boom or head offset can reach the next room before its actor.
    pub(crate) fn route_eye(&mut self, anchor: Vec3, eye: Transform) -> Transform {
        self.eye_room = None;
        if self.geometry.links.is_empty() {
            return eye;
        }
        let delta = eye.translation - anchor;
        let length = delta.length();
        if length > 0.
            && let Some((distance, map, exit)) =
                self.geometry.eye_exit(anchor, delta / length, length)
            && distance < length
        {
            self.eye_room = Some(*exit);
            return mapped(eye, map);
        }
        // An oblique mouth can extend past the room's axis-aligned bounds.
        for link in self.geometry.links.iter().filter(|link| link.continuous) {
            for (side, room) in link.sides() {
                if !room.contains(anchor.to_array()) && link.contains(side, anchor) {
                    self.eye_room = Some(room);
                    return eye;
                }
            }
        }
        eye
    }

    // Allow the eye to reach the face, tapering back to the wall margin near a jamb.
    pub(crate) fn eye_bounds(&self, room: RoomBounds, eye: Vec3, margin: f32) -> RoomBounds {
        let mut bounds = room;
        for link in &self.geometry.links {
            for (side, at) in link.sides() {
                if at != room {
                    continue;
                }
                let opening = link.door.openings[side as usize];
                let delta = eye - Vec3::from_array(opening.centre.to_array());
                let local = window::basis(opening).transpose() * delta;
                let clearance = (Vec2::from_array(opening.half.to_array()) - local.xy().abs())
                    .min_element()
                    .clamp(0., margin);
                if link.continuous {
                    if clearance > 0.
                        && local.z >= -PLANE_EPSILON
                        && local.z <= opening.half.length()
                    {
                        // A tilted rim can lie past the original axis-aligned room wall.
                        for axis in 0..3 {
                            bounds.min[axis] = bounds.min[axis].min(eye[axis] - clearance);
                            bounds.max[axis] = bounds.max[axis].max(eye[axis] + clearance);
                        }
                    }
                    continue;
                }
                for (axis, n) in opening.normal.to_array().into_iter().enumerate() {
                    if n < 0. {
                        bounds.min[axis] = bounds.min[axis].min(room.min[axis] - clearance);
                    } else if n > 0. {
                        bounds.max[axis] = bounds.max[axis].max(room.max[axis] + clearance);
                    }
                }
            }
        }
        bounds
    }
}

// The integrated server's physics state is not in the drawing world.
pub(crate) fn read_rooms(
    mut views: ResMut<RoomViews>,
    dimension: Res<Dimension>,
    level: Res<Level>,
    engine: NonSend<Engine>,
    poses: Query<&Transform>,
) {
    views.eye_room = None;
    if !dimension.0.is_3d() {
        if !views.geometry.inputs.is_empty() {
            views.geometry = default();
        }
        views.motion_scene = None;
        return;
    }
    let live = engine.running && !engine.rebuild;
    let time = if live { views.history.display_time } else { 0. };
    if !live || views.motion_scene != Some(engine.scene_serial) {
        views.geometry.refresh(&level, &engine, &poses);
        // Physics pins a moving pair's rest poses until the scene restarts.
        let moving = matches!(views.geometry.links.as_slice(), [link] if link.motion.is_some());
        views.motion_scene = (live && moving).then_some(engine.scene_serial);
    }
    views.geometry.sample(time);
}

#[derive(Component)]
pub(crate) struct DoorCamera;

#[derive(Component)]
pub(crate) struct DoorPanel;

// The link index is stable only within one topology revision.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ViewKey {
    viewer: Entity,
    revision: u64,
    link: usize,
    side: Side,
}

struct Pass {
    key: Option<ViewKey>,
    camera: Entity,
    panel: Entity,
    material: Handle<StandardMaterial>,
    window: Window,
    exposure: f32,
    sky: Option<SkyView>,
    lit: bool,
}

#[derive(Default)]
struct Views {
    quad: Option<Handle<Mesh>>,
    live: Vec<Pass>,
    near: Option<(Entity, f32, f32)>,
}

fn target(images: &mut Assets<Image>, size: UVec2) -> Handle<Image> {
    // The camera fills every pixel. No CPU copy needs allocating or uploading.
    let mut image = Image::new_uninit(
        Extent3d {
            width: size.x,
            height: size.y,
            ..default()
        },
        TextureDimension::D2,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage |= TextureUsages::RENDER_ATTACHMENT;
    image.texture_descriptor.label = Some("doorway");
    image.sampler = bevy::image::ImageSampler::linear();
    images.add(image)
}

#[allow(clippy::type_complexity)]
fn render_windows(
    mut commands: Commands,
    mut state: Local<Views>,
    mut room_views: ResMut<RoomViews>,
    mut viewer: Query<
        (
            Entity,
            &Camera,
            &Transform,
            &mut Projection,
            &Exposure,
            Option<&SkyView>,
            Option<Ref<EnvironmentMapLight>>,
        ),
        (With<WorldCamera>, With<Camera3d>),
    >,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let views = &mut *state;
    let rooms = &room_views.geometry;
    if rooms.links.is_empty() && views.live.is_empty() && views.near.is_none() {
        return;
    }
    let mut windows = Vec::new();
    let mut sky = None;
    let mut lighting = None;
    let mut exposure = Exposure::default();
    let previous = views.near.take();
    if let Ok((id, camera, pose, mut projection, light, background, environment)) =
        viewer.single_mut()
        && let Projection::Perspective(base) = &*projection
    {
        // A close panel must not disappear into the viewer's own near plane.
        let original = match previous {
            Some((owner, saved, set)) if owner == id && set == base.near => saved,
            _ => base.near,
        };
        if camera.is_active
            && let Some(size) = camera.physical_viewport_size()
            && size.min_element() > 0
        {
            let mut lens = base.clone();
            lens.aspect_ratio = size.x as f32 / size.y as f32;
            for (index, link) in rooms.links.iter().enumerate() {
                for (side, _) in link.sides() {
                    if link.contains(side, pose.translation)
                        && let Some(mut window) = Window::new(link.door, side, *pose, &lens, size)
                    {
                        if link.continuous {
                            window.show_flush_face(side, pose.translation);
                        }
                        let key = link.continuous.then_some(ViewKey {
                            viewer: id,
                            revision: rooms.revision,
                            link: index,
                            side,
                        });
                        windows.push((key, window));
                    }
                }
            }
            if windows.len() > MAX_VIEWS {
                windows.sort_by(|(_, a), (_, b)| b.area.total_cmp(&a.area));
                windows.truncate(MAX_VIEWS);
            }
        }
        let near = windows.iter().fold(original, |n, (_, w)| n.min(w.near));
        if near != original {
            views.near = Some((id, original, near));
        }
        if near != base.near
            && let Projection::Perspective(p) = projection.as_mut()
        {
            p.near = near;
        }
        sky = background.copied();
        lighting = environment;
        exposure = *light;
    }
    room_views.exits.clear();
    room_views.exits.extend(windows.iter().map(|(_, w)| w.exit));
    let count = windows.len();
    for (i, (key, mut window)) in windows.into_iter().enumerate() {
        if let Some(index) = views.live[i..].iter().position(|pass| pass.key == key) {
            views.live.swap(i, i + index);
            let pass = &mut views.live[i];
            let mut camera = commands.entity(pass.camera);
            // Shrink a step late so small movements at a boundary reuse the texture.
            for axis in 0..2 {
                if pass.window.size[axis] == window.size[axis] + SIZE_STEP {
                    window.size[axis] = pass.window.size[axis];
                }
            }
            if window.size != pass.window.size {
                let image = target(&mut images, window.size);
                camera.insert(RenderTarget::from(image.clone()));
                materials
                    .get_mut(&pass.material)
                    .unwrap()
                    .base_color_texture = Some(image);
            }
            if pass.exposure != exposure.ev100 {
                camera.insert(exposure);
                pass.exposure = exposure.ev100;
            }
            if pass.sky != sky {
                if let Some(sky) = sky {
                    camera.insert(sky);
                } else {
                    camera.remove::<SkyView>();
                }
                pass.sky = sky;
            }
            match &lighting {
                Some(light) if !pass.lit || light.is_changed() => {
                    camera.insert((**light).clone());
                }
                None if pass.lit => {
                    camera.remove::<EnvironmentMapLight>();
                }
                _ => {}
            }
            pass.lit = lighting.is_some();
            if window != pass.window {
                camera.insert((window.eye, Projection::custom(window.lens)));
                commands.entity(pass.panel).insert(window.panel);
                pass.window = window;
            }
            continue;
        }
        let image = target(&mut images, window.size);
        let mut camera = commands.spawn((
            DoorCamera,
            Camera3d::default(),
            Camera {
                order: -1,
                ..default()
            },
            RenderTarget::from(image.clone()),
            Hdr,
            Tonemapping::None,
            DebandDither::Disabled,
            Msaa::Off,
            exposure,
            Projection::custom(window.lens),
            window.eye,
            Name::new("Doorway camera"),
        ));
        if let Some(sky) = sky {
            camera.insert(sky);
        }
        if let Some(light) = &lighting {
            camera.insert((**light).clone());
        }
        let camera = camera.id();
        let material = materials.add(StandardMaterial {
            base_color_texture: Some(image),
            unlit: true,
            fog_enabled: false,
            ..default()
        });
        let quad = views
            .quad
            .get_or_insert_with(|| meshes.add(Rectangle::default()));
        let panel = commands
            .spawn((
                DoorPanel,
                Mesh3d(quad.clone()),
                MeshMaterial3d(material.clone()),
                window.panel,
                RenderLayers::layer(PANEL_LAYER),
                NotShadowCaster,
                Name::new("Doorway opening"),
            ))
            .id();
        views.live.insert(
            i,
            Pass {
                key,
                camera,
                panel,
                material,
                window,
                exposure: exposure.ev100,
                sky,
                lit: lighting.is_some(),
            },
        );
    }
    for pass in views.live.drain(count..) {
        commands.entity(pass.camera).try_despawn();
        commands.entity(pass.panel).try_despawn();
    }
}
