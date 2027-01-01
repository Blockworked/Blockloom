//! Creatures in the editor. A family is part of the project's living world,
//! and every edit of one is an undo step of it. Variants are worked out on a
//! copy and kept here until somebody takes one or turns it down: nothing of
//! them is in the project before that.

use super::{auto_save, emit, lock, project_dir, push_undo, set_living_world, sync_runtime};
use crate::AppHandle;
use crate::state::{AppState, SharedState};
use blockloom_core::components::ActorComponent;
use blockloom_core::creature::body::{self, Making};
use blockloom_core::creature::draw::outlines;
use blockloom_core::creature::plan::{Plan, Quat, Vec3};
use blockloom_core::creature::propose::{self, Finding, Is, Offer, Wish};
use blockloom_core::creature::recipe::{Family, Recipe, is_name};
use blockloom_core::creature::starters::{Starter, Stuff};
use blockloom_core::creature::{settle, wardrobe};
use blockloom_core::living::LivingSpec;
use blockloom_core::physics::spec::ColliderSpec;
use blockloom_core::project::Project;
use blockloom_core::scene::{Mode, Visual};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

const NO_PROJECT: &str = "No project is open: open or create one on the Dashboard";
const GONE: &str = "That variant is gone: ask for some again";
const MOVED_ON: &str = "The family changed meanwhile: look at it again, then change it";
/// Variants kept at once, all families together.
const KEPT: usize = 24;
/// Turned down ones remembered, so they aren't offered again.
const REFUSED: usize = 512;

/// What the panel works on and nobody took yet.
#[derive(Debug, Default)]
pub(crate) struct Nursery {
    offers: Vec<(String, Offer)>,
    /// The recipe they were for, and their genes.
    refused: Vec<(String, Vec<i64>)>,
}

/// What is wrong with the creatures of a project, for the Problems panel.
/// The rest comes with the living world's own.
pub(crate) fn troubles(project: &Project, dir: Option<&Path>) -> Vec<(&'static str, String)> {
    let Some(creatures) = &project.living.creatures else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let wardrobe = wardrobe::open(dir);
    for family in &creatures.families {
        for (part, why) in body::fitting(family, &*wardrobe) {
            let line = format!("{}: {part} shows its plain shape. {why}", family.title());
            out.push(("warning", line));
        }
        for part in family.recipe.parts.iter().filter(|p| !p.look.is_empty()) {
            let look = part.look.trim();
            let worn = (project.scenes.iter())
                .flat_map(|s| &s.actors)
                .any(|a| a.id == look || a.name.eq_ignore_ascii_case(look));
            if !worn {
                out.push((
                    "warning",
                    format!(
                        "{}: {} looks like \"{look}\", which is no actor: it shows its plain shape. Pick one that is there",
                        family.title(),
                        part.title()
                    ),
                ));
            }
        }
    }
    let flat = project.scenes.iter().all(|s| s.world.mode != Mode::ThreeD);
    if flat && project.living.enabled && !creatures.families.is_empty() {
        out.push((
            "warning",
            "Creatures only have bodies in 3D scenes: here they live on in the living world, unseen"
                .into(),
        ));
    }
    out
}

fn family_of<'a>(spec: &'a LivingSpec, id: &str) -> Result<&'a Family, String> {
    let families = spec.creatures.as_ref().map_or(&[][..], |c| &c.families);
    families
        .iter()
        .find(|f| f.id == id)
        .ok_or_else(|| format!("There is no family \"{id}\": make one, or pick one that is there"))
}

/// One undoable edit of the living world, checked like any other.
fn edit<T>(
    state: &SharedState,
    app: &AppHandle,
    change: impl FnOnce(&mut LivingSpec) -> Result<T, String>,
) -> Result<(T, Vec<String>), String> {
    let (old, path) = {
        let s = lock(state)?;
        let project = s.project().ok_or(NO_PROJECT)?;
        (project.living.clone(), project_dir(&s)?)
    };
    let mut next = old.clone();
    let out = change(&mut next)?;
    let path = path.to_string_lossy().into_owned();
    let check = set_living_world(state, app, next, Some((path, old)))?;
    Ok((out, check.warnings))
}

