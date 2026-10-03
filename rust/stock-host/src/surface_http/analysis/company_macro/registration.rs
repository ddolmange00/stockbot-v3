//! Retained local publisher observations, not upstream or archive availability.
//! The UI receives backend counts only. No source joins, new scores or selection rights.
use super::{digest, hash, nonblank};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const EVIDENCE: &str = "LOCAL_PUBLISHER_OBSERVATIONS_NOT_UPSTREAM_OR_ARCHIVE_AVAILABILITY";
const PREPARED: &str = "PREPARED_BEFORE_PUBLICATION";
const PUBLISHED: &str = "PUBLICATION_OBSERVED_AFTER_ATOMIC_WRITE";
const EXISTING: &str = "EXISTING_BEFORE_REPLACEMENT";

fn header(value: &Value, kind: &str, id: &str, cutoff_ns: i64) -> bool {
    value.as_object().is_some_and(|o| o.len() == 8)
        && value["item_id"] == id
        && value["kind"] == kind
        && value["event_id"]
            .as_str()
            .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        && matches!(
            value["phase"].as_str(),
            Some(PREPARED | PUBLISHED | EXISTING)
        )
        && digest(&value["document_sha256"])
        && nonblank(&value["declared_registered_at"])
        && value["writer"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty() && !s.contains(['/', '\\']))
        && value["observed_at_ns"]
            .as_i64()
            .is_some_and(|t| 0 <= t && t <= cutoff_ns)
}

fn state(latest: &[Value], raw_hash: &Value) -> (&'static str, Option<&'static str>) {
    if latest.is_empty() {
        return (
            "UNCONFIRMED_LOCAL_PUBLICATION",
            Some("NO_VISIBLE_OBSERVATION_NOT_A_PAST_ABSENCE_RECEIPT"),
        );
    }
    let attempts: BTreeSet<_> = latest
        .iter()
        .map(|r| r["event_id"].as_str().unwrap())
        .collect();
    if attempts.len() != 1 {
        return (
            "UNCONFIRMED_LOCAL_PUBLICATION",
            Some("AMBIGUOUS_LATEST_OBSERVATION_CLOCK"),
        );
    }
    let Some(published) = latest.iter().find(|r| r["phase"] == PUBLISHED) else {
        return (
            "UNCONFIRMED_LOCAL_PUBLICATION",
            Some("LATEST_ATTEMPT_NOT_CONFIRMED_PUBLISHED"),
        );
    };
    if published["document_sha256"] != *raw_hash {
        return (
            "UNCONFIRMED_LOCAL_PUBLICATION",
            Some("CURRENT_BYTES_DIFFER_FROM_LATEST_PUBLICATION"),
        );
    }
    ("MATCHED_LOCAL_PUBLICATION", None)
}

pub(super) fn valid(advice: &Value, manifest: &[Value], captured_us: i64) -> bool {
    let receipt = &advice["knowledge_input_receipt"];
    let doc = &receipt["input_document"];
    let capture = &doc["registration_capture"];
    let Some(cutoff) = captured_us.checked_mul(1000) else {
        return false;
    };
    let (Some(rows), Some(originals)) = (
        capture["items"].as_array(),
        doc["corpus_source_documents"].as_array(),
    ) else {
        return false;
    };
    if capture.as_object().is_none_or(|o| o.len() != 4)
        || capture["schema"] != "knowledge_registration_capture.v1"
        || capture["temporal_evidence"] != EVIDENCE
        || capture["as_of_utc"] != receipt["captured_at_utc"]
        || rows.len() != manifest.len()
        || receipt["registration_input_sha256"] != hash(capture)
        || advice["research_basis_receipt"]["knowledge_registration_sha256"]
            != receipt["registration_input_sha256"]
    {
        return false;
    }
    let raw: BTreeMap<_, _> = originals
        .iter()
        .filter_map(|r| Some((r["path"].as_str()?, r["document_text"].as_str()?)))
        .collect();
    for (row, source) in rows.iter().zip(manifest) {
        let (Some(path), Some(latest), Some(parents)) = (
            row["path"].as_str(),
            row["latest_events"].as_array(),
            row["preparations"].as_array(),
        ) else {
            return false;
        };
        let Some((kind, filename)) = path.split_once('/') else {
            return false;
        };
        let Some(id) = filename.strip_suffix(".json") else {
            return false;
        };
        if row.as_object().is_none_or(|o| o.len() != 5) || row["path"] != source["path"] {
            return false;
        }
        for group in [latest, parents] {
            let mut unique = BTreeSet::new();
            for event in group {
                if !header(event, kind, id, cutoff)
                    || !unique.insert((
                        event["event_id"].as_str().unwrap(),
                        event["phase"].as_str().unwrap(),
                    ))
                {
                    return false;
                }
            }
        }
        if latest
            .iter()
            .map(|e| e["observed_at_ns"].as_i64().unwrap())
            .collect::<BTreeSet<_>>()
            .len()
            > 1
        {
            return false;
        }
        let publications: Vec<_> = latest.iter().filter(|r| r["phase"] == PUBLISHED).collect();
        if parents.len() != publications.len() || parents.iter().any(|r| r["phase"] != PREPARED) {
            return false;
        }
        for event in publications {
            let Some(parent) = parents.iter().find(|r| r["event_id"] == event["event_id"]) else {
                return false;
            };
            if ["document_sha256", "writer", "declared_registered_at"]
                .iter()
                .any(|k| parent[k] != event[k])
                || parent["observed_at_ns"].as_i64().unwrap()
                    > event["observed_at_ns"].as_i64().unwrap()
            {
                return false;
            }
            if event["document_sha256"] == source["raw_sha256"] {
                let Some(text) = raw.get(path) else {
                    return false;
                };
                let Ok(original) = serde_json::from_str::<Value>(text) else {
                    return false;
                };
                if original["registered_at"] != event["declared_registered_at"] {
                    return false;
                }
            }
        }
        let (status, reason) = state(latest, &source["raw_sha256"]);
        if row["status"] != status || row["reason"] != json!(reason) {
            return false;
        }
    }
    true
}

pub(super) fn summary(capture: &Value, selected: &[Value]) -> Value {
    let chosen: BTreeSet<_> = selected
        .iter()
        .map(|i| {
            format!(
                "{}/{}.json",
                i["kind"].as_str().unwrap(),
                i["item_id"].as_str().unwrap()
            )
        })
        .collect();
    let rows = capture["items"].as_array().unwrap();
    let mut matched = 0;
    let mut selected_matched = 0;
    let mut reasons = BTreeMap::<&str, usize>::new();
    for row in rows {
        if row["status"] == "MATCHED_LOCAL_PUBLICATION" {
            matched += 1;
            if chosen.contains(row["path"].as_str().unwrap()) {
                selected_matched += 1;
            }
        } else {
            *reasons.entry(row["reason"].as_str().unwrap()).or_default() += 1;
        }
    }
    json!({"schema": "ui.company_reference_registration.v1",
        "scope": "LOCAL_REGISTRATION_CORROBORATION_OF_CAPTURED_NOTES_NOT_STOCK_ELIGIBILITY",
        "temporal_evidence": EVIDENCE, "source_capture_as_of_utc": capture["as_of_utc"],
        "corpus_count": rows.len(), "matched_count": matched, "unconfirmed_count": rows.len() - matched,
        "selected_count": selected.len(), "selected_matched_count": selected_matched,
        "selected_unconfirmed_count": selected.len() - selected_matched, "unconfirmed_reasons": reasons})
}
