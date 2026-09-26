//! Re-derive inventory and license facts from the bound native bytes. A valid
//! content address authenticates bytes, never the claims made about those bytes.

use super::scanner::text;
use super::{
    Component, Inventory, LocalProvenance, ReleaseError, UniqueJson, invalid, json,
    normalized_name, object, package_hash_valid,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(PartialEq, Eq)]
struct Locked {
    name: String,
    version: String,
    source: String,
    hashes: Vec<String>,
}

fn native_toml(bytes: &[u8]) -> Result<Value, ReleaseError> {
    let source = std::str::from_utf8(bytes).map_err(|_| invalid("invalid TOML UTF-8"))?;
    let UniqueJson(value) = toml::from_str(source).map_err(|_| invalid("invalid TOML evidence"))?;
    Ok(value)
}

fn required_text(value: &Value) -> Result<&str, ReleaseError> {
    text(value).ok_or_else(|| invalid("invalid package text"))
}

fn source_json(value: &Value) -> Result<String, ReleaseError> {
    if !value.is_object() {
        return Err(invalid("invalid lock source"));
    }
    Ok(serde_json::to_string(value).map_err(|_| invalid("invalid lock source"))? + "\n")
}

fn pinned_version(value: &str) -> bool {
    value.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".!+_-".contains(&b))
}

fn package_name(value: &str, ecosystem: &str) -> bool {
    let part = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    };
    if ecosystem == "pnpm"
        && let Some(scoped) = value.strip_prefix('@')
    {
        return scoped
            .split_once('/')
            .is_some_and(|(scope, name)| part(scope) && part(name));
    }
    part(value)
}

fn locked_fields(package: &Value, ecosystem: &str) -> Result<Locked, ReleaseError> {
    let mut name = required_text(&package["name"])?.to_owned();
    let version = required_text(&package["version"])?.to_owned();
    if !package_name(&name, ecosystem) || !pinned_version(&version) {
        return Err(invalid("invalid locked identity"));
    }
    let mut hashes = Vec::new();
    let source = match ecosystem {
        "cargo" => {
            if let Some(checksum) = package.get("checksum")
                && checksum != ""
            {
                hashes.push(format!(
                    "sha256:{}",
                    required_text(checksum)?.to_lowercase()
                ));
            }
            match package.get("source") {
                Some(source) => required_text(source)?.to_owned(),
                None => "workspace".to_owned(),
            }
        }
        "python" => {
            name = normalized_name(&name);
            if let Some(sdist) = package.get("sdist") {
                sdist.as_object().ok_or_else(|| invalid("invalid sdist"))?;
                if let Some(hash) = sdist.get("hash") {
                    hashes.push(required_text(hash)?.to_owned());
                }
            }
            if let Some(wheels) = package.get("wheels") {
                for wheel in wheels.as_array().ok_or_else(|| invalid("invalid wheels"))? {
                    wheel.as_object().ok_or_else(|| invalid("invalid wheel"))?;
                    if let Some(hash) = wheel.get("hash") {
                        hashes.push(required_text(hash)?.to_owned());
                    }
                }
            }
            hashes.sort();
            hashes.dedup();
            source_json(&package["source"])?
        }
        "pnpm" => {
            if let Some(integrity) = package["resolution"].get("integrity") {
                hashes.extend(
                    integrity
                        .as_str()
                        .ok_or_else(|| invalid("invalid integrity"))?
                        .split_whitespace()
                        .map(str::to_owned),
                );
            }
            source_json(&package["resolution"])?
        }
        _ => return Err(invalid("unknown lock ecosystem")),
    };
    hashes.sort();
    Ok(Locked {
        name,
        version,
        source,
        hashes,
    })
}

