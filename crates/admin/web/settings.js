// Pages de réglages. Elles modifient un brouillon ; rien ne change sur l'appareil
// avant « Enregistrer ».
import { languages, locale } from "/lang.js";
import { list } from "/lists.js";
import { advanced, api, confirmed, drawing, empty, every, finder, fold, group, h, icon, line, renew, rows, say, start, t, tn, when, typed } from "/ui.js";

let saved = null, draft = null, installed = [], known = [];
// Qui s'en sert : son numéro, vide avec le code de l'écran, et les personnes qu'il peut voir.
let person = { me: "", admin: true, people: [] };
export const me = () => person.me;
export const isAdmin = () => person.admin;
/** Un exemplaire à quelqu'un se nomme « module@personne ». */
const ownerOf = (id) => id.split("@")[1] ?? "", baseOf = (id) => id.split("@")[0];
/** D'où vient une ligne du journal : le prénom plutôt que le numéro de la personne. */
export const sourceOf = (id) => { const owner = ownerOf(id); return owner ? `${baseOf(id)} · ${person.people.find((one) => one.id === owner)?.name ?? owner}` : id; };
let notify = () => {};
// Vrai dans l'image complète, faux pour le programme lancé sur un ordinateur.
let os = true;
export const isOs = () => os;

export const watch = (listener) => { notify = listener; };
export const dirty = () => JSON.stringify(saved) !== JSON.stringify(draft);
export function discard() { draft = structuredClone(saved); notify(false); }
export function forget() { saved = draft = null; installed = []; notify(false); }

