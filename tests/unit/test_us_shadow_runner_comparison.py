from __future__ import annotations

import json
from datetime import UTC, datetime

from stockbot.app.us_shadow_approval import (
    UsAnalysisIdentity,
    UsShadowApprovalGate,
    UsShadowApprovalIdentity,
    UsShadowComparisonGate,
    publish_us_shadow_approval,
)
from stockbot.app.us_shadow_runner import UsShadowComparisonRuntime, run_tick
from stockbot.execution.us_shadow_book import UsShadowBook, us_manage_params
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.position.models import ManageParams
from stockbot.scenario.us_scenario import UsShadowSizing
from stockbot.shared.contracts.candidate_schema import parse_candidate_file
from stockbot.shared.contracts.shadow_comparison import ShadowComparisonArm
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.env_loader import Settings
from stockbot.strategies.us_catalog import match_seed
from tests.unit.test_us_shadow_book import (
    TestRunTick,
    _pin_usdkrw,  # noqa: F401  (autouse 픽스처 재사용)
)


def test_selected_and_baseline_share_one_quote_and_comparison_failure_is_isolated(
    tmp_path, monkeypatch,
) -> None:
    now = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)
    doc = TestRunTick()._candidate_doc("2026-07-10")
    us_observe = tmp_path / "us-observe"
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    candidate = parse_candidate_file(doc).candidates[0]
    seed = match_seed(candidate.candidate_types)
    assert seed is not None
    analysis = UsAnalysisIdentity(
        symbol="NVDA", revision="analysis-1", bar_revision="analysis-bars-1",
        pit_cutoff="2026-07-10T18:40:00+00:00",
    )
    identity = UsShadowApprovalIdentity.from_facts(
        candidate, seed, analysis, UsShadowSizing(),
        trading_date="2026-07-10", valid_until=doc["expires_at"],
    )
    state = tmp_path / "us-state"
    publish_us_shadow_approval(
        [identity], comparison_universe=[(1, identity)], state_dir=state,
        generated_at=now, source_plan_id="plan-1", source_model="model-1",
        source_prompt_revision="prompt-1", source_fact_fingerprint="facts-1",
        cohort_tags=["degraded_cohort:bar_coverage=0.0032"],
    )
    selected = UsShadowBook(
        state / "selected" / "book.json",
        manage_params=us_manage_params(ManageParams()),
    )
    baseline = UsShadowBook(
        state / "baseline" / "book.json",
        manage_params=us_manage_params(ManageParams()),
    )
    runtime = UsShadowComparisonRuntime(
        arm=ShadowComparisonArm.DETERMINISTIC_BASELINE,
        book=baseline,
        approval_gate=UsShadowComparisonGate(
            state, ShadowComparisonArm.DETERMINISTIC_BASELINE,
        ),
    )

    class QuoteStub:
        calls = 0

        def query(self, *, tr_id, path, params):
            self.calls += 1
            return {"rt_cd": "0", "output": {
                "rsym": "DNASNVDA", "zdiv": "4", "base": "100", "pvol": "1",
                # leg1 = capture 100 - 0.25*range 8 = 98.0 → 그 아래 = touch fill
                "last": "97.90", "sign": "2", "diff": "0", "rate": "0",
                "tvol": "1", "tamt": "1", "ordy": "",
            }}

    client = QuoteStub()
    management_calls = []
    monkeypatch.setattr(
        baseline,
        "persist",
        lambda: (_ for _ in ()).throw(OSError("comparison disk unavailable")),
    )
    summary = run_tick(
        client, UsTradingCalendar(), selected,
        Settings({
            "US_DATA_OBSERVE_DIR": str(us_observe),
            # 실 저장소 US 4계층 유출 차단 — CORE 레인(us_core_status)·deny 원장은 env 미주입 시
            # 실 경로 기본값으로 폴백한다(conftest 저장소 오염 가드가 잡는 자리).
            "US_DATA_LEDGER_DIR": str(tmp_path / "us_data_ledger_dir"),
            "US_DATA_STATE_DIR": str(tmp_path / "us_data_state_dir"),
            "US_DATA_LEARNING_DIR": str(tmp_path / "us_data_learning_dir"),
            "DATA_OBSERVE_DIR": str(tmp_path / "shared-observe"),
            # 실 저장소 data/state 유출 차단(G10 이벤트 임박 게이트의 1차 출처가 거기에 있다)
            "DATA_STATE_DIR": str(tmp_path / "kr-state"),
        }, "test"),
        now=now,
        approval_gate=UsShadowApprovalGate(state),
        analysis_identity_loader=lambda root, symbol: analysis,
        comparison_runtimes=(runtime,),
        management_swing_lookup=lambda symbols: (
            management_calls.append(tuple(symbols)) or {"NVDA": 97.0}
        ),
        # 단일 장부 NAV 의 USD/KRW seam — 미주입이면 실 판독기가 Yahoo 를 때린다(네트워크 0 규율).
        fx_quote=lambda _now: (1350.0, "2026-07-10T18:00:00+00:00"),
    )

    assert client.calls == 1
    assert management_calls == [("NVDA",)]
    assert "NVDA" in selected.positions and "NVDA" in baseline.positions
    assert selected.positions["NVDA"].runner_swing_low == 97.0
    assert baseline.positions["NVDA"].runner_swing_low == 97.0
    assert selected.positions["NVDA"].approval_lineage["degraded_cohort"] is True
    assert baseline.positions["NVDA"].approval_lineage["cohort_tags"] == [
        "degraded_cohort:bar_coverage=0.0032"
    ]
    assert selected.path != baseline.path
    arm = summary["comparison"][ShadowComparisonArm.DETERMINISTIC_BASELINE.value]
    assert summary["registered"] == 1 and arm["registered"] == 1
    # 영속 불가 arm 은 **세 지점**에서 실패를 각인한다: ①on_quote 변이 경계의 커밋
    # (emit-after-persist — 상태를 못 쓰면 원장도 내지 않는다) ②quote 뒤로 옮긴 stale-close 의
    # 변이 경계(codex S1 순서 수리 — 앞의 실패로 dirty 가 남아 같은 커밋을 재시도한다)
    # ③tick 말 persist. 셋 다 격리돼 권위 book 의 등록·체결은 그대로다.
    assert arm["failed"] == 3
    assert summary["failed"] == 0 and summary["failed_symbols"] == []



