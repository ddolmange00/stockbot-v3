//! Mirrors supply_chain_evidence.scan_report, including critical precedence.

use super::{SupplyChainStatus, UniqueJson, normalized_name};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn text(value: &Value) -> Option<&str> {
    let value = value.as_str()?.trim();
    (!value.is_empty() && !value.chars().any(|c| c < ' ')).then_some(value)
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}

fn verified_claim(value: &Value) -> Option<()> {
    let fields = value.as_object()?;
    if fields.get("status").is_some_and(|s| s != "VERIFIED")
        || ["error", "errors", "skipped_reason"]
            .iter()
            .any(|key| truthy(&value[key]))
    {
        return None;
    }
    Some(())
}

fn cvss3(vector: &str) -> Option<f64> {
    let mut parts = vector.split('/');
    if !matches!(parts.next()?, "CVSS:3.0" | "CVSS:3.1") {
        return None;
    }
    let mut metrics = BTreeMap::new();
    for part in parts {
        let (key, value) = part.split_once(':')?;
        if metrics.insert(key, value).is_some() {
            return None;
        }
    }
    let changed = match *metrics.get("S")? {
        "U" => false,
        "C" => true,
        _ => return None,
    };
    let weight = |key, values: &[(&str, f64)]| {
        let metric = metrics.get(key)?;
        values
            .iter()
            .find(|(name, _)| name == metric)
            .map(|(_, n)| *n)
    };
    let mut impact = 1.0;
    for key in ["C", "I", "A"] {
        impact *= 1.0 - weight(key, &[("H", 0.56), ("L", 0.22), ("N", 0.0)])?;
    }
    impact = 1.0 - impact;
    impact = if changed {
        7.52 * (impact - 0.029) - 3.25 * (impact - 0.02).powi(15)
    } else {
        6.42 * impact
    };
    let exploit = 8.22
        * weight("AV", &[("N", 0.85), ("A", 0.62), ("L", 0.55), ("P", 0.2)])?
        * weight("AC", &[("L", 0.77), ("H", 0.44)])?
        * weight(
            "PR",
            &[
                ("N", 0.85),
                ("L", if changed { 0.68 } else { 0.62 }),
                ("H", if changed { 0.5 } else { 0.27 }),
            ],
        )?
        * weight("UI", &[("N", 0.85), ("R", 0.62)])?;
    let score = ((impact + exploit) * if changed { 1.08 } else { 1.0 }).min(10.0);
    Some(if impact > 0.0 {
        (((score * 1e10).round_ties_even() / 1e10) * 10.0).ceil() / 10.0
    } else {
        0.0
    })
}

// Index order is the Python SEVERITIES order: critical, high, medium, low,
// info, unknown. The strongest of explicit severity and CVSS wins.
fn severity(finding: &Value) -> Option<usize> {
    let fields = finding.as_object()?;
    let explicit = match finding["severity"]
        .as_str()
        .map(str::to_lowercase)
        .as_deref()
    {
        Some("critical") => 0,
        Some("high") => 1,
        Some("medium" | "moderate") => 2,
        Some("low") => 3,
        Some("info" | "informational") => 4,
        _ => 5,
    };
    let cvss = fields.get("cvss").unwrap_or(&finding["cvss_score"]);
    let score = if let Some(vector) = cvss.as_str() {
        cvss3(vector)
    } else {
        cvss.as_f64()
    };
    let rated = match score.filter(|s| s.is_finite() && (0.0..=10.0).contains(s)) {
        Some(s) if s >= 9.0 => 0,
        Some(s) if s >= 7.0 => 1,
        Some(s) if s >= 4.0 => 2,
        Some(s) if s > 0.0 => 3,
        Some(_) => 4,
        None => 5,
    };
    Some(explicit.min(rated))
}

pub(super) struct Report {
    pub status: SupplyChainStatus,
    pub total: u64,
}

pub(super) fn report(ecosystem: &str, bytes: &[u8], exit_code: Option<i64>) -> Option<Report> {
    let UniqueJson(value) = serde_json::from_slice(bytes).ok()?;
    verified_claim(&value)?;
    let mut counts = [0u64; 6];
    let mut incomplete = false;
    match ecosystem {
        "cargo" => {
            let vulns = &value["vulnerabilities"];
            let count = vulns["count"].as_u64()?;
            let entries = vulns["list"].as_array()?;
            if count != entries.len() as u64 || vulns["found"].as_bool()? != (count > 0) {
                return None;
            }
            for entry in entries {
                text(&entry["advisory"]["id"])?;
                text(&entry["package"]["name"])?;
                let bucket = severity(&entry["advisory"])?;
                counts[bucket] = counts[bucket].checked_add(1)?;
            }
        }
        "python" => {
            let dependencies = value["dependencies"].as_array()?;
            if dependencies.is_empty() {
                return None;
            }
            let mut identities = BTreeSet::new();
            for package in dependencies {
                text(&package["name"])?;
                if truthy(&package["skip_reason"]) || truthy(&package["skipped_reason"]) {
                    incomplete = true;
                    continue;
                }
                verified_claim(package)?;
                text(&package["version"])?;
                if !identities.insert((
                    normalized_name(package["name"].as_str()?),
                    package["version"].as_str()?,
                )) {
                    return None;
                }
                for vuln in package["vulns"].as_array()? {
                    text(&vuln["id"])?;
                    let bucket = severity(vuln)?;
                    counts[bucket] = counts[bucket].checked_add(1)?;
                }
            }
        }
        "pnpm" => {
            let summary = value["metadata"]["vulnerabilities"].as_object()?;
            let buckets = ["critical", "high", "moderate", "low", "info"];
            if summary
                .keys()
                .any(|key| key != "total" && !buckets.contains(&key.as_str()))
            {
                return None;
            }
            for (index, key) in buckets.iter().enumerate() {
                counts[index] = summary.get(*key)?.as_u64()?;
            }
            let total = counts.iter().try_fold(0u64, |sum, n| sum.checked_add(*n))?;
            if let Some(declared) = summary.get("total") {
                incomplete |= declared.as_u64()? != total;
            }
            let mut observed = [0u64; 6];
            for finding in value["advisories"].as_object()?.values() {
                let bucket = severity(finding)?;
                observed[bucket] = observed[bucket].checked_add(1)?;
            }
            for (count, observed) in counts.iter_mut().zip(observed) {
                if observed > *count {
                    incomplete = true;
                    *count = observed;
                }
            }
            incomplete |= observed.iter().all(|n| *n == 0) && counts.iter().any(|n| *n > 0);
        }
        _ => return None,
    }
    let total = counts.iter().try_fold(0u64, |sum, n| sum.checked_add(*n))?;
    let status = if counts[0] > 0 {
        SupplyChainStatus::Blocked
    } else if incomplete
        || counts[5] > 0
        || !matches!(exit_code, Some(0 | 1))
        || (exit_code == Some(1) && total == 0)
    {
        SupplyChainStatus::NotVerified
    } else {
        SupplyChainStatus::Verified
    };
    Some(Report { status, total })
}
