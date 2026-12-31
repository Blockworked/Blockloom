//! Check the actual package with the same target decision used by Build.
use blockloom_plugin_api::manifest::{PluginManifest, TargetSupport, WEB_TARGET};
use std::{fs, path::PathBuf};

fn main() {
    let folder = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("Give the sealed package folder"),
    );
    let data = fs::read_to_string(folder.join("plugin.json")).unwrap();
    let package = PluginManifest::from_json(&data).unwrap();
    package.validate().unwrap();
    assert_eq!(package.id, "com.blockworked.fourspace");
    assert_eq!(package.runtime.native.len(), 1);
    let (host, native) = package.runtime.native.first_key_value().unwrap();
    assert!(folder.join(&native.library).is_file());
    assert_eq!(package.support_for(host), TargetSupport::Native);
    println!("Native on {host}");
    for target in [
        WEB_TARGET,
        "aarch64-linux-android",
        "x86_64-pc-windows-msvc",
        "aarch64-apple-darwin",
        "x86_64-unknown-linux-gnu",
    ] {
        if target != host {
            let TargetSupport::Unsupported { reason } = package.support_for(target) else {
                panic!("Unexpected fallback for {target}");
            };
            println!("{reason}");
        }
    }
}
