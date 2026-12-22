import * as bridge from "./bridge.js";
import { $, el, markup, plural } from "./dom.js";
import { show, showProblem } from "./screens.js";

/** What closing the app in the middle of a run means. */
const LEAVING = {
  export: "Nothing is saved until the export is done.",
  create: "The notes added so far stay in Notion, and adding them again creates them twice.",
};

let title = "";
let reading = false;
let startedAt = 0;
let file = "";

/** Shows the progress screen while `work` runs. Gives nothing back when it failed. */
export async function run(name, from, again, work) {
  title = name;
  enter(false);
  $("stop").disabled = false;
  $("stop").textContent = "Stop";
  step({ text: "", index: 0, total: 0 });
  $("closing-text").textContent = LEAVING[from];
  show("working");
  try {
    return await work(step);
  } catch (problem) {
    showProblem(problem, from, again);
  } finally {
    $("closing").close();
  }
}

bridge.on("close-asked", () => {
  // The run may have ended on the way here.
  if ($("working").hidden) bridge.windowAction("close");
  else if (!$("closing").open) $("closing").showModal();
});
$("closing-stay").addEventListener("click", () => $("closing").close());
$("closing-leave").addEventListener("click", () => bridge.windowAction("force-close"));

/** Starts a stage. Its count and its pace begin from zero. */
function enter(isReading) {
  reading = isReading;
  startedAt = Date.now();
  $("working-title").textContent = reading ? "Reading pages" : title;
  $("working-bar").classList.add("waiting");
}

function step({ text, index, total, reading: isReading = reading }) {
  if (isReading !== reading) enter(isReading);
  const bar = $("working-bar");
  $("working-current").textContent = text;
  bar.classList.toggle("waiting", !total);
  // The current page isn't done yet, so it doesn't count.
  const percent = total ? Math.round(((index - 1) / total) * 100) : 0;
  bar.firstElementChild.style.width = total ? `${percent}%` : "";
  if (total) bar.setAttribute("aria-valuenow", percent);
  else bar.removeAttribute("aria-valuenow");
  $("working-count").textContent = total ? `${index} of ${total}` : "";
  $("working-left").textContent = total ? timeLeft(index, total) : "";
}

/** Empty until the pace has settled. */
function timeLeft(index, total) {
  const elapsed = Date.now() - startedAt;
  if (index < 3 || elapsed < 5000) return "";
  const minutes = ((elapsed / (index - 1)) * (total - index + 1)) / 60000;
  if (minutes < 1) return "Less than a minute left";
  return `About ${plural(Math.round(minutes), "minute")} left`;
}

$("stop").addEventListener("click", () => {
  $("stop").disabled = true;
  $("stop").textContent = "Stopping";
  bridge.stopRun();
});

/** `missing` says what was left out. It opens the list of warnings, which say why. */
export function finish({ title: heading, missing, facts = [], next, warnings = [], file: made = "", stopped = false }) {
  file = made;
  $("result-badge").firstElementChild.setAttribute("href", stopped ? "#stopped" : missing ? "#alert" : "#done");
  $("result-badge").classList.toggle("ok", !stopped && !missing);
  $("result-badge").classList.toggle("bad", !!missing);
  $("result-title").textContent = heading;
  $("result-facts").replaceChildren(...facts.filter(Boolean).map((fact) => el("span", { textContent: fact })));
  $("result-next").replaceChildren(...markup(next));
  $("result-missing").textContent = missing || "";
  $("result-missing").hidden = !missing;
  $("reveal").hidden = !made;
  $("warnings").hidden = !warnings.length;
  $("warnings").open = !!missing;
  $("warnings-title").textContent = missing ? "What went wrong" : `${plural(warnings.length, "thing")} didn't convert exactly`;
  $("warnings-list").replaceChildren(...warnings.map((warning) => el("li", { textContent: warning.charAt(0).toUpperCase() + warning.slice(1) })));
  show("result");
}

$("reveal").addEventListener("click", () => bridge.reveal(file));
$("again").addEventListener("click", () => show("start"));
