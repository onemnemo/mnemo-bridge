//! Notion blocks to Mnemo blocks.
//!
//! Notion puts colour on the block and Mnemo only on the text, so a block's colour goes into its
//! spans. Mnemo has no collapsible block, so a toggle becomes text with its contents as children.
//! A block Mnemo has no shape for becomes a link where it has one, and is named in the warnings.

use std::collections::BTreeMap;

use serde_json::Value;

use super::assets::{file_url, AssetStore};
use super::colors::{is_warning, ColorMap};
use super::rich_text::{colored_spans, plain_text, BlockColor};
use crate::json::{first, flag, text};
use crate::mnemo::{stable_id, Block, BlockType, Payload, Span, TextStyle};
use crate::Result;

/// Deeper than any layout shows, and shallow enough for the stack.
const MAX_DEPTH: usize = 24;

const CALLOUT_EMOJI: &str = "💡";
const WARNING_EMOJI: &str = "⚠️";

#[derive(Default)]
pub struct Stats {
    pub blocks: usize,
    pub images: usize,
    pub equations: usize,
    /// Notion block types that were left out, and how many of each.
    pub dropped: BTreeMap<String, usize>,
}

/// What a converter needs to know about the rest of the workspace.
pub trait Pages {
    fn children(&self, block_id: &str) -> Result<Vec<Value>>;
    /// The Mnemo note a Notion page becomes, or `None` when it isn't part of this run.
    fn note_id(&self, page_id: &str) -> Option<String>;
}

pub struct Converter<'a, 'c> {
    pub colors: &'a ColorMap,
    pub assets: &'a mut AssetStore<'c>,
    pub pages: &'a dyn Pages,
    pub warnings: &'a mut Vec<String>,
    pub stats: &'a mut Stats,
}

pub(super) fn block_id(notion: &Value) -> String {
    stable_id(&["block", text(&notion["id"])])
}

impl Converter<'_, '_> {
    pub fn blocks(&mut self, blocks: &[Value], depth: usize) -> Result<Vec<Block>> {
        let images = blocks.iter().filter(|b| b["type"] == "image").map(|b| file_url(&b["image"]).to_owned());
        self.assets.prefetch(images.collect());
        let mut out = Vec::with_capacity(blocks.len());
        for block in blocks {
            let converted = self.block(block, depth)?;
            self.stats.blocks += converted.len();
            out.extend(converted);
        }
        Ok(out)
    }

    /// A block's children, or none with a warning when they can't be read.
    pub(super) fn children(&mut self, notion: &Value) -> Result<Vec<Value>> {
        let id = text(&notion["id"]);
        if !flag(&notion["has_children"]) || id.is_empty() {
            return Ok(Vec::new());
        }
        self.pages.children(id).or_else(|error| {
            let error = error.absorb()?;
            self.warnings.push(format!("could not read the contents of block {id}, so they were skipped: {error}"));
            Ok(Vec::new())
        })
    }

    pub(super) fn converted_children(&mut self, notion: &Value, depth: usize) -> Result<Vec<Block>> {
        if depth >= MAX_DEPTH {
            if flag(&notion["has_children"]) {
                let id = text(&notion["id"]);
                self.warnings.push(format!("stopped at nesting depth {MAX_DEPTH} in block {id}"));
            }
            return Ok(Vec::new());
        }
        let children = self.children(notion)?;
        self.blocks(&children, depth + 1)
    }

    fn block(&mut self, notion: &Value, depth: usize) -> Result<Vec<Block>> {
        let kind = text(&notion["type"]);
        let data = &notion[kind];
        let simple = match kind {
            "paragraph" | "toggle" => BlockType::Text,
            "heading_1" => BlockType::Heading1,
            "heading_2" => BlockType::Heading2,
            "heading_3" => BlockType::Heading3,
            "heading_4" => BlockType::Heading4,
            "bulleted_list_item" => BlockType::BulletList,
            "numbered_list_item" => BlockType::NumberedList,
            "to_do" => BlockType::Checklist,
            "quote" => BlockType::Quote,
            "divider" => return Ok(vec![Block::new(BlockType::Divider, block_id(notion))]),
            "callout" => return self.callout(notion, data, depth),
            "code" => return Ok(vec![code(notion, data)]),
            "equation" => return Ok(vec![self.equation(notion, data)]),
            "table" => return self.table(notion, data),
            "table_row" => return Ok(vec![self.stray_row(notion, data)]),
            "column_list" => return self.column_list(notion, depth),
            "column" => return self.converted_children(notion, depth),
            "synced_block" => return self.synced_block(notion, data, depth),
            "child_page" => return Ok(vec![self.child_page(notion, data)]),
            "child_database" => return Ok(vec![child_database(notion, data)]),
            "link_to_page" => return Ok(vec![self.link_to_page(notion, data)]),
            "image" => return self.image(notion, data).map(|block| vec![block]),
            "video" | "audio" | "file" => return Ok(self.media(notion, data, kind)),
            "pdf" => return Ok(self.media(notion, data, "PDF")),
            "bookmark" | "embed" | "link_preview" => return Ok(vec![self.bookmark(notion, data)]),
            // Mnemo builds these views itself.
            "table_of_contents" | "breadcrumb" | "template" => return Ok(self.drop_block(kind, None)),
            "unsupported" => {
                let why = "a block that Notion's API reports as unsupported was skipped \
                           (usually a database view, a button or an AI block)";
                return Ok(self.drop_block(kind, Some(why.to_owned())));
            }
            _ => {
                let why = format!("a Notion block of type '{kind}' has no match in Mnemo and was skipped");
                return Ok(self.drop_block(kind, Some(why)));
            }
        };
        let payload = match simple {
            BlockType::Checklist => Payload::Checklist { checked: flag(&data["checked"]) },
            _ => Payload::Empty,
        };
        let spans = self.spans(data, BlockColor::new(&data["color"], self.colors));
        let children = self.converted_children(notion, depth)?;
        Ok(vec![Block::new(simple, block_id(notion)).spans(spans).payload(payload).children(children)])
    }

