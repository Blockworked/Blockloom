//! Cost and classification of dry-run commands on two rigid groups.
use blockloom_four_space::{Domain, space::*};
use glam::{DMat4, DVec4};
use serde_json::{Value, json};
use std::{hint::black_box, time::Instant};

fn groups(parts: usize, kind: &str) -> Domain {
    let mut scene = Space::default();
    let w = if kind == "graze" { 12. } else { 20. };
    for (name, x, offset, angle) in [("Tool", -24., 0., 30.), ("Gate", 0., w, -39.)] {
        for index in 0..parts / 2 {
            let root = index == 0;
            let local = if root {
                let basis = if kind == "oblique" {
                    Turn::new("XW", angle, "YZ", 0.).unwrap().at(1.)
                } else {
                    DMat4::IDENTITY
                };
                Pose {
                    at: DVec4::new(x, 0., 0., offset),
                    basis,
                }
            } else {
                // Both turns leave the entire line of child centers along Z.
                Pose {
                    at: DVec4::Z * (40 * index) as f64,
                    ..Pose::IDENTITY
                }
            };
            scene.nodes.push(Node {
                id: if root {
                    name.to_owned()
                } else {
                    format!("{name}{index}")
                },
                parent: if root { String::new() } else { name.to_owned() },
                local,
                shape: if kind == "ball" {
                    Shape::Ball { radius: 6. }
                } else {
                    Shape::Box {
                        half: DVec4::splat(6.),
                    }
                },
                role: Role::Moving,
                color: "#009988".into(),
                surface: Surface::default(),
            });
        }
    }
    let mut domain = Domain::default();
    domain
        .call(
            "world.start",
            &json!({"mode":"ThreeD","records":[{
                "schema_version":1,"actor":"Bench","payload":{"scene":scene}
            }]}),
        )
        .unwrap();
    domain
}

fn command(kind: &str) -> (&'static str, Value, &'static str) {
    match kind {
        "pair" | "crossing" => {
            let crossing = kind == "crossing";
            // W first touches at 1/2. The X intervals end at 3/8 or 3/4.
            (
                "read.test_pair",
                json!({
                    "object":"Tool", "x":if crossing {48} else {96},"y":0,"z":0,"w":0,
                    "other":"Gate","dx":0,"dy":0,"dz":0,"dw":-16
                }),
                if crossing { "Interior" } else { "Clear" },
            )
        }
        // W support is at most 6 sqrt(2) + 6. A budget refusal is conservative.
        "arc" => (
            "read.test_arc",
            json!({
                "object":"Tool","x":96,"y":0,"z":0,"w":0,
                "frame":"World","plane":"YW","angle":90,"second":"XZ","degrees":0
            }),
            "Clear",
        ),
        _ => (
            "read.test_slide",
            json!({"object":"Tool","x":96,"y":0,"z":0,"w":0}),
            if kind == "graze" { "Touch" } else { "Clear" },
        ),
    }
}

fn main() {
    let count = std::env::args().nth(1).map_or(180, |s| s.parse().unwrap());
    assert!(count >= 20);
    println!("workload,parts,cross_group_pairs,expected,reported,samples,p50_ms,p95_ms");
    for kind in ["box", "ball", "oblique", "graze", "pair", "crossing", "arc"] {
        let (command, args, expected) = command(kind);
        for n in [2, 8, 32, 128] {
            let mut domain = groups(n, kind);
            let mut times = vec![];
            let mut reported = String::new();
            for i in 0..count + 8 {
                let start = Instant::now();
                let result = black_box(domain.call(command, black_box(&args)).unwrap());
                let elapsed = start.elapsed().as_secs_f64() * 1000.;
                let answer = result["value"]
                    .as_str()
                    .unwrap()
                    .rsplit(": ")
                    .next()
                    .unwrap();
                if i == 0 {
                    assert!(answer == expected || (answer == "Unknown" && kind == "arc"));
                    reported = answer.to_string();
                }
                assert_eq!(answer, reported);
                if i >= 8 {
                    times.push(elapsed);
                }
            }
            times.sort_by(f64::total_cmp);
            println!(
                "{kind},{n},{},{expected},{reported},{count},{:.5},{:.5}",
                n * n / 4,
                times[count / 2],
                times[count * 95 / 100]
            );
        }
    }
}
