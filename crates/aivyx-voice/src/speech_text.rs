//! From the reply as it streams in to the sentences that are read aloud.
//!
//! A reply is written to be looked at: `**bold**`, lists, links, code. Read
//! out as it stands that is noise, so the marks go and code is only named (it
//! is on the screen).

/// What is said in place of a code block.
const CODE: &str = "There is some code here, shown on the screen.";

/// Words whose full stop doesn't end the sentence.
const ABBREVIATIONS: &[&str] =
    &["mr", "mrs", "ms", "dr", "prof", "st", "vs", "e.g", "i.e", "approx", "fig"];

/// Cuts a streamed reply into speakable sentences.
#[derive(Default)]
pub struct SpeechText {
    /// Received and not yet given out: at most the current line.
    pending: String,
    in_code: bool,
}

impl SpeechText {
    /// Take the next piece of the reply; gives the sentences it completes.
    /// A line's end completes one too: list items often have no full stop.
    pub fn push(&mut self, chunk: &str) -> Vec<String> {
        self.pending.push_str(chunk);
        let mut out = Vec::new();
        while let Some(end) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=end).collect();
            self.line(&line, &mut out);
        }
        // The line so far, when it can't turn out to be the start of a fence.
        if !self.in_code && !self.pending.trim_start().starts_with(['`', '~']) {
            while let Some(end) = sentence_end(&self.pending) {
                let sentence: String = self.pending.drain(..end).collect();
                out.extend(speakable(&sentence));
            }
        }
        out
    }

    /// The reply is over: whatever is left.
    pub fn finish(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let rest = std::mem::take(&mut self.pending);
        self.line(&rest, &mut out);
        self.in_code = false;
        out
    }

    fn line(&mut self, line: &str, out: &mut Vec<String>) {
        let start = line.trim_start();
        if start.starts_with("```") || start.starts_with("~~~") {
            self.in_code = !self.in_code;
            if self.in_code {
                out.push(CODE.to_string());
            }
            return;
        }
        if self.in_code {
            return;
        }
        let mut rest = line;
        while let Some(end) = sentence_end(rest) {
            out.extend(speakable(&rest[..end]));
            rest = &rest[end..];
        }
        out.extend(speakable(rest));
    }
}

/// Where the first sentence of `text` ends: after `.`, `?` or `!` (and a
/// closing quote or mark) with a space behind it. Not in `3.14`, after a list
/// number, an initial or an abbreviation.
fn sentence_end(text: &str) -> Option<usize> {
    for (i, c) in text.char_indices() {
        if !matches!(c, '.' | '?' | '!') {
            continue;
        }
        let after = &text[i + 1..];
        let closing = after.len() - after.trim_start_matches(['"', '\'', ')', '*', '_', '”', '’']).len();
        if !after[closing..].starts_with(char::is_whitespace) {
            continue;
        }
        if c == '.' {
            let before = text[..i].trim_start();
            let word = before.rsplit(|c: char| c.is_whitespace() || c == '(').next().unwrap_or("");
            let list_number = word == before && word.chars().all(|c| c.is_ascii_digit());
            let mut letters = word.chars();
            let initial = letters.next().is_some_and(|c| c.is_uppercase() && c != 'I') && letters.next().is_none();
            if list_number || initial || ABBREVIATIONS.contains(&word.to_lowercase().as_str()) {
                continue;
            }
        }
        return Some(i + 1 + closing);
    }
    None
}

