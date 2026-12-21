// Shared by streamed pages, direct cell queries and distant section meshes.
pub(crate) const LAKE: i32 = 40;

fn highlands(seed: u32, ix: i32, iz: i32) -> i32 {
    let x = (ix - 8208) as f64;
    let z = (iz - 8208) as f64;
    let noise = |salt, scale: f64| {
        2.0 * noise3(seed ^ salt, x / scale + 31.6, 0.13, z / scale - 18.1) - 1.0
    };
    let ease = |a: f64, b: f64, t: f64| {
        let u = ((t - a) / (b - a)).clamp(0., 1.);
        u * u * (3. - 2. * u)
    };
    let dome = |cx: f64, cz: f64, rx: f64, rz: f64| {
        let d = ((x - cx) / rx).powi(2) + ((z - cz) / rz).powi(2);
        (1. - d.sqrt()).max(0.)
    };
    let fine = noise(15, 9.) * 1.5 + noise(19, 4.) * 0.63;
    let broad = noise(27, 123.);
    let ridge = 1. - noise(92, 52.).abs();
    let peaks = (ease(0.12, 0.69, broad) * 0.81)
        .max(dome(-127., -169., 89., 117.) * 1.48)
        .max(dome(127., -210., 91., 107.) * 1.51)
        .max(dome(-45., -280., 133., 70.) * 1.22);
    let local = noise(17, 28.);
    let hills = 49. + noise(13, 71.) * 10. + local * 4. + fine;
    let mut h = hills + peaks * (28. + 29. * ridge + 11. * noise(59, 23.) + fine * 1.9);
    // A continuous, meandering river joins a chain of wider glacial basins.
    let region = ((x + 130.) / 312.).floor();
    let water_noise = |salt, scale: f64| {
        noise3(seed ^ salt, region * 3.1 + 9.28, 0.17, z / scale + 8.2) * 2. - 1.
    };
    let bend = water_noise(76, 78.) * 48. + water_noise(152, 28.) * 8.;
    let mut axis = 18. + bend + (z / 89.).sin() * 30.;
    if region == 0. {
        let anchor = (1. - ease(113., 183., (z + 95.).abs())).max(0.);
        let road = -43. + 53. * ease(-185., -113., z) + 37. * ease(-105., -12., z);
        axis += (road + bend * 0.14 * ease(7., 39., (z + 110.).abs()) - axis) * anchor;
    }
    let channel = (x - axis - region * 312.).abs();
    let width = 6.5 + 2.3 * water_noise(198, 44.);
    let basin = ((x - 20. - local * 5.) / 30.).hypot((z + 69.) / 30.);
    let lakes = noise(118, 73.);
    let bank = (channel - width)
        .min((basin - 1.) * 22.)
        .min((0.63 - lakes) * 63.);
    let bed = 39.8 + (bank * 0.47).max(-7.) + fine * 0.42;
    h = h
        .max(42.)
        .min(bed + (h - 41.).max(0.) * ease(0., 32., bank));
    // All trail blends have zero weight outside this rectangle.
    if !(-84.0..=104.0).contains(&x) || !(-240.0..=29.0).contains(&z) {
        return h.round().clamp(12., 116.) as i32;
    }
    let river_bed = h;
    // Keep the authored valley accessible without flattening the wider world.
    let mut trail = (44. + (-z - 91.).clamp(0., 95.) * 0.096) + fine * 0.53;
    for (px, pz, y, r) in [
        (0., -12., 44., 18.),
        (-48., -85., 44., 13.),
        (68., -136., 52., 13.),
        (-6., -205., 53., 12.),
    ] {
        let d = (x - px).hypot(z - pz);
        let w = 1. - ease(r + 1., r + 22., d);
        trail += (y - trail) * w;
        h += (y - h) * w;
    }
    for (ax, az, bx, bz) in [
        (0., -12., -48., -85.),
        (-48., -85., 68., -136.),
        (68., -136., -6., -205.),
    ] {
        let (dx, dz) = (bx - ax, bz - az);
        let t = (((x - ax) * dx + (z - az) * dz) / (dx * dx + dz * dz)).clamp(0., 1.);
        let d = (x - ax - t * dx).hypot(z - az - t * dz);
        let w = 1. - ease(5., 27., d);
        h += (trail - h) * w;
    }
    // The watch road crosses on timber, leaving the channel open below.
    if region == 0. && (-154.0..-70.0).contains(&z) {
        let water = 1. - ease(width + 0.4, width + 8., channel);
        let crossing = ease(-154., -134., z) * (1. - ease(-89., -70., z));
        h += (river_bed - h) * water * crossing;
    }
    h.round().clamp(12., 116.) as i32
}
