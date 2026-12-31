//! What a creator writes about a family of creatures. It is a closed list of
//! parts, slots and genes over whole numbers: no code, no loops, and nothing
//! that can grow past the limits here.

use super::mind::MindSpec;
use crate::living::id::Id;
use crate::living::rules::Problem;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const RECIPE_VERSION: u32 = 1;
pub const MOST_PARTS: usize = 32;
pub const MOST_SLOTS: usize = 64;
pub const MOST_GENES: usize = 48;
/// Bytes of one recipe, written down.
pub const MOST_BYTES: usize = 24 * 1024;
/// Millimetres of the longest side of one part.
pub const LONGEST: i64 = 8_000;
const LONGEST_NAME: usize = 32;

/// The creatures of a living world.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CreatureSpec {
    pub families: Vec<Family>,
    /// Most alive at once, all families together.
    pub most_alive: usize,
    /// Most records kept, of the living and the gone. Past it, the oldest
    /// lines with nobody left alive are only counted.
    pub records: usize,
}

impl Default for CreatureSpec {
    fn default() -> Self {
        Self {
            families: Vec::new(),
            most_alive: 256,
            records: 8192,
        }
    }
}

/// Whether being born or growing a part waits for a real body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyNeed {
    /// The world's own word is enough. A body is shown where there is room
    /// for one, and is missing where there isn't.
    #[default]
    Record,
    /// Nobody is born and nothing grows until physics holds the body it
    /// makes. That only happens where a player is near.
    Real,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Family {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The living world's kind its members are.
    pub kind: String,
    pub body: BodyNeed,
    /// Most of this family alive at once.
    pub most: u32,
    pub recipe: Recipe,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub starts: Vec<Founders>,
}

impl Default for Family {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            kind: String::new(),
            body: BodyNeed::default(),
            most: 64,
            recipe: Recipe::default(),
            starts: Vec::new(),
        }
    }
}

impl Family {
    /// Names it exactly as it is, for telling whether it changed since.
    pub fn mark(&self) -> String {
        let text = serde_json::to_string(self).unwrap_or_default();
        format!("{:016x}", crate::living::id::stable_hash(&text))
    }

    pub fn title(&self) -> String {
        if self.name.trim().is_empty() {
            let mut text = self.id.replace('_', " ");
            if let Some(first) = text.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            text
        } else {
            self.name.trim().to_string()
        }
    }
}

/// Members the world begins with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Founders {
    /// Names this group, so it is only ever put there once.
    pub id: String,
    pub region: String,
    pub count: u32,
    /// What each holds to begin with.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub stock: BTreeMap<String, i64>,
    /// Parts each has grown already, past the first.
    pub grown: u32,
    /// Each differs a little from the recipe, as a child would.
    pub varied: bool,
}

impl Default for Founders {
    fn default() -> Self {
        Self {
            id: String::new(),
            region: String::new(),
            count: 1,
            stock: BTreeMap::new(),
            grown: 0,
            varied: false,
        }
    }
}

/// A whole number, or the gene that says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Num {
    Is(i64),
    Gene(String),
}

impl Default for Num {
    fn default() -> Self {
        Num::Is(0)
    }
}

impl From<i64> for Num {
    fn from(n: i64) -> Self {
        Num::Is(n)
    }
}

impl From<&str> for Num {
    fn from(gene: &str) -> Self {
        Num::Gene(gene.to_string())
    }
}

impl Num {
    /// `120`, or a gene's name.
    pub fn parse(text: &str) -> Self {
        let text = text.trim();
        match text.parse() {
            Ok(n) => Num::Is(n),
            Err(_) if text.is_empty() => Num::Is(0),
            Err(_) => Num::Gene(text.to_string()),
        }
    }
}

impl std::fmt::Display for Num {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Num::Is(n) => write!(f, "{n}"),
            Num::Gene(gene) => f.write_str(gene),
        }
    }
}

