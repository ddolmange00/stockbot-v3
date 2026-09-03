"""per-date 전시장 OHLCV 캐시 — RS/factor 의 per-symbol history 를 per-symbol fetch 없이 뒷받침.

문제: RS/factor 는 각 종목의 ~252-420 완료 일봉 종가가 필요하다. 이를 per-symbol 로 뽑으면
(top_n=500 → 500 콜) 180초 build 예산을 초과하고 소스가 connection 을 reset 한다(2026-07-15 라이브
실측). **같은 종가가 per-DATE 벌크 1 콜**(`krx_ohlcv.fetch_ohlcv_by_ticker` — 이제 KRX Open API
`sto/*_bydd_trd` 1콜/시장, 실패 시 로컬 아카이브)로 있다. 이 모듈은 각 완료 거래일의 전시장
`{ticker: [o,h,l,c,v]}` 스냅샷을 **날짜별 파일**로 캐시해, 한 종목의 history series 를 캐시에서
조립(스캔당 신규 날짜 1 벌크 fetch 만)한다. 백필 N 세션 1회 → 정상 상태 = 1 콜/일.

경계(문서화·quant-reviewer flag F-A): `by_ticker` 벌크 종가는 **UNADJUSTED**(KRX 공식 원주가)로,
adjusted(수정주가) per-symbol 경로와 다르다. ⚠️ RS/factor 의 rating raw_factor 는 candidate_ranker 의 momentum
family 에 **실제 등록된 랭킹 채널**이다(soft-tag·가중0 아님 — owner 2026-07-12 '전부 주입'). 따라서
split/유상 종목의 미수정 series 불연속은 **랭킹을 오염**시킨다(provider docstring 불변식: adjusted 필수).
→ 완화: `history_fetch` 가 KR 일일제한(±30%) 초과 갭을 가진 series 를 **honest omit**(랭킹에서 제외, 오값
주입 금지 — `_has_corporate_action_gap`). catastrophic split/분할은 차단, ≤30% 소규모 권리락은 미포착(잔여).
look-ahead 안전: 완료 세션만 캐시·제공(런타임 anchor=이전 완료세션; warmup CLI 는 당일 미완료 제외).

§14 `krx_index_history` 캐시 원형(load/save·증분 refresh·비거래일 skip-cache)을 전시장 OHLCV 로 확장.
순수 로직(`by_ticker_fetch` 주입) = 무네트워크 TDD, 라이브만 다콜 백필(warmup CLI).
"""
from __future__ import annotations

import threading
import time
from collections.abc import Callable, Sequence
from datetime import datetime, timedelta
from itertools import pairwise
from pathlib import Path

from trade.observe.providers.krx_ohlcv import OhlcvSnapshotRow, fetch_ohlcv_by_ticker
from trade.shared.contracts.daily_bar import DailyBar, daily_bar_issue_values
from trade.shared.market_session import KST as _KST  # O-6: 리터럴 재선언 금지(SSOT)
from trade.shared.utils.atomic_json import JSON_STATE_READ_ERRORS, read_json_or_none, write_json
from trade.shared.utils.file_lock import try_lock_exclusive, unlock
from trade.shared.utils.logging import get_logger

log = get_logger(__name__)

_CACHE_VERSION = 1

# (date, submarket) -> {ticker: OhlcvSnapshotRow}. 기본 = KRX Open API → 로컬 아카이브 체인
# (`krx_ohlcv.fetch_ohlcv_by_ticker`), 테스트는 주입으로 우회.
ByTickerFetch = Callable[[str, str], dict[str, OhlcvSnapshotRow]]


def calendar_dates(end_date: str, cal_days: int) -> list[str]:
    """end_date(YYYYMMDD) 기준 과거 cal_days 일의 YYYYMMDD 목록(오래된→최신).

    거래일 판정은 fetch 계층이 한다: 비거래일(주말·XKRX 휴장)만 빈 스냅샷 → empty 캐시이고,
    미발행/미수집 날짜는 예외(SOURCE_STALE)라 캐시되지 않는다(`krx_ohlcv` 빈 스냅샷 계약).
    """
    end = datetime.strptime(end_date, "%Y%m%d").date()
    return [(end - timedelta(days=n)).strftime("%Y%m%d") for n in range(cal_days, -1, -1)]


