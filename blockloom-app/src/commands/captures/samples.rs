//! The two captured samples, made the way anybody makes one: photos and
//! depth maps of a made-up place are drawn, brought in, worked out, named and
//! adopted. No real place is in them.

use super::{adopt, create, edit, files, place, work_out};
use crate::AppHandle;
use crate::commands::{auto_save, lock, sync_runtime};
use crate::state::SharedState;
use blockloom_capture::camera::{Lens, Pose};
use blockloom_capture::fixture::{self, Place};
use blockloom_capture::spec::{
    Basis, Capture, DepthKind, DepthSource, Leave, Mark, Region, Ruler, Shot, Source,
};
use blockloom_capture::view::each;
use blockloom_core::physics::sample::captured;
use glam::DVec3;
use serde_json::{Value, json};
use std::path::Path;

/// Whether the editor captures this sample as it makes it.
pub(crate) fn is_captured(sample: &str) -> bool {
    ["captured-workshop", "captured-outcrop"].contains(&sample)
}

/// What an author says of a piece, found by where its middle is.
struct Said {
    at: [f64; 3],
    is: Value,
}

fn said(at: [f64; 3], is: Value) -> Said {
    Said { at, is }
}

/// Photos as JPEG and depth as 16-bit PNG in millimetres, as a phone with a
/// depth sensor leaves them.
fn draw(
    folder: &Path,
    place: &Place,
    poses: Vec<Pose>,
    lens: &Lens,
    depth: impl Fn(usize) -> Option<f64> + Sync,
) -> Result<Vec<Shot>, String> {
    for sort in ["photos", "depth"] {
        std::fs::create_dir_all(folder.join(sort)).map_err(|e| e.to_string())?;
    }
    let shots: Vec<(usize, Pose)> = poses.into_iter().enumerate().collect();
    let made = each(shots, |(n, pose)| -> Result<Shot, String> {
        let id = format!("shot-{:02}", n + 1);
        let depth = depth(n);
        let view = place.view(&id, pose, lens, 3, depth.unwrap_or(0.0));
        let photo = view.photo.as_ref().ok_or("A photo wasn't drawn")?;
        let keep = |file: String, bytes: &[u8]| -> Result<Source, String> {
            std::fs::write(folder.join(&file), bytes).map_err(|e| format!("{file}: {e}"))?;
            Ok(Source {
                sha256: files::hash(bytes),
                file,
            })
        };
        let photo = super::make::jpeg(photo.size, &photo.rgb)?;
        let mut shot = Shot {
            photo: Some(keep(format!("photos/{id}.jpg"), &photo)?),
            lens: lens.id.clone(),
            pose: Some(pose),
            pass: "One walk".into(),
            held: n % 6 == 5,
            id,
            ..Shot::default()
        };
        if let Some(own) = view.depth.as_ref().filter(|_| depth.is_some()) {
            let steps = own.metres.iter().map(|m| (m * 1000.0).round() as u16);
            let steps: Vec<u16> = steps.collect();
            let [w, h] = own.size;
            let picture = image::ImageBuffer::<image::Luma<u16>, _>::from_raw(w, h, steps)
                .ok_or("A depth map wasn't drawn")?;
            let mut png = std::io::Cursor::new(Vec::new());
            picture
                .write_to(&mut png, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            let file = format!("depth/{}-depth.png", shot.id);
            shot.depth = Some(DepthSource {
                source: keep(file, &png.into_inner())?,
                step: 0.001,
                kind: DepthKind::Ahead,
                off: 0.003,
                far: depth.unwrap_or(0.0),
                lens: None,
            });
        }
        Ok(shot)
    });
    made.into_iter().collect()
}

/// Marks at these spots in every photo that sees them, as clicked by hand to
/// half a pixel.
fn marks(place: &Place, shots: &[Shot], lens: &Lens, spots: &[(&str, [f64; 3])]) -> Vec<Mark> {
    let mut out = Vec::new();
    for (name, at) in spots {
        let at = DVec3::from(*at);
        let mut mark = Mark {
            id: name.to_lowercase().replace(' ', "-"),
            name: (*name).into(),
            seen: vec![],
        };
        for shot in shots {
            let Some(pose) = shot.pose else { continue };
            let way = at - pose.at;
            let hit = place.hit(pose.at, way.normalize(), 200.0);
            if hit.is_some_and(|h| h.far < way.length() - 0.03) {
                continue;
            }
            if let Some(px) = lens.see(pose.within(at)).filter(|p| lens.holds(*p)) {
                let half = |v: f64| (v * 2.0).round() / 2.0;
                mark.seen.push((shot.id.clone(), [half(px.x), half(px.y)]));
            }
        }
        out.push(mark);
    }
    out
}

fn ruler(id: &str, from: &str, to: &str, metres: f64, check: bool) -> Ruler {
    Ruler {
        id: id.into(),
        from: from.into(),
        to: to.into(),
        metres,
        off: 0.003,
        check,
    }
}

/// Everything a sample's capture says before anybody looked at the pieces.
fn begin(sample: &str, folder: &Path, capture: &mut Capture) -> Result<Vec<Said>, String> {
    let lens = Lens::flat("phone", [640, 480], 444.0);
    capture.lenses = vec![lens.clone()];
    capture.leave = Leave {
        basis: Basis::Synthetic,
        note: "Drawn by Blockloom. No real place or person is in it.".into(),
        share: true,
    };
    if sample == "captured-workshop" {
        let place = fixture::workshop();
        let poses = fixture::workshop_poses(34);
        capture.shots = draw(folder, &place, poses, &lens, |_| Some(5.0))?;
        capture.cell = 0.035;
        let spots = [
            ("South west corner", [-3.0, 0.0, 2.2]),
            ("South east corner", [3.0, 0.0, 2.2]),
            ("Doorway foot", [3.0, 0.0, 0.15]),
            ("Doorway top", [3.0, 2.1, 0.15]),
            ("Doorway far top", [3.0, 2.1, 1.25]),
        ];
        capture.marks = marks(&place, &capture.shots, &lens, &spots);
        capture.rulers = vec![
            ruler(
                "south-wall",
                "south-west-corner",
                "south-east-corner",
                6.0,
                false,
            ),
            ruler("doorway-height", "doorway-foot", "doorway-top", 2.1, false),
            ruler("doorway-width", "doorway-top", "doorway-far-top", 1.1, true),
        ];
        return Ok(vec![
            said(
                [1.35, 0.25, -0.9],
                json!({"name": "Crate", "role": "Loose", "mass": 14.0, "grab": true}),
            ),
            said(
                [-2.2, 0.2, 0.9],
                json!({"name": "Carton", "role": "Loose", "mass": 3.0, "grab": true}),
            ),
            said(
                [-1.1, 1.04, -1.75],
                json!({"name": "Toolbox", "role": "Loose", "mass": 6.0, "grab": true, "metal": 0.4, "rough": 0.5}),
            ),
            said(
                [-0.5, 0.44, 1.45],
                json!({"name": "Drum", "role": "Loose", "mass": 18.0, "metal": 0.6, "rough": 0.5}),
            ),
            said(
                [0.0, 1.01, -1.8],
                json!({"name": "Tin", "role": "Loose", "mass": 0.6, "grab": true, "metal": 0.6, "rough": 0.45}),
            ),
            said(
                [-0.6, 0.88, -1.78],
                json!({"name": "Bench", "role": "Fixture"}),
            ),
            said(
                [-2.45, 0.8, -0.75],
                json!({"name": "Cabinet", "role": "Fixture", "form": "Box", "metal": 0.5, "rough": 0.55}),
            ),
        ]);
    }
    let place = fixture::outcrop();
    // Once closely round each boulder, and then round all of it.
    let boulder = |x: f64, z: f64, up: f64| [x, fixture::meadow(x, z) + up, z];
    let mut poses = Vec::new();
    for (x, z) in [(4.3, 0.9), (-4.6, 1.2)] {
        let at = DVec3::from(boulder(x, z, 0.2));
        poses.extend((0..6).map(|n| {
            let a = std::f64::consts::TAU * f64::from(n) / 6.0;
            Pose::looking(at + DVec3::new(1.9 * a.cos(), 1.1, 1.9 * a.sin()), at)
        }));
    }
    let around = fixture::outcrop_poses(34);
    let near = poses.len() + around.len() / 2;
    poses.extend(around);
    let lens = Lens::flat("phone", [480, 360], 333.0);
    capture.lenses = vec![lens.clone()];
    // The far round is out of a depth sensor's reach, so there the photos have
    // to say how far off things are.
    let depth = |n: usize| (n < near).then_some(8.0);
    capture.shots = draw(folder, &place, poses, &lens, depth)?;
    (capture.stereo, capture.land, capture.cell) = (true, true, 0.1);
    capture.region = Some(Region {
        lo: [-7.5, -3.0, -7.5],
        hi: [7.5, 6.0, 7.5],
    });
    let ground = |x: f64, z: f64| [x, fixture::meadow(x, z), z];
    let spots = [
        ("Peg one", ground(-5.0, 3.0)),
        ("Peg two", ground(5.0, 3.6)),
        ("Peg three", ground(3.6, -2.8)),
    ];
    capture.marks = marks(&place, &capture.shots, &lens, &spots);
    let far = |a: usize, b: usize| DVec3::from(spots[a].1).distance(DVec3::from(spots[b].1));
    let round = |v: f64| (v * 1000.0).round() / 1000.0;
    capture.rulers = vec![
        ruler("one-two", "peg-one", "peg-two", round(far(0, 1)), false),
        ruler("two-three", "peg-two", "peg-three", round(far(1, 2)), false),
        ruler("three-one", "peg-three", "peg-one", round(far(2, 0)), true),
    ];
    Ok(vec![
        said([0.0, 0.0, 0.0], json!({})),
        said(
            boulder(4.3, 0.9, 0.2),
            json!({"name": "Small boulder", "role": "Loose", "mass": 45.0, "solid": "Hull", "fill": true}),
        ),
        said(
            boulder(-4.6, 1.2, 0.2),
            json!({"name": "Boulder", "role": "Fixture", "fill": true}),
        ),
        said(
            boulder(-0.5, -1.5, 1.4),
            json!({"name": "Ledge", "role": "Fixture", "fill": true}),
        ),
    ])
}

/// Captures a sample's place into the project that was just made for it.
pub(crate) fn lay_out(state: &SharedState, app: &AppHandle, sample: &str) -> Result<(), String> {
    let name = match sample {
        "captured-workshop" => "Workshop",
        _ => "Outcrop",
    };
    let made = create(state, app, name)?;
    let path = made["capture"].as_str().unwrap_or_default().to_string();
    let (dir, _) = place(state)?;
    let mut capture = files::open(&dir, &path)?;
    let folder = dir.join(files::folder(&path)?);
    let all = begin(sample, &folder, &mut capture)?;
    capture.check()?;
    files::save(&dir, &path, &capture)?;
    let worked = work_out(state, app, &path)?;
    let pieces = worked["pieces"].as_array().cloned().unwrap_or_default();
    let mut decisions = json!({});
    for one in all {
        // The smallest piece whose box has it.
        let holds = |p: &&Value| {
            (0..3).all(|k| {
                let end = |key: &str| p[key][k].as_f64().unwrap_or_default();
                one.at[k] > end("lo") - 0.05 && one.at[k] < end("hi") + 0.05
            })
        };
        let size = |p: &&Value| -> f64 {
            let wide = |k: usize| {
                p["hi"][k].as_f64().unwrap_or_default() - p["lo"][k].as_f64().unwrap_or_default()
            };
            wide(0) * wide(1) * wide(2)
        };
        let found = pieces.iter().filter(holds).filter(|p| p["id"] != "land");
        let found = found.min_by(|a, b| size(a).total_cmp(&size(b)));
        if let Some(id) = found.and_then(|p| p["id"].as_str())
            && one.is.as_object().is_some_and(|o| !o.is_empty())
        {
            decisions[id] = one.is;
        }
    }
    for piece in &pieces {
        let id = piece["id"].as_str().unwrap_or_default();
        if !decisions[id].is_null() {
            continue;
        }
        match piece["role"].as_str().unwrap_or_default() {
            // No photo has all of a ceiling, but its maker knows it's whole.
            "Building" => decisions[id] = json!({"fill": true}),
            "Land" => {}
            // Scraps that are part of nothing.
            _ => decisions[id] = json!({"skip": true}),
        }
    }
    if sample == "captured-outcrop" {
        decisions["land"] = json!({"name": "Ground", "fill": true});
    }
    let change = json!({"decisions": decisions});
    let edited = edit(state, app, &path, &change, None)?;
    let revision = edited["revision"].as_u64().unwrap_or_default();
    adopt(state, app, &path, revision, vec![], false)?;
    let mut s = lock(state)?;
    if let Some(project) = s.project_mut() {
        let scene = project.active_scene_mut();
        captured::at_work(scene, sample);
        if sample == "captured-outcrop" {
            captured::on_ground(scene, |x, z| fixture::meadow(x.into(), z.into()) as f32);
        }
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    crate::commands::emit(app, &mut s);
    Ok(())
}
