export const $ = (id) => document.getElementById(id);

export function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
}

export function icon(name, className = "icon") {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
  svg.setAttribute("class", className);
  use.setAttribute("href", `#${name}`);
  svg.append(use);
  return svg;
}

/** `**bold**` is the only markup in this app's own text. Everything else stays text. */
export function markup(text) {
  return text.split("**").map((part, i) => (i % 2 ? el("strong", { textContent: part }) : part));
}

export const plural = (count, word) => `${count.toLocaleString()} ${word}${count === 1 ? "" : "s"}`;

/** What to do about pages a stopped or failed run left in Notion. */
export function leftBehind(count) {
  const [was, it, is] = count === 1 ? ["was", "it", "it isn't"] : ["were", "them", "they aren't"];
  return `${plural(count, "page")} ${was} already created in Notion. Delete ${it} before you try again, so ${is} created twice.`;
}

export const fileName = (path) => path.split(/[\\/]/).pop();
