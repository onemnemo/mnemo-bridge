import * as bridge from "./bridge.js";
import { token } from "./connect.js";
import { $, el, icon } from "./dom.js";
import { showProblem } from "./screens.js";

/** A searchable list of what the integration can see. `control` is "checkbox" or "radio". */
export class ContentList {
  constructor({ screen, list, filter, refresh, control, accept = () => true, onChange }) {
    Object.assign(this, { screen, list: $(list), filter: $(filter), control, accept, onChange });
    this.items = [];
    this.rows = [];
    this.loadedFor = "";
    this.filter.addEventListener("input", () => this.search());
    this.list.addEventListener("change", () => this.onChange());
    this.list.addEventListener("keydown", (event) => this.move(event));
    $(refresh).addEventListener("click", () => this.load());
  }

  /** Loads again only when the secret changed, since another one can see other pages. */
  open() {
    if (this.loadedFor !== token()) this.load();
  }

  async load() {
    const key = token();
    this.loading = key;
    this.loadedFor = "";
    this.fill([]);
    this.say("Loading pages");
    try {
      const items = await bridge.listContent(key);
      if (this.loading !== key) return;
      this.loadedFor = key;
      this.fill(items.filter(this.accept));
    } catch (problem) {
      if (this.loading !== key) return;
      this.say("Nothing loaded");
      // Back leads to the secret, and a retry comes through it again.
      if (!$(this.screen).hidden) showProblem(problem, "connect", () => $("connect-form").requestSubmit());
    }
  }

  say(message) {
    this.list.replaceChildren(el("p", { className: "message", textContent: message }));
  }

  fill(items) {
    this.items = items;
    this.filter.value = "";
    this.rows = items.map((item) => {
      const input = el("input", { type: this.control, className: this.control, name: this.screen, value: item.id });
      // Sub-pages come with their parent, so only the top level starts out chosen.
      input.checked = this.control === "checkbox" && !item.nested;
      const glyph = el("span", { className: "glyph" }, item.emoji || icon(item.database ? "database" : "page"));
      const place = el("span", { className: "place", textContent: item.nested ? "In another page" : "" });
      return el("label", { className: "item" }, input, glyph, el("span", { className: "title", textContent: item.title }), place);
    });
    this.empty = el("p", { className: "message", textContent: items.length ? "No matches" : "No pages", hidden: items.length > 0 });
    this.list.replaceChildren(...this.rows, this.empty);
    this.onChange();
  }

  search() {
    const wanted = this.filter.value.trim().toLowerCase();
    let shown = 0;
    this.items.forEach((item, i) => {
      const hit = item.title.toLowerCase().includes(wanted);
      this.rows[i].hidden = !hit;
      shown += hit;
    });
    if (this.empty) this.empty.hidden = shown > 0;
  }

  /** Arrow keys walk the checkboxes. Radio buttons already do this. */
  move(event) {
    const by = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (!by || this.control !== "checkbox") return;
    const rows = this.rows.filter((row) => !row.hidden);
    const next = rows[rows.indexOf(event.target.closest(".item")) + by];
    if (!next) return;
    event.preventDefault();
    next.control.focus();
  }

  get chosen() {
    return this.items.filter((_, i) => this.rows[i].control.checked);
  }

  check(on, matching) {
    this.items.forEach((item, i) => matching(item) && (this.rows[i].control.checked = on));
    this.onChange();
  }
}
