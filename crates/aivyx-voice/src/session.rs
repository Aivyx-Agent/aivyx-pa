//! The voice loop: record, transcribe, answer, read the answer aloud.
//!
//! Everything runs in one task. Typed lines are listened to in every phase,
//! so Enter and `quit` work while recording, thinking and speaking; the
//! speech engines do their work on blocking threads, so they never hold the
//! loop up. The microphone, the speaker and the terminal are passed in
//! ([`AudioDevices`], a line channel, a print function), which is what makes
//! the loop testable without any of them.

use std::sync::Arc;
use std::time::Duration;

use aivyx_core::{
    Agent, ChannelContext, ContentPart, Message, MessageContent, MessageId, MessageOrigin,
    TurnOutcome,
};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::asr::{AsrEngine, AsrError};
use crate::channel::VoiceChannel;
use crate::speech_text::SpeechText;
use crate::tts::{TtsAudio, TtsEngine, TtsError};

pub use crate::attach::VoiceImageConfig;

/// What ends the voice loop with an error. A microphone or speaker that
/// fails doesn't: the loop says so and asks again.
#[derive(Debug, Error)]
pub enum VoiceSessionError {
    #[error("configuration: {0}")]
    Config(String),
}

/// What the microphone has heard since recording started.
#[derive(Debug, Clone, Copy, Default)]
pub struct Heard {
    /// How long it has been recording.
    pub total: Duration,
    /// How much of that was louder than the silence threshold.
    pub speech: Duration,
    /// How long it has been quiet up to now.
    pub silence: Duration,
}

/// A microphone that is recording.
pub trait Mic {
    fn describe(&self) -> String;
    fn heard(&self) -> Heard;
    /// Stop, and give what was recorded as 16 kHz mono.
    fn finish(self: Box<Self>) -> Result<Vec<f32>, String>;
}

/// An open speaker. Dropping it silences it at once.
pub trait Speaker {
    /// Queue `audio` behind what is already playing.
    fn play(&self, audio: &TtsAudio) -> Result<(), String>;
    fn is_idle(&self) -> bool;
}

/// Where the loop gets its microphone and speaker.
pub trait AudioDevices {
    /// Open the microphone and start recording.
    fn record(&self) -> Result<Box<dyn Mic>, String>;
    fn speaker(&self) -> Result<Box<dyn Speaker>, String>;
}

/// Less than this above the threshold isn't speech: the click of the Enter
/// key that started the recording is.
const SPEECH_MIN: Duration = Duration::from_millis(100);

/// How long an aborted turn may take to wind down (a tool that is stopping)
/// before it is dropped.
const ABORT_GRACE: Duration = Duration::from_secs(5);

/// Talk with `agent` until `quit` or the end of input, with this machine's
/// microphone, speaker and terminal.
pub async fn run_voice_loop<A>(
    agent: Arc<A>,
    channel: Arc<VoiceChannel>,
    asr: Arc<dyn AsrEngine>,
    tts: Arc<dyn TtsEngine>,
) -> Result<(), VoiceSessionError>
where
    A: Agent + ?Sized + 'static,
{
    let (tx, rx) = mpsc::unbounded_channel();
    // A thread, not a task: a blocked read of stdin on the runtime would keep
    // the process alive after `quit` until one more Enter.
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let config = channel.config();
    let devices = crate::devices::SystemAudio::new(config);
    let out = |text: &str| {
        use std::io::Write;
        let mut err = std::io::stderr();
        let _ = err.write_all(text.as_bytes()).and_then(|()| err.flush());
    };
    VoiceLoop { agent: &*agent, channel: &channel, asr: &*asr, tts: &*tts, devices: &devices, out: &out }
        .run(&mut Lines { rx, open: true })
        .await
}

/// A typed line.
enum Typed {
    Enter,
    Quit,
    Image(String),
    Other,
}

impl Typed {
    fn read(line: &str) -> Typed {
        match line.trim() {
            "" => Typed::Enter,
            "quit" | "exit" | "/quit" | "/exit" => Typed::Quit,
            other => match other.strip_prefix("/image") {
                Some(args) if args.is_empty() || args.starts_with(' ') => {
                    Typed::Image(args.trim().to_string())
                }
                _ => Typed::Other,
            },
        }
    }
}

