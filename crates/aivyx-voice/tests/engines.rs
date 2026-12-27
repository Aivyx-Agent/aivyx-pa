//! The two real engines, back to back: a sentence is spoken by Kokoro and
//! read back by Whisper. Needs the model files, so it runs on request:
//!
//! ```sh
//! AIVYX_VOICE_WHISPER=…/ggml-base.en.bin AIVYX_VOICE_KOKORO=…/kokoro \
//!   cargo test -p aivyx-voice --features recommended-voice --test engines -- --ignored
//! ```
#![cfg(feature = "recommended-voice")]

use aivyx_voice::asr::whisper_rs::WhisperRsEngine;
use aivyx_voice::asr::{AsrConfig, AsrEngine, AsrError, resample_to_16k};
use aivyx_voice::tts::TtsEngine;
use aivyx_voice::tts::kokoro::{KokoroEngine, KokoroTtsConfig};

fn model(var: &str) -> std::path::PathBuf {
    std::env::var_os(var).unwrap_or_else(|| panic!("set {var}")).into()
}

fn whisper(language: &str) -> Result<WhisperRsEngine, AsrError> {
    WhisperRsEngine::new(AsrConfig {
        model_path: Some(model("AIVYX_VOICE_WHISPER")),
        language: Some(language.into()),
        beam_size: None,
    })
}

#[tokio::test]
#[ignore = "needs the model files"]
async fn what_is_said_is_understood() {
    let kokoro = KokoroEngine::new(KokoroTtsConfig::new(model("AIVYX_VOICE_KOKORO"))).unwrap();
    let whisper = whisper("en").unwrap();

    // The loop must be able to look at the keyboard while an engine works.
    let ticks = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = ticks.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });

    let audio = kokoro.synthesize("Please remind me to water the plants on Friday.").await.unwrap();
    assert!((1.0..6.0).contains(&audio.duration_secs()), "{}", audio.duration_secs());
    let heard = whisper.transcribe(&resample_to_16k(&audio.samples, audio.sample_rate)).await.unwrap();
    println!("heard: {heard} ({} ticks)", ticks.load(std::sync::atomic::Ordering::Relaxed));
    assert!(heard.to_lowercase().contains("water the plants on friday"), "{heard}");
    assert!(ticks.load(std::sync::atomic::Ordering::Relaxed) > 10, "an engine held the runtime");

    // Silence is nobody speaking, not a message.
    let mut noise = 1u32;
    let hiss = (0..32_000).map(|_| {
        noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (noise as f32 / u32::MAX as f32 - 0.5) * 0.004
    });
    for quiet in [vec![0.0; 32_000], hiss.collect::<Vec<f32>>()] {
        let nothing = whisper.transcribe(&quiet).await;
        assert!(matches!(nothing, Err(AsrError::Empty)), "{nothing:?}");
    }
}

#[test]
#[ignore = "needs the model files"]
fn a_setting_the_engine_cannot_use_is_named() {
    let error = |e: Result<WhisperRsEngine, AsrError>| e.err().expect("refused").to_string();
    assert!(error(whisper("klingon")).contains("asr_language"));
    assert!(whisper("auto").is_ok());
    let config = KokoroTtsConfig::new(model("AIVYX_VOICE_KOKORO"));
    let speed = KokoroEngine::new(config.clone().with_speed(0.0)).err().expect("refused").to_string();
    assert!(speed.contains("tts_speed"), "{speed}");
    let voice = KokoroEngine::new(config.with_voice("nobody")).err().expect("refused").to_string();
    assert!(voice.contains("af_heart"), "{voice}");
}
