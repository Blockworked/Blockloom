//! A fresh player handles an editor query or check without starting Bevy or opening saves.

use base64::Engine as _;
use blockloom_core::project::REFERENCES_DIR;
use blockloom_plugin_api::{
    abi::LOG_WARN,
    loadout::{CodeRuntime, LinkedModule},
    manifest::Capability,
};
use blockloom_plugin_host::{
    module::CodeModule,
    services::{HostServices, ServiceProvider},
};
use serde_json::{Value, json};
use std::{io::Read, path::PathBuf, sync::Arc};

const MAX_PRIVATE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PICTURE_EDGE: u32 = 4096;

/// `references.read {path, as}`, for an editor's own question only: a file
/// under `references/` as `text`, or a picture there as `pixels`. No game
/// host has this service, so nothing a player runs can ask for one.
struct References(PathBuf);

impl References {
    fn read(&self, input: &Value) -> Result<Value, String> {
        let path = input["path"].as_str().ok_or("path names a file")?;
        let plain = std::path::Path::new(path)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
        if !plain || !std::path::Path::new(path).starts_with(REFERENCES_DIR) {
            return Err(format!(
                "keep it under {REFERENCES_DIR} in the project folder, so no exported game carries it"
            ));
        }
        let root = self.0.canonicalize().map_err(|e| e.to_string())?;
        let file = root
            .join(path)
            .canonicalize()
            .map_err(|_| "there is no such file".to_string())?;
        if !file.starts_with(root.join(REFERENCES_DIR)) || !file.is_file() {
            return Err("that is not a file in this project".into());
        }
        if file.metadata().map_err(|e| e.to_string())?.len() > MAX_PRIVATE_BYTES {
            return Err("it is over 64 MiB".into());
        }
        let data = std::fs::read(&file).map_err(|e| e.to_string())?;
        if input["as"] != "pixels" {
            let text = String::from_utf8(data).map_err(|_| "it is not text")?;
            return Ok(json!({"text": text}));
        }
        let mut reader = image::ImageReader::new(std::io::Cursor::new(&data))
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_PICTURE_EDGE);
        limits.max_image_height = Some(MAX_PICTURE_EDGE);
        reader.limits(limits);
        let picture = reader
            .decode()
            .map_err(|e| {
                format!(
                    "it can't be read as a picture of up to {MAX_PICTURE_EDGE} pixels a side ({e})"
                )
            })?
            .into_rgba8();
        Ok(json!({"width": picture.width(), "height": picture.height(),
            "rgba": base64::engine::general_purpose::STANDARD.encode(picture.as_raw())}))
    }
}

impl ServiceProvider for References {
    fn call(&self, _: &str, service: &str, input: &Value) -> Option<Result<Value, String>> {
        (service == "references.read").then(|| self.read(input))
    }
}

fn check(mut request: Value) -> Result<Value, String> {
    let plugin = request["plugin"]
        .as_str()
        .ok_or("Missing plugin")?
        .to_owned();
    let hash = request["hash"]
        .as_str()
        .ok_or("Missing package identity")?
        .to_owned();
    let root = request["root"].as_str().ok_or("Missing project folder")?;
    let mut services = HostServices::new(env!("CARGO_PKG_VERSION")).with_assets(root.into());
    if request.get("query").is_some() && request["assets"] == true {
        services = services.with_provider(Arc::new(References(root.into())));
    }
    let mut module = CodeModule::load_with(
        &CodeRuntime::Linked(LinkedModule {
            plugin: plugin.clone(),
            hash,
            capabilities: if request["assets"] == true {
                [Capability::ProjectStorage].into()
            } else {
                Default::default()
            },
        }),
        &plugin,
        &services,
    )?;
    let project = request["project"].take();
    let (op, args, is_query) = if let Some(query) = request.get_mut("query") {
        let mut args = query
            .get_mut("args")
            .filter(|a| a.is_object())
            .map(Value::take)
            .ok_or("Invalid editor arguments: provide a JSON object")?;
        let op = query["op"]
            .as_str()
            .filter(|op| !op.is_empty())
            .ok_or("Missing editor operation: update Blockloom")?;
        args["$project"] = project;
        (op, args, true)
    } else {
        ("editor.check", project, false)
    };
    let reply = module.call_json(op, &args);
    let logs: Vec<_> = module
        .take_logs()
        .into_iter()
        .filter_map(|(level, msg)| (level <= LOG_WARN).then_some(msg))
        .collect();
    let reply = reply.map_err(|reason| {
        if logs.is_empty() {
            reason
        } else {
            logs.join("\n")
        }
    })?;
    if is_query {
        return Ok(json!({"valid":true, "plugin":plugin, "op":op, "result":reply}));
    }
    if reply["valid"] != true {
        return Err(reply["error"]
            .as_str()
            .unwrap_or("Invalid check result: update the adapter and rebuild the project runtime")
            .to_owned());
    }
    Ok(json!({"valid":true ,"plugin":plugin}))
}

