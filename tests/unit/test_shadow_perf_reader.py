"""주식 대시보드 S1 — Gen2 실매매 성과 reader (ShadowPerfReader).

E2E: ShadowBook(반사실 라이프사이클)이 counterfactual 파티션에 trade_events 기록 → ShadowPerfReader가
build_closed_trades로 집계(KPI·P&L 시계열·오픈/청산·archetype). 봇 미가동 = offline-honest.
"""
from __future__ import annotations

import dataclasses as _dc
import json
from datetime import UTC, datetime

import pytest

from stockbot.app.runtime.availability import (
    AvailabilitySession,
    AvailabilitySessionAuthority,
    write_session_authority,
)
from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.learning.deny_ledger import DenyLedger, build_deny_record
from stockbot.learning.exit_attribution import trade_event_partition_paths
from stockbot.learning.measurement.shadow_trade_summary import load_shadow_closed_trades
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.contracts.trade_journal import (
    ClosedOutcome,
    ExitReason,
    ExitTier,
    TradeEvent,
    TradeEventType,
)
from stockbot.surface.dashboard.shadow_perf_reader import _SHADOW_BOOK_FILENAME, ShadowPerfReader

_TS = "2026-06-26T01:00:00+00:00"
_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_RUN = "counterfactual-20260626010000-ab12"


def _cand(symbol="005930", *, stop=70000.0, playbook="INTRADAY_ORB") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=(), risk_flags=(), engine_votes=(), scenario_stop=stop,
    )