/// `create-creature-family`: a family from a starter, with whatever it needs to
/// live that isn't there yet.
pub(crate) fn create_family(
    state: &SharedState,
    app: &AppHandle,
    starter: Option<String>,
    name: Option<String>,
    region: Option<String>,
    stuff: Option<[String; 3]>,
) -> Result<Value, String> {
    let starter = match starter.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        None => Starter::Crawler,
        Some(text) => Starter::named(text).ok_or_else(|| {
            let all: Vec<&str> = Starter::ALL.iter().map(|k| k.name()).collect();
            format!("There is no starter \"{text}\": pick {}", all.join(", "))
        })?,
    };
    let name = name.filter(|n| !n.trim().is_empty());
    let name = name.unwrap_or_else(|| starter.name().to_string());
    let stuff = stuff.map_or_else(Stuff::default, |[food, hard, feeder]| Stuff {
        food,
        hard,
        feeder,
    });
    let region = region.filter(|r| !r.trim().is_empty());
    let (id, warnings) = edit(state, app, |spec| {
        settle::settle(spec, starter, &name, &stuff, region.as_deref())
    })?;
    Ok(json!({"family": id, "warnings": warnings}))
}

/// `edit-creature-family`: the whole family at once, made from the one with
/// that mark. Nobody who is alive changes: newcomers do.
pub(crate) fn edit_family(
    state: &SharedState,
    app: &AppHandle,
    id: String,
    family: Value,
    was: Option<String>,
) -> Result<Value, String> {
    let next: Family =
        serde_json::from_value(family).map_err(|e| format!("That family can't be read: {e}"))?;
    let token = next.mark();
    let ((), warnings) = edit(state, app, |spec| {
        let old = family_of(spec, &id)?;
        if was.is_some_and(|was| was != old.mark()) {
            return Err(MOVED_ON.into());
        }
        if next.id != id {
            return Err("A family keeps its id: change its name instead".into());
        }
        let creatures = spec.creatures.as_mut().ok_or(GONE)?;
        for family in creatures.families.iter_mut().filter(|f| f.id == id) {
            *family = next.clone();
        }
        Ok(())
    })?;
    Ok(json!({"mark": token, "warnings": warnings}))
}

/// `remove-creature-family`: the family and the rules that are only for its
/// kind. Its kind stays when something else speaks of it.
pub(crate) fn remove_family(
    state: &SharedState,
    app: &AppHandle,
    id: String,
) -> Result<(), String> {
    edit(state, app, |spec| {
        let kind = family_of(spec, &id)?.kind.clone();
        let creatures = spec.creatures.as_mut().ok_or(GONE)?;
        creatures.families.retain(|f| f.id != id);
        let shared = creatures.families.iter().any(|f| f.kind == kind);
        if creatures.families.is_empty() {
            spec.creatures = None;
        }
        if !shared {
            let mine = format!("{id}_");
            spec.rules
                .retain(|r| !(r.each == kind || r.id.starts_with(&mine)));
            if !spec.entities.iter().any(|e| e.kind == kind) {
                spec.kinds.retain(|k| k.id != kind);
            }
        }
        Ok(())
    })?;
    lock(state)?.creatures.offers.retain(|(of, _)| *of != id);
    Ok(())
}

fn say(findings: &[Finding]) -> Value {
    json!(findings)
}

fn ok(findings: &[Finding]) -> bool {
    findings.iter().all(|f| f.is != Is::Fail)
}

/// The parts a body with these genes grows, in the order it grows them, and
/// how it looks.
fn body(recipe: &Recipe, genes: &[i64]) -> (Value, Value) {
    let Ok(plan) = Plan::grown(recipe, genes) else {
        return (json!([]), json!([]));
    };
    let parts: Vec<Value> = (plan.parts.iter())
        .map(|p| {
            let spec = &recipe.parts[p.part];
            json!({"path": p.path, "part": spec.id, "title": spec.title(), "role": spec.role, "size": p.size})
        })
        .collect();
    (json!(parts), json!(outlines(recipe, &plan, None, 35.0)))
}

