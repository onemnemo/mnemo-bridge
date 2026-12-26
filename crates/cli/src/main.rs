//! The command line for Mnemo Bridge. Each source has its own command.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use bridge_core::notion::{
    normalize_id, push_package, walk, AssetStore, Client, ClientOptions, ColorMap, Databases, PushOptions, PushResult,
    WalkOptions, WalkResult, Web, API_ROOT, DEFAULT_VERSION,
};
use bridge_core::package::{write_package, Package};
use bridge_core::{Progress, Result, STACK_BYTES, VERSION};
use clap::{Args, Parser, Subcommand};

const PULL_HELP: &str = "\
Setup:
  1. Create an internal integration at https://www.notion.so/my-integrations and copy its secret.
  2. In Notion, open each top-level page you want to move and add the integration under
     ... > Connections. Sub-pages are included.
  3. Set NOTION_TOKEN to the secret.

Examples:
  mnemo-bridge notion pull -o notes.mnemo
  mnemo-bridge notion pull --page https://www.notion.so/My-Page-abc123 --covers
  mnemo-bridge notion pull --database 1234abcd --databases-as folder

Then import the file in Mnemo under Notes > Import.";

/// Moves notes between Mnemo and other apps.
#[derive(Parser)]
#[command(name = "mnemo-bridge", version)]
struct Cli {
    #[command(subcommand)]
    source: Source,
}

#[derive(Subcommand)]
enum Source {
    /// Pull Notion pages into a .mnemo file, or push one into Notion
    #[command(subcommand)]
    Notion(Notion),
}

#[derive(Subcommand)]
enum Notion {
    /// Notion pages to a .mnemo file
    #[command(after_help = PULL_HELP)]
    Pull(Pull),
    /// A .mnemo file to Notion pages
    Push(Push),
}

#[derive(Args)]
struct Api {
    /// Notion integration secret
    #[arg(long, env = "NOTION_TOKEN", hide_env_values = true)]
    token: String,
    /// Notion API version. Views and databases with several data sources need 2025-09-03 or later
    #[arg(long, value_name = "YYYY-MM-DD", default_value = DEFAULT_VERSION)]
    notion_version: String,
    /// Requests per second. Notion allows about 3
    #[arg(long, value_name = "N", default_value_t = 2.5)]
    rate: f64,
    #[arg(long, hide = true, default_value = API_ROOT)]
    api_root: String,
    /// Only print the summary
    #[arg(short, long)]
    quiet: bool,
}

impl Api {
    fn client(&self, cache_dir: Option<PathBuf>) -> Client {
        let options = ClientOptions {
            api_root: self.api_root.clone(),
            version: self.notion_version.clone(),
            cache_dir,
            requests_per_second: self.rate,
            ..ClientOptions::default()
        };
        Client::new(&self.token, Web::new(Duration::from_secs(60)), options)
    }

    fn listen(&self, progress: Progress) -> Result<()> {
        if !self.quiet {
            match progress {
                Progress::Message(message) => println!("{message}"),
                Progress::Reading { index, total, title } => println!("Reading [{index}/{total}] {title}"),
                Progress::Item { index, total, title } => println!("[{index}/{total}] {title}"),
            }
        }
        Ok(())
    }
}

#[derive(Args)]
struct Pull {
    /// Convert this page and its sub-pages. Repeatable. Without --page and --database, everything
    /// the integration can see is converted
    #[arg(long, value_name = "ID_OR_URL")]
    page: Vec<String>,
    /// Convert this database and its rows. Repeatable
    #[arg(long, value_name = "ID_OR_URL")]
    database: Vec<String>,
    /// What a database becomes. Databases need Mnemo 0.10.0 or later. A folder has a note for each row
    #[arg(long, value_parser = ["database", "folder"], default_value = "database")]
    databases_as: String,
    /// Skip databases
    #[arg(long)]
    no_databases: bool,
    /// Stop after this many pages
    #[arg(long, value_name = "N")]
    limit: Option<usize>,
    /// The file to write
    #[arg(short, long, value_name = "FILE", default_value = "notion-export.mnemo")]
    output: PathBuf,
    /// The Mnemo folder to import into. Use "" for the top level
    #[arg(long, value_name = "NAME", default_value = "Notion")]
    folder: String,
    /// Include page covers
    #[arg(long)]
    covers: bool,
    /// How to keep the fields of a row that isn't in a database any more. Labels always become tags
    #[arg(long, value_parser = ["table", "none"], default_value = "table")]
    db_properties: String,
    /// JSON file that overrides which Mnemo colour each Notion colour becomes
    #[arg(long, value_name = "FILE")]
    color_map: Option<PathBuf>,
    /// Convert and report without writing a file
    #[arg(long)]
    dry_run: bool,
    /// Where API responses are cached, so running again is fast
    #[arg(long, value_name = "DIR", default_value = ".notion-cache")]
    cache_dir: PathBuf,
    /// Don't cache API responses
    #[arg(long)]
    no_cache: bool,
    #[command(flatten)]
    api: Api,
}

