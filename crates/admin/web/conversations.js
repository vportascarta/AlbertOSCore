// Suit une demande de bout en bout : ce qui a été entendu, ce que le modèle a reçu
// et demandé, ce que les outils ont rendu, et le temps passé à chaque étape.
import { isAdmin } from "/settings.js";
import { api, bounds, clock, date, duration, every, h, icon, lazy, number, pretty, save, say, start, t, tn } from "/ui.js";

const STATUS = {
  running: ["brand", t("En cours"), "spinner"],
  done: ["success", t("Terminée"), "check"],
  failed: ["danger", t("Échec"), "xmark"],
  interrupted: ["warning", t("Interrompue"), "ban"],
};
const ORIGIN = { button: ["hand-pointer", t("Bouton")], wake: ["ear-listen", t("Mot de réveil")], text: ["keyboard", t("Demande écrite")], task: ["rotate-right", t("Tâche programmée")], notice: ["puzzle-piece", t("Notification analysée")] };
const STEP = {
  listen: ["microphone", t("Écoute")],
  transcribe: ["ear-listen", t("Transcription")],
  model: ["brain", t("Modèle")],
  tool: ["wrench", t("Outil")],
  speak: ["volume-high", t("Synthèse et lecture")],
};

const badge = (status) => h("wa-badge", { variant: STATUS[status][0], appearance: "filled" }, STATUS[status][1]);
/** Ce qui remplace une demande absente. */
const silence = (conversation) => ({ running: t("Écoute en cours…"), done: t("Aucune parole entendue"), failed: t("Demande non comprise"), interrupted: t("Écoute interrompue") })[conversation.status];
const excerpt = (conversation) => conversation.request || silence(conversation);

function listItem(conversation, selected) {
  const [glyph, origin] = ORIGIN[conversation.origin];
  return h("li", {}, h("a", { href: `#/conversations/${conversation.id}`, class: "talk", "aria-current": selected ? "true" : undefined },
    h("span", { class: "talk-text" }, excerpt(conversation)),
    h("span", { class: "talk-meta" }, icon(glyph, { label: origin }), h("time", {}, clock(conversation.time)),
      conversation.duration !== null && h("span", {}, duration(conversation.duration)),
      conversation.status !== "done" && badge(conversation.status))));
}

function bubbles(conversation) {
  return h("div", { class: "bubbles" },
    conversation.request && h("div", { class: "bubble mine" }, h("span", { class: "wa-visually-hidden" }, t("Demande : ")), conversation.request),
    conversation.reply && h("div", { class: "bubble theirs" }, h("span", { class: "wa-visually-hidden" }, t("Réponse : ")), conversation.reply),
    !conversation.request && h("p", { class: "about" }, silence(conversation)),
    conversation.sound && conversation.status !== "running" && h("audio", { controls: true, preload: "none", src: `/api/conversations/${conversation.id}/sound`, "aria-label": t("Réponse parlée") }),
    conversation.error && h("wa-callout", { variant: "danger", appearance: "outlined", size: "s" }, icon("circle-exclamation", { slot: "icon" }), conversation.error));
}

/** Tokens de ces étapes ; rien si le service n'en a compté aucun. */
function tokens(steps) {
  const counted = steps.map(({ usage }) => usage).filter(Boolean);
  if (!counted.length) return null;
  const sum = (key) => number(counted.reduce((total, usage) => total + usage[key], 0));
  return t("{input} tokens envoyés, {output} reçus", { input: sum("input"), output: sum("output") });
}

/** Titres des étapes, numérotés quand le modèle est appelé plusieurs fois. */
function titles(steps) {
  const turns = steps.filter((step) => step.kind === "model").length;
  let turn = 0;
  return steps.map((step) => {
    if (step.kind === "model" && turns > 1) return t("Modèle, tour {turn}", { turn: ++turn });
    // Le premier détail nomme l'outil ; son titre dépend de la langue.
    if (step.kind === "tool") return step.details[0]?.[1] ?? t("Outil");
    return STEP[step.kind][1];
  });
}

