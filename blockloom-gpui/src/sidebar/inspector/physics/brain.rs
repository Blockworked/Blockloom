//! Number steps in evaluation order. Paths address the current actor snapshot,
//! and only the edited subtree goes back into that snapshot.
use super::{Kit, Rc, Rows, StitchPropertyForm};
use blockloom_core::ai::BehaviorNode;
use gpui::{SharedString, div, prelude::*, px};
use serde_json::{Value, json};

// Match the recursion guard in blockloom-runtime's behavior evaluator.
const MAX_DEPTH: usize = 32;
const TYPES: [(&str, &str); 11] = [
    ("Selector", "Selector"),
    ("Sequence", "Sequence"),
    ("CanSeeTarget", "Sees target"),
    ("CanHearTarget", "Hears target"),
    ("TargetNear", "Target near"),
    ("NavigateToTarget", "Navigate"),
    ("NavigateToSound", "Go toward sound"),
    ("GoToLastSeen", "Go to last seen"),
    ("Approach", "Go on with approach"),
    ("FleeTarget", "Flee"),
    ("Idle", "Idle"),
];

pub(super) fn rows(rows: &mut Rows, tree: &Value) {
    let start = rows.fields.len();
    step(rows, tree, "/tree", "", 0, 0, 1);
    for field in &mut rows.fields[start..] {
        field["ui"]["group"] = "Behavior tree".into();
    }
    rows.field("tree", "Tree JSON", tree, "opaque")["ui"]["advanced"] = true.into();
}

fn step(
    rows: &mut Rows,
    tree: &Value,
    path: &str,
    number: &str,
    depth: usize,
    index: usize,
    count: usize,
) {
    let Some((_, label)) = TYPES.iter().find(|(kind, _)| tree["node"] == *kind) else {
        return;
    };
    let children = tree["children"].as_array();
    let branch = children.is_some();
    let title = if number.is_empty() {
        "Root".to_owned()
    } else {
        format!("Step {number}")
    };
    if branch || depth > 0 {
        let actions = rows.field(
            &format!("{path}/actions"),
            &title,
            &Value::Null,
            "brain-actions",
        );
        actions["add"] = json!(branch && depth < MAX_DEPTH);
        actions["earlier"] = json!(index > 0);
        actions["later"] = json!(index + 1 < count);
        actions["remove"] = json!(depth > 0);
    }
    let options: Vec<_> = TYPES
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            if *i < 2 {
                depth < MAX_DEPTH || branch
            } else {
                children.is_none_or(Vec::is_empty)
            }
        })
        .map(|(_, (_, name))| *name)
        .collect();
    rows.choice(
        &format!("{path}/node"),
        if !branch && depth == 0 {
            "Root"
        } else {
            "Kind"
        },
        &json!(label),
        &options,
    );
    if tree["node"] == "TargetNear" {
        rows.number(
            &format!("{path}/distance"),
            "Distance",
            &tree["distance"],
            Some(0.),
        );
    }
    if tree["node"] == "CanHearTarget" {
        rows.number(
            &format!("{path}/loudness"),
            "Loudness",
            &tree["loudness"],
            Some(0.),
        );
    }
    if let Some(children) = children
        && depth < MAX_DEPTH
    {
        for (i, node) in children.iter().enumerate() {
            let next = if number.is_empty() {
                (i + 1).to_string()
            } else {
                format!("{number}.{}", i + 1)
            };
            step(
                rows,
                node,
                &format!("{path}/children/{i}"),
                &next,
                depth + 1,
                i,
                children.len(),
            );
        }
    }
}

pub(super) fn with_actions(form: StitchPropertyForm, kit: Rc<Kit>) -> StitchPropertyForm {
    form.with_editor("brain-actions", 28., move |target, edit, _, _| {
        let mut bar = div()
            .id(SharedString::from(target.key()))
            .flex()
            .items_center()
            .justify_end()
            .w_full();
        for (action, label, icon) in [
            ("add", "Add child step", "plus"),
            ("earlier", "Move step earlier", "chevron-up"),
            ("later", "Move step later", "chevron-down"),
            ("remove", "Remove step and children", "trash-2"),
        ] {
            if target.field[action] == true {
                let edit = edit.clone();
                bar = bar.child(
                    crate::workspace::tool(&kit, label, icon, false, false)
                        .w(px(27.))
                        .h(px(27.))
                        .tab_index(0)
                        .on_click(move |_, _, cx| edit.submit(json!(action), cx)),
                );
            }
        }
        bar
    })
}

