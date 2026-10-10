//! Common-truth datum identity, shared by decision evidence and bar lineage.
use sha2::{Digest, Sha256};
use stock_stream::facts::NormalizedFact;

/// The scan's existing length-framed identity, without the receipt clock.
/// Re-receiving a datum changes neither its identity nor its input lineage.
pub(super) fn fact_digest(fact: &NormalizedFact) -> [u8; 32] {
    // Exhaustive: a new fact field must receive an explicit identity decision.
    let NormalizedFact {
        provider,
        route,
        instrument,
        market,
        occurred_at_ns,
        available_at_ns,
        ingested_at_ns: _,
        revision,
        quality,
        values,
        codes,
        flags,
    } = fact;
    let mut datum = String::new();
    let mut field = |name: &str, value: &str| {
        datum.push_str(name);
        datum.push('=');
        datum.push_str(&value.len().to_string());
        datum.push(':');
        datum.push_str(value);
        datum.push('\n');
    };
    field("provider", provider.as_str());
    field("route", route);
    field("instrument", instrument);
    field("market", market.code());
    field("occurred_at_ns", &occurred_at_ns.to_string());
    field("available_at_ns", &available_at_ns.to_string());
    field("revision", &revision.to_string());
    field("quality", quality.code());
    for (name, value) in values {
        field(
            "value",
            &format!("{}:{name}={}/{}", name.len(), value.raw(), value.scale()),
        );
    }
    // Empty maps add no bytes, preserving the pre-existing numeric fact ids.
    for (name, code) in codes {
        field("code", &format!("{}:{name}={code}", name.len()));
    }
    for (name, flag) in flags {
        field("flag", &format!("{}:{name}={flag}", name.len()));
    }
    Sha256::digest(datum.as_bytes()).into()
}

/// Combine ordered, fixed-width input identities; counts and a domain separate
/// a bar window from a composition of windows or an H1 re-anchor.
pub(super) fn input_digest(domain: &str, inputs: impl IntoIterator<Item = [u8; 32]>) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"bar_read_set.v1\0");
    hash.update((domain.len() as u64).to_be_bytes());
    hash.update(domain.as_bytes());
    let mut count = 0_u64;
    for input in inputs {
        hash.update(input);
        count += 1;
    }
    hash.update(count.to_be_bytes());
    hash.finalize().into()
}

/// The identity of a text input (a price view's factor revision), to compose
/// with [`input_digest`].
pub(super) fn text_digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}
