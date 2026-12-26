//! Notion: pages into Mnemo notes through the API, and a Mnemo package back into pages.

mod assets;
mod client;
mod client_databases;
mod colors;
mod convert;
mod convert_layout;
mod convert_links;
mod finder;
mod http;
mod ids;
mod kept;
mod properties;
mod push;
mod push_database;
mod push_layout;
mod reverse;
mod reverse_schema;
mod reverse_text;
mod reverse_views;
mod rich_text;
mod schema;
mod views;
mod vocabulary;
mod walker;

pub use assets::AssetStore;
pub use client::{CancelFlag, Client, ClientOptions, API_ROOT, DEFAULT_VERSION};
pub use colors::ColorMap;
pub use convert::Stats;
pub use http::{Failure, Request, Response, Transport, Web};
pub use ids::{database_title, normalize_id, page_title};
pub use push::{push_package, PushOptions, PushResult};
pub use walker::{walk, Databases, WalkOptions, WalkResult};
