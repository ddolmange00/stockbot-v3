"""로컬 봉 아카이브 = KR 일봉의 **2차 소스**(네트워크 0·읽기 전용·로그인 없음).

1차는 KRX Open API(``krx_openapi_client``)다. 이 모듈은 그것이 실패하거나(키 부재·HTTP 오류·
아직 미발행) 오프라인일 때 **같은 값**을 로컬에서 읽는다. 아카이브의 ``krx_daily`` 표는 애초에
**같은 Open API 응답을 그대로 적재한 정본 패널**이라(``marketdata/collect_krx.py`` 가 이 저장소의
``parse_stock_daily`` 를 호출해 수집), 1차·2차가 서로 다른 계산을 하지 않는다.

무엇을 어디서 읽는가(2026-09-03 read-only 실측):

* 횡단면(``by_ticker``) = ``krx_daily``(symbol·ts PK · 3,677종목 · 2010-01-04~2026-09-02 ·
  9,208,609행). 시총(``market_cap``)·거래대금(``value_krw``)이 **행에 직접** 있어 가공이 없다.
* 종목 시계열(``history``) = ``bars``(1d, 수정주가) — :class:`ArchiveBarSource` 의 기존 seam 을
  그대로 쓴다(재구현 금지). 수정계수·정지일 규율은 그 모듈이 소유한다.
* 수집 커버리지(``coverage_asof``) = ``krx_days``(날짜·시장별 수집 마커).

성능(실측): ``WHERE ts=?`` 전수 스캔은 2.9s(warm)~26s(cold)다 — ``krx_daily`` 는
``WITHOUT ROWID`` PK ``(symbol, ts)`` 뿐이고 ts 인덱스가 없기 때문이다. 그래서 이 모듈은
``krx_symbols`` 로 그날 상장돼 있던 후보를 먼저 뽑고(0.04s) 종목별 PK 탐색으로 조립한다
(**0.57s**/2,765종목). 아카이브는 다른 프로젝트의 자산이라 인덱스를 추가하지 않는다(읽기 전용).

정직성 경계 두 가지:

1. **stale 이 기본이다.** 아카이브는 수동 EOD 배치라 당일 장중 데이터가 없다. 그래서 이 소스가
   낸 스냅샷은 ``LOCAL_ARCHIVE`` provenance + ``coverage_asof`` 와 함께만 소비돼야 한다
   (``krx_ohlcv.fetch_ohlcv_by_ticker_with_source``).
2. **빈 결과를 휴장으로 승격하지 않는다.** 미수집일과 휴장일은 이 표에서 구분되지 않는다
   (실측: 2026-09-02 는 ``krx_days`` 에 symbols=0 마커가 있는데 같은 날짜를 Open API 는 943+1,822행
   으로 준다 — 수집 시점이 발행보다 일렀을 뿐이다). 휴장 판정은 캘린더(XKRX)의 일이고, 여기서는
   "행이 없다"만 말한다.
"""
from __future__ import annotations

import sqlite3
import threading
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path

from stockbot.markets.kr.calendar.market_session import KST as _KST
from stockbot.markets.kr.sources.krx_ohlcv import OhlcvSnapshotRow
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.paths import orca_root
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

# 아카이브는 stockbot 밖(형제 프로젝트 orca)에 있다 — 그 위치는 ``paths.orca_root`` 하나가 정한다.
DEFAULT_ARCHIVE_DB = orca_root() / "data" / "bars" / "kr.sqlite3"

# 상위 market → 아카이브 ``krx_symbols.market`` 값(실측: KOSPI 1,248 · KOSDAQ 2,429).
_SUBMARKETS: dict[str, tuple[str, ...]] = {
    "KR": ("KOSPI", "KOSDAQ"),
    "KOSPI": ("KOSPI",),
    "KOSDAQ": ("KOSDAQ",),
}

# 지수 코드 매핑 — 소비자(krx_factor_provider)는 KRX 표기(1001/2001)를 쓰고 아카이브는 CREON
# 표기(U001/U201)를 쓴다. 실측 커버리지: U001 12,386봉(1980-01-04~2026-09-01) · U201 7,405봉.
_INDEX_CODES: dict[str, str] = {
    "1001": "U001", "2001": "U201", "U001": "U001", "U201": "U201",
}


