//! Browser co-editing as a second Wasm module. The editor fetches it only
//! when someone shares or joins (see `web/src/coedit.rs`), so Loro stays out
//! of the editor's own download. Projects cross as JSON, updates as bytes.

use blockloom_collab::{Session, Step};
use blockloom_core::project::Project;
use wasm_bindgen::prelude::*;

/// The host's Loro peer id, as on desktop.
const HOST_PEER: u64 = 1;

#[wasm_bindgen]
pub struct EditSession {
    session: Session,
}

fn parse(json: &str) -> Result<Project, JsError> {
    serde_json::from_str(json).map_err(|e| JsError::new(&format!("Unreadable project: {e}")))
}

fn json(project: &Project) -> String {
    serde_json::to_string(project).expect("serializable project")
}

/// A random guest peer id, never the host's.
fn guest_peer() -> u64 {
    let half = || (js_sys::Math::random() * 4_294_967_296.0) as u64;
    ((half() << 32) | half()).max(HOST_PEER + 1)
}

#[wasm_bindgen]
impl EditSession {
    /// Shares `project`; send [`EditSession::snapshot`] to whoever joins.
    pub fn host(project: &str) -> Result<EditSession, JsError> {
        Ok(Self {
            session: Session::host(&parse(project)?, HOST_PEER),
        })
    }

    /// Joins from a host's snapshot. `local` is this editor's open project,
    /// for what isn't shared; read [`EditSession::project`] afterwards.
    pub fn join(snapshot: &[u8], local: &str) -> Result<EditSession, JsError> {
        let (session, _, _) =
            Session::join(snapshot, &parse(local)?, guest_peer()).map_err(|e| JsError::new(&e))?;
        Ok(Self { session })
    }

    pub fn snapshot(&self) -> Vec<u8> {
        self.session.snapshot()
    }

    /// The merged project as JSON.
    pub fn project(&self) -> String {
        json(self.session.project())
    }

    /// Records the editor's project after an edit. `join` keeps it in the
    /// previous undo step (typing), `quiet` keeps it out of undo.
    #[wasm_bindgen(js_name = localEdit)]
    pub fn local_edit(&mut self, project: &str, join: bool, quiet: bool) -> Result<(), JsError> {
        let step = match (quiet, join) {
            (true, _) => Step::Quiet,
            (_, true) => Step::Join,
            _ => Step::New,
        };
        self.session.local_step(&parse(project)?, step);
        Ok(())
    }

    /// Updates for the others since the last call, if any.
    pub fn outgoing(&mut self) -> Option<Vec<u8>> {
        self.session.outgoing()
    }

    /// Merges a teammate's updates; returns the merged project as JSON.
    pub fn incoming(&mut self, bytes: &[u8]) -> Result<String, JsError> {
        self.session.incoming(bytes).map_err(|e| JsError::new(&e))?;
        Ok(self.project())
    }

    /// Undoes (`back`) or redoes this editor's own last step; returns the
    /// project as JSON, or nothing if there was nothing to do.
    pub fn step(&mut self, back: bool) -> Result<Option<String>, JsError> {
        Ok(self
            .session
            .step(back)
            .map_err(|e| JsError::new(&e))?
            .map(|_| self.project()))
    }

    #[wasm_bindgen(js_name = canStep)]
    pub fn can_step(&self, back: bool) -> bool {
        if back {
            self.session.can_undo()
        } else {
            self.session.can_redo()
        }
    }
}
