//! Two ordinary room kits with a shared member namespace.
use super::*;
pub(super) mod relocate;
use crate::components::ActorComponent;
use crate::prefab::{self, Member};
use crate::project::Actor;
use crate::resources::{ResourceIndex, ResourceRef};
use crate::scene::{BodyKind, Physics, Visual};
use crate::tilemap::RoomSpec;

const HALF: f32 = SIZE * 0.5;
const SIDES: [(&str, [i32; 2]); 4] = [
    ("north", [0, 1]),
    ("east", [1, 0]),
    ("south", [0, -1]),
    ("west", [-1, 0]),
];

fn member(key: &str, visual: Visual, at: [f32; 3]) -> Member {
    let mut actor = Actor::new(key, visual);
    actor.id = key.into();
    actor.components.placement_mut().position = at;
    Member {
        id: if key == "floor" {
            String::new()
        } else {
            key.into()
        },
        parent: None,
        actor,
    }
}

fn rect(color: &str, size: [f32; 2]) -> Visual {
    Visual::Rect {
        color: color.into(),
        size,
    }
}

fn ports(spec: &Spec, r: &Room) -> [bool; 4] {
    SIDES.map(|(_, [dx, dy])| {
        spec.rooms.iter().any(|n| {
            n.cell == [r.cell[0] + dx, r.cell[1] + dy]
                && spec
                    .links
                    .iter()
                    .any(|l| (l.a == r.id && l.b == n.id) || (l.b == r.id && l.a == n.id))
        })
    })
}

pub(super) type Entrances = BTreeMap<[i32; 2], bool>;

pub(super) fn entrances(spec: &Spec, r: &Room) -> Entrances {
    spec.links
        .iter()
        .filter_map(|link| {
            let other = if link.a == r.id {
                &link.b
            } else if link.b == r.id {
                &link.a
            } else {
                return None;
            };
            let n = spec.rooms.iter().find(|room| &room.id == other)?;
            Some(([n.cell[0] - r.cell[0], n.cell[1] - r.cell[1]], link.gate))
        })
        .collect()
}

fn module(style: Style, open: [bool; 4]) -> Vec<Member> {
    let garden = style == Style::Garden;
    let (floor, wall, inlay) = if garden {
        ("#1D4944", "#65AA83", "#316357")
    } else {
        ("#273B55", "#809DB5", "#3B5371")
    };
    let mut root = member("floor", rect(floor, [SIZE; 2]), [0., 0., -6.]);
    root.actor.components.insert(ActorComponent::Room {
        room: RoomSpec {
            size: [SIZE; 2],
            camera: false,
            stream: false,
            ..Default::default()
        },
    });
    let mut members = vec![root];
    for ((name, [dx, dy]), passage) in SIDES.into_iter().zip(open) {
        let extent = if dx == 0 { HALF } else { HALF - WALL };
        let width = if passage {
            extent - OPENING * 0.5
        } else {
            extent * 2.
        };
        for part in 0..=usize::from(passage) {
            let shift = if !passage {
                0.
            } else {
                (extent - width * 0.5) * if part == 0 { -1. } else { 1. }
            };
            let distance = HALF - WALL * 0.5;
            let (size, at) = if dx == 0 {
                ([width, WALL], [shift, dy as f32 * distance, -1.])
            } else {
                ([WALL, width], [dx as f32 * distance, shift, -1.])
            };
            let mut piece = member(&format!("{name}-{part}"), rect(wall, size), at);
            piece.actor.components.set_physics(Physics {
                body: BodyKind::Static,
                ..Default::default()
            });
            members.push(piece);
        }
    }
    for (i, [x, y]) in [[1., 1.], [-1., 1.], [-1., -1.], [1., -1.]]
        .into_iter()
        .enumerate()
    {
        let visual = if garden {
            Visual::Circle {
                radius: 26.,
                color: inlay.into(),
            }
        } else {
            rect(inlay, [46.; 2])
        };
        members.push(member(
            &format!("corner-{i}"),
            visual,
            [x * 104., y * 104., -5.],
        ));
        let detail = if garden {
            Visual::Circle {
                radius: 11.,
                color: "#4B8469".into(),
            }
        } else {
            rect("#526B89", [16.; 2])
        };
        members.push(member(
            &format!("detail-{i}"),
            detail,
            [x * 120., y * 120., -4.],
        ));
    }
    members
}

