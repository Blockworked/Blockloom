//! Preview Git's three-way result without changing the open folder or its index.
mod hunks;
use super::git::Git;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    process::Stdio,
};

#[derive(Serialize)]
pub(super) struct Preview {
    pub name: String,
    pub target: String,
    pub fast_forward: bool,
    pub summary: String,
    pub conflicts: Vec<Conflict>,
    #[serde(skip)]
    tree: String,
}

#[derive(Clone)]
struct Blob {
    mode: String,
    id: String,
}

#[derive(Serialize)]
pub(super) struct Conflict {
    path: String,
    current: bool,
    incoming: bool,
    destinations: Vec<String>,
    originals: Vec<String>,
    text: Option<hunks::Text>,
    #[serde(skip)]
    sides: [Option<Blob>; 3],
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Choice {
    Side(String),
    Resolution {
        destination: String,
        side: Option<String>,
        edits: Option<Vec<String>>,
    },
}

const COMPLEX: &str = "Overlapping tree conflicts: resolve the merge in Git with the editor closed";

fn blob(git: Git, id: &str, path: &str) -> Result<Blob, String> {
    let entry = git.run(&["ls-tree", "-z", id, "--", path])?;
    let mut fields = entry.split_whitespace();
    let mode = fields.next().ok_or(COMPLEX)?;
    if fields.next() != Some("blob") {
        return Err(COMPLEX.into());
    }
    Ok(Blob {
        mode: mode.into(),
        id: fields.next().ok_or(COMPLEX)?.into(),
    })
}

fn renames(git: Git, base: &str, tip: &str) -> Result<BTreeMap<String, String>, String> {
    let diff = git.run(&[
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--name-status",
        "--diff-filter=R",
        "--find-renames",
        "-z",
        base,
        tip,
        "--",
    ])?;
    let mut fields = diff.split_terminator('\0');
    let mut names = BTreeMap::new();
    while fields.next().is_some() {
        let old = fields.next().ok_or(COMPLEX)?;
        names.insert(fields.next().ok_or(COMPLEX)?.into(), old.into());
    }
    Ok(names)
}

pub(super) fn preview(git: Git, head: &str, name: &str, target: &str) -> Result<Preview, String> {
    let base = git.run(&["merge-base", head, target])?;
    let base = base.trim();
    if base == target {
        return Err("Already merged: choose another branch".into());
    }
    let output = git.output(&["merge-tree", "--write-tree", "-z", head, target])?;
    if !output.status.success() && output.status.code() != Some(1) {
        return Err(format!(
            "Cannot preview merge ({}): check the branches and use Git 2.38 or newer",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let text =
        String::from_utf8(output.stdout).map_err(|_| "Cannot preview merge: use UTF-8 paths")?;
    let mut fields = text.split_terminator('\0');
    let tree = fields.next().ok_or(COMPLEX)?.to_owned();
    let mut files = BTreeMap::<String, [Option<Blob>; 3]>::new();
    for stage in fields.by_ref().take_while(|s| !s.is_empty()) {
        let (meta, path) = stage.split_once('\t').ok_or(COMPLEX)?;
        let mut parts = meta.split(' ');
        let mode = parts.next().ok_or(COMPLEX)?;
        let id = parts.next().ok_or(COMPLEX)?;
        let slot = match parts.next() {
            Some("1") => 0,
            Some("2") => 1,
            Some("3") => 2,
            _ => return Err(COMPLEX.into()),
        };
        if !matches!(mode, "100644" | "100755") {
            return Err(COMPLEX.into());
        }
        files.entry(path.into()).or_default()[slot] = Some(Blob {
            mode: mode.into(),
            id: id.into(),
        });
    }
    let mut destinations = BTreeMap::new();
    while let Some(n) = fields.next() {
        let count = n.parse::<usize>().map_err(|_| COMPLEX)?;
        let paths = fields.by_ref().take(count).collect::<Vec<_>>();
        let kind = fields.next().ok_or(COMPLEX)?;
        fields.next().ok_or(COMPLEX)?;
        match (kind, paths.as_slice()) {
            ("CONFLICT (rename/rename)", [old, ours, theirs]) => {
                // Git may have put the same marker-filled blob at both destinations.
                if !git.run(&["ls-tree", "-z", &tree, "--", old])?.is_empty() {
                    return Err(COMPLEX.into());
                }
                let original = files.get_mut(*old).ok_or(COMPLEX)?;
                if original[1].is_some() || original[2].is_some() {
                    return Err(COMPLEX.into());
                }
                original[1] = Some(blob(git, head, ours)?);
                original[2] = Some(blob(git, target, theirs)?);
                for path in [*ours, *theirs] {
                    if files.remove(path).ok_or(COMPLEX)?.iter().flatten().count() != 1 {
                        return Err(COMPLEX.into());
                    }
                }
                destinations.insert(old.to_string(), vec![ours.to_string(), theirs.to_string()]);
            }
            ("CONFLICT (rename/delete)" | "CONFLICT (directory rename suggested)", [new, old]) => {
                // The old path can have been reused by another, clean addition.
                if git.run(&["ls-tree", "-z", &tree, "--", old])?.is_empty() {
                    destinations.insert(new.to_string(), vec![new.to_string(), old.to_string()]);
                }
            }
            (
                "Auto-merging"
                | "CONFLICT (contents)"
                | "CONFLICT (binary)"
                | "CONFLICT (add/add)"
                | "CONFLICT (modify/delete)",
                _,
            ) => {}
            _ => return Err(COMPLEX.into()),
        }
    }
    if !output.status.success() && files.is_empty() {
        return Err(COMPLEX.into());
    }
    let mut conflicts = vec![];
    if !files.is_empty() {
        let ours = renames(git, base, head)?;
        let theirs = renames(git, base, target)?;
        for (path, sides) in files {
            let mut names = destinations
                .remove(&path)
                .unwrap_or_else(|| vec![path.clone()]);
            let mut originals = vec![];
            if names.len() == 1 {
                let a = ours.get(&path);
                let b = theirs.get(&path);
                if let Some(old) = a.or(b) {
                    if git.run(&["ls-tree", "-z", &tree, "--", old])?.is_empty() {
                        names.push(old.clone());
                    }
                    if sides[0].is_none() && sides[1].is_some() && sides[2].is_some() && a != b {
                        let first = a.unwrap_or(&path);
                        let last = b.unwrap_or(&path);
                        if [first, last].iter().all(|p| {
                            *p == &path
                                || git
                                    .run(&["ls-tree", "-z", &tree, "--", p])
                                    .is_ok_and(|s| s.is_empty())
                        }) {
                            originals = vec![first.clone(), last.clone()];
                        }
                    }
                }
            } else if sides[1].is_some() && sides[2].is_some() {
                originals = names.clone();
            }
            conflicts.push(Conflict {
                current: sides[1].is_some(),
                incoming: sides[2].is_some(),
                destinations: names,
                originals,
                text: hunks::read(git, &sides)?,
                path,
                sides,
            });
        }
    }
    if !destinations.is_empty() {
        return Err(COMPLEX.into());
    }
    let summary = git.run(&[
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--stat",
        base,
        target,
        "--",
    ])?;
    Ok(Preview {
        name: name.into(),
        target: target.into(),
        fast_forward: base == head,
        summary,
        conflicts,
        tree,
    })
}

fn put(index: Git, path: &str, blob: &Blob, used: &mut BTreeSet<String>) -> Result<(), String> {
    if !used.insert(path.to_lowercase()) {
        return Err(format!(
            "Duplicate destination {path}: choose distinct paths"
        ));
    }
    index.run(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &blob.mode,
        &blob.id,
        path,
    ])?;
    Ok(())
}

impl Preview {
    pub fn compare(&self, git: Git, head: &str, path: &str) -> Result<String, String> {
        let file = self
            .conflicts
            .iter()
            .find(|c| c.path == path)
            .ok_or(COMPLEX)?;
        match (&file.sides[1], &file.sides[2]) {
            (Some(a), Some(b)) if a.id == b.id => {
                Ok("Identical contents. Choose the final filename.".into())
            }
            (Some(a), Some(b)) => git.patch(&["diff", &a.id, &b.id, "--"]),
            _ => git.patch(&["diff", head, &self.target, "--", path]),
        }
    }

    pub fn resolve(&self, index: Git, choices: &BTreeMap<String, Choice>) -> Result<(), String> {
        if choices.len() != self.conflicts.len() {
            return Err("Incomplete merge: review every conflict".into());
        }
        index.run(&["read-tree", &self.tree])?;
        for file in &self.conflicts {
            for path in &file.destinations {
                index.run(&["update-index", "--force-remove", "--", path])?;
            }
        }
        let mut used = BTreeSet::new();
        for file in &self.conflicts {
            let invalid = "Invalid conflict choice: review the file and its destination";
            let (path, side, edits) = match choices.get(&file.path).ok_or(invalid)? {
                Choice::Side(side) if file.destinations.len() == 1 => {
                    (file.path.as_str(), Some(side.as_str()), None)
                }
                Choice::Resolution {
                    destination,
                    side,
                    edits,
                } if file.destinations.contains(destination) => {
                    (destination.as_str(), side.as_deref(), edits.as_deref())
                }
                _ => return Err(invalid.into()),
            };
            match (side, edits) {
                (Some("both"), None) if file.originals.len() == 2 => {
                    for (i, path) in file.originals.iter().enumerate() {
                        put(
                            index,
                            path,
                            file.sides[i + 1].as_ref().ok_or(invalid)?,
                            &mut used,
                        )?;
                    }
                }
                (Some(side @ ("current" | "incoming")), None) => {
                    if let Some(blob) = &file.sides[if side == "current" { 1 } else { 2 }] {
                        put(index, path, blob, &mut used)?;
                    }
                }
                (None, Some(edits)) => {
                    let text = file.text.as_ref().ok_or(invalid)?.assemble(edits)?;
                    let mut child = index
                        .command()
                        .args(["hash-object", "-w", "--stdin"])
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .spawn()
                        .map_err(|e| e.to_string())?;
                    let wrote = child.stdin.take().unwrap().write_all(text.as_bytes());
                    let output = child.wait_with_output().map_err(|e| e.to_string())?;
                    if wrote.is_err() || !output.status.success() {
                        return Err("Could not save resolution: check free space".into());
                    }
                    let mut blob = file.sides[1]
                        .as_ref()
                        .or(file.sides[2].as_ref())
                        .ok_or(invalid)?
                        .clone();
                    blob.id = String::from_utf8_lossy(&output.stdout).trim().into();
                    put(index, path, &blob, &mut used)?;
                }
                _ => return Err(invalid.into()),
            }
        }
        Ok(())
    }

    pub fn finish(
        &self,
        index: Git,
        head: &str,
        branch: &str,
        remote: Option<&str>,
    ) -> Result<String, String> {
        if self.fast_forward {
            return Ok(self.target.clone());
        }
        let tree = index.run(&["write-tree"])?;
        let source = remote
            .map(|name| format!("{name}/{}", self.name))
            .unwrap_or_else(|| self.name.clone());
        let message = format!("Merge {source} into {branch}");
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
