"""미장(US) shadow 실매매 성과 reader (UsShadowPerfReader) 단위 테스트.

국장 ShadowPerfReader 의 US 미러. 소스 = US counterfactual ``trade_events-<date>.jsonl``(net_usd) +
``us_shadow_book.json``(오픈·running realized). fixture 는 실제 US 원장 바이트 스키마를 그대로 미러한다
(원칙 D — 충실 mock). 러너 미가동 = offline-honest·malformed honest-skip·통화=USD(net).
"""
from __future__ import annotations

import json

import pytest

from stockbot.surface.dashboard.us_shadow_perf_reader import (
    _US_SHADOW_BOOK_FILENAME,
    UsShadowPerfReader,
)

_TS = "2026-07-13T13:30:03.861984+00:00"
_EXIT_TS = "2026-07-13T13:43:09.259246+00:00"


def _entry_event(
    trade_id: str, symbol: str, *, entry=10.0, stop=8.0, qty=100, strategy="US-S01_GAP_CONTINUATION",
    feature_extra: dict | None = None,
) -> dict:
    """``feature_extra`` = A7 귀속 계보 스탬프 주입구(sleeve_revision 등). 기본은 실 원장과 동일하게
    스탬프 없음(2026-09-03 실측: 생산자가 아직 적지 않는다)."""
    return {
        "event_id": f"{trade_id}:entry",
        "event_type": "ENTRY_SNAPSHOT",
        "trade_id": trade_id,
        "ts": _TS,
        "payload": {
            "trade_id": trade_id,
            "symbol": symbol,
            "market": "NASDAQ",
            "side": "LONG",
            "entry_decision_ts": _TS,
            "target_qty": qty,
            "entry_avg_fill_price_krw": entry,   # 값은 USD 맥락(필드명은 KR 계약 승계)
            "initial_stop_price_krw": stop,
            "initial_risk_per_share_krw": round(entry - stop, 6),
            "setup_archetype": "EVENT_CONTINUATION",
            "strategy_id": strategy,
            "entry_arrival_price_krw": None,
            "feature_snapshot": {
                "plan_id": f"2026-07-13_{symbol}_{strategy}", "leg_index": 1,
                **(feature_extra or {}),
            },
            "policy_version": None,
        },
        "correction_of": None,
    }


def _fill_event(trade_id: str, symbol: str) -> dict:
    """US FILL payload — ``price``/``qty`` 키(국장 TradeFill 의 price_krw 계약과 불일치)."""
    return {
        "event_id": f"{trade_id}:fill:leg1",
        "event_type": "FILL",
        "trade_id": trade_id,
        "ts": _TS,
        "payload": {"symbol": symbol, "price": 10.0, "qty": 100, "leg_index": 1},
        "correction_of": None,
    }


def _closed_event(
    trade_id: str, *, net_usd: float, exit_price=11.0, qty=100, reason="TAKE_PROFIT"
) -> dict:
    return {
        "event_id": f"{trade_id}:closed",
        "event_type": "TRADE_CLOSED",
        "trade_id": trade_id,
        "ts": _EXIT_TS,
        "payload": {
            "exit_reason": reason,
            "exit_tier": "FINAL",
            "closed_qty": qty,
            "exit_decision_ts": _EXIT_TS,
            "exit_arrival_price_krw": None,
            "exit_avg_fill_price_krw": exit_price,
            "final_stop_price_krw": 8.0,
            "holding_seconds": 600,
            "max_data_age_seconds": None,
            "excursions": None,
            "giveback_r": None,
            "pnl": None,          # US 는 pnl 을 채우지 않고 net_usd 로 손익 전달
            "net_usd": net_usd,
        },
        "correction_of": None,
    }


def _write_ledger(tmp_path, events: list[dict]) -> None:
    part = tmp_path / "ledger" / "counterfactual"
    part.mkdir(parents=True)
    lines = "\n".join(json.dumps(e) for e in events) + "\n"
    (part / "trade_events-2026-07-13.jsonl").write_text(lines, encoding="utf-8")


def _write_book(tmp_path, book: dict) -> None:
    state = tmp_path / "state"
    state.mkdir(parents=True, exist_ok=True)
    (state / _US_SHADOW_BOOK_FILENAME).write_text(json.dumps(book), encoding="utf-8")


def _reader(tmp_path) -> UsShadowPerfReader:
    return UsShadowPerfReader(tmp_path / "ledger", tmp_path / "state", mode="counterfactual")


def _book(positions: list[dict], *, realized: float = -100.0) -> dict:
    return {
        "schema_version": "us_shadow_book.v1",
        "pending": {},
        "positions": {p["trade_id"]: p for p in positions},
        "realized_net_usd_total": realized,
    }


def _pos(trade_id: str, symbol: str, *, avg=10.0, last=11.0, qty=50, stop=9.0, initial_stop=8.0) -> dict:
    return {
        "trade_id": trade_id, "symbol": symbol, "strategy_id": "US-S01_GAP_CONTINUATION",
        "playbook": "EVENT_CONTINUATION", "qty": qty, "avg_price": avg, "stop": stop,
        "initial_stop": initial_stop, "target": 15.0, "time_stop_sessions": 2,
        "entry_trading_date": "2026-07-13", "entry_ts": _TS, "market": "NASDAQ",
        "mfe_price": last, "mae_price": avg, "last_price": last, "last_quote_trading_date": "2026-07-13",
    }


def test_comparison_arm_books_exposed_separately_and_never_merged(tmp_path):
    """F1(owner 2026-09-03): 비교군 arm 보유는 `comparison` 축으로 분리 노출 — 본장부
    open_positions 와 절대 합산하지 않는다(비교군 RPRX 를 본장부 보유로 오인한 실사고 봉쇄)."""
    from stockbot.shared.utils.atomic_json import write_json

    write_json(tmp_path / "state" / "us_shadow_book.json", _book([]))
    arm = tmp_path / "state" / "comparison_arms" / "deterministic_baseline"
    write_json(arm / "us_shadow_book.json",
               _book([_pos("t-rprx", "RPRX", avg=62.475, last=63.0, qty=128)], realized=12.5))
    (tmp_path / "state" / "comparison_arms" / "broken_arm").mkdir(parents=True)
    (tmp_path / "state" / "comparison_arms" / "broken_arm" / "us_shadow_book.json").write_text(
        "{not json", encoding="utf-8",
    )

    st = _reader(tmp_path).state()

    assert st["open_positions"] == []  # 본장부 0 유지 — 비교군이 새어 들어오지 않는다
    comp = st["comparison"]
    assert list(comp) == ["DETERMINISTIC_BASELINE"]  # 손상 arm 은 honest-skip
    arm_state = comp["DETERMINISTIC_BASELINE"]
    assert arm_state["execution_authority"] == "OBSERVATION_ONLY"
    assert [r["symbol"] for r in arm_state["open_positions"]] == ["RPRX"]
    assert arm_state["open_positions"][0]["qty"] == 128
    assert arm_state["realized_net_usd_total"] == 12.5


