"""W3-T2/T3/T6 봉 무결성 커널 계약 테스트.

관측 축이므로 "값을 바꾸지 않는다"와 "모르는 것을 온전하다고 말하지 않는다" 두 불변식이 핵심이다.
"""
from __future__ import annotations

from datetime import UTC, date, datetime, timedelta
from zoneinfo import ZoneInfo

import pytest

from stockbot.market_data.bar_integrity import (
    cross_tf_basis_deviation,
    daily_series_integrity,
    expected_kr_minute_starts,
    expected_sessions_between,
    expected_us_minute_starts,
    interior_session_coverage,
    intraday_series_integrity,
    reconcile_suspect_ca,
    session_last_close,
    us_minute_session_tag,
)
from stockbot.shared.contracts.bar_integrity import (
    CA_DISCLOSURE_CATEGORIES,
    CODE_BAR_AFTER_PIT_CUTOFF,
    CODE_CROSS_TF_CONSTANT_BASIS_DEVIATION,
    CODE_EXPECTED_BARS_UNKNOWN,
    CODE_INCOMPLETE_OPENING_RANGE,
    CODE_INSUFFICIENT_COMPLETED_BARS,
    CODE_INTERIOR_BAR_MISSING,
    CODE_MISSING_OPENING_BAR,
    CODE_PRICE_BASIS_BOUNDARY_CROSSED,
    CODE_SERIES_BEHIND_LATEST_SESSION,
    CODE_SESSION_BARS_MISSING,
    CODE_SESSION_MIX_UNTAGGED,
    PRICE_BASIS_ADJUSTED,
    PRICE_BASIS_RAW,
    PRICE_BASIS_UNKNOWN,
    SUSPECT_CA_PRECISION_FLOOR,
    BarIntegrity,
    BarIntegrityError,
    BarIntegrityVerdict,
    price_basis_of,
    worst_verdict,
)

_KST = ZoneInfo("Asia/Seoul")
_ET = ZoneInfo("America/New_York")


# ── 값객체 정직성 불변식 ──────────────────────────────────────────────────────────────────────
def test_complete_verdict_cannot_carry_codes_and_non_complete_must() -> None:
    with pytest.raises(BarIntegrityError):
        BarIntegrity(verdict=BarIntegrityVerdict.COMPLETE, codes=("SOMETHING",))
    with pytest.raises(BarIntegrityError):
        BarIntegrity(verdict=BarIntegrityVerdict.GAPPED)
    # UNKNOWN 도 예외가 아니다 — 왜 몰랐는지가 반드시 남는다.
    with pytest.raises(BarIntegrityError):
        BarIntegrity(verdict=BarIntegrityVerdict.UNKNOWN)


def test_unknown_is_never_folded_down_to_complete() -> None:
    assert worst_verdict(
        BarIntegrityVerdict.COMPLETE, BarIntegrityVerdict.UNKNOWN
    ) is BarIntegrityVerdict.UNKNOWN
    assert worst_verdict(
        BarIntegrityVerdict.GAPPED, BarIntegrityVerdict.LOOKAHEAD
    ) is BarIntegrityVerdict.LOOKAHEAD
    # 인자가 없으면 UNKNOWN — "판정 없음"을 COMPLETE 로 지어내지 않는다.
    assert worst_verdict() is BarIntegrityVerdict.UNKNOWN


def test_round_trip_preserves_every_field() -> None:
    value = BarIntegrity(
        verdict=BarIntegrityVerdict.GAPPED,
        codes=(CODE_SESSION_BARS_MISSING,),
        expected_bars=10, observed_bars=8, gap_count=2, coverage=0.8, max_gap_bars=2,
        age_seconds=12.5, session_mix={"REGULAR": 8}, price_basis=PRICE_BASIS_ADJUSTED,
        cross_tf_dev_pct=-9.07,
    )
    assert BarIntegrity.from_dict(value.to_dict()) == value


def test_price_basis_of_never_guesses_adjusted() -> None:
    assert price_basis_of(True) == PRICE_BASIS_ADJUSTED
    assert price_basis_of(False) == PRICE_BASIS_RAW
    assert price_basis_of(None) == PRICE_BASIS_UNKNOWN
    assert price_basis_of("adjusted") == PRICE_BASIS_UNKNOWN


