//! Follows marks through the pictures of a clip and turns where they were into
//! what an example is about: how far something turned, or how far it went.
//!
//! It goes by what the pictures show and nothing else. Where a mark can't be
//! told from what is around it, it wasn't seen, and nobody makes a place up
//! for it. One camera that stands still sees no depth: that whatever moves
//! stays in one plane across its view is something the author says, and what
//! here can look for signs against.

use crate::example::{FORMAT, Follows, Made, Touches, Track, Unit};
use serde::{Deserialize, Serialize};

/// A spot in a picture, in its pixels, right and down from its top left.
pub type Spot = [f64; 2];

/// What a clip's author put down in it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Film {
    /// The clip, by what is in it. It lies under `footage/`, which no build
    /// takes and Git leaves alone.
    pub sha256: String,
    pub name: String,
    pub size: [u32; 2],
    pub pictures: u32,
    /// Pictures a second as the file has it, and in the world it was filmed
    /// in, if that is another number: 240 for a slow one played at 30.
    pub rate: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub real: Option<f64>,
    /// When each of them was taken, in seconds, if they aren't evenly apart.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<f64>,
    /// The pictures it is about: from where it is let go to where it ends.
    pub from: u32,
    pub to: u32,
    /// It is held still in the first of them, so it starts without speed, and
    /// when it is let go is told from how it goes then.
    pub held: bool,
    /// What it turns about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pivot: Option<Spot>,
    /// The mark that is followed, and a second one to measure a turn by where
    /// nobody can see what it turns about.
    pub mark: Mark,
    /// How many degrees it is turned when the mark is straight below the
    /// pivot. Most things hang straight, and that is 0.
    pub hangs: f64,
    /// Clockwise in the picture counts as turned further out.
    pub clockwise: bool,
    /// For something that goes along a line: which way is out, in degrees
    /// from the right, counted up.
    pub way: f64,
    /// The spot it stands at in the scene. None is where it ends.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stands: Option<Spot>,
    /// Two spots and how far they are apart in the world.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measure: Option<Measure>,
    /// Places where nothing is to be believed, like what hides the mark.
    pub masks: Vec<Mask>,
    /// The pictures it hits something in. None asks the track itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hits: Option<Vec<u32>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    /// Where it is in some pictures, put there by hand. The first is where it
    /// was picked, any other puts right what wandered off.
    pub fixes: Vec<(u32, Spot)>,
    /// Half as wide as what is looked for, in pixels.
    pub half: u32,
}

impl Default for Mark {
    fn default() -> Self {
        Self {
            fixes: vec![],
            half: 12,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Measure {
    pub a: Spot,
    pub b: Spot,
    /// Metres, or pixels of the scene in 2D.
    pub far: f64,
}

/// A box in the picture, for some of them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mask {
    pub from: u32,
    pub to: u32,
    pub low: Spot,
    pub high: Spot,
}

impl Mask {
    /// Whether it covers a place, or comes so close to it.
    fn hides(&self, picture: u32, at: Spot, by: f64) -> bool {
        (self.from..=self.to).contains(&picture)
            && (0..2).all(|n| at[n] >= self.low[n] - by && at[n] <= self.high[n] + by)
    }
}

/// A picture as shades of grey.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Gray {
    pub wide: usize,
    pub high: usize,
    pub shades: Vec<u8>,
}

impl Gray {
    /// The shade between pixels. None outside.
    fn at(&self, x: f64, y: f64) -> Option<f64> {
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let (col, row) = (x as usize, y as usize);
        if col + 1 >= self.wide || row + 1 >= self.high {
            return None;
        }
        let (fx, fy) = (x - col as f64, y - row as f64);
        let n = row * self.wide + col;
        let get = |n: usize| f64::from(self.shades[n]);
        let top = get(n) * (1.0 - fx) + get(n + 1) * fx;
        let low = get(n + self.wide) * (1.0 - fx) + get(n + self.wide + 1) * fx;
        Some(top * (1.0 - fy) + low * fy)
    }