def test_comparison_absent_is_empty_not_error(tmp_path):
    st = _reader(tmp_path).state()
    assert st["comparison"] == {}


# ----------------------------------------------------------------- offline
def test_offline_when_no_trade_events(tmp_path):
    st = _reader(tmp_path).state()
    assert st["available"] is False
    assert st["currency"] == "USD"
    assert st["net_available"] is True
    assert st["book_loaded"] is False
    assert st["kpis"]["n_closed"] == 0
    assert st["kpis"]["total_net_usd"] == 0.0
    assert st["kpis"]["realized_net_usd_total"] is None
    assert st["open_positions"] == [] and st["closed_feed"] == []
    assert st["entries"] == {"n_open": 0, "n_closed": 0, "n_total": 0, "n_symbols": 0}
    assert st["entry_denies"]["tracking_status"] == "UNKNOWN"


def test_entry_denies_remain_visible_without_any_trade_events(tmp_path):
    from stockbot.learning.us_entry_deny import UsEntryDenyLedger, UsEntryDenyRecord

    ledger_dir = tmp_path / "ledger" / "counterfactual"
    ledger = UsEntryDenyLedger(ledger_dir)
    assert ledger.record(UsEntryDenyRecord(
        at_utc=_TS,
        trading_date="2026-07-13",
        symbol="NVDA",
        reason="kill_switch_active",
        playbook="52W_HIGH_PULLBACK",
        plan_id="p1",
        strategy_id="US-S02_52W_HIGH_PULLBACK",
        leg_index=1,
        limit_price=99.0,
        observed_price=98.9,
        gate_holds=("kill_switch_active",),
        comparison_arm="LLM_SELECTED",
    )) is True

    st = _reader(tmp_path).state()

    assert st["available"] is False  # 체결 원장과 deny 원장을 같은 성과 표본으로 섞지 않는다.
    deny = st["entry_denies"]
    assert deny["tracking_status"] == "TRACKED"
    assert deny["total"] == 1 and deny["by_reason"] == {"kill_switch_active": 1}
    assert deny["recent"][0]["symbol"] == "NVDA"
    assert deny["recent"][0]["limit_price"] == pytest.approx(99.0)


# ----------------------------------------------------------------- 청산 집계(net USD)
def test_closed_win_and_loss_net_usd(tmp_path):
    events = [
        _entry_event("t1", "AAA"),
        _closed_event("t1", net_usd=100.0, exit_price=11.0, reason="TAKE_PROFIT"),
        _entry_event("t2", "BBB"),
        _closed_event("t2", net_usd=-200.0, exit_price=8.0, reason="PROTECTIVE_STOP_HIT"),
    ]
    _write_ledger(tmp_path, events)
    _write_book(tmp_path, _book([], realized=-100.0))
    st = _reader(tmp_path).state()
    assert st["available"] is True
    k = st["kpis"]
    assert k["n_closed"] == 2
    assert k["total_net_usd"] == pytest.approx(-100.0)   # 100 + (-200)
    assert k["win_rate"] == pytest.approx(0.5)           # 1승 1패
    # net R = net_usd / (1R * qty); 1R = 10-8 = 2, qty = 100 → denom 200 → +0.5, -1.0 → 평균 -0.25
    assert k["avg_net_r"] == pytest.approx(-0.25)
    assert k["realized_net_usd_total"] == pytest.approx(-100.0)
    feed = {r["symbol"]: r for r in st["closed_feed"]}
    assert feed["AAA"]["net_usd"] == pytest.approx(100.0)
    assert feed["AAA"]["net_r"] == pytest.approx(0.5)
    assert feed["AAA"]["exit_reason"] == "TAKE_PROFIT"
    assert feed["AAA"]["holding_min"] == pytest.approx(10.0)
    assert feed["BBB"]["net_usd"] == pytest.approx(-200.0)
    assert feed["BBB"]["net_r"] == pytest.approx(-1.0)
    assert feed["BBB"]["exit_reason"] == "PROTECTIVE_STOP_HIT"


def test_new_closed_record_uses_persisted_actual_fill_r_not_entry_plan_r(tmp_path):
    entry = _entry_event("t1", "AAA", entry=100.0, stop=93.6, qty=60)
    closed = _closed_event("t1", net_usd=480.0, exit_price=108.0, qty=60)
    closed["payload"].update({
        "pnl": {
            "realized_net_pnl_krw": 480.0,
            "realized_r_multiple": 1.0,
        },
        "risk_per_share": 8.0,
        "planned_risk_per_share": 6.4,
        "r_multiple_basis": "REALIZED_ENTRY_MINUS_INITIAL_STOP",
    })
    _write_ledger(tmp_path, [entry, closed])
    _write_book(tmp_path, _book([], realized=480.0))

    st = _reader(tmp_path).state()

    # 구 리더 재계산이면 480/(6.4*60)=1.25로 부풀지만 생산자 실제 R=1.0을 우선한다.
    assert st["kpis"]["avg_net_r"] == pytest.approx(1.0)
    row = st["closed_feed"][0]
    assert row["net_r"] == pytest.approx(1.0)
    assert row["risk_per_share_usd"] == pytest.approx(8.0)
    assert row["plan_risk_per_share_usd"] == pytest.approx(6.4)
    assert row["r_multiple_basis"] == "REALIZED_ENTRY_MINUS_INITIAL_STOP"


# ----------------------------------------------------------------- 오픈 포지션(book flat 스키마)
def test_open_positions_from_book(tmp_path):
    _write_ledger(tmp_path, [_entry_event("t1", "AAA")])  # 청산 없음 → 오픈
    _write_book(tmp_path, _book([_pos("t1", "AAA", avg=10.0, last=11.0, qty=50, initial_stop=8.0)]))
    st = _reader(tmp_path).state()
    assert len(st["open_positions"]) == 1
    p = st["open_positions"][0]
    assert p["symbol"] == "AAA"
    assert p["qty"] == 50
    assert p["avg_price_usd"] == pytest.approx(10.0)
    assert p["last_price_usd"] == pytest.approx(11.0)
    assert p["unrealized_usd"] == pytest.approx(50.0)      # (11-10)*50
    assert p["unrealized_pct"] == pytest.approx(10.0)      # (1/10)*100
    assert p["unrealized_r"] == pytest.approx(0.5)         # (11-10)/(10-8)
    assert st["entries"]["n_open"] == 1