/// The inherited part of a family. Everybody born keeps the recipe they were
/// born under: editing it makes a new version and changes nobody.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recipe {
    pub version: u32,
    /// The part everything else hangs off.
    pub root: String,
    pub parts: Vec<PartSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub genes: Vec<Gene>,
    pub breeding: Breeding,
    pub mind: MindSpec,
    /// The one edition of a creature kit that its parts may wear. It is part
    /// of the recipe, so another edition is another version and everybody
    /// keeps the looks they were born with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kit: Option<KitRef>,
}

/// One edition of a kit of looks, named by what is in it. Nobody looks for a
/// newer one: an edition that is gone leaves the plain solids.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct KitRef {
    /// The kit's own family. It has nothing to do with [`Family::id`].
    pub family: String,
    pub profile: String,
    /// SHA-256 of the edition, in small hex digits.
    pub digest: String,
}

/// The kinds of kit that have a volume, so a body can wear them.
pub const PROFILES: [&str; 2] = ["Smooth", "Cubic"];

/// What of its kit a part wears.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Wears {
    /// The kit's name for it, such as `part/1`.
    pub slot: String,
    /// The kit's word for what it does, such as `Support`.
    pub function: String,
}

impl Default for Recipe {
    fn default() -> Self {
        Self {
            version: RECIPE_VERSION,
            root: String::new(),
            parts: Vec::new(),
            genes: Vec::new(),
            breeding: Breeding::default(),
            mind: MindSpec::default(),
            kit: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Breeding {
    /// 1 or 2.
    pub parents: u32,
    /// Percent of its parts one needs before it can have young.
    pub grown: u32,
    /// Ticks between one's young.
    pub rest: i64,
    /// How often each gene changes in a child, in a thousand.
    pub change: u32,
}

impl Default for Breeding {
    fn default() -> Self {
        Self {
            parents: 1,
            grown: 80,
            rest: 60,
            change: 150,
        }
    }
}

/// One inherited number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gene {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub value: i64,
    pub least: i64,
    pub most: i64,
    /// The furthest one change moves it.
    pub step: i64,
    /// Never changes, in a child or an offered variant.
    #[serde(skip_serializing_if = "is_false")]
    pub locked: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Default for Gene {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            value: 0,
            least: 0,
            most: 100,
            step: 10,
            locked: false,
        }
    }
}

impl Gene {
    pub fn title(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.id
        } else {
            self.name.trim()
        }
    }
}

/// What a part is for. Rules, minds and looks go by this, never by a part's
/// place in a list or a bone's name.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    #[default]
    Trunk,
    Limb,
    Foot,
    Eye,
    Mouth,
    Leaf,
    /// Only to look at.
    Mark,
}

impl Role {
    pub const ALL: [Role; 7] = [
        Role::Trunk,
        Role::Limb,
        Role::Foot,
        Role::Eye,
        Role::Mouth,
        Role::Leaf,
        Role::Mark,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Role::Trunk => "trunk",
            Role::Limb => "limb",
            Role::Foot => "foot",
            Role::Eye => "eye",
            Role::Mouth => "mouth",
            Role::Leaf => "leaf",
            Role::Mark => "mark",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|r| r.word() == text)
    }
}

/// A part's solid, in millimetres. Its length runs along its own Y.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Solid {
    Box { size: [Num; 3] },
    Capsule { radius: Num, length: Num },
    Ball { radius: Num },
}

impl Default for Solid {
    fn default() -> Self {
        Solid::Box {
            size: [Num::Is(400), Num::Is(400), Num::Is(400)],
        }
    }
}

impl Solid {
    pub fn numbers(&self) -> Vec<&Num> {
        match self {
            Solid::Box { size } => size.iter().collect(),
            Solid::Capsule { radius, length } => vec![radius, length],
            Solid::Ball { radius } => vec![radius],
        }
    }
}

/// How a part is held to the one it grows on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hold {
    pub joint: HoldKind,
    /// Degrees a hinge swings to either side.
    pub swing: i64,
    /// The most turning force it holds with, in newton metres.
    pub strength: i64,
}

