//! The editor draws a sheet from existing commands. Only the plugin resolves poses.
use crate::space::{LIMIT, Leaf, Shape, Space};
use glam::DVec4;
use serde_json::{Value, json};

fn control(label: &str, command: &str, args: Value) -> Value {
    json!({"label":label,"command":command,"args":args})
}

pub fn sheet(space: &Space, leaves: &[Leaf<'_>], rows: &[Value]) -> Value {
    let mut min = space.slice.min(-100.);
    let mut max = space.slice.max(100.);
    let mut entries = vec![];
    let mut visible = 0;
    let view = json!({"slice":space.slice,"hints":space.hints});
    let mut defaults = json!({"view":view});
    let mut actions = vec![
        control("W 0", "view", json!({"slice":0.,"hints":space.hints})),
        control(
            if space.hints {
                "Hide projections"
            } else {
                "Show projections"
            },
            "view",
            json!({"slice":space.slice,"hints":!space.hints}),
        ),
    ];
    let mut detail =
        "Add a box or ball. Blue wireframes show hidden objects and cannot be picked.".to_owned();
    for (l, row) in leaves.iter().zip(rows) {
        let node = l.node;
        let id = &node.id;
        let p = l.solid.pose.at;
        let r = l.solid.support(DVec4::W);
        min = min.min((p.w - r - 5.).floor());
        max = max.max((p.w + r + 5.).ceil());
        let visibility = if row["visible"] == true {
            visible += 1;
            "in slice"
        } else {
            "hidden"
        };
        let label = format!("{id}  W {:+.1}  {visibility}", p.w);
        let chosen = &space.selected == id;
        entries
            .push(json!({"label":label,"active":chosen,"command":"select","args":{"object":id}}));
        if !chosen {
            continue;
        }
        let local = node.local.at;
        let parent = &node.parent;
        let role = node.role;
        let half = match node.shape {
            Shape::Ball { radius } => DVec4::splat(radius),
            Shape::Box { half } => half,
        };
        detail = format!(
            "{id}   {role:?}, {visibility}\nWorld XYZW   {:.2}   {:.2}   {:.2}   {:.2} cm\nW range   {:.2} to {:.2} cm",
            p.x,
            p.y,
            p.z,
            p.w,
            p.w - r,
            p.w + r
        );
        if !parent.is_empty() {
            detail.push_str(&format!("\nChild of {parent}, moves with {}", l.root.id));
        }
        for op in ["focus", "select", "turn", "remove"] {
            defaults[op] = json!({"object":id});
        }
        defaults["duplicate"] =
            json!({"object":id,"copy":format!("{id}Copy"),"w":(2.*half.w+10.).ceil()});
        defaults["place"] = json!({"object":id,"x":local.x,"y":local.y,"z":local.z,"w":local.w});
        defaults["parent"] = json!({"object":id,"parent":parent});
        defaults["size"] = json!({"object":id,"hx":half.x,"hy":half.y,"hz":half.z,"hw":half.w});
        defaults["paint"] = json!({"object":id,"color":node.color});
        actions.insert(
            0,
            control("Reveal selection", "focus", json!({"object":id})),
        );
    }
    let hide = if leaves.is_empty() {
        json!([
            "place",
            "turn",
            "select",
            "focus",
            "size",
            "parent",
            "duplicate",
            "remove",
            "paint"
        ])
    } else {
        json!([])
    };
    json!({
        "title":format!("Slice W  {:+.2} cm     {visible} of {} visible",space.slice,leaves.len()),
        "detail":detail,"actions":actions,"initial":if leaves.is_empty() {"box4"} else {"place"},
        "defaults":defaults,"rows":entries,"hide":hide,
        "slider":{"label":"Slice W in centimetres","min":min.max(-LIMIT),"max":max.min(LIMIT),
            "value":space.slice,"command":"view","field":"slice","args":view}
    })
}