    /// How much there is to hold on to at a pixel: how much it changes both
    /// across and down.
    fn corner(&self, x: usize, y: usize) -> f64 {
        let (mut a, mut b, mut c) = (0.0, 0.0, 0.0);
        for row in y - 3..=y + 3 {
            for col in x - 3..=x + 3 {
                let n = row * self.wide + col;
                let get = |n: usize| f64::from(self.shades[n]);
                let dx = get(n + 1) - get(n - 1);
                let dy = get(n + self.wide) - get(n - self.wide);
                a += dx * dx;
                b += dx * dy;
                c += dy * dy;
            }
        }
        f64::midpoint(a, c) - (((a - c) / 2.0).powi(2) + b * b).sqrt()
    }
}

/// What a mark looks like: the shades in a round patch about it.
struct Patch {
    spots: Vec<(f64, f64, f64)>,
    /// How much they differ among themselves.
    spread: f64,
}

/// Less than this and a patch is as plain as a wall.
const PLAIN: f64 = 3.0;
/// How alike a place has to look to be the mark: 1 is the same.
const ALIKE: f64 = 0.72;
/// Below this it may be something beside the mark, and more is looked at.
const SURE: f64 = 0.9;
/// And after it was out of sight, when it could be anywhere.
const AGAIN: f64 = 0.86;
/// How far off two ways of following it may be in pixels where both hold.
const AGREE: f64 = 3.0;

impl Patch {
    fn take(from: &Gray, at: Spot, half: u32) -> Option<Self> {
        let half = f64::from(half.clamp(4, 80));
        // A large one is looked at every few pixels.
        let step = (half / 12.0).max(1.0);
        let count = (half / step) as i32;
        let mut spots = Vec::new();
        for row in -count..=count {
            for col in -count..=count {
                let (x, y) = (f64::from(col) * step, f64::from(row) * step);
                if x * x + y * y <= half * half {
                    spots.push((x, y, from.at(at[0] + x, at[1] + y)?));
                }
            }
        }
        let mean = spots.iter().map(|s| s.2).sum::<f64>() / spots.len() as f64;
        spots.iter_mut().for_each(|s| s.2 -= mean);
        let spread = spots.iter().map(|s| s.2 * s.2).sum::<f64>().sqrt();
        Some(Self { spots, spread })
    }

    fn plain(&self) -> bool {
        self.spread / (self.spots.len() as f64).sqrt() < PLAIN
    }

    /// How alike a place looks, turned so far: 1 is the same but for how
    /// bright it is. None where it reaches out of the picture.
    fn like(&self, to: &Gray, at: Spot, turn: f64, every: usize) -> Option<f64> {
        let (sin, cos) = turn.sin_cos();
        let (mut sum, mut square, mut both, mut own, mut count) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for (x, y, shade) in self.spots.iter().step_by(every) {
            let there = to.at(at[0] + cos * x - sin * y, at[1] + sin * x + cos * y)?;
            sum += there;
            square += there * there;
            both += there * shade;
            own += shade * shade;
            count += 1.0;
        }
        let spread = (square - sum * sum / count).max(0.0).sqrt();
        (spread > 1e-6 && own > 0.0).then(|| both / (spread * own.sqrt()))
    }

    /// Looks for it around a place: first roughly all over, then finer, and
    /// last between the pixels.
    fn find(&self, to: &Gray, near: Spot, reach: f64, turn: f64) -> Option<(Spot, f64)> {
        let every = (self.spots.len() / 90).max(1);
        let coarse = (reach / 12.0).clamp(1.0, 3.0);
        let count = (reach / coarse).ceil() as i32;
        let mut best = Vec::new();
        for row in -count..=count {
            for col in -count..=count {
                let at = [
                    near[0] + f64::from(col) * coarse,
                    near[1] + f64::from(row) * coarse,
                ];
                if let Some(like) = self.like(to, at, turn, every) {
                    best.push((like, at));
                }
            }
        }
        best.sort_by(|a, b| b.0.total_cmp(&a.0));
        best.truncate(6);
        let mut out = None::<(Spot, f64)>;
        for (_, from) in best {
            let (mut at, mut like) = (from, self.like(to, from, turn, 1)?);
            let mut step = 1.0;
            while step > 0.03 {
                let mut moved = false;
                for by in [[step, 0.0], [-step, 0.0], [0.0, step], [0.0, -step]] {
                    let next = [at[0] + by[0], at[1] + by[1]];
                    if let Some(own) = self.like(to, next, turn, 1)
                        && own > like
                    {
                        (at, like, moved) = (next, own, true);
                    }
                }
                if !moved {
                    step /= 2.0;
                }
            }
            if out.is_none_or(|o| like > o.1) {
                out = Some((at, like));
            }
        }
        out
    }
}

/// Where a mark was in one picture.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub picture: u32,
    pub at: Spot,
    /// How alike it looked, up to 1.
    pub like: f64,
}

/// What came of following a clip.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    /// Where the mark was, in the pictures it was seen in.
    pub places: Vec<Place>,
    /// The pictures it wasn't seen in, and why.
    pub lost: Vec<(u32, String)>,
    /// How far the camera itself moved, in pixels at most.
    pub shake: f64,
    /// How many spots of the background say so.
    pub still: usize,
    /// What to know before anything is made of it.
    pub signs: Vec<Sign>,
}

/// Something about a clip that its author should know.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sign {
    /// Nothing may be worked out from it until this is put right.
    pub stops: bool,
    pub says: String,
}

/// Pictures of a clip, one by one.
pub trait Reel {
    fn picture(&mut self, n: u32) -> Result<Gray, String>;
}

