// Échanges bruts des modules, tous mélangés dans l'ordre où ils arrivent.
import { api, clock, duration, every, h, heading, icon, lazy, plural, pretty, save, say, start } from "/ui.js";

const KINDS = {
  tool: "Outil", http: "HTTP", socket: "WebSocket", action: "Bouton", tile: "Tuile",
  log: "Message", lifecycle: "Démarrage et panne", model: "Modèle",
};
// Au-delà, la page ralentit ; l'appareil garde lui-même 300 échanges par source.
const MAX = 2000;

export function journal(root, _argument, query) {
  let entries = [], last = 0, paused = false, broken = false;
  const items = h("ol", { class: "entries" });
  const counter = h("p", { class: "about", role: "status" });
  const none = h("div", { class: "empty", hidden: true });
  const wanted = query.get("source") ?? "";

  const source = h("wa-select", { label: "Source", value: wanted, size: "s", onchange: filter }, h("wa-option", { value: "" }, "Toutes"), wanted && h("wa-option", { value: wanted }, wanted));
  const kind = h("wa-select", { label: "Type", value: "", size: "s", onchange: filter }, h("wa-option", { value: "" }, "Tous"), Object.entries(KINDS).map(([value, text]) => h("wa-option", { value }, text)));
  const text = h("wa-input", { label: "Contient", type: "search", size: "s", "with-clear": "", oninput: filter, "onwa-clear": filter });
  const failed = h("wa-switch", { onchange: filter }, "Échecs seulement");

  const matches = (entry) => {
    const words = (text.value ?? "").trim().toLowerCase();
    return (!source.value || entry.source === source.value) && (!kind.value || entry.kind === kind.value)
      && (!failed.checked || entry.failed) && (!words || `${entry.summary}\n${entry.detail}`.toLowerCase().includes(words));
  };

  function draw(entry) {
    const line = [
      h("time", { class: "when" }, clock(entry.time)),
      h("span", { class: "from" }, entry.source), h("span", { class: "kind" }, KINDS[entry.kind] ?? entry.kind),
      h("span", { class: "what" }, entry.failed && icon("circle-exclamation", { label: "Échec" }), entry.summary),
      h("span", { class: "long" }, entry.duration === null ? "" : duration(entry.duration)),
    ];
    const row = h("span", { class: "row" }, line);
    const item = h("li", { hidden: !matches(entry), class: entry.failed ? "failed" : "" });
    item.append(entry.detail ? lazy(row, () => h("pre", { class: "text raw", tabindex: "0" }, pretty(entry.detail))) : h("div", { class: "plain" }, row));
    return item;
  }

  function count() {
    const shown = entries.filter(matches).length;
    counter.textContent = `${plural(shown, "échange affiché", "échanges affichés")} sur ${entries.length.toLocaleString("fr-CA")}${paused ? ", en pause" : ""}`;
    none.hidden = shown > 0;
    none.replaceChildren(icon("list-ul"), h("h2", { class: "wa-heading-m" }, entries.length ? "Aucun échange ne correspond" : "Aucun échange"),
      entries.length ? h("wa-button", { size: "s", onclick: reset }, "Retirer les filtres") : h("p", {}, "Les échanges apparaîtront dès qu’un module démarrera ou recevra une demande."));
  }

  function filter() {
    [...items.children].forEach((item, index) => { item.hidden = !matches(entries[entries.length - 1 - index]); });
    count();
  }

  function reset() {
    source.value = ""; kind.value = ""; text.value = ""; failed.checked = false;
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
      if (![...source.querySelectorAll("wa-option")].some((option) => option.value === entry.source)) source.append(h("wa-option", { value: entry.source }, entry.source));
    }
    while (entries.length > MAX) { entries.shift(); items.lastElementChild.remove(); }
    if (fresh.length || !counter.textContent) count();
  }

  const pause = h("wa-button", { appearance: "outlined", size: "s", onclick: () => {
    paused = !paused;
    pause.replaceChildren(start(paused ? "play" : "pause"), paused ? "Reprendre" : "Mettre en pause");
    count();
  } }, start("pause"), "Mettre en pause");
  const download = h("wa-button", { appearance: "outlined", size: "s", onclick: () => {
    save("albertos-journal.jsonl", entries.filter(matches).map((entry) => JSON.stringify(entry)).join("\n"), "application/x-ndjson");
  } }, start("download"), "Télécharger");

  root.append(
    heading("Journal des modules", "Tout ce que les modules envoient et reçoivent depuis le démarrage. Leurs jetons sont masqués, mais l’état de ta maison peut y paraître : relis avant de partager.", pause, download),
    h("div", { class: "filters" }, source, kind, text, failed), counter, none, items);
  count();
  return every(1500, refresh);
}
