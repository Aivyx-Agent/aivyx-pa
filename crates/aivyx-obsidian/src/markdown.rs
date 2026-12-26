//! Markdown-aware helpers for Obsidian notes.
//!
//! Phase 130 Task 10. Three pieces:
//!
//! 1. **Frontmatter splitter** — separates the
//!    YAML frontmatter (between `---` markers at the top
//!    of a file) from the body. We don't parse the YAML
//!    — operators get the raw text in
//!    `obsidian.get_note`'s `frontmatter_raw` field and
//!    can LLM-parse if they care.
//! 2. **Wikilink extractor** — pulls `[[Page Name]]` and
//!    `[[Page Name|display text]]` references out of the
//!    body. Returns the raw link target strings (no fuzzy
//!    path resolution; that's a Phase 131+ candidate).
//! 3. **Tag extractor** — `#tag` tokens in the text and the
//!    `tags:` of the frontmatter, by Obsidian's rules.
//!
//! The parsers are hand-written so we don't pull a new
//! workspace dependency for this. Same posture as Phase
//! 127's hand-written Python-call parser.

/// Split a markdown document into (frontmatter_raw, body).
///
/// Frontmatter must be at the very start of the file:
/// `---\n` opener, content lines, `---\n` closer. The
/// returned `frontmatter_raw` is the content BETWEEN the
/// `---` markers (not including them); `body` is
/// everything after the closing `---\n`.
///
/// If there's no frontmatter (or the structure is
/// malformed — e.g., opener but no closer), returns
/// `(None, full_content)`.
pub fn split_frontmatter(content: &str) -> (Option<String>, String) {
    let trimmed_start = content.trim_start_matches(['\u{feff}', '\r', '\n']);
    if trimmed_start.lines().next().map(str::trim_end) != Some("---") {
        return (None, content.to_string());
    }
    // Skip past the opening "---" and its line terminator.
    let after_opener = match trimmed_start.find('\n') {
        Some(idx) => &trimmed_start[idx + 1..],
        None => return (None, content.to_string()),
    };
    // Find the closing "---" on its own line.
    let closer = find_line(after_opener, "---");
    let Some((closer_start, closer_end)) = closer else {
        // No closing marker → no frontmatter.
        return (None, content.to_string());
    };
    let fm = &after_opener[..closer_start];
    let body = &after_opener[closer_end..];
    // Strip a single leading newline from body for
    // ergonomics (consumers don't want the
    // `---\n<body starts here>` blank line).
    let body = body.trim_start_matches(['\r', '\n']);
    (Some(fm.to_string()), body.to_string())
}

/// Find a line whose trimmed content equals `needle`.
/// Returns `(start_of_line, end_of_line_inclusive_of_newline)`
/// in the source string, or `None`.
fn find_line(s: &str, needle: &str) -> Option<(usize, usize)> {
    let mut line_start = 0usize;
    while line_start < s.len() {
        let rest = &s[line_start..];
        let line_end = rest.find('\n').map(|i| line_start + i).unwrap_or(s.len());
        let line = &s[line_start..line_end];
        if line.trim() == needle {
            // Include the newline in the end index if
            // present, else point past the end.
            let end_with_newline = if line_end < s.len() {
                line_end + 1
            } else {
                line_end
            };
            return Some((line_start, end_with_newline));
        }
        line_start = line_end + 1;
    }
    None
}

/// Extract wikilink targets from a body. Returns unique
/// target strings preserving insertion order. Handles
/// both `[[Page Name]]` and `[[Page Name|display text]]`
/// (the display text is dropped — we only care about the
/// link target).
pub fn extract_wikilinks(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let bytes = body.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'[' {
            // Find the matching `]]`.
            let inner_start = i + 2;
            let Some(close_off) = body[inner_start..].find("]]") else {
                break;
            };
            let inner = &body[inner_start..inner_start + close_off];
            // Bare `[[...]]` may have an internal `|` for
            // display text — drop everything after it.
            let target = match inner.find('|') {
                Some(pipe) => &inner[..pipe],
                None => inner,
            };
            let target = target.trim();
            if !target.is_empty() && seen.insert(target.to_string()) {
                out.push(target.to_string());
            }
            i = inner_start + close_off + 2;
        } else {
            i += 1;
        }
    }
    out
}

