"""VIX 기간구조 축 — 실응답 fixture 파싱 · PIT · 결손 사유 · 예의 상한 · 사실시트 소비.

fixture 는 2026-09-05 실호출(``query1.finance.yahoo.com/v8/finance/chart/<symbol>``, 심볼당 1콜,
전부 HTTP 200)의 meta 값 그대로다 — 이 테스트는 네트워크를 쓰지 않는다.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime

import pytest

from stockbot.analysis.desk_trader_advisor import build_trader_fact_sheet
from stockbot.markets.us.sources.vix_term_structure import (
    MAX_FETCHES_PER_DAY,
    STATE_BACKWARDATION,
    STATE_CONTANGO,
    STATE_UNKNOWN,
    VIX_TERM_SYMBOLS,
    VixTermStructureProvider,
    day_record,
    derive_term_structure,
    fold_history,
    load_term_structure,
    project_for_facts,
)

_NOW = datetime(2026, 9, 5, 2, 0, tzinfo=UTC)

# 실측 meta(2026-09-05): regularMarketPrice / chartPreviousClose / regularMarketTime.
_PROBE: dict[str, tuple[float, float]] = {
    "^VIX1D": (12.03, 10.84),
    "^VIX9D": (11.97, 11.68),
    "^VIX": (14.53, 14.32),
    "^VIX3M": (17.61, 17.42),
    "^VIX6M": (19.89, 19.78),
    "^VVIX": (84.42, 83.80),
    "^SKEW": (151.58, 150.63),
}


def _rows(*, skip: tuple[str, ...] = ()) -> list[dict]:
    """``_fetch_yahoo_quotes_once`` 출력 형식의 실응답 투영(가격 없는 심볼은 애초에 행이 없다)."""
    rows = []
    for symbol, label in VIX_TERM_SYMBOLS:
        if symbol in skip:
            continue
        current, prev = _PROBE[symbol]
        rows.append({
            "symbol": symbol, "label": label, "current": current, "prev_close": prev,
            "change_pct": round((current - prev) / prev * 100.0, 2),
            "market_time_utc": "2026-09-04T20:15:01+00:00",
        })
    return rows


def test_probe_fixture_yields_the_documented_ratios_and_contango_state() -> None:
    payload = derive_term_structure(_rows(), fetched_at_utc="2026-09-05T02:00:00Z")

    assert payload["available_count"] == 7 and payload["status"] == "OBSERVED"
    # 14.53 / 17.61 = 0.8251 < 1.0 → 콘탱고(정의상 경계이지 튜닝 임계가 아니다).
    assert payload["ratios"]["vix_vix3m"]["value"] == pytest.approx(0.8251, abs=1e-4)
    assert payload["ratios"]["vix9d_vix"]["value"] == pytest.approx(0.8238, abs=1e-4)
    assert payload["ratios"]["vvix_vix"]["value"] == pytest.approx(5.8100, abs=1e-4)
    assert payload["term_state"] == STATE_CONTANGO
    assert payload["term_state_reason"] is None
    # PIT: 값의 시각은 거래소 시각이고 우리 조회 시각과 별도로 실린다.
    assert payload["as_of"] == "2026-09-04T20:15:01+00:00"
    assert payload["fetched_at_utc"] == "2026-09-05T02:00:00Z"
    # 시장 전체 축 = DAY_LEVEL·가중 0(per-candidate vote 로 승격 금지 계약의 자기서술).
    assert payload["analysis_unit"] == "DAY_LEVEL" and payload["decision_weight"] == 0.0


def test_backwardation_is_read_from_the_ratio_not_from_a_tuned_threshold() -> None:
    rows = [
        {"symbol": "^VIX", "current": 28.0, "market_time_utc": "2026-09-04T20:15:01+00:00"},
        {"symbol": "^VIX3M", "current": 24.0, "market_time_utc": "2026-09-04T20:15:01+00:00"},
    ]
    payload = derive_term_structure(rows, fetched_at_utc="2026-09-05T02:00:00Z")

    assert payload["ratios"]["vix_vix3m"]["value"] == pytest.approx(1.1667, abs=1e-4)
    assert payload["term_state"] == STATE_BACKWARDATION


def test_missing_leg_is_a_stated_reason_not_a_zero() -> None:
    payload = derive_term_structure(_rows(skip=("^VIX3M",)), fetched_at_utc="2026-09-05T02:00:00Z")

    leg = next(row for row in payload["levels"] if row["key"] == "vix3m")
    assert leg["value"] is None and leg["status"] == "NO_QUOTE"
    assert "^VIX3M" in leg["blank_reason"]
    assert payload["ratios"]["vix_vix3m"]["value"] is None
    assert payload["ratios"]["vix_vix3m"]["blank_reason"] == "VIX 또는 VIX3M 결손."
    # 판정 불가를 콘탱고(정상)로 강등하지 않는다.
    assert payload["term_state"] == STATE_UNKNOWN and payload["term_state_reason"]
    assert payload["available_count"] == 6


def test_empty_response_is_empty_with_a_reason() -> None:
    payload = derive_term_structure([], fetched_at_utc="2026-09-05T02:00:00Z")

    assert payload["status"] == "EMPTY" and payload["available_count"] == 0
    assert payload["term_state"] == STATE_UNKNOWN
    assert payload["blank_reason"]
    assert payload["observed_at_utc"] is None
    assert payload["as_of"] == "2026-09-05T02:00:00Z"


def test_day_record_keeps_the_trading_day_verdict_separate_from_the_date() -> None:
    payload = derive_term_structure(_rows(), fetched_at_utc="2026-09-05T02:00:00Z")

    # 2026-09-05 02:00Z = ET 로 9/4(목) → 거래일.
    record = day_record(payload, now=_NOW)
    assert record["trading_date"] == "2026-09-04" and record["is_trading_day"] is True
    assert record["vix"] == 14.53 and record["vix_vix3m"] == pytest.approx(0.8251, abs=1e-4)
    assert record["term_state"] == STATE_CONTANGO

    # 미국 독립기념일 관측은 버리지도, 거래일로 위장하지도 않는다.
    holiday = day_record(payload, now=datetime(2026, 7, 3, 16, 0, tzinfo=UTC))
    assert holiday["trading_date"] == "2026-07-03" and holiday["is_trading_day"] is False


def test_history_folds_to_one_row_per_trading_day() -> None:
    first = {"trading_date": "2026-09-04", "vix": 14.0}
    second = {"trading_date": "2026-09-04", "vix": 14.53}
    third = {"trading_date": "2026-09-03", "vix": 13.0}

    folded = fold_history(fold_history([first], third), second)

    assert [row["trading_date"] for row in folded] == ["2026-09-03", "2026-09-04"]
    assert folded[-1]["vix"] == 14.53


def test_collect_writes_durable_observation_and_respects_the_daily_cap(tmp_path) -> None:
    calls: list[tuple] = []

    def fetch(symbols):
        calls.append(symbols)
        return _rows()

    provider = VixTermStructureProvider(yahoo_fetch=fetch, observe_dir=tmp_path)
    payload = provider.collect(now=_NOW)
    assert payload["available_count"] == 7
    assert json.loads(provider.path.read_text(encoding="utf-8"))["term_state"] == STATE_CONTANGO
    assert load_term_structure(tmp_path)["history"][-1]["trading_date"] == "2026-09-04"

    # 최소 간격 이전의 재호출은 fetch 하지 않고 사유만 남긴다.
    again = provider.collect(now=_NOW.replace(minute=5))
    assert len(calls) == 1 and "간격" in again["skip_reason"]

    # 하루 상한 소진 후에는 관측을 지우지 않고 사유만 갱신한다(빈 화면 금지).
    for hour in range(3, 3 + MAX_FETCHES_PER_DAY + 2):
        provider.collect(now=_NOW.replace(hour=hour))
    saved = load_term_structure(tmp_path)
    assert len(calls) == MAX_FETCHES_PER_DAY
    assert "상한" in saved["skip_reason"] and saved["available_count"] == 7
    assert saved["fetch_budget"]["count"] == MAX_FETCHES_PER_DAY


def test_fetch_failure_preserves_the_last_observation_with_its_own_timestamp(tmp_path) -> None:
    state = {"fail": False}

    def fetch(symbols):
        if state["fail"]:
            raise RuntimeError("boom")
        return _rows()

    provider = VixTermStructureProvider(yahoo_fetch=fetch, observe_dir=tmp_path)
    provider.collect(now=_NOW)
    state["fail"] = True
    payload = provider.collect(now=_NOW.replace(hour=6))

    assert payload["available_count"] == 7          # 마지막 관측 보존
    assert payload["as_of"] == "2026-09-04T20:15:01+00:00"   # 시각을 현재로 갱신하지 않는다
    assert "RuntimeError" in payload["error"]


def test_first_collection_failure_is_unavailable_with_a_reason(tmp_path) -> None:
    def fetch(symbols):
        raise TimeoutError("no route")

    payload = VixTermStructureProvider(yahoo_fetch=fetch, observe_dir=tmp_path).collect(now=_NOW)

    assert payload["status"] == "UNAVAILABLE" and payload["available_count"] == 0
    assert payload["history"] == [] and payload["blank_reason"]
    assert "TimeoutError" in payload["error"]


def test_facts_projection_marks_a_stale_observation_instead_of_showing_it_as_current() -> None:
    payload = derive_term_structure(_rows(), fetched_at_utc="2026-09-05T02:00:00Z")

    fresh = project_for_facts(payload, now=_NOW)
    assert fresh["status"] == "OBSERVED" and fresh["vix"] == 14.53
    assert fresh["decision_weight"] == 0.0 and fresh["blank_reason"] is None

    stale = project_for_facts(payload, now=_NOW.replace(day=8))
    assert stale["status"] == "STALE" and "시간 전" in stale["blank_reason"]

    absent = project_for_facts(None)
    assert absent["status"] == "UNAVAILABLE" and absent["blank_reason"]


def _snapshot(observe_dir=None) -> dict:
    snapshot = {
        "schema_version": "surface_snapshot.v1",
        "generated_at_utc": "2026-09-05T02:00:00+00:00",
        "system": {"status": "LIVE"},
        "candidates": {"status": "VALID", "items": []},
        "scenarios": {"watching": [], "entered": []},
        "trading_scenario_views": {"status": "VALID", "items": []},
    }
    if observe_dir is not None:
        snapshot["producer_roots"] = {"observe_dir_resolved": str(observe_dir)}
    return snapshot


def test_fact_sheet_carries_the_axis_from_the_durable_file(tmp_path) -> None:
    VixTermStructureProvider(yahoo_fetch=lambda symbols: _rows(), observe_dir=tmp_path).collect(
        now=_NOW
    )

    axis = build_trader_fact_sheet(_snapshot(tmp_path)).facts["market"]["vix_term_structure"]

    assert axis["term_state"] == STATE_CONTANGO and axis["vix"] == 14.53
    assert axis["analysis_unit"] == "DAY_LEVEL" and axis["decision_weight"] == 0.0
    assert "가중 0" in axis["note"]


def test_fact_sheet_states_the_reason_when_the_axis_cannot_be_read(tmp_path) -> None:
    # ① 루트 각인이 없으면 기본 경로로 물러서지 않고 그 사실을 낸다(SC-0 오염 재발 방지).
    without_root = build_trader_fact_sheet(_snapshot()).facts["market"]["vix_term_structure"]
    assert without_root["status"] == "UNAVAILABLE"
    assert "producer_roots" in without_root["blank_reason"]

    # ② 루트는 있으나 수집이 아직 안 돌았으면 "파일 없음"을 사유로 낸다(조용한 빈칸 금지).
    not_collected = build_trader_fact_sheet(_snapshot(tmp_path)).facts["market"]
    assert not_collected["vix_term_structure"]["status"] == "UNAVAILABLE"
    assert "수집 슬롯" in not_collected["vix_term_structure"]["blank_reason"]

    # ③ 손상된 파일은 빈 값이 아니라 판독 실패로 보고한다.
    (tmp_path / "vix_term_structure.json").write_text("{not json", encoding="utf-8")
    broken = build_trader_fact_sheet(_snapshot(tmp_path)).facts["market"]["vix_term_structure"]
    assert broken["status"] == "BROKEN" and "판독 실패" in broken["blank_reason"]


def test_axis_keeps_its_verdict_and_reason_at_the_tightest_prompt_rung(tmp_path) -> None:
    """예산 사다리 최대 조임(섹션당 3필드)에서도 판정·근거·사유가 남는다 — 키 순서 계약 락."""
    from stockbot.analysis.desk_trader_advisor import _MAX_FIXED_LEVEL, _FixedContextCache

    VixTermStructureProvider(yahoo_fetch=lambda symbols: _rows(), observe_dir=tmp_path).collect(
        now=_NOW
    )
    facts = _FixedContextCache(_snapshot(tmp_path)).facts(_MAX_FIXED_LEVEL)

    axis = facts["market"]["vix_term_structure"]
    assert list(axis) == ["term_state", "vix_vix3m", "blank_reason"]
    assert axis["term_state"] == STATE_CONTANGO
