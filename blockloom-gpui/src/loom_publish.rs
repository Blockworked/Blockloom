//! Private Loom saves and explicit publication. Run on a background thread.
//! Each account and canonical folder has a locked, atomic journal in app data.
//! It stores hashes and IDs only. The Worker is authoritative for completed parts.
mod hosted;
pub use hosted::Hosted;
mod http;
mod media;
#[cfg(test)]
mod tests;

use crate::loom_auth::{Server, Session};
use http::{Api, Client, Reply};
use media::Media;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const CONFLICT: &str = "Loom has a different revision: open it on Loom or publish as a new game.";
const INVALID: &str = "Unexpected Loom response: check My projects before retrying.";
const STORAGE: &str = "Cannot save the Loom link: check Blockloom's data folder and retry.";

#[derive(Clone, Debug)]
pub struct Draft {
    pub id: String,
    pub revision: u64,
    pub kind: String,
    pub preview_url: String,
}

/// One shared revision as Loom reports it: approved, pending, rejected or withdrawn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub id: String,
    pub revision: u64,
    pub state: String,
    /// The reviewer's reason for a rejection or removal, if they gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What Loom last said about the linked game. Releases are newest first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub draft: String,
    /// The Loom it came from, so the game link opens on the same server.
    #[serde(default = "production")]
    pub origin: String,
    pub kind: String,
    pub revision: u64,
    pub releases: Vec<Release>,
    pub checked_at: u64,
}

impl Status {
    /// The game link always opens the newest approved version.
    pub fn url(&self) -> String {
        format!("{}/?game={}", self.origin, self.draft)
    }

    pub fn app(&self) -> bool {
        self.kind == "app"
    }

    pub fn live(&self) -> Option<&Release> {
        self.releases.iter().find(|r| r.state == "approved")
    }

    pub fn pending(&self) -> Option<&Release> {
        self.releases.iter().find(|r| r.state == "pending")
    }

    /// The approved version the link falls back to if the live one is withdrawn.
    pub fn fallback(&self) -> Option<&Release> {
        self.releases
            .iter()
            .filter(|r| r.state == "approved")
            .nth(1)
    }

    // Loom keeps no removal flag: admin removal rejects every public game revision.
    fn latest_rejected(&self) -> Option<&Release> {
        self.releases
            .iter()
            .find(|r| r.state != "withdrawn")
            .filter(|r| r.state == "rejected")
    }

    /// The reviewer's words for the rejection the summary describes.
    pub fn reason(&self) -> Option<&str> {
        let shown = self.removed() || self.app() && self.pending().is_none();
        self.latest_rejected()
            .filter(|_| shown)
            .and_then(|r| r.note.as_deref())
    }

    pub fn removed(&self) -> bool {
        !self.app() && self.live().is_none() && self.latest_rejected().is_some()
    }

    /// Plain status for the publish sheet and the Hub.
    pub fn summary(&self) -> String {
        let live = self.live().map(|r| r.revision);
        let stays = |text: &str| match live {
            Some(v) => format!("{text} v{v} stays public."),
            None => format!("{text} Nothing is public yet."),
        };
        if self.removed() {
            return "Removed from Loom. Its public links no longer work.".into();
        }
        if let Some(pending) = self.pending() {
            return stays(&format!("v{} is waiting for review.", pending.revision));
        }
        if self.app()
            && let Some(rejected) = self.latest_rejected()
        {
            return stays(&format!("v{} wasn't approved.", rejected.revision));
        }
        match live {
            Some(v) if self.revision > v => {
                format!("Public: v{v}. The Loom draft has newer changes that aren't public.")
            }
            Some(v) => format!("Public: v{v}."),
            None if self.releases.is_empty() => "Private draft. Nothing is public.".into(),
            None => "Withdrawn. The game link no longer works.".into(),
        }
    }
}

/// Result of a publish or review request.
#[derive(Clone, Debug, PartialEq)]
pub enum Released {
    Public(String),
    InReview(u64),
}

