//! Writes what comes out of the made-up places, as PPM, to look at by eye.
use blockloom_capture::camera::{Lens, Pose};
use blockloom_capture::fixture;
use blockloom_capture::show::{Mode, orbit, show};
use blockloom_capture::spec::Region;
use blockloom_capture::work::{finish, names, work};
use glam::DVec3;

fn write(path: String, size: [u32; 2], rgb: &[[u8; 3]]) {
    let mut bytes = format!("P6\n{} {}\n255\n", size[0], size[1]).into_bytes();
    bytes.extend(rgb.iter().flatten());
    std::fs::write(path, bytes).unwrap();
}

fn main() {
    let out = std::env::args().nth(1).expect("a folder");
    let lens = Lens::flat("l", [480, 360], 330.0);
    let wide = Lens::flat("w", [640, 480], 400.0);
    for (name, place, poses, far) in [
        (
            "shop",
            fixture::workshop(),
            fixture::workshop_poses(28),
            5.0,
        ),
        ("crop", fixture::outcrop(), fixture::outcrop_poses(28), 16.0),
    ] {
        let (mut capture, ready) = fixture::ready(&place, poses, &lens, far, 6);
        if name == "crop" {
            capture.land = true;
            capture.cell = 0.1;
            capture.region = Some(Region {
                lo: [-7.5, -3.0, -7.5],
                hi: [7.5, 6.0, 7.5],
            });
        }
        let worked = work(&capture, &ready, &|_, _| {}).unwrap();
        let pieces = finish(
            &capture,
            &ready,
            &worked,
            &names(&capture, &worked.segments),
        );
        for view in ready.views.iter().filter(|v| v.held).take(3) {
            let photo = view.photo.as_ref().unwrap();
            write(
                format!("{out}/{name}-{}-photo.ppm", view.id),
                photo.size,
                &photo.rgb,
            );
            let made = show(&worked, &pieces, &lens, &view.pose, Mode::Look, None);
            write(
                format!("{out}/{name}-{}-made.ppm", view.id),
                made.size,
                &made.rgb,
            );
        }
        let (lo, hi) = (DVec3::from(worked.region.lo), DVec3::from(worked.region.hi));
        let poses = [
            orbit(lo, hi, 35.0, 40.0, 0.75),
            Pose::looking(DVec3::new(-2.0, 1.7, 1.9), DVec3::new(1.5, 0.8, -0.8)),
        ];
        for (n, pose) in poses.iter().enumerate() {
            for mode in [Mode::Look, Mode::Support, Mode::Pieces, Mode::Solids] {
                let made = show(&worked, &pieces, &wide, pose, mode, None);
                write(
                    format!("{out}/{name}-{mode:?}-{n}.ppm"),
                    made.size,
                    &made.rgb,
                );
            }
        }
    }
}
