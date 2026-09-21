//! IN-0048 local evidence verification. All bytes are supplied by the host; no I/O.
//! The bundle stores only a content address and summary. Parsing a claimed
//! summary never authorizes promotion: the object graph must be verified first.

use std::collections::{BTreeMap, BTreeSet};

use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::ReleaseError;
use crate::release::ReleaseBundle;

const SCHEMA: &str = "stockbot.supply-chain.v1";
const ECOSYSTEMS: [&str; 3] = ["cargo", "python", "pnpm"];
const LOCKS: [&str; 3] = [
    "rust/Cargo.lock",
    "uv.lock",
    "stockbot/surface/dashboard/v2/pnpm-lock.yaml",
];

/// Required evidence is complete, unavailable, or blocks promotion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SupplyChainStatus {
    /// Complete inventory, licenses, provenance and successful clean scans.
    Verified,
    /// At least one required evidence item is missing or unavailable.
    NotVerified,
    /// At least one scanner reports a vulnerability (including critical).
    Blocked,
}

impl SupplyChainStatus {
    /// Stable identity encoding.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Verified => "VERIFIED",
            Self::NotVerified => "NOT_VERIFIED",
            Self::Blocked => "BLOCKED",
        }
    }
}

/// Recomputed from the referenced bytes, never accepted as a caller's verdict.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SupplyChainSummary {
    /// Aggregate evidence state.
    pub status: SupplyChainStatus,
    /// Number of locked components, including transitive packages.
    pub component_count: u64,
    /// Findings across all scanners; all severities conservatively block.
    pub vulnerability_count: u64,
}

/// Immutable local address: `supply-chain/sha256/<sha256>` and its claimed summary.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SupplyChainBinding {
    /// SHA-256 of the canonical versioned artifact, independent of its location.
    pub sha256: String,
    /// Untrusted until `ReleaseBundle::verify_supply_chain` recomputes it.
    pub summary: SupplyChainSummary,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    schema: String,
    inventories: BTreeMap<String, Option<String>>,
    scans: BTreeMap<String, String>,
    provenance: String,
    issues: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    lock: String,
    components: Vec<Component>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Component {
    name: String,
    version: String,
    source: String,
    hashes: Vec<String>,
    license: Option<License>,
    audit_required: bool,
    origin: String,
    provenance: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalProvenance {
    manifest: String,
    files: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct License {
    expression: String,
    evidence: String,
    text: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Provenance {
    source: Source,
    materials: BTreeMap<String, String>,
    producer: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    git_commit: Option<String>,
    git_tree: Option<String>,
    dirty: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scan {
    tool: Option<String>,
    command: String,
    exit_code: Option<i64>,
    input: Option<String>,
    stdout: String,
    stderr: String,
}

fn invalid(reason: &str) -> ReleaseError {
    ReleaseError::invalid("release_bundle.supply_chain", reason)
}

pub(crate) fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn check_digest(sha: &str, bytes: &[u8]) -> Result<(), ReleaseError> {
    if !valid_digest(sha) || hex::encode(Sha256::digest(bytes)) != sha {
        return Err(invalid("artifact/object hash mismatch"));
    }
    Ok(())
}

fn object<'a>(
    sha: &str,
    resolve: &impl Fn(&str) -> Option<&'a [u8]>,
) -> Result<&'a [u8], ReleaseError> {
    if !valid_digest(sha) {
        return Err(invalid("invalid object reference"));
    }
    let bytes = resolve(sha).ok_or_else(|| invalid("required evidence object missing"))?;
    check_digest(sha, bytes)?;
    Ok(bytes)
}

// Reject duplicate decoded keys at every depth before constructing a Value.
// Raw scanner JSON uses this parser too, but retains its native byte format.
struct UniqueJson(Value);

impl<'de> Deserialize<'de> for UniqueJson {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct JsonVisitor;

        impl<'de> Visitor<'de> for JsonVisitor {
            type Value = UniqueJson;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("JSON with unique object keys")
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(UniqueJson(Value::Null))
            }

            fn visit_bool<E: de::Error>(self, value: bool) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }

            fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
                serde_json::Number::from_f64(value)
                    .map(|number| UniqueJson(Value::Number(number)))
                    .ok_or_else(|| E::custom("nonfinite JSON number"))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(UniqueJson(value)) = seq.next_element()? {
                    values.push(value);
                }
                Ok(UniqueJson(Value::Array(values)))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                // Sort independently of serde_json's preserve_order feature.
                let mut values = BTreeMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    if values.contains_key(&key) {
                        return Err(de::Error::custom("duplicate JSON object key"));
                    }
                    let UniqueJson(value) = map.next_value()?;
                    values.insert(key, value);
                }
                Ok(UniqueJson(Value::Object(values.into_iter().collect())))
            }
        }

        deserializer.deserialize_any(JsonVisitor)
    }
}

