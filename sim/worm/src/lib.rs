//! Virtueller WORM-Objektspeicher (ShopPlan Kap. 06 Ebene 3, Kap. 40 D4, O-09).
//!
//! Teilmenge der S3-Schnittstelle, wie sie ein eigener Objektspeicher mit
//! Objektsperre (Zwischenlösung O-09) oder ein Anbieter spricht:
//!
//! * Anmeldung mit AWS Signature Version 4 (Kopf `Authorization`), Zeitabweichung höchstens 15 min,
//!   `x-amz-content-sha256` muss zum Körper passen.
//! * `PUT /{bucket}/{schluessel}` legt eine neue Version an. In einem Bucket mit Objektsperre ist
//!   eine Prüfsumme Pflicht (`x-amz-checksum-sha256` oder `Content-MD5`), sie wird geprüft.
//!   Sperre über `x-amz-object-lock-mode` (`COMPLIANCE`/`GOVERNANCE`) und
//!   `x-amz-object-lock-retain-until-date` (muss in der Zukunft liegen).
//! * `GET`/`HEAD` liefern die neueste Version mit Sperrköpfen und `x-amz-meta-*`.
//! * `DELETE` ohne `versionId` setzt eine Löschmarke (wie S3, die Versionen bleiben);
//!   `DELETE ?versionId=` einer gesperrten Version scheitert mit `AccessDenied`
//!   (`COMPLIANCE`: immer; `GOVERNANCE`: außer mit `x-amz-bypass-governance-retention: true`).
//!
//! Was der Simulator nicht kann: Multipart-Upload, Listen, Legal Hold, Verkürzen der Frist.

pub mod s3;
pub mod server;
