// Matériel, services et messages du système : de quoi dépanner sans ligne de commande.
import { api, clock, date, every, fold, group, h, lazy, line, number, rows, save, say, start, t, tn } from "/ui.js";

const ACTIVE = { active: t("Actif"), inactive: t("Arrêté"), failed: t("En échec"), activating: t("Démarre"), deactivating: t("S’arrête") };
const moment = (ms) => `${date(ms)} ${clock(ms)}`;
const megabytes = (kilobytes) => number(Math.round(kilobytes / 1024));

const list = (facts) => facts.map(([label, value]) => line(label, null, h("span", { class: "value" }, value)));
const table = (caption, head, content) => h("div", { class: "table", tabindex: "0", role: "region", "aria-label": caption }, h("table", {},
  h("thead", {}, h("tr", {}, head.map((text) => h("th", { scope: "col" }, text)))),
  h("tbody", {}, content.map(({ cells, failed }) => h("tr", { class: failed ? "failed" : "" }, cells.map((text) => h("td", {}, text)))))));

/** Tableau replié, avec un champ qui n'en garde que les lignes voulues. */
function searchable(title, head, content) {
  const box = h("div");
  const field = h("wa-input", { label: t("Contient"), type: "search", size: "s", "with-clear": "", oninput: () => draw(), "onwa-clear": () => draw() });
  const draw = () => {
    const words = fold(field.value ?? "").split(/\s+/).filter(Boolean);
    const shown = content.filter(({ cells }) => { const text = fold(cells.join(" ")); return words.every((word) => text.includes(word)); });
    box.replaceChildren(shown.length ? table(title, head, shown) : h("p", { class: "about" }, t("Aucune ligne ne correspond.")));
  };
  draw();
  return h("div", { class: "wa-stack wa-gap-s searchable" }, field, box);
}

/** Activité de chaque cœur entre deux lectures, de 0 à 1. */
function activity(before, now) {
  return now.map(([busy, total], index) => {
    const [oldBusy, oldTotal] = before[index] ?? [0, 0];
    return total > oldTotal ? Math.min(1, Math.max(0, (busy - oldBusy) / (total - oldTotal))) : 0;
  });
}

const percent = (part) => `${number(Math.round(part * 100))} %`;
const gauge = (label, part, reading) => line(label, null, h("progress", { max: "1", value: part, "aria-label": label }), h("span", { class: "value" }, reading));

