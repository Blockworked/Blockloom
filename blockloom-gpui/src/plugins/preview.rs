//! Pair a command with a board without putting its draft in the command form.
use super::{rows, text};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Revision {
    pub board: String,
    pub file: String,
    pub number: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Scope {
    pub project: PathBuf,
    pub panel: usize,
    pub form: u64,
    pub draft: Option<Revision>,
}

pub(super) fn next_version() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Scope {
    pub(super) fn matches(
        &self,
        project: &std::path::Path,
        form: u64,
        latest: u64,
        token: u64,
        current: impl FnOnce(&Revision) -> bool,
    ) -> bool {
        project == self.project
            && form == self.form
            && token == latest
            && self.draft.as_ref().is_none_or(current)
    }
}

pub(super) fn board_for(panel: &Value, index: usize) -> Option<&str> {
    panel["panel"]["items"][index]["preview_of"]
        .as_str()
        .filter(|name| !name.is_empty())
}

pub(super) fn preview_for(panel: &Value, index: usize) -> Option<usize> {
    let items = rows(&panel["panel"]["items"]);
    let board = items.get(index)?["command"].as_str()?;
    items.iter().position(|item| item["preview_of"] == board)
}

pub(super) fn paired(panel: &Value, index: usize) -> bool {
    board_for(panel, index).is_some() || preview_for(panel, index).is_some()
}

/// A submitted graph takes precedence even when the form also names a file.
pub(super) fn source<'a>(args: &Value, answer: &'a Value) -> Result<Option<&'a str>, String> {
    let actual = &answer["source"];
    let file = text(&actual["file"]);
    let selected = text(&args["file"]);
    if !text(&args["text"]).is_empty() {
        if actual["kind"] == "text" && file.is_empty() {
            return Ok(None);
        }
    } else if actual["kind"] == "file"
        && !file.is_empty()
        && file.len() <= 4096
        && !file.chars().any(char::is_control)
        && (selected.is_empty() || selected == file)
    {
        return Ok(Some(file));
    }
    Err("The command reported a different source: check the selected asset and run again.".into())
}

pub(super) fn caption(
    token: u64,
    args: &Value,
    answer: &Value,
    draft: Option<&Revision>,
) -> Result<String, String> {
    let label = match (source(args, answer)?, draft) {
        (Some(path), None) => format!("Saved file {path}"),
        (None, None) => "Pasted text".to_string(),
        (None, Some(rev)) if args["file"] == rev.file => {
            format!("Draft {} of {}", rev.number, rev.file)
        }
        _ => return Err("The draft changed: run the preview again.".into()),
    };
    let invalid = || "Incomplete preview details: update the plugin and run again.".to_owned();
    let field = |key: &str| {
        answer[key]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 160 && !s.chars().any(char::is_control))
            .ok_or_else(invalid)
    };
    let view = field("view")?;
    let seed = answer["seed"].as_i64().ok_or_else(invalid)?;
    let generator = field("generator")?;
    let region = field("bounds")?;
    if args["view"] != view
        || (!text(&args["seed"]).trim().is_empty()
            && text(&args["seed"]).trim().parse::<i64>() != Ok(seed))
    {
        return Err("The preview settings changed: run the preview again.".into());
    }
    let mut caption = format!(
        "Last preview #{token}\n{label}\n{view}, {region}\nSeed {seed}, generator {generator}"
    );
    if let Some(report) = generation(&answer["generation"]) {
        caption.push('\n');
        caption.push_str(&report);
    }
    Ok(caption)
}

