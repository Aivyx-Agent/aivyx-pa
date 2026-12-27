//! Automatic Speech Recognition (ASR) — the operator
//! side of the voice loop.
//!
//! The [`AsrEngine`] trait is the seam Aivyx's
//! `VoiceChannel` consumes. Two implementations ship
//! in Phase 135, gated by Cargo features:
//!
//! - `asr-whisper-rs` (default) → [`whisper_rs`] module.
//! - `asr-whisper-cpp-plus` → [`whisper_cpp_plus`] module.
//!
//! Concrete implementations land in Task 3. This
//! module ships the trait + config shape so the
//! channel skeleton in Task 5 can compile against it.

use async_trait::async_trait;
use thiserror::Error;

#[cfg(feature = "asr-whisper-rs")]
pub mod whisper_rs;

#[cfg(feature = "asr-whisper-cpp-plus")]
pub mod whisper_cpp_plus;

/// Errors a concrete ASR engine can surface to the
/// channel loop.
#[derive(Debug, Error)]
pub enum AsrError {
    /// Failed to load the model file from disk (missing
    /// path, IO error, unsupported format).
    #[error("ASR model load failed: {0}")]
    ModelLoad(String),

    /// The engine ran but produced no transcription. Not
    /// strictly an error — the channel loop translates
    /// this into "no input detected, prompt operator
    /// again."
    #[error("ASR produced empty transcription")]
    Empty,

    /// Inference failure (engine-specific).
    #[error("ASR inference failed: {0}")]
    Inference(String),

    /// Audio input was malformed — sample rate
    /// mismatch, wrong channel count, etc.
    #[error("ASR input audio rejected: {0}")]
    Audio(String),
}

/// The shape every ASR backend implements.
///
/// Concrete implementations own their model handle
/// internally (loaded once at construction time and
/// reused across calls). `transcribe` consumes a
/// fully-buffered audio sample as PCM f32 in mono at
/// 16 kHz — the canonical Whisper input format. The
/// channel loop is responsible for capturing,
/// resampling, and channel-downmixing before calling
/// the engine.
#[async_trait]
pub trait AsrEngine: Send + Sync {
    /// Transcribe a PCM-f32 mono 16 kHz audio buffer
    /// to text. Returns [`AsrError::Empty`] if the
    /// engine ran but produced no speech (silence,
    /// non-speech audio, etc.); the channel loop
    /// translates this into an operator prompt rather
    /// than a turn dispatch.
    async fn transcribe(&self, samples: &[f32]) -> Result<String, AsrError>;
}

/// Operator-supplied ASR configuration. Carries the
/// model path plus optional tuning knobs. Each backend
/// reads the fields it needs and ignores the rest.
#[derive(Debug, Clone, serde::Deserialize, Default)]
pub struct AsrConfig {
    /// Absolute path to the Whisper model `.bin` file.
    /// Required when the operator enables a Whisper-
    /// family backend.
    #[serde(default)]
    pub model_path: Option<std::path::PathBuf>,

    /// Language code (`"en"`, `"es"`, etc.) or `"auto"`
    /// for automatic detection. Defaults to `"en"` at
    /// engine-construction time when omitted.
    #[serde(default)]
    pub language: Option<String>,

    /// Beam search width. Higher = more accurate but
    /// slower. Defaults to 5 at engine-construction
    /// time when omitted.
    #[serde(default)]
    pub beam_size: Option<usize>,
}

/// The PCM sample rate Whisper expects. All Whisper-
/// family backends share this; non-Whisper backends
/// (Vosk, Moonshine — Phase 136+) would expose their
/// own constants.
pub const WHISPER_SAMPLE_RATE: u32 = 16_000;

// ---------------------------------------------------------------------------
// Substrate audio-format helpers — always available, no engine-feature gates.
// Moved up from asr/whisper_rs.rs in Phase 136 because audio_in.rs needs
// them and is always-on inside aivyx-voice.
// ---------------------------------------------------------------------------

