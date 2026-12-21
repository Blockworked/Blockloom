//! Transfers change tracking refs only. Pull enters the ordinary merge preview.
use super::{Git, Review, STALE};
use serde_json::{Value, json};
use std::{path::Path, process::Stdio};

const BAD_URL: &str =
    "Unsupported remote: use HTTPS without credentials, SSH or an absolute local path";
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn allowed(url: &str) -> bool {
    if url.chars().any(char::is_control)
        || url.contains(['?', '#'])
        || url.starts_with('-')
        || url.contains("::")
    {
        return false;
    }
    if Path::new(url).is_absolute() {
        return true;
    }
    if url.chars().any(char::is_whitespace) {
        return false;
    }
    if let Some(rest) = url.strip_prefix("https://") {
        return !rest.is_empty() && !rest.contains('@') && !rest.starts_with('/');
    }
    if let Some(rest) = url.strip_prefix("ssh://") {
        let host = rest.split('/').next().unwrap_or("");
        return !host.is_empty()
            && !host
                .split_once('@')
                .is_some_and(|(user, _)| user.contains(':'));
    }
    if let Some(path) = url.strip_prefix("file://") {
        return Path::new(path).is_absolute();
    }
    url.split_once(':')
        .is_some_and(|(host, path)| host.contains('@') && !host.contains('/') && !path.is_empty())
}

fn endpoint(git: Git, name: &str, push: bool) -> Result<String, String> {
    if !valid_name(name) {
        return Err(BAD_URL.into());
    }
    let mut args = vec!["remote", "get-url", "--all"];
    if push {
        args.push("--push");
    }
    args.push(name);
    let url = git.run(&args).map_err(|_| BAD_URL)?;
    let url = url.trim_end_matches(['\n', '\r']);
    if !allowed(url) {
        return Err(BAD_URL.into());
    }
    Ok(url.into())
}

pub fn list(git: Git) -> Result<Vec<Value>, String> {
    let mut remotes = vec![];
    for name in git.run(&["remote"])?.lines().filter(|s| valid_name(s)) {
        let mut branches = vec![];
        for line in git
            .run(&[
                "for-each-ref",
                "--format=%(refname:lstrip=3) %(objectname) %(symref)",
                &format!("refs/remotes/{name}/"),
            ])?
            .lines()
        {
            let mut fields = line.split(' ');
            if let (Some(branch), Some(id), Some("")) =
                (fields.next(), fields.next(), fields.next())
            {
                branches.push(json!({"name":branch,"id":id}));
            }
        }
        remotes.push(json!({
            "name":name,
            "url":endpoint(git,name,false).ok(),
            "push":endpoint(git,name,true).ok(),
            "branches":branches
        }));
    }
    Ok(remotes)
}

pub fn configure(git: Git, review: &Review, args: &Value, add: bool) -> Result<(), String> {
    let name = args["remote"].as_str().ok_or(STALE)?;
    if !valid_name(name)
        || git
            .run(&["check-ref-format", &format!("refs/remotes/{name}/test")])
            .is_err()
    {
        return Err("Invalid remote name: use a name like origin".into());
    }
    if add {
        let url = args["url"].as_str().ok_or(BAD_URL)?.trim();
        if !allowed(url) {
            return Err(BAD_URL.into());
        }
        git.run(&["remote", "add", name, url])
            .map_err(|_| "Cannot add remote: check the name and Git configuration")?;
    } else {
        if args["confirm"] != name || !review.remotes.iter().any(|r| r["name"] == name) {
            return Err(STALE.into());
        }
        git.run(&["remote", "remove", name])?;
    }
    Ok(())
}

pub fn transfer(
    git: Git,
    review: &Review,
    name: &str,
    push: bool,
    confirm: &Value,
) -> Result<(), String> {
    let remote = review
        .remotes
        .iter()
        .find(|r| r["name"] == name)
        .ok_or(STALE)?;
    let url = endpoint(git, name, push)?;
    let mut cmd = git.command();
    cmd.env("GIT_ALLOW_PROTOCOL", "https:ssh:file")
        .env(
            "GIT_SSH_COMMAND",
            "ssh -o BatchMode=yes -o ConnectTimeout=15",
        )
        .env("GIT_ASKPASS", "")
        .args([
            "-c",
            "http.lowSpeedLimit=1",
            "-c",
            "http.lowSpeedTime=60",
            "-c",
            "push.followTags=false",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if push {
        if review.head.is_empty() || confirm != &url || remote["push"] != url {
            return Err(STALE.into());
        }
        let branch = &review.branch;
        cmd.args([
            "push",
            "--no-recurse-submodules",
            "--no-follow-tags",
            "--",
            &url,
            &format!("{}:refs/heads/{branch}", review.head),
        ]);
    } else {
        if remote["url"] != url {
            return Err(STALE.into());
        }
        cmd.args([
            "fetch",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--no-auto-maintenance",
            "--prune",
            "--",
            &url,
            &format!("+refs/heads/*:refs/remotes/{name}/*"),
        ]);
    }
    // Transport errors can include credentials. Keep them out of the editor and logs.
    let status = cmd
        .status()
        .map_err(|e| format!("Cannot start Git ({e}): check PATH"))?;
    if !status.success() {
        return Err(if push {
            "Push rejected: fetch and review remote changes, then check access and authentication"
        } else {
            "Fetch failed: check the remote, network and Git authentication"
        }
        .into());
    }
    if push {
        let reference = format!("refs/remotes/{name}/{}", review.branch);
        let previous = remote["branches"]
            .as_array()
            .and_then(|b| b.iter().find(|b| b["name"] == review.branch))
            .and_then(|b| b["id"].as_str())
            .unwrap_or("");
        // Never rewind a concurrent fetch.
        let _ = git.run(&["update-ref", &reference, &review.head, previous]);
    }
    Ok(())
}
