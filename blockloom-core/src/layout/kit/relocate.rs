//! Refit a saved kit without replacing the scene, gameplay graphs or surviving IDs.
use super::*;

fn nominal(room: &Room, member: &Member) -> [f32; 3] {
    let [x, y, z] = member.actor.placement().position;
    [
        x + room.cell[0] as f32 * SIZE,
        y + room.cell[1] as f32 * SIZE,
        z,
    ]
}

fn shift(actor: &mut Actor, [dx, dy]: [f32; 2]) -> Result<(), Issue> {
    let [x, y, z] = actor.placement().position;
    let [u, v] = [x + dx, y + dy];
    if u - dx != x || v - dy != y {
        return Err(Issue::invalid(
            &actor.name,
            "Moving this detail would lose its offset: pin the room or align the actor",
        ));
    }
    actor.components.placement_mut().position = [u, v, z];
    Ok(())
}

fn rect_size(actor: &Actor) -> Option<[f32; 2]> {
    match actor.visual() {
        Some(Visual::Rect { size, .. }) => Some(*size),
        _ => None,
    }
}

pub(super) fn room(
    project: &mut Project,
    ids: &mut Ids,
    previous: &Room,
    old: &[Member],
    room: &Room,
    members: &[Member],
    source: &ResourceRef,
) -> Result<(), Issue> {
    let root = ids[&key(previous, &old[0])].clone();
    let conflict = |part: &str| {
        Issue::invalid(
            part,
            "The new doorway would replace a hand edit: pin this room or keep the current layout",
        )
    };
    // A closed side loses its second wall. Only a pristine, unreferenced part can retire.
    for m in old
        .iter()
        .filter(|m| !members.iter().any(|other| other.id == m.id))
    {
        let role = key(previous, m);
        let id = ids.remove(&role).ok_or_else(|| conflict(&role))?;
        let actor = project.actor(&id).ok_or_else(|| conflict(&role))?;
        let link = prefab::link(actor).ok_or_else(|| conflict(&role))?;
        let mut expected = m.actor.clone();
        expected.id = id.clone();
        expected.name = format!("{} {}", previous.id, m.actor.id);
        expected.components.placement_mut().position = nominal(previous, m);
        expected.components.insert(ActorComponent::Prefab {
            prefab: link.clone(),
        });
        if !m.id.ends_with("-1")
            || !link.overrides.is_empty()
            || !crate::change::same_actor(actor, &expected)
        {
            return Err(conflict(&actor.name));
        }
        project.actors.retain(|a| a.id != id);
    }
    for (m, mut fresh) in members
        .iter()
        .zip(prefab::instantiate(members, source, new_id))
    {
        let role = key(room, m);
        let to = nominal(room, m);
        if let Some(was) = old.iter().find(|was| was.id == m.id) {
            let actor = project
                .actor_mut(&ids[&role])
                .ok_or_else(|| conflict(&role))?;
            let from = nominal(previous, was);
            let mut next =
                prefab::rebuild(actor, &m.actor).map_err(|e| Issue::invalid(&role, e))?;
            let link = prefab::link_mut(&mut next).ok_or_else(|| conflict(&role))?;
            if !link.overrides.is_empty()
                && m.actor.physics().body == BodyKind::Static
                && rect_size(&was.actor) != rect_size(&m.actor)
            {
                return Err(conflict(&actor.name));
            }
            link.source = source.clone();
            shift(&mut next, [to[0] - from[0], to[1] - from[1]])?;
            *actor = next;
        } else {
            fresh.name = format!("{} {}", room.id, m.actor.id);
            if project.unique_actor_name(&fresh.name) != fresh.name {
                return Err(Issue::invalid(
                    &fresh.name,
                    "An actor already uses this wall name: rename it or keep the current arrangement",
                ));
            }
            fresh.components.placement_mut().position = to;
            prefab::link_mut(&mut fresh)
                .ok_or_else(|| conflict(&role))?
                .instance = root.clone();
            ids.insert(role, project.add_actor(fresh));
        }
    }
    Ok(())
}

