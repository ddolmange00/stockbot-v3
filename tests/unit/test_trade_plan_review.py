"""매매복기 producer — 체결 × 당시 계획 근거 exact 조인(설계 2.21.8).

fixture 는 손으로 적은 dict 가 아니라 **실제 계약**(toss_order 파서 · CandidateFile · ScenarioRecord ·
ChartSeries)으로 만든다 — 키가 바뀌어도 green 인 기대-잠금 테스트를 만들지 않기 위해서다.
"""
from __future__ import annotations

import hashlib
from dataclasses import replace
from datetime import date, datetime
from decimal import Decimal
from pathlib import Path

from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.trade_plan_review import CHASE_PREMIUM, build_plan_review
from stockbot.entry.watch.models import Archetype
from stockbot.portfolio.toss_account_ledger import (
    build_order_history_view,
    parse_toss_order,
)
from stockbot.scenario.scenario_queue import ScenarioQueueStore, ScenarioRecord
from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    DataQuality,
    KeyLevels,
)
from stockbot.shared.contracts.chart_series import ChartBar, ChartSeries
from stockbot.shared.paths import candidates_dir, market_briefs_dir, scenario_queue_path
from stockbot.shared.utils.atomic_json import write_json
from tests.unit.test_scenario_matcher import _candidate

_AS_OF = date(2026, 8, 20)


# ── fixture 조립 ────────────────────────────────────────────────────────────────
def _fills(*raw_orders: dict) -> list[dict]:
    """토스 원장 raw → 화면이 실제로 받는 체결 행(``periods.all.items``)."""
    parsed = [parse_toss_order(row) for row in raw_orders]
    view = build_order_history_view(parsed, as_of=_AS_OF, usdkrw=Decimal("1390"))
    return view["periods"]["all"]["items"]


def _raw(
    order_id: str,
    symbol: str,
    side: str,
    *,
    price: str,
    at: str,
    currency: str = "KRW",
    quantity: str = "10",
) -> dict:
    return {
        "orderId": order_id, "symbol": symbol, "side": side, "orderType": "LIMIT",
        "timeInForce": "DAY", "status": "FILLED", "price": price, "quantity": quantity,
        "currency": currency, "orderedAt": at, "canceledAt": None,
        "execution": {
            "filledQuantity": quantity, "averageFilledPrice": price,
            "filledAmount": str(Decimal(price) * Decimal(quantity)),
            "commission": "0", "tax": "0", "filledAt": at, "settlementDate": None,
        },
    }


def _write_candidate_file(
    root: Path,
    *,
    market: str,
    scan_mode: str,
    trading_date: str,
    symbol: str,
    candidate_id: str,
    scan_run_id: str,
) -> str:
    base = _candidate(
        key_levels=KeyLevels(
            support=90.0, support_zone_lo=88.0, support_zone_hi=92.0,
            support_zone_count=2, resistance=110.0, prior_high=120.0, prior_low=80.0,
        ),
        playbooks=("SWING_BREAKOUT",),
    )
    item = replace(
        base,
        symbol=symbol,
        candidate_evidence=replace(
            base.candidate_evidence,
            candidate_id=candidate_id, scan_run_id=scan_run_id,
            symbol=symbol, market=market,
        ),
    )
    doc = CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date=trading_date,
        market=market,
        scan_mode=scan_mode,
        created_at_utc=f"{trading_date}T00:00:00+00:00",
        expires_at=f"{trading_date}T23:59:00+00:00",
        data_quality=DataQuality(status="OK", provider="fixture"),
        candidates=(item,),
    )
    name = f"{market}_{scan_mode}_{trading_date}.json"
    write_json(root / name, doc.to_dict())
    return name


def _enqueue_scenario(
    state_dir: Path, *, symbol: str, trading_date: str, stop: float, entry1: float,
) -> ScenarioRecord:
    base = _candidate(
        key_levels=KeyLevels(
            support=90.0, support_zone_lo=88.0, support_zone_hi=92.0,
            support_zone_count=2, resistance=110.0, prior_high=120.0, prior_low=80.0,
        ),
        playbooks=("SWING_BREAKOUT",),
    )
    store = ScenarioQueueStore(scenario_queue_path(state_dir))
    stored = store.enqueue(
        ScenarioRecord(
            symbol=symbol, playbook="SWING_BREAKOUT", archetype=Archetype.BREAKOUT,
            entry1=entry1, stop=stop, candidate_view=replace(base, symbol=symbol),
            style="SWING", trading_date=trading_date,
        ),
        now=datetime.fromisoformat(f"{trading_date}T00:10:00+00:00"),
    )
    assert stored is not None
    return stored


