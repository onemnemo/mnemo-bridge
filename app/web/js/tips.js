import { $, icon, markup } from "./dom.js";

/* The info tip from Mnemo: opens on hover and focus, stays after a click, closes on Escape. */

const GAP = 10;
const tip = $("tip");
let owner = null;
let pinned = false;
let timer = 0;

function open(button) {
  if (owner && owner !== button) close();
  owner = button;
  tip.replaceChildren(...markup(button.dataset.tip));
  tip.hidden = false;
  button.setAttribute("aria-expanded", "true");

  const anchor = button.getBoundingClientRect();
  const middle = anchor.left + anchor.width / 2;
  const left = Math.min(Math.max(middle - tip.offsetWidth / 2, GAP), innerWidth - tip.offsetWidth - GAP);
  const above = anchor.bottom + tip.offsetHeight + 2 * GAP > innerHeight;
  tip.classList.toggle("above", above);
  tip.style.left = `${left}px`;
  tip.style.top = `${above ? anchor.top - tip.offsetHeight - GAP : anchor.bottom + GAP}px`;
  tip.style.setProperty("--arrow", `${middle - left}px`);
}

export function close() {
  clearTimeout(timer);
  owner?.setAttribute("aria-expanded", "false");
  owner = null;
  pinned = false;
  tip.hidden = true;
}

function later(action, ms) {
  clearTimeout(timer);
  timer = setTimeout(action, ms);
}

for (const button of document.querySelectorAll(".info")) {
  button.type = "button";
  button.append(icon("help"));
  button.setAttribute("aria-label", "More information");
  button.setAttribute("aria-description", button.dataset.tip.replaceAll("**", ""));
  button.setAttribute("aria-expanded", "false");
  button.addEventListener("pointerenter", () => later(() => open(button), 180));
  button.addEventListener("pointerleave", () => (pinned ? undefined : later(close, 120)));
  button.addEventListener("focus", () => open(button));
  button.addEventListener("blur", close);
  button.addEventListener("click", () => {
    clearTimeout(timer);
    open(button);
    pinned = true;
  });
}

tip.addEventListener("pointerenter", () => clearTimeout(timer));
tip.addEventListener("pointerleave", () => (pinned ? undefined : later(close, 120)));
addEventListener("resize", close);
addEventListener("keydown", (event) => event.key === "Escape" && close());
