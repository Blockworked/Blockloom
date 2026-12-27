//! What an isolated editor query can propose for explicit application.
use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EditorOutput {
    /// A new typed document under a folder in assets, named by the artist.
    CreateText { folder: String, extension: String },
    /// One undo step adding entries to this plugin's own list of text.
    AppendLines { resource: String, field: String },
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
            Self::CreateText { folder, extension } => {
                if validate_type_id(folder).is_err()
                    || validate_type_id(extension).is_err()
                    || !extension.starts_with("block")
                    || matches!(
                        extension.to_ascii_lowercase().as_str(),
                        "blockscene" | "blockloom"
                    )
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
            json!({"kind":"append_lines","resource":"unknown","field":"edits"}),
            json!({"kind":"append_lines","resource":"world","field":"seed"}),
        ] {
            assert!(sample(out).check_definition().is_err());
        }
    }
}
