# Sicherheitsaudit und Sicherheitsbericht (CRA)

Stand 0.3.0 (10.12.2026). Gleiches Verfahren wie in PPCShop (`docs/sicherheitsaudit.md` dort) und ppc-sealservice. Grundlage: Cyber Resilience Act, Verordnung (EU) 2024/2847, Anhang I Teil II (Umgang mit Schwachstellen).

## 1 Zwei Ebenen

| Ebene | Was | Wann | Wo online |
|---|---|---|---|
| **Sicherheitsbericht** (automatisch) | Komponenten, Schwachstellen (RustSec), nicht gepflegte und zurückgezogene Pakete, Lizenzen und Quellen, Geheimnissuche, eigene Bewertungen; Ampel GRÜN/ORANGE/ROT | wöchentlich (montags 04:17 UTC), nach jedem Merge in `main`, von Hand | Zweig [`sicherheitsberichte`](https://github.com/WPreier/ShopTest/tree/sicherheitsberichte): `aktuell.md`, Verlauf unter `berichte/JJJJ/` (Markdown + JSON) |
| **Sicherheitsaudit** (Mensch + Werkzeuge) | Durchsicht mit der Liste in Abschnitt 3 | bei neuen Simulatoren, mindestens jährlich | `sicherheit/audits/JJJJ-MM-TT.md` |

## 2 Sicherheitsbericht

* Erzeugen: `ci/sicherheitsbericht.sh` (braucht `cargo-deny`), Ergebnis in `ziel/sicherheitsbericht/bericht.{md,json}`.
* Regeln für Abhängigkeiten: `deny.toml` (nur freie, mit Apache-2.0 verträgliche Lizenzen, nur crates.io, kein OpenSSL, zurückgezogene Stände verboten).
* Bewertungen: jede Meldung in `sicherheit/bewertungen.toml` mit Status `betroffen`, `nicht_betroffen`, `behoben` oder `in_arbeit`, Begründung und Frist.

| Ampel | Bedeutung | Frist |
|---|---|---|
| GRÜN | nichts offen | – |
| ORANGE | unbewertete Hinweise oder Lizenzfehler | bewerten binnen 7 Tagen |
| ROT | offene oder unbewertete Schwachstelle, Geheimnis im Repository | sofort beheben |

## 3 Prüfliste

| Nr. | Punkt | Nachweis in ShopTest |
|---|---|---|
| T-01 | keine bekannte Schwachstelle in den Abhängigkeiten | Sicherheitsbericht GRÜN |
| T-02 | kein `unsafe` | `unsafe_code = "forbid"` im Workspace |
| T-03 | keine echten Schlüssel oder Daten | Schlüssel werden beim Start erzeugt; Geheimnissuche |
| T-04 | Simulatoren nur lokal | Standardadressen 127.0.0.1; Steuer-API mit `*_STEUER_TOKEN` absicherbar |
| T-05 | Kryptografie zeitkonstant, soweit von der Bibliothek angeboten | rsa ≥ 0.10 (geblindet), p256 0.14 mit crypto-bigint ≥ 0.7.6 |
| T-06 | gepflegte Bibliotheken | keine als ungepflegt gemeldeten Pakete (chrono durch jiff ersetzt) |

## 4 Verlauf

* 10.12.2026 (0.3.0), erster Bericht: **ROT**. RUSTSEC-2023-0071 (rsa 0.9, Marvin-Angriff) und RUSTSEC-2026-0387 (crypto-bigint 0.5 über p256 0.13), chrono und chrono-tz ungepflegt (RUSTSEC-2026-0543, -0555), drei zurückgezogene serde-Stände, Wildcard-Fehler der Pfad-Abhängigkeiten. Alles behoben (rsa 0.10, p256 0.14, jiff statt chrono, `cargo update`, `publish = false`). Danach **GRÜN**, alle Tests grün.
