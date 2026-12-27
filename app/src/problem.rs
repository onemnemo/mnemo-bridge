//! Failures as the page shows them: what happened, what to do about it, and the raw error to copy.

use bridge_core::Error;
use serde::Serialize;

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub title: String,
    /// `**bold**` is the only markup the page reads.
    pub checks: Vec<String>,
    pub detail: String,
    /// Pages a failed run had already created in Notion.
    pub pages_created: usize,
}

impl Problem {
    pub fn new(title: &str, checks: &[&str]) -> Self {
        Self {
            title: title.to_owned(),
            checks: checks.iter().map(|check| check.to_string()).collect(),
            detail: title.to_owned(),
            pages_created: 0,
        }
    }

    pub fn detail(mut self, detail: impl ToString) -> Self {
        self.detail = detail.to_string();
        self
    }

    pub fn unexpected(detail: impl ToString) -> Self {
        let detail = detail.to_string();
        Self::new("Something went wrong", &[&detail]).detail(&detail)
    }
}

impl From<Error> for Problem {
    fn from(error: Error) -> Self {
        let problem = match &error {
            Error::Package(message) => Self::new("The file could not be read or written", &[message]),
            Error::Notion { status: Some(401), .. } => Self::new(
                "Notion didn't accept that secret",
                &[
                    "The secret starts with **ntn_**. Check that all of it was copied.",
                    "If you deleted the integration and made a new one, use the new secret.",
                ],
            ),
            Error::Notion { status: Some(404), .. } => Self::new(
                "Notion couldn't find that page",
                &["In Notion, open the page and add your integration under **⋯ > Connections**."],
            ),
            Error::Notion { status: Some(403), .. } => Self::new(
                "The integration isn't allowed to do that",
                &["In your integration's settings, allow it to **read** and **insert** content."],
            ),
            Error::Notion { status: None, .. } => Self::new(
                "Notion could not be reached",
                &["Check your internet connection and try again."],
            ),
            other => Self::new("Notion returned an error", &[&other.to_string()]),
        };
        problem.detail(&error)
    }
}
