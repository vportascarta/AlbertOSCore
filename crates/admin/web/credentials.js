// Identifiants gardés par AlbertOS. Tout s'enregistre aussitôt : un mot de passe n'attend pas
// dans un brouillon.
import { isAdmin, me } from "/settings.js";
import { api, empty, every, group, h, line, say, start, t, when } from "/ui.js";

/** Ouvre la page du service ; elle ramène ensuite à AlbertOS. */
const connect = (asking) => async (event) => {
  const button = event.currentTarget;
  button.loading = true;
  try { location.href = (await api("POST", "/api/accounts", asking)).url; } catch (error) { say(error.message, true); button.loading = false; }
};
const has = (scopes, need) => need.scopes.every((scope) => scopes.some((own) => own.toLowerCase() === scope.toLowerCase()));

const KINDS = { token: t("Clé ou jeton"), login: t("Compte et mot de passe"), account: t("Compte en ligne") };
const path = (...parts) => `/api/credentials/${parts.map(encodeURIComponent).join("/")}`;

export function credentials(root) {
  const box = h("div", { class: "groups inner" });
  root.append(box);
  let shown = "";
  // Un formulaire ouvert ne se redessine pas sous les doigts.
  let editing = null;

  /** Fait un geste, dit ce qu'il a donné, puis relit la page. */
  const act = (work, done) => async (event) => {
    const button = event.currentTarget;
    button.loading = true;
    try { await work(); editing = null; shown = ""; say(done); await refresh(); } catch (error) { say(error.message, true); } finally { button.loading = false; }
  };

  /** Champs d'un identifiant de cette sorte, et de quoi les envoyer. */
  function form(kind, named, label, send, done) {
    const name = named && h("wa-input", { label: t("Nom"), placeholder: t("Mon compte"), hint: t("Pour le reconnaître, comme « Compte de Léa »."), maxlength: 60, autocomplete: "off" });
    const user = kind === "login" && h("wa-input", { label: t("Compte"), hint: t("Adresse de courriel ou nom d’utilisateur."), autocomplete: "off" });
    const secret = h("wa-input", { label: kind === "login" ? t("Mot de passe") : KINDS.token, type: "password", "password-toggle": "", autocomplete: "new-password" });
    const read = (input) => (input ? (input.value ?? "").trim() : "");
    const work = async () => {
      if (!read(secret) || (user && !read(user))) throw new Error(t("Il manque encore quelque chose."));
      await send({ label: read(name), username: read(user), secret: read(secret) });
    };
    return [name, user, secret, h("div", { class: "line" }, h("wa-button", { variant: "brand", onclick: act(work, done) }, start("check"), label),
      h("wa-button", { appearance: "outlined", onclick: () => { editing = null; shown = ""; refresh().catch(() => {}); } }, t("Annuler")))];
  }

  function asked({ module, source, need, why }, kept) {
    const at = path(module, need.name), key = `need ${at}`;
    const fitting = kept.filter(({ kind, service }) => kind === need.kind && service.toLowerCase() === need.service.toLowerCase());
    return group(t("{source} demande un identifiant", { source }), t("Il s’en servira sans jamais voir le mot de passe, et seulement vers ces adresses."),
      line(need.service, why),
      line(t("Il servira vers"), need.hosts.join(", ")),
      fitting.map(({ id, label, ready, scopes = [] }) => (need.kind === "account" && !(ready && has(scopes, need))
        ? line(label, t("Il lui manque des droits, ou il est à reconnecter."), h("wa-button", { size: "s", variant: "brand", onclick: connect({ module, need: need.name, credential: id }) }, t("Compléter")))
        : line(label, t("Déjà enregistré"), h("wa-button", { size: "s", variant: "brand", "aria-label": `${t("Utiliser")} : ${label}`, onclick: act(() => api("POST", at, { id }), t("L’application peut maintenant s’en servir.")) }, t("Utiliser"))))),
      editing === key ? form(need.kind, true, t("Enregistrer et utiliser"), (given) => api("POST", at, given), t("L’application peut maintenant s’en servir."))
        : h("div", { class: "line" }, need.kind === "account" ? h("wa-button", { variant: "brand", onclick: connect({ module, need: need.name }) }, t("Se connecter chez {service}", { service: need.service }))
          : h("wa-button", { appearance: "outlined", onclick: () => edit(key) }, t("Ajouter un identifiant")),
          h("wa-button", { appearance: "outlined", variant: "danger", onclick: act(() => api("DELETE", at), t("C’est refusé.")) }, start("ban"), t("Refuser"))));
  }

  function known({ id, owner, label, service, kind, ready, used, modules }, names) {
    const at = path(id);
    const remove = (event) => { if (confirm(t("Supprimer cet identifiant ? Les applications qui s’en servent n’y auront plus accès."))) act(() => api("DELETE", at), t("Identifiant supprimé."))(event); };
    const users = modules.map((module) => names[module] ?? module).join(", ");
    return [line([label, !ready && h("span", { class: "state danger" }, t("À refaire"))],
      [h("div", {}, `${service} · ${KINDS[kind]}`), h("div", {}, users || t("Aucune application")), h("div", {}, used ? t("Dernier usage : {time}", { time: when(used) }) : t("Jamais utilisé"))],
      kind === "account" ? h("wa-button", { size: "s", appearance: "outlined", "aria-label": `${t("Reconnecter")} : ${label}`, onclick: connect({ credential: id }) }, t("Reconnecter"))
        : h("wa-button", { size: "s", appearance: "outlined", "aria-label": `${t("Remplacer")} : ${label}`, onclick: () => edit(id) }, t("Remplacer")),
      h("wa-button", { size: "s", appearance: "outlined", variant: "danger", "aria-label": `${t("Supprimer")} : ${label}`, onclick: remove }, start("trash"), t("Supprimer"))),
    // Un administrateur prend celui de la maison, ou lui donne le sien.
    me() && isAdmin() && h("wa-select", { label: `${t("À qui il est")} : ${label}`, value: owner ? "me" : "house", hint: t("Pris à la maison, les applications des autres ne s’en servent plus."), onchange: async (event) => {
      try { await api("PATCH", at, { owner: event.target.value === "me" ? me() : "" }); say(t("Identifiant déplacé.")); } catch (error) { say(error.message, true); }
      shown = "";
      refresh().catch(() => {});
    } }, h("wa-option", { value: "house" }, t("À toute la maison")), h("wa-option", { value: "me" }, t("À toi seulement"))),
    editing === id && form(kind, false, t("Remplacer"), ({ username, secret }) => api("PUT", at, { username, secret }), t("Identifiant remplacé."))].flat().filter(Boolean);
  }

  function edit(key) {
    editing = key;
    shown = "";
    refresh(true).then(() => box.querySelector("wa-input")?.focus()).catch((error) => say(error.message, true));
  }

  async function refresh(force) {
    if (editing && !force) return;
    const [now, installed, config] = await Promise.all([api("GET", "/api/credentials"), api("GET", "/api/modules"), api("GET", "/api/config")]);
    const names = Object.fromEntries(installed.map(({ id, manifest }) => [id, manifest?.name ?? id]));
    // Les secrets saisis dans les réglages d'un module y restent : cette page les rappelle.
    const own = installed.map(({ id, manifest }) => [id, (manifest?.settings ?? []).filter(({ key, kind }) => kind === "secret" && config.modules[id]?.settings[key]?.set).map(({ label }) => label)]).filter(([, labels]) => labels.length);
    const state = JSON.stringify([now, names, own, editing]);
    if (state === shown) return;
    shown = state;
    box.replaceChildren(...now.wanting.map((item) => asked(item, now.kept)),
      now.kept.length ? group(t("Gardés par AlbertOS"), t("Saisis une fois, ils servent aux applications que tu choisis. Aucune ne voit un mot de passe."), now.kept.flatMap((item) => known(item, names)))
        : empty("lock", t("Aucun identifiant gardé"), t("Rien pour l’instant. Une application qui a besoin d’un compte te le demandera.")),
      ...(own.length ? [group(t("Dans les réglages d’une application"), t("Ils ne servent qu’à lui, et il ne les voit pas non plus."), own.map(([id, labels]) => line(names[id], labels.join(", "), h("wa-button", { size: "s", appearance: "outlined", href: `#/modules/${encodeURIComponent(id)}` }, t("Ouvrir ses réglages")))))] : []));
  }
  let failed = false;
  return every(3000, () => refresh().then(() => { failed = false; }, (error) => {
    if (!failed && error.status !== 401) say(error.message, true);
    failed = true;
  }));
}