/// `text` without its Markdown; `None` when nothing in it can be said.
fn speakable(text: &str) -> Option<String> {
    let mut line = text.trim();
    // Quote, heading and list marks at the start.
    loop {
        let rest = line.trim_start_matches(['#', '>']).trim_start();
        let rest = ["- ", "* ", "+ ", "[ ] ", "[x] "].iter().find_map(|m| rest.strip_prefix(m)).unwrap_or(rest);
        if rest == line {
            break;
        }
        line = rest;
    }
    let mut out = String::new();
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        // `[words](address)` and `![words](address)`: the words.
        if let Some((words, after)) = link(rest) {
            out.push_str(words);
            rest = after;
        } else if rest.starts_with("https://") || rest.starts_with("http://") {
            // A bare address: its host.
            let end = rest.find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | '"')).unwrap_or(rest.len());
            let host = rest[..end].split("//").nth(1).unwrap_or("").split('/').next().unwrap_or("");
            out.push_str(host.trim_start_matches("www."));
            rest = &rest[end..];
        } else {
            if c == '|' {
                out.push_str(", ");
            } else if !matches!(c, '*' | '`' | '_') || (c == '_' && inside_word(&out, &rest[1..])) {
                out.push(c);
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    let said = out.split_whitespace().collect::<Vec<_>>().join(" ");
    said.chars().any(char::is_alphanumeric).then_some(said)
}

fn inside_word(before: &str, after: &str) -> bool {
    before.ends_with(char::is_alphanumeric) && after.starts_with(char::is_alphanumeric)
}

fn link(text: &str) -> Option<(&str, &str)> {
    let inner = text.strip_prefix("![").or_else(|| text.strip_prefix('['))?;
    let (words, after) = inner.split_once("](")?;
    if words.contains([']', '\n']) {
        return None;
    }
    Some((words, after.split_once(')')?.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sentences of `text`, arriving `n` characters at a time.
    fn said(text: &str, n: usize) -> Vec<String> {
        let mut speech = SpeechText::default();
        let chars: Vec<char> = text.chars().collect();
        let mut out = Vec::new();
        for piece in chars.chunks(n) {
            out.extend(speech.push(&piece.iter().collect::<String>()));
        }
        out.extend(speech.finish());
        out
    }

    /// The same however the reply is cut up on the way.
    fn reads(text: &str, expected: &[&str]) {
        for n in [1, 2, 7, 1000] {
            assert_eq!(said(text, n), expected, "{n} at a time");
        }
    }

    #[test]
    fn a_sentence_is_given_out_as_soon_as_it_is_complete() {
        let mut speech = SpeechText::default();
        assert!(speech.push("Hello there").is_empty());
        assert_eq!(speech.push(". How are"), ["Hello there."]);
        assert!(speech.push(" you?").is_empty(), "more could follow");
        assert_eq!(speech.finish(), ["How are you?"]);
        assert!(speech.finish().is_empty());
    }

    #[test]
    fn numbers_abbreviations_and_initials_do_not_end_a_sentence() {
        reads("Pi is 3.14 today. Really!", &["Pi is 3.14 today.", "Really!"]);
        reads("Dr. Ada B. Lovelace, e.g. her notes. So do I. Yes.", &[
            "Dr. Ada B. Lovelace, e.g. her notes.",
            "So do I.",
            "Yes.",
        ]);
    }

    #[test]
    fn a_list_is_read_item_by_item() {
        reads("To do:\n\n1. Buy milk\n2. Call Ada\n- [ ] Rest\n", &[
            "To do:",
            "1. Buy milk",
            "2. Call Ada",
            "Rest",
        ]);
    }

    #[test]
    fn markdown_is_not_read_out() {
        reads("## Plan\n\n**Two** things: `a_b` and _c_. (Yes.) See [the docs](https://x.org/a.b?c=1).", &[
            "Plan",
            "Two things: a_b and c.",
            "(Yes.)",
            "See the docs.",
        ]);
        reads("Look at https://www.example.org/a/b?c=d now.\n---\n", &["Look at example.org now."]);
    }

    #[test]
    fn code_is_named_not_read() {
        reads("Try this:\n```sh\nrm -rf x. Then y\n```\nDone.", &["Try this:", CODE, "Done."]);
    }

    #[test]
    fn nothing_to_say_is_nothing() {
        reads("", &[]);
        reads("...\n\n***\n", &[]);
    }
}
