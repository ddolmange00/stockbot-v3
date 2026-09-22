"""Authoritative Rust pins -> existing Python GC path, offline and temp roots only."""

from __future__ import annotations

import argparse
import json
import sys
import time
from pathlib import Path

import pytest
import stockcore

_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(_ROOT / "python"))

from stockbot_io.manifest import (  # noqa: E402
    QUARANTINE_RETAIN_NS,
    add_gc_arguments,
    run_partition_gc,
)

PARTITION = "market=KR/tf=D1/period=2026-09"
FIXTURE = _ROOT / "rust/stock-runtime/tests/fixtures/lake_pin_evidence.json"


@pytest.fixture
def evidence():
    return json.loads(FIXTURE.read_text(encoding="utf-8"))


@pytest.fixture
def lake(tmp_path):
    root = tmp_path / "lake"
    for generation in range(1, 4):
        row = {
            "instrument_id": "KR-000000001",
            "market": "KR",
            "ts_ns": 20_715 * 86_400 * 10**9,
            "open": 100,
            "high": 110,
            "low": 90,
            "close": 100 + generation,
            "price_scale": 0,
            "volume": 10,
            "turnover": 1000,
            "pit_available_at_ns": 20_716 * 86_400 * 10**9,
            "quality": "HEALTHY",
            "source_id": "offline-fixture",
            "revision": generation,
        }
        summary = stockcore.lake_commit_bars(
            str(root),
            "KR",
            "D1",
            "2026-09-19",
            [row],
            writer_id="test-pins",
            source_revisions=[f"offline:{generation}"],
            expected_prev=generation - 1,
        )
        assert summary["generation"] == generation
    return root


def generations(root):
    return sorted(path.name for path in (root / "bars" / PARTITION).glob("gen-*"))


def gc(root, evidence_path, binding, **kwargs):
    return run_partition_gc(
        root,
        "bars",
        PARTITION,
        label="offline-pins-test",
        grace_ns=60 * 10**9,
        now_ns=time.time_ns() + 2 * 86_400 * 10**9,
        pin_registry=kwargs.pop("pin_registry", None),
        pin_binding_sha256=binding,
        pin_evidence=evidence_path,
        **kwargs,
    )


def checkpoint(root, evidence):
    return stockcore.lake_pins(str(root), json.dumps(evidence))[1]


def test_produced_v1_is_accepted_by_gc_and_verifiable(evidence, lake, tmp_path):
    encoded = json.dumps(evidence)
    pins, binding = stockcore.lake_pins(str(lake), encoded)
    assert json.loads(pins) == {
        "schema_version": "lake_pins.v1",
        "entries": [{"dataset": "bars", "partition": PARTITION, "pinned_generations": [1]}],
    }
    source = tmp_path / "evidence.json"
    source.write_text(encoded, encoding="utf-8")
    path = tmp_path / "pins.json"
    for forged in [
        pins.replace("[1]", "[]"),
        pins.replace("lake_pins.v1", "lake_pins.v2"),
        pins.replace('"entries"', '"typo"'),
        pins + "\n",
    ]:
        path.write_text(forged, encoding="utf-8")
        assert gc(lake, source, binding, pin_registry=path)["skipped"] == "registry_invalid"
        assert generations(lake) == ["gen-1", "gen-2", "gen-3"]
    path.write_text(pins, encoding="utf-8")
    assert gc(lake, source, binding, pin_registry=path)["retained_pinned"] == [1]


def test_machine_evidence_drives_real_retention_without_operator_pin_file(lake, evidence, tmp_path):
    path = tmp_path / "evidence.json"
    path.write_text(json.dumps(evidence), encoding="utf-8")
    binding = checkpoint(lake, evidence)
    report = gc(lake, path, binding)
    assert report["pinned"] == [1]
    assert report["retained_pinned"] == [1]
    assert report["collected"] == [2]
    assert report["current"] == 3
    assert report["pin_binding_sha256"] == checkpoint(lake, evidence)
    assert generations(lake) == ["gen-1", "gen-3"]
    assert stockcore.lake_read_bars(str(lake), "KR", "D1", "2026-09-19")["generation"] == 3


@pytest.mark.parametrize("bad", ["empty", "legacy", "schema", "field", "malformed", "missing"])
def test_invalid_evidence_preserves_every_generation(lake, evidence, tmp_path, bad):
    binding = checkpoint(lake, evidence)
    path = tmp_path / "evidence.json"
    if bad == "empty":
        evidence["trials"] = []
    elif bad == "legacy":
        evidence["trials"][0]["data_generations"] = ["gen-bars-1"]
    elif bad == "schema":
        evidence["schema_version"] = "lake_pin_evidence.v2"
    elif bad == "field":
        evidence["typo"] = []
    if bad != "missing":
        path.write_text("{" if bad == "malformed" else json.dumps(evidence), encoding="utf-8")
    report = gc(lake, path, binding)
    assert report["skipped"] == "registry_invalid"
    assert report["error"]
    assert generations(lake) == ["gen-1", "gen-2", "gen-3"]


