//! Python-produced local evidence consumed by the pure Rust release contract.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_runtime::error::ReleaseError;
use stock_runtime::release::{ReleaseBundle, ReleaseBundleDraft};
use stock_runtime::supply_chain::SupplyChainStatus;

#[path = "support/supply_chain.rs"]
mod supply_chain;
use supply_chain::Fixture;

impl Fixture {
    fn bundle(&self) -> ReleaseBundle {
        let hash = "1".repeat(64);
        let value = json!({
            "release_bundle_id": "same-label",
            "source": self.data["source"],
            "rust": {"toolchain": "1.97.1", "cargo_lock_sha256": self.data["locks"]["cargo"],
                "stock_runtime_sha256": hash, "stock_execd_sha256": hash, "stock_surface_sha256": hash},
            "python": {"version": "3.12", "uv_lock_sha256": self.data["locks"]["python"], "stockcore_wheel_sha256": hash},
            "ui": {"pnpm_lock_sha256": self.data["locks"]["pnpm"], "asset_manifest_sha256": hash},
            "schemas": {"semantic_abi_sha256": hash, "strategy_package_schema_sha256": hash, "proto_sha256": hash},
            "broker_error_taxonomy_identity": format!("broker-error.v1:sha256:{hash}"),
            "supply_chain": self.binding,
            "package_set_hash": hash, "config_schema_hash": hash,
            "built_at_ns": 0, "target": "x86_64-pc-windows-msvc"
        });
        ReleaseBundle::try_from(serde_json::from_value::<ReleaseBundleDraft>(value).unwrap())
            .unwrap()
    }
}

#[test]
fn python_artifact_is_verified_from_bytes_before_promotion() {
    let fixture = Fixture::new();
    let mut bundle = fixture.bundle();
    let identity = bundle.identity();
    assert_eq!(
        bundle.promotable(),
        Err(ReleaseError::SupplyChainNotVerified)
    );
    fixture.verify(&mut bundle).unwrap();
    assert_eq!(bundle.promotable(), Ok(()));
    assert_eq!(
        bundle.identity(),
        identity,
        "verification is not a material manifest change"
    );
    assert_eq!(bundle.supply_chain().unwrap().summary.component_count, 4);
    let wire = serde_json::to_value(&bundle).unwrap();
    assert!(wire["supply_chain"].get("inventories").is_none());
    assert!(serde_json::to_vec(&wire["supply_chain"]).unwrap().len() < 250);
    let mut restored =
        ReleaseBundle::try_from(serde_json::from_value::<ReleaseBundleDraft>(wire).unwrap())
            .unwrap();
    assert_eq!(restored.identity(), identity);
    assert_eq!(
        restored.promotable(),
        Err(ReleaseError::SupplyChainNotVerified)
    );
    fixture.verify(&mut restored).unwrap();
    assert_eq!(restored.promotable(), Ok(()));
}

#[test]
fn missing_binding_and_forged_verified_summary_cannot_promote() {
    let fixture = Fixture::new();
    let mut draft: ReleaseBundleDraft =
        serde_json::from_value(serde_json::to_value(fixture.bundle()).unwrap()).unwrap();
    draft.supply_chain = None;
    let mut bundle = ReleaseBundle::try_from(draft).unwrap();
    assert_eq!(
        bundle.promotable(),
        Err(ReleaseError::SupplyChainNotVerified)
    );
    assert!(fixture.verify(&mut bundle).is_err());
    let mut fixture = Fixture::new();
    fixture.binding.summary.component_count += 1;
    let mut bundle = fixture.bundle();
    assert!(fixture.verify(&mut bundle).is_err());
    assert_eq!(
        bundle.promotable(),
        Err(ReleaseError::SupplyChainNotVerified)
    );
}

#[test]
fn artifact_hash_and_every_referenced_object_are_checked() {
    let fixture = Fixture::new();
    for sha in fixture.objects.keys() {
        let mut corrupt = Fixture::new();
        corrupt.objects.get_mut(sha).unwrap().push(b' ');
        let mut bundle = corrupt.bundle();
        assert!(corrupt.verify(&mut bundle).is_err(), "tampered {sha}");
        assert!(bundle.promotable().is_err());
        if sha != &fixture.binding.sha256 {
            let mut absent = Fixture::new();
            absent.objects.remove(sha);
            let mut bundle = absent.bundle();
            assert!(absent.verify(&mut bundle).is_err(), "missing {sha}");
            assert!(bundle.promotable().is_err());
        }
    }
}

