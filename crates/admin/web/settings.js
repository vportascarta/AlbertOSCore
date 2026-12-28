// Pages de réglages. Elles modifient un brouillon ; rien ne change sur l'appareil
// avant « Enregistrer ».
import { languages, locale } from "/lang.js";
import { list } from "/lists.js";
import { api, every, h, heading, icon, lazy, say, start, t, tn } from "/ui.js";

let saved = null, draft = null, installed = [];
let notify = () => {};
// Vrai dans l'image complète, faux pour le programme lancé sur un ordinateur.
let os = true;
export const isOs = () => os;

export const watch = (listener) => { notify = listener; };
export const dirty = () => JSON.stringify(saved) !== JSON.stringify(draft);
export function discard() { draft = structuredClone(saved); notify(false); }

export async function load() {
  const [config, modules, now] = await Promise.all([api("GET", "/api/config"), api("GET", "/api/modules"), api("GET", "/api/device")]);
  os = now.mode === "os";
  installed = modules;
  const fresh = complete(config);
  // Garde un brouillon en cours si la session a expiré, sans défaire ce qui a changé sur
  // l'appareil entre-temps, comme un module accepté à l'écran.
  draft = structuredClone(draft ? merge(fresh, saved, draft) : fresh);
  saved = fresh;
  notify(dirty());
}

const plain = (value) => value !== null && typeof value === "object" && !Array.isArray(value);
/** Applique à `now` ce qui a changé entre `before` et `after`. */
function merge(now, before, after) {
  if (![now, before, after].every(plain)) return JSON.stringify(before) === JSON.stringify(after) ? now : after;
  const result = {};
  for (const key of new Set([...Object.keys(now), ...Object.keys(after)])) {
    const value = merge(now[key], before[key], after[key]);
    if (value !== undefined) result[key] = value;
  }
  return result;
}

/**
 * Relit la configuration en gardant les modifications en cours. À faire aussi quand un
 * module change : l'appareil cache les réglages d'un module qu'il n'arrive pas à lire.
 */
async function refresh() {
  const now = complete(await api("GET", "/api/config"));
  // La langue a changé sur l'appareil : relire toute la page, sauf un brouillon en cours.
  if (now.language !== saved.language && !dirty()) location.reload();
  // Une copie : un module qui vient d'arriver serait sinon le même objet des deux côtés, et le
  // régler ne se verrait pas comme un changement à enregistrer.
  draft = structuredClone(merge(now, saved, draft));
  saved = now;
  notify(dirty());
}

export async function apply() {
  // L'écran de l'appareil a pu changer un autre réglage entre-temps.
  await refresh();
  const config = await api("PUT", "/api/config", draft);
  const lost = forgotten(draft, config);
  // Laisse le temps aux modules de redémarrer avant de relire leur état.
  await new Promise((resolve) => setTimeout(resolve, 1200));
  installed = await api("GET", "/api/modules");
  saved = complete(await api("GET", "/api/config"));
  discard();
  return lost;
}

/** Langue enregistrée, qui est aussi celle de la page. */
export const languageOf = () => saved.language;

/** Vrai si l'appareil a effacé un secret gardé : il ne suit pas un changement d'adresse. */
function forgotten(sent, kept) {
  if (!plain(sent) || !plain(kept)) return false;
  if (sent.set === true) return kept.set === false;
  return Object.keys(sent).some((key) => forgotten(sent[key], kept[key]));
}

// Place accordée au départ à la base d'un module, en mégaoctets.
const STORAGE = 10;
/** Donne à chaque module installé une entrée complète, pour que l'approuver enregistre ce qui est affiché. */
function complete(config) {
  for (const { id, manifest } of installed) {
    const entry = (config.modules[id] ??= { enabled: false, approved: "", hosts: (manifest?.hosts ?? []).map(({ host }) => host), settings: {}, tools: {}, channels: {} });
    entry.channels ??= {};
    entry.storage ??= STORAGE;
    for (const setting of manifest?.settings ?? []) {
      entry.settings[setting.key] ??= setting.kind === "secret" ? { set: false } : setting.default;
    }
  }
  return config;
}

const get = (path) => path.reduce((value, key) => value?.[key], draft);
function set(path, value) {
  const keys = [...path];
  const last = keys.pop();
  keys.reduce((target, key) => target[key], draft)[last] = value;
  notify(dirty());
}

const SPACE = { read: (value) => String(value ?? STORAGE), write: (text) => Math.round(Math.min(1000, Math.max(1, Number(text) || STORAGE))) };
const PERCENT = { read: (value) => String(value ?? ""), write: (text) => Math.round(Math.min(100, Math.max(0, Number(text) || 0))) };
const LIST = { read: (value) => (value ?? []).join(", "), write: (text) => text.split(",").map((item) => item.trim()).filter(Boolean) };
const TEXT = { read: (value) => value ?? "", write: (text) => text };

function field(path, label, props = {}, format = TEXT) {
  const { tag = "wa-input", onchange, ...rest } = props;
  return h(tag, {
    label, ...rest, value: format.read(get(path)),
    oninput: (event) => set(path, format.write(event.target.value ?? "")),
    // Les espaces d'un copier-coller ne servent jamais ici.
    onchange: (event) => { if (typeof get(path) === "string") { event.target.value = get(path).trim(); set(path, get(path).trim()); } onchange?.(); },
  });
}

function choice(label, value, options, change, props = {}) {
  return h("wa-select", { label, ...props, value, onchange: (event) => change(event.target.value) },
    options.map(([key, text]) => h("wa-option", { value: key }, text)));
}

function toggle(path, label, hint, change) {
  return h("wa-switch", { checked: Boolean(get(path)), hint, onchange: (event) => { set(path, event.target.checked); change?.(); } }, label);
}

/** Oublie le secret gardé quand son adresse change : il ne doit pas partir ailleurs. */
function moved(path, before, secrets, draw) {
  return { onchange: () => {
    if (get(path) === before) return;
    for (const key of secrets) if (get(key)?.set) set(key, { set: false });
    draw();
  } };
}

/** Champ secret : la valeur enregistrée ne revient jamais de l'appareil, on peut la remplacer ou l'effacer. */
function secret(path, label, hint) {
  const box = h("div", {});
  const draw = (editing) => {
    const value = get(path);
    if (value?.set && !editing) {
      box.replaceChildren(h("div", { class: "secret" },
        h("span", { class: "secret-label" }, label),
        h("div", { class: "wa-cluster wa-gap-s" },
          h("span", { class: "wa-cluster wa-gap-xs" }, icon("lock"), t("Valeur enregistrée")),
          h("wa-button", { size: "s", appearance: "outlined", onclick: () => { draw(true); box.querySelector("wa-input").focus(); } }, t("Remplacer")),
          h("wa-button", { size: "s", appearance: "plain", variant: "danger", onclick: () => { set(path, ""); draw(true); } }, t("Effacer")))));
      return;
    }
    const kept = value?.set ? value : { set: false };
    box.replaceChildren(h("wa-input", {
      label, hint, type: "password", "password-toggle": "", autocomplete: "off", value: typeof value === "string" ? value : "",
      oninput: (event) => set(path, event.target.value ? event.target.value.trim() : kept),
    }));
  };
  draw(false);
  return box;
}

const group = (title, about, ...children) => h("wa-card", {}, h("div", { class: "wa-stack" },
  h("div", { class: "wa-stack wa-gap-2xs" }, h("h2", { class: "wa-heading-m" }, title), about && h("p", { class: "about" }, about)), ...children));

/** Remplit `root` et sait se redessiner quand un choix change les champs utiles. */
function live(root, build) {
  const draw = () => root.replaceChildren(...build(draw).filter(Boolean));
  draw();
}

