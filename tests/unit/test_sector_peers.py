"""SC-4 동종(중분류) 시총 순위 — 순수 산식·정직 규약 잠금(무네트워크).

잠그는 계약:
  · 순위 모집단 = **밸류 마스터에 시총이 있는 같은 업종코드 종목**뿐이고 그 수를 그대로 밝힌다.
  · 업종 미부여·마스터 부재·시총 결측은 **서로 다른 사유**로 남고, 어느 경우도 순위를 근사하지 않는다.
  · 동률은 코드 오름차순으로 결정적으로 갈린다(같은 입력이면 항상 같은 순위).
  · 상위 N 표에 자기 자신이 없으면 자기 행이 반드시 덧붙는다(비교 기준점 소실 방지).
  · 그룹 키는 1층 스크린과 같은 ``sector_code`` 축이다(두 화면이 다른 산업을 말하지 않는다).
"""
from __future__ import annotations

import pytest

from stockbot.markets.kr.sources.kis_sector_master import (
    KisSectorRow,
    KisValueRow,
    ValueMetrics,
)
from stockbot.strategies.ranking.sector_peers import (
    UNCLASSIFIED_SECTOR_CODE,
    build_sector_peer_standing,
)


def _sector(code: str, sector_code: str, name: str = "") -> KisSectorRow:
    return KisSectorRow(
        code=code, name=name or f"종목{code}", sector="전기·전자" if sector_code == "0013" else "유통",
        sector_code=sector_code, market="KOSPI",
    )


def _value(code: str, cap: int | None, **metrics) -> KisValueRow:
    return KisValueRow(
        code=code, name=f"종목{code}", market="KOSPI", market_cap_100m=cap,
        fiscal_period_end="20260331", metrics=ValueMetrics(**metrics),
    )


def _universe():
    sector_rows = {
        "000001": _sector("000001", "0013"),
        "000002": _sector("000002", "0013"),
        "000003": _sector("000003", "0013"),
        "000004": _sector("000004", "0013"),
        "000005": _sector("000005", "0013"),
        "000006": _sector("000006", "0013"),
        "100001": _sector("100001", "1011"),   # 다른 업종 — 모집단에 들어오면 안 된다
        "900001": _sector("900001", UNCLASSIFIED_SECTOR_CODE),
    }
    value_rows = {
        "000001": _value("000001", 600, earnings_yield=0.06, roe_pct=12.0),
        "000002": _value("000002", 500),
        "000003": _value("000003", 400),
        "000004": _value("000004", 300),
        "000005": _value("000005", 200),
        "000006": _value("000006", 100),
        "100001": _value("100001", 9_999),
        "900001": _value("900001", 700),
    }
    return sector_rows, value_rows


def test_rank_counts_only_same_sector_rows_that_have_a_market_cap() -> None:
    sector_rows, value_rows = _universe()
    # 시총 없는 동종 1건 추가 — 모집단에서 빠져야 한다(빈 껍데기를 세면 순위가 부풀려진다).
    sector_rows["000007"] = _sector("000007", "0013")
    value_rows["000007"] = _value("000007", None)

    standing = build_sector_peer_standing(
        "000004", value_rows=value_rows, sector_rows=sector_rows, asof="20260804"
    )

    assert standing.available
    assert (standing.rank, standing.peer_count) == (4, 6)
    assert standing.sector_code == "0013"
    assert standing.asof == "20260804"
    assert standing.blank_reason == ""
    assert {row.symbol for row in standing.rows} <= set(value_rows)
    assert "100001" not in {row.symbol for row in standing.rows}


def test_top_rows_always_include_the_analysed_symbol() -> None:
    sector_rows, value_rows = _universe()

    standing = build_sector_peer_standing(
        "000006", value_rows=value_rows, sector_rows=sector_rows, asof="20260804",
        peer_limit=3,
    )

    assert [row.symbol for row in standing.rows] == ["000001", "000002", "000003", "000006"]
    assert standing.rows[-1].is_self is True
    assert standing.rows[-1].rank == 6
    assert sum(row.is_self for row in standing.rows) == 1


def test_ties_break_deterministically_by_symbol() -> None:
    sector_rows = {code: _sector(code, "0013") for code in ("000001", "000002", "000003")}
    value_rows = {code: _value(code, 500) for code in ("000001", "000002", "000003")}

    ranks = {
        code: build_sector_peer_standing(
            code, value_rows=value_rows, sector_rows=sector_rows, asof="20260804"
        ).rank
        for code in value_rows
    }

    assert ranks == {"000001": 1, "000002": 2, "000003": 3}


def test_percentile_is_zero_at_the_bottom_and_hundred_at_the_top() -> None:
    sector_rows, value_rows = _universe()
    top = build_sector_peer_standing(
        "000001", value_rows=value_rows, sector_rows=sector_rows, asof="20260804"
    )
    bottom = build_sector_peer_standing(
        "000006", value_rows=value_rows, sector_rows=sector_rows, asof="20260804"
    )

    assert top.percentile == 100.0
    assert bottom.percentile == 0.0


@pytest.mark.parametrize(
    ("symbol", "fragment"),
    [
        ("900001", "업종 미부여"),
        ("777777", "업종 마스터에 이 종목이 없어"),
    ],
)
def test_missing_group_states_its_own_reason_and_never_ranks(symbol, fragment) -> None:
    sector_rows, value_rows = _universe()

    standing = build_sector_peer_standing(
        symbol, value_rows=value_rows, sector_rows=sector_rows, asof="20260804"
    )

    assert not standing.available
    assert standing.rank is None and standing.peer_count is None
    assert fragment in standing.blank_reason


def test_symbol_without_a_market_cap_reports_the_peer_count_it_could_not_join() -> None:
    sector_rows, value_rows = _universe()
    value_rows["000004"] = _value("000004", None)

    standing = build_sector_peer_standing(
        "000004", value_rows=value_rows, sector_rows=sector_rows, asof="20260804"
    )

    assert not standing.available
    assert "시가총액이 없습니다" in standing.blank_reason
    assert "동종 5종목" in standing.blank_reason  # 남은 모집단 크기를 숨기지 않는다


def test_peer_rows_carry_value_master_metrics_and_their_basis() -> None:
    sector_rows, value_rows = _universe()

    standing = build_sector_peer_standing(
        "000001", value_rows=value_rows, sector_rows=sector_rows, asof="20260804"
    )
    head = standing.rows[0]

    assert head.is_self and head.rank == 1
    assert head.earnings_yield == pytest.approx(0.06)
    assert head.roe_pct == pytest.approx(12.0)
    assert head.metric_basis == "VALUE_MASTER_ANNUALIZED"