    pub(super) fn drop_block(&mut self, kind: &str, warning: Option<String>) -> Vec<Block> {
        *self.stats.dropped.entry(kind.to_owned()).or_default() += 1;
        self.warnings.extend(warning);
        Vec::new()
    }

    pub(super) fn spans(&mut self, data: &Value, color: BlockColor) -> Vec<Span> {
        let spans = colored_spans(&data["rich_text"], self.colors, &color);
        self.stats.equations += spans.iter().filter(|span| matches!(span, Span::Equation { .. })).count();
        spans
    }

    fn callout(&mut self, notion: &Value, data: &Value, depth: usize) -> Result<Vec<Block>> {
        let warn = is_warning(text(&data["color"]));
        let icon = if data["icon"]["type"] == "emoji" { text(&data["icon"]["emoji"]) } else { "" };
        let emoji = first(&[icon, if warn { WARNING_EMOJI } else { CALLOUT_EMOJI }]);
        // The tone carries the background. In the spans it would highlight every word.
        let color = BlockColor { background: None, ..BlockColor::new(&data["color"], self.colors) };
        let spans = self.spans(data, color);
        Ok(vec![Block::new(BlockType::Callout, block_id(notion))
            .spans(spans)
            .payload(Payload::Callout { emoji: emoji.to_owned(), tone: if warn { "warn" } else { "note" } })
            .children(self.converted_children(notion, depth)?)])
    }

    fn equation(&mut self, notion: &Value, data: &Value) -> Block {
        self.stats.equations += 1;
        let latex = text(&data["expression"]).to_owned();
        Block::new(BlockType::Equation, block_id(notion)).payload(Payload::Equation { latex })
    }

    /// Copies return the same child ids as the original, so a copy's blocks get ids of their own.
    fn synced_block(&mut self, notion: &Value, data: &Value, depth: usize) -> Result<Vec<Block>> {
        fn rekey(blocks: &mut [Block], salt: &str) {
            for block in blocks {
                block.id = stable_id(&["synced", salt, &block.id]);
                rekey(&mut block.children, salt);
            }
        }
        let mut blocks = self.converted_children(notion, depth)?;
        if flag(&data["synced_from"]) {
            rekey(&mut blocks, text(&notion["id"]));
        }
        Ok(blocks)
    }
}

fn code(notion: &Value, data: &Value) -> Block {
    let source = plain_text(&data["rich_text"]);
    let language = text(&data["language"]).to_lowercase();
    // A language Mnemo doesn't list passes through, because Mnemo shows an unknown one as it is.
    let language = match language.as_str() {
        "" | "plain text" | "vb.net" | "visual basic" | "f#" | "webassembly" | "protobuf" | "mermaid" => "text",
        "c++" => "cpp",
        "c#" => "csharp",
        "objective-c" => "objectivec",
        "shell" | "docker" | "makefile" => "bash",
        "markup" => "html",
        "java/c/c++/c#" => "java",
        "sass" | "scss" | "less" => "css",
        other => other,
    };
    Block::new(BlockType::Code, block_id(notion))
        // Mnemo writes the source in both places.
        .spans(vec![Span::plain(source.clone())])
        .payload(Payload::Code {
            language: language.to_owned(),
            source,
            wrap: false,
            numbers: false,
            caption: plain_text(&data["caption"]),
        })
}

/// Marks where a database sat. Its rows are notes in a folder of their own.
fn child_database(notion: &Value, data: &Value) -> Block {
    let title = first(&[text(&data["title"]), "Database"]);
    let style = TextStyle { bold: true, italic: true, ..TextStyle::default() };
    Block::new(BlockType::Text, block_id(notion)).spans(vec![Span::styled(title, style)])
}
