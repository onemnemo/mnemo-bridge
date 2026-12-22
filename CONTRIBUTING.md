# Contributing

Thanks for helping people move their notes. Mnemo Bridge is part of the Mnemo project and follows [Mnemo's contributing guide](https://github.com/onemnemo/mnemo/blob/main/CONTRIBUTING.md) and [coding standard](https://github.com/onemnemo/mnemo/blob/main/coding-standard.md). The points below are specific to this repository.

## Tests

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
```

The tests need no network and no Notion secret. Every API call is faked, and it should stay that way.

`crates/core/tests/package.rs` checks the output against what Mnemo's `BlockJsonConverter` and `wire.ts` read. Only change it after checking the Mnemo source, because it is what catches a format change before it breaks someone's import.

A development build keeps its Notion secret apart from the installed app's. Set `MNEMO_BRIDGE_API` to point it at a stand-in for Notion.

## Where changes go

Paths are in `crates/core/src` unless they say otherwise.

- **A Notion block type:** a case in `notion/convert.rs` (or `convert_layout.rs` and `convert_links.rs`) and a test in `tests/convert.rs`.
- **A Mnemo block type:** a payload in `mnemo.rs`, a case in `notion/reverse.rs`, and tests in both directions.
- **Colours:** `notion/colors.rs` for Notion to Mnemo and `notion/reverse_text.rs` for Mnemo to Notion. A note that goes to Mnemo and back must keep its colours.
- **API behaviour:** `notion/client.rs`. Writes are never cached, and never retried after a timeout or a server error, because Notion may already have applied them.
- **A new source:** see "Structure" in the [README](README.md#structure).
- **The app:** `app/web/` is plain HTML, CSS and JavaScript with no build step. Conversion logic stays in `crates/core`. Colours and components are copied from Mnemo, so change them there first. Explanations go behind an info icon unless they are needed to finish the step.
- **The icon:** edit the SVGs in `app/icons`, then run `npx @tauri-apps/cli icon` on each and copy `icon.ico` and `icon.png` from the first and `icon.icns` from the macOS one.

## Rules

1. **Nothing is dropped without a trace.** A block that can't be carried becomes a link or a placeholder, and the warnings name it.
2. **Output is deterministic.** Ids come from source ids through `mnemo::stable_id`, so exporting again updates notes instead of duplicating them.
3. **One bad item costs only itself.** Turn the failure into a warning with `Error::absorb` and continue.

## House style

- Commit subjects are `type(scope): subject`, lowercase and imperative. Scopes here are `pull`, `push`, `notion`, `gui`, `cli`, `release` and `repo`.
- No em or en dashes in code, comments, commits or copy. CI checks for them.
- Comment the why, and only when the code doesn't already say it.
- No `TODO`, `FIXME` or `HACK`. Open an issue instead.
- Keep files under about 400 lines. Add a module rather than grow one.

## Pull requests

- The tests pass.
- New behaviour has a test that fails without the change.
- Changes people will notice are in the README.

Contributions are licensed under Apache-2.0, the same as Mnemo.
