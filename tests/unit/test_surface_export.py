"""Tests for surface_export — 운영표면 export 생산자 (S6-A / D4).

오프라인 완결(tmp_path 로 전역 파일 미접촉). 커버 축:
  - 순수 섹션 빌더(positions/perf/scenarios/watchlist/candidates)
  - honest-blank(소스 정상·데이터 0 → blank_reason) vs broken-blank(소스 손상 → error) 구분
  - 각 소스 유/무 조합의 통합 조립(build_surface_snapshot) + atomic export round-trip
  - redaction(계좌·키 문자열 0 — 화이트리스트 투영 구조 증명, dummy 값 사용)
  - 러너 export 스레드 fail-soft(export 실패가 tick 을 절대 차단하지 않음)
"""
from __future__ import annotations

import dataclasses
import json
import threading
from datetime import UTC, datetime

import pytest
from trade.entry.scenario_queue import (
    Archetype,
    ScenarioQueueStore,
    ScenarioRecord,
)
from trade.infra import runner, surface_export
from trade.infra.runner import _SurfaceExportScheduler
from trade.infra.runtime.heartbeat import make_heartbeat_writer
from trade.infra.runtime.run_mode import RunMode, resolve_partition
from trade.manage.models import Position, PositionState
from trade.manage.position_store import RuntimeState, RuntimeStateStore
from trade.risk.kill_switch import KillSwitch
from trade.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from trade.shared.paths import (
    candidates_dir,
    scenario_queue_path,
    surface_snapshot_path,
    watchlist_path,
)
from trade.shared.utils.atomic_json import write_json
from trade.shared.utils.env_loader import Settings
from trade.strategy.watchlist import WatchlistCurationStore, add_registration

_NOW = datetime(2026, 6, 15, 3, 0, 0, tzinfo=UTC)

# obviously-fake dummy credential-shaped strings — used ONLY to prove the snapshot never carries
# them (redaction). Not real secrets; no "secret"/"key" magic substrings that would trip the guard.
_DUMMY_ACCT = "DUMMY-ACCT-00000000"
_DUMMY_APPKEY = "DUMMY-APPKEY-00000000"
_DUMMY_APPSEC = "DUMMY-APPSEC-00000000"


def test_inactive_entry_pause_does_not_export_stale_reason(tmp_path):
    pause = tmp_path / "entry_pause.json"
    write_json(pause, {"active": False, "reason": "operator:dashboard — 스모크 종료"})

    assert surface_export._pause_reason(pause) is None


# ── builders ─────────────────────────────────────────────────────────────────────
def _view(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def _scenario(**over) -> ScenarioRecord:
    base = {
        "symbol": "005930",
        "playbook": "value_pullback_buy",
        "archetype": Archetype.PULLBACK,
        "entry1": 100.0,
        "entry2": 95.0,
        "stop": 90.0,
        "candidate_view": _view("005930"),
        "target": 120.0,
        "zone_lo": 99.0,
        "zone_hi": 105.0,
        "style": "DAY",
        "scan_strategy": "SCREENER_SWING_QUALITY",
        "entry_strategy": "SUPPORT_WAIT",
        "scenario_gap_reason": "no_pullback_geometry",
    }
    base.update(over)
    return ScenarioRecord(**base)


def _position(symbol: str = "005930", state: PositionState = PositionState.TP1_LOCKED) -> Position:
    return Position(
        run_id="counterfactual-20260615T0300Z-ab12", symbol=symbol, entry_price=100.0,
        initial_stop=90.0, per_share_risk=10.0, qty_initial=10, qty_open=7,
        current_stop=99.0, high_water_price=115.0, state=state, strategy_id="S01_orb",
    )


def _settings(tmp_path, *, mode: str = "shadow", **extra) -> Settings:
    values = {
        "TRADE_MODE": mode,
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "DATA_LEDGER_DIR": str(tmp_path / "logs"),  # shadow_book(counterfactual) 소스 격리
        "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        "SCAN_MARKET": "KR",
    }
    values.update(extra)
    return Settings(values, source="test")


def _state_dir(tmp_path):
    # D5: scenarios/watchlist read from the SAME DATA_STATE_DIR the partition/system use (unified root).
    return tmp_path / "state"


def _partition_state_dir(tmp_path, mode: str = "shadow"):
    run_mode = RunMode.COUNTERFACTUAL if mode == "shadow" else RunMode.LIVE
    return resolve_partition(
        run_mode, state_root=str(tmp_path / "state"), log_root=str(tmp_path / "state")
    ).state_dir


def _shadow_book_path(tmp_path):
    """shadow(counterfactual) book 영속 파일 경로 — surface_export 가 읽는 곳과 동일(log_root 파티션)."""
    return (
        resolve_partition(
            RunMode.COUNTERFACTUAL, state_root=str(tmp_path / "logs"), log_root=str(tmp_path / "logs")
        ).log_dir
        / surface_export.SHADOW_BOOK_FILENAME
    )


def _write_shadow_book(tmp_path, *, positions=None, equity=None, capital_halt_episodes=None):
    """최소 shadow_book.json 페이로드 작성(shadow_lifecycle._persist 스키마의 읽기용 부분집합).

    **회계 계열은 반드시 ``equity`` 하위에 둔다** — 프로덕션 ``_persist`` 배치가 그렇다. 예전에
    이 헬퍼가 ``capital_halt_episodes`` 를 최상위에 써서, 최상위를 읽던 요약기와 짝이 맞아
    테스트는 통과하는데 실런타임에선 항상 count 0 이던 2단계 거짓통과가 있었다(2026-07-20).
    배치 자체는 아래 ``test_capital_halt_placement_matches_persist`` 가 실 _persist 산출물로 잠근다.
    """
    path = _shadow_book_path(tmp_path)
    path.parent.mkdir(parents=True, exist_ok=True)
    eq = dict(equity or {})
    if capital_halt_episodes is not None:
        eq["capital_halt_episodes"] = capital_halt_episodes
    book = {"version": 2, "positions": positions or {}, "equity": eq}
    write_json(path, book)
    return path


def _mark(price, *, at=None, age_minutes=None, stale=False):
    """W6-S1 마크 레코드({price,asof,age_minutes,stale}) — _read_marks 산출 형상 미러(테스트 주입용)."""
    return {"price": price, "asof": at, "age_minutes": age_minutes, "stale": stale}


def _shadow_pos_record(symbol="005930", *, state="tp1_locked", last_seen=105.0):
    return {
        "position": {
            "run_id": "counterfactual-20260615T0300Z-ab12",
            "symbol": symbol,
            "entry_price": 100.0,
            "initial_stop": 90.0,
            "per_share_risk": 10.0,
            "qty_initial": 10,
            "qty_open": 7,
            "current_stop": 99.0,
            "high_water_price": 115.0,
            "state": state,
            "strategy_id": "S01_orb",
        },
        "trade_id": "counterfactual-20260615T0300Z-ab12",
        "entry_decision_ts": "2026-06-15T03:00:00+00:00",
        "last_seen_price": last_seen,
    }


# ── 순수 섹션 빌더 ─────────────────────────────────────────────────────────────────
def test_build_positions_section_populated():
    sec = surface_export.build_positions_section([_position()])
    assert sec["error"] is None
    assert sec["blank_reason"] is None
    (row,) = sec["rows"]
    assert row["symbol"] == "005930"
    assert row["trade_id"] == "counterfactual-20260615T0300Z-ab12"
    assert row["active_sl"] == 99.0
    assert row["position_state"] == "tp1_locked"
    assert row["strategy_id"] == "S01_orb"
    assert row["tp1_done"] is True          # TP1_LOCKED → derived done
    assert row["current_price"] is None     # durable state has no live MTM (honest blank)


def test_build_positions_section_empty_is_honest_blank():
    sec = surface_export.build_positions_section([])
    assert sec["rows"] == []
    assert sec["error"] is None
    assert sec["blank_reason"] is not None   # honest-blank, not broken


def test_build_performance_section_cold():
    sec = surface_export.build_performance_section(0.0, "", 0.0, open_position_count=0)
    assert sec["realized_pnl_date"] is None
    assert sec["peak_equity_krw"] is None
    assert sec["blank_reason"] is not None
    assert sec["error"] is None


def test_build_scenarios_section_labels_and_coords():
    sec = surface_export.build_scenarios_section([_scenario()], [])
    (w,) = sec["watching"]
    assert w["scan_strategy"] == "SCREENER_SWING_QUALITY"   # 2단 라벨 1차
    assert w["entry_strategy"] == "SUPPORT_WAIT"            # 2단 라벨 2차
    assert w["entry1"] == 100.0 and w["entry2"] == 95.0 and w["stop"] == 90.0
    assert w["scenario_gap_reason"] == "no_pullback_geometry"
    assert "candidate_view" not in w                        # opaque snapshot excluded
    # ST6: template_id는 candidate_view.scenario_template_id 투영(없으면 None 정직)
    assert "scenario_template_id" in w
    assert w["scenario_template_id"] is None
    assert sec["error"] is None and sec["blank_reason"] is None


def test_build_scenarios_section_current_price_from_marks():
    # marks 맵에 있는 심볼 → current_price 주입 + 마크 시각(asof/age/stale) 동반, 없으면 None(정직한 blank).
    sec = surface_export.build_scenarios_section(
        [_scenario(symbol="005930", candidate_view=_view("005930"))], [],
        {"005930": _mark(101.5, at="2026-06-15T02:58:00+00:00", age_minutes=2.0, stale=False)},
    )
    w = sec["watching"][0]
    assert w["current_price"] == 101.5
    assert w["current_price_asof"] == "2026-06-15T02:58:00+00:00"
    assert w["current_price_age_min"] == 2.0
    assert w["current_price_stale"] is False
    # marks 부재 심볼 → current_price/시각 전부 None(라이브 위장 없음)
    sec2 = surface_export.build_scenarios_section([_scenario()], [], {})
    w2 = sec2["watching"][0]
    assert w2["current_price"] is None
    assert w2["current_price_asof"] is None
    assert w2["current_price_age_min"] is None
    assert w2["current_price_stale"] is None


# ── R2: 계획 stop(시나리오) vs 실행 stop(active_sl) 대조 조인 ─────────────────────────
def test_annotate_position_plan_stops_join_and_divergence():
    # 포지션 active_sl=99, 소속 시나리오(entered) 계획 stop=90 → 괴리 = (99-90)/90*100 = +10% (>임계 → divergent).
    pos_sec = surface_export.build_positions_section([_position()])
    scen_sec = surface_export.build_scenarios_section([], [_scenario(stop=90.0)])
    surface_export.annotate_position_plan_stops(pos_sec, scen_sec)
    (row,) = pos_sec["rows"]
    assert row["plan_stop"] == 90.0
    assert row["plan_stop_divergence_pct"] == pytest.approx(10.0)
    assert row["plan_stop_divergent"] is True


def test_annotate_position_plan_stops_prefers_entered_over_watching():
    pos_sec = surface_export.build_positions_section([_position()])
    scen_sec = surface_export.build_scenarios_section(
        [_scenario(stop=80.0)], [_scenario(stop=90.0)]  # watching stop=80, entered stop=90
    )
    surface_export.annotate_position_plan_stops(pos_sec, scen_sec)
    assert pos_sec["rows"][0]["plan_stop"] == 90.0  # entered 우선


def test_annotate_position_plan_stops_within_threshold_not_divergent():
    # active_sl=90.5, plan_stop=90 → +0.56% (< 임계 1.0%) → 강조 안 함(정상 트레일).
    pos = dataclasses.replace(_position(), current_stop=90.5)
    pos_sec = surface_export.build_positions_section([pos])
    scen_sec = surface_export.build_scenarios_section([], [_scenario(stop=90.0)])
    surface_export.annotate_position_plan_stops(pos_sec, scen_sec)
    row = pos_sec["rows"][0]
    assert row["plan_stop_divergence_pct"] == pytest.approx((90.5 - 90.0) / 90.0 * 100.0)
    assert row["plan_stop_divergent"] is False


def test_annotate_position_plan_stops_no_match_is_honest_blank():
    pos_sec = surface_export.build_positions_section([_position(symbol="005930")])
    scen_sec = surface_export.build_scenarios_section([], [_scenario(symbol="000660", stop=90.0)])
    surface_export.annotate_position_plan_stops(pos_sec, scen_sec)
    row = pos_sec["rows"][0]
    assert row["plan_stop"] is None
    assert row["plan_stop_divergence_pct"] is None
    assert row["plan_stop_divergent"] is False


def test_annotate_position_plan_stops_empty_rows_noop():
    pos_sec = surface_export.build_positions_section([])  # honest-blank rows=[]
    scen_sec = surface_export.build_scenarios_section([], [_scenario(stop=90.0)])
    # broken/blank 섹션에도 raise 없이 no-op.
    surface_export.annotate_position_plan_stops(pos_sec, scen_sec)
    assert pos_sec["rows"] == []


def test_build_watchlist_section_price_context(tmp_path):
    from trade.strategy.watchlist import WatchlistRecord
    records = {
        "005930": WatchlistRecord(
            symbol="005930", registered_at="2026-07-16", registration_source="auto",
            registration_reason="screener", last_seen="2026-07-16", active=True,
            capture_price=100.0,
        ),
        "000660": WatchlistRecord(  # capture 없음(구 레코드 소급 불가) → observed/change blank
            symbol="000660", registered_at="2026-07-16", registration_source="auto",
            registration_reason="screener", last_seen="2026-07-16", active=True,
        ),
    }
    sec = surface_export.build_watchlist_section(
        records, {"005930": _mark(110.0, at="2026-07-16T05:00:00+00:00", age_minutes=1.0, stale=False)}
    )
    by = {r["symbol"]: r for r in sec["rows"]}
    assert by["005930"]["observed_price"] == 100.0
    assert by["005930"]["current_price"] == 110.0
    assert by["005930"]["change_pct"] == 10.0            # (110-100)/100*100
    assert by["005930"]["current_price_asof"] == "2026-07-16T05:00:00+00:00"
    assert by["005930"]["current_price_stale"] is False
    assert by["000660"]["observed_price"] is None        # 소급 불가
    assert by["000660"]["current_price"] is None         # marks 부재
    assert by["000660"]["change_pct"] is None            # 둘 중 하나라도 None → blank
    assert by["000660"]["current_price_asof"] is None    # 마크 부재 → 시각도 blank
    assert by["000660"]["current_price_stale"] is None


def test_build_watchlist_section_eod_fallback(tmp_path):
    """감시 품질 슬라이스(2026-07-19): 라이브 마크 부재 시 워치 EOD 종가 폴백 + price_basis 정직 표기."""
    from trade.strategy.watchlist import WatchlistRecord
    def rec(sym, cap=None):
        return WatchlistRecord(
            symbol=sym, registered_at="2026-07-16", registration_source="auto",
            registration_reason="screener", last_seen="2026-07-16", active=True,
            capture_price=cap,
        )
    records = {"005930": rec("005930", cap=100.0), "000660": rec("000660", cap=200.0),
               "035720": rec("035720")}
    live = {"005930": _mark(110.0, at="2026-07-16T05:00:00+00:00", age_minutes=1.0, stale=False)}
    eod = {
        "005930": {"close": 999.0, "trading_date": "2026-07-16"},  # 라이브 있음 → EOD 무시
        "000660": {"close": 190.0, "trading_date": "2026-07-16"},  # 라이브 없음 → EOD 폴백
        "035720": {"close": -1.0, "trading_date": "2026-07-16"},   # 비양수 → 정직 blank
    }
    sec = surface_export.build_watchlist_section(records, live, eod_marks=eod)
    by = {r["symbol"]: r for r in sec["rows"]}
    # 라이브 우선 — EOD 로 덮지 않음.
    assert by["005930"]["current_price"] == 110.0
    assert by["005930"]["price_basis"] == "live"
    # EOD 폴백 — basis·asof(거래일) 정직 표기 + 등락률 계산.
    assert by["000660"]["current_price"] == 190.0
    assert by["000660"]["price_basis"] == "eod_close"
    assert by["000660"]["current_price_asof"] == "2026-07-16"
    assert by["000660"]["change_pct"] == -5.0            # (190-200)/200*100
    assert by["000660"]["current_price_stale"] is None   # EOD 는 live-stale 축 미적용
    # 결손 EOD(비양수) → 날조 없이 blank.
    assert by["035720"]["current_price"] is None
    assert by["035720"]["price_basis"] is None
    # eod_marks 미주입(구 호출) = 기존 거동 그대로.
    sec2 = surface_export.build_watchlist_section(records, live)
    assert {r["symbol"]: r for r in sec2["rows"]}["000660"]["current_price"] is None


def test_change_pct_guards():
    assert surface_export._change_pct(110.0, 100.0) == 10.0
    assert surface_export._change_pct(90.0, 100.0) == -10.0
    assert surface_export._change_pct(None, 100.0) is None
    assert surface_export._change_pct(100.0, None) is None
    assert surface_export._change_pct(100.0, 0.0) is None       # div-by-zero 가드
    assert surface_export._change_pct(float("nan"), 100.0) is None


def test_read_marks_parses_and_filters(tmp_path):
    from trade.shared.paths import marks_path
    now = datetime(2026, 6, 15, 3, 0, 0, tzinfo=UTC)
    write_json(marks_path(tmp_path), {"version": 1, "marks": {
        "005930": {"price": 101.5, "at": "2026-06-15T02:58:00+00:00"},  # 2분 전 → fresh
        "000660": {"price": -5.0},        # 비양수 → 제외
        "035720": {"price": "bad"},       # 비수치 → 제외
        "051910": {"price": 200.0, "at": "2026-06-15T02:40:00+00:00"},  # 20분 전 → stale
        "068270": {"price": 300.0},       # at 부재 → asof/age None·stale False(위장 없음)
    }})
    out = surface_export._read_marks(tmp_path, now)
    assert set(out) == {"005930", "051910", "068270"}
    assert out["005930"]["price"] == 101.5
    assert out["005930"]["asof"] == "2026-06-15T02:58:00+00:00"
    assert out["005930"]["age_minutes"] == 2.0
    assert out["005930"]["stale"] is False
    assert out["051910"]["age_minutes"] == 20.0 and out["051910"]["stale"] is True   # >5분
    assert out["068270"]["asof"] is None and out["068270"]["age_minutes"] is None
    assert out["068270"]["stale"] is False   # 시각 미상 → stale 단언 안 함(honest)
    # 부재 → {}
    assert surface_export._read_marks(tmp_path / "nope", now) == {}


def test_build_scenarios_section_template_id_from_candidate_view():
    view = CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
        scenario_template_id="T07",
    )
    sec = surface_export.build_scenarios_section([_scenario(candidate_view=view)], [])
    assert sec["watching"][0]["scenario_template_id"] == "T07"


