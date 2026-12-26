//! A fresh player checks an adapter's project data without starting Bevy or opening saves.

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
    let reply = module.call_json("editor.check", &request["project"].take());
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