#[test]
fn failed_reverification_revokes_previous_permission() {
    let mut fixture = Fixture::new();
    let mut bundle = fixture.bundle();
    fixture.verify(&mut bundle).unwrap();
    assert_eq!(bundle.promotable(), Ok(()));
    let artifact = fixture.artifact();
    fixture
        .objects
        .remove(artifact["provenance"].as_str().unwrap());
    assert!(fixture.verify(&mut bundle).is_err());
    assert_eq!(
        bundle.promotable(),
        Err(ReleaseError::SupplyChainNotVerified)
    );
}

#[test]
fn missing_inventory_license_scanner_or_scan_is_not_verified() {
    for ecosystem in ["cargo", "python", "pnpm"] {
        for missing in ["inventory", "license", "tool", "report"] {
            let mut fixture = Fixture::new();
            let mut artifact = fixture.artifact();
            if missing == "inventory" {
                let inventory =
                    fixture.document(artifact["inventories"][ecosystem].as_str().unwrap());
                fixture.binding.summary.component_count -=
                    inventory["components"].as_array().unwrap().len() as u64;
                artifact["inventories"][ecosystem] = Value::Null;
            } else if missing == "license" {
                let mut inventory =
                    fixture.document(artifact["inventories"][ecosystem].as_str().unwrap());
                inventory["components"][0]["license"] = Value::Null;
                artifact["inventories"][ecosystem] = fixture.put(inventory).into();
            } else {
                let mut scan = fixture.document(artifact["scans"][ecosystem].as_str().unwrap());
                if missing == "tool" {
                    scan["tool"] = Value::Null;
                } else {
                    scan["stdout"] = fixture.put_bytes(b"scanner unavailable".to_vec()).into();
                }
                artifact["scans"][ecosystem] = fixture.put(scan).into();
            }
            fixture.set_artifact(artifact);
            let mut forged = fixture.bundle();
            assert!(
                fixture.verify(&mut forged).is_err(),
                "forged PASS: {ecosystem}/{missing}"
            );
            fixture.binding.summary.status = SupplyChainStatus::NotVerified;
            let mut bundle = fixture.bundle();
            fixture.verify(&mut bundle).unwrap();
            assert_eq!(
                bundle.promotable(),
                Err(ReleaseError::SupplyChainNotVerified)
            );
        }
    }
}

#[test]
fn critical_result_blocks_even_with_exit_zero_and_report_is_auditable() {
    let mut fixture = Fixture::new();
    let mut artifact = fixture.artifact();
    let mut scan = fixture.document(artifact["scans"]["pnpm"].as_str().unwrap());
    let mut report = fixture.document(scan["stdout"].as_str().unwrap());
    report["metadata"]["vulnerabilities"]["critical"] = 1.into();
    report["advisories"] =
        json!({"CVE-fixture": {"severity": "critical", "detail": "x".repeat(8000)}});
    let report_sha = fixture.put(report);
    let exact_report = fixture.objects[&report_sha].clone();
    scan["stdout"] = report_sha.clone().into();
    artifact["scans"]["pnpm"] = fixture.put(scan).into();
    fixture.set_artifact(artifact);
    let mut forged = fixture.bundle();
    assert!(fixture.verify(&mut forged).is_err());
    fixture.binding.summary.status = SupplyChainStatus::Blocked;
    fixture.binding.summary.vulnerability_count = 1;
    let mut bundle = fixture.bundle();
    fixture.verify(&mut bundle).unwrap();
    assert_eq!(
        bundle.promotable(),
        Err(ReleaseError::SupplyChainVulnerabilities { count: 1 })
    );
    assert_eq!(fixture.objects[&report_sha], exact_report);
    assert_eq!(hex::encode(Sha256::digest(&exact_report)), report_sha);
}

#[test]
fn foreign_source_or_lock_cannot_reuse_verified_evidence() {
    for axis in ["source", "cargo", "python", "pnpm"] {
        let mut fixture = Fixture::new();
        if axis == "source" {
            fixture.data["source"]["git_commit"] = "foreign-commit".into();
        } else {
            fixture.data["locks"][axis] = "f".repeat(64).into();
        }
        let mut bundle = fixture.bundle();
        assert!(fixture.verify(&mut bundle).is_err(), "foreign {axis}");
        assert!(bundle.promotable().is_err());
    }
}

