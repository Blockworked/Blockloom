//! Minimal standalone relay for private multiplayer rooms.
fn main() -> std::process::ExitCode {
    if let Err(error) = blockloom_net::relay::run(std::env::args().skip(1)) {
        eprintln!("blockloom-relay: {error}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
