//! The browser side: a WebXR session the game's page runs (`xr.js` beside
//! `blockloom_core::web_build`), which hands over each frame's poses and takes
//! back each eye's picture on a canvas of its own.

use super::frame::{Frame, LENGTH};
use super::hands::{Feel, Tracked};
use super::stand::Standing;
use super::{Buzz, Hand, Headset, PlayerSpace};
use bevy::app::PluginGroupBuilder;
use bevy::camera::{ManualTextureViewHandle, RenderTarget};
use bevy::prelude::*;
use bevy::render::renderer::RenderDevice;
use bevy::render::texture::{ManualTextureView, ManualTextureViews};
use bevy_mod_xr::camera::{XrCamera, XrCameraPlugin, XrProjection, calculate_projection};
use bevy_mod_xr::session::{XrFirst, XrSessionPlugin, XrState, XrStateChanged, XrTrackingRoot};
use bevy_mod_xr::spaces::XrSpaceLocationFlags;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// The page's `blockloomXr`.
    type Page;
    #[wasm_bindgen(method, getter, structural)]
    fn frame(this: &Page) -> js_sys::Float32Array;
    #[wasm_bindgen(method, getter, structural)]
    fn eyes(this: &Page) -> js_sys::Array;
    #[wasm_bindgen(method, setter, structural)]
    fn set_drawn(this: &Page, drawn: bool);
    #[wasm_bindgen(method, setter, structural, js_name = targetHz)]
    fn set_target_hz(this: &Page, hz: u16);
    #[wasm_bindgen(method, getter, structural, js_name = maxHz)]
    fn max_hz(this: &Page) -> f32;
    /// Whether to ask for the player's room when they put the headset on.
    #[wasm_bindgen(method, setter, structural, js_name = wantsRoom)]
    fn set_wants_room(this: &Page, wants: bool);
    /// Whether the room shows behind the pictures.
    #[wasm_bindgen(method, setter, structural, js_name = roomShown)]
    fn set_room_shown(this: &Page, shown: bool);
    #[wasm_bindgen(method, structural)]
    fn buzz(this: &Page, right: bool, strength: f32, seconds: f32);
}

/// The page's side, on pages that have one.
fn page() -> Option<Page> {
    let page = js_sys::Reflect::get(&js_sys::global(), &"blockloomXr".into()).ok()?;
    page.is_object().then(|| page.unchecked_into())
}

/// Where an eye's picture goes, past any handle OpenXR's would use.
const EYES: u32 = 3_383_858_418;

/// The page's canvases as the GPU sees them, and this frame's pictures. Not
/// `Send`: they are the browser's.
struct Window {
    page: Page,
    surfaces: Vec<wgpu::Surface<'static>>,
    pictures: Vec<wgpu::SurfaceTexture>,
    size: UVec2,
}

pub fn add_plugins(app: &mut App, plugins: PluginGroupBuilder) -> bool {
    app.add_plugins(plugins);
    let Some(page) = page() else {
        return false;
    };
    let gpu = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::BROWSER_WEBGPU,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let surfaces: Result<Vec<_>, _> = page
        .eyes()
        .iter()
        .map(|eye| gpu.create_surface(wgpu::SurfaceTarget::Canvas(eye.unchecked_into())))
        .collect();
    let surfaces = match surfaces {
        Ok(surfaces) => surfaces,
        Err(error) => {
            warn!("VR: this browser can't draw the headset's pictures: {error}");
            return false;
        }
    };
    app.insert_resource(XrState::Ready)
        .add_plugins((XrSessionPlugin { auto_handle: false }, XrCameraPlugin))
        .insert_non_send(Window {
            page,
            surfaces,
            pictures: Vec::new(),
            size: UVec2::ZERO,
        });
    true
}

pub fn register(app: &mut App) {
    super::hands::register(app);
    app.add_systems(
        XrFirst,
        (wear, read.run_if(resource_exists::<PlayerSpace>), draw_on).chain(),
    )
    // Bevy draws right after the main world is done, in the same frame.
    .add_systems(
        Last,
        (tell_room.after(super::room::Shown), display, hand_over),
    )
    .add_observer(buzz)
    .init_resource::<Frame>();
}

