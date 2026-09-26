"""Development evidence generation for IN-0048; Rust owns release verification and promotion.

SHA-256 objects are immutable; missing inputs stay unverified. Summaries here are
development diagnostics, not authorization for a ReleaseBundle to promote.

The inventory covers every package in the three locks, including transitive and
platform-specific packages. Licenses come from matching local package metadata;
a lock digest is never substituted for a component inventory or a license.
"""

from __future__ import annotations

import hashlib
import json
import math
import re
import tomllib
from base64 import b64decode
from binascii import Error as Base64Error
from email.parser import BytesParser
from pathlib import Path
from typing import Any

SCHEMA = "stockbot.supply-chain.v1"
DIRECTORY = "data/observe/supply-chain"
LOCKS = {
    "cargo": "rust/Cargo.lock",
    "python": "uv.lock",
    "pnpm": "stockbot/surface/dashboard/v2/pnpm-lock.yaml",
}
VERIFIED = "VERIFIED"
NOT_VERIFIED = "NOT_VERIFIED"
BLOCKED = "BLOCKED"
FIRST_PARTY = "first-party"
THIRD_PARTY = "third-party"
SEVERITIES = ("critical", "high", "medium", "low", "info", "unknown")


def canonical(value: object) -> bytes:
    """Evidence JSON: sorted keys, compact UTF-8 and exactly one trailing LF.

    Native scanner output is stored with Objects.put, preserving its exact bytes.
    """
    return (json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False,
                       allow_nan=False) + "\n").encode("utf-8")


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _unique(pairs: list) -> dict:
    result: dict = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key: {key}")
        result[key] = value
    return result


def read_json(data: str | bytes) -> dict:
    def reject_constant(value: str) -> None:
        raise ValueError(f"invalid JSON constant: {value}")

    value = json.loads(data, object_pairs_hook=_unique, parse_constant=reject_constant)
    if not isinstance(value, dict):
        raise ValueError("expected JSON object")
    return value


class Objects:
    def __init__(self, directory: Path):
        self.directory = directory / "sha256"

    def put(self, data: bytes) -> str:
        sha = digest(data)
        self.directory.mkdir(parents=True, exist_ok=True)
        path = self.directory / sha
        try:
            with path.open("xb") as stream:
                stream.write(data)
        except FileExistsError:
            if path.read_bytes() != data:
                raise ValueError(f"corrupt existing supply-chain object: {sha}") from None
        return sha

    def json(self, value: object) -> str:
        return self.put(canonical(value))

    def get(self, sha: str) -> bytes:
        if not isinstance(sha, str) or not re.fullmatch(r"[0-9a-f]{64}", sha):
            raise ValueError("invalid SHA-256 reference")
        data = (self.directory / sha).read_bytes()
        if digest(data) != sha:
            raise ValueError(f"supply-chain digest mismatch: {sha}")
        return data


class InvalidEvidence(ValueError):
    """A capture cannot substantiate the required evidence."""


def _text(value: Any) -> str:
    if not isinstance(value, str) or not value.strip():
        raise InvalidEvidence("expected_nonempty_text")
    value = value.strip()
    if any(ord(char) < 32 for char in value):
        raise InvalidEvidence("control_character")
    value.encode("utf-8")
    return value


def _object(value: Any) -> dict[str, Any]:
    if not isinstance(value, dict):
        raise InvalidEvidence("expected_object")
    return value


def _array(value: Any) -> list[Any]:
    if not isinstance(value, list):
        raise InvalidEvidence("expected_array")
    return value


def _count(value: Any) -> int:
    if type(value) is not int or value < 0:
        raise InvalidEvidence("invalid_count")
    return value


def _assert_verified(value: dict[str, Any]) -> None:
    if value.get("status", "VERIFIED") != "VERIFIED":
        raise InvalidEvidence("unverified_claim")
    if value.get("error") or value.get("errors") or value.get("skipped_reason"):
        raise InvalidEvidence("tool_error_or_skip")


