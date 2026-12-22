//! Reorders content into shapes Notion accepts.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use super::reverse::{block, Node};
use crate::json::text;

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
