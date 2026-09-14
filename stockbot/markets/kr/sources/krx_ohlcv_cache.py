"""per-date 전시장 OHLCV 캐시 — RS/factor 의 per-symbol history 를 per-symbol fetch 없이 뒷받침.

문제: RS/factor 는 각 종목의 ~252-420 완료 일봉 종가가 필요하다. 이를 per-symbol 로 뽑으면
(top_n=500 → 500 콜) 180초 build 예산을 초과하고 소스가 connection 을 reset 한다(2026-07-15 라이브
실측). **같은 종가가 per-DATE 벌크 1 콜**(`krx_ohlcv.fetch_ohlcv_by_ticker` — 이제 KRX Open API
`sto/*_bydd_trd` 1콜/시장, 실패 시 로컬 아카이브)로 있다. 이 모듈은 각 완료 거래일의 전시장
`{ticker: [o,h,l,c,v]}` 스냅샷을 **날짜별 파일**로 캐시해, 한 종목의 history series 를 캐시에서
조립(스캔당 신규 날짜 1 벌크 fetch 만)한다. 백필 N 세션 1회 → 정상 상태 = 1 콜/일.

**envelope v2(DK-18 S8-e · 2026-09-03 quant-reviewer S1/S2)**: 구 파일은 `{"version","bars"}` 뿐이라
*어느 소스가 어느 조정기준으로 쓴 날짜인지*가 어디에도 없었다. writer 가 셋(KRX Open API·로컬
아카이브·KIS 일봉 스윕)인데 계보가 없으면 한 종목의 시계열이 날짜 경계에서 기준을 갈아타도 아무도
모른다(배당락·소규모 권리락은 ±31% CA 가드도 못 잡는다 → 조용히 틀린 수익률이 RS/factor 랭킹
채널로 들어간다). 그래서 v2 는 값과 계보를 함께 각인한다::

    {"version": 2, "source": "KRX_OPENAPI", "price_basis": "raw", "symbol_count": 2644,
     "coverage": null, "membership_as_of": null, "failed_symbol_count": 0, "failed_symbols": [],
     "non_trading_reason": null, "turnover_source": "krx_official_acc_trdval",
     "supplemented_symbols": 0,
     "bars": {ticker: [o,h,l,c,v]}, "official": {ticker: [turnover_krw, market_cap_krw]}}

구 v1 파일은 **계속 읽되** `source=UNKNOWN`·`price_basis=unknown` 으로 각인한다(없는 계보를
추정하지 않는다). 서로 다른 **확정** basis 가 한 series 에 섞이면 `history_fetch` 가 그 종목을
omit 한다(조용한 혼합 금지 — CA 갭 omit 과 같은 처리).

**계보 승격(W3-T1 · 2026-09-05)**: `unknown` 은 "다른 기준"이 아니라 "미상"이다. 구 write-through 는
둘을 같게 봐서 미상 파일에 확정 계보 writer 가 다가오면 `basis_conflict` 로 거부했고, 그래서
*계보를 채울 유일한 경로가 계보 없음을 이유로 영구 차단*됐다(9/4 러너 로그 실측 784건/98날짜 ·
실데이터 v2 파일 1건). 이제 기존이 미상이면 **겹치는 심볼의 봉을 대조**해 전건 일치일 때만 확정
기준으로 승격하고(봉은 덮지 않고 결손만 보충), 어긋나면 승격을 거부하며 사유
(`BASIS_UPGRADE_MISMATCH:<n>`)를 파일 envelope 에 각인한다 — 대조 없이 라벨만 붙이면 그것이야말로
계보 날조다(실측 20260410: 구 KIS 스윕이 수정주가를 이 원주가 계약 파일에 써서 아카이브 원주가와
259종목이 분할 배수만큼 어긋난다). 미상 파일의 일괄 재계보화·빈 파일 수리는 warmup CLI 의
`--relineage`(기본 dry-run) 가 한다.

`official` = 소스가 준 **공식 거래대금(ACC_TRDVAL)·시총(MKTCAP)** 이다. 5필드 bars 만 남기던 구
포맷은 이 둘을 폐기했고, 그래서 universe 의 거래대금이 `close x volume` 재계산(상향 편향
중앙 +0.29%·임계 flip 5~8종목)으로만 존재했다. 공식값이 있는 소스면 파일에 보존하고
(`krx_universe.fetch_kis_universe_rows` 가 그 값을 1차로 쓴다), 없으면 없는 대로 두고 소비자가
재계산하며 `turnover_source` 로 그 사실을 각인한다(날조 금지).

경계(문서화·quant-reviewer flag F-A): `by_ticker` 벌크 종가는 **UNADJUSTED**(원주가)로,
adjusted(수정주가) per-symbol 경로와 다르다. ⚠️ RS/factor 의 rating raw_factor 는 candidate_ranker 의 momentum
family 에 **실제 등록된 랭킹 채널**이다(soft-tag·가중0 아님 — owner 2026-07-12 '전부 주입'). 따라서
split/유상 종목의 미수정 series 불연속은 **랭킹을 오염**시킨다(provider docstring 불변식: adjusted 필수).
→ 완화: `history_fetch` 가 KR 일일제한(±30%) 초과 갭을 가진 series 를 **honest omit**(랭킹에서 제외, 오값
주입 금지 — `_has_corporate_action_gap`). catastrophic split/분할은 차단, ≤30% 소규모 권리락은 미포착(잔여).
look-ahead 안전: 완료 세션만 캐시·제공(런타임 anchor=이전 완료세션; warmup CLI 는 당일 미완료 제외).

빈 파일 계약(§D · S8-e): `bars={}` 는 **캘린더 근거가 있을 때만** 봉인한다(`non_trading_reason` =
WEEKEND | XKRX_HOLIDAY). 근거 없이 빈 응답이 온 날짜는 **파일을 만들지 않고**, 이미 만들어진 근거
없는 빈 파일(실측: v1 빈 파일 214건 중 XKRX 세션일 2건 = 20260603·20260717)은 `warm` 이 재fetch
대상으로 되돌린다. 캘린더가 틀릴 수 있으므로 "모름"을 휴장으로 승격하지 않고 판정 근거를 파일에
남기는 쪽으로 푼다.

§14 `krx_index_history` 캐시 원형(load/save·증분 refresh·비거래일 skip-cache)을 전시장 OHLCV 로 확장.
순수 로직(`by_ticker_fetch` 주입) = 무네트워크 TDD, 라이브만 다콜 백필(warmup CLI).
"""
from __future__ import annotations

import math
import threading
import time
from collections.abc import Callable, Iterator, Sequence
from contextlib import contextmanager
from dataclasses import dataclass, replace
from datetime import datetime, timedelta
from itertools import pairwise
from pathlib import Path

from stockbot.markets.kr.calendar.market_session import KST as _KST  # O-6: 리터럴 재선언 금지(SSOT)
from stockbot.markets.kr.sources.krx_ohlcv import (
    DailySnapshot,
    OhlcvSnapshotRow,
    fetch_ohlcv_by_ticker_with_source,
    is_confirmed_non_trading_day,
)
from stockbot.markets.kr.sources.krx_universe import (
    TURNOVER_SOURCE_ABSENT,
    TURNOVER_SOURCE_OFFICIAL,
)
from stockbot.shared.contracts.daily_bar import DailyBar, daily_bar_issue_values
from stockbot.shared.utils.atomic_json import JSON_STATE_READ_ERRORS, read_json_or_none, write_json
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

_CACHE_VERSION = 2
# 판독 가능한 구 버전 — v1 은 계보 필드가 없어 UNKNOWN 으로 각인해 읽는다(파일을 버리면 620일
# 창의 RS/factor history 가 통째로 죽는다. 추정도 폐기도 아닌 '모른다고 표기'가 정답).
_READABLE_CACHE_VERSIONS = (1, 2)

# 조정기준(price basis) — 값 자체가 무엇인가. 이 캐시의 계약은 raw(원주가)다.
PRICE_BASIS_RAW = "raw"
PRICE_BASIS_ADJUSTED = "adjusted"
PRICE_BASIS_UNKNOWN = "unknown"

