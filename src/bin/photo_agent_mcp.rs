//! Standalone stdio JSON-RPC 2.0 MCP server binary (`photo-agent-mcp`) for local agentic
//! automation with Aagedal Photo Agent Rust.

// Shared modules may call `tr!`; the helper never calls `l10n::init`, so it stays English.
#[allow(dead_code, unused_macros)]
#[macro_use]
#[path = "../l10n.rs"]
mod l10n;
#[allow(dead_code)]
#[path = "../locale_format.rs"]
mod locale_format;
#[path = "../mcp.rs"]
mod mcp;
// Team tools share the app's Teams library code and SwiftUI interop helpers.
#[allow(dead_code)]
#[path = "../app_paths.rs"]
mod app_paths;
#[path = "../mcp_teams.rs"]
mod mcp_teams;
// Planning and template tools share SwiftUI's mission store, Templates library and the
// automation authorization record.
#[allow(dead_code)]
#[path = "../mcp_authorization.rs"]
mod mcp_authorization;
#[path = "../mcp_planning.rs"]
mod mcp_planning;
#[path = "../mcp_templates.rs"]
mod mcp_templates;
#[allow(dead_code)]
#[path = "../mission_plans_file.rs"]
mod mission_plans_file;
#[allow(dead_code)]
#[path = "../swift_bookmark.rs"]
mod swift_bookmark;
#[allow(dead_code)]
#[path = "../pdf.rs"]
mod pdf;
#[allow(dead_code)]
#[path = "../swift_defaults.rs"]
mod swift_defaults;
#[allow(dead_code)]
#[path = "../swift_json.rs"]
mod swift_json;
#[allow(dead_code)]
#[path = "../reservation_lock.rs"]
mod reservation_lock;
#[allow(dead_code)]
#[path = "../swift_url.rs"]
mod swift_url;
#[allow(dead_code)]
#[path = "../team_storage.rs"]
mod team_storage;
#[allow(dead_code)]
#[path = "../team_emblem.rs"]
mod team_emblem;
#[allow(dead_code)]
#[path = "../teams.rs"]
mod teams;
// `list_delivery_receipts` reads SwiftUI's shared receipt library.
#[path = "../delivery_receipt.rs"]
mod delivery_receipt;
// The "saved by a newer version" error `delivery_receipt` returns.
#[path = "../newer_format.rs"]
mod newer_format;
#[allow(dead_code)]
#[path = "../swift_text.rs"]
mod swift_text;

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
