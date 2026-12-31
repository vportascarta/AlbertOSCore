// Outils communs aux pages. Tout texte passe par le DOM, jamais par du HTML : le
// contenu vient aussi de modules et de serveurs tiers.
import { language, locale, texts } from "/lang.js";

/** Crée un élément. Une propriété connue de l'élément est affectée, sinon c'est un attribut. */
export function h(tag, props = {}, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(props)) {
    if (value === undefined || value === null) continue;
    if (name.startsWith("on")) element.addEventListener(name.slice(2), value);
    else if (name === "class") element.className = value;
    else if (typeof value === "boolean" || name === "value") element[name] = value;
    else element.setAttribute(name, value);
  }
  element.append(...children.flat().filter((child) => child !== null && child !== undefined && child !== false));
  return element;
}

export const icon = (name, props = {}) => h("wa-icon", { name, ...props });

/** Icône posée au début d'un bouton. */
export const start = (name) => icon(name, { slot: "start" });

const fill = (text, values) => text.replace(/\{(\w+)\}/g, (whole, name) => (name in values ? values[name] : whole));
/** Texte dans la langue de l'appareil, avec ses {valeurs}. Le français sert de clé. */
export const t = (text, values = {}) => fill(texts[text] ?? text, values);
const plurals = new Intl.PluralRules(language);
/** Choisit la forme d'après un nombre, écrit {n}, un singulier et un pluriel. */
export function tn(count, one, other, values = {}) {
  const forms = texts[one] ?? [one, other];
  return fill(forms[plurals.select(count) === "one" ? 0 : 1], { n: number(count), ...values });
}
export const number = (value) => value.toLocaleString(locale);

const seconds = new Intl.NumberFormat(locale, { minimumFractionDigits: 2, maximumFractionDigits: 2 });
/** Durée lisible à partir de millisecondes. */
export const duration = (ms) => (ms < 1000 ? `${ms} ms` : `${seconds.format(ms / 1000)} s`);

const two = (value) => String(value).padStart(2, "0");
/** Heure compacte : 13:27:14. */
export function clock(ms) {
  const time = new Date(ms);
  return `${two(time.getHours())}:${two(time.getMinutes())}:${two(time.getSeconds())}`;
}
const day = new Intl.DateTimeFormat(locale, { dateStyle: "long" });
const briefly = new Intl.DateTimeFormat(locale, { day: "numeric", month: "short" });
/** Jour en peu de place, comme « 29 déc. ». */
export const brief = (ms) => briefly.format(ms);
export const date = (ms) => day.format(ms);

/** Jour et heure d'un moment passé. */
export const when = (ms) => moment.format(ms);
const moment = new Intl.DateTimeFormat(locale, { dateStyle: "long", timeStyle: "short" });

/** Ce qu'attend un champ, dit au navigateur : il donne le bon clavier, le calendrier ou l'horloge. */
export const typed = (kind, { decimal, negative } = {}) => ({
  url: { inputmode: "url", autocapitalize: "off" },
  email: { type: "email", autocapitalize: "off" },
  number: { type: "number", step: decimal ? "any" : "1", ...(negative ? {} : { min: "0", inputmode: decimal ? "decimal" : "numeric" }) },
  time: { type: "time" },
  date: { type: "date" },
})[kind] ?? {};