fn json<T: de::DeserializeOwned>(bytes: &[u8]) -> Result<T, ReleaseError> {
    let UniqueJson(value) =
        serde_json::from_slice(bytes).map_err(|_| invalid("invalid evidence JSON"))?;
    // stockbot.supply-chain.v1: sorted keys, compact UTF-8, exactly one LF.
    // Never trim the supplied bytes: missing/extra LF and whitespace must fail.
    let mut canonical =
        serde_json::to_vec(&value).map_err(|_| invalid("invalid canonical JSON"))?;
    canonical.push(b'\n');
    if canonical != bytes {
        return Err(invalid("noncanonical evidence JSON"));
    }
    serde_json::from_value(value).map_err(|_| invalid("invalid evidence schema"))
}

fn normalized_name(name: &str) -> String {
    name.to_ascii_lowercase()
        .split(['-', '_', '.'])
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn package_hash_valid(value: &str) -> bool {
    if let Some(sha) = value.strip_prefix("sha256:") {
        return valid_digest(sha);
    }
    let Some((algorithm, encoded)) = value.split_once('-') else {
        return false;
    };
    let (length, padding) = match algorithm {
        "sha256" => (44, 1),
        "sha384" => (64, 0),
        "sha512" => (88, 2),
        _ => return false,
    };
    encoded.len() == length
        && encoded
            .bytes()
            .take(length - padding)
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
        && encoded.bytes().skip(length - padding).all(|b| b == b'=')
}

fn license_expression_present(value: &str) -> bool {
    !matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "" | "unknown" | "noassertion" | "none" | "n/a"
    )
}

fn scan_count(ecosystem: &str, bytes: &[u8]) -> Option<u64> {
    let UniqueJson(value) = serde_json::from_slice(bytes).ok()?;
    let report = value.as_object()?;
    if report.contains_key("error") {
        return None;
    }
    match ecosystem {
        "cargo" => {
            let vulns = &value["vulnerabilities"];
            let count = vulns["count"].as_u64()?;
            let entries = vulns["list"].as_array()?;
            if count != entries.len() as u64 || vulns["found"].as_bool()? != (count > 0) {
                return None;
            }
            for entry in entries {
                if entry["advisory"]["id"].as_str()?.is_empty()
                    || entry["package"]["name"].as_str()?.is_empty()
                {
                    return None;
                }
            }
            Some(count)
        }
        "python" => {
            let dependencies = value["dependencies"].as_array()?;
            if dependencies.is_empty() {
                return None;
            }
            let mut count = 0u64;
            for package in dependencies {
                if package.get("skip_reason").is_some()
                    || package["name"].as_str()?.is_empty()
                    || package["version"].as_str()?.is_empty()
                {
                    return None;
                }
                for vuln in package["vulns"].as_array()? {
                    if vuln["id"].as_str()?.is_empty() {
                        return None;
                    }
                    count = count.checked_add(1)?;
                }
            }
            Some(count)
        }
        "pnpm" => ["info", "low", "moderate", "high", "critical"]
            .iter()
            .try_fold(0u64, |sum, key| {
                sum.checked_add(value["metadata"]["vulnerabilities"][key].as_u64()?)
            }),
        _ => None,
    }
}

