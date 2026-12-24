//! Fingers from the page, and whether it can draw a control's picture.
use super::{Pad, Preview};
use blockloom_core::project::Project;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
impl Preview {
    /// The fingers down over the overlay as JSON `[[id, x, y], ...]` in CSS
    /// pixels, before `click`, `setTouches` and `step`. One that landed since
    /// the last call is in the list even when it is up again.
    #[wasm_bindgen(js_name = setFingers)]
    pub fn set_fingers(&mut self, sample: &str) -> Result<(), JsValue> {
        const INVALID: &str = "Invalid touch input: restart the preview";
        if sample.len() > 2048 {
            return Err(INVALID.into());
        }
        let fingers: Vec<(u32, f32, f32)> =
            serde_json::from_str(sample).map_err(|_| JsValue::from_str(INVALID))?;
        if fingers.len() > 16
            || fingers
                .iter()
                .any(|(_, x, y)| !x.is_finite() || !y.is_finite())
        {
            return Err(INVALID.into());
        }
        let fingers: Vec<(u64, [f32; 2])> = fingers
            .into_iter()
            .map(|(id, x, y)| (id.into(), [x, y]))
            .collect();
        let [dx, dy] = self.ui.fingers(&fingers);
        if dx != 0. || dy != 0. {
            self.orbit(dx, dy, 0.);
        }
        Ok(())
    }
}

impl Pad {
    /// Whether somebody used it since `before`. Only its sticks and buttons:
    /// a trigger can rest away from zero.
    pub(super) fn used_since(&self, before: &Option<Pad>) -> bool {
        let new = |button: &&String| before.as_ref().is_none_or(|p| !p.buttons.contains(*button));
        let sticks = ["leftstickx", "leftsticky", "rightstickx", "rightsticky"];
        self.buttons.iter().any(|button| new(&button))
            || sticks
                .iter()
                .any(|axis| self.axes.get(*axis).is_some_and(|v| v.abs() > 0.5))
    }
}

/// Whether the page has the picture `id` to draw.
pub(super) fn has_picture(project: &Project, id: &str) -> bool {
    let library = project
        .plugin_resources
        .iter()
        .find(|r| r.plugin == "com.blockworked.loom" && r.type_id == "Library");
    library.is_some_and(|library| library.payload.get(id).is_some())
}
