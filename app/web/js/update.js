import * as bridge from "./bridge.js";
import { $ } from "./dom.js";
import { show, showProblem } from "./screens.js";

export async function offerUpdate() {
  const release = await bridge.checkForUpdate();
  if (!release) return;
  $("update-open").textContent = `Update to ${release.version}`;
  $("update-open").hidden = false;
  $("update-title").textContent = `Version ${release.version}`;
  $("update-notes").textContent = release.notes;
}

$("update-open").addEventListener("click", () => show("update"));

$("update-install").addEventListener("click", async function install() {
  setBusy(true);
  try {
    await bridge.installUpdate((percent) => ($("update-bar").firstElementChild.style.width = `${percent}%`));
  } catch (problem) {
    setBusy(false);
    showProblem(problem, "update", install);
  }
});

function setBusy(busy) {
  $("update-install").disabled = busy;
  $("update-later").disabled = busy;
  $("update-bar").hidden = !busy;
  $("update-bar").firstElementChild.style.width = "0";
}
