#!/usr/bin/env python3
"""Cherche les failles connues de tout ce qu'AlbertOS embarque.

    scripts/failles.py              contrôle, et écrit output/failles/rapport.md
    scripts/failles.py --figer      retient aussi les paquets du système dans securite/paquets.json
    scripts/failles.py --depuis v0.17.0-beta.1
                                    failles corrigées depuis cette version, en Markdown

Trois sources : OSV pour les bibliothèques Rust (programme, moteurs, modules) et celles de la
page d'administration, NVD pour les paquets de Buildroot, et les versions de Buildroot. Seuls des
noms et des numéros de version publics partent.

NVD accepte cinq demandes par demi-minute : compte huit minutes la première fois, puis presque
rien pendant un jour, car les réponses restent dans output/failles. NVD_API_KEY va dix fois plus
vite. Le code de sortie est 1 s'il reste une faille à examiner.

Une faille qui ne nous touche pas se note dans securite/ecartees.toml, avec sa raison.
"""
import argparse
import concurrent.futures
import json
import os
import pathlib
import re
import subprocess
import sys
import time
import tomllib
import urllib.error
import urllib.parse
import urllib.request

RACINE = pathlib.Path(__file__).resolve().parent.parent
MODULES = pathlib.Path(os.environ.get("ALBERTOS_MODULES", RACINE.parent / "AlbertOSModules"))
SORTIE = RACINE / "output/failles"
PAQUETS = RACINE / "securite/paquets.json"
ECARTEES = RACINE / "securite/ecartees.toml"
OSV = "https://api.osv.dev/v1"
NVD = "https://services.nvd.nist.gov/rest/json/cves/2.0"
UN_JOUR = 86_400
VERROUS = ("Cargo.lock", "engines/Cargo.lock")
WEB = {"webawesome": "@awesome.me/webawesome", "fontawesome": "@fortawesome/fontawesome-free"}


def dire(texte):
    print(texte, file=sys.stderr, flush=True)


def joindre(adresse, corps=None, entetes=None):
    donnees = None if corps is None else json.dumps(corps).encode()
    demande = urllib.request.Request(adresse, donnees, {"Content-Type": "application/json"} | (entetes or {}))
    for essai in range(5):
        try:
            with urllib.request.urlopen(demande, timeout=60) as reponse:
                return json.load(reponse)
        except urllib.error.HTTPError as erreur:
            # 404 : NVD ne connaît pas ce produit. Les autres refus passent en attendant.
            if erreur.code == 404 or essai == 4:
                raise
        except (urllib.error.URLError, TimeoutError):
            if essai == 4:
                raise
        time.sleep(8 * (essai + 1))


def git(*commande, depot=RACINE):
    fait = subprocess.run(["git", "-C", depot, *commande], capture_output=True, text=True)
    return fait.stdout if fait.returncode == 0 else ""


def lire(chemin, version=None):
    """Un fichier suivi, tel qu'il est ici ou tel qu'il était dans `version`."""
    if version:
        return git("show", f"{version}:{chemin}")
    fichier = RACINE / chemin
    return fichier.read_text() if fichier.exists() else ""


def bibliotheques(version=None):
    """(écosystème, nom, version) de chaque bibliothèque, et où elle sert."""
    trouvees = {}
    textes = [(chemin, lire(chemin, version)) for chemin in VERROUS]
    if not version:
        textes += [(f"module {f.parent.name}", f.read_text()) for f in sorted(MODULES.glob("modules/*/Cargo.lock"))]
    for lieu, texte in textes:
        for paquet in tomllib.loads(texte).get("package", []):
            if paquet.get("source", "").startswith("registry"):
                trouvees.setdefault(("crates.io", paquet["name"], paquet["version"]), []).append(lieu)
    web = lire("scripts/vendor-web.sh", version)
    for nom, paquet in WEB.items():
        if numero := re.search(rf"^{nom}=(.+)$", web, re.M):
            trouvees[("npm", paquet, numero[1])] = ["administration"]
    return trouvees


