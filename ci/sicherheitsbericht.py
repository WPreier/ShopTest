"""Baut den Sicherheitsbericht (Markdown + JSON) aus den Rohdaten von ci/sicherheitsbericht.sh."""
import datetime
import json
import os
import subprocess
import sys
import tomllib

aus, wurzel = sys.argv[1], sys.argv[2]


def lesen(name):
    with open(os.path.join(aus, name), encoding="utf-8") as f:
        return f.read()


def jsonl(name):
    for zeile in lesen(name).splitlines():
        zeile = zeile.strip()
        if zeile.startswith("{"):
            try:
                yield json.loads(zeile)
            except json.JSONDecodeError:
                pass


def git(*a):
    return subprocess.run(["git", *a], cwd=wurzel, capture_output=True, text=True).stdout.strip()


with open(os.path.join(wurzel, "Cargo.toml"), "rb") as f:
    cargo = tomllib.load(f)
ws = cargo.get("workspace", {}).get("package", {}) or cargo.get("package", {})
produkt = os.path.basename(ws.get("repository", wurzel).rstrip("/"))
version = ws.get("version", "?")

bew_pfad = os.path.join(wurzel, "sicherheit", "bewertungen.toml")
bewertungen = {}
if os.path.exists(bew_pfad):
    with open(bew_pfad, "rb") as f:
        for b in tomllib.load(f).get("bewertung", []):
            bewertungen[b["id"]] = b

meldungen = []
for e in jsonl("advisories.jsonl"):
    if e.get("type") != "diagnostic":
        continue
    fld = e.get("fields", {})
    adv = fld.get("advisory")
    if not adv:
        continue
    pakete = sorted({f"{g['Krate']['name']} {g['Krate']['version']}" for g in fld.get("graphs", []) if "Krate" in g})
    art = adv.get("informational") or "vulnerability"
    b = bewertungen.get(adv["id"], {})
    meldungen.append({
        "id": adv["id"],
        "art": art,
        "paket": adv.get("package"),
        "betroffen": pakete,
        "titel": adv.get("title", ""),
        "cvss": adv.get("cvss"),
        "url": f"https://rustsec.org/advisories/{adv['id']}.html",
        "bewertung": b.get("status", "unbewertet"),
        "begruendung": b.get("begruendung", ""),
        "frist": b.get("frist", ""),
    })
for e in jsonl("advisories.jsonl"):
    fld = e.get("fields", {})
    if e.get("type") == "diagnostic" and fld.get("code") == "yanked":
        meldungen.append({"id": "yanked", "art": "yanked", "paket": fld.get("message", ""), "betroffen": [],
                          "titel": fld.get("message", ""), "cvss": None, "url": "",
                          "bewertung": "unbewertet", "begruendung": "", "frist": ""})

meta = json.loads(lesen("metadata.json") or "{}")
pakete = meta.get("packages", [])
eigene = [p for p in pakete if p.get("source") is None]
fremde = [p for p in pakete if p.get("source") is not None]

lizenz_rc = int(lesen("lizenzen.rc").strip() or 1)
geheim_rc = int(lesen("geheimnisse.rc").strip() or 1)

offen_schwach = [m for m in meldungen if m["art"] == "vulnerability" and m["bewertung"] in ("unbewertet", "betroffen")]
offen_sonst = [m for m in meldungen if m["art"] != "vulnerability" and m["bewertung"] == "unbewertet"]
if offen_schwach or geheim_rc:
    ampel = "ROT"
elif offen_sonst or lizenz_rc:
    ampel = "ORANGE"
else:
    ampel = "GRÜN"

jetzt = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0)
bericht = {
    "format": "ppc-sicherheitsbericht/1",
    "produkt": produkt,
    "version": version,
    "commit": git("rev-parse", "HEAD"),
    "erstellt": jetzt.isoformat().replace("+00:00", "Z"),
    "ampel": ampel,
    "werkzeuge": {"rustc": lesen("rustc.txt").strip(), "cargo-deny": lesen("deny.txt").strip()},
    "komponenten": {"eigene": len(eigene), "fremde": len(fremde)},
    "lizenzen_ok": lizenz_rc == 0,
    "geheimnisse_ok": geheim_rc == 0,
    "meldungen": meldungen,
}
with open(os.path.join(aus, "bericht.json"), "w", encoding="utf-8") as f:
    json.dump(bericht, f, ensure_ascii=False, indent=2)

z = []
z.append(f"# Sicherheitsbericht {produkt} {version}")
z.append("")
z.append(f"Erstellt {bericht['erstellt']} aus Commit `{bericht['commit'][:12]}`. Ampel: **{ampel}**.")
z.append("")
z.append("Grundlage: Cyber Resilience Act (Verordnung (EU) 2024/2847), Anhang I Teil II: Komponenten erfassen (SBOM), "
         "Schwachstellen erkennen, bewerten, zeitnah beheben und dokumentieren. Der Bericht entsteht automatisch; "
         "die Bewertungen stammen aus `sicherheit/bewertungen.toml`.")
z.append("")
z.append("| Prüfung | Ergebnis |")
z.append("|---|---|")
z.append(f"| Komponenten | {len(eigene)} eigene, {len(fremde)} fremde Rust-Pakete (vollständige SBOM als CycloneDX im CI-Lauf „Lieferkette“) |")
z.append(f"| Schwachstellen (RustSec) | {sum(1 for m in meldungen if m['art']=='vulnerability')} gemeldet, davon offen {len(offen_schwach)} |")
z.append(f"| nicht gepflegt / zurückgezogen / Hinweise | {sum(1 for m in meldungen if m['art']!='vulnerability')}, davon unbewertet {len(offen_sonst)} |")
z.append(f"| Lizenzen und Quellen (cargo deny) | {'in Ordnung' if lizenz_rc == 0 else 'FEHLER'} |")
z.append(f"| Geheimnisse im Repository | {'keine gefunden' if geheim_rc == 0 else 'FUND, sofort prüfen'} |")
z.append(f"| Werkzeuge | {bericht['werkzeuge']['rustc']}; {bericht['werkzeuge']['cargo-deny']} |")
z.append("")
z.append("## Meldungen")
z.append("")
if not meldungen:
    z.append("Keine Meldungen.")
else:
    z.append("| ID | Art | Paket | Titel | Bewertung | Begründung / Frist |")
    z.append("|---|---|---|---|---|---|")
    for m in meldungen:
        idtext = f"[{m['id']}]({m['url']})" if m["url"] else m["id"]
        z.append(f"| {idtext} | {m['art']} | {', '.join(m['betroffen']) or m['paket']} | {m['titel']} | "
                 f"{m['bewertung']} | {m['begruendung']} {('Frist ' + m['frist']) if m['frist'] else ''} |")
z.append("")
z.append("## Bedeutung der Ampel")
z.append("")
z.append("* **GRÜN:** keine offene Schwachstelle, alles bewertet.")
z.append("* **ORANGE:** unbewertete Hinweise (nicht gepflegt, zurückgezogen) oder Lizenzfehler: binnen 7 Tagen bewerten.")
z.append("* **ROT:** offene oder unbewertete Schwachstelle oder Geheimnis im Repository: sofort handeln; aktiv ausgenutzte "
         "Schwachstellen meldet der Hersteller binnen 24 Stunden an ENISA/CSIRT (CRA Art. 14).")
z.append("")
with open(os.path.join(aus, "bericht.md"), "w", encoding="utf-8") as f:
    f.write("\n".join(z))
print(f"Sicherheitsbericht {produkt} {version}: {ampel} → {aus}/bericht.md")