def _daily(
    observe_dir: Path, *, market: str, symbol: str, bars: tuple[tuple[str, float, float], ...],
) -> None:
    """``(date, open, close)`` 만 주면 유효한 OHLC 로 저장한다(고가·저가는 자동 포괄)."""
    chart_bars = tuple(
        ChartBar(day, open_, max(open_, close) * 1.01, min(open_, close) * 0.99, close, 1000.0)
        for day, open_, close in bars
    )
    digest = hashlib.sha256(f"{market}{symbol}{bars}".encode()).hexdigest()[:24]
    ChartSeriesStore(observe_dir).save(ChartSeries(
        bar_set_id=f"bars_{digest}", symbol=symbol, market=market, interval="1d",
        adjusted=True, timezone="Asia/Seoul" if market == "KR" else "America/New_York",
        session="FIXTURE", source="fixture", as_of="2026-08-20T00:00:00+00:00",
        gap_count=None, bars=chart_bars,
    ))


def _review(tmp_path: Path, fills: list[dict], *, us_root: Path | None = None) -> dict:
    return build_plan_review(
        fills,
        state_dir=tmp_path / "state",
        observe_dir=tmp_path / "observe",
        us_candidates_dir=us_root,
        as_of=_AS_OF,
    )


def _row(review: dict, order_id: str) -> dict:
    matches = [row for row in review["rows"] if row["order_id"] == order_id]
    assert len(matches) == 1, f"{order_id} 행이 {len(matches)}개"
    return matches[0]


def _behavior(row: dict, code: str) -> dict | None:
    found = [item for item in row["behaviors"] if item["code"] == code]
    return found[0] if found else None


# ── 3분류 ──────────────────────────────────────────────────────────────────────
def test_three_verdicts_separate_unknown_from_unplanned(tmp_path) -> None:
    """PLANNED(실존) · UNPLANNED(근거는 있는데 없음) · UNKNOWN(근거 자체가 없음)을 분리한다.

    UNKNOWN 을 UNPLANNED 로 합치면 "그날 스캔이 안 돌았다"가 "계획 없이 샀다"로 둔갑한다.
    """
    observe = tmp_path / "observe"
    name = _write_candidate_file(
        candidates_dir(observe), market="KR", scan_mode="PREMARKET",
        trading_date="2026-08-14", symbol="005930",
        candidate_id="scan-14:005930", scan_run_id="scan-14",
    )
    fills = _fills(
        _raw("planned", "005930", "BUY", price="70000", at="2026-08-14T10:00:00+09:00"),
        _raw("unplanned", "000660", "BUY", price="50000", at="2026-08-14T10:05:00+09:00"),
        _raw("unknown", "005930", "BUY", price="70000", at="2026-08-13T10:00:00+09:00"),
    )

    review = _review(tmp_path, fills)

    planned = _row(review, "planned")
    assert planned["verdict"] == "PLANNED"
    # exact identity: 심볼 추정이 아니라 그 파일에서 읽은 실제 id 를 각인한다.
    assert planned["candidate_id"] == "scan-14:005930"
    assert planned["scan_run_id"] == "scan-14"
    assert planned["candidate_source"] == name
    assert _row(review, "unplanned")["verdict"] == "UNPLANNED"
    unknown = _row(review, "unknown")
    assert unknown["verdict"] == "UNKNOWN" and unknown["candidate_id"] is None
    assert "2026-08-13" in unknown["verdict_reason"]
    assert review["counts"] == {"PLANNED": 1, "UNPLANNED": 1, "UNKNOWN": 1}
    assert review["fill_count"] == 3 and review["evidence_errors"] == ()


def test_scenario_queue_alone_makes_a_fill_planned(tmp_path) -> None:
    """후보 파일이 없어도 그 거래일 시나리오가 실존하면 계획 내다(그리고 stop 을 각인한다)."""
    stored = _enqueue_scenario(
        tmp_path / "state", symbol="005930", trading_date="2026-08-14",
        stop=68000.0, entry1=70000.0,
    )
    fills = _fills(_raw("s1", "005930", "BUY", price="70000", at="2026-08-14T10:00:00+09:00"))

    row = _row(_review(tmp_path, fills), "s1")

    assert row["verdict"] == "PLANNED" and row["candidate_id"] is None
    assert row["scenario_id"] == stored.scenario_id and row["scenario_stop"] == 68000.0
    assert row["scenario_playbook"] == "SWING_BREAKOUT"


