//! `VoiceChannel`: the turn's side of the voice loop. It hands the reply's
//! text to the loop as it streams and carries the loop's cancellation.

use std::sync::Mutex;

use aivyx_core::{
    CancellationToken, ChannelContext, ChannelError, ChannelPlatform, SessionId, StreamEvent,
    TurnOutcome,
};

use crate::attach::VoiceImageConfig;
use crate::silence_detector::VoiceVadConfig;

type TextSinkFn = Box<dyn Fn(&str) + Send + Sync>;

/// How the loop behaves: the part of `[voice]` that isn't about the engines.
#[derive(Debug, Clone)]
pub struct VoiceChannelConfig {
    /// The microphone's name; `None` is the system's default.
    pub input_device: Option<String>,
    /// The speaker's name; `None` is the system's default.
    pub output_device: Option<String>,
    pub vad: VoiceVadConfig,
    pub image: VoiceImageConfig,
    /// Stopping a reply takes two presses of Enter within
    /// `abort_double_enter_window_ms`.
    pub abort_requires_double_enter: bool,
    pub abort_double_enter_window_ms: u64,
}

impl Default for VoiceChannelConfig {
    fn default() -> Self {
        Self {
            input_device: None,
            output_device: None,
            vad: VoiceVadConfig::default(),
            image: VoiceImageConfig::default(),
            abort_requires_double_enter: false,
            abort_double_enter_window_ms: 800,
        }
    }
}

/// `ChannelContext` for one voice session.
pub struct VoiceChannel {
    session: SessionId,
    config: VoiceChannelConfig,
    /// Rotated before each turn, so a stopped turn doesn't stop the next.
    token: Mutex<CancellationToken>,
    text_sink: Mutex<Option<TextSinkFn>>,
    /// Attached with `/image`, for the next message.
    pending_images: Mutex<Vec<(String, Vec<u8>)>>,
}

impl VoiceChannel {
    pub fn new(config: VoiceChannelConfig) -> Self {
        VoiceChannel {
            session: SessionId::new(),
            config,
            token: Mutex::new(CancellationToken::new()),
            text_sink: Mutex::new(None),
            pending_images: Mutex::new(Vec::new()),
        }
    }

    /// Send the reply's text to `sink`, until [`clear_text_sink`](Self::clear_text_sink).
    pub fn set_text_sink(&self, sink: impl Fn(&str) + Send + Sync + 'static) {
        *self.text_sink.lock().expect("text_sink poisoned") = Some(Box::new(sink));
    }

    pub fn clear_text_sink(&self) {
        *self.text_sink.lock().expect("text_sink poisoned") = None;
    }

    pub fn append_pending_image(&self, media_type: String, data: Vec<u8>) {
        self.pending_images.lock().expect("pending_images poisoned").push((media_type, data));
    }

    pub fn take_pending_images(&self) -> Vec<(String, Vec<u8>)> {
        std::mem::take(&mut *self.pending_images.lock().expect("pending_images poisoned"))
    }

    pub fn config(&self) -> &VoiceChannelConfig {
        &self.config
    }
}

#[async_trait::async_trait]
impl ChannelContext for VoiceChannel {
    fn channel_name(&self) -> &str {
        "aivyx-voice"
    }

    fn platform(&self) -> ChannelPlatform {
        ChannelPlatform::Voice
    }

    /// The operator's own machine, like the terminal.
    fn trust_tier(&self) -> aivyx_capability::TrustTier {
        aivyx_capability::TrustTier::Trusted
    }

    fn session_id(&self) -> SessionId {
        self.session
    }

    /// Only the reply's text; tool calls happen silently.
    async fn stream_event(&self, event: StreamEvent<'_>) -> Result<(), ChannelError> {
        if let StreamEvent::Text(text) = event
            && let Some(sink) = self.text_sink.lock().expect("text_sink poisoned").as_ref()
        {
            sink(text);
        }
        Ok(())
    }

    /// The loop reads the outcome the turn returns.
    async fn finalize(&self, _outcome: &TurnOutcome) -> Result<(), ChannelError> {
        Ok(())
    }

    fn cancellation_token(&self) -> CancellationToken {
        self.token.lock().expect("token mutex poisoned").clone()
    }

    fn reset_cancellation(&self) {
        *self.token.lock().expect("token mutex poisoned") = CancellationToken::new();
    }

    fn cancel_inflight(&self) {
        self.token.lock().expect("token mutex poisoned").cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn voice_channel_reports_correct_identity() {
        let ch = VoiceChannel::new(VoiceChannelConfig::default());
        assert_eq!(ch.channel_name(), "aivyx-voice");
        assert_eq!(ch.platform(), ChannelPlatform::Voice);
        assert_eq!(ch.trust_tier(), aivyx_capability::TrustTier::Trusted);
        assert_eq!(ch.session_id(), ch.session_id());
    }

    #[test]
    fn cancel_inflight_then_reset_yields_fresh_token() {
        let ch = VoiceChannel::new(VoiceChannelConfig::default());
        let stale = ch.cancellation_token();
        ch.cancel_inflight();
        assert!(stale.is_cancelled());
        ch.reset_cancellation();
        assert!(!ch.cancellation_token().is_cancelled());
        assert!(stale.is_cancelled());
    }

    #[tokio::test]
    async fn text_goes_to_the_sink_while_there_is_one() {
        let ch = VoiceChannel::new(VoiceChannelConfig::default());
        let got = Arc::new(Mutex::new(String::new()));
        let into = Arc::clone(&got);
        ch.set_text_sink(move |s| into.lock().unwrap().push_str(s));
        ch.stream_event(StreamEvent::Text("Hello")).await.unwrap();
        ch.stream_event(StreamEvent::Status("thinking")).await.unwrap();
        ch.clear_text_sink();
        ch.stream_event(StreamEvent::Text(" gone")).await.unwrap();
        assert_eq!(*got.lock().unwrap(), "Hello");
    }

    #[test]
    fn attachments_are_taken_once_in_order() {
        let ch = VoiceChannel::new(VoiceChannelConfig::default());
        ch.append_pending_image("image/png".into(), vec![1]);
        ch.append_pending_image("image/gif".into(), vec![2]);
        let taken: Vec<_> = ch.take_pending_images().into_iter().map(|(t, _)| t).collect();
        assert_eq!(taken, ["image/png", "image/gif"]);
        assert!(ch.take_pending_images().is_empty());
    }
}
