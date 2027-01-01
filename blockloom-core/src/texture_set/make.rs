//! Turning a set's maps into what the player samples. The same maps and
//! choices always come to the same bytes: nothing here reads a clock, a
//! random number or the order files were picked in.

use super::look::Picture;
use super::{Green, NormalPick, Pick, Set, Slot};
use image::ImageEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use std::collections::BTreeMap;

/// How far along it is, 0 to 1, and with what. An error stops the work.
pub type Tick<'a> = &'a dyn Fn(f32, &str) -> Result<(), String>;

pub const CANCELLED: &str = "Stopped. Nothing was changed.";

/// One made texture, as 8-bit RGB.
#[derive(Debug, Clone, PartialEq)]
pub struct Made {
    pub slot: Slot,
    pub size: [u32; 2],
    pub rgb: Vec<u8>,
}

impl Made {
    pub fn png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        PngEncoder::new_with_quality(&mut out, CompressionType::Default, FilterType::Adaptive)
            .write_image(
                &self.rgb,
                self.size[0],
                self.size[1],
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|e| format!("The {} texture: {e}", self.slot.label().to_lowercase()))?;
        Ok(out)
    }

    pub fn at(&self, x: u32, y: u32) -> [u8; 3] {
        let n = (y as usize * self.size[0] as usize + x as usize) * 3;
        [self.rgb[n], self.rgb[n + 1], self.rgb[n + 2]]
    }
}

pub type Pictures = BTreeMap<String, Picture>;

fn picture<'a>(all: &'a Pictures, source: &str) -> Result<&'a Picture, String> {
    all.get(source)
        .ok_or_else(|| format!("{} wasn't read", super::file_name(source)))
}

/// `size` no bigger than `cap` on its longest side, in the same shape.
pub fn fitted(size: [u32; 2], cap: u32) -> [u32; 2] {
    let long = size[0].max(size[1]);
    if long <= cap {
        return size;
    }
    size.map(|v| {
        ((u64::from(v) * u64::from(cap) + u64::from(long) / 2) / u64::from(long)).max(1) as u32
    })
}

/// The size each texture of a set comes to.
pub fn sizes(set: &Set, size_of: impl Fn(&str) -> Option<[u32; 2]>) -> BTreeMap<Slot, [u32; 2]> {
    let mut out = BTreeMap::new();
    let mut put = |slot: Slot, size: Option<[u32; 2]>| {
        if let Some(size) = size {
            out.insert(slot, fitted(size, set.max_size));
        }
    };
    put(
        Slot::Color,
        set.base_color.as_ref().and_then(|p| size_of(&p.source)),
    );
    put(
        Slot::Normal,
        set.normal.as_ref().and_then(|p| size_of(&p.source)),
    );
    // The finest of the three, so none of them loses anything.
    let surface = set
        .surface()
        .into_iter()
        .flatten()
        .filter_map(|p| size_of(&p.source));
    put(
        Slot::Surface,
        surface.max_by_key(|s| u64::from(s[0]) * u64::from(s[1])),
    );
    out
}

fn encode(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    match v <= 0.003_130_8 {
        true => v * 12.92,
        false => 1.055 * v.powf(1.0 / 2.4) - 0.055,
    }
}