def _cvss3(vector: str) -> float | None:
    """CVSS 3.0/3.1 base score; unsupported vectors fail closed upstream."""
    parts = vector.split("/")
    if parts[0] not in ("CVSS:3.0", "CVSS:3.1"):
        return None
    try:
        pairs = [part.split(":", 1) for part in parts[1:]]
        metrics = dict(pairs)
        if len(metrics) != len(pairs) or metrics["S"] not in ("U", "C"):
            return None
        changed = metrics["S"] == "C"
        impact = 1 - math.prod(
            1 - {"H": 0.56, "L": 0.22, "N": 0}[metrics[key]] for key in ("C", "I", "A")
        )
        impact = (
            7.52 * (impact - 0.029) - 3.25 * (impact - 0.02) ** 15 if changed else 6.42 * impact
        )
        exploit = (
            8.22
            * {"N": 0.85, "A": 0.62, "L": 0.55, "P": 0.2}[metrics["AV"]]
            * {"L": 0.77, "H": 0.44}[metrics["AC"]]
            * {"N": 0.85, "L": 0.68 if changed else 0.62, "H": 0.5 if changed else 0.27}[
                metrics["PR"]
            ]
            * {"N": 0.85, "R": 0.62}[metrics["UI"]]
        )
        score = min((impact + exploit) * (1.08 if changed else 1), 10)
        return math.ceil(round(score, 10) * 10) / 10 if impact > 0 else 0.0
    except (KeyError, ValueError):
        return None


def _severity(finding: dict[str, Any]) -> str:
    candidates = ["unknown"]
    severity = finding.get("severity")
    if isinstance(severity, str):
        severity = {"moderate": "medium", "informational": "info"}.get(
            severity.lower(), severity.lower()
        )
        if severity in SEVERITIES and severity != "unknown":
            candidates.append(severity)
    cvss = finding.get("cvss", finding.get("cvss_score"))
    if isinstance(cvss, str):
        cvss = _cvss3(cvss)
    if type(cvss) in (int, float) and 0 <= cvss <= 10 and math.isfinite(cvss):
        candidates.append(
            "critical"
            if cvss >= 9
            else "high"
            if cvss >= 7
            else "medium"
            if cvss >= 4
            else "low"
            if cvss > 0
            else "info"
        )
    return min(candidates, key=SEVERITIES.index)


def _scan(data: Any, tool: str) -> dict[str, Any]:
    counts = dict.fromkeys(SEVERITIES, 0)
    incomplete = False
    if isinstance(data, dict):
        _assert_verified(data)
    if tool == "cargo_audit":
        vulnerabilities = _object(_object(data).get("vulnerabilities"))
        findings = _array(vulnerabilities.get("list"))
        if (
            _count(vulnerabilities.get("count")) != len(findings)
            or type(vulnerabilities.get("found")) is not bool
            or vulnerabilities["found"] != bool(findings)
        ):
            raise InvalidEvidence("inconsistent_cargo_report")
        for finding in findings:
            advisory = _object(_object(finding).get("advisory"))
            _text(advisory.get("id"))
            _text(_object(finding.get("package")).get("name"))
            counts[_severity(advisory)] += 1
    elif tool == "pip_audit":
        dependencies = _array(data.get("dependencies") if isinstance(data, dict) else data)
        if not dependencies:
            raise InvalidEvidence("empty_pip_coverage")
        identities = set()
        for dependency in dependencies:
            dependency = _object(dependency)
            _text(dependency.get("name"))
            if dependency.get("skip_reason") or dependency.get("skipped_reason"):
                incomplete = True
                continue
            _assert_verified(dependency)
            _text(dependency.get("version"))
            identity = (_name(dependency["name"]), dependency["version"])
            if identity in identities:
                raise InvalidEvidence("duplicate_pip_identity")
            identities.add(identity)
            for finding in _array(dependency.get("vulns")):
                finding = _object(finding)
                _text(finding.get("id"))
                counts[_severity(finding)] += 1
    else:
        data = _object(data)
        summary = _object(_object(data.get("metadata")).get("vulnerabilities"))
        if set(summary) - {"info", "low", "moderate", "high", "critical", "total"}:
            raise InvalidEvidence("unknown_severity_bucket")
        for key in ("info", "low", "moderate", "high", "critical"):
            counts["medium" if key == "moderate" else key] = _count(summary.get(key))
        if "total" in summary and _count(summary["total"]) != sum(counts.values()):
            incomplete = True
        observed = dict.fromkeys(SEVERITIES, 0)
        for finding in _object(data.get("advisories")).values():
            observed[_severity(_object(finding))] += 1
        # Metadata can count affected dependency paths rather than unique advisories.
        # A contradictory or unclassified advisory still prevents verification.
        for severity, count in observed.items():
            if count > counts[severity]:
                incomplete = True
                counts[severity] = count
        if not any(observed.values()) and any(counts.values()):
            incomplete = True
    status = (
        "BLOCKED"
        if counts["critical"]
        else "NOT_VERIFIED"
        if incomplete or counts["unknown"]
        else "VERIFIED"
    )
    return {"status": status, "severity_counts": counts, "total": sum(counts.values())}


