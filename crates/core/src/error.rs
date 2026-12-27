use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone)]
pub enum Error {
    /// Never caught at the item level, so a stopped run unwinds instead of skipping items.
    Cancelled,
    /// A failed API call. `status` is the HTTP status when there was one.
    Notion { message: String, status: Option<u16> },
    Package(String),
}

impl Error {
    pub fn notion(message: impl Into<String>, status: Option<u16>) -> Self {
        Self::Notion { message: message.into(), status }
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Notion { status, .. } => *status,
            _ => None,
        }
    }

    /// Hands back a failure one item can absorb, and passes a cancellation on.
    pub fn absorb(self) -> Result<Self> {
        match self {
            Self::Cancelled => Err(self),
            other => Ok(other),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("stopped"),
            Self::Notion { message, .. } | Self::Package(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}
