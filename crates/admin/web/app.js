"use strict";
const $ = (selector, root = document) => root.querySelector(selector);
const $$ = (selector, root = document) => [...root.querySelectorAll(selector)];
let config, modules = [];

function say(message, bad = false) {
  $("#status").textContent = message;
  $("#status").classList.toggle("error", bad);
}

async function api(method, path, body) {
  const raw = body instanceof Blob;
  const response = await fetch(path, {
    method,
    headers: body && !raw ? { "Content-Type": "application/json" } : {},
    body: raw ? body : body && JSON.stringify(body),
  });
  const reply = await response.json().catch(() => ({}));
  if (response.status === 401) show(false);
  if (!response.ok) throw new Error(reply.error || `Erreur ${response.status}`);
  return reply;
}

function show(open) {
  $("#login").hidden = open;
  $("#settings").hidden = !open;
  $("#nav").hidden = !open;
  if (!open) $("#code").focus();
}

// Tout le texte passe par `textContent` ou `value` : un module ne peut pas injecter de HTML.
function field(label, path, options = {}) {
  const wrap = document.createElement("label");
  wrap.append(label);
  const input = document.createElement(options.choices ? "select" : "input");
  for (const [value, text] of options.choices || []) input.add(new Option(text, value));
  input.dataset.path = path;
  if (options.placeholder) input.placeholder = options.placeholder;
  if (options.secret) { input.type = "password"; input.dataset.secret = ""; input.autocomplete = "off"; }
  if (options.list) input.dataset.list = "";
  wrap.append(input);
  return wrap;
}

function secret(label, path) {
  const box = document.createElement("div");
  const clear = document.createElement("label");
  clear.className = "check";
  const check = document.createElement("input");
  check.type = "checkbox";
  check.dataset.clear = path;
  clear.append(check, "Effacer la valeur enregistrée");
  box.append(field(label, path, { secret: true }), clear);
  return box;
}

for (const root of $$("[data-llm]")) {
  const at = root.dataset.llm;
  root.append(
    field("Fournisseur", `${at}.kind`, { choices: [["open-ai", "Compatible OpenAI (Ollama, OpenAI, OpenRouter, Gemini)"], ["claude", "Claude"]] }),
    field("Adresse (vide pour Claude)", `${at}.url`, { placeholder: "http://serveur:11434/v1" }),
    field("Modèle", `${at}.model`),
    secret("Clé d'API (inutile pour Ollama)", `${at}.api_key`));
}
for (const root of $$("[data-speech]")) {
  const at = root.dataset.speech;
  root.append(
    field("Service", `${at}.kind`, { choices: [["wyoming", "Wyoming (local)"], ["open-ai", "API audio compatible OpenAI"]] }),
    field("Adresse (vide pour désactiver)", `${at}.address`, { placeholder: at === "stt" ? "serveur:10300" : "serveur:10200" }),
    field("Modèle (API en ligne)", `${at}.model`));
  if (at === "tts") root.append(field("Voix", `${at}.voice`));
  root.append(secret("Clé d'API (API en ligne)", `${at}.api_key`));
}

// Les chemins de modules contiennent des noms libres : on les sépare par « . »,
// que l'hôte n'accepte pas dans un nom de module.
const read = (path) => path.split(".").reduce((value, key) => value?.[key], config);
function store(path, value) {
  const keys = path.split(".");
  const last = keys.pop();
  keys.reduce((target, key) => (target[key] ??= {}), config)[last] = value;
}