def scan_report(ecosystem: str, output: str | bytes, exit_code: int | None) -> dict:
    """Derive severity and completeness once, from full scanner bytes and process result."""
    try:
        tool = {"cargo": "cargo_audit", "python": "pip_audit", "pnpm": "pnpm_audit"}[ecosystem]
        result = _scan(read_json(output), tool)
        if result["status"] != BLOCKED and (
            type(exit_code) is not int or exit_code not in (0, 1)
            or (exit_code == 1 and not result["total"])
        ):
            result["status"] = NOT_VERIFIED
        return result
    except (ValueError, KeyError, TypeError, AttributeError, RecursionError):
        return {"status": NOT_VERIFIED, "severity_counts": dict.fromkeys(SEVERITIES, 0),
                "total": 0}


def scan_gate(report: dict) -> str:
    """Stage 7: any advisory the scanner named is FAIL, whatever its severity.

    `NOT_VERIFIED` keeps its meaning for the *evidence* summary (an advisory without a
    CVSS score cannot be placed on the severity ladder, so the artifact is not verified),
    but the gate must not call a known advisory "no valid result": RustSec entries
    routinely carry no score, and reporting them as NOT_RUN hid two real pyo3 advisories
    (2026-09-23). Only an unreadable or incomplete scan is NOT_RUN.
    """
    if report["status"] == BLOCKED:
        return "FAIL"
    if report["total"]:
        return "FAIL"
    if report["status"] != VERIFIED:
        return "NOT_RUN"
    return "PASS"


def _name(value: str) -> str:
    return re.sub(r"[-_.]+", "-", value).lower()


def _hash_valid(value: str) -> bool:
    if not isinstance(value, str):
        return False
    if re.fullmatch(r"sha256:[0-9a-f]{64}", value):
        return True
    algorithm, _, encoded = value.partition("-")
    if algorithm not in ("sha256", "sha384", "sha512"):
        return False
    try:
        return len(b64decode(encoded, validate=True)) == int(algorithm[3:]) // 8
    except (ValueError, Base64Error):
        return False


def _local_provenance(root: Path, manifest: Path, store: Objects) -> str:
    """Bind repository-relative manifest and source bytes, independent of mtimes."""
    root, manifest = root.resolve(), manifest.resolve()
    if not manifest.is_relative_to(root):
        raise ValueError("local manifest escapes repository")
    files = {}
    for path in sorted(manifest.parent.rglob("*")):
        relative = path.relative_to(manifest.parent)
        if set(relative.parts) & {"target", ".git", "__pycache__", ".venv", "node_modules"}:
            continue
        if path.is_symlink():
            raise ValueError(f"local source symlink: {path.relative_to(root).as_posix()}")
        if path.is_file():
            files[path.relative_to(root).as_posix()] = store.put(path.read_bytes())
    return store.json({"manifest": manifest.relative_to(root).as_posix(), "files": files})


def _license_metadata(raw: bytes, name: str, version: str, ecosystem: str) -> tuple[str | None, str | None]:
    if ecosystem in ("cargo", "project"):
        package = tomllib.loads(raw.decode("utf-8"))["package" if ecosystem == "cargo" else "project"]
        expression = package.get("license")
        if isinstance(expression, dict):
            expression = expression.get("text")
    elif ecosystem == "python":
        message = BytesParser().parsebytes(raw)
        package = {"name": message["Name"], "version": message["Version"]}
        expression = message["License-Expression"] or message["License"]
    else:
        package = read_json(raw)
        expression = package.get("license")
    if _name(package["name"]) != _name(name) or package["version"] != version:
        raise ValueError(f"metadata does not match {name}@{version}")
    if isinstance(expression, str) and expression.strip().lower() not in (
        "", "unknown", "noassertion", "none", "n/a", "unlicensed", "not_verified",
    ):
        return expression.strip(), None
    license_file = package.get("license-file") if ecosystem == "cargo" else None
    return None, license_file if isinstance(license_file, str) else None


def _license(store: Objects, path: Path, name: str, version: str, ecosystem: str) -> dict | None:
    raw = path.read_bytes()
    expression, license_file = _license_metadata(raw, name, version, ecosystem)
    if expression is not None:
        return {"expression": expression, "evidence": store.put(raw)}
    if license_file:
        license_path = (path.parent / license_file).resolve()
        if not license_path.is_relative_to(path.parent.resolve()):
            raise ValueError("license-file escapes package")
        license_bytes = license_path.read_bytes()
        if license_bytes.strip():
            return {"expression": "LicenseRef-" + digest(license_bytes),
                    "evidence": store.put(raw), "text": store.put(license_bytes)}
    return None


