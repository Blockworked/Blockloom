//! What happens to creatures, as steps of a transaction like any other: who
//! is born, what grows, what breaks off and who gets what it held. All of
//! one step stands or none of it does.

use super::*;
use crate::creature::heredity::{self, Birth};
use crate::creature::plan::Plan;
use crate::creature::recipe::{BodyNeed, Role};
use crate::creature::state::*;
use crate::living::creatures::{Family, Ready};
use crate::living::rules::{Limb, Tables};

pub(super) enum Undone {
    One(u32, Option<Arc<Creature>>),
    Remains(u64),
    Taken(u64, Box<Remains>),
    Want(u64, Option<Box<Want>>),
    Number(u64),
    Forgotten(u32),
}

fn said<T>(why: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal::Said(why.into()))
}

/// How a cost is told: `4 nectar and 2 fibre`.
fn sum_up(tables: &Tables, holds: &[(u32, i64)]) -> String {
    let list: Vec<String> = holds
        .iter()
        .map(|(r, n)| format!("{n} {}", tables.resources.get(*r).lower()))
        .collect();
    list.join(" and ")
}

fn add_up(into: &mut Vec<(u32, i64)>, more: &[(u32, i64)]) -> Result<(), Refusal> {
    for (resource, much) in more {
        let had = held(into, *resource);
        put_held(
            into,
            *resource,
            had.checked_add(*much).ok_or(Refusal::TooBig)?,
        );
    }
    Ok(())
}

