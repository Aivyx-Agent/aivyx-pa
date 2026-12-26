//! `aivyx_core::Tool` implementations for the Notion tool
//! process.
//!
//! Phase 130 Q1a operator-picked surface (7 tools).
//! Per-tool modules ship in Tasks 3-9.

pub mod append_blocks;
pub mod archive_page;
pub mod create_page;
pub mod get_page;
pub mod list_database;
pub mod search;
pub mod update_page_properties;

pub use append_blocks::NotionAppendBlocks;
pub use archive_page::NotionArchivePage;
pub use create_page::NotionCreatePage;
pub use get_page::NotionGetPage;
pub use list_database::NotionListDatabase;
pub use search::NotionSearch;
pub use update_page_properties::NotionUpdatePageProperties;

/// The id in `input[key]`, as Notion writes it. People and models give the
/// address of a page as often as its id, so both are read. Nothing else is
/// let through: the id becomes part of the address of the request.
pub(crate) fn id_field(input: &serde_json::Value, key: &str) -> Result<String, String> {
    let given = input
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .ok_or_else(|| format!("input must include a `{key}` string field"))?;
    if given.is_empty() {
        return Err(format!("`{key}` must not be empty"));
    }
    parse_id(given).ok_or_else(|| {
        format!("`{key}` must be an id (32 letters and digits) or a link of Notion; got {given:?}")
    })
}

fn parse_id(given: &str) -> Option<String> {
    let plain = |s: &str| s.replace('-', "");
    let hex = match given.split_once("://") {
        None => plain(given),
        Some((_, link)) => {
            let link = link.split('#').next()?;
            let (path, query) = link.split_once('?').unwrap_or((link, ""));
            // A page opened over a database is in `p`; the path is the database.
            let over = query.split('&').find_map(|pair| pair.strip_prefix("p="));
            let name = plain(over.unwrap_or_else(|| path.rsplit('/').next().unwrap_or("")));
            // The title comes before the id: `My-Page-<id>`.
            name.get(name.len().checked_sub(32)?..)?.to_string()
        }
    };
    if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let hex = hex.to_ascii_lowercase();
    Some([&hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]].join("-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_opened_over_a_database_is_the_one_meant() {
        let (database, page) = ("a".repeat(32), "b".repeat(32));
        let link = format!("https://www.notion.so/{database}?v={}&p={page}&pm=s", "c".repeat(32));
        assert!(parse_id(&link).unwrap().starts_with("bbbbbbbb-bbbb-"));
        assert!(parse_id(&format!("https://www.notion.so/{database}?v=1")).unwrap().starts_with("aaaa"));
        assert_eq!(parse_id("https://www.notion.so/ä"), None);
    }
}
