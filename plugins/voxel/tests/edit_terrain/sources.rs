//! Equal filenames and equal generators must still identify separate graphs.

use super::*;
use std::{
    fs,
    sync::{Arc, Mutex},
};

const A: &str = "assets/worlds/Meadow/hills.blockgen";
const B: &str = "assets/worlds/Beach/hills.blockgen";
const TWIN: &str = "assets/worlds/Twin/hills.blockgen";

fn hills(base: i32, top: &str) -> String {
    json!({"constants":{"base":base},
        "exports":{"hills":{"type":"noise2d","scale":30,"seed":"hills"}},
        "biomes":[{"name":"plains","terrain":{"type":"sum","inputs":[
            {"type":"multiply","inputs":[{"type":"import","name":"hills"},6]},
            {"type":"curve","points":[[-16,16],[16,-16]],"input":{"type":"base_height","name":"base"}}]},
            "materials":{"type":"solidity","solid":{"type":"queue","queue":[
                {"type":"depth","layers":[{"thickness":1,"material":top}]},"stone"]}}}]
    }).to_string()
}

#[test]
fn previews_identify_the_exact_saved_or_submitted_graph_without_a_second_read() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let files = [
        (A, hills(20, "grass")),
        (B, hills(12, "sand")),
        (TWIN, hills(20, "grass")),
    ];
    for (path, text) in &files {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let services = HostServices::new("0.0.1")
        .with_assets(root.to_path_buf())
        .for_plugin(ID);
    let editor = unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::from([Capability::ProjectStorage]),
            Box::new(move |name, input| {
                let value: Value = serde_json::from_slice(input).unwrap_or_default();
                seen.lock()
                    .unwrap()
                    .push((name.to_string(), value["path"].clone()));
                services(name, input)
            }),
        )
    }
    .unwrap();
    let world = json!({"preset":"graph","worldgen_file":B,"seed":7,"streamed":true,
        "size":[128,32,128],"min_cell":[-64,0,-64],"lighting":false});
    let request = |file: &str, text: &str| {
        json!({"file":file,"text":text,"token":1,
        "x0":-4,"x1":4,"z0":-4,"z1":4,"y0":8,"y1":16,"z":0,
        "$project":{"resources":[{"type_id":"world","payload":world}]}})
    };
    let preview = |file: &str, text: &str, view: &str| {
        let mut args = request(file, text);
        args["view"] = json!(view);
        let result = call(&editor, "worldgen.preview", args);
        let reads = std::mem::take(&mut *calls.lock().unwrap());
        if text.is_empty() {
            let chosen = if file.is_empty() { B } else { file };
            assert_eq!(reads, [("assets.read".into(), json!(chosen))]);
            assert_eq!(result["source"], json!({"kind":"file","file":chosen}));
        } else {
            assert!(reads.is_empty(), "{reads:?}");
            assert_eq!(result["source"], json!({"kind":"text"}));
        }
        assert_eq!(result["seed"], 7);
        assert_eq!(result["view"], view);
        result
    };
    let saved = preview(A, "", "map");
    let twin = preview(TWIN, "", "map");
    let beach = preview("", "", "map");
    let slice = preview(B, "", "slice");
    assert_eq!(beach["bounds"], "X -4 to 3, Z -4 to 3");
    assert_eq!(slice["bounds"], "X -4 to 3, Y 8 to 15, Z 0");
    let draft = hills(25, "grass");
    let taller = preview(A, &draft, "map");
    assert_eq!(taller, preview("assets/missing.blockgen", &draft, "map"));
    assert_eq!(beach, preview(B, "", "map"));
    assert_eq!(saved["generator"], twin["generator"]);
    assert_eq!(saved["picture"], twin["picture"]);
    assert_ne!(saved["source"], twin["source"]);
    for other in [&beach, &taller] {
        assert_ne!(saved["generator"], other["generator"]);
        assert_ne!(saved["heights"], other["heights"]);
    }
    assert!(
        editor
            .call_json("worldgen.preview", &request("assets/missing.blockgen", ""))
            .is_err()
    );
    assert_eq!(std::mem::take(&mut *calls.lock().unwrap()).len(), 1);
    for (file, expected) in [("", B), (A, A), (TWIN, TWIN)] {
        let text = format!("\n{}  \n", fs::read_to_string(root.join(expected)).unwrap());
        fs::write(root.join(expected), &text).unwrap();
        let answer = call(&editor, "worldgen.outline", request(file, ""));
        assert_eq!(answer["source"], json!({"kind":"file", "file":expected}));
        assert_eq!(answer["source_text"], text);
        assert_eq!(
            std::mem::take(&mut *calls.lock().unwrap()),
            [("assets.read".into(), json!(expected))]
        );
        fs::write(root.join(expected), text.trim()).unwrap();
    }
    let pasted = call(&editor, "worldgen.outline", request(A, &draft));
    assert_eq!(pasted["source"], json!({"kind":"text"}));
    assert!(pasted.get("source_text").is_none());
    assert_eq!(pasted["generator"], taller["generator"]);
    for (view, start, end) in [
        ("map", "x0", "x1"),
        ("map", "z0", "z1"),
        ("slice", "y0", "y1"),
    ] {
        let mut reversed = request(A, &draft);
        reversed["view"] = json!(view);
        reversed[start] = json!(i32::MAX);
        reversed[end] = json!(i32::MIN);
        let error = editor.call_json("worldgen.preview", &reversed).unwrap_err();
        assert_eq!(error, "worldgen.preview: BadArgument", "{view} {end}");
    }
    assert!(calls.lock().unwrap().is_empty());
    let moved = root.join("assets/moved.blockgen");
    fs::rename(root.join(A), &moved).unwrap();
    assert!(
        editor
            .call_json("worldgen.preview", &request(A, ""))
            .is_err()
    );
    assert_eq!(
        std::mem::take(&mut *calls.lock().unwrap()),
        [("assets.read".into(), json!(A))]
    );
    assert_eq!(taller, preview(A, &draft, "map"));
    fs::rename(moved, root.join(A)).unwrap();
    for (path, text) in files {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), text);
    }

    let player = module(root);
    start(&player, world);
    for i in 0..64 {
        let x = (i % 8) as i32 - 4;
        let z = (i / 8) as i32 - 4;
        let top = call(&player, "height", json!({"x":x,"z":z}))["height"].clone();
        let block =
            |y: Value, z: i32| call(&player, "get", json!({"x":x,"y":y,"z":z}))["material"].clone();
        assert_eq!(top, beach["heights"][i]);
        assert_eq!(block(top, z), beach["blocks"][i]);
        assert_eq!(block(json!(11 - z), 0), slice["blocks"][i]);
    }
}
