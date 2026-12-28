//! A fresh player handles an editor query or check without starting Bevy or opening saves.

use blockloom_plugin_api::{
    abi::LOG_WARN,
    loadout::{CodeRuntime, LinkedModule},
    manifest::Capability,
};
use blockloom_plugin_host::{module::CodeModule, services::HostServices};
use serde_json::{Value, json};
use std::io::Read;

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
    let services = HostServices::new(env!("CARGO_PKG_VERSION")).with_assets(root.into());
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
