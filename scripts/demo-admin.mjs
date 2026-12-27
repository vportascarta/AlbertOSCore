// Photographie l'administration de la démonstration (`albertos-demo serveur`) avec
// Chromium. Aucune dépendance : Node parle directement au navigateur.
//   node scripts/demo-admin.mjs DOSSIER
import { spawn } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { setTimeout as sleep } from "node:timers/promises";

const folder = process.argv[2];
const base = process.env.ALBERTOS_DEMO_ADMIN ?? "https://127.0.0.1:8480";
const profile = await mkdtemp(`${folder}/profil-`);
const browser = spawn(process.env.CHROMIUM ?? "chromium",
  ["--headless=new", "--remote-debugging-port=9333", `--user-data-dir=${profile}`, "--no-first-run", "--ignore-certificate-errors", "about:blank"], { stdio: "ignore" });
browser.on("error", () => {});
try {
  let tab;
  for (let i = 0; i < 60 && !tab; i++) {
    await sleep(250);
    tab = (await fetch("http://127.0.0.1:9333/json").then((r) => r.json()).catch(() => [])).find((t) => t.type === "page");
  }
  const socket = new WebSocket(tab.webSocketDebuggerUrl);
  await new Promise((resolve) => { socket.onopen = resolve; });
  let next = 0;
  const waiting = new Map();
  socket.onmessage = ({ data }) => { const m = JSON.parse(data); waiting.get(m.id)?.(m.result); waiting.delete(m.id); };
  const send = (method, params = {}) => new Promise((resolve) => { waiting.set(++next, resolve); socket.send(JSON.stringify({ id: next, method, params })); });
  const run = async (expression) => (await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true })).result?.value;

  await send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 800, deviceScaleFactor: 2, mobile: false });
  await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "dark" }] });
  await send("Page.navigate", { url: base });
  await sleep(1500);
  // Le code est celui de la démonstration, affiché par `albertos-demo serveur`.
  await run(`fetch("/api/login", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ code: "DEMO2026" }) }).then((r) => r.status)`);
  const first = await run(`fetch("/api/conversations").then((r) => r.json()).then((list) => list.find((talk) => talk.request.includes("partir")).id)`);
  for (const [name, hash] of [["conversations", `conversations/${first}`], ["journal", "journal"], ["rappels", "rappels"], ["modules", "modules"], ["assistant", "assistant"], ["voix", "voix"], ["ecran", "ecran"]]) {
    // Recharge la page à cette adresse : la session vient d'être ouverte.
    await run(`location.hash = "#/${hash}"; location.reload()`);
    await sleep(2500);
    const { data } = await send("Page.captureScreenshot", { format: "png" });
    await writeFile(`${folder}/admin-${name}.png`, Buffer.from(data, "base64"));
  }
  await Promise.race([send("Browser.close"), sleep(1000)]);
} finally {
  // Empaqueté en snap, Chromium refuse les signaux : il se ferme alors lui-même.
  try { browser.kill(); } catch { /* déjà fermé */ }
  await sleep(1000);
  await rm(profile, { recursive: true, force: true });
}