# ── 축 1: 일봉 세션 결번 ──────────────────────────────────────────────────────────────────────
def test_interior_coverage_ignores_pre_listing_and_missing_tail() -> None:
    expected = ["20260601", "20260602", "20260603", "20260604", "20260605"]
    # 상장이 2일차라 1일차는 결번이 아니고, 5일차 미수집도 결번이 아니다. 내부 3일만 결번 1.
    exp, obs, gaps, coverage, worst, missing = interior_session_coverage(
        ["20260602", "20260604"], expected
    )
    assert (exp, obs, gaps, worst) == (3, 2, 1, 1)
    assert missing == ("20260603",)
    assert coverage == pytest.approx(2 / 3)


def test_daily_series_without_a_calendar_is_unknown_not_complete() -> None:
    integrity = daily_series_integrity(["20260602"], expected_sessions=None)
    assert integrity.verdict is BarIntegrityVerdict.UNKNOWN
    assert integrity.codes == (CODE_EXPECTED_BARS_UNKNOWN,)
    assert integrity.expected_bars is None and integrity.gap_count is None


def test_daily_series_flags_gap_stale_and_lookahead_separately() -> None:
    sessions = ["20260601", "20260602", "20260603", "20260604"]
    gapped = daily_series_integrity(
        ["20260601", "20260603"], expected_sessions=sessions
    )
    assert gapped.verdict is BarIntegrityVerdict.GAPPED
    assert gapped.gap_count == 1 and gapped.codes == (CODE_SESSION_BARS_MISSING,)

    stale = daily_series_integrity(
        ["20260601", "20260602"], expected_sessions=sessions,
        latest_completed_session="20260604",
    )
    assert stale.verdict is BarIntegrityVerdict.STALE
    assert CODE_SERIES_BEHIND_LATEST_SESSION in stale.codes

    ahead = daily_series_integrity(
        sessions, expected_sessions=sessions, pit_cutoff_session="20260603"
    )
    assert ahead.verdict is BarIntegrityVerdict.LOOKAHEAD
    assert CODE_BAR_AFTER_PIT_CUTOFF in ahead.codes


def test_mixed_price_basis_window_is_misaligned() -> None:
    sessions = ["20260601", "20260602"]
    integrity = daily_series_integrity(
        sessions, expected_sessions=sessions,
        price_basis=PRICE_BASIS_UNKNOWN, price_basis_boundary=True,
    )
    assert integrity.verdict is BarIntegrityVerdict.MISALIGNED
    assert CODE_PRICE_BASIS_BOUNDARY_CROSSED in integrity.codes


def test_expected_sessions_between_returns_none_when_the_calendar_is_unsure() -> None:
    def unsure(_yyyymmdd: str) -> bool | None:
        return None

    assert expected_sessions_between("20260601", "20260605", unsure) is None
    assert expected_sessions_between(
        "20260601", "20260605", lambda d: d not in {"20260603"}
    ) == ["20260601", "20260602", "20260604", "20260605"]


# ── 축 2: 장중 격자 ───────────────────────────────────────────────────────────────────────────
def test_kr_expected_grid_excludes_the_single_price_auction_window() -> None:
    # 09:00~15:19 + 종가단일가 1봉 = 381(실측 005930 전 세션 n=381 과 같은 수).
    starts = expected_kr_minute_starts(1)
    assert len(starts) == 381
    assert starts[0].hour == 9 and starts[0].minute == 0
    assert starts[-1].hour == 15 and starts[-1].minute == 30
    assert not any(s.hour == 15 and 20 <= s.minute < 30 for s in starts)
    assert len(expected_kr_minute_starts(5)) == 77
    assert len(expected_kr_minute_starts(15)) == 27


def test_us_expected_grid_is_regular_only_and_honours_early_close() -> None:
    assert len(expected_us_minute_starts(1)) == 390
    assert len(expected_us_minute_starts(1, early_close=True)) == 210
    assert expected_us_minute_starts(1)[0].hour == 9


