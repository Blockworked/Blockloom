//! Only rest data enters the project. The picker uses string keys for every option.
use super::{DeformableSurface, Spec, Value, json};
use crate::palette::layer_label;
use blockloom_core::physics::layer_bit;

pub(super) fn schema(targets: &[(String, String)], layer_names: &[String]) -> Spec {
    let counts: Vec<_> = (6..=14).map(|n| n.to_string()).collect();
    let mask: Vec<_> = (1..=32).map(|i| {
        json!({"name":i.to_string(),"type":"bool","ui":{"label":layer_label(layer_names, i)}})
    }).collect();
    let fields = vec![
        json!({"name":"target","type":"actor","ui":{"label":"Pin to"},
            "options":targets.iter().map(|(id,_)| id).collect::<Vec<_>>(),
            "labels":targets.iter().map(|(_,label)| label).collect::<Vec<_>>() }),
        json!({"name":"size","type":"struct","ui":{"label":"Sheet"},"fields":[
            {"name":"0","type":"number","ui":{"label":"Width","unit":"m"}},
            {"name":"1","type":"number","ui":{"label":"Height","unit":"m"}}]}),
        json!({"name":"grid","type":"struct","ui":{"label":"Grid"},"fields":[
            {"name":"0","type":"choice","options":counts,"ui":{"label":"Columns"}},
            {"name":"1","type":"choice","options":counts,"ui":{"label":"Rows"}}]}),
        json!({"name":"color","type":"color","ui":{"label":"Canvas color"}}),
        json!({"name":"checker","type":"bool","ui":{"label":"Checkered"}}),
        json!({"name":"density","type":"number","ui":{"label":"Density","unit":"kg/m²"}}),
        json!({"name":"damping","type":"number","ui":{"label":"Damping","unit":"/s"}}),
        json!({"name":"wind","type":"struct","ui":{"label":"Wind in world space"},"fields":[
            {"name":"0","type":"number","ui":{"label":"X","unit":"m/s²"}},
            {"name":"1","type":"number","ui":{"label":"Y","unit":"m/s²"}},
            {"name":"2","type":"number","ui":{"label":"Z","unit":"m/s²"}}]}),
        json!({"name":"margin","type":"number","ui":{"label":"Margin","unit":"m"}}),
        json!({"name":"layer","type":"choice","ui":{"label":"Layer"},
            "options":(0..32).map(|i| i.to_string()).collect::<Vec<_>>(),
            "labels":(1..=32).map(|i| layer_label(layer_names,i)).collect::<Vec<_>>() }),
        json!({"name":"mask","type":"struct","ui":{"label":"Collide with","advanced":true},
            "fields":mask}),
    ];
    Spec {
        key: "surface".into(),
        multi: false,
        fields,
        axes: vec!["/size".into(), "/grid".into(), "/wind".into()],
        points: vec![],
    }
}

pub(super) fn record(surface: &DeformableSurface) -> Value {
    let mut data = json!({"surface":surface});
    let s = &mut data["surface"];
    s["layer"] = surface.layer.to_string().into();
    s["grid"] = json!(surface.grid.map(|n| n.to_string()));
    s["mask"] = Value::Object(
        (1..=32)
            .map(|i| (i.to_string(), Value::Bool(surface.mask & layer_bit(i) != 0)))
            .collect(),
    );
    data
}

pub(super) fn read(spec: &Spec, value: &Value) -> Result<DeformableSurface, String> {
    let mut data = spec.record(&json!({}), value.clone());
    let s = &mut data["surface"];
    let index = |v: &Value| {
        v.as_str()
            .and_then(|key| key.parse::<u32>().ok())
            .ok_or("Invalid choice: pick a grid size and layer from the list")
    };
    s["layer"] = index(&s["layer"])?.into();
    s["grid"] = json!([index(&s["grid"][0])?, index(&s["grid"][1])?]);
    let mut mask = 0;
    for i in 1..=32 {
        if s["mask"][i.to_string()]
            .as_bool()
            .ok_or("Invalid contact mask: review the selected layers")?
        {
            mask |= layer_bit(i);
        }
    }
    s["mask"] = mask.into();
    serde_json::from_value(s.take())
        .map_err(|_| "Invalid curtain settings: check the numbers in the draft".into())
}
