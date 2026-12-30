//! Two separate tracks, with one colour for each side of the doorway.
use super::*;
use blockloom_core::{
    components::{CameraAttach, CameraView, LightSpec},
    scene::Axis,
};
use glam::{EulerRot, Quat};

const STEEL: &str = "#5A7089";
const INK: &str = "#1B2B44";
const SILVER: &str = "#E1ECF5";

fn block(name: &str, color: &str, position: [f32; 3], size: [f32; 3]) -> Actor {
    at(
        Actor::new(
            name,
            Visual::Cuboid {
                color: color.into(),
                size,
            },
        ),
        position,
    )
}

// Local coordinates are distance from the lip, height, and distance across the opening.
fn frame(scene: &mut Scene, exit: bool, trim: &str, length: f32, swing: Option<&str>) {
    let mut part = |name, color, [d, y, s]: [f32; 3], [depth, h, w]: [f32; 3]| {
        let (at, size) = if exit {
            ([EXIT - s, y, d], [w, h, depth])
        } else {
            ([-d, y, s], [depth, h, w])
        };
        let mut piece = block(name, color, at, size);
        if let Some(id) = swing
            && matches!(
                name,
                "Guide" | "Runner" | "Bracket" | "Stop" | "Upright" | "Lintel"
            )
        {
            piece.components.set_parent(id);
        }
        scene.add_actor(piece);
    };
    let centre = length * 0.5;
    part("Plinth", INK, [centre, 0.347, 0.], [length, 0.10, 1.06]);
    part(
        "Guide",
        STEEL,
        [centre, 1.641, 0.],
        [length - 0.01, 0.032, 0.056],
    );
    part(
        "Runner",
        trim,
        [centre, 1.666, 0.],
        [length - 0.01, 0.012, 0.037],
    );
    part("Bracket", STEEL, [0.03, 1.718, 0.], [0.041, 0.083, 0.042]);
    part(
        "Stop",
        trim,
        [length + 0.015, 1.648, 0.],
        [0.03, 0.05, 0.064],
    );
    let [width, height] = OPENING;
    for sign in [-1., 1.] {
        let s = sign * (width + 0.04) * 0.5;
        let y = MID + sign * (height + 0.04) * 0.5;
        part("Upright", STEEL, [0., MID, s], [0.043, height, 0.036]);
        part("Lintel", trim, [0., y, 0.], [0.049, 0.037, width + 0.08]);
        part(
            "Inlay",
            trim,
            [centre, 0.357, 0.54 * sign],
            [length - 0.048, 0.018, 0.012],
        );
    }
    for i in 1..(length * 10.) as i32 {
        let long = i % 5 == 0;
        part(
            "Division",
            if long { trim } else { STEEL },
            [i as f32 * 0.1, 0.403, 0.33],
            [0.015, 0.008, if long { 0.18 } else { 0.09 }],
        );
    }
}

pub(super) fn stage(scene: &mut Scene, surface: &DeformableSurface, moving: bool) {
    let swing =
        moving.then(|| scene.add_actor(shuttle::marker(SWIVEL, [EXIT, MID, 0.], SLIDE, TURN)));
    frame(scene, false, "#58E4CA", 1.18, None);
    frame(scene, true, "#BEA4FF", 0.98, swing.as_deref());
    for &pin in &surface.pins {
        let dx = surface.rest(pin)[0];
        for exit in [false, true] {
            let position = if exit {
                let distance = START + TRAVEL + dx;
                if distance <= 0. {
                    continue;
                }
                [EXIT, 1.604, distance]
            } else {
                [START + dx, 1.604, 0.]
            };
            let mut clip = block("Clip", SILVER, position, [0.022, 0.034, 0.022]);
            controls::clip(&mut clip, dx, exit, moving);
            scene.add_actor(clip);
        }
    }
    light(scene);
    camera(scene);
}

fn light(scene: &mut Scene) {
    scene.world.background = "#0D1629".into();
    let key = &mut scene.world.lighting;
    key.light_direction = [-1.8, 2.4, 3.6];
    key.light_color = "#FFF4E2".into();
    key.illuminance = 4150.;
    key.ambient_color = "#C4D6FF".into();
    key.ambient_brightness = 370.;
    scene.world.post.exposure_ev = 9.35;
    for (name, pos, color, intensity) in [
        ("West key", [-1.38, 2.11, 1.22], "#FFE6C9", 20700.),
        ("Sea glass", [-0.73, 1.53, -1.12], "#81E9F5", 16000.),
        ("East key", [0.33, 1.92, 1.48], "#FFEBCE", 14600.),
        ("Iris", [2.42, 1.38, 0.64], "#B5A6FF", 18600.),
    ] {
        let mut lamp = bare(name, pos);
        lamp.components.insert(ActorComponent::Light {
            light: LightSpec {
                color: color.into(),
                intensity,
                range: 2.85,
                radius: 0.11,
                ..Default::default()
            },
        });
        scene.add_actor(lamp);
    }
}

fn camera(scene: &mut Scene) {
    // The overview sits outside both rooms. The other poses look through their room's live portal.
    let overview = [-2.0, 2.11, 2.77];
    let centre = [0.20, 1.01, 0.17];
    let a = [-0.14, 1.09, 0.];
    let b = [EXIT, 1.09, 0.32];
    scene.world.camera.position = overview;
    scene.world.camera.look_at = centre;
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
    for (button, pos, aim) in [
        ("1", overview, centre),
        ("2", [-1.65, 1.28, 1.48], a),
        ("3", [-1.65, 1.28, -1.48], a),
        ("4", [0.18, 1.31, 1.8], b),
        ("5", [2.52, 1.31, 1.8], b),
        ("6", [0.83, 1.11, 2.42], [EXIT, 1.08, 0.33]),
        ("r", overview, centre),
    ] {
        let turn = Quat::look_at_rh(pos.into(), aim.into(), Vec3::Y).inverse();
        if button == "1" {
            let (x, y, z) = turn.to_euler(EulerRot::XYZ);
            eye.components.placement_mut().rotation = [x, y, z].map(f32::to_degrees);
        }
        let [x, y, z] = pos.map(n);
        let mut steps = vec![key(button), K::GoTo { x, y, z }];
        let (yaw, pitch, roll) = turn.to_euler(EulerRot::YXZ);
        for (axis, angle) in [(Axis::X, pitch), (Axis::Y, yaw), (Axis::Z, roll)] {
            steps.push(K::SetRotation {
                axis,
                degrees: n(angle.to_degrees()),
            });
        }
        script(&mut eye, steps);
    }
    scene.add_actor(eye);
}
