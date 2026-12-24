// Pages de réglages. Elles modifient un brouillon ; rien ne change sur l'appareil
// avant « Enregistrer ».
import { api, every, h, heading, icon, lazy, plural, say, start } from "/ui.js";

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
  saved = complete(config);
  // Garde un brouillon en cours si la session a expiré entre-temps.
  if (!draft) draft = structuredClone(saved);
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
  draft = merge(now, saved, draft);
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

/** Vrai si l'appareil a effacé un secret gardé : il ne suit pas un changement d'adresse. */
function forgotten(sent, kept) {
  if (!plain(sent) || !plain(kept)) return false;
  if (sent.set === true) return kept.set === false;
  return Object.keys(sent).some((key) => forgotten(sent[key], kept[key]));
}

/** Donne à chaque module installé une entrée complète, pour que l'approuver enregistre ce qui est affiché. */
function complete(config) {
  for (const { id, manifest } of installed) {
    const entry = (config.modules[id] ??= { enabled: false, approved: "", hosts: (manifest?.hosts ?? []).map(({ host }) => host), settings: {}, tools: {}, channels: {} });
    entry.channels ??= {};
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
          h("span", { class: "wa-cluster wa-gap-xs" }, icon("lock"), "Valeur enregistrée"),
          h("wa-button", { size: "s", appearance: "outlined", onclick: () => { draw(true); box.querySelector("wa-input").focus(); } }, "Remplacer"),
          h("wa-button", { size: "s", appearance: "plain", variant: "danger", onclick: () => { set(path, ""); draw(true); } }, "Effacer"))));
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
  ollama: { name: "Ollama (local)", kind: "open-ai", url: "http://localhost:11434/v1", model: "qwen3:8b" },
  claude: { name: "Claude", kind: "claude", url: "", model: "claude-opus-5-6", key: true },
  openai: { name: "OpenAI", kind: "open-ai", url: "https://api.openai.com/v1", model: "", key: true },
  openrouter: { name: "OpenRouter", kind: "open-ai", url: "https://openrouter.ai/api/v1", model: "", key: true },
  gemini: { name: "Gemini", kind: "open-ai", url: "https://generativelanguage.googleapis.com/v1beta/openai", model: "", key: true },
  other: { name: "Autre service compatible OpenAI", kind: "open-ai", url: "", model: "", key: true, address: true },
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
      choice("Fournisseur", name, Object.entries(PROVIDERS).map(([key, { name: text }]) => [key, text]), (key) => {
        const next = PROVIDERS[key];
        // La clé d'un service ne doit pas partir chez un autre.
        set(path, { kind: next.kind, url: next.url, model: next.model, api_key: "" });
        draw();
      }),
      (name === "ollama" || preset.address) && field([...path, "url"], "Adresse", { placeholder: "http://serveur:11434/v1", inputmode: "url", ...moved([...path, "url"], llm.url, [[...path, "api_key"]], draw) }),
      field([...path, "model"], "Modèle", { placeholder: name === "ollama" ? "qwen3:8b" : "", hint: name === "ollama" ? "Il doit savoir appeler des outils et être déjà téléchargé dans Ollama." : undefined }),
      preset.key && secret([...path, "api_key"], "Clé d’API"),
      preset.key && !preset.address && h("wa-callout", { variant: "warning", appearance: "outlined", size: "s" }, icon("globe", { slot: "icon" }), "Tes demandes et les réponses des modules partiront vers ce service en ligne."),
    ];
  });
  return root;
}

const stack = () => h("div", { class: "wa-stack" });

export function assistant(root) {
  live(root, (draw) => [
    heading("Assistant", "Le modèle qui comprend tes demandes et choisit les outils."),
    group("Modèle principal", null, model(stack(), ["llm"])),
    group("Modèle de repli", "Prend le relais si le modèle principal est en panne.",
      h("wa-switch", {
        checked: Boolean(draft.llm_fallback),
        onchange: (event) => {
          const { kind, url, model: name } = PROVIDERS.ollama;
          set(["llm_fallback"], event.target.checked ? (saved.llm_fallback ? structuredClone(saved.llm_fallback) : { kind, url, model: name, api_key: "" }) : null);
          draw();
        },
      }, "Utiliser un modèle de repli"),
      draft.llm_fallback && model(stack(), ["llm_fallback"])),
    group("Comportement", null,
      field(["instructions"], "Consignes supplémentaires", { tag: "wa-textarea", rows: 4, resize: "auto", placeholder: "Tutoie-moi. Le chalet est à Tremblant.", hint: "Ajoutées à celles d’AlbertOS à chaque demande." })),
  ]);
}