#[derive(Args)]
struct Push {
    /// The .mnemo file
    package: PathBuf,
    /// The Notion page to create the pages under. The integration must be connected to it
    #[arg(long, value_name = "ID_OR_URL")]
    parent: String,
    /// Leave images out
    #[arg(long)]
    no_images: bool,
    /// Push at most this many notes
    #[arg(long, value_name = "N")]
    limit: Option<usize>,
    #[command(flatten)]
    api: Api,
}

fn main() -> ExitCode {
    let source = Cli::parse().source;
    let work = move || match source {
        Source::Notion(Notion::Pull(args)) => pull(&args),
        Source::Notion(Notion::Push(args)) => push(&args),
    };
    let thread = std::thread::Builder::new().stack_size(STACK_BYTES).spawn(work);
    let done = thread.map_err(|e| e.to_string()).and_then(|t| t.join().unwrap_or_else(|_| Err("Stopped by an unexpected error.".into())));
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn pull(args: &Pull) -> std::result::Result<(), String> {
    let colors = match &args.color_map {
        Some(path) => ColorMap::from_file(path).map_err(|e| format!("Could not read the colour map: {e}"))?,
        None => ColorMap::default(),
    };
    let client = args.api.client((!args.no_cache).then(|| args.cache_dir.clone()));
    let mut assets = AssetStore::new(&client);
    let options = WalkOptions {
        root_folder: args.folder.clone(),
        property_table: args.db_properties == "table",
        databases: match args.databases_as.as_str() {
            _ if args.no_databases => Databases::Skip,
            "folder" => Databases::Folders,
            _ => Databases::Keep,
        },
        covers: args.covers,
        limit: args.limit,
    };
    let result = walk(&client, &colors, &mut assets, &options, &args.page, &args.database, &mut |p| args.api.listen(p))
        .map_err(|e| e.to_string())?;
    if result.notes.is_empty() {
        for warning in &result.warnings {
            eprintln!("  warning: {warning}");
        }
        return Err("No pages were converted. The integration may not be added to any page yet. In Notion, open a page and add it under ... > Connections.".to_owned());
    }
    report(&result, &client, args.api.quiet);
    if args.dry_run {
        println!("Dry run, so no file was written.");
        return Ok(());
    }

    let output = &args.output;
    let version = format!("mnemo-bridge {VERSION}");
    write_package(output, &result.notes, &result.folders, &result.databases, &assets.files, &version, time::OffsetDateTime::now_utc())
        .map_err(|e| e.to_string())?;
    // Read back, so a damaged file is caught here and not by a failed import.
    let written = Package::read(output).map_err(|e| format!("The file failed its check: {e}"))?;
    if written.notes.len() != result.notes.len() {
        return Err("The file failed its check: some notes are missing.".to_owned());
    }
    println!(
        "\nWrote {}: {} note(s), {} database(s), {} folder(s), {} image(s).",
        output.display(),
        written.notes.len(),
        result.databases.len(),
        written.folders.len(),
        written.assets.len()
    );
    if !result.warnings.is_empty() {
        let log = output.with_extension("warnings.txt");
        std::fs::write(&log, result.warnings.join("\n")).map_err(|e| format!("Could not write {}: {e}", log.display()))?;
        println!("{} warning(s) written to {}", result.warnings.len(), log.display());
    }
    println!("\nImport it in Mnemo under Notes > Import.");
    if !result.databases.is_empty() {
        println!("Databases need Mnemo 0.10.0 or later.");
    }
    Ok(())
}

fn report(result: &WalkResult, client: &Client, quiet: bool) {
    let stats = &result.stats;
    println!(
        "\nConverted {} note(s) into {} folder(s): {} block(s), {} image(s), {} equation(s).",
        result.notes.len(),
        result.folders.len(),
        stats.blocks,
        stats.images,
        stats.equations
    );
    if result.skipped > 0 {
        println!("{} page(s) or database(s) could not be exported. The warnings say why.", result.skipped);
    }
    if quiet {
        return;
    }
    if !stats.dropped.is_empty() {
        let kinds: Vec<String> = stats.dropped.iter().map(|(kind, count)| format!("{kind} x{count}")).collect();
        println!("Notion blocks with no match in Mnemo, skipped: {}", kinds.join(", "));
    }
    println!("API: {} request(s), {} served from cache.", client.request_count(), client.cache_hits());
}

fn push(args: &Push) -> std::result::Result<(), String> {
    let client = args.api.client(None);
    let options = PushOptions { upload_images: !args.no_images, limit: args.limit };
    let mut result = PushResult::default();
    let parent = normalize_id(&args.parent);
    let done = push_package(&client, &args.package, &parent, &options, &mut result, &mut |p| args.api.listen(p));
    println!(
        "\nCreated {} page(s) and database(s), {} block(s), {} image(s) uploaded.",
        result.pages, result.blocks, result.images
    );
    if result.incomplete > 0 {
        println!("{} note(s) are missing or incomplete in Notion. The warnings say why.", result.incomplete);
    }
    for warning in &result.warnings {
        println!("  warning: {warning}");
    }
    done.map_err(|e| format!("Stopped early. Pages already created stay in Notion. {e}"))
}
