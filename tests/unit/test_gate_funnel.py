"""SH-3.6 1단계 계측 단위 테스트 — 카운트 정확성 + fail-soft 불변식.

가짜 후보 행(런타임 없이 구조적 타입만 맞춘 stub)으로 tally 를 검증한다. 계측이 틀리면 r 이 틀리고
r 이 틀리면 √n 환산이 통째로 틀리므로(plan.md SH-3.6), 이 테스트가 그 1차 방어선이다.
"""
from __future__ import annotations

from dataclasses import dataclass

import pytest

from stockbot.learning.gate_funnel import (
    FUNNEL_STAGE_ACTIVATION,
    FUNNEL_STAGE_ENTRY_CONFIRM,
    FUNNEL_STAGE_ENTRY_GATE,
    GateFunnelLedger,
    GateFunnelTally,
    parse_funnel_record,
    record_entry_funnel,
    tally_activation,
    tally_entry_confirm,
    tally_entry_gate,
)
from stockbot.shared.paths import gate_funnel_log_path
from stockbot.shared.utils.log_partition import dated_log_partition_paths


@dataclass(frozen=True)
class _Eval:
    """EntryEvalRow 의 계측이 읽는 부분집합(구조적 타입 — 런타임 import 0)."""

    activated: bool
    unmet: tuple[str, ...] = ()
    entry_confirm_hold: str | None = None


@dataclass(frozen=True)
class _Sub:
    """EntrySubmissionRow 의 계측이 읽는 부분집합."""

    submitted: bool
    action: str = "REJECT"
    reason: str = "rr_too_low"


def _read_rows(base_dir):
    base = gate_funnel_log_path(base_dir)
    rows = []
    for path in dated_log_partition_paths(base_dir, base.stem):
        with path.open(encoding="utf-8") as fh:
            rows.extend(parse_funnel_record(__import__("json").loads(line)) for line in fh if line.strip())
    return rows


def test_tally_activation_counts_rows_and_attributes_each_unmet_condition():
    evals = [
        _Eval(activated=True),
        _Eval(activated=True),
        _Eval(activated=False, unmet=("rvol_confirm",)),
        # 한 후보가 두 조건에 동시 미충족 — 사유 합(3) > 탈락 행 수(2)가 되는 것이 정상이다.
        _Eval(activated=False, unmet=("rvol_confirm", "vwap_control")),
    ]
    t = tally_activation(evals)
    assert t.stage == FUNNEL_STAGE_ACTIVATION
    assert (t.entered, t.passed, t.denied_rows) == (4, 2, 2)
    assert t.denied == {"rvol_confirm": 2, "vwap_control": 1}
    assert sum(t.denied.values()) > t.denied_rows  # 계약 4(귀속 전용) 고정


def test_tally_entry_confirm_counts_hold_reasons_and_treats_none_as_pass():
    evals = [
        _Eval(activated=True, entry_confirm_hold=None),
        _Eval(activated=True, entry_confirm_hold="hold_rvol_below_min"),
        _Eval(activated=False, entry_confirm_hold="hold_rvol_below_min"),
        _Eval(activated=True, entry_confirm_hold="hold_vi_active"),
    ]
    t = tally_entry_confirm(evals)
    assert t.stage == FUNNEL_STAGE_ENTRY_CONFIRM
    assert (t.entered, t.passed) == (4, 1)
    assert t.denied == {"hold_rvol_below_min": 2, "hold_vi_active": 1}


def test_tally_entry_gate_keys_reasons_by_action_and_reason():
    subs = [
        _Sub(submitted=True, action="ENTER_NOW", reason=""),
        _Sub(submitted=False, action="BLOCK", reason="rr_below_absolute_min"),
        _Sub(submitted=False, action="REJECT", reason="not_sizable: allocator_budget_exhausted"),
        _Sub(submitted=False, action="REJECT", reason="not_sizable: allocator_budget_exhausted"),
    ]
    t = tally_entry_gate(subs)
    assert t.stage == FUNNEL_STAGE_ENTRY_GATE
    assert (t.entered, t.passed) == (4, 1)
    assert t.denied == {
        "BLOCK:rr_below_absolute_min": 1,
        "REJECT:not_sizable: allocator_budget_exhausted": 2,
    }


def test_tally_rejects_impossible_counts():
    """passed > entered 는 계측 버그다 — 조용히 흘리지 않고 fail-loud."""
    with pytest.raises(ValueError):
        GateFunnelTally(FUNNEL_STAGE_ACTIVATION, entered=1, passed=2)
    with pytest.raises(ValueError):
        GateFunnelTally("no_such_stage", entered=1, passed=1)