#[test]
fn every_evidence_axis_changes_release_identity_with_same_label() {
    let original = Fixture::new().bundle();
    for axis in ["inventory", "license", "provenance", "scan"] {
        let mut fixture = Fixture::new();
        let mut artifact = fixture.artifact();
        match axis {
            "inventory" | "license" => {
                let mut inv = fixture.document(artifact["inventories"]["cargo"].as_str().unwrap());
                if axis == "inventory" {
                    inv["components"][0]["hashes"] = json!([format!("sha256:{}", "f".repeat(64))]);
                } else {
                    inv["components"][0]["license"]["expression"] = "Apache-2.0".into();
                    inv["components"][0]["license"]["evidence"] = fixture
                        .put_bytes(b"Apache-2.0 license evidence".to_vec())
                        .into();
                }
                artifact["inventories"]["cargo"] = fixture.put(inv).into();
            }
            "provenance" => {
                let mut provenance = fixture.document(artifact["provenance"].as_str().unwrap());
                provenance["producer"] = fixture.put_bytes(b"changed producer".to_vec()).into();
                artifact["provenance"] = fixture.put(provenance).into();
            }
            "scan" => {
                let mut scan = fixture.document(artifact["scans"]["cargo"].as_str().unwrap());
                scan["stderr"] = fixture.put_bytes(b"new scan diagnostics".to_vec()).into();
                artifact["scans"]["cargo"] = fixture.put(scan).into();
            }
            _ => unreachable!(),
        }
        fixture.set_artifact(artifact);
        let mut changed = fixture.bundle();
        fixture.verify(&mut changed).unwrap();
        assert_eq!(changed.promotable(), Ok(()));
        assert_eq!(changed.release_bundle_id(), original.release_bundle_id());
        assert_ne!(changed.identity(), original.identity(), "{axis}");
    }
}

#[test]
fn summary_axes_are_material_and_cannot_be_laundered() {
    let original = Fixture::new().bundle().identity();
    for axis in ["status", "components", "vulnerabilities"] {
        let mut fixture = Fixture::new();
        match axis {
            "status" => fixture.binding.summary.status = SupplyChainStatus::NotVerified,
            "components" => fixture.binding.summary.component_count += 1,
            "vulnerabilities" => fixture.binding.summary.vulnerability_count += 1,
            _ => unreachable!(),
        }
        let mut changed = fixture.bundle();
        assert_ne!(changed.identity(), original);
        assert!(fixture.verify(&mut changed).is_err());
        assert!(changed.promotable().is_err());
    }
}

#[test]
fn unknown_schema_noncanonical_json_and_missing_ecosystem_fail_closed() {
    for hostile in ["schema", "noncanonical", "ecosystem"] {
        let mut fixture = Fixture::new();
        let mut artifact = fixture.artifact();
        match hostile {
            "schema" => artifact["schema"] = "stockbot.supply-chain.v999".into(),
            "ecosystem" => {
                artifact["scans"].as_object_mut().unwrap().remove("cargo");
            }
            _ => {}
        }
        fixture.set_artifact(artifact.clone());
        if hostile == "noncanonical" {
            fixture.binding.sha256 =
                fixture.put_bytes(serde_json::to_vec_pretty(&artifact).unwrap());
        }
        let mut bundle = fixture.bundle();
        assert!(fixture.verify(&mut bundle).is_err());
        assert!(bundle.promotable().is_err());
    }
}

