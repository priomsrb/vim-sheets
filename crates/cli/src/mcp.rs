//! A small Model Context Protocol server: JSON-RPC, one message per line.

use qcalc_engine::{agent, Book};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// `named` is who to show in the console instead of the client's own name, and `home` the tab to
/// work in when none is given.
pub fn serve(mut book: Book, named: Option<&str>, home: Option<i64>) {
    let mut source = named.unwrap_or("agent").to_string();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Err(_) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Not valid JSON" } })),
            Ok(msg) => answer(&mut book, &mut source, named.is_some(), home, &msg),
        };
        if let Some(r) = reply {
            let mut out = std::io::stdout().lock();
            if writeln!(out, "{r}").and_then(|_| out.flush()).is_err() {
                return;
            }
        }
    }
}

fn answer(book: &mut Book, source: &mut String, keep_name: bool, home: Option<i64>, msg: &Value) -> Option<Value> {
    // Messages without an id are notifications and get no reply.
    let id = msg.get("id")?.clone();
    let p = &msg["params"];
    let result = match msg["method"].as_str().unwrap_or("") {
        "initialize" => {
            if let Some(n) = p["clientInfo"]["name"].as_str().filter(|_| !keep_name) {
                *source = n.chars().filter(|c| !c.is_control()).take(24).collect();
            }
            let asked = p["protocolVersion"].as_str().unwrap_or("");
            let version = VERSIONS.iter().find(|v| **v == asked).unwrap_or(&VERSIONS[0]);
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "quick-calc", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Quick Calc is the user's spreadsheet calculator. Changes appear live in the open app, are saved at once, and the user can undo them."
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": agent::tools() }),
        "tools/call" => {
            let (text, failed) = match agent::call(book, source, home, p["name"].as_str().unwrap_or(""), &p["arguments"], &mut |b, t, l| super::run(b, t, source, l)) {
                Ok(t) => (t, false),
                Err(e) => (e, true),
            };
            json!({ "content": [{ "type": "text", "text": text }], "isError": failed })
        }
        m => {
            return Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("Unknown method {m}") } }))
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}
