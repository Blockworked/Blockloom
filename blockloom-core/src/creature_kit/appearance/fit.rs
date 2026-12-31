//! One question with one answer, whoever asks. The body keeps its solid, pose and owner.
use super::*;
use crate::creature_kit::Function;

/// A part that wants a look. Nothing here says whose it is, so a trial can ask too.
/// Use the answer in the same step. For one that waits, see `Edition::prepare`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fit<'a> {
    pub slot: &'a str,
    pub function: Function,
    /// The word the body has for this part: trunk, limb, foot, eye, mouth, leaf or mark.
    pub role: &'a str,
    pub reflected: bool,
    /// The part's solid in its own frame.
    pub size_mm: [i64; 3],
}

impl Function {
    /// Which parts of a body a slot can be worn on.
    pub fn suits(self, role: &str) -> Result<(), String> {
        use Function::*;
        let fits: &[Self] = match role {
            "trunk" => &[Body],
            "limb" => &[Limb, Wing],
            "foot" => &[Support, Contact],
            "eye" => &[Eye],
            "mouth" => &[Contact, Hinge],
            "leaf" => &[Wing, Body, Signal],
            "mark" => &[Body, Signal],
            _ => {
                return Err(format!(
                    "Unknown role {role}: use trunk, limb, foot, eye, mouth, leaf or mark"
                ));
            }
        };
        if !fits.contains(&self) {
            let names: Vec<_> = fits.iter().map(|f| format!("{f:?}")).collect();
            return Err(format!(
                "A {self:?} slot doesn't fit a {role}: choose one made as {}",
                names.join(" or ")
            ));
        }
        Ok(())
    }
}

impl Edition {
    pub fn fit(&self, ask: &Fit) -> Result<Visual, String> {
        ask.function.suits(ask.role)?;
        let part = PartRef {
            family: self.key.family.clone(),
            path: ask.slot.into(),
            function: ask.function,
        };
        self.worn(&part, ask.reflected, ask.size_mm)
    }

    pub(super) fn worn(
        &self,
        part: &PartRef,
        reflected: bool,
        size: [i64; 3],
    ) -> Result<Visual, String> {
        let slot = self.slot(part)?;
        let name = &part.path;
        let (mm, visual) = match (&slot.mm, &slot.right) {
            (None, _) => {
                return Err("Paper has no body volume: choose a three-dimensional model".into());
            }
            (Some(_), Some(side)) if reflected => (&side.mm, &side.visual),
            (Some(_), None) if reflected => {
                return Err(format!(
                    "{name} has no right side: turn it on in Creature surfaces and adopt that look"
                ));
            }
            (Some(mm), _) => (mm, &slot.visual),
        };
        let [low, high] = mm.map(|p| p.map(i64::from));
        let mut stretch = [1.; 3];
        for i in 0..3 {
            let span = high[i] - low[i];
            if span <= 0 || (low[i] + high[i]).abs() > 1 {
                return Err(format!(
                    "{name} is off centre: set its size in Creature surfaces"
                ));
            }
            if size[i].abs_diff(span) <= 1 && size[i] > 0 {
                continue;
            }
            let limits = slot.stretch.unwrap_or(Stretch::NONE);
            let least = span * i64::from(limits.low[i]) / 100;
            let most = (span * i64::from(limits.high[i]) + 99) / 100;
            if !(least.max(1)..=most).contains(&size[i]) {
                let baked: [i64; 3] = std::array::from_fn(|i| high[i] - low[i]);
                return Err(format!(
                    "Wrong size for {name}: it is made for {baked:?} mm and the body needs {size:?}. Make a look of that size or raise its stretch limits"
                ));
            }
            stretch[i] = size[i] as f32 / span as f32;
        }
        let mut visual = visual.clone();
        if let Visual::Model { scale, .. } = &mut visual {
            *scale = stretch;
        }
        Ok(visual)
    }

    /// The baked size of a slot, in whole millimetres. Paper has none.
    pub fn size_mm(&self, slot: &str) -> Option<[i32; 3]> {
        let [low, high] = self.index.slots.get(slot)?.mm?;
        Some(std::array::from_fn(|i| high[i] - low[i]))
    }

    #[cfg(test)]
    pub(in crate::creature_kit) fn format(&self) -> u16 {
        self.index.format
    }

    /// What somebody who wears `earlier` would lose by changing to this one.
    pub fn lost_since(&self, earlier: &Edition) -> Vec<String> {
        if self.key.family != earlier.key.family {
            return vec!["This is another family: choose every slot again".into()];
        }
        let mut lost = vec![];
        for (name, old) in &earlier.index.slots {
            let Some(new) = self.index.slots.get(name) else {
                lost.push(format!("{name} was removed: choose another slot"));
                continue;
            };
            if new.part.function != old.part.function {
                let kind = new.part.function;
                lost.push(format!("{name} is now a {kind:?}: choose another slot"));
            }
            if old.right.is_some() && new.right.is_none() {
                lost.push(format!("{name} has no right side any more: turn it on"));
            }
            if new.mm != old.mm || new.stretch != old.stretch {
                lost.push(format!(
                    "{name} fits other sizes: check it against the body's genes"
                ));
            }
        }
        lost
    }

    /// Keeps a slot's meaning across every look the project still has.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn keeps_slots(dir: &Path, rig: &Rig) -> Result<(), String> {
        let Ok(files) = fs::read_dir(dir.join("assets/creatures/editions")) else {
            return Ok(());
        };
        for file in files.flatten() {
            // A damaged one is reported where it is worn.
            let Some(old) = read(&file.path(), 2 * 1024 * 1024)
                .and_then(|bytes| serde_json::from_slice::<Index>(&bytes).ok())
                .filter(|old| old.family == rig.family)
            else {
                continue;
            };
            for (name, slot) in &old.slots {
                if (rig.roles.get(name)).is_some_and(|r| r.function != slot.part.function) {
                    return Err(format!(
                        "{name} was a {:?} in an earlier look: add a new part for the other use",
                        slot.part.function
                    ));
                }
            }
        }
        Ok(())
    }
}