/** Champ d'adresse, avec de quoi la choisir parmi les appareils du réseau qui s'annoncent. */
export function finder(input, find) {
  if (!find) return input;
  const list = h("div", { class: "rows found", "aria-live": "polite" });
  const note = (text) => h("div", { class: "line" }, h("div", { class: "about" }, text));
  const where = h("wa-input", { size: "s", label: t("Adresse IP de l’appareil"), hint: t("S’il est sur un autre réseau de la maison"), placeholder: "192.168.1.20", inputmode: "decimal", autocomplete: "off" });
  const pick = ({ name, address }) => line(name, address, h("wa-button", { size: "s", appearance: "outlined", "aria-label": `${t("Choisir")} : ${name}, ${address}`, onclick: () => {
    input.value = address;
    list.replaceChildren();
    input.dispatchEvent(new Event("input"));
    input.dispatchEvent(new Event("change"));
  } }, t("Choisir")));
  /** Cherche ceux qui s'annoncent, ou demande au seul appareil de l'adresse `at`. */
  async function search(button, at) {
    button.loading = true;
    const direct = h("div", { class: "line under" }, where, ask);
    list.replaceChildren(note(t("Recherche en cours…")));
    try {
      const found = await api("POST", "/api/find", at === undefined ? { find } : { find, at });
      list.replaceChildren(...(found.length ? [note(t("N’importe quel appareil peut prendre un nom : vérifie que l’adresse est la bonne.")), ...found.map(pick)]
        : [note(at === undefined ? t("Aucun appareil ne s’annonce. S’il est sur un autre réseau de la maison, écris son adresse IP.")
          : t("Rien ne répond à {ip}. Vérifie l’adresse, que l’appareil est allumé, et que ton routeur laisse passer d’un réseau à l’autre.", { ip: at }))]), direct);
    } catch (error) { list.replaceChildren(note(error.message), direct); }
    button.loading = false;
  }
  const ask = h("wa-button", { size: "s", appearance: "outlined", onclick: () => search(ask, (where.value ?? "").trim()) }, t("Demander"));
  where.addEventListener("keydown", (event) => {
    if (event.key !== "Enter") return;
    // Sans envoyer le formulaire qui l'entoure.
    event.preventDefault();
    ask.click();
  });
  const button = h("wa-button", { size: "s", appearance: "outlined", onclick: () => search(button) }, start("magnifying-glass"), t("Rechercher sur le réseau"));
  return h("div", { class: "rows" }, input, h("div", { class: "line under" }, button), list);
}

/** Met la page de base, écrite en français, dans la langue de l'appareil. */
export function translate(root) {
  document.documentElement.lang = language;
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const node = walker.currentNode, text = node.data.trim();
    if (text) node.data = node.data.replace(text, () => t(text));
  }
  for (const name of ["label", "hint", "aria-label", "placeholder"]) {
    for (const element of root.querySelectorAll(`[${name}]`)) element.setAttribute(name, t(element.getAttribute(name)));
  }
}

/** Appelle l'appareil. Une session expirée ramène à l'écran d'entrée. */
/** Demande son secret à qui est connecté : une page laissée ouverte ne suffit pas. `null` : il renonce. */
export function confirmed(label) {
  return new Promise((resolve) => {
    let given = null;
    const key = h("wa-input", { label, hint: t("Pour vérifier que c’est bien toi."), type: "password", "password-toggle": "", autocomplete: "current-password", required: true });
    const send = (event) => { event.preventDefault(); given = (key.value ?? "").trim(); if (given) box.close(); };
    const box = h("dialog", { class: "confirm", "aria-label": label, onclose: () => { box.remove(); resolve(given || null); } },
      h("form", { onsubmit: send }, key, h("div", { class: "confirm-actions" },
        h("wa-button", { appearance: "outlined", onclick: () => { given = null; box.close(); } }, t("Annuler")),
        h("wa-button", { variant: "brand", type: "submit" }, t("Continuer")))));
    document.body.append(box);
    box.showModal();
    key.updateComplete?.then(() => key.focus());
  });
}

export async function api(method, path, body) {
  const raw = body instanceof Blob;
  let response;
  try {
    response = await fetch(path, {
      method,
      headers: body && !raw ? { "Content-Type": "application/json" } : {},
      body: raw ? body : body && JSON.stringify(body),
    });
  } catch {
    waitForReturn();
    throw Object.assign(new Error(LOST), { status: 0 });
  }
  const reply = await response.json().catch(() => ({}));
  if (response.status === 401) dispatchEvent(new Event("albertos-login"));
  if (!response.ok) throw Object.assign(new Error(reply.error || t("Erreur {status} de l’appareil.", { status: response.status })), { status: response.status });
  return reply;
}