/// The camera may seem to move by so many pixels for how a clip is packed.
const SHAKE: f64 = 1.0;

impl Film {
    /// Seconds from one picture to the next in the world it was filmed in.
    pub fn beat(&self) -> Option<f64> {
        let rate = self.real.unwrap_or(self.rate);
        (rate.is_finite() && rate > 0.0).then(|| 1.0 / rate)
    }

    /// The instant of a track a picture falls on: its place in line, or the
    /// thousandth of a second where they aren't evenly apart.
    fn instant(&self, picture: u32) -> u32 {
        let of = |n: u32| self.times.get(n as usize).copied().unwrap_or_default();
        if self.times.is_empty() {
            picture.saturating_sub(self.from)
        } else {
            let slow = self.real.map_or(1.0, |real| self.rate / real);
            ((of(picture) - of(self.from)) * slow * 1000.0).round() as u32
        }
    }

    fn hidden(&self, picture: u32, at: Spot) -> bool {
        // With a good part of it covered, the rest is easily mistaken.
        let by = 0.7 * f64::from(self.mark.half);
        self.masks.iter().any(|m| m.hides(picture, at, by))
    }

    /// How far a place is turned about the pivot, in radians counted up from
    /// straight below it, the way that counts as out.
    fn turn(&self, at: Spot) -> Option<f64> {
        let pivot = self.pivot?;
        let (right, down) = (at[0] - pivot[0], at[1] - pivot[1]);
        let turned = right.atan2(down);
        Some(if self.clockwise { -turned } else { turned })
    }

    pub fn check(&self, follows: Follows) -> Result<(), String> {
        if self.pictures < 5 || self.to <= self.from + 4 || self.to >= self.pictures {
            return Err("Pick a stretch of at least five pictures of the clip".into());
        }
        if self.mark.fixes.is_empty() {
            return Err("Nothing is marked yet: click something on the prop that is easy to tell from what is around it".into());
        }
        if follows == Follows::Turn && self.pivot.is_none() {
            return Err("Mark what it turns about first: pick Pivot and click it".into());
        }
        if self.beat().is_none() {
            return Err(
                "Nobody knows how many pictures a second it has: say so under Pictures a second"
                    .into(),
            );
        }
        Ok(())
    }

    /// Follows the mark from picture to picture, from everywhere it was put by
    /// hand, and watches whether the camera stands still.
    pub fn follow(
        &self,
        follows: Follows,
        reel: &mut dyn Reel,
        say: &mut dyn FnMut(u32, u32) -> bool,
    ) -> Result<Seen, String> {
        self.check(follows)?;
        let mut all = Vec::new();
        let count = self.to - self.from + 1;
        for n in self.from..=self.to {
            if !say(n - self.from, count * 2) {
                return Err("Stopped".into());
            }
            all.push(reel.picture(n)?);
        }
        let mut fixes: Vec<(u32, Spot)> = self
            .mark
            .fixes
            .iter()
            .copied()
            .filter(|(n, _)| (self.from..=self.to).contains(n))
            .collect();
        fixes.sort_by_key(|f| f.0);
        fixes.dedup_by_key(|f| f.0);
        if fixes.is_empty() {
            return Err(
                "The mark was put in a picture outside of the stretch: mark it again inside".into(),
            );
        }
        let patches: Vec<Patch> = fixes
            .iter()
            .map(|(n, at)| {
                Patch::take(&all[(n - self.from) as usize], *at, self.mark.half)
                    .ok_or("The mark is too close to the edge of the picture: pick another, or a smaller one")
            })
            .collect::<Result<_, _>>()?;
        if patches.iter().any(Patch::plain) {
            return Err(
                "There is nothing to hold on to where the mark is: pick a spot with an edge or a pattern"
                    .into(),
            );
        }
        let mut seen = Seen::default();
        // From each place it was put by hand, on to the next and back to the
        // one before.
        let last = fixes.len() - 1;
        let mut ways: Vec<Vec<Result<Place, String>>> = Vec::new();
        for (n, (at, _)) in fixes.iter().enumerate() {
            let begin = if n == 0 { self.from } else { fixes[n - 1].0 };
            let end = if n == last { self.to } else { fixes[n + 1].0 };
            let mut own = self.trail(follows, &all, &patches[n], fixes[n], *at..=end);
            let back = self.trail(follows, &all, &patches[n], fixes[n], begin..=*at);
            own.extend(back.into_iter().skip(1));
            ways.push(own);
        }
        for n in self.from..=self.to {
            if !say(count + n - self.from, count * 2) {
                return Err("Stopped".into());
            }
            let after = fixes.partition_point(|f| f.0 < n);
            if let Some((_, at)) = fixes.get(after).filter(|f| f.0 == n) {
                seen.places.push(Place {
                    picture: n,
                    at: *at,
                    like: 1.0,
                });
                continue;
            }
            let of = |way: Option<usize>| {
                let own = ways.get(way?)?;
                own.iter().find(|p| match p {
                    Ok(p) => p.picture == n,
                    Err(_) => false,
                })
            };
            let why = |way: Option<usize>| {
                let own = ways.get(way?)?;
                own.iter().find_map(|p| p.as_ref().err().cloned())
            };
            let (a, b) = (after.checked_sub(1), (after <= last).then_some(after));
            let place = match (of(a), of(b)) {
                (Some(Ok(one)), Some(Ok(other))) => {
                    let off = (one.at[0] - other.at[0]).hypot(one.at[1] - other.at[1]);
                    if off > AGREE {
                        Err("Followed from both sides it comes out in two places: put it right by hand in between".to_string())
                    } else {
                        // Closer to the one that was put closer by.
                        let (from, to) = (fixes[after - 1].0, fixes[after].0);
                        let part = f64::from(n - from) / f64::from(to - from);
                        let mid = |k: usize| one.at[k] + (other.at[k] - one.at[k]) * part;
                        Ok(Place {
                            picture: n,
                            at: [mid(0), mid(1)],
                            like: one.like.min(other.like),
                        })
                    }
                }
                (Some(Ok(one)), _) | (_, Some(Ok(one))) => Ok(*one),
                _ => Err(why(a)
                    .or_else(|| why(b))
                    .unwrap_or_else(|| "It is hidden".into())),
            };
            match place {
                Ok(place) => seen.places.push(place),
                Err(why) => seen.lost.push((n, why)),
            }
        }
        (seen.shake, seen.still) = self.shake(&all, &seen.places);
        self.signs(follows, &mut seen);
        Ok(seen)
    }