def test_kr_full_session_is_complete_and_a_hole_is_counted() -> None:
    labels = [
        f"2026-06-01 {start.hour:02d}:{start.minute:02d}"
        for start in expected_kr_minute_starts(1)
    ]
    complete = intraday_series_integrity(labels, market="KR", minutes=1)
    assert complete.verdict is BarIntegrityVerdict.COMPLETE
    assert (complete.expected_bars, complete.observed_bars, complete.gap_count) == (381, 381, 0)

    holed = intraday_series_integrity(
        labels[:100] + labels[103:], market="KR", minutes=1
    )
    assert holed.verdict is BarIntegrityVerdict.GAPPED
    assert holed.gap_count == 3 and holed.max_gap_bars == 3
    assert holed.codes == (CODE_INTERIOR_BAR_MISSING,)


def test_utc_cutoff_without_a_timezone_is_refused_instead_of_shifting_nine_hours() -> None:
    labels = ["2026-06-01 09:00", "2026-06-01 09:01"]
    # 컷오프 = 마지막 봉이 막 닫힌 시각. 아직 시작도 안 한 뒤 구간은 기대에서 빠진다.
    cutoff = datetime(2026, 6, 1, 9, 2, tzinfo=_KST)
    with pytest.raises(BarIntegrityError):
        intraday_series_integrity(labels, market="KR", minutes=1, cutoff=cutoff)
    ok = intraday_series_integrity(
        labels, market="KR", minutes=1, cutoff=cutoff, timezone=_KST
    )
    assert ok.verdict is BarIntegrityVerdict.COMPLETE


def test_a_bar_after_the_pit_cutoff_is_lookahead() -> None:
    labels = ["2026-06-01 09:00", "2026-06-01 09:01", "2026-06-01 09:02"]
    integrity = intraday_series_integrity(
        labels, market="KR", minutes=1,
        cutoff=datetime(2026, 6, 1, 9, 2, tzinfo=_KST), timezone=_KST,
    )
    assert integrity.verdict is BarIntegrityVerdict.LOOKAHEAD
    assert CODE_BAR_AFTER_PIT_CUTOFF in integrity.codes


def test_us_extended_hours_bars_are_tagged_not_counted_as_gaps() -> None:
    session = date(2026, 6, 1)
    regular = [
        f"{session} {start.hour:02d}:{start.minute:02d}"
        for start in expected_us_minute_starts(1)
    ]
    extended = [f"{session} 04:0{n}" for n in range(5)] + [f"{session} 18:0{n}" for n in range(3)]
    integrity = intraday_series_integrity(regular + extended, market="US", minutes=1)
    assert integrity.verdict is BarIntegrityVerdict.COMPLETE
    assert integrity.gap_count == 0
    assert integrity.session_mix_map == {"REGULAR": 390, "PRE": 5, "AFTER": 3}

    strict = intraday_series_integrity(
        regular + extended, market="US", minutes=1, require_regular_only=True
    )
    assert strict.verdict is BarIntegrityVerdict.MISALIGNED
    assert CODE_SESSION_MIX_UNTAGGED in strict.codes


def test_us_minute_session_tag_uses_the_shared_session_module() -> None:
    assert us_minute_session_tag(datetime(2026, 6, 1, 4, 0, tzinfo=_ET)) == "PRE"
    assert us_minute_session_tag(datetime(2026, 6, 1, 9, 30, tzinfo=_ET)) == "REGULAR"
    assert us_minute_session_tag(datetime(2026, 6, 1, 16, 0, tzinfo=_ET)) == "AFTER"
    assert us_minute_session_tag(
        datetime(2026, 6, 1, 14, 0, tzinfo=_ET), early_close=True
    ) == "AFTER"


# ── 축 3: 교차 TF 조정기준(052710 회귀) ───────────────────────────────────────────────────────
# 2026-09-05 실측값(data/observe/chart_series/KR_052710_{1m,1d}.json). 1m 은 adjusted=false,
# 1d 는 adjusted=true 라 같은 세션의 종가가 상수배로 어긋난다(×1.0998 = 무상증자/분할 계수).
_052710_MINUTE_CLOSE = {
    "20260805": 13780.0, "20260806": 12530.0, "20260807": 12300.0,
    "20260810": 14200.0, "20260811": 14060.0,
}
_052710_DAILY_CLOSE = {
    "20260805": 12529.0, "20260806": 11393.0, "20260807": 11184.0,
    "20260810": 12911.0, "20260811": 12784.0,
}