// Dessins gardés dans la page : un message d'arrêt s'affiche quand plus rien ne se charge.
const kept = {};
fetch("/icons.svg").then((reply) => reply.text()).then((text) => {
  const sheet = new DOMParser().parseFromString(text, "image/svg+xml");
  for (const name of ["xmark", "circle-exclamation", "circle-check"]) kept[name] = sheet.getElementById(name);
}).catch(() => {});

/** Icône qui ne demande rien au réseau ; à défaut, l'icône ordinaire. */
function keptIcon(name, props = {}) {
  const symbol = kept[name];
  if (!symbol) return icon(name, props);
  const { label, ...rest } = props;
  const drawing = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  drawing.setAttribute("viewBox", symbol.getAttribute("viewBox"));
  drawing.setAttribute("aria-hidden", "true");
  drawing.append(...[...symbol.childNodes].map((node) => document.importNode(node, true)));
  return h("span", { class: "glyph", ...rest, ...(label ? { role: "img", "aria-label": label } : {}) }, drawing);
}

const LOST = t("AlbertOS ne répond pas : il est arrêté, ou hors du réseau. La page se reconnectera toute seule.");
let waiting = false;
/** Guette le retour d'AlbertOS après un arrêt, puis prévient la page. */
async function waitForReturn() {
  if (waiting) return;
  waiting = true;
  for (;;) {
    await new Promise((resolve) => setTimeout(resolve, 2000));
    if (document.hidden) continue;
    if (await fetch("/", { cache: "no-store" }).then((reply) => reply.ok, () => false)) break;
  }
  waiting = false;
  $status.replaceChildren();
  dispatchEvent(new Event("albertos-back"));
}

let hideTimer;
/** Annonce un résultat. Une erreur reste affichée jusqu'à ce qu'on la ferme. */
export function say(message, bad = false) {
  clearTimeout(hideTimer);
  const close = h("wa-button", { size: "s", appearance: "plain", onclick: () => $status.replaceChildren() }, keptIcon("xmark", { label: t("Fermer le message") }));
  $status.replaceChildren(h("wa-callout", { variant: bad ? "danger" : "success", appearance: "filled-outlined" },
    keptIcon(bad ? "circle-exclamation" : "circle-check", { slot: "icon" }),
    h("div", { class: "toast-line" }, h("span", {}, message), close)));
  if (!bad) hideTimer = setTimeout(() => $status.replaceChildren(), 6000);
}
const $status = document.querySelector("#status");

/** Texte sans accent ni majuscule, comme l'appareil le compare. */
export const fold = (text) => text.toLowerCase().normalize("NFD").replace(/\p{M}/gu, "").replaceAll("’", "'").replaceAll("œ", "oe").replaceAll("æ", "ae");

/** Bornes d'un jour choisi dans un champ de date, en millisecondes ; vides sans jour. */
export function bounds(day) {
  if (!day) return {};
  const [year, month, date] = day.split("-").map(Number);
  return { since: new Date(year, month - 1, date).getTime(), until: new Date(year, month - 1, date + 1).getTime() };
}

/** Met en forme les lignes qui sont du JSON, en gardant les flèches du journal. */
export function pretty(text) {
  return text.split("\n").map((line) => {
    const [, arrow, body] = line.match(/^([→←] )?(.*)$/s);
    try {
      const value = JSON.parse(body);
      return typeof value === "object" && value ? (arrow ?? "") + JSON.stringify(value, null, 2) : line;
    } catch { return line; }
  }).join("\n");
}