    /// Follows a patch one way from where it was put. What it gives begins
    /// with that picture, whichever way it goes.
    fn trail(
        &self,
        follows: Follows,
        all: &[Gray],
        patch: &Patch,
        (from, at): (u32, Spot),
        over: std::ops::RangeInclusive<u32>,
    ) -> Vec<Result<Place, String>> {
        let forward = from == *over.start();
        let goes: Vec<u32> = if forward {
            over.collect()
        } else {
            over.rev().collect()
        };
        let half = f64::from(self.mark.half);
        let angle = |at: Spot| match follows {
            // What is fixed to something that turns is turned with it.
            Follows::Turn => self
                .turn(at)
                .map_or(0.0, |t| if self.clockwise { t } else { -t }),
            _ => 0.0,
        };
        let first = angle(at);
        let (mut was, mut by, mut gone) = (at, [0.0; 2], 0.0);
        let mut out = vec![Ok(Place {
            picture: from,
            at,
            like: 1.0,
        })];
        for n in goes.into_iter().skip(1) {
            let picture = &all[(n - self.from) as usize];
            gone += 1.0;
            let guess = [was[0] + by[0] * gone, was[1] + by[1] * gone];
            // The longer it is out of sight, the wider it is looked for.
            let reach = (half * 0.8 + by[0].hypot(by[1]) * 0.7 + 3.0) * f64::min(gone, 4.0);
            let look = |guess: Spot| {
                let (at, _) = patch.find(picture, guess, reach, angle(guess) - first)?;
                // Once more with the turn it really has there.
                patch.find(picture, at, 2.0, angle(at) - first)
            };
            let mut found = look(guess);
            if found.is_none_or(|f| f.1 < SURE) {
                // Something that hit a stop is where it was, or on its way back.
                let back = [was[0] - by[0] * 0.7 * gone, was[1] - by[1] * 0.7 * gone];
                let all = [found, look(was), look(back)];
                found = all.into_iter().flatten().max_by(|a, b| a.1.total_cmp(&b.1));
            }
            // One that was out of sight comes back as far from the pivot as
            // it went.
            let far = |at: Spot| {
                let pivot = self.pivot.filter(|_| follows == Follows::Turn);
                pivot.map_or(0.0, |p| (at[0] - p[0]).hypot(at[1] - p[1]))
            };
            let strays = |now: Spot| (far(now) - far(at)).abs() > (0.05 * far(at)).max(3.0);
            let why = match found {
                Some((now, _)) if gone > 2.0 && strays(now) => {
                    "Nothing there looks enough like the mark".into()
                }
                Some((at, _)) if self.hidden(n, at) || self.hidden(n, guess) => {
                    "It is hidden there, as its author said".to_string()
                }
                Some((at, like)) if like >= if gone > 2.0 { AGAIN } else { ALIKE } => {
                    by = [(at[0] - was[0]) / gone, (at[1] - was[1]) / gone];
                    (was, gone) = (at, 0.0);
                    out.push(Ok(Place {
                        picture: n,
                        at,
                        like,
                    }));
                    continue;
                }
                Some(_) => "Nothing there looks enough like the mark".into(),
                None => "It went out of the picture".into(),
            };
            out.push(Err(why));
            // By then it could be anywhere.
            if gone > 20.0 {
                break;
            }
        }
        out
    }

