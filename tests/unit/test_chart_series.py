from __future__ import annotations

from dataclasses import fields, replace
from datetime import datetime, timedelta
from types import SimpleNamespace
from zoneinfo import ZoneInfo

import pytest

from stockbot.analysis.build_chart_series import (
    build_chart_series,
    build_intraday_chart_series,
)
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.shared.contracts.chart_series import (
    BAR_SET_IDENTITY_FIELDS,
    BarRevisionMatch,
    ChartBar,
    ChartSeries,
    ChartSeriesContractError,
    bar_set_content_id,
    compare_bar_revisions,
    parse_chart_series,
)
from stockbot.shared.contracts.daily_bar import DailyBar


def _bars() -> tuple[DailyBar, ...]:
    return (
        DailyBar("20260728", 70000, 71000, 69500, 70500, 1_000_000),
        DailyBar("20260729", 70500, 72000, 70200, 71800, 1_200_000),
    )


def _series():
    return build_chart_series(
        symbol="005930",
        market="KR",
        interval="1d",
        adjusted=False,
        timezone="Asia/Seoul",
        session="KRX_REGULAR",
        source="kis_daily_history",
        as_of="2026-07-29T06:30:00+00:00",
        gap_count=0,
        bars=_bars(),
    )


def test_chart_series_round_trip_preserves_required_market_data_metadata() -> None:
    series = _series()

    parsed = parse_chart_series(series.to_dict())

    assert parsed == series
    assert parsed.bar_set_id.startswith("bars_")
    assert parsed.interval == "1d"
    assert parsed.adjusted is False
    assert parsed.timezone == "Asia/Seoul"
    assert parsed.session == "KRX_REGULAR"
    assert parsed.source == "kis_daily_history"
    assert parsed.as_of == "2026-07-29T06:30:00+00:00"
    assert parsed.gap_count == 0


def test_chart_series_id_changes_with_bar_content_and_store_round_trips(tmp_path) -> None:
    original = _series()
    changed_bars = (*_bars()[:-1], replace(_bars()[-1], close=71700))
    changed = build_chart_series(
        symbol="005930", market="KR", interval="1d", adjusted=False,
        timezone="Asia/Seoul", session="KRX_REGULAR", source="kis_daily_history",
        as_of="2026-07-29T06:30:00+00:00", gap_count=0, bars=changed_bars,
    )
    store = ChartSeriesStore(tmp_path)

    saved = store.save(original)

    assert changed.bar_set_id != original.bar_set_id
    assert saved == original.bar_set_id
    assert not (tmp_path / "chart_series").exists(), "the analysis lake, no JSON files"
    assert store.load("KR", "005930", "1d") == original


def test_chart_series_store_keeps_immutable_revisions_after_latest_moves(tmp_path) -> None:
    original = _series()
    changed = build_chart_series(
        symbol="005930", market="KR", interval="1d", adjusted=False,
        timezone="Asia/Seoul", session="KRX_REGULAR", source="kis_daily_history",
        as_of="2026-07-30T06:30:00+00:00", gap_count=0,
        bars=(*_bars()[:-1], replace(_bars()[-1], close=71700)),
    )
    store = ChartSeriesStore(tmp_path)

    store.save(original)
    store.save(changed)

    assert store.load("KR", "005930", "1d") == changed
    assert store.load_by_id(original.bar_set_id) == original
    assert store.load_by_id(changed.bar_set_id) == changed


def test_chart_series_store_load_ids_is_exact_and_reports_missing(tmp_path) -> None:
    series = _series()
    store = ChartSeriesStore(tmp_path)
    store.save(series)

    missing_id = "bars_000000000000000000000000"
    catalog = store.load_ids((series.bar_set_id, missing_id))

    assert catalog.series == (series,)
    assert catalog.errors == ((missing_id, "missing revision"),)


# ── DK-2 latest downgrade 가드 ───────────────────────────────────────────────
def _daily_series(bar_count: int, *, as_of: str, source: str = "kis_daily_history"):
    base = datetime(2023, 1, 2)
    bars: list[DailyBar] = []
    day = base
    while len(bars) < bar_count:
        if day.weekday() < 5:
            px = 70000.0 + len(bars)
            bars.append(
                DailyBar(day.strftime("%Y%m%d"), px, px + 500, px - 500, px + 100, 1_000_000)
            )
        day += timedelta(days=1)
    return build_chart_series(
        symbol="005930", market="KR", interval="1d", adjusted=True,
        timezone="Asia/Seoul", session="KRX_REGULAR", source=source,
        as_of=as_of, gap_count=0, bars=tuple(bars),
    )