#[derive(Serialize, Deserialize)]
struct Saved {
    project_id: Option<String>,
    id: String,
    revision: u64,
    #[serde(default = "game")]
    kind: String,
    snapshot: String,
    media: Vec<String>,
}

impl Saved {
    fn draft(&self, origin: &str) -> Draft {
        Draft {
            id: self.id.clone(),
            revision: self.revision,
            kind: self.kind.clone(),
            preview_url: format!("{origin}/?draft={}", self.id),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Attempt {
    snapshot: String,
    request_id: Option<String>,
    upload: Option<String>,
    committing: bool,
}

#[derive(Serialize, Deserialize)]
struct Link {
    scope: String,
    saved: Option<Saved>,
    pending: Option<Attempt>,
    #[serde(default)]
    status: Option<Status>,
}

fn game() -> String {
    "game".into()
}

fn production() -> String {
    Server::Production.origin().into()
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn valid_id(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
}

fn id(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|v| valid_id(v))
        .ok_or_else(|| INVALID.into())
}

struct Journal {
    path: PathBuf,
    scope: String,
    origin: String,
}

impl Journal {
    fn new(origin: &str, owner: &str, root: &Path, dir: PathBuf) -> Result<Self, String> {
        let root = root
            .canonicalize()
            .map_err(|_| "Missing project: reopen its folder.")?;
        if owner.is_empty() || !root.is_dir() || !dir.is_absolute() || dir.starts_with(&root) {
            return Err(STORAGE.into());
        }
        // Resolve existing ancestors before creating anything under a symlink.
        let ancestor = dir.ancestors().find(|p| p.exists()).ok_or(STORAGE)?;
        if ancestor
            .canonicalize()
            .map_err(|_| STORAGE)?
            .starts_with(&root)
        {
            return Err(STORAGE.into());
        }
        // Links are per server and account, so canary drafts never meet production ones.
        let account = hash(&serde_json::to_vec(&(origin, owner)).unwrap());
        let dir = dir.join(&account);
        let scope = hash(&serde_json::to_vec(&(account, root)).map_err(|_| STORAGE)?);
        Ok(Self {
            path: dir.join(format!("{scope}.json")),
            scope,
            origin: origin.into(),
        })
    }

    fn lock(&self) -> Result<fs::File, String> {
        fs::create_dir_all(self.path.parent().unwrap()).map_err(|_| STORAGE)?;
        let file = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.path.with_extension("lock"))
            .map_err(|_| STORAGE)?;
        file.try_lock()
            .map_err(|_| "Another upload is running: wait for it to finish.")?;
        Ok(file)
    }

    fn read(&self) -> Result<Link, String> {
        match fs::read(&self.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Link {
                scope: self.scope.clone(),
                saved: None,
                pending: None,
                status: None,
            }),
            Err(_) => Err(STORAGE.into()),
            Ok(bytes) => serde_json::from_slice::<Link>(&bytes)
                .ok()
                .filter(|l| {
                    l.scope == self.scope
                        && l.saved.as_ref().is_none_or(|s| {
                            valid_id(&s.id) && s.revision > 0 && matches!(&*s.kind, "game" | "app")
                        })
                        && l.pending.as_ref().is_none_or(|a| {
                            a.upload.as_deref().is_none_or(valid_id)
                                && a.request_id.as_deref().is_none_or(valid_id)
                                && (a.request_id.is_some() || l.saved.is_some())
                        })
                })
                .ok_or_else(|| {
                    "Damaged Loom link: restore it from a backup before uploading.".into()
                }),
        }
    }

    fn check_unique(&self, draft: &str) -> Result<(), String> {
        for entry in fs::read_dir(self.path.parent().unwrap()).map_err(|_| STORAGE)? {
            let path = entry.map_err(|_| STORAGE)?.path();
            if path == self.path || path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let bytes = fs::read(&path).map_err(|_| STORAGE)?;
            if let Ok(other) = serde_json::from_slice::<Link>(&bytes)
                && path.file_stem() == Some(other.scope.as_ref())
                && other.saved.is_some_and(|s| s.id == draft)
            {
                return Err(
                    "Two project folders link to this draft: publish one as a new game.".into(),
                );
            }
        }
        Ok(())
    }

    fn write(&self, link: &Link) -> Result<(), String> {
        blockloom_core::files::write_atomic(&self.path, serde_json::to_vec(link).unwrap())
    }
}

fn journal(session: &Session, root: &Path) -> Result<Journal, String> {
    Journal::new(
        session.origin(),
        &session.owner_id,
        root,
        blockloom_core::project::data_dir().join("loom-links"),
    )
}

/// Read the linked game's Loom status and remember it for the Hub.
/// Returns None for a folder that was never uploaded.
pub fn status(session: &Session, root: &Path) -> Result<Option<Status>, String> {
    let journal = journal(session, root)?;
    let Some(saved) = journal.read()?.saved else {
        return Ok(None);
    };
    let status = remote_status(&Client::new(session), &saved.id)?;
    remember(&journal, &status);
    Ok(Some(status))
}

fn remote_status(api: &impl Api, id: &str) -> Result<Status, String> {
    let rows = api.request("GET", "projects", &Value::Null)?.checked()?;
    let row = find(&rows, id)?;
    let mut releases = Vec::new();
    for r in row["releases"].as_array().ok_or(INVALID)? {
        let state = r["state"].as_str().ok_or(INVALID)?;
        if !matches!(state, "approved" | "pending" | "rejected" | "withdrawn") {
            return Err(INVALID.into());
        }
        releases.push(Release {
            id: self::id(&r["id"])?.into(),
            revision: r["revision"].as_u64().ok_or(INVALID)?,
            state: state.into(),
            note: note(&r["review_note"])?,
        });
    }
    releases.sort_by_key(|r| std::cmp::Reverse(r.revision));
    Ok(Status {
        draft: id.into(),
        origin: api.origin().into(),
        kind: row["kind"].as_str().ok_or(INVALID)?.into(),
        revision: saved_revision(row)?,
        releases,
        checked_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    })
}

// Loom caps reasons at 500 characters; keep one line of plain text either way.
fn note(value: &Value) -> Result<Option<String>, String> {
    let Some(text) = value.as_str() else {
        return value
            .is_null()
            .then_some(None)
            .ok_or_else(|| INVALID.into());
    };
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(500)
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    Ok((!text.is_empty()).then_some(text))
}

// Best effort: a running upload holds the lock and writes its own state.
fn remember(journal: &Journal, status: &Status) {
    let Ok(_lock) = journal.lock() else { return };
    if let Ok(mut link) = journal.read()
        && link.saved.as_ref().is_some_and(|s| s.id == status.draft)
    {
        link.status = Some(status.clone());
        let _ = journal.write(&link);
    }
}

/// Download the linked game's current Loom draft into a `.blockloom` file
/// outside this folder, the same file Loom's own Download gives. The project
/// and its link are left alone.
pub fn save_copy(session: &Session, root: &Path, dest: &Path) -> Result<(), String> {
    let saved = journal(session, root)?.read()?.saved.ok_or(CONFLICT)?;
    if !outside(root, dest) {
        return Err("Save the Loom copy outside this project folder.".into());
    }
    let bytes = loom_copy(&Client::new(session), &saved.id)?;
    blockloom_core::files::write_atomic(dest, bytes)
        .map_err(|e| format!("Couldn't save the Loom copy: {e}"))
}

fn outside(root: &Path, dest: &Path) -> bool {
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty());
    let parent = parent.map_or_else(|| fs::canonicalize("."), fs::canonicalize);
    match (parent, fs::canonicalize(root)) {
        (Ok(parent), Ok(root)) => !parent.starts_with(root),
        _ => false,
    }
}

