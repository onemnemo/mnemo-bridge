//! Mnemo spans to Notion rich text, within Notion's length limits.

use serde_json::{json, Value};
use unicode_segmentation::UnicodeSegmentation;

use crate::json::{flag, items, text};

/// Notion counts UTF-16 units, so most emoji cost two.
pub const MAX_TEXT: usize = 2000;
pub const MAX_EQUATION: usize = 1000;
/// Rich text objects in one array.
pub const MAX_ITEMS: usize = 100;

/// The closest Notion colour for each Mnemo swatch.
fn notion_color(token: &str) -> Option<&'static str> {
    Some(match token {
        "swatch1" => "gray",
        "swatch2" | "swatch4" => "purple",
        "swatch3" | "swatch9" => "blue",
        "swatch5" => "red",
        "swatch6" | "swatch10" => "green",
        "swatch7" => "yellow",
        "swatch8" => "orange",
        _ => return None,
    })
}

/// Notion holds one colour per run, so a background wins over a text colour.
fn annotations(style: &Value) -> Value {
    let background = notion_color(text(&style["backgroundColor"])).map(|c| format!("{c}_background"));
    let highlight = || flag(&style["highlight"]).then(|| "yellow_background".to_owned());
    let foreground = || notion_color(text(&style["foregroundColor"])).map(str::to_owned);
    json!({
        "bold": flag(&style["bold"]),
        "italic": flag(&style["italic"]),
        "strikethrough": flag(&style["strikethrough"]),
        "underline": flag(&style["underline"]),
        "code": flag(&style["code"]),
        "color": background.or_else(highlight).or_else(foreground).unwrap_or_else(|| "default".to_owned()),
    })
}

fn utf16_len(content: &str) -> usize {
    content.chars().map(char::len_utf16).sum()
}

/// Cuts text into pieces of at most `size` UTF-16 units, never inside one visible character.
/// Always returns at least one piece.
pub fn chunks(content: &str, size: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut units) = (0, 0);
    for (at, cluster) in content.grapheme_indices(true) {
        let cost = utf16_len(cluster);
        if cost > size {
            // One endless cluster, such as thousands of joiners. It has to be cut somewhere.
            for (offset, c) in cluster.char_indices() {
                if units + c.len_utf16() > size {
                    out.push(&content[start..at + offset]);
                    (start, units) = (at + offset, 0);
                }
                units += c.len_utf16();
            }
            continue;
        }
        if units + cost > size {
            out.push(&content[start..at]);
            (start, units) = (at, 0);
        }
        units += cost;
    }
    out.push(&content[start..]);
    out
}

pub fn text_items(content: &str) -> Vec<Value> {
    chunks(content, MAX_TEXT).into_iter().map(|piece| json!({ "type": "text", "text": { "content": piece } })).collect()
}

/// Joins neighbours that look the same, up to the length limit.
fn merge_runs(runs: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::with_capacity(runs.len());
    for item in runs {
        if let Some(last) = out.last_mut() {
            let alike = last["type"] == "text"
                && item["type"] == "text"
                && last["annotations"] == item["annotations"]
                && last["text"]["link"] == item["text"]["link"];
            if alike {
                let joined = format!("{}{}", text(&last["text"]["content"]), text(&item["text"]["content"]));
                if utf16_len(&joined) <= MAX_TEXT {
                    last["text"]["content"] = json!(joined);
                    continue;
                }
            }
        }
        out.push(item);
    }
    out
}

/// Rich text split into arrays Notion accepts. Always returns at least one.
pub fn pages(runs: Vec<Value>) -> Vec<Vec<Value>> {
    let runs = merge_runs(runs);
    if runs.is_empty() {
        return vec![runs];
    }
    runs.chunks(MAX_ITEMS).map(<[Value]>::to_vec).collect()
}

