//! Preview Git's three-way result without changing the open folder or its index.
use super::git::Git;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize)]
pub(super) struct Preview {
    pub name: String,
    pub target: String,
    pub fast_forward: bool,
    pub summary: String,
    pub conflicts: Vec<Conflict>,
    #[serde(skip)]
    pub tree: String,
}

#[derive(Serialize)]
pub(super) struct Conflict {
    path: String,
    current: bool,
    incoming: bool,
}

pub(super) fn preview(git: Git, head: &str, name: &str, target: &str) -> Result<Preview, String> {
    let base = git.run(&["merge-base", head, target])?;
    if base.trim() == target {
        return Err("Already merged: choose another branch".into());
    }
    let fast_forward = base.trim() == head;
    let output = git.output(&[
        "merge-tree",
        "--write-tree",
        "--name-only",
        "-z",
        head,
        target,
    ])?;
    let conflicted = output.status.code() == Some(1);
    if !output.status.success() && !conflicted {
        return Err(format!(
            "Cannot preview merge ({}): check the branches and use Git 2.38 or newer",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let text =
        String::from_utf8(output.stdout).map_err(|_| "Cannot preview merge: use UTF-8 paths")?;
    let mut fields = text.split_terminator('\0');
    let tree = fields
        .next()
        .ok_or("No merge tree: check the Git version")?
        .to_owned();
    let mut conflicts = vec![];
    for path in fields.by_ref().take_while(|s| !s.is_empty()) {
        let exists = |id| {
            git.run(&["ls-tree", "-z", id, "--", path])
                .map(|s| !s.is_empty())
        };
        conflicts.push(Conflict {
            path: path.into(),
            current: exists(head)?,
            incoming: exists(target)?,
        });
    }
    // A rename or directory collision can involve paths outside the unmerged entries.
    let unsupported = "Complex tree conflict: resolve the merge in Git with the editor closed";
    if conflicted && conflicts.is_empty() {
        return Err(unsupported.into());
    }
    while let Some(n) = fields.next() {
        let count = n.parse::<usize>().map_err(|_| unsupported)?;
        let kind = fields.nth(count).ok_or(unsupported)?;
        if !matches!(
            kind,
            "Auto-merging"
                | "CONFLICT (contents)"
                | "CONFLICT (binary)"
                | "CONFLICT (modify/delete)"
                | "CONFLICT (add/add)"
        ) {
            return Err(unsupported.into());
        }
        fields.next().ok_or(unsupported)?;
    }
    let summary = git.run(&[
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--stat",
        base.trim(),
        target,
        "--",
    ])?;
    Ok(Preview {
        name: name.into(),
        target: target.into(),
        fast_forward,
        summary,
        conflicts,
        tree,
    })
}

impl Preview {
    pub fn resolve(
        &self,
        index: Git,
        head: &str,
        choices: &BTreeMap<String, String>,
    ) -> Result<(), String> {
        if choices.len() != self.conflicts.len() {
            return Err("Incomplete merge: review every conflict".into());
        }
        index.run(&["read-tree", &self.tree])?;
        for file in &self.conflicts {
            let (source, keep) = match choices.get(&file.path).map(String::as_str) {
                Some("current") => (head, file.current),
                Some("incoming") => (self.target.as_str(), file.incoming),
                _ => return Err(format!("Unresolved {}: choose a version", file.path)),
            };
            if keep {
                index.run(&["restore", "--source", source, "--staged", "--", &file.path])?;
            } else {
                index.run(&["update-index", "--force-remove", "--", &file.path])?;
            }
        }
        Ok(())
    }

    pub fn finish(&self, index: Git, head: &str, branch: &str) -> Result<String, String> {
        if self.fast_forward {
            return Ok(self.target.clone());
        }
        let tree = index.run(&["write-tree"])?;
        let message = format!("Merge {} into {branch}", self.name);
        Ok(index
            .run(&[
                "commit-tree",
                tree.trim(),
                "-p",
                head,
                "-p",
                &self.target,
                "-m",
                &message,
            ])?
            .trim()
            .to_owned())
    }
}
