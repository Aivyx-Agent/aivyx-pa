//! Chapter Deckhand — the `app.*` tool surface.
//!
//! Six tools across three capability bases:
//! - `app.read`    → [`AppList`], [`AppScreenshot`] (observe)
//! - `app.control` → [`AppFocus`] (raise a window — reversible)
//! - `app.input`   → [`AppType`], [`AppKey`], [`AppClick`] (inject input —
//!   irreversible, confirm-first via `IRREVERSIBLE_BASES`)
//!
//! Each tool is a thin wrapper over [`crate::backend`]: validate input, build
//! the xdotool argv (pure, tested in `backend`), run it, shape the result.

use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine;
use serde_json::{json, Value};

use aivyx_capability::Scope;
use aivyx_core::{AivyxError, TOOL_IMAGES_KEY, Tool, ToolContext, ToolId, ToolOutcome, Verification};

use crate::backend::{self, Desktop};

fn failed(id: ToolId, detail: String) -> ToolOutcome {
    ToolOutcome::Failed(AivyxError::Tool { tool: id, detail })
}

fn required_string(input: &Value, field: &str) -> Result<String, String> {
    input
        .get(field)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .ok_or_else(|| format!("missing required string field `{field}`"))
}

/// `field` as a whole number, if it is there: `10`, `10.0` or `"10"`.
fn whole_number(input: &Value, field: &str) -> Result<Option<i64>, String> {
    let given = match input.get(field) {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v,
    };
    let number = match given {
        Value::String(s) => s.trim().parse().ok(),
        v => v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)),
    };
    number.map(Some).ok_or_else(|| format!("`{field}` must be a whole number, not {given}"))
}

fn scope(base: &str) -> Scope {
    Scope::parse(base)
        .unwrap_or_else(|| panic!("{base} must parse — in KNOWN_BASES (Chapter Deckhand)"))
}

// ---- app.read -----------------------------------------------------------

/// `app.list` — enumerate the open (visible) windows.
pub struct AppList {
    id: ToolId,
    schema: Value,
    desktop: Arc<Desktop>,
}
impl AppList {
    pub fn new(desktop: Arc<Desktop>) -> Self {
        Self { id: ToolId::new(), schema: json!({"type": "object", "properties": {}}), desktop }
    }
}
#[async_trait]
impl Tool for AppList {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "app.list"
    }
    fn description(&self) -> &str {
        "List the open windows on the operator's desktop. No input. Returns \
         `{windows: [{id, title, active}]}` — `id` is an X11 window id you pass \
         to `app.focus`. Linux/X11 + Xwayland only (native Wayland windows are \
         not visible). Scope: `app.read`."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        scope("app.read")
    }
    async fn execute(&self, _input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        match self.desktop.windows().await {
            Ok(windows) => ToolOutcome::Completed {
                output: json!({ "windows": windows }),
                verified: Verification::Unverified,
            },
            Err(e) => failed(self.id, format!("app.list: {e}")),
        }
    }
}

/// `app.screenshot` — capture the screen and show it to the model.
pub struct AppScreenshot {
    id: ToolId,
    schema: Value,
    desktop: Arc<Desktop>,
}
impl AppScreenshot {
    pub fn new(desktop: Arc<Desktop>) -> Self {
        Self { id: ToolId::new(), schema: json!({"type": "object", "properties": {}}), desktop }
    }
}
#[async_trait]
impl Tool for AppScreenshot {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "app.screenshot"
    }
    fn description(&self) -> &str {
        "Look at the operator's screen: captures all of it and shows you a \
         smaller picture of it, if your model can see images. No input. Returns \
         `{path, tool, width, height, preview_scale}`: the PNG in full size, the \
         screen's size in pixels, and how many times smaller the picture is — \
         multiply a position in it by `preview_scale` for app.click. The newest \
         20 screenshots are kept. Requires a screenshot program (grim / maim / \
         scrot / import). Scope: `app.read`."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        scope("app.read")
    }
    async fn execute(&self, _input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        match self.desktop.screenshot().await {
            Ok(shot) => {
                let mut output = json!({
                    "path": shot.path.display().to_string(),
                    "tool": shot.tool,
                    "width": shot.width,
                    "height": shot.height,
                    "preview_scale": shot.scale,
                });
                output[TOOL_IMAGES_KEY] = json!([{
                    "media_type": "image/jpeg",
                    "data": base64::engine::general_purpose::STANDARD.encode(shot.preview),
                }]);
                ToolOutcome::Completed { output, verified: Verification::Unverified }
            }
            Err(e) => failed(self.id, format!("app.screenshot: {e}")),
        }
    }
}

