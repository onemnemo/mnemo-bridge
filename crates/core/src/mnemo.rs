//! Mnemo's note model, written to match `BlockJsonConverter` in Mnemo.Core. Styles leave out the
//! same default fields Mnemo does, so an imported note saves without a diff.

use serde::Serialize;
use serde_json::{json, Value};
use time::{macros::format_description, OffsetDateTime, UtcOffset};
use uuid::Uuid;

/// Gives every source id the same Mnemo id on each run, so importing again can overwrite notes
/// instead of duplicating them. Changing it breaks that for notes people already imported.
const NAMESPACE: Uuid = Uuid::from_u128(0x6f9619ff_8b86_d011_b42d_00c04fc964ff);

pub fn stable_id(parts: &[&str]) -> String {
    Uuid::new_v5(&NAMESPACE, parts.join("\x1f").as_bytes()).to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum BlockType {
    Text,
    Heading1,
    Heading2,
    Heading3,
    Heading4,
    BulletList,
    NumberedList,
    Checklist,
    Quote,
    Code,
    Divider,
    Image,
    ColumnGroup,
    TwoColumn,
    Equation,
    Page,
    Callout,
    Table,
    TableRow,
    TableCell,
    Database,
}

/// Colours are design tokens such as `swatch5`, because Mnemo resolves them against the theme.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub code: bool,
    pub highlight: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreground_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_url: Option<String>,
    pub suppress_auto_link: bool,
}

impl TextStyle {
    pub fn link(url: &str) -> Self {
        Self { link_url: Some(url.to_owned()), ..Self::default() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Span {
    Text { text: String, style: TextStyle },
    Equation { latex: String, style: TextStyle },
}

impl Span {
    pub fn plain(text: impl Into<String>) -> Self {
        Self::styled(text, TextStyle::default())
    }

    pub fn styled(text: impl Into<String>, style: TextStyle) -> Self {
        Self::Text { text: text.into(), style }
    }

    pub fn display_text(&self) -> &str {
        match self {
            Self::Text { text, .. } => text,
            Self::Equation { latex, .. } => latex,
        }
    }
}

/// Caret placeholders from Mnemo's old editor. Mnemo refuses to save them.
const SENTINELS: [char; 4] = ['\u{FFFC}', '\u{FFF9}', '\u{FFFA}', '\u{FFFB}'];

/// Drops empty spans and merges neighbours with the same style, as Mnemo does on load, so opening
/// an imported note doesn't change it.
pub fn normalize_spans(spans: Vec<Span>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for mut span in spans {
        if let Span::Text { text, style } = &mut span {
            if text.contains(SENTINELS) {
                text.retain(|c| !SENTINELS.contains(&c));
            }
            if text.is_empty() {
                continue;
            }
            if let Some(Span::Text { text: last, style: last_style }) = out.last_mut() {
                if last_style == style {
                    last.push_str(text);
                    continue;
                }
            }
        }
        out.push(span);
    }
    if out.is_empty() {
        out.push(Span::plain(""));
    }
    out
}

/// Mnemo keeps a payload kind it doesn't know as opaque data, so only these are ever written.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Payload {
    Empty,
    Equation { latex: String },
    Image { path: String, alt: String, width: u32, align: &'static str },
    Code { language: String, source: String, wrap: bool, numbers: bool, caption: String },
    Checklist { checked: bool },
    TwoColumn { split_ratio: f64 },
    Page { reference_note_id: String },
    Callout { emoji: String, tone: &'static str },
    Table { column_widths: Vec<f64>, header_rows: Vec<bool>, header_columns: Vec<bool>, full_width: bool },
    TableCell { fill: String },
    Database { database_id: String },
}

impl Payload {
    pub fn table(header_rows: Vec<bool>, header_columns: Vec<bool>) -> Self {
        Self::Table { column_widths: Vec::new(), header_rows, header_columns, full_width: false }
    }

    pub fn cell() -> Self {
        Self::TableCell { fill: String::new() }
    }
}

#[derive(Clone, Debug)]
pub struct Block {
    pub id: String,
    pub kind: BlockType,
    pub spans: Vec<Span>,
    pub payload: Payload,
    pub children: Vec<Block>,
}

impl Block {
    pub fn new(kind: BlockType, id: String) -> Self {
        Self { id, kind, spans: Vec::new(), payload: Payload::Empty, children: Vec::new() }
    }

    pub fn spans(mut self, spans: Vec<Span>) -> Self {
        self.spans = spans;
        self
    }

    pub fn payload(mut self, payload: Payload) -> Self {
        self.payload = payload;
        self
    }

    pub fn children(mut self, children: Vec<Block>) -> Self {
        self.children = children;
        self
    }

    /// There is no `sid`: Mnemo assigns those, and leaving it out marks the block as new.
    pub fn to_json(&self, order: usize) -> Value {
        let mut out = json!({
            "id": self.id,
            "type": self.kind,
            "spans": normalize_spans(self.spans.clone()),
            "payload": self.payload,
            "meta": {},
            "order": order,
        });
        if !self.children.is_empty() {
            out["children"] = blocks_json(&self.children);
        }
        out
    }

    fn flatten(&self, lines: &mut Vec<String>) {
        lines.push(match &self.payload {
            Payload::Equation { latex } => latex.clone(),
            Payload::Code { source, .. } => source.clone(),
            _ => self.spans.iter().map(Span::display_text).collect(),
        });
        for child in &self.children {
            child.flatten(lines);
        }
    }
}

fn blocks_json(blocks: &[Block]) -> Value {
    blocks.iter().enumerate().map(|(order, block)| block.to_json(order)).collect()
}

pub(crate) fn iso(moment: OffsetDateTime) -> String {
    let format = format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z");
    moment.to_offset(UtcOffset::UTC).format(format).unwrap_or_default()
}

#[derive(Clone, Debug)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub blocks: Vec<Block>,
    pub folder_id: Option<String>,
    pub folder_path: String,
    pub parent_note_id: Option<String>,
    pub order: usize,
    pub emoji: Option<String>,
    pub cover: Option<String>,
    pub tags: Vec<String>,
    pub created_at: OffsetDateTime,
    pub modified_at: OffsetDateTime,
}

impl Note {
    pub fn to_json(&self) -> Value {
        json!({
            "noteId": self.id,
            // Mnemo assigns sids on the first save. One made up here could collide.
            "sid": "",
            "ver": 0,
            "title": self.title,
            "folderId": self.folder_id,
            "parentNoteId": self.parent_note_id,
            "order": self.order,
            "folderPath": self.folder_path,
            "content": self.plain_text(),
            "blocks": blocks_json(&self.blocks),
            "createdAt": iso(self.created_at),
            "modifiedAt": iso(self.modified_at),
            "isFavorite": false,
            "emoji": self.emoji,
            "cover": self.cover,
            "tags": self.tags,
        })
    }

    pub fn plain_text(&self) -> String {
        let mut lines = Vec::new();
        for block in &self.blocks {
            block.flatten(&mut lines);
        }
        lines.join("\n").trim().to_owned()
    }
}

#[derive(Clone, Debug)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub order: usize,
}

impl Folder {
    pub fn to_json(&self) -> Value {
        json!({ "folderId": self.id, "name": self.name, "parentId": self.parent_id, "order": self.order })
    }
}