# KR 일일 가격제한 = ±30%(2015~). 정상 거래로 인접 완료봉 종가비가 이를 넘는 건 불가능하므로,
# 초과 갭 = 미수정(unadjusted) 벌크 종가의 액면분할/유상증자 등 corporate-action 불연속(F-A). 소버퍼 1%.
#
# ⚠️ 상·하한을 **대칭 ±31%**로 잡는다(2026-08-04 수리 — 구 하한은 ``1/1.31`` = **-23.7%** 였다).
# 구 임계는 **합법 하한가(-30%)를 corporate action 으로 오판**해 그 종목의 series 를 통째로 지웠고,
# 지우는 대상이 정확히 "크게 떨어진 종목"이라 **패자만 표본에서 사라지는 방향성 편향**을 만들었다
# (실측 2026-08-04: 12개월 창에서 66종이 이 오판으로 모멘텀 계산 불가였다). 상한 +31%/하한 -31%는
# 같은 ±30% 제한폭 + 1%p 버퍼의 대칭 표현이다.
_KR_DAILY_LIMIT_UP_RATIO = 1.31    # +31% 초과 = 상한가로 설명 불가
_KR_DAILY_LIMIT_DOWN_RATIO = 0.69  # -31% 초과 하락 = 하한가로 설명 불가


def _has_corporate_action_gap(bars: Sequence[DailyBar]) -> bool:
    """인접 완료봉 종가비가 KR 일일제한(±30%)을 넘으면 True = 미수정 corporate-action 아티팩트.

    RS/factor 는 adjusted(수정주가)를 요구하나(provider docstring 불변식) per-date 벌크는 unadjusted 라,
    split/유상 종목의 series 는 불연속을 갖는다 → 그 종목은 honest omit(랭킹에서 제외, 오값 주입 금지).
    한계(문서화 잔여): 제한폭 이하(≤30%)의 소규모 권리락은 미포착 — catastrophic split/분할만 차단.

    **series 전체를 무효화하고 갭 이후 구간만 살리지 않는 이유**(2026-08-04 재검토): 이 함수의 소비자는
    core 스크린만이 아니라 라이브 스캔의 RS/factor 채널(``krx_rs_provider``·``live_providers``)이다.
    부분 구간을 돌려주면 그쪽이 **더 짧은 기간으로 계산한 값**을 같은 cross-section 에 섞게 되고(기간이
    다른 수익률의 순위 비교), 그 변화는 진입 랭킹에 직접 흘러든다 — 표시 전용인 이 트랙이 주문 경로의
    거동을 바꾸게 되므로 채택하지 않았다. 갭 이후 구간 복원은 소비자별 정책을 나눌 수 있을 때 별도 슬라이스.
    """
    for prev, cur in pairwise(bars):
        if prev.close <= 0:
            continue
        ratio = cur.close / prev.close
        if ratio > _KR_DAILY_LIMIT_UP_RATIO or ratio < _KR_DAILY_LIMIT_DOWN_RATIO:
            return True
    return False


def _row_to_ohlcv(row: OhlcvSnapshotRow) -> list[float] | None:
    """OhlcvSnapshotRow → [o,h,l,c,v] (전값 finite ∧ OHLC>0 ∧ volume>=0). 아니면 None(honest skip).

    parse_ohlcv_history_frame 과 동일한 유효성 게이트(깨진/결손 행 제외 — 날조 금지).
    """
    o, h, low_, c, v = row.open, row.high, row.low, row.close, row.volume
    if daily_bar_issue_values(o, h, low_, c, v) is not None:
        return None
    return [o, h, low_, c, v]


