//! The cross-section swept along a path: strips drawn and collided with,
//! what they are made of, and the lanes other systems ask for by name.

use crate::attach::{AttachShape, Attachment};
use crate::compile::{Trouble, TroubleKind};
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

pub const MAX_STRIPS: usize = 64;
pub const MAX_POINTS: usize = 256;

/// One line of the cross-section. `points` are metres to the right of the
/// path and above it. An open strip is seen from the side that is up when it
/// runs left to right.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Strip {
    pub name: String,
    pub points: Vec<[f32; 2]>,
    /// Joins the last point to the first, which makes it an outline.
    pub closed: bool,
    /// Faces the middle of its outline, as the inside of a pipe does. It cuts
    /// a hole in the ends of the outline around it.
    #[schema(show_if = "closed")]
    pub inside: bool,
    /// Closes the two ends of the corridor across this outline.
    #[schema(label = "Close the ends", show_if = "closed")]
    pub caps: bool,
    /// The name of the surface it is made of.
    pub surface: String,
    /// Shades it as one round shape, with no edge at its points.
    #[schema(label = "Round")]
    pub smooth: bool,
    #[schema(label = "Drawn")]
    pub drawn: bool,
    #[schema(label = "Solid")]
    pub solid: bool,
    /// Keeps its place and size where a knot makes the corridor wider, as a
    /// rail does.
    #[schema(label = "Keeps its width")]
    pub fixed: bool,
}

impl Default for Strip {
    fn default() -> Self {
        Self {
            name: String::new(),
            points: Vec::new(),
            closed: false,
            inside: false,
            caps: true,
            surface: String::new(),
            smooth: false,
            drawn: true,
            solid: true,
            fixed: false,
        }
    }
}

/// What a strip is made of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Surface {
    pub name: String,
    pub color: String,
    /// A PNG or JPEG in the project, repeated along the corridor.
    #[schema(asset = "image")]
    pub texture: String,
    /// How far one repeat of the texture goes across and along. 0 across
    /// spreads it once over the strip.
    #[schema(label = "Repeats every", unit = "m")]
    pub repeat: [f32; 2],
    #[schema(min = 0, max = 1, slider)]
    pub roughness: f32,
    #[schema(min = 0, max = 1, slider)]
    pub metallic: f32,
    #[schema(min = 0, max = 1, slider)]
    pub opacity: f32,
    /// Draws the back of it too.
    #[schema(label = "Both sides")]
    pub both_sides: bool,
}

impl Default for Surface {
    fn default() -> Self {
        Self {
            name: String::new(),
            color: "#8A8D91".into(),
            texture: String::new(),
            repeat: [0.0, 4.0],
            roughness: 0.9,
            metallic: 0.0,
            opacity: 1.0,
            both_sides: false,
        }
    }
}

/// Which way a [`Lane`] runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum Flow {
    #[default]
    Both,
    /// From the start of the corridor to its end.
    Ahead,
    /// From its end to its start.
    Back,
}

/// A line along the corridor that something else may want: where to drive,
/// walk or flow. What a use means is up to whoever asks for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Lane {
    pub name: String,
    /// What it is for, such as `walk`, `drive`, `rail` or `flow`.
    #[schema(label = "Use")]
    pub usage: String,
    /// Metres to the right of the path and above it.
    #[schema(unit = "m")]
    pub offset: [f32; 2],
    #[schema(unit = "m", min = 0)]
    pub width: f32,
    #[schema(label = "Runs")]
    pub flow: Flow,
}

