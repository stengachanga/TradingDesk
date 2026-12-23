//! `desk-mcp` binary: stdio JSON-RPC 2.0 MCP v1 server for Desk Terminal.

use desk_mcp::run_stdio;
use desk_mcp::tools::McpContext;

#[tokio::main]
async fn main() {
    let ctx = McpContext::from_env();
    eprintln!(
        "desk-mcp ready (brokerEnv=sandbox, liveTrading={}, tokenConfigured={})",
        ctx.live_trading, ctx.token_configured
    );
    if let Err(err) = run_stdio(ctx).await {
        eprintln!("desk-mcp stdio error: {err}");
        std::process::exit(1);
    }
}