/// `check-creature-family`: what is wrong with it, the body it grows and how
/// that measures up. Changes nothing.
pub(crate) fn check_family(state: &SharedState, id: String) -> Result<Value, String> {
    let s = lock(state)?;
    let project = s.project().ok_or(NO_PROJECT)?;
    let family = family_of(&project.living, &id)?;
    let place = format!("creature:{id}");
    let mut problems = Vec::new();
    let mut warnings = Vec::new();
    for problem in
        blockloom_core::creature::recipe::check(project.living.creatures.as_ref().ok_or(GONE)?)
    {
        if problem.place == place {
            let list = if problem.warning {
                &mut warnings
            } else {
                &mut problems
            };
            list.push(problem.message);
        }
    }
    let wardrobe = wardrobe::open(s.project_dir());
    let plain = body::fitting(family, &*wardrobe).into_iter();
    warnings.extend(plain.map(|(part, why)| format!("{part} shows its plain shape. {why}")));
    let genes = family.recipe.genes();
    let (measures, findings) = propose::look(&family.recipe, &genes, &[]);
    let (parts, outlines) = body(&family.recipe, &genes);
    Ok(json!({
        "family": id,
        "mark": family.mark(),
        "digest": family.recipe.digest(),
        "ok": problems.is_empty() && ok(&findings),
        "problems": problems,
        "warnings": warnings,
        "measures": measures,
        "findings": say(&findings),
        "parts": parts,
        "outlines": outlines,
        "offers": s.creatures.offers.iter().filter(|(of, _)| *of == id).map(|(_, o)| &o.id).collect::<Vec<_>>(),
    }))
}

fn told(family: &str, recipe: &Recipe, offer: &Offer) -> Value {
    let (parts, outlines) = body(recipe, &offer.genes);
    let genes: BTreeMap<&str, i64> = (recipe.genes.iter())
        .map(|g| g.id.as_str())
        .zip(offer.genes.iter().copied())
        .collect();
    json!({
        "id": offer.id,
        "family": family,
        "genes": genes,
        "changes": offer.changes,
        "measures": offer.measures,
        "findings": say(&offer.findings),
        "fits": offer.fits(),
        "stale": recipe.digest() != offer.from,
        "edited": !offer.untouched,
        "parts": parts,
        "outlines": outlines,
    })
}

/// The recipe a kept variant is for, if it is still the one it was made from.
fn kept(s: &AppState, offer: &str) -> Result<(Family, Offer), String> {
    let (of, offer) = (s.creatures.offers.iter())
        .find(|(_, o)| o.id == offer)
        .ok_or(GONE)?;
    let project = s.project().ok_or(NO_PROJECT)?;
    let family = family_of(&project.living, of)?;
    if family.recipe.digest() != offer.from {
        return Err("Its family changed since this variant was made: ask for some again".into());
    }
    Ok((family.clone(), offer.clone()))
}

/// `propose-creatures`: variants of a family that keep every limit, or why
/// there are none. Nothing is added to the project.
pub(crate) fn propose(state: &SharedState, id: String, wish: Wish) -> Result<Value, String> {
    let (family, refused) = {
        let s = lock(state)?;
        let project = s.project().ok_or(NO_PROJECT)?;
        let family = family_of(&project.living, &id)?.clone();
        let from = family.recipe.digest();
        let refused = s.creatures.refused.iter();
        let refused: Vec<Vec<i64>> = refused
            .filter(|(of, _)| *of == from)
            .map(|(_, genes)| genes.clone())
            .collect();
        (family, refused)
    };
    let found = propose::propose_but(&family.recipe, &wish, &refused)?;
    let list: Vec<Value> = (found.offers.iter())
        .map(|o| told(&id, &family.recipe, o))
        .collect();
    let mut s = lock(state)?;
    let offers = &mut s.creatures.offers;
    offers.retain(|(of, o)| *of != id && !found.offers.iter().any(|n| n.id == o.id));
    offers.extend(found.offers.into_iter().map(|o| (id.clone(), o)));
    let over = offers.len().saturating_sub(KEPT);
    offers.drain(..over);
    Ok(json!({"offers": list, "looked": found.looked, "failed": found.failed}))
}

