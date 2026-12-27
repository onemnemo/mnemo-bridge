//! Mnemo blocks to Notion blocks. This decides content only. `push.rs` decides how it is sent.

use serde_json::{json, Map, Value};

use super::reverse_text::{capped, pages, rich_text, spans_text, text_items, MAX_EQUATION, MAX_ITEMS};
use crate::json::{first, flag, items, text};

/// One Notion block with its children kept apart, because Notion limits nesting per request.
#[derive(Clone, Default)]
pub struct Node {
    /// `None` splices the children in where this node sits.
    pub block: Option<Value>,
    pub children: Vec<Node>,
    /// Notion refuses an empty table or column list, so their children go in the same request.
    pub inline_children: bool,
    /// A Mnemo page block. It has no Notion block: the writer creates a page there.
    pub note_ref: Option<String>,
    /// The same for a database block.
    pub database_ref: Option<String>,
}

impl Node {
    pub fn kind(&self) -> &str {
        self.block.as_ref().map(|b| text(&b["type"])).unwrap_or_default()
    }
}

/// Supplies the Notion file object for an image in the package or on the web.
pub type Images<'a> = dyn FnMut(&str, &mut Vec<String>) -> Option<Value> + 'a;

pub struct Reverser<'a, 'b> {
    pub images: &'a mut Images<'b>,
    pub warnings: &'a mut Vec<String>,
}

pub fn block(kind: &str, body: Value) -> Value {
    let mut block = Map::new();
    block.insert("object".to_owned(), json!("block"));
    block.insert("type".to_owned(), json!(kind));
    block.insert(kind.to_owned(), body);
    Value::Object(block)
}

fn leaf(kind: &str, body: Value) -> Node {
    Node { block: Some(block(kind, body)), ..Node::default() }
}

/// A block, and what didn't fit in it as blocks to write right after.
type Split = (Node, Vec<Node>);

impl Reverser<'_, '_> {
    pub fn nodes(&mut self, blocks: &Value) -> Vec<Node> {
        items(blocks).iter().filter_map(|block| self.node(block)).collect()
    }

    fn node(&mut self, block: &Value) -> Option<Node> {
        let payload = &block["payload"];
        let (mut node, overflow) = match first(&[text(&block["type"]), "Text"]) {
            "Heading1" => self.rich(block, "heading_1", json!({})),
            "Heading2" => self.rich(block, "heading_2", json!({})),
            // Notion has three heading levels.
            "Heading3" | "Heading4" => self.rich(block, "heading_3", json!({})),
            "BulletList" => self.rich(block, "bulleted_list_item", json!({})),
            "NumberedList" => self.rich(block, "numbered_list_item", json!({})),
            "Checklist" => self.rich(block, "to_do", json!({ "checked": flag(&payload["checked"]) })),
            "Quote" => self.rich(block, "quote", json!({})),
            "Callout" => self.callout(block, payload),
            "Code" => self.code(block, payload),
            "Equation" => self.equation(payload),
            "Divider" => (leaf("divider", json!({})), Vec::new()),
            "Image" => (self.image(block, payload), Vec::new()),
            "Table" => return self.table(block, payload),
            "TwoColumn" => return Some(self.two_column(block, payload)),
            "Page" => {
                let note = text(&payload["referenceNoteId"]);
                return (!note.is_empty()).then(|| Node { note_ref: Some(note.to_owned()), ..Node::default() });
            }
            "Database" => {
                let database = text(&payload["databaseId"]);
                return Some(Node { database_ref: Some(database.to_owned()), ..Node::default() });
            }
            _ => self.rich(block, "paragraph", json!({})),
        };
        node.children = self.nodes(&block["children"]);
        if overflow.is_empty() {
            return Some(node);
        }
        let children = std::iter::once(node).chain(overflow).collect();
        Some(Node { children, ..Node::default() })
    }

    /// Text past the limit continues as paragraphs. A second bullet or heading would change the outline.
    fn rich(&mut self, source: &Value, kind: &str, extra: Value) -> Split {
        let mut pages = pages(rich_text(&source["spans"], self.warnings)).into_iter();
        let mut body = json!({ "rich_text": pages.next() });
        if let (Value::Object(body), Value::Object(extra)) = (&mut body, extra) {
            body.extend(extra);
        }
        (leaf(kind, body), pages.map(|page| leaf("paragraph", json!({ "rich_text": page }))).collect())
    }

    fn callout(&mut self, source: &Value, payload: &Value) -> Split {
        let color = if payload["tone"] == "warn" { "red_background" } else { "gray_background" };
        let mut body = json!({ "color": color });
        let emoji = text(&payload["emoji"]);
        if !emoji.is_empty() {
            body["icon"] = json!({ "type": "emoji", "emoji": emoji });
        }
        self.rich(source, "callout", body)
    }