const SERVICES = [["off", "Désactivé"], ["wyoming", "Wyoming (local)"], ["open-ai", "API audio compatible OpenAI"]];
// Un service choisi mais sans adresse n'existe que dans la page.
const chosen = new Set();

function speech(part, port) {
  const root = stack();
  live(root, (draw) => {
    const service = get([part]);
    const current = service.address || chosen.has(part) ? service.kind : "off";
    return [
      choice("Service", current, SERVICES, (kind) => {
        if (kind === "off") chosen.delete(part); else chosen.add(part);
        const address = kind === "open-ai" ? "https://api.openai.com/v1" : "";
        set([part], { kind: kind === "off" ? "wyoming" : kind, address, model: "", voice: "", api_key: "" });
        draw();
      }),
      current !== "off" && field([part, "address"], "Adresse", { placeholder: current === "wyoming" ? `serveur:${port}` : "https://api.openai.com/v1", ...moved([part, "address"], service.address, [[part, "api_key"]], draw) }),
      current === "open-ai" && field([part, "model"], "Modèle", { placeholder: part === "stt" ? "gpt-4o-mini-transcribe" : "gpt-4o-mini-tts" }),
      current !== "off" && part === "tts" && field([part, "voice"], "Voix", { placeholder: current === "wyoming" ? "fr_FR-siwis-medium" : "alloy", hint: current === "wyoming" ? "Vide, le service choisit sa voix par défaut." : undefined }),
      current === "open-ai" && secret([part, "api_key"], "Clé d’API"),
    ];
  });
  return root;
}

const tab = (name, title, ...children) => [
  h("wa-tab", { panel: name }, title),
  h("wa-tab-panel", { name }, h("div", { class: "wa-stack" }, ...children)),
];

export function voice(root) {
  const devices = h("div", { class: "wa-stack" });
  const offer = (part, label, known) => {
    const current = get(["audio", part]) || "default";
    const options = known.some(([id]) => id === current) ? known : [...known, [current, `${current} (absent)`]];
    return choice(label, current, options, (value) => set(["audio", part], value));
  };
  api("GET", "/api/device").then(({ inputs, outputs }) => devices.replaceChildren(
    offer("output", "Haut-parleur", outputs), offer("input", "Micro", inputs),
    h("p", { class: "about" }, "Pour les essayer, ouvre Réglages > Son sur l’écran."))).catch((error) => say(error.message, true));
  root.append(
    heading("Voix", "Whisper, Piper et openWakeWord sur ton réseau, ou un service en ligne."),
    h("wa-tab-group", {},
      tab("stt", "Transcription", h("p", { class: "about" }, "Transforme ta parole en texte. Sans elle, le bouton pour parler est désactivé."), speech("stt", 10300)),
      tab("tts", "Synthèse", h("p", { class: "about" }, "Lit les réponses à voix haute. Sans elle, elles restent écrites."), speech("tts", 10200)),
      tab("wake", "Mot de réveil", h("p", { class: "about" }, "Ouvre le micro sans toucher l’écran. L’écoute reste sur ton réseau."),
        field(["wake", "address"], "Adresse d’openWakeWord", { placeholder: "serveur:10400", hint: "Vide, seul le bouton ouvre le micro." }),
        field(["wake", "names"], "Mots écoutés", { placeholder: "ok_nabu, hey_jarvis", hint: "Séparés par des virgules. Vide, tous ceux du service." }, LIST)),
      tab("sound", "Micro et haut-parleur", h("p", { class: "about" }, "Choisis ceux de l’appareil, pas de ce navigateur."),
        devices)));
}

const STATES = {
  loading: ["neutral", "Lecture en cours"],
  waiting: ["warning", "À autoriser"],
  running: ["success", "En marche"],
  failed: ["danger", "En panne"],
};

const MODES = [["free", "Libre"], ["ask", "Demander à l’écran"], ["off", "Désactivé"]];

