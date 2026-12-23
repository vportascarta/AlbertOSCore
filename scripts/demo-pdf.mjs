// Compose docs/plaquettes/plaquettes.html en PDF et en images avec Chromium.
//   node scripts/demo-pdf.mjs DOSSIER POLICES
import { spawnSync } from "node:child_process";
import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

const [folder, fonts] = process.argv.slice(2);
const source = fileURLToPath(new URL("../docs/plaquettes/plaquettes.html", import.meta.url));
// Chromium en snap ne lit que le dossier personnel, hors dossiers cachés : tout est copié.
const work = await mkdtemp(`${folder}/plaquettes-`);
try {
  await mkdir(`${work}/polices`);
  const faces = [["Inter", 400, "Inter-Regular"], ["Inter", 600, "Inter-SemiBold"], ["JetBrains Mono", 400, "JetBrainsMono-Regular"]];
  for (const [, , file] of faces) await copyFile(`${fonts}/${file}.ttf`, `${work}/polices/${file}.ttf`);
  const css = faces.map(([family, weight, file]) => `@font-face{font-family:"${family}";font-weight:${weight};src:url("polices/${file}.ttf")}`).join("");
  let html = await readFile(source, "utf8");
  html = html.replace("<style>", `<style>${css}`);
  // Des images JPEG à la taille imprimée : un PDF léger et net.
  const names = new Set([...html.matchAll(/IMG\/([\w-]+)\.png/g)].map((match) => match[1]));
  for (const name of names) {
    const done = spawnSync("ffmpeg", ["-y", "-loglevel", "error", "-i", `${folder}/images/${name}.png`, "-vf", "scale='min(1900,iw)':-2:flags=lanczos", "-q:v", "2", "-pix_fmt", "yuvj444p", `${work}/${name}.jpg`]);
    if (done.status !== 0) throw new Error(`${name} : ${done.stderr}`);
  }
  html = html.replace(/IMG\/([\w-]+)\.png/g, "$1.jpg");
  await writeFile(`${work}/index.html`, html);
  const result = spawnSync(process.env.CHROMIUM ?? "chromium", ["--headless=new", "--no-pdf-header-footer", "--virtual-time-budget=5000",
    `--user-data-dir=${work}/profil`, `--print-to-pdf=${folder}/plaquettes.pdf`, `file://${work}/index.html`], { encoding: "utf8" });
  if (result.status !== 0) throw new Error(result.stderr);
  console.log(`${folder}/plaquettes.pdf`);
} finally {
  await rm(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
}
