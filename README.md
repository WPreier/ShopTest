# ShopTest

Test-Applikation für PPCShop. Dieses Repository enthält zuerst die zwei **Simulatoren** aus ShopPlan Kap. 31 (IF-25, IF-26; offener Punkt O-88). Gegen sie testet der Shop, bevor EBICS und ein echter Paketdienst angebunden werden (geplant 2027).

| Crate | Pfad | Zweck |
|---|---|---|
| `sim-kern` | `sim/kern` | gemeinsame Teile: simulierte Uhr, TARGET-Kalender, IBAN-Prüfung, Beträge in Cent |
| `ebics-sim` | `sim/ebics` | virtuelle Bank: EBICS 3.0 (H005), pain.001/008, pain.002, camt.052/053/054, Rückgaben, Empfängerüberprüfung |
| `paket-sim` | `sim/paket` | virtueller Paketdienst: REST mit OAuth-Token, Etiketten (PDF, ZPL), Statuslauf, Webhooks, Retouren, Abrechnung |

Sprache Rust (Edition 2024), kein `unsafe`, keine externen Dienste. Beide Simulatoren laufen ohne Datenbank im Speicher.

```sh
cargo test --workspace            # 42 Tests, darunter SIM-01 bis SIM-16
cargo run -p ebics-sim            # virtuelle Bank auf 127.0.0.1:8090
cargo run -p paket-sim            # virtueller Paketdienst auf 127.0.0.1:8091
```

## Simulierte Zeit

Beide Simulatoren rechnen mit einer eigenen Uhr (`sim_kern::Uhr`). Sie läuft mit der echten Zeit mit oder steht fest (`PPCSIM_UHR_START`, `PAKETSIM_UHR_START`). Über die Steuer-API (`POST /steuer/uhr` mit `vorstellen_sekunden` oder `setzen`) wird sie nur **vorwärts** gestellt. Alles Fällige (Tagesabschluss, Rückgaben, Statusereignisse) wird dann in zeitlicher Reihenfolge nachgeholt. Die Uhr läuft nie zurück, so dass Fristen nicht rückwärts laufen können.

## Virtuelle Bank (`ebics-sim`)

### EBICS

`POST /ebics` nimmt EBICS-3.0-Nachrichten (H005) an:

* **Unterhaltung ohne Anmeldung:** HEV, INI, HIA. Danach schaltet die Steuer-API den Teilnehmer frei, so wie es die Bank nach dem unterschriebenen INI-Brief macht.
* **Bankschlüssel:** HPB.
* **Hochladen (BTU):** Dienst SCT (pain.001, Überweisungen) und SDD (pain.008, Lastschriften CORE und B2B), mit A006-Unterschrift (RSA-PSS, SHA-256).
* **Herunterladen (BTD):** PSR (pain.002), EOP (camt.053), REP (camt.054), STM (camt.052), mit Quittung (Receipt).
* **Ablauf:** Transaktionen in den Phasen Initialisierung, Transfer und Quittung, aufgeteilt in Segmente.
* **Prüfungen:** Nonce-Wiederholung, Host-ID, Teilnehmerstatus und Kontoberechtigung werden geprüft.

**Bankverhalten**

* Annahmeschluss ist 15:00, der Tagesabschluss 18:00 (Wien). Gerechnet wird mit dem TARGET-Kalender.
* Eine Sammelbuchung wird ganz oder gar nicht gebucht.
* Bei einer Lastschrift wird die Vorlaufzeit geprüft. Ein B2B-Mandat muss bei der Bank hinterlegt sein, sonst gibt es MD01.
* **Rückgaben:** AC04, AM04 und MD06 (MD06 nur bei CORE und nur bis 8 Wochen). Bei einer Rücklastschrift fallen 3,50 € Gebühr an.
* Eine doppelte Einreichung wird erkannt (DU01).
* **Empfängerüberprüfung:** `POST /vop/v1/payee-verifications` liefert MTCH, CMTC, NMTC oder NOAP.

**Steuer-API** (`/steuer/...`, Kopf `x-steuer-token`, wenn `PPCSIM_STEUER_TOKEN` gesetzt ist):

* teilnehmer, teilnehmer/freischalten
* konto, konto/{iban}, fremdkonto
* eingang (Zahlungseingang), regel (Rückgabe erzwingen), b2b-mandat, widerspruch
* uhr, stoerung (Zeitüberschreitung, interner Fehler, abgeschnittene Antwort)
* dokumente

**Bewusste Vereinfachungen (vor der Abnahme gegen die echte Bank prüfen):**

* Keine E002-Verschlüsselung der Auftragsdaten. Die Daten werden nur mit zlib gepackt und base64-kodiert.
* Die X002-Authentifikationssignatur wird nicht geprüft.
* Öffentliche Schlüssel werden als `RSAKeyValue` übertragen, nicht als Zertifikat.
* Die Rückgabecodes in `sim/ebics/src/codes.rs` folgen Anhang 1 der EBICS-Spezifikation nach bestem Wissen. **Vor der Abnahme gegen den aktuellen Anhang 1 prüfen.**
* XML-Schemas werden nicht validiert. Die Leser prüfen die Pflichtfelder, Summen und IBANs fachlich.