fn locked_packages(bytes: &[u8], ecosystem: &str) -> Result<Vec<Locked>, ReleaseError> {
    let packages = if ecosystem == "pnpm" {
        let mut merged = BTreeMap::new();
        for document in serde_yaml::Deserializer::from_slice(bytes) {
            let UniqueJson(lock) =
                UniqueJson::deserialize(document).map_err(|_| invalid("invalid pnpm YAML"))?;
            if lock["lockfileVersion"] != "9.0" && lock["lockfileVersion"].as_f64() != Some(9.0) {
                return Err(invalid("unsupported pnpm lock format"));
            }
            for (key, package) in lock["packages"]
                .as_object()
                .ok_or_else(|| invalid("missing pnpm packages"))?
            {
                let (name, version) = key
                    .rsplit_once('@')
                    .ok_or_else(|| invalid("invalid pnpm identity"))?;
                let mut package = package
                    .as_object()
                    .ok_or_else(|| invalid("invalid pnpm package"))?
                    .clone();
                package.insert("name".into(), name.into());
                package.insert("version".into(), version.into());
                let locked = locked_fields(&Value::Object(package), ecosystem)?;
                if merged.get(key).is_some_and(|previous| previous != &locked) {
                    return Err(invalid("conflicting pnpm lock identity"));
                }
                merged.insert(key.clone(), locked);
            }
        }
        merged.into_values().collect::<Vec<_>>()
    } else {
        native_toml(bytes)?["package"]
            .as_array()
            .ok_or_else(|| invalid("missing lock packages"))?
            .iter()
            .map(|package| locked_fields(package, ecosystem))
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut identities = BTreeSet::new();
    if packages.is_empty()
        || packages
            .iter()
            .any(|p| !identities.insert((&p.name, &p.version, &p.source)))
    {
        return Err(invalid("empty or duplicate lock inventory"));
    }
    Ok(packages)
}

// Core Metadata uses RFC-style headers. Retain folded values exactly, stop at
// the body, compare header names case-insensitively, and reject ambiguous facts.
fn python_metadata(bytes: &[u8]) -> Result<Value, ReleaseError> {
    let raw = std::str::from_utf8(bytes).map_err(|_| invalid("invalid metadata UTF-8"))?;
    let mut headers = BTreeMap::<String, String>::new();
    let mut previous = None;
    let mut ending = "";
    for line in raw.split_inclusive('\n') {
        let content = line.trim_end_matches(['\r', '\n']);
        if content.is_empty() {
            break;
        }
        if content.starts_with([' ', '\t']) {
            let key = previous
                .as_ref()
                .ok_or_else(|| invalid("orphan metadata continuation"))?;
            let value = headers
                .get_mut(key)
                .ok_or_else(|| invalid("missing metadata header"))?;
            value.push_str(ending);
            value.push_str(content);
        } else {
            let (key, value) = content
                .split_once(':')
                .ok_or_else(|| invalid("invalid metadata header"))?;
            let key = key.to_ascii_lowercase();
            // Other repeatable fields (Classifier, Requires-Dist, License-File)
            // do not contribute to these identity/license facts.
            if headers.contains_key(&key)
                && matches!(
                    key.as_str(),
                    "name" | "version" | "license" | "license-expression"
                )
            {
                return Err(invalid("ambiguous metadata header"));
            }
            headers.insert(
                key.clone(),
                value.trim_start_matches([' ', '\t']).to_owned(),
            );
            previous = Some(key);
        }
        ending = if line.ends_with("\r\n") { "\r\n" } else { "\n" };
    }
    let expression = headers
        .get("license-expression")
        .filter(|s| !s.is_empty())
        .or_else(|| headers.get("license"));
    Ok(
        serde_json::json!({"name": headers.get("name"), "version": headers.get("version"),
                          "license": expression}),
    )
}

fn metadata_matches(package: &Value, component: &Component) -> bool {
    package["name"]
        .as_str()
        .is_some_and(|name| normalized_name(name) == normalized_name(&component.name))
        && package["version"] == component.version
}

fn license_verified<'a>(
    component: &Component,
    ecosystem: &str,
    resolve: &impl Fn(&str) -> Option<&'a [u8]>,
) -> Result<bool, ReleaseError> {
    let Some(license) = &component.license else {
        return Ok(false);
    };
    // A declared expression does not waive validation of an attached object.
    if let Some(sha) = &license.text {
        object(sha, resolve)?;
    }
    if component.provenance.as_ref() != Some(&license.evidence) {
        return Ok(false);
    }
    let bytes = object(&license.evidence, resolve)?;
    let package = match ecosystem {
        "cargo" => native_toml(bytes)?["package"].clone(),
        "python" => python_metadata(bytes)?,
        "pnpm" => {
            let UniqueJson(value) =
                serde_json::from_slice(bytes).map_err(|_| invalid("invalid package JSON"))?;
            value
        }
        _ => return Ok(false),
    };
    if !metadata_matches(&package, component) {
        return Ok(false);
    }
    let expression = if ecosystem == "cargo" && package["license"].is_object() {
        &package["license"]["text"]
    } else {
        &package["license"]
    };
    if let Some(expression) = expression.as_str().map(str::trim)
        && !matches!(
            expression.to_lowercase().as_str(),
            "" | "unknown" | "noassertion" | "none" | "n/a" | "unlicensed" | "not_verified"
        )
    {
        return Ok(expression == license.expression);
    }
    if ecosystem == "cargo"
        && package["license-file"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        && let Some(sha) = &license.text
    {
        let bytes = object(sha, resolve)?;
        return Ok(bytes.iter().any(|b| !b.is_ascii_whitespace())
            && license.expression == format!("LicenseRef-{sha}"));
    }
    Ok(false)
}

fn local_verified<'a>(
    component: &Component,
    ecosystem: &str,
    resolve: &impl Fn(&str) -> Option<&'a [u8]>,
) -> Result<bool, ReleaseError> {
    let Some(sha) = &component.provenance else {
        return Ok(false);
    };
    let local: LocalProvenance = json(object(sha, resolve)?)?;
    let Some(manifest) = local.files.get(&local.manifest) else {
        return Ok(false);
    };
    let mut complete = !component.audit_required;
    for (path, sha) in &local.files {
        complete &= !path.is_empty()
            && !path.starts_with('/')
            && !path.contains(['\\', ':'])
            && !path.split('/').any(|part| part == "..");
        object(sha, resolve)?;
    }
    let key = match ecosystem {
        "cargo" => "package",
        "python" => "project",
        _ => return Ok(false),
    };
    complete &= metadata_matches(&native_toml(object(manifest, resolve)?)?[key], component);
    // Cargo's first-party hash is the provenance object's; Python's is the
    // captured manifest's (`scripts/supply_chain_evidence.py` records
    // `sha256(pyproject.toml)`). Either way it is re-derived here, never
    // taken on the component's word (GPT-AUTO-CHECK 0044).
    complete &= (ecosystem == "cargo"
        && component.source == format!("workspace:{}", local.manifest)
        && component.hashes == [format!("sha256:{sha}")])
        || (ecosystem == "python"
            && matches!(
                component.source.as_str(),
                "{\"editable\":\".\"}\n" | "{\"virtual\":\".\"}\n"
            )
            && component.hashes == [format!("sha256:{manifest}")]);
    Ok(complete)
}