    /// How far spots of the background that don't belong to the prop wander,
    /// half of them or more alike.
    fn shake(&self, all: &[Gray], places: &[Place]) -> (f64, usize) {
        let Some(first) = all.first() else {
            return (0.0, 0);
        };
        let edge = 20;
        if first.wide < 4 * edge || first.high < 4 * edge {
            return (0.0, 0);
        }
        // What the mark went over, with room around it.
        let room = f64::from(self.mark.half) * 2.5;
        let beside = |at: Spot| {
            places
                .iter()
                .all(|p| (p.at[0] - at[0]).hypot(p.at[1] - at[1]) > room)
                && !self.masks.iter().any(|m| m.hides(m.from, at, 8.0))
        };
        let (cols, rows) = (8, 6);
        let mut spots = Vec::new();
        for row in 0..rows {
            for col in 0..cols {
                let (wide, high) = (
                    (first.wide - 2 * edge) / cols,
                    (first.high - 2 * edge) / rows,
                );
                let (x0, y0) = (edge + col * wide, edge + row * high);
                let mut best = None::<(f64, Spot)>;
                for y in (y0..y0 + high).step_by(4) {
                    for x in (x0..x0 + wide).step_by(4) {
                        let at = [x as f64, y as f64];
                        let much = first.corner(x, y);
                        if much > 4e3 && best.is_none_or(|b| much > b.0) && beside(at) {
                            best = Some((much, at));
                        }
                    }
                }
                spots.extend(best.map(|b| b.1));
            }
        }
        let patches: Vec<(Spot, Patch)> = spots
            .into_iter()
            .filter_map(|at| Some((at, Patch::take(first, at, 8)?)))
            .filter(|(_, p)| !p.plain())
            .collect();
        if patches.len() < 4 {
            return (0.0, patches.len());
        }
        let mut most = 0.0f64;
        let step = (all.len() / 12).max(1);
        for picture in all.iter().skip(1).step_by(step).chain(all.last()) {
            let mut moved: Vec<[f64; 2]> = patches
                .iter()
                .filter_map(|(at, patch)| {
                    let (to, like) = patch.find(picture, *at, 14.0, 0.0)?;
                    (like > ALIKE).then(|| [to[0] - at[0], to[1] - at[1]])
                })
                .collect();
            if moved.len() * 2 < patches.len() {
                // Most of what was there is gone: it looks elsewhere now.
                return (f64::MAX, patches.len());
            }
            let mut middle = |k: usize| {
                moved.sort_by(|a, b| a[k].total_cmp(&b[k]));
                moved[moved.len() / 2][k]
            };
            most = most.max(middle(0).hypot(middle(1)));
        }
        (most, patches.len())
    }

