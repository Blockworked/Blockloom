fn main() {
    #[cfg(windows)]
    {
        let icon = if env!("CARGO_PKG_NAME") == "blockloom-hub" {
            "../../res/icons/icon.ico"
        } else {
            "../res/icons/icon.ico"
        };
        println!("cargo:rerun-if-changed={icon}");
        winres::WindowsResource::new()
            .set_icon(icon)
            .compile()
            .expect("failed to embed the Blockloom icon");
    }
}