def _snap(symbol="005930", *, price=72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _partition(tmp_path):
    """counterfactual 파티션 log_dir 생성 + ShadowBook(거기 직접 write)."""
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    return log_dir, ShadowBook(log_dir, run_id=_RUN, max_stop_pct_day=0.49, max_stop_pct_swing=0.49)


def _reader(tmp_path) -> ShadowPerfReader:
    return ShadowPerfReader(tmp_path, mode="counterfactual")


# ----------------------------------------------------------------- offline
def test_offline_when_no_trade_events(tmp_path):
    st = _reader(tmp_path).state()
    assert st["available"] is False
    assert st["net_available"] is False
    assert st["kpis"]["n_closed"] == 0
    assert st["pnl_series"] == [] and st["open_positions"] == [] and st["closed_feed"] == []
    g = st["growth"]
    assert g["n"] == 0 and g["trades"] == [] and g["final_cum_r"] is None and g["max_drawdown_r"] is None


# ----------------------------------------------------------------- 청산 trade 집계
def test_closed_loss_trade_aggregated(tmp_path):
    _log_dir, book = _partition(tmp_path)
    # 진입 72000(stop 70000·qty=floor(100000/2000)=50) → 69000 stop_hit 전량 청산
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    st = _reader(tmp_path).state()
    assert st["available"] is True
    assert st["net_available"] is True  # 청산 1건 전부 net 보유 → net 지표 완전
    k = st["kpis"]
    assert k["n_closed"] == 1
    assert k["win_rate"] == 0.0  # 손실
    # gross = (69000-72000)*50 = -150000 · gross R = -150000/(2000*50) = -1.5
    assert k["total_gross_krw"] == pytest.approx(-150000.0)
    assert k["avg_gross_r"] == pytest.approx(-1.5)
    # net = 청산 시 영속값(재계산 금지). net < gross(손실이라 비용만큼 더 나쁨), net_r=realized_r_multiple
    assert k["total_net_krw"] == pytest.approx(-157957.5)
    assert k["avg_net_r"] == pytest.approx(-1.5796)
    assert k["net_win_rate"] == 0.0
    feed = st["closed_feed"]
    assert len(feed) == 1
    assert feed[0]["symbol"] == "005930"
    assert feed[0]["exit_reason"] == "PROTECTIVE_STOP_HIT"
    assert feed[0]["gross_r"] == pytest.approx(-1.5)
    assert feed[0]["net_pnl_krw"] == pytest.approx(-157957.5)  # 영속 net 직독
    assert feed[0]["net_r"] == pytest.approx(-1.58)  # 피드는 3자리 반올림(KPI avg_net_r 은 4자리)
    # pnl_series 도 net 병기(전일 net 완전 → net 계열 채워짐)
    assert st["pnl_series"][0]["cumulative_net_krw"] == pytest.approx(-157957.5)
    # archetype 집계
    arch = {a["setup_archetype"]: a for a in st["by_archetype"]}
    assert arch["INTRADAY_ORB"]["n"] == 1 and arch["INTRADAY_ORB"]["win_rate"] == 0.0
    assert arch["INTRADAY_ORB"]["total_net_krw"] == pytest.approx(-157957.5)
    # D4: 정책축(strategy_id) 병기 — by_archetype 와 동일 스탯, 축만 strategy_id
    by_strat = st["by_strategy"]
    assert isinstance(by_strat, list) and len(by_strat) == 1
    assert "strategy_id" in by_strat[0]
    assert by_strat[0]["n"] == 1 and by_strat[0]["win_rate"] == 0.0
    assert by_strat[0]["avg_gross_r"] == pytest.approx(-1.5)
    assert by_strat[0]["avg_net_r"] == pytest.approx(-1.5796)


def test_malformed_trade_event_reaches_promotion_integrity_reason(tmp_path):
    log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    path = trade_event_partition_paths(log_dir)[0]
    with path.open("a", encoding="utf-8") as fh:
        fh.write("{broken json\n")

    report = _reader(tmp_path).state()["promotion_report"]
    integrity = next(c for c in report["criteria"] if c["name"] == "측정 무결성")
    assert integrity["verdict"] == "INSUFFICIENT"
    assert "malformed=1" in integrity["note"]


def test_orphan_close_reaches_promotion_integrity_reason(tmp_path):
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    orphan = TradeEvent(
        event_id="orphan-close-1",
        event_type=TradeEventType.TRADE_CLOSED,
        trade_id="orphan-trade",
        ts="2026-06-26T02:00:00+00:00",
        payload=ClosedOutcome(
            exit_reason=ExitReason.UNKNOWN_RECONCILED_EXIT,
            exit_tier=ExitTier.FINAL,
            closed_qty=10,
        ).to_dict(),
    )
    (log_dir / "trade_events.jsonl").write_text(
        json.dumps(orphan.to_dict()) + "\n", encoding="utf-8"
    )

    report = _reader(tmp_path).state()["promotion_report"]

    integrity = next(c for c in report["criteria"] if c["name"] == "측정 무결성")
    assert integrity["verdict"] == "INSUFFICIENT"
    assert "missing_entry_snapshot_total=1" in integrity["note"]


def test_deny_write_failure_reaches_promotion_integrity_reason(tmp_path, monkeypatch):
    import stockbot.learning.deny_ledger as deny_module

    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    ledger = DenyLedger(log_dir)
    monkeypatch.setattr(
        deny_module,
        "append_dated_jsonl",
        lambda *_args, **_kwargs: (_ for _ in ()).throw(OSError("full")),
    )
    ledger.record(build_deny_record(
        symbol="005930",
        trading_date="2026-06-26",
        source="shadow",
        action="BLOCK",
        reason="heat",
        hard_block="heat",
        at_utc="2026-06-26T01:00:00+00:00",
    ))

    report = _reader(tmp_path).state()["promotion_report"]

    integrity = next(c for c in report["criteria"] if c["name"] == "측정 무결성")
    assert integrity["verdict"] == "INSUFFICIENT"
    assert "deny_write_failure_total=1" in integrity["note"]


def test_promotion_report_consumes_partition_availability_authority(tmp_path):
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    write_session_authority(
        log_dir,
        AvailabilitySessionAuthority(
            authority="verified-test-schedule",
            complete=True,
            coverage_start="2026-06-26",
            coverage_end="2026-06-26",
            closed_dates=(),
            sessions=(
                AvailabilitySession(
                    session_date="2026-06-26",
                    open_at_utc=_NOW.isoformat(),
                    close_at_utc=(_NOW.replace(minute=1)).isoformat(),
                ),
            ),
        ),
    )
    report = _reader(tmp_path).state()["promotion_report"]
    availability = next(c for c in report["criteria"] if c["name"] == "안전 가용성")
    assert availability["verdict"] != "PASS"
    assert "denominator=60.0" in availability["note"]


def test_mixed_net_gate_suppresses_all_net_surfaces(tmp_path):
    """quant-review F2 락: net 일부 결측이면 전역 게이트 False → 모든 net 스코프(kpis·series·버킷) 억제.

    기존 결함(수정됨): _pnl_series·_grouped_gross 가 스코프별로 net-완전성을 재판정해, net 없는 trade 가
    date 필터로 먼저 빠지면 top-level 은 net_available False 인데 series 는 net 을 실어 부분 net 이 샜다.
    이제 state 의 단일 게이트를 주입받아 어느 표면도 부분 net 을 보이지 않는다."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    real = load_shadow_closed_trades(_log_dir)[0]
    lp = _dc.replace(real.outcome.pnl, realized_net_pnl_krw=None, realized_r_multiple=None)
    legacy = _dc.replace(real, outcome=_dc.replace(real.outcome, pnl=lp))
    closed = [real, legacy]
    reader = _reader(tmp_path)
    assert reader._net_available(closed) is False
    k = reader._kpis(closed, False)
    assert k["total_net_krw"] is None and k["avg_net_r"] is None and k["net_win_rate"] is None
    assert k["net_profit_factor"] is None
    assert k["total_gross_krw"] is not None                       # gross 정상
    series = reader._pnl_series(closed, False)
    assert series and all(
        r["realized_net_krw"] is None and r["cumulative_net_krw"] is None for r in series
    )
    assert all(r["realized_gross_krw"] is not None for r in series)  # gross 계열은 정상
    for buckets in (reader._by_strategy(closed, False), reader._by_archetype(closed, False)):
        assert all(b["total_net_krw"] is None and b["avg_net_r"] is None for b in buckets)


def test_win_trade_and_pnl_series(tmp_path):
    _log_dir, book = _partition(tmp_path)
    # 진입 72000 → 74500(>=tp1 74000) PARTIAL → 76500(>=tp2) → 80000 trail 청산까지? 단순화: tp1 후 stop 끌어올림
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=74500.0), now=_NOW)  # tp1 partial(20@74500)·stop→72000
    book.consider_manage("005930", _snap(price=71900.0), now=_NOW)  # 71900<72000 breakeven stop → 잔량 청산
    st = _reader(tmp_path).state()
    k = st["kpis"]
    assert k["n_closed"] == 1
    # 전 leg 누적: 20@74500 + 30@71900 → gross=(20*2500)+(30*(-100))=50000-3000=47000
    assert k["total_gross_krw"] == pytest.approx(47000.0)
    assert k["win_rate"] == 1.0  # gross>0
    series = st["pnl_series"]
    assert len(series) == 1
    assert series[0]["date"] == "2026-06-26"
    assert series[0]["realized_gross_krw"] == pytest.approx(47000.0)
    assert series[0]["cumulative_gross_krw"] == pytest.approx(47000.0)


# ----------------------------------------------------------------- 오픈 포지션
def test_open_position_listed(tmp_path):
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)  # 청산 안 함
    st = _reader(tmp_path).state()
    assert st["kpis"]["n_closed"] == 0  # 청산 0
    op = st["open_positions"]
    assert len(op) == 1
    assert op[0]["symbol"] == "005930"
    assert op[0]["entry_price_krw"] == 72000.0
    assert op[0]["setup_archetype"] == "INTRADAY_ORB"
    assert op[0]["target_qty"] == 50


def test_open_position_unrealized_pnl(tmp_path):
    """오픈 포지션 현재가·미실현 손익 = shadow_book.json last_seen_price 결합(대표님 요청·gross)."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    # 관측 1틱(71000: 진입 72000 아래·스톱 70000 위 → HOLD): last_seen_price 갱신 + 영속
    book.consider_manage("005930", _snap(price=71000.0), now=_NOW)
    op = _reader(tmp_path).state()["open_positions"]
    assert len(op) == 1
    r = op[0]
    assert r["current_price_krw"] == 71000.0
    assert r["entry_price_krw"] == 72000.0
    assert r["qty_open"] == 50
    # per_share_risk = 72000-70000 = 2000 → gross pnl=(71000-72000)*50, R=-0.5
    assert r["unrealized_pnl_krw"] == (71000.0 - 72000.0) * 50
    assert r["unrealized_r"] == (71000.0 - 72000.0) / 2000.0
    assert round(r["unrealized_pct"], 4) == round((71000.0 - 72000.0) / 72000.0 * 100, 4)


def test_open_position_unpriced_is_honest_none(tmp_path):
    """진입만·관측 틱 0 → last_seen_price None → 현재가/미실현 None(날조 0 금지·정직)."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    r = _reader(tmp_path).state()["open_positions"][0]
    assert r["current_price_krw"] is None
    assert r["unrealized_pnl_krw"] is None
    assert r["unrealized_r"] is None
    assert r["unrealized_pct"] is None


# ----------------------------------------------------------------- R4-orphan(표시측 방어)
def test_orphan_absent_from_book_excluded(tmp_path):
    """trade_events 엔 ENTRY 남고 shadow_book 에서 사라진 orphan(구 evict·crash-before-persist)은
    '오픈'에서 제외 — book 로드됨 ∧ trade_id 부재 = 봇이 더는 관리 안 하는 유령. (2026-07-03 좀비 evict 잔재)."""
    log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    # book 에서 그 leg 를 제거(evict 사후 상태 재현) — trade_events 의 ENTRY/FILL 은 그대로 남는다.
    (log_dir / _SHADOW_BOOK_FILENAME).write_text(json.dumps({"positions": {}}), encoding="utf-8")
    st = _reader(tmp_path).state()
    assert st["available"] is True         # trade_events 는 존재
    assert st["open_positions"] == []      # 그러나 오픈 목록엔 유령 미표시
    assert st["entries"]["n_open"] == 0    # 집계도 정합(open_trades 필터가 entries 에도 반영)


def test_orphan_filter_not_applied_when_book_missing(tmp_path):
    """shadow_book.json 부재/손상(book_loaded False) → orphan 필터 미적용(실제 오픈 오숨김 방지·fail-soft).
    봇 미가동 등으로 book 파일이 없을 때 trade_events 오픈을 통째로 숨기면 안 된다."""
    log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    (log_dir / _SHADOW_BOOK_FILENAME).unlink()  # book 파일 제거 → loaded False
    op = _reader(tmp_path).state()["open_positions"]
    assert len(op) == 1                    # 필터 미적용 → 오픈 그대로 표시
    assert op[0]["symbol"] == "005930"
    assert op[0]["current_price_krw"] is None  # book 부재 → 현재가 honest-None


class _FakeNames:
    def name_map(self, syms):
        return {s: f"종목_{s}" for s in syms}


def test_korean_name_attached_with_resolver(tmp_path):
    """name_resolver 주입 → 오픈/청산/근거 행에 한글명(name) 부착(ScanReader 동형·코드 대신 표시)."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    st = ShadowPerfReader(tmp_path, mode="counterfactual", name_resolver=_FakeNames()).state()
    assert st["open_positions"][0]["name"] == "종목_005930"


def test_name_falls_back_to_code_without_resolver(tmp_path):
    """resolver 미주입 → name=코드(fail-soft·테스트 네트워크 회피)."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    assert _reader(tmp_path).state()["open_positions"][0]["name"] == "005930"


# ----------------------------------------------------------------- 다종목·archetype 분리
def test_multi_archetype_aggregation(tmp_path):
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand("005930", playbook="INTRADAY_ORB"), _snap("005930", price=72000.0),
                        would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap("005930", price=69000.0), now=_NOW)  # 손실 청산
    book.consider_entry(_cand("000660", stop=50000.0, playbook="SWING_BREAKOUT"),
                        _snap("000660", price=52000.0), would_trigger=True, now=_NOW)
    book.consider_manage("000660", _snap("000660", price=49000.0), now=_NOW)  # 손실 청산
    st = _reader(tmp_path).state()
    assert st["kpis"]["n_closed"] == 2
    arch = {a["setup_archetype"]: a for a in st["by_archetype"]}
    assert set(arch) == {"INTRADAY_ORB", "SWING_BREAKOUT"}
    assert arch["INTRADAY_ORB"]["n"] == 1 and arch["SWING_BREAKOUT"]["n"] == 1


# ----------------------------------------------------------------- S3 성장 시계열(R-multiple)
def test_growth_single_loss_trade(tmp_path):
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # gross R = -1.5
    g = _reader(tmp_path).state()["growth"]
    assert g["window"] == 20 and g["n"] == 1
    tr = g["trades"][0]
    assert tr["i"] == 1 and tr["date"] == "2026-06-26"
    assert tr["gross_r"] == pytest.approx(-1.5)
    assert tr["cum_r"] == pytest.approx(-1.5)
    assert tr["rolling_r"] == pytest.approx(-1.5)
    assert tr["underwater_r"] == pytest.approx(-1.5)  # 첫 trade부터 낙폭(peak=0)
    assert g["final_cum_r"] == pytest.approx(-1.5)
    assert g["max_drawdown_r"] == pytest.approx(-1.5)


def test_growth_cumulative_and_underwater(tmp_path):
    _log_dir, book = _partition(tmp_path)
    # trade1: 승(005930) gross R = +0.5 → 진입 72000 stop 70000(1R=2000) → 73000 청산? 단순 손익으로
    # 두 손실 trade로 누적 단조 하락 + underwater 심화 확인(결정론).
    book.consider_entry(_cand("005930"), _snap("005930", price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap("005930", price=69000.0), now=_NOW)  # -1.5R
    book.consider_entry(_cand("000660", stop=50000.0), _snap("000660", price=52000.0),
                        would_trigger=True, now=_NOW)
    book.consider_manage("000660", _snap("000660", price=49000.0), now=_NOW)  # 1R=2000 → (49000-52000)/2000=-1.5R
    g = _reader(tmp_path).state()["growth"]
    assert g["n"] == 2
    cums = [t["cum_r"] for t in g["trades"]]
    uws = [t["underwater_r"] for t in g["trades"]]
    assert cums[0] == pytest.approx(-1.5) and cums[1] == pytest.approx(-3.0)  # 누적 단조 하락
    assert uws[0] == pytest.approx(-1.5) and uws[1] == pytest.approx(-3.0)    # underwater 심화
    assert g["max_drawdown_r"] == pytest.approx(-3.0)
    assert g["final_cum_r"] == pytest.approx(-3.0)


# ----------------------------------------------------------------- S4 진입 요약(전환율 분모)
def test_entries_summary(tmp_path):
    _log_dir, book = _partition(tmp_path)
    # 005930 청산 + 000660 오픈(미청산) → n_closed=1·n_open=1·n_total=2·n_symbols=2
    book.consider_entry(_cand("005930"), _snap("005930", price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap("005930", price=69000.0), now=_NOW)  # 청산
    book.consider_entry(_cand("000660", stop=50000.0), _snap("000660", price=52000.0),
                        would_trigger=True, now=_NOW)  # 오픈 유지
    e = _reader(tmp_path).state()["entries"]
    assert e["n_open"] == 1 and e["n_closed"] == 1 and e["n_total"] == 2 and e["n_symbols"] == 2


def test_entries_empty_offline(tmp_path):
    e = _reader(tmp_path).state()["entries"]
    assert e == {"n_open": 0, "n_closed": 0, "n_total": 0, "n_symbols": 0}


# ----------------------------------------------------------------- S6 AI Reasoning Feed
def test_reasoning_feed_provenance(tmp_path):
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # 청산(손실)
    feed = _reader(tmp_path).state()["reasoning_feed"]
    assert len(feed) == 1
    r = feed[0]
    assert r["symbol"] == "005930"
    assert r["status"] == "CLOSED"
    assert r["setup_archetype"] == "INTRADAY_ORB"
    assert "INTRADAY_MOMENTUM" in r["candidate_types"]
    assert "INTRADAY_ORB" in r["allowed_playbooks"]
    assert r["scenario_stop"] == 70000.0  # _cand scenario_stop
    assert r["gross_r"] == pytest.approx(-1.5)  # 결과 동봉
    assert r["exit_reason"] == "PROTECTIVE_STOP_HIT"


def test_reasoning_feed_open_trade(tmp_path):
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)  # 미청산
    feed = _reader(tmp_path).state()["reasoning_feed"]
    assert len(feed) == 1 and feed[0]["status"] == "OPEN"
    assert feed[0]["gross_r"] is None and feed[0]["exit_reason"] is None  # 오픈=결과 미정


def test_malformed_line_skipped(tmp_path):
    log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    # 손상 라인 추가 → honest-skip(전체 죽지 않음). D4: book 이 날짜파티션으로 회전했으므로 실제 파티션 파일에 추가.
    path = trade_event_partition_paths(log_dir)[0]
    path.write_text(path.read_text(encoding="utf-8") + "{not valid json\n", encoding="utf-8")
    st = _reader(tmp_path).state()
    assert st["kpis"]["n_closed"] == 1  # 정상 trade 그대로


# ----------------------------------------------------------------- D4 날짜파티션 span-glob
def test_reads_dated_partition(tmp_path):
    """D4: shadow writer 가 날짜파티션(trade_events-<date>.jsonl)에 쓰면 대시보드 reader 가 span-glob 으로 픽업."""
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    book = ShadowBook(log_dir, run_id=_RUN, session_date="2026-06-26", max_stop_pct_day=0.49, max_stop_pct_swing=0.49)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    assert (log_dir / "trade_events-2026-06-26.jsonl").exists()
    assert not (log_dir / "trade_events.jsonl").exists()  # legacy 미생성
    st = _reader(tmp_path).state()
    assert st["available"] is True
    assert st["kpis"]["n_closed"] == 1


def test_spans_legacy_and_dated(tmp_path):
    """legacy(전환 前 누적) + 날짜파티션(전환 後) 동시 존재 시 둘 다 집계(전환-안전)."""
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    # legacy: 한 trade
    ShadowBook(log_dir, run_id=_RUN, max_stop_pct_day=0.49, max_stop_pct_swing=0.49).consider_entry(_cand("005930"), _snap("005930", price=72000.0), would_trigger=True, now=_NOW)
    legacy_book = ShadowBook(log_dir, run_id=_RUN, max_stop_pct_day=0.49, max_stop_pct_swing=0.49)
    legacy_book.consider_manage("005930", _snap("005930", price=69000.0), now=_NOW)
    # dated: 다른 종목 trade
    dated = ShadowBook(log_dir, run_id=_RUN, session_date="2026-06-26", max_stop_pct_day=0.49, max_stop_pct_swing=0.49)
    dated.consider_entry(_cand("000660"), _snap("000660", price=72000.0), would_trigger=True, now=_NOW)
    dated.consider_manage("000660", _snap("000660", price=69000.0), now=_NOW)
    st = _reader(tmp_path).state()
    assert st["kpis"]["n_closed"] == 2  # 두 파티션 합산


def test_corrupt_line_in_dated_partition_tolerated(tmp_path):
    """대시보드는 라이브 UI — 날짜파티션의 손상 라인이 패널을 500 으로 죽이지 않고 honest-skip(cohort 의 raise 와 대비)."""
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    book = ShadowBook(log_dir, run_id=_RUN, session_date="2026-06-26", max_stop_pct_day=0.49, max_stop_pct_swing=0.49)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    path = log_dir / "trade_events-2026-06-26.jsonl"
    path.write_text(path.read_text(encoding="utf-8") + "{not valid json\n", encoding="utf-8")
    st = _reader(tmp_path).state()  # raise 하지 않음
    assert st["kpis"]["n_closed"] == 1


# ═══ KP-4.3 성과 심화 — 비용 분해 · 종목 기여 · 비율(Sortino/Calmar/PSR) ══════════════
# 전부 "청산 시 영속된 값 직독 + 기존 R 표본 재사용"이고 화면이 새 비용·손익을 만들지 않는다.
def test_cost_breakdown_sums_persisted_attribution(tmp_path):
    """비용 분해 = 원장 PnlAttribution 자식 필드 합산. 항등식(gross - 비용합 = net)이 성립해야 한다."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # 손실 청산
    cb = _reader(tmp_path).state()["cost_breakdown"]
    assert cb["n_closed"] == 1 and cb["n_costed"] == 1 and cb["n_missing"] == 0
    assert cb["complete"] is True
    # 원장 영속값(test_closed_loss_trade_aggregated 와 같은 trade): gross -150000 · net -157957.5
    assert cb["gross_krw"] == pytest.approx(-150000.0)
    assert cb["net_krw"] == pytest.approx(-157957.5)
    assert cb["cost_total_krw"] == pytest.approx(7957.5)
    assert cb["commission_krw"] > 0.0 and cb["tax_krw"] > 0.0
    assert cb["surtax_krw"] == 0.0          # 농특세는 거래세율에 번들 — 실제 0(누락 아님)
    assert cb["commission_krw"] + cb["tax_krw"] + cb["surtax_krw"] == pytest.approx(
        cb["cost_total_krw"]
    )
    assert cb["identity_ok"] is True and abs(cb["identity_gap_krw"]) < 0.01
    assert cb["cost_per_trade_krw"] == pytest.approx(7957.5)
    # 워터폴 행: gross → 차감 3행(음수) → net
    kinds = [r["kind"] for r in cb["rows"]]
    assert kinds == ["OPENING", "DELTA", "DELTA", "DELTA", "CLOSING"]
    assert cb["rows"][0]["amount_krw"] == pytest.approx(-150000.0)
    assert cb["rows"][-1]["amount_krw"] == pytest.approx(-157957.5)
    assert all(r["amount_krw"] <= 0.0 for r in cb["rows"][1:4])   # 차감은 음수(또는 0)
    # 슬리피지는 만들어 내지 않는다 — 값 대신 사유와 필요한 producer 를 싣는다.
    assert cb["slippage_krw"] is None
    assert "shadow_lifecycle" in cb["slippage_blank_reason"]


def test_cost_breakdown_offline_is_blank_not_zero(tmp_path):
    """청산 0건 → 0 원 비용이 아니라 사유. 키 뼈대는 유지(화면 형상 drift 금지)."""
    cb = _reader(tmp_path).state()["cost_breakdown"]
    assert cb["n_closed"] == 0 and cb["n_costed"] == 0 and cb["complete"] is False
    assert cb["gross_krw"] is None and cb["net_krw"] is None and cb["cost_total_krw"] is None
    assert cb["rows"] == []
    assert "청산 표본 0건" in cb["blank_reason"]
    assert cb["slippage_krw"] is None and cb["slippage_blank_reason"]


def test_cost_breakdown_excludes_legacy_record_without_costs(tmp_path):
    """비용 필드가 없는 구형 청산은 합계에서 빼고 그 건수를 드러낸다(부분 집계를 전체인 척 금지)."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    real = load_shadow_closed_trades(tmp_path / "counterfactual")[0]
    stripped = _dc.replace(
        real,
        outcome=_dc.replace(real.outcome, pnl=_dc.replace(real.outcome.pnl, commission_krw=None)),
    )
    cb = _reader(tmp_path)._cost_breakdown([real, stripped])
    assert cb["n_closed"] == 2 and cb["n_costed"] == 1 and cb["n_missing"] == 1
    assert cb["complete"] is False
    assert cb["gross_krw"] == pytest.approx(-150000.0)   # 정상 1건만 합산


def test_by_symbol_contribution_sorted_and_labelled(tmp_path):
    """종목별 기여 = 금액 기준 내림차순 + basis 라벨. 통계는 by_archetype 과 같은 SSOT."""
    _log_dir, book = _partition(tmp_path)
    # 005930: tp1 부분익절 후 본전 스톱 → gross +47000(승)
    book.consider_entry(_cand("005930"), _snap("005930", price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap("005930", price=74500.0), now=_NOW)
    book.consider_manage("005930", _snap("005930", price=71900.0), now=_NOW)
    # 000660: 스톱 청산 → gross -150000(패)
    book.consider_entry(_cand("000660", stop=50000.0), _snap("000660", price=52000.0),
                        would_trigger=True, now=_NOW)
    book.consider_manage("000660", _snap("000660", price=49000.0), now=_NOW)
    st = _reader(tmp_path).state()
    rows = st["by_symbol"]
    assert [r["symbol"] for r in rows] == ["005930", "000660"]   # 기여 내림차순
    assert all(r["basis"] == "NET" for r in rows)                # net 완전 → net 기준
    assert rows[0]["contribution_krw"] == rows[0]["total_net_krw"]
    assert rows[0]["contribution_krw"] > 0.0 > rows[1]["contribution_krw"]
    assert rows[0]["n"] == 1 and rows[1]["n"] == 1
    assert rows[0]["name"] == "005930"          # resolver 없으면 코드 폴백(_attach_names)
    # 축만 다르고 집계 규약은 동일 — 총합이 KPI 와 일치
    assert sum(r["total_net_krw"] for r in rows) == pytest.approx(st["kpis"]["total_net_krw"])


def test_by_symbol_falls_back_to_gross_when_net_incomplete(tmp_path):
    """net 전역 게이트가 False 면 기여도 gross 기준으로 내려가고 라벨이 그 사실을 말한다."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    real = load_shadow_closed_trades(tmp_path / "counterfactual")[0]
    legacy = _dc.replace(
        real,
        outcome=_dc.replace(
            real.outcome,
            pnl=_dc.replace(real.outcome.pnl, realized_net_pnl_krw=None, realized_r_multiple=None),
        ),
    )
    rows = _reader(tmp_path)._by_symbol([real, legacy], False)
    assert rows[0]["basis"] == "GROSS"
    assert rows[0]["contribution_krw"] == rows[0]["total_gross_krw"]
    assert rows[0]["total_net_krw"] is None      # 부분 net 은 어느 표면에도 새지 않는다


def test_by_symbol_empty_offline(tmp_path):
    assert _reader(tmp_path).state()["by_symbol"] == []


def test_downside_deviation_denominator_is_all_observations(tmp_path):
    """Sortino 분모 규약 락: TDD 분모 = 전 관측 수(하방 관측 수 아님).

    하방 관측만으로 나누면 손실이 드물수록 비율이 폭증해 얇은 표본에서 거짓 우수 신호가 된다.
    """
    from stockbot.surface.dashboard.shadow_perf_reader import _downside_deviation

    # [+1, -1] → sqrt((0 + 1)/2) = 0.7071  (하방-only 분모였다면 1.0)
    assert _downside_deviation([1.0, -1.0]) == pytest.approx(0.70710678, rel=1e-6)
    assert _downside_deviation([1.0, 2.0]) is None      # 하방 0 → 분모 없음(무한대 금지)
    assert _downside_deviation([-1.0]) is None          # 표본 1건


def test_risk_ratios_thin_sample_and_dsr_blank(tmp_path):
    """비율은 표본 수와 함께 나오고, DSR 은 입력 부재 사유를 싣는다(값을 지어내지 않는다)."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)   # gross R = -1.5
    rr = _reader(tmp_path).state()["risk_ratios"]
    assert rr["basis"] == "PER_TRADE_R"
    assert rr["n"] == 1 and rr["min_sample"] == 20 and rr["thin_sample"] is True
    # n<2 → Sharpe·Sortino 산출 불가(사유 동봉), Calmar 는 R 곡선으로 산출 가능
    assert rr["sharpe_per_trade"] is None and rr["sortino_r"] is None
    assert "표본 1건" in rr["sortino_blank_reason"]
    assert rr["cum_r"] == pytest.approx(-1.5) and rr["max_drawdown_r"] == pytest.approx(-1.5)
    assert rr["calmar_r"] == pytest.approx(-1.0)
    assert rr["psr"] is None and rr["psr_blank_reason"]
    assert rr["deflated_sharpe"] is None
    assert "n_trials" in rr["deflated_sharpe_blank_reason"]
    assert "backtest_overfitting_runner" in rr["deflated_sharpe_blank_reason"]


def test_risk_ratios_sortino_blank_when_no_downside(tmp_path):
    """전승 표본 → 하방편차 0 → Sortino 는 무한대가 아니라 None + 사유."""
    _log_dir, book = _partition(tmp_path)
    for symbol, entry, stop, tp1, back in (
        ("005930", 72000.0, 70000.0, 74500.0, 71900.0),
        ("000660", 52000.0, 50000.0, 54500.0, 51900.0),
    ):
        book.consider_entry(_cand(symbol, stop=stop), _snap(symbol, price=entry),
                            would_trigger=True, now=_NOW)
        book.consider_manage(symbol, _snap(symbol, price=tp1), now=_NOW)
        book.consider_manage(symbol, _snap(symbol, price=back), now=_NOW)
    st = _reader(tmp_path).state()
    assert st["kpis"]["n_closed"] == 2 and st["kpis"]["win_rate"] == 1.0
    rr = st["risk_ratios"]
    assert rr["n"] == 2
    assert rr["downside_deviation_r"] is None
    assert rr["sortino_r"] is None
    assert "하방 관측 0건" in rr["sortino_blank_reason"]
    # 낙폭 0(고점 갱신만) → Calmar 분모 없음. 무한대를 만들지 않는다.
    assert rr["calmar_r"] is None and "낙폭 0" in rr["calmar_blank_reason"]


def test_risk_ratios_offline_keeps_skeleton(tmp_path):
    rr = _reader(tmp_path).state()["risk_ratios"]
    assert rr["n"] == 0 and rr["thin_sample"] is False
    assert rr["sortino_r"] is None and rr["calmar_r"] is None and rr["psr"] is None
    assert rr["deflated_sharpe_blank_reason"]


# --------------------------------------------------- A5: 지평 슬리브(DAY/SWING/CORE) 분리 측정
def _journal_path(log_dir):
    return log_dir / "trade_events.jsonl"


def _append_events(log_dir, events):
    with _journal_path(log_dir).open("a", encoding="utf-8") as fh:
        for ev in events:
            fh.write(json.dumps(ev.to_dict()) + "\n")


def _promote_decision_payload() -> dict:
    """실제 producer(PositionManager)가 내는 PROMOTE_TO_SWING 판정의 payload.

    문자열을 손으로 적으면 이 테스트는 reader 만 검사하게 된다 — 실 엔진에서 ManageResult 를 받아
    ``to_dict()["decision"]`` 을 그대로 쓰면 producer 가 키/값을 바꿨을 때 여기서 red 가 된다.
    """
    from stockbot.position.models import (
        ManageContext,
        ManageParams,
        Position,
        PositionAction,
        PositionState,
    )
    from stockbot.position.position_manager import PositionManager

    pos = Position(
        run_id="t", symbol="005930", entry_price=100.0, initial_stop=90.0,
        per_share_risk=10.0, qty_initial=100, qty_open=100,
        current_stop=100.0, high_water_price=115.0, state=PositionState.INITIAL_RISK,
        strategy_id="S01_orb", style_at_entry="DAY", structure_lo=95.0,
    )
    pm = PositionManager(ManageParams(
        winner_conviction_modulated=True, pyramid_conviction_gated=False, pyramid_max_adds=0,
        structure_lo_raise_enabled=False, reverse_signal_enabled=False, dynamic_tp_enabled=False,
        promote_to_swing_enabled=True, promote_min_mfe_r=1.0, giveback_frac=0.9, arm_r=0.35,
    ))
    res = pm.manage(pos, ManageContext(
        last_price=105.0, data_ok=True, bars_held=0,
        rvol=3.0, rsi=75.0, vwap=102.0, day_high=116.0, day_low=100.0,
    ))
    assert res.action is PositionAction.PROMOTE_TO_SWING  # 게이트 드리프트 시 즉시 red
    return res.to_dict()["decision"]


def _write_closed_trade(
    log_dir, *, trade_id, strategy_id, promoted=False,
    entry_ts="2026-06-26T01:00:00+00:00", exit_ts="2026-06-26T05:00:00+00:00",
):
    """ENTRY_SNAPSHOT(+선택적 승격 MANAGE_DECISION)+TRADE_CLOSED 를 원장에 직접 적는다.

    승격은 ClosedTrade 계약에 필드가 없어 실 원장에서도 MANAGE_DECISION 이벤트로만 관측된다 —
    그래서 슬리브 귀속·promoted 표시를 검사하려면 이벤트 수준에서 만들어야 한다.
    """
    from stockbot.shared.contracts.trade_journal import EntrySnapshot, Market, TradeSide
    from stockbot.shared.quant.trade_attribution import PnlAttribution

    entry = EntrySnapshot(
        trade_id=trade_id, symbol="005930", market=Market.KOSPI, side=TradeSide.LONG,
        entry_decision_ts=entry_ts, target_qty=10, entry_avg_fill_price_krw=70000.0,
        initial_stop_price_krw=69000.0, initial_risk_per_share_krw=1000.0,
        setup_archetype="INTRADAY_ORB", strategy_id=strategy_id,
    )
    events = [TradeEvent(
        event_id=f"{trade_id}-entry", event_type=TradeEventType.ENTRY_SNAPSHOT,
        trade_id=trade_id, ts=entry_ts, payload=entry.to_dict(),
    )]
    if promoted:
        events.append(TradeEvent(
            event_id=f"{trade_id}-manage", event_type=TradeEventType.MANAGE_DECISION,
            trade_id=trade_id, ts="2026-06-26T03:00:00+00:00",
            payload={"symbol": "005930", "decision": _promote_decision_payload()},
        ))
    outcome = ClosedOutcome(
        exit_reason=ExitReason.TAKE_PROFIT, exit_tier=ExitTier.FINAL, closed_qty=10,
        exit_decision_ts=exit_ts, exit_avg_fill_price_krw=72000.0,
        risk_per_share=1000.0,
        pnl=PnlAttribution(
            realized_gross_pnl_krw=20000.0, realized_net_pnl_krw=19000.0,
            realized_r_multiple=1.9,
        ),
    )
    events.append(TradeEvent(
        event_id=f"{trade_id}-closed", event_type=TradeEventType.TRADE_CLOSED,
        trade_id=trade_id, ts=exit_ts, payload=outcome.to_dict(),
    ))
    _append_events(log_dir, events)


def _sleeves(state):
    return {row["sleeve"]: row for row in state["by_sleeve"]["rows"]}


def test_sleeve_split_conserves_closed_count(tmp_path):
    """계약 ①: DAY/SWING/UNKNOWN 의 n 합 = 집계 대상 청산 수(슬리브에서 표본이 새지 않는다)."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)          # DAY(S01_orb)
    swing = _cand("000660", stop=50000.0, playbook="SWING_BREAKOUT")
    book.consider_entry(swing, _snap("000660", price=52000.0), would_trigger=True, now=_NOW)
    book.consider_manage("000660", _snap("000660", price=49000.0), now=_NOW)  # SWING(S04)

    st = _reader(tmp_path).state()
    rows = _sleeves(st)
    assert [r["sleeve"] for r in st["by_sleeve"]["rows"]] == ["DAY", "SWING", "CORE", "UNKNOWN"]
    assert rows["DAY"]["n_closed"] == 1 and rows["SWING"]["n_closed"] == 1
    assert rows["UNKNOWN"]["n_closed"] == 0
    coverage = st["by_sleeve"]["coverage"]
    assert coverage["n_closed_total"] == st["kpis"]["n_closed"] == 2
    assert coverage["n_attributed_total"] == 2
    # 슬리브별 실적이 실제로 갈린다(한 평균에 섞이지 않는다)
    assert rows["DAY"]["total_gross_krw"] == pytest.approx(-150000.0)
    assert rows["SWING"]["total_gross_krw"] == pytest.approx(-150000.0)
    assert rows["DAY"]["avg_net_r"] is not None and rows["SWING"]["avg_net_r"] is not None
    # 기존 축은 무변경(additive)
    assert {b["strategy_id"] for b in st["by_strategy"]} == {"S01_orb", "S04_swing_breakout"}


def test_promoted_day_trade_stays_in_day_sleeve(tmp_path):
    """계약 ②: 보유 중 SWING 승격된 trade 는 SWING 표본에 들어가지 않는다(EntrySnapshot 귀속).

    승격은 **수익 중인 단타**에서만 일어나므로 현재 strategy_id 로 귀속하면 SWING 이 생존편향으로
    부풀고 DAY 에는 손실만 남는다. 승격 사실은 promoted_n 으로만 표시한다.
    """
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    _write_closed_trade(log_dir, trade_id="t-promoted", strategy_id="S01_orb", promoted=True)
    _write_closed_trade(log_dir, trade_id="t-plain", strategy_id="S01_orb")

    rows = _sleeves(_reader(tmp_path).state())
    assert rows["DAY"]["n_closed"] == 2
    assert rows["SWING"]["n_closed"] == 0        # 승격 건이 SWING 표본으로 새지 않는다
    assert rows["DAY"]["promoted_n"] == 1
    assert rows["DAY"]["promoted_blank_reason"] is None


def test_promote_action_literal_matches_position_action():
    """드리프트 락: reader 의 승격 action 사본 == PositionAction.PROMOTE_TO_SWING.value."""
    from stockbot.position.models import PositionAction
    from stockbot.surface.dashboard.shadow_perf_reader import _PROMOTE_TO_SWING_ACTION

    assert PositionAction.PROMOTE_TO_SWING.value == _PROMOTE_TO_SWING_ACTION


def test_promoted_count_unknown_when_journal_line_corrupt(tmp_path):
    """원장 손상 → 승격 건수는 0 이 아니라 미상(None) + 사유(0건과 미상을 구분한다)."""
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    _write_closed_trade(log_dir, trade_id="t-plain", strategy_id="S01_orb")
    with _journal_path(log_dir).open("a", encoding="utf-8") as fh:
        fh.write("{broken json\n")

    rows = _sleeves(_reader(tmp_path).state())
    assert rows["DAY"]["n_closed"] == 1                  # 청산 집계는 honest-skip 으로 살아남는다
    assert rows["DAY"]["promoted_n"] is None
    assert "미상" in rows["DAY"]["promoted_blank_reason"]


def test_unregistered_strategy_falls_to_unknown_sleeve(tmp_path):
    """미등록 strategy_id 는 SWING 으로 추정하지 않고 UNKNOWN 슬리브로 남긴다."""
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    _write_closed_trade(log_dir, trade_id="t-x", strategy_id="no_such_strategy")

    rows = _sleeves(_reader(tmp_path).state())
    assert rows["UNKNOWN"]["n_closed"] == 1
    assert rows["DAY"]["n_closed"] == 0 and rows["SWING"]["n_closed"] == 0


def test_core_sleeve_row_is_unsupported_with_reasons(tmp_path):
    """계약 ③: CORE 는 R 분모가 없고 체결 원장도 다르다 → 0 이 아니라 UNSUPPORTED + 두 사유."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)

    core = _sleeves(_reader(tmp_path).state())["CORE"]
    assert core["status"] == "UNSUPPORTED"
    assert core["n_closed"] is None and core["total_gross_krw"] is None
    assert core["avg_net_r"] is None and core["profit_factor"] is None
    assert core["max_drawdown_r"] is None and core["max_drawdown_krw"] is None
    assert "R 분모가 정의되지 않는다" in core["r_blank_reason"]
    assert "core_fills.jsonl" in core["unsupported_reason"]
    assert core["turnover"]["status"] == "UNSUPPORTED"
    assert core["decision_gate"]["verdict"] == "UNSUPPORTED"


def test_sleeve_turnover_is_unknown_not_zero(tmp_path):
    """계약 ⑤: 회전율은 산출 경로가 없으면 UNKNOWN + 사유다 — 0 으로 채우지 않는다."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)

    turnover = _sleeves(_reader(tmp_path).state())["DAY"]["turnover"]
    assert turnover["status"] == "UNKNOWN"
    assert turnover["bought_frac"] is None and turnover["sold_frac"] is None
    assert "monthly_turnover_from_closed_trades" in turnover["blank_reason"]
    assert "0 으로 채우지 않는다" in turnover["blank_reason"]


def test_sleeve_net_gate_suppresses_net_columns(tmp_path):
    """계약 ④: 전역 net 게이트가 False 면 슬리브 net 열도 전부 None(gross 는 정상)."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    real = load_shadow_closed_trades(_log_dir)[0]
    lp = _dc.replace(real.outcome.pnl, realized_net_pnl_krw=None, realized_r_multiple=None)
    legacy = _dc.replace(real, outcome=_dc.replace(real.outcome, pnl=lp))
    reader = _reader(tmp_path)
    closed = [real, legacy]
    assert reader._net_available(closed) is False

    rows = {row["sleeve"]: row for row in reader._by_sleeve(closed, False)["rows"]}
    day = rows["DAY"]
    assert day["n_closed"] == 2
    assert day["avg_net_r"] is None and day["total_net_krw"] is None
    assert day["net_win_rate"] is None and day["net_profit_factor"] is None
    assert day["avg_gross_r"] is not None and day["total_gross_krw"] is not None


def test_sleeve_decision_contract_is_pre_registered(tmp_path):
    """판정 계약은 표본을 보기 전에 고정된 값으로 payload 에 실린다(사후 조정 방지)."""
    st = _reader(tmp_path).state()          # 표본 0건(offline)에서도 계약은 그대로
    block = st["by_sleeve"]
    contract = block["decision_contract"]
    assert contract["min_closed_per_sleeve"] == 30
    assert contract["min_observation_months"] == 3
    assert contract["primary_metric"] == "avg_net_r"
    assert contract["secondary_metric"] == "profit_factor"
    assert contract["risk_metric"] == "max_drawdown_r"
    assert contract["core_axis"] == ["period_return", "turnover"]
    assert "크기 비교하지 않는다" in contract["cross_sleeve_note"]
    assert block["attribution_basis"] == "ENTRY_FROZEN_STRATEGY_ID"
    day = _sleeves(st)["DAY"]
    assert day["decision_gate"]["verdict"] == "INSUFFICIENT"
    assert day["decision_gate"]["meets_min_closed"] is False
    assert day["observation_months"] == 0


def test_sleeve_vocabulary_matches_candidate_schema():
    """슬리브 어휘 락: 행 어휘 = candidate_schema.SLEEVES + UNKNOWN(슬리브 추가 시 화면에서 누락 금지)."""
    from stockbot.shared.contracts.candidate_schema import SLEEVES
    from stockbot.surface.dashboard.shadow_perf_reader import _SLEEVE_ROW_ORDER

    assert set(_SLEEVE_ROW_ORDER) == set(SLEEVES) | {"UNKNOWN"}
