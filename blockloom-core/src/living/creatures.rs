//! Creatures as the living world runs them: recipes with their names looked
//! up, the fields rules read about a body, and who the world begins with.
//! What happens to them is in `tx/creatures.rs`, like every other step.

use super::expr::Expr;
use super::id::Id;
use super::rules::{Compiled, Formula, Problem, Scope, Tables};
use super::spec::{Datum, LivingSpec};
use super::state::*;
use super::world::World;
use crate::creature::heredity::{self, Birth};
use crate::creature::plan::Plan;
use crate::creature::recipe::{self, BodyNeed, Recipe, Role};
use crate::creature::state::{Creature, Creatures, Line, Part, Version};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Who says that physics holds a body. No block or script can ask as it.
pub const BODIES: &str = "engine:bodies";

/// A family as the project has it now.
#[derive(Debug, Clone)]
pub struct Family {
    pub kind: u32,
    pub body: BodyNeed,
    pub most: u32,
}

/// One version of a recipe, ready to run.
#[derive(Debug, Clone)]
pub struct Ready {
    pub recipe: Arc<Recipe>,
    /// By part.
    pub costs: Vec<Vec<(u32, i64)>>,
    /// By part and slot.
    pub when: Vec<Vec<Option<Formula>>>,
    /// The field each gene and trait is read by.
    genes: Vec<u32>,
    gives: BTreeMap<String, u32>,
}

/// Every family of a world, by its place among the lines.
#[derive(Debug, Clone, Default)]
pub struct Families {
    pub families: BTreeMap<u32, Family>,
    pub ready: BTreeMap<(u32, u32), Arc<Ready>>,
    pub most_alive: usize,
    pub records: usize,
    /// Fields only a body writes.
    pub reserved: BTreeSet<u32>,
    grown: u32,
    parts: u32,
    lost: u32,
    generation: u32,
    roles: Vec<u32>,
}

fn word(tables: &mut Tables, text: &str) -> u32 {
    let id = Id::parse(text).expect("made of names that were checked");
    tables.words.add(&id)
}

pub(super) fn field_names(recipe: &Recipe) -> impl Iterator<Item = String> + '_ {
    let genes = recipe.genes.iter().map(|g| format!("gene_{}", g.id));
    let gives = recipe.parts.iter().flat_map(|p| p.gives.keys());
    genes
        .chain(gives.map(|w| format!("trait_{w}")))
        .chain(["grown", "parts", "lost", "generation"].map(String::from))
        .chain(Role::ALL.map(super::tx::role_field))
}

/// Looks up everything a recipe names.
fn ready(recipe: &Arc<Recipe>, scope: &mut Scope) -> Result<Ready, String> {
    let mut costs = Vec::new();
    let mut when = Vec::new();
    for part in &recipe.parts {
        let mut cost = Vec::new();
        for (resource, much) in &part.cost {
            if *much > 0 {
                cost.push((
                    scope
                        .resource(resource)
                        .map_err(|why| format!("part {}: {why}", part.id))?,
                    *much,
                ));
            }
        }
        cost.sort_unstable();
        costs.push(cost);
        let mut slots = Vec::new();
        for slot in &part.slots {
            slots.push(match slot.when.trim() {
                "" => None,
                text => {
                    let place = |why: String| format!("part {}, slot {}: {why}", part.id, slot.id);
                    let formula = scope.formula(text).map_err(place)?;
                    let mut dice = false;
                    formula.walk(&mut |e| {
                        dice |= matches!(e, Expr::Chance(..) | Expr::Roll(_) | Expr::Successes(..));
                    });
                    if dice {
                        return Err(place(
                            "It rolls dice each time it is looked at: use a field a rule sets"
                                .into(),
                        ));
                    }
                    Some(formula)
                }
            });
        }
        when.push(slots);
    }
    let genes = (recipe.genes.iter())
        .map(|g| word(scope.tables, &format!("gene_{}", g.id)))
        .collect();
    let gives = (recipe.parts.iter().flat_map(|p| p.gives.keys()))
        .map(|w| (w.clone(), word(scope.tables, &format!("trait_{w}"))))
        .collect();
    Ok(Ready {
        recipe: recipe.clone(),
        costs,
        when,
        genes,
        gives,
    })
}