fn generation(report: &Value) -> Option<String> {
    let pages = report["pages"].as_u64()?;
    let samples = report["samples"].as_u64()?;
    let plans = report["plans"].as_array()?;
    if plans.len() > 32 {
        return None;
    }
    let mut result = format!("Pages {pages}, samples {samples}, plans {}", plans.len());
    if report["truncated"] == true {
        result.push_str(" (partial)");
    }
    let mut blocked = 0u64;
    for plan in plans {
        blocked = blocked.checked_add(plan["blocked_clears"].as_u64()?)?;
    }
    if blocked > 0 {
        result.push_str(&format!("\nBlocked clears {blocked}"));
    }
    if let Some(p) = plans.iter().find(|p| p["sources"][0].is_object()) {
        let source = &p["sources"][0];
        let file = source["file"].as_str()?.rsplit('/').next()?;
        let turns = source["turns"].as_u64()?;
        if file.is_empty() || file.len() > 128 || file.chars().any(char::is_control) || turns > 3 {
            return None;
        }
        let placed = p["placed"].as_u64()?;
        let cleared = p["cleared"].as_u64()?;
        let lost = p["blocked"].as_u64()?;
        result.push_str(&format!(
            "\n{file}, {}°\nPlan placed {placed}, cleared {cleared}, blocked {lost}",
            turns * 90
        ));
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const A: &str = "assets/meadow/hills.blockgen";
    const B: &str = "assets/beach/hills.blockgen";

    #[test]
    fn returning_to_a_form_or_draft_cannot_revive_a_late_answer() {
        use std::path::Path;
        let rev = Revision {
            board: "p/graph".into(),
            file: A.into(),
            number: 3,
        };
        let form = next_version();
        let project = Path::new("/one");
        let scope = Scope {
            project: project.to_owned(),
            panel: 0,
            form,
            draft: Some(rev.clone()),
        };
        assert!(scope.matches(project, form, 5, 5, |r| *r == rev));
        assert!(!scope.matches(Path::new("/two"), form, 5, 5, |_| true));
        assert!(!scope.matches(project, next_version(), 5, 5, |_| true));
        assert!(!scope.matches(project, form, 6, 5, |_| true));
        for other in [
            Revision {
                file: B.into(),
                ..rev.clone()
            },
            Revision {
                number: 4,
                ..rev.clone()
            },
            Revision {
                board: "q/graph".into(),
                ..rev
            },
        ] {
            assert!(!scope.matches(project, form, 5, 5, |r| *r == other));
        }
    }

    #[test]
    fn only_explicit_pairs_skip_sibling_drafts() {
        let panel = json!({"panel":{"items":[{"command":"catalog"},
            {"command":"sample","preview_of":"graph"}, {"command":"graph"}]}});
        assert!(!paired(&panel, 0));
        assert_eq!(board_for(&panel, 1), Some("graph"));
        assert_eq!(preview_for(&panel, 2), Some(1));
        assert!(paired(&panel, 1) && paired(&panel, 2));
    }

    #[test]
    fn graph_reports_show_the_sampled_work_and_blocked_openings() {
        let mut report = json!({"pages":2,"samples":910,"plans":[
            {"placed":14,"cleared":9,"blocked":0,"blocked_clears":0,
             "sources":[{"file":"assets/stamps/gate.blockstamp","turns":1}]},
            {"blocked_clears":6}
        ],"truncated":true});
        let shown = generation(&report).unwrap();
        for detail in [
            "Pages 2",
            "samples 910",
            "plans 2 (partial)",
            "Blocked clears 6",
            "gate.blockstamp, 90°",
            "placed 14, cleared 9, blocked 0",
        ] {
            assert!(shown.contains(detail), "{shown}");
        }
        report["plans"][0]["sources"][0]["file"] = json!("bad\nlabel");
        assert!(generation(&report).is_none());
        assert!(generation(&Value::Null).is_none());
    }

    #[test]
    fn a_picture_cannot_stand_in_for_its_source() {
        let saved = |path| json!({"kind":"file","file":path});
        let mut value = json!({"source":saved(B),"generator":"same","view":"map",
            "seed":7,"bounds":"X -4 to 3, Z -4 to 3"});
        let mut args = json!({"file":"","text":"","seed":"","view":"map"});
        let receipt = caption(47, &args, &value, None).unwrap();
        for part in [
            "#47",
            "Saved file",
            B,
            "map",
            "X -4 to 3",
            "Z -4 to 3",
            "Seed 7",
            "generator same",
        ] {
            assert!(receipt.contains(part), "{receipt}");
        }
        args["file"] = B.into();
        assert_eq!(receipt, caption(47, &args, &value, None).unwrap());
        for mismatch in [saved(A), saved(""), json!({"kind":"text"}), Value::Null] {
            value["source"] = mismatch;
            assert!(caption(47, &args, &value, None).is_err());
        }
        args["text"] = "{}".into();
        value["source"] = json!({"kind":"text"});
        let pasted = caption(48, &args, &value, None).unwrap();
        assert!(pasted.contains("Pasted text") && !pasted.contains(B));
        let draft = Revision {
            file: A.into(),
            board: "p/graph".into(),
            number: 8,
        };
        assert!(caption(49, &args, &value, Some(&draft)).is_err());
        args["file"] = A.into();
        let edited = caption(49, &args, &value, Some(&draft)).unwrap();
        assert!(edited.contains(A) && edited.contains("Draft 8"));
        for (key, new) in [("seed", "9"), ("view", "slice")] {
            let mut changed = args.clone();
            changed[key] = new.into();
            assert!(caption(49, &changed, &value, Some(&draft)).is_err());
        }
        for key in ["view", "bounds", "seed", "generator"] {
            let mut missing = value.clone();
            missing[key] = Value::Null;
            assert!(caption(49, &args, &missing, Some(&draft)).is_err());
        }
    }
}
