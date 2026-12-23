"use strict";
const $ = (selector) => document.querySelector(selector);
const kinds = Object.fromEntries([...$("#kind").options].filter((o) => o.value).map((o) => [o.value, o.text]));
// Au-delà, la page ralentit ; l'appareil garde lui-même 300 entrées par source.
const MAX = 2000;
let entries = [], last = 0, paused = false, busy = false;

function say(message, bad = false) {
  $("#status").textContent = message;
  $("#status").classList.toggle("error", bad);
}

function matches(entry) {
  const text = $("#text").value.trim().toLowerCase();
  return (!$("#source").value || entry.source === $("#source").value)
    && (!$("#kind").value || entry.kind === $("#kind").value)
    && (!$("#failed").checked || entry.failed)
    && (!text || `${entry.summary}\n${entry.detail}`.toLowerCase().includes(text));
}

// `textContent` seulement : le contenu vient de modules et de serveurs tiers.
function part(tag, className, text) {
  const element = document.createElement(tag);
  element.className = className;
  element.textContent = text;
  return element;
}

function clock(time) {
  const two = (value) => String(value).padStart(2, "0");
  return `${two(time.getHours())}:${two(time.getMinutes())}:${two(time.getSeconds())},${String(time.getMilliseconds()).padStart(3, "0")}`;
}

function pretty(detail) {
  return detail.split("\n").map((line) => {
    const [, arrow, body] = line.match(/^([→←] )?(.*)$/s);
    try {
      const value = JSON.parse(body);
      return typeof value === "object" && value ? (arrow ?? "") + JSON.stringify(value, null, 2) : line;
    } catch { return line; }
  }).join("\n");
}

function draw(entry) {
  const item = document.createElement("li");
  item.hidden = !matches(entry);
  item.classList.toggle("failed", entry.failed);
  const box = document.createElement(entry.detail ? "details" : "div");
  const line = document.createElement(entry.detail ? "summary" : "div");
  line.className = "line";
  const time = new Date(entry.time);
  line.append(
    part("time", "when", clock(time)),
    part("span", "what", `${entry.source} · ${kinds[entry.kind] ?? entry.kind}`),
    part("span", "text", (entry.failed ? "Échec : " : "") + entry.summary),
    part("span", "long", entry.duration === null ? "" : `${entry.duration} ms`));
  box.append(line);
  if (entry.detail) {
    // Mis en forme à l'ouverture seulement : les réponses peuvent être longues.
    box.addEventListener("toggle", () => {
      if (box.open && box.children.length === 1) box.append(part("pre", "", pretty(entry.detail)));
    });
  }
  item.append(box);
  return item;
}

function filter() {
  [...$("#entries").children].forEach((item, index) => { item.hidden = !matches(entries[entries.length - 1 - index]); });
  count();
}

function count() {
  const shown = entries.filter(matches).length;
  say(entries.length ? `${shown} échange${shown > 1 ? "s" : ""} affiché${shown > 1 ? "s" : ""} sur ${entries.length}${paused ? ", en pause" : ""}` : "Aucun échange pour l'instant.");
}

async function poll() {
  if (busy || paused || document.hidden) return;
  busy = true;
  try {
    const response = await fetch(`/api/journal?after=${last}`);
    if (response.status === 401) { location.href = "/"; return; }
    if (!response.ok) throw new Error(`Erreur ${response.status}`);
    const fresh = await response.json();
    for (const entry of fresh) {
      last = entry.id;
      entries.push(entry);
      $("#entries").prepend(draw(entry));
      if (![...$("#source").options].some((option) => option.value === entry.source)) $("#source").add(new Option(entry.source, entry.source));
    }
    while (entries.length > MAX) { entries.shift(); $("#entries").lastElementChild.remove(); }
    // Ne réannonce pas le compte quand rien n'a changé.
    if (fresh.length || !$("#status").textContent || $("#status").classList.contains("error")) count();
  } catch (error) {
    // Un redémarrage remet la numérotation à zéro : tout relire au retour.
    last = 0; entries = []; $("#entries").replaceChildren();
    say(`L'appareil ne répond pas (${error.message}). Nouvel essai…`, true);
  } finally { busy = false; }
}

for (const id of ["source", "kind", "failed"]) $(`#${id}`).addEventListener("change", filter);
$("#text").addEventListener("input", filter);
$("#pause").addEventListener("click", () => {
  paused = !paused;
  $("#pause").textContent = paused ? "Reprendre" : "Mettre en pause";
  count();
  poll();
});
$("#save").addEventListener("click", () => {
  const lines = entries.filter(matches).map((entry) => JSON.stringify(entry)).join("\n");
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([lines], { type: "application/x-ndjson" }));
  link.download = `albertos-journal-${new Date().toISOString().slice(0, 19).replace(/:/g, "-")}.jsonl`;
  link.click();
  URL.revokeObjectURL(link.href);
  say("Journal téléchargé, une ligne JSON par échange.");
});
$("#clear").addEventListener("click", async () => {
  const response = await fetch("/api/journal", { method: "DELETE" });
  if (!response.ok) { say("Le journal n'a pas pu être effacé.", true); return; }
  entries = [];
  $("#entries").replaceChildren();
  count();
});
document.addEventListener("visibilitychange", poll);
setInterval(poll, 1500);
poll();
