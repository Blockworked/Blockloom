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
    /// Its frame is a mirror image: an odd number of right sides from here to the root.
    pub reflected: bool,
}

pub struct Prepared {
    mount: Mount,
    occurrence: Occurrence,
    visual: Visual,
}

impl Edition {
    /// For an answer that is used later. A part on trial has no owner yet: ask `fit` for it.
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
            || live.number == 0
            || mount.family != live.family
            || mount.recipe != live.recipe
            || mount.spec != live.spec
            || mount.role != live.role
            || mount.path.as_ref().is_some_and(|p| p != &live.path)
        {
            return Err("Wrong recipe or part: match the version, kind, role and slot".into());
        }
        mount.part.function.suits(&live.role)?;
        let visual = self.worn(&mount.part, live.reflected, live.size_mm)?;
        Ok(Prepared {
            mount: mount.clone(),
            occurrence: live.clone(),
            visual,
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