function drawModules() {
  const states = { loading: "Lecture en cours", waiting: "En attente d'approbation", running: "En marche", failed: "En panne" };
  $("#modules").replaceChildren(...modules.map((module) => {
    const manifest = module.manifest;
    const at = `modules.${module.id}`;
    const saved = config.modules[module.id];
    // Prépare une entrée complète : l'approuver enregistre ce qui est affiché.
    config.modules[module.id] = saved ?? { enabled: false, hosts: manifest?.hosts ?? [], settings: {} };
    const box = document.createElement("div");
    box.className = "module";
    const title = document.createElement("h3");
    title.textContent = `${manifest?.name ?? module.id} ${manifest?.version ?? ""}`;
    const about = document.createElement("p");
    about.className = "hint";
    about.textContent = `${states[module.state]}. ${manifest?.description ?? ""}`;
    box.append(title, about);
    if (module.error) {
      const error = document.createElement("p");
      error.className = "error";
      error.textContent = module.error;
      box.append(error);
    }
    const allow = document.createElement("label");
    allow.className = "check";
    const check = document.createElement("input");
    check.type = "checkbox";
    check.dataset.path = `${at}.enabled`;
    allow.append(check, "Autoriser ce module");
    box.append(allow);
    for (const setting of manifest?.settings ?? []) {
      const path = `${at}.settings.${setting.key}`;
      if (setting.kind === "secret") {
        if (read(path) === undefined) store(path, { set: false });
        box.append(secret(setting.label, path));
      } else {
        if (read(path) === undefined) store(path, setting.default);
        box.append(field(setting.label, path));
      }
    }
    box.append(field("Hôtes que ce module peut joindre, séparés par des virgules", `${at}.hosts`, { list: true }));
    return box;
  }));
  if (!modules.length) $("#modules").textContent = "Aucun module installé.";
}

function fill() {
  const fallback = Boolean(config.llm_fallback);
  $("#fallback").checked = fallback;
  $("#fallback-fields").hidden = !fallback;
  drawModules();
  for (const input of $$("[data-path]")) {
    const value = read(input.dataset.path);
    if (input.type === "checkbox") input.checked = Boolean(value);
    else if ("secret" in input.dataset) { input.value = ""; input.placeholder = value?.set ? "Enregistrée" : ""; }
    else if ("list" in input.dataset) input.value = (value ?? []).join(", ");
    else input.value = value ?? (input.tagName === "SELECT" ? input.options[0].value : "");
  }
  for (const check of $$("[data-clear]")) {
    check.checked = false;
    check.parentElement.hidden = !read(check.dataset.clear)?.set;
  }
}

function collect() {
  if (!$("#fallback").checked) config.llm_fallback = null;
  else config.llm_fallback ??= {};
  for (const input of $$("[data-path]")) {
    const path = input.dataset.path;
    if (path.startsWith("llm_fallback.") && !config.llm_fallback) continue;
    if (input.type === "checkbox") store(path, input.checked);
    else if ("secret" in input.dataset) { if (input.value) store(path, input.value.trim()); else if (read(path) === undefined) store(path, ""); }
    else if ("list" in input.dataset) store(path, input.value.split(",").map((item) => item.trim()).filter(Boolean));
    else store(path, input.value.trim());
  }
  for (const check of $$("[data-clear]")) if (check.checked) store(check.dataset.clear, "");
}

async function load() {
  config = await api("GET", "/api/config");
  modules = await api("GET", "/api/modules");
  fill();
  show(true);
}

async function run(form, work) {
  const button = $("button", form);
  button.disabled = true;
  try { await work(); } catch (error) { say(error.message, true); } finally { button.disabled = false; }
}

$("#fallback").addEventListener("change", (event) => { $("#fallback-fields").hidden = !event.target.checked; });

$("#login").addEventListener("submit", (event) => {
  event.preventDefault();
  run(event.target, async () => {
    say("Vérification du code…");
    await api("POST", "/api/login", { code: $("#code").value });
    await load();
    say("");
  });
});

$("#settings").addEventListener("submit", (event) => {
  event.preventDefault();
  run(event.target, async () => {
    collect();
    say("Enregistrement…");
    config = await api("PUT", "/api/config", config);
    // Laisse le temps aux modules de redémarrer avant de relire leur état.
    await new Promise((resolve) => setTimeout(resolve, 1500));
    await load();
    say("Réglages enregistrés.");
  });
});

$("#upload").addEventListener("change", (event) => {
  const file = event.target.files[0];
  if (!file) return;
  run($("#settings"), async () => {
    say("Installation…");
    await api("PUT", `/api/modules/${encodeURIComponent(file.name.replace(/\.wasm$/i, ""))}`, file);
    event.target.value = "";
    await new Promise((resolve) => setTimeout(resolve, 3000));
    // Garde les réglages en cours de saisie.
    collect();
    modules = await api("GET", "/api/modules");
    const draft = config;
    fill();
    config = draft;
    say("Module installé. Autorise-le, puis enregistre.");
  });
});

load().catch(() => { show(false); });