def test_build_candidates_section_projects_whitelist_only():
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [
            {
                "rank": 1,
                "symbol": "005930",
                "context_score": 82.0,
                "opaque_extra": "DROP-ME",
                "scan_strategy": "SWING_BREAKOUT",
                "entry_strategy": "BREAKOUT_WAIT",
                "style": "SWING",
                "engine_votes": ["SECTOR_LEADING"],
                "scenario_template_id": "T01",
            },
        ],
    }
    sec = surface_export.build_candidates_section(doc, "KR_PREMARKET_20260615.json", now=_NOW)
    assert sec["count"] == 1
    (row,) = sec["top"]
    # D3: top 화이트리스트 = 점수 + 2단 라벨 + template + 섹터 플래그 (+ W6-S3 approach_facts) (opaque 제외)
    assert row == {
        "rank": 1,
        "symbol": "005930",
        "context_score": 82.0,
        "scan_strategy": "SWING_BREAKOUT",
        "entry_strategy": "BREAKOUT_WAIT",
        "style": "SWING",
        "board": None,           # W0: 후보에 board 미기재(구 파일) → honest None
        "sector_rs_flag": "LEADING",
        "scenario_template_id": "T01",
        "situation": None,       # allowed_playbooks 부재 → primary None → situation 미상(honest)
        "target_policy": None,
        # W6-S3: approach_facts 부재 → 3필드 전부 honest-None(ApproachFacts 미스탬프 후보)
        "approach_facts": {
            "rvol": None,
            "buy_strength_pct": None,
            "nearest_level_dist_atr": None,
        },
    }
    assert "opaque_extra" not in json.dumps(sec)           # non-whitelisted field dropped
    (item,) = sec["items"]
    assert item["scenario_template_id"] == "T01"
    assert item["sector_rs_flag"] == "LEADING"


def test_build_candidates_section_situation_from_primary_playbook():
    # allowed_playbooks 있으면 primary 재파생(select_primary_playbook → resolve_strategy → situation).
    from trade.strategy.strategy_spec import resolve_strategy, select_primary_playbook
    allowed = ["value_pullback_buy"]
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [{
            "rank": 1, "symbol": "005930", "context_score": 82.0,
            "allowed_playbooks": allowed, "style": "DAY", "scenario_template_id": "T01",
        }],
    }
    sec = surface_export.build_candidates_section(doc, "KR_INTRADAY_20260615.json", now=_NOW)
    primary = select_primary_playbook(allowed, style="DAY")
    spec = resolve_strategy(primary) if primary else None
    expected = spec.situation if spec is not None else None
    assert sec["top"][0]["situation"] == expected
    assert sec["items"][0]["situation"] == expected


def test_build_candidates_section_projects_approach_facts():
    # W6-S3: candidate.v1 approach_facts(rvol·buy_strength_pct·nearest_level_dist_atr) 화이트리스트 투영.
    # 존재값은 sanitize 후 그대로, 비유한/부재는 honest-None(날조 0). trade-inert 사실 스탬프.
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [{
            "rank": 1, "symbol": "005930", "context_score": 82.0,
            "approach_facts": {
                "rvol": 3.2, "buy_strength_pct": 61.0,
                "nearest_level_dist_atr": float("inf"),  # 비유한 → None sanitize
            },
        }],
    }
    sec = surface_export.build_candidates_section(doc, "KR_INTRADAY_20260615.json", now=_NOW)
    for row in (sec["top"][0], sec["items"][0]):
        af = row["approach_facts"]
        assert af == {"rvol": 3.2, "buy_strength_pct": 61.0, "nearest_level_dist_atr": None}


# ── 통합 조립: 모든 소스 present ─────────────────────────────────────────────────────
def test_build_surface_snapshot_all_sources(tmp_path):
    st = _settings(tmp_path)
    sdir = _state_dir(tmp_path)
    # watchlist
    wl = WatchlistCurationStore(watchlist_path(sdir))
    wl.save(add_registration({}, "005930", "manual", "owner note", on_date="2026-06-15"))
    # scenario queue
    ScenarioQueueStore(scenario_queue_path(sdir)).enqueue(_scenario(), now=_NOW)
    # positions/performance (shadow → ShadowBook counterfactual book, NOT runtime_state)
    _write_shadow_book(
        tmp_path,
        positions={"005930|S01_orb": _shadow_pos_record("005930")},
        equity={
            "realized_net_today_krw": 1234.0,
            "realized_today_date": "2026-06-15",
            "peak_equity_krw": 500000.0,
        },
    )
    # candidate file
    cdir = candidates_dir(tmp_path / "observe")
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / "KR_PREMARKET_20260615.json", {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [{"rank": 1, "symbol": "005930", "context_score": 82.0}],
    })
    # heartbeat (fresh)
    make_heartbeat_writer(str(tmp_path / "state"), "observe", env="paper")(7, "ok")

    snap = surface_export.build_surface_snapshot(st, now=surface_export.utc_now())

    assert snap["schema_version"] == "surface_snapshot.v1"
    assert snap["watchlist"]["rows"][0]["symbol"] == "005930"
    assert snap["scenarios"]["watching"][0]["symbol"] == "005930"
    assert snap["positions"]["rows"][0]["symbol"] == "005930"
    assert snap["positions"]["book_source"] == "shadow_book"
    assert snap["positions"]["rows"][0]["current_price"] == 105.0  # last_seen_price surfaced (honest)
    assert snap["performance"]["daily_realized_pnl_krw"] == 1234.0
    assert snap["performance"]["pnl_basis"] == "net"          # shadow book realized is net-of-cost
    assert snap["candidates"]["count"] == 1
    assert snap["system"]["loops"]["observe"]["alive"] is True
    assert snap["system"]["kill_switch_active"] is False
    # every section is clean (no error)
    for key in ("system", "performance", "positions", "scenarios", "watchlist", "candidates"):
        assert snap[key]["error"] is None