def test_store_blocks_latest_downgrade_but_keeps_revision(tmp_path) -> None:
    """DK-2 실사고 회귀: 283봉 스캔 시리즈가 750봉 분석 latest 를 덮지 못한다(revision 은 영속)."""
    store = ChartSeriesStore(tmp_path)
    deep = _daily_series(750, as_of="2026-08-14T06:30:00+00:00")
    shallow = _daily_series(283, as_of="2026-08-16T00:07:00+00:00", source="krx_daily_history")

    store.save(deep)
    store.save(shallow)

    assert store.load("KR", "005930", "1d") == deep, "1/2 미만 봉 수는 latest 를 덮지 못한다"
    assert store.load_by_id(shallow.bar_set_id) == shallow  # revision 은 항상 durably archived


def test_store_allows_deeper_and_comparable_replacements(tmp_path) -> None:
    """얕음→깊음 업그레이드와 동급 심도(1/2 이상)의 최신 갱신은 그대로 교체된다."""
    store = ChartSeriesStore(tmp_path)
    shallow = _daily_series(283, as_of="2026-08-14T06:30:00+00:00", source="krx_daily_history")
    deep = _daily_series(750, as_of="2026-08-14T07:00:00+00:00")
    refreshed = _daily_series(740, as_of="2026-08-16T00:07:00+00:00", source="krx_daily_history")

    store.save(shallow)
    store.save(deep)
    assert store.load("KR", "005930", "1d") == deep

    store.save(refreshed)
    assert store.load("KR", "005930", "1d") == refreshed


def test_chart_bar_rejects_impossible_ohlc() -> None:
    with pytest.raises(ChartSeriesContractError):
        ChartBar("2026-07-29", 70500, 70000, 70200, 71800, 1_200_000)


def test_chart_series_rejects_non_chronological_bars() -> None:
    bars = (
        ChartBar("2026-07-29", 70500, 72000, 70200, 71800, 1_200_000),
        ChartBar("2026-07-28", 70000, 71000, 69500, 70500, 1_000_000),
    )
    with pytest.raises(ChartSeriesContractError):
        _series().__class__(
            bar_set_id="bars_invalid",
            symbol="005930", market="KR", interval="1d", adjusted=False,
            timezone="Asia/Seoul", session="KRX_REGULAR", source="fixture",
            as_of="2026-07-29T06:30:00+00:00", gap_count=0, bars=bars,
        )


# ── 장중 15분봉 계약(RD-8.8) ─────────────────────────────────────────────────
_KST = ZoneInfo("Asia/Seoul")


def _intraday_bars() -> tuple[SimpleNamespace, ...]:
    return (
        SimpleNamespace(
            timestamp=datetime(2026, 7, 31, 9, 0, tzinfo=_KST),
            open=70000, high=70400, low=69900, close=70200, volume=120_000,
        ),
        SimpleNamespace(
            timestamp=datetime(2026, 7, 31, 9, 15, tzinfo=_KST),
            open=70200, high=70800, low=70100, close=70700, volume=90_000,
        ),
    )


def _intraday_series():
    return build_intraday_chart_series(
        symbol="005930", market="KR", interval="15m", adjusted=False,
        timezone="Asia/Seoul", session="KRX_INTRADAY",
        source="kis_daily_minute_history", as_of="2026-07-31T06:40:00+00:00",
        gap_count=None, bars=_intraday_bars(),
    )


def test_intraday_series_labels_bars_by_local_minute_and_round_trips(tmp_path) -> None:
    series = _intraday_series()

    parsed = parse_chart_series(series.to_dict())

    assert parsed == series
    assert parsed.interval == "15m"
    assert [bar.date for bar in parsed.bars] == ["2026-07-31 09:00", "2026-07-31 09:15"]
    store = ChartSeriesStore(tmp_path)
    assert store.save(series) == series.bar_set_id
    assert store.load("KR", "005930", "15m") == series
    # 일봉과 다른 latest 포인터·다른 revision — 한 종목이 두 시계열을 동시에 갖는다.
    store.save(_series())
    assert store.load("KR", "005930", "1d").interval == "1d"
    assert store.load("KR", "005930", "15m").interval == "15m"


