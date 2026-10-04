"""ArchiveBarSource — 로컬 봉 아카이브를 replay 의 데이터 소스로 꽂는 어댑터.

``historical_replay`` 는 이미 세 개의 주입점(``by_ticker_fn`` / ``history_fn`` /
``calendar_fn``)으로 데이터 소스를 갈아끼울 수 있게 설계돼 있다. 라이브 경로는 그 자리에
pykrx 네트워크 호출을 넣는다. 이 모듈은 **같은 자리에 로컬 SQLite 아카이브를 넣는다** —
provider·스캐너·룩어헤드 가드는 한 줄도 바뀌지 않는다(원칙 D: 재구현이 아니라 배선).

바꿔서 얻는 것:

* **속도** — 날짜당 수천 종목을 네트워크로 받지 않는다(실측: 횡단면 1일 = 로컬 수 ms).
* **깊이** — pykrx 는 최근 구간만 실용적인데 아카이브는 1980년까지 있다.
* **생존편향 제거** — 2010년 이후는 KRX 일별 횡단면이라 **그날 상장돼 있었으면 지금
  폐지됐어도 나온다**(912종목). pykrx 의 현재 상장 목록으로는 애초에 볼 수 없다.
* **오프라인** — KRX 로그인이 필요 없다.

두 가지 규율을 이 경계에서 진다:

1. **거래정지일 제외(횡단면만).** 아카이브는 무거래일의 O/H/L 을 종가로 채워 두므로
   **가격만 보면 정상으로 보인다.** "그날 살 수 있었던 종목"을 묻는 횡단면에서는 반드시
   빼야 스캐너가 체결 불가 종목을 후보로 올리지 않는다. 반대로 **history 에서는 빼지
   않는다** — 정지일을 지우면 20일 이동평균 창이 조용히 늘어난다.
2. **수정주가.** ``history_fn`` 의 라이브 구현(``fetch_ohlcv_history``)이 수정주가를 내므로
   여기서도 수정주가를 낸다. 횡단면은 반대로 **원주가**다 — 한 날짜 스냅샷에 계수를
   적용하면 그 시점에 알 수 없던 미래 분할이 반영되어 그날 실제 호가와 달라진다.

룩어헤드 차단은 이 모듈의 책임이 **아니다**. ``historical_replay`` 의 2중 배리어(as-of
구성 + ``_guard_*_fn`` 의 D 이상 행 제거)가 이 fn 들을 감싼 채로 걸린다 — 여기서 또 막으면
이중 관리가 되고, 어느 쪽이 진짜 게이트인지 흐려진다.
"""
from __future__ import annotations

import sys
from datetime import datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.paths import orca_root

_KST = ZoneInfo("Asia/Seoul")
# 아카이브 종목코드 접두(CREON 계열). 스캐너·KIS 는 6자리 순수 코드를 쓰므로 경계에서 벗긴다.
_PREFIX = "A"
# KR 전체 유니버스 = 두 하위시장. 아카이브 ``symbols.market`` 실측값(2026-09-03 read-only probe:
# markets() == ['KOSDAQ', 'KOSPI', 'US']) 이며 pykrx 표기와 같아 소비자 코드가 그대로 붙는다.
KR_SUBMARKETS = ("KOSPI", "KOSDAQ")
# as_of 후방 탐색 창(캘린더 일). 최장 연휴 + 수집 지연을 덮는다.
_AS_OF_LOOKBACK_DAYS = 400


class ArchivePackageMissing(RuntimeError):
    """아카이브 패키지(``marketdata``)가 정해진 자리에 없거나, 같은 이름의 다른 패키지가 import 됐다."""


def _import_market_query(root: Path | None = None) -> Any:
    """아카이브 패키지는 stockbot 밖(별도 프로젝트)에 있다 — ``root``(기본 :func:`orca_root`) 의
    ``marketdata`` 만 import 한다.

    그 자리에 없으면 다른 곳을 찾지 않고 :class:`ArchivePackageMissing` 를 낸다. 이미 다른 경로의
    ``marketdata`` 가 import 돼 있으면(``sys.path`` 의 다른 항목·먼저 올라온 모듈) 그것을 조용히 쓰지
    않고 같은 오류를 낸다.
    """
    root = orca_root() if root is None else root
    package = root / "marketdata"
    if not (package / "__init__.py").is_file():
        raise ArchivePackageMissing(
            f"KR bar archive package not found at {package} "
            "(the repository root's parent; a worktree or a checkout elsewhere has none)"
        )
    if str(root) not in sys.path:
        sys.path.insert(0, str(root))
    import marketdata

    origin = getattr(marketdata, "__file__", None)
    if origin is None or Path(origin).resolve().parent != package.resolve():
        raise ArchivePackageMissing(f"'marketdata' was imported from {origin}, not {package}")
    from marketdata.query import MarketQuery

    return MarketQuery


