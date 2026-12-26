//! Standalone stdio JSON-RPC 2.0 MCP server binary (`photo-agent-mcp`) for local agentic
//! automation with Aagedal Photo Agent Rust.

#[path = "../mcp.rs"]
mod mcp;

use serde_json::Value;
use std::io::{self, BufRead, Write};

fn main() {
    let server = mcp::McpServer::new(mcp::mcp_config_dir());
    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line in stdin.lock().lines() {
        let Ok(raw) = line else { break };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                let _ = writeln!(stdout, "{err}");
                let _ = stdout.flush();
                continue;
            }
        };
        if let Some(resp) = server.handle_request(&req) {
            let _ = writeln!(stdout, "{resp}");
            let _ = stdout.flush();
        }
    }
}