def test_unknown_when_us_candidate_root_is_not_wired(tmp_path) -> None:
    """미장 근거 루트가 주입되지 않으면 판정 불가로 남긴다 — 빈 루트를 '계획 없음'으로 읽지 않는다."""
    fills = _fills(_raw(
        "us1", "ATOM", "BUY", price="5.59", currency="USD",
        at="2026-08-14T22:50:00+09:00",
    ))

    row = _row(_review(tmp_path, fills, us_root=None), "us1")

    assert row["verdict"] == "UNKNOWN" and row["market"] == "US"
    assert "US 후보 근거 루트가 주입되지 않아" in row["verdict_reason"]


def test_us_fill_resolves_against_its_new_york_session_date(tmp_path) -> None:
    """미장 체결은 **뉴욕 세션 날짜**로 후보를 찾는다.

    KST 로 조회하면 22:30 이후 체결이 하루 뒤 파일을 찾아 영구 미스한다 — 그 회귀를 잠근다.
    같은 체결에 대해 08-14(뉴욕) 파일은 PLANNED, 08-15(KST) 파일만 있으면 UNKNOWN 이어야 한다.
    """
    us_root = tmp_path / "us_candidates"
    _write_candidate_file(
        us_root, market="US", scan_mode="CLOSE", trading_date="2026-08-14",
        symbol="ATOM", candidate_id="us-14:ATOM", scan_run_id="us-14",
    )
    fills = _fills(_raw(
        "us1", "ATOM", "BUY", price="5.59", currency="USD",
        at="2026-08-14T22:50:00+09:00",   # = 2026-08-14 09:50 America/New_York
    ))

    row = _row(_review(tmp_path, fills, us_root=us_root), "us1")

    assert row["session_date"] == "2026-08-14"
    assert row["briefing_date"] == "2026-08-14"   # 브리핑은 KST 색인이라 별도 축이다
    assert row["verdict"] == "PLANNED" and row["candidate_id"] == "us-14:ATOM"

    # KST 날짜(08-15) 파일만 있는 저장소에서는 같은 체결이 PLANNED 가 되면 안 된다.
    other = tmp_path / "us_candidates_kst"
    _write_candidate_file(
        other, market="US", scan_mode="CLOSE", trading_date="2026-08-15",
        symbol="ATOM", candidate_id="us-15:ATOM", scan_run_id="us-15",
    )
    assert _row(_review(tmp_path, fills, us_root=other), "us1")["verdict"] == "UNKNOWN"


def test_briefing_presence_is_read_from_the_persisted_brief_day(tmp_path) -> None:
    write_json(
        market_briefs_dir(tmp_path / "state") / "2026-08-14" / "PREMARKET" / "0001_b.json",
        {"any": "document"},
    )
    fills = _fills(
        _raw("with", "005930", "BUY", price="70000", at="2026-08-14T10:00:00+09:00"),
        _raw("without", "005930", "BUY", price="70000", at="2026-08-13T10:00:00+09:00"),
    )

    review = _review(tmp_path, fills)

    assert _row(review, "with")["briefing_present"] is True
    assert _row(review, "without")["briefing_present"] is False
    assert review["briefing_present_count"] == 1


def test_market_stays_unresolved_without_a_currency(tmp_path) -> None:
    """통화가 없으면 시장을 추측하지 않는다(심볼 모양 추정 금지)."""
    raw = _raw("nc", "005930", "BUY", price="70000", at="2026-08-14T10:00:00+09:00")
    raw["currency"] = None
    row = _row(_review(tmp_path, _fills(raw)), "nc")

    assert row["market"] is None and row["verdict"] == "UNKNOWN"
    assert row["session_date"] is None and "통화" in row["verdict_reason"]