class MarketOhlcvCache:
    """날짜별 전시장 OHLCV 디스크 캐시 + 캐시-백드 per-symbol history_fetch.

    파일 = ``{cache_dir}/{prefix}_{YYYYMMDD}.json`` = ``{"version", "bars": {ticker: [o,h,l,c,v]}}``.
    ``bars`` 비어 있음({}) = **캘린더가 확인한** 비거래일(재fetch 방지). 파일 부재 = 미캐시.

    KR = KOSPI+KOSDAQ 을 한 날짜 스냅샷으로 병합(티커 유일). 한 submarket 이라도 raise 하면 그 날짜는
    캐시하지 않는다(부분-유니버스 영구 결손 방지 — 다음 warm 에서 재시도).
    """

    def __init__(
        self,
        cache_dir: str | Path,
        submarkets: Sequence[str],
        *,
        prefix: str = "KR",
        by_ticker_fetch: ByTickerFetch | None = None,
    ) -> None:
        if not submarkets:
            raise ValueError("submarkets must be non-empty")
        self._dir = Path(cache_dir)
        self._submarkets = tuple(submarkets)
        self._prefix = prefix
        self._fetch: ByTickerFetch = (
            by_ticker_fetch if by_ticker_fetch is not None else fetch_ohlcv_by_ticker
        )
        self._lock = threading.Lock()
        # in-memory 조립 대상: {date: {ticker: [o,h,l,c,v]}}. warm() 이 채운다(디스크→메모리).
        self._mem: dict[str, dict[str, list[float]]] = {}

    def _date_file(self, date: str) -> Path:
        return self._dir / f"{self._prefix}_{date}.json"

    def _load_file(self, date: str) -> dict[str, list[float]] | None:
        """디스크 캐시 읽기 → {ticker: [o,h,l,c,v]}(빈 dict = 비거래일). 미캐시 → None."""
        try:
            payload = read_json_or_none(self._date_file(date))
        except JSON_STATE_READ_ERRORS as exc:
            log.warning(
                "market_ohlcv_cache_corrupt",
                extra={"date": date, "reason": type(exc).__name__},
            )
            return None
        if payload is None:
            return None
        if not isinstance(payload, dict) or payload.get("version") != _CACHE_VERSION:
            log.warning("market_ohlcv_cache_invalid_envelope", extra={"date": date})
            return None
        bars = payload.get("bars")
        if not isinstance(bars, dict):
            log.warning("market_ohlcv_cache_invalid_bars", extra={"date": date})
            return None
        validated: dict[str, list[float]] = {}
        for ticker, row in bars.items():
            if (
                not isinstance(ticker, str)
                or not ticker
                or not isinstance(row, list)
                or len(row) != 5
                or any(
                    isinstance(value, bool) or not isinstance(value, (int, float))
                    for value in row
                )
            ):
                log.warning(
                    "market_ohlcv_cache_invalid_row",
                    extra={"date": date, "ticker": str(ticker)[:20]},
                )
                return None
            values = [float(value) for value in row]
            if daily_bar_issue_values(*values) is not None:
                log.warning(
                    "market_ohlcv_cache_invalid_row",
                    extra={"date": date, "ticker": ticker},
                )
                return None
            validated[ticker] = values
        return validated

    def _fetch_and_store(
        self, date: str, *, overwrite: bool = False
    ) -> dict[str, list[float]] | None:
        """한 날짜 전 submarket 벌크 fetch·병합·검증 → 저장. 실패/부분유니버스 → None(미캐시 유지)."""
        merged: dict[str, list[float]] = {}
        sub_empty: list[bool] = []
        for sub in self._submarkets:
            try:
                snap = self._fetch(date, sub)
            # network / API / 아카이브 / SOURCE_STALE(미발행일) — 부분 캐시 금지(다음 warm 재시도).
            # 특히 `KrxDailySourceUnavailable` 은 "그날을 아직 아무도 못 준다"는 뜻이라 빈 캐시로
            # 굳히면 안 된다 — 여기서 None 을 내면 파일이 안 생기고 다음 warm 이 다시 시도한다.
            except Exception as exc:
                log.warning(
                    "market_ohlcv_cache_fetch_failed",
                    extra={"date": date, "submarket": sub, "error": str(exc)},
                )
                return None
            sub_empty.append(not snap)
            for ticker, row in snap.items():
                ohlcv = _row_to_ohlcv(row)
                if ohlcv is not None:
                    merged[ticker] = ohlcv
        # F-C: submarket 일부만 빈 응답(raise 아님)이면 = 부분 유니버스 → 캐시 금지(다음 warm 재시도).
        # 전부 빔 = 확인된 비거래일 → 빈 캐시(재fetch 방지, §14 None-cache 동형). sector_rs/universe 의
        # "한쪽 empty → 전체 omit" 가드(live_providers·krx_rs_provider)와 대칭(§3-J latent 일관).
        if any(sub_empty) and not all(sub_empty):
            log.warning(
                "market_ohlcv_cache_partial_universe",
                extra={"date": date, "submarkets": list(self._submarkets), "empty": sub_empty},
            )
            return None
        self._store_bars(date, merged, overwrite=overwrite)
        return merged

    def _store_bars(
        self, date: str, bars: dict[str, list[float]], *, overwrite: bool = False
    ) -> bool:
        """프로세스 간 lock 아래 absent-check + atomic write를 한 임계구역으로 묶는다."""
        self._dir.mkdir(parents=True, exist_ok=True)
        lock_path = self._dir / f".{self._prefix}_{date}.lock"
        with lock_path.open("a", encoding="utf-8") as lock_file:
            try_lock_exclusive(lock_file, nonblocking=False)
            try:
                path = self._date_file(date)
                if path.exists() and not overwrite:
                    return False
                write_json(path, {"version": _CACHE_VERSION, "bars": bars})
                return True
            finally:
                unlock(lock_file)

    def store_snapshots(
        self,
        date: str,
        rows: dict[str, OhlcvSnapshotRow],
        *,
        overwrite: bool = False,
    ) -> bool:
        """검증된 외부 스냅샷을 canonical per-date 포맷으로 write-through 한다.

        기존 파일은 KRX가 이미 확정한 캐시일 수 있으므로 기본적으로 보존한다. 반환값은 실제로
        파일을 썼는지 여부다. 행 검증과 envelope는 라이브 KRX fetch 경로와 동일하다.
        """
        with self._lock:
            bars: dict[str, list[float]] = {}
            for ticker, row in rows.items():
                ohlcv = _row_to_ohlcv(row)
                if ohlcv is not None:
                    bars[ticker] = ohlcv
            written = self._store_bars(date, bars, overwrite=overwrite)
            if written and bars:
                self._mem[date] = bars
            return written

    def warm(
        self, dates: Sequence[str], *, max_fetch: int | None = None, throttle_s: float = 0.0
    ) -> int:
        """캐시에 없는 날짜만 fetch·저장 후, 요청 날짜 전부를 메모리로 로드. 이번 호출의 fetch 수 반환.

        ``max_fetch`` = 이 호출에서 벌크 fetch 할 결측 날짜 상한(**최신 결측 우선** = 오늘봉 확보).
        None = 무제한(out-of-band warmup CLI 용 bulk backfill). 런타임 스캔은 작은 max_fetch 로
        non-blocking — 콜드 캐시면 history 부족 → provider 가 honest empty(§14 런타임/warmup 분리 동형).
        ``throttle_s`` = 연속 fetch 사이 sleep(초). warmup CLI 의 다콜 백필이 KRX rate-limit/reset 을
        피하도록 완충(런타임 기본 0 = 무완충 — 증분 1~5콜은 throttle 불요).
        """
        with self._lock:
            # Presence is not a cache hit: a corrupt/wrong-version file must be refetched rather
            # than permanently blocking repair merely because its pathname exists.
            missing = [d for d in dates if self._load_file(d) is None]
            if max_fetch is not None:
                missing = missing[-max_fetch:]  # dates=오래된→최신 → 최신 결측 우선
            fetched = 0
            for i, d in enumerate(missing):
                if self._fetch_and_store(d, overwrite=self._date_file(d).exists()) is not None:
                    fetched += 1
                if throttle_s > 0 and i < len(missing) - 1:
                    time.sleep(throttle_s)
            # 요청 날짜 전부를 디스크→메모리(거래일 데이터만; 비거래일/미캐시 제외)
            for d in dates:
                cached = self._load_file(d)
                if cached:
                    self._mem[d] = cached
            return fetched

    def load_cached_trading_days(
        self,
        *,
        limit: int | None = None,
        end_date: str | None = None,
        since: str | None = None,
    ) -> list[str]:
        """**디스크에 이미 있는** 날짜만 메모리로 올린다(fetch 0) → 오름차순 거래일 목록.

        :meth:`warm` 은 결측 날짜를 네트워크로 채우는 것이 일인 반면, 이 메서드는 캐시를
        **읽기만** 한다 — 장외 오프라인 배치(SC-2 core 스크린·forward 측정)가 KRX 로그인 없이
        같은 파일을 소비하기 위한 진입점이다. 파일 포맷 해석을 호출자가 다시 구현하면 포맷이
        바뀔 때 한쪽만 고쳐지므로(§SSOT) 판독은 이 클래스가 소유한다.

        ``limit`` = 최신부터 몇 개의 **거래일**을 올릴지(비거래일 빈 캐시는 세지 않는다).
        ``end_date`` = 이 날짜(YYYYMMDD) 이하만 · ``since`` = 이 날짜 이상만 대상.
        ``since`` 는 forward 측정용이다: 과거 등재일이 캘린더 밖으로 밀려나면 **이미 판정된 결과가
        다음 실행에서 사라지므로**(측정 증발) 가장 오래된 등재일까지 반드시 덮어야 한다.

        반환은 조건을 만족하는 **캐시된 거래일 전부**(이미 메모리에 있던 것 포함)이며, 요청보다
        적으면 캐시가 그만큼밖에 없다는 정직한 사실이다.
        """
        if not self._dir.exists():
            return []
        candidates = sorted(
            (path.stem.split("_")[-1] for path in self._dir.glob(f"{self._prefix}_*.json")),
            reverse=True,
        )
        available: list[str] = []
        with self._lock:
            for date in candidates:
                if len(date) != 8 or not date.isdigit():
                    continue
                if end_date is not None and date > end_date:
                    continue
                if since is not None and date < since:
                    continue
                if date not in self._mem:
                    bars = self._load_file(date)
                    if not bars:
                        continue  # 미캐시(None) 또는 확인된 비거래일({}) — 거래일로 세지 않는다
                    self._mem[date] = bars
                available.append(date)
                if limit is not None and len(available) >= limit:
                    break
        return sorted(available)

    def history_fetch(self, start: str, end: str, ticker: str) -> tuple[DailyBar, ...]:
        """캐시-백드 per-symbol history — [start,end] 완료 거래일의 ticker 일봉(오래된→최신).

        RS/factor 가 주입하는 ``history_fetch: (start,end,ticker) -> tuple[DailyBar]`` 계약과 동형
        (fetch_ohlcv_history 대체). 순수 in-memory 읽기(warm() 선행 필요) — per-symbol 네트워크 0.
        """
        bars: list[DailyBar] = []
        for date, rows in self._mem.items():
            if date < start or date > end:
                continue
            ohlcv = rows.get(ticker)
            if ohlcv is None:
                continue
            o, h, low_, c, v = ohlcv
            bars.append(DailyBar(date=date, open=o, high=h, low=low_, close=c, volume=v))
        bars.sort(key=lambda b: b.date)  # 오래된→최신(detector·RS 계약)
        # F-A: 미수정 벌크의 split/유상 불연속 종목은 series 신뢰불가 → honest omit(오랭킹 방지).
        if _has_corporate_action_gap(bars):
            return ()
        return tuple(bars)