/// Everything wrong with a world's families, with the names they use added
/// to its tables.
pub(super) fn check(
    spec: &LivingSpec,
    tables: &mut Tables,
    entity: &dyn Fn(&Id) -> bool,
) -> Vec<Problem> {
    let Some(creatures) = &spec.creatures else {
        return Vec::new();
    };
    let mut out = recipe::check(creatures);
    if out.iter().any(|p| !p.warning) {
        return out;
    }
    for family in &creatures.families {
        let mut bad = |message: String| {
            out.push(Problem {
                place: format!("creature:{}", family.id),
                message,
                warning: false,
            })
        };
        match Id::parse(&family.kind) {
            Ok(kind) if tables.kinds.find(&kind).is_some() => {}
            Ok(kind) => bad(format!(
                "There's no kind called \"{kind}\": add it to the world's kinds"
            )),
            Err(why) => bad(why),
        }
        for start in &family.starts {
            let region = Id::parse(&start.region);
            if !region.is_ok_and(|id| tables.regions.find(&id).is_some()) {
                bad(format!(
                    "Its founders \"{}\" begin nowhere: pick a region",
                    start.id
                ));
            }
            for resource in start.stock.keys() {
                if !Id::parse(resource).is_ok_and(|id| tables.resources.find(&id).is_some()) {
                    bad(format!(
                        "There's no resource called \"{resource}\": add it to the world's resources"
                    ));
                }
            }
        }
        let mut scope = Scope::new(tables, entity, true);
        if let Err(why) = ready(&Arc::new(family.recipe.clone()), &mut scope) {
            bad(why);
        }
    }
    out
}

impl Families {
    /// What rules read about a body, by field.
    pub(super) fn fields(&self, ready: &Ready, creature: &Creature) -> Vec<(u32, i64)> {
        let plan = &creature.plan;
        let recipe = &ready.recipe;
        let has: Vec<usize> = creature.has().collect();
        let mut out = vec![
            (self.grown, creature.grown()),
            (self.parts, has.len() as i64),
            (self.generation, i64::from(creature.generation)),
            (
                self.lost,
                creature
                    .lost
                    .keys()
                    .filter(|path| creature.part(path).is_none())
                    .count() as i64,
            ),
        ];
        for (role, field) in Role::ALL.iter().zip(&self.roles) {
            let count = plan.count(recipe, *role, has.iter().copied());
            out.push((*field, count as i64));
        }
        out.extend(
            ready
                .genes
                .iter()
                .copied()
                .zip(creature.genes.iter().copied()),
        );
        let traits = plan.traits(recipe, has.iter().copied());
        for (word, field) in &ready.gives {
            out.push((*field, traits.get(word).copied().unwrap_or(0)));
        }
        out
    }
}

/// Looks up every recipe anybody was or can be born under.
pub(super) fn families(spec: &LivingSpec, s: &mut State) -> Result<Families, String> {
    let (Some(creatures), Some(all)) = (&spec.creatures, &s.creatures) else {
        return Ok(Families::default());
    };
    let all = all.clone();
    let mut out = Families {
        most_alive: creatures.most_alive,
        records: creatures.records.max(1),
        grown: word(&mut s.tables, "grown"),
        parts: word(&mut s.tables, "parts"),
        lost: word(&mut s.tables, "lost"),
        generation: word(&mut s.tables, "generation"),
        roles: Role::ALL
            .map(|r| word(&mut s.tables, &super::tx::role_field(r)))
            .to_vec(),
        ..Default::default()
    };
    for family in &creatures.families {
        let kind = Id::parse(&family.kind)?;
        let (Some(at), Some(kind)) = (all.line(&family.id), s.tables.kinds.find(&kind)) else {
            continue;
        };
        out.families.insert(
            at,
            Family {
                kind,
                body: family.body,
                most: family.most,
            },
        );
    }
    for (at, line) in all.lines.iter().enumerate() {
        for (number, version) in line.versions.iter().enumerate() {
            // Somebody a formula names may be gone by now, and then it is
            // looked for as it runs, like anywhere else.
            let anybody = |_: &Id| true;
            let mut scope = Scope::new(&mut s.tables, &anybody, true);
            let ready = ready(&version.recipe, &mut scope)
                .map_err(|why| format!("a recipe of {} doesn't run any more: {why}", line.id))?;
            for name in field_names(&version.recipe) {
                out.reserved.insert(word(&mut s.tables, &name));
            }
            out.ready
                .insert((at as u32, number as u32), Arc::new(ready));
        }
    }
    Ok(out)
}

/// A world with creatures is written differently, so an older player
/// refuses it rather than lose them.
pub(super) fn format(materials: u32, creatures: bool) -> u32 {
    materials + if creatures { CREATURE_FORMATS } else { 0 }
}

pub(super) fn start(spec: &LivingSpec) -> Option<Arc<Creatures>> {
    spec.creatures.as_ref().map(|_| Arc::new(Creatures::new()))
}

impl World {
    /// Takes up new families and new versions, and puts founders there who
    /// weren't yet.
    pub(super) fn settle_creatures(&mut self) -> Result<(), String> {
        let Some(creatures) = self.spec.creatures.clone() else {
            self.rules.creatures = families(&self.spec, &mut self.s)?;
            return Ok(());
        };
        let tick = self.s.tick;
        if self.s.creatures.is_none() {
            self.s.creatures = start(&self.spec);
            self.s.format = format(super::materials::format(&self.spec), true);
        }
        let all = Arc::make_mut(self.s.creatures.as_mut().expect("just made"));
        for family in &creatures.families {
            let digest = family.recipe.digest();
            let at = all.line(&family.id).unwrap_or_else(|| {
                all.lines.push(Line {
                    id: family.id.clone(),
                    versions: Vec::new(),
                    forgotten: 0,
                    started: Vec::new(),
                });
                all.lines.len() as u32 - 1
            });
            let line = &mut all.lines[at as usize];
            if line.versions.last().is_none_or(|v| v.digest != digest) {
                line.versions.push(Version {
                    digest,
                    tick,
                    recipe: Arc::new(family.recipe.clone()),
                });
            }
        }
        self.rules.creatures = families(&self.spec, &mut self.s)?;
        for family in &creatures.families {
            for start in &family.starts {
                self.found(family, start)?;
            }
        }
        Ok(())
    }

