//! # aivyx-voice
//!
//! Talking to the agent: `aivyx-pa --channel voice`, in a build with the
//! `channel-voice-full` feature.
//!
//! - [`session`]: the loop. Record until the speaker pauses, transcribe, run
//!   the turn, and read the reply aloud sentence by sentence while it is
//!   still being written.
//! - [`asr`]: speech to text. Whisper, behind `asr-whisper-rs`.
//! - [`tts`]: text to speech. Kokoro, behind `tts-kokoro` (Apache/MIT; see
//!   docs/TIMBRE.md).
//! - [`devices`]: this machine's microphone and speaker.
//! - [`speech_text`]: from the Markdown of a reply to what is read out.
//! - `attach`: `/image`, a picture or document to go with the next message.
//!
//! Both engines run in this process: no audio, and no text to or from them,
//! leaves the machine. There is no wake word.

pub mod asr;
mod attach;
pub mod channel;
pub mod devices;
pub mod session;
pub mod silence_detector;
pub mod speech_text;
pub mod tts;

pub use channel::{VoiceChannel, VoiceChannelConfig};
pub use session::{VoiceImageConfig, VoiceSessionError, run_voice_loop};
pub use silence_detector::VoiceVadConfig;