def failles_osv(liste):
    """Failles de chaque bibliothèque, d'après OSV."""
    liste, trouvees = list(liste), {}
    for debut in range(0, len(liste), 500):
        lot = liste[debut:debut + 500]
        demandes = [{"package": {"ecosystem": e, "name": n}, "version": v} for e, n, v in lot]
        for cle, resultat in zip(lot, joindre(f"{OSV}/querybatch", {"queries": demandes})["results"]):
            for faille in resultat.get("vulns", []):
                trouvees.setdefault(faille["id"], []).append(cle)
    with concurrent.futures.ThreadPoolExecutor(8) as atelier:
        fiches = dict(zip(trouvees, atelier.map(lambda nom: joindre(f"{OSV}/vulns/{nom}"), trouvees)))
    failles = []
    for nom, cles in trouvees.items():
        fiche = fiches[nom]
        # Un avis « plus entretenu » n'est pas une faille : il se lit à part.
        infos = {a.get("database_specific", {}).get("informational") for a in fiche["affected"]}
        corrigees = {e["fixed"] for a in fiche["affected"] for r in a.get("ranges", []) for e in r["events"] if "fixed" in e}
        for _, paquet, version in cles:
            failles.append({"id": nom, "paquet": paquet, "version": version, "resume": fiche.get("summary", ""),
                            "corrigee": ", ".join(sorted(corrigees)), "avis": infos != {None}, "gravite": ""})
    return failles


def paquets_du_systeme():
    """Paquets de l'image, d'après Buildroot."""
    dire("Paquets de l'image…")
    fait = subprocess.run([RACINE / "scripts/build.sh", "x86_64", "--no-print-directory", "-s", "show-info"],
                          capture_output=True, text=True, stdin=subprocess.DEVNULL)
    debut = fait.stdout.find('{ "')
    if debut < 0:
        sys.exit(f"Buildroot ne dit pas ses paquets :\n{fait.stderr[-800:]}")
    tous, _ = json.JSONDecoder().raw_decode(fait.stdout[debut:])
    return {nom: {"version": p["version"], "cpe": p.get("cpe-id", ""), "corrigees": sorted(p.get("ignore_cves", []))}
            for nom, p in sorted(tous.items()) if p["type"] == "target" and not p["virtual"] and p.get("version", "local") not in ("", "local")}


def note(cve):
    for sorte in ("cvssMetricV40", "cvssMetricV31", "cvssMetricV30", "cvssMetricV2"):
        for mesure in cve.get("metrics", {}).get(sorte, []):
            return mesure["cvssData"]["baseScore"]
    return 0


def ordre(version):
    """Clé pour comparer deux versions ; « 3.0rc1 » vient avant « 3.0 »."""
    morceaux = re.findall(r"\d+|[a-z]+", version.lower())
    avant = {"alpha": -4, "beta": -3, "pre": -2, "rc": -2, "dev": -5}
    return [(int(m), "") if m.isdigit() else (avant.get(m, 0), m) for m in morceaux] + [(-1, "")]


def plages(cve, produit):
    """Versions touchées de ce produit : NVD trouve un produit, mais ne compare pas les numéros."""
    noeuds = [n for c in cve.get("configurations", []) for n in c["nodes"]]
    trouvees = []
    for un in (m for n in noeuds for m in n["cpeMatch"] if m["vulnerable"]):
        champs = un["criteria"].split(":")
        if champs[3:5] == produit:
            trouvees.append([champs[5], champs[6], *(un.get(borne) for borne in (
                "versionStartIncluding", "versionStartExcluding", "versionEndIncluding", "versionEndExcluding"))])
    return trouvees


