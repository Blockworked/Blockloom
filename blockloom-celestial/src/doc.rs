//! What an author writes down about a star system: a `.blocksystem` file.

use serde::{Deserialize, Serialize};

/// The format this build writes. A newer one is refused, never half read.
pub const FORMAT: u32 = 1;

/// The constant of gravity, in metres, kilograms and seconds.
pub const G: f64 = 6.6743e-11;

/// A few bodies and the rules they move by. Lengths are metres, masses
/// kilograms, times seconds, angles degrees and power watts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct System {
    pub format: u32,
    /// Off leaves planets to go as their own Motion says.
    pub on: bool,
    pub name: String,
    /// How many ids were given out. None is ever given twice.
    pub made: u64,
    pub solver: Solver,
    pub touch: Touch,
    /// Moves the whole system so that its middle of mass stays at rest at
    /// the origin.
    pub centered: bool,
    /// Seconds of the system in a second of play, when a run starts.
    pub speed: u32,
    /// Seconds between two settled moments: light is added up, climates and
    /// the living world go on, one beat at a time.
    pub beat: f64,
    /// How bright starlight looks. Changes the picture and nothing else.
    pub brightness: f32,
    pub bodies: Vec<Body>,
    /// Places on the ground whose light is measured.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub posts: Vec<Post>,
    /// Goes on next time from where it was.
    pub saves: bool,
    /// The living world's own clock goes by this system's time, one beat
    /// after another, when it has regions here.
    pub calendar: bool,
    /// Regions of the living world that hear of it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<Region>,
}

impl Default for System {
    fn default() -> Self {
        Self {
            format: FORMAT,
            on: true,
            name: "Star system".into(),
            made: 0,
            solver: Solver::default(),
            touch: Touch::default(),
            centered: true,
            speed: 1,
            beat: 10.0,
            brightness: 1.0,
            bodies: Vec::new(),
            posts: Vec::new(),
            saves: true,
            calendar: true,
            regions: Vec::new(),
        }
    }
}

/// How the motion is worked out.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Solver {
    /// Steps as long or short as the motion asks for.
    #[default]
    Careful,
    /// Steps of one length. Cheap, and wrong where bodies pass close by.
    Even { seconds: f64 },
}

/// What happens when two bodies meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Touch {
    /// The system stands still at that moment and says so.
    #[default]
    Hold,
    /// The smaller one goes into the larger one. An idea of a collision, not
    /// a model of what rock does.
    Merge,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Body {
    /// Names it for good. A body with ground has its planet's id.
    pub id: String,
    pub name: String,
    pub mass: f64,
    pub radius: f64,
    /// Linear, for a body without ground of its own.
    pub color: [f32; 3],
    pub start: Start,
    pub spin: Spin,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tide: Option<Tide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub star: Option<Star>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub climate: Option<Climate>,
}

impl Default for Body {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "Body".into(),
            mass: 1.0e17,
            radius: 800.0,
            color: [0.3, 0.3, 0.3],
            start: Start::default(),
            spin: Spin::default(),
            tide: None,
            star: None,
            climate: None,
        }
    }
}

/// Where a body is when a run starts, and how it goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Start {
    /// From the origin of the system, in its axes, +Y being north.
    #[serde(rename_all = "camelCase")]
    Placed { at: [f64; 3], velocity: [f64; 3] },
    /// On an orbit. Other bodies pull it off that as soon as it runs.
    Orbit(Orbit),
}

