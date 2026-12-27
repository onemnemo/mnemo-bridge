//! Tables and columns.

use serde_json::Value;

use super::convert::{block_id, Converter};
use super::rich_text::{plain_text, spans};
use crate::json::{flag, items, text};
use crate::mnemo::{stable_id, Block, BlockType, Payload, Span};
use crate::Result;

fn cell(id: String) -> Block {
    Block::new(BlockType::TableCell, id).payload(Payload::cell())
}

impl Converter<'_, '_> {
    pub(super) fn table(&mut self, notion: &Value, data: &Value) -> Result<Vec<Block>> {
        let mut width = data["table_width"].as_u64().unwrap_or(0) as usize;
        let mut rows = Vec::new();
        for (index, row) in self.children(notion)?.iter().enumerate() {
            if row["type"] != "table_row" {
                continue;
            }
            let row_id = text(&row["id"]);
            let mut cells: Vec<Block> = items(&row["table_row"]["cells"])
                .iter()
                .enumerate()
                .map(|(i, content)| {
                    cell(stable_id(&["cell", row_id, &i.to_string()])).spans(spans(content, self.colors))
                })
                .collect();
            width = width.max(cells.len());
            if cells.is_empty() {
                cells.push(cell(stable_id(&["cell", row_id, "0"])));
            }
            rows.push(Block::new(BlockType::TableRow, stable_id(&["row", row_id, &index.to_string()])).children(cells));
        }
        if rows.is_empty() {
            return Ok(self.drop_block("table", Some("a table had no rows and was skipped".to_owned())));
        }
        // Mnemo finds cells by column, so every row needs the full width.
        for row in &mut rows {
            for index in row.children.len()..width {
                row.children.push(cell(stable_id(&["pad", &row.id, &index.to_string()])));
            }
        }
        // Notion's column header is the first row, and its row header is the first column.
        let marked = |count: usize, on: &Value| (0..count).map(|i| i == 0 && flag(on)).collect();
        let payload =
            Payload::table(marked(rows.len(), &data["has_column_header"]), marked(width.max(1), &data["has_row_header"]));
        Ok(vec![Block::new(BlockType::Table, block_id(notion)).payload(payload).children(rows)])
    }

    pub(super) fn stray_row(&mut self, notion: &Value, data: &Value) -> Block {
        let cells: Vec<String> = items(&data["cells"]).iter().map(plain_text).collect();
        Block::new(BlockType::Text, block_id(notion)).spans(vec![Span::plain(cells.join(" | "))])
    }

    pub(super) fn column_list(&mut self, notion: &Value, depth: usize) -> Result<Vec<Block>> {
        let mut columns = self.children(notion)?;
        columns.retain(|column| column["type"] == "column");
        let even = 1.0 / columns.len().max(1) as f64;
        let mut contents = Vec::with_capacity(columns.len());
        for column in &columns {
            let ratio = column["column"]["width_ratio"].as_f64().filter(|r| *r != 0.0).unwrap_or(even);
            contents.push((self.converted_children(column, depth)?, ratio));
        }
        if contents.len() < 2 {
            return Ok(contents.pop().map(|(blocks, _)| blocks).unwrap_or_default());
        }
        Ok(vec![split(contents, text(&notion["id"]), 0)])
    }
}

/// Mnemo splits hold exactly two columns, so more of them become splits nested to the right. Each
/// ratio is the left column's share of the width still left, which keeps Notion's proportions.
fn split(mut contents: Vec<(Vec<Block>, f64)>, id: &str, index: usize) -> Block {
    let remaining: f64 = contents.iter().map(|(_, ratio)| ratio).sum();
    let remaining = if remaining == 0.0 { 1.0 } else { remaining };
    let (left, ratio) = contents.remove(0);
    let right = if contents.len() == 1 { contents.remove(0).0 } else { vec![split(contents, id, index + 1)] };

    let index = index.to_string();
    let column = |mut blocks: Vec<Block>, side: &str| {
        if blocks.is_empty() {
            // Mnemo puts a text block in an empty column on the first edit.
            blocks.push(Block::new(BlockType::Text, stable_id(&["seed", id, &index, side])));
        }
        Block::new(BlockType::ColumnGroup, stable_id(&["col", id, &index, side])).children(blocks)
    };
    Block::new(BlockType::TwoColumn, stable_id(&["block", id, &index]))
        .payload(Payload::TwoColumn { split_ratio: (ratio / remaining).clamp(0.1, 0.9) })
        .children(vec![column(left, "l"), column(right, "r")])
}
