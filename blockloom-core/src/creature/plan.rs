//! A recipe and one member's genes, worked out into the parts a whole grown
//! body has. Whole numbers decide which parts there are, where each sits and
//! in what order they grow, so every machine makes the same body. Only where
//! that ends up in the air is worked out in fractions.

use super::recipe::{PartSpec, Recipe, Role, Slot, Solid};
use glam::EulerRot;
pub use glam::{Quat, Vec3};
use std::collections::BTreeMap;

/// The most parts one body grows.
pub const MOST_GROWN: usize = 96;
/// The most parts from the first one out to the furthest.
pub const DEEPEST: u32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    One,
    Left,
    Right,
}

impl Side {
    fn letter(self) -> &'static str {
        match self {
            Side::One => "",
            Side::Left => "l",
            Side::Right => "r",
        }
    }
}

/// One part a body has when it is whole.
#[derive(Debug, Clone, PartialEq)]
pub struct Grown {
    /// Which slots lead here, like `leg.1l/foot.0`. Empty for the first.
    /// It stays the same whatever else the recipe grows.
    pub path: String,
    /// Its place in the recipe's parts.
    pub part: usize,
    /// Its place in this plan.
    pub parent: Option<usize>,
    /// The part and slot it grows from.
    pub slot: Option<(usize, usize)>,
    pub nth: u32,
    pub side: Side,
    pub depth: u32,
    /// Millimetres from side to side.
    pub size: [i64; 3],
    /// Micrometres from the parent's origin to the joint.
    pub at: [i64; 3],
    /// Degrees about X, Y and Z against the parent.
    pub turn: [i64; 3],
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    /// In the order they grow. A parent always comes first.
    pub parts: Vec<Grown>,
}

/// Where a part's origin is and how it is turned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub at: Vec3,
    pub turn: Quat,
}

impl Pose {
    pub fn point(&self, p: Vec3) -> Vec3 {
        self.at + self.turn * p
    }
}

fn size_of(recipe: &Recipe, part: &PartSpec, genes: &[i64]) -> [i64; 3] {
    let n = |num| recipe.number(num, genes);
    match &part.solid {
        Solid::Box { size } => [n(&size[0]), n(&size[1]), n(&size[2])],
        Solid::Capsule { radius, length } => {
            let wide = n(radius) * 2;
            [wide, n(length).max(wide), wide]
        }
        Solid::Ball { radius } => [n(radius) * 2; 3],
    }
}

struct Sprout {
    grown: Grown,
    order: i64,
}

impl Plan {
    /// Whether a part's own frame is a mirror image: one on the right side
    /// is, and so is all that grows on it, whatever its own [`Side`] says.
    pub fn reflected(&self, at: usize) -> bool {
        std::iter::successors(Some(at), |at| self.parts[*at].parent)
            .filter(|at| self.parts[*at].side == Side::Right)
            .count()
            % 2
            == 1
    }

    /// The whole body, or why there can't be one. It is never cut short.
    pub fn grown(recipe: &Recipe, genes: &[i64]) -> Result<Self, String> {
        if genes.len() != recipe.genes.len() {
            return Err(format!(
                "It has {} genes and its recipe has {}: take it from a recipe that fits",
                genes.len(),
                recipe.genes.len()
            ));
        }
        let root = recipe
            .part(&recipe.root)
            .ok_or("Its first part isn't one of its parts: pick which one it begins with")?;
        let mut all = vec![Sprout {
            order: i64::MIN,
            grown: Grown {
                path: String::new(),
                part: root,
                parent: None,
                slot: None,
                nth: 0,
                side: Side::One,
                depth: 0,
                size: size_of(recipe, &recipe.parts[root], genes),
                at: [0; 3],
                turn: [0; 3],
            },
        }];
        let mut next = 0;
        while next < all.len() {
            Self::sprout(recipe, genes, next, &mut all)?;
            next += 1;
        }
        // The order they grow in: what the creator said, then nearest the
        // trunk, then by name. How the recipe happens to be listed is none
        // of it.
        let mut order: Vec<usize> = (0..all.len()).collect();
        order.sort_by(|a, b| {
            let key = |i: usize| (all[i].order, all[i].grown.depth, &all[i].grown.path);
            key(*a).cmp(&key(*b))
        });
        let mut place = vec![0; all.len()];
        for (now, was) in order.iter().enumerate() {
            place[*was] = now;
        }
        let parts = order
            .iter()
            .map(|was| {
                let mut grown = all[*was].grown.clone();
                grown.parent = grown.parent.map(|p| place[p]);
                grown
            })
            .collect();
        Ok(Self { parts })
    }

