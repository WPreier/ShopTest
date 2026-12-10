# Sicherheit

ShopTest enthält Simulatoren (Bank, Paketdienst, Zeitstempel, WORM, Signierdienst) für Tests von PPCShop. Sie laufen nur in Tests und in der CI, mit Wegwerfschlüsseln und ohne echte Daten. Trotzdem gelten dieselben Regeln wie für den Shop (Vorgabe Wolfgang Preier 9.12.2026: Sicherheitsaudit und regelmäßiger Sicherheitsbericht nach CRA in allen Repositories).

## Schwachstellen melden

Bitte vertraulich an **security@ppcshop.online** (Adresse wird vor Start 1 endgültig eingerichtet), nicht als öffentliches Issue. Eingangsbestätigung binnen 2 Werktagen, koordinierte Offenlegung nach der Korrektur.

## Unterstützte Versionen

Nur der jeweils neueste Stand von `main`. Die Simulatoren sind kein Produkt für den Betrieb.

## Sicherheitsberichte und Audits

* Automatischer Sicherheitsbericht: Zweig [`sicherheitsberichte`](https://github.com/WPreier/ShopTest/tree/sicherheitsberichte), `aktuell.md` (wöchentlich montags, nach jedem Merge, von Hand).
* Verfahren und Prüfliste: [docs/sicherheitsaudit.md](docs/sicherheitsaudit.md); Audits unter `sicherheit/audits/`; Bewertungen einzelner Meldungen in `sicherheit/bewertungen.toml`.
