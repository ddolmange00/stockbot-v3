from __future__ import annotations

from datetime import UTC, datetime

from trade.shared.contracts.candidate_schema import parse_candidate_file
from trade.shared.contracts.shadow_comparison import ShadowComparisonArm
from trade.shared.us_calendar import UsTradingCalendar
from trade.shared.utils.atomic_json import write_json
from trade.shared.utils.env_loader import Settings

from tests.unit.test_us_shadow_book import TestRunTick
from us_trade.entry.us_scenario import UsShadowSizing
from us_trade.infra.us_shadow_approval import (
    UsAnalysisIdentity,
    UsShadowApprovalGate,
    UsShadowApprovalIdentity,
    UsShadowComparisonGate,
    publish_us_shadow_approval,
)
from us_trade.infra.us_shadow_runner import UsShadowComparisonRuntime, run_tick
from us_trade.manage.us_shadow_book import UsShadowBook
from us_trade.strategy.us_catalog import match_seed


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
    selected = UsShadowBook(state / "selected" / "book.json")
    baseline = UsShadowBook(state / "baseline" / "book.json")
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
