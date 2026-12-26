//! Converts notes between Mnemo packages and other apps. Each app lives in its own module.

pub mod database;
mod error;
mod json;
pub mod mnemo;
pub mod notion;
pub mod package;

pub use error::{Error, Result};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The stack a conversion needs. Deeply nested pages recurse further than the default allows.
pub const STACK_BYTES: usize = 32 * 1024 * 1024;

/// What a running conversion reports. The listener stops the run by returning an error.
pub enum Progress<'a> {
    Message(&'a str),
    /// Fetching a chosen page and what is below it, before any of it is converted.
    Reading { index: usize, total: usize, title: &'a str },
    Item { index: usize, total: usize, title: &'a str },
}

pub type Listener<'a> = dyn FnMut(Progress<'_>) -> Result<()> + 'a;
