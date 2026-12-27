//! `[voice]` as the voice crate takes it.

use aivyx_config::VoiceOptions;
use aivyx_voice::{VoiceChannelConfig, VoiceImageConfig, VoiceVadConfig};
use std::collections::BTreeMap;

/// Refuses an engine this build doesn't have, rather than use another.
pub fn check_engines(v: &VoiceOptions) -> Result<(), String> {
    for (key, value, only) in [
        ("asr_engine", v.asr_engine.as_deref(), "whisper-rs"),
        ("tts_engine", v.tts_engine.as_deref(), "kokoro"),
    ] {
        if let Some(other) = value.filter(|value| *value != only) {
            return Err(format!(
                "voice: `{key} = {other:?}` under [voice] is not supported; the only engine is \
                 {only:?} (or leave it out)"
            ));
        }
    }
    Ok(())
}

pub fn channel_config(v: &VoiceOptions) -> VoiceChannelConfig {
    let base = VoiceChannelConfig::default();
    let headers = |from: &BTreeMap<String, aivyx_capability::display::SecretString>| {
        from.iter().map(|(k, v)| (k.clone(), v.expose().to_string())).collect()
    };
    VoiceChannelConfig {
        input_device: v.input_device.clone(),
        output_device: v.output_device.clone(),
        vad: VoiceVadConfig {
            threshold_rms: v.vad.threshold_rms.unwrap_or(base.vad.threshold_rms),
            dwell_secs: v.vad.dwell_secs.unwrap_or(base.vad.dwell_secs),
            min_speech_secs: v.vad.min_speech_secs.unwrap_or(base.vad.min_speech_secs),
            max_capture_secs: v.vad.max_capture_secs.unwrap_or(base.vad.max_capture_secs),
            frame_secs: v.vad.frame_secs.unwrap_or(base.vad.frame_secs),
            poll_interval_ms: v.vad.poll_interval_ms.unwrap_or(base.vad.poll_interval_ms),
        },
        image: VoiceImageConfig {
            size_cap_mb: v.image.size_cap_mb.unwrap_or(base.image.size_cap_mb),
            url_timeout_secs: v.image.url_timeout_secs.unwrap_or(base.image.url_timeout_secs),
            head_precheck: v.image.head_precheck.unwrap_or(base.image.head_precheck),
            url_headers: headers(&v.image.url_headers),
            url_header_presets: v
                .image
                .url_header_presets
                .iter()
                .map(|(name, preset)| (name.clone(), headers(preset)))
                .collect(),
            url_retry_count: v.image.url_retry_count.unwrap_or(base.image.url_retry_count),
            url_retry_backoff_ms: v
                .image
                .url_retry_backoff_ms
                .unwrap_or(base.image.url_retry_backoff_ms),
            url_read_stall_secs: v
                .image
                .url_read_stall_secs
                .unwrap_or(base.image.url_read_stall_secs),
            url_retry_jitter_ms: v
                .image
                .url_retry_jitter_ms
                .unwrap_or(base.image.url_retry_jitter_ms),
        },
        abort_requires_double_enter: v.abort_requires_double_enter,
        abort_double_enter_window_ms: v
            .abort_double_enter_window_ms
            .unwrap_or(base.abort_double_enter_window_ms),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> VoiceOptions {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn what_the_config_says_reaches_the_loop() {
        let config = channel_config(&read(
            "output_device = \"USB\"\nabort_requires_double_enter = true\n\
             [vad]\nthreshold_rms = 0.02\n\
             [image]\nsize_cap_mb = 3\n[image.url_header_presets.work]\nX-Key = \"k\"\n",
        ));
        assert_eq!(config.output_device.as_deref(), Some("USB"));
        assert!(config.abort_requires_double_enter);
        assert_eq!(config.abort_double_enter_window_ms, 800);
        assert_eq!((config.vad.threshold_rms, config.vad.dwell_secs), (0.02, 1.5));
        assert_eq!((config.image.size_cap_mb, config.image.url_timeout_secs), (3, 30));
        assert_eq!(config.image.url_header_presets["work"]["X-Key"], "k");
    }

    #[test]
    fn an_engine_that_is_not_built_in_is_refused_by_name() {
        assert!(check_engines(&read("asr_engine = \"whisper-rs\"\ntts_engine = \"kokoro\"")).is_ok());
        for (text, key) in [("asr_engine = \"whisper-cpp-plus\"", "asr_engine"), ("tts_engine = \"piper\"", "tts_engine")] {
            let error = check_engines(&read(text)).unwrap_err();
            assert!(error.contains(key), "{error}");
        }
    }
}