# ----------------------------------------------------------------- book 부재(원장만)
def test_book_absent_ledger_still_aggregates(tmp_path):
    _write_ledger(tmp_path, [_entry_event("t1", "AAA"), _closed_event("t1", net_usd=50.0)])
    # book 파일 미작성
    st = _reader(tmp_path).state()
    assert st["book_loaded"] is False
    assert st["open_positions"] == []                     # book 없으면 오픈 미표시(권위=book)
    assert st["kpis"]["n_closed"] == 1
    assert st["kpis"]["total_net_usd"] == pytest.approx(50.0)
    assert st["kpis"]["realized_net_usd_total"] is None    # book 부재 → 날조 금지


# ----------------------------------------------------------------- fill 필터 + malformed skip
def test_fill_events_filtered_and_malformed_skipped(tmp_path):
    part = tmp_path / "ledger" / "counterfactual"
    part.mkdir(parents=True)
    good = [
        json.dumps(_entry_event("t1", "AAA")),
        json.dumps(_fill_event("t1", "AAA")),          # US price_krw 불일치 fill → reader 가 페어링 전 제외
        "{ this is not json",                            # malformed → honest-skip
        json.dumps(_closed_event("t1", net_usd=100.0)),
    ]
    (part / "trade_events-2026-07-13.jsonl").write_text("\n".join(good) + "\n", encoding="utf-8")
    _write_book(tmp_path, _book([]))
    st = _reader(tmp_path).state()
    assert st["available"] is True
    assert st["kpis"]["n_closed"] == 1                   # entry+closed 페어링(fill/garbage 무해)
    assert st["kpis"]["total_net_usd"] == pytest.approx(100.0)


# ----------------------------------------------------------------- 손상 book fail-soft
def test_corrupt_book_fail_soft(tmp_path):
    _write_ledger(tmp_path, [_entry_event("t1", "AAA"), _closed_event("t1", net_usd=50.0)])
    state = tmp_path / "state"
    state.mkdir(parents=True)
    (state / _US_SHADOW_BOOK_FILENAME).write_text("{ broken", encoding="utf-8")
    st = _reader(tmp_path).state()
    assert st["book_loaded"] is False                    # 손상 → 무raise
    assert st["kpis"]["n_closed"] == 1                   # 원장 집계는 정상


# --------------------------------------------------- A7: 지평 슬리브(DAY/SWING/CORE) 분리 측정
def _sleeves(state) -> dict:
    return {row["sleeve"]: row for row in state["by_sleeve"]["rows"]}


def _write_arm_ledger(tmp_path, arm: str, events: list[dict]) -> None:
    """비교군 arm 파티션 — 본장부와 같은 스키마·같은 파일명, 위치만 다르다."""
    part = tmp_path / "ledger" / "counterfactual" / "comparison_arms" / arm
    part.mkdir(parents=True, exist_ok=True)
    lines = "\n".join(json.dumps(e) for e in events) + "\n"
    (part / "trade_events-2026-07-13.jsonl").write_text(lines, encoding="utf-8")


def test_sleeve_split_conserves_closed_count_and_separates_horizons(tmp_path):
    """계약 ①: DAY/SWING/UNKNOWN 의 n 합 = 집계 대상 청산 수이고 두 지평의 성과가 갈린다."""
    events = [
        _entry_event("t1", "AAA", strategy="US-S01_GAP_CONTINUATION"),        # DAY
        _closed_event("t1", net_usd=100.0),                                    # +0.5R
        _entry_event("t2", "BBB", strategy="US-S02_52W_HIGH_PULLBACK"),        # SWING
        _closed_event("t2", net_usd=-200.0, exit_price=8.0,
                      reason="PROTECTIVE_STOP_HIT"),                           # -1.0R
        # STR-3: US-S04_VOLUME_SURGE 시드는 INTRADAY_MOMENTUM 후보 유형과 함께 삭제됐다 —
        # DAY 슬리브 표본은 남은 GAP 시드(US-S01)가 낸다.
        _entry_event("t3", "CCC", strategy="US-S01_GAP_CONTINUATION"),         # DAY
        _closed_event("t3", net_usd=-100.0, exit_price=9.0,
                      reason="PROTECTIVE_STOP_HIT"),                           # -0.5R
    ]
    _write_ledger(tmp_path, events)

    st = _reader(tmp_path).state()
    block = st["by_sleeve"]
    rows = _sleeves(st)

    assert [r["sleeve"] for r in block["rows"]] == ["DAY", "SWING", "CORE", "UNKNOWN"]
    assert block["market"] == "US" and block["currency"] == "USD"
    assert rows["DAY"]["n_closed"] == 2 and rows["SWING"]["n_closed"] == 1
    assert rows["UNKNOWN"]["n_closed"] == 0
    coverage = block["coverage"]
    assert coverage["n_closed_total"] == st["kpis"]["n_closed"] == 3
    assert coverage["n_attributed_total"] == 3           # 슬리브에서 표본이 새지 않는다
    # 한 평균에 섞였으면 셋 다 같은 수가 됐을 것: 단타와 스윙이 실제로 갈린다.
    assert rows["DAY"]["total_net_usd"] == pytest.approx(0.0)
    assert rows["SWING"]["total_net_usd"] == pytest.approx(-200.0)
    assert rows["DAY"]["avg_net_r"] == pytest.approx(0.0)      # (+0.5 - 0.5)/2
    assert rows["SWING"]["avg_net_r"] == pytest.approx(-1.0)
    assert rows["DAY"]["observation_months"] == 1
    assert rows["DAY"]["first_exit_month"] == rows["DAY"]["last_exit_month"] == "2026-07"
    # 슬리브 단독 청산곡선 MDD(net R): DAY 는 +0.5 뒤 -0.5 → 낙폭 -0.5
    assert rows["DAY"]["max_drawdown_r"] == pytest.approx(-0.5)
    assert rows["SWING"]["max_drawdown_r"] == pytest.approx(-1.0)
    # 기존 축은 무변경(additive)
    assert st["kpis"]["total_net_usd"] == pytest.approx(-200.0)
    assert len(st["closed_feed"]) == 3


def test_unregistered_strategy_id_falls_to_unknown_sleeve(tmp_path):
    """미등록 strategy_id 는 DAY/SWING 으로 추정하지 않고 UNKNOWN + 사유코드로 남긴다.

    실 원장 근거: data/us/ledger/live/_quarantine 의 구 진입은 strategy_id="S01"(KR 형식)이라
    US 레지스트리에 없다 — 이런 표본을 조용히 US-S01 로 붙이면 지평 성과가 오염된다.
    """
    events = [
        _entry_event("t1", "AAA", strategy="S01"),
        _closed_event("t1", net_usd=50.0),
    ]
    _write_ledger(tmp_path, events)

    rows = _sleeves(_reader(tmp_path).state())
    assert rows["UNKNOWN"]["n_closed"] == 1
    assert rows["DAY"]["n_closed"] == 0 and rows["SWING"]["n_closed"] == 0
    assert rows["UNKNOWN"]["unknown_reasons"] == {"UNREGISTERED_STRATEGY_ID": 1}