const PROVIDERS = {
  ollama: { name: t("Ollama (local)"), kind: "open-ai", url: "http://localhost:11434/v1", model: "qwen3:8b" },
  claude: { name: "Claude", kind: "claude", url: "", model: "claude-opus-5-6", key: true },
  openai: { name: "OpenAI", kind: "open-ai", url: "https://api.openai.com/v1", model: "", key: true },
  openrouter: { name: "OpenRouter", kind: "open-ai", url: "https://openrouter.ai/api/v1", model: "", key: true },
  gemini: { name: "Gemini", kind: "open-ai", url: "https://generativelanguage.googleapis.com/v1beta/openai", model: "", key: true },
  other: { name: t("Autre service compatible OpenAI"), kind: "open-ai", url: "", model: "", key: true, address: true },
};
function provider(llm) {
  if (llm.kind === "claude") return "claude";
  const known = Object.entries(PROVIDERS).find(([, preset]) => preset.key && preset.url && preset.url === llm.url.replace(/\/+$/, ""));
  return known ? known[0] : /:11434(\/|$)/.test(llm.url) ? "ollama" : "other";
}

function model(root, path) {
  live(root, (draw) => {
    const llm = get(path);
    const name = provider(llm);
    const preset = PROVIDERS[name];
    return [
      choice(t("Fournisseur"), name, Object.entries(PROVIDERS).map(([key, { name: text }]) => [key, text]), (key) => {
        const next = PROVIDERS[key];
        // La clé d'un service ne doit pas partir chez un autre.
        set(path, { kind: next.kind, url: next.url, model: next.model, api_key: "" });
        draw();
      }),
      (name === "ollama" || preset.address) && field([...path, "url"], t("Adresse"), { placeholder: t("http://serveur:11434/v1"), inputmode: "url", ...moved([...path, "url"], llm.url, [[...path, "api_key"]], draw) }),
      field([...path, "model"], t("Modèle"), { placeholder: name === "ollama" ? "qwen3:8b" : "", hint: name === "ollama" ? t("Il doit savoir appeler des outils et être déjà téléchargé dans Ollama.") : undefined }),
      preset.key && secret([...path, "api_key"], t("Clé d’API")),
      preset.key && !preset.address && h("wa-callout", { variant: "warning", appearance: "outlined", size: "s" }, icon("globe", { slot: "icon" }), t("Tes demandes et les réponses des modules partiront vers ce service en ligne.")),
    ];
  });
  return root;
}

const stack = () => h("div", { class: "wa-stack" });

export function assistant(root) {
  live(root, (draw) => [
    heading(t("Assistant"), t("Le modèle qui comprend tes demandes et choisit les outils.")),
    group(t("Modèle principal"), null, model(stack(), ["llm"])),
    group(t("Modèle de repli"), t("Prend le relais si le modèle principal est en panne."),
      h("wa-switch", {
        checked: Boolean(draft.llm_fallback),
        onchange: (event) => {
          const { kind, url, model: name } = PROVIDERS.ollama;
          set(["llm_fallback"], event.target.checked ? (saved.llm_fallback ? structuredClone(saved.llm_fallback) : { kind, url, model: name, api_key: "" }) : null);
          draw();
        },
      }, t("Utiliser un modèle de repli")),
      draft.llm_fallback && model(stack(), ["llm_fallback"])),
    group(t("Comportement"), null,
      field(["instructions"], t("Consignes supplémentaires"), { tag: "wa-textarea", rows: 4, resize: "auto", placeholder: t("Tutoie-moi. Le chalet est à Tremblant."), hint: t("Ajoutées à celles d’AlbertOS à chaque demande.") })),
  ]);
}