class ArchiveUnavailable(RuntimeError):
    """아카이브 파일이 없거나 열 수 없다(경로·권한·스키마). 빈 결과로 강등하지 않는다."""


@dataclass(frozen=True)
class ArchiveCoverage:
    """아카이브가 실제로 데이터를 가진 최신 거래일과 그 수집 시각."""

    asof: str | None        # YYYYMMDD — 행이 1건 이상 있는 최신 날짜
    fetched_at: str | None  # 그 날짜의 수집 시각(ISO, krx_days)


def _index_scale() -> int:
    """아카이브의 지수 정수 스케일(``INDEX_SCALE`` = 100 실측). 패키지 경로는 archive 쪽 소유.

    패키지가 없으면 :class:`ArchiveUnavailable` — 파일이 없을 때와 같은 사실이다(읽을 아카이브가 없다).
    """
    from stockbot.learning.measurement.archive_bar_source import (
        ArchivePackageMissing,
        _import_market_query,
    )

    try:
        _import_market_query()  # orca 를 sys.path 에 넣는 부작용을 한 곳에서만 소유한다
    except ArchivePackageMissing as exc:
        raise ArchiveUnavailable(str(exc)) from exc
    from marketdata.store import INDEX_SCALE

    return INDEX_SCALE


def _to_ts(yyyymmdd: str) -> int:
    return int(datetime.strptime(yyyymmdd, "%Y%m%d").replace(tzinfo=_KST).timestamp())


def _to_yyyymmdd(ts: int) -> str:
    return datetime.fromtimestamp(ts, _KST).strftime("%Y%m%d")


def submarkets_for(market: str) -> tuple[str, ...]:
    """상위 market 라벨 → 아카이브 하위시장. 모르는 라벨은 조용히 넘기지 않고 ValueError."""
    subs = _SUBMARKETS.get(market)
    if subs is None:
        raise ValueError(
            f"archive_daily_source: unsupported market {market!r} (supported: {sorted(_SUBMARKETS)})"
        )
    return subs


