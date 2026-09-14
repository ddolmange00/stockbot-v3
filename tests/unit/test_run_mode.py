"""Tests for the 5D run-mode partition firewall (trade/infra/runtime/run_mode.py).

The firewall is the structural guard against the V2 contamination failure
(live + counterfactual writers sharing a partition). These tests pin every
branch of the boot guard and the mode-stamped run_id round-trip.
"""
from __future__ import annotations

import json
import os

import pytest

from stockbot.app.runtime.run_mode import (
    SENTINEL_NAME,
    ModePartitionGuard,
    RunMode,
    RunModeError,
    make_run_id,
    mode_of_run_id,
    parse_mode,
    resolve_partition,
)
from stockbot.shared.utils.atomic_json import write_json

NOW = "2026-05-29T03:15:00+00:00"


# --- parse_mode -------------------------------------------------------------

def test_parse_mode_known():
    assert parse_mode("paper") is RunMode.PAPER
    assert parse_mode("COUNTERFACTUAL") is RunMode.COUNTERFACTUAL
    assert parse_mode("  Paper ") is RunMode.PAPER


@pytest.mark.parametrize("bad", ["", "   ", "prod", "shadow", "papers"])
def test_parse_mode_unknown_fail_closed(bad):
    with pytest.raises(RunModeError):
        parse_mode(bad)


# --- run_id stamp / parse ---------------------------------------------------

def test_run_id_roundtrip():
    rid = make_run_id(RunMode.PAPER, "20260529T031500Z", "a1b2")
    assert rid == "paper-20260529T031500Z-a1b2"
    assert mode_of_run_id(rid) is RunMode.PAPER


def test_run_id_counterfactual_roundtrip():
    rid = make_run_id(RunMode.COUNTERFACTUAL, "20260529T031500Z", "x9")
    assert mode_of_run_id(rid) is RunMode.COUNTERFACTUAL


@pytest.mark.parametrize("stamp,nonce", [("", "n"), ("s", ""), ("  ", "n"), ("-bad", "n")])
def test_make_run_id_rejects_bad_parts(stamp, nonce):
    with pytest.raises(RunModeError):
        make_run_id(RunMode.PAPER, stamp, nonce)


@pytest.mark.parametrize("bad", ["", "nostamp", "-leading", "PAPER-x-y", "unknownmode-x-y"])
def test_mode_of_run_id_fail_closed(bad):
    with pytest.raises(RunModeError):
        mode_of_run_id(bad)


# --- partition resolution ---------------------------------------------------

def test_resolve_partition_disjoint(tmp_path):
    state_root = tmp_path / "state"
    log_root = tmp_path / "logs"
    paper = resolve_partition(RunMode.PAPER, state_root=state_root, log_root=log_root)
    cf = resolve_partition(RunMode.COUNTERFACTUAL, state_root=state_root, log_root=log_root)
    assert paper.state_dir == state_root / "paper"
    assert paper.log_dir == log_root / "paper"
    assert cf.state_dir == state_root / "counterfactual"
    # disjoint subtrees: no shared leaf dir
    assert paper.state_dir != cf.state_dir
    assert paper.log_dir != cf.log_dir


# --- ModePartitionGuard.secure ---------------------------------------------

def _partition(tmp_path, mode):
    return resolve_partition(mode, state_root=tmp_path / "state", log_root=tmp_path / "logs")


def test_secure_fresh_creates_sentinels(tmp_path):
    part = _partition(tmp_path, RunMode.PAPER)
    ModePartitionGuard.secure(part, now_iso=NOW)
    for d in (part.state_dir, part.log_dir):
        sentinel = d / SENTINEL_NAME
        assert sentinel.exists()
        assert json.loads(sentinel.read_text(encoding="utf-8"))["mode"] == "paper"


def test_secure_idempotent_matching_mode(tmp_path):
    part = _partition(tmp_path, RunMode.PAPER)
    ModePartitionGuard.secure(part, now_iso=NOW)
    # second boot of same mode must succeed (no-op)
    ModePartitionGuard.secure(part, now_iso="2026-05-30T00:00:00+00:00")


