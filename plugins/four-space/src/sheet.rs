//! The editor draws a sheet from existing commands. Only the plugin resolves poses.
use crate::{
    space::{LIMIT, Leaf, Pose, Shape, Space},
    view::Pick,
};
use glam::DVec4;
use serde_json::{Value, json};

fn control(label: &str, command: &str, args: Value) -> Value {
    json!({"label":label,"command":command,"args":args})
}

fn axes(subject: &str, pose: Pose) -> String {
    let mut note = format!("{subject} axes in world XYZW");
    for (id, v) in ["X", "Y", "Z", "W"]
        .into_iter()
        .zip(pose.basis.to_cols_array_2d())
    {
        let [x, y, z, w] = v.map(|x| if x.abs() < 0.0005 { 0. } else { x });
        note.push_str(&format!(
            "\n{id}    {x:+.3}    {y:+.3}    {z:+.3}    {w:+.3}"
        ));
    }
    note
}

fn available(space: &Space, stem: &str) -> String {
    // IDs are ASCII with a 64 character limit. At most 128 are taken.
    let stem = &stem[..stem.len().min(61)];
    for n in 1..=space.nodes.len() + 1 {
        let suffix = if n == 1 { String::new() } else { n.to_string() };
        let id = format!("{stem}{suffix}");
        if space.nodes.iter().all(|node| node.id != id) {
            return id;
        }
    }
    unreachable!()
}

pub fn sheet(space: &Space, leaves: &[Leaf<'_>], rows: &[Value], pick: Option<&Pick>) -> Value {
    let mut min = space.slice.min(-100.);
    let mut max = space.slice.max(100.);
    let mut entries = vec![];
    let mut visible = 0;
    let view = json!({"slice":space.slice,"hints":space.hints});
    let mut defaults = json!({
        "view":view,
        "box4":{"id":available(space, "Box")},
        "ball":{"id":available(space, "Ball")},
    });
    let mut details = json!({"tilt":axes("Slice", space.frame)});
    let mut actions = vec![
        control("Reset to W 0", "align", json!({})),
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
    let mut hide = vec![];
    let mut detail =
        "Add a box or ball. Blue wireframes show hidden objects and cannot be picked.".to_owned();
    for (l, row) in leaves.iter().zip(rows) {
        let node = l.node;
        let id = &node.id;
        let p = l.solid.pose.at;
        let r = l.solid.support(DVec4::W);
        let offset = &row["offsetRange"];
        min = min.min((offset[0].as_f64().unwrap() - 5.).floor());
        max = max.max((offset[1].as_f64().unwrap() + 5.).ceil());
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
        match node.shape {
            Shape::Box { half } => {
                defaults["size"] =
                    json!({"object":id,"hx":half.x,"hy":half.y,"hz":half.z,"hw":half.w});
                hide.push("radius");
            }
            Shape::Ball { radius } => {
                defaults["radius"] = json!({"object":id,"radius":radius});
                hide.push("size");
            }
        }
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
        if let Some(hit) = pick {
            let [x, y, z, w] = hit.point.to_array();
            detail.push_str(&format!(
                "\nHit XYZW   {x:.2}   {y:.2}   {z:.2}   {w:.2} cm"
            ));
        }
        for op in ["focus", "select", "turn", "remove"] {
            defaults[op] = json!({"object":id});
        }
        details["turn"] = json!(axes(id, l.solid.pose));
        // The duplicate offset is in the parent's frame, even after a turn.
        let w = crate::space::Solid {
            pose: node.local,
            shape: node.shape,
        }
        .support(DVec4::W);
        defaults["duplicate"] = json!({
            "object":id,"copy":available(space, &format!("{id}Copy")),"w":(2.*w+10.).ceil()
        });
        defaults["place"] = json!({"object":id,"x":local.x,"y":local.y,"z":local.z,"w":local.w});
        defaults["parent"] = json!({"object":id,"parent":parent});
        defaults["assign"] = json!({"object":id,"role":role});
        defaults["paint"] = json!({"object":id,"color":node.color});
        defaults["tilt"] = json!({"pivot":id});
        defaults["material"] = json!({"object":id,"plane":node.surface.plane,
            "period":node.surface.period,"roughness":node.surface.roughness*100.,
            "image":space.textures.get(id).map_or("",String::as_str)});
        actions.insert(
            0,
            control("Reveal selection", "focus", json!({"object":id})),
        );
    }
    if leaves.is_empty() {
        hide.extend([
            "place",
            "turn",
            "select",
            "focus",
            "size",
            "radius",
            "assign",
            "parent",
            "duplicate",
            "remove",
            "paint",
            "material",
        ]);
    }
    let axis = if space.frame == Pose::IDENTITY {
        "Slice W"
    } else {
        "Slice offset"
    };
    json!({
        "title":format!("{axis}  {:+.2} cm     {visible} of {} visible",space.slice,leaves.len()),
        "detail":detail,"details":details,"actions":actions,"initial":if leaves.is_empty() {"box4"} else {"place"},
        "defaults":defaults,"rows":entries,"hide":hide,
        "slider":{"label":format!("{axis} in centimetres"),"min":min.max(-LIMIT),"max":max.min(LIMIT),
            "value":space.slice,"command":"view","field":"slice","args":view}
    })
}