    /// Founders come with the world, like the stock it starts with.
    fn found(&mut self, family: &recipe::Family, start: &recipe::Founders) -> Result<(), String> {
        let s = &mut self.s;
        let line = {
            let all = Arc::make_mut(s.creatures.as_mut().expect("settled"));
            let line = all.line(&family.id).expect("settled");
            let started = &mut all.lines[line as usize].started;
            if started.contains(&start.id) {
                return Ok(());
            }
            started.push(start.id.clone());
            line
        };
        let version = {
            let all = s.creatures.as_ref().expect("settled");
            all.lines[line as usize].versions.len() as u32 - 1
        };
        let ready = self.rules.creatures.ready[&(line, version)].clone();
        let kind = self.rules.creatures.families[&line].kind;
        let region = Id::parse(&start.region)
            .ok()
            .and_then(|id| s.tables.regions.find(&id))
            .ok_or("its founders begin nowhere")?;
        for nth in 0..start.count {
            let own = ready.recipe.genes();
            let event = (super::id::stable_hash(&start.id), u64::from(nth));
            let genes = if start.varied {
                let birth = Birth {
                    seed: s.seed,
                    event,
                    parent: super::id::stable_hash(&family.id),
                    nth: u64::from(nth),
                };
                heredity::child(&ready.recipe, &birth, &own, None)
            } else {
                own
            };
            let plan = Arc::new(Plan::grown(&ready.recipe, &genes)?);
            // Founders are put there grown so far, whatever the slots ask.
            let many = (start.grown as usize + 1).min(plan.parts.len());
            let mut parts = Vec::new();
            for (n, part) in plan.parts[..many].iter().enumerate() {
                let holds = ready.costs[part.part].clone();
                for (resource, much) in &holds {
                    s.ledger.start[*resource as usize] += much;
                }
                parts.push(Part {
                    path: part.path.clone(),
                    number: n as u64 + 1,
                    health: ready.recipe.parts[part.part].health,
                    holds,
                });
            }
            let mut stock = Vec::new();
            for (resource, much) in &start.stock {
                let resource = Id::parse(resource)
                    .ok()
                    .and_then(|id| s.tables.resources.find(&id))
                    .ok_or("its founders hold something that isn't a resource")?;
                super::state::put_held(&mut stock, resource, *much);
                s.ledger.start[resource as usize] += much;
            }
            let who = s.entities.len() as u32;
            let id = (1..)
                .find_map(|n| {
                    let id = Id::parse(&format!("{}_{n}", family.id)).ok()?;
                    (s.entity(&id).is_none() && s.region(&id).is_none()).then_some(id)
                })
                .expect("a free number always exists");
            let creature = Creature {
                family: line,
                version,
                genes,
                parents: Vec::new(),
                generation: 0,
                nth,
                event,
                children: 0,
                revision: 1,
                next_part: parts.len() as u64 + 1,
                parts,
                lost: BTreeMap::new(),
                bred: None,
                want: None,
                balked: None,
                plan,
            };
            let mut fields = Vec::new();
            for (field, value) in self.rules.creatures.fields(&ready, &creature) {
                put_field(&mut fields, field, Some(Datum::Number(value)));
            }
            s.by_id.insert(id.clone(), who);
            s.entities.push(Arc::new(Entity {
                name: id.readable(),
                id,
                kind,
                home: region,
                place: Place::In(region),
                owner: 1,
                revision: 0,
                born: s.tick,
                died: None,
                stock,
                fields,
                relations: Vec::new(),
                known: Vec::new(),
                life: Default::default(),
            }));
            Arc::make_mut(s.creatures.as_mut().expect("settled"))
                .all
                .insert(who, Arc::new(creature));
        }
        s.index();
        Ok(())
    }

    pub fn creatures(&self) -> Option<&Creatures> {
        self.s.creatures.as_deref()
    }

    /// A family's recipe as somebody was born under it.
    pub fn recipe_of(&self, who: u32) -> Option<(&Creature, &Arc<Recipe>)> {
        let all = self.s.creatures.as_ref()?;
        let creature = all.all.get(&who)?;
        Some((creature, &all.version(creature).recipe))
    }

    /// Whether a family's births and parts wait for a real body.
    pub fn needs_body(&self, family: u32) -> bool {
        self.rules
            .creatures
            .families
            .get(&family)
            .is_some_and(|f| f.body == BodyNeed::Real)
    }
}

impl Compiled {
    pub fn creatures(&self) -> &Families {
        &self.creatures
    }
}
