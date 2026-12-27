//! A tool process that does what its one argument says: a JSON list of
//! steps, run in order. For the tests of the bridge and the proxy only.
//!
//! In a frame to send, the text `$call` stands for the last call's id,
//! `$input` for its input, and `$env:NAME` for a variable (`null` when unset).

use std::io::{Read, Write};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    /// Answer `ToolHello` with these tools.
    Register(Value),
    /// Read a frame, which must be of this type.
    Read(String),
    Send(Value),
    /// Bytes that needn't be a frame.
    Raw(Vec<u8>),
    /// Lines on stderr.
    Log { line: String, times: usize },
    SleepMs(u64),
    ReadToEnd,
    Fail(String),
}

fn read(kind: &str) -> Value {
    let mut stdin = std::io::stdin().lock();
    let mut length = [0; 4];
    stdin.read_exact(&mut length).expect("a frame");
    let mut body = vec![0; u32::from_be_bytes(length) as usize];
    stdin.read_exact(&mut body).expect("a whole frame");
    let frame: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(frame["type"], kind);
    frame
}

fn write(bytes: &[u8]) {
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(bytes).and_then(|()| stdout.flush()).expect("the bridge reads");
}

fn send(frame: &Value) {
    let body = frame.to_string();
    let length = u32::try_from(body.len()).expect("a small frame");
    write(&[&length.to_be_bytes(), body.as_bytes()].concat());
}

fn fill(value: &mut Value, call: &Value) {
    match value {
        Value::String(text) => match text.as_str() {
            "$call" => *value = call["call_id"].clone(),
            "$input" => *value = call["input"].clone(),
            other => {
                if let Some(name) = other.strip_prefix("$env:") {
                    *value = json!(std::env::var(name).ok());
                }
            }
        },
        Value::Array(items) => items.iter_mut().for_each(|item| fill(item, call)),
        Value::Object(fields) => fields.values_mut().for_each(|field| fill(field, call)),
        _ => {}
    }
}

fn main() {
    let script = std::env::args().nth(1).expect("the steps, as JSON");
    let steps: Vec<Step> = serde_json::from_str(&script).expect("known steps");
    let mut call = Value::Null;
    for step in steps {
        match step {
            Step::Register(tools) => {
                read("ToolHello");
                send(&json!({ "type": "ToolRegister", "tool_process_name": "scripted", "tools": tools }));
            }
            Step::Read(kind) => {
                let frame = read(&kind);
                if kind == "InvokeTool" {
                    call = frame;
                }
            }
            Step::Send(mut frame) => {
                fill(&mut frame, &call);
                send(&frame);
            }
            Step::Raw(bytes) => write(&bytes),
            Step::Log { line, times } => (0..times).for_each(|_| eprintln!("{line}")),
            Step::SleepMs(ms) => std::thread::sleep(Duration::from_millis(ms)),
            Step::ReadToEnd => {
                let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
            }
            Step::Fail(why) => {
                eprintln!("{why}");
                std::process::exit(1);
            }
        }
    }
}