# 이 캐시에 쓰는 writer 들의 계보 라벨.
SOURCE_KRX_OPENAPI = "KRX_OPENAPI"
SOURCE_LOCAL_ARCHIVE = "LOCAL_ARCHIVE"
SOURCE_KIS_SWEEP = "KIS_SWEEP"
SOURCE_NON_TRADING_DAY = "NON_TRADING_DAY"
SOURCE_INJECTED = "INJECTED"
SOURCE_UNKNOWN = "UNKNOWN"

# 계보 → 조정기준. Open API·아카이브·KIS 스윕(FID_ORG_ADJ_PRC="1")은 전부 원주가다.
_SOURCE_PRICE_BASIS: dict[str, str] = {
    SOURCE_KRX_OPENAPI: PRICE_BASIS_RAW,
    SOURCE_LOCAL_ARCHIVE: PRICE_BASIS_RAW,
    SOURCE_KIS_SWEEP: PRICE_BASIS_RAW,
    SOURCE_NON_TRADING_DAY: PRICE_BASIS_UNKNOWN,
    SOURCE_INJECTED: PRICE_BASIS_UNKNOWN,
    SOURCE_UNKNOWN: PRICE_BASIS_UNKNOWN,
}

# 비거래일 판정 **근거**(봉인 사유). 근거가 없으면 빈 파일을 만들지 않는다.
NON_TRADING_WEEKEND = "WEEKEND"
NON_TRADING_XKRX_HOLIDAY = "XKRX_HOLIDAY"

# ── 계보 승격(unknown → 확정) 판정 상수 (W3-T1) ────────────────────────────────
#
# ``unknown`` 은 "다른 기준"이 아니라 "**미상**"이다. 구 구현은 둘을 같게 봐서, 계보 없는 v1
# 파일에 확정 계보 writer 가 다가오면 `basis_conflict` 로 거부했다 — 계보를 채울 유일한 경로가
# "계보가 없다"는 이유로 영구 차단됐다(9/4 러너 로그 실측: 784건/98날짜, v2 실데이터 1건).
# 그렇다고 미상 파일의 봉을 incoming 기준으로 **단정**할 수는 없다(실측 20260410: 구 KIS 스윕이
# 수정주가를 원주가 계약 파일에 써서, 같은 날짜 아카이브 원주가와 259종목이 분할 배수 0.1·50·80
# 로 어긋난다). 그래서 승격은 **겹치는 심볼의 봉 대조**를 증거로만 한다.
_BASIS_MATCH_REL_TOL = 1e-6      # O/H/L/C 상대 허용오차(정수 가격 → 실측 일치 시 편차 0)
_BASIS_UPGRADE_MIN_OVERLAP = 20  # 대조 표본 하한(건수)
_BASIS_UPGRADE_MIN_OVERLAP_RATIO = 0.5  # 기존 심볼 대비 겹침 하한 — 소표본 승격 금지

# 승격 거부 사유(파일 envelope 에 각인 — 조용한 거부·조용한 승격 둘 다 금지).
BASIS_UPGRADE_MISMATCH = "BASIS_UPGRADE_MISMATCH"
BASIS_UPGRADE_INSUFFICIENT_OVERLAP = "BASIS_UPGRADE_INSUFFICIENT_OVERLAP"

# (date, submarket) -> {ticker: OhlcvSnapshotRow}. 기본 = KRX Open API → 로컬 아카이브 체인
# (`krx_ohlcv.fetch_ohlcv_by_ticker_with_source`), 테스트는 주입으로 우회.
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


def _official_pair(row: OhlcvSnapshotRow) -> list[float | None] | None:
    """공식 거래대금·시총 → ``[turnover_krw, market_cap_krw]``. 둘 다 결손이면 None(미기록).

    결손은 ``null`` 로 남긴다 — 0 으로 채우면 '거래대금 0원'이라는 거짓 사실이 되고, 재계산으로
    채우면 공식값과 근사값이 같은 칸에서 구분되지 않는다.
    """
    turnover = row.turnover_krw if math.isfinite(row.turnover_krw) else None
    cap = row.market_cap_krw if math.isfinite(row.market_cap_krw) else None
    if turnover is None and cap is None:
        return None
    return [turnover, cap]


def _turnover_source(official: dict[str, list[float | None]]) -> str:
    """공식 **체결대금**이 한 행이라도 있으면 official 라벨. 시총만 있는 파일은 여전히 absent."""
    if any(pair[0] is not None for pair in official.values()):
        return TURNOVER_SOURCE_OFFICIAL
    return TURNOVER_SOURCE_ABSENT


def _non_trading_reason(date: str) -> str | None:
    """이 날짜를 **비거래일로 확정할 근거**. 없으면 None(빈 파일로 봉인하지 않는다)."""
    if not is_confirmed_non_trading_day(date):
        return None
    if datetime.strptime(date, "%Y%m%d").weekday() >= 5:
        return NON_TRADING_WEEKEND
    return NON_TRADING_XKRX_HOLIDAY


def _merge_sources(existing: str, incoming: str) -> str:
    """두 writer 가 한 날짜 파일에 기여했으면 계보를 둘 다 남긴다(덮어쓴 척 금지)."""
    parts = [part for part in existing.split("+") if part]
    if incoming not in parts:
        parts.append(incoming)
    return "+".join(parts)


def _basis_for_source(source: str) -> str:
    """계보 → 조정기준. 구성원 기준이 하나로 모이지 않으면 UNKNOWN(추정 금지)."""
    known = {
        _SOURCE_PRICE_BASIS.get(part, PRICE_BASIS_UNKNOWN) for part in source.split("+")
    } - {PRICE_BASIS_UNKNOWN}
    return known.pop() if len(known) == 1 else PRICE_BASIS_UNKNOWN


@dataclass(frozen=True)
class BasisUpgradeVerdict:
    """미상(unknown) 기준 파일을 확정 기준으로 올려도 되는지에 대한 **증거 기반** 판정."""

    promote: bool
    reason: str | None   # 거부 사유(``<CODE>:<n>``) — 승격이면 None
    overlap: int         # 대조에 쓴 공통 심볼 수
    mismatched: int      # 그중 봉이 어긋난 심볼 수


def _bars_disagree(existing: Sequence[float], incoming: Sequence[float]) -> bool:
    """O/H/L/C 가 상대 허용오차를 넘게 다르면 True(거래량은 대조하지 않는다).

    조정기준 차이는 **가격 축에만** 나타난다. 거래량은 기준과 무관하고 소스별 집계 규약
    (시간외·블록)이 달라 대조에 넣으면 기준이 같은 날짜도 거짓 불일치가 된다.
    """
    for left, right in zip(existing[:4], incoming[:4], strict=False):
        scale = max(abs(left), abs(right))
        if scale <= 0.0:
            return True  # 0 가격은 유효성 게이트가 이미 걸렀어야 한다 — 대조 불가는 불일치
        if abs(left - right) > _BASIS_MATCH_REL_TOL * scale:
            return True
    return False


def _evaluate_basis_upgrade(
    existing: dict[str, list[float]], incoming: dict[str, list[float]]
) -> BasisUpgradeVerdict:
    """기존(미상 기준) 봉과 확정 기준 incoming 봉을 대조해 승격 가부를 판정한다.

    승격 조건 = ①대조 표본이 충분하고(``_BASIS_UPGRADE_MIN_OVERLAP`` 건 ∧ 기존 심볼의
    ``_BASIS_UPGRADE_MIN_OVERLAP_RATIO`` 이상) ②겹치는 전 심볼의 봉이 일치. 하나라도 어긋나면
    그 파일의 봉은 incoming 과 **다른 기준**이라는 뜻이므로 승격하지 않는다(거부 사유를 남긴다).
    """
    overlap = [ticker for ticker in incoming if ticker in existing]
    floor = max(
        _BASIS_UPGRADE_MIN_OVERLAP,
        int(len(existing) * _BASIS_UPGRADE_MIN_OVERLAP_RATIO),
    )
    if len(overlap) < floor:
        return BasisUpgradeVerdict(
            promote=False,
            reason=f"{BASIS_UPGRADE_INSUFFICIENT_OVERLAP}:{len(overlap)}",
            overlap=len(overlap),
            mismatched=0,
        )
    mismatched = sum(
        1 for ticker in overlap if _bars_disagree(existing[ticker], incoming[ticker])
    )
    if mismatched:
        return BasisUpgradeVerdict(
            promote=False,
            reason=f"{BASIS_UPGRADE_MISMATCH}:{mismatched}",
            overlap=len(overlap),
            mismatched=mismatched,
        )
    return BasisUpgradeVerdict(promote=True, reason=None, overlap=len(overlap), mismatched=0)


