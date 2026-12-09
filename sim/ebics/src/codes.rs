//! EBICS-Rückgabecodes (technisch im Header, fachlich im Body).
//!
//! Die Werte folgen Anhang 1 der EBICS-Spezifikation 3.0. Vor der Abnahme gegen
//! echte Banken (Teststufe T2) ist die Liste mit dem Original abzugleichen.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Code(pub &'static str, pub &'static str);

impl Code {
    pub fn nummer(self) -> &'static str {
        self.0
    }
    pub fn text(self) -> &'static str {
        self.1
    }
}

pub const OK: Code = Code("000000", "EBICS_OK");
pub const DOWNLOAD_POSTPROCESS_DONE: Code = Code("011000", "EBICS_DOWNLOAD_POSTPROCESS_DONE");
pub const DOWNLOAD_POSTPROCESS_SKIPPED: Code = Code("011001", "EBICS_DOWNLOAD_POSTPROCESS_SKIPPED");
pub const AUTHENTICATION_FAILED: Code = Code("061001", "EBICS_AUTHENTICATION_FAILED");
pub const INVALID_REQUEST: Code = Code("061002", "EBICS_INVALID_REQUEST");
pub const INTERNAL_ERROR: Code = Code("061099", "EBICS_INTERNAL_ERROR");
pub const NO_DOWNLOAD_DATA_AVAILABLE: Code = Code("090005", "EBICS_NO_DOWNLOAD_DATA_AVAILABLE");
pub const INVALID_USER_OR_USER_STATE: Code = Code("091002", "EBICS_INVALID_USER_OR_USER_STATE");
pub const USER_UNKNOWN: Code = Code("091003", "EBICS_USER_UNKNOWN");
pub const INVALID_USER_STATE: Code = Code("091004", "EBICS_INVALID_USER_STATE");
pub const INVALID_ORDER_TYPE: Code = Code("091005", "EBICS_INVALID_ORDER_TYPE");
pub const INVALID_XML: Code = Code("091010", "EBICS_INVALID_XML");
pub const INVALID_HOST_ID: Code = Code("091011", "EBICS_INVALID_HOST_ID");
pub const TX_UNKNOWN_TXID: Code = Code("091101", "EBICS_TX_UNKNOWN_TXID");
pub const TX_MESSAGE_REPLAY: Code = Code("091103", "EBICS_TX_MESSAGE_REPLAY");
pub const TX_SEGMENT_NUMBER_EXCEEDED: Code = Code("091104", "EBICS_TX_SEGMENT_NUMBER_EXCEEDED");
pub const INVALID_ORDER_PARAMS: Code = Code("091112", "EBICS_INVALID_ORDER_PARAMS");
pub const INVALID_ORDER_DATA_FORMAT: Code = Code("090004", "EBICS_INVALID_ORDER_DATA_FORMAT");
pub const SIGNATURE_VERIFICATION_FAILED: Code =
    Code("091301", "EBICS_SIGNATURE_VERIFICATION_FAILED");
pub const ACCOUNT_AUTHORISATION_FAILED: Code = Code("091302", "EBICS_ACCOUNT_AUTHORISATION_FAILED");
