//! Talking with the assistant: what listens, what speaks, and how to start it.
//! The microphone and the speakers belong to a program on this machine, so this
//! page sets it up and never hears a thing.

use aivyx_ipc::protocol::{FrontendMessage, QueryPayload, VoiceSettingsSnapshot};
use aivyx_line::visible;
use dioxus::prelude::*;

use crate::form::{TextRow, filled, number};
use crate::slip::{Slip, Tone};
use crate::{Sender, UNSET_OPTION, select_value, stored_value};

#[derive(Debug, Clone, Default, PartialEq)]
struct VoiceText {
    asr_engine: String,
    asr_model_path: String,
    asr_language: String,
    asr_beam_size: String,
    tts_engine: String,
    tts_model_dir: String,
    tts_voice_name: String,
    tts_speed: String,
    input_device: String,
    output_device: String,
}

#[derive(Clone, Default, PartialEq)]
pub struct VoiceState {
    snapshot: Option<VoiceSettingsSnapshot>,
    text: Option<VoiceText>,
    saving: bool,
    saved: bool,
    trouble: Option<String>,
}

const GET: &str = "mc-voice-get";
const SET: &str = "mc-voice-set";

impl VoiceState {
    pub fn on_settings(&mut self, snapshot: VoiceSettingsSnapshot) {
        self.snapshot = Some(snapshot);
    }

    pub fn on_saved(&mut self, snapshot: VoiceSettingsSnapshot) {
        *self = VoiceState { snapshot: Some(snapshot), saved: true, ..Default::default() };
    }

    pub fn failed(&mut self, why: String) {
        self.saving = false;
        self.trouble = Some(why);
    }

    /// The daemon is new or back: a save it was sent before, it won't answer.
    pub fn connected(&mut self) {
        self.saving = false;
    }
}

fn text_of(s: &VoiceSettingsSnapshot) -> VoiceText {
    let text = |v: &Option<String>| v.clone().unwrap_or_default();
    VoiceText {
        asr_engine: text(&s.asr_engine),
        asr_model_path: text(&s.asr_model_path),
        asr_language: text(&s.asr_language),
        asr_beam_size: s.asr_beam_size.map(|n| n.to_string()).unwrap_or_default(),
        tts_engine: text(&s.tts_engine),
        tts_model_dir: text(&s.tts_model_dir),
        tts_voice_name: text(&s.tts_voice_name),
        tts_speed: s.tts_speed.map(|n| n.to_string()).unwrap_or_default(),
        input_device: text(&s.input_device),
        output_device: text(&s.output_device),
    }
}

/// An empty field takes a setting out of the file, so a number that can't be
/// read must not pass for an empty one.
fn save_payload(t: &VoiceText) -> Result<QueryPayload, String> {
    let beams = filled(&t.asr_beam_size).map(|n| number(&n, "How many guesses it weighs")).transpose()?;
    let beams = beams.map(|n| u32::try_from(n).map_err(|_| "That is too many guesses.")).transpose()?;
    let speed = filled(&t.tts_speed).map(|n| n.parse::<f32>().ok().filter(|n| n.is_finite() && *n > 0.0).ok_or("The speed must be a number, such as 1.0.")).transpose()?;
    Ok(QueryPayload::SetVoice {
        asr_engine: filled(&t.asr_engine),
        tts_engine: filled(&t.tts_engine),
        asr_model_path: filled(&t.asr_model_path),
        asr_language: filled(&t.asr_language),
        asr_beam_size: beams,
        tts_model_dir: filled(&t.tts_model_dir),
        tts_voice_name: filled(&t.tts_voice_name),
        tts_speed: speed,
        input_device: filled(&t.input_device),
        output_device: filled(&t.output_device),
    })
}

/// How the files a part needs are doing.
fn files_words(files: &[&str]) -> (&'static str, Tone) {
    if files.contains(&"missing") {
        ("A file is missing", Tone::Failed)
    } else if files.iter().all(|f| *f == "present") {
        ("Ready", Tone::There)
    } else {
        ("Not set up", Tone::There)
    }
}

