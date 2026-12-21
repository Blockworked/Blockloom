//! Git plumbing shared by review, commits and isolated merge previews.
use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::process::{Command, Output, Stdio};

pub(super) fn command(dir: &Path) -> Command {
    let mut git = background_command("git");
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            git.env_remove(key);
        }
    }
    git.current_dir(dir)
        .stdin(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "--no-pager",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "submodule.recurse=false",
        ]);
    git
}

fn checked(output: Output) -> Result<String, String> {
    if !output.status.success() {
        return Err(format!(
            "Git failed ({}): check the repository and refresh",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|_| "Git returned invalid text: use UTF-8 file and branch names".into())
}

#[derive(Clone, Copy)]
pub(super) struct Git<'a> {
    pub dir: &'a Path,
    pub index: Option<&'a Path>,
}

impl Review {
    pub fn log_tip(&self, reference: &str) -> Option<&str> {
        if let Some(name) = reference.strip_prefix("refs/heads/") {
            return self.branches.iter().find(|b| b["name"] == name)?["id"].as_str();
        }
        let (remote, name) = reference.strip_prefix("refs/remotes/")?.split_once('/')?;
        let branches = &self.remotes.iter().find(|r| r["name"] == remote)?["branches"];
        branches.as_array()?.iter().find(|b| b["name"] == name)?["id"].as_str()
    }
}

impl Git<'_> {
    pub fn command(self) -> Command {
        let mut cmd = command(self.dir);
        if let Some(index) = self.index {
            cmd.env("GIT_INDEX_FILE", index);
        }
        cmd
    }

    pub fn output(self, args: &[&str]) -> Result<Output, String> {
        self.command()
            .args(args)
            .output()
            .map_err(|e| format!("Cannot run Git ({e}): install Git and check PATH"))
    }

    pub fn run(self, args: &[&str]) -> Result<String, String> {
        checked(self.output(args)?)
    }

    pub fn check_root(self) -> Result<(), String> {
        let root = self.run(&["rev-parse", "--show-toplevel"])?;
        if Path::new(root.trim_end_matches(['\n', '\r']))
            .canonicalize()
            .ok()
            .as_deref()
            != Some(self.dir)
        {
            return Err(
                "Different Git root: open a repository rooted in the project folder".into(),
            );
        }
        Ok(())
    }

    pub fn idle(self) -> Result<(), String> {
        let meta = self.run(&["rev-parse", "--absolute-git-dir"])?;
        for name in [
            "MERGE_HEAD",
            "REBASE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-apply",
            "rebase-merge",
            "sequencer",
            "index.lock",
            "BISECT_START",
        ] {
            if Path::new(meta.trim_end()).join(name).exists() {
                return Err(
                    "Another Git operation is in progress: finish or abort it in Git, then refresh"
                        .into(),
                );
            }
        }
        Ok(())
    }

    pub fn review(self) -> Result<Review, String> {
        let branch = self
            .run(&["symbolic-ref", "--quiet", "HEAD"])
            .map_err(|_| "Detached HEAD: switch to a local branch in Git and refresh")?;
        let branch = branch
            .trim()
            .strip_prefix("refs/heads/")
            .ok_or("Invalid HEAD: check the local branch")?
            .to_owned();
        // An unborn branch has no object ID to infer the format from.
        let object_format = self
            .run(&["rev-parse", "--show-object-format=storage"])?
            .trim()
            .to_owned();
        let mut branches = Vec::new();
        let mut head = String::new();
        for line in self
            .run(&[
                "for-each-ref",
                "--sort=refname",
                "--format=%(refname:lstrip=2) %(objectname)",
                "refs/heads/",
            ])?
            .lines()
        {
            let (name, id) = line
                .split_once(' ')
                .ok_or("Invalid branch: check Git references")?;
            if name == branch {
                head = id.to_owned();
            }
            branches.push(json!({"name":name,"id":id}));
        }
        let status = self.run(&[
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=all",
        ])?;
        let remotes = remote::list(self)?;
        let mut digest = Sha256::new();
        digest.update(object_format.as_bytes());
        digest.update(json!(remotes).to_string());
        digest.update(format!("{branch}\0{head}\0{status}"));
        let mut changes = Vec::new();
        for entry in status.split_terminator('\0') {
            let path = entry
                .get(3..)
                .ok_or("Invalid Git status: check the repository")?;
            let code = &entry[..2];
            if local(path) {
                if code != "??" {
                    changes.push(Change {
                        path: path.into(),
                        code: code.into(),
                        selectable: false,
                    });
                }
                continue;
            }
            let file = self.dir.join(path);
            let regular = match fs::symlink_metadata(&file) {
                Ok(meta) if meta.is_file() => {
                    digest.update(meta.len().to_le_bytes());
                    let mut input = fs::File::open(&file)
                        .map_err(|e| format!("{path} ({e}): check read permissions"))?;
                    std::io::copy(&mut input, &mut digest)
                        .map_err(|e| format!("{path} ({e}): check read permissions"))?;
                    true
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
                _ => false,
            };
            let selectable =
                regular && (code == "??" || code.starts_with(' ') || code.ends_with(' '));
            changes.push(Change {
                path: path.into(),
                code: code.into(),
                selectable,
            });
        }
        Ok(Review {
            object_format,
            branch,
            head,
            branches,
            remotes,
            changes,
            stamp: format!("{:x}", digest.finalize()),
        })
    }

    pub fn history(self, tip: Option<&str>, limit: usize) -> Result<Vec<Value>, String> {
        let count = format!("-{limit}");
        let mut args = vec![
            "log",
            "-z",
            "--date-order",
            "--no-show-signature",
            "--format=%H%x00%P%x00%an%x00%ai%x00%s",
            &count,
        ];
        if let Some(id) = tip {
            args.push(id);
        } else {
            args.extend(["--branches", "--remotes"]);
        }
        args.push("--");
        let log = self.run(&args)?;
        Ok(log
            .split_terminator('\0')
            .collect::<Vec<_>>()
            .as_chunks::<5>()
            .0
            .iter()
            .map(|r| {
                json!({"id":r[0], "parents":r[1].split_whitespace().collect::<Vec<_>>(),
                "author":r[2], "date":r[3], "subject":r[4]})
            })
            .collect())
    }

    // Compare merges with the first parent so the list and each patch agree.
    pub fn inspect(self, commit: &Value, file: Option<&str>) -> Result<Value, String> {
        let id = commit["id"].as_str().ok_or(STALE)?;
        let changes = self.run(&[
            "show",
            "--format=",
            "--no-show-signature",
            "--no-ext-diff",
            "--no-textconv",
            "--diff-merges=first-parent",
            "--root",
            "--no-renames",
            "--name-status",
            "-z",
            id,
            "--",
        ])?;
        let files: Vec<_> = changes
            .split_terminator('\0')
            .collect::<Vec<_>>()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|r| json!({"code":r[0],"path":r[1]}))
            .collect();
        let patch = if let Some(path) = file {
            if !files.iter().any(|f| f["path"] == path) {
                return Err(STALE.into());
            }
            Some(self.patch(&[
                "show",
                "--format=",
                "--no-show-signature",
                "--diff-merges=first-parent",
                "--root",
                "--no-renames",
                "-p",
                id,
                "--",
                path,
            ])?)
        } else {
            None
        };
        let message = self.patch(&[
            "show",
            "--no-show-signature",
            "--no-patch",
            "--format=%B",
            id,
            "--",
        ])?;
        Ok(json!({"id":id,"message":message.trim_end(),"files":files,"patch":patch,"path":file}))
    }

    pub fn check_entries(self) -> Result<(), String> {
        for entry in self
            .run(&["ls-files", "--stage", "-z"])?
            .split_terminator('\0')
        {
            let (meta, path) = entry
                .split_once('\t')
                .ok_or("Invalid Git index: check staged files")?;
            if local(path) || !(meta.starts_with("100644 ") || meta.starts_with("100755 ")) {
                return Err(format!(
                    "Unsupported checkout entry {path}: keep local files, links and submodules out of the game"
                ));
            }
        }
        Ok(())
    }

    pub fn validate_index(self, state: &SharedState, folder: &Path) -> Result<(), String> {
        self.check_entries()?;
        fs::create_dir(folder)
            .map_err(|e| format!("Cannot prepare preview ({e}): check free space"))?;
        let mut prefix = std::ffi::OsString::from("--prefix=");
        prefix.push(folder);
        prefix.push("/");
        checked(
            self.command()
                .args(["checkout-index", "--all"])
                .arg(prefix)
                .output()
                .map_err(|e| format!("Cannot check out preview ({e}): check free space"))?,
        )?;
        let report = validate(state, Some(folder.to_owned()))?;
        if let Some(issue) = report.issues.iter().find(|i| i.severity == "error") {
            return Err(format!("Cannot apply this version: {}", issue.message));
        }
        project::read_project_dir(folder)?;
        Ok(())
    }
}

