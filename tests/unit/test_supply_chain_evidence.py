"""Hostile tests of the same SSOT used by the producer and verify_repo Stage 7."""

from __future__ import annotations

import ast
import copy
import hashlib
import json
import os
from pathlib import Path

import pytest
import scripts.supply_chain as adapter
import scripts.supply_chain_evidence as evidence
import scripts.verify_repo as vr

from tests.unit.test_supply_chain import REPORTS, make_inputs


def test_producer_and_verifier_delegate_to_one_semantic_owner():
    for name in ("canonical", "digest", "inventory", "produce", "summarize", "scan_report",
                 "scan_gate", "read_json", "python_requirements", "Objects"):
        assert getattr(adapter, name) is getattr(evidence, name)
        assert getattr(vr.sc, name) is getattr(evidence, name)
    tree = ast.parse(Path(adapter.__file__).read_text(encoding="utf-8"))
    assert not any(isinstance(node, (ast.FunctionDef, ast.ClassDef)) for node in ast.walk(tree))


def test_canonical_bytes_recomputed_independently_and_mtime_independent(tmp_path):
    left, right = make_inputs(tmp_path / "left"), make_inputs(tmp_path / "moved")
    for path in right.root.rglob("*"):
        if path.is_file():
            os.utime(path, (1, 1))
    first, second = left.produce(), right.produce()
    assert first == second
    raw = left.store.get(first["sha256"])
    independent = (json.dumps(json.loads(raw), sort_keys=True, ensure_ascii=False,
                              separators=(",", ":")) + "\n").encode()
    assert raw == independent == right.store.get(second["sha256"])
    assert first["sha256"] == hashlib.sha256(independent).hexdigest()
    assert str(tmp_path).encode() not in raw
    assert evidence.canonical({"z": "???", "a": 1}) == b'{"a":1,"z":"???"}\n'
    for path in left.store.directory.iterdir():
        assert hashlib.sha256(path.read_bytes()).hexdigest() == path.name
        assert path.read_bytes() == (right.store.directory / path.name).read_bytes()


@pytest.mark.parametrize("ecosystem", evidence.LOCKS)
def test_every_raw_scan_byte_is_bound_even_when_semantics_unchanged(tmp_path, ecosystem):
    inputs = make_inputs(tmp_path)
    first = inputs.produce()
    inputs.outputs[ecosystem] += b"\r\n"
    second = inputs.produce()
    assert first["summary"] == second["summary"]
    assert first["sha256"] != second["sha256"]
    artifact = inputs.artifact(second)
    scan = evidence.read_json(inputs.store.get(artifact["scans"][ecosystem]))
    assert inputs.store.get(scan["stdout"]) == inputs.outputs[ecosystem]
    assert scan["stdout"] == hashlib.sha256(inputs.outputs[ecosystem]).hexdigest()


@pytest.mark.parametrize("ecosystem", evidence.LOCKS)
@pytest.mark.parametrize("raw", [b"{", b"null", b"{}", b"[]", b"\xff",
                                  b'{"x":1,"x":2}', b'{"x":NaN}'])
def test_malformed_scans_remain_fully_bound_and_unverified(tmp_path, ecosystem, raw):
    inputs = make_inputs(tmp_path)
    inputs.outputs[ecosystem] = raw
    result = inputs.produce()
    assert result["summary"]["status"] == evidence.NOT_VERIFIED
    scan = evidence.read_json(inputs.store.get(inputs.artifact(result)["scans"][ecosystem]))
    assert scan["stdout"] == hashlib.sha256(raw).hexdigest()
    assert inputs.store.get(scan["stdout"]) == raw


@pytest.mark.parametrize("ecosystem", evidence.LOCKS)
@pytest.mark.parametrize("field", ["stdout", "stderr", "tool"])
@pytest.mark.parametrize("failure", ["tamper", "missing"])
def test_raw_evidence_tamper_or_missing_fails_closed(tmp_path, ecosystem, field, failure):
    inputs = make_inputs(tmp_path)
    artifact = inputs.artifact(inputs.produce())
    scan = evidence.read_json(inputs.store.get(artifact["scans"][ecosystem]))
    path = inputs.store.directory / scan[field]
    if failure == "tamper":
        path.write_bytes(b"tampered raw bytes")
    else:
        path.unlink()
    assert evidence.summarize(artifact, inputs.store)["status"] == evidence.NOT_VERIFIED


@pytest.mark.parametrize("ecosystem", evidence.LOCKS)
@pytest.mark.parametrize("failure", ["missing", "tampered", "invalid digest"])
def test_declared_license_expression_still_verifies_referenced_text(tmp_path, ecosystem, failure):
    inputs = make_inputs(tmp_path)
    original = inputs.produce()
    artifact = inputs.artifact(original)
    inventory = evidence.read_json(inputs.store.get(artifact["inventories"][ecosystem]))
    sha = inputs.store.put(b"supplemental license text")
    inventory["components"][0]["license"]["text"] = sha
    artifact["inventories"][ecosystem] = inputs.store.json(inventory)
    assert evidence.summarize(artifact, inputs.store) == original["summary"]
    if failure == "missing":
        (inputs.store.directory / sha).unlink()
    elif failure == "tampered":
        (inputs.store.directory / sha).write_bytes(b"tampered license text")
    else:
        inventory["components"][0]["license"]["text"] = "invalid"
        artifact["inventories"][ecosystem] = inputs.store.json(inventory)
    assert evidence.summarize(artifact, inputs.store)["status"] == evidence.NOT_VERIFIED


