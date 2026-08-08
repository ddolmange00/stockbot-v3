from __future__ import annotations

import json
from datetime import datetime

from trade.infra.runtime.runtime_manifest import (
    DESIRED_RUNNING,
    DESIRED_STOPPED,
    RuntimeIdentity,
    mark_runtime_stopped,
    read_runtime_manifest,
    write_runtime_running,
)

_IDENTITY = RuntimeIdentity(
    code_digest="code-a", config_digest="config-a", schema_digest="schema-a",
    dependency_digest="deps-a", strategy_roster_digest="roster-a",
)


def test_process_started_at_utc_reads_os_identity(monkeypatch):
    from subprocess import CompletedProcess

    from trade.infra.runtime import runtime_manifest as mod

    monkeypatch.setattr(
        mod.subprocess,
        "run",
        lambda *_args, **_kwargs: CompletedProcess(
            args=[], returncode=0, stdout="Tue Jul 21 11:00:00 2026\n", stderr=""
        ),
    )

    value = mod.process_started_at_utc(123)
    assert value is not None
    assert datetime.fromisoformat(value).tzinfo is not None


def test_runtime_manifest_roundtrip_and_generation_is_monotonic(tmp_path):
    first = write_runtime_running(
        tmp_path,
        mode="shadow",
        boot_id="boot-a",
        pid=123,
        process_started_at_utc="2026-07-21T00:00:00+00:00",
        expected_loops=("observe",),
        expected_threads=("scan", "surface-export"),
        identity=_IDENTITY,
    )
    second = write_runtime_running(
        tmp_path,
        mode="shadow",
        boot_id="boot-b",
        pid=456,
        process_started_at_utc="2026-07-21T01:00:00+00:00",
        expected_loops=("observe",),
        expected_threads=("scan",),
        identity=_IDENTITY,
    )

    assert first.desired_state == DESIRED_RUNNING
    assert second.generation == first.generation + 1
    assert read_runtime_manifest(tmp_path) == second
    assert second.to_dict()["identity"] == {
        "code_digest": "code-a", "config_digest": "config-a",
        "schema_digest": "schema-a", "dependency_digest": "deps-a",
        "strategy_roster_digest": "roster-a",
    }


def test_clean_stop_only_updates_matching_boot(tmp_path):
    running = write_runtime_running(
        tmp_path,
        mode="shadow",
        boot_id="boot-a",
        pid=123,
        process_started_at_utc="2026-07-21T00:00:00+00:00",
        expected_loops=("observe",),
        expected_threads=("scan",),
        identity=_IDENTITY,
    )

    assert mark_runtime_stopped(tmp_path, boot_id="other") is None
    assert read_runtime_manifest(tmp_path) == running
    stopped = mark_runtime_stopped(tmp_path, boot_id="boot-a")
    assert stopped is not None
    assert stopped.desired_state == DESIRED_STOPPED
    assert stopped.generation == running.generation


def test_corrupt_manifest_is_not_treated_as_stopped(tmp_path):
    (tmp_path / "active_runtime.json").write_text("{broken", encoding="utf-8")
    assert read_runtime_manifest(tmp_path) is None


def test_schema_rejects_missing_process_identity(tmp_path):
    (tmp_path / "active_runtime.json").write_text(
        json.dumps({"schema": "active_runtime.v1", "mode": "shadow"}), encoding="utf-8"
    )
    assert read_runtime_manifest(tmp_path) is None