def _to_ts(yyyymmdd: str) -> int:
    return int(datetime.strptime(yyyymmdd, "%Y%m%d").replace(tzinfo=_KST).timestamp())


def _to_yyyymmdd(ts: int) -> str:
    return datetime.fromtimestamp(ts, _KST).strftime("%Y%m%d")


class ArchiveEmptyError(RuntimeError):
    """아카이브에 KR 횡단면이 전혀 없다 = 측정 불가(빈 결과를 '기회 없음'으로 위장 금지)."""


class ArchiveBarSource:
    """아카이브를 읽어 replay 주입점 세 개를 제공한다. 읽기 전용.

        src = ArchiveBarSource(r"C:/Users/ddolm/orca/data/bars/kr.sqlite3")
        replay_dates(dates, out, **src.seams())
    """

    def __init__(
        self,
        db_path: str | Path | None = None,
        *,
        instrument: str | None = "ST",
        query: Any | None = None,
    ) -> None:
        # ``query`` 는 무네트워크·무DB 테스트 주입점이다(fake MarketQuery). 운영 경로는 db_path 만
        # 준다 — 두 인자를 다 비우면 소스 없이 조용히 도는 객체가 되므로 fail-closed.
        if query is None:
            if db_path is None:
                raise ValueError("ArchiveBarSource: db_path 또는 query 중 하나는 필수")
            MarketQuery = _import_market_query()
            query = MarketQuery(db_path)
        self._db_path = str(db_path) if db_path is not None else "<injected-query>"
        self._as_of: str | None = None
        self._q = query
        # 기본값이 "ST"(주식)인 이유: 아카이브에는 ETF·ETN·리츠가 함께 있고(1,590종목),
        # 주식 스캐너 유니버스에 ETN 이 섞이면 그건 버그다. ETF 백테스트를 하려면 None.
        self._instrument = instrument
        self._history_cache: dict[tuple[str, str, str], tuple[DailyBar, ...]] = {}

    def close(self) -> None:
        self._q.close()

    def __enter__(self) -> ArchiveBarSource:
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()

    # ── 주입점 ──────────────────────────────────────────────────────────────
    def by_ticker_fn(self, date: str, market: str) -> dict[str, Any]:
        """전 종목 1일치 스냅샷 → ``{6자리티커: OhlcvSnapshotRow}``.

        ``market`` 은 pykrx 표기의 하위시장(``KOSPI``/``KOSDAQ``)이다 — 상위 ``KR`` 은
        provider 가 이미 두 번 나눠 부른다.
        """
        from stockbot.markets.kr.sources.krx_ohlcv import OhlcvSnapshotRow

        rows = self._q.cross_section(
            _to_ts(date), market=market, instrument=self._instrument, tradable_only=True
        )
        out: dict[str, Any] = {}
        for r in rows:
            sym = str(r["symbol"])
            ticker = sym[1:] if sym.startswith(_PREFIX) else sym
            cap = r["market_cap"]
            turnover = r["turnover"]
            out[ticker] = OhlcvSnapshotRow(
                ticker=ticker,
                open=float(r["open"]),
                high=float(r["high"]),
                low=float(r["low"]),
                close=float(r["close"]),
                volume=float(r["volume"]),
                # 시총·거래대금이 없는 날은 **날조하지 않고** NaN 으로 낸다. 소비자는 이미
                # isfinite 로 거르게 돼 있다(krx_ohlcv 계약) — 0 을 넣으면 '시총 0원'이 된다.
                market_cap_krw=float(cap) if cap is not None else float("nan"),
                turnover_krw=float(turnover) if turnover is not None else float("nan"),
            )
        return out

    def history_fn(self, start: str, end: str, ticker: str) -> tuple[DailyBar, ...]:
        """1종목 기간 일봉 → ``tuple[DailyBar]`` (시간순, **수정주가**).

        정지일을 빼지 않는다 — 지표의 창 길이가 조용히 달라지는 쪽이 더 위험하다.
        """
        key = (ticker, start, end)
        hit = self._history_cache.get(key)
        if hit is not None:
            return hit
        sym = ticker if ticker.startswith(_PREFIX) else _PREFIX + ticker
        bars = self._q.bars(
            sym, "1d",
            start_ts=_to_ts(start),
            # 아카이브 조회는 ``end_ts`` 를 **미포함**으로 다루므로 하루를 더한다.
            # 라이브 pykrx 는 end 를 포함하니 여기서 맞추지 않으면 마지막 봉이 빠진다.
            end_ts=_to_ts(end) + 86400,
            adjusted=True,
        )
        out = tuple(
            DailyBar(
                date=_to_yyyymmdd(b.ts),
                open=float(b.open), high=float(b.high), low=float(b.low),
                close=float(b.close), volume=float(b.volume),
            )
            for b in bars
        )
        self._history_cache[key] = out
        return out

    def calendar_fn(self, start: str, end: str) -> list[str]:
        """거래일(YYYYMMDD 오름차순). KOSPI 지수 산출일 = 시장 개장일.

        라이브와 같은 정의다 — 개별 종목 일봉으로 만들면 그 종목이 정지된 날이 캘린더에서
        통째로 빠진다.
        """
        return [_to_yyyymmdd(ts) for ts in self._q.trading_days(_to_ts(start), _to_ts(end))]

    def seams(self) -> dict[str, Any]:
        """``replay_dates`` / ``replay_date`` 에 그대로 펼쳐 넣는 주입점 묶음."""
        return {
            "by_ticker_fn": self.by_ticker_fn,
            "history_fn": self.history_fn,
            "calendar_fn": self.calendar_fn,
        }

    # ── as-of / provenance ─────────────────────────────────────────────────
    def as_of(self, *, now: datetime | None = None) -> str:
        """아카이브가 **실제로 채워져 있는** 마지막 KR 거래일(YYYYMMDD).

        정의를 지수 캘린더 하나로만 두지 않는다: ``index_bars`` 가 종목 횡단면보다 하루 먼저
        들어오는 순간이 있어(수집 순서) 그 날을 as-of 로 부르면 "데이터가 있다"고 거짓말한다.
        그래서 캘린더를 뒤에서부터 훑되 **횡단면에 종목이 실재하는 첫 날**을 채택한다.
        (2026-09-03 read-only probe: 1d coverage.last_ts=20260902 는 US 심볼이 올린 값이고
        KR 횡단면은 20260901 이 마지막 — 캘린더+횡단면 대조가 이 함정을 잡는다.)

        측정 도구는 이 값으로 **forward 지평 미도래(PENDING)** 를 판정한다 — 아카이브에 없는
        미래를 "기회 없음(0)" 으로 강등하지 않기 위해서다.
        """
        if self._as_of is not None:
            return self._as_of
        end = (now or datetime.now(_KST)).astimezone(_KST)
        start = end - timedelta(days=_AS_OF_LOOKBACK_DAYS)
        days = self._q.trading_days(int(start.timestamp()), int(end.timestamp()))
        for ts in reversed(days):
            if any(
                self._q.cross_section(
                    ts, market=m, instrument=self._instrument, tradable_only=True
                )
                for m in KR_SUBMARKETS
            ):
                self._as_of = _to_yyyymmdd(ts)
                return self._as_of
        raise ArchiveEmptyError(
            f"아카이브에 최근 {_AS_OF_LOOKBACK_DAYS}일 KR 횡단면이 없다: {self._db_path}"
        )

    def provenance(self, *, now: datetime | None = None) -> dict[str, Any]:
        """산출물 JSON 에 각인할 데이터 출처·기준 (정직성 각인, DK-18 S8-c).

        as-of 와 **가격 기준**을 함께 남기는 이유: 횡단면은 원주가, 시계열은 수정주가라는
        비대칭이 이 소스의 계약이고(모듈 docstring §2), 리포트를 나중에 읽는 사람이 그것을
        모르면 두 축의 수치를 같은 자로 비교한다.
        """
        return {
            "bars_source": "local_archive_sqlite",
            "archive_path": self._db_path,
            "archive_as_of": self.as_of(now=now),
            "cross_section_price_basis": "raw",
            "history_price_basis": "adjusted",
            "trading_calendar": "archive_index_bars(U001 KOSPI)",
            "krx_mdc": "removed(DK-18 S8-c) — 로그인 세션·pykrx 경로 없음",
        }