fn loom_copy(api: &impl Api, id: &str) -> Result<Vec<u8>, String> {
    let mut remote = api
        .request("GET", &format!("projects/{id}"), &Value::Null)?
        .checked()?;
    if remote["id"] != id || !remote["project"].is_object() {
        return Err(INVALID.into());
    }
    let mut project = remote["project"].take();
    Media::join(&mut project, &remote["media"])?;
    Ok(serde_json::to_vec(&project).unwrap())
}

/// Withdraw one release of the linked game. Other versions stay as they are.
pub fn withdraw(session: &Session, root: &Path, release: &str) -> Result<Status, String> {
    let journal = journal(session, root)?;
    let saved = journal.read()?.saved.ok_or(CONFLICT)?;
    let status = take_down(&Client::new(session), &saved.id, release)?;
    remember(&journal, &status);
    Ok(status)
}

fn take_down(api: &impl Api, draft: &str, release: &str) -> Result<Status, String> {
    let active = |s: &Status| {
        s.releases
            .iter()
            .any(|r| r.id == release && matches!(&*r.state, "approved" | "pending"))
    };
    // Only a release of this folder's game, read fresh from Loom, can be withdrawn.
    if !active(&remote_status(api, draft)?) {
        return Err("That version is no longer shared: check the game on Loom.".into());
    }
    let reply = api.request(
        "POST",
        &format!("submissions/{release}/withdraw"),
        &Value::Null,
    );
    // A lost or repeated withdraw is settled by reading the state again.
    let lost = match reply {
        Ok(Reply(404, _)) | Err(_) => true,
        Ok(reply) => {
            reply.checked()?;
            false
        }
    };
    let status = remote_status(api, draft)?;
    if active(&status) {
        return Err(if lost {
            "Withdrawal is unconfirmed: check your connection and retry."
        } else {
            INVALID
        }
        .into());
    }
    Ok(status)
}