pub(super) fn inventory_verified<'a>(
    inventory: &Inventory,
    ecosystem: &str,
    resolve: &impl Fn(&str) -> Option<&'a [u8]>,
) -> Result<bool, ReleaseError> {
    let locked = locked_packages(object(&inventory.lock, resolve)?, ecosystem)?;
    let mut complete = inventory.components.len() == locked.len();
    let mut identities = BTreeSet::new();
    for component in &inventory.components {
        let source = if component.origin == "first-party" && ecosystem == "cargo" {
            "workspace"
        } else {
            &component.source
        };
        let matching = locked.iter().find(|p| {
            p.name == component.name && p.version == component.version && p.source == source
        });
        complete &= matching.is_some()
            && identities.insert((&component.name, &component.version, &component.source))
            && pinned_version(&component.version)
            && !component.hashes.is_empty()
            && component.hashes.iter().all(|h| package_hash_valid(h));
        if component.origin == "first-party" {
            complete &= local_verified(component, ecosystem, resolve)?;
            continue;
        }
        complete &= component.origin == "third-party"
            && component.audit_required
            && matching.is_some_and(|p| p.hashes == component.hashes);
        complete &= match ecosystem {
            "cargo" => {
                component.source.starts_with("registry+") || component.source.starts_with("git+")
            }
            "python" | "pnpm" => {
                let UniqueJson(source) = serde_json::from_str(&component.source)
                    .map_err(|_| invalid("invalid package source"))?;
                source[if ecosystem == "python" {
                    "registry"
                } else {
                    "integrity"
                }]
                .as_str()
                .is_some_and(|s| !s.is_empty())
            }
            _ => false,
        };
        if let Some(sha) = &component.provenance {
            object(sha, resolve)?;
        } else {
            complete = false;
        }
        complete &= license_verified(component, ecosystem, resolve)?;
    }
    Ok(complete)
}

#[cfg(test)]
mod tests {
    use super::{Component, local_verified};
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;

    fn put(store: &mut BTreeMap<String, Vec<u8>>, bytes: &[u8]) -> String {
        let sha = hex::encode(Sha256::digest(bytes));
        store.insert(sha.clone(), bytes.to_vec());
        sha
    }

    /// GPT-AUTO-CHECK 0044: an editable/virtual first-party Python root is
    /// verified only when its hash is the SHA-256 of the captured
    /// `pyproject.toml`; any other well-formed hash is a forgery.
    #[test]
    fn first_party_python_hash_must_be_the_captured_pyproject_digest() {
        let mut store = BTreeMap::new();
        let pyproject = put(&mut store, b"[project]\nname=\"app\"\nversion=\"1.0.0\"\n");
        let local = format!(
            "{{\"files\":{{\"pyproject.toml\":\"{pyproject}\"}},\"manifest\":\"pyproject.toml\"}}\n"
        );
        let provenance = put(&mut store, local.as_bytes());
        for source in ["{\"editable\":\".\"}\n", "{\"virtual\":\".\"}\n"] {
            for (hash, expected) in [
                (pyproject.clone(), true),
                ("d".repeat(64), false),
                (provenance.clone(), false),
            ] {
                let component: Component = serde_json::from_value(serde_json::json!({
                    "name": "app", "version": "1.0.0", "source": source,
                    "hashes": [format!("sha256:{hash}")], "license": null,
                    "audit_required": false, "origin": "first-party",
                    "provenance": provenance,
                }))
                .expect("component");
                let verified = local_verified(&component, "python", &|sha: &str| {
                    store.get(sha).map(Vec::as_slice)
                })
                .expect("well-formed evidence");
                assert_eq!(verified, expected, "{source} sha256:{hash}");
            }
        }
    }
}