fn file_words(status: &str) -> &'static str {
    match status {
        "present" => "It is there.",
        "missing" => "There is no such file.",
        _ => "",
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Opened {
    Listens,
    Speaks,
    Sound,
    Start,
}

#[component]
pub fn VoicePanel() -> Element {
    let ws = use_context::<Sender>();
    let mut voice = use_context::<Signal<VoiceState>>();
    let mut open = use_signal(|| None::<Opened>);
    use_hook(|| {
        voice.write().trouble = None;
        ws.send(FrontendMessage::Query { id: GET.into(), payload: QueryPayload::GetVoiceSettings });
    });
    let mut toggle = move |what: Opened| {
        let next = if *open.peek() == Some(what) { None } else { Some(what) };
        open.set(next);
    };
    let is = move |what: Opened| open() == Some(what);
    let st = voice.read().clone();
    let trouble = rsx! {
        if let Some(why) = st.trouble.clone() {
            p { class: "notice err", role: "alert", {visible(&why).into_owned()} }
        }
    };
    let Some(snap) = st.snapshot.clone() else {
        return rsx! { section { class: "place", {trouble} if st.trouble.is_none() { p { class: "place-note", "Loading." } } } };
    };
    let saved = text_of(&snap);
    let t = st.text.clone().unwrap_or_else(|| saved.clone());
    let (base, sent) = (t.clone(), t.clone());
    let change = use_callback(move |edit: (fn(&mut VoiceText, String), String)| {
        let mut next = base.clone();
        edit.0(&mut next, edit.1);
        let mut v = voice.write();
        v.saved = false;
        v.trouble = None;
        v.text = Some(next).filter(|n| *n != saved);
    });
    let (hears, hears_tone) = files_words(&[&snap.asr_model_status]);
    let (speaks, speaks_tone) = files_words(&[&snap.tts_model_status, &snap.tts_voices_status]);
    let or = |text: &str, other: &str| if text.is_empty() { other.to_string() } else { text.to_string() };
    rsx! {
        section { class: "place",
            if st.saved {
                p { class: "notice", role: "status", "Saved. Start voice again to use it." }
            }
            {trouble}
            if st.text.is_some() {
                div { class: "name-form", role: "region", "aria-label": "Changes",
                    span { class: "grow", "Voice has changes that aren't saved." }
                    button {
                        class: "answer first", disabled: st.saving,
                        onclick: move |_| {
                            let mut v = voice.write();
                            match save_payload(&sent) {
                                Ok(payload) => {
                                    v.saving = true;
                                    v.trouble = None;
                                    ws.send(FrontendMessage::Query { id: SET.into(), payload });
                                }
                                Err(why) => v.trouble = Some(why),
                            }
                        },
                        "Save"
                    }
                    button { class: "answer", disabled: st.saving, onclick: move |_| { let mut v = voice.write(); v.text = None; v.trouble = None; }, "Put it back" }
                }
            }
            ol { class: "strips", "aria-label": "Voice",
                Slip {
                    kind: "listens", title: format!("Listens with {}", or(&t.asr_engine, "whisper-rs")), status: hears, tone: hears_tone,
                    open: is(Opened::Listens), press: move |_| toggle(Opened::Listens),
                    div { class: "page", div { class: "page-main", div { class: "form",
                        TextRow { id: "v-model", label: "Whisper model", value: t.asr_model_path.clone(), example: "/path/to/ggml-model.bin", help: file_words(&snap.asr_model_status), on: move |v| change((|t, v| t.asr_model_path = v, v)) }
                        TextRow { id: "v-language", label: "Language", value: t.asr_language.clone(), example: "en, or auto", on: move |v| change((|t, v| t.asr_language = v, v)) }
                        TextRow { id: "v-beams", label: "Guesses weighed", value: t.asr_beam_size.clone(), example: "5", help: "More is slower, and a little more exact.", on: move |v| change((|t, v| t.asr_beam_size = v, v)) }
                        div { class: "field-row",
                            label { r#for: "v-asr", "Engine" }
                            select {
                                id: "v-asr", class: "input", value: select_value(&t.asr_engine), onchange: move |e| change((|t, v| t.asr_engine = v, stored_value(e.value()))),
                                option { value: UNSET_OPTION, selected: t.asr_engine.is_empty(), "The usual one, whisper-rs" }
                                for engine in ["whisper-rs", "whisper-cpp-plus"] {
                                    option { value: "{engine}", selected: t.asr_engine == engine, "{engine}" }
                                }
                            }
                        }
                    } } }
                }
                Slip {
                    kind: "speaks", title: format!("Speaks as {}", or(&t.tts_voice_name, "af_heart")), status: speaks, tone: speaks_tone,
                    open: is(Opened::Speaks), press: move |_| toggle(Opened::Speaks),
                    div { class: "page", div { class: "page-main", div { class: "form",
                        TextRow { id: "v-dir", label: "Kokoro folder", value: t.tts_model_dir.clone(), example: "/path/to/kokoro", help: "It holds the .onnx file and the voices .bin file.", on: move |v| change((|t, v| t.tts_model_dir = v, v)) }
                        if snap.tts_model_status == "missing" {
                            p { class: "trouble", "The .onnx file isn't there." }
                        }
                        if snap.tts_voices_status == "missing" {
                            p { class: "trouble", "The voices .bin file isn't there." }
                        }
                        TextRow { id: "v-voice", label: "Voice", value: t.tts_voice_name.clone(), example: "af_heart", on: move |v| change((|t, v| t.tts_voice_name = v, v)) }
                        TextRow { id: "v-speed", label: "Speed", value: t.tts_speed.clone(), example: "1.0", on: move |v| change((|t, v| t.tts_speed = v, v)) }
                        div { class: "field-row",
                            label { r#for: "v-tts", "Engine" }
                            select {
                                id: "v-tts", class: "input", value: select_value(&t.tts_engine), onchange: move |e| change((|t, v| t.tts_engine = v, stored_value(e.value()))),
                                option { value: UNSET_OPTION, selected: t.tts_engine.is_empty(), "The usual one, kokoro" }
                                option { value: "kokoro", selected: t.tts_engine == "kokoro", "kokoro" }
                            }
                        }
                    } } }
                }
                Slip {
                    kind: "sound", title: if t.input_device.is_empty() && t.output_device.is_empty() { "Uses your usual microphone and speakers" } else { "Uses the microphone and speakers you chose" }, tone: Tone::There,
                    open: is(Opened::Sound), press: move |_| toggle(Opened::Sound),
                    div { class: "page", div { class: "page-main", div { class: "form",
                        TextRow { id: "v-in", label: "Microphone", value: t.input_device.clone(), example: "The usual one", on: move |v| change((|t, v| t.input_device = v, v)) }
                        TextRow { id: "v-out", label: "Speakers", value: t.output_device.clone(), example: "The usual ones", on: move |v| change((|t, v| t.output_device = v, v)) }
                    } } }
                }
                Slip {
                    kind: "start", title: "Start talking", tone: Tone::There, open: is(Opened::Start), press: move |_| toggle(Opened::Start),
                    div { class: "page", div { class: "page-main",
                        p { "Voice runs in a terminal on this machine, not in the browser, and what you say stays here. Start it with:" }
                        pre { "aivyx-pa --channel voice" }
                    } }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_that_cant_be_read_doesnt_clear_the_setting() {
        let t = VoiceText { asr_beam_size: "5".into(), tts_speed: "1.1".into(), ..Default::default() };
        assert!(matches!(save_payload(&t), Ok(QueryPayload::SetVoice { asr_beam_size: Some(5), asr_engine: None, .. })));
        assert!(save_payload(&VoiceText { asr_beam_size: "five".into(), ..t.clone() }).is_err());
        for speed in ["fast", "0", "-1", "NaN"] {
            assert!(save_payload(&VoiceText { tts_speed: speed.into(), ..t.clone() }).is_err(), "{speed}");
        }
        assert!(matches!(save_payload(&VoiceText::default()), Ok(QueryPayload::SetVoice { asr_beam_size: None, tts_speed: None, .. })));
    }

    #[test]
    fn a_missing_file_is_a_failure_and_an_unset_one_isnt() {
        assert_eq!(files_words(&["present", "missing"]), ("A file is missing", Tone::Failed));
        assert_eq!(files_words(&["present", "present"]), ("Ready", Tone::There));
        assert_eq!(files_words(&["unset"]), ("Not set up", Tone::There));
    }

    #[test]
    fn a_refused_save_keeps_the_text() {
        let mut v = VoiceState { text: Some(VoiceText::default()), saving: true, ..Default::default() };
        v.failed("no".into());
        assert!(v.text.is_some() && !v.saving && v.trouble.is_some());
    }
}
