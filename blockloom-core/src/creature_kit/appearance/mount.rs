use super::*;

/// An explicit binding in the consumer's version. A missing path matches every repeat of a spec.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mount {
    pub kit: KitRef,
    pub part: PartRef,
    pub family: String,
    pub recipe: String,
    pub spec: String,
    pub role: String,
    pub path: Option<String>,
}

/// Ephemeral request supplied by the body owner. Empty path is the root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub family: String,
    pub recipe: String,
    pub spec: String,
    pub role: String,
    pub individual: String,
    pub revision: u64,
    pub path: String,
    pub number: u64,
    pub size_mm: [i64; 3],
}

pub struct Prepared {
    mount: Mount,
    occurrence: Occurrence,
    visual: Visual,
}

impl Edition {
    /// Match a centred, full-size model. Physics, pose and custody stay with the caller.
    pub fn prepare(&self, mount: &Mount, live: &Occurrence) -> Result<Prepared, String> {
        if mount.kit != self.key
            || [
                &live.family,
                &live.recipe,
                &live.individual,
                &live.spec,
                &live.role,
            ]
            .iter()
            .any(|s| s.is_empty())
            || mount.family != live.family
            || mount.recipe != live.recipe
            || mount.spec != live.spec
            || mount.role != live.role
            || mount.path.as_ref().is_some_and(|p| p != &live.path)
        {
            return Err("Wrong recipe or part: match the version, kind, role and slot".into());
        }
        let slot = self.slot(&mount.part)?;
        let Some([low, high]) = slot.mm else {
            return Err("Paper has no body volume: choose a three-dimensional model".into());
        };
        if (0..3).any(|i| {
            let span = i64::from(high[i]) - i64::from(low[i]);
            live.size_mm[i] <= 0
                || span.abs_diff(live.size_mm[i]) > 1
                || (i64::from(low[i]) + i64::from(high[i])).abs() > 1
        }) {
            return Err(format!(
                "Wrong size for {}: supply a centred model for {:?} mm or use the body's solid",
                live.spec, live.size_mm
            ));
        }
        Ok(Prepared {
            mount: mount.clone(),
            occurrence: live.clone(),
            visual: slot.visual.clone(),
        })
    }
}

impl Prepared {
    /// Check fresh caller state in the same transaction as applying the visual.
    pub fn take(self, current: &Mount, live: &Occurrence) -> Result<Visual, String> {
        if &self.mount != current || &self.occurrence != live {
            return Err(
                "Body or look changed: discard the previous result and resolve the current part"
                    .into(),
            );
        }
        Ok(self.visual)
    }
}