# ── 행동 증거 ───────────────────────────────────────────────────────────────────
def test_chase_buy_uses_the_session_open_and_carries_its_numbers(tmp_path) -> None:
    observe = tmp_path / "observe"
    _write_candidate_file(
        candidates_dir(observe), market="KR", scan_mode="PREMARKET",
        trading_date="2026-08-14", symbol="005930",
        candidate_id="scan-14:005930", scan_run_id="scan-14",
    )
    _daily(observe, market="KR", symbol="005930", bars=(("2026-08-14", 70000.0, 72500.0),))
    fills = _fills(
        # 시가 70,000 대비 +3.0% 정확히 = 임계 포함(>=)
        _raw("chase", "005930", "BUY", price="72100", at="2026-08-14T10:00:00+09:00"),
        _raw("calm", "005930", "BUY", price="72000", at="2026-08-14T10:01:00+09:00"),
    )

    review = _review(tmp_path, fills)

    chase = _behavior(_row(review, "chase"), "CHASE_BUY")
    assert chase["status"] == "DETECTED"
    assert chase["evidence"]["session_open"] == "70000.0"
    assert chase["evidence"]["fill_price"] == "72100"
    assert Decimal(chase["evidence"]["premium"]) >= CHASE_PREMIUM
    assert chase["evidence"]["threshold"] == str(CHASE_PREMIUM)
    assert chase["evidence"]["bar_date"] == "2026-08-14"

    calm = _behavior(_row(review, "calm"), "CHASE_BUY")
    assert calm["status"] == "CLEAR" and Decimal(calm["evidence"]["premium"]) < CHASE_PREMIUM
    assert review["behavior_counts"]["CHASE_BUY"] == 1
    assert review["behavior_unsupported"]["CHASE_BUY"] == 0
    assert review["thresholds"]["CHASE_BUY"] == str(CHASE_PREMIUM)


def test_chase_buy_is_unsupported_without_a_stored_daily_bar(tmp_path) -> None:
    """일봉이 없으면 시가를 지어내지 않고 판정 불가로 남긴다(0%·CLEAR 로 강등 금지)."""
    observe = tmp_path / "observe"
    # 그 종목의 다른 날 봉만 있는 경우도 같은 취급이어야 한다.
    _daily(observe, market="KR", symbol="005930", bars=(("2026-08-13", 70000.0, 70500.0),))
    fills = _fills(
        _raw("noseries", "000660", "BUY", price="50000", at="2026-08-14T10:00:00+09:00"),
        _raw("nobar", "005930", "BUY", price="72100", at="2026-08-14T10:00:00+09:00"),
    )

    review = _review(tmp_path, fills)

    no_series = _behavior(_row(review, "noseries"), "CHASE_BUY")
    no_bar = _behavior(_row(review, "nobar"), "CHASE_BUY")
    assert no_series["status"] == "UNSUPPORTED" and "일봉이 없어" in no_series["reason"]
    assert no_bar["status"] == "UNSUPPORTED" and "거래일 봉이 없어" in no_bar["reason"]
    assert review["behavior_counts"]["CHASE_BUY"] == 0
    assert review["behavior_unsupported"]["CHASE_BUY"] == 2


def test_sells_carry_no_behaviour_rows(tmp_path) -> None:
    fills = _fills(_raw("sell", "005930", "SELL", price="70000", at="2026-08-14T10:00:00+09:00"))
    assert _row(_review(tmp_path, fills), "sell")["behaviors"] == []


def test_held_below_stop_needs_a_planned_scenario_stop(tmp_path) -> None:
    """시나리오 stop 이 없는 건에는 이 판정을 아예 붙이지 않는다(없는 계획을 만들지 않는다)."""
    observe = tmp_path / "observe"
    _write_candidate_file(
        candidates_dir(observe), market="KR", scan_mode="PREMARKET",
        trading_date="2026-08-14", symbol="005930",
        candidate_id="scan-14:005930", scan_run_id="scan-14",
    )
    _daily(observe, market="KR", symbol="005930", bars=(
        ("2026-08-14", 70000.0, 70000.0), ("2026-08-17", 69000.0, 60000.0),
    ))
    fills = _fills(_raw("nostop", "005930", "BUY", price="70000", at="2026-08-14T10:00:00+09:00"))

    row = _row(_review(tmp_path, fills), "nostop")

    assert row["verdict"] == "PLANNED" and row["scenario_stop"] is None
    assert _behavior(row, "HELD_BELOW_STOP") is None


def test_held_below_stop_detects_a_breach_with_no_later_sell(tmp_path) -> None:
    observe = tmp_path / "observe"
    _enqueue_scenario(
        tmp_path / "state", symbol="005930", trading_date="2026-08-14",
        stop=68000.0, entry1=70000.0,
    )
    _daily(observe, market="KR", symbol="005930", bars=(
        ("2026-08-14", 70000.0, 70000.0),
        ("2026-08-17", 69000.0, 67000.0),   # 손절선 아래 종가
        ("2026-08-18", 67000.0, 66000.0),
    ))
    fills = _fills(_raw("held", "005930", "BUY", price="70000", at="2026-08-14T10:00:00+09:00"))

    review = _review(tmp_path, fills)
    behavior = _behavior(_row(review, "held"), "HELD_BELOW_STOP")

    assert behavior["status"] == "DETECTED"
    assert behavior["evidence"]["stop"] == "68000.0"
    assert behavior["evidence"]["breach_date"] == "2026-08-17"
    assert behavior["evidence"]["breach_close"] == "67000.0"
    assert behavior["evidence"]["sell_date_after_breach"] is None
    assert review["behavior_counts"]["HELD_BELOW_STOP"] == 1


