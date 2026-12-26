//! Images, files, links and references to other pages.

use serde_json::Value;

use super::assets::file_url;
use super::convert::{block_id, Converter};
use super::kept::Spot;
use super::rich_text::{plain_text, spans};
use crate::json::{first, text};
use crate::mnemo::{Block, BlockType, Payload, Span, TextStyle};
use crate::Result;

/// What a block with no shape in Mnemo becomes, so its link is kept.
fn link_block(notion: &Value, label: &str, url: &str) -> Block {
    let label = first(&[label, url]);
    let span = if url.is_empty() { Span::plain(label) } else { Span::styled(label, TextStyle::link(url)) };
    Block::new(BlockType::Text, block_id(notion)).spans(vec![span])
}

/// Notion signs the links to uploaded files for about an hour.
fn is_notion_upload(url: &str) -> bool {
    url.starts_with("https://prod-files-secure") || url.contains("amazonaws.com")
}

fn page_block(notion: &Value, note_id: String) -> Block {
    Block::new(BlockType::Page, block_id(notion)).payload(Payload::Page { reference_note_id: note_id })
}

impl Converter<'_, '_> {
    pub(super) fn image(&mut self, notion: &Value, data: &Value) -> Result<Block> {
        let url = file_url(data);
        let caption = plain_text(&data["caption"]);
        let Some(path) = self.assets.add(url, first(&[&caption, url]))? else {
            if is_notion_upload(url) {
                self.warnings.push(format!(
                    "the link to image '{}' stops working within an hour, so save the image from Notion",
                    first(&[&caption, "image"])
                ));
            }
            return Ok(link_block(notion, first(&[&caption, "image"]), url));
        };
        self.stats.images += 1;
        Ok(Block::new(BlockType::Image, block_id(notion))
            // Mnemo rewrites the alt text from the caption on every save.
            .spans(spans(&data["caption"], self.colors))
            .payload(Payload::Image { path, alt: caption, width: 0, align: "left" }))
    }

    pub(super) fn media(&mut self, notion: &Value, data: &Value, noun: &str) -> Vec<Block> {
        let url = file_url(data);
        let caption = plain_text(&data["caption"]);
        let label = first(&[&caption, text(&data["name"]), noun]);
        if url.is_empty() {
            return self.drop_block(noun, Some(format!("{noun} block without an address was skipped")));
        }
        if is_notion_upload(url) {
            self.warnings.push(format!(
                "{noun} '{label}' is stored in Notion and its link expires, so download it from Notion and attach it yourself"
            ));
        }
        vec![link_block(notion, label, url)]
    }

    pub(super) fn bookmark(&mut self, notion: &Value, data: &Value) -> Block {
        link_block(notion, &plain_text(&data["caption"]), text(&data["url"]))
    }

    pub(super) fn child_page(&mut self, notion: &Value, data: &Value) -> Block {
        if let Some(note_id) = self.pages.note_id(text(&notion["id"])) {
            return page_block(notion, note_id);
        }
        let title = first(&[text(&data["title"]), "Untitled"]);
        self.warnings.push(format!("sub-page '{title}' is outside the export, so only its title was kept"));
        Block::new(BlockType::Heading3, block_id(notion)).spans(vec![Span::plain(title)])
    }

    pub(super) fn child_database(&mut self, notion: &Value, data: &Value) -> Vec<Block> {
        match self.pages.database(text(&notion["id"])) {
            Some(Spot::Here(blocks)) => blocks,
            Some(Spot::Note(note_id)) => vec![page_block(notion, note_id)],
            None => {
                let title = first(&[text(&data["title"]), "Database"]);
                let style = TextStyle { bold: true, italic: true, ..TextStyle::default() };
                vec![Block::new(BlockType::Text, block_id(notion)).spans(vec![Span::styled(title, style)])]
            }
        }
    }

    pub(super) fn link_to_page(&mut self, notion: &Value, data: &Value) -> Block {
        let target = first(&[text(&data["page_id"]), text(&data["database_id"])]);
        if let Some(note_id) = self.pages.note_id(target) {
            return page_block(notion, note_id);
        }
        let url = match target {
            "" => String::new(),
            id => format!("https://www.notion.so/{}", id.replace('-', "")),
        };
        link_block(notion, "Linked page", &url)
    }
}