/// The status last seen by any account on this machine, without the network.
pub fn known(root: &Path) -> Option<Status> {
    known_in(
        &blockloom_core::project::data_dir().join("loom-links"),
        root,
    )
}

fn known_in(dir: &Path, root: &Path) -> Option<Status> {
    let root = root.canonicalize().ok()?;
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|account| {
            let name = account.file_name().into_string().ok()?;
            let scope = hash(&serde_json::to_vec(&(&name, &root)).ok()?);
            let bytes = fs::read(account.path().join(format!("{scope}.json"))).ok()?;
            let link = serde_json::from_slice::<Link>(&bytes).ok()?;
            let saved = link.saved?;
            link.status
                .filter(|s| link.scope == scope && s.draft == saved.id && valid_id(&s.draft))
        })
        .max_by_key(|s| s.checked_at)
}

/// Save an exported game privately. Only an explicit fork may replace the link.
pub fn upload(
    session: &Session,
    root: &Path,
    project: Value,
    title: &str,
    description: &str,
    as_new: bool,
) -> Result<Draft, String> {
    save(
        &Client::new(session),
        &journal(session, root)?,
        project,
        title,
        description,
        as_new,
    )
}

fn save(
    api: &impl Api,
    journal: &Journal,
    project: Value,
    title: &str,
    description: &str,
    as_new: bool,
) -> Result<Draft, String> {
    save_inner(api, journal, project, title, description, as_new, None)
}

