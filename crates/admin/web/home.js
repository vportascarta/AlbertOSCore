// Accueil : ce qui attend la personne, puis toutes les pages, par grande entrée.
import { api, drawing, group, h, icon, line, say, t } from "/ui.js";

/** `sections` : celles du menu, avec les seules pages ouvertes à la personne. */
export function home(root, sections) {
  const waiting = h("div", { role: "status" }, h("wa-spinner", {}));
  const card = (section) => h("section", { class: "sheet door" },
    h("h2", {}, drawing(section.icon), h("span", {}, section.title)),
    h("ul", {}, section.pages.map((page) => h("li", {}, h("a", { class: "item", href: `#/${page.id}` }, drawing(page.icon), h("span", {}, page.title))))));
  root.append(waiting, h("div", { class: "doors" }, sections.map(card)));
  const draw = (all) => waiting.replaceChildren(all.length ? group(t("À faire"), null, all.map(({ page, inside, title, about, button, broken }) =>
    line([broken && icon("circle-exclamation", { label: t("En panne") }), title], about,
      h("wa-button", { size: "s", variant: broken ? "brand" : "neutral", appearance: broken ? "accent" : "outlined", "aria-label": `${button} : ${title}`, href: `#/${page}${inside ? `/${encodeURIComponent(inside)}` : ""}` }, button))))
    : group(t("À faire"), null, line(t("Tout est prêt"), t("Rien ne t’attend."), h("span", { class: "state success" }, t("Prêt")))));
  let seen = null;
  const look = async () => {
    const all = await api("GET", "/api/home");
    const now = JSON.stringify(all);
    if (now !== seen) draw(all);
    seen = now;
  };
  look().catch((error) => { waiting.replaceChildren(); say(error.message, true); });
  // Une panne peut arriver, ou finir, pendant qu'on regarde.
  const timer = setInterval(() => { if (!document.hidden && !waiting.contains(document.activeElement)) look().catch(() => {}); }, 10000);
  return () => clearInterval(timer);
}
