"""KrxRsRatingProvider — live RS Rating provider (T4/AB-0002), network-free with injected fetch.

Covers: top-N selection by turnover, the tradeable-universe filter, look-ahead gate (today/forming
bar excluded), insufficient history → None, per-symbol fail-soft (one fetch raising), total
universe fail-soft, the partial-submarket empty guard, and lazy-build-once caching. All fetches
injected — NO network.
"""
from __future__ import annotations

import pytest

from stockbot.markets.kr.sources.krx_rs_provider import KrxRsRatingProvider
from stockbot.markets.kr.sources.krx_universe import KR_MIN_TURNOVER_KRW, UniverseRow
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.strategies.signals.factors.rs_rating import RsRatingParams

LATEST = "20260605"  # most-recent COMPLETED session (look-ahead anchor)

# Eligible turnover floor: rows must pass passes_kr_universe (turnover >= 50억) to enter the pool.
_OK_TURNOVER = KR_MIN_TURNOVER_KRW * 2  # comfortably eligible


def _row(ticker: str, turnover: float = _OK_TURNOVER) -> UniverseRow:
    """A tradeable-universe-ELIGIBLE row (cap/turnover/price all pass passes_kr_universe)."""
    return UniverseRow(
        ticker=ticker,
        close=10_000.0,
        market_cap_krw=200_000_000_000.0,   # 2000억 >= 1000억
        turnover_krw=turnover,              # default comfortably above 50억 floor
        volume=1_000_000.0,
        shares=1_000_000.0,
    )


