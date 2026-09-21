"""Deterministic producer fixtures; locks and scanners are synthetic, never live."""

from __future__ import annotations

from base64 import b64encode
from dataclasses import dataclass
from pathlib import Path

import pytest
import scripts.supply_chain as sc

REPORTS = {
    "cargo": {"vulnerabilities": {"count": 0, "found": False, "list": []}},
    "python": {"dependencies": [{"name": "py-dep", "version": "2.0.0", "vulns": []}]},
    "pnpm": {"advisories": {}, "metadata": {"vulnerabilities": {
        "info": 0, "low": 0, "moderate": 0, "high": 0, "critical": 0,
    }}},
}
SOURCE = {"git_commit": "a" * 40, "git_tree": "b" * 40, "dirty": True}
CARGO_SOURCE = "registry+https://github.com/rust-lang/crates.io-index"


def write(root: Path, relative: str, content: str | bytes) -> Path:
    path = root / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(content.encode() if isinstance(content, str) else content)
    return path


@dataclass
class Inputs:
    root: Path
    metadata: dict
    store: sc.Objects
    outputs: dict

    def produce(self) -> dict:
        materials = {path: self.store.put((self.root / path).read_bytes())
                     for path in (*sc.LOCKS.values(), "rust/Cargo.toml", "pyproject.toml")
                     if (self.root / path).is_file()}
        scans = {eco: self.store.json({
            "tool": self.store.put(b"test scanner"), "command": f"{eco} audit",
            "exit_code": 0, "input": materials.get(sc.LOCKS[eco]),
            "stdout": self.store.put(raw), "stderr": self.store.put(b""),
        }) for eco, raw in self.outputs.items()}
        return sc.produce(self.root, self.store, SOURCE, self.metadata, scans, materials, [])

    def artifact(self, result: dict) -> dict:
        return sc.read_json(self.store.get(result["sha256"]))


def make_inputs(root: Path) -> Inputs:
    """A complete locked fixture, including an unlicensed first-party Rust crate."""
    write(root, "rust/Cargo.toml", '[workspace]\nmembers = ["local"]\n')
    local = write(root, "rust/local/Cargo.toml", '[package]\nname="local"\nversion="1.0.0"\n')
    write(root, "rust/local/src/lib.rs", "pub fn value() -> u8 { 1 }\n")
    remote = write(root, "registry/dep/Cargo.toml",
                   '[package]\nname="dep"\nversion="1.0.0"\nlicense="MIT"\n')
    write(root, sc.LOCKS["cargo"], f'''version = 4
[[package]]
name = "local"
version = "1.0.0"
[[package]]
name = "dep"
version = "1.0.0"
source = "{CARGO_SOURCE}"
checksum = "{'a' * 64}"
''')
    write(root, "pyproject.toml", '[project]\nname="app"\nversion="1.0.0"\ndependencies=["py-dep>=2"]\n')
    write(root, sc.LOCKS["python"], f'''version = 1
[[package]]
name = "py-dep"
version = "2.0.0"
source = {{ registry = "https://pypi.org/simple" }}
sdist = {{ hash = "sha256:{'b' * 64}" }}
''')
    (root / ".venv/Scripts").mkdir(parents=True, exist_ok=True)
    write(root, ".venv/Lib/site-packages/py_dep-2.0.0.dist-info/METADATA",
          "Name: py-dep\nVersion: 2.0.0\nLicense-Expression: MIT\n")
    ui = "stockbot/surface/dashboard/v2"
    integrity = "sha512-" + b64encode(b"c" * 64).decode()
    write(root, sc.LOCKS["pnpm"], f'''lockfileVersion: '9.0'
importers:
  .:
    dependencies:
      '@scope/dep': {{specifier: ^3.0.0, version: 3.0.0}}
packages:
  '@scope/dep@3.0.0':
    resolution: {{integrity: {integrity}}}
snapshots:
  '@scope/dep@3.0.0': {{}}
''')
    write(root, f"{ui}/package.json", '{"name":"app","version":"1.0.0"}')
    write(root, f"{ui}/node_modules/@scope/dep/package.json",
          '{"name":"@scope/dep","version":"3.0.0","license":"MIT"}')
    write(root, "scripts/verify_repo.py", "# fixture producer integration\n")
    metadata = {"workspace_members": ["local-id"], "packages": [
        {"id": "local-id", "name": "local", "version": "1.0.0", "source": None,
         "manifest_path": str(local)},
        {"id": "dep-id", "name": "dep", "version": "1.0.0", "source": CARGO_SOURCE,
         "manifest_path": str(remote)},
    ]}
    return Inputs(root, metadata, sc.Objects(root / "evidence"),
                  {eco: sc.canonical(report) for eco, report in REPORTS.items()})