impl Default for Start {
    fn default() -> Self {
        Self::Placed {
            at: [0.0; 3],
            velocity: [0.0; 3],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Orbit {
    pub around: String,
    /// Half the long way across it, metres.
    pub size: f64,
    /// 0 for a circle, up to just under 1.
    pub stretch: f64,
    /// How far it leans out of the level plane, and round what way.
    pub tilt: f64,
    pub node: f64,
    /// Where on it the nearest point is.
    pub nearest: f64,
    /// How much of a round has gone since that point, 0 to 1.
    pub along: f64,
}

impl Default for Orbit {
    fn default() -> Self {
        Self {
            around: String::new(),
            size: 20_000.0,
            stretch: 0.0,
            tilt: 0.0,
            node: 0.0,
            nearest: 0.0,
            along: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Spin {
    /// Seconds to one turn against the stars. 0 doesn't turn, under 0 turns
    /// the other way.
    pub day: f64,
    /// How far its north leans over, and towards where.
    pub lean: f64,
    pub towards: f64,
    /// How far round it is at the start, 0 to 1.
    pub start: f64,
    /// How its mass is spread: 0.4 for an even ball, less with a heavy core.
    pub inertia: f64,
}

impl Default for Spin {
    fn default() -> Self {
        Self {
            day: 0.0,
            lean: 0.0,
            towards: 0.0,
            start: 0.0,
            inertia: 0.4,
        }
    }
}

/// How a body gives way to the pull of others. Its tide comes late, which
/// slows its turning, moves orbits and warms it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Tide {
    /// How much it gives, 0 to 1.5.
    pub gives: f64,
    /// Seconds its tide comes late.
    pub late: f64,
}

impl Default for Tide {
    fn default() -> Self {
        Self {
            gives: 0.3,
            late: 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Star {
    /// Watts it sends out every way together.
    pub power: f64,
    /// Kelvin of its surface. Colors the picture and nothing else.
    pub heat: f64,
    /// How both change with age. Without one it stays as it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub life: Option<Life>,
}

impl Default for Star {
    fn default() -> Self {
        Self {
            power: 1.0e15,
            heat: 5800.0,
            life: None,
        }
    }
}

/// A star's life as its author wrote it: a made up course, not a model of
/// real stars.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Life {
    /// Seconds old it is when a run starts.
    pub age: f64,
    /// One after another. Each goes on evenly between its own rows and may
    /// begin with a jump.
    pub phases: Vec<Phase>,
    /// Goes on as in its last row for good. Without this nobody knows what
    /// comes after, and the system stops there.
    pub stays: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Phase {
    pub name: String,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Row {
    pub age: f64,
    pub power: f64,
    pub radius: f64,
    pub heat: f64,
}

/// A climate in bands from south to north, each as large as the next. It
/// stores heat, sends some out and passes some on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Climate {
    pub bands: u32,
    /// Degrees Celsius everywhere at the start.
    pub start: f64,
    /// Joules a square metre takes to get one degree warmer.
    pub holds: f64,
    /// Share of light it sends back.
    pub reflects: f64,
    /// The same with ice on it, which comes under one number and goes over
    /// the other.
    pub ice_reflects: f64,
    pub freezes: f64,
    pub thaws: f64,
    /// Watts a square metre sends out at 0 degrees, and more for each degree.
    pub sends: f64,
    pub sends_more: f64,
    /// Watts a square metre passes to the next band for each degree between
    /// them.
    pub passes: f64,
}

impl Default for Climate {
    fn default() -> Self {
        Self {
            bands: 9,
            start: 12.0,
            holds: 2.0e5,
            reflects: 0.3,
            ice_reflects: 0.6,
            freezes: -10.0,
            thaws: -6.0,
            sends: 210.0,
            sends_more: 2.1,
            passes: 1.8,
        }
    }
}

/// A place on a body's ground where light is measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Post {
    pub id: String,
    pub name: String,
    pub body: String,
    /// Latitude and longitude, degrees.
    pub at: [f64; 2],
}

/// What a region of the living world is told each beat, in fields of its
/// own. An empty field name is left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Region {
    /// The region's id in the living world.
    pub region: String,
    /// The post whose light and climate it has.
    pub post: String,
    /// Joules of light a square metre got in the beat.
    pub light: String,
    /// Hundredths of a degree Celsius.
    pub warmth: String,
    /// Share of the light that something before the star kept off, in
    /// thousandths.
    pub shade: String,
}

impl System {
    pub fn body(&self, id: &str) -> Option<&Body> {
        self.bodies.iter().find(|b| b.id == id)
    }

    pub fn post(&self, id: &str) -> Option<&Post> {
        self.posts.iter().find(|p| p.id == id)
    }

    /// An id nothing else in this system ever had.
    pub fn new_id(&mut self, kind: &str) -> String {
        self.made += 1;
        format!("{kind}-{}", self.made)
    }

    /// Whether this build knows the format it is written in.
    pub fn known(&self) -> Result<(), String> {
        if self.format == FORMAT {
            return Ok(());
        }
        Err(format!(
            "This star system is of format {} and this Blockloom knows {FORMAT}: open it with the version that saved it",
            self.format
        ))
    }

    /// Reads a file, telling a newer format from a broken file.
    pub fn read(text: &str) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Head {
            #[serde(default)]
            format: Option<u32>,
        }
        let head: Head =
            serde_json::from_str(text).map_err(|e| format!("This is no star system file: {e}"))?;
        match head.format {
            Some(FORMAT) => {}
            Some(newer) if newer > FORMAT => {
                return Err(format!(
                    "This star system was saved by a newer Blockloom (format {newer}): open it with that version"
                ));
            }
            _ => {
                return Err(
                    "This star system file has no format number: restore it from a copy".into(),
                );
            }
        }
        serde_json::from_str(text).map_err(|e| format!("This star system can't be read: {e}"))
    }

    pub fn write(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).expect("a system is plain data");
        text.push('\n');
        text
    }

    /// Changes with anything that changes how a run goes, and not with names
    /// and colors.
    pub fn digest(&self) -> u64 {
        let bodies: Vec<_> = (self.bodies.iter())
            .map(|b| {
                serde_json::json!([
                    b.id, b.mass, b.radius, b.start, b.spin, b.tide, b.star, b.climate
                ])
            })
            .collect();
        let posts: Vec<_> = (self.posts.iter())
            .map(|p| serde_json::json!([p.id, p.body, p.at]))
            .collect();
        let parts = serde_json::json!([
            crate::LAW,
            self.solver,
            self.touch,
            self.centered,
            self.beat,
            bodies,
            posts,
        ]);
        blockloom_planet::doc::text_digest(&parts.to_string())
    }
}
