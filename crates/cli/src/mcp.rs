//! A small Model Context Protocol server: JSON-RPC, one message per line.

use qcalc_engine::book::{Edit, SetCell};
use qcalc_engine::{command, Book};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

fn tools() -> Value {
    let tab = json!({ "type": "string", "description": "Tab name. Defaults to the tab the user is on." });
    json!([
        {
            "name": "read_cells",
            "description": "Read a block of cells: what was typed, the full-precision value, unit, displayed text, color and any error.",
            "inputSchema": { "type": "object", "properties": {
                "range": { "type": "string", "description": "Such as A1:C10, B5 or A:C" }, "tab": tab
            }, "required": ["range"] },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "set_cells",
            "description": "Fill cells. Each input is what a person would type: text, a number, a calculation such as '5 USD to AUD' or 'B2*2', or a formula such as '=SUM(A1:A3)'. Start with ' to force plain text. Write dates as 2027-04-03. All cells are saved as one step that the user can undo. Returns the results.",
            "inputSchema": { "type": "object", "properties": {
                "cells": { "type": "object", "description": "Inputs by cell, such as {\"A1\": \"Hotel\", \"B1\": \"4 * 210 AUD\"}. An empty text clears the cell.", "additionalProperties": { "type": "string" } }, "tab": tab
            }, "required": ["cells"] }
        },
        {
            "name": "run_command",
            "description": format!("Run console commands, one per line, or calculate something without touching any cell. Stops at the first line that fails. Commands:\n{}", command::HELP),
            "inputSchema": { "type": "object", "properties": { "command": { "type": "string" }, "tab": tab }, "required": ["command"] }
        },
        {
            "name": "list_tabs",
            "description": "List the tabs, how much of each is used, and which one the app is showing.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true }
        }
    ])
}

fn call(book: &mut Book, source: &str, home: Option<i64>, name: &str, args: &Value) -> Result<String, String> {
    book.refresh()?;
    let tab = match args["tab"].as_str() {
        Some(n) => book.tab_named(n).ok_or_else(|| format!("There is no tab called {n}"))?.id,
        None => home.filter(|t| book.tab(*t).is_some()).unwrap_or_else(|| book.active_tab()),
    };
    let need = |k: &str| args[k].as_str().ok_or_else(|| format!("Missing \"{k}\""));
    match name {
        "read_cells" => {
            let (t, rect, _) = command::target(book, tab, need("range")?)?;
            Ok(book.cells_json(t, rect).to_string())
        }
        "set_cells" => {
            let map = args["cells"].as_object().ok_or("Missing \"cells\"")?;
            let mut edits = vec![];
            let mut at = vec![];
            for (k, v) in map {
                let (t, rect, _) = command::target(book, tab, k)?;
                if rect.count() != 1 {
                    return Err(format!("{k} is a range. Name one cell for each input"));
                }
                let input = match v {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    Value::Number(_) | Value::Bool(_) => v.to_string(),
                    _ => return Err(format!("The input for {k} must be text")),
                };
                edits.push(Edit::Set { tab: t, cells: vec![SetCell { row: rect.r0, col: rect.c0, input }] });
                at.push((k, t, rect));
            }
            let label = format!("set {} cell{}", at.len(), if at.len() == 1 { "" } else { "s" });
            book.edit_all(source, &label, edits)?;
            let results: Vec<Value> = at
                .iter()
                .map(|(k, t, r)| {
                    let v = book.value(*t, r.r0, r.c0);
                    let mut o = json!({ "cell": k, "display": v.display(book.date_format()) });
                    if let qcalc_engine::value::Value::Err(e) = v {
                        o["error"] = json!(e.msg);
                    }
                    o
                })
                .collect();
            let names: Vec<&str> = at.iter().take(6).map(|a| a.0.as_str()).collect();
            let more = if at.len() > 6 { " ..." } else { "" };
            let _ = book.log_console(source, &format!("set {}{more}", names.join(" ")), &format!("{} cells", at.len()), true);
            Ok(json!(results).to_string())
        }
        "run_command" => {
            let lines: Vec<&str> = need("command")?.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            let mut tab = tab;
            let mut out = vec![];
            for (i, l) in lines.iter().enumerate() {
                let r = super::run(book, tab, source, l);
                tab = r.tab.unwrap_or(tab);
                if !r.ok && lines.len() > 1 {
                    out.push(format!("Line {} failed: {l}\n{}\nThe lines after it were not run.", i + 1, r.output));
                    return Err(out.join("\n"));
                }
                if !r.ok {
                    return Err(r.output);
                }
                out.push(r.output);
            }
            Ok(out.join("\n"))
        }
        "list_tabs" => {
            let active = book.active_tab();
            Ok(json!(book.tabs.iter().map(|t| {
                let (rows, cols) = book.extent(t.id);
                json!({ "name": t.meta.name, "rows": rows, "columns": cols, "shown": t.id == active })
            }).collect::<Vec<_>>()).to_string())
        }
        _ => Err(format!("There is no tool called {name}")),
    }
}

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
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let (text, failed) = match call(book, source, home, p["name"].as_str().unwrap_or(""), &p["arguments"]) {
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