/// Rich text for a place that can't continue in another block, such as a table cell or a caption.
pub fn capped(runs: Vec<Value>, warnings: &mut Vec<String>, place: &str) -> Vec<Value> {
    let mut runs = merge_runs(runs);
    if runs.len() > MAX_ITEMS {
        warnings.push(format!(
            "{place} has more differently formatted pieces than Notion allows, so the last ones lost their formatting"
        ));
        let tail: String = runs
            .split_off(MAX_ITEMS - 1)
            .iter()
            .map(|item| format!("{}{}", text(&item["equation"]["expression"]), text(&item["text"]["content"])))
            .collect();
        let mut pieces = text_items(&tail);
        if pieces.len() > 1 {
            warnings.push(format!("{place} is longer than Notion allows, so the end was cut"));
        }
        runs.push(pieces.swap_remove(0));
    }
    runs
}

pub fn rich_text(spans: &Value, warnings: &mut Vec<String>) -> Vec<Value> {
    items(spans).iter().flat_map(|span| span_items(span, warnings)).collect()
}

fn span_items(span: &Value, warnings: &mut Vec<String>) -> Vec<Value> {
    let mut marks = annotations(&span["style"]);
    let equation = |latex: &str, marks: Value| {
        vec![json!({ "type": "equation", "equation": { "expression": latex }, "annotations": marks })]
    };
    let content = match text(&span["kind"]).to_lowercase().as_str() {
        "equation" => {
            let latex = text(&span["latex"]);
            let length = latex.chars().count();
            if latex.is_empty() {
                return Vec::new();
            }
            if length <= MAX_EQUATION {
                return equation(latex, marks);
            }
            warnings.push(format!(
                "an inline equation of {length} characters is over Notion's limit of {MAX_EQUATION}, so it was kept as code"
            ));
            marks["code"] = json!(true);
            latex
        }
        "fraction" => {
            let part = |key: &str, default: i64| span.get(key).cloned().unwrap_or(json!(default));
            return equation(&format!("\\frac{{{}}}{{{}}}", part("numerator", 0), part("denominator", 1)), marks);
        }
        _ => text(&span["text"]),
    };
    if content.is_empty() {
        return Vec::new();
    }
    let link = text(&span["style"]["linkUrl"]);
    let mut runs = text_items(content);
    for item in &mut runs {
        item["annotations"] = marks.clone();
        if !link.is_empty() {
            item["text"]["link"] = json!({ "url": link });
        }
    }
    runs
}

pub fn spans_text(spans: &Value) -> String {
    items(spans)
        .iter()
        .map(|span| if span["kind"] == "equation" { text(&span["latex"]) } else { text(&span["text"]) })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_respect_utf16_length() {
        let pieces = chunks(&"a".repeat(4500), MAX_TEXT).iter().map(|p| p.len()).collect::<Vec<_>>();
        assert_eq!(pieces, [2000, 2000, 500]);
        let emoji = "😀".repeat(1500);
        assert!(chunks(&emoji, MAX_TEXT).iter().all(|p| utf16_len(p) <= MAX_TEXT));
        assert_eq!(chunks(&emoji, MAX_TEXT).concat(), emoji);
        assert_eq!(chunks("", MAX_TEXT), [""]);
    }

    #[test]
    fn a_joined_emoji_is_never_split() {
        for cluster in ["👨‍👩‍👧‍👦", "👍🏽", "🇳🇴", "🏴󠁧󠁢󠁳󠁣󠁴󠁿", "e\u{301}"] {
            let content = format!("{}{cluster}tail", "a".repeat(1999));
            let pieces = chunks(&content, MAX_TEXT);
            assert!(pieces[1].starts_with(cluster), "{cluster}");
            assert_eq!(pieces.concat(), content);
        }
    }

    #[test]
    fn an_endless_cluster_is_still_cut() {
        let content = format!("ab{}", "\u{200d}".repeat(5000));
        let pieces = chunks(&content, MAX_TEXT);
        assert!(pieces.iter().all(|p| utf16_len(p) <= MAX_TEXT));
        assert_eq!(pieces.concat(), content);
    }
}
