//! Architectural solids share dimensions with their acoustic proxies. Trim,
//! the clock, signal and bell are visual details only.

use super::controls;
use blockloom_core::{
    components::{ActorComponent, LightSpec},
    material::SurfaceMaterial,
    physics::{BodyType, ColliderSpec, MaterialLibrary, RigidbodySpec},
    project::{Actor, Scene},
    scene::Visual,
};
use serde_json::{Value, json};
use std::f32::consts::TAU;

type Point = [f32; 3];
const INK: &str = "#19364a";
const BRASS: &str = "#eca943";
const TILE: &str = "#e7dfc6";
const WOOD: &str = "#93462c";

fn block(name: &str, color: &str, at: Point, size: Point) -> Actor {
    let mut actor = Actor::new(
        name,
        Visual::Cuboid {
            color: color.into(),
            size,
        },
    );
    actor.components.placement_mut().position = at;
    actor
}

fn round(name: &str, color: &str, at: Point, radii: Point) -> Actor {
    let mut actor = Actor::new(
        name,
        Visual::Sphere {
            color: color.into(),
            radius: 1.,
        },
    );
    let place = actor.components.placement_mut();
    place.position = at;
    place.stretch = radii;
    actor
}

struct Hall<'a> {
    scene: &'a mut Scene,
    library: &'a MaterialLibrary,
    surfaces: Vec<Value>,
}