def test_build_surface_snapshot_all_absent_is_honest_blank(tmp_path):
    st = _settings(tmp_path)
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    # nothing produced yet → honest-blank everywhere, NO broken error
    assert snap["watchlist"]["rows"] == [] and snap["watchlist"]["error"] is None
    assert snap["watchlist"]["blank_reason"] is not None
    assert snap["scenarios"]["error"] is None and snap["scenarios"]["blank_reason"] is not None
    assert snap["positions"]["error"] is None and snap["positions"]["blank_reason"] is not None
    assert snap["candidates"]["error"] is None and snap["candidates"]["blank_reason"] is not None
    assert snap["system"]["loops"]["observe"]["alive"] is False


def test_shadow_stale_order_heartbeat_is_not_applicable_not_dead(tmp_path):
    """shadow 에서 order 루프는 안 도는 게 정상 — 구식 order stamp 가 loop_running 을 떨어뜨리거나
    화면에 dead 로 보이면 정상 상태를 결함처럼 표시하는 거울 왜곡(2026-07-20).

    observe 는 fresh, order 는 없음(=shadow 실제 상황). 기대: observe expected+alive, order
    expected=False, loop_running=True(기대 루프만 판정).
    """
    st = _settings(tmp_path)  # shadow
    make_heartbeat_writer(str(tmp_path / "state"), "observe", env="paper")(9, "running")
    snap = surface_export.build_surface_snapshot(st, now=surface_export.utc_now())
    sysd = snap["system"]
    assert sysd["loops"]["observe"]["expected"] is True
    assert sysd["loops"]["observe"]["alive"] is True
    assert sysd["loops"]["order"]["expected"] is False   # shadow 는 order 를 기대 안 함
    assert sysd["loop_running"] is True                  # observe 만으로 가동 판정(order 부재 무관)


def test_live_expects_both_loops(tmp_path):
    """live 는 order·observe 둘 다 기대 — order 부재면 loop_running 이 observe 만으로 True 가 되면 안 된다."""
    st = _settings(tmp_path, mode="live", KIS_ENV="prod")
    make_heartbeat_writer(str(tmp_path / "state"), "observe", env="prod")(3, "running")
    snap = surface_export.build_surface_snapshot(st, now=surface_export.utc_now())
    loops = snap["system"]["loops"]
    assert loops["order"]["expected"] is True and loops["observe"]["expected"] is True


def test_kill_switch_surfaced(tmp_path):
    st = _settings(tmp_path)
    kill_path = (tmp_path / "state" / "kill_switch.json").resolve()
    KillSwitch(kill_path).activate("manual halt")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["system"]["kill_switch_active"] is True
    assert snap["system"]["kill_switch_reason"] == "manual halt"


