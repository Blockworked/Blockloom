//! Text keeps the fixed tick and shape revisions out of script floating point.

use super::{Host, TerrainChange, TerrainCut, Value, World};
use crate::{Error, cell, json};
use blockloom_plugin_sdk::serde_json;

impl World {
    pub(super) fn probe_block(
        &mut self,
        host: &Host,
        args: &Value,
        present: bool,
    ) -> Result<Value, Error> {
        let from = cell(args)?;
        let mut to = from;
        match args["direction"].as_str() {
            Some("here") => {}
            Some("+x") => to[0] += 1,
            Some("-x") => to[0] -= 1,
            Some("+z") => to[2] += 1,
            Some("-z") => to[2] -= 1,
            _ => {
                return Err(Error::bad_argument(
                    "Invalid direction: choose here, +x, -x, +z or -z",
                ));
            }
        }
        let change = TerrainChange {
            from,
            to,
            before: self
                .material_id(&args["before"])
                .map_err(Error::bad_argument)?,
            after: self
                .material_id(&args["after"])
                .map_err(Error::bad_argument)?,
        };
        if present {
            return Ok(json!({"value":self.material_present(host, change).is_ok()}));
        }
        let result = self.material_probe(host, change).and_then(|cut| {
            self.check_placement(host, change)?;
            Ok(cut)
        });
        match result {
            Ok(cut) => Ok(
                json!({"value":serde_json::to_string(&cut).map_err(|e| Error::new(e.to_string()))?}),
            ),
            Err(e) => Ok(json!({"value":e.status,"reason":e.reason})),
        }
    }

    pub(super) fn status_block(&mut self, host: &Host, receipt: &Value) -> &'static str {
        let Ok(cut) = read_cut(receipt) else {
            return match receipt.as_str() {
                Some("unloaded") => "unloaded",
                Some("not_ready") => "not_ready",
                Some("unsupported") => "unsupported",
                Some("occupied") => "occupied",
                Some("rejected") => "rejected",
                Some("stale") => "stale",
                _ => "invalid",
            };
        };
        if let Some(saved) = self.history.material.as_deref()
            && saved.cut == cut
        {
            let publication = saved.clone();
            return self
                .material_installed(host, &publication)
                .map_or_else(|e| e.status, |_| "installed");
        }
        match self.material_probe(host, cut.change) {
            Ok(current) if current == cut => self
                .check_placement(host, cut.change)
                .map_or_else(|e| e.status, |_| "ready"),
            _ => "stale",
        }
    }
}

pub(super) fn read_cut(receipt: &Value) -> Result<TerrainCut, Error> {
    receipt
        .as_str()
        .filter(|s| s.len() <= 4096)
        .and_then(|s| serde_json::from_str(s).ok())
        .ok_or_else(|| {
            Error::bad_argument("Invalid material receipt: store the full text from a ready probe")
        })
}

#[test]
fn material_text_keeps_adjacent_revisions_above_the_float_limit() {
    let raw = r#"{"change":{"from":[-1,1,4],"to":[0,1,4],"before":2,"after":3},"session":[1,2,3,4,0,0,0,0,0,0,0,0,0,0,0,0],"epoch":13,"generation":6,"revision":9007199254740993,"fixed_tick":9007199254740995,"installed":[[[-1,0,0],9007199254740996],[[0,0,0],9007199254740997]]}"#;
    let cut = read_cut(&json!(raw)).unwrap();
    assert_eq!(cut.revision, (1 << 53) + 1);
    assert_eq!(cut.fixed_tick, (1 << 53) + 3);
    assert_eq!(cut.installed[0].1 + 1, cut.installed[1].1);
    assert_eq!(serde_json::to_string(&cut).unwrap(), raw);
    assert!(read_cut(&json!(format!("{raw}{}", " ".repeat(4096)))).is_err());
    assert!(read_cut(&json!({"receipt":raw})).is_err());
}
