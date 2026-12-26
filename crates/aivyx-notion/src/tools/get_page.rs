//! `notion.get_page` — fetch page properties + block
//! tree.
//!
//! Phase 130 Task 4. Second Notion tool.
//!
//! ## API calls
//!
//! 1. GET `/pages/{page_id}` — page properties + parent metadata.
//! 2. GET `/blocks/{page_id}/children`, 100 at a time — its blocks, then in
//!    the same way those inside them (toggles, columns, tables…), up to
//!    [`MAX_TOP_BLOCKS`] and [`MAX_REQUESTS`].
//!
//! The id may also be a block's: the way to read what the limits left out.
//!
//! ## Block flattening
//!
//! Notion's block tree is heterogeneous (~30 block types with type-specific
//! shapes). Each block flattens to `{id, type, plain_text, has_children}`,
//! plus `checked`, `cells`, `url` and `children` where they apply.

use async_trait::async_trait;
use serde_json::{json, Value};

use aivyx_capability::Scope;
use aivyx_core::{AivyxError, Tool, ToolContext, ToolId, ToolOutcome, Verification};

use crate::notion_client::SharedNotionClient;
use crate::NotionClientError;

/// The most blocks of one level that one call reads.
const MAX_TOP_BLOCKS: usize = 500;
/// The most requests for blocks in one call. Notion allows about three a
/// second.
const MAX_REQUESTS: usize = 60;

pub struct NotionGetPage {
    id: ToolId,
    schema: Value,
    client: SharedNotionClient,
}

impl NotionGetPage {
    pub fn new(client: SharedNotionClient) -> Self {
        Self {
            id: ToolId::new(),
            schema: input_schema(),
            client,
        }
    }
}

#[async_trait]
impl Tool for NotionGetPage {
    fn id(&self) -> ToolId {
        self.id
    }

    fn name(&self) -> &str {
        "notion.get_page"
    }

    // Chapter Picket follow-up (Finding 3) — page content is
    // editable by any workspace collaborator; externally authored.
    fn output_is_untrusted(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Fetch a Notion page: its properties and content. Input \
         is a JSON object with a required `page_id` (an id, \
         typically from `notion.search`, or a link) and an \
         optional `start_cursor`. Returns the page's `id`, \
         `url`, `title`, `properties` (flattened to a map of \
         property name → flat value), `created_at`, \
         `last_edited_at`, `parent_type`, `archived`, and \
         `blocks`: an array of `{id, type, plain_text, \
         has_children}` with `checked` (to-dos), `cells` \
         (table rows), `url` (links, files) and `children` \
         (the blocks inside) where they apply. A `next_cursor` \
         means the page goes on: call again with it as \
         `start_cursor`. A block with `children_not_read` has \
         more inside: call this with the block's id as \
         `page_id`. A `child_page` block is a page of its \
         own; read it by its id. If the response is 404 with \
         `object_not_found`, the integration likely doesn't \
         have access — share the page via Notion's UI."
    }

    fn input_schema(&self) -> &Value {
        &self.schema
    }

    fn required_scope(&self, _input: &Value) -> Scope {
        Scope::parse("notion.read").expect(
            "notion.read must parse — it is in KNOWN_BASES from Phase 130",
        )
    }

    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let parsed = match parse_input(&input) {
            Ok(p) => p,
            Err(reason) => {
                return ToolOutcome::Failed(AivyxError::Tool {
                    tool: self.id,
                    detail: format!("notion.get_page: {reason}"),
                });
            }
        };

        let failed = |what: &str, e: NotionClientError| {
            ToolOutcome::Failed(AivyxError::Tool {
                tool: self.id,
                detail: format!("notion.get_page: {what} fetch failed: {e}"),
            })
        };
        let page: Result<Value, _> =
            self.client.get_json(&format!("/pages/{}", parsed.page_id), &[]).await;
        let mut output = match page {
            Ok(page) => transform_page(&page, &Value::Null),
            Err(e) => {
                // It may be the id of a block, from an earlier call.
                let block = format!("/blocks/{}", parsed.page_id);
                match self.client.get_json::<Value>(&block, &[]).await {
                    Ok(block) => flatten_block(&block),
                    Err(_) => return failed("page", e),
                }
            }
        };
        let mut requests = MAX_REQUESTS;
        match self.read_blocks(&parsed.page_id, parsed.start_cursor, &mut requests).await {
            Ok((blocks, next_cursor)) => {
                output["blocks"] = Value::Array(blocks);
                output["next_cursor"] = next_cursor.map_or(Value::Null, Value::String);
            }
            Err(e) => return failed("blocks", e),
        }
        ToolOutcome::Completed {
            output,
            verified: Verification::NotApplicable,
        }
    }
}