def test_per_strategy_stamp_survives_a_seed_addition(tmp_path):
    """W7: 새 시드가 늘어도 과거 표본이 UNKNOWN 으로 몰살되지 않는다(DK-18 U-C 결함의 수리).

    리더가 대조하는 값은 **그 전략 1건**의 지평 지문이다. 맵 전체 지문과 값이 다르다는 것 자체가
    "게이트가 맵 전체에 반응하지 않는다"는 증거이며, 시드 추가로 회전하는 것은 맵 지문뿐이다
    (그 회전 특성은 tests/unit/test_us_catalog.py 가 직접 잠근다).
    """
    from stockbot.strategies.us_catalog import (
        US_SLEEVE_DECLARATION_REVISION,
        strategy_sleeve_revision,
    )

    narrow = strategy_sleeve_revision("US-S01_GAP_CONTINUATION")
    assert narrow != US_SLEEVE_DECLARATION_REVISION
    _write_ledger(tmp_path, [
        _entry_event("t1", "AAA", strategy="US-S01_GAP_CONTINUATION",
                     feature_extra={"sleeve_revision": narrow}),
        _closed_event("t1", net_usd=100.0),
    ])

    st = _reader(tmp_path).state()
    rows = _sleeves(st)
    assert rows["DAY"]["n_closed"] == 1 and rows["UNKNOWN"]["n_closed"] == 0
    assert st["by_sleeve"]["coverage"]["revision_check"]["mismatched_n"] == 0


def test_stale_sleeve_declaration_revision_is_quarantined_as_unknown(tmp_path):
    """계약 ②: 진입 시 찍힌 슬리브 선언 revision 이 현행과 다르면 현재 선언으로 재귀속하지 않는다."""
    from stockbot.strategies.us_catalog import US_SLEEVE_DECLARATION_REVISION

    events = [
        _entry_event("t1", "AAA", strategy="US-S01_GAP_CONTINUATION",
                     feature_extra={"sleeve_revision": "us-sleeve-STALEdeclaration0000"}),
        _closed_event("t1", net_usd=100.0),
        _entry_event("t2", "BBB", strategy="US-S01_GAP_CONTINUATION",
                     feature_extra={"sleeve_revision": US_SLEEVE_DECLARATION_REVISION}),
        _closed_event("t2", net_usd=100.0),
    ]
    _write_ledger(tmp_path, events)

    st = _reader(tmp_path).state()
    rows = _sleeves(st)
    assert rows["DAY"]["n_closed"] == 1                    # 현행 스탬프 건만 귀속
    assert rows["UNKNOWN"]["n_closed"] == 1
    assert rows["UNKNOWN"]["unknown_reasons"] == {"SLEEVE_REVISION_MISMATCH": 1}
    check = st["by_sleeve"]["coverage"]["revision_check"]
    assert check["current"] == US_SLEEVE_DECLARATION_REVISION
    assert check["stamped_n"] == 2 and check["unstamped_n"] == 0
    assert check["mismatched_n"] == 1
    assert check["unstamped_reason"] is None               # 전건 스탬프 → 사유 없음


def test_unstamped_entries_are_counted_not_hidden(tmp_path):
    """현재 생산자는 계보를 안 찍는다(실측) → 검증 불가를 검증됨으로 올리지 않고 숫자로 낸다."""
    _write_ledger(tmp_path, [_entry_event("t1", "AAA"), _closed_event("t1", net_usd=10.0)])

    check = _reader(tmp_path).state()["by_sleeve"]["coverage"]["revision_check"]
    assert check["basis"] == "SLEEVE_DECLARATION_REVISION"
    assert check["stamped_n"] == 0 and check["unstamped_n"] == 1
    assert check["mismatched_n"] == 0                       # 미상은 불일치가 아니다
    assert check["strategy_revision_stamped_n"] == 0
    # 생산자 사실: 스탬프는 us_shadow_book 의 ENTRY_SNAPSHOT 발행부가 찍는다(구 주석의
    # "us_shadow_runner 가 아직 안 찍는다"는 2026-09-05 시점 거짓 — W7 에서 정정).
    assert "us_shadow_book" in check["unstamped_reason"]
    assert "strategy_revision" in check["gate_note"]


def test_comparison_arm_trades_never_enter_the_sleeve_axis(tmp_path):
    """계약 ③: 비교군 arm 청산은 본장부 슬리브 표본에 섞이지 않는다(봇 성과 아님)."""
    _write_ledger(tmp_path, [
        _entry_event("t1", "AAA", strategy="US-S01_GAP_CONTINUATION"),
        _closed_event("t1", net_usd=100.0),
    ])
    _write_arm_ledger(tmp_path, "deterministic_baseline", [
        _entry_event("arm1", "ZZZ", strategy="US-S02_52W_HIGH_PULLBACK"),
        _closed_event("arm1", net_usd=999.0),
    ])

    st = _reader(tmp_path).state()
    rows = _sleeves(st)
    assert rows["DAY"]["n_closed"] == 1
    assert rows["SWING"]["n_closed"] == 0                  # arm 의 SWING 청산이 새어 들어오지 않는다
    assert st["by_sleeve"]["coverage"]["n_closed_total"] == 1
    assert st["kpis"]["total_net_usd"] == pytest.approx(100.0)


def test_core_row_without_fills_is_insufficient_sample_not_unsupported(tmp_path):
    """계약 ④(W7 재작성): CORE 장부가 생겼으므로 UNSUPPORTED 가 아니다.

    체결 0 건은 "측정 불가"가 아니라 **표본 없음**이다 — 0 으로 채우지도, UNSUPPORTED 로 되돌리지도
    않고 INSUFFICIENT_SAMPLE + 어느 쪽(레인 미가동 / 첫 리밸런스 전)인지 읽을 사유를 낸다.
    R 축만 구조적 부재로 남는다(스톱 없는 버킷).
    """
    _write_ledger(tmp_path, [_entry_event("t1", "AAA"), _closed_event("t1", net_usd=10.0)])

    core = _sleeves(_reader(tmp_path).state())["CORE"]
    assert core["status"] == "INSUFFICIENT_SAMPLE"
    assert core["unsupported_reason"] is None            # 구 사유(장부 부재)는 소멸했다
    assert core["n_closed"] == 0 and core["observation_months"] == 0
    assert "체결이 아직 0 건" in core["blank_reason"]
    assert "레인 미가동" in core["blank_reason"]
    # R 축은 여전히 존재하지 않는 값(0 금지)
    assert core["avg_net_r"] is None and core["profit_factor"] is None
    assert core["max_drawdown_r"] is None
    assert "1R 분모가 정의되지 않는다" in core["r_blank_reason"]
    # 분모(자본)를 못 읽으면 회전율은 UNKNOWN — 화면이 분모를 발명하지 않는다.
    assert core["turnover"]["status"] == "UNKNOWN"
    assert core["decision_gate"]["meets_min_closed"] is None
    assert "period_return" in core["decision_gate"]["min_closed_blank_reason"]


