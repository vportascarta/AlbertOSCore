// Retour d'un service où l'on vient de se connecter.
import "/webawesome.js";
import { api, h, t, translate } from "/ui.js";

const box = document.querySelector("#task");

function end(title, text, back, model) {
  box.replaceChildren(h("h1", { class: "wa-heading-l" }, title), h("p", {}, text),
    back && h("wa-button", { href: model ? "/#/modele" : "/#/identifiants", variant: "brand" }, model ? t("Revenir aux réglages") : t("Revenir aux identifiants")));
}

async function finish() {
  // Le site renvoie après « # » ; un serveur de la maison, après « ? ».
  const given = new URLSearchParams(location.hash.slice(1) || location.search);
  history.replaceState(null, "", location.pathname);
  if (!given.get("code")) {
    end(t("Compte non relié"), given.get("error") === "access_denied" ? t("Tu as refusé, ou le service l’a fait.") : t("Le service n’a rien renvoyé d’utile. Recommence depuis AlbertOS."), true);
    return;
  }
  try {
    const { phone, model } = await api("POST", "/api/account", { state: given.get("state") ?? "", code: given.get("code") });
    end(t("Compte relié"), phone ? t("La suite est sur l’écran d’AlbertOS. Tu peux fermer cette page.") : model ? t("Albert s’en sert dès maintenant.") : t("Les applications que tu as choisies peuvent maintenant s’en servir."), !phone, model);
  } catch (error) { end(t("Compte non relié"), error.message, error.status !== 401); }
}

translate(document.body);
finish().finally(() => document.documentElement.classList.remove("wa-cloak"));