def test_unknown_partition_is_preserved_and_evidence_is_reloaded(lake, evidence, tmp_path):
    path = tmp_path / "evidence.json"
    evidence["trials"][0]["data_generations"][0] = evidence["trials"][0]["data_generations"][
        0
    ].replace("market=KR", "market=US")
    path.write_text(json.dumps(evidence), encoding="utf-8")
    old_binding = checkpoint(lake, evidence)
    assert gc(lake, path, old_binding)["skipped"] == "no_pin_entry"
    assert generations(lake) == ["gen-1", "gen-2", "gen-3"]
    # Same path, newer authoritative snapshot; no cached empty/missing pins.
    path.write_text(FIXTURE.read_text(encoding="utf-8"), encoding="utf-8")
    assert gc(lake, path, old_binding)["skipped"] == "registry_invalid"
    assert generations(lake) == ["gen-1", "gen-2", "gen-3"]
    current = json.loads(path.read_text(encoding="utf-8"))
    assert gc(lake, path, checkpoint(lake, current))["retained_pinned"] == [1]


def test_pin_export_needs_separate_authority_and_no_fallback_can_delete(lake, tmp_path):
    parser = argparse.ArgumentParser()
    add_gc_arguments(parser)
    assert parser.parse_args(["--pin-evidence", "authority.json"]).pin_evidence == "authority.json"
    parsed = parser.parse_args(["--pin-evidence", "bad.json", "--pin-registry", "pins.json"])
    assert parsed.pin_binding_sha256 is None
    pins = tmp_path / "pins.json"
    pins.write_text(
        json.dumps(
            {
                "schema_version": "lake_pins.v1",
                "entries": [
                    {"dataset": "bars", "partition": PARTITION, "pinned_generations": []},
                ],
            }
        ),
        encoding="utf-8",
    )
    report = run_partition_gc(
        lake,
        "bars",
        PARTITION,
        label="offline-test",
        grace_ns=60 * 10**9,
        now_ns=time.time_ns() + 2 * 86_400 * 10**9,
        pin_registry=pins,
        pin_evidence=tmp_path / "missing.json",
    )
    assert report["skipped"] == "no_pin_authority"
    assert generations(lake) == ["gen-1", "gen-2", "gen-3"]


@pytest.mark.parametrize("change", ["stale", "tamper", "foreign_root", "missing_binding"])
def test_checkpoint_is_independent_of_supplied_file(lake, evidence, tmp_path, change):
    binding = checkpoint(lake, evidence)
    path = tmp_path / "evidence.json"
    if change == "stale":
        newer = json.loads(json.dumps(evidence))
        newer["trials"][0]["feature_revision"] = "new-feature"
        binding = checkpoint(lake, newer)
    elif change == "tamper":
        evidence["trials"][0]["feature_revision"] = "tampered"
    elif change == "foreign_root":
        foreign = tmp_path / "foreign-lake"
        foreign.mkdir()
        binding = checkpoint(foreign, evidence)
    else:
        binding = None
    path.write_text(json.dumps(evidence), encoding="utf-8")
    report = gc(lake, path, binding)
    expected = "no_pin_authority" if change == "missing_binding" else "registry_invalid"
    assert report["skipped"] == expected
    assert generations(lake) == ["gen-1", "gen-2", "gen-3"]


def test_missing_partition_does_not_create_a_directory(lake, evidence):
    encoded = json.dumps(evidence)
    partition = "market=KR/tf=D1/period=1999-01"
    report = stockcore.lake_gc(
        str(lake),
        "bars",
        partition,
        grace_ns=60 * 10**9,
        quarantine_grace_ns=60 * 10**9,
        now_ns=time.time_ns(),
        evidence_json=encoded,
        binding_sha256=checkpoint(lake, evidence),
    )
    assert report == {"skipped": "no_pin_entry"}
    assert not (lake / "bars" / partition).exists()


