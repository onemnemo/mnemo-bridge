import * as bridge from "./bridge.js";
import { token } from "./connect.js";
import { ContentList } from "./content.js";
import { $, fileName, plural } from "./dom.js";
import { finish, run } from "./run.js";
import { show } from "./screens.js";

let output = "";
/** Set by the save dialog, which has already asked about replacing the file. */
let picked = false;

const isTop = (item) => !item.nested;

const pages = new ContentList({
  screen: "pages",
  list: "pages-list",
  filter: "pages-filter",
  refresh: "pages-refresh",
  control: "checkbox",
  onChange() {
    const chosen = pages.chosen;
    const top = pages.items.filter(isTop);
    const topChosen = chosen.filter(isTop).length;
    $("pages-count").textContent = pages.items.length ? `${chosen.length} of ${pages.items.length} selected` : "";
    $("pages-all").disabled = !top.length;
    $("pages-all").checked = top.length > 0 && topChosen === top.length;
    $("pages-all").indeterminate = chosen.length > 0 && topChosen < top.length;
    $("pages-next").disabled = !chosen.length;
  },
});

export function choosePages() {
  show("pages");
  pages.open();
}

export function setOutput(path) {
  output = path;
  $("output-name").textContent = fileName(path);
  $("output-name").title = path;
}

$("pages-all").addEventListener("change", (event) => {
  const on = event.target.checked;
  pages.check(on, on ? isTop : () => true);
});

$("pages-next").addEventListener("click", async () => {
  const databases = pages.chosen.filter((item) => item.database).length;
  const counts = [plural(pages.chosen.length - databases, "page"), plural(databases, "database")];
  $("export-title").textContent = `Export ${counts.filter((count) => !count.startsWith("0 ")).join(" and ")}`;
  if (!picked) setOutput(await bridge.unusedOutput(output));
  show("export");
});

$("output-pick").addEventListener("click", async () => {
  const path = await bridge.pickOutput(output);
  if (!path) return;
  picked = true;
  setOutput(path);
});

$("export-run").addEventListener("click", start);

async function start() {
  const ids = (database) => pages.chosen.filter((item) => item.database === database).map((item) => item.id);
  const folder = $("folder").value.trim();
  const params = {
    token: token(),
    output,
    pageIds: ids(false),
    databaseIds: ids(true),
    folder,
    covers: $("covers").checked,
    keepDatabases: $("databases").checked,
    limit: Math.floor($("limit").value) || null,
  };
  const result = await run("Exporting", "export", start, (onStep) => bridge.exportFromNotion(params, onStep));
  if (!result) return;
  if (result.cancelled) return finish({ stopped: true, title: "Export stopped", next: "Nothing was saved." });
  picked = false;
  finish({
    title: `${plural(result.notes, "note")} exported`,
    missing: result.skipped && `${plural(result.skipped, "page")} ${result.skipped === 1 ? "is" : "are"} missing or incomplete.`,
    facts: [
      fileName(result.path),
      size(result.bytes),
      result.databases && plural(result.databases, "database"),
      result.images && plural(result.images, "image"),
    ],
    next: [
      "In Mnemo, choose this file under **Notes > Import**.",
      folder && `The notes go in the folder **${folder.replaceAll("**", "")}**.`,
      result.databases && "Databases need Mnemo 0.10.0 or later.",
    ].filter(Boolean).join(" "),
    warnings: result.warnings,
    file: result.path,
  });
}

function size(bytes) {
  return bytes < 1024 * 1024 ? `${Math.max(1, Math.round(bytes / 1024))} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}