/// The lines typed so far and to come.
struct Lines {
    rx: mpsc::UnboundedReceiver<String>,
    open: bool,
}

impl Lines {
    /// The next line, or `Quit` once the input has ended.
    async fn next_or_end(&mut self) -> Typed {
        match self.rx.recv().await {
            Some(line) => Typed::read(&line),
            None => {
                self.open = false;
                Typed::Quit
            }
        }
    }

    /// The next line. Once the input has ended there is none, so what is
    /// under way runs to its end.
    async fn next(&mut self) -> Typed {
        if self.open {
            match self.rx.recv().await {
                Some(line) => return Typed::read(&line),
                None => self.open = false,
            }
        }
        std::future::pending().await
    }
}

/// Whether to go on after a phase.
#[derive(PartialEq)]
enum Then {
    Continue,
    Quit,
}

enum Recorded {
    Samples(Vec<f32>),
    Nothing,
    Quit,
}

struct VoiceLoop<'a, A: ?Sized> {
    agent: &'a A,
    channel: &'a VoiceChannel,
    asr: &'a dyn AsrEngine,
    tts: &'a dyn TtsEngine,
    devices: &'a dyn AudioDevices,
    out: &'a dyn Fn(&str),
}

impl<A: Agent + ?Sized> VoiceLoop<'_, A> {
    fn say(&self, text: &str) {
        (self.out)(&format!("[voice] {text}\n"));
    }

    async fn run(&self, lines: &mut Lines) -> Result<(), VoiceSessionError> {
        self.channel.config().vad.validate().map_err(VoiceSessionError::Config)?;
        (self.out)(
            "\naivyx-pa voice\n\
             \x20 Enter               start recording; pause, or press Enter again, to send\n\
             \x20 Enter mid-reply     stop the reply\n\
             \x20 /image <path>       attach a picture or document to what you say next\n\
             \x20 quit + Enter        leave (at any time)\n\n",
        );
        loop {
            (self.out)("[voice] press Enter to record (or `quit`, `/image <path>`): ");
            match lines.next_or_end().await {
                Typed::Quit => {
                    self.say("exiting.");
                    return Ok(());
                }
                Typed::Image(args) => self.attach(&args).await,
                Typed::Other => self.say("press Enter with nothing typed to start recording."),
                Typed::Enter => {
                    let then = match self.record(lines).await {
                        Recorded::Samples(samples) => self.answer(&samples, lines).await,
                        Recorded::Nothing => Then::Continue,
                        Recorded::Quit => Then::Quit,
                    };
                    if then == Then::Quit {
                        self.say("exiting.");
                        return Ok(());
                    }
                }
            }
        }
    }

    async fn attach(&self, args: &str) {
        match crate::attach::load(args, &self.channel.config().image).await {
            Ok((what, media_type, data)) => {
                self.say(&format!("attached: {what} ({} bytes, {media_type})", data.len()));
                self.channel.append_pending_image(media_type, data);
            }
            Err(reason) => self.say(&format!("/image: {reason}")),
        }
    }

    /// Record until the speaker pauses, presses Enter or hits the cap.
    async fn record(&self, lines: &mut Lines) -> Recorded {
        let vad = &self.channel.config().vad;
        let mic = match self.devices.record() {
            Ok(mic) => mic,
            Err(e) => {
                self.say(&format!("the microphone can't be used: {e}"));
                return Recorded::Nothing;
            }
        };
        self.say(&format!(
            "recording from {} — pause for {:.1}s or press Enter to send.",
            mic.describe(),
            vad.dwell_secs,
        ));
        let min = Duration::from_secs_f32(vad.min_speech_secs);
        let dwell = Duration::from_secs_f32(vad.dwell_secs);
        let max = Duration::from_secs_f32(vad.max_capture_secs);
        let mut by_hand = false;
        loop {
            tokio::select! {
                typed = lines.next_or_end() => match typed {
                    Typed::Enter => {
                        by_hand = true;
                        break;
                    }
                    Typed::Quit => return Recorded::Quit,
                    Typed::Image(args) => self.attach(&args).await,
                    Typed::Other => self.say("still recording; press Enter to send."),
                },
                () = tokio::time::sleep(Duration::from_millis(vad.poll_interval_ms)) => {
                    let heard = mic.heard();
                    if heard.total >= max {
                        self.say(&format!("{:.0}s is the most for one message; stopped.", vad.max_capture_secs));
                        break;
                    }
                    // A pause before the first word isn't the end of anything.
                    if heard.speech >= SPEECH_MIN && heard.total >= min && heard.silence >= dwell {
                        break;
                    }
                }
            }
        }
        let quiet = mic.heard().speech < SPEECH_MIN;
        match mic.finish() {
            Err(e) => self.say(&format!("the recording failed: {e}")),
            Ok(samples) if samples.is_empty() => self.say("nothing was recorded, try again."),
            // Sent by hand: the person knows they spoke, however softly.
            Ok(_) if quiet && !by_hand => self.say(
                "nothing louder than the background was heard. Check the microphone, or lower \
                 `threshold_rms` under [voice.vad].",
            ),
            Ok(samples) => return Recorded::Samples(samples),
        }
        Recorded::Nothing
    }

    async fn answer(&self, samples: &[f32], lines: &mut Lines) -> Then {
        let heard = {
            let mut transcribing = self.asr.transcribe(samples);
            loop {
                tokio::select! {
                    result = &mut transcribing => break result,
                    typed = lines.next() => match typed {
                        Typed::Quit => return Then::Quit,
                        Typed::Image(args) => self.attach(&args).await,
                        // A second Enter right after the one that ended the
                        // recording must not stop the reply.
                        Typed::Enter | Typed::Other => {}
                    },
                }
            }
        };
        let text = match heard {
            Ok(text) => text,
            Err(AsrError::Empty) => {
                self.say("no speech was recognised, try again.");
                return Then::Continue;
            }
            Err(e) => {
                self.say(&format!("{e}"));
                return Then::Continue;
            }
        };
        self.say(&format!("you said: {text}"));
        self.reply(self.message(text), lines).await
    }

    fn message(&self, text: String) -> Message {
        let attached = self.channel.take_pending_images();
        if attached.is_empty() {
            return Message::text(self.channel.session_id(), text);
        }
        let parts = std::iter::once(ContentPart::Text(text))
            .chain(attached.into_iter().map(|(kind, data)| crate::attach::content_part_for_attachment(kind, data)))
            .collect();
        Message {
            id: MessageId::new(),
            session_id: self.channel.session_id(),
            content: MessageContent::Mixed(parts),
            received_at: std::time::SystemTime::now(),
            origin: MessageOrigin::Operator,
        }
    }

    /// Run the turn; show the reply as it comes and read it aloud, sentence
    /// by sentence, behind it.
    async fn reply(&self, message: Message, lines: &mut Lines) -> Then {
        let config = self.channel.config();
        let window = Duration::from_millis(config.abort_double_enter_window_ms);
        let (chunk_tx, mut chunks) = mpsc::unbounded_channel::<String>();
        self.channel.set_text_sink(move |chunk| {
            let _ = chunk_tx.send(chunk.to_string());
        });
        self.channel.reset_cancellation();

        let (sentence_tx, sentences) = mpsc::unbounded_channel::<String>();
        let mut sentence_tx = Some(sentence_tx);
        let mut speech = Some(Box::pin(self.speak(sentences)));
        let mut turn = self.agent.turn(message, self.channel);
        let mut turn_over = false;
        let mut text = SpeechText::default();
        let mut shown = false;
        let mut first_press: Option<Instant> = None;

        let speak = |tx: &Option<mpsc::UnboundedSender<String>>, sentences: Vec<String>| {
            for sentence in sentences {
                if let Some(tx) = tx {
                    let _ = tx.send(sentence);
                }
            }
        };

        while !turn_over || speech.is_some() {
            tokio::select! {
                biased;
                typed = lines.next() => {
                    match typed {
                        Typed::Image(args) => {
                            self.attach(&args).await;
                            continue;
                        }
                        Typed::Other => {
                            self.say("press Enter with nothing typed to stop the reply.");
                            continue;
                        }
                        Typed::Enter if config.abort_requires_double_enter
                            && first_press.is_none_or(|at| at.elapsed() >= window) =>
                        {
                            first_press = Some(Instant::now());
                            self.say(&format!("press Enter again within {}ms to stop.", window.as_millis()));
                            continue;
                        }
                        Typed::Enter | Typed::Quit => {}
                    }
                    drop(speech.take()); // and the speaker with it: silence now
                    if !turn_over {
                        self.channel.cancel_inflight();
                        // The turn notes its own end when it is let finish.
                        let _ = tokio::time::timeout(ABORT_GRACE, &mut turn).await;
                    }
                    self.channel.clear_text_sink();
                    (self.out)("\n");
                    self.say("stopped.");
                    return if matches!(typed, Typed::Quit) { Then::Quit } else { Then::Continue };
                }
                Some(chunk) = chunks.recv(), if !turn_over => {
                    shown |= !chunk.trim().is_empty();
                    (self.out)(&chunk);
                    speak(&sentence_tx, text.push(&chunk));
                }
                outcome = &mut turn, if !turn_over => {
                    turn_over = true;
                    while let Ok(chunk) = chunks.try_recv() {
                        shown |= !chunk.trim().is_empty();
                        (self.out)(&chunk);
                        speak(&sentence_tx, text.push(&chunk));
                    }
                    // A reply that never streamed, or the note of a turn that
                    // was stopped for going in circles.
                    match &outcome {
                        TurnOutcome::Completed { final_message, .. } if !shown => {
                            (self.out)(final_message);
                            speak(&sentence_tx, text.push(final_message));
                        }
                        TurnOutcome::Looping { final_message, .. } => {
                            (self.out)(&format!("\n{final_message}"));
                            speak(&sentence_tx, text.push(&format!("\n{final_message}")));
                        }
                        _ => {}
                    }
                    (self.out)("\n");
                    speak(&sentence_tx, text.finish());
                    if let Some((detail, spoken)) = ending(&outcome) {
                        self.say(&detail);
                        speak(&sentence_tx, vec![spoken]);
                    }
                    sentence_tx = None;
                }
                () = async { speech.as_mut().expect("guarded").await }, if speech.is_some() => {
                    speech = None;
                }
            }
        }
        self.channel.clear_text_sink();
        Then::Continue
    }

    /// Read each sentence aloud in turn, until there are no more and the last
    /// one has been heard. A sentence that can't be synthesised is skipped;
    /// without a speaker the reply is only shown.
    async fn speak(&self, mut sentences: mpsc::UnboundedReceiver<String>) {
        let mut speaker: Option<Box<dyn Speaker>> = None;
        while let Some(sentence) = sentences.recv().await {
            let audio = match self.tts.synthesize(&sentence).await {
                Ok(audio) if !audio.is_empty() => audio,
                Ok(_) | Err(TtsError::Input(_)) => continue,
                Err(e) => {
                    self.say(&format!("a sentence couldn't be read aloud: {e}"));
                    continue;
                }
            };
            let played = match &speaker {
                Some(speaker) => speaker.play(&audio),
                None => self.devices.speaker().and_then(|new| speaker.insert(new).play(&audio)),
            };
            if let Err(e) = played {
                self.say(&format!("the speaker can't be used, so the reply is only shown: {e}"));
                return;
            }
        }
        if let Some(speaker) = speaker {
            while !speaker.is_idle() {
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            // What the sound card still holds.
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

/// How a turn that didn't simply finish ended: what is shown, and said.
fn ending(outcome: &TurnOutcome) -> Option<(String, String)> {
    let same = |text: String| Some((text.clone(), text));
    match outcome {
        TurnOutcome::Completed { .. } | TurnOutcome::Looping { .. } => None,
        TurnOutcome::Cancelled { .. } => same("The reply was cancelled.".into()),
        TurnOutcome::Escalated { reason, .. } => Some((
            format!("this needs your approval: {reason}"),
            "This needs your approval. The details are on the screen.".into(),
        )),
        TurnOutcome::TimedOut { elapsed, .. } => {
            same(format!("I ran out of time after {} seconds.", elapsed.as_secs()))
        }
        TurnOutcome::MaxStepsExceeded { max_steps, .. } => {
            same(format!("I stopped after {max_steps} steps without finishing."))
        }
        TurnOutcome::Failed(error) => Some((
            format!("the turn failed: {error}"),
            "Something went wrong. The details are on the screen.".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::VoiceChannelConfig;
    use aivyx_core::{AivyxError, StreamEvent};
    use async_trait::async_trait;
    use std::sync::Mutex;

    fn secs(s: f32) -> Duration {
        Duration::from_secs_f32(s)
    }

    /// A microphone whose `heard` steps through a script, then stays on the
    /// last entry; a speaker that plays each sentence until told it's done.
    #[derive(Default)]
    struct Devices {
        script: Vec<Heard>,
        no_mic: bool,
        no_speaker: bool,
        /// Playback never ends by itself.
        plays_on: bool,
        played: Arc<Mutex<Vec<usize>>>,
        speakers_open: Arc<Mutex<i32>>,
    }

    struct FakeMic(Vec<Heard>, Mutex<usize>);
    impl Mic for FakeMic {
        fn describe(&self) -> String {
            "a test".into()
        }
        fn heard(&self) -> Heard {
            let mut at = self.1.lock().unwrap();
            let heard = self.0.get(*at).or(self.0.last()).copied().unwrap_or_default();
            *at += 1;
            heard
        }
        fn finish(self: Box<Self>) -> Result<Vec<f32>, String> {
            Ok(vec![0.1; 1600])
        }
    }

    struct FakeSpeaker {
        played: Arc<Mutex<Vec<usize>>>,
        open: Arc<Mutex<i32>>,
        plays_on: bool,
    }
    impl Speaker for FakeSpeaker {
        fn play(&self, audio: &TtsAudio) -> Result<(), String> {
            self.played.lock().unwrap().push(audio.samples.len());
            Ok(())
        }
        fn is_idle(&self) -> bool {
            !self.plays_on
        }
    }
    impl Drop for FakeSpeaker {
        fn drop(&mut self) {
            *self.open.lock().unwrap() -= 1;
        }
    }

    impl AudioDevices for Devices {
        fn record(&self) -> Result<Box<dyn Mic>, String> {
            if self.no_mic {
                return Err("unplugged".into());
            }
            Ok(Box::new(FakeMic(self.script.clone(), Mutex::new(0))))
        }
        fn speaker(&self) -> Result<Box<dyn Speaker>, String> {
            if self.no_speaker {
                return Err("no output".into());
            }
            *self.speakers_open.lock().unwrap() += 1;
            Ok(Box::new(FakeSpeaker {
                played: self.played.clone(),
                open: self.speakers_open.clone(),
                plays_on: self.plays_on,
            }))
        }
    }

    struct Asr(Result<&'static str, ()>);
    #[async_trait]
    impl AsrEngine for Asr {
        async fn transcribe(&self, _: &[f32]) -> Result<String, AsrError> {
            if self.0 == Ok("slow") {
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
            self.0.map(str::to_string).map_err(|()| AsrError::Empty)
        }
    }

    /// One sample per byte, so what was played can be told apart; refuses a
    /// sentence with "bad" in it.
    struct Tts;
    #[async_trait]
    impl TtsEngine for Tts {
        async fn synthesize(&self, text: &str) -> Result<TtsAudio, TtsError> {
            if text.contains("bad") {
                return Err(TtsError::Synthesis("no".into()));
            }
            Ok(TtsAudio::new(vec![0.0; text.len()], 22_050))
        }
        fn native_sample_rate(&self) -> u32 {
            22_050
        }
    }

    #[derive(Default)]
    struct Script {
        chunks: Vec<&'static str>,
        outcome: Mutex<Option<TurnOutcome>>,
        /// Wait to be cancelled after the chunks.
        hangs: bool,
        got: Mutex<Vec<Message>>,
        saw_cancel: Mutex<bool>,
    }
    #[async_trait]
    impl Agent for Script {
        fn id(&self) -> aivyx_core::AgentId {
            aivyx_core::AgentId::new()
        }
        fn capabilities(&self) -> &aivyx_capability::CapabilitySet {
            static EMPTY: std::sync::OnceLock<aivyx_capability::CapabilitySet> = std::sync::OnceLock::new();
            EMPTY.get_or_init(aivyx_capability::CapabilitySet::empty)
        }
        async fn turn(&self, message: Message, channel: &dyn ChannelContext) -> TurnOutcome {
            self.got.lock().unwrap().push(message);
            for chunk in &self.chunks {
                let _ = channel.stream_event(StreamEvent::Text(chunk)).await;
                tokio::task::yield_now().await;
            }
            if self.hangs {
                channel.cancellation_token().cancelled().await;
                *self.saw_cancel.lock().unwrap() = true;
                return TurnOutcome::Cancelled { tool_calls_made: 0 };
            }
            self.outcome.lock().unwrap().take().unwrap_or(TurnOutcome::Completed {
                final_message: self.chunks.concat(),
                tool_calls_made: 0,
                duration: Duration::from_millis(1),
            })
        }
    }

    /// Someone who says a sentence and pauses.
    fn spoken() -> Vec<Heard> {
        vec![
            Heard { total: secs(1.0), speech: secs(0.8), silence: secs(0.0) },
            Heard { total: secs(3.0), speech: secs(1.2), silence: secs(1.6) },
        ]
    }

    /// Run the loop over `typed` (each line `ms` after the one before, on a
    /// clock that skips waiting), and give what was printed.
    async fn run(agent: &Script, devices: &Devices, config: VoiceChannelConfig, asr: Asr, typed: &[(u64, &str)]) -> String {
        let channel = VoiceChannel::new(config);
        let printed = Mutex::new(String::new());
        let out = |s: &str| printed.lock().unwrap().push_str(s);
        let (tx, rx) = mpsc::unbounded_channel();
        let typed: Vec<(u64, String)> = typed.iter().map(|(ms, l)| (*ms, l.to_string())).collect();
        tokio::spawn(async move {
            for (ms, line) in typed {
                tokio::time::sleep(Duration::from_millis(ms)).await;
                let _ = tx.send(line);
            }
        });
        let voice = VoiceLoop { agent, channel: &channel, asr: &asr, tts: &Tts, devices, out: &out };
        tokio::time::timeout(Duration::from_secs(600), voice.run(&mut Lines { rx, open: true }))
            .await
            .expect("the loop ends")
            .unwrap();
        printed.into_inner().unwrap()
    }

    fn talk() -> Devices {
        Devices { script: spoken(), ..Default::default() }
    }

    #[tokio::test(start_paused = true)]
    async fn a_spoken_message_is_answered_on_screen_and_aloud() {
        let agent = Script { chunks: vec!["Hello ", "there. How", " are you?"], ..Default::default() };
        let devices = talk();
        let printed = run(&agent, &devices, Default::default(), Asr(Ok("hi")), &[(0, ""), (9_000, "quit")]).await;
        assert!(printed.contains("you said: hi\nHello there. How are you?\n"), "{printed}");
        assert_eq!(*devices.played.lock().unwrap(), ["Hello there.".len(), "How are you?".len()]);
        assert_eq!(*devices.speakers_open.lock().unwrap(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn thinking_before_the_first_word_does_not_send_the_recording() {
        let agent = Script::default();
        // Quiet for five seconds, then a sentence and a pause.
        let mut script: Vec<Heard> = (1..50)
            .map(|i| Heard { total: secs(i as f32 / 10.0), speech: secs(0.03), silence: secs(i as f32 / 10.0) })
            .collect();
        script.extend(spoken());
        let devices = Devices { script, ..Default::default() };
        let printed = run(&agent, &devices, Default::default(), Asr(Ok("hi")), &[(0, ""), (20_000, "quit")]).await;
        assert_eq!(agent.got.lock().unwrap().len(), 1, "{printed}");
        let started = printed.matches("recording from").count();
        assert_eq!(started, 1, "{printed}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_recording_of_nothing_is_not_sent_unless_asked_to() {
        let quiet = |t: f32| Devices { script: vec![Heard { total: secs(t), speech: secs(0.0), silence: secs(t) }], ..Default::default() };
        let agent = Script::default();
        let printed = run(&agent, &quiet(31.0), Default::default(), Asr(Ok("you")), &[(0, ""), (9_000, "quit")]).await;
        assert!(printed.contains("threshold_rms"), "{printed}");
        assert!(agent.got.lock().unwrap().is_empty());
        run(&agent, &quiet(2.0), Default::default(), Asr(Ok("softly")), &[(0, ""), (500, ""), (9_000, "quit")]).await;
        assert_eq!(agent.got.lock().unwrap().len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn enter_stops_the_turn_and_the_sound() {
        let agent = Script { chunks: vec!["One. ", "Two. "], hangs: true, ..Default::default() };
        let devices = Devices { plays_on: true, ..talk() };
        let printed = run(&agent, &devices, Default::default(), Asr(Ok("hi")), &[(0, ""), (5_000, ""), (1_000, "quit")]).await;
        assert!(*agent.saw_cancel.lock().unwrap());
        assert!(printed.contains("stopped."), "{printed}");
        assert_eq!(*devices.speakers_open.lock().unwrap(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn enter_and_quit_work_while_a_finished_reply_is_still_being_read() {
        for (stop, exits) in [("", false), ("quit", true)] {
            let agent = Script { chunks: vec!["A long story. "], ..Default::default() };
            let devices = Devices { plays_on: true, ..talk() };
            let typed = [(0, ""), (5_000, stop), (1_000, "/image"), (1_000, "quit")];
            let printed = run(&agent, &devices, Default::default(), Asr(Ok("hi")), &typed).await;
            assert!(printed.contains("stopped."), "{printed}");
            assert_eq!(printed.contains("/image:"), !exits, "{printed}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn with_double_enter_one_press_is_not_enough() {
        let config = || VoiceChannelConfig { abort_requires_double_enter: true, ..Default::default() };
        let agent = Script { chunks: vec!["One. "], hangs: true, ..Default::default() };
        // Two presses far apart, then two close together.
        let typed = [(0, ""), (5_000, ""), (5_000, ""), (2_000, ""), (300, ""), (1_000, "quit")];
        let printed = run(&agent, &talk(), config(), Asr(Ok("hi")), &typed).await;
        assert_eq!(printed.matches("press Enter again within").count(), 3, "{printed}");
        assert_eq!(printed.matches("stopped.").count(), 1, "{printed}");
    }

    #[tokio::test(start_paused = true)]
    async fn the_end_of_the_input_lets_a_reply_finish() {
        for double in [false, true] {
            let config = VoiceChannelConfig { abort_requires_double_enter: double, ..Default::default() };
            let agent = Script { chunks: vec!["One. ", "Two."], ..Default::default() };
            let devices = talk();
            // The last line starts and ends the recording: input is over then.
            let printed = run(&agent, &devices, config, Asr(Ok("hi")), &[(0, ""), (150, "")]).await;
            assert_eq!(devices.played.lock().unwrap().len(), 2, "{printed}");
            assert!(printed.ends_with("exiting.\n"), "{printed}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn quit_while_recording_sends_nothing() {
        let agent = Script::default();
        let printed = run(&agent, &talk(), Default::default(), Asr(Ok("hi")), &[(0, ""), (50, "quit")]).await;
        assert!(agent.got.lock().unwrap().is_empty());
        assert!(printed.ends_with("exiting.\n"), "{printed}");
    }

    #[tokio::test(start_paused = true)]
    async fn quit_works_while_the_recording_is_being_understood() {
        let agent = Script::default();
        let printed = run(&agent, &talk(), Default::default(), Asr(Ok("slow")), &[(0, ""), (5_000, "quit")]).await;
        assert!(agent.got.lock().unwrap().is_empty(), "{printed}");
        assert!(printed.ends_with("exiting.\n"), "{printed}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_device_that_fails_does_not_end_the_program_or_hide_the_reply() {
        let agent = Script { chunks: vec!["One. ", "Two."], ..Default::default() };
        let no_mic = Devices { no_mic: true, ..Default::default() };
        let printed = run(&agent, &no_mic, Default::default(), Asr(Ok("hi")), &[(0, ""), (100, ""), (100, "quit")]).await;
        assert_eq!(printed.matches("unplugged").count(), 2, "{printed}");

        let mute = Devices { no_speaker: true, ..talk() };
        let printed = run(&agent, &mute, Default::default(), Asr(Ok("hi")), &[(0, ""), (9_000, "quit")]).await;
        assert!(printed.contains("Two."), "{printed}");
        assert_eq!(printed.matches("no output").count(), 1, "{printed}");
    }

    #[tokio::test(start_paused = true)]
    async fn one_bad_sentence_does_not_silence_the_rest() {
        let agent = Script { chunks: vec!["One. A bad one. Three."], ..Default::default() };
        let devices = talk();
        run(&agent, &devices, Default::default(), Asr(Ok("hi")), &[(0, ""), (9_000, "quit")]).await;
        assert_eq!(*devices.played.lock().unwrap(), [4, 6]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_turn_that_did_not_finish_says_so() {
        let failed = TurnOutcome::Failed(AivyxError::Internal("no model".into()));
        let asks = TurnOutcome::Escalated {
            reason: "delete notes.txt?".into(),
            pending_tool: aivyx_core::ToolId::new(),
            scope: None,
            tool_calls_made: 1,
        };
        for (outcome, expected) in [(failed, "no model"), (asks, "approval: delete notes.txt?")] {
            let agent = Script { outcome: Mutex::new(Some(outcome)), ..Default::default() };
            let devices = talk();
            let printed = run(&agent, &devices, Default::default(), Asr(Ok("hi")), &[(0, ""), (9_000, "quit")]).await;
            assert!(printed.contains(expected), "{printed}");
            assert_eq!(devices.played.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_reply_that_did_not_stream_is_shown_and_read() {
        let done = TurnOutcome::Completed {
            final_message: "All done.".into(),
            tool_calls_made: 0,
            duration: secs(1.0),
        };
        let agent = Script { outcome: Mutex::new(Some(done)), ..Default::default() };
        let devices = talk();
        let printed = run(&agent, &devices, Default::default(), Asr(Ok("hi")), &[(0, ""), (9_000, "quit")]).await;
        assert!(printed.contains("All done."), "{printed}");
        assert_eq!(*devices.played.lock().unwrap(), ["All done.".len()]);
    }

    #[tokio::test(start_paused = true)]
    async fn an_attachment_goes_with_the_next_message_only() {
        let file = std::env::temp_dir().join(format!("voice-attach-{}.png", std::process::id()));
        std::fs::write(&file, b"\x89PNG").unwrap();
        let agent = Script::default();
        let image = format!("/image {}", file.display());
        // One before recording, one while recording.
        let typed = [(0, image.as_str()), (10, ""), (20, image.as_str()), (9_000, ""), (9_000, "quit")];
        let printed = run(&agent, &talk(), Default::default(), Asr(Ok("look")), &typed).await;
        std::fs::remove_file(&file).unwrap();
        let got = agent.got.lock().unwrap();
        let parts: Vec<usize> = got
            .iter()
            .map(|m| match &m.content {
                MessageContent::Mixed(parts) => parts.len(),
                _ => 0,
            })
            .collect();
        assert_eq!(parts, [3, 0], "{printed}");
    }

    #[tokio::test(start_paused = true)]
    async fn silence_is_asked_again() {
        let agent = Script::default();
        let printed = run(&agent, &talk(), Default::default(), Asr(Err(())), &[(0, ""), (9_000, "quit")]).await;
        assert!(printed.contains("no speech was recognised"), "{printed}");
        assert!(agent.got.lock().unwrap().is_empty());
    }
}