pub(crate) fn verify<'a>(
    bundle: &ReleaseBundle,
    binding: &SupplyChainBinding,
    bytes: &[u8],
    resolve: impl Fn(&str) -> Option<&'a [u8]>,
) -> Result<(), ReleaseError> {
    check_digest(&binding.sha256, bytes)?;
    let artifact: Artifact = json(bytes)?;
    let expected_keys: BTreeSet<_> = ECOSYSTEMS.into_iter().collect();
    if artifact.schema != SCHEMA
        || artifact
            .inventories
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
            != expected_keys
        || artifact
            .scans
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
            != expected_keys
    {
        return Err(invalid("missing/unknown schema or ecosystem"));
    }
    let provenance: Provenance = json(object(&artifact.provenance, &resolve)?)?;
    object(&provenance.producer, &resolve)?;
    for sha in provenance.materials.values() {
        object(sha, &resolve)?;
    }
    let mut complete = artifact.issues.is_empty();
    complete &= provenance.source.git_commit.as_deref() == Some(bundle.source().git_commit())
        && provenance.source.git_tree.as_deref() == Some(bundle.source().git_tree())
        && provenance.source.dirty == Some(bundle.is_dirty());
    let expected_locks = [
        bundle.rust().cargo_lock_sha256(),
        bundle.python().uv_lock_sha256(),
        bundle.ui().pnpm_lock_sha256(),
    ];
    let mut components = 0u64;
    let mut findings = 0u64;
    for (index, ecosystem) in ECOSYSTEMS.iter().enumerate() {
        let inventory = artifact
            .inventories
            .get(*ecosystem)
            .and_then(Option::as_deref)
            .map(|sha| json::<Inventory>(object(sha, &resolve)?))
            .transpose()?;
        if let Some(inv) = &inventory {
            object(&inv.lock, &resolve)?;
            complete &= inv.lock == expected_locks[index]
                && provenance.materials.get(LOCKS[index]) == Some(&inv.lock)
                && !inv.components.is_empty();
            let mut identities = BTreeSet::new();
            for component in &inv.components {
                complete &= !component.name.trim().is_empty()
                    && !component.version.trim().is_empty()
                    && !component.source.trim().is_empty()
                    && !component.hashes.is_empty()
                    && component.hashes.iter().all(|hash| package_hash_valid(hash))
                    && identities.insert((&component.name, &component.version, &component.source));
                complete &= component
                    .version
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_digit)
                    && component
                        .version
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".!+_-".contains(&b));
                if component.origin == "first-party" {
                    if let Some(sha) = &component.provenance {
                        let local: LocalProvenance = json(object(sha, &resolve)?)?;
                        complete &=
                            local.files.contains_key(&local.manifest) && !component.audit_required;
                        for (path, sha) in &local.files {
                            complete &= !path.starts_with(['/', '\\'])
                                && !path.contains(':')
                                && !path.split(['/', '\\']).any(|part| part == "..");
                            object(sha, &resolve)?;
                        }
                        complete &= (*ecosystem == "cargo"
                            && component.source == format!("workspace:{}", local.manifest)
                            && component.hashes == [format!("sha256:{sha}")])
                            || (*ecosystem == "python"
                                && matches!(
                                    component.source.as_str(),
                                    "{\"editable\":\".\"}\n" | "{\"virtual\":\".\"}\n"
                                ));
                    } else {
                        complete = false;
                    }
                    continue;
                }
                complete &= component.origin == "third-party" && component.audit_required;
                if let Some(sha) = &component.provenance {
                    object(sha, &resolve)?;
                } else {
                    complete = false;
                }
                complete &= match *ecosystem {
                    "cargo" => {
                        component.source.starts_with("registry+")
                            || component.source.starts_with("git+")
                    }
                    "python" | "pnpm" => {
                        let value: Value = serde_json::from_str(&component.source)
                            .map_err(|_| invalid("invalid package source"))?;
                        value[if *ecosystem == "python" {
                            "registry"
                        } else {
                            "integrity"
                        }]
                        .as_str()
                        .is_some_and(|s| !s.is_empty())
                    }
                    _ => false,
                };
                if let Some(license) = &component.license {
                    object(&license.evidence, &resolve)?;
                    if let Some(text) = &license.text {
                        object(text, &resolve)?;
                    }
                    complete &= license_expression_present(&license.expression);
                } else {
                    complete = false;
                }
            }
            components += inv.components.len() as u64;
        } else {
            complete = false;
        }
        let scan_sha = artifact
            .scans
            .get(*ecosystem)
            .ok_or_else(|| invalid("missing scanner"))?;
        let scan: Scan = json(object(scan_sha, &resolve)?)?;
        let stdout = object(&scan.stdout, &resolve)?;
        object(&scan.stderr, &resolve)?;
        if let Some(tool) = &scan.tool {
            object(tool, &resolve)?;
        }
        complete &= scan.tool.is_some()
            && !scan.command.trim().is_empty()
            && inventory
                .as_ref()
                .is_some_and(|inv| scan.input.as_ref() == Some(&inv.lock));
        if let Some(count) = scan_count(ecosystem, stdout) {
            findings = findings
                .checked_add(count)
                .ok_or_else(|| invalid("finding count overflow"))?;
            complete &= scan.exit_code == Some(0);
            if *ecosystem == "python"
                && let Some(inv) = &inventory
            {
                let report: Value =
                    serde_json::from_slice(stdout).map_err(|_| invalid("invalid scan"))?;
                let entries = report["dependencies"]
                    .as_array()
                    .ok_or_else(|| invalid("missing coverage"))?;
                let scanned: BTreeSet<_> = entries
                    .iter()
                    .filter_map(|p| {
                        Some((normalized_name(p["name"].as_str()?), p["version"].as_str()?))
                    })
                    .collect();
                let expected: BTreeSet<_> = inv
                    .components
                    .iter()
                    .filter(|p| p.audit_required)
                    .map(|p| (normalized_name(&p.name), p.version.as_str()))
                    .collect();
                complete &= scanned == expected;
            }
        } else {
            complete = false;
        }
    }
    let status = if findings > 0 {
        SupplyChainStatus::Blocked
    } else if complete {
        SupplyChainStatus::Verified
    } else {
        SupplyChainStatus::NotVerified
    };
    if binding.summary
        != (SupplyChainSummary {
            status,
            component_count: components,
            vulnerability_count: findings,
        })
    {
        return Err(invalid("summary differs from verified evidence"));
    }
    Ok(())
}
