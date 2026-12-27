//! Standalone game host. No window, audio output or local input.

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn main() -> std::process::ExitCode {
    use blockloom_runtime::DedicatedServer;
    let mut args = std::env::args().skip(1).peekable();
    let result = if args.next_if(|arg| arg == "--relay").is_some() {
        blockloom_net::relay::run(args)
    } else {
        DedicatedServer::parse(args).and_then(|config| {
            let Some(server) = config else { return Ok(()) };
            // SAFETY: this standalone entry runs before any Bevy or input threads start.
            unsafe { std::env::set_var("BLOCKLOOM_DATA_DIR", &server.data) };
            server.run()
        })
    };
    if let Err(error) = result {
        eprintln!("blockloom-server: {error}");
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    }
}

#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn main() {
    eprintln!("Unsupported host platform: build the dedicated server for desktop");
}