    fn signs(&self, follows: Follows, seen: &mut Seen) {
        let mut out = Vec::new();
        let mut sign = |stops, says: String| out.push(Sign { stops, says });
        if seen.still < 4 {
            sign(
                false,
                "There is too little in the background to tell whether the camera stands still: be sure that it does".into(),
            );
        } else if seen.shake > SHAKE * 2.0 {
            let far = if seen.shake > 1e6 {
                "out of sight".to_string()
            } else {
                format!("{:.1} pixels", seen.shake)
            };
            sign(
                true,
                format!(
                    "The camera moves, by {far}, and only one that stands still can be used: film it again from a stand, or pick a stretch where it doesn't"
                ),
            );
        } else if seen.shake > SHAKE {
            sign(
                false,
                format!("The camera moves a little, by {:.1} pixels", seen.shake),
            );
        }
        if follows != Follows::Turn && self.measure.is_none() {
            sign(
                true,
                "Nobody knows how large anything in it is: mark two spots and say how far they are apart".into(),
            );
        }
        sign(
            false,
            match follows {
                Follows::Turn => "One camera sees no depth. This takes it that the prop swings flat across its view, and can't tell if it doesn't",
                _ => "One camera sees no depth. This takes it that the prop stays as far away as what was measured, and can't tell if it doesn't",
            }
            .into(),
        );
        if let (Follows::Turn, Some(pivot)) = (follows, self.pivot) {
            let far: Vec<f64> = seen
                .places
                .iter()
                .map(|p| (p.at[0] - pivot[0]).hypot(p.at[1] - pivot[1]))
                .collect();
            let (lo, hi) = far
                .iter()
                .fold((f64::MAX, 0.0f64), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
            let middle = f64::midpoint(lo, hi);
            if !far.is_empty() && middle < 8.0 * f64::from(self.mark.half).min(8.0) / 2.0 {
                sign(
                    false,
                    "The mark is close to the pivot, so a small slip makes a large turn: pick one farther out".into(),
                );
            }
            if hi - lo > (0.05 * middle).max(3.0) {
                sign(
                    hi - lo > 0.15 * middle,
                    format!(
                        "The mark comes {:.0} percent nearer to the pivot and goes away again. Either the pivot is marked wrong, or it is filmed at a slant, or it swings toward the camera",
                        100.0 * (hi - lo) / middle
                    ),
                );
            }
        }
        let of = (self.to - self.from + 1) as usize;
        if seen.lost.len() * 2 > of {
            sign(
                true,
                format!(
                    "The mark was lost in {} of {of} pictures: put it right by hand where it is lost, or pick another",
                    seen.lost.len()
                ),
            );
        }
        seen.signs = out;
    }

    /// How far a pixel is off, in degrees or in the scene's own units.
    fn grain(&self, follows: Follows, seen: &Seen) -> Option<f64> {
        if follows == Follows::Turn {
            let pivot = self.pivot?;
            let far = seen
                .places
                .iter()
                .map(|p| (p.at[0] - pivot[0]).hypot(p.at[1] - pivot[1]));
            let far = far.sum::<f64>() / seen.places.len().max(1) as f64;
            return Some((1.0 / far.max(1.0)).to_degrees());
        }
        let m = self.measure?;
        let far = (m.a[0] - m.b[0]).hypot(m.a[1] - m.b[1]);
        (far > 1.0 && m.far > 0.0).then(|| m.far / far)
    }

    /// One place as a number of the example.
    pub fn value(&self, follows: Follows, at: Spot, stands: Spot, grain: f64) -> Option<f64> {
        Some(match follows {
            Follows::Turn => self.turn(at)?.to_degrees() + self.hangs,
            Follows::Height => (stands[1] - at[1]) * grain,
            Follows::Slide | Follows::Spring => {
                let way = self.way.to_radians();
                ((at[0] - stands[0]) * way.cos() - (at[1] - stands[1]) * way.sin()) * grain
            }
        })
    }

    /// Where a number of the example would be in the picture.
    pub fn back(&self, follows: Follows, v: f64, stands: Spot, far: f64, grain: f64) -> Spot {
        match follows {
            Follows::Turn => {
                let pivot = self.pivot.unwrap_or_default();
                let turn = (v - self.hangs).to_radians();
                let turn = if self.clockwise { -turn } else { turn };
                [pivot[0] + far * turn.sin(), pivot[1] + far * turn.cos()]
            }
            Follows::Height => [stands[0], stands[1] - v / grain],
            Follows::Slide | Follows::Spring => {
                let (sin, cos) = self.way.to_radians().sin_cos();
                [stands[0] + v / grain * cos, stands[1] - v / grain * sin]
            }
        }
    }

    /// Where the prop stands in its scene, in the picture.
    fn standing(&self, follows: Follows, seen: &Seen) -> Option<Spot> {
        if let Some(at) = self.stands {
            return Some(at);
        }
        let (first, last) = (seen.places.first()?.at, seen.places.last()?.at);
        Some(match follows {
            // Something that slides is pushed off from where it stands.
            Follows::Slide => first,
            _ => last,
        })
    }

    /// What it takes to draw numbers of the example over the clip: where it
    /// stands, how far the mark is from the pivot, and how large a pixel is.
    pub fn scale(&self, follows: Follows, seen: &Seen) -> Option<(Spot, f64, f64)> {
        let stands = self.standing(follows, seen)?;
        let far = self.pivot.map_or(0.0, |p| {
            let all = seen.places.iter();
            let all = all.map(|s| (s.at[0] - p[0]).hypot(s.at[1] - p[1]));
            all.sum::<f64>() / seen.places.len().max(1) as f64
        });
        Some((stands, far, self.grain(follows, seen)?))
    }

    /// The places of the mark as numbers of the example, by instant.
    fn samples(&self, follows: Follows, seen: &Seen) -> Option<Vec<(u32, f64)>> {
        let grain = self.grain(follows, seen)?;
        let stands = self.standing(follows, seen)?;
        let all = seen.places.iter().filter_map(|p| {
            let v = self.value(follows, p.at, stands, grain)?;
            Some((self.instant(p.picture), v))
        });
        Some(all.collect())
    }

    /// How long an instant of it is, in seconds.
    fn seconds(&self) -> Option<f64> {
        let beat = self.beat()?;
        Some(if self.times.is_empty() { beat } else { 0.001 })
    }

    /// Something that is held still is let go between two pictures, and the
    /// hundredths of a second it takes until somebody sees it move are degrees
    /// later on. Gives how long after the first picture that was, in seconds,
    /// and where it was held: whatever makes what follows the most like
    /// something that starts from rest.
    pub fn lead(&self, follows: Follows, seen: &Seen) -> Option<(f64, f64)> {
        let (all, seconds) = (self.samples(follows, seen)?, self.seconds()?);
        let grain = self.grain(follows, seen)?;
        let first = all.first().filter(|_| self.held)?.1;
        let (beat, off) = (self.beat()?, |v: f64| (v - first).abs());
        let time = |n: u32| f64::from(n) * seconds;
        // The first picture it has surely moved in, and what comes soon after.
        let far = all.iter().map(|s| off(s.1)).fold(0.0, f64::max);
        let moved = all
            .iter()
            .find(|s| off(s.1) > (4.0 * grain).min(far / 4.0))?;
        let (moved, hit) = (time(moved.0), self.hit_first(&all, grain, seconds, follows));
        let early: Vec<(f64, f64)> = all
            .iter()
            .map(|(n, v)| (time(*n), *v))
            .filter(|(t, _)| *t < (moved + 0.2).max(moved + 4.5 * beat) && *t < hit - beat / 2.0)
            .collect();
        let miss = |lead: f64| {
            let rows: Vec<Vec<f64>> = early
                .iter()
                .map(|(t, v)| {
                    let gone = (t - lead).max(0.0).powi(2);
                    vec![1.0, gone, gone * gone * 10.0, *v]
                })
                .collect();
            let fit = crate::direct::least(&rows)?;
            let sum: f64 = rows
                .iter()
                .map(|r| (fit[0] + fit[1] * r[1] + fit[2] * r[2] - r[3]).powi(2))
                .sum();
            Some((sum, lead, fit[0]))
        };
        // No row may be all there is to one of the three.
        if early.len() < 6 {
            return None;
        }
        let steps = ((moved / beat) * 20.0).ceil() as u32;
        (0..=steps)
            .filter_map(|n| miss(f64::from(n) * beat / 20.0))
            .filter(|m| m.0.is_finite())
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, lead, at)| (lead, at))
    }

    /// When it hits something for the first time, in seconds.
    fn hit_first(&self, all: &[(u32, f64)], grain: f64, seconds: f64, follows: Follows) -> f64 {
        let first = match &self.hits {
            Some(own) => own.iter().map(|n| self.instant(*n)).min(),
            None => hits(all, grain, seconds, follows).0.first().copied(),
        };
        first.map_or(f64::MAX, |n| f64::from(n) * seconds)
    }

    /// Makes a track of it, if nothing stands against that.
    pub fn track(&self, follows: Follows, seen: &Seen, marks: &str) -> Result<Track, String> {
        if let Some(sign) = seen.signs.iter().find(|s| s.stops) {
            return Err(sign.says.clone());
        }
        let beat = self.beat().ok_or("Nobody knows its pictures a second")?;
        let seconds = self.seconds().unwrap_or(beat);
        let grain = self
            .grain(follows, seen)
            .ok_or("Nobody knows how large anything in it is")?;
        let mut samples = self
            .samples(follows, seen)
            .ok_or("The mark wasn't seen at all")?;
        let wide = (beat / seconds).round().max(1.0) as u32;
        let mut last = self.instant(self.to);
        let mut missed = gaps(&samples, last, wide * 3 / 2);
        let end: Vec<f64> = samples
            .iter()
            .rev()
            .take_while(|s| f64::from(last - s.0) * seconds < 0.25)
            .map(|s| s.1)
            .collect();
        let (lo, hi) = end
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        let near = crate::hold::usual_near(follows, false).max(3.0 * grain);
        let mut faint = 0.0;
        let mut at = match (&self.hits, follows) {
            (_, Follows::Slide) => vec![],
            (Some(hits), _) => hits
                .iter()
                .filter(|n| (self.from..=self.to).contains(n))
                .map(|n| self.instant(*n))
                .collect(),
            (None, _) => {
                let (at, least) = hits(&samples, grain, seconds, follows);
                faint = least;
                at
            }
        };
        let (mut rate, mut late) = (1.0 / seconds, f64::from(wide));
        if let Some((lead, held)) = self.lead(follows, seen) {
            // From here on it counts in thousandths from when it was let go.
            let to = |n: u32| ((f64::from(n) * seconds - lead) * 1000.0).round().max(0.0) as u32;
            samples.retain(|s| f64::from(s.0) * seconds > lead + 5e-4);
            samples.iter_mut().for_each(|s| s.0 = to(s.0));
            samples.insert(0, (0, held));
            at.iter_mut().for_each(|n| *n = to(*n));
            missed.iter_mut().flatten().for_each(|n| *n = to(*n));
            missed.retain(|m| m[1] > m[0]);
            (last, rate, late) = (to(last), 1000.0, (beat * 1000.0).ceil());
        }
        let heard = follows != Follows::Slide && (self.hits.is_some() || !at.is_empty());
        let track = Track {
            version: FORMAT,
            follows,
            rate: Some(rate),
            unit: if follows == Follows::Turn {
                Unit::Degree
            } else {
                Unit::Metre
            },
            // A mark is found to a part of a pixel, and a packed clip isn't
            // true to more than that.
            fuzz: grain * 0.35,
            samples,
            last,
            capped: hi - lo > near / 2.0,
            touches: if heard {
                Touches::Yes { at, missed }
            } else {
                Touches::No
            },
            late,
            faint,
            made: Made::Filmed {
                film: self.sha256.clone(),
                marks: marks.into(),
            },
            ..Track::default()
        };
        track.check()?;
        Ok(track)
    }

    /// Where it is let go and how fast, from the first of what was seen: a
    /// curve through that, or standing still if it was held.
    pub fn start(&self, track: &Track) -> Option<crate::example::Start> {
        let rate = track.rate?;
        let first = track.samples.first()?;
        let round = |v: f64| (v * 1e4).round() / 1e4;
        if self.held && first.0 == 0 {
            return Some(crate::example::Start {
                at: Some(round(first.1)),
                speed: 0.0,
            });
        }
        // Up to a seventh of a second of it, and before it hits anything.
        let hit = match &track.touches {
            Touches::Yes { at, .. } => at.first().copied().unwrap_or(u32::MAX),
            Touches::No => u32::MAX,
        };
        let rows: Vec<Vec<f64>> = track
            .samples
            .iter()
            .filter(|(n, _)| f64::from(*n) / rate < 0.15f64.max(4.5 / rate) && *n < hit)
            .map(|(n, v)| {
                let t = f64::from(*n) / rate;
                if self.held {
                    vec![1.0, t * t, *v]
                } else {
                    vec![1.0, t, t * t, *v]
                }
            })
            .collect();
        let fit = crate::direct::least(&rows).filter(|_| rows.len() > 4);
        let Some(fit) = fit else {
            return Some(crate::example::Start {
                at: Some(round(first.1)),
                speed: 0.0,
            });
        };
        Some(crate::example::Start {
            at: Some(round(fit[0])),
            speed: if self.held { 0.0 } else { round(fit[1]) },
        })
    }
}

