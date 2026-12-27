//! `whisper-rs` ASR backend (default).
//!
//! Phase 135 Task 3 — real `AsrEngine` impl bridging
//! Aivyx's `AsrEngine` trait onto `whisper-rs`'s
//! `WhisperContext` API. The model is loaded once at
//! construction time and reused across calls;
//! per-transcription state is created fresh inside
//! [`WhisperRsEngine::transcribe`].
//!
//! ## Audio input contract
//!
//! Aivyx's `AsrEngine::transcribe` takes mono f32 PCM
//! at 16 kHz — exactly what whisper.cpp expects. The
//! channel loop (Task 5) is responsible for capturing
//! at the device's native sample rate via `cpal`,
//! downmixing to mono, and resampling to 16 kHz
//! before calling the engine.


use std::sync::Arc;

use async_trait::async_trait;
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters,
};

use crate::asr::{AsrConfig, AsrEngine, AsrError};

const DEFAULT_LANGUAGE: &str = "en";
const DEFAULT_BEAM_SIZE: usize = 5;

/// Above this, Whisper itself takes a segment for one without speech
/// (whisper.cpp's own threshold).
const NO_SPEECH: f32 = 0.6;

/// `AsrEngine` impl backed by whisper-rs / whisper.cpp.
///
/// Wraps the `WhisperContext` in a `Mutex` so the
/// `transcribe` impl can create per-call state through
/// `&mut` access while the public `&self` API stays
/// stable. Whisper inference is not internally
/// thread-safe; one transcription at a time is what
/// the channel's push-to-talk loop wants anyway.
pub struct WhisperRsEngine {
    context: Arc<WhisperContext>,
    language: String,
    beam_size: usize,
}

impl WhisperRsEngine {
    /// Construct from operator config. Loads the
    /// `.bin` model file into memory; this is the
    /// expensive operation (~100ms for tiny, ~few
    /// seconds for medium) and happens once per
    /// process lifetime.
    ///
    /// Returns [`AsrError::ModelLoad`] when:
    /// - `config.model_path` is `None`,
    /// - the path doesn't exist or isn't readable,
    /// - the file isn't a valid Whisper GGML model.
    pub fn new(config: AsrConfig) -> Result<Self, AsrError> {
        let model_path = config.model_path.as_ref().ok_or_else(|| {
            AsrError::ModelLoad(
                "`asr_model_path` missing under [voice] — set the absolute path to a Whisper .bin file"
                    .to_string(),
            )
        })?;
        let path_str = model_path
            .to_str()
            .ok_or_else(|| {
                AsrError::ModelLoad(format!(
                    "model_path is not valid UTF-8: {model_path:?}"
                ))
            })?;
        // whisper.cpp says why on stderr only, so the common reasons are
        // checked here and its pages of loading output are turned off.
        let mut magic = [0; 4];
        std::fs::File::open(model_path)
            .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut magic))
            .map_err(|e| AsrError::ModelLoad(format!("{path_str:?}: {e}")))?;
        if &magic != b"lmgg" {
            return Err(AsrError::ModelLoad(format!(
                "{path_str:?} is not a Whisper GGML model (a `ggml-*.bin` file)"
            )));
        }
        let beam_size = config.beam_size.unwrap_or(DEFAULT_BEAM_SIZE);
        // whisper.cpp keeps a decoder per beam and has room for eight.
        if !(1..=8).contains(&beam_size) {
            return Err(AsrError::ModelLoad(format!(
                "`asr_beam_size` must be from 1 to 8; got {beam_size}"
            )));
        }
        let language = config.language.unwrap_or_else(|| DEFAULT_LANGUAGE.to_string());
        if language != "auto" && (language.contains('\0') || whisper_rs::get_lang_id(&language).is_none()) {
            return Err(AsrError::ModelLoad(format!(
                "`asr_language` {language:?} is not a language Whisper knows (use a code such \
                 as \"en\" or \"de\", or \"auto\")"
            )));
        }
        whisper_rs::install_logging_hooks();
        let ctx = WhisperContext::new_with_params(
            path_str,
            WhisperContextParameters::default(),
        )
        .map_err(|e| {
            AsrError::ModelLoad(format!(
                "whisper-rs failed to load {path_str:?}: {e}"
            ))
        })?;
        Ok(WhisperRsEngine {
            context: Arc::new(ctx),
            language,
            beam_size,
        })
    }

    /// Concatenate every segment's text into one
    /// transcript. Whisper emits per-utterance segments
    /// with timestamps; the channel loop wants the
    /// joined text as the user's turn input. Empty
    /// segments are skipped; segment boundaries become
    /// a single space.
    fn collect_segments(state: &whisper_rs::WhisperState) -> String {
        let mut out = String::new();
        for segment in state.as_iter() {
            // Whisper writes something even for silence ("You", "Thank you.").
            if segment.no_speech_probability() > NO_SPEECH {
                continue;
            }
            let s = segment.to_string();
            let trimmed = s.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(trimmed);
        }
        out
    }
}