fn local(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or_default();
    name == ".env"
        || name.starts_with(".env.")
        || [
            ".jks",
            ".keystore",
            ".p12",
            ".pfx",
            ".pem",
            ".key",
            ".blockloom-tmp",
            ".blockloom-bak",
        ]
        .iter()
        .any(|s| lower.ends_with(s))
        || IGNORE
            .lines()
            .filter_map(|l| l.strip_prefix('/'))
            .any(|rule| {
                let rule = rule.to_ascii_lowercase();
                lower == rule || (rule.ends_with('/') && lower.starts_with(&rule))
            })
}

#[derive(Serialize)]
pub(super) struct Change {
    pub path: String,
    pub code: String,
    pub selectable: bool,
}

#[derive(Serialize)]
pub(super) struct Review {
    pub object_format: String,
    pub branch: String,
    pub head: String,
    pub branches: Vec<Value>,
    pub remotes: Vec<Value>,
    pub changes: Vec<Change>,
    pub stamp: String,
}

pub(super) fn display(bytes: &[u8]) -> String {
    if bytes.contains(&0) {
        return "Binary file".into();
    }
    let mut text = String::from_utf8_lossy(&bytes[..bytes.len().min(16384)]).into_owned();
    if bytes.len() > 16384 {
        text.push_str("\n… Preview truncated");
    }
    text
}