impl Default for Hold {
    fn default() -> Self {
        Self {
            joint: HoldKind::Fixed,
            swing: 30,
            strength: 40,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldKind {
    #[default]
    Fixed,
    /// Swings about its own X, driven by its own muscle.
    Hinge,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PartSpec {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub role: Role,
    pub solid: Solid,
    pub color: String,
    /// An actor of the scene whose look is worn instead of the plain solid.
    /// The solid stays what physics sees.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub look: String,
    /// The slot of the recipe's kit that is worn instead. Again the solid
    /// stays what physics sees.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wears: Option<Wears>,
    /// Kilograms a cubic metre.
    pub density: i64,
    pub hold: Hold,
    /// What growing one takes from who grows it, and what it holds until it
    /// is lost.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub cost: BTreeMap<String, i64>,
    /// What having one is worth: `speed` in millimetres a second, or any
    /// word rules read as `field.trait_word`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub gives: BTreeMap<String, i64>,
    pub health: i64,
    /// How many times a lost one grows back.
    pub regrows: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<Slot>,
}

impl Default for PartSpec {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            role: Role::default(),
            solid: Solid::default(),
            color: "#8FA36B".to_string(),
            look: String::new(),
            wears: None,
            density: 200,
            hold: Hold::default(),
            cost: BTreeMap::new(),
            gives: BTreeMap::new(),
            health: 10,
            regrows: 0,
            slots: Vec::new(),
        }
    }
}

impl PartSpec {
    pub fn title(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.id
        } else {
            self.name.trim()
        }
    }
}

/// Somewhere on a part where others grow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Slot {
    pub id: String,
    /// The parts that may grow here.
    pub grows: Vec<String>,
    /// The gene that picks one of them: 0 is the first. Empty is the first.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pick: String,
    pub count: Num,
    /// Where on the part, in percent of its half size: `[0, 100, 0]` is the
    /// middle of its top.
    pub at: [i64; 3],
    /// How much further along each next one is, in the same.
    #[serde(skip_serializing_if = "is_nowhere")]
    pub step: [i64; 3],
    /// Degrees about X, Y and Z. A new part points along the slot's Y.
    pub turn: [Num; 3],
    /// Grows one on each side of the part's middle.
    #[serde(skip_serializing_if = "is_false")]
    pub mirror: bool,
    /// Each next one grows out of the far end of the one before.
    #[serde(skip_serializing_if = "is_false")]
    pub chain: bool,
    /// Degrees each next one of a chain is turned from the one before.
    #[serde(skip_serializing_if = "is_straight")]
    pub bend: [Num; 3],
    /// Lower numbers grow first, over the whole body.
    #[serde(skip_serializing_if = "is_zero")]
    pub order: i64,
    /// A formula that has to be true for one to grow, where `amount` is how
    /// many are there already. It reads the region and `them`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub when: String,
}

fn is_straight(v: &[Num; 3]) -> bool {
    *v == <[Num; 3]>::default()
}

fn is_nowhere(v: &[i64; 3]) -> bool {
    *v == [0; 3]
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            id: String::new(),
            grows: Vec::new(),
            pick: String::new(),
            count: Num::Is(1),
            at: [0, 100, 0],
            step: [0; 3],
            turn: Default::default(),
            mirror: false,
            chain: false,
            bend: Default::default(),
            order: 0,
            when: String::new(),
        }
    }
}

/// Names inside a recipe. They end up in a part's path, so nothing that
/// parts a path from the next may be in one.
pub fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= LONGEST_NAME
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

impl Recipe {
    pub fn part(&self, id: &str) -> Option<usize> {
        self.parts.iter().position(|p| p.id == id)
    }

    pub fn gene(&self, id: &str) -> Option<usize> {
        self.genes.iter().position(|g| g.id == id)
    }

    /// The genes as the recipe has them.
    pub fn genes(&self) -> Vec<i64> {
        self.genes.iter().map(|g| g.value).collect()
    }

    /// The number, for somebody with these genes.
    pub fn number(&self, num: &Num, genes: &[i64]) -> i64 {
        match num {
            Num::Is(n) => *n,
            Num::Gene(gene) => self
                .gene(gene)
                .and_then(|at| genes.get(at))
                .copied()
                .unwrap_or(0),
        }
    }

    /// The least and the most a number can come to.
    pub fn span(&self, num: &Num) -> (i64, i64) {
        match num {
            Num::Is(n) => (*n, *n),
            Num::Gene(gene) => self
                .gene(gene)
                .map_or((0, 0), |at| (self.genes[at].least, self.genes[at].most)),
        }
    }

