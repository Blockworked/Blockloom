//! Co-editing over the site's relay. The studio page owns the socket; it
//! calls these exports and receives this editor's updates through `sendEdits`.
use super::{Editor, actor::ActorCanvas, coedit::CoEdit, studio::with_editor};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(raw_module = "./browser.js")]
extern "C" {
    #[wasm_bindgen(js_name = sendEdits)]
    fn send_edits(bytes: &[u8]);
}

/// Starts co-editing the open project. Returns the snapshot for the relay.
#[wasm_bindgen(js_name = shareProject)]
pub async fn share_project() -> Result<Vec<u8>, JsValue> {
    let project = with_editor(|this, _| {
        this.shared
            .is_none()
            .then(|| this.session.project().clone())
            .ok_or("Already sharing: stop sharing first".into())
    })?;
    let shared = CoEdit::share(&project).await?;
    let snapshot = shared.snapshot();
    with_editor(|this, cx| {
        this.session.forget_history();
        this.shared = Some(shared);
        // Edits made while the module loaded.
        this.share_edit();
        cx.notify();
        Ok(())
    })?;
    Ok(snapshot)
}

/// Replaces the open project with the host's shared one.
#[wasm_bindgen(js_name = joinProject)]
pub async fn join_project(snapshot: Vec<u8>) -> Result<(), JsValue> {
    let local = with_editor(|this, _| Ok(this.session.project().clone()))?;
    let (shared, change) = CoEdit::join(&snapshot, &local).await?;
    with_editor(|this, cx| {
        let previous = this.session.selection().to_owned();
        let shown = this.session.adopt(&change);
        this.shared = Some(shared);
        this.show("coedit", &previous, false, shown, cx);
        this.error.clone().map_or(Ok(()), Err)
    })
    .map_err(JsValue::from)
}

/// Merges a teammate's updates from the relay.
#[wasm_bindgen(js_name = receiveEdits)]
pub fn receive_edits(bytes: &[u8]) -> Result<(), JsValue> {
    with_editor(|this, cx| {
        let shared = this.shared.as_ref().ok_or("Not sharing: join again")?;
        let change = shared.incoming(bytes, this.session.project())?;
        if change.is_empty() {
            return Ok(());
        }
        let previous = this.session.selection().to_owned();
        let shown = this.session.adopt(&change);
        this.show("coedit", &previous, false, shown, cx);
        this.error.clone().map_or(Ok(()), Err)
    })
    .map_err(JsValue::from)
}

/// The shared project as one snapshot, so the relay can drop old updates.
#[wasm_bindgen(js_name = shareSnapshot)]
pub fn share_snapshot() -> Result<Vec<u8>, JsValue> {
    with_editor(|this, _| {
        Ok(this
            .shared
            .as_ref()
            .ok_or("Not sharing: share again")?
            .snapshot())
    })
    .map_err(JsValue::from)
}

/// Keeps the project and ends co-editing. Undo starts over from here.
#[wasm_bindgen(js_name = stopSharing)]
pub fn stop_sharing() -> Result<(), JsValue> {
    with_editor(|this, cx| {
        this.shared = None;
        cx.notify();
        Ok(())
    })
    .map_err(JsValue::from)
}

impl Editor {
    /// Records the session's project as this editor's step and sends it.
    pub(super) fn share_edit(&mut self) {
        let Some(shared) = &self.shared else { return };
        if let Err(e) = shared.local_edit(self.session.project(), false, false) {
            self.error = Some(e);
            return;
        }
        if let Some(bytes) = shared.outgoing() {
            send_edits(&bytes);
        }
    }

    /// Undoes or redoes this editor's own last shared step.
    pub(super) fn shared_step(&mut self, back: bool) -> Result<ActorCanvas, String> {
        let shared = self.shared.as_ref().ok_or("Not sharing: join again")?;
        let change = shared.step(back, self.session.project())?.ok_or(if back {
            "Nothing to undo"
        } else {
            "Nothing to redo"
        })?;
        let shown = self.session.adopt(&change)?;
        if let Some(bytes) = self.shared.as_ref().and_then(CoEdit::outgoing) {
            send_edits(&bytes);
        }
        Ok(shown)
    }

    pub(super) fn can_step(&self, back: bool) -> bool {
        match &self.shared {
            Some(shared) => shared.can_step(back),
            None if back => self.session.can_undo(),
            None => self.session.can_redo(),
        }
    }
}
