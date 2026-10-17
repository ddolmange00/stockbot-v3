//! The `position_state.sidecar_json` document (judgment-layer design §12-1 C, preservation map
//! §L): the judgment layer's shape.
//!
//! ```text
//! { "judge":  JudgeMemory          — the machines' states, arguments, values, frozen levels and
//!                                    recorded codes (map §L (1), `stock_judge::migrate`)
//!   …                              — every field the machines do not own, as it is (§L (2) the
//!                                    effector's: orders, exits, holds, backoffs, a person's
//!                                    commands and take-profit, the lot's origin; §L (3) the
//!                                    ledger's: market, book, candidate, entry)
//!   "legacy": { … }                — the document the memory was converted from, kept as it was
//!                                    (absent for a lot opened since) }
//! ```
//!
//! [`ManageMemory`]'s fields stay the runtime's working view; its derive (`remote = "Self"`) is
//! the older document, which is both what the conversion reads ([`from_manage_memory`]) and what
//! it rebuilds ([`to_manage_memory`]). So every write goes typed → older document → split, and
//! every read of the new shape goes rebuild → typed: the conversion is the only translation, and
//! a field the machines' part does not know refuses the write rather than being dropped.
//!
//! A document from before the shape (no `judge`) still reads exactly as it did; its memory keeps
//! the document as `legacy`, so the first write after keeps the old bytes whichever converts
//! first — `stockctl lots migrate-memory` at the install ([`convert_sidecar`]) or the runtime.
//!
//! [`from_manage_memory`]: stock_judge::migrate::from_manage_memory
//! [`to_manage_memory`]: stock_judge::migrate::to_manage_memory

use std::collections::BTreeSet;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use stock_judge::migrate::{self, JUDGE_MEMORY_VERSION, JudgeMemory};

use super::ManageMemory;

/// The document's judgment part ([`JudgeMemory`]).
pub const SIDECAR_JUDGE: &str = "judge";
/// The document a lot's memory was converted from, kept as it was.
pub const SIDECAR_LEGACY: &str = "legacy";

/// Why a sidecar does not convert or does not read: a stable code and the detail.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SidecarRefusal {
    /// `SIDECAR_SHAPE` / `SIDECAR_UNREPRESENTABLE` (the conversion's, `MigrateError::code`),
    /// `SIDECAR_UNREADABLE` (the document is not a `ManageMemory`), `SIDECAR_ROUND_TRIP` (the
    /// rebuilt document is not the stored one).
    pub code: &'static str,
    /// What and where.
    pub detail: String,
}

impl std::fmt::Display for SidecarRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}

fn refusal(code: &'static str, detail: impl Into<String>) -> SidecarRefusal {
    SidecarRefusal {
        code,
        detail: detail.into(),
    }
}

fn converted(error: &migrate::MigrateError) -> SidecarRefusal {
    refusal(error.code(), error.to_string())
}

/// `memory` as the older document (the derive), split: the judgment layer's part and the host's
/// remainder (map §L (2), (3)), field for field as the older document had them.
pub(super) fn split(
    memory: &ManageMemory,
) -> Result<(JudgeMemory, Map<String, Value>), SidecarRefusal> {
    let old = ManageMemory::serialize(memory, serde_json::value::Serializer)
        .map_err(|error| refusal("SIDECAR_UNREADABLE", error.to_string()))?;
    let (judge, rest) = migrate::from_manage_memory(&old).map_err(|error| converted(&error))?;
    match rest {
        Value::Object(rest) => Ok((judge, rest)),
        other => Err(refusal(
            "SIDECAR_SHAPE",
            format!("the host's remainder is not an object: {other}"),
        )),
    }
}

/// `memory` as the stored document (module doc).
fn document(memory: &ManageMemory) -> Result<Value, SidecarRefusal> {
    let (judge, mut doc) = split(memory)?;
    let judge = serde_json::to_value(&judge)
        .map_err(|error| refusal("SIDECAR_UNREADABLE", error.to_string()))?;
    doc.insert(SIDECAR_JUDGE.to_owned(), judge);
    if let Some(legacy) = &memory.legacy {
        doc.insert(SIDECAR_LEGACY.to_owned(), legacy.clone());
    }
    Ok(Value::Object(doc))
}

/// `memory` as the document a write stores (lead 6e 10-15, the containment): the judgment layer's
/// shape, or — when the split refuses it (`SIDECAR_SHAPE`, `SIDECAR_UNREPRESENTABLE`: a state its
/// machines cannot carry) — the older document as it is, which still reads ([`read`]'s
/// pre-shape branch). One lot's display shape never refuses a write, a snapshot or a tick;
/// management escalates it once ([`split_refusal`], `SIDECAR_UNREPRESENTABLE`). The older
/// document keeps no `legacy` (it is one itself).
fn contained_document(memory: &ManageMemory) -> Result<Value, SidecarRefusal> {
    match document(memory) {
        Err(why) if matches!(why.code, "SIDECAR_SHAPE" | "SIDECAR_UNREPRESENTABLE") => {
            ManageMemory::serialize(memory, serde_json::value::Serializer)
                .map_err(|error| refusal("SIDECAR_UNREADABLE", error.to_string()))
        }
        other => other,
    }
}

/// Why `memory` does not split into the judgment layer's shape; `None` when it does (the
/// containment's escalation, [`contained_document`]).
pub(super) fn split_refusal(memory: &ManageMemory) -> Option<SidecarRefusal> {
    split(memory).err()
}

