//! Cutting a reply into messages a chat app accepts.

/// `text` in parts of at most `max` UTF-16 units (what Telegram counts, and
/// never fewer than the characters Discord and Signal count), cut at a line
/// break, else a space, where one is in the second half of the part. Blank
/// text gives no parts.
pub fn split_message(text: &str, max: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = text.trim();
    while let Some(limit) = end_of_part(rest, max) {
        let window = &rest[..limit];
        let near_end = |i: &usize| *i > limit / 2;
        let cut = window
            .rfind('\n')
            .filter(near_end)
            .or_else(|| window.rfind(' ').filter(near_end))
            .unwrap_or(limit);
        parts.push(rest[..cut].trim_end().to_string());
        rest = rest[cut..].trim_start();
    }
    if !rest.is_empty() {
        parts.push(rest.to_string());
    }
    parts
}

/// Where the first part of `text` has to end; `None` when all of it fits.
fn end_of_part(text: &str, max: usize) -> Option<usize> {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        units += c.len_utf16();
        // At least one character, so a tiny `max` still gets to the end.
        if units > max && i > 0 {
            return Some(i);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(s: &str) -> usize {
        s.encode_utf16().count()
    }

    #[test]
    fn a_short_text_is_one_part_and_a_blank_one_none() {
        assert_eq!(split_message("hello", 10), ["hello"]);
        assert_eq!(split_message("0123456789", 10), ["0123456789"]);
        assert!(split_message(" \n ", 10).is_empty());
    }

    #[test]
    fn it_cuts_at_a_line_break_then_a_space_then_anywhere() {
        assert_eq!(split_message("aaa bb\ncc dd", 10), ["aaa bb", "cc dd"]);
        assert_eq!(split_message("aaaa bbb cccc", 10), ["aaaa bbb", "cccc"]);
        assert_eq!(split_message("aaaaaaaaaaaaa", 10), ["aaaaaaaaaa", "aaa"]);
        // A break near the start would make a tiny part: not used.
        assert_eq!(split_message("a\nbbbbbbbbbbbbbb", 10), ["a\nbbbbbbbb", "bbbbbb"]);
    }

    #[test]
    fn emoji_count_double_and_are_never_cut_in_half() {
        let text = "🙂".repeat(3000);
        let parts = split_message(&text, 4096);
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|p| units(p) <= 4096));
        assert_eq!(parts.concat(), text);
        assert_eq!(split_message("🙂🙂", 1), ["🙂", "🙂"]);
    }
}