/** Champ d'un réglage de module, selon sa nature. */
function setting(id, item, settings, draw) {
  const at = ["modules", id, "settings", item.key];
  if (item.kind === "secret") return secret(at, item.label);
  if (item.kind === "choice") return choice(item.label, get(at) || item.default, item.options.map(({ value, label }) => [value, label]), (value) => set(at, value), { hint: item.hint });
  if (item.kind === "toggle") return h("wa-switch", { hint: item.hint, checked: (get(at) || item.default) === "yes", onchange: (event) => set(at, event.target.checked ? "yes" : "no") }, item.label);
  const secrets = settings.filter(({ kind }) => kind === "secret").map(({ key }) => ["modules", id, "settings", key]);
  return field(at, item.label, { placeholder: item.default, hint: item.hint, ...(item.kind === "url" ? { inputmode: "url", hint: "Le module pourra joindre cette adresse. En changer efface le jeton enregistré.", ...moved(at, get(at), secrets, draw) } : {}) });
}

/** Hôtes que le module demande, un interrupteur chacun, puis ceux ajoutés à la main. */
function hosts(id, asked) {
  const at = ["modules", id, "hosts"];
  const known = asked.map(({ host }) => host);
  const extra = { read: () => get(at).filter((host) => !known.includes(host)).join(", "), write: (text) => [...get(at).filter((host) => known.includes(host)), ...LIST.write(text)] };
  return h("div", { class: "wa-stack wa-gap-s" },
    h("h3", { class: "wa-heading-s" }, "Réseau"),
    asked.length > 0 ? asked.map(({ host, why }) => h("wa-switch", {
      checked: get(at).includes(host), hint: why || "Le module ne dit pas à quoi sert cette adresse.",
      onchange: (event) => set(at, event.target.checked ? [...get(at), host] : get(at).filter((other) => other !== host)),
    }, host)) : h("p", { class: "about" }, "Ce module ne demande aucune adresse fixe."),
    field(at, "Autres hôtes permis", { placeholder: "api.exemple.ca, serveur:8123", hint: "Séparés par des virgules. Tout le reste est bloqué." }, extra));
}

function tool(id, item, settings, draw) {
  const at = ["modules", id, "tools"];
  const mode = get(at)[item.name] ?? item.mode;
  return h("div", { class: "option wa-stack wa-gap-s" },
    h("div", {}, h("strong", {}, item.title || item.name), h("p", { class: "about" }, item.description)),
    choice("Quand l’assistant l’utilise", mode, MODES, (value) => { set(at, { ...get(at), [item.name]: value }); draw(); }),
    mode !== "off" && settings.filter((other) => other.tool === item.name).map((other) => setting(id, other, settings, draw)));
}

const CHANNELS = [["show", "Afficher et sonner"], ["silent", "Garder en silence"], ["analyze", "Analyser avec l’assistant"], ["off", "Ne rien montrer"]];

/** Une sorte de notification du module, et ce que l'on en fait. */
function channel(id, item, draw) {
  const at = ["modules", id, "channels"];
  const chosen = get(at)[item.name] ?? { mode: item.mode === "analyze" ? "show" : item.mode, prompt: "", tools: false };
  const change = (part) => set(at, { ...get(at), [item.name]: { ...chosen, ...get(at)[item.name], ...part } });
  return h("div", { class: "option wa-stack wa-gap-s" },
    h("div", {}, h("strong", {}, item.title || item.name), item.description && h("p", { class: "about" }, item.description)),
    choice("Quand elle arrive", chosen.mode, CHANNELS, (mode) => { change({ mode }); draw(); }),
    chosen.mode === "analyze" && h("wa-textarea", {
      label: "Ce que l’assistant doit en faire", rows: 3, resize: "auto", value: chosen.prompt,
      placeholder: item.prompt || "Résume, et dis-moi si je dois agir. Ignore les publicités.",
      hint: "Il ne t’affiche que ce qui mérite ton attention, 12 analyses par heure au plus. Chacune utilise ton modèle.",
      oninput: (event) => change({ prompt: event.target.value }),
    }),
    chosen.mode === "analyze" && h("wa-switch", {
      checked: chosen.tools, onchange: (event) => change({ tools: event.target.checked }),
      hint: "Laisse-le désactivé si le texte vient de n’importe qui, comme un courriel : un message piégé pourrait faire agir l’assistant.",
    }, "Permettre d’utiliser les outils"));
}