/// `edit-creature-variant`: sets some of its genes by hand and looks at it
/// anew. It gets another id, since it is another one.
pub(crate) fn edit_offer(
    state: &SharedState,
    id: String,
    genes: BTreeMap<String, i64>,
) -> Result<Value, String> {
    let mut s = lock(state)?;
    let (family, old) = kept(&s, &id)?;
    let mut next = old.genes.clone();
    for (gene, value) in genes {
        let at = family
            .recipe
            .gene(&gene)
            .ok_or_else(|| format!("There is no gene \"{gene}\": pick one of the family's"))?;
        let spec = &family.recipe.genes[at];
        if spec.locked && value != spec.value {
            return Err(format!(
                "{} is locked: unlock it in the family first",
                spec.title()
            ));
        }
        if !(spec.least..=spec.most).contains(&value) {
            return Err(format!(
                "{} goes from {} to {}: pick a number in between",
                spec.title(),
                spec.least,
                spec.most
            ));
        }
        next[at] = value;
    }
    let mut offer = propose::offer(&family.recipe, &old.from, next, &[]);
    offer.untouched = false;
    let out = told(&family.id, &family.recipe, &offer);
    for (_, kept) in s.creatures.offers.iter_mut().filter(|(_, o)| o.id == id) {
        *kept = offer.clone();
    }
    Ok(out)
}

/// `reject-creature-variant`: it goes, and isn't offered again while the
/// family's recipe is as it is.
pub(crate) fn reject(state: &SharedState, id: String) -> Result<(), String> {
    let mut s = lock(state)?;
    let at = s.creatures.offers.iter().position(|(_, o)| o.id == id);
    let (_, offer) = s.creatures.offers.remove(at.ok_or(GONE)?);
    let refused = &mut s.creatures.refused;
    refused.push((offer.from, offer.genes));
    let over = refused.len().saturating_sub(REFUSED);
    refused.drain(..over);
    Ok(())
}

/// `adopt-creature-variant`: its genes become the family's own, or a new
/// family's. One undo step either way, and nobody alive changes.
pub(crate) fn adopt(
    state: &SharedState,
    app: &AppHandle,
    id: String,
    name: Option<String>,
) -> Result<Value, String> {
    let (family, offer) = kept(&*lock(state)?, &id)?;
    if !offer.fits() {
        let why = offer.findings.iter().find(|f| f.is == Is::Fail);
        let why = why.map_or(String::new(), |f| f.why.clone());
        return Err(format!("It can't be taken as it is: {why}"));
    }
    let name = name.filter(|n| !n.trim().is_empty());
    let (to, warnings) = edit(state, app, |spec| {
        // It is only for the recipe it was made from.
        let now = family_of(spec, &family.id)?;
        if now.recipe.digest() != offer.from {
            return Err(MOVED_ON.into());
        }
        let mut next = now.clone();
        for (gene, value) in next.recipe.genes.iter_mut().zip(&offer.genes) {
            gene.value = *value;
        }
        let creatures = spec.creatures.as_mut().ok_or(GONE)?;
        let Some(name) = &name else {
            for family in creatures.families.iter_mut().filter(|f| f.id == next.id) {
                family.recipe = next.recipe.clone();
            }
            return Ok(next.id);
        };
        // A family of its own, that lives by the same rules under its own
        // kind.
        let id = settle::family_id(spec, name)?;
        debug_assert!(is_name(&id));
        settle::branch(spec, &next, &id, name)?;
        Ok(id)
    })?;
    lock(state)?
        .creatures
        .offers
        .retain(|(_, o)| o.id != offer.id);
    Ok(json!({"family": to, "warnings": warnings}))
}

