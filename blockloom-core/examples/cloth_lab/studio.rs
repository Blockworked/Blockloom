//! Separate, collider-free supports, lighting and inspection cameras.
use super::*;
use blockloom_core::{
    components::{CameraAttach, CameraView, LightSpec},
    scene::Axis,
    ui::{UiAnchor, UiProp},
};
use glam::{EulerRot, Quat};

const STEEL: &str = "#556C85";
const INK: &str = "#1D2C43";
const PEARL: &str = "#D2E0EC";

fn carried(scene: &mut Scene, parent: &str, mut part: Actor) {
    part.components.set_parent(parent);
    scene.add_actor(part);
}

pub(super) fn frame(scene: &mut Scene, x: f32, trim: &str, surface: &DeformableSurface) {
    scene.add_actor(block("Plinth", INK, [1.26, 0.10, 0.98], [x, 0.42, 0.]));
    scene.add_actor(block(
        "Inlay",
        trim,
        [1.13, 0.018, 0.012],
        [x, 0.429, 0.498],
    ));
    for side in [-1., 1.] {
        let end = x + side * 0.568;
        scene.add_actor(block(
            "Column",
            STEEL,
            [0.066, 1.21, 0.07],
            [end, 1.085, -0.279],
        ));
        scene.add_actor(block(
            "Guide",
            STEEL,
            [0.068, 0.048, 0.422],
            [end, 1.72, -0.108],
        ));
        scene.add_actor(block("Cap", trim, [0.054, 0.035, 0.01], [end, 1.72, 0.11]));
        carried(
            scene,
            &surface.target,
            block("Runner", PEARL, [0.05, 0.032, 0.085], [end, 1.677, 0.]),
        );
    }
    for &pin in &surface.pins {
        let dx = surface.rest(pin)[0];
        carried(
            scene,
            &surface.target,
            block("Clip", PEARL, [0.022, 0.034, 0.022], [x + dx, 1.604, 0.]),
        );
    }
}

pub(super) fn stage(scene: &mut Scene, id: &str, [x, _, z]: [f32; 3]) {
    scene.add_actor(block("Base", STEEL, [2.63, 0.042, 1.], [0., 0.34, 0.]));
    scene.add_actor(block("Scale", STEEL, [0.087, 0.014, 0.50], [x, 0.48, 0.11]));
    for mark in -2..=6 {
        let width = if mark % 2 == 0 { 0.042 } else { 0.021 };
        scene.add_actor(block(
            "Division",
            PEARL,
            [width, 0.013, 0.01],
            [x - 0.058 - width * 0.5, 0.48, mark as f32 * 0.05],
        ));
    }
    carried(
        scene,
        id,
        block(
            "Travel indicator",
            AMBER,
            [0.102, 0.021, 0.048],
            [x, 0.505, z],
        ),
    );
    lighting(scene);
    camera(scene);
}

fn lighting(scene: &mut Scene) {
    scene.world.background = "#0E1629".into();
    let light = &mut scene.world.lighting;
    light.light_direction = [1.8, 2.1, 3.6];
    light.light_color = "#FFF6E8".into();
    light.illuminance = 4200.;
    light.ambient_color = "#C4D6FF".into();
    light.ambient_brightness = 370.;
    scene.world.post.exposure_ev = 9.35;
    for (name, at, color, day, night) in [
        ("Warm key", [-1.45, 2.05, 1.15], "#FFE0B2", 23500., 1200.),
        ("Cool fill", [1.21, 1.64, 1.12], "#7EC5FF", 11200., 33000.),
        ("Rim light", [-0.54, 1.42, -1.1], "#ADCFFF", 17500., 29000.),
        (
            "Amber footlight",
            [-0.92, 0.71, 0.45],
            "#FF8752",
            150.,
            3200.,
        ),
    ] {
        let mut lamp = bare(name, at);
        lamp.components.insert(ActorComponent::Light {
            light: LightSpec {
                color: color.into(),
                intensity: day,
                range: 3.4,
                radius: 0.11,
                ..Default::default()
            },
        });
        for (button, intensity) in [("d", day), ("n", night), ("r", day)] {
            script(
                &mut lamp,
                vec![
                    key(button),
                    K::SetLightIntensity {
                        intensity: number(intensity),
                    },
                ],
            );
        }
        scene.add_actor(lamp);
    }
}

fn label(eye: &mut Actor, name: &str, text: &str, anchor: UiAnchor, width: f32) {
    let set = |prop, value| K::SetUiProp {
        element: Value::text(name),
        prop,
        value,
    };
    script(
        eye,
        vec![
            K::WhenStarted,
            K::ShowLabel {
                element: Value::text(name),
                text: Value::text(text),
                anchor,
                x: number(0.),
                y: number(if anchor == UiAnchor::Top { 19. } else { -19. }),
                width: number(width),
                height: number(40.),
                parent: Value::text(""),
            },
            set(UiProp::Background, Value::text("#0A1121DB")),
            set(UiProp::Padding, number(12.)),
        ],
    );
}

fn camera(scene: &mut Scene) {
    let overview = [0., 1.48, 2.76];
    let middle = [0., 1.08, 0.];
    scene.world.camera.position = overview;
    scene.world.camera.look_at = middle;
    let mut eye = bare("Camera", overview);
    eye.components.insert(ActorComponent::Camera {
        camera: CameraAttach {
            view: CameraView::FirstPerson,
            offset: [0.; 3],
            pitch: 0.,
            fov: 50.,
            ..Default::default()
        },
    });
    label(
        &mut eye,
        "Controls",
        "P Press    W Withdraw    M Move rail    R Home",
        UiAnchor::Top,
        500.,
    );
    label(
        &mut eye,
        "Views",
        "1 Both   2 Contact   3 Side   4 Back      N Night   D Day",
        UiAnchor::Bottom,
        600.,
    );
    for (button, ev) in [("n", 10.55), ("d", 9.35), ("r", 9.35)] {
        script(
            &mut eye,
            vec![key(button), K::SetExposure { ev: number(ev) }],
        );
    }
    for (button, pos, aim) in [
        ("1", overview, middle),
        ("2", [-1.88, 1.4, 1.5], [LEFT, 1.11, 0.]),
        ("3", [-2.7, 1.25, 0.2], [LEFT, 1.14, 0.]),
        ("4", [-1.03, 1.26, -1.81], [LEFT, 1.10, 0.]),
        ("r", overview, middle),
    ] {
        let turn = Quat::look_at_rh(pos.into(), aim.into(), Vec3::Y).inverse();
        if button == "1" {
            let (x, y, z) = turn.to_euler(EulerRot::XYZ);
            eye.components.placement_mut().rotation = [x, y, z].map(f32::to_degrees);
        }
        let [x, y, z] = pos.map(number);
        let mut steps = vec![key(button), K::GoTo { x, y, z }];
        let (yaw, pitch, roll) = turn.to_euler(EulerRot::YXZ);
        for (axis, angle) in [(Axis::X, pitch), (Axis::Y, yaw), (Axis::Z, roll)] {
            steps.push(K::SetRotation {
                axis,
                degrees: number(angle.to_degrees()),
            });
        }
        script(&mut eye, steps);
    }
    scene.add_actor(eye);
}
