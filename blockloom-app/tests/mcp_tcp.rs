//! The MCP bridge end to end over the token-guarded loopback transport
//! Windows uses. Its own test binary, since the choice is process-wide.

#[path = "support/mcp_scenario.rs"]
mod scenario;

#[test]
fn mcp_bridge_over_loopback_tcp() {
    scenario::run(true);
}