/// The tags of a note: those in the frontmatter, then the `#tag`s of the
/// text. Unique, in order, without the `#`.
pub fn note_tags(frontmatter: Option<&str>, body: &str) -> Vec<String> {
    let fm = frontmatter.unwrap_or("");
    let mut out: Vec<String> = Vec::new();
    let listed = ["tags", "tag"].into_iter().flat_map(|key| frontmatter_values(fm, key));
    for value in listed {
        for tag in value.split([',', ' ', '[', ']']) {
            let tag = tag.trim_matches(['"', '\'', '#']);
            if !tag.is_empty() && !out.iter().any(|t| t == tag) {
                out.push(tag.to_string());
            }
        }
    }
    for tag in extract_tags(body) {
        if !out.contains(&tag) {
            out.push(tag);
        }
    }
    out
}

/// Whether a note's tag answers a search for `wanted`: letter case doesn't
/// count, and `project` also finds `project/alpha`.
pub fn tag_matches(tag: &str, wanted: &str) -> bool {
    let (tag, wanted) = (tag.to_lowercase(), wanted.to_lowercase());
    tag.strip_prefix(&wanted).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The values of a frontmatter key: the rest of its line, and the lines of
/// the list or block below it. Letter case of the key doesn't count.
pub fn frontmatter_values(frontmatter: &str, key: &str) -> Vec<String> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let mut out = Vec::new();
    let mut lines = frontmatter.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((name, rest)) = line.split_once(':') else { continue };
        if name.trim().to_lowercase() != key.to_lowercase() {
            continue;
        }
        let depth = indent(line);
        out.push(rest.trim().to_string());
        while let Some(next) = lines.next_if(|l| {
            indent(l) > depth || (indent(l) == depth && (l.trim() == "-" || l.trim().starts_with("- ")))
        }) {
            out.push(next.trim().trim_start_matches("- ").to_string());
        }
    }
    out.retain(|v| !v.is_empty());
    out
}