pub(super) fn edit(spec: &mut Value, path: &str, value: &Value) -> Option<()> {
    let (path, field) = path.rsplit_once('/')?;
    let depth = path.matches("/children/").count();
    let node = spec.pointer_mut(path)?;
    match field {
        "distance" if node["node"] == "TargetNear" => {
            let distance = value.as_f64()?;
            if !(0.0..=f32::MAX as f64).contains(&distance) {
                return None;
            }
            node["distance"] = value.clone();
        }
        "loudness" if node["node"] == "CanHearTarget" => {
            let loudness = value.as_f64()?;
            if !(0.0..=100.0).contains(&loudness) {
                return None;
            }
            node["loudness"] = value.clone();
        }
        "node" => {
            let (kind, _) = TYPES.iter().find(|(_, label)| value == *label)?;
            if matches!(*kind, "Selector" | "Sequence") {
                if !node["children"].is_array() {
                    if depth >= MAX_DEPTH {
                        return None;
                    }
                    // Wrap a leaf instead of losing its distance or action.
                    let child = node.take();
                    *node = json!({"node":kind, "children":[child]});
                } else {
                    node["node"] = json!(kind);
                }
            } else if node["children"].as_array().is_some_and(|c| !c.is_empty()) {
                return None;
            } else if *kind == "TargetNear" {
                *node = json!({"node":kind,"distance":2.0});
            } else if *kind == "CanHearTarget" {
                *node = json!({"node":kind,"loudness":blockloom_core::ai::DEFAULT_LOUDNESS});
            } else {
                *node = json!({"node":kind});
            }
        }
        "actions" if value == "add" && depth < MAX_DEPTH => {
            node["children"]
                .as_array_mut()?
                .push(json!(BehaviorNode::Idle));
        }
        "actions" => {
            let (parent, index) = path.rsplit_once("/children/")?;
            let index = index.parse::<usize>().ok()?;
            let children = spec.pointer_mut(parent)?["children"].as_array_mut()?;
            match value.as_str()? {
                "earlier" if index > 0 => children.swap(index, index - 1),
                "later" if index + 1 < children.len() => children.swap(index, index + 1),
                "remove" => {
                    children.remove(index);
                }
                _ => return None,
            }
        }
        _ => return None,
    }
    serde_json::from_value::<BehaviorNode>(spec["tree"].clone()).ok()?;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::super::{Part, parts};
    use super::*;
    use blockloom_core::ai::BrainSpec;

    fn brain(spec: BrainSpec) -> Part {
        let component = json!({"component":"Brain", "brain":spec});
        parts(&[component], &[], "actor").pop().unwrap()
    }

    fn change(part: &Part, key: &str, value: Value) -> Option<Part> {
        let before = part.form(false).value;
        let mut after = before.clone();
        after[key] = value;
        let (cmd, args) = part.command("actor", &before, &after)?;
        assert_eq!(cmd, "set_actor_component");
        assert_eq!(args["name"], "Brain");
        assert_eq!(args["actorId"], "actor");
        let spec: BrainSpec = serde_json::from_value(args["component"]["brain"].clone()).unwrap();
        Some(brain(spec))
    }

    #[test]
    fn author_nested_steps_and_reorder_whole_branches() {
        let part = brain(BrainSpec {
            target: "player".into(),
            speed: 6.25,
            ..Default::default()
        });
        let fields = part.form(false).fields;
        let field = |name: &str| fields.iter().find(|f| f["name"] == name).unwrap();
        assert_eq!(field("tree")["ui"]["advanced"], true);
        assert_eq!(field("/tree/actions")["remove"], false);
        assert_eq!(field("/tree/children/0/actions")["later"], true);
        assert_eq!(
            field("/tree/children/0/children/1/actions")["ui"]["label"],
            "Step 1.2"
        );
        let mut edited = part;
        for (path, value) in [
            ("/tree/actions", json!("add")),
            ("/tree/children/2/node", json!("Target near")),
            ("/tree/children/2/distance", json!(7.5)),
            ("/tree/children/2/node", json!("Sequence")),
            ("/tree/children/2/actions", json!("add")),
            ("/tree/children/2/children/1/node", json!("Flee")),
            ("/tree/children/2/actions", json!("earlier")),
            ("/tree/children/0/actions", json!("later")),
        ] {
            assert!(edited.form(true).value.get(path).is_some());
            edited = change(&edited, path, value).unwrap();
        }
        let before = edited.form(false).value;
        assert_eq!(
            before["tree"]["children"][0],
            json!({"node":"Sequence","children":[
            {"node":"TargetNear","distance":7.5},{"node":"FleeTarget"}]})
        );
        assert_eq!(
            before["tree"]["children"][1]["children"][1]["node"],
            "NavigateToTarget"
        );
        let restored = change(&edited, "/tree/children/0/actions", json!("remove")).unwrap();
        let saved = restored.save("actor").1;
        assert_eq!(saved["component"]["brain"]["target"], "player");
        assert_eq!(saved["component"]["brain"]["speed"], 6.25);
        assert_eq!(
            saved["component"]["brain"]["tree"],
            json!(BehaviorNode::default())
        );
    }

    #[test]
    fn a_hearing_step_starts_at_the_default_loudness_and_stays_in_range() {
        let part = brain(BrainSpec {
            tree: BehaviorNode::Selector {
                children: vec![BehaviorNode::Idle],
            },
            ..Default::default()
        });
        let heard = change(&part, "/tree/children/0/node", json!("Hears target")).unwrap();
        assert_eq!(
            heard.form(false).value["tree"]["children"][0],
            json!({"node":"CanHearTarget","loudness":blockloom_core::ai::DEFAULT_LOUDNESS})
        );
        let louder = change(&heard, "/tree/children/0/loudness", json!(55.0)).unwrap();
        assert_eq!(
            louder.form(false).value["tree"]["children"][0]["loudness"],
            55.0
        );
        assert!(change(&louder, "/tree/children/0/loudness", json!(150.0)).is_none());
        let walk = change(&louder, "/tree/children/0/node", json!("Go toward sound")).unwrap();
        assert_eq!(
            walk.form(false).value["tree"]["children"][0],
            json!({"node":"NavigateToSound"})
        );
    }

    #[test]
    fn reject_invalid_moves_and_accidental_subtree_loss() {
        let part = brain(BrainSpec::default());
        for (key, value) in [
            ("/tree/node", "Idle"),
            ("/tree/actions", "remove"),
            ("/tree/children/0/actions", "earlier"),
            ("/tree/children/1/actions", "later"),
            ("/tree/children/1/actions", "add"),
            ("/tree/children/2/actions", "remove"),
        ] {
            assert!(change(&part, key, json!(value)).is_none());
        }
        let sequence = change(&part, "/tree/node", json!("Sequence")).unwrap();
        assert_eq!(
            sequence.form(true).value["tree"]["children"],
            part.form(true).value["tree"]["children"]
        );
        let near = change(&part, "/tree/children/1/node", json!("Target near")).unwrap();
        assert!(change(&near, "/tree/children/1/distance", json!(-1)).is_none());
    }

    #[test]
    fn do_not_offer_branches_beyond_runtime_depth() {
        let mut tree = BehaviorNode::Idle;
        for _ in 0..MAX_DEPTH {
            tree = BehaviorNode::Sequence {
                children: vec![tree],
            };
        }
        let part = brain(BrainSpec {
            tree,
            ..Default::default()
        });
        let path = format!("/tree{}/node", "/children/0".repeat(MAX_DEPTH));
        let fields = part.form(true).fields;
        let options = &fields.iter().find(|f| f["name"] == path).unwrap()["options"];
        assert!(!options.as_array().unwrap().contains(&json!("Selector")));
        assert!(change(&part, &path, json!("Sequence")).is_none());
    }
}
