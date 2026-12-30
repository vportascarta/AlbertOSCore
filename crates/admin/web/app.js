import "/webawesome.js";
import { api, drawing, fold, h, icon, say, start, t, translate } from "/ui.js";
import * as settings from "/settings.js";
import { conversations } from "/conversations.js";
import { hardware } from "/hardware.js";
import { home } from "/home.js";
import { journal } from "/journal.js";
import { credentials } from "/credentials.js";
import { memory } from "/memory.js";
import { gate, people, showRescue } from "/people.js";
import { tasks } from "/tasks.js";

translate(document.body);
// Résultat d'un enregistrement, gardé pendant que la page se relit.
const SAVED = "albertos-saved";
const $ = (selector) => document.querySelector(selector);

// Chaque page reçoit sa place et ce que dit l'adresse. Elle rend de quoi arrêter ce qu'elle
// répète. `alone` : elle remplit l'écran à elle seule, sans les autres de sa section.
const pages = {
  accueil: { render: (root) => home(root, sections.filter(({ id }) => id !== "accueil").map((section) => ({ ...section, pages: shownIn(section) })).filter(({ pages: all }) => all.length)), alone: true },
  modele: { render: settings.model },
  voix: { render: settings.voice },
  conversation: { render: settings.talk },
  memoire: { render: memory },
  widgets: { render: settings.widgets },
  themes: { render: settings.themes },
  affichage: { render: settings.screen },
  langue: { render: settings.language },
  son: { render: settings.sound },
  bluetooth: { render: settings.bluetooth },
  fichiers: { render: settings.files },
  complements: { render: settings.online },
  modules: { render: settings.modules, alone: true },
  permissions: { render: settings.permissions },
  identifiants: { render: (root) => { const stop = credentials(root); if (settings.isAdmin()) settings.accounts(root); return stop; } },
  magasin: { render: settings.store, alone: true },
  notifications: { render: settings.notices },
  taches: { render: (root) => { const stop = tasks(root); if (settings.isAdmin()) settings.taskTile(root); return stop; } },
  conversations: { render: conversations, alone: true },
  journal: { render: journal, alone: true },
  profils: { render: people },
  position: { render: settings.position },
  heure: { render: settings.time },
  reseau: { render: settings.network },
  "mises-a-jour": { render: settings.updates },
  acces: { render: settings.access },
  materiel: { render: hardware },
  "a-propos": { render: settings.about },
};
// Adresses d'avant le menu commun, gardées dans des favoris.
const MOVED = { assistant: "modele", rappels: "taches", ecran: "affichage", appareil: "mises-a-jour" };

// Le menu prend tout l'écran d'un téléphone ; une section entière tient sur un grand écran.
const small = matchMedia("(max-width: 62rem)"), large = matchMedia("(min-width: 150rem)");
let sections = [];
// Ce que les pages quittées doivent arrêter, comme leur mise à jour périodique.
let stops = [], current = null, open = false, unfolded = null;

const leave = () => { for (const stop of stops) stop?.(); stops = []; };
const shownIn = (section) => section.pages.filter((page) => settings.isOs() || !page.system);
const sectionOf = (id) => sections.find((section) => shownIn(section).some((page) => page.id === id));

/** Lien du menu vers une page. */
const link = (page) => h("a", { href: `#/${page.id}`, class: "item", "aria-current": page.id === current ? "page" : undefined }, drawing(page.icon), h("span", {}, page.title));

/** Dessine le menu : ce qui est cherché, tout s'il y a la place, sinon une section à la fois. */
function drawMenu() {
  const box = $("#menu"), words = fold($("#search").value).replaceAll("-", "").split(/\s+/).filter(Boolean);
  if (words.length) {
    const has = (text) => { const plain = fold(text).replaceAll("-", ""); return words.every((word) => plain.includes(word)); };
    const all = sections.flatMap((section) => shownIn(section).map((page) => [section, page]));
    const named = all.filter(([, page]) => has(page.title));
    const related = all.filter(([section, page]) => !has(page.title) && has(`${section.title} ${page.title} ${page.words}`));
    const found = [...named, ...related].map(([, page]) => link(page));
    box.replaceChildren(h("div", { class: "found", role: "status" }, found.length ? found : h("p", { class: "about" }, t("Aucun réglage ne correspond."))));
    return;
  }
  const some = sections.filter((section) => shownIn(section).length);
  const count = sections.reduce((total, section) => total + shownIn(section).length, 0);
  const whole = small.matches || innerHeight > 190 + count * 40 + sections.length * 44;
  box.classList.toggle("whole", whole);
  box.replaceChildren(...some.map((section) => {
    // Une section d'une seule page est cette page.
    if (shownIn(section).length === 1) return h("div", { class: "section lone" }, link(shownIn(section)[0]));
    const shown = whole || unfolded === section.id;
    const list = h("div", { class: "pages", id: `section-${section.id}` }, shown && shownIn(section).map(link));
    const title = [drawing(section.icon), h("span", {}, section.title)];
    return h("div", { class: "section" }, whole ? h("h2", { class: "section-title" }, title)
      : h("button", { type: "button", class: "section-title", "aria-expanded": String(shown), "aria-controls": list.id, onclick: () => {
        unfolded = shown ? null : section.id;
        drawMenu();
        $(`[aria-controls="${list.id}"]`).focus();
      } }, title, icon("chevron-right")), list);
  }));
}