pub fn run() {
    crate::api::link_engine_modules();
    let answer = serde_json::from_reader(std::io::stdin().lock().take(32 * 1024 * 1024))
        .map_err(|e| format!("Invalid check request ({e}): check project data and limits"))
        .and_then(check)
        .unwrap_or_else(|e| json!({"error":e}));
    println!("{answer}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_are_read_from_their_own_folder_alone() {
        let dir = std::env::temp_dir().join(format!("blockloom-references-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("references/drawn")).unwrap();
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("assets/secret.txt"), "game").unwrap();
        std::fs::write(dir.join("references/note.blockref"), "land").unwrap();
        let picture =
            image::RgbaImage::from_fn(3, 2, |x, y| image::Rgba([x as u8, y as u8, 9, 255]));
        picture.save(dir.join("references/drawn/map.png")).unwrap();
        let references = References(dir.clone());
        let read = |path: &str, how: &str| references.read(&json!({"path": path, "as": how}));

        assert_eq!(
            read("references/note.blockref", "text").unwrap()["text"],
            "land"
        );
        let got = read("references/drawn/map.png", "pixels").unwrap();
        assert_eq!((&got["width"], &got["height"]), (&json!(3), &json!(2)));
        let rgba = base64::engine::general_purpose::STANDARD
            .decode(got["rgba"].as_str().unwrap())
            .unwrap();
        assert_eq!(rgba, *picture.as_raw());

        for path in [
            "assets/secret.txt",
            "references/../assets/secret.txt",
            "referencesx/note.blockref",
            "references",
            "references/none.png",
            "/etc/hostname",
            "",
        ] {
            assert!(read(path, "text").is_err(), "{path}");
        }
        assert!(read("references/note.blockref", "pixels").is_err());
        assert!(read("references/drawn/map.png", "text").is_err());
        #[cfg(unix)]
        {
            let link = dir.join("references/link.txt");
            std::os::unix::fs::symlink(dir.join("assets/secret.txt"), link).unwrap();
            assert!(read("references/link.txt", "text").is_err());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn adapter_check_only_reads_linked_project_assets() {
        let id = "com.blockworked.voxel";
        crate::api::link_plugin(id, blockloom_voxel::blockloom_plugin_entry_v1);
        let mut request = json!({
            "plugin":id,"hash":"test","assets":true,
            "root":concat!(env!("CARGO_MANIFEST_DIR"),"/../plugins/voxel/samples/signed-dock"),
            "project":{"resources":[{"type_id":"world","payload":{
                "preset":"empty","size":[16,16,16],"block_set":"assets/blocks/dock.blockset",
                "persistent":true,"edits":["set 2 1 2 corner[facing=north]"]
            }}]}
        });
        assert_eq!(
            check(request.clone()).unwrap(),
            json!({"valid":true ,"plugin":id})
        );
        let mut preview = request.clone();
        let text =
            json!({"biomes":[{"name":"dock", "terrain":1, "materials":"corner[facing=north]"}]})
                .to_string();
        preview["query"] = json!({"op":"worldgen.preview","args":{
            "$project":{"resources":[]},"view":"slice","x0":0,"x1":2,"y0":0,"y1":2,"z":0,"text":text}});
        let answer = check(preview.clone()).unwrap();
        assert_eq!(answer["op"], "worldgen.preview");
        assert_eq!(answer["plugin"], id);
        assert_eq!(answer["result"]["blocks"], json!([42, 42, 42, 42]));
        preview["assets"] = json!(false);
        assert!(
            check(preview.clone())
                .unwrap_err()
                .contains("dock.blockset")
        );
        for bad in [
            json!(false),
            json!({}),
            json!({"op":"map","args":"invalid"}),
        ] {
            preview["query"] = bad;
            assert!(check(preview.clone()).unwrap_err().contains("arguments"));
        }
        request["project"]["resources"][0]["payload"]["edits"][0] = json!("set 2 1 2 missing");
        assert!(check(request.clone()).unwrap_err().contains("missing"));
        request["assets"] = json!(false);
        assert!(
            check(request.clone())
                .unwrap_err()
                .contains("dock.blockset")
        );
        request["plugin"] = json!("missing.module");
        assert!(check(request).unwrap_err().contains("project runtime"));
    }
}