def _split_universe(rows: list[UniverseRow]):
    """A universe_fetch that returns the SAME rows split across KOSPI+KOSDAQ (both non-empty).

    The provider requires every KR submarket to be non-empty (partial benchmark guard), so a test
    universe must populate both. We put the first half on KOSPI, the rest on KOSDAQ.
    """
    half = max(1, len(rows) // 2)
    kospi, kosdaq = rows[:half], rows[half:] or [rows[-1]]

    def fetch(date: str, mkt: str):
        return list(kospi) if mkt == "KOSPI" else list(kosdaq)

    return fetch


def _bars(ticker_seed: float, n: int = 260, *, end: str = LATEST, step_pct: float = 0.0):
    """n completed daily bars ending at `end` (YYYYMMDD), with a per-symbol drift `step_pct`.

    Dates are synthetic but strictly increasing and all <= end (enumerated 00000001..);
    the provider's date<=latest filter only needs string comparability, and look-ahead tests
    inject explicit future dates. Closes climb (or fall) so symbols have distinct momentum.
    """
    bars = []
    price = 1000.0 + ticker_seed
    for i in range(1, n + 1):
        date = f"{i:08d}"  # e.g. "00000001" — lexicographically < "20260605"
        price = price * (1.0 + step_pct)
        bars.append(DailyBar(date=date, open=price, high=price, low=price, close=price, volume=1.0))
    bars[-1] = DailyBar(date=end, open=price, high=price, low=price, close=price, volume=1.0)
    return tuple(bars)


def _params() -> RsRatingParams:
    # min_symbols small so a handful of fake symbols still rank.
    return RsRatingParams(min_symbols=3)


def _provider(rows, history_fetch, *, top_n=10):
    return KrxRsRatingProvider(
        LATEST, top_n=top_n, params=_params(),
        universe_fetch=_split_universe(rows), history_fetch=history_fetch,
    )


def test_top_n_selection_by_turnover():
    """Only the top_n most-liquid tickers (by turnover desc) are fetched/ranked."""
    rows = [_row(f"{i:06d}", turnover=_OK_TURNOVER + i) for i in range(1, 11)]  # turnover rises
    fetched: list[str] = []

    def history_fetch(start, end, ticker):
        fetched.append(ticker)
        return _bars(float(int(ticker)), step_pct=0.001)

    _provider(rows, history_fetch, top_n=3).get_rs_rating("000010")  # trigger build
    # top 3 by turnover = tickers 000010, 000009, 000008
    assert set(fetched) == {"000010", "000009", "000008"}


def test_ineligible_rows_excluded_from_pool():
    """Rows failing the tradeable-universe predicate (turnover below floor) never enter the pool."""
    eligible = [_row(f"{i:06d}") for i in range(1, 5)]
    penny = [_row("999999", turnover=1.0)]  # turnover 1원 << 50억 → filtered out
    rows = eligible + penny
    fetched: list[str] = []

    def history_fetch(start, end, ticker):
        fetched.append(ticker)
        return _bars(float(int(ticker)), n=260, step_pct=0.001)

    _provider(rows, history_fetch, top_n=50).get_rs_rating("000001")
    assert "999999" not in fetched  # ineligible never fetched/ranked


def test_lookahead_today_bar_excluded():
    """A bar dated AFTER latest_completed must not leak into the closes window (look-ahead)."""
    rows = [_row(f"{i:06d}") for i in range(1, 6)]

    def history_fetch(start, end, ticker):
        base = _bars(float(int(ticker)), n=260, step_pct=0.001)
        # append a forming/today bar dated in the FUTURE relative to LATEST with a huge close
        future = DailyBar(date="20260606", open=9e9, high=9e9, low=9e9, close=9e9, volume=1.0)
        return (*base, future)

    captured: dict[str, list[float]] = {}
    import stockbot.markets.kr.sources.krx_rs_provider as mod
    real = mod.compute_rs_ratings

    def compute_spy(symbol_to_closes, params=None):
        captured.update({s: list(c) for s, c in symbol_to_closes.items()})
        return real(symbol_to_closes, params)

    mod.compute_rs_ratings = compute_spy
    try:
        _provider(rows, history_fetch).get_rs_rating("000001")
    finally:
        mod.compute_rs_ratings = real

    assert captured  # build happened
    for closes in captured.values():
        assert 9e9 not in closes  # the future bar's close never entered the window


def test_insufficient_history_symbol_is_none():
    """A symbol with < q4_lb (252) bars gets no rating (None), others still rank."""
    rows = [_row(f"{i:06d}") for i in range(1, 6)]

    def history_fetch(start, end, ticker):
        if ticker == "000001":
            return _bars(1.0, n=50, step_pct=0.001)  # too short
        return _bars(float(int(ticker)), n=260, step_pct=0.001)

    prov = _provider(rows, history_fetch)
    assert prov.get_rs_rating("000001") is None        # insufficient history
    assert prov.get_rs_rating("000005") is not None    # full history → rated


def test_failsoft_on_one_symbol_fetch_raising():
    """One symbol's history fetch raising must NOT crash the build; that symbol → None."""
    rows = [_row(f"{i:06d}") for i in range(1, 6)]

    def history_fetch(start, end, ticker):
        if ticker == "000003":
            raise RuntimeError("pykrx transient")
        return _bars(float(int(ticker)), n=260, step_pct=0.001)

    prov = _provider(rows, history_fetch)
    assert prov.get_rs_rating("000003") is None        # failed symbol skipped
    assert prov.get_rs_rating("000005") is not None    # build still produced ratings


def test_total_universe_fetch_failure_is_empty_map():
    """If the universe fetch fails entirely → empty map (every lookup None, honest)."""
    def universe_fetch(date, mkt):
        raise RuntimeError("KRX down")

    prov = KrxRsRatingProvider(
        LATEST, top_n=10, params=_params(),
        universe_fetch=universe_fetch,
        history_fetch=lambda s, e, t: _bars(1.0, n=260),
    )
    assert prov.get_rs_rating("000001") is None
    assert prov.get_rs_rating("anything") is None


def test_partial_empty_submarket_is_empty_map():
    """A submarket returning ZERO rows (without raising) → empty map (no KOSPI-only benchmark)."""
    def universe_fetch(date, mkt):
        # KOSPI returns rows, KOSDAQ silently empty → partial benchmark → refuse (honest)
        return [_row(f"{i:06d}") for i in range(1, 6)] if mkt == "KOSPI" else []

    prov = KrxRsRatingProvider(
        LATEST, top_n=10, params=_params(),
        universe_fetch=universe_fetch,
        history_fetch=lambda s, e, t: _bars(float(int(t)), n=260, step_pct=0.001),
    )
    assert prov.get_rs_rating("000001") is None  # contaminated cross-section refused


def test_lazy_build_once_caches():
    """The cross-section is built ONCE on first lookup and cached (no re-fetch on later lookups)."""
    rows = [_row(f"{i:06d}") for i in range(1, 6)]
    univ_calls = {"n": 0}
    hist_calls: list[str] = []

    inner = _split_universe(rows)

    def universe_fetch(date, mkt):
        univ_calls["n"] += 1
        return inner(date, mkt)

    def history_fetch(start, end, ticker):
        hist_calls.append(ticker)
        return _bars(float(int(ticker)), n=260, step_pct=0.001)

    prov = KrxRsRatingProvider(
        LATEST, top_n=10, params=_params(),
        universe_fetch=universe_fetch, history_fetch=history_fetch,
    )
    prov.get_rs_rating("000001")
    prov.get_rs_rating("000002")
    prov.get_rs_rating("000003")
    # KR = KOSPI + KOSDAQ → universe fetched twice (once per submarket), once total (not per lookup)
    assert univ_calls["n"] == 2
    n_after_first = len(hist_calls)
    prov.get_rs_rating("000004")  # later lookup must not re-fetch
    assert len(hist_calls) == n_after_first


def test_kospi_kosdaq_submarkets_merged():
    """market='KR' merges KOSPI + KOSDAQ universes into one cross-section."""
    kospi = [_row("000001"), _row("000002")]
    kosdaq = [_row("100001"), _row("100002"), _row("100003")]

    def universe_fetch(date, mkt):
        return list(kospi) if mkt == "KOSPI" else list(kosdaq)

    prov = KrxRsRatingProvider(
        LATEST, top_n=10, params=_params(),
        universe_fetch=universe_fetch,
        history_fetch=lambda s, e, t: _bars(float(int(t)) % 1000, n=260, step_pct=0.001),
    )
    # a KOSDAQ ticker resolves → the two submarkets were merged before ranking
    assert prov.get_rs_rating("100001") is not None
    assert prov.get_rs_rating("000001") is not None


def test_bad_latest_date_raises():
    """A non-YYYYMMDD anchor is a programmer error → ValueError (fail-loud, not silent)."""
    with pytest.raises(ValueError):
        KrxRsRatingProvider("2026-06-05", top_n=10)
    with pytest.raises(ValueError):
        KrxRsRatingProvider("bad", top_n=10)


# --------------------------------------------------------------------------- #
# DK-18 S8-a: self-sourcing 제거 + 유니버스 결손 사유의 후보 파일 전파
#
# 실사고(2026-09-02T21:50Z 프리마켓): provider 가 스캐너와 별개로 유니버스를 *두 번째로* 조달했고
# (``logs/trade_runner.log:13529``) 그 fetch 가 컬럼 부재 ValueError 로 죽자 RS 맵이 통째로 비었다.
# 사유는 log.warning 한 줄뿐이라 후보 파일에는 흔적이 0 이었고, RS_LEADER 를 필수 게이트로 쓰는
# 검색식 5종(SWING_QUALITY·MEGA_MULTIDAY x3·52W_HIGH_LEADER)이 조용히 전멸했다.
# --------------------------------------------------------------------------- #

def test_universe_is_not_self_sourced_when_not_injected():
    """미주입 = 자체 조달이 아니라 **정직한 빈 맵 + 사유**(구 기본값 fetch_universe 제거)."""
    from stockbot.shared.contracts.instrument_evidence import EvidenceHealth

    prov = KrxRsRatingProvider(LATEST, top_n=10, params=_params())

    assert prov.get_rs_rating("005930") is None
    evidence = prov.source_evidence()
    assert evidence.error_code == "RS_UNIVERSE_NOT_INJECTED"
    assert evidence.health is EvidenceHealth.BROKEN


def test_universe_fetch_failure_surfaces_reason_in_source_evidence():
    """유니버스 fetch 실패를 빈 맵으로 삼키지 않고 health 사유로 남긴다(조용한 None 금지)."""
    from stockbot.shared.contracts.instrument_evidence import EvidenceHealth

    def _boom(date: str, mkt: str):
        raise ValueError("None of [Index(['종가','시가총액','거래량','거래대금'])] are in the [columns]")

    prov = KrxRsRatingProvider(
        LATEST, top_n=10, params=_params(),
        universe_fetch=_boom, history_fetch=lambda s, e, t: _bars(1.0, n=260),
    )

    assert prov.get_rs_rating("000001") is None
    evidence = prov.source_evidence()
    assert evidence.source == "rs_rating"
    assert evidence.error_code == "RS_UNIVERSE_UNAVAILABLE"
    assert evidence.health is EvidenceHealth.BROKEN
    assert evidence.blank_reason == "RS_UNIVERSE_UNAVAILABLE"


def test_partial_submarket_universe_surfaces_its_own_reason():
    from stockbot.shared.contracts.instrument_evidence import EvidenceHealth

    def _partial(date: str, mkt: str):
        return [_row("000001"), _row("000002"), _row("000003")] if mkt == "KOSPI" else []

    prov = KrxRsRatingProvider(
        LATEST, top_n=10, params=_params(),
        universe_fetch=_partial, history_fetch=lambda s, e, t: _bars(1.0, n=260),
    )

    assert prov.get_rs_rating("000001") is None
    assert prov.source_evidence().error_code == "RS_UNIVERSE_PARTIAL"
    assert prov.source_evidence().health is EvidenceHealth.BROKEN


def test_healthy_universe_fires_rs_leader_and_reports_live():
    """유니버스가 정상이면 맵이 채워지고 **RS_LEADER 가 실제로 발화**한다 + evidence 는 LIVE."""
    from stockbot.shared.contracts.instrument_evidence import EvidenceHealth
    from stockbot.strategies.signals.enrich.momentum import TAG_RS_LEADER, rs_rating_vote

    rows = [_row(f"{i:06d}") for i in range(1, 11)]
    # 티커 번호가 클수록 강한 상승 — 최상위가 leader 가 된다.
    prov = _provider(
        rows,
        lambda s, e, t: _bars(float(int(t)), n=260, step_pct=int(t) * 0.0001),
    )

    top = prov.get_rs_rating("000010")
    assert top is not None
    vote = rs_rating_vote(top)
    assert vote is not None and TAG_RS_LEADER in vote.votes  # 태그가 실제로 발화한다

    evidence = prov.source_evidence()
    assert evidence.health is EvidenceHealth.LIVE
    assert evidence.error_code is None
    assert evidence.coverage == 1.0


def test_universe_fetch_is_called_once_per_submarket_per_build():
    """lazy build-once — 여러 심볼을 조회해도 유니버스 조달은 서브마켓당 1회다."""
    calls: list[tuple[str, str]] = []
    rows = [_row(f"{i:06d}") for i in range(1, 7)]
    inner = _split_universe(rows)

    def _counting(date: str, mkt: str):
        calls.append((date, mkt))
        return inner(date, mkt)

    prov = KrxRsRatingProvider(
        LATEST, top_n=10, params=_params(),
        universe_fetch=_counting,
        history_fetch=lambda s, e, t: _bars(float(int(t)), n=260, step_pct=0.001),
    )
    prov.get_rs_rating("000001")
    prov.get_rs_rating("000002")
    prov.get_rs_rating("000006")

    assert calls == [(LATEST, "KOSPI"), (LATEST, "KOSDAQ")]
