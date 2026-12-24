//! Canvas commands that work inside a custom reporter's branch, for every
//! editor: the desktop backend and the web Studio run the same ones.

use blockstitch_core::editor::{BRANCH_COMMANDS, BranchCodec, CANVAS_ARG_KEYS};
use blockstitch_core::graph::Fragment;
use serde_json::Value;

use crate::blocks::{ActorGraph, Instruction, InstructionKind};
use crate::wire::{from_wire, to_wire};

/// Whether `command`'s arguments name a reporter branch.
pub fn targeted(command: &str, args: &Value) -> bool {
    BRANCH_COMMANDS.contains(&command)
        && blockstitch_core::editor::targets_reporter_branch(args, CANVAS_ARG_KEYS)
}

/// Runs a [`targeted`] command. Call it on a clone and keep the clone only
/// on `Ok`.
pub fn edit(graph: &mut ActorGraph, command: &str, args: &Value) -> Result<Value, String> {
    // Branch bodies are kept in the canvas's flat shape.
    let read = |body: &[Value]| body.iter().cloned().map(from_wire).collect();
    let instruction = |json: &Value| from_wire::<Instruction>(json.clone());
    let fragment = |copied: &Fragment<InstructionKind>| to_wire(copied);
    graph.edit_reporter_branch(
        command,
        args,
        &BranchCodec {
            read: &read,
            write: &to_wire::<Instruction>,
            instruction: &instruction,
            fragment: &fragment,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Value as Block;
    use blockstitch_core::editor::{PathStep, REPORTER_BRANCH_PREFIX, ValueLocation};

    #[test]
    fn a_reporter_branch_keeps_its_body_in_the_canvas_shape() {
        let mut graph = ActorGraph::default();
        let reporter = Block::Call {
            block_id: "r".to_string(),
            args: Vec::new(),
            branches: Vec::new(),
            saved: Box::new(Block::number(0.0)),
        };
        let strand = graph.add_strand(
            0,
            0,
            vec![Instruction::new(InstructionKind::Say { text: reporter })],
        );
        let location = ValueLocation::Field {
            strand_id: strand,
            index: vec![PathStep::at(0)],
            field_id: "SayText".to_string(),
            path: Vec::new(),
        };
        let branch = format!(
            "{REPORTER_BRANCH_PREFIX}{}",
            serde_json::json!({ "location": location, "slot": 0 })
        );
        let args = serde_json::json!({
            "strandId": branch,
            "path": [{ "index": 0 }],
            "instruction": { "id": "m", "type": "Move", "steps": { "kind": "Number", "value": 5 } },
        });
        assert!(targeted("add_instruction", &args));
        assert!(!targeted("add_strand", &args));
        edit(&mut graph, "add_instruction", &args).unwrap();
        let Some(Block::Call { branches, .. }) = graph.value_at(&location) else {
            panic!("no reporter")
        };
        assert_eq!(branches[0][0]["type"], "Move");
        assert_eq!(graph.strands.len(), 1);
    }
}
