import { $, el, leftBehind, markup } from "./dom.js";
import { close as closeTip } from "./tips.js";

const STEPS = { connect: 0, pages: 1, file: 1, export: 2, create: 2 };

let retry = null;
let back = "start";
let detail = "";

export function show(name) {
  closeTip();
  for (const screen of document.querySelectorAll(".screen")) screen.hidden = screen.id !== name;
  const step = STEPS[name];
  $("dots").hidden = step === undefined;
  if (step !== undefined) {
    $("dots").setAttribute("aria-valuenow", step + 1);
    [...$("dots").children].forEach((dot, i) => dot.classList.toggle("now", i === step));
  }
  // Screen readers announce the new screen from its heading.
  $(name).querySelector("h1").focus({ preventScroll: true });
}

/** Shows a failed call. `onRetry` runs after returning to the `from` screen. */
export function showProblem(problem, from, onRetry) {
  const { title, checks = [], pagesCreated = 0 } =
    typeof problem === "object" && problem?.title ? problem : { title: "Something went wrong", checks: [String(problem)] };
  detail = problem?.detail || title;
  back = from;
  retry = onRetry;
  const lines = [...checks];
  if (pagesCreated > 0) lines.push(leftBehind(pagesCreated));
  $("problem-title").textContent = title;
  $("problem-checks").replaceChildren(...lines.map((line) => el("p", { className: "next selectable" }, ...markup(line))));
  $("problem-retry").hidden = !onRetry;
  show("problem");
}

for (const button of document.querySelectorAll("[data-back]")) {
  button.addEventListener("click", () => show(button.dataset.back));
}

$("problem-back").addEventListener("click", () => show(back));

$("problem-retry").addEventListener("click", () => {
  show(back);
  retry();
});

$("problem-copy").addEventListener("click", async () => {
  await navigator.clipboard.writeText(detail);
  $("problem-copy").textContent = "Copied";
  setTimeout(() => ($("problem-copy").textContent = "Copy details"), 1600);
});
