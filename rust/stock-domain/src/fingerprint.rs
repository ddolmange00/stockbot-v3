//! `decision_semantic_fingerprint.v1` (`STRATEGY.md` §3-5).
//!
//! The fingerprint identifies the *meaning* of a decision, not the bytes of the
//! binary that produced it: reformatting code leaves it unchanged, while moving
//! any declared version axis or the data revision moves it. It must be
//! byte-identical across platforms, so the input is an explicit ASCII framing —
//! never a struct memory layout or a hash-map iteration order.

use sha2::{Digest, Sha256};

use crate::abi::{ABI_VERSION, SemanticAbiV1};

/// Marker for the v1 fingerprint rule implemented by [`compute`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct DecisionSemanticFingerprintV1;

impl DecisionSemanticFingerprintV1 {
    /// Contract id of this fingerprint rule.
    pub const ID: &'static str = "decision_semantic_fingerprint.v1";
}

/// Lower-case sha256 hex over:
///
/// ```text
/// "semantic_abi.v1\n"
/// "<field>=<len>:<value>\n"   x 15, in SemanticAbiV1 declaration order
/// "data_revision=<len>:<data_revision>\n"
/// ```
///
/// `<len>` is the UTF-8 byte length of the value in decimal. Without it a value
/// containing `\n` or `=` could impersonate the next field and two different
/// ABIs would fingerprint identically — see
/// [`crate::package::framed`] for the shared helper.
pub fn compute(abi: &SemanticAbiV1, data_revision: &str) -> String {
    let mut buf = String::new();
    buf.push_str(ABI_VERSION);
    buf.push('\n');
    for (key, value) in abi.fields() {
        buf.push_str(key);
        buf.push('=');
        crate::package::framed(&mut buf, value);
        buf.push('\n');
    }
    buf.push_str("data_revision=");
    crate::package::framed(&mut buf, data_revision);
    buf.push('\n');
    hex::encode(Sha256::digest(buf.as_bytes()))
}
