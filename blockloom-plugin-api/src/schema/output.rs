//! What an isolated editor query can propose for explicit application.
use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EditorOutput {
    /// A new typed document named by the artist.
    CreateText {
        /// A folder in assets, or beside it when `private`.
        folder: String,
        extension: String,
        /// Kept beside the project's assets, where no exported game takes it
        /// from. Good for sources a player must never receive.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        private: bool,
        /// A second document of the same name, always private, that says how
        /// the first was made: the answer's `record`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        record: Option<OutputRecord>,
    },
    /// One undo step adding entries to this plugin's own list of text.
    AppendLines { resource: String, field: String },
}

/// Where a document's own record goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputRecord {
    pub folder: String,
    pub extension: String,
}

/// Folders of a project that are something else already.
const TAKEN: [&str; 6] = [
    "assets",
    "plugins",
    "plugin-data",
    "scripts",
    "src",
    "target",
];

fn document(folder: &str, extension: &str, private: bool) -> bool {
    validate_type_id(folder).is_ok()
        && validate_type_id(extension).is_ok()
        && extension.starts_with("block")
        && !matches!(
            extension.to_ascii_lowercase().as_str(),
            "blockscene" | "blockloom"
        )
        && !(private && TAKEN.contains(&folder.to_ascii_lowercase().as_str()))
}

impl EditorOutput {
    pub(super) fn check(&self, command: &CommandSchema, all: &Contributions) -> Result<(), String> {
        let name = &command.name;
        if !all.editor_queries.contains(name) {
            return Err(format!(
                "Invalid output for {name}: declare the command as an editor query"
            ));
        }
        match self {
            Self::CreateText {
                folder,
                extension,
                private,
                record,
            } => {
                let beside = record.as_ref();
                if !document(folder, extension, *private)
                    || beside.is_some_and(|r| !document(&r.folder, &r.extension, true))
                    || beside.is_some_and(|r| *private && r.extension == *extension)
                    || !command
                        .args
                        .iter()
                        .any(|a| a.name == "name" && matches!(a.ty, FieldType::Text { .. }))
                {
                    return Err(format!(
                        "Invalid document output for {name}: specify one folder, a block document extension and a text argument named name"
                    ));
                }
            }
            Self::AppendLines { resource, field } => {
                let ty = all
                    .resource(resource)
                    .and_then(|r| r.fields.iter().find(|f| f.name == *field))
                    .map(|f| &f.ty);
                if !matches!(ty,Some(FieldType::List{item,..}) if matches!(**item,FieldType::Text{..}))
                {
                    return Err(format!(
                        "Invalid output for {name}: choose a text list on a declared resource"
                    ));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(output: Value) -> Contributions {
        serde_json::from_value(json!({
            "resources":[{"type_id":"world","fields":[
                {"name":"seed","type":"int"},
                {"name":"edits","type":"list","item":{"type":"text"}}
            ]}],
            "commands":[{"name":"make","summary":"Make a gate","args":[{"name":"name","type":"text"}],
                "editor_output":output,"action":{"do":"module","op":"plan"}}],
            "editor_queries":["make"]
        })).unwrap()
    }
    #[test]
    fn editor_outputs_have_a_typed_declared_destination() {
        for output in [
            json!({"kind":"create_text","folder":"stamps","extension":"blockstamp"}),
            json!({"kind":"append_lines","resource":"world","field":"edits"}),
            json!({"kind":"create_text","folder":"references","extension":"blockref","private":true}),
            json!({"kind":"create_text","folder":"worlds","extension":"blockgen",
                "record":{"folder":"references","extension":"blockmatch"}}),
        ] {
            let mut all = sample(output);
            all.check_definition().unwrap();
            all.editor_queries.clear();
            assert!(all.check_definition().is_err());
        }
        for out in [
            json!({"kind":"create_text","folder":"../other","extension":"blockstamp"}),
            json!({"kind":"create_text","folder":"tools","extension":"rs"}),
            json!({"kind":"create_text","folder":"worlds","extension":"blockScene"}),
            json!({"kind":"create_text","folder":"assets","extension":"blockref","private":true}),
            json!({"kind":"create_text","folder":"worlds","extension":"blockgen",
                "record":{"folder":"plugins","extension":"blockmatch"}}),
            json!({"kind":"create_text","folder":"worlds","extension":"blockgen",
                "record":{"folder":"../out","extension":"blockmatch"}}),
            json!({"kind":"append_lines","resource":"unknown","field":"edits"}),
            json!({"kind":"append_lines","resource":"world","field":"seed"}),
        ] {
            assert!(sample(out).check_definition().is_err());
        }
    }
}
