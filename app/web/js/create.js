import * as bridge from "./bridge.js";
import { token } from "./connect.js";
import { ContentList } from "./content.js";
import { $, fileName, leftBehind, plural } from "./dom.js";
import { finish, run } from "./run.js";
import { show, showProblem } from "./screens.js";

let file = null;

const parents = new ContentList({
  screen: "file",
  list: "parents-list",
  filter: "parents-filter",
  refresh: "parents-refresh",
  control: "radio",
  accept: (item) => !item.database,
  onChange: refresh,
});

function refresh() {
  $("file-next").disabled = !file || !parents.chosen.length;
}

export function chooseFile() {
  show("file");
  parents.open();
}

async function use(picking) {
  try {
    const picked = await picking;
    if (!picked) return;
    file = picked;
    $("drop").classList.add("chosen");
    $("drop-name").textContent = fileName(file.path);
    $("drop-facts").replaceChildren(plural(file.notes, "note"));
    refresh();
  } catch (problem) {
    showProblem(problem, "file");
  }
}

$("drop").addEventListener("click", () => use(bridge.pickPackage()));

const canDrop = () => !$("file").hidden;
bridge.on("file-over", (over) => $("drop").classList.toggle("over", over && canDrop()));
bridge.on("file-dropped", (path) => {
  $("drop").classList.remove("over");
  if (path && canDrop()) use(bridge.inspectPackage(path));
});

$("file-next").addEventListener("click", () => {
  $("create-title").textContent = `Add ${plural(file.notes, "note")} to Notion`;
  $("create-file").textContent = fileName(file.path);
  $("create-parent").textContent = parents.chosen[0].title;
  show("create");
});

$("create-run").addEventListener("click", start);

async function start() {
  const parent = parents.chosen[0];
  const params = { token: token(), package: file.path, parent: parent.id, uploadImages: $("images").checked };
  const result = await run("Adding notes", "create", start, (onStep) => bridge.createInNotion(params, onStep));
  if (!result) return;
  if (result.cancelled) {
    const next = result.pages ? leftBehind(result.pages) : "Nothing was added.";
    return finish({ stopped: true, title: "Stopped", next, warnings: result.warnings });
  }
  finish({
    title: `${plural(result.notes, "note")} added`,
    missing: result.incomplete && `${plural(result.incomplete, "note")} ${result.incomplete === 1 ? "is" : "are"} missing or incomplete in Notion.`,
    facts: [result.databases && plural(result.databases, "database"), result.images && plural(result.images, "image")],
    next: `Open **${parent.title.replaceAll("**", "")}** in Notion to see them.`,
    warnings: result.warnings,
  });
}