def test_core_row_aggregates_the_core_ledger(tmp_path):
    """CORE 행이 형제 원장(us_core_fills.jsonl)을 실제로 집계한다 — 편입·청산·비용·마크."""
    from stockbot.shared.contracts.us_core_book import (
        UsCoreFill,
        append_us_core_fill,
        us_leg_cost_usd,
    )

    ledger = tmp_path / "ledger"
    buy = UsCoreFill(
        symbol="AAA", side="BUY", qty=10, price_usd=100.0,
        cost_usd=us_leg_cost_usd("BUY", 100.0, 10),
        asof_utc="2026-07-01T14:31:00+00:00", trade_date="2026-07-01",
        reason="core_screen_entry", mode="counterfactual", screen_asof="2026-06-30",
    )
    sell = UsCoreFill(
        symbol="AAA", side="SELL", qty=10, price_usd=120.0,
        cost_usd=us_leg_cost_usd("SELL", 120.0, 10),
        asof_utc="2026-08-03T14:31:00+00:00", trade_date="2026-08-03",
        reason="core_screen_dropout", mode="counterfactual", screen_asof="2026-07-31",
    )
    hold = UsCoreFill(
        symbol="BBB", side="BUY", qty=5, price_usd=50.0,
        cost_usd=us_leg_cost_usd("BUY", 50.0, 5),
        asof_utc="2026-08-03T14:31:00+00:00", trade_date="2026-08-03",
        reason="core_screen_entry", mode="counterfactual", screen_asof="2026-07-31",
    )
    for fill in (buy, sell, hold):
        append_us_core_fill(fill, ledger_dir=ledger)
    (ledger / "counterfactual" / "us_core_status.json").write_text(json.dumps({
        "schema": "us_core_status.v1", "mode": "counterfactual",
        "asof_utc": "2026-08-03T20:00:00+00:00", "trading_date": "2026-08-03",
        "status": "EXECUTED", "last_rebalance_month": "2026-08",
        "marks": {"BBB": {"price_usd": 60.0, "at_utc": "2026-08-03T20:00:00+00:00"}},
        "params": {"equity_usd": 100000.0, "top_n": 10},
    }), encoding="utf-8")

    core = _sleeves(_reader(tmp_path).state())["CORE"]
    assert core["n_closed"] == 1                       # 청산 leg 1건(AAA 전량 매도)
    assert core["win_rate"] == 1.0
    # 실현 = 1200 - (1000 + 매수비용) - 매도비용  · 화면 값과 원장 재생이 같은 수여야 한다
    expected_realized = round(
        1200.0 - (1000.0 + buy.cost_usd) - sell.cost_usd, 2
    )
    assert core["total_net_usd"] == pytest.approx(expected_realized, abs=0.01)
    assert core["realized_net_usd_total"] == pytest.approx(expected_realized, abs=0.01)
    # 보유(BBB) 는 마크가 있으므로 시가평가 · 취득원가는 비용 포함
    assert core["holdings"]["n"] == 1
    assert core["holdings"]["symbols"] == ["BBB"]
    assert core["holdings"]["market_value_usd"] == pytest.approx(300.0)
    assert core["holdings"]["price_basis"] == "MARK"
    assert core["holdings"]["unmarked_n"] == 0
    pr = core["period_return"]
    assert pr["unrealized_net_usd"] == pytest.approx(300.0 - (250.0 + hold.cost_usd), abs=0.01)
    assert pr["equity_usd"] == 100000.0 and pr["on_equity_pct"] is not None
    # 회전율 = 그 달(영수증 기준 2026-08) 매수/매도 명목 ÷ 자본
    assert core["turnover"]["status"] == "MEASURED"
    assert core["turnover"]["year_month"] == "2026-08"
    assert core["turnover"]["sold_frac"] == pytest.approx(1200.0 / 100000.0, abs=1e-6)
    assert core["turnover"]["bought_frac"] == pytest.approx(250.0 / 100000.0, abs=1e-6)
    # 표본 개월수 1 < 사전 등록 3 → 값은 내되 판정은 INSUFFICIENT
    assert core["observation_months"] == 1
    assert core["status"] == "INSUFFICIENT_SAMPLE"
    assert core["decision_gate"]["verdict"] == "INSUFFICIENT"
    assert core["avg_holding_days"] == 33.0            # 2026-07-01 → 2026-08-03


def test_core_row_never_folds_a_broken_ledger_into_zero(tmp_path):
    """저널 손상은 '표본 0'과 다른 라벨이어야 한다 — 조용한 0 은 성과를 날조한다."""
    part = tmp_path / "ledger" / "counterfactual"
    part.mkdir(parents=True)
    (part / "us_core_fills.jsonl").write_text(
        '{"schema": "us_core_fill.v1"} broken\n{"schema": "us_core_fill.v1"}\n', encoding="utf-8",
    )

    core = _sleeves(_reader(tmp_path).state())["CORE"]
    assert core["status"] == "UNREADABLE"
    assert core["n_closed"] is None and core["total_net_usd"] is None
    assert core["holdings"] is None
    assert core["turnover"]["status"] == "UNREADABLE"
    assert core["decision_gate"]["verdict"] == "UNREADABLE"


def test_a_self_contradicting_core_journal_never_500s_the_dashboard(tmp_path):
    """재생의 fail-loud(쓰기 계약)가 read-only 화면을 죽이면 안 된다 — 그 행만 UNREADABLE.

    저널 줄은 전부 스키마 유효하지만 회계가 자기모순이다(보유 없는 매도). 쓰기 경로는 여기서
    raise 해야 맞고, 화면은 그 예외를 잡아 사유를 보여준 뒤 나머지 카드를 계속 렌더해야 한다.
    """
    from stockbot.shared.contracts.us_core_book import (
        UsCoreFill,
        append_us_core_fill,
        us_leg_cost_usd,
    )

    append_us_core_fill(UsCoreFill(
        symbol="ZZZ", side="SELL", qty=3, price_usd=10.0,
        cost_usd=us_leg_cost_usd("SELL", 10.0, 3),
        asof_utc="2026-08-03T14:31:00+00:00", trade_date="2026-08-03",
        reason="core_screen_dropout", mode="counterfactual", screen_asof="2026-07-31",
    ), ledger_dir=tmp_path / "ledger")

    st = _reader(tmp_path).state()          # 예외가 나가면 이 줄에서 터진다
    core = _sleeves(st)["CORE"]
    assert core["status"] == "UNREADABLE"
    assert "보유가 없는데" in core["blank_reason"]
    assert core["holdings"] is None and core["n_closed"] is None
    assert st["by_sleeve"]["rows"]          # 나머지 행은 계속 렌더된다