@dataclass(frozen=True)
class CacheEnvelope:
    """per-date 캐시 파일의 계보 — 값과 '무엇으로 쓰인 날짜인지'는 항상 함께 나간다.

    ``coverage``/``membership_as_of`` 는 **모집단을 아는 writer 만** 채운다(KIS 스윕). Open API·
    아카이브는 그 날짜의 전시장을 그대로 주므로 분모가 없다 → ``None``(0.0 으로 위장하지 않는다).
    ``failed_symbols`` 는 그 write-through 가 **끝내 못 받은 종목 전량**이다(구 구현은 로그 10건
    샘플이 유일한 흔적이라 어떤 종목이 빠졌는지 사후에 확인할 수 없었다).
    """

    version: int
    source: str
    price_basis: str
    symbol_count: int
    coverage: float | None = None
    membership_as_of: str | None = None
    failed_symbols: tuple[str, ...] = ()
    non_trading_reason: str | None = None
    turnover_source: str = TURNOVER_SOURCE_ABSENT
    supplemented_symbols: int = 0
    # 계보 승격이 **거부된 사유**(``BASIS_UPGRADE_MISMATCH:<n>`` 등). 거부를 로그에만 남기면
    # 그 사실이 로테이션과 함께 사라지고, 다음 세션은 "왜 아직 unknown 인가"를 다시 조사한다.
    basis_upgrade_refusal: str | None = None

    @property
    def sealed_non_trading(self) -> bool:
        """근거 있는 비거래일 봉인 여부(True 면 재fetch 대상이 아니다)."""
        return self.non_trading_reason is not None

    def to_dict(self) -> dict[str, object]:
        return {
            "version": self.version,
            "source": self.source,
            "price_basis": self.price_basis,
            "symbol_count": self.symbol_count,
            "coverage": self.coverage,
            "membership_as_of": self.membership_as_of,
            "failed_symbol_count": len(self.failed_symbols),
            "failed_symbols": list(self.failed_symbols),
            "non_trading_reason": self.non_trading_reason,
            "turnover_source": self.turnover_source,
            "supplemented_symbols": self.supplemented_symbols,
            "basis_upgrade_refusal": self.basis_upgrade_refusal,
        }


@dataclass(frozen=True)
class _CachedDate:
    """한 날짜 파일의 판독 결과 — 봉·공식값·계보."""

    bars: dict[str, list[float]]
    official: dict[str, list[float | None]]
    envelope: CacheEnvelope


# 재계보화(relineage) 한 날짜의 판정. dry-run 과 실행이 **같은 어휘**를 쓴다(리포트와 결과가
# 다른 언어면 실행 전에 무엇이 일어날지 알 수 없다).
RELINEAGE_UNCACHED = "UNCACHED"                    # 파일 없음 — warm 소관
RELINEAGE_SEALED = "SEALED"                        # 이미 근거 있는 비거래일 봉인
RELINEAGE_SEALABLE = "SEALABLE"                    # 캘린더 근거 있는 빈 파일(네트워크 0 봉인 가능)
RELINEAGE_EMPTY_UNCONFIRMED = "EMPTY_UNCONFIRMED"  # 근거 없는 빈 파일 — 봉인 금지(재fetch 대상)
RELINEAGE_ALREADY_TYPED = "ALREADY_TYPED"          # 이미 확정 기준
RELINEAGE_SOURCE_UNAVAILABLE = "SOURCE_UNAVAILABLE"
RELINEAGE_SOURCE_EMPTY = "SOURCE_EMPTY"            # 소스가 그 날짜를 안 준다(대조 불가)
RELINEAGE_SOURCE_BASIS_UNKNOWN = "SOURCE_BASIS_UNKNOWN"  # 소스 계보도 미상 — 승격 근거 없음
RELINEAGE_PROMOTABLE = "PROMOTABLE"
RELINEAGE_PROMOTED = "PROMOTED"
RELINEAGE_REFUSED = "REFUSED"
RELINEAGE_REBUILT = "REBUILT"                      # 불일치 파일을 확정 소스로 재수집(덮어쓰기)


@dataclass(frozen=True)
class RelineageOutcome:
    """재계보화 한 날짜의 결과 — 판정·사유·대조 실측이 함께 나간다."""

    date: str
    verdict: str
    reason: str | None = None
    existing_symbols: int = 0
    incoming_symbols: int = 0
    overlap: int = 0
    mismatched: int = 0
    source: str | None = None


def _parse_official(raw: object, date: str) -> dict[str, list[float | None]]:
    """v2 ``official`` 맵 판독 — 형식이 어긋난 행은 버리고(날조 금지) 사유를 남긴다."""
    if raw is None:
        return {}
    if not isinstance(raw, dict):
        log.warning("market_ohlcv_cache_invalid_official", extra={"date": date})
        return {}
    out: dict[str, list[float | None]] = {}
    for ticker, pair in raw.items():
        if (
            not isinstance(ticker, str)
            or not isinstance(pair, list)
            or len(pair) != 2
            or any(
                value is not None
                and (isinstance(value, bool) or not isinstance(value, (int, float)))
                for value in pair
            )
        ):
            log.warning(
                "market_ohlcv_cache_invalid_official_row",
                extra={"date": date, "ticker": str(ticker)[:20]},
            )
            continue
        turnover, cap = pair
        out[ticker] = [
            None if turnover is None else float(turnover),
            None if cap is None else float(cap),
        ]
    return out


def _parse_envelope(payload: dict, version: int, symbol_count: int) -> CacheEnvelope:
    """파일 → :class:`CacheEnvelope`. v1 은 계보가 없으므로 UNKNOWN 으로 각인한다(추정 금지)."""
    if version < 2:
        return CacheEnvelope(
            version=version,
            source=SOURCE_UNKNOWN,
            price_basis=PRICE_BASIS_UNKNOWN,
            symbol_count=symbol_count,
        )
    source = payload.get("source")
    basis = payload.get("price_basis")
    coverage = payload.get("coverage")
    membership = payload.get("membership_as_of")
    failed = payload.get("failed_symbols")
    reason = payload.get("non_trading_reason")
    turnover_source = payload.get("turnover_source")
    supplemented = payload.get("supplemented_symbols")
    refusal = payload.get("basis_upgrade_refusal")
    return CacheEnvelope(
        version=version,
        source=source if isinstance(source, str) and source else SOURCE_UNKNOWN,
        price_basis=(
            basis if basis in (PRICE_BASIS_RAW, PRICE_BASIS_ADJUSTED) else PRICE_BASIS_UNKNOWN
        ),
        symbol_count=symbol_count,
        coverage=(
            float(coverage)
            if isinstance(coverage, (int, float)) and not isinstance(coverage, bool)
            else None
        ),
        membership_as_of=membership if isinstance(membership, str) and membership else None,
        failed_symbols=tuple(str(s) for s in failed) if isinstance(failed, list) else (),
        non_trading_reason=(
            reason if reason in (NON_TRADING_WEEKEND, NON_TRADING_XKRX_HOLIDAY) else None
        ),
        turnover_source=(
            turnover_source
            if isinstance(turnover_source, str) and turnover_source
            else TURNOVER_SOURCE_ABSENT
        ),
        supplemented_symbols=(
            supplemented
            if isinstance(supplemented, int) and not isinstance(supplemented, bool)
            else 0
        ),
        basis_upgrade_refusal=refusal if isinstance(refusal, str) and refusal else None,
    )