def test_intraday_interval_requires_minute_labels_and_daily_requires_dates() -> None:
    minute_bars = (ChartBar("2026-07-31 09:00", 70000, 70400, 69900, 70200, 1),)
    day_bars = (ChartBar("2026-07-31", 70000, 70400, 69900, 70200, 1),)

    def _series_with(interval: str, bars: tuple[ChartBar, ...]):
        return ChartSeries(
            bar_set_id="bars_000000000000000000000000", symbol="005930", market="KR",
            interval=interval, adjusted=False, timezone="Asia/Seoul",
            session="KRX_INTRADAY", source="fixture",
            as_of="2026-07-31T06:40:00+00:00", gap_count=None, bars=bars,
        )

    assert _series_with("15m", minute_bars).interval == "15m"
    assert _series_with("1d", day_bars).interval == "1d"
    with pytest.raises(ChartSeriesContractError):
        _series_with("1d", minute_bars)   # 분봉을 일봉이라 라벨링
    with pytest.raises(ChartSeriesContractError):
        _series_with("15m", day_bars)     # 일봉을 15분봉이라 라벨링


def test_series_never_mixes_date_and_minute_labels() -> None:
    with pytest.raises(ChartSeriesContractError):
        ChartSeries(
            bar_set_id="bars_000000000000000000000000", symbol="005930", market="KR",
            interval="15m", adjusted=False, timezone="Asia/Seoul",
            session="KRX_INTRADAY", source="fixture",
            as_of="2026-07-31T06:40:00+00:00", gap_count=None,
            bars=(
                ChartBar("2026-07-31", 70000, 70400, 69900, 70200, 1),
                ChartBar("2026-07-31 09:00", 70000, 70400, 69900, 70200, 1),
            ),
        )


def test_minute_label_must_be_canonical() -> None:
    with pytest.raises(ChartSeriesContractError):
        ChartBar("2026-07-31 9:00:00", 70000, 70400, 69900, 70200, 1)
    with pytest.raises(ChartSeriesContractError):
        ChartBar("2026-07-31T09:00", 70000, 70400, 69900, 70200, 1)


def test_label_fast_path_accepts_and_rejects_exactly_what_strptime_does() -> None:
    """The memoized label check is an accelerator of the strptime rule, not a second rule."""

    def strptime_rule(label: str) -> str:
        fmt = "%Y-%m-%d %H:%M" if len(label) == 16 else "%Y-%m-%d"
        try:
            parsed = datetime.strptime(label, fmt)
        except ValueError:
            return "format"
        return "ok" if parsed.strftime(fmt) == label else "canonical"

    def contract(label: str) -> str:
        try:
            ChartBar(label, 1.0, 2.0, 1.0, 1.0, 0.0)
        except ChartSeriesContractError as exc:
            return "format" if "YYYY-MM-DD or" in str(exc) else "canonical"
        return "ok"

    labels = [
        "2026-09-28", "2026-9-28", "2026-09-28 09:05", "2026-09-28 9:05", "2026-02-29",
        "2024-02-29", "2026-13-01", "2026-00-10", "2026-01-00", "2026-09-31", "0000-01-01",
        "0001-01-01", "9999-12-31 23:59", "2026-09-28 24:00", "2026-09-28 23:60",
        "2026-09-28T09:05", "2026-09-28 09:05:00", " 2026-09-28", "2026-09-28 ",
        "2026-09-28 09:5", "2026-09-2809:05",
        "".join(chr(0xFF10 + digit) for digit in (2, 0, 2, 6)) + "-09-28",  # fullwidth digits
    ]
    day = datetime(2023, 1, 1)
    for step in range(0, 1500, 11):
        moment = day + timedelta(days=step, minutes=step * 7)
        labels += [moment.strftime("%Y-%m-%d"), moment.strftime("%Y-%m-%d %H:%M")]
    for label in labels:
        assert contract(label) == strptime_rule(label), label


def test_intraday_and_daily_share_one_bar_set_id_formula() -> None:
    """같은 내용이면 같은 id, 한 봉만 달라도 다른 id — 조립부가 하나임을 보장."""
    first = _intraday_series()
    same = _intraday_series()
    changed_bars = (*_intraday_bars()[:-1], SimpleNamespace(
        timestamp=datetime(2026, 7, 31, 9, 15, tzinfo=_KST),
        open=70200, high=70800, low=70100, close=70650, volume=90_000,
    ))
    changed = build_intraday_chart_series(
        symbol="005930", market="KR", interval="15m", adjusted=False,
        timezone="Asia/Seoul", session="KRX_INTRADAY",
        source="kis_daily_minute_history", as_of="2026-07-31T06:40:00+00:00",
        gap_count=None, bars=changed_bars,
    )

    assert first.bar_set_id == same.bar_set_id
    assert changed.bar_set_id != first.bar_set_id
    assert first.bar_set_id.startswith("bars_")


