//! Tool processes made of steps; see `src/bin/scripted_tool_fixture.rs`.

use aivyx_tool::ToolProcessConfig;
use serde_json::{json, Value};

/// The process that runs these steps, a JSON list.
pub fn process(steps: Value) -> ToolProcessConfig {
    ToolProcessConfig {
        name: "scripted".into(),
        command: env!("CARGO_BIN_EXE_scripted_tool_fixture").into(),
        args: vec![steps.to_string()],
        env: vec![],
        sandbox: None,
        notification_sink: None,
    }
}

/// The step that registers one tool.
pub fn register(name: &str) -> Value {
    json!({ "register": [{
        "name": name,
        "description": "A tool for tests.",
        "input_schema": { "type": "object" },
        "required_scope": "memory.read",
    }] })
}

/// The step that answers a call with `output`.
pub fn answer(output: Value) -> Value {
    json!({ "send": {
        "type": "ToolResult", "call_id": "$call", "verified": "NotApplicable", "output": output,
    } })
}

/// A process with the tool `echo` that takes one call and answers `output`.
pub fn answers(output: Value) -> ToolProcessConfig {
    process(json!([register("echo"), { "read": "InvokeTool" }, answer(output)]))
}
