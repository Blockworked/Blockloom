//! The MCP bridge end to end, over this platform's default transport.

#[path = "support/mcp_scenario.rs"]
mod scenario;

#[test]
fn mcp_bridge_routes_tools_and_enforces_access() {
    scenario::run(false);
}
