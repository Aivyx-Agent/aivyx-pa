//! The image tools with the inputs models really send.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use aivyx_core::ToolOutcome;
use aivyx_llm::{
    LlmError, LlmProvider, LlmRequest, LlmStepEnd, LlmStream, LlmStreamEvent, LlmUsage,
};
use aivyx_tool::test_support::{call_err, call_ok};
use aivyx_vision::generation_tools::{GenerateImageTool, GenerateThreeDTool, UpscaleImageTool};
use aivyx_vision::text_completer::LlmTextCompleter;
use aivyx_vision::tools::GenerateSvgTool;
use aivyx_vision_core::{FakeGenerationProvider, GeneratedAsset};
use serde_json::json;
use tokio_util::sync::CancellationToken;

fn asset(path: PathBuf) -> GeneratedAsset {
    GeneratedAsset {
        path,
        backend: "mold".to_string(),
        seed_used: Some(1),
        generated_at: std::time::SystemTime::now(),
        warnings: Vec::new(),
    }
}

#[tokio::test]
async fn the_path_a_tool_returned_can_be_given_back() {
    let dir = tempfile::tempdir().unwrap();
    let made = dir.path().join("a.png");
    std::fs::write(&made, b"x").unwrap();
    // The stand-in answers once.
    let tool = || {
        let provider = FakeGenerationProvider::with_image_result(Ok(asset(made.clone())));
        GenerateImageTool::new(Arc::new(provider), dir.path().to_path_buf())
    };
    let first = call_ok(&tool(), json!({"prompt": "a cat"})).await;
    call_ok(&tool(), json!({"prompt": "a dog", "reference_image": first["path"]})).await;

    // Only from that folder, however it's written.
    let outside = tempfile::NamedTempFile::new().unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("link.png")).unwrap();
    for path in [
        outside.path().display().to_string(),
        dir.path().join("../etc/passwd").display().to_string(),
        dir.path().join("link.png").display().to_string(),
        "/etc/passwd".to_string(),
    ] {
        let err = call_err(&tool(), json!({"prompt": "x", "reference_image": path})).await;
        assert!(err.contains("reference_image"), "{path}: {err}");
    }
}

#[tokio::test]
async fn a_wrong_value_is_refused_not_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let provider = Arc::new(FakeGenerationProvider::with_image_result(Ok(asset("/x.png".into()))));
    let image = GenerateImageTool::new(provider.clone(), dir.path().to_path_buf());
    for (field, value) in [
        ("width", json!("wide")),
        ("height", json!(-5)),
        ("seed", json!(1.5)),
        ("count", json!("three")),
        ("strength", json!("strong")),
        ("strength", json!(75)),
        ("style_hint", json!(["a"])),
        ("reference_image", json!(7)),
    ] {
        let mut input = json!({"prompt": "a cat"});
        input[field] = value.clone();
        let err = call_err(&image, input).await;
        assert!(err.contains(field), "{field} = {value}: {err}");
    }
    call_ok(&image, json!({"prompt": "a cat", "width": 512.0, "seed": null, "count": 1.0})).await;

    let mesh = GenerateThreeDTool::new(provider.clone(), dir.path().to_path_buf());
    let err = call_err(&mesh, json!({"prompt": "a cat", "seed": "one"})).await;
    assert!(err.contains("seed"), "{err}");
    let upscale = UpscaleImageTool::new(provider, dir.path().to_path_buf());
    let err = call_err(&upscale, json!({"image": "/etc/passwd"})).await;
    assert!(err.contains("image"), "{err}");
}

/// Gives the events in order, then waits for ever if `hang`.
struct Model {
    events: Vec<LlmStreamEvent>,
    hang: bool,
    thought: Mutex<Option<bool>>,
}

struct Reply(Vec<LlmStreamEvent>, bool);

#[async_trait::async_trait]
impl LlmStream for Reply {
    async fn next_event(&mut self) -> Result<Option<LlmStreamEvent>, LlmError> {
        if self.0.is_empty() {
            if self.1 {
                std::future::pending::<()>().await;
            }
            return Ok(None);
        }
        Ok(Some(self.0.remove(0)))
    }
    async fn finish(self: Box<Self>) -> Result<LlmStepEnd, LlmError> {
        Ok(LlmStepEnd::FinalMessage { text: String::new(), usage: LlmUsage::default() })
    }
}

#[async_trait::async_trait]
impl LlmProvider for Model {
    async fn chat_stream(
        &self,
        request: LlmRequest<'_>,
        _cancellation: &CancellationToken,
    ) -> Result<Box<dyn LlmStream>, LlmError> {
        *self.thought.lock().unwrap() = Some(!request.no_thinking);
        Ok(Box::new(Reply(self.events.clone(), self.hang)))
    }
}

fn svg_tool(model: &Arc<Model>) -> GenerateSvgTool {
    let completer = LlmTextCompleter::new(model.clone() as Arc<dyn LlmProvider>, "m".into(), 4096);
    GenerateSvgTool::new(Arc::new(completer))
}

#[tokio::test]
async fn a_drawing_that_was_cut_off_says_so() {
    let events = vec![
        LlmStreamEvent::TextChunk("<svg xmlns=\"http://www.w3.org/2000/svg\"><path d=\"M0".into()),
        LlmStreamEvent::Truncated,
    ];
    let model = Arc::new(Model { events, hang: false, thought: Mutex::new(None) });
    let err = call_err(&svg_tool(&model), json!({"prompt": "a map"})).await;
    assert!(err.contains("cut off") && err.contains("simpler"), "{err}");
    // The answer isn't used up by thinking about it first.
    assert_eq!(*model.thought.lock().unwrap(), Some(false));
}

#[tokio::test]
async fn a_drawing_stops_when_the_turn_is_stopped() {
    let model = Arc::new(Model { events: vec![], hang: true, thought: Mutex::new(None) });
    let tool = svg_tool(&model);
    let stop = CancellationToken::new();
    stop.cancel();
    let outcome = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        aivyx_tool::test_support::call_with(&tool, json!({"prompt": "a map"}), stop),
    )
    .await
    .expect("still drawing");
    assert!(matches!(outcome, ToolOutcome::Failed(_)), "{outcome:?}");
}