def test_ledger_appends_one_row_per_stage_and_roundtrips(tmp_path):
    ledger = GateFunnelLedger(tmp_path)
    evals = [
        _Eval(activated=True, entry_confirm_hold=None),
        _Eval(activated=False, unmet=("orb_hold",), entry_confirm_hold="hold_vi_active"),
    ]
    subs = [_Sub(submitted=True, action="ENTER_NOW", reason=""), _Sub(submitted=False)]
    written = record_entry_funnel(
        ledger, evals=evals, submissions=subs,
        trading_date="2026-09-13", source="order", run_id="paper-abc",
    )
    assert written == 3
    rows = _read_rows(tmp_path)
    by_stage = {r.tally.stage: r for r in rows}
    assert set(by_stage) == {
        FUNNEL_STAGE_ACTIVATION, FUNNEL_STAGE_ENTRY_CONFIRM, FUNNEL_STAGE_ENTRY_GATE,
    }
    assert by_stage[FUNNEL_STAGE_ACTIVATION].tally.entered == 2
    assert by_stage[FUNNEL_STAGE_ACTIVATION].tally.passed == 1
    assert by_stage[FUNNEL_STAGE_ENTRY_CONFIRM].tally.denied == {"hold_vi_active": 1}
    assert by_stage[FUNNEL_STAGE_ENTRY_GATE].tally.passed == 1
    assert all(r.trading_date == "2026-09-13" and r.source == "order" for r in rows)
    assert all(r.run_id == "paper-abc" and r.write_failures_before == 0 for r in rows)


def test_observe_pass_omits_entry_gate_stage(tmp_path):
    """관측 pass 는 주문 경로가 없다 — entry_gate 를 0 으로 날조하지 않고 아예 싣지 않는다."""
    ledger = GateFunnelLedger(tmp_path)
    written = record_entry_funnel(
        ledger, evals=[_Eval(activated=True)], submissions=None,
        trading_date="2026-09-13", source="observe",
    )
    assert written == 2
    assert {r.tally.stage for r in _read_rows(tmp_path)} == {
        FUNNEL_STAGE_ACTIVATION, FUNNEL_STAGE_ENTRY_CONFIRM,
    }


def test_empty_pass_writes_nothing(tmp_path):
    """후보 0인 틱이 정규장 대부분이다 — 그대로 쓰면 원장이 r 이 아니라 틱 수로 찬다."""
    ledger = GateFunnelLedger(tmp_path)
    assert record_entry_funnel(
        ledger, evals=[], submissions=[], trading_date="2026-09-13", source="order",
    ) == 0
    assert _read_rows(tmp_path) == []


def test_write_failure_is_swallowed_and_surfaced_in_the_next_row(tmp_path, monkeypatch):
    """기록 실패가 매매 pass 로 전파되면 안 되고, 유실은 다음 행이 들고 다녀야 한다(§3-O② 거짓 정상 금지)."""
    ledger = GateFunnelLedger(tmp_path)
    calls = {"n": 0}
    real = __import__("stockbot.learning.gate_funnel", fromlist=["append_dated_jsonl"]).append_dated_jsonl

    def flaky(base_log, record):
        calls["n"] += 1
        if calls["n"] == 1:
            raise OSError("disk full")
        return real(base_log, record)

    monkeypatch.setattr("stockbot.learning.gate_funnel.append_dated_jsonl", flaky)
    written = record_entry_funnel(
        ledger, evals=[_Eval(activated=True)], submissions=[_Sub(submitted=True, action="ENTER_NOW")],
        trading_date="2026-09-13", source="order",
    )
    assert written == 2  # 3건 중 1건 유실, 예외 전파 0
    assert ledger.write_failures == 1
    rows = _read_rows(tmp_path)
    assert all(r.write_failures_before == 1 for r in rows)


def test_none_ledger_is_a_no_op():
    """미배선 런타임(테스트 hand-build rt)에서 계측은 완전 무동작이어야 한다(byte-identical)."""
    assert record_entry_funnel(
        None, evals=[_Eval(activated=True)], submissions=None,
        trading_date="2026-09-13", source="order",
    ) == 0


def test_required_edge_increase_matches_plan_table():
    """plan.md SH-3.6 의 √n 표(r=0.5 → +41.4%)와 스크립트 산식이 같은지 고정."""
    from scripts.report_gate_funnel import required_edge_increase

    assert required_edge_increase(0.5) == pytest.approx(0.4142, abs=1e-4)
    assert required_edge_increase(0.9) == pytest.approx(0.0541, abs=1e-4)
    assert required_edge_increase(0.2) == pytest.approx(1.2361, abs=1e-4)
    assert required_edge_increase(0.0) is None