fn decode(v: f32) -> f32 {
    match v <= 0.04045 {
        true => v / 12.92,
        false => ((v + 0.055) / 1.055).powf(2.4),
    }
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// What a target pixel covers of the source along one side: where from, and
/// how much of each. Made smaller it is the mean of what it covers, made
/// bigger the line between its two neighbours.
fn cover(n: u32, old: u32, new: u32) -> Vec<(u32, f32)> {
    if old == new {
        return vec![(n, 1.0)];
    }
    let ratio = f64::from(old) / f64::from(new);
    if ratio > 1.0 {
        let (from, to) = (f64::from(n) * ratio, f64::from(n + 1) * ratio);
        let last = (to.ceil() as u32).min(old);
        return (from.floor() as u32..last)
            .map(|k| {
                let part = to.min(f64::from(k + 1)) - from.max(f64::from(k));
                (k, (part / ratio) as f32)
            })
            .filter(|(_, part)| *part > 1e-6)
            .collect();
    }
    // These pictures tile, so the far side is the neighbour of the near one.
    let at = (f64::from(n) + 0.5) * ratio - 0.5;
    let low = at.floor();
    let part = (at - low) as f32;
    let wrap = |v: f64| (v as i64).rem_euclid(i64::from(old)) as u32;
    vec![(wrap(low), 1.0 - part), (wrap(low + 1.0), part)]
}

/// Runs `each` over every pixel of a texture, a band of rows to a thread.
fn paint(
    size: [u32; 2],
    tick: Tick,
    span: [f32; 2],
    what: &str,
    each: impl Fn(u32, u32) -> [u8; 3] + Sync,
) -> Result<Vec<u8>, String> {
    let row = size[0] as usize * 3;
    let mut rgb = vec![0u8; row * size[1] as usize];
    let threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(8);
    // Short enough that stopping is felt at once.
    let band = ((1 << 18) / size[0].max(1)).clamp(1, 256) as usize;
    let total = (size[1] as usize).div_ceil(band);
    for (n, chunk) in rgb.chunks_mut(row * band * threads).enumerate() {
        let done = (n * threads) as f32 / total as f32;
        tick(span[0] + (span[1] - span[0]) * done, what)?;
        let draw = |part: &mut [u8], k: usize| {
            for (r, line) in part.chunks_mut(row).enumerate() {
                let y = ((n * threads + k) * band + r) as u32;
                for (x, px) in line.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                    *px = each(x as u32, y);
                }
            }
        };
        if cfg!(target_arch = "wasm32") || size[0] * size[1] < 1 << 16 {
            for (k, part) in chunk.chunks_mut(row * band).enumerate() {
                draw(part, k);
            }
            continue;
        }
        std::thread::scope(|scope| {
            for (k, part) in chunk.chunks_mut(row * band).enumerate() {
                let draw = &draw;
                scope.spawn(move || draw(part, k));
            }
        });
    }
    Ok(rgb)
}

/// For each new pixel along a side, the old ones it covers and how much.
type Axis = Vec<Vec<(u32, f32)>>;

/// How a whole axis is covered, worked out once.
fn axis(old: u32, new: u32) -> Axis {
    (0..new).map(|n| cover(n, old, new)).collect()
}

/// The mean of what a pixel covers, each part as `take` has it.
fn mean<const N: usize>(
    xs: &[(u32, f32)],
    ys: &[(u32, f32)],
    take: impl Fn(u32, u32) -> [f32; N],
) -> [f32; N] {
    let mut out = [0.0; N];
    for (y, wy) in ys {
        for (x, wx) in xs {
            let v = take(*x, *y);
            for (out, v) in out.iter_mut().zip(v) {
                *out += v * wx * wy;
            }
        }
    }
    out
}

/// Color stays the sRGB it is. A picture of plain light values is brought
/// to sRGB, and one made smaller is averaged as light.
fn color(
    pick: &Pick,
    all: &Pictures,
    size: [u32; 2],
    tick: Tick,
    span: [f32; 2],
) -> Result<Made, String> {
    let from = picture(all, &pick.source)?;
    let what = "Color";
    let rgb = if from.size == size {
        let linear = from.linear();
        paint(size, tick, span, what, |x, y| {
            let p = from.at(x, y);
            [0, 1, 2].map(|c| byte(if linear { encode(p[c]) } else { p[c] }))
        })?
    } else {
        let (xs, ys) = (axis(from.size[0], size[0]), axis(from.size[1], size[1]));
        let linear = from.linear();
        paint(size, tick, span, what, |x, y| {
            let light = mean(&xs[x as usize], &ys[y as usize], |x, y| {
                let p = from.at(x, y);
                [0, 1, 2].map(|c| {
                    if linear {
                        p[c].clamp(0.0, 1.0)
                    } else {
                        decode(p[c])
                    }
                })
            });
            light.map(|v| byte(encode(v)))
        })?
    };
    Ok(Made {
        slot: Slot::Color,
        size,
        rgb,
    })
}

/// Green ends up pointing up the image. It is turned round here and nowhere
/// else: what is made says so, and the player takes it at its word.
fn normal(
    pick: &NormalPick,
    all: &Pictures,
    size: [u32; 2],
    tick: Tick,
    span: [f32; 2],
) -> Result<Made, String> {
    let from = picture(all, &pick.source)?;
    let green = pick
        .green
        .ok_or("Say which way the normal map's green points first: OpenGL or DirectX")?;
    let flip = green == Green::DirectX;
    let flat = super::look::facts(from).flat_blue;
    let what = "Normal";
    let read = |x: u32, y: u32| {
        let p = from.at(x, y);
        let n = [0, 1, 2].map(|c| p[c] * 2.0 - 1.0);
        let n = [n[0], if flip { -n[1] } else { n[1] }, n[2]];
        match flat {
            true => [
                n[0],
                n[1],
                (1.0 - n[0] * n[0] - n[1] * n[1]).max(0.0).sqrt(),
            ],
            false => n,
        }
    };
    let rgb = if from.size == size {
        paint(size, tick, span, what, |x, y| {
            let p = from.at(x, y);
            let g = if flip { 1.0 - p[1] } else { p[1] };
            let b = if flat {
                read(x, y)[2] * 0.5 + 0.5
            } else {
                p[2]
            };
            [byte(p[0]), byte(g), byte(b)]
        })?
    } else {
        let (xs, ys) = (axis(from.size[0], size[0]), axis(from.size[1], size[1]));
        paint(size, tick, span, what, |x, y| {
            let n = mean(&xs[x as usize], &ys[y as usize], read);
            let long = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let n = match long > 1e-4 {
                true => n.map(|v| v / long),
                false => [0.0, 0.0, 1.0],
            };
            n.map(|v| byte(v * 0.5 + 0.5))
        })?
    };
    Ok(Made {
        slot: Slot::Normal,
        size,
        rgb,
    })
}