impl NotionGetPage {
    /// The blocks in a page or block, with those inside them, and the cursor
    /// to go on from if there are more. `requests` is what is left to spend.
    async fn read_blocks(
        &self,
        parent: &str,
        mut cursor: Option<String>,
        requests: &mut usize,
    ) -> Result<(Vec<Value>, Option<String>), NotionClientError> {
        let path = format!("/blocks/{parent}/children");
        let mut blocks = Vec::new();
        loop {
            let mut query = vec![("page_size", "100".to_string())];
            query.extend(cursor.take().map(|c| ("start_cursor", c)));
            *requests = requests.saturating_sub(1);
            let resp: Value = self.client.get_json(&path, &query).await?;
            blocks.extend(resp["results"].as_array().into_iter().flatten().map(flatten_block));
            cursor = resp["next_cursor"].as_str().map(str::to_string);
            if cursor.is_none() || blocks.len() >= MAX_TOP_BLOCKS || *requests == 0 {
                break;
            }
        }
        for block in &mut blocks {
            // A page or database inside is read by its own id.
            let own = matches!(block["type"].as_str(), Some("child_page" | "child_database"));
            if own || block["has_children"] != true {
                continue;
            }
            let inside = match block["id"].as_str() {
                Some(id) if *requests > 0 => Box::pin(self.read_blocks(id, None, requests)).await.ok(),
                _ => None,
            };
            match inside {
                Some((children, more)) => {
                    block["children"] = Value::Array(children);
                    if more.is_some() {
                        block["children_not_read"] = json!(true);
                    }
                }
                None => block["children_not_read"] = json!(true),
            }
        }
        Ok((blocks, cursor))
    }
}

pub(crate) fn transform_page(page: &Value, blocks_resp: &Value) -> Value {
    let id = page.get("id").cloned().unwrap_or(Value::Null);
    let url = page.get("url").cloned().unwrap_or(Value::Null);
    let created_at = page.get("created_time").cloned().unwrap_or(Value::Null);
    let last_edited_at = page.get("last_edited_time").cloned().unwrap_or(Value::Null);
    let parent_type = page
        .get("parent")
        .and_then(|p| p.get("type"))
        .cloned()
        .unwrap_or(Value::Null);
    let archived = page["archived"] == true || page["in_trash"] == true;

    let title = super::search::extract_title_for_page(page);
    let properties = flatten_properties(page.get("properties"));

    let blocks: Vec<Value> = blocks_resp
        .get("results")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().map(flatten_block).collect())
        .unwrap_or_default();

    json!({
        "id": id,
        "url": url,
        "title": title,
        "properties": properties,
        "blocks": blocks,
        "created_at": created_at,
        "last_edited_at": last_edited_at,
        "parent_type": parent_type,
        "archived": archived,
    })
}

/// Flatten Notion's `properties` map (keyed by property
/// name; values are objects with a `type` discriminator
/// plus type-keyed inner) to a flat `{name: value}` shape
/// the LLM can consume.
pub(crate) fn flatten_properties(props: Option<&Value>) -> Value {
    let Some(obj) = props.and_then(|v| v.as_object()) else {
        return Value::Object(serde_json::Map::new());
    };
    let mut out = serde_json::Map::new();
    for (name, prop) in obj {
        out.insert(name.clone(), flatten_property_value(prop));
    }
    Value::Object(out)
}