def main(argv: list[str] | None = None) -> int:
    """out-of-band 벌크 백필 CLI — 콜드 캐시를 full lookback 만큼 채운다(스캔 hot-path 밖·throttled).

    **로그인 없음(DK-18 S8-b)**: 구 버전은 KRX MDC 세션(``authenticate_krx``·KRX_ID/KRX_PW)을 만들고
    pykrx 로 받았다. 이제 env 에서 쓰는 값은 **``KRX_OPENAPI_KEY`` 하나**(키 방식 Open API)이고,
    키가 없으면 로컬 아카이브만으로 채운다. pykrx 전용 hang 가드(``_install_scan_net_timeout``)도
    함께 제거했다 — httpx 전송이 항상 유한 timeout 을 건다(``krx_openapi_client.http_get_json``).
    실행:
      ``python -m trade.observe.providers.krx_ohlcv_cache --env-file env/trade.env``
    (기본 lookback 620 cal·throttle 0.4s·market KR — 장외/주말에 1회 돌려 캐시를 데운다.)
    """
    import argparse

    from trade.observe.providers.krx_ohlcv import DailySourceConfig, configure_daily_source
    from trade.observe.providers.krx_rs_provider import _submarkets
    from trade.shared.paths import market_ohlcv_cache_dir
    from trade.shared.utils.env_loader import load_env
    from trade.shared.utils.logging import configure_logging

    p = argparse.ArgumentParser(
        prog="trade.observe.providers.krx_ohlcv_cache",
        description="per-date 전시장 OHLCV 캐시 벌크 백필(warmup) — KRX Open API + 로컬 아카이브.",
    )
    p.add_argument("--env-file", required=True, help="KRX Open API 키 env(KRX_OPENAPI_KEY)")
    p.add_argument("--market", default="KR", help="candidate-schema market (기본 KR)")
    p.add_argument("--end-date", default=None, help="YYYYMMDD anchor(기본 오늘 KST)")
    p.add_argument("--lookback-days", type=int, default=620, help="캘린더 lookback(기본 620)")
    p.add_argument("--throttle-ms", type=int, default=400, help="연속 fetch 사이 sleep ms(기본 400)")
    p.add_argument(
        "--archive-db", default=None,
        help="로컬 봉 아카이브 SQLite 경로(기본 = orca/data/bars/kr.sqlite3, 읽기 전용 2차 소스)",
    )
    p.add_argument("--log-json", action="store_true")
    args = p.parse_args(argv)

    configure_logging(level="INFO", json_output=args.log_json)
    settings = load_env(args.env_file)
    api_key = settings.get("KRX_OPENAPI_KEY", "") or ""
    if not api_key:
        log.warning(
            "market_ohlcv_backfill: KRX_OPENAPI_KEY 부재 — 1차(Open API) 없이 로컬 아카이브만 사용"
        )
    configure_daily_source(
        DailySourceConfig(openapi_key=api_key or None, archive_db=args.archive_db)
    )

    now = datetime.now(_KST)
    end = args.end_date or now.strftime("%Y%m%d")
    if len(end) != 8 or not end.isdigit():
        log.error("invalid --end-date %r (want YYYYMMDD)", end)
        return 1
    # F-B: 오늘 세션이 아직 안 끝났으면(15:40 KST 이전) 오늘을 제외한다. Open API 는 장중에 0행을
    # 주므로(2026-09-03 11:37 KST probe) forming 봉이 캐시될 위험 자체는 사라졌지만, 그 날짜는
    # SOURCE_STALE 로 매번 실패해 로그만 시끄럽다. 오늘=anchor 이고 미완료면 전일로 당긴다
    # (전일이 주말/공휴일이면 calendar_dates 가 비거래일로 흡수).
    if end == now.strftime("%Y%m%d") and (now.hour, now.minute) < (15, 40):
        end = (now.date() - timedelta(days=1)).strftime("%Y%m%d")
        log.warning(
            "market_ohlcv_backfill: 오늘 세션 미완료(now=%02d:%02d KST) — end=%s 로 당김(당일 forming 제외)",
            now.hour, now.minute, end,
        )
    try:
        submarkets = _submarkets(args.market)
    except ValueError as exc:
        log.error("unsupported market: %s", exc)
        return 1

    cache = MarketOhlcvCache(
        market_ohlcv_cache_dir(settings.get("DATA_STATE_DIR", None) or None),
        submarkets,
        prefix=args.market,
    )
    dates = calendar_dates(end, args.lookback_days)
    log.info(
        "market_ohlcv_backfill_start",
        extra={"market": args.market, "end": end, "lookback_days": args.lookback_days,
               "window_dates": len(dates), "throttle_ms": args.throttle_ms},
    )
    fetched = cache.warm(dates, max_fetch=None, throttle_s=args.throttle_ms / 1000.0)
    log.info(
        "market_ohlcv_backfill_done",
        extra={"market": args.market, "fetched": fetched, "window_dates": len(dates)},
    )
    return 0


__all__ = ["MarketOhlcvCache", "calendar_dates", "main"]


if __name__ == "__main__":
    import sys

    sys.exit(main())