/// Resample an f32 PCM buffer from `src_rate` to 16 kHz (Whisper's expected
/// rate) with a windowed sinc. Going down it filters out what 16 kHz can't
/// carry: left in, a hiss at 11 kHz comes back as a tone in the middle of the
/// speech.
pub fn resample_to_16k(samples: &[f32], src_rate: u32) -> Vec<f32> {
    use std::f64::consts::PI;
    /// Zero crossings of the sinc on each side.
    const LOBES: f64 = 16.0;
    if src_rate == WHISPER_SAMPLE_RATE || src_rate == 0 || samples.is_empty() {
        return samples.to_vec();
    }
    let ratio = WHISPER_SAMPLE_RATE as f64 / src_rate as f64;
    let cutoff = ratio.min(1.0) * 0.94;
    let reach = LOBES / cutoff;
    let last = samples.len() as f64 - 1.0;
    let out_len = (samples.len() as f64 * ratio).round() as usize;
    (0..out_len)
        .map(|i| {
            let at = i as f64 / ratio;
            let (mut sum, mut weights) = (0.0, 0.0);
            let first = (at - reach).ceil().max(0.0) as usize;
            let near = &samples[first..=(at + reach).floor().min(last) as usize];
            for (j, sample) in near.iter().enumerate() {
                let d = (first + j) as f64 - at;
                let x = PI * d * cutoff;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { x.sin() / x };
                let weight = sinc * (0.5 + 0.5 * (PI * d / reach).cos());
                sum += *sample as f64 * weight;
                weights += weight;
            }
            if weights.abs() < 1e-9 { 0.0 } else { (sum / weights) as f32 }
        })
        .collect()
}