## Virtueller Paketdienst (`paket-sim`)

### Kundenschnittstelle

| Aufruf | Verhalten |
|---|---|
| `POST /oauth/token` | Client-Credentials (Formular oder Basic). Das Token gilt 1 Stunde simulierte Zeit, danach gibt es 401 mit `error_description="expired"`. |
| `POST /v1/sendungen` | Sendung anlegen. Antwort mit Sendungsnummer (`PPS` + 10 Ziffern + Luhn-Prüfziffer), Preis und Etikett. Kopf `Idempotency-Key`: derselbe Inhalt liefert dieselbe Sendung, ein anderer Inhalt gibt 409. Fehler kommen feldgenau mit 422. |
| `GET /v1/sendungen/{nr}` | Status und alle Ereignisse |
| `GET /v1/sendungen/{nr}/etikett` | PDF A6 oder ZPL II, mit Code-128-Strichcode |
| `DELETE /v1/sendungen/{nr}` | Storno bis zur Übernahme, danach 409 |
| `POST /v1/tagesabschluss` | Manifest. Abholung um 17:00, am nächsten Geschäftstag, wenn die Abholung schon vorbei ist |
| `GET /v1/aenderungen?seit=` | Abfrage statt Webhook |
| `POST /v1/retouren` | Retourenetikett (`PPR…`) mit Abgabecode für QR |
| `GET /v1/paketshops?plz=` | Paketshops |
| `GET /v1/abrechnung?monat=JJJJ-MM` | Monatsabrechnung als CSV (`;`), mit Zuschlägen |

Alle `/v1`-Aufrufe sind je Kunde begrenzt (Standard 60 je simulierter Minute). Darüber gibt es 429 mit `Retry-After`. Eingespielte Störungen geben 503 mit `Retry-After: 30`.

**Prüfungen:**

* Pflichtfelder
* Land: nur AT und DE
* Hausnummer
* Postleitzahl und Ort (mit Vorschlag)
* Paketshop
* höchstens 31,5 kg je Paket
* längste Seite höchstens 120 cm
* Gurtmaß höchstens 300 cm
* keine Nachnahme
* Produkt standard oder express
* Etikettformat pdf oder zpl

**Statuslauf:**

* angelegt → zur_abholung → uebernommen → im_verteilzentrum → in_zustellung → zugestellt, oder im_paketshop.
* Ausnahmen über `POST /steuer/ereignis`:
  * zustellversuch → am nächsten Tag im Paketshop
  * adresse_falsch, annahme_verweigert → Rücklauf an den Absender
  * adresse_korrigiert → 3,50 € Zuschlag
  * beschaedigt, verloren
  * zugestellt, abgestellt (mit Foto), abgeholt

**Webhooks:**

* JSON mit dem Kopf `X-Signatur: t=<unix>,sha256=<hex>`. Das ist HMAC-SHA256 über `"<t>.<körper>"` mit dem eingestellten Geheimnis.
* Wie bei echten Diensten können Meldungen **doppelt** und in **vertauschter Reihenfolge** kommen (`duplikate`, `vertauschen` in `POST /steuer/webhook`).
* Zugestellt wird nur an `http://`-Adressen, ohne TLS, für lokale Tests. Bei einem Fehler wird es wiederholt.
* Tests holen die Meldungen über `GET /steuer/webhooks` ab.

**Steuer-API:**

* kunde
* uhr
* ereignis
* retoure-abgegeben
* webhook, webhooks
* limit
* stoerung

**Umgebungsvariablen:**

* `PAKETSIM_ADRESSE`
* `PAKETSIM_UHR_START`
* `PAKETSIM_STEUER_TOKEN`
* `PAKETSIM_KUNDE` (`id:geheimnis`)
* `PAKETSIM_PLZ_CSV` (zusätzliche PLZ-Liste `land;plz;ort`)

**Bewusste Vereinfachungen:**

* Die PLZ-Liste ist ein kleiner Auszug (Burgenland, Wien und einige Städte). Deutsche PLZ werden nur auf das Format geprüft.
* Preise und Zuschläge sind Beispielwerte, keine Tarife eines bestimmten Dienstes.
* Der QR-Code wird als Inhalt (`qr_inhalt`) geliefert, nicht als Bild.

## Szenarien

Die Tests folgen ShopPlan `tests/szenarien.md`:

| Szenarien | Test |
|---|---|
| SIM-01 bis SIM-10 (Bank) | `sim/ebics/tests/szenarien.rs` |
| SIM-10 (Zeitüberschreitung über HTTP) | `sim/ebics/tests/http.rs` |
| SIM-11 bis SIM-16 (Paketdienst) | `sim/paket/tests/szenarien.rs` |

Weitere Tests prüfen Segmente, die Nonce-Wiederholung, Sammelbuchung und Deckung, geschlossene Konten, die Lastschrift-Vorlaufzeit, die Ratenbegrenzung, die Idempotenz, den Tokenablauf und das ZPL-Etikett.

## Lizenz

Apache-2.0
