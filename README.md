# Mnemo Bridge

Import and export notes between [Mnemo](https://github.com/onemnemo/mnemo) and external services.

Mnemo Bridge handles conversions that require API access rather than a file-based importer. It runs locally and preserves note structure and formatting wherever the destination supports it.

**Supported integrations:** [Notion](https://www.notion.so) (bidirectional). More integrations are planned.

<p align="center">
  <img src="docs/screenshots/start.png" alt="The start screen, with Notion to Mnemo and Mnemo to Notion" width="49%">
  <img src="docs/screenshots/choose-pages.png" alt="Choosing Notion pages to export" width="49%">
</p>

## Download

Get the latest version from [GitHub Releases](https://github.com/onemnemo/mnemo-bridge/releases/latest).

| Platform | File |
| --- | --- |
| Windows | `MnemoBridge-win-Setup.exe` |
| macOS (Apple Silicon) | `MnemoBridge-osx-Setup.pkg` |
| Linux | `MnemoBridge.AppImage` |

Windows builds are currently unsigned. On Linux, make the AppImage executable with `chmod +x`. It needs WebKitGTK 4.1 (`libwebkit2gtk-4.1-0` on Ubuntu and Debian) and may need `libfuse2`.

Installed versions check for updates on startup and ask before installing.

## Notion

Move pages between Mnemo and Notion, including nested pages, images, tables, equations, callouts, colours, and other formatting.

- **Notion → Mnemo:** Export pages and databases as a `.mnemo` package, then import it through **Notes → Import**.
- **Mnemo → Notion:** Create Notion pages directly, including images and nested notes.

### Connect

1. Create an integration at [notion.so/my-integrations](https://www.notion.so/my-integrations) and copy its secret.
2. In Notion, open a top-level page and select **⋯ → Connections → your integration**. Repeat for other top-level pages you want to access.
3. Enter the secret in Mnemo Bridge.

**Remember on this computer** saves the secret in your system keychain, or in `~/.mnemo-bridge/config.json` if there is no keychain.

Exporting to Notion requires permission to insert content into the destination page.

### Compatibility

Most note content transfers in both directions:

- Rich text, headings, lists, checklists, links, and colours
- Tables, columns, callouts, code, and equations
- Images, captions, and nested pages
- Databases with their fields, values, and views

Some features need special handling:

| Feature | Behaviour |
| --- | --- |
| Databases | Need Mnemo 0.10.0 or later. Turn off **Keep databases** or pass `--databases-as folder` to get folders of notes instead |
| Page covers | Included when you turn on **Page covers** or pass `--covers` |
| Toggles | Content preserved, collapsed state lost |
| Attachments | Non-image files become links. Links to files stored in Notion expire within an hour |
| Images | PNG, JPEG, GIF, WebP and BMP are copied. TIFF and ICO become PNG. Other formats become links |
| Database fields | Formulas and rollups keep their results. People, relations, files, and other types Mnemo doesn't have become text |
| Database views | Tables, boards, and lists are kept. Galleries become lists. Calendars, timelines, and maps become tables. Forms, charts, and dashboards are left out. Calculations and hidden groups aren't kept in either direction |
| Database filters | Kept when all conditions must match. Filters joined with "or" and relative dates such as "past week" are left out |
| Row order | Rows arrive in the order they were created, not in one made by hand |
| Rows without a status | Notion may show its default status for them |
| Created and edited times | Become date fields in Notion with the times from Mnemo. Mnemo sets the edited time to the time of the import |
| Notion-only features | Unsupported blocks and linked databases aren't preserved |
| Folders | Converted to parent pages in Notion |

Notion supports only three heading levels and has different colour and table limitations. Equations exceeding its 1,000-character limit become code blocks.

Skipped or converted content is reported in the export warnings. Custom colour mappings are supported through `--color-map FILE`.

## Command line

The CLI does the same conversions as the app. Build it with [Rust](https://rustup.rs):

```bash
cargo install --git https://github.com/onemnemo/mnemo-bridge bridge-cli
export NOTION_TOKEN=ntn_...
```

On PowerShell, set the token using `$env:NOTION_TOKEN = "ntn_..."`.

**Notion → Mnemo**

```bash
# Export accessible pages
mnemo-bridge notion pull -o notes.mnemo

# Export specific content
mnemo-bridge notion pull --page PAGE_URL --covers
mnemo-bridge notion pull --database DATABASE_ID

# Turn databases into folders of notes, for Mnemo before 0.10.0
mnemo-bridge notion pull --databases-as folder
```

**Mnemo → Notion**

```bash
mnemo-bridge notion push notes.mnemo --parent PARENT_PAGE_URL
```

Use `mnemo-bridge notion pull --help` to see all options.

### Things to know

- **Caching:** Notion API responses are cached in `.notion-cache/`. Use `--no-cache` to fetch updated content.
- **Reimporting:** Exported notes retain their Notion IDs. Use Mnemo's **Replace** option to update existing notes. This also replaces fields and views you changed in Mnemo.
- **Interrupted uploads:** Pages already created in Notion remain there. Remove them before retrying to prevent duplicates.

## Development

The app is written in Rust with [Tauri](https://tauri.app). It shows its page in the web view the system already has, so no browser is bundled. Linux builds need `libwebkit2gtk-4.1-dev`, `libgtk-3-dev` and `libdbus-1-dev`.

```bash
cargo run -p bridge-app      # the app
cargo run -p bridge-cli -- notion pull --help
cargo test --workspace
cargo build --release -p bridge-app
```

Tests run offline.

### Structure

```text
app/
├── src/           # Window, commands, saved secret, updates
└── web/           # Interface, plain HTML, CSS and JavaScript
crates/
├── cli/           # Command line
└── core/src/
    ├── mnemo.rs    # Note model
    ├── database.rs # Database model
    ├── package.rs  # .mnemo files
    └── notion/     # Notion API and converters
packaging/         # What macOS and Linux need around the app
```

Each integration is a module in `crates/core` and uses the shared note model and package format. To add one, write its converter, register its CLI commands and add its screens to the app.

### Releases

Releases are built through [GitHub Actions](.github/workflows/release.yml) for Windows, macOS, and Linux using [Velopack](https://velopack.io).

Update `version` in `Cargo.toml` and push a matching tag:

```bash
git tag v1.2.0
git push origin v1.2.0
```

The workflow runs tests, builds installers, and publishes the release. macOS signing requires the organization's Apple credentials; Windows signing is not yet configured.

Pre-release versions are not offered as automatic updates. The `MnemoBridge` pack ID and executable name must stay the same for updates to work. The `velopack` crate and `VPK_VERSION` in the workflow must match.

## Troubleshooting

| Problem | Solution |
| --- | --- |
| No Notion pages found | Connect the integration to each top-level page |
| Mnemo rejects the package | Tables require Mnemo from mid-2026 or later |
| Database missing | Connect the integration to the page that holds the original. A linked database only shows it |
| Databases missing in Mnemo | Update Mnemo to 0.10.0 or later |
| Notion returns 404 | Connect the integration to the destination parent page |

## License

[Apache-2.0](LICENSE)