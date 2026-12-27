//! Names the players that can draw to a VR headset, so the code says `headset`
//! and `openxr` instead of listing platforms.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(headset, openxr)");
    if std::env::var_os("CARGO_FEATURE_XR").is_none() {
        return;
    }
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let openxr = ["windows", "linux", "android"].contains(&os.as_str());
    if openxr {
        println!("cargo::rustc-cfg=openxr");
    }
    // A browser runs the headset itself.
    let web = std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|arch| arch == "wasm32");
    if openxr || web {
        println!("cargo::rustc-cfg=headset");
    }
}
