// Winsle Local MCP Server: lightweight HTTP JSON-RPC 2.0 endpoint on
// 127.0.0.1:47821 exposing tasks, screen time, file search, focus & Dictator
// status to local AI agents (Antigravity, Claude Code, etc.).

use serde_json::{json, Value};
use tauri::AppHandle;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const MCP_ADDR: &str = "127.0.0.1:47821";

pub fn spawn(app: AppHandle) {
    if !crate::settings::load().mcp_enabled {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let Ok(listener) = TcpListener::bind(MCP_ADDR).await else {
            crate::log::line(format!("mcp: failed to bind {MCP_ADDR}"));
            return;
        };
        crate::log::line(format!("mcp: listening on http://{MCP_ADDR}/mcp"));
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            let app = app.clone();
            tokio::spawn(async move {
                let _ = handle_conn(stream, app).await;
            });
        }
    });
}

async fn handle_conn(mut stream: TcpStream, app: AppHandle) -> std::io::Result<()> {
    let mut buf = vec![0u8; 65536];
    let n = stream.read(&mut buf).await?;
    if n == 0 {
        return Ok(());
    }
    let req = String::from_utf8_lossy(&buf[..n]);
    let mut lines = req.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    if method == "GET" && path == "/health" {
        let body = r#"{"ok":true,"server":"winsle-mcp"}"#;
        return write_http(&mut stream, "200 OK", body).await;
    }
    if method == "OPTIONS" {
        return write_http(&mut stream, "204 No Content", "").await;
    }
    if method != "POST" {
        return write_http(&mut stream, "405 Method Not Allowed", r#"{"error":"use POST /mcp"}"#).await;
    }

    let body_raw = req.split("\r\n\r\n").nth(1).unwrap_or("").trim();
    let Ok(rpc) = serde_json::from_str::<Value>(body_raw) else {
        return write_http(&mut stream, "400 Bad Request", r#"{"error":"invalid json"}"#).await;
    };
    let resp = handle_rpc(&rpc, Some(&app));
    let out = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into());
    write_http(&mut stream, "200 OK", &out).await
}

async fn write_http(stream: &mut TcpStream, status: &str, body: &str) -> std::io::Result<()> {
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: content-type\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(hdr.as_bytes()).await
}

fn tool_defs() -> Value {
    json!([
        {
            "name": "winsle_tasks_list",
            "description": "List tasks from Winsle's inbox.md",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "winsle_tasks_add",
            "description": "Add a Markdown task to Winsle's inbox.md",
            "inputSchema": {
                "type": "object",
                "properties": { "text": { "type": "string" } },
                "required": ["text"]
            }
        },
        {
            "name": "winsle_usage_today",
            "description": "Get today's per-app screen time in seconds",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "winsle_files_search",
            "description": "Search local files in Desktop, Documents, and Downloads",
            "inputSchema": {
                "type": "object",
                "properties": { "query": { "type": "string" }, "limit": { "type": "integer" } },
                "required": ["query"]
            }
        },
        {
            "name": "winsle_dictator_status",
            "description": "Get status and recent transcriptions from linked Dictator app",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "winsle_focus_start",
            "description": "Start a Winsle focus timer (default 25 minutes)",
            "inputSchema": {
                "type": "object",
                "properties": { "minutes": { "type": "integer" } }
            }
        }
    ])
}

pub fn handle_rpc(rpc: &Value, app: Option<&AppHandle>) -> Value {
    let id = rpc.get("id").cloned().unwrap_or(Value::Null);
    let method = rpc["method"].as_str().unwrap_or("");
    match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "winsle", "version": env!("CARGO_PKG_VERSION") }
            }
        }),
        "notifications/initialized" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "tools": tool_defs() }
        }),
        "tools/call" => {
            let name = rpc["params"]["name"].as_str().unwrap_or("");
            let args = &rpc["params"]["arguments"];
            let res = call_tool(name, args, app);
            match res {
                Ok(val) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": serde_json::to_string_pretty(&val).unwrap_or_default() }]
                    }
                }),
                Err(err) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "isError": true,
                        "content": [{ "type": "text", "text": err }]
                    }
                }),
            }
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("method not found: {method}") }
        }),
    }
}

fn call_tool(name: &str, args: &Value, app: Option<&AppHandle>) -> Result<Value, String> {
    match name {
        "winsle_tasks_list" => {
            let a = app.ok_or("app handle unavailable")?;
            Ok(json!(crate::live::capture::capture_list(a.clone())?))
        }
        "winsle_tasks_add" => {
            let text = args["text"].as_str().unwrap_or("").trim().to_string();
            if text.is_empty() {
                return Err("text required".into());
            }
            let a = app.ok_or("app handle unavailable")?;
            let line = crate::live::capture::capture_save(a.clone(), text)?;
            Ok(json!({ "saved": line }))
        }
        "winsle_usage_today" => Ok(json!(crate::live::usage::usage_today())),
        "winsle_files_search" => {
            let q = args["query"].as_str().unwrap_or("").to_string();
            let lim = args["limit"].as_u64().unwrap_or(15) as usize;
            Ok(json!(crate::live::tools::search_files_sync(&q, lim)))
        }
        "winsle_dictator_status" => Ok(json!(crate::live::dictator::dictator_status())),
        "winsle_focus_start" => {
            let mins = args["minutes"].as_u64().unwrap_or(25).clamp(1, 180);
            if let Some(a) = app {
                crate::live::emit(a, "mcp-focus-start", mins);
            }
            Ok(json!({ "startedMinutes": mins }))
        }
        _ => Err(format!("unknown tool: {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpc_initialize_and_list() {
        let init = handle_rpc(&json!({"jsonrpc":"2.0","id":1,"method":"initialize"}), None);
        assert_eq!(init["result"]["serverInfo"]["name"], "winsle");
        let list = handle_rpc(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}), None);
        let tools = list["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "winsle_tasks_list"));
        assert!(tools.iter().any(|t| t["name"] == "winsle_files_search"));
    }
}