def test_052710_constant_basis_deviation_is_suspect_ca() -> None:
    result = cross_tf_basis_deviation(_052710_MINUTE_CLOSE, _052710_DAILY_CLOSE)
    assert result.verdict is BarIntegrityVerdict.SUSPECT_CA
    assert result.code == CODE_CROSS_TF_CONSTANT_BASIS_DEVIATION
    assert result.overlap_sessions == 5
    assert result.dev_pct_median == pytest.approx(-9.0754, abs=1e-3)
    assert result.dev_pct_spread_pp == pytest.approx(0.0052, abs=1e-3)
    folded = result.as_integrity(price_basis=PRICE_BASIS_UNKNOWN)
    assert folded.cross_tf_dev_pct == pytest.approx(-9.0754, abs=1e-3)


def test_matching_basis_is_complete_and_scattered_deviation_is_misaligned() -> None:
    same = cross_tf_basis_deviation(_052710_MINUTE_CLOSE, _052710_MINUTE_CLOSE)
    assert same.verdict is BarIntegrityVerdict.COMPLETE and same.code is None

    scattered = dict(_052710_DAILY_CLOSE)
    scattered["20260807"] = 12300.0  # 하루만 일치 → 편차가 상수가 아니다
    result = cross_tf_basis_deviation(_052710_MINUTE_CLOSE, scattered)
    assert result.verdict is BarIntegrityVerdict.MISALIGNED


def test_short_overlap_with_a_material_deviation_is_unknown_not_suspect() -> None:
    lower = {"20260805": 13780.0, "20260806": 12530.0}
    upper = {"20260805": 12529.0, "20260806": 11393.0}
    assert cross_tf_basis_deviation(lower, upper).verdict is BarIntegrityVerdict.UNKNOWN


def test_session_last_close_uses_regular_bars_only_for_us() -> None:
    rows = [
        ("2026-06-01 15:59", 100.0),
        ("2026-06-01 18:30", 91.0),   # 시간외 마지막 봉 — 세션 종가가 아니다
    ]
    assert session_last_close(rows, market="US") == {"20260601": 100.0}
    assert session_last_close(rows, market="US", regular_only=False) == {"20260601": 91.0}


# ── 축 4: SUSPECT_CA 사후 대조 ────────────────────────────────────────────────────────────────
def test_reconcile_matches_within_the_horizon_and_reports_the_floor() -> None:
    sessions = [f"202608{day:02d}" for day in range(3, 15)]
    result = reconcile_suspect_ca(
        [("052710", "20260811"), ("000000", "20260811")],
        [("052710", "20260807")],
        sessions=sessions,
    )
    assert result.flagged == 2 and result.confirmed == 1
    assert result.precision == pytest.approx(0.5)
    assert result.distance_basis == "SESSIONS"
    assert result.unmatched == (("000000", "20260811"),)
    assert result.meets_floor is False
    assert result.floor == SUSPECT_CA_PRECISION_FLOOR


def test_reconcile_without_flags_reports_none_precision_not_zero() -> None:
    result = reconcile_suspect_ca([], [("052710", "20260807")])
    assert result.precision is None and result.meets_floor is False
    assert result.to_dict()["precision"] is None


def test_ca_categories_are_the_basis_moving_disclosure_kinds() -> None:
    # 표제축(dart_disclosure) 의 실제 category 라벨과 어긋나면 대조가 전건 오탐이 된다.
    from stockbot.markets.kr.signals.dart_disclosure import classify_disclosure

    for report_nm, category in (
        ("무상증자결정", "free_share"),
        ("유상증자결정", "rights_issue"),
        ("감자결정", "capital_reduction"),
    ):
        assert classify_disclosure(report_nm).category == category
        assert category in CA_DISCLOSURE_CATEGORIES


# ── us_intraday 사유 코드 = 커널 SSOT(원장 값 호환) ───────────────────────────────────────────
def test_us_intraday_refusal_codes_come_from_the_kernel_and_keep_their_values() -> None:
    from stockbot.strategies import us_intraday

    assert us_intraday.CODE_INSUFFICIENT_COMPLETED_BARS == "INSUFFICIENT_COMPLETED_BARS"
    assert us_intraday.CODE_MISSING_OPENING_BAR == "MISSING_OPENING_BAR"
    assert us_intraday.CODE_INCOMPLETE_OPENING_RANGE == "INCOMPLETE_OPENING_RANGE"
    assert (
        CODE_INSUFFICIENT_COMPLETED_BARS,
        CODE_MISSING_OPENING_BAR,
        CODE_INCOMPLETE_OPENING_RANGE,
    ) == (
        us_intraday.CODE_INSUFFICIENT_COMPLETED_BARS,
        us_intraday.CODE_MISSING_OPENING_BAR,
        us_intraday.CODE_INCOMPLETE_OPENING_RANGE,
    )


