//! Saved-folder validation and local Git operations for the open project.
mod git;
mod merge;
mod remote;
use super::{lock, problems::Problem, project_dir};
use crate::state::SharedState;
use blockloom_core::{checkout, process::background_command, project, sync};
use blockloom_plugin_host::{
    cache, install,
    lock::{LOCK_FILE, LockedPackage, PLUGINS_FILE, ProjectPlugins},
    package::Package,
    source::Source,
};
use serde::Serialize;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const IGNORE: &str = "\
/plugins.local.json
/.blockloom/lock.json
/.blockloom/revision.json
/.blockloom/hub.json
/.blockloom/focus.json
/.blockloom/layout.json
/.blockloom/build/
/.blockloom/ide/
/.blockloom/runtime/
/.blockloom/cooked/
/.blockloom/backups/
/.blockloom/plugin-history/
/.blockloom/plugin-migrations/
/references/motions/*/footage/
/Cargo.toml
/Cargo.lock
/target/
/dist/
*.blockloom-tmp
*.blockloom-bak
*.keystore
*.jks
/.env
";

const ATTRIBUTES: &str = "\
*.blockloom text eol=lf
*.blockscene text eol=lf
*.blockprefab text eol=lf
*.blockmaterial text eol=lf
*.blockenv text eol=lf
*.blockgen text eol=lf
*.blockprofile text eol=lf
/assets.index text eol=lf
/plugins.json text eol=lf
/plugins.lock text eol=lf
";

#[derive(Serialize)]
pub(crate) struct Report {
    repository: &'static str,
    valid: bool,
    issues: Vec<Problem>,
}

fn repository(dir: &Path) -> Result<&'static str, String> {
    for parent in dir.ancestors() {
        match fs::symlink_metadata(parent.join(".git")) {
            Ok(_) => return Ok(if parent == dir { "project" } else { "parent" }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => {
                return Err(format!(
                    "Cannot inspect Git metadata ({e}): check folder permissions"
                ));
            }
        }
    }
    Ok("none")
}

pub(crate) fn validate(state: &SharedState, path: Option<PathBuf>) -> Result<Report, String> {
    let dir = match path {
        Some(dir) => dir,
        None => project_dir(&lock(state)?)?,
    };
    let dir = dir
        .canonicalize()
        .map_err(|e| format!("Cannot find project ({e}): choose a project folder"))?;
    let mut issues: Vec<_> = checkout::validate(&dir)
        .into_iter()
        .map(|issue| Problem::new("project", "error", issue.message).at(&issue.path, None))
        .collect();
    if !issues
        .iter()
        .any(|p| matches!(p.path.as_deref(), Some(PLUGINS_FILE | LOCK_FILE)))
    {
        check_plugins(&dir, &mut issues);
    }
    Ok(Report {
        repository: repository(&dir)?,
        valid: !issues.iter().any(|p| p.severity == "error"),
        issues,
    })
}

fn check_plugins(dir: &Path, issues: &mut Vec<Problem>) {
    let files = ProjectPlugins::new(dir);
    let mut report = |file, severity, message| {
        issues.push(Problem::new("plugins", severity, message).at(file, None))
    };
    let plugins = match files.read_plugins() {
        Ok(plugins) => plugins,
        Err(e) => return report(PLUGINS_FILE, "error", format!("{e}: restore plugins.json")),
    };
    let lock = match files.read_lock() {
        Ok(lock) => lock,
        Err(e) => return report(LOCK_FILE, "error", format!("{e}: restore plugins.lock")),
    };
    if !install::lock_satisfies(&plugins, &lock) {
        report(
            LOCK_FILE,
            "error",
            "plugins.lock does not match plugins.json: restore or update them together".into(),
        );
    }
    let cache = cache::Cache::new(cache::default_root());
    for package in lock.packages {
        let id = &package.id;
        if blockloom_plugin_api::id::validate_plugin_id(id).is_err()
            || package.hash.len() != 64
            || !package.hash.bytes().all(|c| c.is_ascii_hexdigit())
        {
            report(
                LOCK_FILE,
                "error",
                format!("Invalid package ID or content hash for {id}: restore plugins.lock"),
            );
        } else if package.dev {
            if let Err(message) = check_bundled_plugin(dir, &package) {
                report(LOCK_FILE, "error", message);
            }
        } else if cache.get(id, &package.version, &package.hash).is_none() {
            report(
                LOCK_FILE,
                "warning",
                format!(
                    "{id} {} is absent from this machine's cache: install the locked package before Play",
                    package.version
                ),
            );
        }
    }
}

// A development lock can travel with the game if the checkout contains the exact package.
fn check_bundled_plugin(dir: &Path, locked: &LockedPackage) -> Result<(), String> {
    let id = &locked.id;
    let external = || {
        format!(
            "{id} uses a machine-specific override: copy the plugin into the project and sync its relative path in Plugins"
        )
    };
    let Source::Path(path) = &locked.source else {
        return Err(external());
    };
    let relative = path.to_str().ok_or_else(external)?;
    if blockloom_plugin_api::id::validate_package_path(relative).is_err()
        || relative
            .split('/')
            .any(|part| part.eq_ignore_ascii_case(".git"))
    {
        return Err(external());
    }

    // Check each directory and the manifest before Package::load opens any file.
    let mut root = dir.to_owned();
    let missing =
        || format!("{id} is incomplete: include the entire {relative} folder with plugins.lock");
    for part in relative.split('/') {
        root.push(part);
        if !fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir()) {
            return Err(missing());
        }
    }
    if !fs::symlink_metadata(root.join("plugin.json")).is_ok_and(|m| m.is_file()) {
        return Err(missing());
    }
    let package = Package::load(&root).map_err(|e| {
        format!("{id} failed verification: include all files in {relative} or reseal the plugin and sync it ({e})")
    })?;
    if package.manifest.id != *id
        || package.manifest.version != locked.version
        || package.content_hash != locked.hash
    {
        return Err(format!(
            "{id} differs from plugins.lock: sync the plugin and include {relative} and plugins.lock together"
        ));
    }
    Ok(())
}

fn create_policy(dir: &Path, name: &str, contents: &str) -> Result<(), String> {
    let mut file = fs::File::create_new(dir.join(name))
        .map_err(|e| format!("Cannot create {name} ({e}): check the project folder"))?;
    file.write_all(contents.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("Cannot finish {name} ({e}): check disk space and review the file"))
}

pub(crate) fn initialize(
    state: &SharedState,
    expected: PathBuf,
    object_format: Option<String>,
) -> Result<Report, String> {
    let format = match object_format.as_deref() {
        None => None,
        Some("sha1") => Some("--object-format=sha1"),
        Some("sha256") => Some("--object-format=sha256"),
        Some(_) => return Err("Unknown Git object format: choose sha1 or sha256".into()),
    };
    let dir = {
        let s = lock(state)?;
        let dir = project_dir(&s)?;
        if dir != expected
            || !s.open.as_ref().is_some_and(|p| p.owns_lock)
            || !sync::read_lock(&dir).is_some_and(|owner| owner.session == s.session_id)
        {
            return Err(
                "The project or owner changed: open the project as its owner and try again".into(),
            );
        }
        dir.canonicalize()
            .map_err(|e| format!("Cannot find project ({e}): reopen the folder"))?
    };
    if repository(&dir)? != "none" {
        return Err("This folder is already under Git: use the existing repository".into());
    }
    if !project::is_project_dir(&dir) {
        return Err("Missing project.blockloom: restore the project before setting up Git".into());
    }
    for name in [".gitignore", ".gitattributes"] {
        if !matches!(fs::symlink_metadata(dir.join(name)), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        {
            return Err(format!(
                "Cannot safely create {name}: keep your rules and initialize Git manually"
            ));
        }
    }
    let output = git::command(&dir)
        .args(["init", "--quiet", "--template=", "--initial-branch=main"])
        .args(format)
        .output()
        .map_err(|e| format!("Cannot start Git ({e}): install Git and check PATH"))?;
    if !output.status.success() {
        return Err(format!(
            "Git initialization failed ({}): check permissions and Git version",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    create_policy(&dir, ".gitignore", IGNORE)?;
    create_policy(&dir, ".gitattributes", ATTRIBUTES)?;
    validate(state, Some(dir))
}

use crate::{
    AppHandle,
    state::{AppState, OpenProject},
};
use git::{Git, Review};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

const STALE: &str = "The project or branch changed: refresh and review again";

fn ready(s: &AppState, dir: &Path) -> Result<(), String> {
    let open = s.open.as_ref().ok_or(STALE)?;
    if !open.owns_lock || !sync::read_lock(dir).is_some_and(|l| l.session == s.session_id) {
        return Err("Another session owns the folder: reopen as the owner".into());
    }
    if open.dirty.load(Ordering::SeqCst)
        || !open.tracker.unsaved.is_empty()
        || s.interface_edit.is_some()
        || open.loaded_revision() != sync::read_revision(dir)
    {
        return Err("Unsaved or stale project: save or reload, then refresh".into());
    }
    if s.running || open.tracker.coedit.is_some() {
        return Err("Project in use: stop Play and co-editing first".into());
    }
    Ok(())
}

fn reload(s: &mut AppState, app: &AppHandle, dir: &Path) -> Result<(), String> {
    let mut project = match project::read_project_dir(dir) {
        Ok(p) => p,
        Err(e) => {
            super::close_open_project(s, false)?;
            super::emit(app, s);
            return Err(format!(
                "Checkout changed but failed to open ({e}): inspect the project in Git before reopening"
            ));
        }
    };
    project.active_scene = project.boot_scene_id();
    let path = s.open.as_ref().ok_or(STALE)?.dir.clone();
    s.interface_layout = None;
    s.interface_design = None;
    s.selected_actor = None;
    s.invalid_field_buffers.clear();
    s.runtime = None;
    s.paused = false;
    s.preview_port = None;
    s.preview_headless = false;
    s.status = None;
    s.log.clear();
    s.picked_tile = None;
    s.open = Some(OpenProject::new(
        project,
        path,
        sync::bump_revision(dir),
        true,
        false,
    ));
    s.layout.clear();
    s.publisher.reset();
    super::sync_ide(dir);
    super::emit(app, s);
    Ok(())
}

fn branch_target<'a>(review: &'a Review, args: &Value) -> Result<(&'a str, &'a str), String> {
    let branches = if let Some(remote) = args["remote"].as_str() {
        review
            .remotes
            .iter()
            .find(|r| r["name"] == remote)
            .and_then(|r| r["branches"].as_array())
            .ok_or(STALE)?
    } else {
        &review.branches
    };
    let branch = branches
        .iter()
        .find(|b| b["name"] == args["name"] && b["id"] == args["target"])
        .ok_or(STALE)?;
    let name = branch["name"].as_str().ok_or(STALE)?;
    if (args["remote"].is_null() && name == review.branch)
        || name.starts_with('-')
        || review.head.is_empty()
    {
        return Err("Cannot change branches: commit first and choose another local branch".into());
    }
    Ok((name, branch["id"].as_str().ok_or(STALE)?))
}

fn commit_selected(
    git: Git,
    index: Git,
    review: &Review,
    args: &Value,
    state: &SharedState,
    folder: &Path,
) -> Result<(), String> {
    let message = args["message"].as_str().unwrap_or_default().trim();
    let files = args["files"]
        .as_array()
        .ok_or("Missing files: select changes to commit")?;
    if message.is_empty() || files.is_empty() {
        return Err("Incomplete commit: select changes and enter a message".into());
    }
    let mut paths = vec![];
    let mut new = vec![];
    for file in files {
        let entry = review
            .changes
            .iter()
            .find(|c| c.selectable && file == &c.path)
            .ok_or(STALE)?;
        paths.push(entry.path.as_str());
        if entry.code == "??" {
            new.push(entry.path.as_str());
        }
    }
    if !review.head.is_empty() {
        index.run(&["read-tree", &review.head])?;
    }
    let list = folder.with_file_name("paths");
    index.paths(&["add"], &paths, &list)?;
    index.validate_index(state, folder)?;
    if git.review()?.stamp != review.stamp {
        return Err(STALE.into());
    }
    // --only leaves unrelated staged changes intact. New paths need an index entry first.
    if !new.is_empty() {
        git.run(&["var", "GIT_AUTHOR_IDENT"])?;
        git.run(&["var", "GIT_COMMITTER_IDENT"])?;
        git.paths(&["add", "--intent-to-add"], &new, &list)?;
    }
    git.paths(
        &["commit", "--only", "--quiet", "-m", message],
        &paths,
        &list,
    )?;
    Ok(())
}

pub(crate) fn run(state: &SharedState, app: &AppHandle, args: Value) -> Result<Value, String> {
    let mut s = lock(state)?;
    let path = project_dir(&s)?;
    if args["path"] != json!(path) {
        return Err(STALE.into());
    }
    let dir = path
        .canonicalize()
        .map_err(|e| format!("Missing project ({e}): reopen the folder"))?;
    let action = args["action"].as_str().unwrap_or("status");
    if repository(&dir)? != "project" {
        if action != "status" {
            return Err(STALE.into());
        }
        return Ok(json!(validate(state, Some(dir))?));
    }
    let git = Git {
        dir: &dir,
        index: None,
    };
    git.check_root()?;
    let limit = args["limit"].as_u64().unwrap_or(50).clamp(1, 5000) as usize;
    // Inspect immutable objects without hashing worktree assets or validating the game again.
    if action == "inspect" {
        let tip = match args["logRef"].as_str() {
            Some(r) if r.starts_with("refs/heads/") || r.starts_with("refs/remotes/") => {
                Some(git.run(&["show-ref", "--verify", "--hash", r])?)
            }
            Some(_) => return Err(STALE.into()),
            None => None,
        };
        let id = args["id"].as_str().ok_or(STALE)?;
        let history = git.history(tip.as_deref().map(str::trim), limit)?;
        let commit = history.iter().find(|c| c["id"] == id).ok_or(STALE)?;
        return Ok(json!({"git":{"inspection":git.inspect(commit, args["file"].as_str())?}}));
    }
    let mut review = git.review()?;
    let mut preview = None;
    let mut detail = None;
    let mut reloaded = false;
    let mut notice = "";
    let mut source_remote = None;
    if action != "status" {
        if args["stamp"] != review.stamp {
            return Err(STALE.into());
        }
        git.idle()?;
        if !matches!(action, "show" | "diff" | "compare") {
            ready(&s, &dir)?;
        }
        let temp = tempfile::tempdir()
            .map_err(|e| format!("Cannot create Git preview ({e}): check temporary storage"))?;
        let index_path = temp.path().join("index");
        let index = Git {
            dir: &dir,
            index: Some(&index_path),
        };
        let folder = temp.path().join("game");
        match action {
            "show" => {}
            "diff" => {
                let change = review
                    .changes
                    .iter()
                    .find(|c| args["file"] == c.path && c.selectable)
                    .ok_or(STALE)?;
                if change.code == "??" || review.head.is_empty() {
                    let mut bytes = Vec::new();
                    use std::io::Read;
                    fs::File::open(dir.join(&change.path))
                        .and_then(|f| f.take(16385).read_to_end(&mut bytes))
                        .map_err(|e| format!("Cannot read file ({e}): check permissions"))?;
                    detail = Some(git::display(&bytes));
                } else {
                    detail = Some(git.patch(&["diff", &review.head, "--", &change.path])?);
                }
            }
            "commit" => {
                commit_selected(git, index, &review, &args, state, &folder)?;
                notice = "Committed";
            }
            "delete" => {
                if !args["remote"].is_null() {
                    return Err(STALE.into());
                }
                let (name, id) = branch_target(&review, &args)?;
                if args["confirm"] != name
                    || !git
                        .output(&["merge-base", "--is-ancestor", id, &review.head])?
                        .status
                        .success()
                {
                    return Err(
                        "Cannot delete branch: confirm the name and merge its commits first".into(),
                    );
                }
                git.run(&["branch", "-d", "--", name])?;
                notice = "Branch deleted";
            }
            "add_remote" | "remove_remote" => {
                remote::configure(git, &review, &args, action == "add_remote")?;
                notice = if action == "add_remote" {
                    "Remote added"
                } else {
                    "Remote removed"
                };
            }
            "fetch" | "push" | "pull" => {
                let name = args["remote"].as_str().ok_or(STALE)?;
                if action == "pull" && (!review.changes.is_empty() || review.head.is_empty()) {
                    return Err("Cannot pull: commit local changes first".into());
                }
                drop(s);
                remote::transfer(git, &review, name, action == "push", &args["confirm"])?;
                s = lock(state)?;
                if project_dir(&s)? != path {
                    return Err(STALE.into());
                }
                let updated = git.review()?;
                if updated.branch != review.branch || updated.head != review.head {
                    return Err(STALE.into());
                }
                review = updated;
                notice = if action == "push" {
                    "Pushed"
                } else {
                    "Fetched"
                };
                if action == "pull" {
                    ready(&s, &dir)?;
                    let remote = review
                        .remotes
                        .iter()
                        .find(|r| r["name"] == name)
                        .ok_or(STALE)?;
                    let tip = remote["branches"]
                        .as_array()
                        .and_then(|b| b.iter().find(|b| b["name"] == review.branch))
                        .and_then(|b| b["id"].as_str())
                        .ok_or("Remote branch missing: refresh and choose a fetched branch")?;
                    if git
                        .output(&["merge-base", "--is-ancestor", tip, &review.head])?
                        .status
                        .success()
                    {
                        notice = "Already up to date";
                    } else {
                        source_remote = Some(name);
                        preview = Some(merge::preview(git, &review.head, &review.branch, tip)?);
                    }
                }
            }
            "create" | "rename" => {
                let name = args["name"].as_str().unwrap_or_default().trim();
                if name.starts_with('-')
                    || name == "HEAD"
                    || git
                        .run(&["check-ref-format", &format!("refs/heads/{name}")])
                        .is_err()
                {
                    return Err("Invalid branch name: use a name like scene-lighting".into());
                }
                if review.branches.iter().any(|b| {
                    b["name"]
                        .as_str()
                        .is_some_and(|other| other.eq_ignore_ascii_case(name))
                }) {
                    return Err("Branch name already in use: choose a distinct name".into());
                }
                if action == "create" {
                    if review.head.is_empty() {
                        return Err("No history yet: make the first commit before branching".into());
                    }
                    git.run(&["switch", "--no-guess", "-c", name, &review.head])?;
                    notice = "Branch created";
                } else {
                    git.run(&["branch", "-m", name])?;
                    notice = "Branch renamed";
                }
            }
            "switch" | "track" | "preview" | "merge" | "compare" => {
                source_remote = args["remote"].as_str();
                if (action == "switch" && source_remote.is_some())
                    || (action == "track" && source_remote.is_none())
                {
                    return Err(STALE.into());
                }
                let (name, target) = branch_target(&review, &args)?;
                if !review.changes.is_empty() {
                    return Err(
                        "Working tree has changes: commit or set them aside and refresh".into(),
                    );
                }
                if action == "compare" {
                    let path = args["file"].as_str().ok_or(STALE)?;
                    detail = Some(merge::preview(git, &review.head, name, target)?.compare(
                        git,
                        &review.head,
                        path,
                    )?);
                } else if action == "preview" {
                    preview = Some(merge::preview(git, &review.head, name, target)?);
                } else {
                    git.check_entries()?;
                    let plan = if action == "merge" {
                        let plan = merge::preview(git, &review.head, name, target)?;
                        plan.resolve(
                            index,
                            &serde_json::from_value(args["choices"].clone())
                                .map_err(|_| "Missing choices: review the merge again")?,
                        )?;
                        Some(plan)
                    } else {
                        index.run(&["read-tree", target])?;
                        None
                    };
                    index.validate_index(state, &folder)?;
                    ready(&s, &dir)?;
                    let current = git.review()?;
                    if current.stamp != review.stamp
                        || branch_target(&current, &args)? != (name, target)
                    {
                        return Err(STALE.into());
                    }
                    if let Some(plan) = plan {
                        let commit =
                            plan.finish(index, &review.head, &review.branch, source_remote)?;
                        git.run(&[
                            "merge",
                            "--ff-only",
                            "--no-autostash",
                            "--no-overwrite-ignore",
                            "--no-edit",
                            &commit,
                        ])?;
                        notice = "Merged";
                    } else if let Some(remote) = source_remote {
                        let tracking = format!("refs/remotes/{remote}/{name}");
                        git.run(&[
                            "switch",
                            "--no-overwrite-ignore",
                            "--track",
                            "-c",
                            name,
                            &tracking,
                        ])?;
                        notice = "Tracking remote branch";
                    } else {
                        git.run(&["switch", "--no-guess", "--no-overwrite-ignore", "--", name])?;
                        notice = "Branch switched";
                    }
                    reload(&mut s, app, &dir)?;
                    reloaded = true;
                }
            }
            _ => return Err("Unknown action: refresh version control".into()),
        }
        if !notice.is_empty() {
            review = git.review()?;
        }
    }
    let scope = args["logRef"]
        .as_str()
        .and_then(|r| review.log_tip(r).map(|tip| (r, tip)));
    let mut history = git.history(scope.map(|(_, tip)| tip), limit + 1)?;
    let has_more = history.len() > limit;
    history.truncate(limit);
    let selected = if action == "show" {
        let id = args["id"].as_str().ok_or(STALE)?;
        let commit = history.iter().find(|c| c["id"] == id).ok_or(STALE)?;
        detail = Some(git.patch(&["show", "--format=fuller", "--stat", "-p", id, "--"])?);
        Some(commit)
    } else {
        history.first()
    };
    let inspection = selected
        .map(|commit| git.inspect(commit, None))
        .transpose()?;
    let mut result = json!(validate(state, Some(dir.clone()))?);
    result["git"] = json!({
        "review":review,
        "history":history,
        "log_ref":scope.map(|(r,_)|r),
        "has_more":has_more,
        "inspection":inspection,
        "preview":preview,
        "source_remote":source_remote,
        "detail":detail,
        "notice":notice,
        "reloaded":reloaded
    });
    Ok(result)
}