#[async_trait]
impl AsrEngine for WhisperRsEngine {
    async fn transcribe(&self, samples: &[f32]) -> Result<String, AsrError> {
        if samples.is_empty() {
            return Err(AsrError::Audio(
                "empty PCM input — channel captured zero samples".to_string(),
            ));
        }

        // Whisper is synchronous and busy for seconds: on a blocking thread,
        // so the loop still hears Enter and `quit`.
        let samples = samples.to_vec();
        let context = Arc::clone(&self.context);
        let language = self.language.clone();
        let beam_size = self.beam_size;
        let result = tokio::task::spawn_blocking(move || {
            let mut state = context
                .create_state()
                .map_err(|e| AsrError::Inference(format!("create_state: {e}")))?;
            let mut params = FullParams::new(SamplingStrategy::BeamSearch {
                beam_size: beam_size as i32,
                patience: -1.0,
            });
            params.set_language(Some(language.as_str()));
            params.set_print_special(false);
            params.set_print_progress(false);
            params.set_print_realtime(false);
            params.set_print_timestamps(false);

            params.set_suppress_nst(true);
            state
                .full(params, &samples)
                .map_err(|e| AsrError::Inference(format!("whisper.full: {e}")))?;
            Ok(super::without_annotations(&Self::collect_segments(&state)))
        })
        .await
        .map_err(|e| AsrError::Inference(format!("the transcription stopped: {e}")))??;

        if result.is_empty() {
            Err(AsrError::Empty)
        } else {
            Ok(result)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- Engine construction error paths -------------------------

    #[test]
    fn new_returns_model_load_when_path_missing() {
        let cfg = AsrConfig {
            model_path: None,
            language: None,
            beam_size: None,
        };
        // `WhisperRsEngine` doesn't derive `Debug` (its
        // inner `WhisperContext` is non-Debug FFI state),
        // so we match-pattern on the result rather than
        // using `expect_err` which requires `Debug`.
        match WhisperRsEngine::new(cfg) {
            Err(AsrError::ModelLoad(msg)) => {
                assert!(msg.contains("model_path"), "{msg}");
            }
            Err(other) => panic!("expected ModelLoad, got {other:?}"),
            Ok(_) => panic!("must not return Ok with missing model_path"),
        }
    }

    #[test]
    fn new_returns_model_load_when_path_does_not_exist() {
        let cfg = AsrConfig {
            model_path: Some(std::path::PathBuf::from("/totally/nope/model.bin")),
            language: Some("en".to_string()),
            beam_size: Some(5),
        };
        match WhisperRsEngine::new(cfg) {
            Err(AsrError::ModelLoad(msg)) => assert!(msg.contains("No such file"), "{msg}"),
            Err(other) => panic!("expected ModelLoad, got {other:?}"),
            Ok(_) => panic!("must not return Ok with nonexistent path"),
        }
    }
}
