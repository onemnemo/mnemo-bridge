//! Notion rich text to Mnemo spans.

use serde_json::Value;

use super::colors::ColorMap;
use crate::json::{first, flag, items, text};
use crate::mnemo::{normalize_spans, Span, TextStyle};

/// The colour of a whole block. Mnemo has no block colour, so it goes on every run without its own.
#[derive(Clone, Default)]
pub struct BlockColor {
    pub foreground: Option<String>,
    pub background: Option<String>,
}

impl BlockColor {
    pub fn new(color: &Value, colors: &ColorMap) -> Self {
        let (foreground, background) = colors.resolve(text(color));
        Self { foreground, background }
    }
}

pub fn spans(rich_text: &Value, colors: &ColorMap) -> Vec<Span> {
    colored_spans(rich_text, colors, &BlockColor::default())
}

pub fn colored_spans(rich_text: &Value, colors: &ColorMap, block: &BlockColor) -> Vec<Span> {
    let spans = items(rich_text).iter().filter_map(|item| {
        let style = style(item, colors, block);
        let content = match text(&item["type"]) {
            "equation" => {
                let latex = text(&item["equation"]["expression"]).to_owned();
                return (!latex.is_empty()).then_some(Span::Equation { latex, style });
            }
            "mention" => mention_text(item),
            _ => item["text"]["content"].as_str().unwrap_or_else(|| text(&item["plain_text"])).to_owned(),
        };
        (!content.is_empty()).then(|| Span::styled(content, style))
    });
    normalize_spans(spans.collect())
}

fn style(item: &Value, colors: &ColorMap, block: &BlockColor) -> TextStyle {
    let marks = &item["annotations"];
    let (foreground, background) = colors.resolve(text(&marks["color"]));
    TextStyle {
        bold: flag(&marks["bold"]),
        italic: flag(&marks["italic"]),
        underline: flag(&marks["underline"]),
        strikethrough: flag(&marks["strikethrough"]),
        code: flag(&marks["code"]),
        // Mnemo's highlight flag has no hue. The background token keeps it.
        highlight: false,
        background_color: background.or_else(|| block.background.clone()),
        foreground_color: foreground.or_else(|| block.foreground.clone()),
        link_url: item["href"].as_str().filter(|url| !url.is_empty()).map(str::to_owned),
        suppress_auto_link: false,
    }
}

/// Notion sends some mentions without a label, so the target names them.
fn mention_text(item: &Value) -> String {
    let label = text(&item["plain_text"]);
    if !label.is_empty() {
        return label.to_owned();
    }
    let mention = &item["mention"];
    let kind = text(&mention["type"]);
    match kind {
        "date" => date_text(&mention["date"]),
        "user" => first(&[text(&mention["user"]["name"]), "someone"]).to_owned(),
        "page" | "database" => text(&mention[kind]["id"]).to_owned(),
        "link_preview" => text(&mention["link_preview"]["url"]).to_owned(),
        _ => String::new(),
    }
}

pub fn date_text(date: &Value) -> String {
    let (start, end) = (text(&date["start"]), text(&date["end"]));
    if end.is_empty() { start.to_owned() } else { format!("{start} to {end}") }
}

pub fn plain_text(rich_text: &Value) -> String {
    match rich_text {
        Value::Object(_) => text(&rich_text["plain_text"]).to_owned(),
        list => items(list).iter().map(|item| text(&item["plain_text"])).collect(),
    }
}