impl Tx<'_> {
    fn creatures(&mut self) -> Result<&mut Creatures, Refusal> {
        match self.s.creatures.as_mut() {
            Some(all) => Ok(Arc::make_mut(all)),
            None => said("This world has no creatures: add a family first"),
        }
    }

    fn undone(&mut self, undone: Undone) {
        self.b.undo.push(Undo::Creatures(undone));
    }

    fn number(&mut self) -> Result<u64, Refusal> {
        let all = self.creatures()?;
        let was = all.numbers;
        all.numbers += 1;
        self.undone(Undone::Number(was));
        Ok(was + 1)
    }

    pub(super) fn creature(&self, who: u32) -> Result<Arc<Creature>, Refusal> {
        let found = self.s.creatures.as_ref().and_then(|c| c.all.get(&who));
        match found {
            Some(creature) => Ok(creature.clone()),
            None => said(format!(
                "{} is no creature: only members of a family have a body that grows",
                self.s.entities[who as usize].name
            )),
        }
    }

    /// Writes somebody's body down and everything rules read about it.
    fn keep(&mut self, who: u32, creature: Creature) -> Result<(), Refusal> {
        let ready = self.ready(creature.family, creature.version)?;
        let fields = self.rules.creatures.fields(&ready, &creature);
        let was = self.creatures()?.all.insert(who, Arc::new(creature));
        self.undone(Undone::One(who, was));
        for (field, value) in fields {
            let entity = self.s.change(who);
            if field_of(&entity.fields, field).map(Datum::number) == Some(value) {
                continue;
            }
            let was = put_field(&mut entity.fields, field, Some(Datum::Number(value)));
            self.b
                .undo
                .push(Undo::Field(Holder::Entity(who), field, was));
        }
        self.touch(Holder::Entity(who));
        Ok(())
    }

    fn ready(&self, family: u32, version: u32) -> Result<Arc<Ready>, Refusal> {
        match self.rules.creatures.ready.get(&(family, version)) {
            Some(ready) => Ok(ready.clone()),
            None => said("Its recipe isn't there any more: restore the save it came from"),
        }
    }

    fn family(&self, family: u32) -> Result<Family, Refusal> {
        match self.rules.creatures.families.get(&family) {
            Some(found) => Ok(found.clone()),
            None => said("Its family isn't in the project any more: nobody is born to it"),
        }
    }

    fn told(&mut self, who: u32, what: Bodily) {
        self.b.changes.push(Change::Body { who, what });
    }

    // ── Births ──────────────────────────────────────────────────────────

    /// The first of a line, straight from its recipe.
    pub(super) fn hatch(
        &mut self,
        family: u32,
        from: Option<Holder>,
        id: Option<&Id>,
        name: &str,
    ) -> Result<(), Refusal> {
        let line = &self.creatures()?.lines[family as usize];
        let version = line.versions.len() as u32 - 1;
        let genes = line.versions[version as usize].recipe.genes();
        let pays = match from {
            None => Vec::new(),
            Some(Holder::Region(region)) => vec![Payer::Region(region)],
            Some(Holder::Entity(who)) => vec![Payer::Creature(who)],
        };
        let name = self.fill(name);
        self.expect(Born {
            family,
            version,
            genes,
            parents: Vec::new(),
            generation: 0,
            nth: 0,
            event: self.event(),
            pays,
            id: id.map(|id| id.as_str().to_string()).unwrap_or_default(),
            name,
        })
    }

    /// What this event is called, for a birth's dice.
    fn event(&self) -> (u64, u64) {
        match self.start.cause {
            Some(cause) => (u64::from(cause.from), cause.number),
            None => (
                self.s.tables.regions.get(self.start.region).stable_hash(),
                (self.start.key.tick as u64) << 16 | u64::from(self.start.key.round),
            ),
        }
    }

    fn able(&self, who: u32, creature: &Creature, ready: &Ready) -> Result<(), Refusal> {
        let name = &self.s.entities[who as usize].name;
        let need = i64::from(ready.recipe.breeding.grown);
        if creature.grown() < need {
            return said(format!(
                "{name} is {} percent grown and needs {need} to have young",
                creature.grown()
            ));
        }
        let rest = ready.recipe.breeding.rest;
        if let Some(bred) = creature.bred
            && self.tick() - bred < rest
        {
            return said(format!(
                "{name} rests {} more ticks before it has young again",
                rest - (self.tick() - bred)
            ));
        }
        Ok(())
    }

    /// Somebody has young, alone or with another.
    pub(super) fn breed(&mut self, who: &Whom, with: Option<&Whom>) -> Result<(), Refusal> {
        let who = self.present(who)?;
        let first = self.creature(who)?;
        let ready = self.ready(first.family, first.version)?;
        self.able(who, &first, &ready)?;
        self.drop_stale(&first)?;
        let mut birth = Birth {
            seed: self.s.seed,
            event: self.event(),
            parent: self.s.entities[who as usize].id.stable_hash(),
            nth: u64::from(first.children),
        };
        let other = match with {
            Some(with) => {
                let other = self.present(with)?;
                if other == who {
                    return said("It can't be both parents: name another, or leave with empty");
                }
                Some(other)
            }
            None if ready.recipe.breeding.parents == 2 => {
                let here = self.s.regions[self.start.region as usize].here.clone();
                let able: Vec<u32> = here
                    .into_iter()
                    .filter(|other| *other != who)
                    .filter(|other| {
                        self.creature(*other).is_ok_and(|c| {
                            c.family == first.family
                                && self
                                    .ready(c.family, c.version)
                                    .is_ok_and(|r| self.able(*other, &c, &r).is_ok())
                        })
                    })
                    .collect();
                if able.is_empty() {
                    return said(format!(
                        "{} has nobody grown of its family here to have young with",
                        self.s.entities[who as usize].name
                    ));
                }
                Some(able[birth.one_of(able.len())])
            }
            None => None,
        };
        // A child is born under its first parent's recipe.
        let recipe = ready.recipe.clone();
        let mut parents = vec![Parent {
            who,
            revision: first.revision,
            version: first.version,
        }];
        let mut generation = first.generation;
        let mut pays = vec![Payer::Creature(who)];
        let second = match other {
            Some(other) => {
                let second = self.creature(other)?;
                if second.family != first.family {
                    return said("They are of two families: young need parents of one");
                }
                let theirs = self.ready(second.family, second.version)?;
                self.able(other, &second, &theirs)?;
                parents.push(Parent {
                    who: other,
                    revision: second.revision,
                    version: second.version,
                });
                generation = generation.max(second.generation);
                pays.push(Payer::Creature(other));
                Some(heredity::carried(&theirs.recipe, &second.genes, &recipe))
            }
            None => None,
        };
        birth.parent ^= other.map_or(0, |o| {
            self.s.entities[o as usize].id.stable_hash().rotate_left(1)
        });
        let genes = heredity::child(&recipe, &birth, &first.genes, second.as_deref());
        self.expect(Born {
            family: first.family,
            version: first.version,
            genes,
            parents,
            generation: generation + 1,
            nth: first.children,
            event: birth.event,
            pays,
            id: String::new(),
            name: String::new(),
        })
    }

    /// Bears it now, or has it wait for a real body.
    fn expect(&mut self, born: Born) -> Result<(), Refusal> {
        let family = self.family(born.family)?;
        if family.body == BodyNeed::Record {
            return self.bear(born).map(drop);
        }
        // Everything that can be told now is, so nobody waits in vain.
        self.room_for(&born, &family)?;
        self.pay(&born, true)?;
        self.want(Wanted::Birth(born))
    }

    fn want(&mut self, what: Wanted) -> Result<(), Refusal> {
        let (since, region) = (self.tick(), self.start.region);
        if self.creatures()?.wants.len() >= MOST_WANTS {
            return said("Too many wait for a real body already: look again later");
        }
        let at = self.number()?;
        let whose = match &what {
            Wanted::Part { who, .. } => Some(*who),
            Wanted::Birth(born) => born.parents.first().map(|p| p.who),
        };
        let want = Want {
            since,
            region,
            what,
        };
        self.creatures()?.wants.insert(at, want);
        self.undone(Undone::Want(at, None));
        if let Some(who) = whose {
            let mut creature = (*self.creature(who)?).clone();
            creature.want = Some(at);
            self.keep(who, creature)?;
        }
        Ok(())
    }

    /// Refuses while somebody waits for a body already, and lets go of a
    /// want nobody answered.
    fn drop_stale(&mut self, creature: &Creature) -> Result<(), Refusal> {
        let Some(at) = creature.want else {
            return Ok(());
        };
        let since = self.creatures()?.wants.get(&at).map(|w| w.since);
        if since.is_some_and(|since| self.tick() - since < PATIENCE) {
            return said("It waits for a real body already: be near it");
        }
        self.unwant(at)
    }

    fn unwant(&mut self, at: u64) -> Result<(), Refusal> {
        let Some(want) = self.creatures()?.wants.remove(&at) else {
            return Ok(());
        };
        let whose = match &want.what {
            Wanted::Part { who, .. } => Some(*who),
            Wanted::Birth(born) => born.parents.first().map(|p| p.who),
        };
        self.undone(Undone::Want(at, Some(want.into())));
        if let Some(who) = whose
            && let Ok(creature) = self.creature(who)
            && creature.want == Some(at)
        {
            let mut creature = (*creature).clone();
            creature.want = None;
            self.keep(who, creature)?;
        }
        Ok(())
    }

    fn room_for(&mut self, born: &Born, family: &Family) -> Result<(), Refusal> {
        let gone = |who: u32| matches!(self.s.entities[who as usize].place, Place::Gone(_));
        let Some(all) = &self.s.creatures else {
            return said("This world has no creatures: add a family first");
        };
        let (mut alive, mut kin) = (0, 0);
        for (who, creature) in &all.all {
            if !gone(*who) {
                alive += 1;
                kin += u32::from(creature.family == born.family);
            }
        }
        if kin >= family.most {
            return said(format!(
                "There are {kin} of its family and {} is the most: raise it, or have fewer",
                family.most
            ));
        }
        if alive >= self.rules.creatures.most_alive {
            return said(format!(
                "There are {alive} creatures and {} is the most at once: raise it, or have fewer",
                self.rules.creatures.most_alive
            ));
        }
        for parent in &born.parents {
            if gone(parent.who) {
                return Err(Refusal::Gone { who: parent.who });
            }
        }
        Ok(())
    }

    /// Takes what a birth costs, shared between who pays, and answers what
    /// it came to. `only_ask` takes nothing.
    fn pay(&mut self, born: &Born, only_ask: bool) -> Result<Vec<(u32, i64)>, Refusal> {
        let ready = self.ready(born.family, born.version)?;
        let root = ready.recipe.part(&ready.recipe.root).unwrap_or(0);
        let cost = ready.costs[root].clone();
        for (resource, much) in &cost {
            if born.pays.is_empty() {
                if !only_ask {
                    let before = self.s.ledger.made[*resource as usize];
                    self.s.ledger.made[*resource as usize] =
                        before.checked_add(*much).ok_or(Refusal::TooBig)?;
                    self.b.undo.push(Undo::Made(*resource, *much));
                }
                continue;
            }
            let many = born.pays.len() as i64;
            for (at, payer) in born.pays.iter().enumerate() {
                // The first pays what doesn't divide.
                let share = much / many + i64::from((at as i64) < much % many);
                let of = match payer {
                    Payer::Region(region) => Holder::Region(*region),
                    Payer::Creature(who) => Holder::Entity(*who),
                };
                let has = self.stock(of, *resource);
                if has < share {
                    return Err(Refusal::Short {
                        of,
                        resource: *resource,
                        has,
                        needs: share,
                    });
                }
                if !only_ask {
                    self.take(of, *resource, share, false)?;
                }
            }
        }
        Ok(cost)
    }

    fn bear(&mut self, born: Born) -> Result<u32, Refusal> {
        let family = self.family(born.family)?;
        self.room_for(&born, &family)?;
        let ready = self.ready(born.family, born.version)?;
        let plan = match Plan::grown(&ready.recipe, &born.genes) {
            Ok(plan) => Arc::new(plan),
            Err(why) => return said(why),
        };
        self.forget_one()?;
        let holds = self.pay(&born, false)?;
        let id = match born.id.as_str() {
            "" => None,
            id => Some(Id::parse(id).map_err(Refusal::Said)?),
        };
        let who = self.s.entities.len() as u32;
        self.spawn(family.kind, id.as_ref(), &born.name)?;
        for (at, parent) in born.parents.iter().enumerate() {
            let mut creature = (*self.creature(parent.who)?).clone();
            creature.children += u32::from(at == 0);
            creature.bred = Some(self.tick());
            self.keep(parent.who, creature)?;
        }
        let health = ready.recipe.parts[plan.parts[0].part].health;
        self.keep(
            who,
            Creature {
                family: born.family,
                version: born.version,
                genes: born.genes,
                generation: born.generation,
                nth: born.nth,
                event: born.event,
                children: 0,
                revision: 1,
                parts: vec![Part {
                    path: String::new(),
                    number: 1,
                    health,
                    holds,
                }],
                next_part: 2,
                lost: Default::default(),
                bred: None,
                want: None,
                balked: None,
                plan,
                parents: born.parents.clone(),
            },
        )?;
        self.told(
            who,
            Bodily::Born {
                parents: born.parents.iter().map(|p| p.who).collect(),
            },
        );
        Ok(who)
    }

    /// Keeps the records within their limit by letting go of the oldest that
    /// is gone and has no child on record.
    fn forget_one(&mut self) -> Result<(), Refusal> {
        let most = self.rules.creatures.records;
        let all = self.s.creatures.as_ref().expect("checked");
        if all.all.len() < most {
            return Ok(());
        }
        let parents: std::collections::BTreeSet<u32> = all
            .all
            .values()
            .flat_map(|c| c.parents.iter().map(|p| p.who))
            .collect();
        let oldest = all.all.iter().find(|(who, _)| {
            matches!(self.s.entities[**who as usize].place, Place::Gone(_))
                && !parents.contains(who)
        });
        let Some((who, creature)) = oldest.map(|(who, c)| (*who, c.clone())) else {
            return said(format!(
                "Its {most} records are full of living lines: raise the limit"
            ));
        };
        let all = self.creatures()?;
        all.all.remove(&who);
        all.lines[creature.family as usize].forgotten += 1;
        let family = creature.family;
        self.undone(Undone::One(who, Some(creature)));
        self.undone(Undone::Forgotten(family));
        Ok(())
    }

    // ── Growing ─────────────────────────────────────────────────────────

    /// The next parts of the body, up to so many. What it has now decides
    /// all of them: a part grown here holds up nothing until next time.
    pub(super) fn grow(&mut self, who: &Whom, many: i64, again: bool) -> Result<(), Refusal> {
        let who = self.somebody(who)?;
        let before = self.creature(who)?;
        let ready = self.ready(before.family, before.version)?;
        let real = match self.family(before.family) {
            Ok(family) => family.body == BodyNeed::Real,
            Err(_) => false,
        };
        if real && before.want.is_some() {
            return self.drop_stale(&before);
        }
        let mut now = (*before).clone();
        let mut grew = Vec::new();
        for (at, part) in before.plan.parts.iter().enumerate() {
            if grew.len() as i64 >= many {
                break;
            }
            let Some(parent) = part.parent else { continue };
            let lost = before.lost.get(&part.path).copied().unwrap_or(0);
            if before.part(&part.path).is_some()
                || before.part(&before.plan.parts[parent].path).is_none()
                || (lost > 0) != again
                || lost > ready.recipe.parts[part.part].regrows
            {
                continue;
            }
            if let Some(balked) = &before.balked
                && balked.path == part.path
                && (balked.times >= TRIES
                    || self.tick() - balked.tick < i64::from(balked.times) * 20)
            {
                continue;
            }
            if !self.allows(&ready, who, part)? {
                continue;
            }
            // The next one in line is saved up for, not passed over.
            let cost = &ready.costs[part.part];
            for (resource, much) in cost {
                let has = self.stock(Holder::Entity(who), *resource);
                if has < *much {
                    if grew.is_empty() {
                        return Err(Refusal::Short {
                            of: Holder::Entity(who),
                            resource: *resource,
                            has,
                            needs: *much,
                        });
                    }
                    return self.grown(who, now, grew, again);
                }
            }
            if real {
                return self.want(Wanted::Part {
                    who,
                    revision: before.revision,
                    path: part.path.clone(),
                });
            }
            self.add_part(who, &mut now, &ready, at)?;
            grew.push(part.path.clone());
        }
        self.grown(who, now, grew, again)
    }

    fn grown(
        &mut self,
        who: u32,
        mut now: Creature,
        grew: Vec<String>,
        again: bool,
    ) -> Result<(), Refusal> {
        if grew.is_empty() {
            return Ok(());
        }
        now.revision += 1;
        now.balked = None;
        self.keep(who, now)?;
        self.told(who, Bodily::Grew { parts: grew, again });
        Ok(())
    }

    fn add_part(
        &mut self,
        who: u32,
        now: &mut Creature,
        ready: &Ready,
        at: usize,
    ) -> Result<(), Refusal> {
        let part = &now.plan.parts[at];
        let holds = ready.costs[part.part].clone();
        for (resource, much) in &holds {
            self.take(Holder::Entity(who), *resource, *much, false)?;
        }
        let part = Part {
            path: part.path.clone(),
            number: now.next_part,
            health: ready.recipe.parts[part.part].health,
            holds,
        };
        now.next_part += 1;
        now.parts.push(part);
        Ok(())
    }

    /// Whether its slot lets it grow now, where it is.
    fn allows(
        &mut self,
        ready: &Ready,
        who: u32,
        part: &crate::creature::plan::Grown,
    ) -> Result<bool, Refusal> {
        let Some(when) = part
            .slot
            .and_then(|(on, slot)| ready.when[on][slot].clone())
        else {
            return Ok(true);
        };
        let (them, amount) = (self.start.them, self.start.amount);
        self.start.them = Some(who);
        self.start.amount = i64::from(part.nth);
        let region = self.start.region;
        // On the road there is no light and no soil to speak of: it grows by
        // where it lives.
        if let Place::In(at) = self.s.entities[who as usize].place {
            self.start.region = at;
        }
        let holds = self.eval(&when);
        (self.start.them, self.start.amount) = (them, amount);
        self.start.region = region;
        Ok(holds? != 0)
    }

    /// Makes hurt parts whole again, for a share of what they cost, then
    /// grows lost ones back.
    pub(super) fn mend(&mut self, who: &Whom, amount: i64) -> Result<(), Refusal> {
        let at = self.somebody(who)?;
        let before = self.creature(at)?;
        let ready = self.ready(before.family, before.version)?;
        let mut left = amount;
        let mut now = (*before).clone();
        let mut mended = Vec::new();
        for part in &mut now.parts {
            let place = before.plan.find(&part.path).expect("checked");
            let spec = before.plan.parts[place].part;
            let whole = ready.recipe.parts[spec].health;
            let by = (whole - part.health).min(left);
            if by <= 0 {
                continue;
            }
            for (resource, much) in &ready.costs[spec] {
                let share = i128::from(*much) * i128::from(by);
                let share = (share + i128::from(whole) - 1) / i128::from(whole);
                self.consume(Holder::Entity(at), *resource, share as i64, false)?;
            }
            part.health += by;
            left -= by;
            mended.push(part.path.clone());
        }
        if !mended.is_empty() {
            self.keep(at, now)?;
            self.told(at, Bodily::Mended { parts: mended });
        }
        if left > 0 {
            return self.grow(who, 1, true);
        }
        Ok(())
    }

    // ── Losing ──────────────────────────────────────────────────────────

    /// Hurts one part. What gives way takes everything that hangs off it
    /// along, and losing the first part is the end.
    pub(super) fn hurt(
        &mut self,
        who: &Whom,
        limb: &Limb,
        amount: i64,
        why: &str,
    ) -> Result<(), Refusal> {
        let who = self.somebody(who)?;
        let before = self.creature(who)?;
        let ready = self.ready(before.family, before.version)?;
        let role = |part: &Part| {
            let at = before.plan.find(&part.path).expect("checked");
            &ready.recipe.parts[before.plan.parts[at].part]
        };
        let could: Vec<usize> = before
            .parts
            .iter()
            .enumerate()
            .filter(|(_, part)| match limb {
                Limb::Any => !part.path.is_empty() || before.parts.len() == 1,
                Limb::Role(wanted) => role(part).role == *wanted,
                Limb::Named(name) => part.path == *name || role(part).id == *name,
                // One that has been lost since is somebody else's.
                Limb::Numbered(path, number) => part.path == *path && part.number == *number,
            })
            .map(|(at, _)| at)
            .collect();
        let hit = match could.len() {
            0 => {
                return said(format!(
                    "{} has no {} to hurt",
                    self.s.entities[who as usize].name,
                    limb.tell()
                ));
            }
            1 => could[0],
            many => could[self.dice().below(many as u64) as usize],
        };
        let mut now = (*before).clone();
        now.parts[hit].health -= amount;
        let path = now.parts[hit].path.clone();
        if now.parts[hit].health > 0 {
            self.keep(who, now)?;
            self.told(who, Bodily::Hurt { part: path, amount });
            return Ok(());
        }
        if path.is_empty() {
            let why = if why.is_empty() { "hurt" } else { why };
            // On the road it falls where it was going.
            if let Place::Road(_) = self.s.entities[who as usize].place {
                return Err(Refusal::Travelling { who });
            }
            return self.retire(who, why);
        }
        self.shed(who, now, |plan, at| {
            plan.hangs(at, plan.find(&path).expect("it had it"))
        })
    }

    /// Takes parts off somebody and leaves them lying there.
    fn shed(
        &mut self,
        who: u32,
        mut now: Creature,
        goes: impl Fn(&Plan, usize) -> bool,
    ) -> Result<(), Refusal> {
        let plan = now.plan.clone();
        let (gone, stay): (Vec<Part>, Vec<Part>) = std::mem::take(&mut now.parts)
            .into_iter()
            .partition(|part| goes(&plan, plan.find(&part.path).expect("checked")));
        now.parts = stay;
        for part in &gone {
            *now.lost.entry(part.path.clone()).or_default() += 1;
        }
        now.revision += 1;
        now.balked = None;
        let lost: Vec<String> = gone.iter().map(|p| p.path.clone()).collect();
        self.lay_down(who, &gone)?;
        let want = now.want;
        self.keep(who, now)?;
        if let Some(at) = want {
            self.unwant(at)?;
        }
        self.told(who, Bodily::Lost { parts: lost });
        Ok(())
    }

    /// Everything these parts held lies in the region from now on.
    fn lay_down(&mut self, who: u32, gone: &[Part]) -> Result<(), Refusal> {
        let mut holds = Vec::new();
        for part in gone {
            add_up(&mut holds, &part.holds)?;
        }
        if holds.is_empty() {
            return Ok(());
        }
        if self.creatures()?.remains.len() >= MOST_REMAINS {
            return said(
                "Too much lies about already: have a rule salvage remains before more falls off",
            );
        }
        let region = match self.s.entities[who as usize].place {
            Place::In(at) | Place::Gone(at) => at,
            Place::Road(_) => self.start.region,
        };
        let at = self.number()?;
        let remains = Remains {
            region,
            tick: self.tick(),
            who,
            parts: gone.iter().map(|p| (p.path.clone(), p.number)).collect(),
            holds,
        };
        self.creatures()?.remains.insert(at, remains);
        self.undone(Undone::Remains(at));
        self.touch(Holder::Region(region));
        Ok(())
    }

    /// Somebody is gone for good. Their body stays behind, and nothing waits
    /// for them any more.
    pub(super) fn lay_to_rest(&mut self, who: u32) -> Result<(), Refusal> {
        let Some(creature) = self.s.creatures.as_ref().and_then(|c| c.all.get(&who)) else {
            return Ok(());
        };
        let mut now = (**creature).clone();
        let gone = std::mem::take(&mut now.parts);
        now.revision += 1;
        self.lay_down(who, &gone)?;
        let want = now.want;
        self.keep(who, now)?;
        match want {
            Some(at) => self.unwant(at),
            None => Ok(()),
        }
    }

    /// Takes up what lies in the region, oldest first, up to so many heaps.
    pub(super) fn salvage(&mut self, many: i64, to: &Whom) -> Result<(), Refusal> {
        let to = self.near(to)?;
        let here = self.start.region;
        let found: Vec<u64> = self
            .creatures()?
            .remains
            .iter()
            .filter(|(_, r)| r.region == here)
            .map(|(at, _)| *at)
            .take(many.max(0) as usize)
            .collect();
        for at in found {
            let heap = self.creatures()?.remains[&at].clone();
            for (resource, much) in &heap.holds {
                if self.room(to, *resource) < *much {
                    return Err(Refusal::NoRoom {
                        region: here,
                        resource: *resource,
                    });
                }
                let has = self.stock(to, *resource);
                self.put(
                    to,
                    *resource,
                    has.checked_add(*much).ok_or(Refusal::TooBig)?,
                );
            }
            self.creatures()?.remains.remove(&at);
            self.told(
                heap.who,
                Bodily::Salvaged {
                    what: sum_up(&self.s.tables, &heap.holds),
                },
            );
            self.undone(Undone::Taken(at, heap.into()));
        }
        Ok(())
    }

    /// Goes over to its family's recipe as it is now. Parts whose place and
    /// kind are still there stay the same parts. The rest is shed.
    pub(super) fn remodel(&mut self, who: &Whom) -> Result<(), Refusal> {
        let who = self.somebody(who)?;
        let before = self.creature(who)?;
        let line = &self.creatures()?.lines[before.family as usize];
        let version = line.versions.len() as u32 - 1;
        if version == before.version {
            return Ok(());
        }
        let old = self.ready(before.family, before.version)?;
        let new = self.ready(before.family, version)?;
        let genes = heredity::carried(&old.recipe, &before.genes, &new.recipe);
        let plan = match Plan::grown(&new.recipe, &genes) {
            Ok(plan) => Arc::new(plan),
            Err(why) => return said(why),
        };
        let mut now = (*before).clone();
        let mut there: Vec<usize> = Vec::new();
        let mut stay = Vec::new();
        let mut gone = Vec::new();
        for mut part in std::mem::take(&mut now.parts) {
            let was = before.plan.find(&part.path).expect("checked");
            let id = &old.recipe.parts[before.plan.parts[was].part].id;
            let at = plan.find(&part.path).filter(|at| {
                let next = &plan.parts[*at];
                new.recipe.parts[next.part].id == *id
                    && next.parent.is_none_or(|p| there.contains(&p))
            });
            match at {
                Some(at) => {
                    there.push(at);
                    part.health = part
                        .health
                        .min(new.recipe.parts[plan.parts[at].part].health);
                    stay.push(part);
                }
                None => gone.push(part),
            }
        }
        if stay.is_empty() {
            return said("Its new recipe begins with another part: it can't go over to it");
        }
        now.parts = stay;
        (now.version, now.genes, now.plan) = (version, genes, plan);
        now.lost.clear();
        now.balked = None;
        now.revision += 1;
        self.lay_down(who, &gone)?;
        let want = now.want;
        self.keep(who, now)?;
        if let Some(at) = want {
            self.unwant(at)?;
        }
        self.told(who, Bodily::Remodelled { version });
        Ok(())
    }

    // ── Real bodies ─────────────────────────────────────────────────────

    /// Physics holds the body for this want. It happens now, if everything
    /// is still as it was.
    pub(super) fn admit(&mut self, at: u64) -> Result<(), Refusal> {
        let Some(want) = self.creatures()?.wants.get(&at).cloned() else {
            return Err(Refusal::Stale);
        };
        match want.what {
            Wanted::Birth(born) => {
                for parent in &born.parents {
                    let now = self.creature(parent.who)?;
                    let same = now.want == Some(at) || parent.who != born.parents[0].who;
                    let here = self.s.entities[parent.who as usize].place == Place::In(want.region);
                    if now.revision != parent.revision || !same || !here {
                        return Err(Refusal::Stale);
                    }
                }
                self.unwant(at)?;
                self.bear(born).map(drop)
            }
            Wanted::Part {
                who,
                revision,
                path,
            } => {
                let before = self.creature(who)?;
                if before.revision != revision || before.want != Some(at) {
                    return Err(Refusal::Stale);
                }
                let ready = self.ready(before.family, before.version)?;
                let place = before.plan.find(&path).ok_or(Refusal::Stale)?;
                self.unwant(at)?;
                let mut now = (*before).clone();
                now.want = None;
                let again = now.lost.contains_key(&path);
                self.add_part(who, &mut now, &ready, place)?;
                self.grown(who, now, vec![path], again)
            }
        }
    }

    /// Physics wouldn't have it. Nothing was paid.
    pub(super) fn balk(&mut self, at: u64, why: &str) -> Result<(), Refusal> {
        let Some(want) = self.creatures()?.wants.get(&at).cloned() else {
            return Err(Refusal::Stale);
        };
        self.unwant(at)?;
        if let Wanted::Part { who, path, .. } = want.what {
            let mut now = (*self.creature(who)?).clone();
            let times = now
                .balked
                .as_ref()
                .filter(|b| b.path == path)
                .map_or(0, |b| b.times);
            now.balked = Some(Balked {
                path: path.clone(),
                why: why.to_string(),
                times: times + 1,
                tick: self.tick(),
            });
            self.keep(who, now)?;
            self.told(
                who,
                Bodily::Balked {
                    part: path,
                    why: why.to_string(),
                },
            );
        } else {
            self.note(&format!("Nobody was born: {why}"));
        }
        Ok(())
    }

    pub(super) fn undo_creatures(&mut self, undone: Undone) {
        let Some(all) = self.s.creatures.as_mut().map(Arc::make_mut) else {
            return;
        };
        match undone {
            Undone::One(who, Some(was)) => {
                all.all.insert(who, was);
            }
            Undone::One(who, None) => {
                all.all.remove(&who);
            }
            Undone::Remains(at) => {
                all.remains.remove(&at);
            }
            Undone::Taken(at, was) => {
                all.remains.insert(at, *was);
            }
            Undone::Want(at, None) => {
                all.wants.remove(&at);
            }
            Undone::Want(at, Some(was)) => {
                all.wants.insert(at, *was);
            }
            Undone::Number(was) => all.numbers = was,
            Undone::Forgotten(family) => all.lines[family as usize].forgotten -= 1,
        }
    }

    /// Whether a field says something about somebody's body, which only
    /// their body changes.
    pub(super) fn is_bodily(&self, of: Holder, field: u32) -> bool {
        match of {
            Holder::Entity(who) => {
                self.rules.creatures.reserved.contains(&field)
                    && self
                        .s
                        .creatures
                        .as_ref()
                        .is_some_and(|c| c.all.contains_key(&who))
            }
            Holder::Region(_) => false,
        }
    }
}

/// Which roles rules can count, by the field that says so.
pub(in crate::living) fn role_field(role: Role) -> String {
    match role {
        Role::Foot => "feet".into(),
        Role::Leaf => "leaves".into(),
        role => format!("{}s", role.word()),
    }
}
