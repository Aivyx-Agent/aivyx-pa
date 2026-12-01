//! A26 — the channel a tool sees while a secret's value is in its input.
//!
//! A tool that streams (`web.fetch`, the tool-process proxy) writes to the
//! turn's channel mid-call, before the turn loop can scrub its final output.
//! For a call that used secrets the tool gets this wrapper instead: raw
//! output chunks are withheld, status and text are scrubbed. The final
//! outcome still reaches the model, scrubbed, as before.

use async_trait::async_trait;

use crate::{
    Approval, ApprovalRequest, CancellationToken, ChannelContext, ChannelError, ChannelPlatform,
    SessionId, StreamEvent, TurnOutcome,
};

pub struct SecretGuardChannel<'a> {
    inner: &'a dyn ChannelContext,
    scrubber: &'a aivyx_secrets::Scrubber,
}

impl<'a> SecretGuardChannel<'a> {
    pub fn new(inner: &'a dyn ChannelContext, scrubber: &'a aivyx_secrets::Scrubber) -> Self {
        Self { inner, scrubber }
    }
}

#[async_trait]
impl ChannelContext for SecretGuardChannel<'_> {
    fn channel_name(&self) -> &str {
        self.inner.channel_name()
    }
    fn platform(&self) -> ChannelPlatform {
        self.inner.platform()
    }
    fn trust_tier(&self) -> aivyx_capability::TrustTier {
        self.inner.trust_tier()
    }
    fn session_id(&self) -> SessionId {
        self.inner.session_id()
    }

    async fn stream_event(&self, event: StreamEvent<'_>) -> Result<(), ChannelError> {
        match event {
            // Raw chunks can't be scrubbed reliably (a value can straddle two
            // of them), so they are withheld; the scrubbed final output
            // reaches the model and the audit record as usual.
            StreamEvent::ToolOutput { .. } => Ok(()),
            // Attachment bytes can't be scrubbed either.
            StreamEvent::Attachment { .. } => Ok(()),
            StreamEvent::Status(s) => {
                let s = self.scrubber.scrub_str(s);
                self.inner.stream_event(StreamEvent::Status(&s)).await
            }
            StreamEvent::Text(s) => {
                let s = self.scrubber.scrub_str(s);
                self.inner.stream_event(StreamEvent::Text(&s)).await
            }
            other => self.inner.stream_event(other).await,
        }
    }
    async fn finalize(&self, outcome: &TurnOutcome) -> Result<(), ChannelError> {
        self.inner.finalize(outcome).await
    }
    fn cancellation_token(&self) -> CancellationToken {
        self.inner.cancellation_token()
    }
    async fn request_approval(&self, request: &ApprovalRequest) -> Approval {
        self.inner.request_approval(request).await
    }
    fn asks_for_approval(&self, request: &ApprovalRequest) -> bool {
        self.inner.asks_for_approval(request)
    }
    fn session_partition(&self) -> Option<String> {
        self.inner.session_partition()
    }
    fn capability_ceiling(&self) -> Option<crate::CapabilitySet> {
        self.inner.capability_ceiling()
    }
    fn confirm_every_action(&self) -> bool {
        self.inner.confirm_every_action()
    }
    fn reset_cancellation(&self) {
        self.inner.reset_cancellation()
    }
    fn cancel_inflight(&self) {
        self.inner.cancel_inflight()
    }
    fn secret_scrubber(&self) -> Option<&aivyx_secrets::Scrubber> {
        Some(self.scrubber)
    }
    fn scrub_tool_log(&self, line: &str) -> String {
        self.scrubber.scrub_str(&self.inner.scrub_tool_log(line))
    }
}