/// Occlusion in red, roughness in green and metal in blue. One that isn't
/// there is white, which leaves the material's dial as it is.
fn surface(
    set: &Set,
    all: &Pictures,
    size: [u32; 2],
    tick: Tick,
    span: [f32; 2],
) -> Result<Made, String> {
    struct Lane<'a> {
        from: &'a Picture,
        channel: usize,
        invert: bool,
        over: Option<[Axis; 2]>,
    }
    let mut lanes: Vec<Option<Lane>> = Vec::new();
    for pick in set.surface() {
        lanes.push(match pick {
            Some(pick) => {
                let from = picture(all, &pick.source)?;
                if !from.has(pick.channel) {
                    return Err(format!(
                        "{} has no {} channel: pick another",
                        super::file_name(&pick.source),
                        pick.channel.label()
                    ));
                }
                Some(Lane {
                    from,
                    channel: pick.channel.index(),
                    invert: pick.invert,
                    over: (from.size != size)
                        .then(|| [axis(from.size[0], size[0]), axis(from.size[1], size[1])]),
                })
            }
            None => None,
        });
    }
    let rgb = paint(size, tick, span, "Roughness and metal", |x, y| {
        let mut out = [255u8; 3];
        for (out, lane) in out.iter_mut().zip(&lanes) {
            let Some(lane) = lane else { continue };
            let v = match &lane.over {
                None => lane.from.at(x, y)[lane.channel],
                Some([xs, ys]) => mean(&xs[x as usize], &ys[y as usize], |x, y| {
                    [lane.from.at(x, y)[lane.channel]]
                })[0],
            };
            *out = byte(if lane.invert {
                1.0 - v.clamp(0.0, 1.0)
            } else {
                v
            });
        }
        out
    })?;
    Ok(Made {
        slot: Slot::Surface,
        size,
        rgb,
    })
}

/// Makes every texture of a set. `all` holds its pictures by source.
pub fn make(set: &Set, all: &Pictures, tick: Tick) -> Result<Vec<Made>, String> {
    let sizes = sizes(set, |source| all.get(source).map(|p| p.size));
    let slots = set.slots();
    let mut out = Vec::new();
    for (n, slot) in slots.iter().enumerate() {
        let span = [n, n + 1].map(|n| n as f32 / slots.len() as f32);
        let size = |source: &str| {
            sizes
                .get(slot)
                .copied()
                .ok_or_else(|| format!("{} wasn't read", super::file_name(source)))
        };
        out.push(match slot {
            Slot::Color => {
                let pick = set.base_color.as_ref().ok_or("There is no color map")?;
                color(pick, all, size(&pick.source)?, tick, span)?
            }
            Slot::Normal => {
                let pick = set.normal.as_ref().ok_or("There is no normal map")?;
                normal(pick, all, size(&pick.source)?, tick, span)?
            }
            Slot::Surface => surface(set, all, size("A map")?, tick, span)?,
        });
    }
    tick(1.0, "Made")?;
    Ok(out)
}