#[test]
fn canonical_bytes_require_sorted_compact_utf8_and_exactly_one_lf() {
    let fixture = Fixture::new();
    let text = std::str::from_utf8(&fixture.objects[&fixture.binding.sha256]).unwrap();
    assert!(text.ends_with("}\n"));
    let mut pretty = serde_json::to_vec_pretty(&fixture.artifact()).unwrap();
    pretty.push(b'\n');
    let cases = [
        (
            "missing LF",
            text.trim_end_matches('\n').as_bytes().to_vec(),
        ),
        ("extra LF", format!("{text}\n").into_bytes()),
        ("CRLF", text.replace('\n', "\r\n").into_bytes()),
        ("leading space", format!(" {text}").into_bytes()),
        ("trailing space", format!("{text} ").into_bytes()),
        ("pretty with LF", pretty),
        ("separator space", text.replacen(':', ": ", 1).into_bytes()),
        (
            "escaped ASCII",
            text.replace("schema", "schem\\u0061").into_bytes(),
        ),
        (
            "key order",
            text.replacen("{\"inventories\":", "{\"issues\":[],\"inventories\":", 1)
                .replace(",\"issues\":[]", "")
                .into_bytes(),
        ),
    ];
    for (name, bytes) in cases {
        let mut fixture = Fixture::new();
        // Rehash hostile bytes so rejection must come from canonical parsing,
        // not merely a stale content address.
        fixture.binding.sha256 = fixture.put_bytes(bytes);
        let mut bundle = fixture.bundle();
        assert_eq!(
            fixture.verify(&mut bundle),
            Err(ReleaseError::InvalidField {
                field: "release_bundle.supply_chain".into(),
                reason: "noncanonical evidence JSON".into(),
            }),
            "{name}"
        );
        assert_eq!(
            bundle.promotable(),
            Err(ReleaseError::SupplyChainNotVerified)
        );
    }
}

#[test]
fn malformed_encoding_documents_and_duplicate_keys_fail_closed() {
    let fixture = Fixture::new();
    let text = std::str::from_utf8(&fixture.objects[&fixture.binding.sha256]).unwrap();
    let cases = [
        (
            "duplicate root key",
            text.replacen('{', "{\"issues\":[\"hidden\"],", 1)
                .into_bytes(),
        ),
        (
            "duplicate nested key",
            text.replacen("\"inventories\":{", "\"inventories\":{\"cargo\":null,", 1)
                .into_bytes(),
        ),
        (
            "duplicate escaped key",
            text.replacen('{', "{\"schem\\u0061\":\"hidden\",", 1)
                .into_bytes(),
        ),
        (
            "UTF-8 BOM",
            [b"\xef\xbb\xbf".as_slice(), text.as_bytes()].concat(),
        ),
        (
            "invalid UTF-8",
            text.replace("supply-chain.v1", "supply-chain.\u{fffd}")
                .into_bytes()
                .into_iter()
                .map(|byte| if byte == 0xef { 0xff } else { byte })
                .collect(),
        ),
        (
            "UTF-16",
            text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        ),
        (
            "unpaired surrogate",
            text.replace("stockbot.supply-chain.v1", "\\ud800")
                .into_bytes(),
        ),
        ("truncated", text.as_bytes()[..text.len() - 2].to_vec()),
        ("second document", format!("{text}{{}}\n").into_bytes()),
        (
            "nonfinite",
            text.replace("\"issues\":[]", "\"issues\":[NaN]")
                .into_bytes(),
        ),
    ];
    for (name, bytes) in cases {
        let mut fixture = Fixture::new();
        fixture.binding.sha256 = fixture.put_bytes(bytes);
        let mut bundle = fixture.bundle();
        assert_eq!(
            fixture.verify(&mut bundle),
            Err(ReleaseError::InvalidField {
                field: "release_bundle.supply_chain".into(),
                reason: "invalid evidence JSON".into(),
            }),
            "{name}"
        );
        assert_eq!(
            bundle.promotable(),
            Err(ReleaseError::SupplyChainNotVerified)
        );
    }
}

#[test]
fn referenced_json_objects_use_the_same_canonical_byte_contract() {
    for kind in ["provenance", "inventory", "scan", "local provenance"] {
        let mut fixture = Fixture::new();
        let mut artifact = fixture.artifact();
        let inventory = fixture.document(artifact["inventories"]["cargo"].as_str().unwrap());
        let sha = match kind {
            "provenance" => artifact["provenance"].as_str().unwrap(),
            "inventory" => artifact["inventories"]["cargo"].as_str().unwrap(),
            "scan" => artifact["scans"]["cargo"].as_str().unwrap(),
            "local provenance" => inventory["components"][1]["provenance"].as_str().unwrap(),
            _ => unreachable!(),
        };
        let mut bytes = fixture.objects[sha].clone();
        assert_eq!(bytes.pop(), Some(b'\n'));
        let sha = fixture.put_bytes(bytes);
        match kind {
            "provenance" => artifact["provenance"] = sha.into(),
            "inventory" => artifact["inventories"]["cargo"] = sha.into(),
            "scan" => artifact["scans"]["cargo"] = sha.into(),
            "local provenance" => {
                let mut inventory = inventory;
                inventory["components"][1]["provenance"] = sha.into();
                artifact["inventories"]["cargo"] = fixture.put(inventory).into();
            }
            _ => unreachable!(),
        }
        fixture.set_artifact(artifact);
        let mut bundle = fixture.bundle();
        assert_eq!(
            fixture.verify(&mut bundle),
            Err(ReleaseError::InvalidField {
                field: "release_bundle.supply_chain".into(),
                reason: "noncanonical evidence JSON".into(),
            }),
            "{kind}"
        );
        assert_eq!(
            bundle.promotable(),
            Err(ReleaseError::SupplyChainNotVerified)
        );
    }
}