def test_core_and_shadow_ledgers_never_cross(tmp_path):
    """CORE 체결은 DAY/SWING 행에, shadow 청산은 CORE 행에 절대 섞이지 않는다(자본·회계 분리)."""
    from stockbot.shared.contracts.us_core_book import (
        UsCoreFill,
        append_us_core_fill,
        us_leg_cost_usd,
    )

    _write_ledger(tmp_path, [
        _entry_event("t1", "AAA", strategy="US-S01_GAP_CONTINUATION"),
        _closed_event("t1", net_usd=100.0),
    ])
    append_us_core_fill(UsCoreFill(
        symbol="ZZZ", side="BUY", qty=1, price_usd=10.0,
        cost_usd=us_leg_cost_usd("BUY", 10.0, 1),
        asof_utc="2026-07-01T14:31:00+00:00", trade_date="2026-07-01",
        reason="core_screen_entry", mode="counterfactual", screen_asof="2026-06-30",
    ), ledger_dir=tmp_path / "ledger")

    st = _reader(tmp_path).state()
    rows = _sleeves(st)
    assert rows["DAY"]["n_closed"] == 1                 # CORE 매수가 단타 행에 들어오지 않는다
    assert rows["CORE"]["n_closed"] == 0                # shadow 청산이 CORE 행에 들어오지 않는다
    assert rows["CORE"]["holdings"]["symbols"] == ["ZZZ"]
    assert st["kpis"]["total_net_usd"] == pytest.approx(100.0)
    # 청산 보존식은 여전히 shadow 원장만 센다(CORE 는 다른 자).
    assert st["by_sleeve"]["coverage"]["n_closed_total"] == 1


def test_sleeve_turnover_and_promotion_are_unknown_not_zero(tmp_path):
    """계약 ⑤: 산출 경로가 없는 회전율과 **축 자체가 없는** 승격은 0 으로 채우지 않는다."""
    _write_ledger(tmp_path, [_entry_event("t1", "AAA"), _closed_event("t1", net_usd=10.0)])

    day = _sleeves(_reader(tmp_path).state())["DAY"]
    turnover = day["turnover"]
    assert turnover["status"] == "UNKNOWN"
    assert turnover["bought_frac"] is None and turnover["sold_frac"] is None
    assert "monthly_turnover_from_closed_trades" in turnover["blank_reason"]
    assert "us_cash_ledger" in turnover["blank_reason"]
    assert day["promoted_n"] is None                      # 0(관측)이 아니라 축 부재
    assert "STR-3" in day["promoted_blank_reason"]   # 승격 축 자체가 삭제됐다
    assert day["realized_net_usd_total"] is None          # book running total 은 슬리브로 분해 불가
    assert "분해되지 않는다" in day["realized_blank_reason"]


def test_no_promotion_producer_exists_in_us_layer():
    """위 행의 '축 부재' 주장을 코드로 잠근다 — us_trade 어디에도 승격 생산자가 없다."""
    from pathlib import Path

    root = Path(__file__).resolve().parents[2] / "stockbot"
    sources = [
        p for p in root.rglob("*.py")
        if (p.name.startswith("us_") or (root / "markets" / "us") in p.parents)
        and (root / "surface") not in p.parents  # 표면 리더는 US 파이프라인이 아니다
    ]
    assert sources, "US 소스를 못 찾았다(스캔 vacuous)"

    def _code_lines(path):
        # 주석은 생산자가 아니다 — US 장부의 관리 위임 어댑터는 "PROMOTE_TO_SWING 은 집행 경로가
        # 없다"고 주석으로 적어 두는데, 그 문장이 승격 생산자로 오인되면 이 잠금이 거짓 경보가 된다.
        return "\n".join(
            line.split("#", 1)[0] for line in path.read_text(encoding="utf-8").splitlines()
        )

    offenders = [
        p.name for p in sources
        if "PROMOTE_TO_SWING" in (text := _code_lines(p)) or "MANAGE_DECISION" in text
    ]
    assert offenders == [], (
        f"미장에 승격/관리판정 생산자가 생겼다 — promoted_n 을 축 부재로 두면 안 된다: {offenders}"
    )
    # STR-3(단타 폐기) 이후 승격 경로는 **생산자 자체가 없다** — US 만의 차단 파라미터가 아니라
    # KR ManageParams 에 노브가 존재하지 않는다(구 ``promote_to_swing_enabled=False`` 위임축 삭제).
    # 이게 promoted_n "축 부재" 주장의 현 코드 근거다(US·KR 공통).
    from stockbot.position.models import ManageParams
    from stockbot.position.position_manager import PositionManager

    assert not hasattr(ManageParams(), "promote_to_swing_enabled")
    assert not hasattr(PositionManager, "_maybe_promote")
    from stockbot.position import dynamic_manage

    assert not hasattr(dynamic_manage, "should_promote_to_swing")


def test_sleeve_decision_contract_is_pre_registered_and_matches_kr(tmp_path):
    """판정 계약은 표본 0건에서도 고정값으로 실리고 국장 A5 와 같은 자를 쓴다."""
    from stockbot.surface.dashboard.shadow_perf_reader import ShadowPerfReader

    st = _reader(tmp_path).state()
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
    # 국장(A5)과 같은 문턱·같은 1·2차 지표 — 두 시장을 다른 자로 판정하지 않는다.
    kr = ShadowPerfReader(tmp_path / "kr")._by_sleeve([], False)["decision_contract"]
    assert kr == contract


def test_sleeve_vocabulary_matches_candidate_schema():
    """슬리브 어휘 락: 행 어휘 = candidate_schema.SLEEVES + UNKNOWN(추가 시 화면 누락 금지)."""
    from stockbot.shared.contracts.candidate_schema import SLEEVES
    from stockbot.surface.dashboard.us_shadow_perf_reader import _SLEEVE_ROW_ORDER

    assert set(_SLEEVE_ROW_ORDER) == set(SLEEVES) | {"UNKNOWN"}