fn save_inner(
    api: &impl Api,
    journal: &Journal,
    mut project: Value,
    title: &str,
    description: &str,
    as_new: bool,
    hosted: Option<&Hosted>,
) -> Result<Draft, String> {
    let _lock = journal.lock()?;
    let mut link = journal.read()?;
    let title = title.trim();
    let description = description.trim();
    if title.is_empty() || title.encode_utf16().count() > 100 || title.chars().any(|c| c < ' ') {
        return Err("Invalid title: enter up to 100 characters on one line.".into());
    }
    if description.encode_utf16().count() > 800 {
        return Err("Description too long: keep it under 800 characters.".into());
    }
    if !project.is_object() {
        return Err("Invalid project: export the game again.".into());
    }
    project["name"] = json!(title);
    let media = Media::pack(&mut project)?;
    project.sort_all_objects();
    normalize(&mut project);
    let hashes = media.hashes();
    let mut body = json!({"title":title,"description":description,"kind":"game"});
    let project_id = project["id"].as_str().map(str::to_owned);
    if let Some(build) = hosted {
        body["build"] = build.manifest.clone();
    } else {
        body["project"] = project;
    }
    let snapshot = fingerprint(&body, &hashes);
    let create = as_new || link.saved.is_none();
    if !create {
        let saved = link.saved.as_ref().unwrap();
        journal.check_unique(&saved.id)?;
        if saved.project_id != project_id {
            return Err("Another project used this folder: publish as a new game.".into());
        }
        let rows = api.request("GET", "projects", &Value::Null)?.checked()?;
        let remote = find(&rows, &saved.id)?;
        if (remote["hosted"] == 1 || remote["hosted"] == true) != hosted.is_some() {
            return Err(
                "Different Loom format: publish as a new game or switch back to the linked format."
                    .into(),
            );
        }
        // Keep the Game or App choice made on Loom. Review follows the kind.
        body["kind"] = remote["kind"].clone();
        if remote["revision"] != saved.revision {
            // Only a lost conditional save can advance our base without user action.
            if remote["revision"].as_u64() != saved.revision.checked_add(1)
                || !link.pending.as_ref().is_some_and(|a| {
                    a.committing && a.request_id.is_none() && a.snapshot == snapshot
                })
                || !matches_remote(api, saved, &snapshot)?
            {
                return Err(CONFLICT.into());
            }
            return finish(
                journal,
                link,
                Saved {
                    project_id,
                    id: saved_id(remote)?,
                    revision: saved_revision(remote)?,
                    kind: body["kind"].as_str().unwrap().into(),
                    snapshot,
                    media: hashes,
                },
            );
        }
        if saved.snapshot == snapshot && link.pending.is_none() {
            return Ok(saved.draft(&journal.origin));
        }
        body["revision"] = json!(saved.revision);
        if !hashes.is_empty() && hashes == saved.media {
            body["reuse"] = json!(true);
        }
    }
    if let Some(attempt) = &link.pending
        && (attempt.snapshot != snapshot || attempt.request_id.is_some() != create)
    {
        if attempt.committing && attempt.request_id.is_some() && !as_new {
            return Err("A previous creation is unconfirmed: retry the same export or publish as a new game.".into());
        }
        if let Some(upload) = &attempt.upload {
            cancel(api, upload)?;
        }
        link.pending = None;
    }
    let attempt = link.pending.get_or_insert_with(|| Attempt {
        snapshot: snapshot.clone(),
        request_id: create.then(|| Uuid::new_v4().to_string()),
        upload: None,
        committing: false,
    });
    if let Some(request) = &attempt.request_id {
        body["requestId"] = json!(request);
    }
    let multipart = !hashes.is_empty() && body["reuse"] != true;
    // A sealed upload disappears from status. Replay the exact create first.
    let replay = create && attempt.committing && attempt.upload.is_some();
    journal.write(&link)?;
    if let Some(build) = hosted {
        if !replay {
            build.transfer(api, journal, &mut link)?;
        }
        body["upload"] = json!(link.pending.as_ref().unwrap().upload);
    } else if multipart {
        if !replay {
            transfer(api, journal, &mut link, media, &hashes)?;
        }
        body["upload"] = json!(link.pending.as_ref().unwrap().upload);
        body["parts"] = json!(hashes.len());
    }
    link.pending.as_mut().unwrap().committing = true;
    journal.write(&link)?;
    let reply = if create {
        api.request("POST", "projects", &body)?
    } else {
        api.request(
            "PUT",
            &format!("projects/{}", link.saved.as_ref().unwrap().id),
            &body,
        )?
    };
    if matches!(reply.0, 400 | 404 | 409 | 413 | 422) {
        let attempt = link.pending.as_mut().unwrap();
        attempt.committing = false;
        if let Some(upload) = attempt.upload.take() {
            cancel(api, &upload)?;
        }
        journal.write(&link)?;
        if reply.0 == 409 && !create {
            return Err(CONFLICT.into());
        }
    }
    let replayed = create && reply.0 == 200;
    let result = reply.checked()?;
    let id = saved_id(&result)?;
    let revision = saved_revision(&result)?;
    if create && revision != 1
        || !create
            && !link
                .saved
                .as_ref()
                .is_some_and(|s| s.id == id && s.revision.checked_add(1) == Some(revision))
    {
        return Err(INVALID.into());
    }
    let kind = body["kind"].as_str().unwrap().into();
    let draft = finish(
        journal,
        link,
        Saved {
            project_id,
            id,
            revision,
            kind,
            snapshot,
            media: hashes,
        },
    )?;
    if replayed {
        // A create receipt always describes revision 1, even after Studio edits.
        let rows = api.request("GET", "projects", &Value::Null)?.checked()?;
        if find(&rows, &draft.id)?["revision"] != draft.revision {
            return Err(CONFLICT.into());
        }
    }
    Ok(draft)
}