/// `place-creature`: a whole body of a family or a variant as ordinary
/// actors in the open scene. The living world knows nothing of it.
pub(crate) fn place(
    state: &SharedState,
    app: &AppHandle,
    family: Option<String>,
    variant: Option<String>,
    name: Option<String>,
    at: Option<[f32; 3]>,
    turn: Option<f32>,
) -> Result<Value, String> {
    let mut s = lock(state)?;
    let (family, genes) = pick(&s, family, variant)?;
    let project = s.project().ok_or(NO_PROJECT)?;
    if project.world.mode != Mode::ThreeD {
        return Err("Creatures are 3D: open or make a 3D scene".into());
    }
    let recipe = &family.recipe;
    let plan = Plan::grown(recipe, &genes)?;
    let mut scene = project.active_scene().clone();
    let title = family.title();
    let name = scene.unique_actor_name(name.as_deref().map_or(title.trim(), str::trim));
    let all: Vec<usize> = (0..plan.parts.len()).collect();
    let (version, wardrobe) = (recipe.digest(), wardrobe::open(s.project_dir()));
    let limbs = {
        let looks = |look: &str| {
            let mut actors = scene.actors.iter();
            let found = actors.find(|a| a.id == look || a.name.eq_ignore_ascii_case(look.trim()));
            found?.visual().cloned()
        };
        Making {
            recipe,
            plan: &plan,
            family: &family.id,
            name: &name,
            looks: &looks,
            wardrobe: &*wardrobe,
            version: &version,
            who: None,
            numbers: &[],
        }
        .whole(
            &all,
            Vec3::from(at.unwrap_or_default()),
            Quat::from_rotation_y(turn.unwrap_or(0.0).to_radians()),
        )
    };
    let mut plain: Vec<String> = limbs.iter().filter_map(|l| l.plain.clone()).collect();
    plain.sort_unstable();
    plain.dedup();
    let mut ids = Vec::new();
    for limb in limbs {
        let mut actor = limb.actor;
        // Its controller is what bumps. This only says how big a model without any
        // collider is until its file is in, so it is off.
        if limb.holder.is_none() && matches!(actor.visual(), Some(Visual::Model { .. })) {
            let mut collider = ColliderSpec::new(limb.solid);
            collider.enabled = false;
            (actor.components).insert(ActorComponent::Collider { collider });
        }
        actor.name = scene.unique_actor_name(&actor.name);
        ids.push(actor.id.clone());
        scene.actors.push(actor);
    }
    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        *project.active_scene_mut() = scene;
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(json!({"actor": ids.first(), "actors": ids, "warnings": plain}))
}

fn pick(
    s: &AppState,
    family: Option<String>,
    variant: Option<String>,
) -> Result<(Family, Vec<i64>), String> {
    match (family, variant) {
        (None, Some(variant)) => kept(s, &variant).map(|(family, offer)| (family, offer.genes)),
        (Some(id), None) => {
            let project = s.project().ok_or(NO_PROJECT)?;
            let family = family_of(&project.living, &id)?.clone();
            let genes = family.recipe.genes();
            Ok((family, genes))
        }
        _ => Err("Say which: a family, or a variant that was offered".into()),
    }
}

/// `try-creature`: stands a whole body on real physics, has it walk, takes
/// a part off and grows it back. Changes nothing but what is known of it.
pub(crate) fn try_creature(
    state: &SharedState,
    family: Option<String>,
    variant: Option<String>,
) -> Result<Value, String> {
    let (family, genes, dir, runtime) = {
        let s = lock(state)?;
        let (family, genes) = pick(&s, family, variant.clone())?;
        let runtime =
            super::project_runtime_for(&s)?.unwrap_or_else(blockloom_protocol::runtime_path);
        (family, genes, project_dir(&s)?, runtime)
    };
    let mut recipe = family.recipe.clone();
    for (gene, value) in recipe.genes.iter_mut().zip(&genes) {
        gene.value = *value;
    }
    let text = serde_json::to_string(&recipe).map_err(|e| e.to_string())?;
    let file = tempfile::Builder::new()
        .prefix("blockloom-creature-")
        .suffix(".json")
        .tempfile()
        .and_then(|file| std::fs::write(file.path(), text).map(|()| file))
        .map_err(|e| format!("couldn't write the creature to try: {e}"))?;
    let output = blockloom_core::process::background_command(runtime)
        .arg("--try-creature")
        .arg(file.path())
        .current_dir(&dir)
        .output()
        .map_err(|e| format!("couldn't start the game runtime to try it: {e}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let trial: Value = (text.lines().rev())
        .find_map(|line| serde_json::from_str(line).ok())
        .ok_or_else(|| {
            let why = String::from_utf8_lossy(&output.stderr);
            let why = why.trim().lines().last().unwrap_or_default().to_string();
            if why.is_empty() {
                "The try ended without a result: put it in a scene and press Play".to_string()
            } else {
                why
            }
        })?;
    // What was found out goes with the variant it was found out about.
    if let Some(id) = variant {
        let mut s = lock(state)?;
        for (_, offer) in s.creatures.offers.iter_mut().filter(|(_, o)| o.id == id) {
            offer.findings.retain(|f| f.what != propose::REAL);
            offer.findings.push(Finding {
                what: propose::REAL.into(),
                is: if trial["ok"] == json!(true) {
                    Is::Pass
                } else {
                    Is::Fail
                },
                why: trial["why"].as_str().unwrap_or_default().to_string(),
            });
        }
    }
    Ok(trial)
}