impl Git<'_> {
    // Pass literal NUL-delimited paths without hitting platform argument limits.
    pub fn paths(self, args: &[&str], paths: &[&str], file: &Path) -> Result<(), String> {
        fs::write(file, paths.join("\0"))
            .map_err(|e| format!("Cannot prepare file selection ({e}): check temporary storage"))?;
        let mut option = std::ffi::OsString::from("--pathspec-from-file=");
        option.push(file);
        let output = self
            .command()
            .args(args)
            .arg(option)
            .arg("--pathspec-file-nul")
            .output()
            .map_err(|e| format!("Cannot run Git ({e}): check PATH"))?;
        checked(output).map(|_| ())
    }

    pub fn patch(self, args: &[&str]) -> Result<String, String> {
        use std::io::Read;
        let mut child = self
            .command()
            .arg(args[0])
            .args(["--no-ext-diff", "--no-textconv", "--no-color"])
            .args(&args[1..])
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Cannot start Git ({e}): check PATH"))?;
        let mut buf = Vec::new();
        let read = child
            .stdout
            .take()
            .unwrap()
            .take(16385)
            .read_to_end(&mut buf);
        let status = child
            .wait()
            .map_err(|e| format!("Cannot read diff ({e}): refresh and retry"))?;
        if read.is_err() || (!status.success() && buf.len() <= 16384) {
            return Err("Cannot read diff: refresh and retry".into());
        }
        Ok(display(&buf))
    }
}