# ── DK-18 S10-b: bar_set_id 별칭 vs 봉 집합 동일성 ───────────────────────────
def test_bar_set_id_is_salted_by_as_of_but_content_id_is_not() -> None:
    """실사고 재현: 같은 봉을 다른 시각에 발행하면 ``bar_set_id`` 만 갈라진다.

    2026-09-04 실측(067290) — 21:30Z·23:30Z·00:15Z·01:00Z·02:30Z 다섯 스캔이 731봉·메타가
    byte 동일한 시계열에 서로 다른 ``bar_set_id`` 를 발행했고, 승인 정합이 id 문자열 동등성으로
    exact 를 판정하는 바람에 후보-분석 짝이 영구히 mismatch 였다.
    """
    early = _daily_series(120, as_of="2026-09-03T23:30:01+00:00")
    later = _daily_series(120, as_of="2026-09-04T02:30:38+00:00")

    assert early.bars == later.bars
    assert early.bar_set_id != later.bar_set_id
    assert bar_set_content_id(early) == bar_set_content_id(later)
    assert bar_set_content_id(early).startswith("barset_")


def test_bar_set_content_id_changes_with_bars_and_series_identity() -> None:
    base = _daily_series(120, as_of="2026-09-04T02:30:38+00:00")
    appended = _daily_series(121, as_of="2026-09-04T02:30:38+00:00")
    other_source = _daily_series(
        120, as_of="2026-09-04T02:30:38+00:00", source="krx_kis_fallback_daily_history",
    )
    unadjusted = replace(base, adjusted=False)

    assert bar_set_content_id(appended) != bar_set_content_id(base)
    assert bar_set_content_id(other_source) != bar_set_content_id(base)
    assert bar_set_content_id(unadjusted) != bar_set_content_id(base)


def test_compare_bar_revisions_classifies_every_branch(tmp_path) -> None:
    store = ChartSeriesStore(tmp_path)
    early = _daily_series(120, as_of="2026-09-03T23:30:01+00:00")
    later = _daily_series(120, as_of="2026-09-04T02:30:38+00:00")
    appended = _daily_series(121, as_of="2026-09-04T02:30:38+00:00")
    for series in (early, later, appended):
        store.save(series)

    assert compare_bar_revisions(
        early.bar_set_id, early.bar_set_id, load_bar_set=store.load_by_id,
    ) is BarRevisionMatch.SAME_REVISION
    assert compare_bar_revisions(
        later.bar_set_id, early.bar_set_id, load_bar_set=store.load_by_id,
    ) is BarRevisionMatch.SAME_BAR_SET
    # 뮤테이션: 분석이 후보보다 **한 봉 더 미래**를 봤으면 절대 같은 봉 집합이 아니다(look-ahead).
    assert compare_bar_revisions(
        later.bar_set_id, appended.bar_set_id, load_bar_set=store.load_by_id,
    ) is BarRevisionMatch.DIFFERENT_BAR_SET
    assert compare_bar_revisions(
        later.bar_set_id, "bars_" + "0" * 24, load_bar_set=store.load_by_id,
    ) is BarRevisionMatch.UNRESOLVED
    assert compare_bar_revisions(
        later.bar_set_id, "krx:005930:2026-09-03", load_bar_set=store.load_by_id,
    ) is BarRevisionMatch.UNRESOLVED
    assert compare_bar_revisions(
        later.bar_set_id, None, load_bar_set=store.load_by_id,
    ) is BarRevisionMatch.UNRESOLVED


def test_compare_bar_revisions_never_downgrades_a_read_failure_to_equal() -> None:
    def broken(_bar_set_id: str):
        raise OSError("disk gone")

    assert compare_bar_revisions(
        "bars_" + "a" * 24, "bars_" + "b" * 24, load_bar_set=broken,
    ) is BarRevisionMatch.UNRESOLVED


def test_bar_set_identity_fields_cover_every_series_field_except_as_of() -> None:
    """드리프트 락: 새 시계열 필드가 생기면 봉 동일성 판정에서 조용히 빠지지 않는다.

    ``bar_set_content_id`` 는 ``bar_set_id`` 산식(:mod:`trade.application.build_chart_series`)에서
    ``as_of`` 만 뺀 것이어야 한다. 필드가 추가됐는데 여기 등재되지 않으면 서로 다른 시계열이
    같은 content id 를 갖게 되므로, 계약 필드 집합과 직접 대조해 잠근다.
    """
    hashed = {field.name for field in fields(ChartSeries)} - {"bar_set_id", "schema_version"}

    assert set(BAR_SET_IDENTITY_FIELDS) | {"as_of", "bars"} == hashed