def est_touchee(version, plage):
    exacte, suite, depuis, apres, jusque, avant = plage
    ici = ordre(version)
    if exacte not in ("*", "-"):
        return ordre(exacte) == ici and suite in ("*", "-")
    return not (depuis and ici < ordre(depuis) or apres and ici <= ordre(apres)
                or jusque and ici > ordre(jusque) or avant and ici >= ordre(avant))


def failles_nvd(paquets):
    """Failles de chaque paquet qui a un nom chez NVD."""
    garde = SORTIE / "nvd"
    garde.mkdir(parents=True, exist_ok=True)
    cle = os.environ.get("NVD_API_KEY")
    failles = []
    for nom, paquet in paquets.items():
        if not paquet["cpe"]:
            continue
        copie = garde / (re.sub(r"[^\w.-]", "_", f"{nom}-{paquet['version']}") + ".json")
        if copie.exists() and time.time() - copie.stat().st_mtime < UN_JOUR:
            fiches = json.loads(copie.read_text())
        else:
            dire(f"NVD : {nom} {paquet['version']}")
            fiches, debut = [], 0
            while True:
                question = urllib.parse.urlencode({"virtualMatchString": paquet["cpe"], "startIndex": debut})
                try:
                    page = joindre(f"{NVD}?{question}", entetes={"apiKey": cle} if cle else None)
                except urllib.error.HTTPError as erreur:
                    if erreur.code != 404:
                        raise
                    page = {"vulnerabilities": [], "totalResults": 0}
                time.sleep(0.7 if cle else 6.2)
                for un in page["vulnerabilities"]:
                    cve = un["cve"]
                    texte = next((d["value"] for d in cve["descriptions"] if d["lang"] == "en"), "")
                    fiches.append({"id": cve["id"], "resume": court(texte, 300), "gravite": note(cve), "etat": cve["vulnStatus"],
                                   "plages": plages(cve, paquet["cpe"].split(":")[3:5])})
                debut += len(page["vulnerabilities"])
                if not page["vulnerabilities"] or debut >= page["totalResults"]:
                    break
            copie.write_text(json.dumps(fiches))
        numero = paquet["cpe"].split(":")[5]
        for f in fiches:
            touchees = [p for p in f["plages"] if est_touchee(numero, p)]
            if touchees and f["etat"] != "Rejected" and f["id"] not in paquet["corrigees"]:
                failles.append({"paquet": nom, "version": paquet["version"], "avis": False, "id": f["id"], "resume": f["resume"],
                                "gravite": f["gravite"], "corrigee": ", ".join(sorted({p[5] for p in touchees if p[5]}))})
    return failles


def buildroot():
    """La version de Buildroot, et la dernière de la même série et de toutes."""
    ici = git("describe", "--tags", "--always", depot=RACINE / "buildroot").strip()
    marques = git("ls-remote", "--tags", "--refs", "origin", depot=RACINE / "buildroot")
    versions = sorted((tuple(map(int, n.split("."))) for n in re.findall(r"refs/tags/(\d{4}\.\d\d(?:\.\d+)?)$", marques, re.M)))
    ecrire = lambda v: f"{v[0]}.{v[1]:02}" + (f".{v[2]}" if len(v) > 2 else "")
    serie = [v for v in versions if ici.startswith(ecrire(v[:2]))]
    return ici, ecrire(serie[-1]) if serie else "?", ecrire(versions[-1]) if versions else "?"


def court(texte, longueur=150):
    texte = " ".join(texte.split()).replace("|", "/")
    return texte if len(texte) <= longueur else texte[:longueur - 1] + "…"


def tableau(failles):
    lignes = ["| Faille | Paquet | Gravité | Corrigée dans | Résumé |", "| --- | --- | --- | --- | --- |"]
    for f in sorted(failles, key=lambda f: (-(f["gravite"] or 0), f["paquet"], f["id"])):
        lignes.append(f"| {f['id']} | {f['paquet']} {f['version']} | {f['gravite'] or '?'} | {f['corrigee'] or '?'} | {court(f['resume'])} |")
    return "\n".join(lignes)


