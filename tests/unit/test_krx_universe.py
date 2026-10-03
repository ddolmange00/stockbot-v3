"""시총 universe 빌더 테스트 (Phase 1-B L1).

**소스 교체(DK-18 S8-a · 2026-09-03)**: 구 소스는 pykrx ``get_market_cap_by_ticker``
(KRX MDC 로그인 필수)의 한글 컬럼 프레임이었다. owner 결정으로 KRX 를 라이브 경로에서 빼고
KIS 파생 로컬 소스 2개(밸류 마스터 = 멤버십·시총 · 일봉 = 종가·거래량)의 조인으로 바꿨다. 일봉은
2026-10-04(CLEAN-5)부터 per-date JSON 원장이 아니라 lake KR D1 이다(fixture = ``tests/unit/_kr_lake``).
그래서 프레임 파서 테스트가 사라지고 **조인·정직성 계약** 테스트가 그 자리를 대신한다.

분기 테이블(원칙 H): predicate 경계 / 비유한 제외 / 조인 성공 / 마스터 부재 / 봉 결손 /
submarket 분리 / turnover 계보 / 메모이즈.
"""
from __future__ import annotations

import json
import math
import shutil
from pathlib import Path

from stockbot.markets.kr.sources.krx_universe import (
    KR_MIN_MARKET_CAP_KRW,
    KR_MIN_TURNOVER_KRW,
    TURNOVER_SOURCE_BAR,
    UniverseParams,
    UniverseRow,
    build_universe_fetch,
    fetch_kis_universe_rows,
    fetch_universe,
    filter_universe_rows,
    passes_kr_universe,
)
from tests.unit._kr_lake import seed_kr_d1

_BIG_MCAP = KR_MIN_MARKET_CAP_KRW * 2
_BIG_TURNOVER = KR_MIN_TURNOVER_KRW * 2


# ── predicate / filter ──────────────────────────────────────────────────────
def test_passes_typical_large_liquid():
    assert passes_kr_universe(market_cap_krw=_BIG_MCAP, turnover_krw=_BIG_TURNOVER)


def test_fails_small_market_cap():
    assert not passes_kr_universe(
        market_cap_krw=KR_MIN_MARKET_CAP_KRW - 1, turnover_krw=_BIG_TURNOVER
    )


def test_fails_low_turnover():
    assert not passes_kr_universe(
        market_cap_krw=_BIG_MCAP, turnover_krw=KR_MIN_TURNOVER_KRW - 1
    )


def test_price_no_longer_gates():
    # 가격필터 폐지(owner 2026-07-14): predicate 는 close 를 받지 않는다 — 시총/거래대금만 게이트.
    assert passes_kr_universe(market_cap_krw=_BIG_MCAP, turnover_krw=_BIG_TURNOVER)


def test_nan_market_cap_excluded():
    assert not passes_kr_universe(market_cap_krw=float("nan"), turnover_krw=_BIG_TURNOVER)


def test_filter_rows_excludes_failing():
    rows = [
        UniverseRow("BIG", 10000.0, _BIG_MCAP, _BIG_TURNOVER),  # pass
        UniverseRow("SMALL", 10000.0, 1_000.0, _BIG_TURNOVER),  # 시총 미달
        UniverseRow("PENNY", 100.0, _BIG_MCAP, _BIG_TURNOVER),  # 저가지만 통과(가격필터 폐지)
        UniverseRow("ILLIQ", 10000.0, _BIG_MCAP, 1_000.0),  # 거래대금 미달
    ]
    kept = filter_universe_rows(rows)
    assert [r.ticker for r in kept] == ["BIG", "PENNY"]


def test_filter_custom_params_loosens():
    rows = [UniverseRow("MID", 10000.0, 1_000_000_000.0, 1_000_000.0)]
    assert filter_universe_rows(rows) == []  # default 1000억 미달
    loose = UniverseParams(min_market_cap=1_000_000.0, min_turnover=1_000.0)
    assert len(filter_universe_rows(rows, loose)) == 1


# ── KIS 조인 어댑터 ──────────────────────────────────────────────────────────
_DATE = "20260902"


def _write_master(state_dir: Path, rows: dict[str, tuple[str, int]]) -> None:
    """rows = {code: (market, market_cap_100m)}."""
    state_dir.mkdir(parents=True, exist_ok=True)
    (state_dir / "kis_value_master.json").write_text(
        json.dumps({
            "version": 1,
            "fetched_at_utc": "2026-09-02T21:31:00+00:00",
            "asof": _DATE,
            "rows": {
                code: [f"종목{code}", market, mcap, "20260630", 6,
                       None, None, None, None, None, None, []]
                for code, (market, mcap) in rows.items()
            },
        }, ensure_ascii=False),
        encoding="utf-8",
    )