/** Section dépliable dont le contenu n'est construit qu'à l'ouverture. */
export function lazy(summary, build, props = {}) {
  const box = h("wa-details", { appearance: "plain", ...props }, h("span", { slot: "summary" }, summary));
  box.addEventListener("wa-show", (event) => {
    if (event.target === box && box.children.length === 1) box.append(build());
  });
  // Une section ouverte d'emblée n'annonce pas son ouverture.
  if (props.open) box.append(build());
  return box;
}

/** Fait télécharger un texte. */
export function save(name, text, type) {
  const link = h("a", { href: URL.createObjectURL(new Blob([text], { type })), download: name });
  link.click();
  URL.revokeObjectURL(link.href);
}

/** Dessin d'une icône du menu, le même que sur l'écran de l'appareil. */
export function drawing(icon) {
  const image = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  image.setAttribute("viewBox", "0 0 24 24");
  image.setAttribute("aria-hidden", "true");
  image.setAttribute("class", "drawing");
  for (const kind of ["stroke", "fill"]) {
    if (!icon?.[kind]) continue;
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", icon[kind]);
    path.setAttribute("class", kind);
    image.append(path);
  }
  return image;
}

/** Une ligne : ce qu'elle règle à gauche, avec une explication, et de quoi agir à droite. */
export const line = (label, hint, ...end) => h("div", { class: "line" },
  h("div", { class: "line-text" }, h("div", { class: "line-label" }, label), hint && h("div", { class: "about" }, hint)),
  end.flat().filter(Boolean).length > 0 && h("div", { class: "line-end" }, ...end));

/** Des lignes qui se redessinent ensemble, à l'intérieur d'un groupe. */
export const rows = (...children) => h("div", { class: "rows" }, ...children);

/** Un groupe : son nom, une explication, puis ses lignes sur une même surface. */
export const group = (title, about, ...children) => h("section", { class: "group" },
  h("div", { class: "group-title" }, h("h2", {}, title), about && h("p", { class: "about" }, about)),
  h("div", { class: "sheet" }, ...children));

/** Groupes peu utiles au quotidien, repliés sous « Avancé ». */
export const advanced = (...groups) => h("details", { class: "advanced" },
  h("summary", {}, h("span", {}, t("Avancé")), h("span", { class: "about" }, groups.map((box) => box.querySelector("h2").textContent).join(", "))),
  h("div", { class: "groups" }, ...groups));

/** Une page vide : ce qu'elle montrera, et comment la remplir. */
export const empty = (name, title, about, ...actions) => h("div", { class: "empty" }, icon(name), h("h2", { class: "wa-heading-m" }, title), h("p", {}, about), ...actions);

/** Remplace ce que montre `box` en ne touchant qu'à ce qui a changé : ce qui bouge sans cesse
    ne clignote pas, et un texte choisi le reste. Pour de l'affichage seulement : un bouton
    garderait l'action qu'il avait. */
export function renew(box, ...next) {
  const now = [...box.childNodes];
  if (now.length !== next.length || now.some((node, index) => node.nodeName !== next[index].nodeName)) { box.replaceChildren(...next); return; }
  now.forEach((node, index) => {
    const fresh = next[index];
    if (node.isEqualNode(fresh)) return;
    if (node.nodeType === Node.TEXT_NODE) { node.data = fresh.data; return; }
    for (const { name, value } of fresh.attributes) if (node.getAttribute(name) !== value) node.setAttribute(name, value);
    renew(node, ...fresh.childNodes);
  });
}

/** Répète `work` tant que la page est ouverte et visible ; rend de quoi arrêter. */
export function every(ms, work) {
  let stopped = false, busy = false;
  const run = async () => {
    if (stopped || busy || document.hidden) return;
    busy = true;
    try { await work(); } finally { busy = false; }
  };
  const timer = setInterval(run, ms);
  document.addEventListener("visibilitychange", run);
  run();
  return () => { stopped = true; clearInterval(timer); document.removeEventListener("visibilitychange", run); };
}