@pytest.mark.parametrize("field,value", [
    ("source", "registry+https://different.example"), ("hashes", ["sha256:" + "c" * 64]),
    ("name", "different"), ("version", "9.0.0"), ("license", None), ("provenance", None),
    ("origin", evidence.FIRST_PARTY),
])
def test_inventory_cannot_override_authoritative_lock_or_attestations(tmp_path, field, value):
    inputs = make_inputs(tmp_path)
    artifact = inputs.artifact(inputs.produce())
    inventory = evidence.read_json(inputs.store.get(artifact["inventories"]["cargo"]))
    component = next(p for p in inventory["components"] if p["name"] == "dep")
    component[field] = value
    artifact["inventories"]["cargo"] = inputs.store.json(inventory)
    assert evidence.summarize(artifact, inputs.store)["status"] == evidence.NOT_VERIFIED


@pytest.mark.parametrize("mutation", ["empty", "missing", "duplicate", "license_claim"])
def test_inventory_and_license_require_complete_coverage(tmp_path, mutation):
    inputs = make_inputs(tmp_path)
    artifact = inputs.artifact(inputs.produce())
    inventory = evidence.read_json(inputs.store.get(artifact["inventories"]["cargo"]))
    if mutation == "empty":
        inventory["components"] = []
    elif mutation == "missing":
        inventory["components"].pop()
    elif mutation == "duplicate":
        inventory["components"].append(inventory["components"][0])
    else:
        inventory["components"][0]["license"]["expression"] = "Apache-2.0"
    artifact["inventories"]["cargo"] = inputs.store.json(inventory)
    assert evidence.summarize(artifact, inputs.store)["status"] == evidence.NOT_VERIFIED


@pytest.mark.parametrize("ecosystem", evidence.LOCKS)
@pytest.mark.parametrize("severity,status,gate", [
    ("critical", evidence.BLOCKED, "FAIL"), ("high", evidence.VERIFIED, "FAIL"),
    ("moderate", evidence.VERIFIED, "FAIL"), ("low", evidence.VERIFIED, "FAIL"),
    # An advisory without a score is still an advisory: the evidence stays NOT_VERIFIED,
    # the stage-7 gate still fails. Only a scan that named nothing can be NOT_RUN.
    (None, evidence.NOT_VERIFIED, "FAIL"),
])
def test_shared_severity_and_stage_gate_policy(ecosystem, severity, status, gate):
    report = copy.deepcopy(REPORTS[ecosystem])
    finding = {"id": "CVE-fixture", "severity": severity}
    if ecosystem == "cargo":
        report["vulnerabilities"] = {"found": True, "count": 1,
                                     "list": [{"advisory": finding, "package": {"name": "dep"}}]}
    elif ecosystem == "python":
        report["dependencies"][0]["vulns"] = [finding]
    else:
        report["advisories"] = {"1": finding}
        report["metadata"]["vulnerabilities"][severity or "low"] = 1
    raw = evidence.canonical(report)
    result = evidence.scan_report(ecosystem, raw, 1)
    assert result["status"] == status
    assert evidence.scan_gate(result) == gate
    outcome = vr.CommandOutcome("audit", vr.FAIL, "exit 1", raw.decode(), returncode=1,
                                raw_stdout=raw)
    assert vr._audit_result(ecosystem, outcome).status == gate


@pytest.mark.parametrize("score,severity,expected", [
    (9.8, "low", evidence.BLOCKED), (10**400, None, evidence.NOT_VERIFIED),
    ("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H", None, evidence.BLOCKED),
    ("CVSS:4.0/AV:N", None, evidence.NOT_VERIFIED),
])
def test_cvss_cannot_be_masked_and_unsupported_scores_fail_closed(score, severity, expected):
    report = copy.deepcopy(REPORTS["python"])
    report["dependencies"][0]["vulns"] = [
        {"id": "PYSEC-1", "severity": severity, "cvss_score": score}]
    assert evidence.scan_report("python", evidence.canonical(report), 1)["status"] == expected


@pytest.mark.parametrize("bad_count", [-1, True, "0", 0.5])
def test_invalid_scan_counts_are_not_verified(bad_count):
    report = copy.deepcopy(REPORTS["pnpm"])
    report["metadata"]["vulnerabilities"]["critical"] = bad_count
    assert evidence.scan_report("pnpm", evidence.canonical(report), 0)["status"] == evidence.NOT_VERIFIED