# ── T6: US 원장 envelope v1/v2 판독 호환 ──────────────────────────────────────────────────────
def _write_store(tmp_path, *, dates, price_basis, symbol="AAPL"):
    from stockbot.markets.us.sources.us_ohlcv_history_store import (
        STORE_SOURCE,
        STORE_VERSION,
    )
    from stockbot.shared.utils.atomic_json import write_json

    root = tmp_path / "us_market_ohlcv_history"
    for index, (date_str, basis) in enumerate(zip(dates, price_basis, strict=True)):
        payload = {
            "version": STORE_VERSION if basis else 1,
            "market": "US",
            "date": date_str,
            "source": STORE_SOURCE,
            "fetched_at": (datetime(2026, 8, 24, tzinfo=UTC) + timedelta(days=index)).isoformat(),
            "symbol_count": 1,
            "requested_symbol_count": 1,
            "bars": {symbol: [10.0, 11.0, 9.0, 10.5, 1000.0]},
        }
        if basis:
            payload["price_basis"] = basis
        write_json(root / f"US_{date_str}.json", payload, indent=None)
    return root


def test_v1_envelope_reads_as_unknown_basis_and_v2_reads_the_stamp(tmp_path) -> None:
    from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore

    root = _write_store(
        tmp_path, dates=["20260601", "20260602"], price_basis=[None, None]
    )
    store = UsMarketOhlcvStore(root)
    assert store.price_basis("20260601") == PRICE_BASIS_UNKNOWN
    bars, integrity = store.history_fetch_with_integrity("20260601", "20260602", "AAPL")
    assert len(bars) == 2
    assert integrity.price_basis == PRICE_BASIS_UNKNOWN
    assert integrity.verdict is BarIntegrityVerdict.UNKNOWN

    assert store.migrate_envelope_price_basis(dry_run=True)["migrated"] == 2
    assert store.migrate_envelope_price_basis(dry_run=False)["migrated"] == 2
    assert store.migrate_envelope_price_basis(dry_run=True)["migrated"] == 0
    assert store.price_basis("20260601") == PRICE_BASIS_ADJUSTED
    migrated_bars, migrated = store.history_fetch_with_integrity(
        "20260601", "20260602", "AAPL"
    )
    # 값은 그대로다 — 마이그레이션은 envelope 만 건드린다.
    assert migrated_bars == bars
    assert migrated.price_basis == PRICE_BASIS_ADJUSTED
    assert migrated.verdict is BarIntegrityVerdict.COMPLETE


def test_mixed_envelope_basis_across_the_window_is_misaligned(tmp_path) -> None:
    from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore

    root = _write_store(
        tmp_path, dates=["20260601", "20260602"], price_basis=[PRICE_BASIS_ADJUSTED, None]
    )
    store = UsMarketOhlcvStore(root)
    _bars, integrity = store.history_fetch_with_integrity("20260601", "20260602", "AAPL")
    assert integrity.verdict is BarIntegrityVerdict.MISALIGNED
    assert CODE_PRICE_BASIS_BOUNDARY_CROSSED in integrity.codes


def test_us_history_gap_is_counted_against_the_nyse_calendar(tmp_path) -> None:
    from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore

    # 20260601(월)·20260603(수) 만 보유 — 20260602(화)는 거래일인데 결번.
    root = _write_store(
        tmp_path, dates=["20260601", "20260603"],
        price_basis=[PRICE_BASIS_ADJUSTED, PRICE_BASIS_ADJUSTED],
    )
    store = UsMarketOhlcvStore(root)
    _bars, integrity = store.history_fetch_with_integrity("20260601", "20260603", "AAPL")
    assert integrity.verdict is BarIntegrityVerdict.GAPPED
    assert integrity.gap_count == 1 and integrity.expected_bars == 3