    /// Names this exact recipe. What parts are called and look like counts
    /// too: a version is everything a child is born with.
    pub fn digest(&self) -> String {
        use sha2::{Digest, Sha256};
        let text = serde_json::to_vec(self).unwrap_or_default();
        Sha256::digest(&text)
            .iter()
            .take(16)
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Everything wrong with it, by place: `part leg`, `gene legs`.
    pub fn check(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut bad = |place: String, why: String| out.push((place, why));
        if self.version != RECIPE_VERSION {
            bad(
                "recipe".into(),
                format!(
                    "It is written in version {} and this Blockloom reads {RECIPE_VERSION}: update Blockloom, or make it again",
                    self.version
                ),
            );
            return out;
        }
        let slots: usize = self.parts.iter().map(|p| p.slots.len()).sum();
        let bytes = serde_json::to_vec(self).map_or(0, |v| v.len());
        for (what, has, most) in [
            ("parts", self.parts.len(), MOST_PARTS),
            ("slots", slots, MOST_SLOTS),
            ("genes", self.genes.len(), MOST_GENES),
            ("bytes", bytes, MOST_BYTES),
        ] {
            if has > most {
                bad(
                    "recipe".into(),
                    format!("It has {has} {what} and {most} is the most: take some out"),
                );
            }
        }
        if !out.is_empty() {
            return out;
        }
        let mut bad = |place: String, why: String| out.push((place, why));

        let mut seen = BTreeSet::new();
        for gene in &self.genes {
            let place = format!("gene {}", gene.id);
            if !is_name(&gene.id) {
                bad(place.clone(), name_help(&gene.id));
            } else if !seen.insert(gene.id.as_str()) {
                bad(place.clone(), "Two genes have this id: rename one".into());
            }
            if gene.least > gene.most {
                bad(
                    place.clone(),
                    "Its least is above its most: swap them".into(),
                );
            } else if !(gene.least..=gene.most).contains(&gene.value) {
                bad(
                    place.clone(),
                    format!(
                        "Its value {} is outside {} to {}: change one of them",
                        gene.value, gene.least, gene.most
                    ),
                );
            }
            if gene.least < -1_000_000 || gene.most > 1_000_000 {
                bad(
                    place.clone(),
                    "It may reach past a million: bring its least and most nearer".into(),
                );
            }
            if gene.step < 0 {
                bad(place, "Its step is below 0: use 0 or more".into());
            }
        }

        let part_ids: BTreeSet<&str> = self.parts.iter().map(|p| p.id.as_str()).collect();
        if self.parts.is_empty() {
            bad("recipe".into(), "It has no parts: add a trunk".into());
        } else if !part_ids.contains(self.root.as_str()) {
            bad(
                "recipe".into(),
                "Its first part isn't one of its parts: pick which one it begins with".into(),
            );
        }
        if let Some(kit) = &self.kit {
            if kit.family.trim().is_empty() {
                bad(
                    "kit".into(),
                    "It names no kit family: paste the reference that the kit's editor copies"
                        .into(),
                );
            }
            if !PROFILES.contains(&kit.profile.as_str()) {
                bad(
                    "kit".into(),
                    format!(
                        "A body can't wear the profile \"{}\": use an edition that is {}",
                        kit.profile,
                        PROFILES.join(" or ")
                    ),
                );
            }
            let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
            if kit.digest.len() != 64 || !kit.digest.bytes().all(hex) {
                bad(
                    "kit".into(),
                    "Its digest isn't 64 small hex digits: paste the reference that the kit's editor copies".into(),
                );
            }
        }
        let known = |num: &Num| match num {
            Num::Is(_) => true,
            Num::Gene(gene) => self.gene(gene).is_some(),
        };
        let mut seen = BTreeSet::new();
        for part in &self.parts {
            let place = format!("part {}", part.id);
            if !is_name(&part.id) {
                bad(place.clone(), name_help(&part.id));
            } else if !seen.insert(part.id.as_str()) {
                bad(place.clone(), "Two parts have this id: rename one".into());
            }
            for num in part.solid.numbers() {
                if !known(num) {
                    bad(place.clone(), gene_help(num));
                    continue;
                }
                let (least, most) = self.span(num);
                if least < 10 || most > LONGEST {
                    bad(
                        place.clone(),
                        format!(
                            "A side of it may be {least} to {most} mm: keep it from 10 to {LONGEST}"
                        ),
                    );
                }
            }
            if let Some(wears) = &part.wears {
                if self.kit.is_none() {
                    bad(
                        place.clone(),
                        "It wears a slot of a kit and the family has none: give the family its kit, or clear the slot".into(),
                    );
                }
                if !part.look.trim().is_empty() {
                    bad(
                        place.clone(),
                        "It wears a slot and looks like an actor too: clear one of them".into(),
                    );
                }
                for (what, text) in [("slot", &wears.slot), ("function", &wears.function)] {
                    if text.trim().is_empty() {
                        bad(
                            place.clone(),
                            format!("What it wears has no {what}: write the kit's own word for it"),
                        );
                    }
                }
            }
            if !(1..=20_000).contains(&part.density) {
                bad(
                    place.clone(),
                    "Its density is out of range: use 1 to 20000 kg a cubic metre".into(),
                );
            }
            if part.health < 1 {
                bad(place.clone(), "Its health is nothing: use 1 or more".into());
            }
            if part.hold.joint == HoldKind::Hinge
                && (!(1..=170).contains(&part.hold.swing)
                    || !(1..=100_000).contains(&part.hold.strength))
            {
                bad(
                    place.clone(),
                    "Its hinge needs a swing of 1 to 170 degrees and a strength of 1 to 100000: a hinge without a limit on its strength could throw things about".into(),
                );
            }
            for (resource, amount) in &part.cost {
                if let Err(why) = Id::parse(resource) {
                    bad(place.clone(), why);
                }
                if *amount < 0 {
                    bad(
                        place.clone(),
                        format!("It costs less than nothing in {resource}: use 0 or more"),
                    );
                }
            }
            for word in part.gives.keys() {
                if !is_name(word) {
                    bad(place.clone(), name_help(word));
                }
            }
            let mut slots = BTreeSet::new();
            for slot in &part.slots {
                let place = format!("part {}, slot {}", part.id, slot.id);
                if !is_name(&slot.id) {
                    bad(place.clone(), name_help(&slot.id));
                } else if !slots.insert(slot.id.as_str()) {
                    bad(
                        place.clone(),
                        "Two slots of this part have this id: rename one".into(),
                    );
                }
                if slot.grows.is_empty() {
                    bad(place.clone(), "Nothing grows here: pick a part".into());
                }
                for id in &slot.grows {
                    if !part_ids.contains(id.as_str()) {
                        bad(
                            place.clone(),
                            format!("There is no part \"{id}\": pick one that is there"),
                        );
                    }
                }
                if !slot.pick.is_empty() {
                    match self.gene(&slot.pick) {
                        None => bad(place.clone(), gene_help(&Num::Gene(slot.pick.clone()))),
                        Some(at) => {
                            let gene = &self.genes[at];
                            if gene.least < 0 || gene.most >= slot.grows.len() as i64 {
                                bad(
                                    place.clone(),
                                    format!(
                                        "\"{}\" picks from {} parts, so it has to stay from 0 to {}",
                                        gene.title(),
                                        slot.grows.len(),
                                        slot.grows.len() as i64 - 1
                                    ),
                                );
                            }
                        }
                    }
                }
                for num in slot.turn.iter().chain(&slot.bend).chain([&slot.count]) {
                    if !known(num) {
                        bad(place.clone(), gene_help(num));
                    }
                }
                let (least, most) = self.span(&slot.count);
                if least < 0 || most > 32 {
                    bad(
                        place.clone(),
                        "It may grow less than none or more than 32: keep the count from 0 to 32"
                            .into(),
                    );
                }
                if slot.chain && slot.mirror {
                    bad(
                        place.clone(),
                        "A chain can't be mirrored too: mirror the parts on it instead".into(),
                    );
                }
                if slot.at.iter().chain(&slot.step).any(|n| n.abs() > 1000) {
                    bad(
                        place,
                        "It is far off the part it is on: keep its place within 1000 percent"
                            .into(),
                    );
                }
            }
        }
        if !(1..=2).contains(&self.breeding.parents) {
            bad(
                "breeding".into(),
                "Its young need 1 parent or 2: pick one of those".into(),
            );
        }
        if self.breeding.grown > 100 || self.breeding.change > 1000 || self.breeding.rest < 0 {
            bad(
                "breeding".into(),
                "Grown is a percent, change is out of 1000 and rest is 0 or more ticks: bring them into range".into(),
            );
        }
        for (place, why) in self.mind.check() {
            bad(place, why);
        }
        if out.is_empty()
            && let Some(ring) = self.ring()
        {
            out.push((
                format!("part {ring}"),
                "It ends up growing on itself: use a chain, or another part".into(),
            ));
        }
        out
    }

    /// A part that grows on itself, some way round.
    fn ring(&self) -> Option<String> {
        #[derive(Clone, Copy, PartialEq)]
        enum Seen {
            Not,
            On,
            Done,
        }
        fn walk(recipe: &Recipe, at: usize, seen: &mut [Seen]) -> Option<usize> {
            match seen[at] {
                Seen::Done => return None,
                Seen::On => return Some(at),
                Seen::Not => seen[at] = Seen::On,
            }
            for id in recipe.parts[at].slots.iter().flat_map(|s| &s.grows) {
                if let Some(next) = recipe.part(id)
                    && let Some(found) = walk(recipe, next, seen)
                {
                    return Some(found);
                }
            }
            seen[at] = Seen::Done;
            None
        }
        let mut seen = vec![Seen::Not; self.parts.len()];
        (0..self.parts.len())
            .find_map(|at| walk(self, at, &mut seen))
            .map(|at| self.parts[at].id.clone())
    }
}

fn name_help(id: &str) -> String {
    format!("\"{id}\" can't be an id: use up to {LONGEST_NAME} small letters, digits and _")
}

fn gene_help(num: &Num) -> String {
    format!("There is no gene \"{num}\": add it, or type a number")
}

/// Everything wrong with a world's creatures that can be told without its
/// rules. Formulas are looked at with those.
pub fn check(spec: &CreatureSpec) -> Vec<Problem> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut fault = |place: String, message: String, warning: bool| {
        out.push(Problem {
            place,
            message,
            warning,
        })
    };
    for family in &spec.families {
        let place = format!("creature:{}", family.id);
        if !is_name(&family.id) {
            fault(place.clone(), name_help(&family.id), false);
        } else if !seen.insert(family.id.as_str()) {
            fault(
                place.clone(),
                "Two families have this id: rename one".into(),
                false,
            );
        }
        let wrong = family.recipe.check();
        let sound = wrong.is_empty();
        for (at, why) in wrong {
            fault(place.clone(), format!("{at}: {why}"), false);
        }
        if sound {
            if let Err(why) = super::plan::Plan::grown(&family.recipe, &family.recipe.genes()) {
                fault(place.clone(), why, false);
            } else if let Err(why) = super::plan::worst(&family.recipe) {
                // Some child may be refused. The family itself is fine.
                fault(place.clone(), why, true);
            }
        }
        let mut starts = BTreeSet::new();
        for start in &family.starts {
            if !is_name(&start.id) || !starts.insert(start.id.as_str()) {
                fault(
                    place.clone(),
                    format!(
                        "Its founders \"{}\" need an id of their own: use small letters, digits and _",
                        start.id
                    ),
                    false,
                );
            }
            if start.stock.values().any(|n| *n < 0) {
                fault(
                    place.clone(),
                    "Its founders hold less than nothing: use 0 or more".into(),
                    false,
                );
            }
        }
        if family
            .starts
            .iter()
            .map(|s| u64::from(s.count))
            .sum::<u64>()
            > u64::from(family.most)
        {
            fault(
                place,
                format!(
                    "More begin than its {} at once: raise the limit or begin with fewer",
                    family.most
                ),
                false,
            );
        }
    }
    out
}