def _write_bars(state_dir: Path, date: str, bars: dict[str, list[float]]) -> None:
    """그 날짜의 봉(공식 체결대금 없음)을 ``state_dir`` 형제 lake KR D1 에 커밋한다."""
    seed_kr_d1(
        state_dir.parent / "lake" / "canonical",
        {code: [[date, *values]] for code, values in bars.items()},
        pit_ns=1_700_000_000_000_000_000,
        turnover=False,
    )


def test_join_builds_rows_from_master_and_bar_cache(tmp_path: Path):
    state = tmp_path / "state"
    _write_master(state, {"005930": ("KOSPI", 5_000_000), "000660": ("KOSPI", 2_000_000)})
    _write_bars(state, _DATE, {
        "005930": [69000, 70500, 68800, 70000, 12_000_000],
        "000660": [199000, 201000, 198000, 200000, 3_000_000],
    })

    rows = fetch_kis_universe_rows(_DATE, "KOSPI", state_dir=state)

    by_ticker = {r.ticker: r for r in rows}
    assert set(by_ticker) == {"005930", "000660"}
    samsung = by_ticker["005930"]
    assert samsung.close == 70000
    assert samsung.volume == 12_000_000
    assert samsung.market_cap_krw == 5_000_000 * 100_000_000  # 억원 → KRW
    assert samsung.turnover_krw == 70000 * 12_000_000         # close x volume 재계산
    assert samsung.turnover_source == TURNOVER_SOURCE_BAR     # 계보 각인(공식 체결대금 아님)
    assert math.isnan(samsung.shares)                         # 마스터 미영속 — 역산 금지


def test_submarkets_stay_separated(tmp_path: Path):
    # RS/factor 는 서브마켓별로 부르고 한쪽이 비면 cross-section 을 통째로 버린다 — 분리 유지.
    state = tmp_path / "state"
    _write_master(state, {"005930": ("KOSPI", 5_000_000), "247540": ("KOSDAQ", 900_000)})
    _write_bars(state, _DATE, {
        "005930": [69000, 70500, 68800, 70000, 12_000_000],
        "247540": [300000, 305000, 299000, 302000, 500_000],
    })

    assert [r.ticker for r in fetch_kis_universe_rows(_DATE, "KOSPI", state_dir=state)] == ["005930"]
    assert [r.ticker for r in fetch_kis_universe_rows(_DATE, "KOSDAQ", state_dir=state)] == ["247540"]


def test_missing_value_master_returns_empty_not_fabricated(tmp_path: Path):
    state = tmp_path / "state"
    _write_bars(state, _DATE, {"005930": [69000, 70500, 68800, 70000, 12_000_000]})
    assert fetch_kis_universe_rows(_DATE, "KOSPI", state_dir=state) == []


def test_missing_bar_snapshot_does_not_substitute_another_date(tmp_path: Path):
    """그 날짜 봉이 없으면 빈 결과 — 다른 날짜 봉으로 turnover 를 만들면 조용한 오염이다."""
    state = tmp_path / "state"
    _write_master(state, {"005930": ("KOSPI", 5_000_000)})
    _write_bars(state, "20260901", {"005930": [69000, 70500, 68800, 70000, 12_000_000]})

    assert fetch_kis_universe_rows(_DATE, "KOSPI", state_dir=state) == []


def test_symbol_missing_from_one_side_is_dropped(tmp_path: Path):
    state = tmp_path / "state"
    _write_master(state, {"005930": ("KOSPI", 5_000_000), "000660": ("KOSPI", 2_000_000)})
    _write_bars(state, _DATE, {"005930": [69000, 70500, 68800, 70000, 12_000_000]})

    rows = fetch_kis_universe_rows(_DATE, "KOSPI", state_dir=state)
    assert [r.ticker for r in rows] == ["005930"]  # 봉 없는 000660 은 제외


def test_unsupported_submarket_is_empty(tmp_path: Path):
    state = tmp_path / "state"
    _write_master(state, {"005930": ("KOSPI", 5_000_000)})
    _write_bars(state, _DATE, {"005930": [69000, 70500, 68800, 70000, 12_000_000]})
    assert fetch_kis_universe_rows(_DATE, "NASDAQ", state_dir=state) == []