    fn sprout(
        recipe: &Recipe,
        genes: &[i64],
        on: usize,
        all: &mut Vec<Sprout>,
    ) -> Result<(), String> {
        let (part, depth) = (all[on].grown.part, all[on].grown.depth);
        for (i, slot) in recipe.parts[part].slots.iter().enumerate() {
            let pick = if slot.pick.is_empty() {
                0
            } else {
                recipe.number(&slot.pick.as_str().into(), genes).max(0) as usize
            };
            let Some(grows) = slot.grows.get(pick).and_then(|id| recipe.part(id)) else {
                return Err(format!(
                    "Slot \"{}\" of \"{}\" has nothing to grow: pick a part for it",
                    slot.id, recipe.parts[part].id
                ));
            };
            let count = recipe.number(&slot.count, genes).max(0) as u32;
            let sides: &[Side] = if slot.mirror {
                &[Side::Left, Side::Right]
            } else {
                &[Side::One]
            };
            let mut from = on;
            for nth in 0..count {
                for side in sides {
                    let deep = if slot.chain {
                        depth + nth + 1
                    } else {
                        depth + 1
                    };
                    if deep > DEEPEST {
                        return Err(format!(
                            "\"{}\" ends up more than {DEEPEST} parts away from the first: make its chain shorter",
                            recipe.parts[grows].title()
                        ));
                    }
                    if all.len() >= MOST_GROWN {
                        return Err(format!(
                            "It would grow more than {MOST_GROWN} parts: lower a count"
                        ));
                    }
                    let grown = Self::one(recipe, genes, all, from, on, i, grows, nth, *side);
                    let order = slot.order.max(all[from].order);
                    all.push(Sprout {
                        order,
                        grown: Grown {
                            depth: deep,
                            ..grown
                        },
                    });
                }
                if slot.chain {
                    from = all.len() - 1;
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn one(
        recipe: &Recipe,
        genes: &[i64],
        all: &[Sprout],
        parent: usize,
        on: usize,
        slot_at: usize,
        part: usize,
        nth: u32,
        side: Side,
    ) -> Grown {
        let holder = all[on].grown.part;
        let slot: &Slot = &recipe.parts[holder].slots[slot_at];
        let under = &all[parent].grown;
        // One of a chain that doesn't sit on the slot itself.
        let link = slot.chain && nth > 0;
        let mut at = [0; 3];
        for (axis, at) in at.iter_mut().enumerate() {
            // Half a side in micrometres, a hundredth at a time.
            let spot = match (link, axis) {
                (false, _) => slot.at[axis] + slot.step[axis] * i64::from(nth),
                (true, 1) => 100,
                (true, _) => 0,
            };
            *at = under.size[axis] * spot * 5;
        }
        // All but the first part have their joint at the bottom end.
        if under.parent.is_some() {
            at[1] += under.size[1] * 500;
        }
        let mut turn = [0; 3];
        for (axis, turn) in turn.iter_mut().enumerate() {
            let by = if link { &slot.bend } else { &slot.turn };
            *turn = recipe.number(&by[axis], genes);
        }
        // What grows on the right is the left one in a mirror, all the way out.
        let mut flip = side == Side::Right;
        let mut up = Some(parent);
        while let Some(one) = up {
            flip ^= all[one].grown.side == Side::Right;
            up = all[one].grown.parent;
        }
        if flip {
            at[0] = -at[0];
            turn[1] = -turn[1];
            turn[2] = -turn[2];
        }
        let root = &all[on].grown.path;
        let step = format!("{}.{nth}{}", slot.id, side.letter());
        Grown {
            path: if root.is_empty() {
                step
            } else {
                format!("{root}/{step}")
            },
            part,
            parent: Some(parent),
            slot: Some((holder, slot_at)),
            nth,
            side,
            depth: 0,
            size: size_of(recipe, &recipe.parts[part], genes),
            at,
            turn,
        }
    }

    pub fn find(&self, path: &str) -> Option<usize> {
        self.parts.iter().position(|p| p.path == path)
    }

    /// Whether `at` hangs off `from`, some way down. A part hangs off itself.
    pub fn hangs(&self, at: usize, from: usize) -> bool {
        let mut at = Some(at);
        while let Some(now) = at {
            if now == from {
                return true;
            }
            at = self.parts[now].parent;
        }
        false
    }

    /// Where each part is when nothing pulls on it, in metres from the first
    /// part's middle.
    pub fn poses(&self) -> Vec<Pose> {
        let mut poses: Vec<Pose> = Vec::with_capacity(self.parts.len());
        for part in &self.parts {
            let own = Pose {
                at: Vec3::from(part.at.map(|n| n as f32 / 1e6)),
                turn: {
                    let [x, y, z] = part.turn.map(|n| (n as f32).to_radians());
                    Quat::from_euler(EulerRot::YXZ, y, x, z)
                },
            };
            poses.push(match part.parent {
                None => own,
                Some(parent) => {
                    let under = poses[parent];
                    Pose {
                        at: under.point(own.at),
                        turn: (under.turn * own.turn).normalize(),
                    }
                }
            });
        }
        poses
    }

    /// What having these parts comes to, by word, summed.
    pub fn traits(
        &self,
        recipe: &Recipe,
        has: impl Iterator<Item = usize>,
    ) -> BTreeMap<String, i64> {
        let mut out = BTreeMap::new();
        for at in has {
            for (word, much) in &recipe.parts[self.parts[at].part].gives {
                let sum = out.entry(word.clone()).or_insert(0i64);
                *sum = sum.saturating_add(*much);
            }
        }
        out
    }

    pub fn count(&self, recipe: &Recipe, role: Role, has: impl Iterator<Item = usize>) -> usize {
        has.filter(|at| recipe.parts[self.parts[*at].part].role == role)
            .count()
    }

    /// What growing all of it takes.
    pub fn cost(&self, recipe: &Recipe) -> BTreeMap<String, i64> {
        let mut out = BTreeMap::new();
        for part in &self.parts {
            for (resource, much) in &recipe.parts[part.part].cost {
                let sum = out.entry(resource.clone()).or_insert(0i64);
                *sum = sum.saturating_add(*much);
            }
        }
        out
    }

    /// Grams, as solid as each part says it is.
    pub fn grams(&self, recipe: &Recipe) -> i64 {
        self.parts
            .iter()
            .map(|p| grams(&recipe.parts[p.part], p.size))
            .sum()
    }
}

impl Grown {
    /// Half its sides, in metres.
    pub fn half(&self) -> Vec3 {
        Vec3::from(self.size.map(|n| n as f32 / 2000.0))
    }

    /// The middle of its solid, from its own origin.
    pub fn middle(&self) -> Vec3 {
        if self.parent.is_none() {
            Vec3::ZERO
        } else {
            Vec3::Y * self.half().y
        }
    }
}

fn grams(part: &PartSpec, size: [i64; 3]) -> i64 {
    let half = Vec3::from(size.map(|n| n as f32 / 2000.0));
    let volume = match part.solid {
        Solid::Box { .. } => 8.0 * half.x * half.y * half.z,
        Solid::Ball { .. } => 4.0 / 3.0 * std::f32::consts::PI * half.x.powi(3),
        Solid::Capsule { .. } => {
            let r = half.x;
            std::f32::consts::PI * r * r * (2.0 * (half.y - r) + 4.0 / 3.0 * r)
        }
    };
    (volume * part.density as f32 * 1000.0) as i64
}

/// Whether every body this recipe can ever ask for stays within the limits.
/// Some child is refused when it doesn't.
pub fn worst(recipe: &Recipe) -> Result<(), String> {
    fn most(recipe: &Recipe, at: usize, seen: &mut Vec<Option<(u64, u32)>>) -> (u64, u32) {
        if let Some(found) = seen[at] {
            return found;
        }
        // Rings are caught before this is asked.
        seen[at] = Some((1, 0));
        let (mut parts, mut deep) = (1u64, 0);
        for slot in &recipe.parts[at].slots {
            let count = recipe.span(&slot.count).1.max(0) as u64;
            if count == 0 {
                continue;
            }
            let sides = if slot.mirror { 2 } else { 1 };
            let child = slot
                .grows
                .iter()
                .filter_map(|id| recipe.part(id))
                .map(|next| most(recipe, next, seen))
                .fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
            parts = parts.saturating_add(child.0.saturating_mul(count * sides));
            let links = if slot.chain { count as u32 } else { 1 };
            deep = deep.max(links + child.1);
        }
        seen[at] = Some((parts, deep));
        (parts, deep)
    }
    let Some(root) = recipe.part(&recipe.root) else {
        return Ok(());
    };
    let (parts, deep) = most(recipe, root, &mut vec![None; recipe.parts.len()]);
    if parts > MOST_GROWN as u64 || deep > DEEPEST {
        return Err(format!(
            "With every gene at its most it may ask for {parts} parts, {deep} deep, and the limit is {MOST_GROWN} and {DEEPEST}: children past it aren't born. Lower a gene's most to rule that out"
        ));
    }
    Ok(())
}
