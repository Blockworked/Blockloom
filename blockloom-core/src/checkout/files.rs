use super::{INDEX_FILE, Issues, PROJECT_FILE, issue, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::Path;

// Only read files found during the walk. Paths supplied by documents never reach fs::open.
#[derive(Default)]
pub(super) struct Files {
    pub(super) paths: BTreeSet<String>,
    folded: BTreeMap<String, String>,
    pointers: BTreeSet<String>,
}

impl Files {
    pub(super) fn scan(&mut self, root: &Path, out: &mut Issues) {
        let mut pending = vec![String::new()];
        while let Some(dir) = pending.pop() {
            let entries = match fs::read_dir(root.join(&dir)) {
                Ok(entries) => entries,
                Err(e) => {
                    issue(
                        out,
                        &dir,
                        format!("cannot list files ({e}): check folder permissions"),
                    );
                    continue;
                }
            };
            for item in entries {
                let Ok(entry) = item else {
                    issue(out, &dir, "cannot list an entry: check folder permissions");
                    continue;
                };
                let Ok(name) = entry.file_name().into_string() else {
                    issue(out, &dir, "invalid filename: rename it using UTF-8");
                    continue;
                };
                let path = if dir.is_empty() {
                    if !matches!(
                        name.as_str(),
                        PROJECT_FILE
                            | INDEX_FILE
                            | "assets"
                            | "terrain"
                            | ".blockloom"
                            | "plugins.json"
                            | "plugins.lock"
                    ) {
                        continue;
                    }
                    name
                } else {
                    if dir == ".blockloom"
                        && !matches!(
                            name.as_str(),
                            "pipeline.json" | "probes" | "plugin-data" | "imports.json"
                        )
                    {
                        continue;
                    }
                    format!("{dir}/{name}")
                };
                if let Some(other) = self.folded.insert(path.to_lowercase(), path.clone()) {
                    let mut pair = [other.as_str(), &path];
                    pair.sort();
                    issue(
                        out,
                        pair[0],
                        format!("differs from {} only by case: rename one of them", pair[1]),
                    );
                }
                match entry.file_type() {
                    Ok(ty) if ty.is_dir() => pending.push(path),
                    Ok(ty) if ty.is_file() => match lfs_pointer(&entry.path()) {
                        Ok(true) => {
                            issue(
                                out,
                                &path,
                                "Git LFS pointer: run git lfs pull before opening",
                            );
                            self.pointers.insert(path);
                        }
                        Err(e) => issue(
                            out,
                            &path,
                            format!("cannot read file ({e}): check permissions"),
                        ),
                        _ => {
                            self.paths.insert(path);
                        }
                    },
                    _ => issue(
                        out,
                        &path,
                        "unsupported link or special file: use a regular project file",
                    ),
                }
            }
        }
    }

    pub(super) fn read<T: serde::de::DeserializeOwned>(
        &self,
        dir: &Path,
        path: &str,
        out: &mut Issues,
    ) -> Option<T> {
        if self.pointers.contains(path) {
            return None;
        }
        if !self.paths.contains(path) {
            issue(
                out,
                path,
                "file unavailable: restore it with the exact spelling and case",
            );
            return None;
        }
        match fs::read(dir.join(path))
            .map_err(|e| e.to_string())
            .and_then(|bytes| json::parse(&bytes))
        {
            Ok(value) => Some(value),
            Err(e) => {
                issue(
                    out,
                    path,
                    format!("invalid file ({e}): resolve the merge or restore a valid copy"),
                );
                None
            }
        }
    }

    pub(super) fn require(&self, owner: &str, path: &str, out: &mut Issues) {
        if !self.paths.contains(path) && !self.pointers.contains(path) {
            issue(
                out,
                owner,
                format!("missing {path:?}: restore the file or update the reference"),
            );
        }
    }
}

fn lfs_pointer(path: &Path) -> std::io::Result<bool> {
    let mut prefix = Vec::new();
    fs::File::open(path)?.take(1024).read_to_end(&mut prefix)?;
    Ok(
        prefix.starts_with(b"version https://git-lfs.github.com/spec/v1")
            && prefix
                .split(|b| *b == b'\n')
                .any(|line| line.starts_with(b"oid sha256:")),
    )
}