@pytest.mark.parametrize("report", [
    {"dependencies": []},
    {"dependencies": [{"name": "py-dep", "skip_reason": "unsupported"}]},
    {"dependencies": [], "errors": ["tool failed"]},
    {"dependencies": REPORTS["python"]["dependencies"] * 2},
])
def test_empty_skipped_error_and_duplicate_python_coverage_are_not_verified(report):
    assert evidence.scan_report("python", evidence.canonical(report), 0)["status"] == evidence.NOT_VERIFIED


def test_material_changed_during_scan_cannot_reuse_clean_result(tmp_path):
    inputs = make_inputs(tmp_path)
    artifact = inputs.artifact(inputs.produce())
    provenance = evidence.read_json(inputs.store.get(artifact["provenance"]))
    target = tmp_path / evidence.LOCKS["cargo"]
    target.write_bytes(target.read_bytes() + b"\n")
    result = evidence.produce(tmp_path, inputs.store, provenance["source"], inputs.metadata,
                              artifact["scans"], provenance["materials"], [])
    assert result["summary"]["status"] == evidence.NOT_VERIFIED
    assert "input changed during scan" in " ".join(inputs.artifact(result)["issues"])


def test_python_names_normalize_without_using_host_inventory(tmp_path):
    inputs = make_inputs(tmp_path)
    path = tmp_path / evidence.LOCKS["python"]
    path.write_text(path.read_text().replace('name = "py-dep"', 'name = "Py_Dep"'), encoding="utf-8")
    result = inputs.produce()
    assert result["summary"]["status"] == evidence.VERIFIED
    inventory = evidence.read_json(inputs.store.get(inputs.artifact(result)["inventories"]["python"]))
    assert inventory["components"][0]["name"] == "py-dep"
    assert evidence.python_requirements(tmp_path) == b"py-dep==2.0.0\n"


@pytest.mark.parametrize("source", ['{ editable = "." }', '{ virtual = "." }'])
def test_first_party_python_hash_is_the_captured_pyproject_digest(tmp_path, source):
    """GPT-0044: an editable/virtual root may not carry any well-formed hash."""
    inputs = make_inputs(tmp_path)
    path = tmp_path / evidence.LOCKS["python"]
    path.write_text(path.read_text() + f'[[package]]\nname = "app"\nversion = "1.0.0"\n'
                    f'source = {source}\n', encoding="utf-8")
    result = inputs.produce()
    assert result["summary"]["status"] == evidence.VERIFIED
    artifact = inputs.artifact(result)
    inventory = evidence.read_json(inputs.store.get(artifact["inventories"]["python"]))
    root = next(p for p in inventory["components"] if p["origin"] == evidence.FIRST_PARTY)
    pyproject = (tmp_path / "pyproject.toml").read_bytes()
    assert root["hashes"] == ["sha256:" + hashlib.sha256(pyproject).hexdigest()]
    # A forged hash — well formed, and the whole inventory rehashed around it.
    root["hashes"] = ["sha256:" + "d" * 64]
    artifact["inventories"]["python"] = inputs.store.json(inventory)
    assert evidence.summarize(artifact, inputs.store)["status"] == evidence.NOT_VERIFIED


def test_pnpm_v9_multiple_documents_merge_all_packages_and_bind_raw_lock(tmp_path):
    inputs = make_inputs(tmp_path)
    path = tmp_path / evidence.LOCKS["pnpm"]
    original = path.read_bytes()
    manager = original.replace(b"@scope/dep", b"@scope/manager")
    path.write_bytes(b"---\n" + manager + b"---\n" + original)
    module = tmp_path / "stockbot/surface/dashboard/v2/node_modules/@scope/manager/package.json"
    module.parent.mkdir(parents=True)
    module.write_text('{"name":"@scope/manager","version":"3.0.0","license":"MIT"}')
    result = inputs.produce()
    assert result["summary"] == {"status": evidence.VERIFIED, "component_count": 5,
                                 "vulnerability_count": 0}
    inv = evidence.read_json(inputs.store.get(inputs.artifact(result)["inventories"]["pnpm"]))
    assert {p["name"] for p in inv["components"]} == {"@scope/dep", "@scope/manager"}
    assert inputs.store.get(inv["lock"]) == path.read_bytes()
    assert inv["lock"] == hashlib.sha256(path.read_bytes()).hexdigest()


@pytest.mark.parametrize("conflict", [False, True])
def test_pnpm_v9_repeated_package_identity_cannot_hide_conflicting_resolution(tmp_path, conflict):
    inputs = make_inputs(tmp_path)
    path = tmp_path / evidence.LOCKS["pnpm"]
    original = path.read_bytes()
    extra = original.replace(b"sha512-", b"sha256-") if conflict else original
    path.write_bytes(original + b"---\n" + extra)
    result = inputs.produce()
    assert result["summary"]["status"] == (
        evidence.NOT_VERIFIED if conflict else evidence.VERIFIED)
    if not conflict:
        assert result["summary"]["component_count"] == 4


def test_an_unverified_scan_that_named_no_advisory_is_not_run():
    report = {"status": evidence.NOT_VERIFIED,
              "severity_counts": dict.fromkeys(evidence.SEVERITIES, 0), "total": 0}
    assert evidence.scan_gate(report) == "NOT_RUN"