function moduleCard({ id, state, error, manifest, digest }) {
  const at = ["modules", id];
  const { settings = [], tools = [], hosts: asked = [], channels = [] } = manifest ?? {};
  const body = stack();
  const badge = h("wa-badge", { appearance: "filled" });
  // Repliées au départ ; un choix redessine la carte, sans refermer ce qui est ouvert.
  const opened = new Set();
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
    const [variant, text] = enabled && state === "waiting" ? ["brand", "À enregistrer"] : STATES[state];
    badge.variant = variant;
    badge.textContent = text;
    const approve = () => { entry.enabled = true; set([...at, "approved"], digest); draw(); };
    if (!enabled) return [
      entry.approved && entry.enabled && h("wa-callout", { variant: "warning", appearance: "outlined", size: "s" }, icon("circle-exclamation", { slot: "icon" }), "Le fichier de ce module a changé. La nouvelle version attend ton accord."),
      h("h3", { class: "wa-heading-s" }, "Ce module demande"),
      h("ul", { class: "asks" },
        h("li", {}, icon("globe"), asked.length ? `à joindre ${asked.map(({ host, why }) => (why ? `${host} (${why.toLowerCase()})` : host)).join(", ")}` : "aucune adresse fixe"),
        settings.some(({ kind }) => kind === "url") && h("li", {}, icon("globe"), "à joindre l’adresse que tu saisiras"),
        channels.length > 0 && h("li", {}, icon("comments"), `à t’envoyer des notifications : ${channels.map((item) => item.title || item.name).join(", ")}`),
        h("li", {}, icon("wrench"), tools.length ? `à offrir ${plural(tools.length, "outil", "outils")} à l’assistant : ${tools.map((item) => item.title || item.name).join(", ")}` : "aucun outil")),
      manifest && h("div", {}, h("wa-button", { variant: "brand", onclick: approve }, start("check"), entry.approved && entry.enabled ? "Accepter cette version" : "Autoriser ce module")),
    ];
    return [
      h("wa-switch", { checked: true, hint: "Il peut joindre les adresses permises et offrir ses outils à l’assistant.", onchange: () => { set([...at, "enabled"], false); draw(); } }, "Autoriser ce module"),
      settings.filter((item) => !tools.some(({ name }) => name === item.tool)).map((item) => setting(id, item, settings, draw)),
      hosts(id, asked),
      channels.length > 0 && section("channels", plural(channels.length, "sorte de notification", "sortes de notifications"),
        () => h("div", { class: "wa-stack" }, channels.map((item) => channel(id, item, draw)))),
      tools.length > 0 && section("tools", plural(tools.length, "outil offert à l’assistant", "outils offerts à l’assistant"),
        () => h("div", { class: "wa-stack" }, tools.map((item) => tool(id, item, settings, draw)))),
    ].flat();
  });
  return h("wa-card", {}, h("div", { class: "wa-stack" },
    h("div", { class: "wa-stack wa-gap-2xs" },
      h("div", { class: "wa-split" },
        h("h2", { class: "wa-heading-m" }, manifest?.name ?? id),
        badge),
      h("p", { class: "about" }, [manifest?.description?.replace(/\.$/, ""), manifest?.version && `Version ${manifest.version}`].filter(Boolean).join(" · "))),
    error && h("wa-callout", { variant: "danger", appearance: "outlined", size: "s" }, icon("circle-exclamation", { slot: "icon" }), error),
    body,
    h("div", {}, h("wa-button", { size: "s", appearance: "plain", href: `#/journal?source=${encodeURIComponent(id)}` }, start("list-ul"), "Voir ses échanges"))));
}

export function modules(root) {
  const file = h("input", {
    type: "file", accept: ".wasm", hidden: true,
    onchange: async () => {
      const [chosenFile] = file.files;
      file.value = "";
      if (!chosenFile) return;
      button.loading = true;
      try {
        await api("PUT", `/api/modules/${encodeURIComponent(chosenFile.name.replace(/\.wasm$/i, ""))}`, chosenFile);
        // L'appareil compile le module avant de le décrire.
        await new Promise((resolve) => setTimeout(resolve, 2500));
        installed = await api("GET", "/api/modules");
        await refresh();
        draw();
        say("Module installé. Autorise-le pour le démarrer.");
      } catch (error) { say(error.message, true); } finally { button.loading = false; }
    },
  });
  const button = h("wa-button", { appearance: "outlined", onclick: () => file.click() }, start("upload"), "Installer un module");
  const list = stack();
  const draw = () => list.replaceChildren(...(installed.length ? installed.map(moduleCard) : [h("div", { class: "empty" },
    icon("puzzle-piece"), h("h2", { class: "wa-heading-m" }, "Aucun module"),
    h("p", {}, "Un module ajoute des outils à l’assistant et des tuiles à l’écran. Installe un fichier .wasm pour commencer."))]));
  draw();
  root.append(heading("Modules", "Chaque module est isolé : il ne voit que ses réglages et les hôtes que tu lui permets.", button, file), list);
  // Un module en cours de lecture change d'état sans action de la personne.
  const timer = setInterval(async () => {
    if (document.hidden || dirty() || root.contains(document.activeElement)) return;
    const next = await api("GET", "/api/modules").catch(() => null);
    if (next && JSON.stringify(next) !== JSON.stringify(installed)) { installed = next; await refresh(); draw(); }
  }, 3000);
  return () => clearInterval(timer);
}