def test_corrupt_kill_file_fails_safe_active_without_crashing(tmp_path):
    st = _settings(tmp_path)
    kill_path = (tmp_path / "state" / "kill_switch.json").resolve()
    kill_path.parent.mkdir(parents=True, exist_ok=True)
    kill_path.write_text("{corrupt kill", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    # damaged switch → fail-safe ACTIVE, reason unavailable, but the snapshot still builds
    assert snap["system"]["kill_switch_active"] is True
    assert snap["system"]["kill_switch_reason"] is None
    assert snap["system"]["error"] is None


# ── broken-blank: 소스 손상 → error(사문 유실 방지) ───────────────────────────────────
def test_broken_watchlist_yields_error(tmp_path):
    st = _settings(tmp_path)
    sdir = _state_dir(tmp_path)
    wp = watchlist_path(sdir)
    wp.parent.mkdir(parents=True, exist_ok=True)
    wp.write_text("{ this is not valid json", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["watchlist"]["error"] is not None      # broken-blank
    assert snap["watchlist"]["blank_reason"] is None
    # other sections still export cleanly (per-section isolation)
    assert snap["scenarios"]["error"] is None


def test_broken_scenario_queue_yields_error(tmp_path):
    st = _settings(tmp_path)
    sdir = _state_dir(tmp_path)
    sp = scenario_queue_path(sdir)
    sp.parent.mkdir(parents=True, exist_ok=True)
    sp.write_text("not json at all {", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["scenarios"]["error"] is not None
    assert snap["watchlist"]["error"] is None


def test_broken_runtime_state_yields_error(tmp_path):
    # live 모드 = runtime_state(order_loop book) 소스. 손상 → broken(error). KIS_ENV=prod → LIVE 파티션.
    st = _settings(tmp_path, mode="live", KIS_ENV="prod")
    pdir = _partition_state_dir(tmp_path, mode="live")
    pdir.mkdir(parents=True, exist_ok=True)
    (pdir / "runtime_state.json").write_text("<<corrupt>>", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["positions"]["error"] is not None
    assert snap["positions"]["book_source"] == "runtime_state"
    assert snap["performance"]["error"] is not None


def test_shadow_book_positions_and_net_performance(tmp_path):
    # shadow 모드 = ShadowBook 소스. 진행 중 반사실 포지션 + net realized 를 shadow_book.json 에서 읽는다.
    st = _settings(tmp_path)  # 기본 shadow
    _write_shadow_book(
        tmp_path,
        positions={"005930|S01_orb": _shadow_pos_record("005930", last_seen=104.0)},
        equity={"realized_net_today_krw": -500.0, "realized_today_date": "2026-06-15"},
    )
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    (row,) = snap["positions"]["rows"]
    assert row["symbol"] == "005930" and row["current_price"] == 104.0
    assert row["strategy_id"] == "S01_orb" and row["tp1_done"] is True
    # W6-S1: R 지표 = shadow_book 존재 필드 산출(entry 100·psr 10·last_seen 104·high_water 115).
    assert row["r_now"] == 0.4                    # (104-100)/10
    assert row["mfe_r"] == 1.5                    # max(0, (115-100)/10)
    assert row["mae_r"] is None                   # 이 레코드는 low_water_price 부재 → honest-blank
    # W6-S2: situation = strategy_id 재파생(S01_orb → 레지스트리 situation·template 부재 → target_policy None).
    assert row["situation"] == surface_export.resolve_strategy_id("S01_orb").situation
    assert row["target_policy"] is None
    assert snap["positions"]["book_source"] == "shadow_book"
    assert snap["performance"]["daily_realized_pnl_krw"] == -500.0
    assert snap["performance"]["pnl_basis"] == "net"
    assert snap["performance"]["open_position_count"] == 1


def test_shadow_capital_halt_episodes_projected(tmp_path):
    """SH-4.2b 미러: would-halt 마커(capital_halt_episodes)가 performance.capital_halt 로 투영된다.

    shadow 표본수집기가 "live 였다면 여기서 멈췄다"를 기록한 것 — operator 가 보는 신호(차단 아님)."""
    st = _settings(tmp_path)
    _write_shadow_book(
        tmp_path,
        equity={"realized_net_today_krw": -500.0, "realized_today_date": "2026-06-15"},
        capital_halt_episodes=[
            {"kind": "daily_loss", "value_pct": -2.5, "limit_pct": -2.0, "at": "2026-06-15T01:00:00+00:00"},
            {"kind": "daily_loss", "value_pct": -3.1, "limit_pct": -2.0, "at": "2026-06-15T02:00:00+00:00"},
            {"kind": "cumulative_dd", "value_pct": -9.0, "limit_pct": -8.0, "at": "2026-06-15T03:00:00+00:00"},
        ],
    )
    ch = surface_export.build_surface_snapshot(st, now=_NOW)["performance"]["capital_halt"]
    assert ch["count"] == 3
    assert ch["by_kind"] == {"daily_loss": 2, "cumulative_dd": 1}
    assert ch["most_recent"]["kind"] == "cumulative_dd"     # 최신 at
    assert ch["most_recent"]["at"] == "2026-06-15T03:00:00+00:00"


def test_shadow_capital_halt_absent_is_honest_empty(tmp_path):
    """마커 부재(정상 무-breach shadow) → count 0·honest-empty(날조 0)."""
    st = _settings(tmp_path)
    _write_shadow_book(tmp_path, equity={"realized_net_today_krw": 0.0})
    ch = surface_export.build_surface_snapshot(st, now=_NOW)["performance"]["capital_halt"]
    assert ch == {"count": 0, "by_kind": {}, "most_recent": None}


def test_capital_halt_summary_malformed_is_empty():
    """손상 episodes(list 아님·dict 아님 원소) → honest-empty(never raise)."""
    assert surface_export.capital_halt_summary({"equity": {"capital_halt_episodes": "x"}})["count"] == 0
    assert surface_export.capital_halt_summary({"equity": {"capital_halt_episodes": [1, None]}})["count"] == 0
    assert surface_export.capital_halt_summary({"equity": "garbage"})["count"] == 0
    assert surface_export.capital_halt_summary({})["count"] == 0


def test_capital_halt_placement_matches_persist(tmp_path):
    """**배치 락**: 요약기가 읽는 자리 == 실 ``ShadowBook._persist`` 가 쓰는 자리.

    손수 만든 픽스처는 배치가 틀려도 요약기와 짝만 맞으면 통과한다(2단계 거짓통과). 그래서 이
    테스트만은 픽스처를 쓰지 않고 **진짜 book 을 persist 시켜 그 파일을 읽는다** — 어느 한쪽이
    자리를 옮기면 여기서 깨진다. 2026-07-20 실사고(요약기=최상위 / persist=equity 하위 → 패널이
    항상 count 0)의 회귀 락이다. 같은 이유로 journal_emit 계열도 함께 잠근다.
    """
    from trade.infra.runtime.shadow_lifecycle import ShadowBook

    book = ShadowBook(tmp_path / "cf", run_id="placement-20260720010000-ab12")
    book.capital_halt_episodes.append(
        {"kind": "daily_loss", "value_pct": -3.1, "limit_pct": -3.0, "at": "2026-07-20T01:00:00+00:00"}
    )
    book.journal_emit_failure_total = 7
    book.journal_emit_failures.append(
        {"event_type": "TRADE_CLOSED", "trade_id": "T1", "error": "boom", "at": "2026-07-20T02:00:00+00:00"}
    )
    book._persist()

    persisted = json.loads((tmp_path / "cf" / "shadow_book.json").read_text(encoding="utf-8"))
    ch = surface_export.capital_halt_summary(persisted)
    assert ch["count"] == 1 and ch["by_kind"] == {"daily_loss": 1}
    jh = surface_export.journal_health_summary(persisted)
    assert jh["emit_failure_total"] == 7          # 단조 총계(표본 1건보다 큼 — 캡 과소계상 차단)
    assert jh["sample_count"] == 1
    assert jh["most_recent"]["trade_id"] == "T1"


def test_journal_health_absent_is_honest_empty(tmp_path):
    """추적 필드 부재는 UNKNOWN — 실패 0 으로 세탁하지 않는다."""
    _write_shadow_book(tmp_path)
    st = _settings(tmp_path)
    jh = surface_export.build_surface_snapshot(st, now=_NOW)["performance"]["journal_health"]
    assert jh == {
        "tracking_status": "UNKNOWN",
        "emit_failure_total": None,
        "sample_count": 0,
        "most_recent": None,
        "restore_corruption_total": 0,
    }


def test_book_persist_failure_history_is_projected_after_storage_recovers(tmp_path, monkeypatch):
    from trade.infra.runtime import shadow_lifecycle as sl

    real_write = sl.write_json
    attempts = 0

    def _fail_three_then_write(path, payload):
        nonlocal attempts
        # book 저장만 실패시킨다 — degraded sidecar(별도 파일)까지 세면 book 실패 횟수가 줄어
        # 테스트 의도(book write 3회 실패)가 깨진다(2026-07-20 sidecar 도입 후 정정).
        if path.name != "shadow_book.json":
            real_write(path, payload)
            return
        attempts += 1
        if attempts <= 3:
            raise OSError("disk full")
        real_write(path, payload)

    monkeypatch.setattr(sl, "write_json", _fail_three_then_write)
    book = sl.ShadowBook(tmp_path, run_id="surface-20260720010000-ab12")
    for _ in range(4):
        book._persist()

    raw = json.loads((tmp_path / "shadow_book.json").read_text(encoding="utf-8"))
    summary = surface_export.book_persist_health_summary(raw)
    assert summary["failure_total"] == 3
    assert summary["consecutive_failures"] == 0
    assert summary["degraded"] is False
    assert "disk full" in summary["most_recent"]["error"]


def test_journal_health_total_never_below_sample_count():
    """총계가 손상/부재여도 표본 수 아래로 내려가지 않는다(누락률 분자 과소계상 차단)."""
    samples = [{"event_type": "FILL", "trade_id": f"T{i}", "at": f"2026-07-20T0{i}:00:00+00:00"}
               for i in range(1, 4)]
    for bad_total in (None, -5, "3", True):
        jh = surface_export.journal_health_summary(
            {"equity": {"journal_emit_failures": samples, "journal_emit_failure_total": bad_total}}
        )
        assert jh["emit_failure_total"] == 3, bad_total


def test_journal_health_declared_tracked_but_malformed_fields_is_broken():
    jh = surface_export.journal_health_summary({
        "equity": {
            "measurement_tracking_status": "TRACKED",
            "journal_emit_failures": "not-a-list",
            "journal_emit_failure_total": 0,
        }
    })
    assert jh["tracking_status"] == "BROKEN"


def test_broken_shadow_book_capital_halt_schema_consistent(tmp_path):
    """손상 book 도 capital_halt 키 유지(스키마 일관·소비자가 KeyError 안 나게)."""
    st = _settings(tmp_path)
    bp = _shadow_book_path(tmp_path)
    bp.parent.mkdir(parents=True, exist_ok=True)
    bp.write_text("<<corrupt>>", encoding="utf-8")
    ch = surface_export.build_surface_snapshot(st, now=_NOW)["performance"]["capital_halt"]
    assert ch == {"count": 0, "by_kind": {}, "most_recent": None}


def test_broken_shadow_book_yields_error(tmp_path):
    st = _settings(tmp_path)  # shadow
    bp = _shadow_book_path(tmp_path)
    bp.parent.mkdir(parents=True, exist_ok=True)
    bp.write_text("<<corrupt shadow book>>", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["positions"]["error"] is not None
    assert snap["positions"]["book_source"] == "shadow_book"
    assert snap["performance"]["error"] is not None


@pytest.mark.parametrize("content", ["null", "[1, 2]"])
def test_non_dict_shadow_book_is_broken_not_unknown(tmp_path, content):
    st = _settings(tmp_path)
    bp = _shadow_book_path(tmp_path)
    bp.parent.mkdir(parents=True, exist_ok=True)
    bp.write_text(content, encoding="utf-8")

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["positions"]["error"] is not None
    assert snap["performance"]["journal_health"]["tracking_status"] == "BROKEN"


# ── W6-S1/S2: shadow position R 지표 + situation 재파생 ─────────────────────────────
def test_shadow_position_r_metrics_parity_and_honest_mae():
    from trade.shared.quant.risk_metrics import unrealized_r_multiple
    rec = _shadow_pos_record("005930", last_seen=106.0)  # entry 100·psr 10·high_water 115
    view = surface_export._shadow_position_view(rec)
    # r_now·mfe_r = 공용 SSOT(unrealized_r_multiple) 산출 — shadow_perf_reader._open_row 와 동일 공식.
    assert view["r_now"] == unrealized_r_multiple(106.0, 100.0, 10.0) == 0.6
    assert view["mfe_r"] == max(0.0, unrealized_r_multiple(115.0, 100.0, 10.0)) == 1.5
    assert view["mae_r"] is None   # low_water_price 부재(구 레코드) → honest-blank


def test_shadow_position_mae_sourced_from_low_water():
    """W6-S1b: low_water_price 직렬화 → mae_r = min(0, R(low_water)) 실소싱(mfe 동형·SSOT 공식)."""
    from trade.shared.quant.risk_metrics import unrealized_r_multiple
    rec = _shadow_pos_record("005930", last_seen=106.0)  # entry 100·psr 10
    rec["position"]["low_water_price"] = 94.0             # 진입가 아래 running low
    view = surface_export._shadow_position_view(rec)
    assert view["mae_r"] == min(0.0, unrealized_r_multiple(94.0, 100.0, 10.0)) == -0.6


def test_shadow_position_mae_floored_at_zero():
    """low_water == entry(불리 여정 없음) → mae_r=0.0(min(0,·) floor·양수 불가)."""
    rec = _shadow_pos_record("005930", last_seen=106.0)
    rec["position"]["low_water_price"] = 100.0
    view = surface_export._shadow_position_view(rec)
    assert view["mae_r"] == 0.0


def test_shadow_position_mfe_floored_at_zero():
    # high_water == entry(여정 없음) → mfe_r=0.0(음수 유리여정 없음·floor).
    rec = _shadow_pos_record("005930", last_seen=98.0)
    rec["position"]["high_water_price"] = 100.0
    view = surface_export._shadow_position_view(rec)
    assert view["mfe_r"] == 0.0
    assert view["r_now"] == -0.2   # (98-100)/10


def test_shadow_position_missing_psr_yields_none_r():
    # per_share_risk 부재/0 → R 산출 불가 → r_now/mfe_r None(뷰는 정상 생성·current_price 는 보존).
    rec = _shadow_pos_record("005930", last_seen=106.0)
    del rec["position"]["per_share_risk"]
    view = surface_export._shadow_position_view(rec)
    assert view is not None
    assert view["current_price"] == 106.0
    assert view["r_now"] is None and view["mfe_r"] is None


def test_position_situation_unregistered_strategy_is_honest_none():
    # 미등록 strategy_id → resolve_strategy_id None → situation/target_policy None(honest-skip).
    rec = _shadow_pos_record("005930")
    rec["position"]["strategy_id"] = "ZZ_not_a_real_strategy"
    view = surface_export._shadow_position_view(rec)
    assert view["situation"] is None and view["target_policy"] is None


def test_scenario_situation_rederived_from_playbook():
    # 시나리오 situation = playbook 재파생(resolve_strategy 레지스트리 SSOT). 미등록 playbook → None.
    from trade.strategy.strategy_spec import resolve_strategy
    spec = resolve_strategy("value_pullback_buy")
    sec = surface_export.build_scenarios_section([_scenario()], [])
    w = sec["watching"][0]
    if spec is not None:
        assert w["situation"] == spec.situation
    else:
        assert w["situation"] is None


def test_shadow_book_filename_matches_producer(tmp_path):
    # drift-guard(원칙 A): surface_export 의 로컬 상수 == shadow_lifecycle 의 SSOT 사설 상수.
    from trade.infra.runtime.shadow_lifecycle import _BOOK_FILENAME

    assert surface_export.SHADOW_BOOK_FILENAME == _BOOK_FILENAME


def test_broken_candidate_file_yields_error(tmp_path):
    st = _settings(tmp_path)
    cdir = candidates_dir(tmp_path / "observe")
    cdir.mkdir(parents=True, exist_ok=True)
    (cdir / "KR_PREMARKET_20260615.json").write_text("{bad", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["candidates"]["error"] is not None


def test_latest_candidate_picks_newest_by_mtime_not_filename(tmp_path):
    # 같은 날 PREMARKET(먼저) + INTRADAY(나중) 스캔이 있으면 대시보드는 **더 최근**(intraday)을 잡아야.
    # 파일명 정렬은 P>I 라 항상 stale PREMARKET 을 골랐다(회귀 가드). mtime 을 명시 설정해 결정론.
    import os

    cdir = candidates_dir(tmp_path / "observe")
    cdir.mkdir(parents=True, exist_ok=True)
    pre = cdir / "KR_PREMARKET_20260715.json"
    intr = cdir / "KR_INTRADAY_20260715.json"
    write_json(pre, {"created_at_utc": "2026-07-15T04:47:00+00:00",
                     "candidates": [{"rank": 1, "symbol": "005930", "context_score": 80.0}]})
    write_json(intr, {"created_at_utc": "2026-07-15T04:50:00+00:00",
                      "candidates": [{"rank": 1, "symbol": "000660", "context_score": 81.0}]})
    os.utime(pre, (1_000_000, 1_000_000))    # older
    os.utime(intr, (1_000_180, 1_000_180))   # newer (3 min later, like the live 13:47 vs 13:50)

    sec = surface_export._read_latest_candidate(cdir, "KR", _NOW)
    assert sec["latest_file"] == "KR_INTRADAY_20260715.json"
    assert sec["items"][0]["symbol"] == "000660"


# ── redaction: 계좌·키 문자열이 스냅샷에 절대 미포함 ──────────────────────────────────
def test_snapshot_carries_no_credential_dummies(tmp_path):
    st = _settings(
        tmp_path,
        KIS_ACCOUNT_NO=_DUMMY_ACCT,
        KIS_APP_KEY=_DUMMY_APPKEY,
        KIS_APP_SECRET=_DUMMY_APPSEC,
    )
    sdir = _state_dir(tmp_path)
    ScenarioQueueStore(scenario_queue_path(sdir)).enqueue(_scenario(), now=_NOW)
    RuntimeStateStore(_partition_state_dir(tmp_path)).save(
        RuntimeState(positions={"005930": _position()}, declared_external=frozenset())
    )
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    blob = json.dumps(snap, ensure_ascii=False)
    for dummy in (_DUMMY_ACCT, _DUMMY_APPKEY, _DUMMY_APPSEC):
        assert dummy not in blob


# ── atomic export round-trip ─────────────────────────────────────────────────────
def test_export_writes_readable_snapshot(tmp_path):
    st = _settings(tmp_path)
    out = surface_export.export_surface_snapshot(st, now=_NOW)
    assert out == surface_snapshot_path(str(tmp_path / "observe"))
    loaded = json.loads(out.read_text(encoding="utf-8"))
    assert loaded["schema_version"] == "surface_snapshot.v1"
    assert "system" in loaded and "positions" in loaded


def test_export_dest_override(tmp_path):
    st = _settings(tmp_path)
    dest = tmp_path / "custom" / "snap.json"
    out = surface_export.export_surface_snapshot(st, now=_NOW, dest=dest)
    assert out == dest and dest.exists()


# ── 러너 export 스레드 fail-soft ──────────────────────────────────────────────────
def test_scheduler_export_failure_is_swallowed(tmp_path, monkeypatch):
    st = _settings(tmp_path)
    scheduler = _SurfaceExportScheduler(st, stop=threading.Event())

    def _boom(_settings):
        raise ValueError("disk gone")

    monkeypatch.setattr(surface_export, "export_surface_snapshot", _boom)
    # must NOT raise — a broken export can never crash the trade tick
    scheduler._export_once()
    assert scheduler._fail_count == 1


def test_scheduler_export_failure_rewarns_every_n(tmp_path, monkeypatch, caplog):
    """지속 export 실패가 최초 1회 warning 후 영영 소실되지 않는다 — re-intake 와 동일 클래스
    (`_log_failsoft_failure`): 최초 + 매 _FAILURE_REWARN_EVERY 회마다 warning, 사이는 debug, 성공 시 리셋."""
    import logging

    st = _settings(tmp_path)
    scheduler = _SurfaceExportScheduler(st, stop=threading.Event())

    def _boom(_settings):
        raise ValueError("disk gone")

    monkeypatch.setattr(surface_export, "export_surface_snapshot", _boom)
    n = runner._FAILURE_REWARN_EVERY
    levels: list[str] = []
    with caplog.at_level(logging.DEBUG, logger="trade.infra.runner"):
        for _ in range(n + 1):  # n+1 회 연속 실패
            caplog.clear()
            scheduler._export_once()
            rec = [
                r for r in caplog.records
                if r.msg in ("surface_export_failed", "surface_export_failed_again")
            ][-1]
            levels.append(rec.levelname)
            assert rec.consecutive_failures == len(levels)
    assert levels[0] == "WARNING"        # 1회차 = warning
    assert levels[1] == "DEBUG"          # 2회차 = debug
    assert levels[n - 1] == "WARNING"    # n회차(= _FAILURE_REWARN_EVERY 배수) = 재승격 warning
    assert levels[n] == "DEBUG"          # n+1회차 = 다시 debug
    # 성공 시 카운트 리셋 → 다음 실패는 다시 warning(최초 취급).
    monkeypatch.setattr(surface_export, "export_surface_snapshot", lambda _s: None)
    scheduler._export_once()
    assert scheduler._fail_count == 0


def test_scheduler_run_stops_and_exports(tmp_path, monkeypatch):
    st = _settings(tmp_path, SURFACE_EXPORT_SEC="0.01")
    stop = threading.Event()
    scheduler = _SurfaceExportScheduler(st, stop=stop)
    calls: list[int] = []

    def _count(_settings):
        calls.append(1)

    monkeypatch.setattr(surface_export, "export_surface_snapshot", _count)
    t = threading.Thread(target=scheduler.run, daemon=True)
    t.start()
    # let it export at least once, then signal stop and join
    while not calls:
        pass
    stop.set()
    t.join(timeout=2.0)
    assert not t.is_alive()
    assert len(calls) >= 1


# ── 전략 카드 items 투영 + sector_rs 섹션 (대시보드 전략카드/섹터 우세 슬라이스) ────────────


def test_candidates_items_project_strategy_labels_and_sector_flag():
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [
            {
                "rank": 1, "symbol": "005930", "context_score": 82.0,
                "scan_strategy": "SCREENER_SEPA_STAGE2",
                "scan_strategies": ["SCREENER_SEPA_STAGE2", "SCREENER_SWING_QUALITY", 42],
                "entry_strategy": "BREAKOUT_WAIT",
                "candidate_types": ["SWING_BREAKOUT"],
                "style": "SWING",
                "engine_votes": ["SECTOR_LEADING", "RANGE_EXPANSION", {"not": "str"}],
                "opaque_extra": "DROP-ME",
            },
            {"rank": 2, "symbol": "000660", "context_score": 70.0,
             "engine_votes": ["SECTOR_LAGGING"]},
            {"rank": 3, "symbol": "035720", "context_score": 60.0},
        ],
    }
    sec = surface_export.build_candidates_section(doc, "KR_PREMARKET_20260615.json", now=_NOW)
    assert len(sec["items"]) == 3
    first = sec["items"][0]
    assert first["scan_strategy"] == "SCREENER_SEPA_STAGE2"
    assert first["scan_strategies"] == ["SCREENER_SEPA_STAGE2", "SCREENER_SWING_QUALITY"]
    assert first["entry_strategy"] == "BREAKOUT_WAIT"
    assert first["candidate_types"] == ["SWING_BREAKOUT"]
    assert first["sector_rs_flag"] == "LEADING"
    assert sec["items"][1]["sector_rs_flag"] == "LAGGING"
    # 라벨 도입 전 파일(구파일) = None 정직 투영 (대시보드 "미라벨" 카드)
    assert sec["items"][2]["scan_strategy"] is None
    assert sec["items"][2]["sector_rs_flag"] is None
    assert "opaque_extra" not in json.dumps(sec)
    # 전략 어휘 = 검색식 레지스트리 파생(발화 0 전략 빈 카드용)
    assert "SCREENER_SEPA_STAGE2" in sec["strategy_vocab"]
    assert len(sec["strategy_vocab"]) >= 10


def test_candidates_empty_sections_still_carry_vocab_and_items_shape():
    for sec in (
        surface_export.build_candidates_section(None, None, now=_NOW),
        surface_export._broken_candidates_section("boom"),
    ):
        assert sec["items"] == []
        assert isinstance(sec["strategy_vocab"], list) and sec["strategy_vocab"]


def test_read_sector_rs_absent_broken_and_present(tmp_path):
    from trade.shared.paths import sector_rs_snapshot_path

    # 부재 = honest-blank
    sec = surface_export._read_sector_rs(tmp_path, _NOW)
    assert sec["sectors"] == [] and sec["blank_reason"] and sec["error"] is None
    # 손상 = broken
    p = sector_rs_snapshot_path(tmp_path, market="KR")
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text("{corrupt", encoding="utf-8")
    sec = surface_export._read_sector_rs(tmp_path, _NOW)
    assert sec["error"] and sec["sectors"] == []
    # 정상 = 화이트리스트 투영 + freshness
    p.write_text(json.dumps({
        "schema_version": "sector_rs.v1", "market": "KR", "ref_date": "20260612",
        "asof": "2026-06-15T00:00:00+00:00",
        "sectors": [
            {"sector": "반도체", "rs_pct": 2.5, "cap_weighted_return_pct": 3.0,
             "market_return_pct": 0.5, "rank": 1, "n_sectors": 5, "member_count": 12,
             "is_leading": True, "is_lagging": False, "opaque": "DROP-ME"},
            "garbage-row",
        ],
    }), encoding="utf-8")
    sec = surface_export._read_sector_rs(tmp_path, _NOW)
    assert sec["error"] is None and len(sec["sectors"]) == 1
    row = sec["sectors"][0]
    assert row["sector"] == "반도체" and row["is_leading"] is True and row["rank"] == 1
    assert "opaque" not in json.dumps(sec)
    assert sec["freshness"] in ("fresh", "recent", "stale")


def test_build_surface_snapshot_includes_sector_rs_section(tmp_path):
    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    assert "sector_rs" in snap
    assert snap["sector_rs"]["sectors"] == []  # 스냅샷 파일 없음 = honest-blank


# ── W6-S4: 후보→시나리오 전환 퍼널 섹션 ─────────────────────────────────────────────
def test_build_intake_funnel_section_blank_when_none():
    section = surface_export.build_intake_funnel_section(None, now=_NOW)
    assert section["candidates"] is None
    assert section["skipped_by_reason"] == {} and section["entry2_by_source"] == {}
    assert section["blank_reason"] is not None and section["error"] is None
    assert section["freshness"] == "unknown"


def test_build_intake_funnel_section_projects_and_sanitizes():
    doc = {
        "schema_version": surface_export.SCENARIO_INTAKE_SUMMARY_SCHEMA,
        "generated_at_utc": "2026-07-11T04:00:00+00:00",
        "trading_date": "2026-07-11",
        "scan_profile": "premarket_daily",
        "candidates": 5,
        "converted": 3,
        "skipped_total": 2,
        "intake_rate": 0.6,
        "skipped_by_reason": {"rr_below_floor": 1, "evidence_conflict": 1, "bad": "x"},
        "entry2_by_source": {"structure": 2, "range_frac": 1},
        "intake_by_playbook": {"INTRADAY_ORB": {"converted": 3, "skipped": 0, "junk": None}},
    }
    section = surface_export.build_intake_funnel_section(doc, now=_NOW)
    assert section["candidates"] == 5 and section["converted"] == 3
    assert section["intake_rate"] == 0.6
    # 비-정수 카운트("bad": "x")는 sanitize 로 드롭(JSON 오염 차단).
    assert section["skipped_by_reason"] == {"rr_below_floor": 1, "evidence_conflict": 1}
    assert section["entry2_by_source"] == {"structure": 2, "range_frac": 1}
    assert section["intake_by_playbook"]["INTRADAY_ORB"] == {"converted": 3, "skipped": 0}
    assert section["error"] is None


def test_read_intake_summary_broken_on_wrong_schema(tmp_path):
    from trade.shared.paths import intake_summary_path

    observe_dir = tmp_path / "observe"
    write_json(intake_summary_path(observe_dir), {"schema_version": "old.v0", "candidates": 1})
    section = surface_export._read_intake_summary(observe_dir, _NOW)
    assert section["error"] is not None and section["candidates"] is None


def test_build_surface_snapshot_includes_intake_funnel_absent_blank(tmp_path):
    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    assert "intake_funnel" in snap
    assert snap["intake_funnel"]["candidates"] is None
    assert snap["intake_funnel"]["error"] is None
    assert snap["intake_funnel"]["blank_reason"] is not None


def test_build_surface_snapshot_reads_durable_intake_summary(tmp_path):
    from trade.entry.scenario_intake import scenarios_from_candidates
    from trade.shared.contracts.candidate_schema import (
        CandidateItem,
        EngineFamilyScores,
        KeyLevels,
    )

    def _cand(symbol):
        return CandidateItem(
            symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
            swing_context_score=80.0, candidate_types=("INTRADAY_MOMENTUM",),
            engine_family_scores=EngineFamilyScores(),
            allowed_playbooks=("INTRADAY_ORB",), key_levels=KeyLevels(support=90.0),
            activation_required=(), risk_flags=(), engine_votes=(), style="DAY",
            scenario_entry=100.0, scenario_stop=90.0, scenario_target=130.0,
            scan_strategy="SCREENER_X", entry_strategy="BREAK_WAIT", invalidation=(),
        )

    observe_dir = tmp_path / "observe"
    scenarios_from_candidates(
        [_cand("A"), _cand("B")], trading_date="2026-07-11", observe_dir=observe_dir
    )
    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    assert snap["intake_funnel"]["candidates"] == 2
    assert snap["intake_funnel"]["converted"] == 2
    assert snap["intake_funnel"]["error"] is None


# ════════════ W0(대시보드): market_context 관통 — "오늘의 판"의 데이터 축 ════════════


def test_candidates_section_projects_market_context():
    """후보 파일 provenance 의 market_regime/market_context 가 표면에 도달한다(구 3키 화이트리스트가
    전부 드롭 — 감사 2026-07-17 최대 발견). 화이트리스트 명시 투영·원문 dict 통짜 전달 금지."""
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [],
        "provenance": {
            "git_sha": "abc", "generator": "g", "run_id": "r",
            "market_regime": "DETERIORATING",
            "market_context": {
                "asof_session": "2026-07-17",
                "computed_at_utc": "2026-07-16T23:30:31+00:00",
                "kospi": {
                    "trend_state": "bull", "volatility_state": "panic",
                    "composite_regime": "bull_panic", "kr_flow_state": "neutral",
                    "breadth_state": "narrow_strength", "advance_decline_ratio": 0.573,
                    "confidence": 0.571,
                    "secret_looking_extra": "DROP-ME",
                    "trend_metrics": {"ma200_dist_pct": 22.1, "ret_63d_pct": 14.3,
                                      "adx_14": 23.1, "vote": 3, "extra": "DROP"},
                    "vol_metrics": {"rv20_annual_pct": 79.8, "rv20_percentile": 98.3,
                                    "atr_pct": 7.82, "atr_percentile": 99.8},
                    "flow_metrics": {"foreign_net_z20": 0.28, "inst_net_z20": -1.01,
                                     "foreign_cum5_krw": -1.0e11, "foreign_cum20_krw": -4.06e13},
                },
                "kosdaq": None,
            },
        },
    }
    sec = surface_export.build_candidates_section(doc, "KR_CLOSE_20260717.json", now=_NOW)
    mc = sec["market_context"]
    assert mc["market_regime"] == "DETERIORATING"
    k = mc["kospi"]
    assert k["composite_regime"] == "bull_panic"
    assert k["trend"]["ma200_dist_pct"] == 22.1 and k["trend"]["vote"] == 3
    assert k["vol"]["rv20_percentile"] == 98.3
    assert k["flow"]["foreign_cum20_krw"] == -4.06e13
    # O-3(거울): 봇 manage 실소비 유효 레짐 투영 — bull+panic → sideways·강등 축 ["vol"]
    # (화면 composite "bull_panic" vs 봇 사고 "sideways" 불일치 봉합·조건 SSOT = effective_demote_axes).
    assert k["effective_manage_regime"] == "sideways"
    assert k["effective_demoted_axes"] == ["vol"]
    assert mc["kosdaq"] is None  # 비-dict → honest None
    dumped = json.dumps(sec)
    assert "DROP-ME" not in dumped and '"extra"' not in dumped  # 화이트리스트 외 드롭


def test_market_context_effective_regime_axes_branches():
    """O-3 분기: flow 단독 강등(["flow"])·무강등(=추세 그대로·빈 축)·bear 불변(빈 축)."""
    def _doc(trend, vol, flow):
        return {
            "created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": [],
            "provenance": {"market_context": {"kospi": {
                "trend_state": trend, "volatility_state": vol, "kr_flow_state": flow,
            }, "kosdaq": None}},
        }
    k = surface_export.build_candidates_section(
        _doc("bull", "calm", "foreign_distrib"), "f.json", now=_NOW)["market_context"]["kospi"]
    assert k["effective_manage_regime"] == "sideways" and k["effective_demoted_axes"] == ["flow"]
    k = surface_export.build_candidates_section(
        _doc("bull", "normal", "neutral"), "f.json", now=_NOW)["market_context"]["kospi"]
    assert k["effective_manage_regime"] == "bull" and k["effective_demoted_axes"] == []
    k = surface_export.build_candidates_section(
        _doc("bear", "panic", "foreign_distrib"), "f.json", now=_NOW)["market_context"]["kospi"]
    assert k["effective_manage_regime"] == "bear" and k["effective_demoted_axes"] == []


def test_candidates_section_market_context_absent_is_honest_blank():
    doc = {"created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": []}
    sec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)
    assert sec["market_context"]["kospi"] is None
    assert sec["market_context"]["blank_reason"]


def test_candidates_items_carry_board():
    """후보의 board(KOSPI/KOSDAQ)가 드롭되지 않는다 — 보드별 레짐 귀속 표시 축."""
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [
            {"rank": 1, "symbol": "005930", "context_score": 80.0, "board": "KOSPI",
             "engine_votes": []},
            {"rank": 2, "symbol": "247540", "context_score": 70.0, "board": "KOSDAQ",
             "engine_votes": []},
        ],
    }
    sec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)
    assert [i["board"] for i in sec["items"]] == ["KOSPI", "KOSDAQ"]
    assert [t["board"] for t in sec["top"]] == ["KOSPI", "KOSDAQ"]


def test_market_context_nan_does_not_crash_json():
    """검수 MINOR: 손상 파일의 리터럴 NaN 이 _broken 게이트를 우회해도 _finite 가 봉합한다 —
    Starlette JSONResponse(allow_nan=False)가 500 을 내던 경로 차단(never-crash-JSON 불변식)."""
    import json as _json

    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": [],
        "provenance": {"market_context": {"kospi": {
            "composite_regime": "bull_panic",
            "advance_decline_ratio": float("nan"), "confidence": float("inf"),
            "trend_metrics": {"adx_14": float("nan"), "vote": 3},
            "vol_metrics": {"rv20_annual_pct": float("nan")},
            "flow_metrics": {"foreign_cum20_krw": float("-inf")},
        }, "kosdaq": None}},
    }
    sec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)
    # allow_nan=False 로 직렬화 가능해야(= NaN/inf 가 None 으로 봉합됨)
    _json.dumps(sec, allow_nan=False)
    k = sec["market_context"]["kospi"]
    assert k["advance_decline_ratio"] is None and k["confidence"] is None
    assert k["trend"]["adx_14"] is None and k["trend"]["vote"] == 3.0  # 유한값은 보존
    assert k["flow"]["foreign_cum20_krw"] is None