/** Affiche la page de l'adresse : #/nom/argument?filtre=valeur */
function route() {
  if (!open) return;
  const [path, query] = location.hash.replace(/^#\/?/, "").split("?");
  const [name, ...rest] = path.split("/");
  const argument = rest.join("/");
  if (MOVED[name]) { location.replace(`#/${MOVED[name]}${query ? `?${query}` : ""}`); return; }
  const section = sectionOf(name);
  // Sur un téléphone, le menu est une page comme une autre.
  const asked = small.matches && (name === "menu" || name === "");
  if (!section && !asked) { location.replace(small.matches ? "#/menu" : `#/${shownIn(sections[0])[0].id}`); return; }
  leave();
  document.body.classList.toggle("menu-only", asked);
  const before = current;
  current = asked ? null : name;
  if (section && section.id !== sectionOf(before)?.id) unfolded = section.id;
  drawMenu();
  if (asked) { document.title = `${t("Réglages")} · AlbertOS`; $("#page").replaceChildren(); return; }
  const page = section.pages.find(({ id }) => id === name);
  document.title = `${page.title} · AlbertOS`;
  const together = large.matches && !pages[name].alone;
  const root = $("#page");
  root.dataset.page = name;
  root.className = together ? "together" : pages[name].alone ? "alone" : "single";
  const draw = (id, box, actions) => {
    const stop = pages[id].render(box, { argument: id === name ? argument : "", query: new URLSearchParams(id === name ? query : ""), actions });
    if (stop) stops.push(stop);
  };
  const actions = h("div", { class: "wa-cluster wa-gap-s" });
  const back = h("wa-button", { class: "to-menu", appearance: "outlined", href: "#/menu" }, start("chevron-left"), t("Menu"));
  if (together) {
    const bands = shownIn(section).filter(({ id }) => !pages[id].alone).map((item) => {
      const box = h("div", { class: "groups" }), own = h("div", { class: "band-actions" });
      draw(item.id, box, own);
      return h("section", { class: `band${item.id === name ? " now" : ""}`, id: `band-${item.id}` },
        h("div", {}, h("h1", { class: "band-title" }, drawing(item.icon), h("span", {}, item.title)), own), box);
    });
    root.replaceChildren(h("header", { class: "head" }, h("p", { class: "place" }, section.title)), ...bands);
  } else {
    const box = h("div", { class: "groups" });
    root.replaceChildren(h("header", { class: "head" }, back, h("div", { class: "head-text" }, section.title !== page.title && h("p", { class: "crumb" }, section.title), h("h1", {}, page.title)), actions), box);
    draw(name, box, actions);
  }
  // À l'arrivée, le navigateur place lui-même le focus ; ensuite, c'est à nous.
  if (before !== null && before !== name) root.focus({ preventScroll: true });
  if (before !== name) {
    const band = together && $(`#band-${name}`);
    if (band && band.previousElementSibling?.matches(".band")) band.scrollIntoView({ block: "start" });
    else scrollTo(0, 0);
  }
}

/** Champs d'entrée selon ce que l'appareil attend ; `forgotten` : avec le code de secours. */
let answers = () => ({}), forgotten = false;
async function drawLogin() {
  // Relu à chaque fois : le premier profil a pu être créé depuis.
  const { profiles } = await import(`/lang.js?${Date.now()}`);
  forgotten &&= profiles;
  const [fields, read] = gate(profiles, forgotten);
  answers = read;
  $("#fields").replaceChildren(...fields);
  $("#forgot").hidden = !profiles;
  $("#forgot").textContent = forgotten ? t("Entrer avec mon mot de passe") : t("Mot de passe oublié");
  await fields[0].updateComplete;
  fields[0].focus();
}

function showLogin() {
  open = false;
  leave();
  $("#shell").hidden = true;
  $("#save").hidden = true;
  $("#login").hidden = false;
  forgotten = false;
  drawLogin().catch((error) => { $("#login-error").textContent = error.message; });
}

async function enter() {
  [sections] = await Promise.all([api("GET", "/api/menu"), settings.load()]);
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
    const { rescue } = await api("POST", "/api/login", answers());
    // Le code qui vient de servir en laisse un autre, à noter tout de suite.
    if (rescue) { showRescue(rescue); location.hash = "#/profils"; }
    $("#fields").replaceChildren();
    await enter();
  } catch (error) {
    $("#login-error").textContent = error.message;
    $("#fields wa-input")?.focus();
  } finally { button.loading = false; }
});

$("#forgot").addEventListener("click", () => { forgotten = !forgotten; $("#login-error").textContent = ""; drawLogin(); });
$("#search").addEventListener("input", drawMenu);
$("#search").addEventListener("keydown", (event) => {
  if (event.key === "Escape") { event.target.value = ""; drawMenu(); }
  // Entrée ouvre la première page trouvée.
  if (event.key === "Enter") $("#menu .found a")?.click();
});
$(".skip").addEventListener("click", (event) => { event.preventDefault(); $("#page").focus(); });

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
  // Rien de cette personne ne doit rester dans la page.
  settings.forget();
  $("#page").replaceChildren();
  showLogin();
});
// AlbertOS est revenu, peut-être dans une autre version : tout recharger, sauf si des
// changements n'ont pas encore été enregistrés.
addEventListener("albertos-back", () => {
  if (settings.dirty()) say(t("AlbertOS répond de nouveau."));
  else location.reload();
});
addEventListener("albertos-login", showLogin);
addEventListener("hashchange", () => {
  // Une page choisie dans ce qui a été cherché referme la recherche.
  if ($("#search").value && $("#search") !== document.activeElement) $("#search").value = "";
  route();
});
for (const width of [small, large]) width.addEventListener("change", route);
addEventListener("resize", () => { if (open && !$("#search").value) drawMenu(); });

enter().catch(showLogin).finally(() => document.documentElement.classList.remove("wa-cloak"));
