// Listes d'un module, comme les trajets : le module les décrit, cette page les dessine.
// Chaque geste va droit au module, sans passer par le brouillon des réglages.
import { api, h, icon, start, t } from "/ui.js";

const empty = (item) => (item.kind === "many" ? item.default ?? [] : item.default ?? "");

/** Champ d'un formulaire ; `values` reçoit chaque frappe. */
function input(item, values, change) {
  const write = (value) => { values[item.key] = value; change(); };
  const value = values[item.key] ?? empty(item);
  if (item.kind === "many") return h("fieldset", { class: "many" }, h("legend", {}, item.label),
    h("div", { class: "wa-cluster" }, item.options.map((option) => h("label", {},
      h("input", { type: "checkbox", checked: value.includes(option.value), onchange: (event) => {
        const kept = new Set(values[item.key]);
        if (event.target.checked) kept.add(option.value); else kept.delete(option.value);
        write(item.options.map((known) => known.value).filter((known) => kept.has(known)));
      } }), option.label))),
    item.hint && h("p", { class: "about" }, item.hint));
  if (item.kind === "choice") return h("wa-select", { label: item.label, hint: item.hint, value, onchange: (event) => write(event.target.value) },
    item.options.map((option) => h("wa-option", { value: option.value }, option.label)));
  if (item.kind === "toggle") return h("wa-switch", { hint: item.hint, checked: value === "yes", onchange: (event) => write(event.target.checked ? "yes" : "no") }, item.label);
  // Un mot de passe gardé ne revient pas ici : la page sait seulement qu'il existe.
  if (item.kind === "secret") return h("wa-input", { label: item.label, hint: item.hint, type: "password", "password-toggle": true, autocomplete: "new-password", placeholder: item.kept ? t("Déjà enregistré ; laisse vide pour le garder") : "", value, oninput: (event) => write(event.target.value ?? "") });
  return h("wa-input", { label: item.label, hint: item.hint, type: { time: "time", url: "url" }[item.kind] ?? "text", required: Boolean(item.required), autocomplete: "off", value, oninput: (event) => write(event.target.value ?? "") });
}

/** Section d'une liste de module : ses éléments, puis le formulaire de celui qu'on change. */
export function list(id, described) {
  const path = `/api/modules/${encodeURIComponent(id)}/lists/${encodeURIComponent(described.name)}`;
  const box = h("div", { class: "wa-stack" });
  const problem = (error) => h("wa-callout", { variant: "danger", appearance: "outlined", size: "s", role: "alert" }, icon("circle-exclamation", { slot: "icon" }), error.message);

  const show = async () => {
    let items;
    try { items = await api("GET", path); } catch (error) {
      box.replaceChildren(problem(error), h("div", {}, h("wa-button", { size: "s", appearance: "outlined", onclick: show }, start("rotate-right"), t("Réessayer"))));
      return;
    }
    const message = h("div", { "aria-live": "polite" });
    const remove = async (item, trigger) => {
      if (!confirm(t("Retirer « {name} » ?", { name: item.title }))) return;
      trigger.loading = true;
      try { await api("POST", `${path}/delete`, { id: item.id }); await show(); } catch (error) { trigger.loading = false; message.replaceChildren(problem(error)); }
    };
    box.replaceChildren(...[
      described.hint && h("p", { class: "about" }, described.hint),
      items.length === 0 && h("p", {}, t("Rien pour l’instant.")),
      ...items.map((item) => h("div", { class: "option wa-split" },
        h("div", {}, h("strong", {}, item.title), item.detail && h("p", { class: "about" }, item.detail)),
        h("div", { class: "wa-cluster wa-gap-xs" },
          h("wa-button", { size: "s", appearance: "outlined", "aria-label": t("Modifier « {name} »", { name: item.title }), onclick: () => edit(item) }, t("Modifier")),
          h("wa-button", { size: "s", appearance: "plain", variant: "danger", "aria-label": t("Retirer « {name} »", { name: item.title }), onclick: (event) => remove(item, event.currentTarget) }, start("trash"), t("Retirer"))))),
      message,
      h("div", {}, h("wa-button", { variant: "brand", appearance: "outlined", onclick: () => edit(null) }, t("Ajouter"))),
    ].filter(Boolean));
  };

  const edit = (item) => {
    const values = structuredClone(item?.values ?? Object.fromEntries(described.fields.map((field) => [field.key, empty(field)])));
    // Ce que le module a compris ; toute frappe demande de vérifier de nouveau.
    let checked = null, turn = 0;
    const result = h("div", { class: "wa-stack", "aria-live": "polite" });
    const send = h("wa-button", { variant: "brand", type: "submit" });
    const settle = () => { send.textContent = checked ? t("Enregistrer") : t("Vérifier"); };
    const change = () => { turn += 1; if (checked) result.replaceChildren(); checked = null; settle(); };
    const submit = async (event) => {
      event.preventDefault();
      if (send.loading) return;
      const asked = turn;
      send.loading = true;
      try {
        if (checked) {
          await api("POST", `${path}/save`, { id: item?.id, values: checked });
          await show();
          return;
        }
        const { note, values: understood, fields = [] } = await api("POST", `${path}/check`, { id: item?.id, values });
        // La personne a continué d'écrire pendant la recherche.
        if (asked !== turn) return;
        checked = understood ?? values;
        result.replaceChildren(h("wa-callout", { variant: "success", appearance: "outlined", size: "s" }, icon("circle-check", { slot: "icon" }),
          h("div", {}, (note || t("Tout est bon.")).split("\n").map((line) => h("div", {}, line)), h("p", { class: "about" }, t("Enregistre si c’est bien ça, sinon corrige.")))),
          // Réglages que le module n'a pu proposer qu'après avoir joint l'appareil : les
          // changer ne demande pas de vérifier de nouveau.
          ...fields.map((field) => input(field, checked, () => {})));
      } catch (error) {
        if (asked === turn) result.replaceChildren(problem(error));
      } finally { send.loading = false; settle(); }
    };
    settle();
    box.replaceChildren(h("form", { class: "wa-stack", onsubmit: submit },
      h("h3", { class: "wa-heading-s" }, item ? t("Modifier « {name} »", { name: item.title }) : t("Ajouter")),
      described.fields.map((field) => input({ ...field, kept: item?.secrets?.includes(field.key) }, values, change)),
      result,
      h("div", { class: "wa-cluster wa-gap-xs" }, send, h("wa-button", { appearance: "plain", onclick: show }, t("Annuler")))));
    // Le champ se dessine juste après son ajout ; avant, il refuse le curseur.
    const first = box.querySelector("wa-input");
    first?.updateComplete.then(() => first.focus());
  };

  show();
  return box;
}