// ---- app.control --------------------------------------------------------

/// `app.focus` — raise/focus a window by id (reversible).
pub struct AppFocus {
    id: ToolId,
    schema: Value,
    desktop: Arc<Desktop>,
}
impl AppFocus {
    pub fn new(desktop: Arc<Desktop>) -> Self {
        Self {
            id: ToolId::new(),
            schema: json!({
                "type": "object",
                "properties": { "window_id": {"type": "string"} },
                "required": ["window_id"]
            }),
            desktop,
        }
    }
}
#[async_trait]
impl Tool for AppFocus {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "app.focus"
    }
    fn description(&self) -> &str {
        "Raise and focus a window. Input: `{window_id: string}` (a numeric id \
         from app.list). Returns `{ok, window_id}`. Scope: `app.control`."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        scope("app.control")
    }
    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        // Models write the id as a number too.
        let window_id = match input.get("window_id").and_then(Value::as_u64) {
            Some(id) => Ok(id.to_string()),
            None => required_string(&input, "window_id"),
        };
        let window_id = match window_id {
            Ok(s) => s,
            Err(e) => return failed(self.id, format!("app.focus: {e}")),
        };
        let argv = match backend::focus_argv(&window_id) {
            Ok(a) => a,
            Err(e) => return failed(self.id, format!("app.focus: {e}")),
        };
        match self.desktop.act(&argv).await {
            Ok(_) => ToolOutcome::Completed {
                output: json!({ "ok": true, "window_id": window_id }),
                verified: Verification::Unverified,
            },
            Err(e) => failed(self.id, format!("app.focus: {e}")),
        }
    }
}

// ---- app.input (confirm-first) ------------------------------------------

/// `app.type` — type literal text into the focused window.
pub struct AppType {
    id: ToolId,
    schema: Value,
    desktop: Arc<Desktop>,
}
impl AppType {
    pub fn new(desktop: Arc<Desktop>) -> Self {
        Self {
            id: ToolId::new(),
            schema: json!({
                "type": "object",
                "properties": { "text": {"type": "string"} },
                "required": ["text"]
            }),
            desktop,
        }
    }
}
#[async_trait]
impl Tool for AppType {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "app.type"
    }
    fn description(&self) -> &str {
        "Type literal text into the currently-focused window; a line break \
         presses Return. Input: `{text: string}`. Returns `{ok, chars}`. Focus the target first with \
         app.focus. Confirm-first. Scope: `app.input`."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        scope("app.input")
    }
    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let text = match required_string(&input, "text") {
            Ok(s) => s,
            Err(e) => return failed(self.id, format!("app.type: {e}")),
        };
        match self.desktop.act(&backend::type_argv(&text)).await {
            Ok(_) => ToolOutcome::Completed {
                output: json!({ "ok": true, "chars": text.chars().count() }),
                verified: Verification::Unverified,
            },
            Err(e) => failed(self.id, format!("app.type: {e}")),
        }
    }
}