def test_reader_imports_only_the_pure_us_strategy_registry():
    """경계 락: 이 reader 가 import 하는 us_trade 모듈은 순수 선언 레지스트리 하나뿐이다.

    슬리브 선언 SSOT 를 읽기 위한 예외이지 실행 계층(infra/execute/manage/observe) 개방이 아니다.
    """
    import ast
    from pathlib import Path

    src = Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard" / "us_shadow_perf_reader.py"
    tree = ast.parse(src.read_text(encoding="utf-8"), filename=str(src))
    imported: list[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            imported += [a.name for a in node.names]
        elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
            imported.append(node.module)
    us_imports = sorted({
        m for m in imported
        if (m.rsplit(".", 1)[-1].startswith("us_") or ".markets.us" in m)
        and not m.startswith("stockbot.shared.")
    })
    assert us_imports == ["stockbot.strategies.us_catalog"], us_imports


# ─────────────────────────────────────────────────────────────────────────────
# U-C: 시드(strategy_id) 축 — 슬리브축과 분리된 net-R 절단면
# ─────────────────────────────────────────────────────────────────────────────


def _seeds(state) -> dict:
    return {row["strategy_id"]: row for row in state["by_strategy"]["rows"]}


def test_seed_axis_lists_every_registered_seed_even_with_zero_samples(tmp_path):
    """신설 시드가 표본 0 이라고 화면에서 사라지면 "아직 없음"과 "그런 시드 없음"이 구분되지 않는다."""
    from stockbot.strategies.us_catalog import US_STRATEGY_SEEDS

    st = _reader(tmp_path).state()
    block = st["by_strategy"]
    assert [r["strategy_id"] for r in block["rows"]] == (
        [seed.strategy_id for seed in US_STRATEGY_SEEDS] + ["UNKNOWN"]
    )
    assert "US-S05_EVENT_CONTINUATION" in _seeds(st)
    assert block["coverage"]["n_closed_total"] == 0
    for row in block["rows"]:
        assert row["status"] == "INSUFFICIENT_SAMPLE"
        assert row["n_closed"] == 0
        assert row["decision_gate"]["verdict"] == "INSUFFICIENT"


def test_seed_axis_separates_two_seeds_inside_the_same_sleeve(tmp_path):
    """슬리브축으로는 못 하는 일 — SWING 한 칸 안의 S02 와 S05 를 갈라 본다."""
    events = [
        _entry_event("t1", "AAA", strategy="US-S02_52W_HIGH_PULLBACK"),
        _closed_event("t1", net_usd=200.0, exit_price=12.0),                # +1.0R
        _entry_event("t2", "BBB", strategy="US-S05_EVENT_CONTINUATION"),
        _closed_event("t2", net_usd=-200.0, exit_price=8.0,
                      reason="PROTECTIVE_STOP_HIT"),                        # -1.0R
    ]
    _write_ledger(tmp_path, events)

    st = _reader(tmp_path).state()
    seeds, sleeves = _seeds(st), _sleeves(st)
    # 슬리브축은 둘을 한 칸에 넣어 상쇄시킨다(= 시드 판정 불가).
    assert sleeves["SWING"]["n_closed"] == 2
    assert sleeves["SWING"]["avg_net_r"] == pytest.approx(0.0)
    # 시드축은 갈라 낸다.
    assert seeds["US-S02_52W_HIGH_PULLBACK"]["avg_net_r"] == pytest.approx(1.0)
    assert seeds["US-S05_EVENT_CONTINUATION"]["avg_net_r"] == pytest.approx(-1.0)
    assert seeds["US-S02_52W_HIGH_PULLBACK"]["sleeve"] == "SWING"
    assert seeds["US-S05_EVENT_CONTINUATION"]["sleeve"] == "SWING"
    # 보존식: 시드 행 n 합 = 집계 대상 청산 수(두 축은 같은 집합의 다른 절단면).
    cov = st["by_strategy"]["coverage"]
    assert cov["n_attributed_total"] == cov["n_closed_total"] == st["kpis"]["n_closed"] == 2


def test_seed_axis_marks_small_samples_insufficient_not_measured(tmp_path):
    """이 축은 시드 생사를 판정하는 자리라 n=1 짜리 평균이 MEASURED 로 읽히면 안 된다."""
    events = [
        _entry_event("t1", "AAA", strategy="US-S05_EVENT_CONTINUATION"),
        _closed_event("t1", net_usd=500.0, exit_price=15.0),
    ]
    _write_ledger(tmp_path, events)

    row = _seeds(_reader(tmp_path).state())["US-S05_EVENT_CONTINUATION"]
    assert row["n_closed"] == 1
    assert row["status"] == "INSUFFICIENT_SAMPLE"
    assert row["decision_gate"] == {
        "min_closed": 30,
        "min_observation_months": 3,
        "meets_min_closed": False,
        "meets_min_observation_months": False,
        "verdict": "INSUFFICIENT",
    }
    # 그래도 숫자 자체는 낸다(감추지 않는다) — 라벨이 해석을 막을 뿐이다.
    assert row["avg_net_r"] == pytest.approx(2.5)


def test_seed_axis_never_guesses_an_unregistered_strategy_id(tmp_path):
    """구 KR 형식 id("S01")를 US-S01 로 붙이지 않는다 — UNKNOWN 행 + 사유코드."""
    events = [
        _entry_event("t1", "AAA", strategy="S01"),
        _closed_event("t1", net_usd=50.0),
    ]
    _write_ledger(tmp_path, events)

    seeds = _seeds(_reader(tmp_path).state())
    assert seeds["UNKNOWN"]["n_closed"] == 1
    assert seeds["UNKNOWN"]["registered"] is False
    assert seeds["UNKNOWN"]["sleeve"] is None
    assert seeds["UNKNOWN"]["unknown_reasons"] == {"UNREGISTERED_STRATEGY_ID": 1}
    assert seeds["US-S01_GAP_CONTINUATION"]["n_closed"] == 0


def test_seed_axis_declares_the_missing_geometry_revision_gate(tmp_path):
    """정직 계약: 좌표 규칙 변경을 감지할 지문이 원장에 없다는 사실을 0 으로 감추지 않는다."""
    block = _reader(tmp_path).state()["by_strategy"]
    check = block["coverage"]["geometry_revision_check"]
    assert check["basis"] == "NONE" and check["stamped_n"] == 0
    assert "strategy_revision" in check["note"]
    assert block["decision_contract"]["min_closed_per_strategy"] == 30
    assert block["decision_contract"]["primary_metric"] == "avg_net_r"
    assert block["attribution_basis"] == "ENTRY_FROZEN_STRATEGY_ID"


def test_seed_and_sleeve_axes_are_not_summed(tmp_path):
    """두 축은 같은 청산을 다르게 자른 것 — 키가 분리돼 있고 n 합이 각각 보존된다."""
    events = [
        _entry_event("t1", "AAA", strategy="US-S01_GAP_CONTINUATION"),
        _closed_event("t1", net_usd=100.0),
        _entry_event("t2", "BBB", strategy="US-S05_EVENT_CONTINUATION"),
        _closed_event("t2", net_usd=-100.0, exit_price=9.0, reason="PROTECTIVE_STOP_HIT"),
    ]
    _write_ledger(tmp_path, events)

    st = _reader(tmp_path).state()
    assert st["by_sleeve"] is not st["by_strategy"]
    sleeve_n = sum(r["n_closed"] for r in st["by_sleeve"]["rows"] if r["status"] != "UNSUPPORTED")
    seed_n = sum(r["n_closed"] for r in st["by_strategy"]["rows"])
    assert sleeve_n == seed_n == 2
    assert "cross_axis_note" in st["by_strategy"]["decision_contract"]



# ----------------------------------------------------- 상태 원장 사고(LOST_TO_CRASH)
def _incident_receipt(state_dir, *, lost: str) -> None:
    from stockbot.shared.utils.atomic_json import write_json

    write_json(state_dir / "us_shadow_book.incident-20260906.json", {
        "schema_version": "state_incident.v1",
        "incident": "POWER_LOSS_NUL_FILL",
        "detected_at_utc": "2026-09-06T14:49:46+00:00",
        "restored_as_empty": ["data/us/state/us_shadow_book.json"],
        "lost_state": {"comparison_arms": lost},
    })


def test_lost_to_crash_trades_are_named_not_silently_zero(tmp_path):
    """정전 유실은 "보유 0"이 아니라 **유실**이다 — 영수증을 읽어 이름 붙여 보인다."""
    from stockbot.shared.utils.atomic_json import write_json
    from stockbot.surface.dashboard.us_shadow_perf_reader import LOST_TO_CRASH

    write_json(tmp_path / "state" / "us_shadow_book.json", _book([]))
    arm = tmp_path / "state" / "comparison_arms" / "deterministic_baseline"
    write_json(arm / "us_shadow_book.json", _book([]))     # 정전 복구 = 빈 v2 북
    _incident_receipt(
        tmp_path / "state",
        lost="RPRX remaining leg was OPEN (trade_id deterministic_baseline=275da7396e70).",
    )

    st = _reader(tmp_path).state()

    receipts = st["state_incidents"]["receipts"]
    assert len(receipts) == 1 and receipts[0]["incident"] == "POWER_LOSS_NUL_FILL"
    assert receipts[0]["lost_trade_ids"] == ["275da7396e70"]
    assert receipts[0]["unparsed"] is None
    lost = st["state_incidents"]["lost_to_crash"]["275da7396e70"]
    assert lost["status"] == LOST_TO_CRASH and lost["label"] == "deterministic_baseline"
    # 그 arm 의 빈 보유에 사유가 붙는다(빈 값 + 사유 = §3-O② 규율).
    arm_state = st["comparison"]["DETERMINISTIC_BASELINE"]
    assert arm_state["open_positions"] == []
    assert [row["trade_id"] for row in arm_state["lost_to_crash"]] == ["275da7396e70"]


def test_lost_to_crash_trade_is_excluded_from_the_closed_sample(tmp_path):
    """유실 거래의 부분 청산만 남으면 그 거래는 "부분 익절만 한 승자"로 집계된다 — 표본에서 뺀다."""
    from stockbot.shared.utils.atomic_json import write_json

    events = [
        _entry_event("t1", "AAA"),
        _closed_event("t1", net_usd=50.0),
        _entry_event("f90004b154f8", "RPRX"),
        _closed_event("f90004b154f8", net_usd=43.25),
    ]
    _write_ledger(tmp_path, events)
    write_json(tmp_path / "state" / "us_shadow_book.json", _book([]))

    before = _reader(tmp_path).state()
    assert before["kpis"]["n_closed"] == 2

    _incident_receipt(tmp_path / "state", lost="lost leg (trade_id arm_a=f90004b154f8).")
    after = _reader(tmp_path).state()
    assert after["kpis"]["n_closed"] == 1
    assert [row["symbol"] for row in after["closed_feed"]] == ["AAA"]


def test_unparsable_lost_state_keeps_the_original_text_instead_of_reporting_zero(tmp_path):
    _incident_receipt(tmp_path / "state", lost="장부 두 개가 사라졌습니다(식별자 미기재).")
    st = _reader(tmp_path).state()
    receipt = st["state_incidents"]["receipts"][0]
    assert receipt["lost_trade_ids"] == [] and receipt["unparsed"] is not None
    assert receipt["lost_state"]["comparison_arms"].startswith("장부 두 개가")
    assert st["state_incidents"]["lost_to_crash"] == {}


def test_no_incident_receipt_is_an_empty_block_not_an_error(tmp_path):
    st = _reader(tmp_path).state()
    assert st["state_incidents"] == {"receipts": [], "lost_to_crash": {}, "error": None}


def test_fill_gate_denies_are_counted_not_dropped_as_malformed(tmp_path):
    """새 갈래(체결 게이트)를 구 reader 는 손상 행으로 셌다 — stage 별 분포까지 싣는다."""
    from stockbot.learning.us_entry_deny import (
        DENY_STAGE_FILL_GATE,
        UsEntryDenyLedger,
        UsEntryDenyRecord,
    )

    ledger = UsEntryDenyLedger(tmp_path / "ledger" / "counterfactual")
    base = {
        "at_utc": _TS, "trading_date": "2026-07-13", "symbol": "NVDA",
        "playbook": "52W_HIGH_PULLBACK", "plan_id": "p1",
        "strategy_id": "US-S02_52W_HIGH_PULLBACK", "leg_index": 1, "limit_price": 99.0,
        "observed_price": 98.9, "comparison_arm": "LLM_SELECTED",
    }
    assert ledger.record(UsEntryDenyRecord(
        **base, reason="kill_switch_active", gate_holds=("kill_switch_active",),
    )) is True
    assert ledger.record(UsEntryDenyRecord(
        **base, reason="fill_rejected_stop_atr_floor", gate_holds=(),
        stage=DENY_STAGE_FILL_GATE, metric=0.1, cap=0.5,
    )) is True

    deny = _reader(tmp_path).state()["entry_denies"]
    assert deny["total"] == 2 and deny["malformed"] == 0
    assert deny["by_stage"] == {"FILL_GATE": 1, "TOUCH_FILL": 1}
    assert deny["by_reason"] == {
        "fill_rejected_stop_atr_floor": 1, "kill_switch_active": 1,
    }
