//! Private Loom saves and explicit publication. Run on a background thread.
//! Each account and canonical folder has a locked, atomic journal in app data.
//! It stores hashes and IDs only. The Worker is authoritative for completed parts.
mod http;
mod media;
#[cfg(test)]
mod tests;

use crate::loom_auth::Session;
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
    pub preview_url: String,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    project_id: Option<String>,
    id: String,
    revision: u64,
    snapshot: String,
    media: Vec<String>,
}

impl Saved {
    fn draft(&self, origin: &str) -> Draft {
        Draft {
            id: self.id.clone(),
            revision: self.revision,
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
            }),
            Err(_) => Err(STORAGE.into()),
            Ok(bytes) => serde_json::from_slice::<Link>(&bytes)
                .ok()
                .filter(|l| {
                    l.scope == self.scope
                        && l.saved
                            .as_ref()
                            .is_none_or(|s| valid_id(&s.id) && s.revision > 0)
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

/// A private upload also creates a local link. Only an approved release is public.
pub fn has_public_release(session: &Session, root: &Path) -> Result<bool, String> {
    let Some(saved) = journal(session, root)?.read()?.saved else {
        return Ok(false);
    };
    public_release(&Client::new(session), &saved.id)
}

fn public_release(api: &impl Api, id: &str) -> Result<bool, String> {
    let rows = api.request("GET", "projects", &Value::Null)?.checked()?;
    Ok(find(&rows, id)?["releases"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .any(|release| release["state"] == "approved"))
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
    mut project: Value,
    title: &str,
    description: &str,
    as_new: bool,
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
    body["project"] = project;
    let snapshot = fingerprint(&body, &hashes);
    let project_id = body["project"]["id"].as_str().map(str::to_owned);
    let create = as_new || link.saved.is_none();
    if !create {
        let saved = link.saved.as_ref().unwrap();
        journal.check_unique(&saved.id)?;
        if saved.project_id != project_id {
            return Err("Another project used this folder: publish as a new game.".into());
        }
        let rows = api.request("GET", "projects", &Value::Null)?.checked()?;
        let remote = find(&rows, &saved.id)?;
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
                project_id,
                saved_id(remote)?,
                saved_revision(remote)?,
                snapshot,
                hashes,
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
    if multipart {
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
    let draft = finish(journal, link, project_id, id, revision, snapshot, hashes)?;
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

fn finish(
    journal: &Journal,
    mut link: Link,
    project_id: Option<String>,
    id: String,
    revision: u64,
    snapshot: String,
    media: Vec<String>,
) -> Result<Draft, String> {
    let saved = Saved {
        project_id,
        id,
        revision,
        snapshot,
        media,
    };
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
        .find(|r| r["id"] == id && r["kind"] == "game")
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
    if !remote["project"].is_object() {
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
        && remote["kind"] == "game"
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

/// Publish exactly this revision with fresh consent and return its stable URL.
pub fn publish(session: &Session, draft: &Draft, share_source: bool) -> Result<String, String> {
    release(&Client::new(session), draft, share_source)
}

fn release(api: &impl Api, draft: &Draft, share_source: bool) -> Result<String, String> {
    if !share_source {
        return Err("Source sharing is required: confirm sharing the complete project.".into());
    }

    if !valid_id(&draft.id) || draft.revision == 0 {
        return Err(INVALID.into());
    }
    let url = format!("{}/?game={}", api.origin(), draft.id);
    let data = json!({"revision":draft.revision,"shareSource":true});
    match api.request("POST", &format!("projects/{}/publish", draft.id), &data) {
        Ok(Reply(200 | 201, value)) if value["state"] == "approved" && value["gameUrl"] == url => {
            Ok(url)
        }
        Ok(reply) if reply.0 != 409 && reply.0 < 500 => {
            reply.checked()?;
            Err("Publication is unconfirmed: check My projects on Loom.".into())
        }
        result => {
            // Reconcile an uncertain result without issuing a second publish.
            let rows = api.request("GET", "projects", &Value::Null)?.checked()?;
            let remote = find(&rows, &draft.id)?;
            if remote["revision"] != draft.revision {
                return Err(CONFLICT.into());
            }
            if remote["releases"].as_array().is_some_and(|releases| {
                releases
                    .iter()
                    .any(|r| r["revision"] == draft.revision && r["state"] == "approved")
            }) {
                return Ok(url);
            }
            result?.checked()?;
            Err(INVALID.into())
        }
    }
}