/// A stop sign for work nobody can stop.
pub fn steady(_: f32, _: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{Channel, Mapping};
    use super::*;

    fn pick(source: &str, channel: Channel, invert: bool) -> Option<Pick> {
        Some(Pick {
            source: source.into(),
            channel,
            invert,
        })
    }

    fn one(size: [u32; 2], rgb: [u8; 3]) -> Picture {
        Picture::of_rgb(size, rgb.repeat((size[0] * size[1]) as usize))
    }

    #[test]
    fn every_channel_lands_where_the_player_reads_it() {
        let mut all = Pictures::new();
        // Nothing here is the same as anything else.
        all.insert("rma".into(), one([4, 4], [51, 102, 204]));
        all.insert("color".into(), one([4, 4], [10, 128, 250]));
        all.insert("normal".into(), one([4, 4], [140, 90, 240]));
        let set = Set {
            base_color: pick("color", Channel::R, false),
            normal: Some(NormalPick {
                source: "normal".into(),
                green: Some(Green::DirectX),
            }),
            roughness: pick("rma", Channel::R, false),
            metallic: pick("rma", Channel::G, false),
            occlusion: pick("rma", Channel::B, false),
            mapping: Mapping::Object,
            ..Set::default()
        };
        let made = make(&set, &all, &steady).unwrap();
        assert_eq!(made.len(), 3);
        assert_eq!(made[0].at(3, 3), [10, 128, 250], "color is left as it is");
        assert_eq!(made[1].at(0, 0), [140, 255 - 90, 240], "green turned once");
        assert_eq!(
            made[2].at(1, 2),
            [204, 51, 102],
            "occlusion, roughness, metal"
        );

        // A lone gloss map: turned round, and the others say nothing.
        let set = Set {
            roughness: pick("rma", Channel::R, true),
            ..Set::default()
        };
        let made = make(&set, &all, &steady).unwrap();
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].at(0, 0), [255, 255 - 51, 255]);
    }

    #[test]
    fn a_normal_map_is_turned_once_and_back() {
        let mut all = Pictures::new();
        let ramp: Vec<u8> = (0..=255u8).flat_map(|v| [v, v, 255]).collect();
        all.insert("n".into(), Picture::of_rgb([16, 16], ramp.clone()));
        let turned = |green, all: &Pictures| {
            let set = Set {
                normal: Some(NormalPick {
                    source: "n".into(),
                    green: Some(green),
                }),
                ..Set::default()
            };
            make(&set, all, &steady).unwrap().remove(0).rgb
        };
        assert_eq!(turned(Green::OpenGl, &all), ramp);
        let once = turned(Green::DirectX, &all);
        assert!(
            once.chunks(3)
                .zip(ramp.chunks(3))
                .all(|(a, b)| a[1] == 255 - b[1] && a[0] == b[0])
        );
        all.insert("n".into(), Picture::of_rgb([16, 16], once));
        assert_eq!(turned(Green::DirectX, &all), ramp);
        let unsaid = Set {
            normal: Some(NormalPick {
                source: "n".into(),
                green: None,
            }),
            ..Set::default()
        };
        assert!(
            make(&unsaid, &all, &steady)
                .unwrap_err()
                .contains("OpenGL or DirectX")
        );
    }

    #[test]
    fn mixed_sizes_take_the_finest_and_say_the_same_twice() {
        let mut all = Pictures::new();
        all.insert("fine".into(), one([8, 8], [200, 0, 0]));
        all.insert("coarse".into(), one([2, 2], [0, 60, 0]));
        let set = Set {
            roughness: pick("fine", Channel::R, false),
            metallic: pick("coarse", Channel::G, false),
            ..Set::default()
        };
        let made = make(&set, &all, &steady).unwrap();
        assert_eq!(made[0].size, [8, 8]);
        assert!(made[0].rgb.chunks(3).all(|p| p == [255, 200, 60]));
        assert_eq!(
            made[0].png().unwrap(),
            make(&set, &all, &steady).unwrap()[0].png().unwrap()
        );
    }

    #[test]
    fn smaller_colors_are_averaged_as_light() {
        let mut all = Pictures::new();
        let checks: Vec<u8> = (0..1024 * 2u32)
            .flat_map(|n| {
                [if (n % 1024 + n / 1024) % 2 == 0 {
                    255
                } else {
                    0
                }; 3]
            })
            .collect();
        all.insert("c".into(), Picture::of_rgb([1024, 2], checks));
        let set = Set {
            base_color: pick("c", Channel::R, false),
            max_size: 512,
            ..Set::default()
        };
        let made = make(&set, &all, &steady).unwrap().remove(0);
        assert_eq!(made.size, [512, 1]);
        // Half the light is 188, not 128.
        assert!(made.rgb.iter().all(|v| *v == 188), "{:?}", &made.rgb[..6]);
        assert_eq!(fitted([4096, 1000], 2048), [2048, 500]);
    }

    #[test]
    fn it_can_be_stopped() {
        let mut all = Pictures::new();
        all.insert("c".into(), one([2048, 2048], [1, 2, 3]));
        let set = Set {
            base_color: pick("c", Channel::R, false),
            ..Set::default()
        };
        let stop = |at: f32, _: &str| match at > 0.3 {
            true => Err(CANCELLED.to_string()),
            false => Ok(()),
        };
        assert_eq!(make(&set, &all, &stop).unwrap_err(), CANCELLED);
    }
}
