// Profils : qui s'en sert, et le NIP de chacun. Tout s'enregistre aussitôt.
import { api, confirmed, group, h, line, say, start, t, tn } from "/ui.js";
import { caution, choice, field, isAdmin, load } from "/settings.js";

// Dans l'ordre de `Look.person`, à l'écran.
const COLORS = [["#7cc4ff", t("Bleu")], ["#8be0a4", t("Vert")], ["#ffc46b", t("Jaune")], ["#ff9d8f", t("Corail")], ["#c9a6ff", t("Violet")], ["#6fe0d6", t("Turquoise")]];
// 0 : jamais.
const MINUTES = [1, 2, 5, 10, 30, 0];

/** Code de secours à noter : montré une seule fois. */
let rescue = "";
export const showRescue = (code) => { rescue = code ?? ""; };

const face = ({ name, color }) => {
  const box = h("span", { class: "face", "aria-hidden": "true" }, [...name][0]?.toUpperCase() ?? "");
  box.style.setProperty("--person", COLORS[color % COLORS.length][0]);
  return box;
};

/** Champ d'un NIP, que le navigateur ne montre pas. */
export const pin = (label, hint, autocomplete = "new-password") => h("wa-input", { label, hint, type: "password", inputmode: "numeric", "password-toggle": "", maxlength: 12, autocomplete });

const DIGITS = t("De 4 à 12 chiffres. Il ouvre le profil devant l’écran.");
const PASSWORD = t("10 caractères au moins. Il ouvre cette page dans un navigateur ; le NIP n’y sert plus.");
const password = (label, hint, autocomplete = "new-password") => h("wa-input", { label, hint, type: "password", "password-toggle": "", maxlength: 128, autocomplete });

/** Deux fois la même chose, ou une phrase qui dit pourquoi pas. */
function twice(first, second) {
  const given = (first.value ?? "").trim();
  if (!given) throw new Error(t("Il manque encore quelque chose."));
  if (given !== (second.value ?? "").trim()) throw new Error(first.getAttribute("inputmode") === "numeric" ? t("Les deux NIP sont différents.") : t("Les deux mots de passe sont différents."));
  return given;
}

