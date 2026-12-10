# Änderungen

Jede Änderung bekommt eine neue Versionsnummer (Patch + 1) und hier einen Eintrag mit Wer, Was und Wann.

## 0.3.0 (10.12.2026)

Wer: Claude im Auftrag von Wolfgang Preier („Mach bitte den Sicherheitsbericht für ShopTest“, 10.12.2026 03:18; Vorgabe 9.12.2026: CRA-Sicherheitsbericht in allen Repositories). Was: Sicherheitsbericht und Behebung aller Befunde.

* Sicherheitsbericht nach CRA wie in PPCShop: `ci/sicherheitsbericht.sh`, `ci/geheimnisse.sh`, `deny.toml`, `sicherheit/bewertungen.toml`; Arbeitsablauf `Sicherheitsbericht` (wöchentlich, nach jedem Merge, von Hand) legt jeden Bericht auf dem Zweig `sicherheitsberichte` ab; `docs/sicherheitsaudit.md`, `SECURITY.md`.
* Neuer Arbeitsablauf `CI` (Clippy mit Warnungen als Fehler, alle Tests, cargo deny); bisher hatte ShopTest keine CI.
* Erster Bericht ROT, danach GRÜN:
  * RUSTSEC-2023-0071 (Marvin-Angriff, rsa 0.9): `ebics-sim` auf rsa 0.10 (geblindetes Signieren, crypto-bigint 0.7).
  * RUSTSEC-2026-0387 (crypto-bigint 0.5, nicht zeitkonstant): `tsa-sim` auf p256 0.14.
  * RUSTSEC-2026-0543/-0555 (chrono, chrono-tz ungepflegt): `sim-kern`, `ebics-sim`, `paket-sim` auf jiff (Zeitzone Europe/Vienna eingebaut); `sim_kern::Uhr` rechnet jetzt mit `Zeitpunkt`/`Datum`/`Uhrzeit`.
  * zurückgezogene serde-Stände per `cargo update` ersetzt; `publish = false` für alle Simulatoren (cargo deny: Pfad-Abhängigkeiten).
* Schlüssel für RSA und P-256 direkt aus dem Zufall des Betriebssystems (`getrandom`).

## 0.2.1 (10.12.2026)

Wer: Claude im Auftrag von Wolfgang Preier (Entscheidung 10.12.2026, 01:26: statt NLnet nur FLOSS/fund; Vorgabe 9.12.2026, 23:42: Dokumentation und Versionierung in allen Repositories). Was: Förderangaben und Änderungsprotokoll.

* `.well-known/funding-manifest-urls`: verweist auf das gemeinsame Förder-Manifest `funding.json` im Repository ppc-sealservice; dort ist ShopTest als Projekt „ShopTest simulators“ eingetragen.
* `LICENSE`: Text der Apache-2.0 ergänzt (in `Cargo.toml` schon so angegeben, Datei fehlte).
* Dieses `CHANGELOG.md` neu angelegt; frühere Fassungen unten aus der Git-Geschichte nachgetragen.

## 0.2.0 (9.12.2026)

Wer: Claude im Auftrag von Wolfgang Preier (Auftrag 9.12.2026, 22:08). Was: Simulatoren für Zeitstempel (RFC 3161, `tsa-sim`), WORM-Speicher (S3 Object Lock, `worm-sim`) und Signierdienst (Protokoll v1, `signier-sim`); simulierte Zeit mit jiff.

## 0.1.0 (9.12.2026)

Wer: Claude im Auftrag von Wolfgang Preier (O-87, O-88). Was: `sim-kern`, virtuelle Bank `ebics-sim` (EBICS 3.0, ISO 20022) und virtueller Paketdienst `paket-sim` mit den Tests SIM-01 bis SIM-16.