impl Default for Lane {
    fn default() -> Self {
        Self {
            name: String::new(),
            usage: String::new(),
            offset: [0.0; 2],
            width: 1.0,
            flow: Flow::Both,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Profile {
    pub strips: Vec<Strip>,
    pub surfaces: Vec<Surface>,
    pub lanes: Vec<Lane>,
}

impl Default for Profile {
    fn default() -> Self {
        Preset::Road.profile()
    }
}

/// Profiles to start from. They are ordinary data once on a corridor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum Preset {
    #[default]
    Road,
    Path,
    Rails,
    River,
    Pipe,
}

fn strip(name: &str, surface: &str, points: &[[f32; 2]]) -> Strip {
    Strip {
        name: name.into(),
        surface: surface.into(),
        points: points.to_vec(),
        ..Strip::default()
    }
}

fn outline(name: &str, surface: &str, points: &[[f32; 2]]) -> Strip {
    Strip {
        closed: true,
        ..strip(name, surface, points)
    }
}

fn surface(name: &str, color: &str, roughness: f32) -> Surface {
    Surface {
        name: name.into(),
        color: color.into(),
        roughness,
        ..Surface::default()
    }
}

fn lane(name: &str, usage: &str, offset: [f32; 2], width: f32, flow: Flow) -> Lane {
    Lane {
        name: name.into(),
        usage: usage.into(),
        offset,
        width,
        flow,
    }
}

/// A round outline of `sides` points.
pub fn ring(radius: f32, sides: usize) -> Vec<[f32; 2]> {
    (0..sides)
        .map(|i| {
            let angle = i as f64 / sides as f64 * std::f64::consts::TAU;
            let tidy = |v: f64| ((v * radius as f64) * 1e4).round() as f32 / 1e4;
            [tidy(libm::cos(angle)), tidy(libm::sin(angle))]
        })
        .collect()
}

impl Preset {
    pub const ALL: [Preset; 5] = [
        Preset::Road,
        Preset::Path,
        Preset::Rails,
        Preset::River,
        Preset::Pipe,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Preset::Road => "Road",
            Preset::Path => "Path",
            Preset::Rails => "Rails",
            Preset::River => "River",
            Preset::Pipe => "Pipe",
        }
    }

    /// What goes along it to begin with.
    pub fn attachments(self) -> Vec<Attachment> {
        match self {
            Preset::Rails => vec![Attachment {
                name: "Sleepers".into(),
                shape: AttachShape::Box {
                    size: [2.4, 0.14, 0.25],
                    surface: "Wood".into(),
                },
                every: 0.65,
                start: 0.3,
                stop: 0.3,
                ..Default::default()
            }],
            _ => Vec::new(),
        }
    }

    pub fn profile(self) -> Profile {
        match self {
            // A slab with a kerb either side, thick enough for a bridge.
            Preset::Road => Profile {
                strips: vec![
                    outline(
                        "Deck",
                        "Side",
                        &[
                            [-3.5, -0.4],
                            [3.5, -0.4],
                            [3.5, 0.12],
                            [3.2, 0.12],
                            [3.2, 0.0],
                            [-3.2, 0.0],
                            [-3.2, 0.12],
                            [-3.5, 0.12],
                        ],
                    ),
                    Strip {
                        solid: false,
                        ..strip("Lanes", "Road", &[[-3.2, 0.004], [3.2, 0.004]])
                    },
                    Strip {
                        solid: false,
                        ..strip("Middle line", "Paint", &[[-0.07, 0.008], [0.07, 0.008]])
                    },
                ],
                surfaces: vec![
                    surface("Road", "#3B3E43", 0.95),
                    surface("Side", "#A9A69D", 0.9),
                    surface("Paint", "#F2E9C9", 0.7),
                ],
                lanes: vec![
                    lane("Right", "drive", [1.6, 0.0], 3.2, Flow::Ahead),
                    lane("Left", "drive", [-1.6, 0.0], 3.2, Flow::Back),
                ],
            },
            Preset::Path => Profile {
                strips: vec![outline(
                    "Path",
                    "Earth",
                    &[
                        [-1.0, -0.25],
                        [1.0, -0.25],
                        [0.9, 0.0],
                        [0.0, 0.05],
                        [-0.9, 0.0],
                    ],
                )],
                surfaces: vec![surface("Earth", "#9A7B52", 1.0)],
                lanes: vec![lane("Path", "walk", [0.0, 0.05], 1.6, Flow::Both)],
            },
            Preset::Rails => {
                let rail = |name: &str, x: f32| Strip {
                    fixed: true,
                    ..outline(
                        name,
                        "Steel",
                        &[
                            [x - 0.04, 0.12],
                            [x + 0.04, 0.12],
                            [x + 0.04, 0.27],
                            [x - 0.04, 0.27],
                        ],
                    )
                };
                Profile {
                    strips: vec![
                        outline(
                            "Bed",
                            "Gravel",
                            &[[-1.9, -0.35], [1.9, -0.35], [1.4, 0.0], [-1.4, 0.0]],
                        ),
                        rail("Left rail", -0.75),
                        rail("Right rail", 0.75),
                    ],
                    surfaces: vec![
                        surface("Gravel", "#77706A", 1.0),
                        Surface {
                            metallic: 0.9,
                            ..surface("Steel", "#B4BAC2", 0.35)
                        },
                        surface("Wood", "#5B4632", 1.0),
                    ],
                    lanes: vec![lane("Track", "rail", [0.0, 0.27], 1.6, Flow::Both)],
                }
            }
            // The bed is solid and the water only drawn: what water does to
            // whoever is in it is the game's to say.
            Preset::River => Profile {
                strips: vec![
                    strip(
                        "Bed",
                        "Mud",
                        &[
                            [-6.0, 0.35],
                            [-4.5, 0.3],
                            [-3.0, -0.9],
                            [0.0, -1.3],
                            [3.0, -0.9],
                            [4.5, 0.3],
                            [6.0, 0.35],
                        ],
                    ),
                    Strip {
                        solid: false,
                        ..strip("Water", "Water", &[[-4.1, 0.0], [4.1, 0.0]])
                    },
                ],
                surfaces: vec![
                    Surface {
                        both_sides: true,
                        ..surface("Mud", "#6F6248", 1.0)
                    },
                    Surface {
                        opacity: 0.72,
                        both_sides: true,
                        ..surface("Water", "#2F7E9E", 0.12)
                    },
                ],
                lanes: vec![lane("Current", "flow", [0.0, 0.0], 8.0, Flow::Ahead)],
            },
            Preset::Pipe => Profile {
                strips: vec![
                    Strip {
                        smooth: true,
                        ..outline("Outside", "Metal", &ring(1.4, 24))
                    },
                    Strip {
                        smooth: true,
                        inside: true,
                        ..outline("Inside", "Metal", &ring(1.25, 24))
                    },
                ],
                surfaces: vec![Surface {
                    metallic: 0.6,
                    ..surface("Metal", "#8E9AA3", 0.5)
                }],
                lanes: vec![lane("Through", "walk", [0.0, -1.25], 1.4, Flow::Both)],
            },
        }
    }
}

pub(crate) fn area(points: &[[f64; 2]]) -> f64 {
    let n = points.len();
    (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        * 0.5
}

fn cross(o: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

fn meet(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let (p, q) = (cross(a, b, c), cross(a, b, d));
    let (r, s) = (cross(c, d, a), cross(c, d, b));
    ((p > 0.0) != (q > 0.0)) && ((r > 0.0) != (s > 0.0)) && p != q
}

pub(crate) fn holds(outline: &[[f64; 2]], p: [f64; 2]) -> bool {
    let n = outline.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (outline[i], outline[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}

/// A strip as it is swept: its outline turned to face the right way.
#[derive(Debug, Clone)]
pub(crate) struct Line {
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
    pub inside: bool,
    pub caps: bool,
    pub surface: usize,
    pub smooth: bool,
    pub drawn: bool,
    pub solid: bool,
    pub fixed: bool,
}

impl Line {
    pub fn edges(&self) -> usize {
        if self.closed {
            self.points.len()
        } else {
            self.points.len() - 1
        }
    }

    /// A point where a knot makes the corridor `width` times as wide.
    pub fn point(&self, i: usize, width: f64) -> [f64; 2] {
        let [x, y] = self.points[i];
        [if self.fixed { x } else { x * width }, y]
    }
}

impl Profile {
    pub fn normalize(&mut self) {
        for surface in &mut self.surfaces {
            surface.name = surface.name.trim().to_owned();
            surface.texture = surface.texture.trim().replace('\\', "/");
            for v in [
                &mut surface.roughness,
                &mut surface.metallic,
                &mut surface.opacity,
            ] {
                *v = if v.is_finite() {
                    v.clamp(0.0, 1.0)
                } else {
                    1.0
                };
            }
            for v in &mut surface.repeat {
                *v = if v.is_finite() {
                    v.clamp(0.0, 1e5)
                } else {
                    0.0
                };
            }
        }
        for strip in &mut self.strips {
            strip.surface = strip.surface.trim().to_owned();
        }
        for lane in &mut self.lanes {
            lane.name = lane.name.trim().to_owned();
            lane.usage = lane.usage.trim().to_owned();
        }
    }

    /// Checks the profile and turns it into lines to sweep.
    pub(crate) fn lines(&self) -> Result<Vec<Line>, Trouble> {
        let bad = |message: String| Err(Trouble::new(TroubleKind::Profile, message));
        if !self.strips.iter().any(|s| s.drawn || s.solid) {
            return bad("The profile has nothing in it: add a strip that is drawn or solid".into());
        }
        if self.strips.len() > MAX_STRIPS {
            return bad(format!(
                "The profile has {} strips: keep it to {MAX_STRIPS}",
                self.strips.len()
            ));
        }
        let mut lines = Vec::new();
        for (i, strip) in self.strips.iter().enumerate() {
            let name = if strip.name.is_empty() {
                format!("Strip {}", i + 1)
            } else {
                format!("Strip \"{}\"", strip.name)
            };
            let least = if strip.closed { 3 } else { 2 };
            if strip.points.len() < least {
                return bad(format!("{name} needs at least {least} points: add some"));
            }
            if strip.points.len() > MAX_POINTS {
                return bad(format!(
                    "{name} has {} points: keep it to {MAX_POINTS}",
                    strip.points.len()
                ));
            }
            if strip
                .points
                .iter()
                .flatten()
                .any(|v| !v.is_finite() || v.abs() > 1000.0)
            {
                return bad(format!(
                    "{name} has a point that can't be used: keep it within 1000 m of the path"
                ));
            }
            let mut points: Vec<[f64; 2]> = strip
                .points
                .iter()
                .map(|p| [p[0] as f64, p[1] as f64])
                .collect();
            let n = points.len();
            let edges = if strip.closed { n } else { n - 1 };
            for e in 0..edges {
                let (a, b) = (points[e], points[(e + 1) % n]);
                if libm::hypot(b[0] - a[0], b[1] - a[1]) < 1e-3 {
                    return bad(format!(
                        "{name} has two points in the same place: remove point {}",
                        (e + 1) % n + 1
                    ));
                }
                for f in e + 2..edges {
                    if strip.closed && e == 0 && f == edges - 1 {
                        continue;
                    }
                    if meet(a, b, points[f], points[(f + 1) % n]) {
                        return bad(format!(
                            "{name} crosses itself: move point {} or {}",
                            e + 1,
                            f + 1
                        ));
                    }
                }
            }
            if strip.closed {
                let area = area(&points);
                if area.abs() < 1e-6 {
                    return bad(format!("{name} is flat: spread its points, or open it"));
                }
                // Going round clockwise faces out.
                if (area > 0.0) != strip.inside {
                    points.reverse();
                }
            }
            let surface = match self.surfaces.iter().position(|s| s.name == strip.surface) {
                Some(found) => found,
                None if strip.surface.is_empty() && !self.surfaces.is_empty() => 0,
                None if !strip.drawn => 0,
                None => {
                    return bad(format!(
                        "{name} is made of \"{}\", which the profile doesn't have: add that surface or pick another",
                        strip.surface
                    ));
                }
            };
            lines.push(Line {
                points,
                closed: strip.closed,
                inside: strip.closed && strip.inside,
                caps: strip.closed && strip.caps,
                surface,
                smooth: strip.smooth,
                drawn: strip.drawn,
                solid: strip.solid,
                fixed: strip.fixed,
            });
        }
        for (i, hole) in lines.iter().enumerate() {
            if !hole.inside || !hole.caps {
                continue;
            }
            let around = lines.iter().any(|o| {
                o.closed && !o.inside && o.caps && hole.points.iter().all(|p| holds(&o.points, *p))
            });
            if !around {
                return bad(format!(
                    "\"{}\" faces inwards but no outline is around it: put it inside one, or turn off Close the ends",
                    self.strips[i].name
                ));
            }
        }
        for surface in &self.surfaces {
            if color(&surface.color).is_none() {
                return bad(format!(
                    "Surface \"{}\" has the color \"{}\": write it as #RRGGBB",
                    surface.name, surface.color
                ));
            }
        }
        Ok(lines)
    }
}

/// `#RRGGBB` as shares of one, still in sRGB.
pub(crate) fn color(text: &str) -> Option<[f64; 3]> {
    let hex = text.strip_prefix('#')?;
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?].map(|v| v as f64 / 255.0))
}