def test_market_context_blank_shapes_match():
    """검수 NIT: 3 blank 경로가 정상 경로와 같은 최상위 키(asof_session/computed_at_utc 포함).

    SH-8.9(2026-07-22): 3경로(doc=None·broken·doc 있으나 market_context 없음) 전부 이제 단일 함수
    ``_read_market_context``로 수렴(캐시 폴백 통합) — "source" 키도 정상 경로와 완전히 동일해졌다
    (이전엔 blank 전용 헬퍼가 별도로 6키만 반환해 정상 경로의 7번째 키[source]와 미묘하게 어긋났다).
    """
    normal_keys = {"market_regime", "asof_session", "computed_at_utc", "kospi", "kosdaq",
                   "source", "blank_reason"}
    none_doc = surface_export.build_candidates_section(None, None, now=_NOW)
    assert set(none_doc["market_context"]) == normal_keys
    broken = surface_export._broken_candidates_section("boom")
    assert set(broken["market_context"]) == normal_keys


# ════════════ W2: news_digest 투영 — 봇이 실참조한 뉴스만 ════════════


def test_candidates_section_projects_news_digest():
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": [],
        "provenance": {"news_digest": [
            {"symbol": "005930", "rank": 1, "title": "삼성전자 대규모 수주",
             "published_at": "2026-07-18T01:00:00+00:00",
             "tags": ["CATALYST_ORDER_WIN", "NEWS_VELOCITY_SURGE"]},
            {"symbol": "", "title": "심볼 없음 drop"},
            {"symbol": "000660", "title": ""},          # 제목 없음 drop
            "garbage",
            {"symbol": "247540", "rank": "x", "title": "T" * 300, "tags": "notalist"},
        ]},
    }
    sec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)
    rows = sec["news_digest"]
    assert [r["symbol"] for r in rows] == ["005930", "247540"]
    assert rows[0]["tags"] == ["CATALYST_ORDER_WIN", "NEWS_VELOCITY_SURGE"]
    assert len(rows[1]["title"]) == 200 and rows[1]["rank"] is None and rows[1]["tags"] == []


