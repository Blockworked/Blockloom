//! Name resolution shared by the VOXEL registry and the block set editor.
use super::{Value, json};

pub(crate) const BUILT_INS: [&str; 7] =
    ["stone", "dirt", "grass", "sand", "wood", "leaves", "glow"];

const MAX_PROPERTIES: usize = 8;
const MAX_VALUES: usize = 32;
const MAX_STATES: usize = 4096;

pub(crate) fn plain_word(text: &str, what: &str) -> Result<String, String> {
    if text.is_empty()
        || text.len() > 32
        || !text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!(
            "{what} {text:?} needs 1 to 32 letters, digits, _ or -"
        ));
    }
    Ok(text.to_string())
}

/// A block type's states: its first id, properties and default state.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockType {
    pub name: String,
    pub base: u16,
    pub properties: Vec<(String, Vec<String>)>,
    pub default: u16,
}

impl BlockType {
    pub fn states(&self) -> usize {
        self.properties
            .iter()
            .fold(1usize, |n, (_, v)| n.saturating_mul(v.len()))
    }

    /// The id for a state: given values, the default's for the rest.
    pub fn id_for(&self, values: &[(String, String)]) -> Result<u16, String> {
        let mut index = 0usize;
        let defaults = self.values_of(self.default);
        for (k, (prop, options)) in self.properties.iter().enumerate() {
            let value = match values.iter().find(|(p, _)| p == prop) {
                Some((_, v)) => v.as_str(),
                None => defaults[k].1.as_str(),
            };
            let at = options
                .iter()
                .position(|o| o == value)
                .ok_or_else(|| format!("{} has no {prop}={value}", self.name))?;
            index = index * options.len() + at;
        }
        if let Some((p, _)) = values
            .iter()
            .find(|(p, _)| !self.properties.iter().any(|(q, _)| q == p))
        {
            return Err(format!("{} has no property {p}", self.name));
        }
        Ok(self.base + index as u16)
    }

    pub fn values_of(&self, id: u16) -> Vec<(String, String)> {
        let mut index = usize::from(id - self.base);
        let mut out = vec![(String::new(), String::new()); self.properties.len()];
        for (k, (prop, options)) in self.properties.iter().enumerate().rev() {
            out[k] = (prop.clone(), options[index % options.len()].clone());
            index /= options.len();
        }
        out
    }
}

pub(crate) fn identity(v: &Value) -> Result<(String, u16), String> {
    let name = v["name"]
        .as_str()
        .ok_or("a block needs a name")?
        .to_string();
    if name.is_empty() || name.len() > 64 || name.contains(['[', ']', '=', ',']) {
        return Err("a block name needs 1 to 64 characters and no [ ] = ,".into());
    }
    let id = if let Some(id) = v.get("id").filter(|v| !v.is_null()) {
        id.as_u64()
            .filter(|id| (1..=u64::from(u16::MAX - 1)).contains(id))
            .map(|id| id as u16)
            .ok_or("a block id is 1 to 65534")?
    } else if let Some(id) = BUILT_INS
        .iter()
        .position(|b| *b == name)
        .map(|i| i as u16 + 1)
    {
        id
    } else {
        return Err(format!("new block {name} needs an id from 1 to 65534"));
    };
    Ok((name, id))
}

pub(crate) fn properties(v: &Value, name: &str, id: u16) -> Result<Option<BlockType>, String> {
    // A fluid without its own properties gets a `level` per spread step.
    let synthetic = match (
        v.get("fluid")
            .filter(|f| !f.is_null() && *f != &Value::Bool(false)),
        v.get("properties").filter(|p| !p.is_null()),
    ) {
        (Some(fluid), None) => {
            let spread = fluid.get("spread").and_then(Value::as_u64).unwrap_or(7);
            if !(1..=15).contains(&spread) {
                return Err("a fluid spreads 1 to 15 cells, every 1 to 600 steps".into());
            }
            Some(json!({"level": (0..=spread).map(|n| n.to_string()).collect::<Vec<_>>() }))
        }
        _ => None,
    };
    let Some(props) = v
        .get("properties")
        .filter(|p| !p.is_null())
        .or(synthetic.as_ref())
    else {
        return Ok(None);
    };
    let props = props
        .as_object()
        .ok_or("properties maps a name to its values")?;
    if props.is_empty() || props.len() > MAX_PROPERTIES {
        return Err(format!("a block type has 1 to {MAX_PROPERTIES} properties"));
    }
    let mut properties = Vec::new();
    for (prop, values) in props {
        let prop = plain_word(prop, "a property")?;
        let values = values
            .as_array()
            .ok_or_else(|| format!("property {prop} lists its values"))?
            .iter()
            .map(|v| match v {
                Value::Bool(b) => Ok(b.to_string()),
                Value::Number(n) => Ok(n.to_string()),
                other => plain_word(other.as_str().unwrap_or(""), "a value"),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let unique: std::collections::BTreeSet<_> = values.iter().collect();
        if values.is_empty() || values.len() > MAX_VALUES || unique.len() != values.len() {
            return Err(format!(
                "property {prop} needs 1 to {MAX_VALUES} different values"
            ));
        }
        properties.push((prop, values));
    }
    let mut ty = BlockType {
        name: name.to_owned(),
        base: id,
        properties,
        default: id,
    };
    let states = ty.states();
    if states > MAX_STATES || usize::from(id) + (states - 1) > usize::from(u16::MAX - 1) {
        return Err(format!(
            "{name} has {states} states from id {id}: at most {MAX_STATES}, ending by 65534"
        ));
    }
    if let Some(default) = v.get("default").filter(|d| !d.is_null()) {
        let values = default
            .as_object()
            .ok_or("default maps properties to values")?
            .iter()
            .map(|(k, v)| {
                let v = v.as_str().map_or_else(|| v.to_string(), str::to_string);
                (k.clone(), v)
            })
            .collect::<Vec<_>>();
        ty.default = ty.id_for(&values)?;
    }
    Ok(Some(ty))
}

/// Registry lookup checks types by exact spelling order, then plain blocks by ID.
pub(crate) fn warnings<'a>(blocks: impl IntoIterator<Item = (&'a str, u16, bool)>) -> Vec<String> {
    let mut entries: Vec<_> = blocks.into_iter().collect();
    entries.sort_unstable_by_key(|&(name, id, typed)| (!typed, if typed { name } else { "" }, id));
    let mut winners = std::collections::BTreeMap::new();
    let mut result = Vec::new();
    for (name, id, _) in entries {
        let (first, winner) = *winners
            .entry(name.to_ascii_lowercase())
            .or_insert((name, id));
        if winner != id {
            result.push(format!("By name, {name:?} (ID {id}) selects {first:?} (ID {winner}). Add a suffix to distinguish the two blocks."));
        }
    }
    result
}
