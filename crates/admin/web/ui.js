// Outils communs aux pages. Tout texte passe par le DOM, jamais par du HTML : le
// contenu vient aussi de modules et de serveurs tiers.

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

const plurals = new Intl.PluralRules("fr");
/** Choisit la forme d'un nom : plural(2, "échange", "échanges"). */
export const plural = (count, one, other) => `${count.toLocaleString("fr-CA")} ${plurals.select(count) === "one" ? one : other}`;

const seconds = new Intl.NumberFormat("fr-CA", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
/** Durée lisible à partir de millisecondes. */
export const duration = (ms) => (ms < 1000 ? `${ms} ms` : `${seconds.format(ms / 1000)} s`);

const two = (value) => String(value).padStart(2, "0");
/** Heure compacte : 13:27:14. */
export function clock(ms) {
  const time = new Date(ms);
  return `${two(time.getHours())}:${two(time.getMinutes())}:${two(time.getSeconds())}`;
}
const day = new Intl.DateTimeFormat("fr-CA", { dateStyle: "long" });
export const date = (ms) => day.format(ms);

/** Appelle l'appareil. Une session expirée ramène à l'écran d'entrée. */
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
    throw new Error("L’appareil ne répond pas. Vérifie qu’il est allumé et sur le même réseau.");
  }
  const reply = await response.json().catch(() => ({}));
  if (response.status === 401) dispatchEvent(new Event("albertos-login"));
  if (!response.ok) throw Object.assign(new Error(reply.error || `Erreur ${response.status} de l’appareil.`), { status: response.status });
  return reply;
}

let hideTimer;
/** Annonce un résultat. Une erreur reste affichée jusqu'à ce qu'on la ferme. */
export function say(message, bad = false) {
  clearTimeout(hideTimer);
  const close = h("wa-button", { size: "s", appearance: "plain", onclick: () => $status.replaceChildren() }, icon("xmark", { label: "Fermer le message" }));
  $status.replaceChildren(h("wa-callout", { variant: bad ? "danger" : "success", appearance: "filled-outlined" },
    icon(bad ? "circle-exclamation" : "circle-check", { slot: "icon" }),
    h("div", { class: "wa-split wa-gap-s" }, h("span", {}, message), close)));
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
  return box;
}

/** Fait télécharger un texte. */
export function save(name, text, type) {
  const link = h("a", { href: URL.createObjectURL(new Blob([text], { type })), download: name });
  link.click();
  URL.revokeObjectURL(link.href);
}

/** Titre de page, avec ses actions. */
export const heading = (title, about, ...actions) => h("header", { class: "wa-stack wa-gap-xs" },
  h("div", { class: "wa-split" }, h("h1", { class: "wa-heading-xl" }, title), h("div", { class: "wa-cluster wa-gap-s" }, ...actions)),
  about && h("p", { class: "about" }, about));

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
