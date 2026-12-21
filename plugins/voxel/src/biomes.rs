//! Cold to hot down each table, dry to wet across each row.
use super::{HOME, blend, field, ramp};
use std::cell::RefCell;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Crown {
    Bare,
    Scrub,
    Oak,
    Fir,
    Spruce,
    Aspen,
    Willow,
    Acacia,
    Cypress,
    Kapok,
    Palm,
    Cedar,
}
use Crown::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Region {
    pub name: &'static str,
    pub soil: &'static str,
    pub(super) tree: Crown,
    pub leaf: u16,
    pub herb: u8,
    density: u8,
    height: u8,
}
impl Default for Region {
    fn default() -> Self {
        BARE
    }
}

// Crown, density per hundred root sites, trunk height, foliage palette and ground cover.
const fn habitat(
    name: &'static str,
    soil: &'static str,
    tree: Crown,
    density: u8,
    height: u8,
    leaf: u16,
    herb: u8,
) -> Region {
    Region {
        name,
        soil,
        tree,
        density,
        height,
        leaf,
        herb,
    }
}
const BARE: Region = habitat("Rock", "granite", Bare, 0, 0, 6, 0);
const OPEN: [[Region; 5]; 6] = [
    [
        habitat("Frost barrens", "granite", Scrub, 2, 3, 37, 0),
        habitat("Tundra", "bracken", Scrub, 5, 3, 37, 0),
        habitat("Snow plains", "snow", Spruce, 3, 6, 37, 0),
        habitat("Snow glades", "snow", Fir, 12, 9, 37, 0),
        habitat("Frost heath", "moss", Spruce, 10, 6, 36, 4),
    ],
    [
        habitat("Windswept steppe", "bracken", Scrub, 3, 3, 35, 0),
        habitat("Heather moors", "bracken", Scrub, 7, 3, 33, 4),
        habitat("Lupine fields", "grass", Aspen, 4, 6, 38, 4),
        habitat("Birch meadow", "grass", Aspen, 14, 7, 38, 3),
        habitat("Moss heath", "moss", Willow, 10, 6, 35, 5),
    ],
    [
        habitat("Dry prairie", "bracken", Oak, 2, 4, 35, 0),
        habitat("Plains", "grass", Oak, 2, 5, 6, 0),
        habitat("Flower fields", "grass", Oak, 1, 5, 6, 1),
        habitat("Daisy meadow", "grass", Aspen, 6, 6, 38, 3),
        habitat("Fern glades", "moss", Cedar, 12, 8, 36, 5),
    ],
    [
        habitat("Rocky steppe", "granite", Scrub, 6, 3, 35, 0),
        habitat("Golden prairie", "bracken", Acacia, 4, 5, 35, 2),
        habitat("Poppy fields", "grass", Oak, 5, 6, 6, 6),
        habitat("Orchard", "grass", Oak, 17, 5, 38, 3),
        habitat("Rain meadows", "moss", Willow, 12, 7, 34, 1),
    ],
    [
        habitat("Desert", "sand", Bare, 0, 0, 6, 0),
        habitat("Dry savanna", "bracken", Acacia, 7, 5, 35, 0),
        habitat("Savanna", "grass", Acacia, 12, 6, 6, 2),
        habitat("Monsoon grassland", "grass", Palm, 15, 9, 34, 5),
        habitat("Palm glades", "moss", Palm, 23, 11, 34, 1),
    ],
    [
        habitat("Dune sea", "sand", Bare, 0, 0, 6, 0),
        habitat("Thorn scrub", "sand", Scrub, 9, 3, 35, 0),
        habitat("Baobab plains", "bracken", Acacia, 8, 10, 35, 0),
        habitat("Tropical grassland", "grass", Palm, 9, 10, 34, 6),
        habitat("Jungle clearings", "moss", Kapok, 19, 12, 34, 5),
    ],
];
const WOODS: [[Region; 5]; 6] = [
    [
        habitat("Cold pine scrub", "bracken", Fir, 23, 5, 37, 0),
        habitat("Larch forest", "bracken", Fir, 37, 9, 33, 0),
        habitat("Snowy spruce forest", "snow", Spruce, 54, 9, 37, 0),
        habitat("Boreal forest", "moss", Spruce, 64, 12, 36, 0),
        habitat("Snow cedars", "snow", Cedar, 48, 14, 37, 0),
    ],
    [
        habitat("Open pines", "bracken", Fir, 27, 7, 35, 0),
        habitat("Aspen woods", "grass", Aspen, 43, 9, 33, 2),
        habitat("Autumn forest", "bracken", Oak, 61, 6, 33, 0),
        habitat("Silver birch forest", "grass", Aspen, 54, 8, 38, 3),
        habitat("Old growth firs", "moss", Fir, 71, 14, 37, 5),
    ],
    [
        habitat("Juniper hills", "bracken", Cypress, 21, 5, 36, 0),
        habitat("Oak savanna", "bracken", Oak, 24, 5, 35, 0),
        habitat("Oak forest", "grass", Oak, 53, 6, 6, 0),
        habitat("Mixed forest", "moss", Cedar, 55, 8, 6, 4),
        habitat("Temperate rainforest", "moss", Cedar, 73, 15, 36, 5),
    ],
    [
        habitat("Dry oak woods", "bracken", Oak, 28, 5, 33, 0),
        habitat("Chestnut forest", "bracken", Oak, 41, 7, 35, 2),
        habitat("Flowering woodland", "grass", Aspen, 37, 6, 38, 1),
        habitat("Beech forest", "grass", Oak, 62, 9, 6, 3),
        habitat("Laurel forest", "moss", Willow, 61, 8, 34, 5),
    ],
    [
        habitat("Desert scrub", "sand", Scrub, 11, 3, 35, 0),
        habitat("Acacia woodland", "bracken", Acacia, 27, 6, 35, 0),
        habitat("Dry tropical forest", "grass", Acacia, 37, 7, 6, 2),
        habitat("Jungle", "moss", Kapok, 71, 12, 34, 5),
        habitat("Cloud forest", "moss", Cedar, 80, 14, 34, 1),
    ],
    [
        habitat("Sandstone hills", "sand", Scrub, 4, 4, 35, 0),
        habitat("Date palm grove", "sand", Palm, 19, 8, 35, 0),
        habitat("Palm forest", "grass", Palm, 49, 11, 34, 5),
        habitat("Monsoon forest", "bracken", Kapok, 56, 10, 34, 6),
        habitat("Lowland rainforest", "moss", Kapok, 88, 16, 34, 5),
    ],
];
impl Region {
    pub(super) fn canopy(self, h: u32) -> (i32, [i32; 7]) {
        let tree = match (self.tree, (h >> 16) & 7) {
            (Cedar, 0..=1) => Fir,
            (Oak, 0) => Aspen,
            (Kapok, 0..=1) => Palm,
            (Spruce, 0) => Fir,
            (Willow, 0) => Cypress,
            (Fir, 0) => Spruce,
            (Aspen, 0) => Oak,
            _ => self.tree,
        };
        let layers = match tree {
            Fir => [6, 3, 5, 2, 3, 1, 0],
            Spruce => [9, 5, 6, 4, 2, 1, 0],
            Oak => [-1, 4, 9, 10, 6, 4, 1],
            Aspen => [-1, 2, 5, 5, 4, 2, 1],
            Willow => [8, 9, 10, 9, 6, 2, -1],
            Cypress => [4, 4, 4, 2, 1, 1, 0],
            Kapok => [-1, 5, 10, 10, 9, 8, 3],
            Acacia => [-1, -1, -1, 8, 10, 5, -1],
            Cedar => [8, 5, 9, 6, 5, 4, 1],
            Scrub => [-1, -1, 2, 4, 2, -1, -1],
            Palm => [-1, -1, 9, 5, 2, 1, -1],
            Bare => [-1; 7],
        };
        let spread = if self.height >= 10 {
            7
        } else if self.height <= 4 {
            2
        } else {
            4
        };
        (self.height as i32 + ((h >> 8) % spread) as i32, layers)
    }
}
#[derive(Clone, Copy, Default)]
pub(super) struct Climate {
    warmth: f32,
    rain: f32,
    cover: f32,
    shelter: f32,
}
impl Climate {
    fn sample(seed: u32, x: f32, z: f32, foothills: bool) -> Self {
        let n = |k, d| field(seed ^ k, x, z, d);
        if foothills {
            // Temperature changes across a continent, moisture across a drainage basin.
            let u = x + n(310, 380.) * 112. + n(311, 98.) * 29.;
            let v = z + n(312, 350.) * 116. + n(313, 111.) * 28.;
            let broad = |k, d| field(seed ^ k, u, v, d);
            // Offset the local climate without flattening whole bands around spawn.
            let influence = 1. / (1. + (u * u + v * v) / 1_450_000.);
            let regional = |k, d| broad(k, d) - influence * field(seed ^ k, 0., 0., d);
            let woods = broad(157, 456.) * 0.65
                + n(557, 153.) * 0.57
                + n(37, 58.) * 0.33
                + n(633, 24.) * 0.14;
            let shelter = n(116, 132.) * 0.76 + n(97, 46.) * 0.37;
            return Self {
                warmth: regional(4031, 1450.) * 0.88
                    + 0.22 * regional(723, 460.)
                    + n(47, 167.) * 0.074,
                rain: regional(91, 990.) * 0.87 + 0.34 * regional(58, 351.) + 0.135 * shelter,
                cover: woods + 0.16 * influence,
                shelter,
            };
        }
        let local = ramp(168., 355., x.abs().max((z + 92.).abs()));
        Self {
            warmth: local * (n(4031, 493.) + 0.38 * n(723, 161.) + 0.12 * n(817, 47.)),
            rain: local * (n(91, 363.) + 0.41 * n(58, 125.) + 0.14 * n(727, 45.)),
            shelter: 0.,
            cover: n(157, 284.) * 0.74 + n(557, 86.) * 0.65 + n(37, 29.) * 0.39,
        }
    }
    fn lerp(self, b: Self, t: f32) -> Self {
        Self {
            warmth: blend(self.warmth, b.warmth, t),
            rain: blend(self.rain, b.rain, t),
            cover: blend(self.cover, b.cover, t),
            shelter: blend(self.shelter, b.shelter, t),
        }
    }
    fn arid(self) -> f32 {
        self.warmth * 0.74 - self.rain
    }
    pub(super) fn landform(self, s: u32, x: f32, z: f32, plain: f32, mass: f32) -> f32 {
        let desert = ramp(0.46, 0.92, self.arid()) * ramp(-0.1, 0.24, self.warmth);
        if desert > 0. {
            let curl = field(s ^ 1772, x, z, 76.) * 19. + field(s ^ 762, x, z, 27.) * 3.;
            let dune = 1. - field(s ^ 396, x + curl, z * 0.36, 32.).abs();
            return plain + desert * (dune * dune * 9. - 2.);
        }
        let wet = ramp(0.32, 0.68, self.rain)
            * (1. - ramp(0.06, 0.38, mass))
            * (1. - ramp(49., 60., plain));
        if wet == 0. {
            return plain;
        }
        let pools = field(s ^ 773, x, z, 39.) * 2.7 + field(s ^ 792, x, z, 12.) * 1.4;
        blend(plain, 40.4 + pools, wet)
    }
    pub(super) fn region(self, h: i32, foothills: bool) -> Region {
        let t = self.warmth;
        let r = self.rain;
        if h < 33 {
            return habitat("Ocean", "sand", Bare, 0, 0, 6, 0);
        }
        if foothills {
            let altitude = self.altitude(h);
            if altitude >= 251. {
                return habitat("Snow peaks", "snow", Bare, 0, 0, 6, 0);
            }
            if altitude >= 210. {
                return BARE;
            }
            if altitude >= 151. {
                return if self.shelter + r * 0.45 < -0.38 {
                    habitat("Scree slopes", "bracken", Scrub, 3, 3, 35, 0)
                } else {
                    habitat("Alpine meadow", "grass", Fir, 7, 5, 37, 4)
                };
            }
            if altitude >= 98. && h >= 74 {
                return if t + self.shelter * 0.35 < 0.09 {
                    habitat("Fir highlands", "moss", Fir, 46, 8, 37, 0)
                } else {
                    habitat("Montane woodland", "grass", Cedar, 37, 8, 36, 2)
                };
            }
        } else {
            if h > 243 {
                return habitat("Snow peaks", "snow", Bare, 0, 0, 6, 0);
            }
            if h > 102 {
                return BARE;
            }
            if h > 82 {
                return if r > 0. {
                    habitat("Alpine meadow", "grass", Fir, 6, 5, 37, 4)
                } else {
                    habitat("Scree slopes", "granite", Scrub, 3, 3, 35, 0)
                };
            }
            if h > 70 {
                return if t < 0.1 {
                    habitat("Fir highlands", "moss", Fir, 43, 8, 37, 0)
                } else {
                    habitat("Montane woodland", "grass", Cedar, 28, 8, 36, 2)
                };
            }
        }
        if r > 0.35 && h <= 45 {
            return if t < -0.45 {
                habitat("Peat bog", "bracken", Scrub, 9, 3, 37, 5)
            } else if t < -0.12 {
                habitat("Alder swamp", "moss", Aspen, 31, 7, 35, 5)
            } else if t < 0.08 {
                habitat("Swamp", "moss", Willow, 27, 6, 35, 5)
            } else if t < 0.42 {
                habitat("Cypress wetlands", "moss", Cypress, 44, 11, 36, 5)
            } else {
                habitat("Mangrove swamp", "moss", Willow, 49, 6, 34, 5)
            };
        }
        if h < 40 {
            return habitat("River", "sand", Bare, 0, 0, 6, 0);
        }
        if h <= 41 && r < 0.09 {
            return habitat("Sandy shore", "sand", Bare, 0, 0, 6, 0);
        }
        if h <= 41 {
            return habitat("Reed beds", "moss", Willow, 8, 5, 35, 5);
        }
        let row = [-0.53, -0.21, 0.09, 0.31, 0.59].partition_point(|&v| t > v);
        let col = [-0.45, -0.15, 0.14, 0.46].partition_point(|&v| r > v);
        let cover = if foothills {
            self.cover + self.shelter * 0.18
        } else {
            self.cover
        };
        if cover + r * 0.28 > 0.01 {
            WOODS[row][col]
        } else {
            OPEN[row][col]
        }
    }
    fn altitude(self, h: i32) -> f32 {
        h as f32 - 26. * self.warmth - 18. * self.shelter
    }
    pub(super) fn exposure(self, h: i32, cliff: bool, fold: f32, grit: f32) -> (bool, bool) {
        let altitude = self.altitude(h) + 21. * fold + 10. * grit;
        let snow = altitude > 238. && (!cliff || altitude > 304.);
        (
            altitude > 231. || (altitude > 178. && fold + 0.32 * grit > 0.54),
            snow,
        )
    }
    pub(super) fn soil(self, region: Region, h: i32, fold: f32, grit: f32) -> &'static str {
        // Only leave continuous lowland snow in the coldest parts of the basin.
        let frost = self.warmth + 0.11 * fold + 0.07 * grit;
        let moisture = self.rain + 0.11 * grit + 0.16 * fold;
        match region.soil {
            "snow" if h < 150 && frost > -0.65 => "moss",
            "granite" if h > 140 => "bracken",
            "granite" if fold + grit * 0.4 < 0.50 => "bracken",
            "sand" if moisture > -0.30 || self.warmth + fold * 0.08 < 0.36 => "bracken",
            "moss" if moisture < 0.04 => "grass",
            "grass" if moisture > 0.35 => "moss",
            "bracken" if moisture > 0.04 && h < 145 => "grass",
            _ => region.soil,
        }
    }
    pub(super) fn stand(mut self, h: i32, hash: u32, foothills: bool) -> Region {
        // Trees mix across ecotones over several dozen metres. Each crown keeps its root's tint.
        if foothills {
            let jitter = |shift: u32| ((hash >> shift) & 255) as f32 / 255. - 0.5;
            self.warmth += jitter(4) * 0.17;
            self.rain += jitter(12) * 0.16;
            self.cover += jitter(20) * 0.31;
        }
        let mut region = self.region(h, foothills);
        if foothills && region.tree != Bare && region.density > 18 {
            let mix = (hash >> 9) & 15;
            if mix < 3 && matches!(region.tree, Oak | Cedar | Fir | Aspen) {
                region.tree = if self.warmth < -0.04 {
                    Spruce
                } else if self.shelter > 0. {
                    Oak
                } else {
                    Aspen
                };
                region.leaf = match region.tree {
                    Spruce => 37,
                    Oak => 6,
                    _ => 35,
                };
                region.height = (region.height / 2 + 3).max(5);
            }
        }
        if foothills && hash.rotate_left(12).is_multiple_of(7) {
            region.leaf = match region.leaf {
                33 => 35,
                35 | 38 | 34 => 6,
                36 => 37,
                37 => 36,
                _ => 35,
            };
        }
        region
    }
    pub(super) fn density(self, region: Region, h: i32, foothills: bool) -> f32 {
        if foothills {
            let grove = ramp(
                -0.3,
                0.4,
                self.cover + self.rain * 0.28 + self.shelter * 0.28,
            );
            let limit = 1. - ramp(122., 168., self.altitude(h).max(h as f32 - 6.));
            return region.density as f32 * 0.01 * (0.55 + 0.61 * grove) * limit;
        }
        f32::from(region.density) * 0.01 * (0.62 + 0.53 * ramp(-0.41, 0.55, self.cover))
    }
}
// Cache lattice corners for the surface pass and for roots shared by nearby columns.
type Node = Option<(u32, i32, i32, bool, Climate)>;
thread_local! { static NODES: RefCell<[Node;256]>=const{RefCell::new([None;256])}; }
pub(super) fn climate(seed: u32, x: i32, z: i32, foothills: bool) -> Climate {
    let (i, j) = (x >> 4, z >> 4);
    let (u, v) = ((x & 15) as f32 / 16., (z & 15) as f32 / 16.);
    NODES.with_borrow_mut(|nodes| {
        let mut at = |i: i32, j: i32| {
            let slot = &mut nodes[((i & 15) + (j & 15) * 16) as usize];
            if let Some((s, a, b, mode, c)) = *slot
                && (s, a, b, mode) == (seed, i, j, foothills)
            {
                return c;
            }
            let c = Climate::sample(
                seed,
                (i * 16 - HOME) as f32,
                (j * 16 - HOME) as f32,
                foothills,
            );
            *slot = Some((seed, i, j, foothills, c));
            c
        };
        at(i, j)
            .lerp(at(i + 1, j), u)
            .lerp(at(i, j + 1).lerp(at(i + 1, j + 1), u), v)
    })
}