def _lock_packages(lock_bytes: bytes, ecosystem: str) -> list[dict]:
    """Parse authoritative lock contents; manifests and installed inventories are not locks."""
    if ecosystem == "pnpm":
        import yaml  # Existing optional tooling; absence is NOT_VERIFIED, never an empty SBOM.

        try:
            documents = list(yaml.safe_load_all(lock_bytes))
        except yaml.YAMLError as exc:
            raise ValueError(f"invalid pnpm lock: {exc}") from exc
        merged = {}
        # pnpm can store package-manager dependencies and the application in separate
        # v9 YAML documents. Both inventories belong to the same captured lock bytes.
        for document in documents:
            lock = _object(document)
            if str(lock["lockfileVersion"]) != "9.0":
                raise ValueError("unsupported pnpm lock format")
            for key, value in _object(lock["packages"]).items():
                name, version = key.rsplit("@", 1)
                package = {**_object(value), "name": name, "version": version}
                if key in merged and _locked_fields(merged[key], ecosystem) != _locked_fields(package, ecosystem):
                    raise ValueError("conflicting pnpm lock identity")
                merged[key] = package
        packages = list(merged.values())
    else:
        lock = tomllib.loads(lock_bytes.decode("utf-8"))
        packages = lock["package"]
    if not isinstance(packages, list) or not packages:
        raise ValueError("empty dependency inventory")
    identities = set()
    for package in packages:
        name, version, source, _ = _locked_fields(package, ecosystem)
        identity = (name, version, source)
        if identity in identities:
            raise ValueError("duplicate lock identity")
        identities.add(identity)
    return packages


def _locked_fields(package: dict, ecosystem: str) -> tuple[str, str, str, list[str]]:
    name, version = _text(package["name"]), _text(package["version"])
    if not re.fullmatch(r"(?:@[A-Za-z0-9_.-]+/)?[A-Za-z0-9_.-]+", name):
        raise ValueError("invalid package name")
    if ecosystem != "pnpm" and "/" in name:
        raise ValueError("invalid package name")
    if not re.fullmatch(r"[0-9][A-Za-z0-9.!+_-]*", version):
        raise ValueError("invalid pinned version")
    if ecosystem == "python":
        name = _name(name)
        source = canonical(_object(package["source"])).decode("utf-8")
        hashes = sorted({p["hash"] for p in [package.get("sdist", {}),
                                           *package.get("wheels", [])] if "hash" in p})
    elif ecosystem == "pnpm":
        source = canonical(_object(package["resolution"])).decode("utf-8")
        hashes = package["resolution"].get("integrity", "").split()
    else:
        source = _text(package.get("source", "workspace"))
        hashes = ["sha256:" + package["checksum"].lower()] if package.get("checksum") else []
    return name, version, source, sorted(hashes)