/// Extract the `#tag`s of a text, unique and in order. A tag starts at the
/// beginning of a word, holds letters and digits of any language, emoji,
/// `-`, `_` and `/`, and is not a number only. Fenced code has no tags
/// (`#include`), and a heading's `#` is followed by a space.
pub fn extract_tags(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut in_code = false;
    for line in body.lines() {
        if ["```", "~~~"].iter().any(|fence| line.trim_start().starts_with(fence)) {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        for word in line.split_whitespace() {
            let Some(rest) = word.strip_prefix('#') else { continue };
            let end = rest.find(|c| !is_tag_char(c)).unwrap_or(rest.len());
            let tag = &rest[..end];
            let number = tag.chars().all(|c| c.is_ascii_digit());
            if !number && !out.iter().any(|t| t == tag) {
                out.push(tag.to_string());
            }
        }
    }
    out
}

fn is_tag_char(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/');
    }
    // Everything but typographic punctuation (dashes, quotes, brackets);
    // U+200D joins emoji.
    c == '\u{200d}'
        || !matches!(c, '\u{a0}'..='\u{bf}' | '\u{2000}'..='\u{206f}' | '\u{3000}'..='\u{303f}')
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- split_frontmatter ----

    #[test]
    fn split_frontmatter_returns_none_when_no_marker() {
        let (fm, body) = split_frontmatter("just body\nstuff");
        assert!(fm.is_none());
        assert_eq!(body, "just body\nstuff");
    }

    #[test]
    fn split_frontmatter_extracts_frontmatter_and_body() {
        let src = "---\ntags: [a, b]\ndate: 2026-06-01\n---\n\nBody text here\n";
        let (fm, body) = split_frontmatter(src);
        assert_eq!(fm.unwrap(), "tags: [a, b]\ndate: 2026-06-01\n");
        // Leading blank line after closing `---` is
        // stripped for ergonomics — consumers don't want
        // it.
        assert_eq!(body, "Body text here\n");
    }

    #[test]
    fn split_frontmatter_handles_leading_blank_line_before_marker() {
        let src = "\n---\nkey: value\n---\nbody";
        let (fm, body) = split_frontmatter(src);
        assert_eq!(fm.unwrap(), "key: value\n");
        assert_eq!(body, "body");
    }

    #[test]
    fn split_frontmatter_returns_none_when_only_opener() {
        // Opener but no closer → return full content with
        // no frontmatter.
        let src = "---\nstuff that never closes\nmore stuff";
        let (fm, body) = split_frontmatter(src);
        assert!(fm.is_none());
        assert_eq!(body, src);
    }

    #[test]
    fn split_frontmatter_empty_frontmatter_yields_some_empty() {
        let src = "---\n---\nbody";
        let (fm, body) = split_frontmatter(src);
        assert_eq!(fm.unwrap(), "");
        assert_eq!(body, "body");
    }

    // ---- extract_wikilinks ----

    #[test]
    fn extract_wikilinks_finds_simple_link() {
        let body = "See [[Another Page]] for details.";
        assert_eq!(extract_wikilinks(body), vec!["Another Page"]);
    }

    #[test]
    fn extract_wikilinks_strips_display_text() {
        let body = "See [[Page Name|the cool page]] for details.";
        assert_eq!(extract_wikilinks(body), vec!["Page Name"]);
    }

    #[test]
    fn extract_wikilinks_dedupes() {
        let body = "[[A]] and [[A]] again, also [[B]].";
        assert_eq!(extract_wikilinks(body), vec!["A", "B"]);
    }

    #[test]
    fn extract_wikilinks_preserves_order() {
        let body = "[[Z]] then [[A]] then [[M]]";
        assert_eq!(extract_wikilinks(body), vec!["Z", "A", "M"]);
    }

    #[test]
    fn extract_wikilinks_returns_empty_for_no_links() {
        assert!(extract_wikilinks("just text, no links").is_empty());
    }

    #[test]
    fn extract_wikilinks_handles_unclosed_link() {
        let body = "Opener [[no close, then [[Closes Now]]";
        // The unclosed `[[no close` triggers a find for
        // `]]` from index 8; finds the `]]` of "Closes Now",
        // so target is "no close, then [[Closes Now" — odd
        // but acceptable for the MVP. Document this as a
        // known edge case.
        let links = extract_wikilinks(body);
        // We DO extract something; just confirm it doesn't
        // crash and produces a deterministic result.
        assert!(!links.is_empty());
    }

    // ---- extract_tags ----

    #[test]
    fn extract_tags_finds_simple_tags() {
        let body = "Project #work and #personal notes #2026";
        let tags = extract_tags(body);
        // A number alone is not a tag in Obsidian.
        assert_eq!(tags, vec!["work", "personal"]);
    }

    #[test]
    fn extract_tags_supports_slash_nested_tags() {
        let body = "#projects/aivyx is great";
        assert_eq!(extract_tags(body), vec!["projects/aivyx"]);
    }

    #[test]
    fn extract_tags_supports_dash_and_underscore() {
        let body = "#in-progress #to_review";
        assert_eq!(extract_tags(body), vec!["in-progress", "to_review"]);
    }

    #[test]
    fn extract_tags_skips_heading_hash_with_space() {
        let body = "# Just a heading\nNot a #tag";
        // The `#` in `# Just` has a space after it (not a
        // tag char) so no tag extracted. The `#tag` in
        // line two is whitespace-bounded so DOES extract.
        let tags = extract_tags(body);
        assert_eq!(tags, vec!["tag"]);
    }

    #[test]
    fn extract_tags_dedupes_preserving_order() {
        let body = "#a #b #a #c";
        assert_eq!(extract_tags(body), vec!["a", "b", "c"]);
    }

    #[test]
    fn extract_tags_requires_whitespace_boundary_before_hash() {
        // A `#` mid-word (like in URLs) doesn't trigger a
        // tag.
        let body = "https://example.com#anchor is not a tag";
        assert!(extract_tags(body).is_empty());
    }

    #[test]
    fn extract_tags_returns_empty_when_no_tags() {
        assert!(extract_tags("just text").is_empty());
    }

    #[test]
    fn extract_tags_at_start_of_line_extracted() {
        let body = "#first-tag at start\n#second after newline";
        let tags = extract_tags(body);
        assert!(tags.contains(&"first-tag".to_string()));
        assert!(tags.contains(&"second".to_string()));
    }
}