/** Vrai pour une adresse de la maison, comme `is_local` dans l'appareil. */
function isHome(address) {
  let name;
  try { name = new URL(address.includes("://") ? address : `http://${address}`).hostname; } catch { return true; }
  if (/^\[(::1|f[cd]|fe[89ab])/.test(name) || /^(127|10|192\.168|169\.254|172\.(1[6-9]|2\d|3[01]))\.[\d.]+$/.test(name)) return true;
  return !/[.:]/.test(name) || /\.(local|lan|home\.arpa|localhost)$/.test(name);
}

const PROTOCOLS = [["wyoming", "Wyoming"], ["open-ai", t("API audio compatible OpenAI")]];

/** Réglages d'un serveur de transcription ou de synthèse, chez soi (`home`) ou en ligne. */
function speechServer(part, port, home, draw) {
  const { kind, address } = get([part]);
  const wyoming = kind === "wyoming";
  return [
    home && choice(t("Protocole"), kind, PROTOCOLS, (next) => { set([part], emptySpeech(next)); draw(); }),
    field([part, "address"], t("Adresse"), { placeholder: wyoming ? t("serveur:{port}", { port }) : home ? t("http://serveur:8000/v1") : "https://api.openai.com/v1", ...moved([part, "address"], address, [[part, "api_key"]], draw) }),
    !wyoming && field([part, "model"], t("Modèle"), { placeholder: part === "stt" ? "gpt-4o-mini-transcribe" : "gpt-4o-mini-tts" }),
    part === "tts" && field([part, "voice"], t("Voix"), { placeholder: wyoming ? t("fr_FR-siwis-medium") : "alloy", hint: wyoming ? t("Vide, le service choisit sa voix par défaut.") : undefined }),
    !wyoming && secret([part, "api_key"], t("Clé d’API")),
  ];
}

const emptySpeech = (kind, address = "") => ({ kind, address, model: "", voice: "", api_key: "" });
const newSpeech = (place) => place === "online" ? emptySpeech("open-ai", "https://api.openai.com/v1") : emptySpeech("wyoming");

/** Réglages d'openWakeWord sur un serveur. */
const wakeServer = () => [
  field(["wake", "address"], t("Adresse d’openWakeWord"), { placeholder: t("serveur:10400") }),
  field(["wake", "names"], t("Mots écoutés"), { placeholder: "ok_nabu, hey_jarvis", hint: t("Séparés par des virgules. Vide, tous ceux du service.") }, LIST),
];

const tab = (name, title, ...children) => [
  h("wa-tab", { panel: name }, title),
  h("wa-tab-panel", { name }, h("div", { class: "wa-stack" }, ...children)),
];

const LANGUAGES = { fr: t("français"), en: t("anglais"), es: t("espagnol"), it: t("italien"), pt: t("portugais") };

/** Un modèle de l'appareil : sa licence, son installation et de quoi l'effacer. */
function modelLine(model, chosen, redraw) {
  const size = megabytes.format(model.size / 1e6);
  const about = [LANGUAGES[model.language] ?? model.language, model.own && t("ajouté par toi"), size, model.license].filter(Boolean).join(" · ");
  const act = (method) => async (event) => {
    event.currentTarget.loading = true;
    try { await api(method, `/api/voice/${encodeURIComponent(model.id)}`); } catch (error) { say(error.message, true); }
    if (method === "DELETE") await refresh();
    await redraw();
  };
  const button = (label, method, name) => h("wa-button", { size: "s", appearance: "outlined", onclick: act(method) }, start(name), label);
  const percent = Math.floor((model.progress ?? 0) * 100);
  return h("div", { class: "option wa-stack wa-gap-s" },
    h("div", { class: "wa-split" },
      h("div", {}, h("strong", {}, model.name), " ", chosen && h("wa-badge", { variant: "success", appearance: "filled" }, t("Choisi")), h("p", { class: "about" }, about),
        model.about && h("p", { class: "about" }, h("a", { href: model.about, target: "_blank", rel: "noreferrer" }, t("Auteurs et licence")))),
      model.state === "installed" ? button(t("Supprimer"), "DELETE", "trash")
        : model.state === "downloading" ? button(t("Arrêter"), "DELETE", "xmark")
          : button(model.state === "failed" ? t("Reprendre") : t("Télécharger"), "POST", "download")),
    model.state === "downloading" && h("progress", { value: percent, max: 100, "aria-label": model.name }),
    model.state === "downloading" && h("p", { class: "about", role: "status" }, percent >= 100 ? t("Vérification du fichier, encore un instant") : t("Téléchargement : {percent} % de {size}. Tu peux quitter cette page.", { percent, size })),
    model.state === "failed" && h("wa-callout", { variant: "danger", appearance: "outlined", size: "s" }, model.message));
}

const PLACES = {
  device: [t("Dans cet appareil"), t("Le travail se fait ici, sans serveur, et rien n’en sort. Il faut télécharger un modèle.")],
  home: [t("Sur ton réseau"), t("Un ordinateur de la maison fait le travail. Rien ne sort de chez toi.")],
  online: [t("En ligne"), t("Un service sur Internet, souvent payant.")],
  off: [t("Désactivé"), ""],
};
// Endroit choisi dans la page, et serveur de chaque endroit : y revenir garde ce qui est saisi.
const places = new Map(), servers = new Map();

/** Les endroits possibles, chacun avec ce qu'il implique. */
function placePicker(use, now, change) {
  return h("fieldset", { class: "places" }, h("legend", {}, t("Où se fait le travail")),
    use.places.map((place) => h("label", { class: "place" },
      h("input", { type: "radio", name: `place-${use.server}`, value: place, checked: place === now, onchange: () => change(place) }),
      h("span", {}, h("strong", {}, PLACES[place][0]), h("span", { class: "about" }, [PLACES[place][1], use.about[place]].filter(Boolean).join(" "))))));
}

/**
 * Un usage de la voix : d'abord l'endroit où il se fait, puis les seuls réglages de cet
 * endroit. `use` : son nom dans les réglages de l'appareil (`own`) et du serveur (`server`),
 * ses modèles (`kind`), ses endroits (`places`) et ce qu'ils changent (`about`), un serveur
 * vierge (`fresh`), ses champs (`fields`), et ce qui s'ajoute (`more`).
 */
function engine(stops, use) {
  const root = stack();
  let models = [];
  const chosen = () => get(["local", use.own]);
  const where = () => {
    if (chosen()) return "device";
    const { address, kind } = get([use.server]);
    if (address) return places.get(use.server) ?? (kind === "open-ai" && !isHome(address) ? "online" : "home");
    return places.get(use.server) ?? "off";
  };
  const change = (place) => {
    const before = where();
    if (place === "device") {
      const best = (list) => list.find(({ language }) => language === languageOf()) ?? list[0];
      const model = best(models.filter(({ state }) => state === "installed")) ?? best(models);
      if (!model) { say(t("Aucun modèle n’est proposé pour l’instant."), true); return draw(); }
      // L'adresse du serveur reste : il sert pendant le téléchargement.
      set(["local", use.own], model.id);
      places.delete(use.server);
      return draw();
    }
    // Du modèle de l'appareil, on revient au serveur qu'il remplaçait.
    if (before === "device") {
      set(["local", use.own], "");
      places.delete(use.server);
    }
    const now = where();
    if (now !== place) {
      servers.set(`${use.server} ${now}`, structuredClone(get([use.server])));
      set([use.server], structuredClone(servers.get(`${use.server} ${place}`)) ?? { ...get([use.server]), ...use.fresh(place) });
    }
    places.set(use.server, place);
    draw();
  };
  const redraw = async () => {
    try { models = (await api("GET", "/api/voice")).filter((model) => model.kind === use.kind); } finally { draw(); }
  };
  const device = () => {
    const now = chosen();
    const missing = models.some(({ id, state }) => id === now && state !== "installed");
    const hint = !missing ? t("Il reste en mémoire pour répondre vite.")
      : get([use.server, "address"]) ? t("Il se télécharge à l’enregistrement. En attendant, ton serveur sert encore.") : t("Il se télécharge à l’enregistrement.");
    return choice(use.label, now, models.map(({ id, name, language }) => [id, language ? `${name} (${LANGUAGES[language] ?? language})` : name]), (id) => { set(["local", use.own], id); draw(); }, { hint });
  };
  const draw = () => {
    const focused = root.querySelector("input[type=radio]:focus");
    const place = where(), now = chosen();
    // Ailleurs, les modèles déjà installés restent visibles, pour libérer leur place.
    const shown = models.filter(({ id, state }) => id === now || state !== "absent").sort((a, b) => (b.id === now) - (a.id === now));
    root.replaceChildren(...[
      placePicker(use, place, change),
      ...(place === "device" ? [device()] : place === "off" ? [] : use.fields(place === "home", draw)),
      ...shown.map((model) => modelLine(model, model.id === now, redraw)),
      ...(use.more?.(place, redraw) ?? []),
    ].filter(Boolean));
    if (focused) root.querySelector("input[type=radio]:checked")?.focus();
  };
  const load = () => redraw().catch((error) => say(error.message, true));
  load();
  // L'avancement se lit en direct, sans déranger un champ en cours de saisie.
  stops.push(every(1500, () => { if (models.some(({ state }) => state === "downloading") && !root.contains(document.activeElement?.closest("wa-input, wa-select"))) return load(); }));
  return root;
}

/** Ajoute un mot de réveil fait ailleurs, avec le texte à montrer. */
function ownWord(redraw) {
  const text = h("wa-input", { label: t("Texte à afficher"), placeholder: t("OK Albert"), maxlength: 40 });
  const file = h("input", {
    type: "file", accept: ".onnx", hidden: true,
    onchange: async () => {
      const [chosenFile] = file.files;
      file.value = "";
      if (!chosenFile) return;
      button.loading = true;
      try {
        const { id } = await api("PUT", `/api/voice/words/${encodeURIComponent(text.value.trim())}`, chosenFile);
        await refresh();
        set(["local", "word"], id);
        await redraw();
        say(t("Mot ajouté. Enregistre pour l’utiliser."));
      } catch (error) { say(error.message, true); } finally { button.loading = false; }
    },
  });
  const button = h("wa-button", { appearance: "outlined", onclick: () => { if (text.value.trim()) file.click(); else say(t("Écris d’abord le texte à afficher."), true); } }, start("upload"), t("Ajouter un fichier .onnx"));
  return lazy(t("Ajouter ton propre mot de réveil"), () => h("div", { class: "wa-stack" }, h("p", { class: "about" }, t("Un modèle openWakeWord entraîné ailleurs. Le texte est montré sur l’écran à la place du nom du fichier.")), text, file, button));
}

export function voice(root) {
  const stops = [];
  const devices = h("div", { class: "wa-stack" });
  const offer = (part, label, known) => {
    const current = get(["audio", part]) || "default";
    const options = known.some(([id]) => id === current) ? known : [...known, [current, t("{current} (absent)", { current })]];
    return choice(label, current, options, (value) => set(["audio", part], value));
  };
  // La sortie de la musique ne se choisit que si elle est à part.
  const music = h("div", { class: "wa-stack" });
  const drawMusic = (outputs) => music.replaceChildren(...[
    toggle(["audio", "music_apart"], t("Autre sortie pour la musique"), t("La voix et les notifications restent sur le haut-parleur principal."), () => {
      if (get(["audio", "music_apart"]) && !get(["audio", "music_output"])) set(["audio", "music_output"], "default");
      drawMusic(outputs);
    }),
    get(["audio", "music_apart"]) && offer("music_output", t("Haut-parleur de la musique"), outputs),
  ].filter(Boolean));
  const line = (inputs) => [
    choice(t("Entrée ligne"), get(["audio", "line_input"]), [["", t("Aucune")], ...inputs.filter(([id]) => id !== "default" && id !== get(["audio", "input"]))], (id) => set(["audio", "line_input"], id), { hint: t("Une platine ou un téléviseur, à choisir ensuite dans la page Média.") }),
    field(["audio", "line_name"], t("Nom de l’entrée ligne"), { maxlength: 40, placeholder: t("Platine") }),
  ];
  api("GET", "/api/device").then(({ inputs, outputs }) => { drawMusic(outputs); devices.replaceChildren(
    offer("output", t("Haut-parleur"), outputs),
    field(["audio", "output_volume"], t("Volume général"), { type: "number", min: 20, max: 100, step: 5, hint: t("En pourcentage, 20 au moins pour que les minuteurs s’entendent.") }, PERCENT),
    field(["audio", "voice_volume"], t("Voix d’Albert"), { type: "number", min: 0, max: 100, step: 5, hint: t("Part du volume général, en pourcentage.") }, PERCENT),
    field(["audio", "notice_volume"], t("Notifications"), { type: "number", min: 0, max: 100, step: 5, hint: t("Un minuteur s’entend toujours, même à zéro.") }, PERCENT),
    field(["audio", "music_volume"], t("Musique"), { type: "number", min: 0, max: 100, step: 5, hint: t("Elle baisse seule quand Albert écoute ou parle.") }, PERCENT),
    music,
    offer("input", t("Micro"), inputs),
    field(["audio", "input_volume"], t("Sensibilité du micro"), { type: "number", min: 0, max: 100, step: 5, hint: t("En pourcentage. 50 garde le son tel qu’il arrive.") }, PERCENT),
    ...line(inputs),
    h("p", { class: "about" }, t("Pour les essayer, ouvre Réglages > Son sur l’écran."))); }).catch((error) => say(error.message, true));
  root.append(
    heading(t("Voix"), t("Dans l’appareil, par un serveur de ton réseau, ou par un service en ligne.")),
    h("wa-tab-group", {},
      tab("stt", t("Transcription"), h("p", { class: "about" }, t("Transforme ta parole en texte.")),
        engine(stops, {
          own: "speech", kind: "speech", server: "stt", label: t("Modèle"), places: Object.keys(PLACES), fresh: newSpeech,
          about: { online: t("Ta parole lui est envoyée."), off: t("Le bouton pour parler ne marche plus : tu écris.") },
          fields: (home, draw) => speechServer("stt", 10300, home, draw),
        })),
      tab("tts", t("Synthèse"), h("p", { class: "about" }, t("Lit les réponses à voix haute.")),
        engine(stops, {
          own: "voice", kind: "voice", server: "tts", label: t("Voix"), places: Object.keys(PLACES), fresh: newSpeech,
          about: { online: t("Le texte des réponses lui est envoyé."), off: t("Les réponses restent écrites à l’écran.") },
          fields: (home, draw) => speechServer("tts", 10200, home, draw),
        })),
      tab("wake", t("Mot de réveil"), h("p", { class: "about" }, t("Ouvre le micro sans toucher l’écran. L’écoute reste chez toi.")),
        engine(stops, {
          own: "word", kind: "word", server: "wake", label: t("Mot de réveil"), places: ["device", "home", "off"], fresh: () => ({ address: "", names: [] }),
          about: { off: t("Seul le bouton ouvre le micro.") }, fields: wakeServer,
          more: (place, redraw) => [
            place !== "off" && toggle(["wake", "paused"], t("Ne pas écouter le mot de réveil"), t("Le micro ne s’ouvre alors qu’avec le bouton. Aussi sur l’écran, à côté du visage.")),
            place === "device" && ownWord(redraw),
          ],
        })),
      tab("sound", t("Micro et haut-parleur"), h("p", { class: "about" }, t("Choisis ceux de l’appareil, pas de ce navigateur.")),
        devices)));
  return () => stops.forEach((stop) => stop());
}

const STATES = {
  loading: ["neutral", t("Lecture en cours")],
  waiting: ["warning", t("À autoriser")],
  running: ["success", t("En marche")],
  failed: ["danger", t("En panne")],
};

const MODES = [["free", t("Libre")], ["ask", t("Demander à l’écran")], ["off", t("Désactivé")]];

/** Champ d'un réglage de module, selon sa nature. */
function setting(id, item, settings, draw) {
  const at = ["modules", id, "settings", item.key];
  if (item.kind === "secret") return secret(at, item.label);
  if (item.kind === "choice") return choice(item.label, get(at) || item.default, item.options.map(({ value, label }) => [value, label]), (value) => set(at, value), { hint: item.hint });
  if (item.kind === "toggle") return h("wa-switch", { hint: item.hint, checked: (get(at) || item.default) === "yes", onchange: (event) => set(at, event.target.checked ? "yes" : "no") }, item.label);
  const secrets = settings.filter(({ kind }) => kind === "secret").map(({ key }) => ["modules", id, "settings", key]);
  return field(at, item.label, { placeholder: item.default, hint: item.hint, ...(item.kind === "url" ? { inputmode: "url", hint: t("Le module pourra joindre cette adresse. En changer efface le jeton enregistré."), ...moved(at, get(at), secrets, draw) } : {}) });
}

/** Hôtes que le module demande, un interrupteur chacun, puis ceux ajoutés à la main. */
function hosts(id, asked) {
  const at = ["modules", id, "hosts"];
  const known = asked.map(({ host }) => host);
  const extra = { read: () => get(at).filter((host) => !known.includes(host)).join(", "), write: (text) => [...get(at).filter((host) => known.includes(host)), ...LIST.write(text)] };
  return h("div", { class: "wa-stack wa-gap-s" },
    h("h3", { class: "wa-heading-s" }, t("Réseau")),
    asked.length > 0 ? asked.map((access) => [access, access.host]).map(([access, host]) => h("wa-switch", {
      checked: get(at).includes(host), hint: [warning(access), access.why || t("Le module ne dit pas à quoi sert cette adresse.")].filter(Boolean).join(" "),
      onchange: (event) => set(at, event.target.checked ? [...get(at), host] : get(at).filter((other) => other !== host)),
    }, `${place(access)}${access.means.length === 1 ? ` · ${access.means[0]}` : ""}`)) : h("p", { class: "about" }, t("Ce module ne demande aucune adresse fixe.")),
    field(at, t("Autres hôtes permis"), { placeholder: t("api.exemple.ca, serveur:8123"), hint: t("Séparés par des virgules. Tout le reste est bloqué.") }, extra));
}

function tool(id, item, settings, draw) {
  const at = ["modules", id, "tools"];
  const mode = get(at)[item.name] ?? item.mode;
  return h("div", { class: "option wa-stack wa-gap-s" },
    h("div", {}, h("strong", {}, item.title || item.name), h("p", { class: "about" }, item.description)),
    choice(t("Quand l’assistant l’utilise"), mode, MODES, (value) => { set(at, { ...get(at), [item.name]: value }); draw(); }),
    mode !== "off" && settings.filter((other) => other.tool === item.name).map((other) => setting(id, other, settings, draw)));
}

const CHANNELS = [["show", t("Afficher et sonner")], ["silent", t("Garder en silence")], ["analyze", t("Analyser avec l’assistant")], ["off", t("Ne rien montrer")]];

/** Une sorte de notification du module, et ce que l'on en fait. */
function channel(id, item, draw) {
  const at = ["modules", id, "channels"];
  const chosen = get(at)[item.name] ?? { mode: item.mode === "analyze" ? "show" : item.mode, prompt: "", tools: false };
  const change = (part) => set(at, { ...get(at), [item.name]: { ...chosen, ...get(at)[item.name], ...part } });
  return h("div", { class: "option wa-stack wa-gap-s" },
    h("div", {}, h("strong", {}, item.title || item.name), item.description && h("p", { class: "about" }, item.description)),
    choice(t("Quand elle arrive"), chosen.mode, CHANNELS, (mode) => { change({ mode }); draw(); }),
    chosen.mode === "analyze" && h("wa-textarea", {
      label: t("Ce que l’assistant doit en faire"), rows: 3, resize: "auto", value: chosen.prompt,
      placeholder: item.prompt || t("Résume, et dis-moi si je dois agir. Ignore les publicités."),
      hint: t("Il ne t’affiche que ce qui mérite ton attention, 12 analyses par heure au plus. Chacune utilise ton modèle."),
      oninput: (event) => change({ prompt: event.target.value }),
    }),
    chosen.mode === "analyze" && h("wa-switch", {
      checked: chosen.tools, onchange: (event) => change({ tools: event.target.checked }),
      hint: t("Laisse-le désactivé si le texte vient de n’importe qui, comme un courriel : un message piégé pourrait faire agir l’assistant."),
    }, t("Permettre d’utiliser les outils")));
}

/** Données gardées par un module : place accordée, place prise, et de quoi tout effacer. */
function storage(id, name, used, erase) {
  const spent = megabytes.format(used / 1e6);
  return h("div", { class: "wa-stack wa-gap-s" },
    h("h3", { class: "wa-heading-s" }, t("Données")),
    field(["modules", id, "storage"], t("Place accordée, en Mo"), { type: "number", min: "1", max: "1000", step: "1", hint: t("De 1 à 1000. Une limite plus basse que la place déjà prise garde les données, et refuse d’en ajouter.") }, SPACE),
    h("p", { class: "about" }, used ? t("{spent} utilisés. Seul ce module lit ces données.", { spent }) : t("Rien de gardé pour l’instant.")),
    used > 0 && h("div", {}, h("wa-button", { size: "s", appearance: "outlined", variant: "danger", onclick: (event) => erase(id, name, event.currentTarget) }, start("eraser"), t("Effacer ses données"))));
}

/** Contrat d'un module : dit s'il est pris en charge, et sinon quoi mettre à jour. */
function contractLine(contract) {
  if (!contract) return null;
  const { name, support } = contract;
  return support === "supported" ? h("p", { class: "about" }, t("API {name}, prise en charge.", { name }))
    : h("p", { class: "about" }, h("wa-badge", { variant: "danger", appearance: "filled" }, t("Non pris en charge")), " ",
      support === "outdated" ? t("API {name} : installe une nouvelle version de ce module.", { name }) : t("API {name} : mets d’abord AlbertOS à jour.", { name }));
}

// Ce qui est déplié, par module : la page se redessine sans le refermer.
const unfolded = new Map();
/** Adresse d'une règle, sans ses moyens. */
const place = ({ host, width }) => ({ secure: t("tout Internet, chiffré"), clear: t("tout Internet, non chiffré") }[width] ?? host.split(" ")[0]);
/** Ce qu'une règle large permet, dit avant l'accord ; rien pour un hôte et un port. */
function warning({ host, width, means }) {
  const free = means.some((name) => name !== "media");
  if (width === "device") return t("Ce module pourra joindre tous les services de {host}.", { host: host.split(":*")[0] });
  if (width === "secure") return free ? t("Ce module pourra envoyer ce qu’il sait à n’importe quel site d’Internet.") : t("Ce module pourra jouer un média de n’importe quel site d’Internet, et glisser quelques données dans son adresse.");
  if (width === "clear") return free ? t("Ce module pourra envoyer ce qu’il sait à n’importe quel site d’Internet, sans chiffrement : le réseau peut le lire ou le changer.") : t("Ce module pourra jouer un média non chiffré de n’importe quel site d’Internet : le réseau peut le lire ou le changer.");
  return null;
}

/** `next` : fiche plus récente du magasin, à installer par `install`. */
function moduleCard({ id, state, error, manifest, digest, used, contract }, next, { remove, erase, install }) {
  const at = ["modules", id];
  const { settings = [], tools = [], hosts: asked = [], channels = [], lists = [] } = manifest ?? {};
  const body = stack();
  const badge = h("wa-badge", { appearance: "filled" });
  // D'un module qu'il ne lit pas, l'appareil ne sait rien de plus que le contrat.
  const unread = contract && contract.support !== "supported";
  // Repliées au départ ; un choix redessine la carte, sans refermer ce qui est ouvert.
  if (!unfolded.has(id)) unfolded.set(id, new Set());
  const opened = unfolded.get(id);
  const section = (key, summary, build) => {
    const box = lazy(summary, build, { open: opened.has(key) });
    // Les listes de choix à l'intérieur envoient les mêmes événements.
    box.addEventListener("wa-show", (event) => event.target === box && opened.add(key));
    box.addEventListener("wa-hide", (event) => event.target === box && opened.delete(key));
    return box;
  };
  live(body, (draw) => {
    const entry = get(at);
    const enabled = entry.enabled && entry.approved === digest;
    const [variant, text] = enabled && state === "waiting" ? ["brand", t("À enregistrer")] : STATES[state];
    badge.variant = variant;
    badge.textContent = text;
    if (unread) return [];
    // Ce qu'on vient d'autoriser est souvent à régler.
    const approve = () => {
      // Comme à l'écran, accepter une version permet les adresses qu'elle vient d'annoncer.
      // Rallumer la même garde celles que la personne a choisies.
      if (entry.approved !== digest) entry.hosts = [...new Set([...entry.hosts, ...asked.map(({ host }) => host)])];
      entry.enabled = true;
      set([...at, "approved"], digest);
      opened.add("config");
      draw();
    };
    if (!enabled) return [
      entry.approved && entry.enabled && h("wa-callout", { variant: "warning", appearance: "outlined", size: "s" }, icon("circle-exclamation", { slot: "icon" }), used ? t("Le fichier de ce module a changé. La nouvelle version attend ton accord. Elle retrouvera tes réglages et les données déjà gardées : n’accepte que si tu sais d’où vient ce fichier.") : t("Le fichier de ce module a changé. La nouvelle version attend ton accord.")),
      h("h3", { class: "wa-heading-s" }, t("Ce module demande")),
      h("ul", { class: "asks" },
        h("li", {}, icon("globe"), asked.length ? t("à joindre {hosts}", { hosts: asked.map((access) => (access.why ? `${place(access)} (${access.why.toLowerCase()})` : place(access))).join(", ") }) : t("aucune adresse fixe")),
        ...asked.map(warning).filter(Boolean).map((text) => h("li", {}, icon("triangle-exclamation"), h("strong", {}, text))),
        manifest?.media?.open && h("li", {}, icon("play"), t("à ouvrir des médias dans la page Média, quand tu le demandes")),
        manifest?.media?.source && h("li", {}, icon("music"), t("à proposer des médias : {title}", manifest.media.source)),
        (settings.some(({ kind }) => kind === "url") || lists.some(({ fields }) => fields.some(({ kind }) => kind === "url"))) && h("li", {}, icon("globe"), t("à joindre l’adresse que tu saisiras")),
        manifest?.database && h("li", {}, icon("cubes"), t("à garder des données sur l’appareil, {storage} Mo au plus", { storage: entry.storage })),
        channels.length > 0 && h("li", {}, icon("comments"), t("à t’envoyer des notifications : {names}", { names: channels.map((item) => item.title || item.name).join(", ") })),
        h("li", {}, icon("wrench"), tools.length ? tn(tools.length, "à offrir {n} outil à l’assistant : {names}", "à offrir {n} outils à l’assistant : {names}", { names: tools.map((item) => item.title || item.name).join(", ") }) : t("aucun outil"))),
      manifest && h("div", {}, h("wa-button", { variant: "brand", onclick: approve }, start("check"), entry.approved && entry.enabled ? t("Accepter cette version") : t("Autoriser ce module"))),
    ];
    // Une liste se règle dans un module en marche, et s'enregistre d'elle-même.
    return [...(state === "running" ? lists.map((item) => section(`list-${item.name}`, item.title, () => list(id, item))) : []), section("config", t("Réglages et permissions"), () => h("div", { class: "wa-stack" }, ...[
      h("wa-switch", { checked: true, hint: t("Il peut joindre les adresses permises et offrir ses outils à l’assistant."), onchange: () => { set([...at, "enabled"], false); draw(); } }, t("Autoriser ce module")),
      settings.filter((item) => !tools.some(({ name }) => name === item.tool)).map((item) => setting(id, item, settings, draw)),
      hosts(id, asked),
      manifest?.database && storage(id, manifest.name, used, erase),
      channels.length > 0 && section("channels", tn(channels.length, "{n} sorte de notification", "{n} sortes de notifications"),
        () => h("div", { class: "wa-stack" }, channels.map((item) => channel(id, item, draw)))),
      tools.length > 0 && section("tools", tn(tools.length, "{n} outil offert à l’assistant", "{n} outils offerts à l’assistant"),
        () => h("div", { class: "wa-stack" }, tools.map((item) => tool(id, item, settings, draw)))),
    ].flat().filter(Boolean)))];
  });
  return h("wa-card", {}, h("div", { class: "wa-stack" },
    h("div", { class: "wa-stack wa-gap-2xs" },
      h("div", { class: "wa-split" },
        h("h2", { class: "wa-heading-m" }, manifest?.name ?? next?.name ?? id),
        badge),
      h("p", { class: "about" }, [manifest?.description?.replace(/\.$/, ""), manifest?.id, manifest?.version && t("Version {version}", { version: manifest.version })].filter(Boolean).join(" · ")),
      contractLine(contract)),
    error && !unread && h("wa-callout", { variant: "danger", appearance: "outlined", size: "s" }, icon("circle-exclamation", { slot: "icon" }), error),
    next && h("div", { class: "wa-split" }, h("p", {}, t("Version {version} disponible", next)),
      h("wa-button", { size: "s", variant: "brand", onclick: (event) => install(next, event.currentTarget) }, start("download"), t("Mettre à jour"))),
    body,
    h("div", { class: "wa-cluster wa-gap-xs" },
      h("wa-button", { size: "s", appearance: "plain", href: `#/journal?source=${encodeURIComponent(id)}` }, start("list-ul"), t("Voir ses échanges")),
      h("wa-button", { size: "s", appearance: "plain", variant: "danger", onclick: (event) => remove(id, manifest?.name ?? id, event.currentTarget) }, start("trash"), t("Retirer ce module")))));
}

/** Compare deux versions comme 0.10.0 et 0.9.2. */
const compare = (one, other) => one.localeCompare(other, "en", { numeric: true });
const megabytes = new Intl.NumberFormat(locale, { style: "unit", unit: "megabyte", maximumFractionDigits: 1 });

const isSame = ({ identity }, item) => identity === item.id;
const isNewer = (known, item) => compare(item.version, known.manifest?.version ?? "") > 0;

/** Un module du magasin : à installer, à mettre à jour, ou déjà là. */
function offer(item, install) {
  const known = installed.find((module) => isSame(module, item));
  const newer = known && isNewer(known, item);
  const about = [item.id, t("Version {version}", item), megabytes.format(item.size / 1e6), known && !newer && t("Installé")].filter(Boolean).join(" · ");
  return h("div", { class: "option wa-stack wa-gap-s" },
    h("div", { class: "wa-split" },
      h("div", {}, h("strong", {}, item.name), " ", item.signed ? h("wa-badge", { variant: "success", appearance: "filled" }, t("Signé par AlbertOS")) : h("wa-badge", { variant: "neutral", appearance: "outlined" }, t("Non signé")), h("p", { class: "about" }, item.description), h("p", { class: "about" }, about)),
      item.contract.support === "supported" && (!known || newer) && h("wa-button", { variant: newer ? "brand" : "neutral", appearance: newer ? "accent" : "outlined", onclick: (event) => install(item, event.currentTarget) },
        start("download"), newer ? t("Mettre à jour") : t("Installer"))),
    contractLine(item.contract),
    newer && item.notes.length > 0 && h("ul", {}, item.notes.map((note) => h("li", {}, note))));
}

export function modules(root) {
  const added = async ({ updated }) => {
    // L'appareil compile le module avant de le décrire.
    await new Promise((resolve) => setTimeout(resolve, 2500));
    installed = await api("GET", "/api/modules");
    await refresh();
    draw();
    say(updated ? t("Module mis à jour, avec ses réglages. Accepte cette version pour la démarrer.") : t("Module installé. Autorise-le pour le démarrer."));
  };
  const file = h("input", {
    type: "file", accept: ".wasm", hidden: true,
    onchange: async () => {
      const [chosenFile] = file.files;
      file.value = "";
      if (!chosenFile) return;
      button.loading = true;
      try {
        await added(await api("PUT", `/api/modules/${encodeURIComponent(chosenFile.name.replace(/\.wasm$/i, ""))}`, chosenFile));
      } catch (error) { say(error.message, true); } finally { button.loading = false; }
    },
  });
  const button = h("wa-button", { appearance: "outlined", onclick: () => file.click() }, start("upload"), t("Installer un module"));
  const list = stack();
  const remove = async (id, name, trigger) => {
    if (!confirm(t("Retirer {name} ? Ses réglages, ses secrets, ses permissions et ses données seront effacés. Impossible de revenir en arrière.", { name }))) return;
    trigger.loading = true;
    try {
      await api("DELETE", `/api/modules/${encodeURIComponent(id)}`);
      // Un changement en cours sur ce module ne doit pas le remettre dans la configuration.
      for (const config of [saved, draft]) { delete config.modules[id]; delete config.display.hidden[id]; }
      installed = await api("GET", "/api/modules");
      await refresh();
      draw();
      button.focus();
      say(t("Module retiré."));
    } catch (error) { trigger.loading = false; say(error.message, true); }
  };
  const erase = async (id, name, trigger) => {
    if (!confirm(t("Effacer les données de {name} ? Ses réglages restent. Impossible de revenir en arrière.", { name }))) return;
    trigger.loading = true;
    try {
      await api("DELETE", `/api/modules/${encodeURIComponent(id)}/data`);
      installed = await api("GET", "/api/modules");
      draw();
      say(t("Données effacées. Le module redémarre."));
    } catch (error) { trigger.loading = false; say(error.message, true); }
  };
  const shop = h("div", { class: "wa-stack" });
  let offered = null, trouble = "";
  const install = async (item, trigger) => {
    trigger.loading = true;
    try { await added(await api("POST", `/api/store/${encodeURIComponent(item.id)}`)); } catch (error) { trigger.loading = false; say(error.message, true); }
  };
  const visit = async () => {
    offered = null;
    trouble = "";
    drawShop();
    try { offered = await api("GET", "/api/store"); } catch (error) { trouble = error.message; }
    drawShop();
    // Les cartes disent aussi ce qui peut être mis à jour.
    if (!list.contains(document.activeElement)) drawList();
  };
  const update = (module) => offered?.find((item) => isSame(module, item) && isNewer(module, item) && item.contract.support === "supported");
  const drawShop = () => shop.replaceChildren(group(t("Magasin de modules"), t("Lu à l’adresse des versions. Un module téléchargé attend ton accord, comme un fichier."),
    !os && field(["update", "url"], t("Adresse des versions"), { type: "url", placeholder: t("https://exemple.ca/albertos") }),
    toggle(["update", "modules"], t("Mettre à jour la nuit"), t("Seulement les modules signés par AlbertOS, et si la nouvelle version ne demande rien de plus. Les autres attendent ton accord.")),
    trouble ? h("div", { class: "wa-stack wa-gap-s" }, h("p", { class: "about" }, trouble), h("div", {}, h("wa-button", { appearance: "outlined", onclick: visit }, start("rotate-right"), t("Réessayer"))))
      : offered === null ? h("wa-spinner", {})
        : offered.length ? offered.map((item) => offer(item, install)) : h("p", { class: "about" }, t("Le magasin est vide.")),
    h("p", { class: "about" }, t("Le code de ces modules est public, avec un guide pour écrire le tien."), " ",
      h("a", { href: "https://github.com/vportascarta/AlbertOSModules", target: "_blank", rel: "noopener noreferrer" }, t("Dépôt des modules sur GitHub")))));
  const draw = () => { drawShop(); drawList(); };
  const drawList = () => list.replaceChildren(...(installed.length ? installed.map((module) => moduleCard(module, update(module), { remove, erase, install })) : [h("div", { class: "empty" },
    icon("puzzle-piece"), h("h2", { class: "wa-heading-m" }, t("Aucun module")),
    h("p", {}, t("Un module ajoute des outils à l’assistant et des tuiles à l’écran. Choisis-en un dans le magasin, plus bas, ou installe un fichier .wasm.")))]));
  drawList();
  visit();
  root.append(heading(t("Modules"), t("Chaque module est isolé : il ne voit que ses réglages et les hôtes que tu lui permets."), button, file), list, shop);
  // Un module en cours de lecture change d'état sans action de la personne.
  // La place prise bouge sans cesse : elle ne suffit pas à tout redessiner.
  const glance = (list) => JSON.stringify(list.map(({ used, ...rest }) => rest));
  const reread = async (always) => {
    const next = await api("GET", "/api/modules").catch(() => null);
    if (!next || (!always && glance(next) === glance(installed))) return;
    installed = next;
    await refresh();
    draw();
  };
  // Un bouton qui garde le focus n'empêche pas de montrer un accord donné à l'écran.
  const writing = () => root.contains(document.activeElement) && document.activeElement.matches("wa-input, wa-textarea, wa-select");
  const timer = setInterval(() => { if (!document.hidden && !dirty() && !writing()) reread(false); }, 3000);
  // Ce que la page savait peut dater : l'écran a pu accepter un module depuis.
  reread(true).catch(() => {});
  return () => clearInterval(timer);
}

const THEMES = [["ocean", t("Océan")], ["foret", t("Forêt")], ["amethyste", t("Améthyste")], ["braise", t("Braise")], ["framboise", t("Framboise")], ["clair", t("Plein jour")], ["clairiere", t("Clairière")], ["lilas", t("Lilas")], ["abricot", t("Abricot")], ["petale", t("Pétale")]];

/** Interrupteurs des widgets d'un module, dont le premier suit les autres ; « * » masque le module entier. */
function widgets(module, offer, draw) {
  const names = offer.widgets.map(({ key }) => key);
  const hidden = draft.display.hidden[module] ?? [];
  const isShown = (name) => !hidden.includes("*") && !hidden.includes(name);
  const save = (next) => {
    if (next.length) draft.display.hidden[module] = next;
    else delete draft.display.hidden[module];
    notify(dirty());
    draw();
  };
  const change = (name, shown) => {
    // Un module masqué l'est pour tous ses widgets : en montrer un garde les autres masqués.
    const next = (hidden.includes("*") ? names : hidden).filter((item) => item !== name);
    if (!shown) next.push(name);
    save(names.every((item) => next.includes(item)) ? ["*"] : next);
  };
  return h("div", { class: "wa-stack wa-gap-s" },
    h("wa-switch", { checked: names.some(isShown), onchange: (event) => save(event.target.checked ? [] : ["*"]) }, h("strong", {}, offer.name)),
    h("div", { class: "nested wa-stack wa-gap-s" }, offer.widgets.map(({ key, name }) => h("wa-switch", { checked: isShown(key), onchange: (event) => change(key, event.target.checked) }, name))));
}

export function display(root) {
  let offered = null, brightness = null;
  // La valeur lue sur l'écran, tant que la personne n'en a pas choisi.
  const light = () => choice(t("Luminosité de l’écran"), String(draft.display.brightness),
    [...(saved.display.brightness ? [] : [["0", t("Telle quelle, {value} %", { value: brightness })]]), ...Array.from({ length: 19 }, (_, step) => [String(10 + 5 * step), `${10 + 5 * step} %`])],
    (percent) => set(["display", "brightness"], Number(percent)));
  const draw = () => {
    const known = Object.entries(offered ?? {});
    const { rest } = draft.notify;
    // L'appareil compte en minutes depuis minuit.
    const hour = (label, key) => h("wa-input", {
      label, type: "time", value: `${String(Math.floor(rest[key] / 60)).padStart(2, "0")}:${String(rest[key] % 60).padStart(2, "0")}`,
      onchange: (event) => {
        const [hours, minutes] = event.target.value.split(":").map(Number);
        if (Number.isInteger(hours * 60 + minutes)) set(["notify", "rest", key], hours * 60 + minutes);
      },
    });
    root.replaceChildren(heading(t("Écran"), t("Ces réglages se changent aussi sur l’appareil, dans Réglages.")),
      os && group(t("Nom de l’appareil"), t("Il donne son adresse sur le réseau : « Cuisine » répond à cuisine.local. Deux appareils ne peuvent pas avoir le même."),
        field(["name"], t("Nom"), { maxlength: 40, placeholder: "AlbertOS" })),
      group(t("Langue"), t("Celle de l’écran, de la voix, des réponses, des modules et de cette page."),
        choice(t("Langue de l’appareil"), draft.language, [...languages, ...(languages.some(([code]) => code === draft.language) ? [] : [[draft.language, draft.language]])], (value) => set(["language"], value))),
      group(t("Apparence"), null, choice(t("Thème"), draft.display.theme, THEMES, (id) => set(["display", "theme"], id)),
        choice(t("Taille de l’affichage"), String(draft.display.scale), [["0", t("Automatique")], ...Array.from({ length: 21 }, (_, step) => [String(100 + 5 * step), `${100 + 5 * step} %`])], (percent) => set(["display", "scale"], Number(percent))),
        brightness !== null && light(),
        os && offered !== null && brightness === null && h("p", { class: "about" }, t("Cet écran ne laisse pas régler sa luminosité d’ici. Sur un moniteur, active « DDC/CI » dans son propre menu, puis ouvre Réglages > Affichage sur l’appareil.")),
        toggle(["display", "reduce_motion"], t("Réduire les animations"), t("Le visage change d’expression sans bouger."))),
      group(t("Conversation"), null,
        choice(t("Après une réponse, écouter de nouveau"), draft.follow_up, [["question", t("Si l’assistant pose une question")], ["always", t("Toujours, jusqu’à un silence")], ["off", t("Jamais")]], (mode) => set(["follow_up"], mode)),
        toggle(["display", "history"], t("Garder l’historique sur l’appareil"), t("Sans photo ni son. Le désactiver efface les conversations gardées."))),
      group(t("Notifications"), t("Minuteurs, rappels et ce que trouvent les tâches programmées."),
        toggle(["notify", "sound"], t("Sons"), t("Conversations, notifications et erreurs. Sans son, tout s’affiche quand même.")),
        toggle(["notify", "speak"], t("Lire à voix haute"), t("Demande une synthèse vocale."))),
      group(t("Ne pas déranger"), t("Les notifications attendent dans le volet : ni bannière, ni son, ni lecture à voix haute."),
        choice(t("Quand"), rest.mode, [["off", t("Jamais")], ["schedule", t("Chaque jour, entre deux heures")], ["always", t("Maintenant, jusqu’à ce que je l’arrête")]], (mode) => { set(["notify", "rest", "mode"], mode); draw(); }),
        rest.mode === "schedule" && h("div", { class: "wa-cluster" }, hour(t("De"), "start"), hour(t("À"), "end")),
        rest.mode !== "off" && toggle(["notify", "rest", "alarms"], t("Laisser sonner minuteurs et rappels"), t("Tu en as choisi l’heure toi-même.")),
        rest.mode !== "off" && toggle(["notify", "rest", "screen"], t("Éteindre l’écran"), t("Après 5 minutes sans toucher. Un toucher, ta voix ou un minuteur le réveille."))),
      (draft.display.pages.length > 1 || draft.display.rotation > 0) && group(t("Pages de widgets"), t("Quand personne ne touche l’écran depuis une minute. Une page vide est sautée."),
        choice(t("Faire défiler les pages"), String(draft.display.rotation), [["0", t("Jamais")], ["10", t("Toutes les 10 secondes")], ["30", t("Toutes les 30 secondes")], ["60", t("Toutes les minutes")], ["300", t("Toutes les 5 minutes")]], (pause) => set(["display", "rotation"], Number(pause)))),
      group(t("Widgets de la page de repos"), t("Un widget masqué reste disponible dans les conversations."),
        offered === null ? h("wa-spinner", {})
          : known.length ? known.map(([module, offer]) => widgets(module, offer, draw))
            : h("p", { class: "about" }, t("Aucun module n’affiche de widget pour l’instant. Autorise-en un dans Modules."))));
  };
  draw();
  // Un réglage a pu changer sur l'appareil depuis l'ouverture de la page.
  Promise.all([api("GET", "/api/device"), refresh()]).then(([device]) => { offered = device.widgets; brightness = device.brightness; draw(); })
    .catch((error) => { offered = {}; draw(); say(error.message, true); });
}

const STEPS = {
  unavailable: () => [t("Cet appareil ne se met pas à jour lui-même.")],
  idle: () => [t("Aucune recherche depuis le démarrage.")],
  checking: () => [t("Recherche en cours…")],
  latest: () => [t("Tout est à jour.")],
  available: (update) => [t("Version {version} disponible.", update), update.message],
  downloading: (update) => [t("Téléchargement de la version {version}…", update)],
  installing: (update) => [t("Installation de la version {version}…", update)],
  ready: (update) => [t("Version {version} installée.", update), t("Redémarre pour l’utiliser. Si elle ne tient pas, l’appareil revient seul à la version actuelle.")],
  failed: (update) => [t("La mise à jour a échoué."), update.message],
};

export function device(root) {
  const state = h("div", { class: "wa-stack wa-gap-s", role: "status" });
  const facts = h("div", { class: "wa-stack wa-gap-l" });
  let shown = "";
  const ask = (request, name, label, variant, question) => h("wa-button", {
    variant, appearance: variant === "brand" ? "accent" : "outlined",
    onclick: async (event) => {
      if (question && !confirm(question)) return;
      const button = event.currentTarget;
      button.loading = true;
      try { await api("POST", `/api/device/${request}`); await read(); } catch (error) { say(error.message, true); }
      button.loading = false;
      shown = "";
    },
  }, start(name), label);
  const read = async () => {
    const now = await api("GET", "/api/device");
    if (os) showShare(now.share);
    else files.textContent = t("Dépose ta musique, tes photos et tes vidéos dans ce dossier de l’ordinateur : {folder}", { folder: now.files });
    const { update } = now, view = JSON.stringify([update, now.version, saved.update.url]);
    if (view !== shown) {
      shown = view;
      const lines = STEPS[update.step](update).filter(Boolean);
      const ready = Boolean(saved.update.url);
      state.replaceChildren(...[
        h("p", {}, h("strong", {}, lines[0])), lines[1] && h("p", { class: "about" }, lines[1]),
        h("p", { class: "about" }, t("Version actuelle : {version}", now)),
        update.step === "downloading" && h("progress", { max: "1", value: update.progress, "aria-label": t("Téléchargement") }),
        update.step === "available" && ask("install", "download", t("Installer"), "brand"),
        update.step === "ready" && ask("restart", "rotate-right", t("Redémarrer maintenant"), "brand"),
        ["idle", "latest", "failed"].includes(update.step) && (ready ? ask("check", "rotate-right", t("Rechercher une mise à jour"))
          : h("p", { class: "about" }, t("Enregistre une adresse des versions pour pouvoir chercher."))),
      ].filter(Boolean));
    }
    const table = JSON.stringify([now.network, now.about]);
    if (facts.dataset.table !== table) {
      facts.dataset.table = table;
      facts.replaceChildren(...[...now.network, ...now.about].map(({ title, facts: list }) =>
        group(title, null, h("dl", { class: "facts" }, list.flatMap(([label, value]) => [h("dt", {}, label), h("dd", {}, value)])))));
    }
  };
  const settings = h("div", { class: "wa-stack" });
  const system = h("div", { class: "wa-stack wa-gap-l" });
  const files = h("p", { class: "about" });
  const share = h("div", { class: "wa-stack wa-gap-s", role: "status" });
  const size = (kilos) => t("{size} Go", { size: (kilos / 1048576).toLocaleString(locale, { maximumFractionDigits: 1 }) });
  const showShare = ({ open, limit, used, message, host }) => {
    const lines = message ? [h("p", { class: "about" }, message)] : !open ? [] : [
      h("p", {}, t("Ouvert, compte « media ». Sous Windows : \\\\{host}.local\\media. Sur un Mac ou sous Linux : smb://{host}.local/media.", { host })),
      h("p", { class: "about" }, t("{used} pris sur {limit}.", { used: size(used), limit: size(limit) })),
    ];
    if (share.textContent !== lines.map((line) => line.textContent).join("")) share.replaceChildren(...lines);
  };
  // L'horloge et SSH appartiennent à l'image complète ; sur un ordinateur, seul le fuseau compte.
  const drawSystem = () => system.replaceChildren(...[
    group(os ? t("Date et heure") : t("Fuseau horaire"), null,
      choice(t("Fuseau horaire"), draft.clock.zone, [["", t("Celui du système")], ...Intl.supportedValuesOf("timeZone").map((zone) => [zone, zone.replaceAll("_", " ")])], (zone) => set(["clock", "zone"], zone)),
      os && toggle(["clock", "automatic"], t("Régler l’heure automatiquement"), t("L’appareil demande l’heure exacte sur Internet. Pour la régler à la main, utilise l’écran."))),
    group(t("Compléments en ligne"), t("Éteints au départ : ces services apprennent ce que tu écoutes. Rien ne vient jamais du micro."),
      toggle(["online", "covers"], t("Chercher les pochettes manquantes"), t("Par MusicBrainz et Cover Art Archive, avec le titre et l’artiste.")),
      toggle(["online", "recognize"], t("Reconnaître les morceaux sans titre"), t("Pour une radio ou une entrée ligne, et pour une pochette introuvable ailleurs. Une empreinte de huit secondes part vers Shazam, sans accord officiel : ce service peut cesser de répondre."))),
    !os && group(t("Mes fichiers"), null, files),
    os && group(t("Dossier partagé"), t("Dépose de la musique, des photos et des vidéos depuis un ordinateur : elles apparaissent dans la page Média, sous « Mes fichiers »."),
      toggle(["share", "enabled"], t("Ouvrir le dossier sur le réseau de la maison")),
      secret(["share", "password"], t("Mot de passe du dossier"), t("Au moins 8 signes. Le compte s’appelle « media ».")),
      field(["share", "limit"], t("Place, en gigaoctets"), { type: "number", min: 0, max: 99999, hint: t("0 : la moitié du disque libre au moment de l’ouverture.") }, { read: String, write: (text) => Math.max(0, Math.round(Number(text) || 0)) }),
      share),
    os && group(t("Accès SSH"), t("Pour dépanner l’appareil en ligne de commande, en tant que root. Laisse-le fermé le reste du temps."),
      toggle(["ssh", "enabled"], t("Ouvrir SSH")),
      field(["ssh", "keys"], t("Clés publiques autorisées"), { tag: "wa-textarea", rows: 3, resize: "auto", placeholder: "ssh-ed25519 AAAA… moi@poste", hint: t("Une par ligne. Il n’y a pas de mot de passe.") })),
  ].filter(Boolean));
  const draw = () => settings.replaceChildren(
    field(["update", "url"], t("Adresse des versions"), { type: "url", placeholder: t("https://exemple.ca/albertos"), hint: t("Dossier où les versions sont publiées. La signature de chaque version est vérifiée.") }),
    toggle(["update", "nightly"], t("Installer la nuit"), t("Vers 3 h 30, l’appareil installe une nouvelle version et redémarre.")),
    toggle(["update", "beta"], t("Recevoir les versions bêta"), t("Elles arrivent plus tôt et peuvent mal marcher. Pour revenir aux versions stables, l’appareil attend la prochaine qui soit plus récente.")));
  draw();
  drawSystem();
  refresh().then(() => { draw(); drawSystem(); }).catch(() => {});
  const access = group(t("Code d’accès"), t("Celui que l’on tape pour ouvrir cette page. Le changer déconnecte tous les navigateurs."),
    secret(["admin", "code"], t("Code"), t("Au moins 6 lettres ou chiffres, sans accent. Les majuscules ne comptent pas.")));
  root.append(...(os
    ? [heading(t("Appareil"), t("Mises à jour, accès, réseau et système.")), group(t("Mise à jour"), null, state, settings)]
    : [heading(t("Application"), t("AlbertOS tourne ici comme un programme : le réseau, l’heure et les mises à jour se règlent dans le système de l’ordinateur."))]), access, system,
    ...(os ? [group(t("Alimentation"), null, h("div", { class: "wa-cluster" },
      ask("restart", "rotate-right", t("Redémarrer"), null, t("Redémarrer l’appareil ? Il revient en moins d’une minute.")),
      ask("shutdown", "power-off", t("Éteindre"), null, t("Éteindre l’appareil ? Pour le rallumer, appuie sur son bouton. D’ici là, minuteurs et rappels ne sonneront pas."))))] : []), facts);
  let failed = false;
  return every(2000, () => read().then(() => { failed = false; }, (error) => {
    // Pendant un redémarrage l'appareil ne répond pas : le dire une seule fois.
    if (!failed) say(error.message, true);
    failed = true;
  }));
}
