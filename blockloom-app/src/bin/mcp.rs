//! `blockloom-mcp`: the local stdio bridge AI clients launch to drive a
//! running Blockloom editor. It carries no model client, API key or account.
//! Configure your MCP client with this executable; the editor's AI dialog
//! enables the server and fills in the config for supported clients.

fn usage() -> &'static str {
    concat!(
        "blockloom-mcp - connect an MCP AI client to Blockloom\n\n",
        "Usage: blockloom-mcp\n\n",
        "Launch it from an MCP client as a stdio server; there are no arguments\n",
        "to pass. It discovers running Blockloom editors whose MCP server is\n",
        "enabled, lists them with the list_studios tool, and routes every tool\n",
        "call by studio_id. Keep the Blockloom editor open while using it.\n\n",
        "  --help      Show this help.\n",
        "  --version   Print the version.\n"
    )
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    for arg in &args {
        match arg.as_str() {
            "--help" | "-h" => {
                print!("{}", usage());
                return;
            }
            "--version" | "-V" => {
                println!("blockloom-mcp {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                eprint!("{}", usage());
                std::process::exit(2);
            }
        }
    }
    if let Err(error) = blockloom_app::mcp::bridge::run() {
        eprintln!("blockloom-mcp: {error}");
        std::process::exit(1);
    }
}