/// Flatten one property value. Handles the common Notion
/// property types: title, rich_text, select, multi_select,
/// number, date, checkbox, email, url, phone_number, status,
/// people. Other types fall back to a null with a `type` hint.
pub(crate) fn flatten_property_value(prop: &Value) -> Value {
    let Some(kind) = prop.get("type").and_then(|v| v.as_str()) else {
        return Value::Null;
    };
    match kind {
        "title" | "rich_text" => super::search::collapse_rich_text(prop.get(kind)),
        "select" => prop
            .get("select")
            .and_then(|s| s.get("name"))
            .cloned()
            .unwrap_or(Value::Null),
        "status" => prop
            .get("status")
            .and_then(|s| s.get("name"))
            .cloned()
            .unwrap_or(Value::Null),
        "multi_select" => prop
            .get("multi_select")
            .and_then(|v| v.as_array())
            .map(|arr| {
                Value::Array(
                    arr.iter()
                        .filter_map(|i| i.get("name").cloned())
                        .collect(),
                )
            })
            .unwrap_or_else(|| Value::Array(Vec::new())),
        "number" => prop.get("number").cloned().unwrap_or(Value::Null),
        "checkbox" => prop.get("checkbox").cloned().unwrap_or(Value::Bool(false)),
        "url" => prop.get("url").cloned().unwrap_or(Value::Null),
        "email" => prop.get("email").cloned().unwrap_or(Value::Null),
        "phone_number" => prop.get("phone_number").cloned().unwrap_or(Value::Null),
        "date" => flatten_date(&prop["date"]),
        "people" => prop["people"].as_array().into_iter().flatten().map(user_name).collect(),
        "created_by" | "last_edited_by" => user_name(&prop[kind]),
        "formula" | "rollup" => {
            let result = &prop[kind];
            match result["type"].as_str() {
                Some("date") => flatten_date(&result["date"]),
                Some("array") => {
                    result["array"].as_array().into_iter().flatten().map(flatten_property_value).collect()
                }
                Some(of @ ("string" | "number" | "boolean")) => result[of].clone(),
                // Too large for Notion to work out: not the same as empty.
                Some(other) => json!({"type": other}),
                None => Value::Null,
            }
        }
        "relation" => {
            let ids: Value = prop["relation"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|page| page["id"].clone())
                .collect();
            if prop["has_more"] == true { json!({"ids": ids, "has_more": true}) } else { ids }
        }
        "files" => prop["files"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|file| json!({"name": file["name"], "url": file_url(file)}))
            .collect(),
        "unique_id" => {
            let id = &prop["unique_id"];
            match (id["prefix"].as_str(), &id["number"]) {
                (_, Value::Null) => Value::Null,
                (Some(prefix), number) => json!(format!("{prefix}-{number}")),
                (None, number) => json!(number.to_string()),
            }
        }
        "verification" => prop["verification"]["state"].clone(),
        "button" => Value::Null,
        // `created_time`, `last_edited_time`, and kinds that are new: as they
        // are. Null would say that there is no value.
        _ => prop[kind].clone(),
    }
}

/// The start of a date, or both ends of a range.
fn flatten_date(date: &Value) -> Value {
    if date["end"].is_null() {
        date["start"].clone()
    } else {
        json!({"start": date["start"], "end": date["end"]})
    }
}

fn user_name(user: &Value) -> Value {
    if user["name"].is_null() { user["id"].clone() } else { user["name"].clone() }
}

fn file_url(file: &Value) -> Value {
    let kinds = [&file["external"]["url"], &file["file"]["url"], &file["url"]];
    kinds.into_iter().find(|url| url.is_string()).cloned().unwrap_or(Value::Null)
}

/// Flatten one block to the LLM-friendly shape:
/// `{id, type, plain_text, has_children}`. For
/// text-bearing block types (paragraph, headings, list
/// items, etc) `plain_text` is the collapsed rich-text;
/// for non-text blocks (divider, image, table, etc) it's
/// null.
pub(crate) fn flatten_block(block: &Value) -> Value {
    let id = block.get("id").cloned().unwrap_or(Value::Null);
    let kind = block
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let has_children = block
        .get("has_children")
        .cloned()
        .unwrap_or(Value::Bool(false));
    let inner = &block[kind.as_str()];
    let mut out = json!({
        "id": id,
        "type": kind,
        "plain_text": block_text(inner),
        "has_children": has_children,
    });
    if inner["checked"].is_boolean() {
        out["checked"] = inner["checked"].clone();
    }
    if let Some(cells) = inner["cells"].as_array() {
        let text = |cell| match super::search::collapse_rich_text(Some(cell)) {
            Value::Null => json!(""),
            text => text,
        };
        out["cells"] = cells.iter().map(text).collect();
    }
    let url = file_url(inner);
    if !url.is_null() {
        out["url"] = url;
    }
    out
}

