//! What a typed line means, before anything is sent, and the words the
//! program says about itself.

use std::time::{Duration, Instant};

pub(crate) struct Command {
    pub name: &'static str,
    /// What to type after it, if anything.
    pub args: Option<&'static str>,
    pub about: &'static str,
}

const fn command(name: &'static str, args: Option<&'static str>, about: &'static str) -> Command {
    Command { name, args, about }
}

pub(crate) const COMMANDS: &[Command] = &[
    command("/mission", Some("goal"), "Give a job to the team; it runs beside the conversation"),
    command("/record", None, "What was done, from the audit trail (/record older goes back)"),
    command("/image", Some("path, and what to ask about it"), "Send a picture from this machine"),
    command("/tools", None, "The tools it can use, and how often each has run"),
    command("/done", None, "Tick off the open reminder"),
    command("/snooze", None, "Put the open reminder off for an hour"),
    command("/models", None, "The models routing can choose from"),
    command("/model", Some("model id, or auto"), "Pin this conversation to a model"),
    command("/allow-shared", None, "Let the next message go to a shared model server"),
    command("/help", None, "Commands and keys"),
    command("/quit", None, "Leave; the daemon keeps running"),
];

const KEYS: &[(&str, &str)] = &[
    ("Enter", "send; with a folded strip open and nothing typed, unfold it"),
    ("Tab", "pick up the next strip that waits for you; complete a /command"),
    ("y / n", "on a yellow strip you picked up: sign it / send it back"),
    ("d", "on a yellow strip: send it back and say why"),
    ("a", "on a yellow strip: show the end of a long one"),
    ("Alt+Enter", "new line (Shift+Enter too, where the terminal tells them apart)"),
    ("Up / Down", "scroll the open strip, then open the next one (the mouse wheel too)"),
    ("Ctrl+Up/Down", "open the strip above or below at once"),
    ("PgUp / PgDn", "scroll the open strip a page"),
    ("Esc", "back to the reply; take back a queued message; stop the reply"),
    ("Ctrl+C", "stop a reply / quit when idle"),
    ("Ctrl+Q", "quit"),
];

const ABOUT: &str = "\
Yellow strips wait for you. When the reply itself waits for one, it takes the \
keyboard, and Enter or Esc means no. Any other has to be picked up with Tab first.";

pub(crate) fn help() -> String {
    let mut lines = vec![ABOUT.to_string(), String::new(), "Commands".into()];
    for c in COMMANDS {
        let args = c.args.map(|a| format!(" <{a}>")).unwrap_or_default();
        lines.push(format!("  {}{args}: {}", c.name, c.about));
    }
    lines.extend([String::new(), "Keys".into()]);
    lines.extend(KEYS.iter().map(|(key, what)| format!("  {key:<13} {what}")));
    lines.join("\n")
}

/// Shown while the line is empty.
pub(crate) const WELCOME: &[&str] = &[
    "Ask for something, for example:",
    "  \"what's on my calendar tomorrow?\"",
    "  \"remind me at four to call Sam\"",
    "What it needs you for waits on the red line, in yellow, until you sign it with y.",
    "/help lists commands and keys. Ctrl+C quits.",
];

