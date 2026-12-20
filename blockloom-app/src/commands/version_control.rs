//! Local Git setup and a saved-folder check that also works before open.
use super::{lock, problems::Problem, project_dir};
use crate::state::SharedState;
use blockloom_core::{checkout, process::background_command, project, sync};
use blockloom_plugin_host::{
    cache, install,
    lock::{LOCK_FILE, PLUGINS_FILE, ProjectPlugins},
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
/.blockloom/build/
/.blockloom/ide/
/.blockloom/runtime/
/.blockloom/cooked/
/.blockloom/backups/
/.blockloom/plugin-history/
/.blockloom/plugin-migrations/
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
        let id = package.id;
        if blockloom_plugin_api::id::validate_plugin_id(&id).is_err()
            || package.hash.len() != 64
            || !package.hash.bytes().all(|c| c.is_ascii_hexdigit())
        {
            report(
                LOCK_FILE,
                "error",
                format!("Invalid package ID or content hash for {id}: restore plugins.lock"),
            );
        } else if package.dev {
            report(
                LOCK_FILE,
                "error",
                format!("{id} uses a local override: lock a shared package before committing"),
            );
        } else if cache.get(&id, &package.version, &package.hash).is_none() {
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

fn create_policy(dir: &Path, name: &str, contents: &str) -> Result<(), String> {
    let mut file = fs::File::create_new(dir.join(name))
        .map_err(|e| format!("Cannot create {name} ({e}): check the project folder"))?;
    file.write_all(contents.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("Cannot finish {name} ({e}): check disk space and review the file"))
}

pub(crate) fn initialize(state: &SharedState, expected: PathBuf) -> Result<Report, String> {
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
    let output = git
        .current_dir(&dir)
        .args(["init", "--quiet", "--template=", "--initial-branch=main"])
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