/// What a block says: its text, or the title of a page inside, the caption
/// of a picture, an equation. Null for a divider and the like.
fn block_text(inner: &Value) -> Value {
    for text in ["rich_text", "caption"] {
        let text = super::search::collapse_rich_text(inner.get(text));
        if !text.is_null() {
            return text;
        }
    }
    let plain = [&inner["title"], &inner["expression"]];
    plain.into_iter().find(|text| text.is_string()).cloned().unwrap_or(Value::Null)
}

#[derive(Debug)]
struct ParsedInput {
    page_id: String,
    start_cursor: Option<String>,
}

fn parse_input(input: &Value) -> Result<ParsedInput, String> {
    let start_cursor = match input.get("start_cursor") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Some(_) => return Err("`start_cursor` must be a string".to_string()),
    };
    Ok(ParsedInput { page_id: super::id_field(input, "page_id")?, start_cursor })
}

fn input_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "page_id": {
                "type": "string",
                "description": "Page ID or link (or the id of a block inside a page). Required."
            },
            "start_cursor": {
                "type": ["string", "null"],
                "description": "The `next_cursor` of an earlier call, to go on from there."
            }
        },
        "required": ["page_id"],
        "additionalProperties": false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notion_get_page_output_is_untrusted_for_bulwark() {
        assert!(make_tool().output_is_untrusted());
    }

    #[test]
    fn parse_input_accepts_minimal() {
        let p = parse_input(&json!({"page_id": "01234567-89ab-cdef-0123-456789abcde0"})).expect("parse");
        assert_eq!(p.page_id, "01234567-89ab-cdef-0123-456789abcde0");
    }

    #[test]
    fn parse_input_rejects_missing_page_id() {
        let e = parse_input(&json!({})).expect_err("must error");
        assert!(e.contains("page_id"), "{e}");
    }

    #[test]
    fn parse_input_rejects_empty_page_id() {
        let e = parse_input(&json!({"page_id": "   "})).expect_err("must error");
        assert!(e.contains("page_id"), "{e}");
    }

    #[test]
    fn flatten_property_value_handles_title() {
        let prop = json!({
            "type": "title",
            "title": [{"plain_text": "My Page"}]
        });
        assert_eq!(flatten_property_value(&prop), "My Page");
    }

    #[test]
    fn flatten_property_value_handles_rich_text() {
        let prop = json!({
            "type": "rich_text",
            "rich_text": [
                {"plain_text": "Hello "},
                {"plain_text": "world"}
            ]
        });
        assert_eq!(flatten_property_value(&prop), "Hello world");
    }

    #[test]
    fn flatten_property_value_handles_select() {
        let prop = json!({"type": "select", "select": {"name": "in-progress"}});
        assert_eq!(flatten_property_value(&prop), "in-progress");
    }

    #[test]
    fn flatten_property_value_handles_status() {
        let prop = json!({"type": "status", "status": {"name": "Done"}});
        assert_eq!(flatten_property_value(&prop), "Done");
    }

    #[test]
    fn flatten_property_value_handles_multi_select() {
        let prop = json!({
            "type": "multi_select",
            "multi_select": [{"name": "a"}, {"name": "b"}]
        });
        assert_eq!(flatten_property_value(&prop), json!(["a", "b"]));
    }

    #[test]
    fn flatten_property_value_handles_number() {
        let prop = json!({"type": "number", "number": 42.5});
        assert_eq!(flatten_property_value(&prop), 42.5);
    }

    #[test]
    fn flatten_property_value_handles_checkbox() {
        let prop = json!({"type": "checkbox", "checkbox": true});
        assert_eq!(flatten_property_value(&prop), true);
    }

    #[test]
    fn flatten_property_value_handles_date_with_start() {
        let prop = json!({
            "type": "date",
            "date": {"start": "2026-06-15", "end": null}
        });
        assert_eq!(flatten_property_value(&prop), "2026-06-15");
    }

    #[test]
    fn flatten_property_value_handles_url() {
        let prop = json!({"type": "url", "url": "https://example.com"});
        assert_eq!(flatten_property_value(&prop), "https://example.com");
    }

    #[test]
    fn flatten_property_value_returns_null_for_unknown_type() {
        let prop = json!({"type": "formula", "formula": {"value": "complex"}});
        assert!(flatten_property_value(&prop).is_null());
    }

    #[test]
    fn flatten_block_extracts_paragraph_text() {
        let block = json!({
            "id": "b1",
            "type": "paragraph",
            "paragraph": {
                "rich_text": [{"plain_text": "Hello world"}]
            },
            "has_children": false
        });
        let out = flatten_block(&block);
        assert_eq!(out["id"], "b1");
        assert_eq!(out["type"], "paragraph");
        assert_eq!(out["plain_text"], "Hello world");
        assert_eq!(out["has_children"], false);
    }

    #[test]
    fn flatten_block_extracts_heading_text() {
        let block = json!({
            "id": "h1",
            "type": "heading_1",
            "heading_1": {
                "rich_text": [{"plain_text": "Section Title"}]
            },
            "has_children": false
        });
        assert_eq!(flatten_block(&block)["plain_text"], "Section Title");
    }

    #[test]
    fn flatten_block_extracts_to_do_text() {
        let block = json!({
            "id": "t1",
            "type": "to_do",
            "to_do": {
                "rich_text": [{"plain_text": "Buy milk"}],
                "checked": false
            },
            "has_children": false
        });
        assert_eq!(flatten_block(&block)["plain_text"], "Buy milk");
    }

    #[test]
    fn flatten_block_null_text_for_divider() {
        let block = json!({
            "id": "d1",
            "type": "divider",
            "divider": {},
            "has_children": false
        });
        assert!(flatten_block(&block)["plain_text"].is_null());
    }

    #[test]
    fn flatten_block_carries_has_children_flag() {
        let block = json!({
            "id": "tg1",
            "type": "toggle",
            "toggle": {"rich_text": [{"plain_text": "Click me"}]},
            "has_children": true
        });
        let out = flatten_block(&block);
        assert_eq!(out["has_children"], true);
        assert_eq!(out["plain_text"], "Click me");
    }

    #[test]
    fn transform_page_combines_metadata_and_blocks() {
        let page = json!({
            "id": "p1",
            "url": "https://www.notion.so/p1",
            "created_time": "2026-01-01T00:00:00.000Z",
            "last_edited_time": "2026-06-01T12:00:00.000Z",
            "parent": {"type": "workspace"},
            "archived": false,
            "properties": {
                "Name": {
                    "type": "title",
                    "title": [{"plain_text": "Project Alpha"}]
                },
                "Status": {
                    "type": "status",
                    "status": {"name": "Active"}
                }
            }
        });
        let blocks = json!({
            "results": [
                {
                    "id": "b1",
                    "type": "paragraph",
                    "paragraph": {"rich_text": [{"plain_text": "Intro paragraph."}]},
                    "has_children": false
                }
            ]
        });
        let out = transform_page(&page, &blocks);
        assert_eq!(out["id"], "p1");
        assert_eq!(out["title"], "Project Alpha");
        assert_eq!(out["properties"]["Status"], "Active");
        assert_eq!(out["blocks"][0]["plain_text"], "Intro paragraph.");
        assert_eq!(out["archived"], false);
    }

    #[test]
    fn transform_page_empty_blocks_yields_empty_array() {
        let page = json!({"id": "p", "properties": {}});
        let blocks = json!({"results": []});
        let out = transform_page(&page, &blocks);
        assert!(out["blocks"].as_array().unwrap().is_empty());
    }

    #[test]
    fn input_schema_declares_page_id_required() {
        let schema = input_schema();
        let req = schema["required"].as_array().expect("required");
        assert_eq!(req.len(), 1);
        assert_eq!(req[0], "page_id");
        assert_eq!(schema["additionalProperties"], false);
    }

    fn make_tool() -> NotionGetPage {
        use crate::{NotionClient, NotionConfig};
        use std::sync::Arc;
        let client = Arc::new(NotionClient::new(
            reqwest::Client::new(),
            NotionConfig::new("ntn_x"),
        ));
        NotionGetPage::new(client)
    }

    #[test]
    fn required_scope_is_notion_read() {
        assert_eq!(
            make_tool().required_scope(&json!({})).to_string(),
            "notion.read"
        );
    }

    #[test]
    fn tool_name_is_canonical() {
        assert_eq!(make_tool().name(), "notion.get_page");
    }
}
