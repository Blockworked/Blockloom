fn main() {
    #[cfg(windows)]
    {
        let binary = env!("CARGO_PKG_NAME");
        let icon = if binary == "blockloom-hub" {
            "../../res/icons/icon.ico"
        } else {
            "../res/icons/icon.ico"
        };
        println!("cargo:rerun-if-changed={icon}");
        let icon = std::env::current_dir().unwrap().join(icon);
        let rc = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("app.rc");
        winres::WindowsResource::new()
            .set_icon(&icon.to_string_lossy())
            .write_resource_file(&rc)
            .expect("failed to write the Windows resources");
        // The Hub links the editor library. Keep each icon and version on its own executable.
        embed_resource::compile_for(&rc, [binary], embed_resource::NONE)
            .manifest_required()
            .expect("failed to embed the Blockloom icon");
    }
}
