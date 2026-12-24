// Minuteurs, rappels et tâches programmées, posés en parlant à l'assistant.
import { api, clock, date, every, h, heading, icon, say, start, t } from "/ui.js";

const RHYTHM = { daily: t("tous les jours"), weekdays: t("du lundi au vendredi"), weekly: t("toutes les semaines") };
const rhythm = (repeat) => repeat === "none" ? "" : typeof repeat === "string" ? RHYTHM[repeat]
  : repeat.every === 60 ? t("toutes les heures") : repeat.every % 60 ? t("toutes les {n} minutes", { n: repeat.every }) : t("toutes les {n} heures", { n: repeat.every / 60 });
const GROUPS = [
  [t("Tâches programmées"), t("L’assistant les fait seul, en silence, et ne prévient que s’il y a quelque chose à signaler."), (item) => item.kind === "task"],
  [t("Rappels"), t("Affichés et lus à l’heure dite."), (item) => item.kind === "reminder" && item.state === "waiting"],
  [t("Minuteurs"), null, (item) => item.kind === "timer" && item.state !== "done"],
  [t("À lire sur l’écran"), t("Ce qui est arrivé et n’a pas encore été écarté."), (item) => item.state === "done"],
];

function moment(item) {
  if (item.state.paused) return t("En pause");
  const when = t("{date} à {time}", { date: date(item.due), time: clock(item.due) });
  if (item.state === "done") return item.late ? t("Manqué, prévu le {when}", { when }) : t("Arrivé le {when}", { when });
  return [item.kind === "timer" ? t("Fin le {when}", { when }) : t("Prochaine fois le {when}", { when }), rhythm(item.repeat)].filter(Boolean).join(", ");
}

export function reminders(root) {
  const list = h("div", { class: "wa-stack wa-gap-l" });
  root.append(heading(t("Rappels et tâches"), t("Demande-les à Albert : « rappelle-moi de sortir les poubelles à 20 h », « vérifie la maison toutes les heures ».")), list);
  let shown = "";
  const act = (method, id, done) => async (event) => {
    event.currentTarget.loading = true;
    try { await api(method, `/api/reminders/${id}`); say(done); } catch (error) { say(error.message, true); }
    shown = "";
    await refresh().catch(() => {});
  };
  const row = (item) => h("li", { class: "wa-split" },
    h("div", { class: "wa-stack wa-gap-2xs" },
      h("strong", {}, item.title || t("Minuteur")),
      item.body && h("span", {}, item.body),
      h("span", { class: "about" }, moment(item)),
      item.failed && h("span", { class: "wa-cluster wa-gap-xs" }, icon("circle-exclamation"), t("La dernière exécution a échoué ; le détail est dans Conversations."))),
    h("div", { class: "wa-cluster wa-gap-xs" },
      item.kind === "task" && h("wa-button", { size: "s", appearance: "outlined", onclick: act("POST", item.id, t("Tâche lancée. Le résultat sera dans Conversations.")) }, start("play"), t("Lancer maintenant")),
      h("wa-button", { size: "s", appearance: "plain", variant: "danger", onclick: act("DELETE", item.id, t("C’est retiré.")) }, item.state === "done" ? t("Écarter") : t("Annuler"))));
  async function refresh() {
    const all = await api("GET", "/api/reminders");
    const state = JSON.stringify(all);
    if (state === shown) return;
    shown = state;
    const groups = GROUPS.map(([title, about, belongs]) => [title, about, all.filter(belongs)]).filter(([, , items]) => items.length);
    list.replaceChildren(...groups.map(([title, about, items]) => h("wa-card", {}, h("div", { class: "wa-stack" },
      h("div", { class: "wa-stack wa-gap-2xs" }, h("h2", { class: "wa-heading-m" }, title), about && h("p", { class: "about" }, about)),
      h("ul", { class: "wa-stack plain-list" }, items.map(row))))));
    if (!groups.length) list.replaceChildren(h("div", { class: "empty" }, icon("rotate-right"), h("h2", { class: "wa-heading-m" }, t("Rien de programmé")),
      h("p", {}, t("Ce que tu demandes à Albert apparaîtra ici."))));
  }
  let failed = false;
  return every(2000, () => refresh().then(() => { failed = false; }, (error) => {
    if (!failed && error.status !== 401) say(error.message, true);
    failed = true;
  }));
}