/// The stretches between two that were seen with something missing.
fn gaps(samples: &[(u32, f64)], last: u32, wide: u32) -> Vec<[u32; 2]> {
    let mut out: Vec<[u32; 2]> = samples
        .windows(2)
        .filter(|w| w[1].0 > w[0].0 + wide)
        .map(|w| [w[0].0 + 1, w[1].0 - 1])
        .collect();
    if let Some((first, _)) = samples.first().filter(|s| s.0 > 0) {
        out.insert(0, [0, first - 1]);
    }
    if let Some((end, _)) = samples.last().filter(|s| s.0 + wide < last) {
        out.push([end + 1, last]);
    }
    out
}

/// Where it turns back more sharply than anything left to itself does: the
/// speed jumps between two pictures, and not by the little it changes in all
/// the others.
/// Gives those, and the least jump that would have been one.
fn hits(samples: &[(u32, f64)], grain: f64, seconds: f64, follows: Follows) -> (Vec<u32>, f64) {
    let speed = |a: usize, b: usize| {
        (samples[b].1 - samples[a].1) / (f64::from(samples[b].0 - samples[a].0) * seconds)
    };
    if samples.len() < 7 {
        return (vec![], 0.0);
    }
    // How much its speed changes from one stretch to the next.
    let jumps: Vec<f64> = (2..samples.len() - 2)
        .map(|n| speed(n, n + 2) - speed(n - 2, n))
        .collect();
    let mut usual: Vec<f64> = jumps.iter().map(|j| j.abs()).collect();
    usual.sort_by(f64::total_cmp);
    let usual = usual[usual.len() * 6 / 10];
    let beat = seconds * f64::from(samples[1].0 - samples[0].0);
    let least = (3.0 * usual).max(3.0 * grain / beat);
    let mut out = Vec::new();
    let mut n = 0;
    while n < jumps.len() {
        if jumps[n].abs() <= least {
            n += 1;
            continue;
        }
        // The sharpest of the ones around it.
        let end = (n + 4).min(jumps.len());
        let sharp = (n..end).max_by(|a, b| jumps[*a].abs().total_cmp(&jumps[*b].abs()));
        let sharp = sharp.unwrap_or(n);
        let at = sharp + 2;
        // It has to come back, and something that falls has to go up again.
        let (before, after) = (speed(at - 2, at), speed(at, at + 2));
        let back = before * after < 0.0 || after.abs() < 0.3 * before.abs();
        if back && (follows != Follows::Height || after > before) {
            out.push(samples[at].0);
        }
        n = sharp + 4;
    }
    (out, least)
}

#[cfg(test)]
mod tests;