/// A transcript without the notes Whisper writes for sounds that aren't
/// speech (`[BLANK_AUDIO]`, `(wind blowing)`, `*coughs*`, `♪`). Empty when
/// there was nothing else.
pub fn without_annotations(transcript: &str) -> String {
    let mut out = String::new();
    let mut rest = transcript;
    while let Some(c) = rest.chars().next() {
        let close = match c {
            '[' => Some(']'),
            '(' => Some(')'),
            '*' => Some('*'),
            _ => None,
        };
        rest = &rest[c.len_utf8()..];
        match close.and_then(|close| rest.find(close)) {
            Some(end) => rest = &rest[end + 1..],
            None if matches!(c, '♪' | '♫') => {}
            None => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Downmix interleaved multi-channel PCM to mono by
/// averaging across channels per frame. `channels`
/// = 1 → no-op fast path; `channels` = 2 → stereo
/// L+R average; higher channel counts → average
/// across all channels.
pub fn downmix_to_mono(samples: &[f32], channels: u16) -> Vec<f32> {
    if channels <= 1 {
        return samples.to_vec();
    }
    let c = channels as usize;
    samples
        .chunks_exact(c)
        .map(|frame| frame.iter().sum::<f32>() / (c as f32))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, rate: u32) -> Vec<f32> {
        (0..rate).map(|i| (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin()).collect()
    }

    #[test]
    fn notes_about_sounds_are_not_what_was_said() {
        for nothing in ["[BLANK_AUDIO]", " (wind blowing) ", "*coughs* ♪ ♪", "[ Silence ]"] {
            assert_eq!(without_annotations(nothing), "", "{nothing}");
        }
        assert_eq!(without_annotations("[MUSIC] Turn it  off, 2 * 3."), "Turn it off, 2 * 3.");
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn a_tone_whisper_cannot_hear_does_not_fold_into_speech() {
        for rate in [44_100, 48_000] {
            let out = resample_to_16k(&tone(11_000.0, rate), rate);
            assert!(rms(&out) < 0.03, "{rate}: {}", rms(&out));
            let kept = rms(&resample_to_16k(&tone(1_000.0, rate), rate));
            assert!((kept - 0.707).abs() < 0.02, "{rate}: {kept}");
        }
    }

    #[test]
    fn whisper_sample_rate_is_16k() {
        assert_eq!(WHISPER_SAMPLE_RATE, 16_000);
    }

    #[test]
    fn asr_config_defaults_are_all_none() {
        let cfg = AsrConfig::default();
        assert!(cfg.model_path.is_none());
        assert!(cfg.language.is_none());
        assert!(cfg.beam_size.is_none());
    }

    #[test]
    fn asr_config_deserializes_from_toml() {
        let toml = r#"
model_path = "/models/ggml-base.en.bin"
language = "en"
beam_size = 5
"#;
        let cfg: AsrConfig = toml::from_str(toml).expect("parse");
        assert_eq!(
            cfg.model_path.as_deref(),
            Some(std::path::Path::new("/models/ggml-base.en.bin"))
        );
        assert_eq!(cfg.language.as_deref(), Some("en"));
        assert_eq!(cfg.beam_size, Some(5));
    }

    #[test]
    fn asr_error_messages_carry_context() {
        let e = AsrError::ModelLoad("file not found".into());
        let s = e.to_string();
        assert!(s.contains("ASR model load"));
        assert!(s.contains("file not found"));
    }

    #[test]
    fn empty_error_is_distinct_variant() {
        let e = AsrError::Empty;
        assert!(e.to_string().contains("empty"));
        // Ensure callers can pattern-match against this
        // variant cleanly — the channel loop branches on
        // it for the "prompt operator again" UX.
        assert!(matches!(e, AsrError::Empty));
    }

    // --- Substrate audio-format helpers ---------------

    #[test]
    fn resample_no_op_when_already_16k() {
        let samples = vec![0.1, 0.2, 0.3, 0.4];
        assert_eq!(resample_to_16k(&samples, 16_000), samples);
    }

    #[test]
    fn resample_empty_input_returns_empty() {
        assert!(resample_to_16k(&[], 48_000).is_empty());
    }

    #[test]
    fn resample_48k_to_16k_reduces_length_by_three() {
        let samples = vec![0.5f32; 300];
        let out = resample_to_16k(&samples, 48_000);
        assert!((99..=101).contains(&out.len()), "got {}", out.len());
        for s in &out {
            assert!((s - 0.5).abs() < 1e-6);
        }
    }

    #[test]
    fn resample_16k_to_8k_doubles_length() {
        // 8k source → 16k target → 2x output length.
        let samples = vec![0.1f32; 200];
        let out = resample_to_16k(&samples, 8_000);
        assert!((399..=401).contains(&out.len()), "got {}", out.len());
    }

    #[test]
    fn downmix_mono_input_is_noop() {
        let mono = vec![0.5, -0.5, 0.25];
        assert_eq!(downmix_to_mono(&mono, 1), mono);
    }

    #[test]
    fn downmix_stereo_averages_interleaved_frames() {
        // L/R interleaved: (1+3)/2=2, (2+4)/2=3, (0+6)/2=3.
        let stereo = vec![1.0, 3.0, 2.0, 4.0, 0.0, 6.0];
        assert_eq!(downmix_to_mono(&stereo, 2), vec![2.0, 3.0, 3.0]);
    }

    #[test]
    fn downmix_5_1_averages_across_six_channels() {
        // Two frames at 6 channels each. Frame 1: all
        // 1.0 → average 1.0. Frame 2: 0,1,2,3,4,5 →
        // average 2.5.
        let surround = vec![
            1.0, 1.0, 1.0, 1.0, 1.0, 1.0, // frame 1
            0.0, 1.0, 2.0, 3.0, 4.0, 5.0, // frame 2
        ];
        assert_eq!(downmix_to_mono(&surround, 6), vec![1.0, 2.5]);
    }

    #[test]
    fn downmix_drops_short_trailing_frame() {
        // chunks_exact semantic.
        let stereo = vec![1.0, 3.0, 5.0]; // 1.5 frames
        assert_eq!(downmix_to_mono(&stereo, 2), vec![2.0]);
    }
}