def test_held_below_stop_clears_when_a_sell_follows_the_breach(tmp_path) -> None:
    observe = tmp_path / "observe"
    _enqueue_scenario(
        tmp_path / "state", symbol="005930", trading_date="2026-08-14",
        stop=68000.0, entry1=70000.0,
    )
    _daily(observe, market="KR", symbol="005930", bars=(
        ("2026-08-14", 70000.0, 70000.0), ("2026-08-17", 69000.0, 67000.0),
    ))
    fills = _fills(
        _raw("held", "005930", "BUY", price="70000", at="2026-08-14T10:00:00+09:00"),
        _raw("cut", "005930", "SELL", price="67000", at="2026-08-17T14:00:00+09:00"),
    )

    behavior = _behavior(_row(_review(tmp_path, fills), "held"), "HELD_BELOW_STOP")

    assert behavior["status"] == "CLEAR"
    assert behavior["evidence"]["sell_date_after_breach"] == "2026-08-17"


def test_held_below_stop_is_unsupported_without_forward_bars(tmp_path) -> None:
    _enqueue_scenario(
        tmp_path / "state", symbol="005930", trading_date="2026-08-14",
        stop=68000.0, entry1=70000.0,
    )
    _daily(tmp_path / "observe", market="KR", symbol="005930", bars=(
        ("2026-08-12", 70000.0, 70000.0), ("2026-08-13", 70000.0, 70000.0),
    ))
    fills = _fills(_raw("held", "005930", "BUY", price="70000", at="2026-08-14T10:00:00+09:00"))

    review = _review(tmp_path, fills)
    behavior = _behavior(_row(review, "held"), "HELD_BELOW_STOP")

    assert behavior["status"] == "UNSUPPORTED" and "이후 저장된 일봉이 없어" in behavior["reason"]
    assert review["behavior_unsupported"]["HELD_BELOW_STOP"] == 1


# ── 경계 ────────────────────────────────────────────────────────────────────────
def test_review_is_read_only(tmp_path) -> None:
    """복기는 어떤 파일도 만들거나 바꾸지 않는다(표면 GET 마다 호출되는 판독 경로)."""
    observe = tmp_path / "observe"
    _write_candidate_file(
        candidates_dir(observe), market="KR", scan_mode="PREMARKET",
        trading_date="2026-08-14", symbol="005930",
        candidate_id="scan-14:005930", scan_run_id="scan-14",
    )
    _enqueue_scenario(
        tmp_path / "state", symbol="005930", trading_date="2026-08-14",
        stop=68000.0, entry1=70000.0,
    )
    _daily(observe, market="KR", symbol="005930", bars=(("2026-08-14", 70000.0, 72500.0),))
    fills = _fills(_raw("b", "005930", "BUY", price="72100", at="2026-08-14T10:00:00+09:00"))

    def fingerprint() -> dict[str, tuple[int, bytes]]:
        return {
            str(path.relative_to(tmp_path)): (path.stat().st_size, path.read_bytes())
            for path in sorted(tmp_path.rglob("*")) if path.is_file()
        }

    before = fingerprint()
    _review(tmp_path, fills)

    assert fingerprint() == before


def test_empty_fill_list_reports_a_reason_instead_of_a_silent_blank(tmp_path) -> None:
    review = _review(tmp_path, [])

    assert review["rows"] == [] and review["fill_count"] == 0
    assert review["blank_reason"]
    assert review["counts"] == {"PLANNED": 0, "UNPLANNED": 0, "UNKNOWN": 0}


def test_corrupt_candidate_file_is_surfaced_not_swallowed(tmp_path) -> None:
    root = candidates_dir(tmp_path / "observe")
    root.mkdir(parents=True, exist_ok=True)
    (root / "KR_PREMARKET_2026-08-14.json").write_text("{not json", encoding="utf-8")
    fills = _fills(_raw("x", "005930", "BUY", price="70000", at="2026-08-14T10:00:00+09:00"))

    review = _review(tmp_path, fills)

    assert review["evidence_errors"], "손상 후보 파일이 조용히 사라졌다"
    # 판독 실패한 파일은 근거로 세지 않는다 — 없는 근거를 '있다'로 치면 UNPLANNED 오판이 된다.
    assert _row(review, "x")["verdict"] == "UNKNOWN"