export async function load() {
  const [who, config, modules, now, permissions] = await Promise.all([api("GET", "/api/people"), api("GET", "/api/config"), api("GET", "/api/modules"), api("GET", "/api/device"), api("GET", "/api/permissions")]);
  // Le brouillon d'une personne ne passe pas à la suivante, sauf au premier profil, créé ici.
  if (person.me && person.me !== who.me) forget();
  person = who;
  known = permissions;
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
  const sent = structuredClone(draft);
  if (typeof draft.admin?.code === "string") {
    sent.current = await confirmed(t("Code d’accès actuel"));
    if (!sent.current) throw new Error(t("Rien n’est enregistré : il faut le code actuel pour le changer."));
  }
  const config = await api("PUT", "/api/config", sent);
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
    entry.permissions ??= {};
    entry.guest_tools ??= {};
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
const MINUTES = { read: (value) => String(value ?? ""), write: (text) => Math.round(Math.min(240, Math.max(1, Number(text) || 1))) };
const LIST = { read: (value) => (value ?? []).join(", "), write: (text) => text.split(",").map((item) => item.trim()).filter(Boolean) };
const TEXT = { read: (value) => value ?? "", write: (text) => text };

export function field(path, label, props = {}, format = TEXT) {
  const { tag = "wa-input", onchange, options = [], ...rest } = props;
  return h(tag, {
    label, ...rest, value: format.read(get(path)),
    oninput: (event) => set(path, format.write(event.target.value ?? "")),
    // Les espaces d'un copier-coller ne servent jamais ici.
    onchange: (event) => { if (typeof get(path) === "string") { event.target.value = get(path).trim(); set(path, get(path).trim()); } onchange?.(); },
  }, options.map(([value, text]) => h("wa-option", { value }, text)));
}

export function choice(label, value, options, change, props = {}) {
  return h("wa-select", { label, ...props, value, onchange: (event) => change(event.target.value) },
    options.map(([key, text]) => h("wa-option", { value: key }, text)));
}

export function toggle(path, label, hint, change) {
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
  const box = rows();
  const draw = (editing) => {
    const value = get(path);
    if (value?.set && !editing) {
      box.replaceChildren(line(label, h("span", { class: "wa-cluster wa-gap-2xs" }, icon("lock"), t("Valeur enregistrée")),
        h("wa-button", { size: "s", appearance: "outlined", "aria-label": `${t("Remplacer")} : ${label}`, onclick: () => { draw(true); box.querySelector("wa-input").focus(); } }, t("Remplacer")),
        h("wa-button", { size: "s", appearance: "plain", variant: "danger", "aria-label": `${t("Effacer")} : ${label}`, onclick: () => { set(path, ""); draw(true); } }, t("Effacer"))));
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

/** Remplit `root` et sait se redessiner quand un choix change les champs utiles. */
function live(root, build) {
  const draw = () => root.replaceChildren(...build(draw).flat().filter(Boolean));
  draw();
  return root;
}

/** Ce qu'il faut savoir avant de choisir, à la suite des lignes d'un groupe. */
export const caution = (name, text, more) => h("p", { class: "caution" }, icon(name), h("span", {}, text), more);

const PROVIDERS = {
  ollama: { name: t("Ollama (local)"), kind: "open-ai", url: "http://localhost:11434/v1", model: "qwen3:8b" },
  claude: { name: "Claude", kind: "claude", url: "", model: "claude-opus-5-6", key: true },
  openai: { name: "OpenAI", kind: "open-ai", url: "https://api.openai.com/v1", model: "", key: true },
  openrouter: { name: "OpenRouter", kind: "open-ai", url: "https://openrouter.ai/api/v1", model: "", key: true },
  gemini: { name: "Gemini", kind: "open-ai", url: "https://generativelanguage.googleapis.com/v1beta/openai", model: "", key: true },
  other: { name: t("Autre service compatible OpenAI"), kind: "open-ai", url: "", model: "", key: true, address: true },
};
/** Modèles proposés chez OpenRouter, du moins cher au plus cher ; les mêmes que `CHOICES` à l'écran. */
const CHOICES = [
  ["~anthropic/claude-haiku-latest", "Claude Haiku"],
  ["~openai/gpt-luna-latest", "GPT Luna"],
  ["~google/gemini-flash-latest", "Gemini Flash"],
  ["~anthropic/claude-sonnet-latest", "Claude Sonnet"],
  ["~openai/gpt-sol-latest", "GPT Sol"],
];
function provider(llm) {
  if (llm.kind === "claude") return "claude";
  const known = Object.entries(PROVIDERS).find(([, preset]) => preset.key && preset.url && preset.url === llm.url.replace(/\/+$/, ""));
  return known ? known[0] : /:11434(\/|$)/.test(llm.url) ? "ollama" : "other";
}

/** Lignes d'un modèle : le fournisseur, puis les seuls réglages qui le concernent. */
const service = (path, slot, known) => live(rows(), (draw) => {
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
    (name === "ollama" || preset.address) && finder(field([...path, "url"], t("Adresse"), { placeholder: t("http://serveur:11434/v1"), inputmode: "url", ...moved([...path, "url"], llm.url, [[...path, "api_key"]], draw) }), "_ollama._tcp"),
    field([...path, "model"], t("Modèle"), { placeholder: name === "ollama" ? "qwen3:8b" : "", hint: name === "ollama" ? t("Il doit savoir appeler des outils et être déjà téléchargé dans Ollama.") : undefined }),
    preset.key && secret([...path, "api_key"], t("Clé d’API")),
    ...abilities(path, slot, known, llm, draw),
    preset.key && !preset.address && caution("globe", t("Tes demandes et les réponses des applications partiront vers ce service en ligne.")),
  ];
});

/** Ce qu'un modèle peut lire en plus du texte, du moins au plus. */
const READS = [
  ["auto", t("Demandé au service"), null],
  ["text", t("Texte seulement"), { image: false, document: false, sound: false }],
  ["image", t("Texte et images"), { image: true, document: false, sound: false }],
  ["document", t("Texte, images et documents"), { image: true, document: true, sound: false }],
  ["sound", t("Tout, sons compris"), { image: true, document: true, sound: true }],
];
const readsName = (reads) => [t("texte"), reads?.image && t("images"), reads?.document && t("documents PDF"), reads?.sound && t("sons")].filter(Boolean).join(", ");

/** Ce que le modèle lit, ce qu'on peut lui confier, et de quoi l'essayer. */
function abilities(path, slot, known, llm, draw) {
  const same = (reads) => (reads === null) === (llm.reads == null) && (reads === null || ["image", "document", "sound"].every((key) => reads[key] === llm.reads[key]));
  const now = READS.find(([, , reads]) => same(reads))?.[0] ?? "other";
  const options = READS.map(([key, name]) => [key, name]);
  if (now === "other") options.push(["other", readsName(llm.reads)]);
  const said = h("div", { role: "status" }, known[`${slot}-dit`] ? known[`${slot}-dit`] : known[slot] ? t("En ce moment : {list}.", { list: readsName(known[slot]) }) : "");
  const trial = h("wa-button", { size: "s", appearance: "outlined", onclick: async () => {
    trial.loading = true;
    try {
      known[`${slot}-dit`] = (await api("POST", `/api/reads/${slot}`)).message;
      // Le résultat est déjà enregistré ; les autres changements restent en attente.
      await refresh();
      draw();
    } catch (error) { said.textContent = error.message; }
    trial.loading = false;
  } }, t("Essayer"));
  const away = llm.kind === "claude" && !llm.url || !isHome(llm.url);
  return [
    choice(t("Ce qu’il sait lire"), now, options, (key) => { set([...path, "reads"], READS.find(([name]) => name === key)?.[2] ?? null); draw(); }),
    line(t("Essayer avec des fichiers connus"), [said, h("div", {}, t("Une image et un PDF d’AlbertOS, où un nombre est écrit. Enregistre d’abord tes changements."))], trial),
    away && toggle([...path, "files"], t("Lui envoyer les pièces jointes"), t("Photos, documents et images des applications sortent alors de la maison. Éteint, rien n’en part, pas même leur description.")),
  ];
}

/** Interrupteur d'un modèle facultatif, à `key`. */
const optional = (key, label, draw) => h("wa-switch", {
  checked: Boolean(draft[key]),
  onchange: (event) => {
    const { kind, url, model: name } = PROVIDERS.ollama;
    set([key], event.target.checked ? (saved[key] ? structuredClone(saved[key]) : { kind, url, model: name, api_key: "" }) : null);
    draw();
  },
}, label);

/** Ouvre la page d'OpenRouter, qui ramène ici avec une clé. */
const linkModel = async (event) => {
  if (dirty()) { say(t("Enregistre d’abord tes changements."), true); return; }
  const button = event.currentTarget;
  button.loading = true;
  try { location.href = (await api("POST", "/api/accounts", { model: true })).url; } catch (error) { button.loading = false; say(error.message, true); }
};

/** Ce qui sert en ce moment, et la connexion à OpenRouter : de quoi commencer sans rien connaître. */
function simpleModel(draw) {
  const { llm } = draft, name = provider(llm), linked = name === "openrouter" && Boolean(saved.llm.api_key?.set);
  const known = CHOICES.some(([id]) => id === llm.model);
  // Sur l'appareil, l'adresse de départ ne mène nulle part : rien n'est encore choisi.
  const untouched = os && llm.url === "http://localhost:11434/v1" && llm.model === "qwen3:8b";
  const ready = Boolean(llm.model) && !untouched && (isHome(llm.url) || linked || Boolean(llm.api_key || saved.llm.api_key?.set));
  return group(t("Intelligence d’Albert"), t("Elle comprend tes demandes et choisit les outils."),
    line(t("En ce moment"), linked || !ready ? null : llm.model, h("span", { class: `state ${ready ? "success" : "warning"}` }, ready ? PROVIDERS[name].name : t("Rien de choisi"))),
    linked && choice(t("Modèle"), llm.model, known ? CHOICES : [...CHOICES, [llm.model, llm.model]], (id) => { set(["llm", "model"], id); draw(); }, { hint: t("Du moins cher au plus cher. Chaque demande est payée à OpenRouter.") }),
    linked ? line("OpenRouter", t("Ton compte est relié."), h("wa-button", { size: "s", appearance: "outlined", href: "https://openrouter.ai/settings/credits", target: "_blank", rel: "noopener noreferrer" }, t("Voir mon crédit")), h("wa-button", { size: "s", appearance: "outlined", onclick: linkModel }, t("Reconnecter")))
      : line("OpenRouter", t("Un seul compte pour Claude, GPT et Gemini, sans clé à copier. Chaque demande est payée à OpenRouter."), h("wa-button", { size: "s", appearance: "plain", href: "https://openrouter.ai/sign-up", target: "_blank", rel: "noopener noreferrer" }, t("Créer un compte")), h("wa-button", { size: "s", variant: "brand", onclick: linkModel }, t("Se connecter"))),
    (llm.kind === "claude" && !llm.url || !isHome(llm.url)) && caution("globe", t("Tes demandes et les réponses des applications partiront vers ce service en ligne.")));
}

export function model(root) {
  let known = null;
  live(root, (draw) => {
    if (!known) {
      known = {};
      api("GET", "/api/reads").then((told) => { known = told; draw(); }, () => {});
    }
    const opened = root.querySelector(".advanced")?.open;
    const more = advanced(
    group(t("Modèle principal"), t("Tout autre service, sur ton réseau ou en ligne."), service(["llm"], "main", known)),
    group(t("Modèle de repli"), t("Prend le relais si le modèle principal est en panne."),
      optional("llm_fallback", t("Utiliser un modèle de repli"), draw),
      draft.llm_fallback && service(["llm_fallback"], "fallback", known)),
    group(t("Modèle pour les images"), t("Décrit les photos à un modèle qui ne les lit pas. Il n’a pas besoin de savoir appeler des outils."),
      optional("llm_images", t("Faire décrire les images"), draw),
      draft.llm_images && service(["llm_images"], "images", known)));
    more.open = opened;
    return [simpleModel(draw),
    group(t("Consignes"), null,
      field(["instructions"], t("Consignes supplémentaires"), { tag: "wa-textarea", rows: 4, resize: "auto", placeholder: t("Tutoie-moi. Le chalet est à Tremblant."), hint: t("Ajoutées à celles d’AlbertOS à chaque demande.") })),
    more];
  });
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
    finder(field([part, "address"], t("Adresse"), { placeholder: wyoming ? t("serveur:{port}", { port }) : home ? t("http://serveur:8000/v1") : "https://api.openai.com/v1", ...moved([part, "address"], address, [[part, "api_key"]], draw) }), wyoming && "_wyoming._tcp"),
    !wyoming && field([part, "model"], t("Modèle"), { placeholder: part === "stt" ? "gpt-4o-mini-transcribe" : "gpt-4o-mini-tts" }),
    part === "tts" && field([part, "voice"], t("Voix"), { placeholder: wyoming ? t("fr_FR-siwis-medium") : "alloy", hint: wyoming ? t("Vide, le service choisit sa voix par défaut.") : undefined }),
    !wyoming && secret([part, "api_key"], t("Clé d’API")),
  ];
}

const emptySpeech = (kind, address = "") => ({ kind, address, model: "", voice: "", api_key: "" });
const newSpeech = (place) => place === "online" ? emptySpeech("open-ai", "https://api.openai.com/v1") : emptySpeech("wyoming");

/** Réglages d'openWakeWord sur un serveur. */
const wakeServer = () => [
  finder(field(["wake", "address"], t("Adresse d’openWakeWord"), { placeholder: t("serveur:10400") }), "_wyoming._tcp"),
  field(["wake", "names"], t("Mots écoutés"), { placeholder: "ok_nabu, hey_jarvis", hint: t("Séparés par des virgules. Vide, tous ceux du service.") }, LIST),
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
  const box = rows(
    line([model.name, chosen && h("span", { class: "state good" }, t("Choisi"))],
      [about, model.about && [" · ", h("a", { href: model.about, target: "_blank", rel: "noreferrer" }, t("Auteurs et licence"))]].flat().filter(Boolean),
      model.state === "installed" ? button(t("Supprimer"), "DELETE", "trash")
        : model.state === "downloading" ? button(t("Arrêter"), "DELETE", "xmark")
          : button(model.state === "failed" ? t("Reprendre") : t("Télécharger"), "POST", "download")),
    model.state === "downloading" && h("div", { class: "line full" }, h("progress", { value: percent, max: 100, "aria-label": model.name }),
      h("p", { class: "about", role: "status" }, percent >= 100 ? t("Vérification du fichier, encore un instant") : t("Téléchargement : {percent} % de {size}. Tu peux quitter cette page.", { percent, size }))),
    model.state === "failed" && caution("circle-exclamation", model.message));
  box.dataset.model = model.id;
  return box;
}

const PLACES = {
  device: [t("Dans cet appareil"), t("Le travail se fait ici, sans serveur, et rien n’en sort. Il faut télécharger un modèle.")],
  home: [t("Sur ton réseau"), t("Un ordinateur de la maison fait le travail. Rien ne sort de chez toi.")],
  online: [t("En ligne"), t("Un service sur Internet, souvent payant.")],
  off: [t("Désactivé"), ""],
};
// Endroit choisi dans la page, et serveur de chaque endroit : y revenir garde ce qui est saisi.
const places = new Map(), servers = new Map();

/** Où se fait un usage, et ce que cela implique. */
const placePicker = (use, now, change) => choice(t("Où se fait le travail"), now, use.places.map((place) => [place, PLACES[place][0]]), change,
  { hint: [PLACES[now][1], use.about[now]].filter(Boolean).join(" ") });

/**
 * Un usage de la voix : d'abord l'endroit où il se fait, puis les seuls réglages de cet
 * endroit. `use` : son nom dans les réglages de l'appareil (`own`) et du serveur (`server`),
 * ses modèles (`kind`), ses endroits (`places`) et ce qu'ils changent (`about`), un serveur
 * vierge (`fresh`), ses champs (`fields`), et ce qui s'ajoute (`more`).
 */
function engine(stops, use) {
  const root = rows();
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
    const focused = root.firstElementChild?.contains(document.activeElement);
    const place = where(), now = chosen();
    // Ailleurs, les modèles déjà installés restent visibles, pour libérer leur place.
    const shown = models.filter(({ id, state }) => id === now || state !== "absent").sort((a, b) => (b.id === now) - (a.id === now));
    root.replaceChildren(...[
      placePicker(use, place, change),
      ...(place === "device" ? [device()] : place === "off" ? [] : use.fields(place === "home", draw)),
      ...shown.map((model) => modelLine(model, model.id === now, redraw)),
      ...(use.more?.(place, redraw) ?? []),
    ].filter(Boolean));
    if (focused) root.firstElementChild.focus();
  };
  const load = () => redraw().catch((error) => say(error.message, true));
  load();
  // L'avancement se lit en direct, sans déranger un champ en cours de saisie.
  const still = (list) => JSON.stringify(list.map(({ progress, ...rest }) => rest));
  stops.push(every(1500, async () => {
    if (!models.some(({ state }) => state === "downloading") || root.contains(document.activeElement?.closest("wa-input, wa-select"))) return;
    const next = (await api("GET", "/api/voice").catch(() => [])).filter((model) => model.kind === use.kind);
    if (!next.length) return;
    const same = still(next) === still(models);
    models = next;
    if (!same) { draw(); return; }
    for (const model of models.filter(({ state }) => state === "downloading")) {
      const bar = root.querySelector(`[data-model="${CSS.escape(model.id)}"] > .full`);
      if (bar) renew(bar, ...modelLine(model, false, redraw).querySelector(".full").childNodes);
    }
  }));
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
  const button = h("wa-button", { size: "s", appearance: "outlined", onclick: () => { if (text.value.trim()) file.click(); else say(t("Écris d’abord le texte à afficher."), true); } }, start("upload"), t("Ajouter un fichier .onnx"));
  return [text, line(t("Modèle du mot"), t("Entraîné ailleurs, pour openWakeWord."), file, button)];
}

/** La voix entière en un choix, comme à l'écran ; `opened` ouvre le détail pour y régler un serveur. */
function simpleVoice(stops, opened, changed) {
  let models = [], serving = false;
  const box = rows(), status = rows();
  const place = () => {
    const { local, stt, tts, wake } = draft;
    // « Sur un serveur » choisi, avant même d'avoir son adresse.
    if (serving && !local.speech && !local.voice) return "server";
    if (Boolean(local.speech) !== Boolean(local.voice)) return "mixed";
    if (local.speech) return "device";
    if (Boolean(stt.address) !== Boolean(tts.address)) return "mixed";
    return stt.address ? "server" : local.word || wake.address ? "mixed" : "off";
  };
  const first = (kind, language) => { const all = models.filter((model) => model.kind === kind && !model.own); return (all.find((model) => language && model.language === language) ?? all[0])?.id ?? ""; };
  const settle = (next) => {
    const { local } = draft;
    serving = next === "server";
    if (next === "device") {
      if (!models.length) { say(t("Aucun modèle n’est proposé pour l’instant."), true); return draw(); }
      set(["local", "speech"], local.speech || first("speech"));
      set(["local", "voice"], local.voice || first("voice", languageOf()));
      set(["local", "word"], local.word || first("word"));
    } else {
      for (const key of ["speech", "voice", ...(next === "off" || draft.wake.address ? ["word"] : [])]) set(["local", key], "");
      if (next === "off") for (const key of ["stt", "tts", "wake"]) set([key, "address"], "");
      else opened();
    }
    draw();
    changed();
  };
  const PLACE = { device: [t("Dans cet appareil"), t("Conseillé. Rien ne sort d’ici, même sans Internet. Il télécharge une fois environ 900 Mo.")], server: [t("Sur un serveur"), t("Un ordinateur de la maison, ou un service en ligne.")], off: [t("Sans voix"), t("Tu écris, il répond à l’écran.")] };
  const draw = () => {
    const now = place();
    if (now === "mixed") PLACE.mixed ??= [t("Réglée à part"), t("Chaque partie est réglée sous « Avancé ».")]; else delete PLACE.mixed;
    box.replaceChildren(choice(t("Où elle se fait"), now, Object.entries(PLACE).map(([key, [name]]) => [key, name]), settle, { hint: PLACE[now][1] }));
  };
  const read = async () => {
    models = await api("GET", "/api/voice");
    const chosen = models.filter(({ id }) => Object.values({ ...draft.local, texts: null }).includes(id));
    const failed = chosen.find(({ state }) => state === "failed"), all = chosen.reduce((sum, { size }) => sum + size, 0);
    if (failed) { renew(status, caution("circle-exclamation", failed.message)); return; }
    if (!chosen.some(({ state }) => state === "downloading")) { renew(status); return; }
    const done = chosen.reduce((sum, { size, state, progress }) => sum + size * (state === "installed" ? 1 : state === "downloading" ? progress ?? 0 : 0), 0);
    const percent = Math.floor(done / all * 100);
    renew(status, h("div", { class: "line full" }, h("progress", { value: percent, max: 100, "aria-label": t("Voix d’Albert") }), h("p", { class: "about" }, t("Téléchargement : {percent} % de {size}. Tu peux quitter cette page.", { percent, size: megabytes.format(all / 1e6) }))));
  };
  draw();
  stops.push(every(2000, () => read().catch(() => {})));
  return group(t("Voix d’Albert"), t("Il t’entend, te répond à voix haute, et s’éveille quand tu l’appelles."), box, status,
    h("wa-switch", { checked: !get(["wake", "paused"]), hint: t("Éteint, le micro ne s’ouvre qu’avec le bouton. Aussi sur l’écran, à côté du visage."), onchange: (event) => set(["wake", "paused"], !event.target.checked) }, t("Écouter le mot de réveil")));
}

export function voice(root) {
  let stops = [];
  const more = h("div"), stop = () => { stops.forEach((one) => one()); stops = []; };
  const own = [];
  const show = (open) => {
    stop();
    const box = detailedVoice(stops);
    box.open = open;
    more.replaceChildren(box);
  };
  root.append(simpleVoice(own, () => { more.firstElementChild.open = true; }, () => show(more.firstElementChild.open)), more);
  show(false);
  return () => { stop(); own.forEach((one) => one()); };
}

/** Réveil, écoute et parole, chacun réglé à part. */
function detailedVoice(stops) {
  // Le mot ajouté doit apparaître dans la liste des mots de l'appareil.
  let redrawWords = async () => {};
  return advanced(
    group(t("Mot de réveil"), t("Ouvre le micro sans toucher l’écran. L’écoute reste chez toi."), engine(stops, {
      own: "word", kind: "word", server: "wake", label: t("Mot de réveil"), places: ["device", "home", "off"], fresh: () => ({ address: "", names: [] }),
      about: { off: t("Seul le bouton ouvre le micro.") }, fields: wakeServer,
      more: (_, redraw) => { redrawWords = redraw; return []; },
    })),
    group(t("Comprendre la parole"), t("Transforme ta parole en texte."), engine(stops, {
      own: "speech", kind: "speech", server: "stt", label: t("Modèle"), places: Object.keys(PLACES), fresh: newSpeech,
      about: { online: t("Ta parole lui est envoyée."), off: t("Le bouton pour parler ne marche plus : tu écris.") },
      fields: (home, draw) => speechServer("stt", 10300, home, draw),
    })),
    group(t("Voix d’Albert"), t("Lit les réponses à voix haute."), engine(stops, {
      own: "voice", kind: "voice", server: "tts", label: t("Voix"), places: Object.keys(PLACES), fresh: newSpeech,
      about: { online: t("Le texte des réponses lui est envoyé."), off: t("Les réponses restent écrites à l’écran.") },
      fields: (home, draw) => speechServer("tts", 10200, home, draw),
    })),
    group(t("Ton propre mot de réveil"), t("Le texte est montré sur l’écran à la place du nom du fichier."), ...ownWord(() => redrawWords())));
}

export function talk(root) {
  root.append(
    group(t("Après une réponse"), null,
      choice(t("Écouter de nouveau"), draft.follow_up, [["question", t("Si l’assistant pose une question")], ["always", t("Toujours, jusqu’à un silence")], ["off", t("Jamais")]], (mode) => set(["follow_up"], mode))),
    group(t("Historique"), null,
      toggle(["display", "history"], t("Garder l’historique sur l’appareil"), t("Sans photo ni son. Le désactiver efface les conversations gardées.")),
      line(t("Conversations gardées"), t("Ce qui a été dit, compris et répondu."), h("wa-button", { size: "s", appearance: "outlined", href: "#/conversations" }, t("Relire")))));
}

/** Un volume, avec sa valeur. */
const volume = (key, label, hint, min = 0) => field(["audio", key], label, { type: "number", min, max: 100, step: 5, hint }, PERCENT);

export function sound(root) {
  root.append(h("wa-spinner", {}));
  const offer = (part, label, known) => {
    const current = get(["audio", part]) || "default";
    const options = known.some(([id]) => id === current) ? known : [...known, [current, t("{current} (absent)", { current })]];
    return choice(label, current, options, (value) => set(["audio", part], value));
  };
  const draw = ({ inputs, outputs }) => live(root, (redraw) => [
    group(t("Haut-parleur"), t("Ceux de l’appareil, pas de ce navigateur."),
      offer("output", t("Haut-parleur"), outputs),
      volume("output_volume", t("Volume général"), t("En pourcentage, 20 au moins pour que les minuteurs s’entendent."), 20)),
    group(t("Micro"), t("Pour les essayer, ouvre la même page sur l’écran."),
      offer("input", t("Micro"), inputs),
      volume("input_volume", t("Sensibilité du micro"), t("En pourcentage. 50 garde le son tel qu’il arrive."))),
    group(t("Équilibre"), t("Part du volume général, en pourcentage."),
      volume("voice_volume", t("Voix d’Albert")),
      volume("notice_volume", t("Notifications"), t("Un minuteur s’entend toujours, même à zéro.")),
      volume("music_volume", t("Musique"), t("Elle baisse seule quand Albert écoute ou parle."))),
    advanced(
      group(t("Sortie de la musique"), null,
        toggle(["audio", "music_apart"], t("Autre sortie pour la musique"), t("La voix et les notifications restent sur le haut-parleur principal."), () => {
          if (get(["audio", "music_apart"]) && !get(["audio", "music_output"])) set(["audio", "music_output"], "default");
          unfold = true;
          redraw();
        }),
        // La sortie ne se choisit que si elle est à part.
        get(["audio", "music_apart"]) && offer("music_output", t("Haut-parleur de la musique"), outputs)),
      group(t("Entrée ligne"), t("Une platine ou un téléviseur, à choisir ensuite dans la page Média."),
        choice(t("Entrée"), get(["audio", "line_input"]), [["", t("Aucune")], ...inputs.filter(([id]) => id !== "default" && id !== get(["audio", "input"]))], (id) => set(["audio", "line_input"], id)),
        field(["audio", "line_name"], t("Nom de l’entrée ligne"), { maxlength: 40, placeholder: t("Platine") }),
        volume("line_volume", t("Force de l’entrée ligne")))),
  ]);
  let unfold = false;
  api("GET", "/api/device").then((device) => {
    draw(device);
    // Redessinée d'un choix fait sous « Avancé », la page le garde ouvert.
    root.addEventListener("change", () => { if (unfold) { unfold = false; root.querySelector(".advanced")?.setAttribute("open", ""); } });
  }).catch((error) => { root.replaceChildren(); say(error.message, true); });
}

export function bluetooth(root) {
  root.append(group(t("Bluetooth"), null,
    toggle(["bluetooth"], t("Activer le Bluetooth"), t("Pour jouer la musique d’un téléphone ici, ou celle d’ici sur une enceinte.")),
    line(t("Associer un appareil"), t("Un code se confirme sur l’écran : ouvre-y la même page."))));
}

export function online(root) {
  root.append(group(t("Compléments en ligne"), t("Éteints au départ : ces services apprennent ce que tu écoutes. Rien ne vient jamais du micro."),
    toggle(["online", "covers"], t("Chercher les pochettes manquantes"), t("Par MusicBrainz et Cover Art Archive, avec le titre et l’artiste.")),
    toggle(["online", "recognize"], t("Reconnaître les morceaux automatiquement"), t("Allumé, Albert cherche de temps en temps le titre qui manque à une radio ou à une entrée ligne. Éteint, une loupe dans le lecteur le cherche quand tu la touches. Une empreinte de huit secondes part vers Shazam, sans accord officiel : ce service peut cesser de répondre."))));
}

/** Tuile facultative de la page Tâches. */
export const taskTile = (root) => root.append(group(t("Page de repos"), null, toggle(["display", "tasks"], t("Montrer les tâches"), t("Un widget avec celles en cours, puis les prochaines."))));

/** Services où l'on ouvre un compte sur leur propre page. */
export function accounts(root) {
  const at = (key) => ["accounts", "server", key], box = rows();
  const server = live(box, (draw) => [
    field(at("name"), t("Nom"), { hint: t("Celui que l’application demande. Le service suit la norme OpenID Connect."), autocomplete: "off" }),
    field(at("issuer"), t("Adresse"), { placeholder: "https://comptes.exemple.ca", ...moved(at("issuer"), get(at("issuer")), [at("secret")], draw) }),
    field(at("client"), t("Numéro d’application"), { autocomplete: "off" }),
    secret(at("secret"), t("Clé"), t("Seulement si le service en demande une.")),
  ]);
  root.append(advanced(
    group(t("Comptes Microsoft"), t("Pour Outlook et les autres services de Microsoft."), field(["accounts", "microsoft"], t("Numéro d’application"), { hint: t("Inscrit dans Microsoft Entra, pour Outlook et les autres."), autocomplete: "off" })),
    group(t("Autre service de comptes"), t("Un serveur de comptes, à la maison ou sur Internet."), server)));
}

const STATES = {
  loading: ["neutral", t("Lecture en cours")],
  waiting: ["warning", t("À autoriser")],
  running: ["success", t("En marche")],
  failed: ["danger", t("En panne")],
  "per-person": ["neutral", t("Une pour chacun")],
};

const MODES = [["free", t("Libre")], ["ask", t("Demander à l’écran")], ["off", t("Désactivé")]];

/** Champ d'un réglage de module, selon sa nature. */
function setting(id, item, settings, draw) {
  const at = ["modules", id, "settings", item.key];
  if (item.kind === "secret") return secret(at, item.label);
  if (item.kind === "choice") return choice(item.label, get(at) || item.default, item.options.map(({ value, label }) => [value, label]), (value) => set(at, value), { hint: item.hint });
  if (item.kind === "toggle") return h("wa-switch", { hint: item.hint, checked: (get(at) || item.default) === "yes", onchange: (event) => set(at, event.target.checked ? "yes" : "no") }, item.label);
  const secrets = settings.filter(({ kind }) => kind === "secret").map(({ key }) => ["modules", id, "settings", key]);
  return finder(field(at, item.label, { placeholder: item.default, hint: item.hint, ...typed(item.kind, item), ...(item.kind === "url" ? { hint: t("L’application pourra joindre cette adresse. En changer efface le jeton enregistré."), ...moved(at, get(at), secrets, draw) } : {}) }), item.find);
}

const wishOf = (manifest, name) => manifest?.permissions.find((wish) => wish.name === name);
/** Vrai si le module garde des données ou des fichiers. */
const keeps = (manifest) => Boolean(wishOf(manifest, "database") ?? wishOf(manifest, "files"));

/** Ce qu'un module reçoit de la position, comme `Position::at` et `line`. */
function received({ address, place, country, latitude, longitude }, answer) {
  if (!answer || answer === "denied") return "";
  if (answer === "granted" && address) return address;
  if (answer !== "approximate" && place) return [place, country].filter(Boolean).join(", ");
  const round = (degrees) => (answer === "granted" ? degrees : Math.round(degrees * 10) / 10);
  return [`${round(latitude)} ; ${round(longitude)}`, country].filter(Boolean).join(", ");
}

/** De quoi répondre à une permission. `label` et `about` disent laquelle, ou à qui. */
function permission({ id, uses }, wish, label, about) {
  const at = ["modules", id, "permissions"];
  // Une permission nécessaire est accordée avec le module ; une autre attend une réponse.
  const answer = get(at)[wish.name] ?? (wish.optional ? null : "granted");
  const put = (value) => set(at, { ...get(at), [wish.name]: value });
  const hint = [wish.why, about,
    answer === null ? t("Pas encore décidé : il te la demandera au premier besoin.") : !wish.optional && t("Sans elle, l’application s’arrête."),
    uses[wish.name] && t("Dernier usage : {time}", { time: when(uses[wish.name]) })].filter(Boolean).map((text) => (/[.!?]$/.test(text) ? text : `${text}.`)).join(" ");
  if (wish.name === "location") {
    const exact = wish.level === "exact", town = exact || wish.level === "city";
    const now = answer === "granted" && !exact || answer === "city" && !town ? (town ? "city" : "approximate") : answer ?? "";
    const given = draft.position && received(draft.position, now);
    return choice(label, now,
      [["denied", t("Non")], ["approximate", t("À 10 km près")], town && ["city", t("Ville")], exact && ["granted", t("Exacte")]].filter(Boolean), put,
      { hint: [hint, given && t("Il reçoit : {place}", { place: given })].filter(Boolean).join(" "), placeholder: t("À décider") });
  }
  return h("wa-switch", { checked: answer !== null && answer !== "denied", hint, onchange: (event) => put(event.target.checked ? "granted" : "denied") }, label);
}

/** Vrai si ce fichier est autorisé : l'accord est donné une fois, pour tous les exemplaires. */
function isAllowed({ id, digest }) {
  const base = draft.modules[baseOf(id)];
  return Boolean(base?.enabled && base.approved === digest && draft.modules[id]?.enabled);
}
const nameOf = ({ id, manifest }) => (ownerOf(id) && manifest ? t("{name}, la tienne", manifest) : manifest?.name ?? id);

/** Chaque permission, et les modules autorisés qui la demandent. */
export function permissions(root) {
  const allowed = installed.filter((module) => (person.admin || ownerOf(module.id)) && isAllowed(module));
  const groups = known.map(({ name, title, about }) => {
    const asking = allowed.filter(({ manifest }) => wishOf(manifest, name));
    return asking.length > 0 && group(title, about, asking.map((module) => permission(module, wishOf(module.manifest, name), nameOf(module))));
  }).filter(Boolean);
  if (groups.length) root.append(...groups);
  else root.append(empty("puzzle-piece", t("Aucune permission"), t("Les applications que tu autorises et ce qu’elles demandent apparaîtront ici.")));
}

/** Où est la maison : une adresse ou une ville cherchée, ou des coordonnées. */
export function position(root) {
  let found = null;
  live(root, (draw) => {
    const at = ["position"], now = get(at);
    const put = (part) => set(at, { place: "", country: "", latitude: 0, longitude: 0, ...get(at), ...part });
    const search = h("wa-input", { label: t("Adresse ou ville"), placeholder: t("275, rue Notre-Dame Est, Montréal"), hint: t("Avec l’adresse complète, un trajet part de chez toi ; une ville suffit pour la météo. Ce que tu écris part vers OpenStreetMap, seulement quand tu cherches."), onkeydown: (event) => { if (event.key === "Enter") button.click(); } });
    const button = h("wa-button", { appearance: "outlined", onclick: async () => {
      button.loading = true;
      try { found = await api("POST", "/api/places", { text: search.value ?? "" }); draw(); } catch (error) { say(error.message, true); } finally { button.loading = false; }
    } }, start("magnifying-glass"), t("Chercher"));
    const text = (key, label, props, read = (value) => value) => h("wa-input", { label, ...props, value: String(now?.[key] ?? ""), onchange: (event) => { const value = read((event.target.value ?? "").trim()); if (value !== null) put({ [key]: value, ...(key !== "address" && { centre: null }) }); draw(); } });
    // « 45,5 » se lit comme « 45.5 » ; le reste ne change rien.
    const degrees = (value) => (value && Number.isFinite(Number(value.replace(",", "."))) ? Number(value.replace(",", ".")) : null);
    return [
      group(t("Où est la maison"), t("Elle reste ici. Une application ne la reçoit que si tu le lui permets : l’adresse, la ville, ou à dix kilomètres près. Voir Applications > Permissions."),
        now ? line(now.address || [now.place, now.country].filter(Boolean).join(", ") || t("Sans nom"), `${now.latitude}, ${now.longitude}`, h("wa-button", { size: "s", appearance: "outlined", variant: "danger", onclick: () => { set(at, null); draw(); } }, start("trash"), t("Effacer")))
          : caution("globe", t("Pas encore indiquée. Les applications qui en ont besoin te demanderont une ville."))),
      group(t("Chercher"), null, search, h("div", { class: "line" }, button),
        found?.map(({ about, position }) => line((position.address ?? "").split(`, ${position.place}`)[0] || position.place, about, h("wa-button", { size: "s", appearance: "outlined", "aria-label": `${t("Choisir")} : ${position.place}, ${about}`, onclick: () => { found = null; set(at, position); draw(); } }, t("Choisir")))),
        found?.length === 0 && caution("circle-exclamation", t("Rien trouvé. Essaie avec le numéro, la rue et la ville, ou la ville seule."))),
      advanced(group(t("Saisir à la main"), null,
        text("address", t("Adresse complète")),
        text("place", t("Nom du lieu")), text("country", t("Pays, en deux lettres"), { maxlength: 2, placeholder: "CA" }, (value) => value.toUpperCase()),
        text("latitude", t("Latitude"), { inputmode: "decimal", placeholder: "45.50884" }, degrees), text("longitude", t("Longitude"), { inputmode: "decimal", placeholder: "-73.58781" }, degrees))),
    ];
  });
}

/** Hôtes que le module demande, un interrupteur chacun, puis ceux ajoutés à la main. */
function hosts(id, asked) {
  const at = ["modules", id, "hosts"];
  // Une adresse a pu être permise en entier, avant que chaque permission ait les siennes.
  const whole = (host) => host.split(" ")[0];
  const known = asked.flatMap(({ host }) => [host, whole(host)]);
  const extra = { read: () => get(at).filter((host) => !known.includes(host)).join(", "), write: (text) => [...get(at).filter((host) => known.includes(host)), ...LIST.write(text)] };
  return group(t("Adresses permises"), asked.length ? t("Tout le reste est bloqué.") : t("Cette application ne demande aucune adresse fixe."),
    asked.map((access) => h("wa-switch", {
      checked: get(at).some((host) => host === access.host || host === whole(access.host)), hint: [warning(access), access.why || t("L’application ne dit pas à quoi sert cette adresse.")].filter(Boolean).join(" "),
      onchange: (event) => set(at, event.target.checked ? [...get(at), access.host] : get(at).filter((other) => other !== access.host && other !== whole(access.host))),
    }, `${place(access)}${access.means.length === 1 ? ` · ${access.means[0]}` : ""}`)),
    field(at, t("Autres hôtes permis"), { placeholder: t("api.exemple.ca, serveur:8123"), hint: t("Séparés par des virgules.") }, extra));
}

function tool(id, item, settings, draw) {
  const at = ["modules", id, "tools"];
  const mode = get(at)[item.name] ?? item.mode;
  return rows(
    choice(item.title || item.name, mode, MODES, (value) => { set(at, { ...get(at), [item.name]: value }); draw(); }, { hint: item.description }),
    mode !== "off" && settings.filter((other) => other.tool === item.name).map((other) => setting(id, other, settings, draw)));
}

const CHANNELS = [["show", t("Afficher et sonner")], ["silent", t("Garder en silence")], ["analyze", t("Analyser avec l’assistant")], ["off", t("Ne rien montrer")]];

/** Une sorte de notification du module, et ce que l'on en fait. */
function channel(id, item, draw) {
  const at = ["modules", id, "channels"];
  const chosen = get(at)[item.name] ?? { mode: item.mode === "analyze" ? "show" : item.mode, prompt: "", tools: false };
  const change = (part) => set(at, { ...get(at), [item.name]: { ...chosen, ...get(at)[item.name], ...part } });
  return rows(
    choice(item.title || item.name, chosen.mode, CHANNELS, (mode) => { change({ mode }); draw(); }, { hint: item.description || undefined }),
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
  return group(t("Données"), null,
    field(["modules", id, "storage"], t("Place accordée, en Mo"), { type: "number", min: "1", max: "1000", step: "1", hint: t("De 1 à 1000. Une limite plus basse que la place déjà prise garde les données, et refuse d’en ajouter.") }, SPACE),
    line(t("Place prise"), used ? t("{spent} utilisés. Seule cette application lit ces données.", { spent }) : t("Rien de gardé pour l’instant."),
      used > 0 && h("wa-button", { size: "s", appearance: "outlined", variant: "danger", onclick: (event) => erase(id, name, event.currentTarget) }, start("eraser"), t("Effacer ses données"))));
}

/** Contrat d'un module, et quoi mettre à jour s'il n'est pas pris en charge. */
function contractLine({ name, support }) {
  if (support === "supported") return line(t("API"), null, h("span", { class: "value" }, name));
  return caution("circle-exclamation", support === "outdated" ? t("API {name} : installe une nouvelle version de cette application.", { name }) : t("API {name} : mets d’abord AlbertOS à jour.", { name }));
}

/** Adresse d'une règle, sans ses moyens. */
const place = ({ host, width }) => ({ secure: t("tout Internet, chiffré"), clear: t("tout Internet, non chiffré") }[width] ?? host.split(" ")[0]);
/** Ce qu'une règle large permet, dit avant l'accord ; rien pour un hôte et un port. */
function warning({ host, width, means }) {
  const free = means.some((name) => name !== "media");
  if (width === "device") return t("Cette application pourra joindre tous les services de {host}.", { host: host.split(":*")[0] });
  if (width === "secure") return free ? t("Cette application pourra envoyer ce qu’elle sait à n’importe quel site d’Internet.") : t("Cette application pourra jouer un média de n’importe quel site d’Internet, et glisser quelques données dans son adresse.");
  if (width === "clear") return free ? t("Cette application pourra envoyer ce qu’elle sait à n’importe quel site d’Internet, sans chiffrement : le réseau peut le lire ou le changer.") : t("Cette application pourra jouer un média non chiffré de n’importe quel site d’Internet : le réseau peut le lire ou le changer.");
  return null;
}

/** Ce qu'un module demande, à lire avant de l'autoriser. */
function wishes(manifest, entry) {
  const { settings = [], tools = [], hosts: asked = [], channels = [], lists = [] } = manifest;
  const wish = (name, text, strong) => h("li", {}, icon(name), strong ? h("strong", {}, text) : h("span", {}, text));
  return h("ul", { class: "asks" }, [
    wish("globe", asked.length ? t("à joindre {hosts}", { hosts: asked.map((access) => (access.why ? `${place(access)} (${access.why.toLowerCase()})` : place(access))).join(", ") }) : t("aucune adresse fixe")),
    ...asked.map(warning).filter(Boolean).map((text) => wish("triangle-exclamation", text, true)),
    manifest.media?.open && wish("play", t("à ouvrir des médias dans la page Média, quand tu le demandes")),
    manifest.media?.source && wish("music", t("à proposer des médias : {title}", manifest.media.source)),
    (settings.some(({ kind }) => kind === "url") || lists.some(({ fields }) => fields.some(({ kind }) => kind === "url"))) && wish("globe", t("à joindre l’adresse que tu saisiras")),
    keeps(manifest) && wish("cubes", t("à garder des données sur l’appareil, {storage} Mo au plus", { storage: entry.storage })),
    ...["location", "credentials", "background"].map((name) => [wishOf(manifest, name), known.find((one) => one.name === name)]).filter(([asked]) => asked)
      .map(([{ why, optional, level }, { title: usual }]) => { const title = level === "exact" ? t("Adresse exacte de la maison") : level === "city" ? t("Ville de la maison") : usual; const notes = [why?.toLowerCase(), optional && t("facultatif")].filter(Boolean).join(", "); return wish("lock", notes ? `${title.toLowerCase()} (${notes})` : title.toLowerCase()); }),
    channels.length > 0 && wish("comments", t("à t’envoyer des notifications : {names}", { names: channels.map((item) => item.title || item.name).join(", ") })),
    wish("wrench", tools.length ? tn(tools.length, "à offrir {n} outil à l’assistant : {names}", "à offrir {n} outils à l’assistant : {names}", { names: tools.map((item) => item.title || item.name).join(", ") }) : t("aucun outil")),
  ].filter(Boolean));
}

/** L'exemplaire de la personne, s'il y en a un : dans la page, il ne fait qu'un avec le module. */
const mineOf = ({ id }) => person.me ? installed.find((module) => module.id === `${baseOf(id)}@${person.me}`) : undefined;

/** Situation d'un module, tant que ce qui a changé n'est pas enregistré. */
function situation(module) {
  const mine = mineOf(module);
  if (module.state === "per-person" && mine) return situation(mine);
  const { id, state } = module, enabled = isAllowed(module);
  const off = ownerOf(id) || (saved.modules[id]?.approved && !saved.modules[id].enabled);
  if (off && !enabled && state === "waiting") return ["neutral", t("Éteinte")];
  return enabled && state === "waiting" ? ["brand", t("À enregistrer")] : STATES[state];
}
const dot = ([tone, text]) => h("span", { class: `state ${tone}` }, text);

/** Avoir son propre exemplaire d'un module, ou l'éteindre. */
function take(id, draw) {
  const own = `${baseOf(id)}@${person.me}`;
  return h("wa-switch", { checked: Boolean(draft.modules[own]?.enabled), hint: t("Tu as la tienne, avec tes réglages, tes comptes et tes données. Personne d’autre ne les voit."), onchange: (event) => {
    const on = event.target.checked;
    // Jamais pris, il ne laisse aucune trace s'il ne l'est finalement pas.
    if (!on && !saved.modules[own]) { delete draft.modules[own]; notify(dirty()); } else set(["modules", own], { guest: false, settings: {}, tools: {}, channels: {}, ...draft.modules[own], enabled: on });
    draw();
  } }, t("M’en servir"));
}

/** Qui se sert d'un module de la maison ; rien tant qu'il n'y a pas de profil. */
function sharing(id, { scope, tools }, draw) {
  if (!person.people.length) {
    // Propre à chacun, il ne sert à personne tant qu'il n'y a pas de profil.
    return !scope.includes("house") && group(t("Qui s’en sert"), null, line(t("Chacun a la sienne : crée d’abord ton profil."), null, h("wa-button", { variant: "brand", href: "#/profils" }, t("Créer mon profil"))));
  }
  const at = ["modules", id], entry = get(at), house = scope.includes("house");
  const members = person.people.filter(({ admin }) => !admin), everyone = members.map((one) => one.id);
  const review = house && entry.guest == null;
  const rows = [
    scope.includes("user") && person.me && take(id, draw),
    house && h("wa-switch", { checked: entry.guest !== false, hint: t("Par n’importe qui devant l’écran : ses outils, ses widgets, ses boutons et ses notifications."), onchange: (event) => { set([...at, "guest"], event.target.checked); draw(); } }, t("Utilisable sans profil")),
    review && line(dot(["warning", t("À revoir")]), t("Installée avant les profils, elle est restée ouverte à tous."), h("wa-button", { size: "s", appearance: "outlined", onclick: () => { set([...at, "guest"], true); draw(); } }, t("La laisser ouverte"))),
    ...(house && entry.guest === true ? tools.map((tool) => h("wa-switch", { checked: entry.guest_tools[tool.name] ?? !tool.private, hint: tool.private ? t("L’application le déconseille.") : undefined, onchange: (event) => set([...at, "guest_tools"], { ...entry.guest_tools, [tool.name]: event.target.checked }) }, t("Sans profil : {tool}", { tool: tool.title || tool.name }))) : []),
    ...members.map((one) => h("wa-switch", { checked: !entry.members || entry.members.includes(one.id), onchange: (event) => {
      const chosen = (get([...at, "members"]) ?? everyone).filter((other) => other !== one.id);
      if (event.target.checked) chosen.push(one.id);
      // Permis à tous, il l'est aussi à qui arrivera plus tard.
      if (everyone.every((other) => chosen.includes(other))) { delete get(at).members; notify(dirty()); } else set([...at, "members"], chosen.sort());
    } }, one.name)),
  ].filter(Boolean);
  return rows.length > 0 && group(t("Qui s’en sert"), t("Chacun, ou seulement qui tu choisis. Un administrateur peut toujours s’en servir."), rows);
}

/** Listes d'un module, dessinées une seule fois : régler autre chose dans la page garde le
    formulaire en cours. */
function listsOf(id) {
  const boxes = new Map();
  return (lists) => lists.map((item) => {
    if (!boxes.has(item.name)) boxes.set(item.name, list(id, item));
    return group(item.title, item.hint, boxes.get(item.name));
  });
}

/** La panne, et le bouton qui relance. */
const trouble = ({ id, error }) => error ? [caution("circle-exclamation", error),
  line(t("Vérifie ses réglages, puis relance-la."), null, h("wa-button", { size: "s", variant: "brand", onclick: async (event) => {
    const button = event.currentTarget;
    button.loading = true;
    try { await api("POST", `/api/modules/${encodeURIComponent(id)}/restart`); say(t("Elle redémarre.")); } catch (problem) { say(problem.message, true); }
    button.loading = false;
  } }, start("rotate-right"), t("Relancer")))] : [];

/** Réglages d'un exemplaire : les siens et ses listes, puis ses permissions, puis ce qui se replie. */
function ownParts({ id, state, manifest, used }, name, drawLists, erase, draw) {
  const { settings, tools, lists, channels, permissions: asked } = manifest;
  const own = settings.filter((item) => !tools.some(({ name: tool }) => tool === item.tool));
  return {
    main: [
      own.length > 0 && group(t("Réglages"), null, own.map((item) => setting(id, item, settings, draw))),
      // Une liste se règle dans un module en marche, et s'enregistre d'elle-même.
      ...(state === "running" ? drawLists(lists) : []),
    ],
    allowed: [
      channels.length > 0 && group(t("Notifications"), t("Ce qu’il advient de chacune."), channels.map((item) => channel(id, item, draw))),
      asked.length > 0 && group(t("Permissions"), t("Ce qu’elle peut faire. Tu peux changer d’avis à tout moment."), asked.map((wish) => { const { title, about } = known.find(({ name: one }) => one === wish.name); return permission({ ...installed.find((one) => one.id === id), id }, wish, title, about); })),
    ],
    more: [
      tools.length > 0 && group(t("Outils"), t("Quand Albert s’en sert."), tools.map((item) => tool(id, item, settings, draw))),
      keeps(manifest) && storage(id, name, used, erase),
    ],
  };
}
/** Ce qui est sous « Avancé » reste ouvert quand la page se redessine. */
const folded = (unfold, groups) => {
  const box = advanced(...groups.filter(Boolean));
  box.open = unfold.open;
  box.addEventListener("toggle", () => { unfold.open = box.open; });
  return box;
};

/** Page d'un module pour qui ne règle que le sien. */
function ownDetail(module, erase, unfold) {
  const mine = mineOf(module), one = mine ?? module, { manifest } = one, drawLists = listsOf(one.id);
  return live(h("div", { class: "groups" }), (draw) => {
    if (!manifest) return [group(module.id, null, line(t("État"), null, dot(situation(module))))];
    const each = manifest.scope.includes("user"), on = mine && isAllowed(mine);
    const head = group(manifest.name, manifest.description, line(t("État"), null, dot(situation(module))),
      on && trouble(mine), each ? take(module.id, draw) : caution("lock", t("Elle sert à toute la maison : un administrateur la règle.")));
    if (!on) return [head];
    const parts = ownParts(mine, manifest.name, drawLists, erase, draw);
    return [head, ...parts.main, ...parts.allowed, parts.more.some(Boolean) && folded(unfold, parts.more)];
  });
}

/** Page d'un module : d'abord ce qui sert, puis « Avancé ». `next` : fiche plus récente du
    magasin, à installer par `install`. */
function detail(module, next, offer, { remove, erase, install, agree, unfold }) {
  if (!person.admin) return ownDetail(module, erase, unfold);
  const { id, manifest, digest, used, contract } = module, mine = mineOf(module);
  // Propre à chacun, il n'a rien à régler pour la maison.
  const house = manifest?.scope.includes("house"), shown = mine ?? module;
  const at = ["modules", id], drawLists = listsOf(shown.id);
  const { hosts: asked = [] } = manifest ?? {};
  const name = manifest?.name ?? next?.name ?? id;
  // D'un module qu'il ne lit pas, l'appareil ne sait rien de plus que le contrat.
  const unread = contract && contract.support !== "supported";
  return live(h("div", { class: "groups" }), (draw) => {
    const entry = get(at);
    const enabled = entry.enabled && entry.approved === digest;
    const changed = entry.approved && entry.enabled && !enabled;
    const head = group(name, manifest?.description, line(t("État"), null, dot(situation(module))),
      unread ? contractLine(contract) : trouble(shown),
      next && line(t("Version {version} disponible", next), next.notes.length > 0 && h("ul", {}, next.notes.map((note) => h("li", {}, note))),
        h("wa-button", { size: "s", variant: "brand", onclick: (event) => install(next, event.currentTarget) }, start("download"), t("Mettre à jour"))),
      enabled && !unread && house && h("wa-switch", { checked: true, hint: t("Éteinte, elle ne fait plus rien, et garde ses réglages."), onchange: () => { set([...at, "enabled"], false); draw(); } }, t("Se servir de cette application")));
    const removal = h("div", { class: "sheet" }, line(t("Retirer cette application"), t("Partent avec elle : ses réglages, ses données et ses fichiers, ses permissions, ses favoris et ses widgets. Un compte dont elle seule se sert aussi."), h("wa-button", { size: "s", appearance: "outlined", variant: "danger", onclick: (event) => remove(id, name, event.currentTarget) }, start("trash"), t("Retirer"))));
    const details = group(t("Détails"), null, line(t("Version"), manifest?.id ?? id, h("span", { class: "value" }, manifest?.version || t("Version inconnue"))),
      contract && !unread && contractLine(contract),
      line(t("Ses échanges"), t("Ce qu’elle envoie et reçoit."), h("wa-button", { size: "s", appearance: "outlined", href: `#/journal?source=${encodeURIComponent(id)}` }, t("Ouvrir le journal"))));
    if (unread || !manifest) return [head, removal, folded(unfold, [details])];
    if (!enabled) return [group(changed ? t("Une nouvelle version attend ton accord") : t("Cette application demande"),
      changed && (used ? t("Son fichier a changé. La nouvelle version attend ton accord. Elle retrouvera tes réglages et les données déjà gardées : n’accepte que si tu sais d’où vient ce fichier.") : t("Son fichier a changé. La nouvelle version attend ton accord.")),
      wishes(manifest, entry), h("div", { class: "line" }, h("wa-button", { variant: "brand", onclick: (event) => agree(module, event.currentTarget) }, start("check"), changed ? t("Accepter cette version") : t("Autoriser")))), head, removal, folded(unfold, [details])];
    const useful = house || (mine && isAllowed(mine));
    const parts = useful ? ownParts(shown, name, drawLists, erase, draw) : { main: [], allowed: [], more: [] };
    return [head, ...parts.main, sharing(id, manifest, draw), ...parts.allowed, removal, folded(unfold, [parts.more[0],
      hosts(id, asked),
      wishOf(manifest, "background") && group(t("Travail en arrière-plan"), null, field(["modules", id, "minutes"], t("Durée permise à une tâche, en minutes"), { type: "number", min: 1, max: 240, hint: t("De 1 à 240. Plus longue, elle est arrêtée.") }, MINUTES)),
      parts.more[1], details])];
  });
}

/** Compare deux versions comme 0.10.0 et 0.9.2. */
const compare = (one, other) => one.localeCompare(other, "en", { numeric: true });
const megabytes = new Intl.NumberFormat(locale, { style: "unit", unit: "megabyte", maximumFractionDigits: 1 });

const isSame = ({ identity }, item) => identity === item.id;
const isNewer = (known, item) => compare(item.version, known.manifest?.version ?? "") > 0;

const newer = (offered) => (module) => offered?.find((item) => isSame(module, item) && isNewer(module, item) && item.contract.support === "supported");

/** Relit les modules installés et les réglages qui vont avec. */
async function reread() {
  installed = await api("GET", "/api/modules");
  await refresh();
}

const CATEGORIES = { home: t("Maison"), media: t("Médias"), info: t("Infos et trajets"), organize: t("Organisation"), security: t("Sécurité"), other: t("Autres") };
/** Icône d'un module, dans un carré à sa couleur. */
const badge = ({ drawing: shape }) => h("span", { class: "badge" }, shape ? drawing(shape) : icon("puzzle-piece"));

/** Ce que le magasin dit de plus d'un module, installé ou non. */
function presented(offer) {
  if (!offer) return [];
  return [
    offer.images.length > 0 && group(t("À l’écran"), null, h("div", { class: "pictures" }, offer.images.map((file) => h("img", { src: `/api/store/images/${encodeURIComponent(file)}`, alt: t("Widgets de {name}", offer), loading: "lazy", onerror: (event) => event.target.remove() })))),
    offer.history.length > 0 && group(t("Nouveautés"), null, offer.history.map(([version, notes]) => h("div", { class: "news" }, h("strong", {}, version), h("ul", {}, notes.map((note) => h("li", {}, note)))))),
  ].filter(Boolean);
}

/** Page d'un module que l'appareil n'a pas encore. */
function offerPage(offer, install) {
  const { name, description, manifest, signed, version, contract, author, size, guide } = offer;
  return h("div", { class: "groups" },
    group(name, description,
      manifest && h("div", { class: "asks-title" }, t("Elle demande :")), manifest && wishes(manifest, { hosts: [], storage: 10 }),
      manifest && caution("users", manifest.scope.includes("house") ? t("Elle sert à toute la maison. Tu pourras choisir qui s’en sert.") : t("Chacun a la sienne, avec ses réglages et ses données. Tu auras la tienne tout de suite.")),
      line(signed ? t("Signée par AlbertOS") : t("Non signée"), signed ? author : [author, t("Installe-la seulement si tu connais son auteur.")].filter(Boolean).join(". "), dot(signed ? ["success", t("Vérifiée")] : ["warning", t("À vérifier")])),
      contract.support === "supported"
        ? line(t("Version {version}", { version }), megabytes.format(size / 1e6), h("wa-button", { variant: "brand", onclick: (event) => install(offer, event.currentTarget) }, start("download"), manifest ? t("Installer et autoriser") : t("Installer")))
        : contractLine(contract),
      guide && line(t("Mode d’emploi"), t("Sur le site de son auteur."), h("wa-button", { size: "s", appearance: "outlined", href: guide, target: "_blank", rel: "noopener noreferrer" }, t("Ouvrir")))),
    ...presented(offer));
}

/** Installe par `send`, attend que l'appareil ait lu le module, puis le dit. */
async function add(send, trigger, done) {
  trigger.loading = true;
  try {
    const { id, updated } = await send();
    // L'appareil compile le module avant de le décrire.
    await new Promise((resolve) => setTimeout(resolve, 2500));
    await reread();
    const ready = isAllowed(installed.find((module) => module.id === id) ?? {});
    say(updated ? t("Application mise à jour, avec ses réglages. Accepte cette version pour la démarrer.") : ready ? t("Application installée.") : t("Application installée. Autorise-la pour la démarrer."));
    done(id);
  } catch (error) { say(error.message, true); } finally { trigger.loading = false; }
}
/** `agreed` : ce qu'il demande vient d'être lu, l'installer l'autorise. */
const fromStore = (item, agreed = false) => () => api("POST", `/api/store/${encodeURIComponent(item.id)}`, { agreed });

// Gardé d'une visite à l'autre : le relire ne redessine la page que s'il a changé.
let shelf = null;

export function modules(root, { argument }) {
  let offered = shelf, chosen = argument;
  const side = h("nav", { "aria-label": t("Mes applications"), class: "side" });
  const view = h("div", { class: "view" });
  const box = h("div", { class: `split${chosen ? " chosen" : ""}` }, side, view);
  const actions = {
    unfold: { open: false },
    install: (item, trigger) => add(fromStore(item), trigger, draw),
    agree: async ({ id, digest }, trigger) => {
      trigger.loading = true;
      try {
        await api("POST", `/api/modules/${encodeURIComponent(id)}/agree`, { digest });
        await reread();
        draw();
      } catch (error) { trigger.loading = false; say(error.message, true); }
    },
    remove: async (id, name, trigger) => {
      if (!confirm(t("Retirer {name} ? Ses réglages, ses secrets, ses permissions et ses données seront effacés. Impossible de revenir en arrière.", { name }))) return;
      trigger.loading = true;
      try {
        await api("DELETE", `/api/modules/${encodeURIComponent(id)}`);
        // Un changement en cours sur ce module ne doit pas le remettre dans la configuration.
        for (const config of [saved, draft]) { delete config.modules[id]; delete config.display.hidden[id]; }
        await reread();
        say(t("Application retirée."));
        if (argument) location.hash = "#/modules"; else { chosen = ""; draw(); }
      } catch (error) { trigger.loading = false; say(error.message, true); }
    },
    erase: async (id, name, trigger) => {
      if (!confirm(t("Effacer les données de {name} ? Ses réglages restent. Impossible de revenir en arrière.", { name }))) return;
      trigger.loading = true;
      try {
        await api("DELETE", `/api/modules/${encodeURIComponent(id)}/data`);
        installed = await api("GET", "/api/modules");
        draw();
        say(t("Données effacées. L’application redémarre."));
      } catch (error) { trigger.loading = false; say(error.message, true); }
    },
  };
  const draw = () => {
    if (!installed.length) {
      root.replaceChildren(empty("puzzle-piece", t("Aucune application"), t("Une application apprend de nouvelles choses à Albert, et ajoute des widgets à l’écran."), person.admin && h("wa-button", { variant: "brand", href: "#/magasin" }, t("Ouvrir le magasin"))));
      return;
    }
    const decoded = decodeURIComponent(chosen || "");
    // Celui de la personne se montre avec le module dont il vient.
    const listed = installed.filter(({ id }) => !ownerOf(id));
    // Sur un grand écran, le premier s'ouvre de lui-même.
    const shown = listed.find(({ id }) => id === baseOf(decoded)) ?? listed[0];
    const update = newer(offered);
    side.replaceChildren(h("div", { class: "sheet" }, listed.map((module) => h("a", { class: "line pick", href: `#/modules/${encodeURIComponent(module.id)}`, "aria-current": module === shown ? "true" : undefined },
      badge(module), h("div", { class: "line-text" }, h("div", { class: "line-label" }, module.manifest?.name ?? module.id),
        update(module) && h("div", { class: "about" }, t("Version {version} disponible", update(module)))),
      dot(situation(module))))));
    view.replaceChildren(h("wa-button", { class: "back", size: "s", appearance: "plain", href: "#/modules" }, start("arrow-left"), t("Mes applications")), detail(shown, update(shown), offered?.find((item) => isSame(shown, item)), actions));
    if (!box.isConnected) root.replaceChildren(box);
  };
  draw();
  if (person.admin) api("GET", "/api/store").then((found) => {
    const same = JSON.stringify(found) === JSON.stringify(offered);
    offered = shelf = found;
    if (!same && !writing()) draw();
  }).catch(() => {});
  // Un module en cours de lecture change d'état sans action de la personne.
  // La place prise et le dernier usage de chaque permission bougent sans cesse : ils ne
  // suffisent pas à tout redessiner.
  const glance = (list) => JSON.stringify(list.map(({ used, uses, ...rest }) => rest));
  const look = async (always) => {
    const next = await api("GET", "/api/modules").catch(() => null);
    const same = next && glance(next) === glance(installed);
    if (!next || (!always && same)) return;
    const before = JSON.stringify(saved);
    await refresh();
    if (same && before === JSON.stringify(saved)) return;
    // La personne a pu commencer à écrire entre-temps : la prochaine lecture s'en chargera.
    if (writing()) return;
    installed = next;
    draw();
  };
  // Redessiner effacerait aussi les appareils qu'une recherche vient de trouver, et le
  // formulaire ouvert d'une liste : la vérifier suffit à changer l'état du module.
  // Un bouton qui garde le focus n'empêche pas de montrer un accord donné à l'écran.
  const writing = () => root.querySelector(".found:not(:empty), form") || root.contains(document.activeElement) && document.activeElement.matches("wa-input, wa-textarea, wa-select");
  const timer = setInterval(() => { if (!document.hidden && !dirty() && !writing()) look(false); }, 3000);
  // Ce que la page savait peut dater : l'écran a pu accepter un module depuis.
  look(true).catch(() => {});
  return () => clearInterval(timer);
}

export function store(root, { actions, argument }) {
  let offered = null, trouble = "", text = "", category = "";
  const show = (id) => { location.hash = `#/modules/${encodeURIComponent(id ?? "")}`; };
  const file = h("input", {
    type: "file", accept: ".wasm", hidden: true,
    onchange: () => {
      const [chosenFile] = file.files;
      file.value = "";
      if (chosenFile) add(() => api("PUT", `/api/modules/${encodeURIComponent(chosenFile.name.replace(/\.wasm$/i, ""))}`, chosenFile), button, show);
    },
  });
  const button = h("wa-button", { size: "s", appearance: "outlined", onclick: () => file.click() }, start("upload"), t("Installer un fichier .wasm"));
  actions.append(button, file);
  const card = (item) => {
    const known = installed.find((module) => isSame(module, item));
    const fresh = known && isNewer(known, item);
    const readable = item.contract.support === "supported";
    const page = known ? `#/modules/${encodeURIComponent(known.id)}` : `#/magasin/${encodeURIComponent(item.id)}`;
    return h("section", { class: "sheet shop" },
      h("a", { class: "shop-text", href: page }, h("div", { class: "shop-name" }, badge(item), h("h2", {}, item.name)), h("p", { class: "about" }, item.description),
        fresh && item.notes.length > 0 && h("ul", { class: "about" }, item.notes.map((note) => h("li", {}, note))),
        !readable && contractLine(item.contract)),
      h("div", { class: "line" }, h("div", { class: "about" }, [item.signed ? t("Signée par AlbertOS") : t("Non signée"), item.version, megabytes.format(item.size / 1e6)].join(" · ")),
        h("div", { class: "line-end" }, known && !fresh ? [dot(["success", t("Installée")]), h("wa-button", { size: "s", appearance: "plain", "aria-label": `${t("Régler")} : ${item.name}`, href: `#/modules/${encodeURIComponent(known.id)}` }, t("Régler"))]
          : !readable ? null
            : fresh ? h("wa-button", { size: "s", variant: "brand", "aria-label": `${t("Mettre à jour")} : ${item.name}`, onclick: (event) => add(fromStore(item), event.currentTarget, show) }, start("download"), t("Mettre à jour"))
              // Ce qu'il demande se lit avant de l'installer.
              : h("wa-button", { size: "s", appearance: "outlined", "aria-label": `${t("Voir")} : ${item.name}`, href: page }, t("Voir")))));
  };
  const shelf = h("div", { class: "shops" });
  const fill = () => {
    const words = fold(text).split(/\s+/).filter(Boolean);
    const found = offered.filter((item) => (!category || item.category === category) && words.every((word) => fold(`${item.name} ${item.description}`).includes(word)));
    shelf.replaceChildren(...(found.length ? found.map(card) : [h("p", { class: "about" }, t("Aucune application ne correspond."))]));
  };
  const finder = () => {
    fill();
    const present = Object.keys(CATEGORIES).filter((key) => offered.some((item) => item.category === key));
    return h("div", { class: "groups" }, h("div", { class: "finder" },
      h("wa-input", { type: "search", label: t("Chercher"), placeholder: t("météo, radio…"), value: text, "with-clear": "", oninput: (event) => { text = event.target.value ?? ""; fill(); } }),
      h("wa-select", { label: t("Catégorie"), value: category || "all", onchange: (event) => { category = event.target.value === "all" ? "" : event.target.value; fill(); } }, h("wa-option", { value: "all" }, t("Toutes")), present.map((key) => h("wa-option", { value: key }, CATEGORIES[key])))), shelf);
  };
  const opened = () => {
    const wanted = decodeURIComponent(argument || ""), item = offered.find(({ id }) => id === wanted);
    if (!item) return null;
    return h("div", { class: "view" }, h("wa-button", { class: "back shown", size: "s", appearance: "plain", href: "#/magasin" }, start("arrow-left"), t("Magasin")), offerPage(item, (chosen, trigger) => add(fromStore(chosen, Boolean(chosen.manifest)), trigger, show)));
  };
  const visit = async () => {
    offered = null;
    trouble = "";
    draw();
    try { offered = await api("GET", "/api/store"); } catch (error) { trouble = error.message; }
    draw();
  };
  const draw = () => {
    const one = argument && offered && opened();
    if (one) { root.replaceChildren(one); return; }
    root.replaceChildren(
    trouble ? empty("circle-exclamation", t("Magasin injoignable"), trouble, h("wa-button", { appearance: "outlined", onclick: visit }, start("rotate-right"), t("Réessayer")))
      : offered === null ? h("wa-spinner", {})
        : offered.length ? finder() : empty("puzzle-piece", t("Le magasin est vide."), t("Reviens plus tard, ou installe un fichier .wasm.")),
    h("div", { class: "narrow" }, group(t("Mises à jour des applications"), t("Une nouvelle version qui demande plus attend ton accord avant de démarrer."),
      !os && field(["update", "url"], t("Adresse des versions"), { type: "url", placeholder: t("https://exemple.ca/albertos") }),
      toggle(["update", "modules"], t("Mettre à jour la nuit"), t("Seulement les applications signées par AlbertOS, et si la nouvelle version ne demande rien de plus. Les autres attendent ton accord.")),
      line(t("Écrire une application"), t("Le code de ces applications est public, avec un guide pour écrire la tienne."),
        h("wa-button", { size: "s", appearance: "outlined", href: "https://github.com/vportascarta/AlbertOSModules", target: "_blank", rel: "noopener noreferrer" }, t("Le dépôt sur GitHub"))))));
  };
  visit();
}

// Nom, fond, couleur principale et texte, comme dans `core/theme.rs`.
const THEMES = [
  ["ocean", t("Océan"), "#0a1018", "#63a8ff", "#e9eef5"],
  ["foret", t("Forêt"), "#0a130f", "#4fd69a", "#e8f3ec"],
  ["amethyste", t("Améthyste"), "#110d19", "#b794ff", "#f0ebf8"],
  ["braise", t("Braise"), "#150e0a", "#ff9d5c", "#f7ede5"],
  ["framboise", t("Framboise"), "#160c11", "#ff7ba5", "#f8eaf0"],
  ["clair", t("Plein jour"), "#f0f3f7", "#1d62d1", "#17202c"],
  ["clairiere", t("Clairière"), "#eef6f1", "#0e7848", "#14241b"],
  ["lilas", t("Lilas"), "#f4f1fb", "#6b42c6", "#221a33"],
  ["abricot", t("Abricot"), "#fbf3ec", "#ad480b", "#2b1c11"],
  ["petale", t("Pétale"), "#fcf1f5", "#bd245d", "#2e1620"],
];

/** Interrupteurs des widgets d'un module, dont le premier suit les autres ; « * » masque le module entier. */
function tiles(module, offer, draw) {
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
  return group(offer.name, null,
    offer.widgets.length > 1 && h("wa-switch", { checked: names.some(isShown), onchange: (event) => save(event.target.checked ? [] : ["*"]) }, t("Afficher cette application")),
    offer.widgets.map(({ key, name }) => h("wa-switch", { checked: isShown(key), onchange: (event) => change(key, event.target.checked) }, name)));
}

/** Relit l'appareil puis redessine : un réglage a pu y changer depuis l'ouverture de la page. */
const reload = (draw) => Promise.all([api("GET", "/api/device"), refresh()]).then(([device]) => draw(device)).catch((error) => { draw({ widgets: {}, brightness: null }); say(error.message, true); });

export function widgets(root) {
  const draw = (device) => live(root, () => {
    const known = Object.entries(device?.widgets ?? {}).filter(([module]) => person.admin || ownerOf(module));
    return [
      person.admin && group(t("Pages de widgets"), t("Elles s’ajoutent, se nomment et se rangent sur l’écran, page Pages et widgets."),
        choice(t("Faire défiler les pages"), String(draft.display.rotation), [["0", t("Jamais")], ["10", t("Toutes les 10 secondes")], ["30", t("Toutes les 30 secondes")], ["60", t("Toutes les minutes")], ["300", t("Toutes les 5 minutes")]], (pause) => set(["display", "rotation"], Number(pause)),
          { hint: t("Quand personne ne touche l’écran depuis une minute. Une page vide est sautée.") })),
      ...(!device ? [h("wa-spinner", {})] : known.length ? known.map(([module, offer]) => tiles(module, offer, () => draw(device)))
        : [empty("table-cells-large", t("Aucun widget"), t("Aucune application n’affiche de widget pour l’instant."), h("wa-button", { appearance: "outlined", href: "#/modules" }, t("Ouvrir mes applications")))]),
    ];
  });
  draw(null);
  reload(draw);
}

export function themes(root) {
  live(root, (draw) => [
    group(t("Couleurs"), t("De l’écran de l’appareil. Cette page suit le thème de ton navigateur."), h("div", { class: "swatches", role: "radiogroup", "aria-label": t("Thème") },
      THEMES.map(([id, name, canvas, accent, text]) => {
        const box = h("button", { type: "button", role: "radio", class: "swatch", "aria-checked": String(draft.display.theme === id), onclick: () => { set(["display", "theme"], id); draw(); root.querySelector("[aria-checked=true]").focus(); } }, h("span", {}, name), h("i", {}));
        for (const [key, value] of [["--canvas", canvas], ["--accent", accent], ["--ink", text]]) box.style.setProperty(key, value);
        return box;
      }))),
    group(t("Mouvement"), null, toggle(["display", "reduce_motion"], t("Réduire les animations"), t("Le visage change d’expression sans bouger."))),
  ]);
}

/** Choix d'un pourcentage, de `from` à `to` par pas de cinq. */
const percents = (from, to) => Array.from({ length: (to - from) / 5 + 1 }, (_, step) => [String(from + 5 * step), `${from + 5 * step} %`]);

export function screen(root) {
  const draw = (device) => live(root, () => {
    const brightness = device?.brightness ?? null;
    return [
      group(t("Taille"), t("Plus petit, l’écran montre plus de choses à la fois."),
        choice(t("Page de repos"), String(draft.display.scale), [["0", t("Automatique")], ...percents(100, 200)], (percent) => set(["display", "scale"], Number(percent)), { hint: t("Se lit de loin.") }),
        choice(t("Réglages"), String(draft.display.settings_scale), [["0", t("Automatique")], ...percents(100, 200)], (percent) => set(["display", "settings_scale"], Number(percent)), { hint: t("Se lisent de près : ils peuvent être plus petits.") })),
      os && device && group(t("Luminosité"), null, brightness === null
        ? caution("desktop", t("Cet écran ne laisse pas régler sa luminosité d’ici. Sur un moniteur, active « DDC/CI » dans son propre menu, puis ouvre Réglages > Affichage sur l’appareil."))
        // La valeur lue sur l'écran, tant que la personne n'en a pas choisi.
        : choice(t("Luminosité de l’écran"), String(draft.display.brightness), [...(saved.display.brightness ? [] : [["0", t("Telle quelle, {value} %", { value: brightness })]]), ...percents(10, 100)], (percent) => set(["display", "brightness"], Number(percent)))),
    ];
  });
  draw(null);
  reload(draw);
}

export function language(root) {
  root.append(group(t("Langue"), t("Celle de l’écran, de la voix, des réponses, des applications et de cette page."),
    choice(t("Langue de l’appareil"), draft.language, [...languages, ...(languages.some(([code]) => code === draft.language) ? [] : [[draft.language, draft.language]])], (value) => set(["language"], value))));
}

export function notices(root) {
  live(root, (draw) => {
    const { rest } = draft.notify;
    // L'appareil compte en minutes depuis minuit.
    const hour = (label, key) => h("wa-input", {
      label, type: "time", value: `${String(Math.floor(rest[key] / 60)).padStart(2, "0")}:${String(rest[key] % 60).padStart(2, "0")}`,
      onchange: (event) => {
        const [hours, minutes] = event.target.value.split(":").map(Number);
        if (Number.isInteger(hours * 60 + minutes)) set(["notify", "rest", key], hours * 60 + minutes);
      },
    });
    const told = (module) => group(nameOf(module), null, module.manifest.channels.map((item) => channel(module.id, item, draw)));
    const talking = installed.filter(({ id, manifest }) => manifest?.channels?.length && get(["modules", id]).enabled && (person.admin || ownerOf(id)));
    // Un membre ne règle que ce qui vient de ses modules.
    if (!person.admin) return talking.length ? talking.map(told) : [empty("comments", t("Aucune notification à régler"), t("Celles de tes applications se règlent ici."))];
    return [
      group(t("Quand elles arrivent"), t("Minuteurs, rappels et ce que trouvent les tâches programmées."),
        toggle(["notify", "sound"], t("Sons"), t("Conversations, notifications et erreurs. Sans son, tout s’affiche quand même.")),
        toggle(["notify", "speak"], t("Lire à voix haute"), t("Demande une synthèse vocale."))),
      group(t("Ne pas déranger"), t("Les notifications attendent dans le volet : ni bannière, ni son, ni lecture à voix haute."),
        choice(t("Quand"), rest.mode, [["off", t("Jamais")], ["schedule", t("Chaque jour, entre deux heures")], ["always", t("Maintenant, jusqu’à ce que je l’arrête")]], (mode) => { set(["notify", "rest", "mode"], mode); draw(); }),
        rest.mode === "schedule" && [hour(t("De"), "start"), hour(t("À"), "end")],
        rest.mode !== "off" && toggle(["notify", "rest", "alarms"], t("Laisser sonner minuteurs et rappels"), t("Tu en as choisi l’heure toi-même.")),
        rest.mode !== "off" && toggle(["notify", "rest", "deaf"], t("Couper l’écoute"), t("Albert ne guette plus le mot de réveil. « Parler » marche toujours au toucher."))),
      rest.mode !== "off" && group(t("Écran pendant « Ne pas déranger »"), t("Après 5 minutes sans toucher. Un toucher, ta voix ou un minuteur le réveille."),
        choice(t("Écran"), !rest.screen ? "on" : rest.dim ? "dim" : "off", [["on", t("Le laisser allumé")], ["dim", t("L’assombrir")], ["off", t("L’éteindre")]], (light) => { set(["notify", "rest", "screen"], light !== "on"); set(["notify", "rest", "dim"], light === "dim"); }),
        h("p", { class: "line about" }, t("Assombri, il reste presque noir. Pour un moniteur tactile qui ne répond plus une fois éteint."))),
      ...talking.map(told),
    ];
  });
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

/** Bouton qui demande quelque chose au système, après une question s'il y en a une. */
const ask = (request, name, label, { variant, question, after } = {}) => h("wa-button", {
  size: "s", variant, appearance: variant === "brand" ? "accent" : "outlined",
  onclick: async (event) => {
    if (question && !confirm(question)) return;
    const button = event.currentTarget;
    button.loading = true;
    try { await api("POST", `/api/device/${request}`); await after?.(); } catch (error) { say(error.message, true); }
    button.loading = false;
  },
}, start(name), label);

/** Relit l'appareil régulièrement ; pendant un redémarrage il ne répond pas : le dire une seule fois. */
function follow(show) {
  followers.add(show);
  if (followers.size > 1 && lastRead) show(lastRead);
  // Sur un grand écran, plusieurs pages le suivent ensemble : une seule lecture leur suffit.
  if (followers.size === 1) {
    let failed = false;
    unfollow = every(2000, () => api("GET", "/api/device").then((now) => { failed = false; lastRead = now; for (const one of followers) one(now); }, (error) => {
      if (!failed && error.status !== 401) say(error.message, true);
      failed = true;
    }));
  }
  return () => { followers.delete(show); if (!followers.size) { unfollow(); lastRead = null; } };
}
const followers = new Set();
let unfollow = () => {}, lastRead = null;

/** Tableaux de faits sur l'appareil, redessinés seulement s'ils changent. */
function facts(box, tables) {
  const table = JSON.stringify(tables);
  if (box.dataset.table === table) return;
  box.dataset.table = table;
  renew(box, ...tables.map(({ title, facts: list }) => group(title, null, list.map(([label, value]) => line(label, null, h("span", { class: "value" }, value))))));
}

export function files(root) {
  const size = (kilos) => t("{size} Go", { size: (kilos / 1048576).toLocaleString(locale, { maximumFractionDigits: 1 }) });
  const state = h("div", { class: "rows", role: "status" });
  if (os) {
    root.append(
      group(t("Dossier partagé"), t("Dépose de la musique, des photos et des vidéos depuis un ordinateur : elles apparaissent dans la page Média, sous « Mes fichiers »."),
        toggle(["share", "enabled"], t("Ouvrir le dossier sur le réseau de la maison")),
        secret(["share", "password"], t("Mot de passe du dossier"), t("Au moins 8 signes. Le compte s’appelle « media ».")), state),
      group(t("Place"), null,
        field(["share", "limit"], t("Place, en gigaoctets"), { type: "number", min: 0, max: 99999, hint: t("0 : la moitié du disque libre au moment de l’ouverture.") }, { read: String, write: (text) => Math.max(0, Math.round(Number(text) || 0)) })));
  } else root.append(group(t("Mes fichiers"), null, state));
  let shown = "";
  return follow(({ share, files: folder }) => {
    const view = JSON.stringify([share, folder]);
    if (view === shown) return;
    shown = view;
    if (!os) { state.replaceChildren(line(t("Dossier"), t("Dépose ta musique, tes photos et tes vidéos dans ce dossier de l’ordinateur."), h("span", { class: "value" }, folder))); return; }
    const { open, limit, used, message, host } = share;
    state.replaceChildren(...[message && caution("circle-exclamation", message), ...(message || !open ? [] : [
      line(t("Sous Windows"), null, h("span", { class: "value" }, `\\\\${host}.local\\media`)),
      line(t("Sur un Mac ou sous Linux"), null, h("span", { class: "value" }, `smb://${host}.local/media`)),
      line(t("Place prise"), null, h("span", { class: "value" }, t("{used} sur {limit}", { used: size(used), limit: size(limit) })))])].filter(Boolean));
  });
}

export function time(root) {
  root.append(
    group(t("Fuseau horaire"), null,
      choice(t("Fuseau horaire"), draft.clock.zone, [["", t("Celui du système")], ...Intl.supportedValuesOf("timeZone").map((zone) => [zone, zone.replaceAll("_", " ")])], (zone) => set(["clock", "zone"], zone))),
    // L'horloge appartient à l'image complète ; sur un ordinateur, seul le fuseau compte.
    ...(os ? [group(t("Heure"), t("Pour la régler à la main, ouvre la même page sur l’écran."),
      toggle(["clock", "automatic"], t("Régler l’heure automatiquement"), t("L’appareil demande l’heure exacte sur Internet.")))] : []));
}

export function network(root) {
  const box = h("div", { class: "groups inner" });
  root.append(group(t("Nom de l’appareil"), t("Il donne son adresse sur le réseau : « Cuisine » répond à cuisine.local. Deux appareils ne peuvent pas avoir le même."),
    field(["name"], t("Nom"), { maxlength: 40, placeholder: "AlbertOS" }),
    line(t("Wi-Fi"), t("À choisir sur l’écran de l’appareil, au même endroit du menu."))), box);
  return follow((now) => facts(box, now.network));
}

export function updates(root) {
  const state = h("div", { class: "rows", role: "status" });
  let shown = "";
  root.append(
    group(t("Version"), null, state),
    group(t("Automatique"), null,
      toggle(["update", "nightly"], t("Installer la nuit"), t("Vers 3 h 30, l’appareil installe une nouvelle version et redémarre.")),
      toggle(["update", "beta"], t("Recevoir les versions bêta"), t("Elles arrivent plus tôt et peuvent mal marcher. Pour revenir aux versions stables, l’appareil attend la prochaine qui soit plus récente."))),
    group(t("Source"), null,
      field(["update", "url"], t("Adresse des versions"), { type: "url", placeholder: t("https://exemple.ca/albertos"), hint: t("Dossier où les versions sont publiées. La signature de chaque version est vérifiée.") })));
  const show = (now) => {
    const { update } = now, view = JSON.stringify([update, now.version, saved.update.url]);
    if (view === shown) return;
    shown = view;
    const after = async () => { shown = ""; show(await api("GET", "/api/device")); };
    const [title, about] = STEPS[update.step](update).filter(Boolean);
    const ready = Boolean(saved.update.url);
    const idle = ["idle", "latest", "failed"].includes(update.step);
    state.replaceChildren(...[
      line(t("Version actuelle"), null, h("span", { class: "value" }, now.version)),
      line(title, about ?? (idle && !ready ? t("Enregistre une adresse des versions pour pouvoir chercher.") : null),
        update.step === "available" && ask("install", "download", t("Installer"), { variant: "brand", after }),
        update.step === "ready" && ask("restart", "rotate-right", t("Redémarrer maintenant"), { variant: "brand", after }),
        idle && ready && ask("check", "rotate-right", t("Rechercher une mise à jour"), { after })),
      update.step === "downloading" && h("div", { class: "line full" }, h("progress", { max: "1", value: update.progress, "aria-label": t("Téléchargement") })),
    ].filter(Boolean));
  };
  return follow(show);
}

export function access(root) {
  root.append(
    person.people.length ? group(t("Entrer dans ces pages"), null, line(t("Chacun entre avec son prénom"), t("Un administrateur ajoute son mot de passe, un membre son NIP. Un membre n’y règle que ce qui est à lui."), h("wa-button", { size: "s", appearance: "outlined", href: "#/profils" }, t("Ouvrir les profils"))))
      : group(t("Code d’accès"), t("Celui que l’on tape pour ouvrir cette page. Le changer déconnecte tous les navigateurs."),
      secret(["admin", "code"], t("Code"), t("Au moins 6 lettres ou chiffres, sans accent. Les majuscules ne comptent pas."))),
    ...(os ? [advanced(group(t("Accès SSH"), null, line(t("Seulement devant l’appareil"), t("SSH s’ouvre sur l’écran, avec une clé USB, pour qu’une session volée ne puisse pas le faire."))))] : []));
}

export function about(root) {
  const box = h("div", { class: "groups inner" });
  root.append(...(os ? [group(t("Alimentation"), null,
    line(t("Redémarrer"), t("L’appareil revient en moins d’une minute."), ask("restart", "rotate-right", t("Redémarrer"), { question: t("Redémarrer l’appareil ? Il revient en moins d’une minute.") })),
    line(t("Éteindre"), t("Pour le rallumer, appuie sur son bouton."), ask("shutdown", "power-off", t("Éteindre"), { variant: "danger", question: t("Éteindre l’appareil ? Pour le rallumer, appuie sur son bouton. D’ici là, minuteurs et rappels ne sonneront pas.") })),
    line(t("Réinitialiser"), t("Le retour à l’usine se demande sur l’écran, pour qu’une session volée ne puisse pas tout effacer.")))] : []), box);
  return follow((now) => facts(box, now.about));
}