def test_news_digest_absent_is_empty_list():
    sec = surface_export.build_candidates_section(
        {"created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": []}, "f.json", now=_NOW)
    assert sec["news_digest"] == []
    assert surface_export.build_candidates_section(None, None, now=_NOW)["news_digest"] == []


def test_news_digest_title_cleaning_defends_old_files():
    """구파일(producer 정리 전)의 <b> 마크업·HTML 엔티티도 표시 전 제거."""
    doc = {"created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": [],
           "provenance": {"news_digest": [
               {"symbol": "024110", "title": "<b>은행</b>권 &quot;하투&quot; 불붙나"}]}}
    sec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)
    assert sec["news_digest"][0]["title"] == '은행권 "하투" 불붙나'


# ── 슬라이스 D: forecast_trace 화이트리스트 투영(표면 재계산 0) ───────────────────────────
def test_shadow_position_forecast_trace_passthrough_and_honest_none():
    rec = _shadow_pos_record("005930", last_seen=106.0)
    # 부재(구 book) = None(honest 미표시).
    assert surface_export._shadow_position_view(rec)["forecast_trace"] is None
    # 스탬프 존재 = 그대로 투영(재계산·필드 발명 0).
    tr = {"lean": "add", "score": 1.34, "n_axes": 3, "regime_bias": 0.4,
          "thesis_bias": 0.0, "catalyst_bias": 0.13, "sector_bias": -0.2, "at": "2026-07-19T01:00:00+00:00"}
    rec["last_forecast"] = tr
    assert surface_export._shadow_position_view(rec)["forecast_trace"] == tr
    # 파손(비dict) = None.
    rec["last_forecast"] = "corrupt"
    assert surface_export._shadow_position_view(rec)["forecast_trace"] is None


def test_market_context_projects_posture_layer():
    """다층 국면(owner 2026-07-19): posture 라벨 + 단기 메트릭이 표면에 도달·부재는 honest None."""
    board = {
        "trend_state": "bull", "volatility_state": "panic", "composite_regime": "bull_panic",
        "posture": "correction_in_uptrend",
        "posture_metrics": {"ret_20d_pct": -19.8, "dd_from_high_60d_pct": -26.9,
                            "ma20_dist_pct": -16.5, "ma50_dist_pct": -14.0,
                            "short_state": "down", "extra": "DROP"},
    }
    doc = {
        "created_at_utc": "2026-07-19T00:00:00+00:00", "candidates": [],
        "provenance": {"git_sha": "a", "generator": "g", "run_id": "r",
                       "market_context": {"kospi": board, "kosdaq": {"trend_state": "bear"}}},
    }
    sec = surface_export.build_candidates_section(doc, "KR_CLOSE_20260719.json", now=_NOW)
    k = sec["market_context"]["kospi"]
    assert k["posture"] == "correction_in_uptrend"
    assert k["short"]["ret_20d_pct"] == -19.8
    assert k["short"]["dd_from_high_60d_pct"] == -26.9
    assert '"extra"' not in json.dumps(sec)  # 화이트리스트 외 드롭
    # posture 미산출(구 스냅샷/미분류) = None + short 전부 None(honest).
    kd = sec["market_context"]["kosdaq"]
    assert kd["posture"] is None
    assert kd["short"]["ret_20d_pct"] is None


# ------------------------------------- W0 오늘의 판: 같은 거래일 daily→intraday market_context 폴백
def test_market_context_falls_back_to_same_date_daily_scan(tmp_path):
    """market_context 는 daily 프로파일(PREMARKET/CLOSE)에서만 산출된다(설계). 최신 파일이 INTRADAY
    (미산출)여도 **같은 trading_date** 의 PREMARKET 산출분을 이식해 오늘의 판이 장중 내내 빈칸이
    되지 않아야 한다(2026-07-20 owner 실화면 실사고). 출처(scan_mode)는 정직 스탬프."""
    import os
    import time as _t

    st = _settings(tmp_path)
    cdir = tmp_path / "observe" / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    mc = {"asof_session": "2026-07-18", "computed_at_utc": "2026-07-20T04:40:04+00:00",
          "kospi": {"composite_regime": "bull"}}
    write_json(cdir / "KR_PREMARKET_2026-07-20.json", {
        "trading_date": "2026-07-20", "scan_mode": "PREMARKET",
        "created_at_utc": "2026-07-20T04:40:04+00:00",
        "provenance": {"market_regime": "bull", "market_context": mc},
        "candidates": [],
    })
    _t.sleep(0.02)
    write_json(cdir / "KR_INTRADAY_2026-07-20.json", {
        "trading_date": "2026-07-20", "scan_mode": "INTRADAY",
        "created_at_utc": "2026-07-20T04:44:00+00:00",
        "provenance": {},  # INTRADAY = market_context 미산출(설계)
        "candidates": [],
    })
    # 최신 = INTRADAY 보장(mtime)
    os.utime(cdir / "KR_INTRADAY_2026-07-20.json")

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]
    assert sec["blank_reason"] is None, "같은 날 PREMARKET 산출분이 있는데 빈칸"
    assert sec["asof_session"] == "2026-07-18"
    assert (sec.get("source") or {}).get("scan_mode") == "PREMARKET"  # 출처 정직 스탬프
    assert snap["candidates"]["latest_file"].startswith("KR_INTRADAY")  # 후보 자체는 최신 파일 유지


def test_market_context_never_crosses_trading_date(tmp_path):
    """폴백은 같은 trading_date 안에서만 — 전일 레짐을 오늘 판으로 위장하면 안 된다."""
    import os
    import time as _t

    st = _settings(tmp_path)
    cdir = tmp_path / "observe" / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / "KR_PREMARKET_2026-07-17.json", {
        "trading_date": "2026-07-17", "scan_mode": "PREMARKET",
        "provenance": {"market_context": {"asof_session": "2026-07-16"}},
        "candidates": [],
    })
    _t.sleep(0.02)
    write_json(cdir / "KR_INTRADAY_2026-07-20.json", {
        "trading_date": "2026-07-20", "scan_mode": "INTRADAY",
        "provenance": {}, "candidates": [],
    })
    os.utime(cdir / "KR_INTRADAY_2026-07-20.json")

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]
    assert sec["blank_reason"] is not None, "전일 market_context 가 오늘 판으로 위장됨"


# ------------------------------------- SH-8.9: 스캔-비의존 지수 캐시 폴백 (owner 2026-07-22)
def _write_fallback_file(tmp_path, *, kospi_trend="bull") -> None:
    """market_context_builder.refresh_market_context_cache_fallback 산출물 형태를 직접 write
    (그 함수 자체의 정확성은 test_market_context_builder.py 소관 — 여기는 소비 측만 검증)."""
    from trade.shared.paths import market_context_fallback_path

    fb = {
        "asof_session": "2026-07-22",
        "computed_at_utc": "2026-07-22T00:05:00+00:00",
        "kospi": {"microstructure": "unknown", "confidence": 2 / 7, "trend_state": kospi_trend,
                   "volatility_state": "calm", "composite_regime": f"{kospi_trend}_calm"},
        "kosdaq": {"microstructure": "unknown", "confidence": 2 / 7, "trend_state": "sideways",
                    "volatility_state": "normal", "composite_regime": "sideways_normal"},
        "data_sources": {"index_regime": "krx_index_ohlcv"},
        "source_fingerprint": "kospi:20260721:270|kosdaq:20260721:266",
        "kospi_bar_count": 270,
        "kosdaq_bar_count": 266,
    }
    write_json(market_context_fallback_path(_state_dir(tmp_path)), fb)


def test_market_context_cache_fallback_used_when_no_candidate_file(tmp_path):
    """owner 결함 재현: 스캔이 한 번도 안 돌아(candidate 파일 0건) 재기동 직후여도 저장된 지수 캐시
    폴백이 있으면 "오늘의 판"이 빈칸이 아니라 실값으로 채워지고, 출처가 캐시 재계산임을 정직 스탬프."""
    st = _settings(tmp_path)
    _write_fallback_file(tmp_path)

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]
    assert sec["blank_reason"] is None
    assert sec["kospi"]["trend_state"] == "bull"
    assert sec["kospi"]["volatility_state"] == "calm"
    assert sec["kospi"]["composite_regime"] == "bull_calm"
    assert sec["source"]["kind"] == "index_cache_fallback"
    assert sec["source"]["computed_at_utc"] == "2026-07-22T00:05:00+00:00"
    assert sec["source"]["kospi_bar_count"] == 270


