// Échanges bruts des modules, tous mélangés dans l'ordre où ils arrivent.
import { api, bounds, brief, clock, duration, every, fold, h, icon, lazy, number, pretty, save, say, start, t, tn } from "/ui.js";
import { sourceOf } from "/settings.js";

const KINDS = {
  tool: t("Outil"), http: "HTTP", socket: "WebSocket", action: t("Bouton"), tile: t("Tuile"),
  log: t("Message"), lifecycle: t("Démarrage et panne"), model: t("Modèle"), notice: t("Notification"), database: t("Base de données"),
};
// Au-delà, la page ralentit.
const MAX = 5000;
// Échanges lus d'un coup dans la base de l'appareil.
const BATCH = 200;

export function journal(root, { query, actions }) {
  // `cursor` : plus ancien numéro rendu par la recherche en cours.
  let entries = [], last = 0, cursor = 0, paused = false, broken = false;
  const items = h("ol", { class: "entries" });
  const counter = h("p", { class: "about", role: "status" });
  const none = h("div", { class: "empty", hidden: true });
  const wanted = query.get("source") ?? "";

  const source = h("wa-select", { label: t("Source"), value: wanted, size: "s", onchange: filter }, h("wa-option", { value: "" }, t("Toutes")), wanted && h("wa-option", { value: wanted }, sourceOf(wanted)));
  const kind = h("wa-select", { label: t("Type"), value: "", size: "s", onchange: filter }, h("wa-option", { value: "" }, t("Tous")), Object.entries(KINDS).map(([value, text]) => h("wa-option", { value }, text)));
  const text = h("wa-input", { label: t("Contient"), type: "search", size: "s", "with-clear": "", oninput: filter, "onwa-clear": filter });
  const day = h("wa-input", { label: t("Jour"), type: "date", size: "s", "with-clear": "", onchange: filter, "onwa-clear": filter });
  const failed = h("wa-switch", { onchange: filter }, t("Échecs seulement"));

  const matches = (entry) => {
    const { since = 0, until = Infinity } = bounds(day.value);
    if (entry.time < since || entry.time >= until) return false;
    const words = fold(text.value ?? "").split(/\s+/).filter(Boolean);
    const content = words.length ? fold(`${entry.source} ${sourceOf(entry.source)} ${entry.summary} ${entry.detail}`) : "";
    return (!source.value || entry.source === source.value) && (!kind.value || entry.kind === kind.value)
      && (!failed.checked || entry.failed) && words.every((word) => content.includes(word));
  };

  function draw(entry) {
    // Un avertissement du programme n'est pas une panne : il se dit autrement.
    const warned = entry.failed && entry.detail?.startsWith("WARN ");
    const line = [
      h("time", { class: "when" }, `${new Date(entry.time).toDateString() === new Date().toDateString() ? "" : `${brief(entry.time)} `}${clock(entry.time)}`),
      h("span", { class: "from" }, sourceOf(entry.source)), h("span", { class: "kind" }, KINDS[entry.kind] ?? entry.kind),
      h("span", { class: "what" }, warned ? icon("triangle-exclamation", { label: t("Avertissement") }) : entry.failed && icon("circle-exclamation", { label: t("Échec") }), entry.summary),
      h("span", { class: "long" }, entry.duration === null ? "" : duration(entry.duration)),
    ];
    const row = h("span", { class: "row" }, line);
    const item = h("li", { hidden: !matches(entry), class: warned ? "warned" : entry.failed ? "failed" : "" });
    item.append(entry.detail ? lazy(row, () => h("pre", { class: "text raw", tabindex: "0" }, pretty(entry.detail))) : h("div", { class: "plain" }, row));
    return item;
  }

  function count() {
    const shown = entries.filter(matches).length;
    counter.textContent = tn(shown, "{n} échange affiché sur {total}", "{n} échanges affichés sur {total}", { total: number(entries.length) }) + (paused ? t(", en pause") : "");
    none.hidden = shown > 0;
    items.parentElement?.toggleAttribute("hidden", shown === 0);
    none.replaceChildren(icon("list-ul"), h("h2", { class: "wa-heading-m" }, entries.length ? t("Aucun échange ne correspond") : t("Aucun échange")),
      entries.length ? h("wa-button", { size: "s", onclick: reset }, t("Retirer les filtres")) : h("p", {}, t("Les échanges apparaîtront dès qu’une application démarrera ou recevra une demande.")));
  }

  /** Lit dans la base ce qui précède et répond aux filtres. */
  async function dig() {
    older.loading = true;
    const wish = { text: (text.value ?? "").trim(), source: source.value, kind: kind.value, failed: failed.checked, ...bounds(day.value), before: cursor, limit: BATCH };
    try {
      const found = await api("GET", `/api/journal/search?${new URLSearchParams(wish)}`);
      const known = new Set(entries.map((entry) => entry.id));
      entries = [...entries, ...found.filter((entry) => !known.has(entry.id))].sort((a, b) => a.id - b.id);
      items.replaceChildren(...entries.map(draw).reverse());
      cursor = found.at(-1)?.id ?? cursor;
      older.hidden = found.length < BATCH;
      if (!found.length) say(t("Rien de plus ancien ne correspond."));
      count();
    } catch (error) { say(error.message, true); } finally { older.loading = false; }
  }
  const older = h("wa-button", { appearance: "outlined", size: "s", onclick: dig }, start("arrow-down"), t("Chercher plus loin"));

  function filter() {
    cursor = 0;
    older.hidden = false;
    [...items.children].forEach((item, index) => { item.hidden = !matches(entries[entries.length - 1 - index]); });
    count();
  }

  function reset() {
    source.value = ""; kind.value = ""; text.value = ""; day.value = ""; failed.checked = false;
    filter();
  }

  async function refresh() {
    if (paused) return;
    let fresh;
    try { fresh = await api("GET", `/api/journal?after=${last}`); } catch (error) {
      if (error.status !== 401 && !broken) { broken = true; say(error.message, true); }
      return;
    }
    if (broken) {
      // Un redémarrage remet la numérotation à zéro : tout relire.
      broken = false; last = 0; entries = []; items.replaceChildren();
      return;
    }
    for (const entry of fresh) {
      last = entry.id;
      entries.push(entry);
      items.prepend(draw(entry));
      if (![...source.querySelectorAll("wa-option")].some((option) => option.value === entry.source)) source.append(h("wa-option", { value: entry.source }, sourceOf(entry.source)));
    }
    while (entries.length > MAX) { entries.shift(); items.lastElementChild.remove(); }
    if (fresh.length || !counter.textContent) count();
  }

  const pause = h("wa-button", { appearance: "outlined", size: "s", onclick: () => {
    paused = !paused;
    pause.replaceChildren(start(paused ? "play" : "pause"), paused ? t("Reprendre") : t("Mettre en pause"));
    count();
  } }, start("pause"), t("Mettre en pause"));
  const download = h("wa-button", { appearance: "outlined", size: "s", onclick: () => {
    save("albertos-journal.jsonl", entries.filter(matches).map((entry) => JSON.stringify(entry)).join("\n"), "application/x-ndjson");
  } }, start("download"), t("Télécharger"));

  actions.append(pause, download);
  root.append(
    h("p", { class: "about" }, t("Tout ce que les applications envoient et reçoivent, et les messages d’AlbertOS. L’appareil garde les 20 000 derniers échanges, même après un redémarrage. Les jetons sont masqués, mais l’état de ta maison peut y paraître : relis avant de partager.")),
    h("div", { class: "filters" }, source, kind, text, day, failed), counter, none, h("div", { class: "sheet entries-sheet" }, items), h("div", { class: "wa-cluster" }, older));
  count();
  return every(1500, refresh);
}