export function people(root, { argument }) {
  let mine = "", isFirst = false;
  const show = async () => {
    if (rescue) { root.replaceChildren(noted()); return; }
    const { me: id, admin, people: all } = await api("GET", "/api/people");
    mine = id;
    isFirst = !all.length;
    if (isFirst) { root.replaceChildren(creation(true)); return; }
    const own = all.find((person) => person.id === id);
    if (!admin) { root.replaceChildren(detail(own, false, true)); return; }
    const wanted = decodeURIComponent(argument || "");
    const person = all.find((one) => one.id === wanted);
    if (person || wanted === "nouveau") {
      root.replaceChildren(h("div", { class: "groups inner" }, h("wa-button", { class: "back shown", size: "s", appearance: "plain", href: "#/profils" }, start("arrow-left"), t("Profils")),
        person ? detail(person, true, person.id === id) : creation(false)));
      return;
    }
    root.replaceChildren(...home(all).filter(Boolean));
  };
  /** Fait un changement, puis montre ce qu'il laisse à voir. */
  const act = (make, done, away) => async (event) => {
    const button = event.currentTarget;
    try {
      const change = make();
      const light = change.change === "edit" && change.admin === change.was;
      delete change.was;
      const current = light ? "" : await confirmed(isFirst ? t("Code d’accès actuel") : isAdmin() ? t("Ton mot de passe actuel") : t("Ton NIP actuel"));
      if (current === null) return;
      button.loading = true;
      const { rescue: code } = await api("POST", "/api/people", { ...change, current });
      showRescue(code);
      say(done);
      // Qui s'en sert, et qui l'on est, ont pu changer.
      const ruled = isAdmin();
      await load();
      // Le menu n'est plus le même.
      if (ruled !== isAdmin()) { location.reload(); return; }
      if (away && argument) location.hash = "#/profils"; else await show();
    } catch (error) { say(error.message, true); } finally { button.loading = false; }
  };

  const noted = () => group(t("Code de secours"), t("Il remplace le NIP ou le mot de passe d’un administrateur qui l’a oublié. Garde-le ailleurs que sur cet appareil : il ne sera plus jamais montré."),
    line(t("À noter maintenant"), null, h("strong", { class: "code" }, rescue)),
    h("div", { class: "line" }, h("wa-button", { variant: "brand", onclick: () => { rescue = ""; show().catch(fail); } }, start("check"), t("Je l’ai noté"))));

  function look(person) {
    const name = h("wa-input", { label: t("Prénom"), value: person.name, maxlength: 24, autocomplete: "off" });
    const color = choice(t("Couleur"), String(person.color), COLORS.map(([, text], index) => [String(index), text]), () => {});
    return [name, color, () => ({ name: (name.value ?? "").trim(), color: Number(color.value) })];
  }
  const rights = (on) => h("wa-switch", { checked: on, hint: t("Il règle l’appareil, les applications et les profils.") }, t("Administrateur"));

  function creation(first) {
    const [name, color, read] = look({ name: "", color: 0 }), admin = !first && rights(false);
    const one = pin(t("NIP"), DIGITS), two = pin(t("Le même NIP"));
    const key = password(t("Mot de passe d’administration"), PASSWORD), same = password(t("Le même mot de passe"));
    const ruling = () => first || admin.checked;
    const ask = () => { key.hidden = same.hidden = !ruling(); };
    admin && admin.addEventListener("change", ask);
    ask();
    return group(first ? t("Premier profil") : t("Nouveau profil"),
      first && t("Il règle l’appareil et crée les autres. Le code d’administration ne servira plus : tu entreras avec ton prénom et ton mot de passe."),
      name, color, admin, one, two, key, same,
      h("div", { class: "line" }, h("wa-button", { variant: "brand", onclick: act(() => ({ change: "add", ...read(), admin: ruling(), pin: twice(one, two), password: ruling() ? twice(key, same) : "" }), t("Profil créé."), true) }, start("check"), t("Créer le profil"))));
  }

  function detail(person, admin, self) {
    const [name, color, read] = look(person), grant = admin && rights(person.admin);
    const one = pin(t("Nouveau NIP"), DIGITS), two = pin(t("Le même NIP"));
    return h("div", { class: "groups inner" },
      group([face(person), person.name], null, name, color, grant,
        h("div", { class: "line" }, h("wa-button", { variant: "brand", onclick: act(() => ({ change: "edit", id: person.id, ...read(), admin: grant ? grant.checked : person.admin, was: person.admin }), t("Profil enregistré.")) }, t("Enregistrer")))),
      group(t("NIP"), t("Le changer ferme ses pages ouvertes dans un navigateur."), one, two,
        h("div", { class: "line" }, h("wa-button", { appearance: "outlined", onclick: act(() => ({ change: "pin", id: person.id, pin: twice(one, two) }), t("NIP changé.")) }, t("Changer le NIP")))),
      admin && person.admin && secret(person),
      admin && !self && group(t("Supprimer"), null,
        line(t("Supprimer ce profil"), t("Partent avec lui : ses pages, ses rappels, ses conversations, ses comptes, et ce que ses applications gardaient."),
          h("wa-button", { size: "s", appearance: "outlined", variant: "danger", onclick: (event) => { if (confirm(t("Supprimer {name} ? Impossible de revenir en arrière.", person))) act(() => ({ change: "remove", id: person.id }), t("Profil supprimé."), true)(event); } }, start("trash"), t("Supprimer")))));
  }

  /** Mot de passe d'administration ; sans lui, un ancien NIP de 6 chiffres sert encore. */
  function secret(person) {
    const one = password(t("Nouveau mot de passe"), PASSWORD), two = password(t("Le même mot de passe"));
    return group(t("Mot de passe d’administration"), person.password ? t("Le changer ferme ses autres pages ouvertes dans un navigateur.") : t("Pas encore choisi : cette page s’ouvre toujours avec le NIP, plus facile à deviner."), one, two,
      h("div", { class: "line" }, h("wa-button", { appearance: "outlined", variant: person.password ? "neutral" : "brand", onclick: act(() => ({ change: "password", id: person.id, password: twice(one, two) }), t("Mot de passe enregistré.")) }, person.password ? t("Changer le mot de passe") : t("Choisir ce mot de passe"))));
  }

  const home = (all) => [
    all.some((person) => person.id === mine && person.admin && !person.password) && caution("key", t("Choisis un mot de passe pour cette page : le NIP est plus facile à deviner."), h("wa-button", { size: "s", appearance: "outlined", href: `#/profils/${encodeURIComponent(mine)}` }, t("Le choisir"))),
    group(t("Personnes"), null, all.map((person) => h("a", { class: "line pick", href: `#/profils/${encodeURIComponent(person.id)}` },
      face(person), h("div", { class: "line-text" }, h("div", { class: "line-label" }, person.name), h("div", { class: "about" }, person.admin ? t("Administrateur") : t("Membre"))))),
      line(t("Une personne de plus"), t("Elle aura ses pages, ses rappels, ses conversations et ses comptes, protégés par son NIP."), h("wa-button", { size: "s", appearance: "outlined", href: "#/profils/nouveau" }, t("Ajouter")))),
    group(t("Écran"), t("Sans profil ouvert, Albert ne se sert que des applications permises à tous. Chacune se règle sur sa page."),
      field(["profiles", "leave_after"], t("Fermer le profil"), { tag: "wa-select", hint: t("Sans geste ni parole pendant ce temps, l’écran revient à la maison."), options: MINUTES.map((count) => [String(count), count ? tn(count, "Après {n} minute", "Après {n} minutes") : t("Jamais")]) }, { read: String, write: Number }),
      caution("eye", t("« Jamais » : ton profil reste ouvert jusqu’au prochain redémarrage. Toute personne devant l’écran voit tes pages, tes rappels et tes conversations. Ton NIP est redemandé pour installer, autoriser, ou changer un profil."))),
    group(t("Code de secours"), t("Il remplace le NIP ou le mot de passe d’un administrateur qui l’a oublié."),
      line(t("Le remplacer"), t("L’ancien code ne vaudra plus rien."), h("wa-button", { size: "s", appearance: "outlined", onclick: (event) => { if (confirm(t("L’ancien code ne vaudra plus rien."))) act(() => ({ change: "rescue" }), t("Nouveau code prêt."))(event); } }, t("Nouveau code")))),
  ];

  const fail = (error) => say(error.message, true);
  show().catch(fail);
}