#[test]
fn duplicate_keys_in_raw_scanner_output_cannot_claim_a_clean_scan() {
    for ecosystem in ["cargo", "python", "pnpm"] {
        let mut fixture = Fixture::new();
        let mut artifact = fixture.artifact();
        let mut scan = fixture.document(artifact["scans"][ecosystem].as_str().unwrap());
        let raw = std::str::from_utf8(&fixture.objects[scan["stdout"].as_str().unwrap()]).unwrap();
        let duplicate = raw.replacen('{', "{\"extra\":{\"key\":1,\"key\":2},", 1);
        scan["stdout"] = fixture.put_bytes(duplicate.into_bytes()).into();
        artifact["scans"][ecosystem] = fixture.put(scan).into();
        fixture.set_artifact(artifact);
        let mut forged = fixture.bundle();
        assert!(fixture.verify(&mut forged).is_err(), "{ecosystem}");
        fixture.binding.summary.status = SupplyChainStatus::NotVerified;
        let mut bundle = fixture.bundle();
        fixture.verify(&mut bundle).unwrap();
        assert_eq!(
            bundle.promotable(),
            Err(ReleaseError::SupplyChainNotVerified)
        );
    }
}

#[test]
fn raw_scanner_bytes_keep_native_format_and_remain_identity_bound() {
    let original = Fixture::new().bundle();
    for ecosystem in ["cargo", "python", "pnpm"] {
        for ending in ["", "\n", "\r\n", "\n\n"] {
            let mut fixture = Fixture::new();
            let mut artifact = fixture.artifact();
            let mut scan = fixture.document(artifact["scans"][ecosystem].as_str().unwrap());
            let report = fixture.document(scan["stdout"].as_str().unwrap());
            let mut raw = serde_json::to_vec_pretty(&report).unwrap();
            raw.extend_from_slice(ending.as_bytes());
            let sha = fixture.put_bytes(raw.clone());
            scan["stdout"] = sha.clone().into();
            artifact["scans"][ecosystem] = fixture.put(scan).into();
            fixture.set_artifact(artifact);
            let mut bundle = fixture.bundle();
            fixture.verify(&mut bundle).unwrap();
            assert_eq!(bundle.promotable(), Ok(()));
            assert_eq!(
                bundle.supply_chain().unwrap().summary,
                original.supply_chain().unwrap().summary
            );
            assert_ne!(bundle.identity(), original.identity());
            assert_eq!(fixture.objects[&sha], raw);
            // Even semantically harmless byte changes revoke verification when
            // the content address has not been rebuilt.
            fixture.objects.get_mut(&sha).unwrap().push(b' ');
            assert!(fixture.verify(&mut bundle).is_err());
            assert_eq!(
                bundle.promotable(),
                Err(ReleaseError::SupplyChainNotVerified)
            );
        }
    }
}

#[test]
fn canonical_utf8_and_escaped_controls_are_preserved_in_nested_strings() {
    let mut fixture = Fixture::new();
    let mut artifact = fixture.artifact();
    let mut scan = fixture.document(artifact["scans"]["cargo"].as_str().unwrap());
    scan["command"] = "cargo audit 한글 🦀\n\t\u{0001}\"\\".into();
    let sha = fixture.put(scan);
    let raw = std::str::from_utf8(&fixture.objects[&sha]).unwrap();
    assert!(raw.contains("한글 🦀\\n\\t\\u0001\\\"\\\\"));
    artifact["scans"]["cargo"] = sha.into();
    fixture.set_artifact(artifact);
    let mut bundle = fixture.bundle();
    fixture.verify(&mut bundle).unwrap();
    assert_eq!(bundle.promotable(), Ok(()));
}