def test_complete_inventory_exempts_only_first_party_license(tmp_path):
    inputs = make_inputs(tmp_path)
    result = inputs.produce()
    assert result["summary"] == {
        "status": sc.VERIFIED, "component_count": 4, "vulnerability_count": 0,
    }
    inv = sc.read_json(inputs.store.get(inputs.artifact(result)["inventories"]["cargo"]))
    local = next(p for p in inv["components"] if p["name"] == "local")
    assert local["origin"] == sc.FIRST_PARTY
    assert local["license"] is None
    provenance = sc.read_json(inputs.store.get(local["provenance"]))
    assert provenance["manifest"] == "rust/local/Cargo.toml"
    assert set(provenance["files"]) == {"rust/local/Cargo.toml", "rust/local/src/lib.rs"}
    assert inputs.store.get(provenance["files"]["rust/local/src/lib.rs"]).startswith(b"pub fn")
    remote = next(p for p in inv["components"] if p["name"] == "dep")
    assert remote["origin"] == sc.THIRD_PARTY
    assert remote["license"]["expression"] == "MIT"
    assert inputs.store.get(remote["provenance"]) == (tmp_path / "registry/dep/Cargo.toml").read_bytes()


def test_deterministic_across_runs_locations_and_metadata_order(tmp_path):
    left, right = make_inputs(tmp_path / "left"), make_inputs(tmp_path / "right")
    right.metadata["packages"].reverse()
    a, b, c = left.produce(), left.produce(), right.produce()
    assert a == b == c
    assert left.store.get(a["sha256"]) == right.store.get(c["sha256"])
    assert sc.digest(left.store.get(a["sha256"])) == a["sha256"]


@pytest.mark.parametrize("path", [
    "rust/local/src/lib.rs", "rust/local/Cargo.toml", "rust/Cargo.lock", "pyproject.toml",
])
def test_one_input_mutation_changes_digest(tmp_path, path):
    inputs = make_inputs(tmp_path)
    first = inputs.produce()
    target = tmp_path / path
    target.write_bytes(target.read_bytes() + b"\n")
    assert inputs.produce()["sha256"] != first["sha256"]


@pytest.mark.parametrize("ecosystem", sc.LOCKS)
def test_missing_lock_is_unverified(tmp_path, ecosystem):
    inputs = make_inputs(tmp_path)
    (tmp_path / sc.LOCKS[ecosystem]).unlink()
    result = inputs.produce()
    assert result["summary"]["status"] == sc.NOT_VERIFIED
    assert inputs.artifact(result)["inventories"][ecosystem] is None
    if ecosystem == "python":
        assert "missing authoritative Python lock" in " ".join(inputs.artifact(result)["issues"])
        with pytest.raises(FileNotFoundError):
            sc.python_requirements(tmp_path)
        assert not (tmp_path / "requirements.txt").exists()


@pytest.mark.parametrize("ecosystem", sc.LOCKS)
def test_missing_scanner_is_unverified(tmp_path, ecosystem):
    inputs = make_inputs(tmp_path)
    del inputs.outputs[ecosystem]
    assert inputs.produce()["summary"]["status"] == sc.NOT_VERIFIED


@pytest.mark.parametrize("raw", [b"not JSON", b"{}", b"[]", b"null", b'{"error":null}',
                                  b'{"metadata":false}', b'{"extra":NaN}',
                                  b'{"a":0,"a":1}', b"\xff"])