/** Champs de la page d'entrée : le code de l'écran, un prénom et un mot de passe, ou le code de secours. */
export function gate(profiles, forgotten) {
  if (!profiles) {
    const code = h("wa-input", { label: t("Code d’accès"), hint: t("Sur l’écran d’AlbertOS, touche « Réglages », puis « Accès »."), autocomplete: "one-time-code", autocapitalize: "characters", required: true });
    return [[code], () => ({ code: code.value ?? "" })];
  }
  const name = h("wa-input", { label: t("Prénom"), autocomplete: "username", required: true });
  if (!forgotten) {
    const key = password(t("Mot de passe"), t("Le tien si tu règles l’appareil ; sinon, ton NIP."), "current-password");
    key.required = true;
    return [[name, key], () => ({ name: name.value ?? "", secret: (key.value ?? "").trim() })];
  }
  const key = password(t("Nouveau mot de passe"), t("10 caractères au moins."));
  key.required = true;
  const code = h("wa-input", { label: t("Code de secours"), hint: t("Celui noté à la création du premier profil."), placeholder: "XXXX-XXXX-XXXX", autocomplete: "off", autocapitalize: "characters", required: true });
  return [[name, code, key], () => ({ name: name.value ?? "", rescue: code.value ?? "", secret: (key.value ?? "").trim() })];
}
