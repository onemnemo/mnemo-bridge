import * as bridge from "./bridge.js";
import { connect, restore } from "./connect.js";
import { chooseFile } from "./create.js";
import { $ } from "./dom.js";
import { choosePages, setOutput } from "./export.js";
import { offerUpdate } from "./update.js";
import "./tips.js";

const DIRECTIONS = { export: choosePages, create: chooseFile };

for (const button of document.querySelectorAll("[data-direction]")) {
  button.addEventListener("click", () => connect(DIRECTIONS[button.dataset.direction]));
}
for (const button of document.querySelectorAll("[data-window]")) {
  button.addEventListener("click", () => bridge.windowAction(button.dataset.window));
}
for (const button of document.querySelectorAll("[data-url]")) {
  button.addEventListener("click", () => bridge.openUrl(button.dataset.url));
}
bridge.on("maximized", (on) => document.body.classList.toggle("maximized", on));

/* The web view's own menu offers reload and inspect, which mean nothing here. Text fields keep it. */
addEventListener("contextmenu", (event) => {
  if (!event.target.closest("input, .selectable")) event.preventDefault();
});

document.documentElement.dataset.platform = navigator.userAgent.includes("Mac") ? "macos" : navigator.userAgent.includes("Linux") ? "linux" : "windows";
bridge.pageReady();

const state = await bridge.appState();
document.documentElement.dataset.platform = state.platform;
$("version").textContent = `Version ${state.version}`;
setOutput(state.defaultOutput);
restore(state.token);
offerUpdate();