/// `app.key` — send a key or chord to the focused window.
pub struct AppKey {
    id: ToolId,
    schema: Value,
    desktop: Arc<Desktop>,
}
impl AppKey {
    pub fn new(desktop: Arc<Desktop>) -> Self {
        Self {
            id: ToolId::new(),
            schema: json!({
                "type": "object",
                "properties": { "keys": {"type": "string"} },
                "required": ["keys"]
            }),
            desktop,
        }
    }
}
#[async_trait]
impl Tool for AppKey {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "app.key"
    }
    fn description(&self) -> &str {
        "Send a key or chord to the focused window, e.g. \"ctrl+s\", \
         \"Return\", \"alt+Tab\". Input: `{keys: string}`. Returns `{ok, keys}`. \
         Confirm-first. Scope: `app.input`."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        scope("app.input")
    }
    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let keys = match required_string(&input, "keys") {
            Ok(s) => s,
            Err(e) => return failed(self.id, format!("app.key: {e}")),
        };
        let argv = match backend::key_argv(&keys) {
            Ok(a) => a,
            Err(e) => return failed(self.id, format!("app.key: {e}")),
        };
        match self.desktop.act(&argv).await {
            Ok(_) => ToolOutcome::Completed {
                output: json!({ "ok": true, "keys": keys }),
                verified: Verification::Unverified,
            },
            Err(e) => failed(self.id, format!("app.key: {e}")),
        }
    }
}

/// `app.click` — click the mouse at a screen coordinate.
pub struct AppClick {
    id: ToolId,
    schema: Value,
    desktop: Arc<Desktop>,
}
impl AppClick {
    pub fn new(desktop: Arc<Desktop>) -> Self {
        Self {
            id: ToolId::new(),
            schema: json!({
                "type": "object",
                "properties": {
                    "x": {"type": "integer"},
                    "y": {"type": "integer"},
                    "button": {"type": "integer", "description": "1=left (default), 2=middle, 3=right"}
                },
                "required": ["x", "y"]
            }),
            desktop,
        }
    }
}
#[async_trait]
impl Tool for AppClick {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "app.click"
    }
    fn description(&self) -> &str {
        "Move the mouse to (x, y), in screen pixels, and click. Input: `{x: int, y: int, \
         button?: 1|2|3}` (default left). Returns `{ok, x, y, button}`. \
         Confirm-first. Scope: `app.input`."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        scope("app.input")
    }
    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let click = || -> Result<(i64, i64, i64, Vec<String>), String> {
            let x = whole_number(&input, "x")?.ok_or("`x` is required")?;
            let y = whole_number(&input, "y")?.ok_or("`y` is required")?;
            let button = whole_number(&input, "button")?.unwrap_or(1);
            Ok((x, y, button, backend::click_argv(x, y, button)?))
        };
        let (x, y, button, argv) = match click() {
            Ok(c) => c,
            Err(e) => return failed(self.id, format!("app.click: {e}")),
        };
        match self.desktop.act(&argv).await {
            Ok(_) => ToolOutcome::Completed {
                output: json!({ "ok": true, "x": x, "y": y, "button": button }),
                verified: Verification::Unverified,
            },
            Err(e) => failed(self.id, format!("app.click: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_requires_its_declared_scope() {
        let empty = json!({});
        let desktop = Arc::new(Desktop::new("shots".into()));
        assert_eq!(AppList::new(desktop.clone()).required_scope(&empty).base(), "app.read");
        assert_eq!(AppScreenshot::new(desktop.clone()).required_scope(&empty).base(), "app.read");
        assert_eq!(AppFocus::new(desktop.clone()).required_scope(&empty).base(), "app.control");
        assert_eq!(AppType::new(desktop.clone()).required_scope(&empty).base(), "app.input");
        assert_eq!(AppKey::new(desktop.clone()).required_scope(&empty).base(), "app.input");
        assert_eq!(AppClick::new(desktop.clone()).required_scope(&empty).base(), "app.input");
    }

    #[test]
    fn required_string_rejects_missing_or_empty() {
        assert!(required_string(&json!({}), "text").is_err());
        assert!(required_string(&json!({"text": ""}), "text").is_err());
        assert_eq!(required_string(&json!({"text": "hi"}), "text").unwrap(), "hi");
    }
}
