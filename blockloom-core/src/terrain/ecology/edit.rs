//! Changes to a terrain's ecology, one at a time. A refusal changes nothing
//! and says what to do instead.

use super::{EcologyMask, EcologyRule, LayerRef, MAX_MASKS, MAX_RULES, RulePreset, RuleSource};
use crate::terrain::TerrainSpec;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum EcologyEdit {
    Settings {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wind: Option<f32>,
    },
    /// Adds a ready-made rule at a place in the list, or at its end.
    AddRule {
        layer: LayerRef,
        preset: RulePreset,
        #[serde(default)]
        of: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<usize>,
    },
    SetRule {
        layer: LayerRef,
        rule: usize,
        value: EcologyRule,
    },
    RemoveRule {
        layer: LayerRef,
        rule: usize,
    },
    MoveRule {
        layer: LayerRef,
        rule: usize,
        to: usize,
    },
    AddMask {
        name: String,
        #[serde(default)]
        keep_clear: bool,
    },
    SetMask {
        mask: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep_clear: Option<bool>,
    },
    RemoveMask {
        mask: usize,
    },
    /// Moves a layer up or down its own list, which decides what it may
    /// follow.
    MoveLayer {
        layer: LayerRef,
        to: usize,
    },
    RenameLayer {
        layer: LayerRef,
        name: String,
    },
}

fn shift<T>(list: &mut Vec<T>, from: usize, to: usize) -> Result<(), String> {
    if from >= list.len() {
        return Err("It is no longer there: pick another".to_string());
    }
    let item = list.remove(from);
    list.insert(to.min(list.len()), item);
    Ok(())
}

impl TerrainSpec {
    fn rules_mut(&mut self, layer: LayerRef) -> Result<&mut Vec<EcologyRule>, String> {
        match layer {
            LayerRef::Scatter { layer } => {
                self.scatter.get_mut(layer as usize).map(|l| &mut l.rules)
            }
            LayerRef::Grass { layer } => self.grass.get_mut(layer as usize).map(|l| &mut l.rules),
        }
        .ok_or_else(|| "That layer is no longer there: pick another".to_string())
    }

    fn free_name(&self, asked: &str, taken: impl Fn(&str) -> bool) -> Result<String, String> {
        let asked = asked.trim();
        if asked.is_empty() {
            return Err("Give it a name".to_string());
        }
        if asked.ends_with('*') {
            return Err("A name can't end in *: rules use that for any ending".to_string());
        }
        if taken(asked) {
            return Err(format!("{asked} is taken: pick another name"));
        }
        Ok(asked.to_string())
    }

