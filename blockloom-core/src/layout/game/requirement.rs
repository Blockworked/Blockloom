//! Change one rule across the original canvases without rebuilding a strand.
use super::{Actor, FLOWERS, Ids, Issue, K, Op, Project, Spec, Value, gate_key, objective};
use crate::{layout::RequirementChange, ui_tree::Widget};
use std::collections::BTreeMap;

fn conflict(subject: &str) -> Issue {
    Issue::unknown(
        subject,
        "The flower rule was edited: keep the original game or restore the generated condition and objective",
    )
}

pub(in crate::layout) fn update_goal(
    project: &mut Project,
    from: &Spec,
    to: &Spec,
) -> Result<(), Issue> {
    if from.required == to.required {
        return Ok(());
    }
    let goal = project
        .world
        .interface
        .nodes
        .iter_mut()
        .find(|node| node.name == "objective")
        .and_then(|panel| panel.children.iter_mut().find(|node| node.name == "goal"));
    match goal.map(|node| &mut node.widget) {
        Some(Widget::Label { text }) if *text == objective(from) => {
            *text = objective(to);
            Ok(())
        }
        _ => Err(conflict("Objective")),
    }
}

// The source program has already passed the VM check. Only replace its original comparison.
pub(in crate::layout) fn update_block(
    actor: &mut Actor,
    from: u8,
    to: u8,
) -> Result<String, Issue> {
    let block = actor
        .graph
        .strands_mut()
        .next()
        .and_then(|strand| strand.instructions.get_mut(1))
        .ok_or_else(|| conflict(&actor.name))?;
    let (K::WaitUntil { condition } | K::If { condition, .. }) = &mut block.kind else {
        return Err(conflict(&actor.name));
    };
    let Value::Op {
        op: Op::Gte, args, ..
    } = condition
    else {
        return Err(conflict(&actor.name));
    };
    let [Value::Var { name }, Value::Number { value }] = args.as_mut_slice() else {
        return Err(conflict(&actor.name));
    };
    if name != FLOWERS || *value != f64::from(from) || block.id.is_empty() {
        return Err(conflict(&actor.name));
    }
    // Preserve the boolean slot's saved value and the enclosing instruction ID.
    *value = f64::from(to);
    Ok(block.id.clone())
}

pub(in crate::layout) fn update(
    project: &mut Project,
    ids: &Ids,
    from: &Spec,
    to: &Spec,
) -> Result<Option<RequirementChange>, Issue> {
    if from.required == to.required {
        return Ok(None);
    }
    update_goal(project, from, to)?;
    let mut blocks = BTreeMap::new();
    let gates = from.links.iter().filter(|link| link.gate).map(gate_key);
    for role in ["player".to_owned(), "bell".to_owned()]
        .into_iter()
        .chain(gates)
    {
        let actor = ids
            .get(&role)
            .and_then(|id| project.actor_mut(id))
            .ok_or_else(|| conflict(&role))?;
        let block = update_block(actor, from.required, to.required)?;
        blocks.insert(actor.name.clone(), block);
    }
    Ok(Some(RequirementChange {
        from: from.required,
        to: to.required,
        old_goal: objective(from),
        new_goal: objective(to),
        blocks,
    }))
}
