//! Stopped 2D scenes. Lower ordinary key blocks to atomic edits or a line of dialogue.

use super::{Binding, Spec, shortcut};
use crate::{
    blocks::InstructionKind as K, components::Components, project::Project, scene::Visual,
    value::Value,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet, btree_map::Entry};

pub const COMMANDS: &[&str] = &[
    "save",
    "fork",
    "switch",
    "previous_point",
    "next_point",
    "delete",
    "archive",
    "import",
    "evidence",
    "close",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Edit {
    Visible { id: String, visible: bool },
    Color { id: String, color: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Paint(Vec<Edit>),
    Say(String),
    Reply {
        actor: String,
        visible: bool,
        choice: String,
        answer: String,
    },
    Locked,
}

pub fn color(value: &str) -> bool {
    value.strip_prefix('#').is_some_and(|digits| {
        matches!(digits.len(), 6 | 8) && digits.bytes().all(|c| c.is_ascii_hexdigit())
    })
}

fn label(s: &str, limit: usize) -> bool {
    !s.trim().is_empty() && s.chars().count() <= limit && !s.chars().any(char::is_control)
}

/// Validate the Inspector separately so a half-built strand can stay on the canvas.
pub fn validate_actors(project: &Project) -> Result<(), String> {
    if project.actors.len() > 64 {
        return Err("Too many actors: keep up to 64 shapes".into());
    }
    let mut ids = HashSet::new();
    let dimension = |n: f32| n > 0. && n <= 8192.;
    for actor in &project.actors {
        if !label(&actor.id, 128) || !ids.insert(&actor.id) || !label(&actor.name, 48) {
            return Err(
                "Invalid shape identity: give each actor a short name and a unique ID".into(),
            );
        }
        let invalid = "Unsupported actor: keep a 2D square or ball with only transform, appearance and visibility";
        let visual = actor.visual().ok_or(invalid)?;
        match visual {
            Visual::Rect { color: c, size } if color(c) && size.iter().copied().all(dimension) => {}
            Visual::Circle { color: c, radius } if color(c) && dimension(*radius) => {}
            _ => return Err(invalid.into()),
        }
        let place = actor.placement();
        if place.position[2] != 0.
            || place.rotation[..2] != [0., 0.]
            || place.stretch[2] != 1.
            || !place
                .position
                .iter()
                .chain(&place.rotation)
                .all(|v| v.abs() <= 100_000.)
            || !place.scale3().into_iter().all(dimension)
        {
            return Err("Unsupported transform: use positive 2D scale and only Z rotation".into());
        }
        let mut standard = Components::new(visual.clone());
        standard.set_placement(place);
        standard.set_visible(actor.visible());
        standard.set_layer(actor.components.layer());
        if actor.components != standard {
            return Err(invalid.into());
        }
    }
    Ok(())
}

const BAD: &str = "Unsupported scene handler: use a letter key with one show, hide, color, say, recorded reply or history command";

fn binding(id: &str, kind: &K, spec: &Spec) -> Result<Binding, String> {
    use Value::Text;
    let input = match kind {
        K::SetVisible { visible } => Input::Paint(vec![Edit::Visible {
            id: id.into(),
            visible: *visible,
        }]),
        K::SetColor {
            color: Text { value },
        } if color(value) => Input::Paint(vec![Edit::Color {
            id: id.into(),
            color: value.clone(),
        }]),
        K::Say {
            text: Text { value },
        } if label(value, 72) => Input::Say(value.clone()),
        K::Verb { verb, args } => match (verb.as_str(), args.as_slice()) {
            ("checkpoint_command", [Text { value }]) if COMMANDS.contains(&value.as_str()) => {
                return Ok(Binding::Command(value.clone()));
            }
            (
                "checkpoint_reply",
                [
                    Text { value: state },
                    Text { value: choice },
                    Text { value: answer },
                ],
            ) if matches!(state.as_str(), "visible" | "hidden")
                && label(choice, 32)
                && label(answer, 72) =>
            {
                Input::Reply {
                    actor: id.into(),
                    visible: state == "visible",
                    choice: choice.clone(),
                    answer: answer.clone(),
                }
            }
            ("checkpoint_reply", [Text { value }]) if !spec.import && is_digest(value) => {
                Input::Locked
            }
            _ => return Err(BAD.into()),
        },
        _ => return Err(BAD.into()),
    };
    Ok(Binding::Scene(input))
}

pub(super) fn bindings(
    project: &Project,
    spec: &Spec,
) -> Result<BTreeMap<String, Binding>, String> {
    if spec.travel || !project.systems.is_empty() {
        return Err("Unsupported scene state: disable the courier and remove scripts".into());
    }
    validate_actors(project)?;
    let mut keys = BTreeMap::new();
    let mut ids = HashSet::new();
    for actor in &project.actors {
        let graph = &actor.graph;
        if !graph.variables.is_empty()
            || !graph.lists.is_empty()
            || !graph.dicts.is_empty()
            || !graph.block_defs.is_empty()
            || !graph.floating_values.is_empty()
        {
            return Err(
                "Unsupported blocks: remove variables, custom blocks and floating values".into(),
            );
        }
        let mut local = HashSet::new();
        for strand in &graph.strands {
            if strand.id.is_empty()
                || !ids.insert(&strand.id)
                || strand
                    .instructions
                    .iter()
                    .any(|i| i.id.is_empty() || !ids.insert(&i.id))
            {
                return Err("Missing or duplicate block identity: recreate the key handler".into());
            }
            if strand.instructions.len() != 2 {
                return Err(BAD.into());
            }
            let (hat, call) = (&strand.instructions[0], &strand.instructions[1]);
            let K::WhenKeyPressed { key } = &hat.kind else {
                return Err(BAD.into());
            };
            if key.len() != 1 || !shortcut(char::from(key.as_bytes()[0])) {
                return Err("Unsupported key: use a letter outside C D F H I N P S T X".into());
            }
            let input = binding(&actor.id, &call.kind, spec)?;
            let duplicate =
                "Conflicting handlers: give each key one action or edit distinct actors together";
            if !local.insert(key) {
                return Err(duplicate.into());
            }
            match keys.entry(key.clone()) {
                Entry::Vacant(slot) => {
                    slot.insert(input);
                }
                Entry::Occupied(mut slot) => match (slot.get_mut(), input) {
                    (Binding::Scene(Input::Paint(group)), Binding::Scene(Input::Paint(edits))) => {
                        group.extend(edits)
                    }
                    _ => return Err(duplicate.into()),
                },
            }
        }
    }
    Ok(keys)
}

fn is_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Denied standalone packs keep only a fingerprint, including after a grant is revoked.
pub(crate) fn conceal(project: &mut Project) {
    for actor in &mut project.actors {
        for strand in actor.graph.strands_mut() {
            for block in &mut strand.instructions {
                if let K::Verb { verb, args } = &mut block.kind
                    && verb == "checkpoint_reply"
                    && args.len() == 3
                {
                    let bytes = serde_json::to_vec(args).expect("literal dialogue");
                    *args = vec![Value::text(format!("{:x}", Sha256::digest(bytes)))];
                }
            }
        }
    }
}

/// Names, canvas layout and permissions can change without replacing the family.
pub fn version(project: &Project) -> Result<String, String> {
    super::validate(project)?;
    let mut scene = project.clone();
    conceal(&mut scene);
    let recipe: Vec<_> = scene
        .actors
        .iter()
        .map(|actor| {
            let inputs: BTreeMap<_, _> = actor
                .graph
                .strands
                .iter()
                .map(|s| {
                    let K::WhenKeyPressed { key } = &s.instructions[0].kind else {
                        unreachable!("validated key")
                    };
                    (key, &s.instructions[1].kind)
                })
                .collect();
            (&actor.id, &actor.components, inputs)
        })
        .collect();
    let bytes =
        serde_json::to_vec(&(&scene.id, &scene.active_scene, recipe)).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        blocks::{Instruction, Strand},
        checkpoint_room::{self, Scenario},
        pack::GamePack,
        project::Actor,
        scene::Mode,
    };

    fn scene() -> Project {
        let mut p = Project::starter("Gate", Mode::TwoD);
        p.actors = vec![
            Actor::blank("Lever", Mode::TwoD),
            Actor::blank("Door", Mode::TwoD),
        ];
        p.checkpoint = Some(Spec {
            scenario: Scenario::Scene,
            archive: true,
            import: true,
            ..Default::default()
        });
        p
    }

    fn key(actor: &mut Actor, key: &str, action: K) {
        actor.push_strand(Strand::with_instructions(
            32,
            32,
            vec![
                Instruction::new(K::WhenKeyPressed { key: key.into() }),
                Instruction::new(action),
            ],
        ));
    }

    #[test]
    fn empty_scene_can_be_edited_but_not_launched_or_published() {
        let mut p = scene();
        p.actors.clear();
        assert!(checkpoint_room::validate(&p).is_ok());
        assert!(checkpoint_room::prepare(&p, std::path::Path::new(".")).is_err());
        let pack = GamePack::new(p);
        assert!(GamePack::from_json(&serde_json::to_string(&pack).unwrap(), "empty").is_err());
    }

    #[test]
    fn scene_groups_distinct_shapes_and_rejects_ambiguous_or_live_handlers() {
        let mut p = scene();
        key(&mut p.actors[0], "w", K::SetVisible { visible: false });
        key(
            &mut p.actors[1],
            "w",
            K::SetColor {
                color: Value::text("#ffeedd55"),
            },
        );
        let table = checkpoint_room::bindings(&p).unwrap();
        assert!(matches!(&table["w"], Binding::Scene(Input::Paint(edits)) if edits.len()==2));
        for (letter, action) in [
            ("w", K::SetVisible { visible: true }),
            (
                "s",
                K::Say {
                    text: Value::text("Reserved"),
                },
            ),
            (
                "r",
                K::SetColor {
                    color: Value::text("invalid"),
                },
            ),
            (
                "r",
                K::Verb {
                    verb: "checkpoint_command".into(),
                    args: vec![Value::text("depart")],
                },
            ),
        ] {
            let mut bad = p.clone();
            key(&mut bad.actors[0], letter, action);
            assert!(checkpoint_room::validate(&bad).is_err());
        }
        let mut bad = p.clone();
        bad.actors[0]
            .components
            .set_placement(crate::scene::Placement {
                position: [0., 0., 1.],
                ..Default::default()
            });
        assert!(checkpoint_room::validate(&bad).is_err());
        let mut bad = p.clone();
        bad.checkpoint.as_mut().unwrap().travel = true;
        assert!(checkpoint_room::validate(&bad).is_err());
        assert!(checkpoint_room::create("Gate", p.checkpoint.unwrap()).is_err());
    }

    #[test]
    fn denied_pack_omits_both_texts_and_keeps_the_same_family_identity() {
        let mut p = scene();
        key(
            &mut p.actors[0],
            "r",
            K::Verb {
                verb: "checkpoint_reply".into(),
                args: ["hidden", "Ask about the key", "Look under the rug"]
                    .map(Value::text)
                    .into(),
            },
        );
        let version_id = version(&p).unwrap();
        for (export, import) in [(true, false), (false, true), (false, false), (true, true)] {
            let spec = p.checkpoint.as_mut().unwrap();
            spec.export_archive = export;
            spec.import = import;
            let allowed = export && import;
            let mut pack = GamePack::new(p.clone());
            let json = serde_json::to_string(&pack).unwrap();
            let copy = GamePack::from_json(&json, "gate").unwrap();
            for secret in ["Ask about the key", "Look under the rug"] {
                assert_eq!(json.contains(secret), allowed);
            }
            assert_eq!(version(&copy.project).unwrap(), version_id);
            let binding = &checkpoint_room::bindings(&copy.project).unwrap()["r"];
            assert_eq!(matches!(binding, Binding::Scene(Input::Locked)), !allowed);
            if !allowed {
                pack.project.actors = p.actors.clone();
                assert!(
                    GamePack::from_json(&serde_json::to_string(&pack).unwrap(), "unauthorized")
                        .is_err()
                );
            }
        }
        p.actors[0].name = "New label".into();
        p.actors[0].graph.strands_mut().next().unwrap().x += 12;
        assert_eq!(version(&p).unwrap(), version_id);
        p.actors[1].components.set_visible(false);
        assert_ne!(version(&p).unwrap(), version_id);
    }
}
