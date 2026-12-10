# Änderungen

Jede Änderung bekommt eine neue Versionsnummer (Patch + 1) und hier einen Eintrag mit Wer, Was und Wann.

## 0.2.1 (10.12.2026)

Wer: Claude im Auftrag von Wolfgang Preier (Entscheidung 10.12.2026, 01:26: statt NLnet nur FLOSS/fund; Vorgabe 9.12.2026, 23:42: Dokumentation und Versionierung in allen Repositories). Was: Förderangaben und Änderungsprotokoll.

* `.well-known/funding-manifest-urls`: verweist auf das gemeinsame Förder-Manifest `funding.json` im Repository ppc-sealservice; dort ist ShopTest als Projekt „ShopTest simulators“ eingetragen.
* `LICENSE`: Text der Apache-2.0 ergänzt (in `Cargo.toml` schon so angegeben, Datei fehlte).
* Dieses `CHANGELOG.md` neu angelegt; frühere Fassungen unten aus der Git-Geschichte nachgetragen.

## 0.2.0 (9.12.2026)

Wer: Claude im Auftrag von Wolfgang Preier (Auftrag 9.12.2026, 22:08). Was: Simulatoren für Zeitstempel (RFC 3161, `tsa-sim`), WORM-Speicher (S3 Object Lock, `worm-sim`) und Signierdienst (Protokoll v1, `signier-sim`); simulierte Zeit mit jiff.

## 0.1.0 (9.12.2026)

Wer: Claude im Auftrag von Wolfgang Preier (O-87, O-88). Was: `sim-kern`, virtuelle Bank `ebics-sim` (EBICS 3.0, ISO 20022) und virtueller Paketdienst `paket-sim` mit den Tests SIM-01 bis SIM-16.