fn encode(members: &[Member]) -> Result<(String, Vec<u8>), Issue> {
    let children: Vec<_> = members[1..].iter().map(|m| m.actor.clone()).collect();
    let bytes = prefab::encode_members(&members[0].actor, &children)
        .map_err(|e| Issue::unknown("Prefab", e))?
        .into_bytes();
    Ok((
        format!("assets/prefabs/{}.blockprefab", digest(&bytes)),
        bytes,
    ))
}

fn key(room: &Room, m: &Member) -> String {
    format!("room/{}/{}", room.id, m.actor.id)
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

pub(super) fn place(
    project: &mut Project,
    record: &mut Record,
    files: &mut Files,
    base: Option<&Record>,
) -> Result<(), Issue> {
    for room in &record.resolved.rooms {
        let old = base.and_then(|b| {
            b.resolved
                .rooms
                .iter()
                .find(|o| o.id == room.id)
                .map(|o| (o, ports(&b.resolved, o)))
        });
        let sides = ports(&record.resolved, room);
        if let Some((was, prior)) = old {
            if prior == sides && room.cell == was.cell && room.style == was.style {
                continue;
            }
            if was.pinned || (room.pinned && (room.cell != was.cell || sides != prior)) {
                return Err(Issue::invalid(
                    &room.id,
                    "Pinned room changed: keep the original position and openings",
                ));
            }
        }
        let members = module(room.style, sides);
        let (path, bytes) = encode(&members)?;
        let source = record.sources.entry(path.clone()).or_insert_with(|| {
            files.insert(path.clone(), bytes);
            ResourceRef { id: new_id(), path }
        });
        if let Some((was, prior)) = old {
            relocate::room(
                project,
                &mut record.ids,
                was,
                &module(was.style, prior),
                room,
                &members,
                source,
            )?;
        } else {
            for (m, mut actor) in members
                .iter()
                .zip(prefab::instantiate(&members, source, new_id))
            {
                let position = &mut actor.components.placement_mut().position;
                position[0] += room.cell[0] as f32 * SIZE;
                position[1] += room.cell[1] as f32 * SIZE;
                actor.name = format!("{} {}", room.id, actor.name);
                record.ids.insert(key(room, m), project.add_actor(actor));
            }
        }
    }
    if let Some(previous) = base
        && record.spec.arrange
    {
        relocate::game(project, previous, record)?;
    }
    Ok(())
}

fn read_source(dir: &Path, source: &ResourceRef, index: &ResourceIndex) -> Result<(), Issue> {
    let path = &source.path;
    let fail = || {
        Issue::unknown(
            path,
            "Prefab changed or missing: restore its saved version and review the layout again",
        )
    };
    let full = dir.join(path);
    if index.id_of(path) != Some(source.id.as_str())
        || index.path_of(&source.id) != Some(path.as_str())
        || full.is_symlink()
        || full.metadata().map_err(|_| fail())?.len() > 256 * 1024
    {
        return Err(fail());
    }
    let bytes = std::fs::read(full).map_err(|_| fail())?;
    if *path != format!("assets/prefabs/{}.blockprefab", digest(&bytes)) {
        return Err(fail());
    }
    Ok(())
}

pub(super) fn validate(
    project: &Project,
    dir: &Path,
    record: &Record,
    files: &Files,
) -> Result<(), Issue> {
    if record.sources.len() > 32 {
        return Err(Issue::invalid(
            "Prefabs",
            "Keep only the two supported room kits",
        ));
    }
    // Undo retains unused modules. Only known kit bytes may travel with the copy.
    static CATALOG: std::sync::OnceLock<Result<BTreeSet<String>, Issue>> =
        std::sync::OnceLock::new();
    let allowed = CATALOG
        .get_or_init(|| {
            let mut paths = BTreeSet::new();
            for style in [Style::Garden, Style::Stone] {
                for mask in 0..16 {
                    let sides = std::array::from_fn(|i| mask & (1 << i) != 0);
                    paths.insert(encode(&module(style, sides))?.0);
                }
            }
            Ok(paths)
        })
        .as_ref()
        .map_err(Clone::clone)?;
    let index = ResourceIndex::load(dir);
    if index.resources.keys().any(|k| !allowed.contains(k)) {
        return Err(Issue::unknown(
            "Assets",
            "Unverified resource: use only the built-in room kits",
        ));
    }
    let mut ids = BTreeSet::new();
    for (path, source) in &record.sources {
        if source.path != *path
            || !valid_id(&source.id)
            || !ids.insert(&source.id)
            || !allowed.contains(path)
        {
            return Err(Issue::invalid(
                path,
                "Invalid prefab identity: restore the layout record",
            ));
        }
        if !files.contains_key(path) {
            read_source(dir, source, &index)?;
        }
    }
    let mut roles = BTreeSet::new();
    for room in &record.resolved.rooms {
        let members = module(room.style, ports(&record.resolved, room));
        let (path, _) = encode(&members)?;
        let source = record
            .sources
            .get(&path)
            .ok_or_else(|| Issue::invalid(&room.id, "Restore this room's prefab source"))?;
        let root = record
            .ids
            .get(&key(room, &members[0]))
            .ok_or_else(|| Issue::invalid(&room.id, "Restore this room's root"))?;
        for m in &members {
            let role = key(room, m);
            let conflict = || {
                Issue::invalid(
                    &role,
                    "Prefab member changed: restore its link or keep editing the original project",
                )
            };
            let actor = record
                .ids
                .get(&role)
                .and_then(|id| project.actor(id))
                .ok_or_else(conflict)?;
            let link = prefab::link(actor).ok_or_else(conflict)?;
            if link.source != *source
                || link.member != m.id
                || link.instance != if m.id.is_empty() { "" } else { root.as_str() }
                || link.overrides.iter().any(|k| k != "Look.visual")
                || !crate::change::same_actor(
                    actor,
                    &prefab::rebuild(actor, &m.actor).map_err(|_| conflict())?,
                )
            {
                return Err(conflict());
            }
            roles.insert(role);
        }
    }
    if record
        .ids
        .keys()
        .any(|k| k.starts_with("room/") && !roles.contains(k))
    {
        return Err(Issue::invalid(
            "Members",
            "Restore the original layout member map",
        ));
    }
    Ok(())
}

/// A style change can update its source and unprotected look, and nothing else.
pub(super) fn delta(before: &Actor, after: &Actor) -> Result<Change, Issue> {
    let conflict = || {
        Issue::invalid(
            &before.name,
            "Changing style would replace an edit: keep this room's style or review the prefab",
        )
    };
    let prior = prefab::link(before).ok_or_else(conflict)?;
    let next = prefab::link(after).ok_or_else(conflict)?;
    let override_kept = prior.overrides.iter().any(|key| key == "Look.visual");
    let mut allowed = before.clone();
    prefab::link_mut(&mut allowed).ok_or_else(conflict)?.source = next.source.clone();
    if !override_kept {
        allowed
            .components
            .set_visual(after.visual().ok_or_else(conflict)?.clone());
    }
    if !crate::change::same_actor(&allowed, after) {
        return Err(conflict());
    }
    let appearance = |actor: &Actor| match actor.visual() {
        Some(Visual::Rect {
            color,
            size: [w, h],
        }) => Ok(format!("{w} x {h} rectangle {color}")),
        Some(Visual::Circle { color, radius }) => Ok(format!("radius {radius} circle {color}")),
        _ => Err(conflict()),
    };
    Ok(Change {
        actor: before.name.clone(),
        prior: prior.source.clone(),
        next: next.source.clone(),
        override_kept,
        before: appearance(before)?,
        after: appearance(after)?,
    })
}
