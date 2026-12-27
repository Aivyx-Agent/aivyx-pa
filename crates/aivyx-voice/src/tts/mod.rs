//! Text-to-Speech (TTS) — the agent side of the voice
//! loop.
//!
//! The [`TtsEngine`] trait is the seam Aivyx's
//! `VoiceChannel` consumes. The shipping backend is the
//! permissive **Kokoro** engine (Chapter Timbre):
//!
//! - `tts-kokoro` → [`kokoro`] module (Kokoro-82M via
//!   `ort` + `voice-g2p`; Apache/MIT, no espeak-ng).
//!
//! The original Piper engine (GPL-3.0 via espeak-ng) was
//! removed in Chapter Timbre TB.3; see `docs/TIMBRE.md`.

use async_trait::async_trait;
use thiserror::Error;

#[cfg(feature = "tts-kokoro")]
pub mod kokoro;

/// Errors a TTS backend can surface to the channel
/// loop.
#[derive(Debug, Error)]
pub enum TtsError {
    /// Failed to load the voice model from disk.
    #[error("TTS voice model load failed: {0}")]
    ModelLoad(String),

    /// Inference failure.
    #[error("TTS synthesis failed: {0}")]
    Synthesis(String),

    /// The text input was malformed (typically empty
    /// after sentence trimming). Channel loop treats
    /// this as a no-op (skip TTS for the chunk).
    #[error("TTS input rejected: {0}")]
    Input(String),
}

/// A synthesized audio buffer ready for the speaker
/// queue. Sample rate is whatever the engine declared
/// at construction time; the channel loop reads
/// [`Self::sample_rate`] and passes it to `cpal` /
/// `rodio` so playback fidelity matches the synthesis.
#[derive(Debug, Clone)]
pub struct TtsAudio {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

impl TtsAudio {
    pub fn new(samples: Vec<f32>, sample_rate: u32) -> Self {
        TtsAudio { samples, sample_rate }
    }

    /// Returns true when the synthesizer produced no
    /// samples. Channel loop skips speaker dispatch
    /// for empty buffers.
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Duration of this buffer at its declared sample
    /// rate, in seconds.
    pub fn duration_secs(&self) -> f32 {
        if self.sample_rate == 0 {
            return 0.0;
        }
        self.samples.len() as f32 / self.sample_rate as f32
    }
}

/// The shape every TTS backend implements.
#[async_trait]
pub trait TtsEngine: Send + Sync {
    /// Synthesize a text fragment into PCM-f32 audio.
    /// The channel loop chunks the agent's response
    /// at sentence boundaries before calling this — the
    /// engine sees one sentence at a time, which keeps
    /// inference latency bounded and lets the operator
    /// hear the first sentence before the last is
    /// synthesized.
    async fn synthesize(&self, text: &str) -> Result<TtsAudio, TtsError>;

    /// The native sample rate of the configured voice
    /// model. Channel loop reads this once at
    /// construction so the speaker stream is
    /// initialized with the right rate.
    fn native_sample_rate(&self) -> u32;
}

/// Operator-supplied TTS configuration. Engine-facing; the
/// Kokoro backend's `config_from_generic` reads these.
#[derive(Debug, Clone, serde::Deserialize, Default)]
pub struct TtsConfig {
    /// Kokoro model directory (holds the `.onnx`,
    /// `voices-*.bin`, and optional `config.json`).
    #[serde(default)]
    pub model_dir: Option<std::path::PathBuf>,

    /// Kokoro voice name (e.g. `af_heart`). Defaults to the
    /// engine's default voice when omitted.
    #[serde(default)]
    pub voice_name: Option<String>,

    /// Kokoro speaking-rate multiplier (1.0 = normal).
    /// Defaults to 1.0 when omitted.
    #[serde(default)]
    pub speed: Option<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tts_audio_empty_check() {
        let a = TtsAudio::new(Vec::new(), 22050);
        assert!(a.is_empty());
        let b = TtsAudio::new(vec![0.0; 100], 22050);
        assert!(!b.is_empty());
    }

    #[test]
    fn tts_audio_duration_seconds() {
        let a = TtsAudio::new(vec![0.0; 22050], 22050);
        assert!((a.duration_secs() - 1.0).abs() < f32::EPSILON);
        let b = TtsAudio::new(vec![0.0; 11025], 22050);
        assert!((b.duration_secs() - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn tts_audio_duration_zero_rate_safe() {
        let a = TtsAudio::new(vec![0.0; 1000], 0);
        assert_eq!(a.duration_secs(), 0.0);
    }

    #[test]
    fn tts_config_deserializes_from_toml() {
        let toml = r#"
model_dir = "/models/kokoro"
voice_name = "af_heart"
speed = 1.25
"#;
        let cfg: TtsConfig = toml::from_str(toml).expect("parse");
        assert_eq!(
            cfg.model_dir.as_deref(),
            Some(std::path::Path::new("/models/kokoro"))
        );
        assert_eq!(cfg.voice_name.as_deref(), Some("af_heart"));
        assert_eq!(cfg.speed, Some(1.25));
    }
}