impl Hall<'_> {
    fn solid(&mut self, actor: Actor, material: &str, moving: bool) -> Result<String, String> {
        let Some(Visual::Cuboid { size, .. }) = actor.visual() else {
            return Err("Unsupported station shape: use a cuboid".into());
        };
        let mut entry = json!({"actor": actor.id, "half": size.map(|length| length * 0.5)});
        if !material.is_empty() {
            entry["material"] = json!(material);
        }
        self.surfaces.push(entry);
        let id = self.scene.add_actor(actor);
        if moving {
            self.scene.set_rigidbody(
                &id,
                RigidbodySpec {
                    body_type: BodyType::Kinematic,
                    ..Default::default()
                },
                self.library,
            )?;
        }
        self.scene
            .add_collider(&id, ColliderSpec::from_look(), self.library)?;
        Ok(id)
    }

    fn rooms(&mut self) -> Result<(), String> {
        // Asymmetric walls separate the left and right arrivals in time.
        const EAST_FACE: f32 = 6.5;
        for (name, color, at, size, material) in [
            ("Floor", "#b4b4ac", [-2., -0.15, -0.5], [18., 0.3, 19.], ""),
            (
                "East tiles",
                TILE,
                [EAST_FACE + 0.2, 2.7, 2.],
                [0.4, 5.4, 13.],
                "tile",
            ),
            (
                "West panelling",
                WOOD,
                [-10.7, 2.7, 2.],
                [0.4, 5.4, 13.],
                "timber",
            ),
            ("Platform wall", INK, [-2., 2.7, 8.6], [17., 5.4, 0.4], ""),
            ("West wing", TILE, [-6.15, 2.7, -4.5], [8.7, 5.4, 0.4], ""),
            ("East wing", TILE, [4.15, 2.7, -4.5], [4.7, 5.4, 0.4], ""),
            ("Clock lintel", TILE, [0., 4.05, -4.5], [3.6, 2.7, 0.4], ""),
            (
                "Office back",
                "#498678",
                [0., 2., -9.7],
                [7., 4., 0.4],
                "timber",
            ),
            (
                "Office west",
                "#498678",
                [-3.45, 2., -7.1],
                [0.3, 4., 4.8],
                "felt",
            ),
            (
                "Office east",
                "#498678",
                [3.45, 2., -7.1],
                [0.3, 4., 4.8],
                "felt",
            ),
            ("Office ceiling", TILE, [0., 4., -7.1], [7., 0.2, 4.8], ""),
            (
                "Bell pedestal",
                INK,
                [-0.8, 0.58, 1.5],
                [0.58, 1.16, 0.58],
                "",
            ),
        ] {
            self.solid(block(name, color, at, size), material, false)?;
        }
        let mut shutter = block("Shutter", "#207989", [0., 4.06, -4.82], [3.62, 2.7, 0.18]);
        controls::lift(
            &mut shutter,
            "e",
            1.35,
            4.06,
            ["E  Shutter closed", "E  Shutter open"],
        );
        let id = self.solid(shutter, "", true)?;
        for i in 0..10 {
            let mut strip = block(
                "Slat",
                INK,
                [0., 2.79 + i as f32 * 0.27, -4.82],
                [3.58, 0.04, 0.2],
            );
            strip.components.set_parent(&id);
            self.scene.add_actor(strip);
        }

        let mut curtain = block(
            "Curtain",
            "#9d3345",
            [EAST_FACE - 0.22, 6.3, 2.],
            [0.16, 4., 11.8],
        );
        controls::lift(
            &mut curtain,
            "f",
            2.08,
            6.3,
            ["F  Curtain down", "F  Curtain up"],
        );
        let id = self.solid(curtain, "felt", true)?;
        for i in 0..20 {
            let mut fold = block(
                "Pleat",
                "#7c243b",
                [EAST_FACE - 0.32, 6.3, -3.7 + i as f32 * 0.6],
                [0.08, 4., 0.16],
            );
            fold.components.set_parent(&id);
            self.scene.add_actor(fold);
        }
        Ok(())
    }

    fn trim(&mut self, color: &str, at: Point, size: Point) {
        self.scene.add_actor(block("Trim", color, at, size));
    }

    fn clock(&mut self) {
        let center = [0., 3.79, -4.14];
        self.scene
            .add_actor(round("Clock rim", INK, center, [0.85, 0.85, 0.15]));
        self.scene
            .add_actor(round("Dial", TILE, [0., 3.79, -4.], [0.76, 0.76, 0.055]));
        let mut hand = |hour: f32, radius, size| {
            let angle = TAU * hour / 12.;
            let mut bar = block(
                "Clock",
                INK,
                [radius * angle.sin(), 3.79 + radius * angle.cos(), -3.93],
                size,
            );
            bar.components.placement_mut().rotation[2] = -angle.to_degrees();
            self.scene.add_actor(bar);
        };
        for hour in 0..12 {
            hand(hour as f32, 0.66, [0.043, 0.1, 0.035]);
        }
        hand(10., 0.19, [0.075, 0.45, 0.036]);
        hand(2., 0.27, [0.055, 0.58, 0.036]);
        self.scene
            .add_actor(round("Brass pin", BRASS, [0., 3.79, -3.89], [0.08; 3]));
    }

    fn bell(&mut self) {
        self.trim(BRASS, [-0.8, 1.15, 1.5], [0.67, 0.065, 0.67]);
        for x in [-1.07, -0.53] {
            self.trim(INK, [x, 1.61, 1.5], [0.05, 0.92, 0.05]);
        }
        self.trim(INK, [-0.8, 2.05, 1.5], [0.59, 0.05, 0.06]);
        self.trim(BRASS, [-0.8, 1.97, 1.5], [0.065, 0.14, 0.065]);
        for (name, y, radius, height) in [
            ("Bell", 1.75, 0.18, 0.2),
            ("Lip", 1.62, 0.225, 0.054),
            ("Clapper", 1.53, 0.056, 0.07),
        ] {
            let mut bell = round(name, BRASS, [-0.8, y, 1.5], [radius, height, radius]);
            bell.components.insert(ActorComponent::Material {
                material: SurfaceMaterial {
                    metallic: 0.42,
                    roughness: 0.27,
                    ..Default::default()
                },
                source: None,
            });
            self.scene.add_actor(bell);
        }
        self.trim(INK, [2.37, 1.94, -4.23], [0.58, 0.77, 0.14]);
        self.scene.add_actor(round(
            "Signal lamp",
            "#35dd89",
            [2.37, 1.94, -4.1],
            [0.21, 0.21, 0.14],
        ));
    }

    fn details(&mut self) {
        for x in [-1.91, 1.91] {
            self.trim(INK, [x, 1.37, -4.19], [0.22, 2.74, 0.22]);
            self.trim(BRASS, [x, 0.012, -0.35], [0.08, 0.024, 17.9]);
        }
        self.trim(INK, [0., 2.77, -4.19], [4.1, 0.16, 0.22]);
        for (x, span) in [(-6.15, 8.7), (4.15, 4.7)] {
            self.trim(INK, [x, 0.52, -4.27], [span, 1.04, 0.1]);
            self.trim(BRASS, [x, 1.06, -4.26], [span, 0.045, 0.13]);
        }
        for x in [-8.65, -5.8, -3., 4.35] {
            self.trim(INK, [x, 2.4, -4.23], [1.75, 2.34, 0.16]);
            for row in [1.74, 2.4, 3.06] {
                for dx in [-0.39, 0.39] {
                    self.trim("#81bcc0", [x + dx, row, -4.13], [0.7, 0.57, 0.05]);
                }
            }
        }
        for z in [-3., 0., 3., 6.] {
            self.trim(INK, [-2., 5.48, z], [17.4, 0.25, 0.22]);
            for x in [-6., 3.7] {
                self.trim(INK, [x, 5., z], [0.05, 0.85, 0.05]);
                self.scene
                    .add_actor(round("Pendant", BRASS, [x, 4.51, z], [0.42, 0.24, 0.42]));
            }
        }
        for i in -4..=4 {
            self.trim("#767976", [-2., 0.003, i as f32 * 1.8], [17., 0.006, 0.022]);
        }
        for i in -5..=3 {
            self.trim("#767976", [i as f32 * 1.8, 0.004, 2.], [0.022, 0.008, 13.]);
        }
        self.trim(WOOD, [0., 1.75, -9.32], [5.76, 2.94, 0.2]);
        for i in -3..=3 {
            for y in [0.73, 1.4, 2.07, 2.74] {
                let x = i as f32 * 0.79;
                self.trim(INK, [x, y, -9.19], [0.72, 0.59, 0.1]);
                self.trim(BRASS, [x, y, -9.12], [0.2, 0.07, 0.05]);
            }
        }
        let mut lamp = round("Office light", "#ffe9be", [0., 3.36, -7.1], [0.24; 3]);
        lamp.components.insert(ActorComponent::Light {
            light: LightSpec {
                color: "#ffe3b9".into(),
                intensity: 5800.,
                range: 6.,
                ..Default::default()
            },
        });
        self.scene.add_actor(lamp);
    }
}

pub fn build(scene: &mut Scene, library: &MaterialLibrary) -> Result<Vec<Value>, String> {
    scene.world.background = "#aed7ed".into();
    scene.world.lighting.light_direction = [0.26, 1., 0.41];
    scene.world.lighting.ambient_brightness = 440.;
    let mut hall = Hall {
        scene,
        library,
        surfaces: Vec::new(),
    };
    hall.rooms()?;
    hall.details();
    hall.clock();
    hall.bell();
    Ok(hall.surfaces)
}