/// A stored document as the memory: the judgment layer's shape rebuilt into the older one, or
/// the older one as it is (kept as `legacy`).
/// An older document without the fields of a retired machine — read and dropped, as
/// `stock_judge::migrate` drops them from the judgment shape (FLOW-1018 §1-7(g): `zone.take_profit`,
/// zone.tp's — a rejection takes no profit).
fn without_retired(mut doc: Value) -> Value {
    if let Some(zone) = doc.get_mut("zone").and_then(Value::as_object_mut) {
        zone.remove("take_profit");
    }
    doc
}

fn read(doc: Value) -> Result<ManageMemory, SidecarRefusal> {
    let Value::Object(mut map) = doc else {
        return Err(refusal("SIDECAR_SHAPE", "the sidecar is not an object"));
    };
    let Some(judge) = map.remove(SIDECAR_JUDGE) else {
        let old = Value::Object(map);
        let mut memory = ManageMemory::deserialize(without_retired(old.clone()))
            .map_err(|error| refusal("SIDECAR_UNREADABLE", error.to_string()))?;
        memory.legacy = Some(old);
        return Ok(memory);
    };
    let legacy = map.remove(SIDECAR_LEGACY);
    let judge: JudgeMemory = serde_json::from_value(judge)
        .map_err(|error| refusal("SIDECAR_SHAPE", format!("judge: {error}")))?;
    if judge.version != JUDGE_MEMORY_VERSION {
        return Err(refusal(
            "SIDECAR_SHAPE",
            format!(
                "judge memory version {} (this build reads {JUDGE_MEMORY_VERSION})",
                judge.version
            ),
        ));
    }
    let old = migrate::to_manage_memory(&judge, &Value::Object(map))
        .map_err(|error| converted(&error))?;
    let mut memory = ManageMemory::deserialize(old)
        .map_err(|error| refusal("SIDECAR_UNREADABLE", error.to_string()))?;
    memory.legacy = legacy;
    Ok(memory)
}

impl Serialize for ManageMemory {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        contained_document(self)
            .map_err(serde::ser::Error::custom)?
            .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ManageMemory {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        read(Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

/// What the install's conversion does with one stored sidecar ([`convert_sidecar`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SidecarConversion {
    /// `CONVERTED` (the document to store is [`SidecarConversion::document`]) or
    /// `ALREADY_CONVERTED` (stored in the judgment layer's shape already: nothing to write).
    pub outcome: &'static str,
    /// The document to store in place of the old one: the judgment layer's shape with the old
    /// document as its `legacy`; `None` when already converted.
    #[serde(skip)]
    pub document: Option<Value>,
    /// The machines the judgment part holds, by id.
    pub machines: Vec<String>,
}

/// `CONVERTED`.
pub const SIDECAR_CONVERTED: &str = "CONVERTED";
/// `ALREADY_CONVERTED`.
pub const SIDECAR_ALREADY_CONVERTED: &str = "ALREADY_CONVERTED";

/// The install's one conversion of a stored sidecar (design §12-1 C, `stockctl lots
/// migrate-memory`), checked both ways before anything is written:
///
/// * the older document splits ([`migrate::from_manage_memory`]) and rebuilds
///   ([`migrate::to_manage_memory`]) to exactly the stored value — the rehearsal's round trip;
/// * the new document reads back to the same memory as the old one does, `legacy` and all.
///
/// A document already in the judgment layer's shape is `ALREADY_CONVERTED` when it reads and
/// writes back to exactly what is stored (the conversion is idempotent); otherwise refused.
///
/// # Errors
///
/// [`SidecarRefusal`]: the conversion's own refusals, an unreadable document, a round trip that
/// does not come back equal.
pub fn convert_sidecar(stored: &Value) -> Result<SidecarConversion, SidecarRefusal> {
    let machines_of = |judge: &JudgeMemory| judge.machines.keys().cloned().collect::<Vec<_>>();
    if stored.get(SIDECAR_JUDGE).is_some() {
        let memory = read(stored.clone())?;
        let written = document(&memory)?;
        if &written != stored {
            return Err(refusal(
                "SIDECAR_ROUND_TRIP",
                format!(
                    "a converted sidecar does not write back as stored: {}",
                    differing_keys(stored, &written)
                ),
            ));
        }
        let (judge, _) = split(&memory)?;
        return Ok(SidecarConversion {
            outcome: SIDECAR_ALREADY_CONVERTED,
            document: None,
            machines: machines_of(&judge),
        });
    }
    let (judge, rest) = migrate::from_manage_memory(stored).map_err(|error| converted(&error))?;
    let rebuilt = migrate::to_manage_memory(&judge, &rest).map_err(|error| converted(&error))?;
    if &rebuilt != stored {
        return Err(refusal(
            "SIDECAR_ROUND_TRIP",
            format!(
                "the split sidecar does not rebuild to the stored one: {}",
                differing_keys(stored, &rebuilt)
            ),
        ));
    }
    let memory = read(stored.clone())?;
    let doc = document(&memory)?;
    if read(doc.clone())? != memory {
        return Err(refusal(
            "SIDECAR_ROUND_TRIP",
            "the converted sidecar does not read back to the same memory",
        ));
    }
    Ok(SidecarConversion {
        outcome: SIDECAR_CONVERTED,
        document: Some(doc),
        machines: machines_of(&judge),
    })
}

/// The top-level keys whose values differ between two documents, sorted.
fn differing_keys(left: &Value, right: &Value) -> String {
    let (Some(left), Some(right)) = (left.as_object(), right.as_object()) else {
        return "not objects".to_owned();
    };
    let keys: BTreeSet<&String> = left.keys().chain(right.keys()).collect();
    keys.into_iter()
        .filter(|key| left.get(*key) != right.get(*key))
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}