def corrigees_depuis(version):
    """Ce que `version` avait et que l'on n'a plus."""
    avant, ici = bibliotheques(version), bibliotheques()
    failles = failles_osv(set(avant) - set(ici))
    restent = {(f["id"], f["paquet"]) for f in failles_osv(k for k in ici if k[1] in {f["paquet"] for f in failles})}
    ancien, actuel = lire("securite/paquets.json", version), json.loads(PAQUETS.read_text())
    if not ancien:
        # Le fichier n'existait pas encore : la première version suivie en tient lieu.
        premier = git("log", "--diff-filter=A", "--format=%H", "--", "securite/paquets.json").split()
        ancien = lire("securite/paquets.json", premier[-1]) if premier else "{}"
    ancien = json.loads(ancien)
    changes = {n: p for n, p in ancien.items() if actuel.get(n) != p}
    systeme = failles_nvd(changes)
    restent |= {(f["id"], f["paquet"]) for f in failles_nvd({n: actuel[n] for n in changes if n in actuel})}
    vraies = [f for f in failles + systeme if not f["avis"] and (f["id"], f["paquet"]) not in restent]
    nouvelle = {n: v for _, n, v in ici} | {n: p["version"] for n, p in actuel.items()}
    print(f"Failles corrigées depuis {version} :\n" if vraies else f"Aucune faille connue corrigée depuis {version}.")
    vues = set()
    for f in sorted(vraies, key=lambda f: (f["paquet"], f["id"])):
        if (f["id"], f["paquet"]) not in vues:
            vues.add((f["id"], f["paquet"]))
            print(f"- **{f['id']}** ({f['paquet']} {f['version']} → {nouvelle.get(f['paquet'], 'retiré')}) : {court(f['resume'])}")


def main():
    options = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    options.add_argument("--figer", action="store_true")
    options.add_argument("--depuis", metavar="VERSION")
    options = options.parse_args()
    SORTIE.mkdir(parents=True, exist_ok=True)
    if options.depuis:
        return corrigees_depuis(options.depuis)
    dire("Bibliothèques…")
    utilisees = bibliotheques()
    failles = failles_osv(utilisees)
    paquets = paquets_du_systeme()
    if options.figer:
        PAQUETS.parent.mkdir(exist_ok=True)
        PAQUETS.write_text(json.dumps(paquets, indent=1, ensure_ascii=False) + "\n")
    failles += failles_nvd(paquets)
    ecartees = tomllib.loads(ECARTEES.read_text()) if ECARTEES.exists() else {}
    ouvertes = [f for f in failles if not f["avis"] and f["id"] not in ecartees]
    ici, serie, derniere = buildroot()
    muets = [f"{n} {p['version']}" for n, p in paquets.items() if not p["cpe"]]
    avis = sorted({f"{f['paquet']} {f['version']} ({f['id']})" for f in failles if f["avis"] and f["id"] not in ecartees})
    rapport = [
        f"# Failles connues, le {time.strftime('%Y-%m-%d')}", "",
        f"{len(utilisees)} bibliothèques et {len(paquets)} paquets du système. "
        f"Buildroot {ici} ; dernière de la série : {serie} ; dernière de toutes : {derniere}.", "",
        f"## À examiner : {len(ouvertes)}", "", tableau(ouvertes) if ouvertes else "Rien.", "",
        f"## Écartées, avec leur raison : {len(ecartees)}", "",
        *[f"- {nom} : {raison}" for nom, raison in ecartees.items()], "",
        f"## Plus entretenues : {len(avis)}", "", *[f"- {un}" for un in avis], "",
        "## Sans nom chez NVD, à suivre à la main", "", ", ".join(muets) or "Aucun.", "",
    ]
    (SORTIE / "rapport.md").write_text("\n".join(rapport))
    dire(f"{len(ouvertes)} à examiner : output/failles/rapport.md")
    return 1 if ouvertes else 0


sys.exit(main())