class MarketOhlcvCache:
    """날짜별 전시장 OHLCV 디스크 캐시 + 캐시-백드 per-symbol history_fetch.

    파일 = ``{cache_dir}/{prefix}_{YYYYMMDD}.json``(모듈 docstring 의 v2 envelope).
    ``bars`` 비어 있음({}) + ``non_trading_reason`` = **캘린더 근거가 있는** 비거래일(재fetch 방지).
    파일 부재 = 미캐시. 근거 없는 빈 파일(v1 잔존) = 재fetch 대상.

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
        self._fetch: ByTickerFetch | None = by_ticker_fetch
        self._lock = threading.Lock()
        # in-memory 조립 대상: {date: {ticker: [o,h,l,c,v]}}. warm() 이 채운다(디스크→메모리).
        self._mem: dict[str, dict[str, list[float]]] = {}
        # 같은 날짜의 계보·공식값(메모리 조립분과 항상 짝을 이룬다).
        self._meta: dict[str, CacheEnvelope] = {}
        self._official: dict[str, dict[str, list[float | None]]] = {}

    @property
    def cache_dir(self) -> Path:
        """이 인스턴스가 읽고 쓰는 캐시 디렉터리(운영 리포트가 대상을 명시하기 위한 공개 축)."""
        return self._dir

    def _date_file(self, date: str) -> Path:
        return self._dir / f"{self._prefix}_{date}.json"

    @contextmanager
    def _date_file_lock(self, date: str) -> Iterator[None]:
        """프로세스 간 배타 lock — 한 날짜 파일의 read-modify-write 를 한 임계구역으로 묶는다."""
        self._dir.mkdir(parents=True, exist_ok=True)
        lock_path = self._dir / f".{self._prefix}_{date}.lock"
        with lock_path.open("a", encoding="utf-8") as lock_file:
            try_lock_exclusive(lock_file, nonblocking=False)
            try:
                yield
            finally:
                unlock(lock_file)

    def _load_entry(self, date: str) -> _CachedDate | None:
        """디스크 캐시 판독 → 봉·공식값·계보. 미캐시/손상/미지원 버전 → None(재fetch 대상)."""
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
        version = payload.get("version") if isinstance(payload, dict) else None
        if not isinstance(payload, dict) or version not in _READABLE_CACHE_VERSIONS:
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
        return _CachedDate(
            bars=validated,
            official=_parse_official(payload.get("official"), date),
            envelope=_parse_envelope(payload, int(version), len(validated)),
        )

    def _load_file(self, date: str) -> dict[str, list[float]] | None:
        """디스크 캐시 읽기 → {ticker: [o,h,l,c,v]}(빈 dict = 빈 날짜). 미캐시/손상 → None."""
        entry = self._load_entry(date)
        return None if entry is None else entry.bars

    def envelope(self, date: str) -> CacheEnvelope | None:
        """그 날짜 파일의 계보(없으면 None) — 소비자가 소스·조정기준을 확인하는 공개 진입점."""
        cached = self._meta.get(date)
        if cached is not None:
            return cached
        entry = self._load_entry(date)
        return None if entry is None else entry.envelope

    def official_values(self, date: str, ticker: str) -> tuple[float, float]:
        """그 날짜·종목의 **공식** (거래대금, 시총). 없으면 (NaN, NaN) — 여기서 재계산하지 않는다."""
        official = self._official.get(date)
        if official is None:
            entry = self._load_entry(date)
            if entry is None:
                # 손상·미지원 파일도 캐시한다(negative cache) — 안 하면 후보마다 20세션 × 수백KB 를
                # 매번 다시 읽는다(safety S2-2). 파일이 고쳐지면 프로세스 재기동으로 갱신된다.
                self._official[date] = {}
                return (math.nan, math.nan)
            official = entry.official
            self._official[date] = official
        pair = official.get(ticker)
        if pair is None:
            return (math.nan, math.nan)
        turnover, cap = pair
        return (
            math.nan if turnover is None else float(turnover),
            math.nan if cap is None else float(cap),
        )

    def official_cross_section(self, date: str) -> dict[str, tuple[float, float]]:
        """그 날짜의 **공식** ``{ticker: (거래대금, 시총)}`` 전 종목 맵. 미캐시/공식값 부재 → ``{}``.

        :meth:`official_values` 의 횡단면 형제다 — 한 날짜의 분포(유동성 하한 재교정·breadth 류)를
        보려면 티커를 하나씩 묻는 대신 그 날짜 파일의 ``official`` 맵을 통째로 읽어야 하는데, 파일
        포맷 해석은 이 클래스가 소유하므로(모듈 docstring SSOT) 호출자가 JSON 을 다시 파싱하지
        않게 여기에 둔다. 값은 ``official_values`` 와 **같은 판독**이라 결손은 NaN 이고 재계산
        (close x volume)은 하지 않는다 — 근사와 공식값을 섞지 않는 것이 이 축의 계약이다.
        """
        official = self._official.get(date)
        if official is None:
            entry = self._load_entry(date)
            if entry is None:
                return {}
            official = entry.official
            self._official[date] = official
        return {
            ticker: (
                math.nan if pair[0] is None else float(pair[0]),
                math.nan if pair[1] is None else float(pair[1]),
            )
            for ticker, pair in official.items()
        }

    def price_basis_counts(self, dates: Sequence[str]) -> dict[str, int]:
        """창 안에서 실제로 캐시된 날짜들의 조정기준 분포(계보 감사·evidence 용)."""
        counts: dict[str, int] = {}
        for date in dates:
            env = self.envelope(date)
            if env is None or not env.symbol_count:
                continue
            counts[env.price_basis] = counts.get(env.price_basis, 0) + 1
        return counts

    def _fetch_snapshot(self, date: str, submarket: str) -> DailySnapshot:
        """한 submarket 스냅샷 + 출처. 주입 fetch 는 계보를 모르므로 INJECTED 로 각인한다."""
        if self._fetch is not None:
            return DailySnapshot(self._fetch(date, submarket), SOURCE_INJECTED)
        return fetch_ohlcv_by_ticker_with_source(date, submarket)

    def _fetch_merged_rows(
        self, date: str
    ) -> tuple[dict[str, OhlcvSnapshotRow], str, bool] | None:
        """한 날짜 전 submarket 벌크 fetch·병합 → ``(유효행, 소스라벨, 전부빔)``.

        실패(예외)·부분 유니버스는 None 이다(미캐시 유지 = 다음 warm 재시도). 행 유효성 게이트는
        여기서 한 번만 건다 — 저장 경로(:meth:`_fetch_and_store`)와 재계보화 경로
        (:meth:`relineage`)가 **같은 모집단**을 봐야 대조 결과와 저장 결과가 어긋나지 않는다.
        """
        rows: dict[str, OhlcvSnapshotRow] = {}
        sources: list[str] = []
        sub_empty: list[bool] = []
        for sub in self._submarkets:
            try:
                snapshot = self._fetch_snapshot(date, sub)
            # network / API / 아카이브 / SOURCE_STALE(미발행일) — 부분 캐시 금지(다음 warm 재시도).
            # 특히 `KrxDailySourceUnavailable` 은 "그날을 아직 아무도 못 준다"는 뜻이라 빈 캐시로
            # 굳히면 안 된다 — 여기서 None 을 내면 파일이 안 생기고 다음 warm 이 다시 시도한다.
            except Exception as exc:
                log.warning(
                    "market_ohlcv_cache_fetch_failed",
                    extra={"date": date, "submarket": sub, "error": str(exc)},
                )
                return None
            sources.append(snapshot.source)
            sub_empty.append(not snapshot.rows)
            for ticker, row in snapshot.rows.items():
                if _row_to_ohlcv(row) is None:
                    continue  # 깨진/결손 행은 모집단에 넣지 않는다(날조 금지)
                rows[ticker] = row
        # F-C: submarket 일부만 빈 응답(raise 아님)이면 = 부분 유니버스 → 캐시 금지(다음 warm 재시도).
        # sector_rs/universe 의 "한쪽 empty → 전체 omit" 가드(live_providers·krx_rs_provider)와 대칭.
        if any(sub_empty) and not all(sub_empty):
            log.warning(
                "market_ohlcv_cache_partial_universe",
                extra={"date": date, "submarkets": list(self._submarkets), "empty": sub_empty},
            )
            return None
        return rows, "+".join(sorted(set(sources))), all(sub_empty)

    def _fetch_and_store(
        self, date: str, *, overwrite: bool = False
    ) -> dict[str, list[float]] | None:
        """한 날짜 전 submarket 벌크 fetch·병합·검증 → 저장. 실패/부분유니버스 → None(미캐시 유지)."""
        fetched = self._fetch_merged_rows(date)
        if fetched is None:
            return None
        rows, source, all_empty = fetched
        merged: dict[str, list[float]] = {}
        official: dict[str, list[float | None]] = {}
        for ticker, row in rows.items():
            ohlcv = _row_to_ohlcv(row)
            if ohlcv is None:  # pragma: no cover - _fetch_merged_rows 가 이미 걸렀다
                continue
            merged[ticker] = ohlcv
            pair = _official_pair(row)
            if pair is not None:
                official[ticker] = pair
        if all_empty:
            # 전부 빔 = 비거래일 **후보**일 뿐이다. 캘린더 근거가 있을 때만 봉인한다(S8-e) —
            # 근거 없이 굳히면 그 세션은 absent-check 때문에 영원히 복구되지 않는다(실측:
            # 20260603·20260717 이 그렇게 빈 파일로 굳어 있었다).
            reason = _non_trading_reason(date)
            if reason is None:
                log.warning(
                    "market_ohlcv_cache_empty_unconfirmed",
                    extra={
                        "date": date,
                        "sources": source,
                        "detail": (
                            "empty snapshot without a calendar reason — not sealed as a "
                            "non-trading day (the date stays refetchable)"
                        ),
                    },
                )
                return None
            envelope = CacheEnvelope(
                version=_CACHE_VERSION,
                source=SOURCE_NON_TRADING_DAY,
                price_basis=PRICE_BASIS_UNKNOWN,
                symbol_count=0,
                non_trading_reason=reason,
            )
            self._store_entry(date, {}, {}, envelope, overwrite=overwrite)
            return {}
        envelope = CacheEnvelope(
            version=_CACHE_VERSION,
            source=source,
            price_basis=_basis_for_source(source),
            symbol_count=len(merged),
            turnover_source=_turnover_source(official),
        )
        self._store_entry(date, merged, official, envelope, overwrite=overwrite)
        return merged

    def _store_entry(
        self,
        date: str,
        bars: dict[str, list[float]],
        official: dict[str, list[float | None]],
        envelope: CacheEnvelope,
        *,
        overwrite: bool = False,
    ) -> bool:
        """프로세스 간 lock 아래 absent-check + atomic write 를 한 임계구역으로 묶는다."""
        with self._date_file_lock(date):
            path = self._date_file(date)
            if path.exists() and not overwrite:
                return False
            self._write_payload(path, bars, official, envelope)
            return True

    def _write_payload(
        self,
        path: Path,
        bars: dict[str, list[float]],
        official: dict[str, list[float | None]],
        envelope: CacheEnvelope,
    ) -> None:
        payload = replace(envelope, version=_CACHE_VERSION, symbol_count=len(bars)).to_dict()
        payload["bars"] = bars
        if official:
            payload["official"] = official
        write_json(path, payload)

    def store_snapshots(
        self,
        date: str,
        rows: dict[str, OhlcvSnapshotRow],
        *,
        source: str,
        price_basis: str,
        coverage: float | None = None,
        membership_as_of: str | None = None,
        failed_symbols: Sequence[str] = (),
        overwrite: bool = False,
    ) -> bool:
        """검증된 외부 스냅샷을 canonical per-date 포맷으로 write-through 한다.

        **선점 우선순위**(S8-e · KRX Open API > 로컬 아카이브 > KIS 스윕): 이미 있는 날짜 파일은
        **덮지 않는다**. 대신 같은 ``price_basis`` 일 때 **결손 심볼만 보충**하고 계보에 자기 라벨을
        더한다. 이유: KIS 스윕의 멤버십은 6자리 숫자 코드뿐이라 Open API 가 이미 넣어 둔 REIT(46)·
        비숫자 코드(79) 종목이 스윕 산출에는 통째로 없다 — 덮으면 그 모집단이 그 날짜에서 소멸한다.
        조정기준이 **확정끼리** 다르면 보충도 하지 않는다(한 파일 안에서 기준이 섞이면 그 날짜의
        횡단면이 조용히 두 축이 된다). 기존이 **미상**(v1·``unknown``)이면 겹치는 봉을 대조해
        일치할 때만 확정 기준으로 **승격**한다(:meth:`_supplement` 분기표). 근거 있는 비거래일
        봉인 파일은 건드리지 않는다.

        반환값은 **봉·계보를 실제로 갱신했는지** 여부다. 승격이 거부된 날짜는 False 를 내지만
        거부 사유는 그 파일 envelope 에 각인된다(로그 로테이션과 함께 사라지지 않게).

        ``source``/``price_basis`` 는 **필수**다 — 기본값을 주면 호출자가 자기 계보를 생각하지 않고
        쓰게 되고, 그 순간 파일의 계보가 날조된다(이 결함의 근본이 정확히 그것이었다).

        행 검증과 envelope 는 라이브 fetch 경로와 동일하다.
        """
        bars: dict[str, list[float]] = {}
        official: dict[str, list[float | None]] = {}
        for ticker, row in rows.items():
            ohlcv = _row_to_ohlcv(row)
            if ohlcv is None:
                continue
            bars[ticker] = ohlcv
            pair = _official_pair(row)
            if pair is not None:
                official[ticker] = pair
        envelope = CacheEnvelope(
            version=_CACHE_VERSION,
            source=source,
            price_basis=price_basis,
            symbol_count=len(bars),
            coverage=coverage,
            membership_as_of=membership_as_of,
            failed_symbols=tuple(failed_symbols),
            turnover_source=_turnover_source(official),
        )
        with self._lock, self._date_file_lock(date):
            existing = None if overwrite else self._load_entry(date)
            if existing is not None:
                supplemented = self._supplement(date, existing, bars, official, envelope)
                if supplemented is None:
                    return False
                bars, official, envelope = supplemented
            self._write_payload(self._date_file(date), bars, official, envelope)
            if bars:
                self._mem[date] = bars
                self._official[date] = official
            self._meta[date] = replace(envelope, symbol_count=len(bars))
            return True

    def _supplement(
        self,
        date: str,
        existing: _CachedDate,
        bars: dict[str, list[float]],
        official: dict[str, list[float | None]],
        envelope: CacheEnvelope,
    ) -> tuple[dict[str, list[float]], dict[str, list[float | None]], CacheEnvelope] | None:
        """이미 있는 날짜에 대한 보충 결과. 보충할 것이 없거나 금지면 None(쓰기 없음).

        조정기준 분기(W3-T1 — ``unknown`` 은 '다른 기준'이 아니라 '미상'이다):

        =================  =================  ==============================================
        기존 basis          incoming basis     처리
        =================  =================  ==============================================
        같음                같음               결손 심볼 보충(기존 봉 보존)
        unknown            확정               봉 대조 → 일치면 **승격**(기준·소스 각인) ·
                                              불일치/소표본이면 거부 + 사유 각인
        확정                다른 확정/unknown  거부(``basis_conflict``) — 강등도 혼합도 없다
        =================  =================  ==============================================

        승격은 기존 봉을 **덮지 않는다**: 결손 심볼만 더하고, 미상이던 계보를 대조로 확정한다.
        """
        if existing.envelope.sealed_non_trading:
            return None
        upgraded: BasisUpgradeVerdict | None = None
        if existing.bars and existing.envelope.price_basis != envelope.price_basis:
            promotable = (
                existing.envelope.price_basis == PRICE_BASIS_UNKNOWN
                and envelope.price_basis != PRICE_BASIS_UNKNOWN
            )
            if not promotable:
                log.warning(
                    "market_ohlcv_cache_basis_conflict",
                    extra={
                        "date": date,
                        "existing_basis": existing.envelope.price_basis,
                        "existing_source": existing.envelope.source,
                        "incoming_basis": envelope.price_basis,
                        "incoming_source": envelope.source,
                        "detail": "write-through refused — 한 날짜 파일에 두 조정기준을 섞지 않는다",
                    },
                )
                return None
            verdict = _evaluate_basis_upgrade(existing.bars, bars)
            if not verdict.promote:
                first = self._record_basis_refusal(date, existing, verdict.reason)
                # 첫 각인만 WARNING — 조건이 유지되는 동안 매 pass 경고하면 로그가 그것으로
                # 덮인다(9/4 실측 784건). 사실 자체는 파일 envelope 에 durable 하게 남는다.
                (log.warning if first else log.info)(
                    "market_ohlcv_cache_basis_upgrade_refused",
                    extra={
                        "date": date,
                        "existing_source": existing.envelope.source,
                        "incoming_basis": envelope.price_basis,
                        "incoming_source": envelope.source,
                        "overlap": verdict.overlap,
                        "mismatched": verdict.mismatched,
                        "reason": verdict.reason,
                        "detail": (
                            "basis upgrade refused — 기존 봉이 incoming 기준과 다르다"
                            "(미상 파일의 기준을 단정하지 않는다)"
                        ),
                    },
                )
                return None
            upgraded = verdict
        added = {ticker: row for ticker, row in bars.items() if ticker not in existing.bars}
        if not added and upgraded is None:
            return None
        merged_bars = {**existing.bars, **added}
        # 공식값은 **결손만** 채운다(상위 소스 값 보존). v1 파일은 official 자체가 없어서,
        # 계보 승격과 함께 그 날짜의 공식 거래대금·시총이 처음으로 들어온다.
        merged_official = {
            **{ticker: pair for ticker, pair in official.items() if ticker in merged_bars},
            **existing.official,
        }
        merged_envelope = replace(
            existing.envelope,
            version=_CACHE_VERSION,
            source=_merge_sources(existing.envelope.source, envelope.source),
            price_basis=envelope.price_basis,
            symbol_count=len(merged_bars),
            supplemented_symbols=existing.envelope.supplemented_symbols + len(added),
            turnover_source=_turnover_source(merged_official),
            basis_upgrade_refusal=None if upgraded else existing.envelope.basis_upgrade_refusal,
        )
        if upgraded is not None:
            log.info(
                "market_ohlcv_cache_basis_upgraded",
                extra={
                    "date": date,
                    "existing_source": existing.envelope.source,
                    "incoming_source": envelope.source,
                    "price_basis": envelope.price_basis,
                    "overlap": upgraded.overlap,
                    "existing_symbols": len(existing.bars),
                    "added_symbols": len(added),
                    "detail": "unknown → 확정 기준 승격(겹치는 봉 전건 일치)",
                },
            )
        else:
            log.info(
                "market_ohlcv_cache_supplemented",
                extra={
                    "date": date,
                    "existing_source": existing.envelope.source,
                    "incoming_source": envelope.source,
                    "existing_symbols": len(existing.bars),
                    "added_symbols": len(added),
                },
            )
        return merged_bars, merged_official, merged_envelope

    def _record_basis_refusal(
        self, date: str, existing: _CachedDate, reason: str | None
    ) -> bool:
        """승격 거부 사유를 그 날짜 파일 envelope 에 각인한다(봉·기준·소스는 그대로).

        이미 같은 사유가 각인돼 있으면 쓰지 않는다(스캔마다 같은 파일을 다시 쓰지 않는다).
        반환값 = 이번에 실제로 각인했는지. 호출자는 **날짜 파일 lock 안**에서 부른다.
        """
        if reason is None or existing.envelope.basis_upgrade_refusal == reason:
            return False
        stamped = replace(
            existing.envelope, version=_CACHE_VERSION, basis_upgrade_refusal=reason
        )
        self._write_payload(self._date_file(date), existing.bars, existing.official, stamped)
        if date in self._meta:
            self._meta[date] = replace(stamped, symbol_count=len(existing.bars))
        return True

    def _needs_fetch(self, date: str) -> bool:
        """이 날짜를 (재)fetch 해야 하나 — 미캐시·손상·**근거 없는 빈 파일**만 True.

        구 구현은 ``bars == {}`` 를 무조건 캐시 히트로 봐서, 근거 없이 빈 채로 굳은 세션일이
        영구히 복구되지 않았다(실측 2건 — 20260603·20260717). 봉인 근거(``non_trading_reason``)가
        있는 파일만 히트로 인정한다. 근거가 있는 휴장일은 네트워크 0 으로 다시 봉인된다.
        """
        entry = self._load_entry(date)
        if entry is None:
            return True
        if entry.bars:
            return False
        return not entry.envelope.sealed_non_trading

    def warm(
        self, dates: Sequence[str], *, max_fetch: int | None = None, throttle_s: float = 0.0
    ) -> int:
        """캐시에 없는 날짜만 fetch·저장 후, 요청 날짜 전부를 메모리로 로드. 이번 호출의 fetch 수 반환.

        ``max_fetch`` = 이 호출에서 벌크 fetch 할 결측 날짜 상한(**최신 결측 우선** = 오늘봉 확보).
        None = 무제한(out-of-band warmup CLI 용 bulk backfill). 런타임 스캔은 작은 max_fetch 로
        non-blocking — 콜드 캐시면 history 부족 → provider 가 honest empty(§14 런타임/warmup 분리 동형).
        ``throttle_s`` = 연속 fetch 사이 sleep(초). warmup CLI 의 다콜 백필이 rate-limit/reset 을
        피하도록 완충(런타임 기본 0 = 무완충 — 증분 1~5콜은 throttle 불요).

        캘린더가 **확정한** 비거래일 봉인은 ``max_fetch`` 예산 밖에서 처리한다(W3-T1): 그 경로는
        소스를 부르지 않으므로(``fetch_ohlcv_by_ticker_with_source`` 가 캘린더에서 단락) 예산을
        먹으면 실제로 받아야 할 거래일만 밀린다. 주입 fetch(테스트·replay)는 비용을 알 수 없어
        예외 없이 예산 안에 둔다.
        """
        with self._lock:
            # Presence is not a cache hit: a corrupt/wrong-version file, or an empty file with no
            # calendar reason, must be refetched rather than permanently blocking repair merely
            # because its pathname exists.
            missing = [d for d in dates if self._needs_fetch(d)]
            free: list[str] = []
            if self._fetch is None:
                free = [d for d in missing if _non_trading_reason(d) is not None]
                missing = [d for d in missing if _non_trading_reason(d) is None]
            if max_fetch is not None:
                missing = missing[-max_fetch:]  # dates=오래된→최신 → 최신 결측 우선
            missing = free + missing
            fetched = 0
            for i, d in enumerate(missing):
                if self._fetch_and_store(d, overwrite=self._date_file(d).exists()) is not None:
                    fetched += 1
                if throttle_s > 0 and i < len(missing) - 1:
                    time.sleep(throttle_s)
            # 요청 날짜 전부를 디스크→메모리(거래일 데이터만; 비거래일/미캐시 제외)
            for d in dates:
                entry = self._load_entry(d)
                if entry is not None and entry.bars:
                    self._mem[d] = entry.bars
                    self._meta[d] = entry.envelope
                    self._official[d] = entry.official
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
        **읽기만** 한다 — 장외 오프라인 배치(SC-2 core 스크린·forward 측정)가 네트워크 없이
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
                    entry = self._load_entry(date)
                    if entry is None or not entry.bars:
                        continue  # 미캐시(None) 또는 빈 파일 — 거래일로 세지 않는다
                    self._mem[date] = entry.bars
                    self._meta[date] = entry.envelope
                    self._official[date] = entry.official
                available.append(date)
                if limit is not None and len(available) >= limit:
                    break
        return sorted(available)

    def cached_dates(self) -> list[str]:
        """디스크에 파일이 있는 **전 날짜**(빈 파일·봉인일 포함, 오름차순).

        :meth:`load_cached_trading_days` 는 거래일만 세고 메모리로 올리지만, 재계보화·수리는
        빈 파일과 캘린더 창 밖 날짜까지 봐야 한다(창 밖 날짜는 :meth:`warm` 이 영원히 안 본다 —
        실측: 2024-12 주말 5건이 그 이유로 v1 빈 파일로 남아 있었다).
        """
        if not self._dir.exists():
            return []
        dates = []
        for path in self._dir.glob(f"{self._prefix}_*.json"):
            date = path.stem.split("_")[-1]
            if len(date) == 8 and date.isdigit():
                dates.append(date)
        return sorted(dates)

    def relineage(
        self,
        dates: Sequence[str] | None = None,
        *,
        apply: bool = False,
        rebuild_mismatched: bool = False,
        throttle_s: float = 0.0,
    ) -> list[RelineageOutcome]:
        """계보 미상(v1·``unknown``) 날짜를 확정 소스와 대조해 승격/거부하고, 빈 파일을 수리한다.

        ``apply=False``(기본) = **읽기+대조만** 하는 dry-run(디스크 쓰기 0). ``apply=True`` 면
        같은 판정을 그대로 집행한다 — 승격·보충은 :meth:`store_snapshots`(라이브 write-through 와
        동일 경로), 봉인은 :meth:`_fetch_and_store`(캘린더 근거·네트워크 0)를 쓴다. 판정 로직을
        CLI 가 따로 구현하면 dry-run 과 실행이 갈라지므로 여기(SSOT)에 둔다.

        ``rebuild_mismatched=True`` = 대조 불일치(다른 기준으로 쓰인 것이 증명된) 날짜를 확정
        소스 스냅샷으로 **덮어쓴다**. 파괴적이라 ``apply`` 와 함께일 때만 동작한다.
        """
        targets = list(dates) if dates is not None else self.cached_dates()
        outcomes: list[RelineageOutcome] = []
        for index, date in enumerate(targets):
            outcomes.append(
                self._relineage_date(
                    date, apply=apply, rebuild_mismatched=rebuild_mismatched
                )
            )
            if throttle_s > 0 and index < len(targets) - 1:
                time.sleep(throttle_s)
        return outcomes

    def _relineage_date(
        self, date: str, *, apply: bool, rebuild_mismatched: bool
    ) -> RelineageOutcome:
        """한 날짜의 재계보화 판정(+``apply`` 면 집행). 소스 조회는 미상 날짜에서만 한다."""
        entry = self._load_entry(date)
        if entry is None:
            return RelineageOutcome(date, RELINEAGE_UNCACHED)
        if entry.envelope.sealed_non_trading:
            return RelineageOutcome(date, RELINEAGE_SEALED, reason=entry.envelope.non_trading_reason)
        if not entry.bars:
            reason = _non_trading_reason(date)
            if reason is None:
                # 근거 없는 빈 파일은 여기서 봉인하지 않는다(모름을 휴장으로 승격 금지 — S8-e).
                return RelineageOutcome(date, RELINEAGE_EMPTY_UNCONFIRMED)
            if not apply:
                return RelineageOutcome(date, RELINEAGE_SEALABLE, reason=reason)
            self._fetch_and_store(date, overwrite=True)  # 캘린더 단락 = 네트워크 0
            sealed = self.envelope(date)
            return RelineageOutcome(
                date,
                RELINEAGE_SEALED if sealed is not None and sealed.sealed_non_trading
                else RELINEAGE_SEALABLE,
                reason=reason,
            )
        if entry.envelope.price_basis != PRICE_BASIS_UNKNOWN:
            return RelineageOutcome(
                date,
                RELINEAGE_ALREADY_TYPED,
                existing_symbols=len(entry.bars),
                reason=entry.envelope.price_basis,
                source=entry.envelope.source,
            )
        fetched = self._fetch_merged_rows(date)
        if fetched is None:
            return RelineageOutcome(
                date, RELINEAGE_SOURCE_UNAVAILABLE, existing_symbols=len(entry.bars)
            )
        rows, source, _all_empty = fetched
        if not rows:
            return RelineageOutcome(
                date,
                RELINEAGE_SOURCE_EMPTY,
                existing_symbols=len(entry.bars),
                source=source,
            )
        basis = _basis_for_source(source)
        if basis == PRICE_BASIS_UNKNOWN:
            return RelineageOutcome(
                date,
                RELINEAGE_SOURCE_BASIS_UNKNOWN,
                existing_symbols=len(entry.bars),
                incoming_symbols=len(rows),
                source=source,
            )
        incoming_bars = {
            ticker: values
            for ticker, row in rows.items()
            if (values := _row_to_ohlcv(row)) is not None
        }
        verdict = _evaluate_basis_upgrade(entry.bars, incoming_bars)
        outcome = RelineageOutcome(
            date,
            RELINEAGE_PROMOTABLE if verdict.promote else RELINEAGE_REFUSED,
            reason=verdict.reason,
            existing_symbols=len(entry.bars),
            incoming_symbols=len(incoming_bars),
            overlap=verdict.overlap,
            mismatched=verdict.mismatched,
            source=source,
        )
        if not apply:
            return outcome
        if verdict.promote:
            self.store_snapshots(date, rows, source=source, price_basis=basis)
            return replace(outcome, verdict=RELINEAGE_PROMOTED)
        if rebuild_mismatched and verdict.mismatched:
            # 이미 받아 둔 확정 기준 스냅샷으로 그 날짜를 다시 쓴다(같은 날짜를 두 번 받지 않는다).
            self.store_snapshots(date, rows, source=source, price_basis=basis, overwrite=True)
            return replace(outcome, verdict=RELINEAGE_REBUILT)
        # 거부 사유를 파일에 각인한다(store_snapshots 가 같은 판정으로 다시 걸러 각인 경로를 탄다).
        self.store_snapshots(date, rows, source=source, price_basis=basis)
        return outcome

    def history_fetch(self, start: str, end: str, ticker: str) -> tuple[DailyBar, ...]:
        """캐시-백드 per-symbol history — [start,end] 완료 거래일의 ticker 일봉(오래된→최신).

        RS/factor 가 주입하는 ``history_fetch: (start,end,ticker) -> tuple[DailyBar]`` 계약과 동형
        (fetch_ohlcv_history 대체). 순수 in-memory 읽기(warm() 선행 필요) — per-symbol 네트워크 0.
        메모리 스냅은 인스턴스 lock 아래에서 뜬다(warm/write-through 가 다른 스레드에서 같은 dict 를
        갱신하는 동안 순회하면 RuntimeError 로 series 가 통째로 날아간다).

        조정기준이 **확정적으로 서로 다른** 날짜가 한 series 에 섞이면 그 종목을 omit 한다(S8-e):
        raw 와 adjusted 를 이어 붙인 수익률은 배당락·권리락 크기만큼 조용히 틀리고 그 값이 RS/factor
        랭킹 채널로 들어간다. v1(계보 미상) 날짜는 '다른 기준'으로 세지 않고 계보 감사
        (:meth:`price_basis_counts`)로만 드러낸다 — 그것까지 omit 하면 이관 기간에 축이 통째로 죽는다.
        """
        with self._lock:
            window = [
                (date, rows.get(ticker))
                for date, rows in self._mem.items()
                if start <= date <= end
            ]
            bases = {
                self._meta[date].price_basis
                for date, ohlcv in window
                if ohlcv is not None and date in self._meta
            }
        bars = [
            DailyBar(date=date, open=v[0], high=v[1], low=v[2], close=v[3], volume=v[4])
            for date, v in window
            if v is not None
        ]
        bars.sort(key=lambda b: b.date)  # 오래된→최신(detector·RS 계약)
        known_bases = bases - {PRICE_BASIS_UNKNOWN}
        if len(known_bases) > 1:
            log.warning(
                "market_ohlcv_cache_basis_mixed",
                extra={
                    "symbol": ticker,
                    "start": start,
                    "end": end,
                    "bases": sorted(known_bases),
                    "detail": "series omitted — 조정기준이 섞인 수익률을 랭킹 채널에 넣지 않는다",
                },
            )
            return ()
        # F-A: 미수정 벌크의 split/유상 불연속 종목은 series 신뢰불가 → honest omit(오랭킹 방지).
        if _has_corporate_action_gap(bars):
            return ()
        return tuple(bars)


def _run_relineage(
    cache: MarketOhlcvCache,
    *,
    apply: bool,
    rebuild_mismatched: bool,
    throttle_s: float,
) -> int:
    """``--relineage`` 실행부 — 판정 집계 리포트를 stdout 과 로그에 낸다(판정 SSOT 는 캐시 클래스).

    dry-run 이 기본이라 아무것도 쓰지 않고 "무엇이 승격 가능한가/왜 거부되나"만 낸다. 거부·수리
    필요 날짜는 **전량** 나열한다(대표 몇 건만 보이면 남은 것을 모르는 채 실행하게 된다).
    """
    dates = cache.cached_dates()
    log.info(
        "market_ohlcv_relineage_start",
        extra={"cache_dir": str(cache.cache_dir), "dates": len(dates), "apply": apply,
               "rebuild_mismatched": rebuild_mismatched},
    )
    outcomes = cache.relineage(
        dates,
        apply=apply,
        rebuild_mismatched=rebuild_mismatched,
        throttle_s=throttle_s,
    )
    counts: dict[str, int] = {}
    for outcome in outcomes:
        counts[outcome.verdict] = counts.get(outcome.verdict, 0) + 1
    print(f"# relineage {'APPLY' if apply else 'DRY-RUN'} — {cache.cache_dir} ({len(dates)} dates)")
    for verdict, count in sorted(counts.items()):
        print(f"{verdict:24s} {count:5d}")
    detailed = [
        o for o in outcomes
        if o.verdict in (
            RELINEAGE_REFUSED, RELINEAGE_REBUILT, RELINEAGE_EMPTY_UNCONFIRMED,
            RELINEAGE_SOURCE_UNAVAILABLE, RELINEAGE_SOURCE_EMPTY,
            RELINEAGE_SOURCE_BASIS_UNKNOWN,
        )
    ]
    if detailed:
        print("# date      verdict                  reason                         "
              "existing incoming overlap mismatched")
        for o in detailed:
            print(
                f"{o.date}  {o.verdict:24s} {o.reason or '-':30s} "
                f"{o.existing_symbols:8d} {o.incoming_symbols:8d} {o.overlap:7d} {o.mismatched:10d}"
            )
    log.info("market_ohlcv_relineage_done", extra={"apply": apply, "counts": counts})
    return 0


def main(argv: list[str] | None = None) -> int:
    """out-of-band 벌크 백필 CLI — 콜드 캐시를 full lookback 만큼 채운다(스캔 hot-path 밖·throttled).

    **로그인 없음(DK-18 S8-b)**: 구 버전은 KRX MDC 세션(``authenticate_krx``·KRX_ID/KRX_PW)을 만들고
    pykrx 로 받았다. 이제 env 에서 쓰는 값은 **``KRX_OPENAPI_KEY`` 하나**(키 방식 Open API)이고,
    키가 없으면 로컬 아카이브만으로 채운다. pykrx 전용 hang 가드(``_install_scan_net_timeout``)도
    함께 제거했다 — httpx 전송이 항상 유한 timeout 을 건다(``krx_openapi_client.http_get_json``).
    실행:
      ``python -m trade.observe.providers.krx_ohlcv_cache --env-file env/trade.env``
    (기본 lookback 620 cal·throttle 0.4s·market KR — 장외/주말에 1회 돌려 캐시를 데운다.)

    **재계보화 모드(W3-T1 · ``--relineage``)**: 계보 미상(v1) 날짜를 확정 소스와 대조해 승격하고,
    캘린더 근거가 있는 빈 파일을 봉인한다. 기본은 **dry-run**(디스크 쓰기 0)이고 ``--apply`` 가
    있어야 집행한다. 대상은 캘린더 창이 아니라 **디스크에 있는 전 날짜**다(창 밖 날짜는 warm 이
    영원히 보지 않는다). ``--rebuild-mismatched`` 는 대조 불일치로 '다른 기준'이 증명된 날짜를
    확정 소스 스냅샷으로 덮어쓴다(파괴적 — ``--apply`` 와 함께일 때만).
    """
    import argparse

    from stockbot.markets.kr.sources.krx_ohlcv import DailySourceConfig, configure_daily_source
    from stockbot.markets.kr.sources.krx_rs_provider import _submarkets
    from stockbot.shared.paths import market_ohlcv_cache_dir
    from stockbot.shared.utils.env_loader import load_env
    from stockbot.shared.utils.logging import configure_logging

    p = argparse.ArgumentParser(
        prog="stockbot.markets.kr.sources.krx_ohlcv_cache",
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
    p.add_argument(
        "--cache-dir", default=None,
        help="캐시 디렉터리 직접 지정(기본 = DATA_STATE_DIR 파생 — 복제본 리허설용)",
    )
    p.add_argument(
        "--relineage", action="store_true",
        help="계보 미상(v1) 날짜 재계보화 모드(기본 dry-run — 백필 warm 은 건너뛴다)",
    )
    p.add_argument(
        "--apply", action="store_true",
        help="--relineage 판정을 실제로 집행(없으면 리포트만)",
    )
    p.add_argument(
        "--rebuild-mismatched", action="store_true",
        help="--apply 와 함께 — 대조 불일치 날짜를 확정 소스로 재수집(덮어쓰기, 파괴적)",
    )
    p.add_argument("--log-json", action="store_true")
    args = p.parse_args(argv)
    if args.apply and not args.relineage:
        log.error("--apply 는 --relineage 모드에서만 쓴다")
        return 2
    if args.rebuild_mismatched and not args.apply:
        log.error("--rebuild-mismatched 는 --apply 와 함께여야 한다(파괴적 쓰기)")
        return 2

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
        args.cache_dir
        or market_ohlcv_cache_dir(settings.get("DATA_STATE_DIR", None) or None),
        submarkets,
        prefix=args.market,
    )
    if args.relineage:
        return _run_relineage(
            cache,
            apply=args.apply,
            rebuild_mismatched=args.rebuild_mismatched,
            throttle_s=args.throttle_ms / 1000.0,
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
        extra={
            "market": args.market,
            "fetched": fetched,
            "window_dates": len(dates),
            "price_basis_counts": cache.price_basis_counts(dates),
        },
    )
    return 0


__all__ = [
    "BASIS_UPGRADE_INSUFFICIENT_OVERLAP",
    "BASIS_UPGRADE_MISMATCH",
    "NON_TRADING_WEEKEND",
    "NON_TRADING_XKRX_HOLIDAY",
    "PRICE_BASIS_ADJUSTED",
    "PRICE_BASIS_RAW",
    "PRICE_BASIS_UNKNOWN",
    "SOURCE_INJECTED",
    "SOURCE_KIS_SWEEP",
    "SOURCE_KRX_OPENAPI",
    "SOURCE_LOCAL_ARCHIVE",
    "SOURCE_NON_TRADING_DAY",
    "SOURCE_UNKNOWN",
    "BasisUpgradeVerdict",
    "CacheEnvelope",
    "MarketOhlcvCache",
    "RelineageOutcome",
    "calendar_dates",
    "main",
]


if __name__ == "__main__":
    import sys

    sys.exit(main())