const THEMES = [["ocean", "Océan"], ["foret", "Forêt"], ["amethyste", "Améthyste"], ["braise", "Braise"], ["framboise", "Framboise"], ["clair", "Plein jour"], ["clairiere", "Clairière"], ["lilas", "Lilas"], ["abricot", "Abricot"], ["petale", "Pétale"]];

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
  let offered = null;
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
    root.replaceChildren(heading("Écran", "Ces réglages se changent aussi sur l’appareil, dans Réglages."),
      group("Langue", "Celle de l’écran, de la voix et des réponses. Cette page reste en français pour l’instant.",
        choice("Langue de l’appareil", draft.language, [["fr", "Français"], ["en", "English"], ["es", "Español (écran en français)"], ...(["fr", "en", "es"].includes(draft.language) ? [] : [[draft.language, draft.language]])], (value) => set(["language"], value))),
      group("Apparence", null, choice("Thème", draft.display.theme, THEMES, (id) => set(["display", "theme"], id)),
        toggle(["display", "reduce_motion"], "Réduire les animations", "Le visage change d’expression sans bouger.")),
      group("Conversation", null,
        choice("Après une réponse, écouter de nouveau", draft.follow_up, [["question", "Si l’assistant pose une question"], ["always", "Toujours, jusqu’à un silence"], ["off", "Jamais"]], (mode) => set(["follow_up"], mode)),
        toggle(["display", "history"], "Garder l’historique sur l’appareil", "Sans photo ni son. Le désactiver efface les conversations gardées.")),
      group("Notifications", "Minuteurs, rappels et ce que trouvent les tâches programmées.",
        toggle(["notify", "sound"], "Sons", "Conversations, notifications et erreurs. Sans son, tout s’affiche quand même."),
        toggle(["notify", "speak"], "Lire à voix haute", "Demande une synthèse vocale.")),
      group("Ne pas déranger", "Les notifications attendent dans le volet : ni bannière, ni son, ni lecture à voix haute.",
        choice("Quand", rest.mode, [["off", "Jamais"], ["schedule", "Chaque jour, entre deux heures"], ["always", "Maintenant, jusqu’à ce que je l’arrête"]], (mode) => { set(["notify", "rest", "mode"], mode); draw(); }),
        rest.mode === "schedule" && h("div", { class: "wa-cluster" }, hour("De", "start"), hour("À", "end")),
        rest.mode !== "off" && toggle(["notify", "rest", "alarms"], "Laisser sonner minuteurs et rappels", "Tu en as choisi l’heure toi-même."),
        rest.mode !== "off" && toggle(["notify", "rest", "screen"], "Éteindre l’écran", "Après 5 minutes sans toucher. Un toucher, ta voix ou un minuteur le réveille.")),
      group("Widgets de la page de repos", "Un widget masqué reste disponible dans les conversations.",
        offered === null ? h("wa-spinner", {})
          : known.length ? known.map(([module, offer]) => widgets(module, offer, draw))
            : h("p", { class: "about" }, "Aucun module n’affiche de widget pour l’instant. Autorise-en un dans Modules.")));
  };
  draw();
  // Un réglage a pu changer sur l'appareil depuis l'ouverture de la page.
  Promise.all([api("GET", "/api/device"), refresh()]).then(([device]) => { offered = device.widgets; draw(); })
    .catch((error) => { offered = {}; draw(); say(error.message, true); });
}

const STEPS = {
  unavailable: () => ["Cet appareil ne se met pas à jour lui-même."],
  idle: () => ["Aucune recherche depuis le démarrage."],
  checking: () => ["Recherche en cours…"],
  latest: () => ["Tout est à jour."],
  available: (update) => [`Version ${update.version} disponible.`, update.message],
  downloading: (update) => [`Téléchargement de la version ${update.version}…`],
  installing: (update) => [`Installation de la version ${update.version}…`],
  ready: (update) => [`Version ${update.version} installée.`, "Redémarre pour l’utiliser. Si elle ne tient pas, l’appareil revient seul à la version actuelle."],
  failed: (update) => ["La mise à jour a échoué.", update.message],
};

