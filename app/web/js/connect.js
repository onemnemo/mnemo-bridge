import * as bridge from "./bridge.js";
import { $ } from "./dom.js";
import { show } from "./screens.js";

let next = null;

export const token = () => $("token").value.trim();

const refresh = () => ($("connect-next").disabled = !token());

export function restore(saved) {
  $("token").value = saved;
  $("remember").checked = Boolean(saved);
  refresh();
}

export function connect(onConnected) {
  next = onConnected;
  show("connect");
  if (!token()) $("token").focus();
}

$("token").addEventListener("input", refresh);

$("token-show").addEventListener("click", () => {
  const shown = $("token").type === "password";
  $("token").type = shown ? "text" : "password";
  $("token-show").classList.toggle("shown", shown);
  $("token-show").setAttribute("aria-pressed", shown);
});

$("remember").addEventListener("change", () => bridge.rememberToken(token(), $("remember").checked));

$("connect-form").addEventListener("submit", (event) => {
  event.preventDefault();
  if (!token()) return;
  bridge.rememberToken(token(), $("remember").checked);
  next();
});
