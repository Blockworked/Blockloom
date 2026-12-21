//! Ship only the exported game data. The site selects its own registered engine.
use super::*;

pub struct Hosted {
    pub manifest: Value,
    dir: PathBuf,
    files: Vec<String>,
}

impl Hosted {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let bytes = fs::read(dir.join("scenes.json"))
            .map_err(|_| "Missing scene manifest: rebuild the Web player.")?;
        if bytes.len() > 1024 * 1024 {
            return Err("Scene manifest exceeds 1 MiB: reduce the number of assets.".into());
        }
        let mut manifest: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        manifest.sort_all_objects();
        let scenes = manifest["scenes"].as_object().ok_or(INVALID)?;
        if manifest["version"] != 1 || scenes.len() > 128 {
            return Err("Unsupported scene manifest: use a current player with at most 128 streamed scenes.".into());
        }
        let mut files = Vec::new();
        let mut total = 0u64;
        for (kind, part) in std::iter::once(("opening", &manifest["opening"]))
            .chain(scenes.values().map(|s| ("scene", &s["part"])))
        {
            let name = part["file"].as_str().ok_or(INVALID)?;
            let digest = name
                .strip_prefix(kind)
                .and_then(|s| s.strip_prefix('-'))
                .and_then(|s| s.strip_suffix(".pack"))
                .ok_or(INVALID)?;
            if !blockloom_plugin_api::manifest::is_sha256(digest) {
                return Err(INVALID.into());
            }
            let size = part["bytes"].as_u64().ok_or(INVALID)?;
            if size > 96 << 20 || total + size > 128 << 20 {
                return Err("Web build is too large: keep each pack under 96 MiB and the game under 128 MiB.".into());
            }
            total += size;
            let path = dir.join(name);
            let meta = path.symlink_metadata().map_err(|_| INVALID)?;
            if !meta.is_file()
                || meta.len() != size
                || hash(&fs::read(&path).map_err(|_| INVALID)?) != digest
            {
                return Err("Game files changed: check the project again.".into());
            }
            files.push(name.to_owned());
        }
        Ok(Self {
            manifest,
            dir: dir.to_owned(),
            files,
        })
    }

    pub fn check(&self, session: &Session) -> Result<(), String> {
        let response = Client::new(session)
            .request(
                "POST",
                "builds/check",
                &json!({"player":self.manifest["player"]}),
            )?
            .checked()?;
        if response["supported"] != true {
            return Err("Loom cannot play this build: use a registered Web player.".into());
        }
        Ok(())
    }

    pub(super) fn transfer(
        &self,
        api: &impl Api,
        journal: &Journal,
        link: &mut Link,
    ) -> Result<(), String> {
        let attempt = link.pending.as_mut().ok_or(INVALID)?;
        if attempt.upload.is_none() {
            let response = api.request("POST", "builds", &self.manifest)?.checked()?;
            attempt.upload = Some(id(&response["upload"])?.to_owned());
            journal.write(link)?;
        }
        let upload = link
            .pending
            .as_ref()
            .and_then(|a| a.upload.clone())
            .ok_or(INVALID)?;
        for file in &self.files {
            let reply = api.put_file(&format!("builds/{upload}/{file}"), &self.dir.join(file))?;
            if reply.0 == 404 {
                link.pending.as_mut().unwrap().upload = None;
                journal.write(link)?;
            }
            reply.checked()?;
        }
        Ok(())
    }

    pub fn upload(
        &self,
        session: &Session,
        root: &Path,
        project_id: &str,
        title: &str,
        description: &str,
        as_new: bool,
    ) -> Result<Draft, String> {
        save_inner(
            &Client::new(session),
            &journal(session, root)?,
            json!({"id":project_id}),
            title,
            description,
            as_new,
            Some(self),
        )
    }
}