def test_fill_gate_rejection_lands_in_the_durable_deny_ledger(tmp_path) -> None:
    """체결 게이트가 실제 limit touch 를 막으면 그 사실이 **원장 파일**에 남는다(로그 아님).

    구 구현은 ``UsTickReport.rejects`` 문자열과 러너 stdout 뿐이라 로그가 회전하면 "그 세션에
    몇 번 막았나"의 증거가 사라졌다(세션 감사가 로그 줄을 세던 이유). 이 테스트는 러너가 그
    거절을 ``entry_deny.v1``(stage=FILL_GATE)로 옮기는 배선을 잠근다.
    """
    from stockbot.learning.us_entry_deny import UsEntryDenyLedger

    now = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)
    doc = TestRunTick()._candidate_doc("2026-07-10")
    us_observe = tmp_path / "us-observe"
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    candidate = parse_candidate_file(doc).candidates[0]
    seed = match_seed(candidate.candidate_types)
    assert seed is not None
    analysis = UsAnalysisIdentity(
        symbol="NVDA", revision="analysis-1", bar_revision="analysis-bars-1",
        pit_cutoff="2026-07-10T18:40:00+00:00",
    )
    state = tmp_path / "us-state"
    publish_us_shadow_approval(
        [UsShadowApprovalIdentity.from_facts(
            candidate, seed, analysis, UsShadowSizing(),
            trading_date="2026-07-10", valid_until=doc["expires_at"],
        )],
        state_dir=state, generated_at=now, source_plan_id="plan-1",
        source_model="model-1", source_prompt_revision="prompt-1",
        source_fact_fingerprint="facts-1",
    )

    class _QuoteStub:
        """계획 스톱 **바로 위** 프린트 — 갭다운 marketable 체결이라 실현 cost/R 이 폭발한다."""

        def query(self, *, tr_id, path, params):
            return {"rt_cd": "0", "output": {
                "rsym": "DNASNVDA", "zdiv": "4", "base": "100", "pvol": "1",
                # 실측 좌표: leg1 98.0 · leg2 94.0 · plan_stop 91.6 → 92.60 체결 시
                # 실현 cost/R 0.51 > 상한 0.35(계획 cost/R 은 0.12 라 등록은 통과했다).
                "last": "92.60", "sign": "2", "diff": "0", "rate": "0",
                "tvol": "1", "tamt": "1", "ordy": "",
            }}

    ledger_dir = tmp_path / "us-ledger" / "counterfactual"
    deny_ledger = UsEntryDenyLedger(ledger_dir)
    book = UsShadowBook(
        state / "book.json",
        manage_params=us_manage_params(ManageParams()),
    )
    settings = Settings({
        "US_DATA_OBSERVE_DIR": str(us_observe),
        # 실 저장소 US 4계층 유출 차단 — CORE 레인(us_core_status)·deny 원장은 env 미주입 시
        # 실 경로 기본값으로 폴백한다(conftest 저장소 오염 가드가 잡는 자리).
        "US_DATA_LEDGER_DIR": str(tmp_path / "us_data_ledger_dir"),
        "US_DATA_STATE_DIR": str(tmp_path / "us_data_state_dir"),
        "US_DATA_LEARNING_DIR": str(tmp_path / "us_data_learning_dir"),
        "DATA_OBSERVE_DIR": str(tmp_path / "shared-observe"),
        "DATA_STATE_DIR": str(tmp_path / "kr-state"),
    }, "test")
    summary = run_tick(
        _QuoteStub(), UsTradingCalendar(), book, settings, now=now,
        approval_gate=UsShadowApprovalGate(state),
        analysis_identity_loader=lambda root, symbol: analysis,
        deny_ledger=deny_ledger,
        fx_quote=lambda _now: (1350.0, "2026-07-10T18:00:00+00:00"),
    )

    assert summary["registered"] == 1
    assert not summary["fills"] and "NVDA" not in book.positions   # 계획은 살아 있다
    assert book.pending, "게이트 거절은 계획 사망이 아니다(pending 유지)"
    stages = [row["stage"] for row in summary["entry_denies"] if "stage" in row]
    assert stages and set(stages) == {"FILL_GATE"}
    assert {row["ledger_status"] for row in summary["entry_denies"]} == {"RECORDED"}

    # 파티션 파일명은 원장 writer 소관(날짜 규약 SSOT) — 여기서는 그 규약을 다시 적지 않고
    # 파티션 전량을 읽는다.
    partitions = sorted(ledger_dir.glob("entry_deny-*.jsonl"))
    assert len(partitions) == 1
    rows = [
        json.loads(line)
        for line in partitions[0].read_text(encoding="utf-8").splitlines()
    ]
    assert rows and {row["features"]["stage"] for row in rows} == {"FILL_GATE"}
    assert {row["reason"] for row in rows} == {"fill_rejected_realized_cost_r"}
    first = rows[0]
    assert first["would_trigger"] is True and first["action"] == "BLOCK"
    assert first["features"]["market"] == "US" and first["features"]["cap"] > 0
    assert first["features"]["metric"] > first["features"]["cap"]