export function device(root) {
  const state = h("div", { class: "wa-stack wa-gap-s", role: "status" });
  const facts = h("div", { class: "wa-stack wa-gap-l" });
  let shown = "";
  const ask = (request, name, label, variant) => h("wa-button", {
    variant, appearance: variant === "brand" ? "accent" : "outlined",
    onclick: async (event) => {
      event.currentTarget.loading = true;
      try { await api("POST", `/api/device/${request}`); await read(); } catch (error) { say(error.message, true); }
      shown = "";
    },
  }, start(name), label);
  const read = async () => {
    const now = await api("GET", "/api/device");
    const { update } = now, view = JSON.stringify([update, now.version, saved.update.url]);
    if (view !== shown) {
      shown = view;
      const lines = STEPS[update.step](update).filter(Boolean);
      const ready = Boolean(saved.update.url);
      state.replaceChildren(...[
        h("p", {}, h("strong", {}, lines[0])), lines[1] && h("p", { class: "about" }, lines[1]),
        h("p", { class: "about" }, `Version actuelle : ${now.version}`),
        update.step === "downloading" && h("progress", { max: "1", value: update.progress, "aria-label": "Téléchargement" }),
        update.step === "available" && ask("install", "download", "Installer", "brand"),
        update.step === "ready" && ask("restart", "rotate-right", "Redémarrer maintenant", "brand"),
        ["idle", "latest", "failed"].includes(update.step) && (ready ? ask("check", "rotate-right", "Rechercher une mise à jour")
          : h("p", { class: "about" }, "Enregistre une adresse des versions pour pouvoir chercher.")),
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
  // L'horloge et SSH appartiennent à l'image complète ; sur un ordinateur, seul le fuseau compte.
  const drawSystem = () => system.replaceChildren(...[
    group(os ? "Date et heure" : "Fuseau horaire", null,
      choice("Fuseau horaire", draft.clock.zone, [["", "Celui du système"], ...Intl.supportedValuesOf("timeZone").map((zone) => [zone, zone.replaceAll("_", " ")])], (zone) => set(["clock", "zone"], zone)),
      os && toggle(["clock", "automatic"], "Régler l’heure automatiquement", "L’appareil demande l’heure exacte sur Internet. Pour la régler à la main, utilise l’écran.")),
    os && group("Accès SSH", "Pour dépanner l’appareil en ligne de commande, en tant que root. Laisse-le fermé le reste du temps.",
      toggle(["ssh", "enabled"], "Ouvrir SSH"),
      field(["ssh", "keys"], "Clés publiques autorisées", { tag: "wa-textarea", rows: 3, resize: "auto", placeholder: "ssh-ed25519 AAAA… moi@poste", hint: "Une par ligne. Il n’y a pas de mot de passe." })),
  ].filter(Boolean));
  const draw = () => settings.replaceChildren(
    field(["update", "url"], "Adresse des versions", { type: "url", placeholder: "https://exemple.ca/albertos", hint: "Dossier où les versions sont publiées. La signature de chaque version est vérifiée." }),
    toggle(["update", "nightly"], "Installer la nuit", "Vers 3 h 30, l’appareil installe une nouvelle version et redémarre."));
  draw();
  drawSystem();
  refresh().then(() => { draw(); drawSystem(); }).catch(() => {});
  const access = group("Code d’accès", "Celui que l’on tape pour ouvrir cette page. Le changer déconnecte tous les navigateurs.",
    secret(["admin", "code"], "Code", "Au moins 6 lettres ou chiffres, sans accent. Les majuscules ne comptent pas."));
  root.append(...(os
    ? [heading("Appareil", "Mises à jour, accès, réseau et système."), group("Mise à jour", null, state, settings)]
    : [heading("Application", "AlbertOS tourne ici comme un programme : le réseau, l’heure et les mises à jour se règlent dans le système de l’ordinateur.")]), access, system, facts);
  let failed = false;
  return every(2000, () => read().then(() => { failed = false; }, (error) => {
    // Pendant un redémarrage l'appareil ne répond pas : le dire une seule fois.
    if (!failed) say(error.message, true);
    failed = true;
  }));
}