export function hardware(root, { actions }) {
  let found = null, before = null, latest = null, failed = false;
  const live = rows(line(t("Mesure en cours…"), null));
  const details = h("div", { class: "groups inner" }, h("p", { class: "about", role: "status" }, t("Lecture du matériel…")));

  function drawLoad(now) {
    const parts = activity(before?.cores ?? [], now.cores);
    // Une seule lecture ne dit que la moyenne depuis le démarrage.
    if (before) {
      const speed = now.megahertz.length ? `, ${number(Math.max(...now.megahertz))} MHz` : "";
      const memory = now.memory_total ? now.memory_used / now.memory_total : 0;
      latest = { parts, now };
      live.replaceChildren(
        gauge(t("Processeur"), parts[0] ?? 0, percent(parts[0] ?? 0) + speed),
        gauge(t("Mémoire"), memory, t("{used} Mo sur {total} Mo", { used: megabytes(now.memory_used), total: megabytes(now.memory_total) })),
        ...parts.slice(1).map((part, index) => gauge(t("Cœur {n}", { n: index + 1 }), part, percent(part))),
        ...list(now.temperatures.map(([name, degrees]) => [t("Sonde {name}", { name }), `${degrees} °C`])));
    }
    before = now;
  }

  const services = () => found.services.map((service) => ({ failed: service.active === "failed", cells: [service.name, `${ACTIVE[service.active] ?? service.active} (${service.detail})`, service.about] }));
  const peripherals = () => found.peripherals.map((device) => ({ cells: [device.bus, device.place, device.id, [device.name, device.kind].filter(Boolean).join(", "), device.driver || t("Aucun")] }));
  const messages = () => found.messages.map((message) => ({ failed: message.failed, cells: [moment(message.time), message.source, message.text] }));
  const HEADS = {
    services: [t("Service"), t("État"), t("Rôle")],
    peripherals: [t("Bus"), t("Adresse"), t("Numéro"), t("Périphérique"), t("Pilote")],
    messages: [t("Moment"), t("Programme"), t("Message")],
  };

  function draw() {
    const broken = found.services.filter((service) => service.active === "failed");
    const errors = found.messages.filter((message) => message.failed).length;
    details.replaceChildren(
      ...found.groups.map(({ title, facts }) => group(title, null, list(facts))),
      group(t("Périphériques"), null, lazy(tn(found.peripherals.length, "{n} périphérique PCI ou USB", "{n} périphériques PCI et USB"), () => searchable(t("Périphériques"), HEADS.peripherals, peripherals()))),
      group(t("Services"), broken.length ? h("span", { class: "error" }, t("En échec : {names}", { names: broken.map((service) => service.name).join(", ") })) : t("Aucun service en échec."),
        lazy(tn(found.services.length, "{n} service", "{n} services"), () => searchable(t("Services"), HEADS.services, services()))),
      group(t("Messages du système"), t("Avertissements et erreurs depuis le démarrage, les plus récents d’abord. Beaucoup sont sans gravité."),
        found.messages.length ? lazy(tn(errors, "{n} erreur sur {total} messages", "{n} erreurs sur {total} messages", { total: number(found.messages.length) }), () => searchable(t("Messages du système"), HEADS.messages, messages()))
          : line(t("Aucun message."), null)));
  }

  /** Tout en texte, prêt à coller. */
  function report() {
    const part = (title, lines) => [`## ${title}`, ...lines, ""];
    const written = (all) => all.map(({ cells, failed: bad }) => `${bad ? "! " : "- "}${cells.join(" | ")}`);
    const load = latest ? [
      `${t("Processeur")} : ${percent(latest.parts[0] ?? 0)}`,
      `${t("Mémoire")} : ${t("{used} Mo sur {total} Mo", { used: megabytes(latest.now.memory_used), total: megabytes(latest.now.memory_total) })}`,
      ...latest.now.temperatures.map(([name, degrees]) => `${name} : ${degrees} °C`),
    ] : [];
    return [
      `# AlbertOS, ${moment(Date.now())}`, "",
      ...part(t("Charge"), load),
      ...found.groups.flatMap(({ title, facts }) => part(title, facts.map(([label, value]) => `${label} : ${value}`))),
      ...part(t("Périphériques"), written(peripherals())),
      ...part(t("Services"), written(services())),
      ...part(t("Messages du système"), written(messages())),
    ].join("\n");
  }

  async function read(button) {
    button.loading = true;
    try { found = await api("GET", "/api/hardware"); draw(); copy.disabled = false; } catch (error) { say(error.message, true); } finally { button.loading = false; }
  }

  const copy = h("wa-button", {
    appearance: "outlined", size: "s", disabled: true,
    onclick: async () => {
      const text = report();
      try {
        await navigator.clipboard.writeText(text);
        say(t("Rapport copié. Relis-le avant de le partager : il décrit ton appareil."));
      } catch {
        // Le navigateur refuse le presse-papiers à une page qu'il ne juge pas sûre.
        save("albertos-materiel.txt", text, "text/plain");
        say(t("Le navigateur a refusé la copie : le rapport est téléchargé."));
      }
    },
  }, start("download"), t("Copier le rapport"));
  const again = h("wa-button", { appearance: "outlined", size: "s", onclick: () => read(again) }, start("rotate-right"), t("Actualiser"));

  actions.append(again, copy);
  root.append(group(t("Charge"), null, live), details);
  read(again);
  return every(2000, () => api("GET", "/api/hardware/load").then((now) => { failed = false; drawLoad(now); }, (error) => {
    if (!failed && error.status !== 401) say(error.message, true);
    failed = true;
  }));
}
