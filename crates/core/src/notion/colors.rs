//! Notion colours to Mnemo swatch tokens.
//!
//! Matched by hue: every Notion background is near white, so plain RGB distance maps all of them
//! to `swatch1`. Where two tokens fit equally well, the one on Mnemo's formatting toolbar is used
//! so the colour stays editable. Nine Notion colours go into ten tokens, so some share one.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

const TEXT: [(&str, &str); 9] = [
    ("gray", "swatch1"),
    ("brown", "swatch7"),
    ("orange", "swatch8"),
    ("yellow", "swatch7"),
    ("green", "swatch6"),
    ("blue", "swatch3"),
    ("purple", "swatch2"),
    ("pink", "swatch5"),
    ("red", "swatch5"),
];

const BACKGROUND: [(&str, &str); 9] = [
    ("gray", "swatch1"),
    ("brown", "swatch8"),
    ("orange", "swatch8"),
    ("yellow", "swatch7"),
    ("green", "swatch6"),
    ("blue", "swatch9"),
    ("purple", "swatch2"),
    ("pink", "swatch5"),
    ("red", "swatch5"),
];

const BACKGROUND_SUFFIX: &str = "_background";

type Tokens = HashMap<String, String>;

pub struct ColorMap {
    text: Tokens,
    background: Tokens,
}

impl Default for ColorMap {
    fn default() -> Self {
        let owned = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Self { text: owned(&TEXT), background: owned(&BACKGROUND) }
    }
}

impl ColorMap {
    /// Reads overrides from JSON such as `{"text": {"brown": "swatch1"}, "background": {"red": ""}}`.
    /// An empty string drops the colour.
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let data: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if !data.is_object() {
            return Err("the colour map must be a JSON object".to_owned());
        }
        let mut map = Self::default();
        for (tokens, key) in [(&mut map.text, "text"), (&mut map.background, "background")] {
            for (color, token) in data[key].as_object().into_iter().flatten() {
                tokens.insert(color.clone(), token.as_str().unwrap_or_default().to_owned());
            }
        }
        Ok(map)
    }

    /// A Notion colour as `(foreground, background)`. It is one or the other, never both.
    pub fn resolve(&self, color: &str) -> (Option<String>, Option<String>) {
        let token = |tokens: &Tokens, name: &str| tokens.get(name).filter(|t| !t.is_empty()).cloned();
        match color.strip_suffix(BACKGROUND_SUFFIX) {
            Some(base) => (None, token(&self.background, base)),
            None => (token(&self.text, color), None),
        }
    }
}

/// Whether a callout in this colour becomes Mnemo's `warn` tone.
pub fn is_warning(color: &str) -> bool {
    matches!(color.strip_suffix(BACKGROUND_SUFFIX).unwrap_or(color), "red" | "orange" | "yellow")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_replace_and_drop_colours() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("colors.json");
        std::fs::write(&path, r#"{"text": {"brown": "swatch1", "gray": ""}}"#).unwrap();
        let map = ColorMap::from_file(&path).unwrap();
        assert_eq!(map.resolve("brown").0.as_deref(), Some("swatch1"));
        assert_eq!(map.resolve("gray"), (None, None));
        assert_eq!(map.resolve("blue").0.as_deref(), Some("swatch3"));
    }

    #[test]
    fn a_colour_is_text_or_background() {
        let map = ColorMap::default();
        assert_eq!(map.resolve("blue_background"), (None, Some("swatch9".into())));
        assert_eq!(map.resolve("default"), (None, None));
    }
}