    fn code(&mut self, source: &Value, payload: &Value) -> Split {
        let language = match text(&payload["language"]) {
            "" | "text" => "plain text",
            "cpp" => "c++",
            "csharp" => "c#",
            "objectivec" => "objective-c",
            "bash" => "shell",
            other => other,
        };
        let caption = match text(&payload["caption"]) {
            "" => Vec::new(),
            caption => capped(text_items(caption), self.warnings, "a code block's caption"),
        };
        match text(&payload["source"]) {
            "" => code_blocks(&spans_text(&source["spans"]), language, caption),
            code => code_blocks(code, language, caption),
        }
    }

    fn equation(&mut self, payload: &Value) -> Split {
        let latex = text(&payload["latex"]);
        let length = latex.chars().count();
        if length <= MAX_EQUATION {
            return (leaf("equation", json!({ "expression": latex })), Vec::new());
        }
        self.warnings.push(format!(
            "an equation of {length} characters is over Notion's limit of {MAX_EQUATION}, so it was kept as a code block"
        ));
        code_blocks(latex, "latex", Vec::new())
    }

    fn image(&mut self, source: &Value, payload: &Value) -> Node {
        let path = text(&payload["path"]);
        let caption = spans_text(&source["spans"]);
        let file = if path.is_empty() { None } else { (self.images)(path, self.warnings) };
        let Some(mut file) = file else {
            self.warnings.push(format!("image '{path}' could not be sent to Notion, so its caption was kept as text"));
            let label = first(&[&caption, path, "image"]);
            let line = capped(text_items(&format!("[image: {label}]")), self.warnings, "an image's caption");
            return leaf("paragraph", json!({ "rich_text": line }));
        };
        if !caption.trim().is_empty() {
            let runs = rich_text(&source["spans"], self.warnings);
            file["caption"] = json!(capped(runs, self.warnings, "an image's caption"));
        }
        leaf("image", file)
    }

    fn table(&mut self, source: &Value, payload: &Value) -> Option<Node> {
        let mut rows: Vec<Vec<Value>> = Vec::new();
        for row in items(&source["children"]).iter().filter(|row| row["type"] == "TableRow") {
            let cells = items(&row["children"]).iter().filter(|cell| cell["type"] == "TableCell");
            rows.push(
                cells
                    .map(|cell| json!(capped(rich_text(&cell["spans"], self.warnings), self.warnings, "a table cell")))
                    .collect(),
            );
        }
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        if width == 0 {
            return None;
        }
        let (header_rows, header_columns) = (items(&payload["headerRows"]), items(&payload["headerColumns"]));
        if header_rows.iter().skip(1).chain(header_columns.iter().skip(1)).any(flag) {
            self.warnings.push("a table has a header past its first row or column, which Notion can't show".to_owned());
        }
        let children = rows
            .into_iter()
            .map(|mut cells| {
                // Notion wants the same number of cells in every row.
                cells.resize(width, json!([]));
                leaf("table_row", json!({ "cells": cells }))
            })
            .collect();
        let table = json!({
            "table_width": width,
            "has_column_header": header_rows.first().is_some_and(flag),
            "has_row_header": header_columns.first().is_some_and(flag),
        });
        Some(Node { children, inline_children: true, ..leaf("table", table) })
    }

    fn two_column(&mut self, source: &Value, payload: &Value) -> Node {
        let groups = items(&source["children"]).iter().filter(|child| child["type"] == "ColumnGroup");
        let mut columns: Vec<Vec<Node>> = groups.map(|group| self.nodes(&group["children"])).collect();
        if columns.len() < 2 {
            // Half a split. Its contents go in where it sat.
            return Node { children: columns.pop().unwrap_or_default(), ..Node::default() };
        }
        if columns.len() > 2 {
            self.warnings.push("a block had more than two columns, so the extra ones joined the second".to_owned());
            let extra: Vec<Node> = columns.drain(2..).flatten().collect();
            columns[1].extend(extra);
        }
        let ratio = payload["splitRatio"].as_f64().filter(|ratio| *ratio > 0.0 && *ratio < 1.0);
        let children = columns
            .into_iter()
            .zip([ratio, ratio.map(|ratio| 1.0 - ratio)])
            .map(|(mut children, ratio)| {
                if children.is_empty() {
                    children.push(leaf("paragraph", json!({ "rich_text": [] })));
                }
                let body = match ratio {
                    Some(ratio) => json!({ "width_ratio": (ratio * 10_000.0).round() / 10_000.0 }),
                    None => json!({}),
                };
                Node { children, inline_children: true, ..leaf("column", body) }
            })
            .collect();
        Node { children, inline_children: true, ..leaf("column_list", json!({})) }
    }
}

/// Code past Notion's limit continues in more code blocks. The caption goes on the last.
fn code_blocks(code: &str, language: &str, caption: Vec<Value>) -> Split {
    let runs = text_items(code);
    let mut nodes: Vec<Node> =
        runs.chunks(MAX_ITEMS).map(|runs| leaf("code", json!({ "rich_text": runs, "language": language }))).collect();
    if let Some(Node { block: Some(last), .. }) = nodes.last_mut().filter(|_| !caption.is_empty()) {
        last["code"]["caption"] = json!(caption);
    }
    let rest = nodes.split_off(1);
    (nodes.remove(0), rest)
}
