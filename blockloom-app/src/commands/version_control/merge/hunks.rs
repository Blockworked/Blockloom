//! Rebuild the non-conflicting regions on the backend. Only hunk text is editable.
use super::{Blob, Git};
use serde::Serialize;
use std::fs;

const LIMIT: usize = 2 * 1024 * 1024;
const MARKERS: [&str; 4] = [
    "<<<<<<<<<<<<<<< Current",
    "||||||||||||||| Base",
    "===============",
    ">>>>>>>>>>>>>>> Incoming",
];

#[derive(Serialize)]
pub(super) struct Hunk {
    current: String,
    base: String,
    incoming: String,
    before: String,
    after: String,
    suggestion: Option<String>,
}

#[derive(Default, Serialize)]
pub(super) struct Text {
    hunks: Vec<Hunk>,
    #[serde(skip)]
    fixed: Vec<String>,
}

fn marked(text: &str) -> bool {
    text.lines().any(|line| {
        ["<<<<<<<", "|||||||", "=======", ">>>>>>>"]
            .iter()
            .any(|m| line.starts_with(m))
    })
}

pub(super) fn read(git: Git, sides: &[Option<Blob>; 3]) -> Result<Option<Text>, String> {
    let mut inputs = [String::new(), String::new(), String::new()];
    for (slot, blob) in sides.iter().enumerate() {
        let Some(blob) = blob else { continue };
        let size = git.run(&["cat-file", "-s", &blob.id])?;
        if size.trim().parse::<usize>().unwrap_or(usize::MAX) > LIMIT {
            return Ok(None);
        }
        let bytes = git.output(&["cat-file", "blob", &blob.id])?;
        if !bytes.status.success() {
            return Err("Cannot read conflict: fetch the missing Git objects".into());
        }
        let Ok(text) = String::from_utf8(bytes.stdout) else {
            return Ok(None);
        };
        if text.contains('\0')
            || marked(&text)
            || text.starts_with("version https://git-lfs.github.com/spec/")
        {
            return Ok(None);
        }
        inputs[slot] = text;
    }
    let [base, current, incoming] = inputs;
    let whole = |current, base, incoming, suggestion| {
        Some(Text {
            fixed: vec![String::new(), String::new()],
            hunks: vec![Hunk {
                current,
                base,
                incoming,
                before: String::new(),
                after: String::new(),
                suggestion,
            }],
        })
    };
    if sides[1].is_none() || sides[2].is_none() {
        return Ok(whole(current, base, incoming, None));
    }
    let temp = tempfile::tempdir()
        .map_err(|e| format!("Cannot prepare hunks ({e}): check temporary storage"))?;
    let paths = ["current", "base", "incoming"].map(|n| temp.path().join(n));
    for (path, contents) in paths.iter().zip([&current, &base, &incoming]) {
        fs::write(path, contents)
            .map_err(|e| format!("Cannot write hunk preview ({e}): check free space"))?;
    }
    let output = git
        .command()
        .args([
            "merge-file",
            "-p",
            "--diff3",
            "--marker-size=15",
            "-L",
            "Current",
            "-L",
            "Base",
            "-L",
            "Incoming",
        ])
        .args(paths)
        .output()
        .map_err(|e| format!("Cannot compute hunks ({e}): check Git"))?;
    if !matches!(output.status.code(), Some(0..=127)) {
        return Ok(None);
    }
    let merged =
        String::from_utf8(output.stdout).map_err(|_| "Invalid text merge: choose a whole file")?;
    if output.status.success() {
        return Ok(whole(current, base, incoming, Some(merged)));
    }
    let mut result = Text::default();
    let mut part = String::new();
    let mut values = Vec::new();
    for line in merged.split_inclusive('\n') {
        if line.trim_end_matches(['\n', '\r']) == MARKERS[values.len()] {
            values.push(std::mem::take(&mut part));
            if values.len() == 4 {
                let mut take = values.drain(..);
                result.fixed.push(take.next().unwrap());
                result.hunks.push(Hunk {
                    current: take.next().unwrap(),
                    base: take.next().unwrap(),
                    incoming: take.next().unwrap(),
                    before: String::new(),
                    after: String::new(),
                    suggestion: None,
                });
            }
        } else {
            part.push_str(line);
        }
    }
    if !values.is_empty() || result.hunks.is_empty() {
        return Ok(None);
    }
    result.fixed.push(part);
    for (i, hunk) in result.hunks.iter_mut().enumerate() {
        let before = &result.fixed[i];
        hunk.before = before
            .lines()
            .rev()
            .take(2)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        hunk.after = result.fixed[i + 1]
            .lines()
            .take(2)
            .collect::<Vec<_>>()
            .join("\n");
    }
    Ok(Some(result))
}

impl Text {
    pub fn assemble(&self, edits: &[String]) -> Result<String, String> {
        if edits.len() != self.hunks.len() {
            return Err("Incomplete edit: resolve each hunk".into());
        }
        let mut result = self.fixed[0].clone();
        for (i, edit) in edits.iter().enumerate() {
            if marked(edit) || edit.contains('\0') {
                return Err(
                    "Unresolved text: remove conflict markers and binary characters".into(),
                );
            }
            result.push_str(edit);
            // Replacing a selection can also remove its last line break.
            if !edit.is_empty() && !edit.ends_with('\n') && !self.fixed[i + 1].is_empty() {
                if self.hunks[i].current.ends_with("\r\n") {
                    result.push('\r');
                }
                result.push('\n');
            }
            result.push_str(&self.fixed[i + 1]);
        }
        Ok(result)
    }
}