@pytest.mark.parametrize("ecosystem", sc.LOCKS)
def test_malformed_scanner_is_unverified(tmp_path, ecosystem, raw):
    inputs = make_inputs(tmp_path)
    inputs.outputs[ecosystem] = raw
    assert inputs.produce()["summary"]["status"] == sc.NOT_VERIFIED


@pytest.mark.parametrize("path, license_text", [
    ("registry/dep/Cargo.toml", 'license="MIT"'),
    (".venv/Lib/site-packages/py_dep-2.0.0.dist-info/METADATA", "License-Expression: MIT"),
    ("stockbot/surface/dashboard/v2/node_modules/@scope/dep/package.json", ',"license":"MIT"'),
])
def test_third_party_missing_license_is_unverified(tmp_path, path, license_text):
    inputs = make_inputs(tmp_path)
    target = tmp_path / path
    target.write_text(target.read_text().replace(license_text, ""), encoding="utf-8")
    assert inputs.produce()["summary"]["status"] == sc.NOT_VERIFIED


@pytest.mark.parametrize("ecosystem", sc.LOCKS)
def test_missing_or_invalid_third_party_hash_is_unverified(tmp_path, ecosystem):
    inputs = make_inputs(tmp_path)
    target = tmp_path / sc.LOCKS[ecosystem]
    text = target.read_text()
    if ecosystem == "cargo":
        text = text.replace('checksum = "' + "a" * 64 + '"', "")
    elif ecosystem == "python":
        text = text.replace("sha256:" + "b" * 64, "sha256:bad")
    else:
        text = text.replace("sha512-" + b64encode(b"c" * 64).decode(), "sha512-bad")
    target.write_text(text, encoding="utf-8")
    assert inputs.produce()["summary"]["status"] == sc.NOT_VERIFIED


def test_nonmember_local_dependency_cannot_claim_first_party_exemption(tmp_path):
    inputs = make_inputs(tmp_path)
    inputs.metadata["workspace_members"] = []
    assert inputs.produce()["summary"]["status"] == sc.NOT_VERIFIED


@pytest.mark.parametrize("ecosystem", sc.LOCKS)
def test_critical_vulnerability_blocks_even_with_incomplete_inventory(tmp_path, ecosystem):
    inputs = make_inputs(tmp_path)
    report = sc.read_json(inputs.outputs[ecosystem])
    if ecosystem == "cargo":
        report["vulnerabilities"] = {"count": 1, "found": True, "list": [
            {"advisory": {"id": "RUSTSEC-test", "severity": "critical"},
             "package": {"name": "dep"}},
        ]}
    elif ecosystem == "python":
        report["dependencies"][0]["vulns"] = [{"id": "PYSEC-test", "severity": "critical"}]
    else:
        report["metadata"]["vulnerabilities"]["critical"] = 1
        report["advisories"] = {"1": {"severity": "critical"}}
    inputs.outputs[ecosystem] = sc.canonical(report)
    (tmp_path / sc.LOCKS["python"]).unlink()
    assert inputs.produce()["summary"]["status"] == sc.BLOCKED


def test_python_scanner_must_cover_exact_locked_inventory(tmp_path):
    inputs = make_inputs(tmp_path)
    inputs.outputs["python"] = sc.canonical({"dependencies": [
        {"name": "different", "version": "2.0.0", "vulns": []},
    ]})
    assert inputs.produce()["summary"]["status"] == sc.NOT_VERIFIED


def test_object_corruption_and_missing_provenance_fail_closed(tmp_path):
    inputs = make_inputs(tmp_path)
    artifact = inputs.artifact(inputs.produce())
    inputs.store.directory.joinpath(artifact["provenance"]).write_bytes(b"corrupt")
    assert sc.summarize(artifact, inputs.store)["status"] == sc.NOT_VERIFIED
    with pytest.raises(ValueError, match="corrupt existing"):
        inputs.produce()