class ArchiveDailySource:
    """읽기 전용 아카이브 어댑터 — 횡단면(krx_daily)·시계열(bars 1d)·커버리지(krx_days).

    스레드 안전: RS/factor 의 history fetch 는 ``fetch_symbols_concurrent`` 가 8스레드로 돌린다.
    sqlite3 커넥션은 스레드 간 공유가 금지되므로 **스레드별 커넥션**을 연다(``threading.local``).
    다만 **소유는 인스턴스**라 :meth:`close` 는 그동안 열린 전 스레드의 커넥션을 닫는다(S8-e).
    """

    def __init__(self, db_path: str | Path | None = None) -> None:
        self._db_path = Path(db_path) if db_path is not None else DEFAULT_ARCHIVE_DB
        self._local = threading.local()
        self._lock = threading.Lock()
        self._coverage: ArchiveCoverage | None = None
        # 자원 원장 전용 lock — ``coverage()`` 가 ``self._lock`` 을 쥔 채 ``_con()`` 을 부르므로
        # 같은 lock 을 재사용하면 커넥션 최초 생성에서 자기교착이 난다(non-reentrant Lock).
        self._resources_lock = threading.Lock()
        # 열린 자원 원장(스레드별로 만들어지지만 소유는 이 인스턴스). ``close()`` 가 **전 스레드**
        # 것을 닫기 위해 필요하다 — 구 구현은 호출 스레드 것만 닫아, RS/factor 의 8워커가 연
        # 커넥션이 프로세스가 죽을 때까지 남았다(파일 핸들 누수 · quant S3).
        self._open_connections: list[sqlite3.Connection] = []
        self._open_bar_sources: list[object] = []

    @property
    def db_path(self) -> Path:
        return self._db_path

    # ── 연결 ────────────────────────────────────────────────────────────────
    def _con(self) -> sqlite3.Connection:
        con = getattr(self._local, "con", None)
        if con is not None:
            return con
        if not self._db_path.exists():
            raise ArchiveUnavailable(f"KR bar archive not found: {self._db_path}")
        try:
            # ``mode=ro`` — 아카이브는 다른 프로젝트의 정본이라 이 프로세스는 절대 쓰지 않는다.
            con = sqlite3.connect(f"file:{self._db_path.as_posix()}?mode=ro", uri=True)
        except sqlite3.Error as exc:
            raise ArchiveUnavailable(f"KR bar archive open failed: {type(exc).__name__}") from exc
        self._local.con = con
        with self._resources_lock:
            self._open_connections.append(con)
        return con

    def close(self) -> None:
        """이 핸들이 연 **모든 스레드의** 커넥션을 닫는다(누수 금지 · S8-e).

        sqlite3 커넥션은 스레드 간 *사용*이 금지될 뿐 ``close()`` 는 다른 스레드에서도 안전하다
        (``check_same_thread`` 는 실행 시점 검사이고 close 는 자원 해제다). 구 구현은 호출 스레드
        것만 닫아, ``configure_daily_source`` 가 경로를 바꿔 핸들을 폐기할 때 워커 스레드들이 연
        커넥션이 그대로 남았다 — 재구성이 잦은 테스트·장기 프로세스에서 파일 핸들이 쌓인다.
        """
        with self._resources_lock:
            connections, self._open_connections = self._open_connections, []
            sources, self._open_bar_sources = self._open_bar_sources, []
        for con in connections:
            try:
                con.close()
            except sqlite3.Error:  # 이미 닫혔거나 스레드가 죽은 커넥션 — 나머지를 계속 닫는다
                log.debug("archive connection close failed", exc_info=True)
        for source in sources:
            try:
                source.close()  # type: ignore[attr-defined]
            except Exception:
                log.debug("archive bar source close failed", exc_info=True)
        self._local.con = None
        self._local.bar_source = None

    # ── 커버리지 ────────────────────────────────────────────────────────────
    def coverage(self, *, refresh: bool = False) -> ArchiveCoverage:
        """행이 존재하는 최신 날짜(asof)와 그 수집 시각. 프로세스당 1회 조회 후 캐시.

        ``krx_days.symbols > 0`` 인 최신 날짜를 쓴다 — symbols=0 마커는 휴장일 수도, 발행 전에
        수집한 날일 수도 있어(모듈 docstring 실측) 커버리지 끝으로 세지 않는다.
        """
        with self._lock:
            if self._coverage is not None and not refresh:
                return self._coverage
            row = self._con().execute(
                "SELECT ts, MAX(fetched_at) FROM krx_days WHERE symbols > 0 "
                "GROUP BY ts ORDER BY ts DESC LIMIT 1"
            ).fetchone()
            coverage = (
                ArchiveCoverage(asof=_to_yyyymmdd(row[0]), fetched_at=row[1])
                if row is not None
                else ArchiveCoverage(asof=None, fetched_at=None)
            )
            self._coverage = coverage
            return coverage

    def coverage_asof(self) -> str | None:
        return self.coverage().asof

    # ── 횡단면 ──────────────────────────────────────────────────────────────
    def by_ticker(self, date: str, market: str) -> dict[str, OhlcvSnapshotRow]:
        """전 종목 1일치 스냅샷 → ``{6자리티커: OhlcvSnapshotRow}`` (**미수정 원주가**).

        ``market`` = ``KOSPI``/``KOSDAQ``/``KR``(둘 병합). 값은 Open API 정본 그대로이며 시총·
        거래대금도 재계산하지 않는다. 행이 없으면 ``{}`` 를 낸다 — 그것이 휴장인지 미수집인지는
        이 계층이 판정하지 않는다(호출자가 캘린더로 판정).

        ⚠️ 시장 귀속은 ``krx_symbols.market`` = **최초 관측 시장**이다(``upsert_krx_day`` 의
        ON CONFLICT 가 market 을 갱신하지 않는다 — 실측). 이관 종목(코스닥→코스피)은 과거 날짜에도
        현재가 아닌 최초 시장으로 분류된다. KR 병합 소비자(캐시·breadth·RS)는 두 시장을 합치므로
        영향이 없고, 시장별 분리 소비가 생기면 그때 정본 이관 이력이 필요하다.
        """
        subs = submarkets_for(market)
        ts = _to_ts(date)
        con = self._con()
        placeholders = ",".join("?" * len(subs))
        symbols = [
            row[0]
            for row in con.execute(
                f"SELECT symbol FROM krx_symbols WHERE market IN ({placeholders}) "
                "AND first_ts <= ? AND last_ts >= ?",
                (*subs, ts, ts),
            )
        ]
        if not symbols:
            return {}
        out: dict[str, OhlcvSnapshotRow] = {}
        cur = con.cursor()
        for symbol in symbols:
            row = cur.execute(
                "SELECT open, high, low, close, volume, value_krw, market_cap "
                "FROM krx_daily WHERE symbol = ? AND ts = ?",
                (symbol, ts),
            ).fetchone()
            if row is None:
                continue
            open_, high, low, close, volume, value_krw, market_cap = row
            out[symbol] = OhlcvSnapshotRow(
                ticker=symbol,
                open=float(open_),
                high=float(high),
                low=float(low),
                close=float(close),
                volume=float(volume),
                # 결손은 **0 이 아니라 NaN** 이다(0 은 '시총 0원'이라는 거짓 사실이 된다).
                market_cap_krw=float(market_cap) if market_cap is not None else float("nan"),
                turnover_krw=float(value_krw) if value_krw is not None else float("nan"),
            )
        return out

    # ── 지수 ────────────────────────────────────────────────────────────────
    def index_history(self, start: str, end: str, index_ticker: str) -> tuple[DailyBar, ...]:
        """지수 일봉(오래된→최신) — ``index_bars``(정수 x100 스케일)를 실수로 되돌려 낸다.

        스케일 상수는 아카이브 소유(``marketdata.store.INDEX_SCALE``)를 그대로 import 한다 —
        여기서 100 을 리터럴로 다시 쓰면 그 규약이 바뀔 때 조용히 어긋난다.
        거래량은 지수 거래량이라 스케일이 없다(그대로 float).
        """
        code = _INDEX_CODES.get(index_ticker)
        if code is None:
            raise ValueError(
                f"archive_daily_source: unknown index ticker {index_ticker!r} "
                f"(supported: {sorted(_INDEX_CODES)})"
            )
        scale = float(_index_scale())
        rows = self._con().execute(
            "SELECT ts, open, high, low, close, volume FROM index_bars "
            "WHERE code = ? AND timeframe = '1d' AND ts >= ? AND ts <= ? ORDER BY ts",
            (code, _to_ts(start), _to_ts(end)),
        ).fetchall()
        return tuple(
            DailyBar(
                date=_to_yyyymmdd(ts),
                open=open_ / scale, high=high / scale, low=low / scale, close=close / scale,
                volume=float(volume),
            )
            for ts, open_, high, low, close, volume in rows
        )

    # ── 시계열 ──────────────────────────────────────────────────────────────
    def history(self, start: str, end: str, ticker: str) -> tuple[DailyBar, ...]:
        """1종목 기간 일봉(오래된→최신, **수정주가**) — ``ArchiveBarSource.history_fn`` 재사용.

        수정계수 적용·정지일 보존 규율은 그 모듈이 이미 소유하므로 여기서 다시 구현하지 않는다.
        """
        source = getattr(self._local, "bar_source", None)
        if source is None:
            if not self._db_path.exists():
                raise ArchiveUnavailable(f"KR bar archive not found: {self._db_path}")
            from stockbot.learning.measurement.archive_bar_source import (
                ArchiveBarSource,
                ArchivePackageMissing,
            )

            try:
                source = ArchiveBarSource(str(self._db_path))
            except ArchivePackageMissing as exc:
                raise ArchiveUnavailable(str(exc)) from exc
            self._local.bar_source = source
            with self._resources_lock:
                self._open_bar_sources.append(source)
        return source.history_fn(start, end, ticker)


__all__ = [
    "DEFAULT_ARCHIVE_DB",
    "ArchiveCoverage",
    "ArchiveDailySource",
    "ArchiveUnavailable",
    "submarkets_for",
]
