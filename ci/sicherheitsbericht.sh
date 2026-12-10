#!/usr/bin/env bash
# Sicherheitsbericht nach Cyber Resilience Act (Verordnung (EU) 2024/2847, Anhang I Teil II):
# Schwachstellen der Komponenten erkennen, bewerten und dokumentieren.
#
# Erzeugt ziel/sicherheitsbericht/bericht.md und bericht.json aus:
#   * cargo deny (Schwachstellen, nicht gepflegte und zurückgezogene Pakete, Lizenzen)
#   * cargo metadata (Anzahl der Komponenten = Umfang der SBOM)
#   * Geheimnissuche (ci/geheimnisse.sh)
#   * eigene Bewertungen je Meldung in sicherheit/bewertungen.toml (wie VEX:
#     betroffen / nicht betroffen / behoben, mit Begründung)
# Der Bericht entsteht immer; die Ampel darin sagt, ob etwas zu tun ist.
# In der CI legt der Arbeitsablauf "Sicherheitsbericht" ihn wöchentlich und bei
# jedem Merge auf dem Zweig `sicherheitsberichte` ab (online, mit Verlauf).
set -uo pipefail
cd "$(dirname "$0")/.."
AUS=ziel/sicherheitsbericht
mkdir -p "$AUS"

cargo deny --version >/dev/null 2>&1 || { echo "FEHLER: cargo-deny fehlt (cargo install --locked cargo-deny)" >&2; exit 2; }

cargo deny --format json check advisories 2> "$AUS/advisories.jsonl" >/dev/null; echo $? > "$AUS/advisories.rc"
cargo deny --format json check licenses bans sources 2> "$AUS/lizenzen.jsonl" >/dev/null; echo $? > "$AUS/lizenzen.rc"
cargo metadata --locked --format-version 1 > "$AUS/metadata.json" 2>/dev/null
if ci/geheimnisse.sh > "$AUS/geheimnisse.txt" 2>&1; then echo 0 > "$AUS/geheimnisse.rc"; else echo 1 > "$AUS/geheimnisse.rc"; fi
rustc --version > "$AUS/rustc.txt"
cargo deny --version > "$AUS/deny.txt"

python3 -I ci/sicherheitsbericht.py "$AUS" "$PWD"