/** Chronologie : la position et la largeur d'une barre montrent où part le temps. */
function timeline(conversation, names, cards) {
  const end = (step) => step.start + (step.duration ?? 0);
  const total = Math.max(1, conversation.duration ?? 0, ...conversation.steps.map(end));
  return h("ol", { class: "timeline" }, conversation.steps.map((step, index) => {
    const bar = h("span", { class: `bar ${step.kind} ${step.status}` });
    bar.style.setProperty("--from", `${(step.start / total) * 100}%`);
    bar.style.setProperty("--size", `${((step.duration ?? total - step.start) / total) * 100}%`);
    return h("li", {}, h("button", {
      type: "button", class: "lane",
      onclick: () => { cards[index].scrollIntoView({ block: "start", behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" }); cards[index].focus({ preventScroll: true }); },
    }, h("span", { class: "lane-name" }, names[index]), h("span", { class: "track", "aria-hidden": "true" }, bar),
      h("span", { class: "lane-time" }, step.duration === null ? "…" : duration(step.duration))));
  }));
}

function levels(values) {
  const bars = h("div", { class: "levels", "aria-hidden": "true" }, values.map((value) => {
    const bar = h("span", {});
    bar.style.setProperty("--level", `${Math.max(2, value)}%`);
    return bar;
  }));
  return h("div", { class: "wa-stack wa-gap-2xs" }, bars,
    h("p", { class: "about" }, t("Volume du micro, {level} % au plus fort.", { level: Math.max(...values) })));
}

const block = (label, text) => text && h("div", { class: "wa-stack wa-gap-2xs" }, h("h3", { class: "label" }, label), h("pre", { class: "text" }, pretty(text)));

const LABELS = {
  listen: [null, t("Fin de l’écoute")],
  transcribe: [null, t("Texte compris")],
  model: [t("Dernier message reçu"), t("Réponse du modèle")],
  tool: [t("Arguments"), t("Résultat rendu au modèle")],
  speak: [t("Texte lu"), t("Résultat")],
};
const RAW = { messages: t("Messages envoyés au modèle"), tools: t("Outils offerts au modèle"), widgets: t("Cartes affichées à l’écran") };

function stepCard(step, title) {
  const [input, output] = LABELS[step.kind];
  const failed = step.status === "failed";
  const facts = step.usage ? [...step.details, [t("Tokens"), tokens([step])]] : step.details;
  return h("section", { class: "step", tabindex: "-1", "aria-label": title }, h("wa-card", {}, h("div", { class: "wa-stack" },
    h("div", { class: "wa-split" },
      h("h2", { class: "wa-heading-s step-title" }, h("span", { class: `dot ${step.kind}` }, icon(STEP[step.kind][0])), title),
      h("span", { class: "wa-cluster wa-gap-s" }, h("span", { class: "time" }, step.duration === null ? "" : duration(step.duration)),
        // Une réussite est la norme : une simple coche suffit.
        step.status === "done" ? icon("circle-check", { label: t("Réussie"), class: "fine" }) : badge(step.status))),
    facts.length > 0 && h("dl", { class: "facts" }, facts.flatMap(([name, value]) => [h("dt", {}, name), h("dd", {}, value)])),
    step.levels.length > 0 && levels(step.levels),
    input && block(input, step.input),
    failed ? h("wa-callout", { variant: "danger", appearance: "outlined", size: "s" }, icon("circle-exclamation", { slot: "icon" }), step.output) : block(output, step.output),
    step.raw && Object.entries(step.raw).map(([name, value]) => lazy(
      Array.isArray(value) ? `${RAW[name] ?? name} (${value.length})` : RAW[name] ?? name,
      () => h("pre", { class: "text raw", tabindex: "0" }, JSON.stringify(value, null, 2)))))));
}

function detail(conversation, neighbours) {
  const names = titles(conversation.steps);
  const cards = conversation.steps.map((step, index) => stepCard(step, names[index]));
  const [glyph, origin] = ORIGIN[conversation.origin];
  const move = (id, name, label) => h("wa-button", { size: "s", appearance: "outlined", disabled: !id, href: id ? `#/conversations/${id}` : undefined }, icon(name, { label }));
  return [
    h("div", { class: "wa-split" },
      h("wa-button", { class: "back", size: "s", appearance: "plain", href: "#/conversations" }, start("arrow-left"), t("Conversations")),
      h("div", { class: "wa-cluster wa-gap-xs" },
        move(neighbours.older, "chevron-left", t("Conversation précédente")),
        move(neighbours.newer, "chevron-right", t("Conversation suivante")),
        h("wa-button", { size: "s", appearance: "outlined", onclick: () => save(`albertos-conversation-${conversation.id}.json`, JSON.stringify(conversation, null, 2), "application/json") }, start("download"), t("Télécharger")))),
    h("wa-card", {}, h("div", { class: "wa-stack" },
      h("div", { class: "wa-split" },
        h("h2", { class: "wa-heading-m" }, t("{date} à {time}", { date: date(conversation.time), time: clock(conversation.time) })), badge(conversation.status)),
      h("p", { class: "about wa-cluster wa-gap-xs" }, icon(glyph), [origin, conversation.duration !== null && duration(conversation.duration), tn(conversation.steps.length, "{n} étape", "{n} étapes"), tokens(conversation.steps)].filter(Boolean).join(" · ")),
      bubbles(conversation),
      conversation.steps.length > 0 && timeline(conversation, names, cards))),
    ...cards,
  ];
}

export function conversations(root, { argument, actions }) {
  const wanted = Number(argument) || null;
  const list = h("ol", { class: "talks" });
  const view = h("div", { class: "wa-stack talk-view" });
  let limit = 50;
  const look = () => { limit = 50; refresh(); };
  const text = h("wa-input", { label: t("Chercher"), type: "search", size: "s", "with-clear": "", oninput: look, "onwa-clear": look });
  const day = h("wa-input", { label: t("Jour"), type: "date", size: "s", "with-clear": "", onchange: look, "onwa-clear": look });
  const older = h("wa-button", { size: "s", appearance: "plain", hidden: true, onclick: () => { limit = Math.min(limit * 2, 200); refresh(); } }, t("Afficher plus"));
  actions.append(h("wa-button", { appearance: "outlined", size: "s", onclick: async () => {
    const all = isAdmin();
    if (!confirm(!all ? t("Effacer toutes tes conversations ? Impossible de revenir en arrière.") : t("Effacer toutes les conversations, et tout le journal des applications avec elles ? Impossible de revenir en arrière."))) return;
    try { await api("DELETE", all ? "/api/journal" : "/api/conversations"); seen = shown = ""; location.hash = "#/conversations"; await refresh(); say(all ? t("Conversations et journal effacés.") : t("Conversations effacées.")); } catch (error) { say(error.message, true); }
  } }, start("trash"), isAdmin() ? t("Effacer conversations et journal") : t("Effacer mes conversations")));
  root.append(
    h("p", { class: "about" }, t("Les 500 dernières demandes, avec tes paroles, gardées sur l’appareil seulement. L’enregistrement du micro n’est jamais gardé.")),
    h("div", { class: `talk-layout${wanted ? " chosen" : ""}` }, h("nav", { "aria-label": t("Conversations"), class: "wa-stack" }, h("div", { class: "filters" }, text, day), list, older), view));

  let seen = "", shown = "", turn = 0;
  async function refresh() {
    // Une réponse en retard ne doit pas remplacer celle d'une recherche plus récente.
    const mine = ++turn;
    let all;
    try { all = await api("GET", `/api/conversations?${new URLSearchParams({ text: (text.value ?? "").trim(), ...bounds(day.value), limit })}`); } catch (error) { if (error.status !== 401 && seen !== null) { seen = null; say(error.message, true); } return; }
    if (mine !== turn) return;
    // Sur ordinateur, la plus récente s'ouvre d'elle-même.
    const id = wanted ?? all[0]?.id;
    const state = JSON.stringify([all, id]);
    if (state !== seen) {
      seen = state;
      older.hidden = all.length < limit || limit >= 200;
      list.replaceChildren(...all.map((conversation) => listItem(conversation, conversation.id === id)));
      if (!all.length) {
        view.replaceChildren(h("div", { class: "empty" }, icon("comments"), h("h2", { class: "wa-heading-m" }, text.value || day.value ? t("Aucune conversation ne correspond") : t("Aucune conversation")),
          h("p", {}, text.value || day.value ? t("Essaie un autre mot ou un autre jour.") : t("Parle à l’appareil ou écris-lui une demande : chaque étape s’affichera ici."))));
        shown = "";
        return;
      }
    }
    if (!id) return;
    const position = all.findIndex((conversation) => conversation.id === id);
    // Une conversation terminée ne change plus : inutile de la relire.
    if (shown && position >= 0 && all[position].status !== "running" && shown.includes(`"id":${id},`) && !shown.includes('"status":"running"')) {
      return;
    }
    try {
      const conversation = await api("GET", `/api/conversations/${id}`);
      if (mine !== turn) return;
      const content = JSON.stringify(conversation);
      if (content === shown) return;
      shown = content;
      view.replaceChildren(...detail(conversation, { older: all[position + 1]?.id, newer: all[position - 1]?.id }));
    } catch (error) {
      if (mine === turn && error.status === 404) view.replaceChildren(h("div", { class: "empty" }, icon("comments"), h("h2", { class: "wa-heading-m" }, t("Conversation effacée")),
        h("p", {}, t("Elle a été effacée sur l’appareil, ou n’est plus parmi les 500 dernières.")), h("wa-button", { href: "#/conversations" }, t("Voir les conversations"))));
    }
  }
  return every(1000, refresh);
}
