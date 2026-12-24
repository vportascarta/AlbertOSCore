import "/webawesome.js";
import { api, say, t, translate } from "/ui.js";
import * as settings from "/settings.js";
import { conversations } from "/conversations.js";
import { hardware } from "/hardware.js";
import { journal } from "/journal.js";
import { reminders } from "/reminders.js";

translate(document.body);
// Résultat d'un enregistrement, gardé pendant que la page se relit.
const SAVED = "albertos-saved";
const $ = (selector) => document.querySelector(selector);
const pages = {
  conversations: [t("Conversations"), conversations],
  rappels: [t("Rappels et tâches"), reminders],
  journal: [t("Journal"), journal],
  materiel: [t("Matériel"), hardware],
  assistant: [t("Assistant"), settings.assistant],
  voix: [t("Voix"), settings.voice],
  modules: [t("Modules"), settings.modules],
  ecran: [t("Écran"), settings.display],
  appareil: [t("Appareil"), settings.device],
};
// Ce que la page quittée doit arrêter, comme sa mise à jour périodique.
let leave = null, current = null, open = false;

/** Affiche la page de l'adresse : #/nom/argument?filtre=valeur */
function route() {
  if (!open) return;
  const [path, query] = location.hash.replace(/^#\/?/, "").split("?");
  const [name, argument] = path.split("/");
  if (!pages[name]) { location.replace("#/conversations"); return; }
  const [title, render] = pages[name];
  leave?.();
  document.title = `${title} · AlbertOS`;
  for (const link of document.querySelectorAll(".menu a")) {
    if (link.hash === `#/${name}`) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
  const page = $("#page");
  page.replaceChildren();
  page.dataset.page = name;
  leave = render(page, argument, new URLSearchParams(query)) ?? null;
  // À l'arrivée, le navigateur place lui-même le focus ; ensuite, c'est à nous.
  if (current !== null && current !== name) { page.focus({ preventScroll: true }); scrollTo(0, 0); }
  current = name;
}

function showLogin() {
  open = false;
  leave?.();
  leave = null;
  $("#shell").hidden = true;
  $("#save").hidden = true;
  $("#login").hidden = false;
  $("#code").focus();
}

async function enter() {
  await settings.load();
  // Sur un ordinateur, cette page ne règle que le programme.
  pages.appareil[0] = settings.isOs() ? t("Appareil") : t("Application");
  $("#device-name").textContent = pages.appareil[0];
  open = true;
  $("#login").hidden = true;
  $("#shell").hidden = false;
  route();
  const lost = sessionStorage.getItem(SAVED);
  sessionStorage.removeItem(SAVED);
  if (lost !== null) announce(lost === "true");
}

/** Dit que les réglages sont enregistrés ; `lost` si un secret a été effacé. */
function announce(lost) {
  if (lost) say(t("Réglages enregistrés. L’adresse a changé : saisis de nouveau le jeton ou la clé."), true);
  else say(t("Réglages enregistrés."));
}

async function run(button, work) {
  button.loading = true;
  try { await work(); } catch (error) { say(error.message, true); } finally { button.loading = false; }
}

$("#login form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const button = $("#login wa-button");
  button.loading = true;
  $("#login-error").textContent = "";
  try {
    await api("POST", "/api/login", { code: $("#code").value ?? "" });
    $("#code").value = "";
    await enter();
  } catch (error) {
    $("#login-error").textContent = error.message;
    $("#code").focus();
  } finally { button.loading = false; }
});

settings.watch((dirty) => { $("#save").hidden = !dirty || !open; });
$("#discard").addEventListener("click", () => { settings.discard(); route(); });
$("#apply").addEventListener("click", (event) => run(event.currentTarget, async () => {
  const before = settings.languageOf();
  const lost = await settings.apply();
  if (settings.languageOf() !== before) {
    // Les textes viennent avec la page : la relire, et annoncer le résultat ensuite.
    sessionStorage.setItem(SAVED, lost);
    location.reload();
    return;
  }
  route();
  announce(lost);
}));
addEventListener("beforeunload", (event) => { if (settings.dirty()) event.preventDefault(); });
$("#logout").addEventListener("click", async () => {
  await api("POST", "/api/logout").catch(() => {});
  showLogin();
});
// AlbertOS est revenu, peut-être dans une autre version : tout recharger, sauf si des
// changements n'ont pas encore été enregistrés.
addEventListener("albertos-back", () => {
  if (settings.dirty()) say(t("AlbertOS répond de nouveau."));
  else location.reload();
});
addEventListener("albertos-login", showLogin);
addEventListener("hashchange", route);

enter().catch(showLogin).finally(() => document.documentElement.classList.remove("wa-cloak"));
