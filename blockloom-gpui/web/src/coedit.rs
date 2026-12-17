//! Co-editing in the browser, fetched only when someone shares or joins.
//! The module (`blockloom_collab.{js,bin}`, built from `collab/`) holds Loro,
//! which would otherwise add over 1 MiB to every editor download.

use blockloom_core::{change, project::Project};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

// Beside the editor's own glue: snippets live two folders below it.
#[wasm_bindgen(inline_js = r#"
let loading;
export function loadCollab() {
    loading ??= (async () => {
        const base = new URL("../../", import.meta.url);
        const glue = await import(new URL("blockloom_collab.js", base).href);
        const response = await fetch(new URL("blockloom_collab.bin", base));
        if (!response.ok) throw new Error(`Co-editing module: HTTP ${response.status}`);
        let bytes = new Uint8Array(await response.arrayBuffer());
        if (bytes[0] === 0x1f && bytes[1] === 0x8b) {
            const plain = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"));
            bytes = new Uint8Array(await new Response(plain).arrayBuffer());
        }
        await glue.default({ module_or_path: bytes });
        return {
            host: (project) => glue.EditSession.host(project),
            join: (snapshot, local) => glue.EditSession.join(snapshot, local),
        };
    })();
    loading.catch(() => { loading = undefined; });
    return loading;
}
"#)]
extern "C" {
    #[wasm_bindgen(js_name = loadCollab)]
    fn load_collab() -> js_sys::Promise;
}

#[wasm_bindgen]
extern "C" {
    type CollabModule;
    #[wasm_bindgen(method, catch)]
    fn host(this: &CollabModule, project: &str) -> Result<EditSession, JsValue>;
    #[wasm_bindgen(method, catch)]
    fn join(this: &CollabModule, snapshot: &[u8], local: &str) -> Result<EditSession, JsValue>;

    type EditSession;
    #[wasm_bindgen(method)]
    fn snapshot(this: &EditSession) -> Vec<u8>;
    #[wasm_bindgen(method)]
    fn project(this: &EditSession) -> String;
    #[wasm_bindgen(method, catch, js_name = localEdit)]
    fn local_edit(
        this: &EditSession,
        project: &str,
        join: bool,
        quiet: bool,
    ) -> Result<(), JsValue>;
    #[wasm_bindgen(method)]
    fn outgoing(this: &EditSession) -> Option<Vec<u8>>;
    #[wasm_bindgen(method, catch)]
    fn incoming(this: &EditSession, bytes: &[u8]) -> Result<String, JsValue>;
    #[wasm_bindgen(method, catch)]
    fn step(this: &EditSession, back: bool) -> Result<Option<String>, JsValue>;
    #[wasm_bindgen(method, js_name = canStep)]
    fn can_step(this: &EditSession, back: bool) -> bool;
    #[wasm_bindgen(method)]
    fn free(this: &EditSession);
}

fn message(e: JsValue) -> String {
    e.as_string()
        .or_else(|| {
            js_sys::Reflect::get(&e, &"message".into())
                .ok()?
                .as_string()
        })
        .unwrap_or_else(|| "Co-editing failed: reload the page and try again".into())
}

async fn module() -> Result<CollabModule, String> {
    JsFuture::from(load_collab())
        .await
        .map(JsCast::unchecked_into)
        .map_err(message)
}

fn read(json: &str) -> Result<Project, String> {
    serde_json::from_str(json).map_err(|e| format!("Unreadable shared project: {e}"))
}

/// One editor's side of a shared project. Bytes from [`CoEdit::outgoing`]
/// go to the others; theirs come back through [`CoEdit::incoming`].
pub struct CoEdit {
    session: EditSession,
}

impl Drop for CoEdit {
    fn drop(&mut self) {
        self.session.free();
    }
}

impl CoEdit {
    /// Downloads the module if needed and shares `project`.
    pub async fn share(project: &Project) -> Result<Self, String> {
        let json = serde_json::to_string(project).map_err(|e| e.to_string())?;
        let session = module().await?.host(&json).map_err(message)?;
        Ok(Self { session })
    }

    /// Downloads the module if needed and joins from a host's snapshot.
    /// The change brings `local` to the shared project.
    pub async fn join(snapshot: &[u8], local: &Project) -> Result<(Self, change::Change), String> {
        let json = serde_json::to_string(local).map_err(|e| e.to_string())?;
        let session = module().await?.join(snapshot, &json).map_err(message)?;
        let shared = read(&session.project())?;
        Ok((Self { session }, change::diff(local, &shared)))
    }

    /// What a guest needs to join.
    pub fn snapshot(&self) -> Vec<u8> {
        self.session.snapshot()
    }

    /// Records this editor's project after an edit.
    pub fn local_edit(&self, project: &Project, join: bool, quiet: bool) -> Result<(), String> {
        let json = serde_json::to_string(project).map_err(|e| e.to_string())?;
        self.session.local_edit(&json, join, quiet).map_err(message)
    }

    pub fn outgoing(&self) -> Option<Vec<u8>> {
        self.session.outgoing()
    }

    /// Merges a teammate's updates: the change brings `local` to the result.
    pub fn incoming(&self, bytes: &[u8], local: &Project) -> Result<change::Change, String> {
        let merged = read(&self.session.incoming(bytes).map_err(message)?)?;
        Ok(change::diff(local, &merged))
    }

    /// Undoes or redoes this editor's own last step, never a teammate's.
    pub fn step(&self, back: bool, local: &Project) -> Result<Option<change::Change>, String> {
        match self.session.step(back).map_err(message)? {
            Some(json) => Ok(Some(change::diff(local, &read(&json)?))),
            None => Ok(None),
        }
    }

    pub fn can_step(&self, back: bool) -> bool {
        self.session.can_step(back)
    }
}
