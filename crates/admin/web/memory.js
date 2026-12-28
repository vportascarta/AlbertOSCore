// Mémoire : ce que l'assistant retient pour la personne, et pour toute la maison. Tout
// s'enregistre aussitôt.
import { api, group, h, line, rows, say, start, t } from "/ui.js";
import { toggle } from "/settings.js";

const MOST = 50;

export function memory(root) {
  const fail = (error) => say(error.message, true);
  const lists = h("div", { class: "groups inner" }), guests = h("div", { class: "groups inner" });
  /** Fait un changement, puis relit ; rend vrai s'il est fait. */
  const edit = async (home, change, done) => {
    try {
      await api("POST", "/api/memory", { home, ...change });
      say(done);
      await show();
      return true;
    } catch (error) { fail(error); return false; }
  };

  function writing(home, fact, back) {
    const text = h("wa-input", { label: t("À retenir"), value: fact?.text ?? "", maxlength: 200, placeholder: t("Les poubelles passent le mardi"), autocomplete: "off" });
    const save = h("wa-button", { variant: "brand", onclick: async () => {
      save.loading = true;
      await edit(home, fact ? { change: "change", id: fact.id, text: text.value ?? "" } : { change: "add", text: text.value ?? "" }, t("C’est retenu."));
      save.loading = false;
    } }, start("check"), t("Enregistrer"));
    text.addEventListener("keydown", (event) => { if (event.key === "Enter") save.click(); });
    setTimeout(() => text.focus());
    return [text, h("div", { class: "line" }, h("div", { class: "wa-cluster wa-gap-xs" }, save, h("wa-button", { appearance: "plain", onclick: back }, t("Annuler"))))];
  }

  function facts(home, title, about, all, rules) {
    const add = rows();
    const closed = () => add.replaceChildren(line("", null, h("wa-button", { size: "s", appearance: "outlined", onclick: () => add.replaceChildren(...writing(home, null, closed)) }, t("Ajouter"))));
    closed();
    return group(title, about,
      !all.length && h("p", { class: "about line" }, t("Rien pour l’instant.")),
      all.map((fact) => {
        const box = rows();
        const shown = () => box.replaceChildren(line(fact.text, null, rules && [
          h("wa-button", { size: "s", appearance: "outlined", "aria-label": `${t("Modifier")} : ${fact.text}`, onclick: () => box.replaceChildren(...writing(home, fact, shown)) }, t("Modifier")),
          h("wa-button", { size: "s", appearance: "outlined", variant: "danger", "aria-label": `${t("Effacer")} : ${fact.text}`, onclick: () => { if (confirm(t("Oublier « {fact} » ?", { fact: fact.text }))) edit(home, { change: "remove", id: fact.id }, t("Oublié")); } }, start("trash"), t("Effacer"))]));
        shown();
        return box;
      }),
      rules && all.length < MOST && add,
      rules && all.length > 1 && line(t("Tout oublier"), null, h("wa-button", { size: "s", appearance: "outlined", variant: "danger", onclick: () => { if (confirm(t("Tout effacer ? Impossible de revenir en arrière."))) edit(home, { change: "clear" }, t("Oublié")); } }, start("trash"), t("Tout effacer"))));
  }

  const show = async () => {
    const { home, mine, rules } = await api("GET", "/api/memory");
    lists.replaceChildren(...[
      mine && facts(false, t("Ta mémoire"), t("Personne d’autre ne la voit, pas même un administrateur."), mine, true),
      facts(true, t("Mémoire de la maison"), t("Tout le monde peut l’entendre, même sans ouvrir de profil."), home, rules),
    ].filter(Boolean));
    if (rules && mine && !guests.children.length) {
      guests.append(group(t("Invités"), null, toggle(["profiles", "guest_memory"], t("Sans profil ouvert, retenir pour la maison"), t("Éteint, Albert propose d’ouvrir un profil. Un invité ne peut jamais corriger ni effacer."))));
    }
  };
  root.append(h("p", { class: "about" }, t("Dis « retiens que… » ou « oublie que… ». Albert relit ces phrases à chaque demande : elles partent donc vers le modèle choisi, en ligne ou non.")), lists, guests);
  show().catch(fail);
}