# ── fetch wrapper / 메모이즈 ─────────────────────────────────────────────────
def test_fetch_universe_injected_rows():
    captured = {}

    def fake(date, market):
        captured["args"] = (date, market)
        return [UniverseRow("005930", 55000.0, _BIG_MCAP, _BIG_TURNOVER)]

    rows = fetch_universe("20250523", "KOSPI", fetch_fn=fake)
    assert captured["args"] == ("20250523", "KOSPI")
    assert rows[0].ticker == "005930"


def test_build_universe_fetch_memoizes_per_date_and_submarket(tmp_path: Path):
    """RS·factor 가 같은 인스턴스를 공유하면 (date, submarket) 당 조달 1회여야 한다."""
    state = tmp_path / "state"
    _write_master(state, {"005930": ("KOSPI", 5_000_000)})
    _write_bars(state, _DATE, {"005930": [69000, 70500, 68800, 70000, 12_000_000]})

    fetch = build_universe_fetch(state)
    first = fetch(_DATE, "KOSPI")
    # lake 를 지워도 같은 인스턴스는 같은 결과를 준다(= 두 번째 디스크 조달이 없었다).
    shutil.rmtree(tmp_path / "lake")
    second = fetch(_DATE, "KOSPI")

    assert first is second
    assert [r.ticker for r in second] == ["005930"]


# ── DK-18 S8-e: 공식 체결대금 우선(quant S2 — close x volume 은 상향 편향) ────────────


def _write_bars_v2(
    state_dir: Path, date: str, bars: dict[str, list[float]],
    official: dict[str, list[float | None]],
) -> None:
    """봉 + 그 봉의 공식 체결대금(KRX ``ACC_TRDVAL`` = lake ``turnover``, 없으면 NULL)."""
    seed_kr_d1(
        state_dir.parent / "lake" / "canonical",
        {code: [[date, *values, official.get(code, [None])[0]]] for code, values in bars.items()},
        pit_ns=1_700_000_000_000_000_000,
    )


def test_official_turnover_is_preferred_over_the_close_x_volume_estimate(tmp_path: Path):
    from stockbot.markets.kr.sources.krx_universe import TURNOVER_SOURCE_OFFICIAL

    state = tmp_path / "state"
    _write_master(state, {"005930": ("KOSPI", 5_000_000), "000660": ("KOSPI", 2_000_000)})
    _write_bars_v2(
        state, _DATE,
        {
            "005930": [69000, 70500, 68800, 70000, 12_000_000],
            "000660": [199000, 201000, 198000, 200000, 3_000_000],
        },
        # 005930 만 공식 체결대금이 있다(종가x거래량보다 낮다 = 실제 체결가 평균이 종가보다 낮음).
        {"005930": [830_000_000_000.0, 4.2e14], "000660": [None, 1.1e14]},
    )

    by_ticker = {r.ticker: r for r in fetch_kis_universe_rows(_DATE, "KOSPI", state_dir=state)}

    samsung = by_ticker["005930"]
    assert samsung.turnover_krw == 830_000_000_000.0
    assert samsung.turnover_source == TURNOVER_SOURCE_OFFICIAL
    assert samsung.turnover_krw < 70000 * 12_000_000  # 재계산은 상향 편향

    # 공식값이 없는 행은 재계산 + 계보 각인(무한정 공식으로 위장하지 않는다).
    hynix = by_ticker["000660"]
    assert hynix.turnover_krw == 200000 * 3_000_000
    assert hynix.turnover_source == TURNOVER_SOURCE_BAR
    # 시총 축은 계속 밸류 마스터다(공식 MKTCAP 은 파일에 보존만 — 축 교체는 측정 후 별도 슬라이스).
    assert hynix.market_cap_krw == 2_000_000 * 100_000_000


def test_a_bar_without_traded_value_keeps_the_recomputed_turnover_contract(tmp_path: Path):
    """원천이 체결대금을 주지 않은 봉 — 그 사실이 행 계보에 그대로 남는다(회귀 보호)."""
    state = tmp_path / "state"
    _write_master(state, {"005930": ("KOSPI", 5_000_000)})
    _write_bars(state, _DATE, {"005930": [69000, 70500, 68800, 70000, 12_000_000]})

    row = fetch_kis_universe_rows(_DATE, "KOSPI", state_dir=state)[0]

    assert row.turnover_krw == 70000 * 12_000_000
    assert row.turnover_source == TURNOVER_SOURCE_BAR
