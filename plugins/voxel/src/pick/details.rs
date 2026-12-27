//! Flat script records for the JSON pick and receipt blocks.

use super::{Value, json};

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

// Block numbers cannot represent every u64 identifier exactly.
fn id(value: &Value) -> String {
    value.as_u64().map(|n| n.to_string()).unwrap_or_default()
}

pub(crate) fn pick(value: &Value) -> Value {
    let decoded;
    let v = if let Some(s) = value.as_str() {
        decoded = if s.len() <= 16_384 {
            blockloom_plugin_sdk::serde_json::from_str::<Value>(s).unwrap_or_default()
        } else {
            Value::Null
        };
        &decoded
    } else {
        value
    };
    let status = match text(&v["status"]) {
        "hit" if v["hit"] != true || crate::parse_cell_array(&v["cell"]).is_err() => "invalid",
        s @ ("hit" | "empty" | "unloaded" | "not_ready" | "missing" | "occluded") => s,
        _ => "invalid",
    };
    let coord = |key: &str, i: usize| {
        v[key][i]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .unwrap_or_default()
    };
    json!({
        "status":status,"hit":status=="hit" && v["hit"]==true,
        "block":text(&v["block"]),"kind":text(&v["kind"]),"shape":text(&v["shape"]),
        "space":text(&v["space"]),"assembly":id(&v["assembly"]),
        "x":coord("cell",0),"y":coord("cell",1),"z":coord("cell",2),
        "placement":status=="hit" && crate::parse_cell_array(&v["placement_cell"]).is_ok(),
        "place_x":coord("placement_cell",0),"place_y":coord("placement_cell",1),"place_z":coord("placement_cell",2),
        "distance":v["distance"].as_f64().unwrap_or(-1.),
        "fixed":v["collision_ready"]==true,"display":text(&v["display"]["status"]),
        "revision":id(&v["version"]["revision"]),
    })
}

pub(crate) fn edit(v: &Value) -> Value {
    json!({
        "status":v["status"].as_str().unwrap_or("none"),"reason":text(&v["reason"]).chars().take(1024).collect::<String>(),
        "changed":v["changed"].as_u64().unwrap_or(0),
        "revision":id(&v["revision"]),"edit":id(&v["edit"]),"undo":id(&v["undo"]),"redo":id(&v["redo"]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_ids_round_trip_as_text_and_an_invalid_pick_cannot_look_ready() {
        let hit = json!({"status":"hit","hit":true,"cell":[-1,1,-33],"assembly":u64::MAX,"version":{"revision":u64::MAX}});
        let v = pick(&json!(hit.to_string()));
        assert_eq!(v["revision"], u64::MAX.to_string());
        assert_eq!(v["assembly"], v["revision"]);
        assert_eq!(v["x"], -1);
        assert_eq!(v["placement"], false);
        assert_eq!(edit(&json!({"undo":u64::MAX}))["undo"], v["revision"]);
        for bad in [
            json!("{bad"),
            json!(" ".repeat(16385)),
            json!({"status":"hit","hit":true}),
        ] {
            assert_eq!(pick(&bad)["status"], "invalid");
            assert_eq!(pick(&bad)["hit"], false);
        }
    }
}