fn center(spec: &Spec, id: &str) -> Result<[f32; 2], Issue> {
    spec.rooms
        .iter()
        .find(|r| r.id == id)
        .map(|r| r.cell.map(|v| v as f32 * SIZE))
        .ok_or_else(|| Issue::invalid(id, "Missing room: restore the original role"))
}

pub(super) fn game(project: &mut Project, before: &Record, after: &Record) -> Result<(), Issue> {
    let spec = &after.resolved;
    game::directions::update_signs(project, &before.resolved, spec)?;
    for (role, id) in &before.ids {
        let role = role.strip_prefix("art/").unwrap_or(role);
        if role.starts_with("room/") {
            continue;
        }
        let actor = project
            .actor_mut(id)
            .ok_or_else(|| Issue::invalid(role, "Restore this actor"))?;
        if let Some((a, b)) = role.strip_prefix("gate/").and_then(|r| r.split_once('/')) {
            let [x, y] = center(spec, a)?;
            if let Some((b, _part)) = b.split_once('/') {
                let [u, v] = center(spec, b)?;
                let [ax, ay] = center(&before.resolved, a)?;
                let [bx, by] = center(&before.resolved, b)?;
                shift(actor, [(x + u - ax - bx) / 2., (y + v - ay - by) / 2.])?;
                continue;
            }
            let [u, v] = center(spec, b)?;
            let Some(Visual::Rect { color, .. }) = actor.visual() else {
                return Err(Issue::invalid(role, "Restore the gate rectangle"));
            };
            let size = if x == u {
                [OPENING, 2. * WALL]
            } else {
                [2. * WALL, OPENING]
            };
            let visual = rect(color, size);
            actor.components.set_visual(visual);
            let at = &mut actor.components.placement_mut().position;
            at[0] = (x + u) / 2.;
            at[1] = (y + v) / 2.;
            continue;
        }
        let slot = match role.split_once('/').unwrap_or((role, "")) {
            ("player", _) => &spec.start,
            ("bell", _) => &spec.exit,
            ("pickup", path) => path.split('/').next().unwrap_or_default(),
            _ => {
                return Err(Issue::unknown(
                    role,
                    "Unknown attachment: keep the room positions",
                ));
            }
        };
        let [x, y] = center(&before.resolved, slot)?;
        let [u, v] = center(spec, slot)?;
        shift(actor, [u - x, v - y])?;
    }
    Ok(())
}

pub(in crate::layout) fn retired(
    before: &Project,
    after: &Project,
    report: &mut Report,
) -> Result<(), Issue> {
    let lost: Vec<_> = before
        .actors
        .iter()
        .filter(|a| after.actor(&a.id).is_none())
        .collect();
    if lost.is_empty() {
        return Ok(());
    }
    // Reject even opaque string references. Do not let normal actor deletion unlink children.
    let remaining = serde_json::to_string(after)
        .map_err(|err| Issue::unknown("Scene", err))?
        .to_ascii_lowercase();
    for actor in lost {
        if remaining.contains(&actor.id.to_ascii_lowercase())
            || remaining.contains(&actor.name.to_ascii_lowercase())
        {
            return Err(Issue::invalid(
                &actor.name,
                "A removed wall may still be referenced: pin the room or keep the current layout",
            ));
        }
        report.retired.insert(actor.name.clone(), actor.id.clone());
    }
    Ok(())
}

