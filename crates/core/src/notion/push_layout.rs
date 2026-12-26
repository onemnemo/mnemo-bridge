//! Reorders content into shapes Notion accepts.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use super::reverse::{block, Node};
use crate::json::text;

pub const MAX_BATCH: usize = 100;
const MAX_REQUEST_BLOCKS: usize = 1000;
/// Notion refuses bodies over 500 KB.
const MAX_REQUEST_BYTES: usize = 400_000;

/// Whether Notion lets a block type hold children.
pub fn takes_children(kind: &str) -> bool {
    matches!(
        kind,
        "paragraph"
            | "bulleted_list_item"
            | "numbered_list_item"
            | "to_do"
            | "toggle"
            | "quote"
            | "callout"
            | "synced_block"
            | "column"
    )
}

pub fn placeholder() -> Value {
    block("paragraph", json!({ "rich_text": [] }))
}

/// Whether a node can be the one block a new column is created with.
pub fn embeddable(node: &Node) -> bool {
    node.block.is_some() && !node.inline_children
}

/// Moves children out from under blocks that can't hold them. They follow instead, so nothing is lost.
pub fn place_children(nodes: Vec<Node>) -> Vec<Node> {
    let mut out = Vec::with_capacity(nodes.len());
    for mut node in nodes {
        let moves = node.block.is_some() && !node.inline_children && !takes_children(node.kind());
        let children = if moves { std::mem::take(&mut node.children) } else { Vec::new() };
        out.push(node);
        out.extend(place_children(children));
    }
    out
}

/// Notion can't nest columns, so a split inside a column is laid out in sequence.
pub fn flatten_columns(nodes: Vec<Node>) -> Vec<Node> {
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        if node.kind() == "column_list" {
            out.extend(node.children.into_iter().flat_map(|column| flatten_columns(column.children)));
        } else {
            out.push(node);
        }
    }
    out
}

/// Reorders so each item comes after its parent. An item without a parent here, or in a loop of
/// parents, keeps its place.
pub fn parents_first<'a>(list: &[&'a Value], id_key: &str, parent_key: &str) -> Vec<&'a Value> {
    let by_id: HashMap<&str, usize> =
        list.iter().enumerate().map(|(i, item)| (text(&item[id_key]), i)).filter(|(id, _)| !id.is_empty()).collect();
    let mut placed = HashSet::new();
    let mut out = Vec::with_capacity(list.len());
    for start in 0..list.len() {
        let mut chain = Vec::new();
        let mut next = Some(start);
        while let Some(at) = next.filter(|at| !placed.contains(at)) {
            placed.insert(at);
            chain.push(list[at]);
            next = by_id.get(text(&list[at][parent_key])).copied();
        }
        out.extend(chain.into_iter().rev());
    }
    out
}

#[derive(Default)]
pub struct Batch {
    pub blocks: Vec<Value>,
    /// Blocks with content left to write once they have an id, by their place in `blocks`.
    pub unfinished: Vec<(usize, Node)>,
    count: usize,
    bytes: usize,
}

impl Batch {
    pub fn is_full_for(&self, count: usize, bytes: usize) -> bool {
        !self.blocks.is_empty()
            && (self.blocks.len() >= MAX_BATCH
                || self.count + count > MAX_REQUEST_BLOCKS
                || self.bytes + bytes > MAX_REQUEST_BYTES)
    }

    pub fn push(&mut self, block: Value, count: usize, bytes: usize, unfinished: Option<Node>) {
        self.unfinished.extend(unfinished.map(|node| (self.blocks.len(), node)));
        self.blocks.push(block);
        self.count += count;
        self.bytes += bytes;
    }
}

/// A node as one request-ready block, whether anything is left to write after it, and how many
/// blocks it holds. Tables and columns carry the least that makes them valid.
pub fn serialize(node: &Node) -> (Value, bool, usize) {
    let mut block = node.block.clone().unwrap_or_default();
    match node.kind() {
        "table" if node.inline_children => {
            let rows: Vec<&Value> = node.children.iter().take(MAX_BATCH).filter_map(|row| row.block.as_ref()).collect();
            let count = 1 + rows.len();
            block["table"]["children"] = json!(rows);
            (block, node.children.len() > MAX_BATCH, count)
        }
        "column_list" if node.inline_children => {
            let mut unfinished = false;
            let columns: Vec<Value> = node
                .children
                .iter()
                .map(|column| {
                    let first = column.children.first().filter(|first| embeddable(first));
                    unfinished |= match first {
                        Some(first) => column.children.len() > 1 || !first.children.is_empty(),
                        None => !column.children.is_empty(),
                    };
                    let mut block = column.block.clone().unwrap_or_default();
                    block["column"]["children"] = json!([first.and_then(|f| f.block.clone()).unwrap_or_else(placeholder)]);
                    block
                })
                .collect();
            let count = 1 + 2 * columns.len();
            block["column_list"] = json!({ "children": columns });
            (block, unfinished, count)
        }
        _ => (block, !node.children.is_empty(), 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parents_come_first_and_loops_end() {
        let list = [
            json!({ "id": "c", "up": "b" }),
            json!({ "id": "b", "up": "a" }),
            json!({ "id": "a" }),
            json!({ "id": "x", "up": "y" }),
            json!({ "id": "y", "up": "x" }),
        ];
        let refs: Vec<&Value> = list.iter().collect();
        let order: Vec<&str> = parents_first(&refs, "id", "up").iter().map(|v| text(&v["id"])).collect();
        assert_eq!(order, ["a", "b", "c", "y", "x"]);
    }
}
