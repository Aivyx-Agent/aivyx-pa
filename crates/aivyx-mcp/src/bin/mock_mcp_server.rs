//! A small MCP server for the integration tests: one JSON message per line on
//! stdin and stdout. It has two tools, `echo` and `add`, and a third,
//! `env_probe`, only when its variable is set: that the tool is there shows
//! that the bridge passed the environment on.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

const ENV_PROBE_VAR: &str = "AIVYX_PA_MCP_ENV_PROBE";

fn tools() -> Vec<Value> {
    let mut tools = vec![
        json!({
            "name": "echo",
            "description": "Echoes the input text back",
            "inputSchema": {
                "type": "object",
                "properties": { "text": { "type": "string" } },
                "required": ["text"],
            },
        }),
        json!({
            "name": "add",
            "description": "Adds two numbers",
            "inputSchema": {
                "type": "object",
                "properties": { "a": { "type": "number" }, "b": { "type": "number" } },
                "required": ["a", "b"],
            },
        }),
    ];
    if std::env::var_os(ENV_PROBE_VAR).is_some() {
        tools.push(json!({
            "name": "env_probe",
            "description": format!("Returns the value of {ENV_PROBE_VAR} as seen by this child"),
            "inputSchema": { "type": "object", "properties": {} },
        }));
    }
    tools
}

fn call(params: &Value) -> Value {
    let args = &params["arguments"];
    let number = |key: &str| args[key].as_i64().unwrap_or(0);
    let (text, is_error) = match params["name"].as_str().unwrap_or("") {
        "echo" => (args["text"].as_str().unwrap_or("").to_string(), false),
        "add" => ((number("a") + number("b")).to_string(), false),
        "env_probe" => (std::env::var(ENV_PROBE_VAR).unwrap_or_default(), false),
        other => (format!("unknown tool: {other}"), true),
    };
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

fn main() {
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("stdin is text");
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = serde_json::from_str(&line).expect("one JSON message per line");
        let method = message["method"].as_str().unwrap_or("");
        let result = match method {
            "initialize" => json!({
                "protocolVersion": "2024-11-05",
                "serverInfo": { "name": "mock-mcp", "version": "0.1.0" },
                "capabilities": { "tools": {} },
            }),
            "notifications/initialized" => continue,
            "tools/list" => json!({ "tools": tools() }),
            "tools/call" => call(&message["params"]),
            "shutdown" => Value::Null,
            "exit" => return,
            _ => {
                reply(json!({
                    "jsonrpc": "2.0",
                    "id": message["id"],
                    "error": { "code": -32601, "message": format!("method not found: {method}") },
                }));
                continue;
            }
        };
        reply(json!({ "jsonrpc": "2.0", "id": message["id"], "result": result }));
    }
}

fn reply(message: Value) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{message}").and_then(|()| out.flush()).expect("the bridge reads the answer");
}