def inventory(root: Path, ecosystem: str, store: Objects, cargo_metadata: dict) -> str:
    lock_path = root / LOCKS[ecosystem]
    if ecosystem == "python" and not lock_path.is_file():
        raise ValueError("missing authoritative Python lock: uv.lock; production dependencies unpinned")
    lock_bytes = lock_path.read_bytes()
    packages = _lock_packages(lock_bytes, ecosystem)
    components = []
    site = root / (".venv/Lib/site-packages" if (root / ".venv/Scripts").is_dir()
                   else ".venv/lib")
    for package in packages:
        name, version, source, hashes = _locked_fields(package, ecosystem)
        metadata: list[Path] = []
        audit_required = True
        origin = THIRD_PARTY
        provenance = None
        license_ecosystem = ecosystem
        if ecosystem == "cargo":
            matches = [p for p in cargo_metadata.get("packages", [])
                       if (p["name"], p["version"], p.get("source") or "workspace")
                       == (name, version, source)]
            metadata = sorted(Path(p["manifest_path"]) for p in matches)
            if source == "workspace" and len(matches) == 1:
                manifest = metadata[0].resolve()
                if (matches[0]["id"] in cargo_metadata.get("workspace_members", [])
                        and manifest.is_relative_to(root.resolve())):
                    origin = FIRST_PARTY
                    audit_required = False
                    provenance = _local_provenance(root, manifest, store)
                    hashes = ["sha256:" + provenance]
                    source = "workspace:" + manifest.relative_to(root.resolve()).as_posix()
        elif ecosystem == "python":
            normalized = name.replace("-", "_")
            metadata = sorted(site.glob(f"**/{normalized}-{version}.dist-info/METADATA"))
            if package["source"] in ({"editable": "."}, {"virtual": "."}):
                metadata = [root / "pyproject.toml"]
                hashes = ["sha256:" + store.put(metadata[0].read_bytes())]
                audit_required = False
                origin = FIRST_PARTY
                provenance = store.json({"manifest": "pyproject.toml", "files": {
                    "pyproject.toml": store.put(metadata[0].read_bytes()),
                }})
                license_ecosystem = "project"
        else:
            modules = root / Path(LOCKS[ecosystem]).parent / "node_modules"
            folder = f"{name.replace('/', '+')}@{version}*"
            metadata = sorted((modules / ".pnpm").glob(f"{folder}/node_modules/{name}/package.json"))
            direct = modules / name / "package.json"
            if direct.is_file():
                metadata.append(direct)
        license_evidence = None
        for path in metadata:
            if origin == FIRST_PARTY:
                break  # First-party SPDX is not evidence of a third-party license gap.
            license_evidence = _license(store, path, name, version, license_ecosystem)
            if license_evidence is not None:
                provenance = license_evidence["evidence"]
                break
        components.append({"name": name, "version": version, "source": source,
                           "hashes": hashes, "license": license_evidence,
                           "origin": origin, "provenance": provenance,
                           "audit_required": audit_required})
    components.sort(key=lambda c: (c["name"], c["version"], c["source"]))
    return store.json({"lock": store.put(lock_bytes), "components": components})


def python_requirements(root: Path) -> bytes:
    packages = _lock_packages((root / LOCKS["python"]).read_bytes(), "python")
    requirements = []
    for package in packages:
        if package["source"] in ({"editable": "."}, {"virtual": "."}):
            continue  # First-party source is bound by provenance, not a registry advisory.
        if "registry" not in package["source"]:
            raise ValueError("pip-audit requires registry-pinned packages; local/VCS coverage missing")
        name, version, _, hashes = _locked_fields(package, "python")
        if not hashes or not all(_hash_valid(h) for h in hashes):
            raise ValueError("missing pinned package integrity")
        requirements.append(f"{name}=={version}")
    if not requirements:
        raise ValueError("empty Python lock")
    return ("\n".join(sorted(set(requirements))) + "\n").encode("utf-8")