def test_market_context_cache_fallback_used_when_candidate_has_no_context(tmp_path):
    """후보 파일은 있지만(스캔은 돌았지만) market_context 가 전혀 없을 때(INTRADAY 뿐이고 같은 날
    daily 산출분도 없을 때)도 폴백이 개입한다 — _read_latest_candidate 의 daily-relay 폴백과 SH-8.9
    캐시 폴백이 순서대로(파일 우선 → 캐시 재계산) 작동."""
    st = _settings(tmp_path)
    cdir = tmp_path / "observe" / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / "KR_INTRADAY_2026-07-22.json", {
        "trading_date": "2026-07-22", "scan_mode": "INTRADAY",
        "provenance": {}, "candidates": [],
    })
    _write_fallback_file(tmp_path)

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]
    assert sec["blank_reason"] is None
    assert sec["kospi"]["trend_state"] == "bull"
    assert sec["source"]["kind"] == "index_cache_fallback"
    # 후보 자체는 진짜 스캔 파일 유지(폴백은 market_context 만 대체 — 위조 아님).
    assert snap["candidates"]["latest_file"] == "KR_INTRADAY_2026-07-22.json"


def test_market_context_cache_fallback_used_when_candidate_context_is_hollow(tmp_path):
    """⚠️ 실사고 재현(2026-07-22): 후보 파일이 market_context **키는 갖되 값이 전부 None 인 껍데기**를
    실었을 때도 폴백이 개입해야 한다.

    기존 폴백은 ``mc is None`` 만 검사해 이 경우를 "값이 있다"로 오판하고 껍데기를 그대로 화면에
    투영했다. 폴백 파일은 바로 옆에서 정상 로드되는데도 쓰이지 않아, owner 화면의 "오늘의 판"이
    봇 재기동 후에도 계속 빈칸이었다. 위 두 테스트가 **키 부재**만 덮고 있어 이 구멍이 통과했다.
    """
    st = _settings(tmp_path)
    cdir = tmp_path / "observe" / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / "KR_INTRADAY_2026-07-22.json", {
        "trading_date": "2026-07-22", "scan_mode": "INTRADAY", "candidates": [],
        "provenance": {
            # 실제 사고 데이터 모양 그대로 — 7키가 다 있으나 board 값이 전부 비어 있다.
            "market_regime": None,
            "market_context": {
                "market_regime": None, "asof_session": None, "computed_at_utc": None,
                "kospi": {}, "kosdaq": {},
            },
            "market_context_source": {
                "file": "KR_PREMARKET_2026-07-22.json", "scan_mode": "PREMARKET",
                "created_at_utc": "2026-07-21T23:44:22+00:00",
            },
        },
    })
    _write_fallback_file(tmp_path)

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]

    assert sec["kospi"]["composite_regime"] == "bull_calm"
    # 출처도 껍데기가 가리키던 PREMARKET 파일이 아니라 폴백으로 정직하게 바뀌어야 한다.
    assert sec["source"]["kind"] == "index_cache_fallback"
    assert sec["source"]["kospi_bar_count"] == 270


def test_market_context_hollow_detector_keeps_real_scan_values(tmp_path):
    """껍데기 판정이 **실값 스캔 산출까지 폴백으로 덮어쓰면 안 된다**(SH-8.9 우선순위 설계 유지).

    한 board 만 실값이어도 스캔 산출로 취급한다 — 폴백은 '표시할 판이 아예 없을 때'의 수단이다.
    """
    st = _settings(tmp_path)
    cdir = tmp_path / "observe" / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / "KR_INTRADAY_2026-07-22.json", {
        "trading_date": "2026-07-22", "scan_mode": "INTRADAY", "candidates": [],
        "provenance": {"market_context": {
            "kospi": {"trend_state": "bear", "composite_regime": "bear_elevated"},
            "kosdaq": {},   # 한쪽이 비어도 스캔 산출이다
        }},
    })
    _write_fallback_file(tmp_path)

    sec = surface_export.build_surface_snapshot(st, now=_NOW)["candidates"]["market_context"]

    assert sec["kospi"]["composite_regime"] == "bear_elevated"   # 폴백(bull_calm)이 아니다
    assert (sec.get("source") or {}).get("kind") != "index_cache_fallback"


def test_market_context_candidate_file_takes_priority_over_cache_fallback(tmp_path):
    """후보 파일에 실제 market_context 가 있으면(스캔 시점 사실) 캐시 폴백보다 항상 우선한다."""
    st = _settings(tmp_path)
    cdir = tmp_path / "observe" / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    scan_mc = {"asof_session": "2026-07-22", "computed_at_utc": "2026-07-22T05:00:00+00:00",
               "kospi": {"trend_state": "bear", "composite_regime": "bear_panic"}}
    write_json(cdir / "KR_PREMARKET_2026-07-22.json", {
        "trading_date": "2026-07-22", "scan_mode": "PREMARKET",
        "provenance": {"market_context": scan_mc}, "candidates": [],
    })
    _write_fallback_file(tmp_path, kospi_trend="bull")  # 폴백은 다른 값 — 우선순위 검증용 미끼

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]
    assert sec["kospi"]["trend_state"] == "bear"  # 스캔값 우선(폴백 무시)
    assert sec["source"] is None  # 직접 산출(daily 파일이 최신) — 폴백 스탬프 없음


def test_market_context_cache_fallback_absent_stays_honest_blank(tmp_path):
    """폴백 파일도 없으면(캐시 warmup 전) 기존과 동일하게 honest blank(위조 없음)."""
    st = _settings(tmp_path)
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]
    assert sec["kospi"] is None
    assert sec["blank_reason"] is not None
    assert sec["source"] is None


# -------------------------------------------- 실시간 미국 지수선물(표시 전용·TTL 캐시·fail-soft)
def test_us_futures_live_ttl_and_failsoft(monkeypatch):
    """①성공 rows 캐시 ②TTL 내 재호출 없음 ③실패 시 마지막 성공값 유지(정직 나이) ④무이력 실패 = blank."""
    calls = {"n": 0}

    def _fake_fetch():
        calls["n"] += 1
        return [{"symbol": "ES=F", "label": "S&P500 선물", "current": 7500.0,
                 "prev_close": 7490.0, "change_pct": 0.13}]

    # 캐시 초기화
    surface_export._us_futures_cache.update(at_mono=None, rows=None, fetched_at_utc=None)

    r1 = surface_export._us_futures_live(fetch_fn=_fake_fetch)
    assert r1["rows"][0]["symbol"] == "ES=F" and r1["blank_reason"] is None
    assert calls["n"] == 1

    r2 = surface_export._us_futures_live(fetch_fn=_fake_fetch)   # TTL(90s) 내 — 재호출 없음
    assert calls["n"] == 1 and r2["rows"] == r1["rows"]

    # TTL 만료 후 실패 → 마지막 성공값 유지(빈칸 안 만듦)
    surface_export._us_futures_cache["at_mono"] = -1e9

    def _boom():
        calls["n"] += 1
        raise RuntimeError("yahoo down")

    r3 = surface_export._us_futures_live(fetch_fn=_boom)
    assert r3["rows"] == r1["rows"] and r3["blank_reason"] is None

    # 무이력 + 실패 = honest blank
    surface_export._us_futures_cache.update(at_mono=None, rows=None, fetched_at_utc=None)
    r4 = surface_export._us_futures_live(fetch_fn=_boom)
    assert r4["rows"] == [] and r4["blank_reason"] is not None


# ── SH-8.12 그룹 C: KIS 실시간 지수·업종이 **표면까지 실제로 흐르는지** ──────────────────────
# 판정 기준 = "provider 가 존재하는가"가 아니라 "스냅샷/대시보드/해석 입력이 그것을 읽는가".


class _StubIndexProvider:
    """KisIndexRealtimeProvider 의 3 메서드만 흉내내는 stub(네트워크 0)."""

    def __init__(self, index, kosdaq, sectors):
        self._index, self._kosdaq, self._sectors = index, kosdaq, sectors
        self.calls: list[str] = []

    def get_index(self):
        self.calls.append("index")
        return self._index

    def get_kosdaq_index(self):
        self.calls.append("kosdaq")
        return self._kosdaq

    def get_sectors(self):
        self.calls.append("sectors")
        return self._sectors


def _index_snapshot(*quotes, blank_reason=None, fetched_at="2026-06-15T03:00:00+00:00"):
    from trade.observe.providers.kis_index_realtime import IndexSnapshot

    return IndexSnapshot(
        quotes=tuple(quotes),
        fetched_at_utc=fetched_at if quotes else None,
        source="kis",
        blank_reason=None if quotes else (blank_reason or "테스트 빈값"),
    )


def _quote(code, name, current, change=1.0, change_pct=0.5):
    from trade.observe.providers.kis_index_realtime import IndexQuote

    return IndexQuote(code=code, name=name, current=current, change=change, change_pct=change_pct)


def test_kr_index_live_projects_values_with_observation_time(tmp_path):
    """값과 ``fetched_at_utc`` 는 **항상 같이** 나간다 — 화면이 값의 나이를 알아야 한다."""
    provider = _StubIndexProvider(
        index=_index_snapshot(_quote("0001", "종합", 6747.95), _quote("2001", "KOSPI200", 1073.39)),
        kosdaq=_index_snapshot(_quote("1001", "종합", 753.34)),
        sectors=_index_snapshot(_quote("0002", "대형주", 800.0)),
    )
    section = surface_export._kr_index_live(_settings(tmp_path), provider=provider)

    assert provider.calls == ["index", "kosdaq", "sectors"]
    assert [r["name"] for r in section["index"]["rows"]] == ["종합", "KOSPI200"]
    assert section["kosdaq"]["rows"][0]["current"] == 753.34   # 코스닥 실시간 배선(753 대 = 코스닥)
    assert section["sectors"]["rows"][0]["name"] == "대형주"
    for block in ("index", "kosdaq", "sectors"):
        assert section[block]["fetched_at_utc"] is not None
        assert section[block]["blank_reason"] is None
        assert section[block]["source"] == "kis"


def test_kr_index_live_failure_is_honest_blank_not_silent_empty(tmp_path):
    """실패는 조용한 빈값이 아니라 사유 문자열로 드러난다(``x or {}`` 폴백 금지)."""
    provider = _StubIndexProvider(
        index=_index_snapshot(blank_reason="KIS 실시간 지수 조회 실패(KisApiError)."),
        kosdaq=_index_snapshot(blank_reason="KIS 종합지수 조회 실패(KisApiError)."),
        sectors=_index_snapshot(blank_reason="KIS 업종 시세 조회 실패(KisApiError)."),
    )
    section = surface_export._kr_index_live(_settings(tmp_path), provider=provider)
    for block in ("index", "kosdaq", "sectors"):
        assert section[block]["rows"] == []
        assert section[block]["fetched_at_utc"] is None      # 빈값엔 시각을 지어내지 않는다
        assert "실패" in section[block]["blank_reason"]


def test_build_surface_snapshot_includes_kr_index_live_section(tmp_path):
    """스냅샷 조립이 kr_index_live 섹션을 낸다 — 자격증명 없는 테스트 환경에선 honest blank."""
    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    section = snap["kr_index_live"]
    assert set(section) == {"index", "kosdaq", "sectors"}
    for block in section.values():
        assert block["rows"] == []
        assert block["blank_reason"]            # 왜 비었는지 항상 말한다
        assert block["fetched_at_utc"] is None


def test_dashboard_reader_passes_kr_index_live_through(tmp_path):
    """대시보드 판독층이 섹션을 통과시킨다 — 화이트리스트 누락 시 화면에서 조용히 사라진다."""
    from dashboard.surface_reader import _SECTION_KEYS, SurfaceReader

    assert "kr_index_live" in _SECTION_KEYS
    surface_export.export_surface_snapshot(_settings(tmp_path), now=_NOW)
    read = SurfaceReader(surface_snapshot_path(tmp_path / "observe")).state()
    assert read["data_status"] == "live"
    assert set(read["kr_index_live"]) >= {"index", "kosdaq", "sectors"}
    # 봇-off(스냅샷 부재) 렌더에서도 섹션이 사라지지 않는다 — 빈 패널 위장 방지(§6 미러).
    offline = SurfaceReader(tmp_path / "nope.json").state()
    assert set(offline["kr_index_live"]) >= {"index", "kosdaq", "sectors"}