def test_secure_cross_mode_refused(tmp_path):
    paper = _partition(tmp_path, RunMode.PAPER)
    ModePartitionGuard.secure(paper, now_iso=NOW)
    # same physical roots, opened as counterfactual -> different subdir, so OK
    cf = _partition(tmp_path, RunMode.COUNTERFACTUAL)
    ModePartitionGuard.secure(cf, now_iso=NOW)
    # but forcing counterfactual onto paper's directory must be refused
    from stockbot.app.runtime.run_mode import ModePartition
    spoof = ModePartition(
        mode=RunMode.COUNTERFACTUAL,
        state_dir=paper.state_dir,
        log_dir=paper.log_dir,
    )
    with pytest.raises(RunModeError):
        ModePartitionGuard.secure(spoof, now_iso=NOW)


def test_secure_unmarked_nonempty_refused(tmp_path):
    part = _partition(tmp_path, RunMode.PAPER)
    part.state_dir.mkdir(parents=True)
    # pre-existing unmarked data (no sentinel) -> cannot prove ownership
    write_json(part.state_dir / "stale.json", {"foo": 1})
    with pytest.raises(RunModeError):
        ModePartitionGuard.secure(part, now_iso=NOW)


def test_secure_unmarked_empty_adopts(tmp_path):
    part = _partition(tmp_path, RunMode.PAPER)
    part.state_dir.mkdir(parents=True)
    part.log_dir.mkdir(parents=True)
    # empty pre-existing dirs are adoptable
    ModePartitionGuard.secure(part, now_iso=NOW)
    assert (part.state_dir / SENTINEL_NAME).exists()


def test_secure_corrupt_sentinel_fail_closed(tmp_path):
    part = _partition(tmp_path, RunMode.PAPER)
    part.state_dir.mkdir(parents=True)
    (part.state_dir / SENTINEL_NAME).write_text("{not valid json")
    with pytest.raises(RunModeError):
        ModePartitionGuard.secure(part, now_iso=NOW)


def test_secure_sentinel_missing_mode_field(tmp_path):
    part = _partition(tmp_path, RunMode.PAPER)
    part.state_dir.mkdir(parents=True)
    write_json(part.state_dir / SENTINEL_NAME, {"secured_at": NOW})
    with pytest.raises(RunModeError):
        ModePartitionGuard.secure(part, now_iso=NOW)


@pytest.mark.skipif(os.name == "nt", reason="requires POSIX symlink creation")
def test_secure_symlinked_partition_dir_refused(tmp_path):
    # A symlinked partition dir could redirect one mode into another's tree.
    real = tmp_path / "elsewhere_paper"
    real.mkdir()
    part = _partition(tmp_path, RunMode.COUNTERFACTUAL)
    part.state_dir.parent.mkdir(parents=True)
    part.state_dir.symlink_to(real, target_is_directory=True)
    with pytest.raises(RunModeError):
        ModePartitionGuard.secure(part, now_iso=NOW)


@pytest.mark.skipif(os.name == "nt", reason="requires POSIX symlink creation")
def test_secure_symlinked_sentinel_refused(tmp_path):
    part = _partition(tmp_path, RunMode.PAPER)
    part.state_dir.mkdir(parents=True)
    target = tmp_path / "evil_sentinel.json"
    write_json(target, {"mode": "counterfactual"})
    (part.state_dir / SENTINEL_NAME).symlink_to(target)
    with pytest.raises(RunModeError):
        ModePartitionGuard.secure(part, now_iso=NOW)


def test_secure_path_is_file_refused(tmp_path):
    part = _partition(tmp_path, RunMode.PAPER)
    part.state_dir.parent.mkdir(parents=True)
    part.state_dir.write_text("i am a file, not a dir")
    with pytest.raises(RunModeError):
        ModePartitionGuard.secure(part, now_iso=NOW)


# --- assert_run_id_mode -----------------------------------------------------

def test_assert_run_id_mode_match():
    rid = make_run_id(RunMode.PAPER, "20260529T031500Z", "a1")
    ModePartitionGuard.assert_run_id_mode(rid, RunMode.PAPER)  # no raise


def test_assert_run_id_mode_cross_mode_refused():
    rid = make_run_id(RunMode.COUNTERFACTUAL, "20260529T031500Z", "a1")
    with pytest.raises(RunModeError):
        ModePartitionGuard.assert_run_id_mode(rid, RunMode.PAPER)


def test_assert_run_id_mode_unstamped_refused():
    with pytest.raises(RunModeError):
        ModePartitionGuard.assert_run_id_mode("bare-id", RunMode.PAPER)