def test_authority_db_replaces_the_operator_file_and_never_merges_with_it(lake, evidence, tmp_path, monkeypatch):
    """`--pin-authority-db` 경로: Rust 가 **한 호출**로 판정·수거까지 끝낸다.

    `stockcore.lake_gc_from_authority` 는 설치된 확장에 아직 없을 수 있다(maturin 재빌드 전).
    여기서는 그 자리에 **runtime.sqlite 를 잠그고 읽었다고 가정한 대역**을 놓되, 수거 자체는
    진짜 `stockcore.lake_gc` 에 넘겨 Python 게이트 배선과 반환 계약을 검증한다 — 잠금·스냅샷·
    pin 생산은 Rust 골든(`golden_research_sqlite`·`golden_lake_pins`)이 소유한다.

    Python 이 증거·binding 을 더는 손에 쥐지 않는다는 점이 이 경로의 계약이다: 인자는
    데이터베이스 경로 하나이고, 스냅샷과 삭제 사이에 파이썬 줄이 없다.
    """

    db = tmp_path / "runtime.sqlite"
    db.write_bytes(b"")
    encoded = json.dumps(evidence)
    calls = []

    def authority(root, dataset, partition, *, runtime_db, grace_ns, quarantine_grace_ns, now_ns):
        calls.append((root, dataset, partition, runtime_db, grace_ns, quarantine_grace_ns))
        return stockcore.lake_gc(
            root,
            dataset,
            partition,
            grace_ns=grace_ns,
            quarantine_grace_ns=quarantine_grace_ns,
            now_ns=now_ns,
            evidence_json=encoded,
            binding_sha256=checkpoint(Path(root), evidence),
        )

    monkeypatch.setattr(stockcore, "lake_gc_from_authority", authority, raising=False)
    report = run_partition_gc(
        lake,
        "bars",
        PARTITION,
        label="offline-authority-test",
        grace_ns=60 * 10**9,
        now_ns=time.time_ns() + 2 * 86_400 * 10**9,
        pin_registry=None,
        pin_authority_db=db,
    )
    assert calls == [
        (str(lake), "bars", PARTITION, str(db), 60 * 10**9, QUARANTINE_RETAIN_NS)
    ]
    assert report["retained_pinned"] == [1]
    assert report["collected"] == [2]
    assert generations(lake) == ["gen-1", "gen-3"]

    # 두 출처를 동시에 받으면 어느 쪽이 현재인지 알 수 없다 — 보존한다.
    source = tmp_path / "evidence.json"
    source.write_text(encoded, encoding="utf-8")
    conflict = run_partition_gc(
        lake,
        "bars",
        PARTITION,
        label="offline-authority-test",
        grace_ns=60 * 10**9,
        now_ns=time.time_ns() + 2 * 86_400 * 10**9,
        pin_registry=None,
        pin_evidence=source,
        pin_binding_sha256=checkpoint(lake, evidence),
        pin_authority_db=db,
    )
    assert conflict == {"skipped": "pin_authority_conflict"}
    assert generations(lake) == ["gen-1", "gen-3"]


@pytest.mark.parametrize(
    "failure, expected",
    [
        # 증거가 pin 이 되지 않는다(문서 무효·빈 권위) = 보존하고 이유를 남긴다.
        (ValueError("bad evidence"), {"skipped": "registry_invalid"}),
        # 파일을 못 열었거나 잠금을 못 잡았거나 lake 가 거부했다 = 커밋은 그대로 두고 기록만.
        (RuntimeError("no such file"), {"error": "RuntimeError: no such file"}),
    ],
)
def test_authority_db_failures_preserve_every_generation(lake, tmp_path, monkeypatch, failure, expected):
    def authority(root, dataset, partition, **kwargs):
        raise failure

    monkeypatch.setattr(stockcore, "lake_gc_from_authority", authority, raising=False)
    report = run_partition_gc(
        lake,
        "bars",
        PARTITION,
        label="offline-authority-test",
        grace_ns=60 * 10**9,
        now_ns=time.time_ns() + 2 * 86_400 * 10**9,
        pin_registry=None,
        pin_authority_db=tmp_path / "runtime.sqlite",
    )
    for key, value in expected.items():
        assert report[key] == value
    assert report.get("error")
    assert generations(lake) == ["gen-1", "gen-2", "gen-3"]


def test_gc_gate_refuses_when_evidence_is_absent(lake, tmp_path, monkeypatch):
    """증거가 없으면 GC 도 없다 — 어떤 경로로 없든."""

    parser = argparse.ArgumentParser()
    add_gc_arguments(parser)
    assert parser.parse_args([]).pin_authority_db is None
    assert parser.parse_args(["--pin-authority-db", "runtime.sqlite"]).pin_authority_db == "runtime.sqlite"

    def gate(**kwargs):
        return run_partition_gc(
            lake,
            "bars",
            PARTITION,
            label="offline-absent-test",
            grace_ns=60 * 10**9,
            now_ns=time.time_ns() + 2 * 86_400 * 10**9,
            **kwargs,
        )

    assert gate(pin_registry=None) == {"skipped": "no_pin_registry"}
    # 권위가 그 partition 을 모르면 수거 0 이고, 그 사실이 보존 이유로 올라온다.
    monkeypatch.setattr(
        stockcore,
        "lake_gc_from_authority",
        lambda *args, **kwargs: {"skipped": "no_pin_entry"},
        raising=False,
    )
    assert gate(pin_registry=None, pin_authority_db=tmp_path / "runtime.sqlite") == {
        "skipped": "no_pin_entry"
    }
    # 확장이 아직 이 함수를 갖고 있지 않으면 다른 pin 출처로 물러서지 않고 멈춘다.
    monkeypatch.delattr(stockcore, "lake_gc_from_authority", raising=False)
    assert gate(pin_registry=None, pin_authority_db=tmp_path / "runtime.sqlite") == {
        "skipped": "pin_authority_unavailable"
    }
    assert generations(lake) == ["gen-1", "gen-2", "gen-3"]
