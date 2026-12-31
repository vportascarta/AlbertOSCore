// Page ouverte par un code QR : remplir ce que l'écran attend, et rien d'autre.
import "/webawesome.js";
import { api, h, t, translate, typed } from "/ui.js";

const box = document.querySelector("#task");

/** Remplace la page par un message, une fois tout fini. */
function end(title, text) {
  box.replaceChildren(h("h1", { class: "wa-heading-l" }, title), h("p", {}, text));
}

const closed = () => end(t("Ce code ne sert plus"), t("Sur l’écran d’AlbertOS, affiche un nouveau code, puis photographie-le."));

/** Un compte s'ouvre sur la page du service, qui ramène ensuite ici. */
function connect({ about, connect: { service, sign_up: signUp } }) {
  const error = h("p", { class: "error", role: "alert" });
  const button = h("wa-button", { variant: "brand", onclick: async () => {
    button.loading = true;
    error.textContent = "";
    try { location.href = (await api("POST", "/api/pass/account", {})).url; } catch (failure) {
      button.loading = false;
      if (failure.status === 401) closed();
      else error.textContent = failure.message;
    }
  } }, t("Continuer chez {service}", { service }));
  box.replaceChildren(h("h1", { class: "wa-heading-l" }, t("Relier un compte")), h("p", { class: "about" }, about), error, button,
    signUp && h("a", { href: signUp, target: "_blank", rel: "noopener noreferrer" }, t("Créer un compte {service}", { service })));
}

function draw(task) {
  if (task.connect) { connect(task); return; }
  const { title, about, fields } = task;
  const inputs = fields.map(({ label, hint, secret, kind, decimal, negative, optional }) => h("wa-input", {
    label, hint, required: !optional, autocomplete: "off", autocapitalize: "off", spellcheck: "false",
    ...(secret ? { type: "password", "password-toggle": "", autocomplete: "new-password" } : typed(kind, { decimal, negative })),
  }));
  const error = h("p", { class: "error", role: "alert" });
  const button = h("wa-button", { type: "submit", variant: "brand" }, t("Envoyer à l’écran"));
  const send = async (event) => {
    event.preventDefault();
    button.loading = true;
    error.textContent = "";
    try {
      await api("POST", "/api/pass/answer", { answers: inputs.map((input) => input.value ?? "") });
      end(t("C’est envoyé"), t("La suite est sur l’écran d’AlbertOS. Tu peux fermer cette page."));
    } catch (failure) {
      if (failure.status === 401) closed();
      else error.textContent = failure.message;
    } finally { button.loading = false; }
  };
  box.replaceChildren(h("form", { class: "wa-stack", onsubmit: send }, h("h1", { class: "wa-heading-l" }, title), about && h("p", { class: "about" }, about), inputs, error, button));
  // Un champ ne prend le focus qu'une fois dessiné.
  inputs[0]?.updateComplete?.then(() => inputs[0].focus());
}

async function open() {
  const ticket = location.hash.slice(1);
  // Le code a déjà servi : il n'a plus à rester dans l'historique du téléphone.
  if (ticket) history.replaceState(null, "", location.pathname);
  try {
    draw(ticket ? await api("POST", "/api/pass", { ticket }) : await api("GET", "/api/pass"));
  } catch (error) {
    if (error.status === 401) closed();
    else end("AlbertOS", error.message);
  }
}

translate(document.body);
open().finally(() => document.documentElement.classList.remove("wa-cloak"));
