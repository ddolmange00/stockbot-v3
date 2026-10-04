"""KR 일봉 소스 체인 테스트 (DK-18 S8-b) — KRX Open API 1차 · 로컬 아카이브 2차 · 로그인 0.

네트워크 0(get_json 주입) · 실 아카이브 0(tmp SQLite 로 같은 스키마를 만들어 SQL 을 실제로 태운다).
검증 축: ①값 무가공 ②출처(provenance) ③빈 스냅샷은 캘린더 확인 휴장에서만 ④그 외 결손은 SOURCE_STALE.
"""
from __future__ import annotations

import sqlite3
import sys
import types
from datetime import datetime
from zoneinfo import ZoneInfo

import pytest

from stockbot.learning.measurement import archive_bar_source
from stockbot.learning.measurement.archive_bar_source import (
    ArchivePackageMissing,
    _import_market_query,
)
from stockbot.markets.kr.sources import krx_ohlcv
from stockbot.markets.kr.sources.archive_daily_source import (
    ArchiveDailySource,
    ArchiveUnavailable,
    submarkets_for,
)
from stockbot.markets.kr.sources.krx_ohlcv import (
    DailySourceConfig,
    KrxDailySourceUnavailable,
    configure_daily_source,
    fetch_ohlcv_by_ticker,
    fetch_ohlcv_by_ticker_with_source,
    fetch_ohlcv_history,
    is_confirmed_non_trading_day,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.paths import orca_root

_KST = ZoneInfo("Asia/Seoul")
# 지수 스케일은 저장소 밖 아카이브 패키지(``orca_root()/marketdata``)의 상수다 — 그 패키지가 없는
# 체크아웃(worktree·다른 위치)에서는 그 상수를 쓰는 테스트가 확인할 대상이 없다.
_ARCHIVE_PACKAGE = orca_root() / "marketdata" / "__init__.py"
needs_archive_package = pytest.mark.skipif(
    not _ARCHIVE_PACKAGE.is_file(),
    reason=(
        f"needs the KR bar archive package outside this repository, at {_ARCHIVE_PACKAGE.parent} "
        "(the repository root's parent) — absent in this checkout"
    ),
)

# 2026-09-02(수) 실 응답 모양(2026-09-03 probe): 값은 전부 문자열, 미거래 종목은 0 가격.
_KOSPI_ROWS = [
    {
        "BAS_DD": "20260902", "ISU_CD": "095570", "ISU_NM": "AJ네트웍스", "MKT_NM": "KOSPI",
        "TDD_OPNPRC": "4395", "TDD_HGPRC": "4420", "TDD_LWPRC": "4270", "TDD_CLSPRC": "4280",
        "ACC_TRDVOL": "35000", "ACC_TRDVAL": "150000000", "FLUC_RT": "-2.62",
        "MKTCAP": "200392000000",
    },
    {   # 미거래(정지) 종목 — 0 을 지우지 않고 그대로 실어야 한다(소비자 게이트가 거른다).
        "BAS_DD": "20260902", "ISU_CD": "900110", "ISU_NM": "이스트아시아홀딩스", "MKT_NM": "KOSPI",
        "TDD_OPNPRC": "0", "TDD_HGPRC": "0", "TDD_LWPRC": "0", "TDD_CLSPRC": "0",
        "ACC_TRDVOL": "0", "ACC_TRDVAL": "", "FLUC_RT": "0", "MKTCAP": "1000000000",
    },
]
_KOSDAQ_ROWS = [
    {
        "BAS_DD": "20260902", "ISU_CD": "060310", "ISU_NM": "3S", "MKT_NM": "KOSDAQ",
        "TDD_OPNPRC": "1172", "TDD_HGPRC": "1180", "TDD_LWPRC": "1100", "TDD_CLSPRC": "1123",
        "ACC_TRDVOL": "500000", "ACC_TRDVAL": "560000000", "FLUC_RT": "-2.09",
        "MKTCAP": "60000000000",
    },
]


@pytest.fixture(autouse=True)
def _reset_source_config():
    """소스 구성은 프로세스 전역이라 매 테스트 후 원복한다(다른 테스트 오염 금지)."""
    previous = krx_ohlcv.daily_source_config()
    previous_archive = krx_ohlcv._archive
    yield
    configure_daily_source(previous)
    krx_ohlcv._archive = previous_archive


def _get_json_factory(calls: list[tuple[str, str]]):
    def get_json(url: str, params: dict, headers: dict) -> dict:
        calls.append((url, params["basDd"]))
        assert headers["AUTH_KEY"] == "SECRET"
        rows = _KOSPI_ROWS if url.endswith("stk_bydd_trd") else _KOSDAQ_ROWS
        return {"OutBlock_1": rows}

    return get_json


class _StubArchive:
    """ArchiveDailySource 대역 — by_ticker/coverage_asof/history 만 흉내."""

    def __init__(self, rows=None, asof="20260901", history=(), raises=None):
        self._rows = rows or {}
        self._asof = asof
        self._history = history
        self._raises = raises
        self.by_ticker_calls: list[tuple[str, str]] = []

    def by_ticker(self, date: str, market: str):
        self.by_ticker_calls.append((date, market))
        if self._raises is not None:
            raise self._raises
        return dict(self._rows)

    def coverage_asof(self):
        return self._asof

    def history(self, start: str, end: str, ticker: str):
        if self._raises is not None:
            raise self._raises
        return self._history

    def close(self):
        pass


# --------------------------------------------------------------------------- #
# 1차 = KRX Open API
# --------------------------------------------------------------------------- #

def test_open_api_is_the_primary_source_and_values_are_not_reworked():
    calls: list[tuple[str, str]] = []
    configure_daily_source(
        DailySourceConfig(openapi_key="SECRET", get_json=_get_json_factory(calls))
    )

    snap = fetch_ohlcv_by_ticker_with_source("20260902", "KOSPI")

    assert [c[1] for c in calls] == ["20260902"]
    assert calls[0][0].endswith("sto/stk_bydd_trd")
    assert snap.source == "KRX_OPENAPI" and snap.stale is False and snap.asof == "20260902"
    row = snap.rows["095570"]
    # 거래대금·시총은 KRX 공식값 그대로(재계산·환산 금지).
    assert row.turnover_krw == 150_000_000.0
    assert row.market_cap_krw == 200_392_000_000.0
    assert (row.open, row.high, row.low, row.close, row.volume) == (4395.0, 4420.0, 4270.0, 4280.0, 35000.0)


def test_untraded_zero_rows_are_preserved_not_dropped():
    configure_daily_source(DailySourceConfig(openapi_key="SECRET", get_json=_get_json_factory([])))

    rows = fetch_ohlcv_by_ticker("20260902", "KOSPI")

    halted = rows["900110"]
    assert halted.close == 0.0 and halted.volume == 0.0
    # 빈 문자열 거래대금은 0 이 아니라 NaN(결손) — '거래대금 0원'이라는 거짓 사실을 만들지 않는다.
    assert halted.turnover_krw != halted.turnover_krw


def test_market_kr_merges_both_submarkets_with_one_call_each():
    calls: list[tuple[str, str]] = []
    configure_daily_source(
        DailySourceConfig(openapi_key="SECRET", get_json=_get_json_factory(calls))
    )

    rows = fetch_ohlcv_by_ticker("20260902", "KR")

    assert len(calls) == 2
    assert {"095570", "900110", "060310"} == set(rows)


def test_injected_frame_fetch_still_bypasses_the_source_chain():
    """replay·테스트가 주입한 프레임은 그대로 파싱한다(기존 계약 불변)."""
    import pandas as pd

    configure_daily_source(DailySourceConfig(openapi_key="SECRET", get_json=_get_json_factory([])))
    frame = pd.DataFrame.from_dict(
        {"005930": [1, 2, 1, 2, 100, 200, 0.0, 1e12]},
        orient="index",
        columns=["시가", "고가", "저가", "종가", "거래량", "거래대금", "등락률", "시가총액"],
    )

    snap = fetch_ohlcv_by_ticker_with_source("20260902", "KOSPI", fetch_fn=lambda d, m: frame)

    assert snap.source == "INJECTED" and snap.rows["005930"].close == 2.0


# --------------------------------------------------------------------------- #
# 2차 = 로컬 아카이브 + 정직한 실패
# --------------------------------------------------------------------------- #

def test_missing_key_falls_back_to_archive_with_stale_provenance(monkeypatch):
    stub = _StubArchive(rows={"005930": krx_ohlcv.OhlcvSnapshotRow(
        ticker="005930", open=1.0, high=2.0, low=1.0, close=2.0, volume=10.0,
        market_cap_krw=1e12, turnover_krw=2e9,
    )}, asof="20260901")
    configure_daily_source(DailySourceConfig())
    monkeypatch.setattr(krx_ohlcv, "_archive", stub)

    snap = fetch_ohlcv_by_ticker_with_source("20260901", "KOSPI")

    assert snap.source == "LOCAL_ARCHIVE" and snap.stale is True and snap.asof == "20260901"
    assert stub.by_ticker_calls == [("20260901", "KOSPI")]
    assert snap.rows["005930"].close == 2.0


def test_open_api_failure_degrades_to_archive(monkeypatch):
    stub = _StubArchive(rows={"005930": krx_ohlcv.OhlcvSnapshotRow(
        ticker="005930", open=1.0, high=2.0, low=1.0, close=2.0, volume=10.0,
        market_cap_krw=1e12, turnover_krw=2e9,
    )})

    def boom(url, params, headers):
        raise TimeoutError("krx down")

    configure_daily_source(DailySourceConfig(openapi_key="SECRET", get_json=boom))
    monkeypatch.setattr(krx_ohlcv, "_archive", stub)

    snap = fetch_ohlcv_by_ticker_with_source("20260901", "KOSPI")

    assert snap.source == "LOCAL_ARCHIVE" and snap.stale is True


def test_both_sources_empty_on_a_trading_day_raises_source_stale(monkeypatch):
    """발행 전 하루를 빈 스냅샷으로 내면 캐시가 그날을 '비거래일'로 굳힌다 — 예외가 유일한 정직."""
    configure_daily_source(
        DailySourceConfig(openapi_key="SECRET", get_json=lambda u, p, h: {"OutBlock_1": []})
    )
    monkeypatch.setattr(krx_ohlcv, "_archive", _StubArchive(rows={}, asof="20260901"))

    with pytest.raises(KrxDailySourceUnavailable) as excinfo:
        fetch_ohlcv_by_ticker("20260902", "KOSPI")

    err = excinfo.value
    assert err.code == "SOURCE_STALE" and err.asof == "20260901"
    assert err.reasons == ("openapi_empty", "archive_empty")


def test_archive_unavailable_is_reported_not_swallowed(monkeypatch):
    configure_daily_source(DailySourceConfig())
    monkeypatch.setattr(
        krx_ohlcv, "_archive", _StubArchive(raises=ArchiveUnavailable("no db"))
    )

    with pytest.raises(KrxDailySourceUnavailable) as excinfo:
        fetch_ohlcv_by_ticker("20260902", "KOSPI")

    assert excinfo.value.reasons == ("openapi_key_absent", "archive_error:ArchiveUnavailable")


# --------------------------------------------------------------------------- #
# 빈 스냅샷 = 캘린더가 확인한 비거래일에서만
# --------------------------------------------------------------------------- #

def test_weekend_returns_empty_snapshot_without_touching_any_source(monkeypatch):
    called: list[str] = []

    def get_json(url, params, headers):
        called.append(url)
        return {"OutBlock_1": _KOSPI_ROWS}

    configure_daily_source(DailySourceConfig(openapi_key="SECRET", get_json=get_json))
    monkeypatch.setattr(krx_ohlcv, "_archive", _StubArchive(raises=AssertionError("archive touched")))

    snap = fetch_ohlcv_by_ticker_with_source("20260905", "KOSPI")  # 토요일

    assert snap.rows == {} and snap.source == "NON_TRADING_DAY" and snap.stale is False
    assert called == []


def test_xkrx_holiday_on_a_weekday_is_a_confirmed_non_trading_day():
    """실 XKRX 캘린더: 2026-01-01(목·신정)은 휴장, 2026-09-02(수)는 개장."""
    if krx_ohlcv._kr_calendar() is None:
        pytest.skip("exchange_calendars 미설치 — 주말 판정만 유효")
    assert is_confirmed_non_trading_day("20260101") is True
    assert is_confirmed_non_trading_day("20260902") is False


def test_unknown_calendar_does_not_fabricate_a_holiday(monkeypatch):
    """캘린더가 없으면 평일은 '모름'이다 — 모름을 휴장으로 승격하면 결손이 영구화된다."""
    monkeypatch.setattr(krx_ohlcv, "_calendar", None)
    monkeypatch.setattr(krx_ohlcv, "_calendar_loaded", True)

    assert is_confirmed_non_trading_day("20260902") is False
    assert is_confirmed_non_trading_day("20260906") is True  # 일요일 = 구조적 사실


# --------------------------------------------------------------------------- #
# history 체인
# --------------------------------------------------------------------------- #

def test_history_prefers_archive_then_kis_seam(monkeypatch):
    bars = (DailyBar(date="20260901", open=1, high=2, low=1, close=2, volume=10),)
    monkeypatch.setattr(krx_ohlcv, "_archive", _StubArchive(history=bars))
    configure_daily_source(DailySourceConfig())

    assert fetch_ohlcv_history("20260101", "20260901", "005930") == bars


def test_history_uses_kis_seam_when_archive_has_no_rows(monkeypatch):
    kis_calls: list[tuple[str, str, str]] = []
    kis_bars = (DailyBar(date="20260901", open=3, high=4, low=3, close=4, volume=7),)

    def kis(start, end, ticker):
        kis_calls.append((start, end, ticker))
        return kis_bars

    monkeypatch.setattr(krx_ohlcv, "_archive", _StubArchive(history=()))
    configure_daily_source(DailySourceConfig(kis_history_fetch=kis))

    assert fetch_ohlcv_history("20260101", "20260901", "005930") == kis_bars
    assert kis_calls == [("20260101", "20260901", "005930")]


def test_history_without_any_source_returns_empty_not_error(monkeypatch):
    """종목이 그 구간에 없는 것은 정상적 부재다(소비자는 per-symbol fail-soft)."""
    monkeypatch.setattr(krx_ohlcv, "_archive", _StubArchive(history=()))
    configure_daily_source(DailySourceConfig())

    assert fetch_ohlcv_history("20260101", "20260901", "005930") == ()


def test_history_raises_when_the_archive_itself_is_missing(monkeypatch):
    """'데이터 없는 종목'과 '소스 없는 프로세스'는 다른 사실이다."""
    monkeypatch.setattr(krx_ohlcv, "_archive", _StubArchive(raises=ArchiveUnavailable("no db")))
    configure_daily_source(DailySourceConfig())

    with pytest.raises(ArchiveUnavailable):
        fetch_ohlcv_history("20260101", "20260901", "005930")


# --------------------------------------------------------------------------- #
# ArchiveDailySource — 실제 SQL 을 tmp DB 로 태운다
# --------------------------------------------------------------------------- #

def _ts(yyyymmdd: str) -> int:
    return int(datetime.strptime(yyyymmdd, "%Y%m%d").replace(tzinfo=_KST).timestamp())


@pytest.fixture()
def archive_db(tmp_path):
    """실 아카이브와 같은 스키마의 최소 DB(krx_daily·krx_symbols·krx_days)."""
    path = tmp_path / "kr.sqlite3"
    con = sqlite3.connect(path)
    con.executescript(
        """
        CREATE TABLE krx_daily (
          symbol TEXT NOT NULL, ts INTEGER NOT NULL, open INTEGER NOT NULL, high INTEGER NOT NULL,
          low INTEGER NOT NULL, close INTEGER NOT NULL, volume INTEGER NOT NULL,
          value_krw INTEGER, market_cap INTEGER, PRIMARY KEY (symbol, ts)) WITHOUT ROWID;
        CREATE TABLE krx_symbols (
          symbol TEXT PRIMARY KEY, name TEXT, market TEXT, first_ts INTEGER, last_ts INTEGER,
          days INTEGER) WITHOUT ROWID;
        CREATE TABLE krx_days (
          ts INTEGER NOT NULL, market TEXT NOT NULL, symbols INTEGER NOT NULL,
          fetched_at TEXT NOT NULL, PRIMARY KEY (ts, market)) WITHOUT ROWID;
        CREATE TABLE index_bars (
          code TEXT NOT NULL, timeframe TEXT NOT NULL, ts INTEGER NOT NULL, open INTEGER NOT NULL,
          high INTEGER NOT NULL, low INTEGER NOT NULL, close INTEGER NOT NULL,
          volume INTEGER NOT NULL, PRIMARY KEY (code, timeframe, ts)) WITHOUT ROWID;
        """
    )
    d1, d2 = _ts("20260901"), _ts("20260902")
    con.executemany(
        "INSERT INTO krx_daily VALUES (?,?,?,?,?,?,?,?,?)",
        [
            ("005930", d1, 100, 110, 99, 105, 1000, 105000, 600_000_000_000),
            ("060310", d1, 10, 12, 9, 11, 500, None, None),
            ("005930", d2, 105, 112, 104, 111, 900, 99900, 620_000_000_000),
        ],
    )
    con.executemany(
        "INSERT INTO krx_symbols VALUES (?,?,?,?,?,?)",
        [
            ("005930", "삼성전자", "KOSPI", d1, d2, 2),
            ("060310", "3S", "KOSDAQ", d1, d1, 1),
        ],
    )
    con.executemany(
        "INSERT INTO krx_days VALUES (?,?,?,?)",
        [
            (d1, "KOSPI", 1, "2026-09-02T07:29:48+00:00"),
            (d1, "KOSDAQ", 1, "2026-09-02T07:29:46+00:00"),
            (d2, "KOSPI", 0, "2026-09-02T07:29:49+00:00"),
        ],
    )
    con.executemany(
        "INSERT INTO index_bars VALUES (?,?,?,?,?,?,?,?)",
        [
            ("U001", "1d", d1, 661358, 682010, 654776, 682002, 364253800),
            ("U001", "1d", d2, 678429, 685735, 673247, 683580, 273599900),
        ],
    )
    con.commit()
    con.close()
    return path


def test_archive_cross_section_reads_krx_daily_verbatim(archive_db):
    source = ArchiveDailySource(archive_db)
    try:
        rows = source.by_ticker("20260901", "KR")
    finally:
        source.close()

    assert set(rows) == {"005930", "060310"}
    assert rows["005930"].turnover_krw == 105000.0
    assert rows["005930"].market_cap_krw == 600_000_000_000.0
    # 결손 시총/거래대금은 0 이 아니라 NaN.
    assert rows["060310"].market_cap_krw != rows["060310"].market_cap_krw


def test_archive_cross_section_respects_the_submarket_filter(archive_db):
    source = ArchiveDailySource(archive_db)
    try:
        assert set(source.by_ticker("20260901", "KOSPI")) == {"005930"}
        assert set(source.by_ticker("20260901", "KOSDAQ")) == {"060310"}
        # 상장 창(first_ts/last_ts) 밖 종목은 조회 대상에서 빠진다.
        assert set(source.by_ticker("20260902", "KR")) == {"005930"}
    finally:
        source.close()


def test_archive_coverage_ignores_zero_row_markers(archive_db):
    """symbols=0 마커는 휴장 증거가 아니다(실측: 발행 전 수집이면 0 으로 남는다)."""
    source = ArchiveDailySource(archive_db)
    try:
        coverage = source.coverage()
    finally:
        source.close()

    assert coverage.asof == "20260901"
    assert coverage.fetched_at == "2026-09-02T07:29:48+00:00"


def test_archive_missing_file_raises_unavailable(tmp_path):
    source = ArchiveDailySource(tmp_path / "absent.sqlite3")

    with pytest.raises(ArchiveUnavailable):
        source.by_ticker("20260901", "KR")


def test_archive_rejects_unknown_market():
    with pytest.raises(ValueError):
        submarkets_for("US")


@needs_archive_package
def test_archive_index_history_unscales_the_integer_index(archive_db):
    """index_bars 는 x100 정수(INDEX_SCALE)다 — 되돌리지 않으면 지수가 100배로 회귀에 들어간다."""
    source = ArchiveDailySource(archive_db)
    try:
        bars = source.index_history("20260901", "20260902", "1001")  # KRX 표기 → U001
    finally:
        source.close()

    assert [b.date for b in bars] == ["20260901", "20260902"]
    assert bars[0].close == pytest.approx(6820.02)
    assert bars[1].high == pytest.approx(6857.35)
    assert bars[1].volume == 273599900.0


def test_archive_index_history_rejects_unknown_index_ticker(archive_db):
    source = ArchiveDailySource(archive_db)
    try:
        with pytest.raises(ValueError):
            source.index_history("20260901", "20260902", "9999")
    finally:
        source.close()


def test_the_archive_package_is_looked_for_only_at_the_root(tmp_path):
    """아카이브 패키지 자리는 ``orca_root()`` 하나 — 없으면 다른 곳을 찾지 않고 그 자리를 이름 댄다."""
    with pytest.raises(ArchivePackageMissing, match="marketdata"):
        _import_market_query(tmp_path)


def test_an_archive_package_imported_from_elsewhere_is_refused(tmp_path, monkeypatch):
    """같은 이름의 다른 ``marketdata`` 가 먼저 올라와 있으면 그것을 조용히 쓰지 않는다."""
    (tmp_path / "marketdata").mkdir()
    (tmp_path / "marketdata" / "__init__.py").write_text("", encoding="utf-8")
    elsewhere = types.ModuleType("marketdata")
    elsewhere.__file__ = str(tmp_path / "elsewhere" / "marketdata" / "__init__.py")
    monkeypatch.setitem(sys.modules, "marketdata", elsewhere)
    monkeypatch.setattr(sys, "path", list(sys.path))

    with pytest.raises(ArchivePackageMissing, match="imported from"):
        _import_market_query(tmp_path)


@pytest.mark.parametrize(
    "read",
    [
        lambda source: source.index_history("20260901", "20260902", "1001"),
        lambda source: source.history("20260901", "20260902", "005930"),
    ],
    ids=["index_history", "history"],
)
def test_reads_without_the_archive_package_are_unavailable(archive_db, tmp_path, monkeypatch, read):
    """패키지가 없으면 ``ArchiveUnavailable`` — 파일이 없을 때와 같은 사실(읽을 아카이브가 없다)이라
    소비자(``_default_history``)의 KIS 보충·오류 경로가 그대로 탄다."""
    monkeypatch.setattr(archive_bar_source, "orca_root", lambda: tmp_path / "no-orca")
    source = ArchiveDailySource(archive_db)
    try:
        with pytest.raises(ArchiveUnavailable, match="archive package not found"):
            read(source)
    finally:
        source.close()


def test_archive_close_releases_connections_opened_by_other_threads(archive_db):
    """close() 는 **전 스레드**의 커넥션을 닫는다(S8-e — 구 구현은 호출 스레드 것만 닫아 누수).

    RS/factor 의 history fetch 는 8워커로 돌아 워커마다 커넥션이 열린다. 그 핸들을
    ``configure_daily_source`` 가 폐기할 때 워커 커넥션이 남으면 프로세스 수명 내내 파일 핸들이
    쌓인다.
    """
    import sqlite3 as _sqlite3
    import threading as _threading

    source = ArchiveDailySource(archive_db)

    def worker() -> None:
        source.by_ticker("20260902", "KOSPI")

    threads = [_threading.Thread(target=worker) for _ in range(3)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()

    opened = list(source._open_connections)
    assert len(opened) == 3  # 워커별 커넥션

    source.close()

    assert source._open_connections == []
    for con in opened:
        with pytest.raises(_sqlite3.ProgrammingError):
            con.execute("SELECT 1")  # 닫힌 커넥션