def test_interpretation_facts_consume_realtime_kr_index():
    """봇 실소비 증명: 해석 브리핑 입력에 실시간 국장 지수가 실제로 들어간다(표시 전용 아님).

    완료봉 기반 ``국면`` 블록과 **분리**돼야 한다 — 나이가 다른 사실을 한 묶음에 넣으면 모델이
    어느 쪽이 지금인지 구분하지 못한다(미국선물 축과 동일 규율).
    """
    from trade.observe.market_context.interpretation_brief import _facts_from_snapshot

    snap = {
        "candidates": {"items": [{"symbol": "005930"}],
                       "market_context": {"kospi": {"trend_state": "UP"}}, "news_digest": []},
        "us_market": {},
        "sector_rs": {"sectors": []},
        "kr_index_live": {
            "index": {"rows": [{"name": "종합", "current": 6747.95}],
                      "fetched_at_utc": "2026-06-15T03:00:00+00:00", "blank_reason": None},
            "kosdaq": {"rows": [{"name": "종합", "current": 753.34}],
                       "fetched_at_utc": "2026-06-15T03:00:00+00:00", "blank_reason": None},
            "sectors": {"rows": [], "fetched_at_utc": None, "blank_reason": "x"},
        },
    }
    facts = _facts_from_snapshot(snap)
    assert facts is not None
    live = facts["실시간_국장지수"]
    assert live["값"] == [{"name": "종합", "current": 6747.95}]
    assert live["코스닥"] == [{"name": "종합", "current": 753.34}]
    assert live["관측시각_utc"] == "2026-06-15T03:00:00+00:00"
    assert live["미수신_사유"] is None
    # 완료봉 국면 블록과 **분리**돼 있다(나이 혼동 금지 — 미국선물 축과 동일 규율).
    assert "실시간_국장지수" not in facts["국장_시장국면"]
    assert facts["국장_시장국면"]["코스피"]["trend_state"] == "UP"


def test_interpretation_facts_report_missing_realtime_index_reason():
    """실시간 지수를 못 받으면 사유가 모델 입력에 그대로 간다 — 빈칸을 종가로 메우지 않게."""
    from trade.observe.market_context.interpretation_brief import _facts_from_snapshot

    facts = _facts_from_snapshot({
        "candidates": {"items": [{"symbol": "005930"}],
                       "market_context": {"kospi": {"trend_state": "UP"}}, "news_digest": []},
        "us_market": {},
        "sector_rs": {"sectors": []},
        "kr_index_live": {
            "index": {"rows": [], "fetched_at_utc": None, "blank_reason": "KIS quote 자격증명 부재"},
        },
    })
    assert facts["실시간_국장지수"]["값"] == []
    assert facts["실시간_국장지수"]["미수신_사유"] == "KIS quote 자격증명 부재"


# ── SH-8.14-A: 실시간 미국 지수·우량 섹터 (KIS) ────────────────────────────────────────────
class _StubUsProvider:
    """``KisUsRealtimeProvider`` 계약 스텁 — 축별 호출 횟수를 센다(TTL 분리 증명용)."""

    def __init__(self, index, sectors):
        self._index, self._sectors = index, sectors
        self.calls: list[str] = []

    def get_index(self):
        self.calls.append("index")
        return self._index

    def get_sectors(self):
        self.calls.append("sectors")
        return self._sectors


def _us_snapshot(*quotes, fetched_at="2026-06-15T03:00:00+00:00", blank_reason=None):
    from trade.observe.providers.kis_us_realtime import UsQuoteSnapshot

    return UsQuoteSnapshot(
        quotes=tuple(quotes),
        fetched_at_utc=fetched_at if quotes else None,
        source="kis",
        blank_reason=None if quotes else (blank_reason or "테스트 빈값"),
    )


def _us_quote(symbol, label, current, prev_close):
    from trade.observe.providers.kis_us_realtime import UsQuote

    change = current - prev_close
    return UsQuote(symbol=symbol, label=label, current=current, prev_close=prev_close,
                   change=change, change_pct=change / prev_close * 100.0)


def test_us_realtime_live_projects_values_with_observation_time(tmp_path):
    """값과 ``fetched_at_utc`` 는 **항상 같이** 나간다 — 소비자가 값의 나이를 알아야 한다."""
    provider = _StubUsProvider(
        index=_us_snapshot(_us_quote("SPY", "S&P500 (SPY)", 748.00, 742.09)),
        sectors=_us_snapshot(_us_quote("XLK", "기술", 180.72, 175.71)),
    )
    section = surface_export._us_realtime_live(_settings(tmp_path), provider=provider)

    assert provider.calls == ["index", "sectors"]
    assert section["index_live"]["rows"][0]["symbol"] == "SPY"
    assert section["index_live"]["rows"][0]["change_pct"] == 0.8
    assert section["sectors_live"]["rows"][0]["label"] == "기술"
    for block in ("index_live", "sectors_live"):
        assert section[block]["fetched_at_utc"] == "2026-06-15T03:00:00+00:00"
        assert section[block]["blank_reason"] is None
        assert section[block]["source"] == "kis"


def test_us_realtime_rows_carry_market_tag_for_color_convention(tmp_path):
    """미장은 서양식 색(초록↑/빨강↓)이라 국장(빨강↑/파랑↓)과 규약이 다르다 — 표면이 심볼명으로
    추측하지 않도록 시장 구분이 데이터에 실려야 한다."""
    provider = _StubUsProvider(
        index=_us_snapshot(_us_quote("SPY", "S&P500 (SPY)", 748.00, 742.09)),
        sectors=_us_snapshot(_us_quote("XLC", "커뮤니케이션", 110.03, 110.80)),
    )
    section = surface_export._us_realtime_live(_settings(tmp_path), provider=provider)
    assert section["index_live"]["market"] == "US"
    assert section["index_live"]["rows"][0]["market"] == "US"
    assert section["sectors_live"]["rows"][0]["market"] == "US"
    assert section["sectors_live"]["rows"][0]["change_pct"] == -0.69  # 하락 부호 보존


def test_us_realtime_failure_is_honest_blank_not_silent_empty(tmp_path):
    """실패는 조용한 빈값이 아니라 사유 문자열로 드러난다(``x or {}`` 폴백 금지)."""
    provider = _StubUsProvider(
        index=_us_snapshot(blank_reason="KIS 미국 시세 3종목 전부 사용 불가(실패 3건)."),
        sectors=_us_snapshot(blank_reason="KIS 미국 시세 11종목 전부 사용 불가(실패 11건)."),
    )
    section = surface_export._us_realtime_live(_settings(tmp_path), provider=provider)
    for block in ("index_live", "sectors_live"):
        assert section[block]["rows"] == []
        assert section[block]["fetched_at_utc"] is None   # 빈값엔 시각을 지어내지 않는다
        assert "사용 불가" in section[block]["blank_reason"]


def test_us_realtime_axes_have_separate_ttls():
    """지수 60s · 섹터 300s — 섹터 11콜이 지수 주기에 끌려가면 rate-limit 예산을 독식한다."""
    assert surface_export._US_INDEX_TTL_SEC == 60.0
    assert surface_export._US_SECTOR_TTL_SEC == 300.0
    assert surface_export._US_SECTOR_TTL_SEC > surface_export._US_INDEX_TTL_SEC


def test_build_surface_snapshot_includes_us_realtime_sections(tmp_path):
    """스냅샷 조립이 미장 실시간 섹션을 낸다 — 자격증명 없는 테스트 환경에선 honest blank.

    ``us_market`` 안에서 전일 종가(``quotes``)와 **키가 분리**돼 있어야 한다(나이 혼동 금지).
    ``sectors`` 는 일 캐시가 있을 때만 실리므로(캐시 부재 blank 형태에는 없다) 여기서 요구하지 않는다.
    """
    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    us = snap["us_market"]
    assert {"index_live", "sectors_live", "futures_live", "quotes"} <= set(us)
    for block in ("index_live", "sectors_live"):
        assert set(us[block]) >= {"rows", "fetched_at_utc", "source", "market", "blank_reason"}
        assert us[block]["rows"] == []
        assert us[block]["blank_reason"]          # 사유 없는 빈 섹션 금지
        assert us[block]["fetched_at_utc"] is None


def test_interpretation_facts_consume_realtime_us_index_and_sectors():
    """봇 실소비 증명(SH-8.14-A): 해석 브리핑 입력에 실시간 미국 지수·섹터가 실제로 들어간다.

    전일 확정 종가(``전일_미장``)와 **분리**돼야 한다 — 나이가 다른 사실을 한 묶음에 넣으면
    모델이 어느 쪽이 지금인지 구분하지 못한다(미국선물·국장지수 축과 동일 규율).
    """
    from trade.observe.market_context.interpretation_brief import _facts_from_snapshot

    facts = _facts_from_snapshot({
        "candidates": {"items": [{"symbol": "005930"}],
                       "market_context": {"kospi": {"trend_state": "UP"}}, "news_digest": []},
        "us_market": {
            "quotes": [{"symbol": "SPY", "current": 742.09}],   # 전일 확정
            "sectors": [{"symbol": "XLK", "change_pct": 1.1}],  # 전일 확정
            "index_live": {"rows": [{"symbol": "SPY", "current": 748.0, "change_pct": 0.8}],
                           "fetched_at_utc": "2026-07-22T05:00:00+00:00", "blank_reason": None},
            "sectors_live": {"rows": [{"symbol": "XLK", "label": "기술", "change_pct": 2.85}],
                             "fetched_at_utc": "2026-07-22T05:00:00+00:00", "blank_reason": None},
        },
        "sector_rs": {"sectors": []},
    })
    assert facts is not None
    idx = facts["실시간_미국지수"]
    assert idx["값"] == [{"symbol": "SPY", "current": 748.0, "change_pct": 0.8}]
    assert idx["관측시각_utc"] == "2026-07-22T05:00:00+00:00"
    assert idx["미수신_사유"] is None
    sec = facts["실시간_미국섹터"]
    assert sec["값"][0]["label"] == "기술"
    assert sec["관측시각_utc"] == "2026-07-22T05:00:00+00:00"
    # 전일 확정 종가와 **키가 분리**돼 있다(나이 혼동 금지).
    assert facts["전일_미장"]["지수"] == [{"symbol": "SPY", "current": 742.09}]
    assert "실시간_미국지수" not in facts["전일_미장"]


def test_interpretation_facts_report_missing_realtime_us_reason():
    """실시간 미장을 못 받으면 사유가 모델 입력에 그대로 간다 — 빈칸을 종가로 메우지 않게."""
    from trade.observe.market_context.interpretation_brief import _facts_from_snapshot

    facts = _facts_from_snapshot({
        "candidates": {"items": [{"symbol": "005930"}],
                       "market_context": {"kospi": {"trend_state": "UP"}}, "news_digest": []},
        "us_market": {
            "index_live": {"rows": [], "fetched_at_utc": None,
                           "blank_reason": "KIS quote 자격증명 부재"},
            "sectors_live": {"rows": [], "fetched_at_utc": None,
                             "blank_reason": "KIS quote 자격증명 부재"},
        },
        "sector_rs": {"sectors": []},
    })
    for key in ("실시간_미국지수", "실시간_미국섹터"):
        assert facts[key]["값"] == []
        assert facts[key]["관측시각_utc"] is None
        assert facts[key]["미수신_사유"] == "KIS quote 자격증명 부재"


def test_interpretation_fingerprint_tracks_realtime_us_axes():
    """지문 누락 방지: 실시간 미국 축이 갱신되면 브리핑이 재생성돼야 한다.

    입력에 넣고도 지문에서 빠뜨리면 "넣었는데 반영 안 되는" 상태가 된다(배선 미완료의 전형).
    """
    from trade.observe.market_context.interpretation_brief import _fingerprint

    def snap(index_at, sectors_at):
        return {"candidates": {"created_at_utc": "T0"},
                "us_market": {"kst_date": "2026-07-22",
                              "futures_live": {"fetched_at_utc": "2026-07-22T05:00:00+00:00"},
                              "index_live": {"fetched_at_utc": index_at},
                              "sectors_live": {"fetched_at_utc": sectors_at}}}

    base = _fingerprint(snap("2026-07-22T05:00:00+00:00", "2026-07-22T05:00:00+00:00"), "2026-07-22")
    assert base != _fingerprint(
        snap("2026-07-22T05:01:00+00:00", "2026-07-22T05:00:00+00:00"), "2026-07-22")
    assert base != _fingerprint(
        snap("2026-07-22T05:00:00+00:00", "2026-07-22T05:05:00+00:00"), "2026-07-22")
    # 초 단위 변동은 무시한다(분 절삭 — LLM 과호출 방지).
    assert base == _fingerprint(
        snap("2026-07-22T05:00:41+00:00", "2026-07-22T05:00:59+00:00"), "2026-07-22")