def summarize(artifact: dict, store: Objects) -> dict:
    """Re-derive a summary from the complete object graph, not report-tail labels."""
    complete = artifact.get("schema") == SCHEMA and not artifact.get("issues", ["missing issues"])
    components = findings = 0
    blocked = False
    materials = {}
    invalid = (OSError, ValueError, KeyError, TypeError, AttributeError, ImportError, RecursionError)
    try:
        provenance = read_json(store.get(artifact["provenance"]))
        source = provenance["source"]
        complete &= bool(source["git_commit"] and source["git_tree"] and type(source["dirty"]) is bool)
        materials = provenance["materials"]
        for sha in materials.values():
            store.get(sha)
        store.get(provenance["producer"])
    except invalid:
        complete = False
    for ecosystem in LOCKS:
        inv = None
        try:
            inv = read_json(store.get(artifact["inventories"][ecosystem]))
            locked = [_locked_fields(p, ecosystem)
                      for p in _lock_packages(store.get(inv["lock"]), ecosystem)]
            complete &= materials.get(LOCKS[ecosystem]) == inv["lock"]
            complete &= bool(inv["components"])
            components += len(inv["components"])
            complete &= len(inv["components"]) == len(locked)
            identities = set()
            for component in inv["components"]:
                identity = (component["name"], component["version"], component["source"])
                complete &= identity not in identities and all(s.strip() for s in identity)
                identities.add(identity)
                source = component["source"]
                if component["origin"] == FIRST_PARTY and ecosystem == "cargo":
                    source = "workspace"
                matching = [item for item in locked if item[:3] == (*identity[:2], source)]
                complete &= len(matching) == 1
                complete &= bool(re.fullmatch(r"[0-9][A-Za-z0-9.!+_-]*", component["version"]))
                complete &= bool(component["hashes"] and all(_hash_valid(h) for h in component["hashes"]))
                if component["origin"] == FIRST_PARTY:
                    local = read_json(store.get(component["provenance"]))
                    complete &= local["manifest"] in local["files"]
                    for path, sha in local["files"].items():
                        complete &= bool(path) and not path.startswith(("/", "\\"))
                        complete &= "\\" not in path and ":" not in path and ".." not in path.split("/")
                        store.get(sha)
                    manifest = tomllib.loads(store.get(local["files"][local["manifest"]]).decode())
                    package = manifest["package" if ecosystem == "cargo" else "project"]
                    complete &= (_name(package["name"]), package["version"]) == (
                        _name(component["name"]), component["version"])
                    complete &= component["audit_required"] is False
                    complete &= (
                        ecosystem == "cargo" and component["source"] == "workspace:" + local["manifest"]
                        and component["hashes"] == ["sha256:" + component["provenance"]]
                    ) or (
                        ecosystem == "python" and component["source"] in (
                            canonical({"editable": "."}).decode(), canonical({"virtual": "."}).decode(),
                        )
                        # GPT-0044: the first-party hash is the captured
                        # pyproject.toml's SHA-256, re-derived — not any hash.
                        and component["hashes"] == ["sha256:" + local["files"][local["manifest"]]]
                    )
                    continue
                complete &= component["origin"] == THIRD_PARTY and component["audit_required"] is True
                complete &= bool(matching and matching[0][3] == component["hashes"])
                if ecosystem == "cargo":
                    complete &= component["source"].startswith(("registry+", "git+"))
                elif ecosystem == "python":
                    complete &= bool(read_json(component["source"]).get("registry"))
                else:
                    complete &= bool(read_json(component["source"]).get("integrity"))
                store.get(component["provenance"])
                license_evidence = component["license"]
                if license_evidence is None:
                    complete = False
                else:
                    if license_evidence.get("text") is not None:
                        store.get(license_evidence["text"])
                    complete &= component["provenance"] == license_evidence["evidence"]
                    expression, license_file = _license_metadata(
                        store.get(license_evidence["evidence"]), component["name"],
                        component["version"], ecosystem)
                    if expression is None and license_file:
                        license_bytes = store.get(license_evidence["text"])
                        complete &= bool(license_bytes.strip())
                        expression = "LicenseRef-" + digest(license_bytes)
                    complete &= expression is not None and expression == license_evidence["expression"]
        except invalid:
            complete = False
        try:
            scan = read_json(store.get(artifact["scans"][ecosystem]))
            stdout = store.get(scan["stdout"])
            report = scan_report(ecosystem, stdout, scan["exit_code"])
            findings += report["total"]
            blocked |= report["status"] == BLOCKED
            complete &= report["status"] == VERIFIED
            store.get(scan["stderr"])
            store.get(scan["tool"])
            complete &= bool(scan["command"].strip() and inv is not None
                             and scan["input"] == inv["lock"])
            if ecosystem == "python" and inv is not None:
                scanned = {(_name(p["name"]), p["version"])
                           for p in read_json(stdout)["dependencies"]}
                complete &= {(_name(p["name"]), p["version"])
                             for p in inv["components"] if p["audit_required"]} == scanned
        except invalid:
            complete = False
    status = BLOCKED if blocked else VERIFIED if complete else NOT_VERIFIED
    return {"status": status, "component_count": components, "vulnerability_count": findings}


def produce(root: Path, store: Objects, source: dict, cargo_metadata: dict,
            scans: dict, materials: dict, issues: list[str]) -> dict:
    inventories = {}
    issues = list(issues)
    for ecosystem in LOCKS:
        try:
            inventories[ecosystem] = inventory(root, ecosystem, store, cargo_metadata)
        except (OSError, ValueError, KeyError, TypeError, AttributeError, ImportError) as exc:
            inventories[ecosystem] = None
            detail = exc.strerror if isinstance(exc, OSError) else str(exc)
            issues.append(f"{ecosystem} inventory: {type(exc).__name__}: {detail}")
    # Detect inputs that changed while scanners or metadata collectors were running.
    for path, sha in materials.items():
        try:
            if digest((root / path).read_bytes()) != sha:
                issues.append(f"input changed during scan: {path}")
        except OSError:
            issues.append(f"input unavailable after scan: {path}")
    provenance = store.json({"source": source, "materials": materials,
                             "producer": store.put(Path(__file__).read_bytes())})
    artifact = {"schema": SCHEMA, "inventories": inventories, "scans": scans,
                "provenance": provenance, "issues": sorted(set(issues))}
    return {"sha256": store.json(artifact), "summary": summarize(artifact, store)}