// Account for every changed field. Only gates rotate their rectangle outside a prefab.
pub(in crate::layout) fn delta(
    before: &Actor,
    after: &Actor,
    report: &mut Report,
    gate: bool,
) -> Result<(), Issue> {
    let [x, y, _] = before.placement().position;
    let [u, v, _] = after.placement().position;
    let mut allowed = before.clone();
    let at = &mut allowed.components.placement_mut().position;
    at[0] = u;
    at[1] = v;
    let mut resized = None;
    if gate
        && let Some(Visual::Rect {
            color,
            size: [w, h],
        }) = before.visual()
        && rect_size(after) == Some([*h, *w])
    {
        resized = Some([[*w, *h], [*h, *w]]);
        allowed.components.set_visual(rect(color, [*h, *w]));
    }
    if [x, y] != [u, v] || resized.is_some() {
        report.moved.push(Movement {
            actor: before.name.clone(),
            from: [x, y],
            to: [u, v],
            resized,
        });
    }
    if let Some(change) = &report.requirement
        && let Some(block) = change.blocks.get(&before.name)
        && game::requirement::update_block(&mut allowed, change.from, change.to)? != *block
    {
        return Err(Issue::invalid(
            &before.name,
            "Block identity changed: restore the original flower rule",
        ));
    }
    if !crate::change::same_actor(&allowed, after) {
        report.edits.push(super::delta(&allowed, after)?);
    }
    Ok(())
}

/// Check provenance independently of the placement pass and its change list.
pub(in crate::layout) fn verify_ownership(
    before: &Project,
    saved: &Record,
    after: &Project,
    proposed: &Record,
) -> Result<(), Issue> {
    let conflict = |subject: &str| {
        Issue::invalid(
            subject,
            "This arrangement changes protected content: keep the original room or start a new layout",
        )
    };
    let mut protected = BTreeSet::new();
    for old in saved.resolved.rooms.iter().filter(|room| room.pinned) {
        let new = proposed
            .resolved
            .rooms
            .iter()
            .find(|r| r.id == old.id)
            .ok_or_else(|| conflict(&old.id))?;
        if old.cell != new.cell
            || old.style != new.style
            || entrances(&saved.resolved, old) != entrances(&proposed.resolved, new)
        {
            return Err(conflict(&old.id));
        }
        protected.insert(old.id.as_str());
    }
    let mut restored = after.clone();
    game::directions::update_signs(&mut restored, &proposed.resolved, &saved.resolved)?;
    game::requirement::update_goal(&mut restored, &proposed.resolved, &saved.resolved)?;
    restored.actors.clone_from(&before.actors);
    if &restored != before
        || saved
            .sources
            .iter()
            .any(|(k, v)| proposed.sources.get(k) != Some(v))
    {
        return Err(conflict("Project settings or assets"));
    }
    let fixed = |role: &str| {
        role.strip_prefix("room/")
            .and_then(|key| key.split_once('/'))
            .is_some_and(|(id, _)| protected.contains(id))
    };
    let replaceable = |role: &str| {
        proposed.spec.arrange
            && !fixed(role)
            && role
                .strip_prefix("room/")
                .and_then(|key| key.split_once('/'))
                .is_some_and(|(_, part)| {
                    matches!(part, "north-1" | "east-1" | "south-1" | "west-1")
                })
    };

    let assigned: BTreeSet<_> = saved.ids.values().collect();
    for actor in &before.actors {
        if !assigned.contains(&actor.id)
            && !after
                .actor(&actor.id)
                .is_some_and(|a| crate::change::same_actor(actor, a))
        {
            return Err(conflict(&actor.name));
        }
    }
    for (role, id) in &saved.ids {
        let Some(new) = proposed.ids.get(role) else {
            if !replaceable(role) || after.actor(id).is_some() {
                return Err(conflict(role));
            }
            continue;
        };
        let original = before.actor(id).ok_or_else(|| conflict(role))?;
        let result = after.actor(new).ok_or_else(|| conflict(role))?;
        if new != id || (fixed(role) && !crate::change::same_actor(original, result)) {
            return Err(conflict(role));
        }
    }
    for (role, id) in &proposed.ids {
        if !saved.ids.contains_key(role) && (!replaceable(role) || before.actor(id).is_some()) {
            return Err(conflict(role));
        }
    }
    if after.actors.len() + saved.ids.len() != before.actors.len() + proposed.ids.len() {
        return Err(conflict("Scene membership"));
    }
    Ok(())
}
