//! Two rules every settings file with a secret in it shares.

use std::io;
use std::ops::Range;
use std::path::Path;

/// Close `path` to other users when it is open to them. It never adds a
/// permission: a file its owner made read-only stays read-only. Nothing to do
/// on Windows, where access isn't a mode.
pub fn close_to_others(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)?.permissions().mode() & 0o777;
        if mode & !0o600 != 0 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode & 0o600))?;
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// What is wrong with a TOML file, for a log or a screen: the line, the
/// column, the key and TOML's `message`. The error's own `Display` also quotes the
/// line, which can be the one with the token on it, and a message about a
/// value of the wrong type repeats the value; neither is passed on.
pub fn toml_problem(text: &str, message: &str, span: Option<Range<usize>>) -> String {
    let message = without_value(message.trim()).replace('\n', ", ");
    let Some(before) = span.and_then(|s| text.get(..s.start)) else {
        return message;
    };
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    let key = key_before(before).map(|k| format!(" (`{k}`)")).unwrap_or_default();
    format!("line {line}, column {column}{key}: {message}")
}

/// The key whose value starts or continues at the end of `before`, on the same
/// line. Only something that can't be a piece of a value: a plain, short name
/// with a single `=` after it.
fn key_before(before: &str) -> Option<&str> {
    let (key, value) = before.rsplit('\n').next()?.split_once('=')?;
    let key = key.trim();
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    let is_key = !key.is_empty() && key.len() <= 40 && key.chars().all(plain);
    (is_key && !value.starts_with('=')).then_some(key)
}

/// serde's `invalid type: string "abc", expected a number` without the `abc`.
fn without_value(message: &str) -> String {
    for lead in ["invalid type: ", "invalid value: "] {
        if let Some(at) = message.find(lead) {
            let rest = &message[at + lead.len()..];
            // The last one: the value itself may contain the words.
            if let Some(expected) = rest.rfind(", expected ") {
                let kind = rest.split([' ', ',']).next().unwrap_or("");
                return format!("{}{lead}{kind}{}", &message[..at], &rest[expected..]);
            }
        }
    }
    message.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_place_is_named_and_the_line_is_not_quoted() {
        let text = "a = 1\nkéy = \"SECRET\n";
        let at = text.find('"').unwrap();
        let shown = toml_problem(text, "invalid basic string\nexpected `\"`", Some(at..at + 1));
        assert_eq!(shown, "line 2, column 7: invalid basic string, expected `\"`");
        assert_eq!(toml_problem(text, "missing field `x`", None), "missing field `x`");
        let text = "[a]\nport = \"SECRET\"\n";
        assert_eq!(
            toml_problem(text, "invalid type: string \"SECRET\", expected u16", Some(11..19)),
            "line 2, column 8 (`port`): invalid type: string, expected u16"
        );
        // A line of a key block isn't a setting's name.
        assert_eq!(toml_problem("MIIEabc==\n", "m", Some(9..9)), "line 1, column 10: m");
        // A place past the end (or inside a character) is left out.
        assert_eq!(toml_problem("é", "m", Some(1..2)), "m");
    }

    #[test]
    fn a_value_of_the_wrong_type_is_not_repeated() {
        for (message, shown) in [
            (
                "invalid type: string \"a, expected b\", expected u32",
                "invalid type: string, expected u32",
            ),
            (
                "invalid value for `llm.key`: invalid type: integer `12345`, expected a string",
                "invalid value for `llm.key`: invalid type: integer, expected a string",
            ),
            ("invalid type: map, expected a string", "invalid type: map, expected a string"),
            ("unknown variant `x`, expected `a` or `b`", "unknown variant `x`, expected `a` or `b`"),
        ] {
            assert_eq!(toml_problem("", message, None), shown);
        }
    }
}