/// What Enter should do with a message, as far as slash commands go.
#[derive(Debug, PartialEq)]
pub(crate) enum SlashInput {
    /// Not a command (no leading slash, or a path like `/etc/hosts`).
    Message,
    /// A known command, with what follows it.
    Command(&'static str, String),
    /// The start of exactly one command (`/he`): complete it rather than
    /// guess that it should run.
    Complete(&'static str),
    /// Looks like a command but isn't one; never sent to the model.
    Unknown(String),
}

pub(crate) fn classify_slash(text: &str) -> SlashInput {
    let text = text.trim();
    let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    // `/etc/hosts is wrong`: a path, so a message.
    if !word.strip_prefix('/').is_some_and(|name| !name.contains('/')) {
        return SlashInput::Message;
    }
    // Spellings the plain chat takes too.
    let word = match word {
        "/exit" => "/quit",
        "/allow-cloud" => "/allow-shared",
        word => word,
    };
    if let Some(c) = COMMANDS.iter().find(|c| c.name == word) {
        return SlashInput::Command(c.name, rest.trim().to_string());
    }
    let mut starting = COMMANDS.iter().filter(|c| c.name.starts_with(word));
    match (starting.next(), starting.next()) {
        (Some(only), None) if word == text => SlashInput::Complete(only.name),
        _ => SlashInput::Unknown(word.to_string()),
    }
}

/// The commands that fit what is typed, while it is still one word.
pub(crate) fn fitting(text: &str) -> Vec<&'static Command> {
    if !text.starts_with('/') || text.contains(char::is_whitespace) {
        return Vec::new();
    }
    COMMANDS.iter().filter(|c| c.name.starts_with(text)).collect()
}

/// Tab on a partly typed command: the command when only one fits (with a
/// space after it when it takes arguments), else as much as all that fit
/// share. `None` when nothing fits.
pub(crate) fn complete_slash(text: &str) -> Option<String> {
    match fitting(text).as_slice() {
        [] => None,
        [only] => Some(with_room(only.name)),
        [first, rest @ ..] => {
            let shared = rest.iter().fold(first.name, |shared, c| {
                let len = shared.bytes().zip(c.name.bytes()).take_while(|(a, b)| a == b).count();
                &shared[..len]
            });
            Some(shared.to_string())
        }
    }
}

/// The command's name, with a space after it when it takes arguments.
pub(crate) fn with_room(name: &str) -> String {
    let takes_args = COMMANDS.iter().any(|c| c.name == name && c.args.is_some());
    if takes_args { format!("{name} ") } else { name.to_string() }
}

/// An Enter this soon after the previous key was not typed by hand: it is a
/// line break inside a paste, from a terminal without bracketed paste.
const PASTE_KEY_GAP: Duration = Duration::from_millis(15);

pub(crate) fn enter_is_part_of_paste(previous_key: Option<Instant>, now: Instant) -> bool {
    previous_key.is_some_and(|at| now.saturating_duration_since(at) < PASTE_KEY_GAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_sorts_commands_from_messages() {
        let command = |name, rest: &str| SlashInput::Command(name, rest.into());
        assert_eq!(classify_slash("what's next?"), SlashInput::Message);
        assert_eq!(classify_slash("/etc/hosts has a typo"), SlashInput::Message);
        assert_eq!(classify_slash("/help"), command("/help", ""));
        assert_eq!(classify_slash("/mission  tidy up "), command("/mission", "tidy up"));
        assert_eq!(classify_slash("/exit"), command("/quit", ""));
        assert_eq!(classify_slash("  /he  "), SlashInput::Complete("/help"));
        // More than one fits, or there's more after the word: not a guess.
        assert_eq!(classify_slash("/m"), SlashInput::Unknown("/m".into()));
        assert_eq!(classify_slash("/he me"), SlashInput::Unknown("/he".into()));
        assert_eq!(classify_slash("/"), SlashInput::Unknown("/".into()));
    }

    #[test]
    fn tab_completes_one_command_or_what_several_share() {
        assert_eq!(complete_slash("/he").as_deref(), Some("/help"));
        assert_eq!(complete_slash("/mi").as_deref(), Some("/mission "));
        assert_eq!(complete_slash("/mo").as_deref(), Some("/model"));
        assert_eq!(complete_slash("/xyz"), None);
        assert_eq!(complete_slash("hello"), None);
        assert_eq!(complete_slash("/record older"), None);
    }

    #[test]
    fn only_an_enter_right_behind_another_key_counts_as_pasted() {
        let t0 = Instant::now();
        assert!(enter_is_part_of_paste(Some(t0), t0 + Duration::from_millis(2)));
        assert!(!enter_is_part_of_paste(Some(t0), t0 + Duration::from_millis(80)));
        assert!(!enter_is_part_of_paste(None, t0));
    }
}