/// Takes this frame from the page, and puts the headset on or takes it off when
/// the player has. Without one the world is as flat as any other.
fn wear(world: &mut World) {
    let from = world.non_send::<Window>().page.frame();
    let mut frame = world.resource_mut::<Frame>();
    if from.length() as usize == LENGTH {
        from.copy_to(&mut frame.0);
    }
    let (on, picture_ms) = (frame.on(), frame.picture_ms());
    if let Some(mut headset) = world.get_resource_mut::<Headset>()
        && headset.frame_ms != picture_ms
    {
        headset.frame_ms = picture_ms;
    }
    if on == world.contains_resource::<Headset>() {
        return;
    }
    let state = if on {
        world.insert_resource(Headset::default());
        world.init_resource::<PlayerSpace>();
        XrState::Running
    } else {
        world.remove_resource::<Headset>();
        world.remove_resource::<PlayerSpace>();
        world.insert_resource(Standing::default());
        world.insert_resource(Feel::default());
        XrState::Stopping
    };
    world.insert_resource(state);
    world.write_message(XrStateChanged(state));
    // Their hands and pointer go with them.
    let mut roots = world.query_filtered::<&mut Visibility, With<XrTrackingRoot>>();
    for mut root in roots.iter_mut(world) {
        *root = if on {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
}

/// Reads the player's eyes, hands and buttons.
fn read(
    frame: Res<Frame>,
    mut player: ResMut<PlayerSpace>,
    mut feel: ResMut<Feel>,
    mut bare: ResMut<super::bare::Bare>,
    mut room: ResMut<super::room::Room>,
    mut eyes: Query<(&XrCamera, &mut Transform, &mut Projection), Without<Tracked>>,
    mut hands: Query<(&Tracked, &mut Transform, &mut XrSpaceLocationFlags), Without<XrCamera>>,
) {
    feel.0 = Hand::BOTH.map(|hand| frame.held(hand));
    bare.0 = Hand::BOTH.map(|hand| frame.bare(hand));
    if room.can != frame.sees_room() {
        room.can = frame.sees_room();
    }
    for (tracked, mut at, mut flags) in &mut hands {
        let pose = match *tracked {
            Tracked::Grip(hand) => frame.hand(hand).map(|(grip, _)| grip),
            Tracked::Aim(hand) => frame.hand(hand).map(|(_, aim)| aim),
        };
        flags.position_tracked = pose.is_some();
        flags.rotation_tracked = pose.is_some();
        if let Some(pose) = pose {
            *at = pose;
        }
    }
    if !frame.seen() {
        return;
    }
    if let Some(floor) = frame.floor() {
        player.floor = Some(floor);
    }
    for (eye, mut at, mut projection) in &mut eyes {
        let (pose, fov) = frame.eye(eye.0 as usize);
        *at = pose;
        if let Projection::Custom(custom) = projection.as_mut()
            && let Some(view) = custom.get_mut::<XrProjection>()
        {
            view.projection_matrix = calculate_projection(view.near, fov);
        }
    }
}

/// Points the eye cameras at this frame's canvases, or rests them when the
/// headset isn't showing any.
fn draw_on(
    mut commands: Commands,
    mut window: NonSendMut<Window>,
    frame: Res<Frame>,
    device: Res<RenderDevice>,
    mut views: ResMut<ManualTextureViews>,
    mut eyes: Query<&mut Camera, With<XrCamera>>,
) {
    window.pictures.clear();
    let size = frame.size();
    if frame.seen() && size.min_element() > 0 {
        if window.size != size {
            window.size = size;
            for surface in &window.surfaces {
                surface.configure(device.wgpu_device(), &config(size));
            }
        }
        let pictures = window
            .surfaces
            .iter()
            .map(|surface| match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(picture)
                | wgpu::CurrentSurfaceTexture::Suboptimal(picture) => Some(picture),
                _ => None,
            });
        window.pictures = pictures.collect::<Option<Vec<_>>>().unwrap_or_default();
    }
    for (index, picture) in (0..).zip(&window.pictures) {
        let view = picture.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(FORMAT.add_srgb_suffix()),
            ..default()
        });
        views.insert(
            ManualTextureViewHandle(EYES + index),
            ManualTextureView {
                texture_view: view.into(),
                size,
                view_format: FORMAT.add_srgb_suffix(),
            },
        );
    }
    let drawing = !window.pictures.is_empty();
    if drawing && eyes.is_empty() {
        for index in 0..2 {
            let (at, fov) = frame.eye(index as usize);
            let mut view = XrProjection::default();
            view.projection_matrix = calculate_projection(view.near, fov);
            commands.spawn((
                RenderTarget::TextureView(ManualTextureViewHandle(EYES + index)),
                XrCamera(index),
                Projection::custom(view),
                at,
            ));
        }
    }
    for mut camera in &mut eyes {
        if camera.is_active != drawing {
            camera.is_active = drawing;
        }
    }
}

/// What every browser can show on a canvas.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn config(size: UVec2) -> wgpu::SurfaceConfiguration {
    wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format: FORMAT,
        color_space: default(),
        width: size.x,
        height: size.y,
        present_mode: wgpu::PresentMode::Fifo,
        desired_maximum_frame_latency: 2,
        // The player's room shows where nothing is drawn.
        alpha_mode: wgpu::CompositeAlphaMode::PreMultiplied,
        view_formats: vec![FORMAT.add_srgb_suffix()],
    }
}

fn tell_room(room: Res<super::room::Room>, window: NonSend<Window>) {
    if room.is_changed() {
        window.page.set_wants_room(room.asked);
        window.page.set_room_shown(room.shown);
    }
}

fn display(
    headset: Option<ResMut<Headset>>,
    window: NonSend<Window>,
    scaling: Res<crate::quality::Scaling>,
    time: Res<Time<Real>>,
    mut meter: Local<super::FrameMeter>,
    mut sent: Local<Option<u16>>,
) {
    let Some(mut headset) = headset else {
        *meter = default();
        *sent = None;
        return;
    };
    let target = scaling.settings.requested_hz();
    if *sent != Some(target) {
        window.page.set_target_hz(target);
        headset.performance.max_hz = window.page.max_hz();
        *sent = Some(target);
    }
    headset.performance.refresh_hz = headset.frame_ms.map_or(0.0, |ms| 1000.0 / ms);
    headset.performance.scale = scaling.controller.scale;
    if let Some(fps) = meter.tick(time.delta_secs()) {
        headset.performance.fps = fps;
    }
}

/// Tells the page there are pictures to show once this frame is through.
fn hand_over(window: NonSend<Window>, eyes: Query<&Camera, With<XrCamera>>) {
    if !window.pictures.is_empty() && eyes.iter().any(|eye| eye.is_active) {
        window.page.set_drawn(true);
    }
}

fn buzz(on: On<Buzz>, window: NonSend<Window>) {
    let seconds = on.seconds.clamp(0.0, 60.0);
    for hand in Hand::BOTH {
        if on.hand.is_none_or(|only| only == hand) {
            window
                .page
                .buzz(hand == Hand::Right, on.strength.clamp(0.0, 1.0), seconds);
        }
    }
}
