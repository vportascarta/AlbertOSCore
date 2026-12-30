// Minuteurs, rappels et tâches programmées, posés en parlant à l'assistant.
import { api, clock, date, empty, every, group, h, line, renew, say, start, t } from "/ui.js";

const RHYTHM = { daily: t("tous les jours"), weekdays: t("du lundi au vendredi"), weekly: t("toutes les semaines") };
const rhythm = (repeat) => repeat === "none" ? "" : typeof repeat === "string" ? RHYTHM[repeat]
  : repeat.every === 60 ? t("toutes les heures") : repeat.every % 60 ? t("toutes les {n} minutes", { n: repeat.every }) : t("toutes les {n} heures", { n: repeat.every / 60 });
const GROUPS = [
  [t("À venir : tâches"), t("L’assistant les fait seul, en silence, et ne prévient que s’il y a quelque chose à signaler."), (item) => item.kind === "task"],
  [t("À venir : rappels"), t("Affichés et lus à l’heure dite."), (item) => item.kind === "reminder" && item.state === "waiting"],
  [t("Minuteurs"), null, (item) => item.kind === "timer" && item.state !== "done"],
  [t("À lire sur l’écran"), t("Ce qui est arrivé et n’a pas encore été écarté."), (item) => item.state === "done"],
];

function moment(item) {
  if (item.state.paused) return t("En pause");
  const when = t("{date} à {time}", { date: date(item.due), time: clock(item.due) });
  if (item.state === "done") return item.late ? t("Manqué, prévu le {when}", { when }) : t("Arrivé le {when}", { when });
  return [item.kind === "timer" ? t("Fin le {when}", { when }) : t("Prochaine fois le {when}", { when }), rhythm(item.repeat)].filter(Boolean).join(", ");
}

const OUTCOMES = { done: ["success", t("Terminée")], failed: ["danger", t("En échec")], stopped: ["neutral", t("Arrêtée")], interrupted: ["neutral", t("Interrompue")] };

export function tasks(root) {
  const list = h("div", { class: "groups inner" });
  root.append(list);
  let shown = "";
  const act = (method, id, done) => async (event) => {
    event.currentTarget.loading = true;
    try { await api(method, `/api/${id}`); say(done); } catch (error) { say(error.message, true); }
    shown = "";
    await refresh().catch(() => {});
  };
  const progress = (work) => line(work.title,
    [h("div", {}, t("{name}, depuis {time}", { name: work.name, time: clock(work.since) }), work.limit > 0 && t(", {minutes} min au plus", { minutes: Math.ceil(work.limit / 60000) })),
      (work.message || work.part !== null) && h("div", {}, [work.part !== null && `${Math.round(work.part * 100)} %`, work.message].filter(Boolean).join(" · ")),
      work.part !== null && h("progress", { max: "1", value: work.part, "aria-label": work.title })].filter(Boolean));
  const running = (work) => {
    const row = progress(work);
    row.dataset.work = work.id;
    row.append(h("div", { class: "line-end" }, h("wa-button", { size: "s", appearance: "outlined", variant: "danger", onclick: act("DELETE", `works/${work.id}`, t("L’arrêt est demandé.")) }, t("Arrêter"))));
    return row;
  };
  const ended = (work, known) => line(work.title,
    [h("div", {}, `${work.name}, ${date(work.ended)} ${clock(work.ended)}`), work.reason && h("div", {}, work.reason)].filter(Boolean),
    h("span", { class: `state ${OUTCOMES[work.outcome][0]}` }, OUTCOMES[work.outcome][1]),
    work.trace > 0 && h("wa-button", { size: "s", appearance: "plain", "aria-label": `${t("Voir la conversation")} : ${work.title}`, href: `#/conversations/${work.trace}` }, t("Voir")),
    known.has(work.reminder) && h("wa-button", { size: "s", appearance: "outlined", "aria-label": `${t("Relancer")} : ${work.title}`, onclick: act("POST", `reminders/${work.reminder}`, t("Tâche lancée. Le résultat sera dans Conversations.")) }, t("Relancer")));
  const row = (item) => line([item.title || t("Minuteur"), item.failed && h("span", { class: "state danger" }, t("Dernier essai en échec"))],
    [item.body && h("div", {}, item.body), h("div", {}, moment(item)), item.failed && h("div", {}, t("Le détail est dans Conversations."))].filter(Boolean),
    item.kind === "task" && h("wa-button", { size: "s", appearance: "outlined", onclick: act("POST", `reminders/${item.id}`, t("Tâche lancée. Le résultat sera dans Conversations.")) }, start("play"), t("Lancer maintenant")),
    h("wa-button", { size: "s", appearance: "outlined", onclick: act("DELETE", `reminders/${item.id}`, t("C’est retiré.")) }, item.state === "done" ? t("Écarter") : t("Annuler")));
  async function refresh() {
    const [reminders, works] = await Promise.all([api("GET", "/api/reminders"), api("GET", "/api/works")]);
    const now = works.filter(({ outcome }) => !outcome), over = works.filter(({ outcome }) => outcome);
    // Une tâche qui travaille n'est plus à venir : c'est la même ligne, plus haut.
    const all = reminders.filter((item) => item.kind !== "task" || !now.some(({ reminder }) => reminder === item.id)), known = new Set(all.map(({ id }) => id));
    // L'avancement change sans cesse : seul son texte se met à jour.
    const state = JSON.stringify([all, works.map(({ part, message, ...rest }) => rest)]);
    if (state === shown) {
      for (const work of now) renew(list.querySelector(`[data-work="${work.id}"] > .line-text`), ...progress(work).firstElementChild.childNodes);
      return;
    }
    shown = state;
    const groups = GROUPS.map(([title, about, belongs]) => [title, about, all.filter(belongs)]).filter(([, , items]) => items.length);
    list.replaceChildren(now.length ? group(t("En cours"), null, now.map(running)) : "", ...groups.map(([title, about, items]) => group(title, about, items.map(row))),
      over.length ? group(t("Terminées"), null, over.map((work) => ended(work, known))) : "");
    if (!groups.length && !works.length) list.replaceChildren(empty("rotate-right", t("Rien de programmé"), t("Demande à Albert : « rappelle-moi de sortir les poubelles à 20 h », « vérifie la maison toutes les heures ».")));
  }
  let failed = false;
  return every(2000, () => refresh().then(() => { failed = false; }, (error) => {
    if (!failed && error.status !== 401) say(error.message, true);
    failed = true;
  }));
}
