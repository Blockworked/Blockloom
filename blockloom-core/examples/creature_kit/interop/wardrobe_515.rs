// The kit's side of the seam 515 owns. It is included where `Occasion`, `Wardrobe`,
// `Visual` and `kit` (this crate's `creature_kit::appearance`) are in scope. Until 515
// has the first two, `tests/creature_wardrobe.rs` brings stand-ins for them.

/// Looks for the bodies of one running game, or for one check in the editor.
pub struct Worn(pub kit::Closet);

impl Wardrobe for Worn {
    /// `who`, `revision` and `number` stay out of it, so a birth on trial is dressed for good.
    fn wear(&self, on: &Occasion) -> Result<Visual, String> {
        let key = kit::KitRef::read(&on.kit.family, &on.kit.profile, &on.kit.digest)?;
        let role = serde_json::to_value(on.role).map_err(|e| e.to_string())?;
        self.0.fit(
            &key,
            &kit::Fit {
                slot: on.slot,
                function: on.function.parse()?,
                role: role.as_str().unwrap_or_default(),
                reflected: on.reflected,
                size_mm: on.size,
            },
        )
    }
}