fn saved_id(v: &Value) -> Result<String, String> {
    Ok(id(&v["id"])?.into())
}
fn saved_revision(v: &Value) -> Result<u64, String> {
    v["revision"].as_u64().ok_or_else(|| INVALID.into())
}

fn finish(journal: &Journal, mut link: Link, saved: Saved) -> Result<Draft, String> {
    if link.saved.as_ref().is_none_or(|s| s.id != saved.id) {
        link.status = None;
    }
    let draft = saved.draft(&journal.origin);
    link.saved = Some(saved);
    link.pending = None;
    journal.write(&link)?;
    Ok(draft)
}

fn find<'a>(rows: &'a Value, id: &str) -> Result<&'a Value, String> {
    rows.as_array()
        .ok_or(INVALID)?
        .iter()
        .find(|r| r["id"] == id && (r["kind"] == "game" || r["kind"] == "app"))
        .ok_or_else(|| CONFLICT.into())
}

// The Worker round-trips JSON through JavaScript before storing it.
fn normalize(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.values_mut().for_each(normalize);
        }
        Value::Array(items) => items.iter_mut().for_each(normalize),
        Value::Number(n) if n.is_f64() => {
            let number = n.as_f64().unwrap();
            if number.fract() == 0.0 && number.abs() < (1_u64 << 53) as f64 {
                *value = Value::from(number as i64);
            }
        }
        _ => {}
    }
}

fn fingerprint(body: &Value, hashes: &[String]) -> String {
    if body["build"].is_object() {
        return hash(
            &serde_json::to_vec(&(
                "hosted",
                &body["title"],
                &body["description"],
                &body["build"],
            ))
            .unwrap(),
        );
    }
    hash(
        &serde_json::to_vec(&(
            &body["title"],
            &body["description"],
            &body["project"],
            hashes,
        ))
        .unwrap(),
    )
}

fn matches_remote(api: &impl Api, saved: &Saved, snapshot: &str) -> Result<bool, String> {
    let mut remote = api
        .request("GET", &format!("projects/{}", saved.id), &Value::Null)?
        .checked()?;
    if remote["build"].is_object() {
        remote["build"].sort_all_objects();
    } else if !remote["project"].is_object() {
        return Err(INVALID.into());
    }
    remote["project"].sort_all_objects();
    normalize(&mut remote["project"]);
    let hashes: Vec<_> = remote["media"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|part| hash(&serde_json::to_vec(part).unwrap()))
        .collect();
    Ok(remote["id"] == saved.id
        && remote["kind"] == saved.kind
        && remote["revision"].as_u64() == saved.revision.checked_add(1)
        && fingerprint(&remote, &hashes) == snapshot)
}

fn cancel(api: &impl Api, upload: &str) -> Result<(), String> {
    let reply = api.request("DELETE", &format!("uploads/{upload}"), &Value::Null)?;
    if reply.0 != 404 {
        reply.checked()?;
    }
    Ok(())
}