    /// Makes one change to what grows where.
    pub fn edit_ecology(&mut self, edit: &EcologyEdit) -> Result<(), String> {
        let gone = || "That rule is no longer there: pick another".to_string();
        match edit {
            EcologyEdit::Settings { enabled, wind } => {
                self.ecology.enabled = enabled.unwrap_or(self.ecology.enabled);
                self.ecology.wind = wind.unwrap_or(self.ecology.wind);
            }
            EcologyEdit::AddRule {
                layer,
                preset,
                of,
                at,
            } => {
                let rules = self.rules_mut(*layer)?;
                if rules.len() >= MAX_RULES {
                    return Err(format!("A layer takes {MAX_RULES} rules: remove one first"));
                }
                let at = at.unwrap_or(rules.len()).min(rules.len());
                rules.insert(at, EcologyRule::preset(*preset, of));
            }
            EcologyEdit::SetRule { layer, rule, value } => {
                *self.rules_mut(*layer)?.get_mut(*rule).ok_or_else(gone)? = value.clone();
            }
            EcologyEdit::RemoveRule { layer, rule } => {
                let rules = self.rules_mut(*layer)?;
                if *rule >= rules.len() {
                    return Err(gone());
                }
                rules.remove(*rule);
            }
            EcologyEdit::MoveRule { layer, rule, to } => {
                shift(self.rules_mut(*layer)?, *rule, *to)?;
            }
            EcologyEdit::AddMask { name, keep_clear } => {
                if self.ecology.masks.len() >= MAX_MASKS {
                    return Err(format!(
                        "A terrain takes {MAX_MASKS} masks: remove one first"
                    ));
                }
                let taken = |name: &str| self.ecology.masks.iter().any(|m| m.name == name);
                let name = self.free_name(name, taken)?;
                self.ecology.masks.push(EcologyMask {
                    name,
                    map: String::new(),
                    keep_clear: *keep_clear,
                });
            }
            EcologyEdit::SetMask {
                mask,
                name,
                keep_clear,
            } => {
                let old = self.ecology.masks.get(*mask);
                let old = old.ok_or("That mask is no longer there: pick another")?;
                let old = old.name.clone();
                if let Some(name) = name.as_deref().filter(|name| *name != old) {
                    let taken = |name: &str| self.ecology.masks.iter().any(|m| m.name == name);
                    let name = self.free_name(name, taken)?;
                    self.rename_in_rules(RuleSource::Mask, &old, &name);
                    self.ecology.masks[*mask].name = name;
                }
                let mask = &mut self.ecology.masks[*mask];
                mask.keep_clear = keep_clear.unwrap_or(mask.keep_clear);
            }
            EcologyEdit::RemoveMask { mask } => {
                let old = self.ecology.masks.get(*mask);
                let name = &old
                    .ok_or("That mask is no longer there: pick another")?
                    .name;
                if let Some(layer) = self.follower(RuleSource::Mask, name) {
                    return Err(format!("{layer} follows {name}: remove that rule first"));
                }
                self.ecology.masks.remove(*mask);
            }
            EcologyEdit::MoveLayer { layer, to } => match layer {
                LayerRef::Scatter { layer } => shift(&mut self.scatter, *layer as usize, *to)?,
                LayerRef::Grass { layer } => shift(&mut self.grass, *layer as usize, *to)?,
            },
            EcologyEdit::RenameLayer { layer, name } => {
                let old = self.layer_name(*layer).to_string();
                if *name == old {
                    return Ok(());
                }
                let name = self.free_name(name, |_| false)?;
                match layer {
                    LayerRef::Scatter { layer } => {
                        let twins = self.scatter.iter().filter(|l| l.name == old).count();
                        let own = self.scatter.get_mut(*layer as usize);
                        own.ok_or("That layer is no longer there: pick another")?
                            .name = name.clone();
                        if twins == 1 {
                            self.rename_in_rules(RuleSource::Layer, &old, &name);
                        }
                    }
                    LayerRef::Grass { layer } => {
                        let own = self.grass.get_mut(*layer as usize);
                        own.ok_or("That layer is no longer there: pick another")?
                            .name = name;
                    }
                }
            }
        }
        self.normalize();
        Ok(())
    }

    /// The first layer with a rule about something, by name.
    pub fn follower(&self, source: RuleSource, name: &str) -> Option<&str> {
        let follows = |rules: &[EcologyRule]| {
            let mut rules = rules.iter();
            rules.any(|r| r.source == source && r.of == name)
        };
        let scatter = self.scatter.iter().map(|l| (&l.name, &l.rules));
        let mut all = scatter.chain(self.grass.iter().map(|l| (&l.name, &l.rules)));
        all.find(|(_, rules)| follows(rules))
            .map(|(name, _)| name.as_str())
    }

    /// Carries names an edit changed in place over to the rules about them.
    pub fn follow_renames(&mut self, before: &TerrainSpec) {
        let changed = |was: Vec<&String>, now: Vec<&String>| -> Option<(String, String)> {
            if was.len() != now.len() {
                return None;
            }
            let mut moved = was.iter().zip(&now).filter(|(a, b)| a != b);
            let (old, new) = moved.next()?;
            let alone = moved.next().is_none() && !now.contains(old);
            alone.then(|| ((*old).clone(), (*new).clone()))
        };
        let scatter = changed(
            before.scatter.iter().map(|l| &l.name).collect(),
            self.scatter.iter().map(|l| &l.name).collect(),
        );
        let paint = changed(
            before.layers.iter().map(|l| &l.name).collect(),
            self.layers.iter().map(|l| &l.name).collect(),
        );
        for (source, renamed) in [(RuleSource::Layer, scatter), (RuleSource::Paint, paint)] {
            if let Some((old, new)) = renamed {
                self.rename_in_rules(source, &old, &new);
            }
        }
    }
}