fn transfer(
    api: &impl Api,
    journal: &Journal,
    link: &mut Link,
    media: Media,
    hashes: &[String],
) -> Result<(), String> {
    let mut done = vec![false; hashes.len()];
    if let Some(upload) = link.pending.as_ref().unwrap().upload.as_deref() {
        let status = api.request("GET", &format!("uploads/{upload}"), &Value::Null)?;
        if status.0 == 404 {
            link.pending.as_mut().unwrap().upload = None;
        } else {
            let status = status.checked()?;
            if status["upload"] != upload {
                return Err(INVALID.into());
            }
            for part in status["details"].as_array().ok_or(INVALID)? {
                let i = part["index"].as_u64().ok_or(INVALID)? as usize;
                if i >= hashes.len() || part["sha256"] != hashes[i] {
                    cancel(api, upload)?;
                    link.pending.as_mut().unwrap().upload = None;
                    done.fill(false);
                    break;
                }
                done[i] = true;
            }
        }
    }
    if link.pending.as_ref().unwrap().upload.is_none() {
        let reply = api.request("POST", "uploads", &Value::Null)?.checked()?;
        link.pending.as_mut().unwrap().upload = Some(id(&reply["upload"])?.into());
        journal.write(link)?;
    }
    let upload = link.pending.as_ref().unwrap().upload.as_deref().unwrap();
    for (index, chunks) in media.parts.into_iter().enumerate() {
        if done[index] {
            continue;
        }
        let mut data = json!({});
        data["chunks"] = Value::Array(chunks);
        let reply = api.request("PUT", &format!("uploads/{upload}/{index}"), &data)?;
        if reply.0 == 409 {
            return Err("Media part already stored: retry to verify the upload.".into());
        }
        reply.checked()?;
    }
    Ok(())
}

/// Share exactly this revision with fresh consent. Games go public at the
/// stable game link; apps wait for a Loom reviewer.
pub fn publish(session: &Session, draft: &Draft, share_source: bool) -> Result<Released, String> {
    release(&Client::new(session), draft, share_source)
}

pub fn publish_build(session: &Session, draft: &Draft) -> Result<Released, String> {
    release_format(&Client::new(session), draft, true, true)
}

fn release(api: &impl Api, draft: &Draft, share_source: bool) -> Result<Released, String> {
    release_format(api, draft, share_source, false)
}

fn release_format(
    api: &impl Api,
    draft: &Draft,
    share_source: bool,
    hosted: bool,
) -> Result<Released, String> {
    if !share_source {
        return Err("Source sharing is required: confirm sharing the complete project.".into());
    }

    if !valid_id(&draft.id) || draft.revision == 0 || !matches!(&*draft.kind, "game" | "app") {
        return Err(INVALID.into());
    }
    let app = draft.kind == "app";
    let url = format!("{}/?game={}", api.origin(), draft.id);
    let outcome = |state: &Value| match state.as_str() {
        Some("approved") => Some(Released::Public(url.clone())),
        Some("pending") if app => Some(Released::InReview(draft.revision)),
        _ => None,
    };
    let data = if hosted {
        json!({"revision":draft.revision,"shareBuild":true})
    } else {
        json!({"revision":draft.revision,"shareSource":true})
    };
    let action = if app { "submit" } else { "publish" };
    match api.request("POST", &format!("projects/{}/{action}", draft.id), &data) {
        Ok(Reply(200 | 201, value))
            if value["gameUrl"] == url && outcome(&value["state"]).is_some() =>
        {
            Ok(outcome(&value["state"]).unwrap())
        }
        Ok(reply) if reply.0 != 409 && reply.0 < 500 => {
            reply.checked()?;
            Err("Publication is unconfirmed: check My projects on Loom.".into())
        }
        result => {
            // Reconcile an uncertain result without issuing a second request.
            let rows = api.request("GET", "projects", &Value::Null)?.checked()?;
            let remote = find(&rows, &draft.id)?;
            if remote["revision"] != draft.revision || remote["kind"] != draft.kind {
                return Err(CONFLICT.into());
            }
            if let Some(done) = remote["releases"].as_array().and_then(|releases| {
                releases
                    .iter()
                    .filter(|r| r["revision"] == draft.revision)
                    .find_map(|r| outcome(&r["state"]))
            }) {
                return Ok(done);
            }
            result?.checked()?;
            Err(INVALID.into())
        }
    }
}
