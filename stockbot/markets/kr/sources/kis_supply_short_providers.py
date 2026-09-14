"""KIS 일별 수급(투자자 순매수)·공매도 거래 provider — KRX 스크래핑 대체 (SH-8.12 그룹 A).

**목적**(owner 2026-07-22): *"krx가 하고있는거 kis로 대체할수있는거 전부 대체하자 실시간으로
파악가능하게"*. KRX 경로(pykrx/MDC)는 로그인 스크래핑 의존이라 SH-8.5 에서 코스닥 지수를
5거래일 연속 결손시켰다. 같은 시각 KIS 는 정상 반환했다 → 수급 1차를 KIS 로 뒤집었고(SH-8.12),
**RD-8.9 에서 KRX 폴백을 제거해 KIS 단일 소스**가 됐다(KRX 공지 2026-06-01 비공식 라이브러리 금지).

수급은 owner 가 *"KR 정밀 트레이더 핵심 축"* 으로 지정한 신호축이다(`flow_V2/PLAN.md`).

## 실응답 확정 (2026-07-22 · `scripts/probe_kis_krx_replacement.py --fields` · 추측 0)

### ① 종목별 투자자 = 수급   TR ``FHKST01010900``
``/uapi/domestic-stock/v1/quotations/inquire-investor``
params ``{FID_COND_MRKT_DIV_CODE: "J", FID_INPUT_ISCD: <6자리>}`` (날짜 파라미터 **없음**)
→ ``output`` = 30행 **NEWEST-FIRST**, 값은 전부 문자열. 005930 실응답 발췌::

    {'stck_bsop_date': '20260721', 'stck_clpr': '259000',
     'frgn_ntby_qty': '1943936',      'orgn_ntby_qty': '1823763',      # 순매수 수량(주)
     'frgn_ntby_tr_pbmn': '500751',   'orgn_ntby_tr_pbmn': '468826',   # 순매수 대금
     'prsn_ntby_qty': '-3654326', ...}

``_tr_pbmn`` 단위 = **백만원**(실측 대조: 1,943,936주 x 259,000원 = 503,479백만원 vs 필드
500,751 — 평균단가 차이 범위 내 정합. KIS 공식 문서 단위 표기는 **미확인**). 단위는 계약상
무해하다 — ``InvestorFlowDay`` 는 *"어댑터가 두 필드를 같은 단위로 채우면 streak/가속 판정이
불변"* 이고(supply_flow.py:31) ``compute_supply_flow_signal`` 은 부호와 **시리즈 내** 상대크기만
쓴다(절대 임계 없음). KRX 어댑터(원 단위)와 스케일이 달라도 신호는 동일하다.

**대금(``_tr_pbmn``)을 쓴다 — 수량이 아니라.** 구 KRX 어댑터가 순매수 *거래대금* 을 썼으므로
소스 전환 전후로 지표 의미(부호·시리즈 내 상대크기)가 바뀌지 않게 맞춘 선택이다.

### ② 공매도  TR ``FHPST04830000``
``/uapi/domestic-stock/v1/quotations/daily-short-sale``
params ``{FID_COND_MRKT_DIV_CODE, FID_INPUT_ISCD, FID_INPUT_DATE_1, FID_INPUT_DATE_2}``
→ ``output2`` = 일자별 **NEWEST-FIRST**. 005930 실응답 발췌::

    {'stck_bsop_date': '20260721', 'ssts_cntg_qty': '463986',   # 공매도 체결 수량(주)
     'ssts_vol_rlim': '2.28',                                   # 공매도 거래량 비중(%)
     'acml_ssts_cntg_qty': '3661054', 'acml_ssts_cntg_qty_rlim': '2.63', ...}

⚠️ **이것은 KRX 공매도 *잔고* 의 대체재가 아니다 — 다른 지표다.**

    KRX ``get_shorting_balance_by_date``  → **잔고**: 미상환 공매도잔고 / 상장주식수 (%)
    KIS ``daily-short-sale``              → **거래**: 그날 공매도 체결량 / 거래량 (%)

``compute_short_signal`` 은 비중의 상대변화를 *"급증=잔고 리스크 / 급감=커버=스퀴즈 연료"* 로
해석한다(short_interest.py:15-17). 공매도 *거래* 비중이 줄어든 것은 **커버가 아니다**(신규
공매도 유입이 줄었을 뿐, 미상환 잔고는 그대로일 수 있다). 그래서 이 provider 를
``ShortInterestProvider`` seam(``get_short_balances``)에 끼우지 않는다 — 끼우면 지표 이름만
같고 의미가 뒤바뀐 조용한 오염이 된다. 별도 타입(``ShortSaleDay``)·별도 메서드
(``get_short_sale_days``)로 노출하고, 소비자 배선은 owner/lead 판정 사항으로 남긴다.

**2026-08-02 갱신**: KIS 공매도 *잔고* TR 은 계속 **미발견**이다. 대신 **대차거래 잔고**
(``HHPST074500C0`` daily-loan-trans · 미상환 대차 ``rmnd_stcn``)를 실측 확인했다
(``scripts/probe_kis_research_axes.py``). 대차잔고는 공매도의 **재고 대용**이지 공매도 잔고
자체가 아니므로(대차 후 공매도하지 않을 수 있다) ``ShortInterestProvider`` seam 에 넣지 않고
리포트 전용 축(``ShortFlowSeries.loan_rows``)으로만 쓴다.
→ ``KrxShortInterestProvider`` 가 공매도 잔고의 유일 소스로 계속 유지된다.

대신 KIS 쪽 강점은 **신선도**다: KRX 잔고는 공시지연 T+6 인데(krx_supply_short_providers 의
``_SHORT_LOOKBACK_CALENDAR_DAYS`` 주석) 이 응답은 당일(20260721) 행을 준다 — owner 의
*"실시간으로 파악가능하게"* 에 해당하는 축.

## 실제 소비 경로 (2026-07-22 배선 · RD-8.9 에서 KRX 폴백 제거)

    trade/observe/orchestration/live_providers.py::build_supply_flow_provider(client=...)
      → KisSupplyFlowProvider (**KIS 단일 소스** — 구 pykrx 폴백 제거)
      → trade/infra/scan_orchestration.py::_build_supply_flow_provider_or_none
        → ScannerProviderBundle(supply=) → run_scan → enrich → 수급 soft 태그
    관측: 같은 파일의 ``supply_flow_systemic_failure`` back-stop 이 ``had_systemic_failure``
    (KIS 전멸)를 읽는다. KIS 자격증명 부재 = provider ``None``(정직 실패·태그 무생산).

## 공매도 **거래량** 축의 소비자 배선 (DK-18 S12-c · 2026-09-05 — 구 "의도적으로 미배선" 해소)

``KisShortSaleVolumeProvider`` 는 이제 스캐너 신호 경로에 **배선돼 있다**. 단 배선된 자리는 공매도
*잔고* 자리가 **아니다** — 그 오염(§②)은 구조로 계속 막혀 있다:

  * 잔고 seam(``ShortInterestProvider.get_short_balances``)은 여전히 구현하지 않는다 →
    ``compute_short_signal`` 은 이 값을 **영원히 보지 못한다**(SHORT_SURGE_RISK/SHORT_COVER_CANDIDATE
    는 잔고 소스가 살아날 때까지 계속 absent).
  * 대신 **별 태그·별 vote**(``enrich.flow.short_sale_ratio_vote`` · engine_name
    ``short_sale_volume`` · ``SHORT_SALE_RATIO_HIGH``/``LOW``)로만 나간다. 태그 어휘가 겹치지 않으므로
    측정·표면 어디서도 두 지표가 한 축으로 합쳐지지 않는다.
  * 노출 능력은 ``short_sale_ratio_percentile`` 하나이고, 조립 경계는 이 provider 를
    ``KisSupplyFlowProvider.attach_short_sale`` 로 수급 provider 에 실어 보낸다(같은 client·같은
    cadence·같은 상위 N 콜 예산).

같은 TR(``FHPST04830000``)의 **리포트 투영**(2026-08-02 배선)도 그대로다: ``kis_research_axes.
parse_short_sale_rows`` → ``CompanyAnalysis.short_flow.sale_rows``(금액·평균가·누적까지 전체 필드).

## 설계
순수 파서 + thin fetch 래퍼 분리(kis_frgnmem_provider 동형) → 무네트워크
테스트. 캐시·프로세스락·scan-scoped breaker 는 소스 중립 기반 ``DailySeriesProvider`` 재사용
(이원화 0). fail-loud: 필수 필드 부재 = 스키마 드리프트 → ``KisSupplyShortParseError``(조용한
0 강등 금지). 빈 ``output`` = 실패로 계수(기반 클래스 계약 — 빈 응답을 성공으로 캐시하면
그날 내내 빈 값을 서빙한다).
"""
from __future__ import annotations

import math
from bisect import bisect_left, bisect_right
from collections.abc import Sequence
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.markets.kr.sources.krx_supply_short_providers import DailySeriesProvider
from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.shared.utils.logging import get_logger
from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay

log = get_logger(__name__)

# probe 실측 확정(2026-07-22). 추측 아님 — 모듈 docstring 에 원응답 발췌.
INVESTOR_TR_ID = "FHKST01010900"
INVESTOR_PATH = "/uapi/domestic-stock/v1/quotations/inquire-investor"
SHORT_SALE_TR_ID = "FHPST04830000"
SHORT_SALE_PATH = "/uapi/domestic-stock/v1/quotations/daily-short-sale"
_MARKET_DIV = "J"  # KRX

_KEY_DATE = "stck_bsop_date"
# 순매수 **거래대금**(KRX 어댑터와 동일 의미 — 모듈 docstring §① 참조).
_KEY_FOREIGN_NET = "frgn_ntby_tr_pbmn"
_KEY_INST_NET = "orgn_ntby_tr_pbmn"
# 공매도 **거래**(잔고 아님 — 모듈 docstring §② 경고 참조).
_KEY_SHORT_VOL_RATIO = "ssts_vol_rlim"
_KEY_SHORT_QTY = "ssts_cntg_qty"


class KisSupplyShortParseError(RuntimeError):
    """KIS 수급/공매도 응답 스키마 깨짐 — output 컨테이너 부재, 필수 필드 전멸 등. fail-loud."""


@dataclass(frozen=True)
class ShortSaleDay:
    """하루치 공매도 **거래**(체결) — KRX 공매도 *잔고*(``ShortBalanceDay``)와 다른 지표다.

    두 타입을 절대 섞지 않기 위해 이름·필드명을 의도적으로 다르게 둔다(모듈 docstring §②).

    short_volume_ratio_pct = 공매도 체결량 / 전체 거래량 (%, KIS ``ssts_vol_rlim``).
    short_volume_qty = 공매도 체결 수량(주, KIS ``ssts_cntg_qty``). 없으면 NaN.
    date = YYYYMMDD.
    """

    date: str
    short_volume_ratio_pct: float
    short_volume_qty: float = math.nan


def _to_float(v: Any) -> float:
    """KIS 문자열 숫자 → float. 빈/비수치 → NaN(0 으로 강등하지 않는다 — 원칙 D)."""
    try:
        return float(str(v).strip())
    except (TypeError, ValueError):
        return math.nan


def _date_of(row: dict[str, Any]) -> str:
    raw = str(row.get(_KEY_DATE) or "").strip()
    digits = "".join(ch for ch in raw if ch.isdigit())
    return digits[:8] if len(digits) >= 8 else ""


def extract_kis_rows(payload: Any, container: str) -> list[dict[str, Any]]:
    """envelope 에서 행 리스트를 꺼낸다. 컨테이너 자체가 없으면 스키마 드리프트 → fail-loud.

    빈 리스트는 정상 형태로 취급한다(휴장 구간·신규상장 등) — 호출자/기반 클래스가 '빈 응답'을
    실패로 계수하므로 여기서 예외를 던지면 breaker 사유가 뭉개진다.
    """
    if not isinstance(payload, dict):
        raise KisSupplyShortParseError(
            f"KIS envelope is not a dict (got {type(payload).__name__})"
        )
    if container not in payload:
        raise KisSupplyShortParseError(
            f"KIS envelope missing {container!r}; got keys {sorted(payload)}"
        )
    rows = payload.get(container)
    if rows is None:
        return []
    if not isinstance(rows, list):
        raise KisSupplyShortParseError(
            f"KIS {container!r} is not a list (got {type(rows).__name__})"
        )
    return [r for r in rows if isinstance(r, dict)]


def require_kis_row_keys(rows: Sequence[dict[str, Any]], keys: Sequence[str], container: str) -> None:
    """행이 하나라도 있는데 필수 키가 **전 행에서** 없으면 스키마 드리프트 → fail-loud.

    개별 행의 결측은 파서가 행 단위로 버린다(부분 결손은 정상 발생). 전 행 결측만 이름 변경·
    TR 교체 같은 계약 파손이며, 이때 조용히 빈 리스트를 돌려주면 알파가 소리 없이 사라진다.
    """
    if not rows:
        return
    for key in keys:
        if not any(key in row for row in rows):
            raise KisSupplyShortParseError(
                f"KIS {container} rows missing required field {key!r}; "
                f"got fields {sorted(rows[0])}"
            )


def parse_kis_investor_flow(payload: Any) -> list[InvestorFlowDay]:
    """KIS inquire-investor envelope → ``InvestorFlowDay`` 리스트(**날짜 오름차순**).

    KIS 응답은 NEWEST-FIRST 라 뒤집는다 — ``compute_supply_flow_signal`` 은 오름차순
    (마지막=최신)을 계약으로 요구한다(supply_flow.py:"flows: **오름차순**").
    날짜가 없거나 두 net 이 모두 NaN 인 행은 버린다(날조 금지). 필수 필드 전 행 부재 →
    ``KisSupplyShortParseError``.
    """
    rows = extract_kis_rows(payload, "output")
    require_kis_row_keys(rows, (_KEY_DATE, _KEY_FOREIGN_NET, _KEY_INST_NET), "output")

    out: list[InvestorFlowDay] = []
    for row in rows:
        date = _date_of(row)
        if not date:
            continue
        foreign = _to_float(row.get(_KEY_FOREIGN_NET))
        inst = _to_float(row.get(_KEY_INST_NET))
        if math.isnan(foreign) and math.isnan(inst):
            continue  # 두 값 다 없는 행 = 정보 0(0.0 으로 채우면 streak 를 거짓으로 끊거나 잇는다)
        out.append(InvestorFlowDay(date=date, foreign_net=foreign, inst_net=inst))
    out.sort(key=lambda d: d.date)
    return out


def parse_kis_short_sale(payload: Any) -> list[ShortSaleDay]:
    """KIS daily-short-sale envelope → ``ShortSaleDay`` 리스트(**날짜 오름차순**).

    ⚠️ 반환 지표는 공매도 **거래**(체결) 비중이지 잔고가 아니다(모듈 docstring §②).
    ``output2``(일자별 시계열)만 읽는다 — ``output1`` 은 현재가 요약이라 시계열이 아니다.
    """
    rows = extract_kis_rows(payload, "output2")
    require_kis_row_keys(rows, (_KEY_DATE, _KEY_SHORT_VOL_RATIO), "output2")

    out: list[ShortSaleDay] = []
    for row in rows:
        date = _date_of(row)
        if not date:
            continue
        ratio = _to_float(row.get(_KEY_SHORT_VOL_RATIO))
        if math.isnan(ratio):
            continue  # 비중이 핵심 측정치 — 없으면 행을 버린다(0 강등은 "공매도 없음" 거짓말)
        out.append(
            ShortSaleDay(
                date=date,
                short_volume_ratio_pct=ratio,
                short_volume_qty=_to_float(row.get(_KEY_SHORT_QTY)),
            )
        )
    out.sort(key=lambda d: d.date)
    return out


def fetch_kis_investor_flow(
    client: KisReadOnlyClient,
    symbol: str,
    start: str,
    end: str,
    *,
    market_div: str = _MARKET_DIV,
) -> list[InvestorFlowDay]:
    """KIS 종목별 투자자 1콜 → ``[start, end]`` 구간 ``InvestorFlowDay``(오름차순).

    이 TR 은 **날짜 파라미터를 받지 않고** 최근 30 거래일을 통째로 준다(실측). 호출자가 준
    창으로 잘라 KRX 어댑터와 같은 구간 계약을 유지한다 — 같은 날 같은 종목이 어느 소스로
    오든 동일 창을 보게 해 신호가 소스에 따라 흔들리지 않게 한다.
    """
    payload = client.query(
        tr_id=INVESTOR_TR_ID,
        path=INVESTOR_PATH,
        params={"FID_COND_MRKT_DIV_CODE": market_div, "FID_INPUT_ISCD": symbol},
    )
    return [d for d in parse_kis_investor_flow(payload) if start <= d.date <= end]


def fetch_kis_short_sale(
    client: KisReadOnlyClient,
    symbol: str,
    start: str,
    end: str,
    *,
    market_div: str = _MARKET_DIV,
) -> list[ShortSaleDay]:
    """KIS 공매도 일별추이 1콜 → ``[start, end]`` 구간 ``ShortSaleDay``(오름차순).

    이 TR 은 날짜 창을 직접 받으므로 그대로 넘긴다. 응답이 창 밖 행을 섞어 보내는 경우를
    대비해 파싱 후에도 창으로 한 번 더 자른다(방어적·비용 0).
    """
    payload = client.query(
        tr_id=SHORT_SALE_TR_ID,
        path=SHORT_SALE_PATH,
        params={
            "FID_COND_MRKT_DIV_CODE": market_div,
            "FID_INPUT_ISCD": symbol,
            "FID_INPUT_DATE_1": start,
            "FID_INPUT_DATE_2": end,
        },
    )
    return [d for d in parse_kis_short_sale(payload) if start <= d.date <= end]


# ── 횡단면 percentile 참조 분포 (DK-18 S12-c) ───────────────────────────────────────
# 왜 provider 가 계산하나: 이 축의 정규화·순위는 **데이터 계층 사실**(같은 소스·같은 창·같은 단위)이고,
# 신호 계층(enrich/flow)은 그 percentile 에 임계를 걸어 태그만 붙인다(momentum 축의
# ResidualMomentumProvider 관행 — "provider 가 스캔당 1회 cross-sectional 계산, 룩업은 캐시").
#
# 참조 코호트 = **직전 세션의 일 캐시 파일 전 심볼**(이 파일 자체가 그날 스캔이 실제로 조회한
# 상위 N 코호트다). 같은 날 캐시를 참조로 쓰지 않는 이유가 핵심이다: 캐시는 스캔이 돌면서 **점진적으로
# 채워지므로**, 같은 날 파일을 참조로 삼으면 먼저 평가된 심볼일수록 작은 모집단과 비교돼
# **심볼 처리 순서가 태그를 바꾼다**(비결정론). 직전 세션 파일은 이미 닫혀 불변이므로 순서 무관·
# 재현 가능하고, look-ahead 도 구조적으로 불가능하다(과거 자료만 본다).
# 대가 = 참조 분포가 하루 낡는다. 실측(9/3 n=134 vs 9/4 n=155 · 아래 지표 정의):
#   p20 -4.33 → -4.57 · p50 -0.91 → -0.80 · p80 +2.10 → +2.66
# 분위수가 하루 사이 안정적이라 컷의 의미가 유지된다. 표본 부족(<30)·참조 파일 과노후(>10일)면
# **percentile 을 내지 않는다**(None = "못 쟀다" — 원칙 D, 억지 순위를 만들지 않는다).
_REFERENCE_MIN_SYMBOLS = 30      # candidate_ranker.normalize_batch 의 N<30 무효화 관행과 동일 floor
_REFERENCE_MAX_AGE_DAYS = 10     # 주말+단기 연휴 커버. 그 이상 = 파이프 정지 → 무순위(정직)
_STRENGTH_WINDOW_DAYS = 5        # "최근 5거래일 순매수 합"(spec) — 창은 캐시 시계열(~10행) 안에 든다


def _finite(x: object) -> bool:
    return isinstance(x, (int, float)) and math.isfinite(x)


def normalized_supply_strength(
    rows: Sequence[InvestorFlowDay], window: int = _STRENGTH_WINDOW_DAYS
) -> float | None:
    """최근 ``window`` 거래일 (외인+기관) 순매수 합 ÷ 그 종목의 평소 일 흐름 크기 → 무차원 강도.

    분모 = 창 전체의 **일별 |외인+기관| 평균**. ADV(거래대금)로 나누는 것이 교과서적이지만 이
    seam 에는 봉 데이터가 없다(``enrich_supply_short`` 은 심볼·거래일만 받는다) — 그래서 **같은
    시계열이 스스로 주는 스케일**을 분모로 쓴다. 효과는 동일하다: 삼성전자의 500,000(백만원)과
    소형주의 500 이 "평소 대비 몇 일치 순매수인가"라는 같은 축으로 비교된다(size 제거).
    부호는 그대로 보존해 순매도(음수)도 하위 꼬리로 측정된다.

    비유한(NaN/inf) 값은 0 으로 본다(``compute_supply_flow_signal._net`` 과 동일 규약 — 데이터 갭이
    강도를 조용히 부풀리지 않게). 행 부족(<window)·분모 0(전 구간 무거래) → None(못 잼).
    """
    if window < 1 or len(rows) < window:
        return None
    combined = [
        (float(r.foreign_net) if _finite(r.foreign_net) else 0.0)
        + (float(r.inst_net) if _finite(r.inst_net) else 0.0)
        for r in rows
    ]
    denominator = sum(abs(v) for v in combined) / len(combined)
    if denominator <= 0.0:
        return None
    return sum(combined[-window:]) / denominator


def short_sale_ratio_level(
    rows: Sequence[ShortSaleDay], window: int = _STRENGTH_WINDOW_DAYS
) -> float | None:
    """최근 ``window`` 거래일 공매도 **거래 비중**(체결량/거래량 %)의 평균. 행 부족/전량 결측 → None.

    하루치 대신 평균을 쓰는 이유 = 단일 세션의 비중은 대량 프로그램 매매 한 건에도 크게 튄다(측정
    대상은 '오늘 튀었나'가 아니라 '이 종목에 공매도 압력이 실려 있나'). 창은 강도 축과 동일하게 둔다.
    """
    if window < 1 or len(rows) < window:
        return None
    vals = [
        float(r.short_volume_ratio_pct)
        for r in rows[-window:]
        if _finite(r.short_volume_ratio_pct)
    ]
    if not vals:
        return None
    return sum(vals) / len(vals)


class _CrossSectionPercentile:
    """직전 세션 캐시 파일을 참조 분포로 쓰는 percentile 믹스인(``DailySeriesProvider`` 전용).

    서브클래스는 ``_metric(rows) -> float | None`` 만 구현한다. 참조 분포는 (거래일 기준) **스캔당
    1회** 계산해 메모한다 — 심볼마다 파일을 다시 읽지 않는다. 네트워크 콜 0(디스크 캐시만 읽는다).
    """

    cache_dir: Path
    _cache_prefix: str
    _failure_event: str
    _lock: Any
    _xsec_reference: dict[str, tuple[float, ...] | None]

    def _metric(self, rows: Sequence[Any]) -> float | None:
        raise NotImplementedError

    def _deserialize(self, row: dict[str, Any]) -> Any:
        raise NotImplementedError

    def _reference_date(self, trading_date: str) -> str | None:
        """``trading_date`` **이전**의 가장 최근 일 캐시 파일 날짜. 없거나 너무 낡으면 None."""
        latest: str | None = None
        try:
            names = [p.name for p in self.cache_dir.glob(f"{self._cache_prefix}_*.json")]
        except OSError:
            return None
        prefix_len = len(self._cache_prefix) + 1
        for name in names:
            stem = name[prefix_len:-5]  # <prefix>_<YYYYMMDD>.json
            if len(stem) != 8 or not stem.isdigit() or stem >= trading_date:
                continue
            if latest is None or stem > latest:
                latest = stem
        if latest is None:
            return None
        try:
            age = (
                datetime.strptime(trading_date, "%Y%m%d").date()
                - datetime.strptime(latest, "%Y%m%d").date()
            ).days
        except ValueError:
            return None
        return latest if age <= _REFERENCE_MAX_AGE_DAYS else None

    def _reference_values(self, trading_date: str) -> tuple[float, ...] | None:
        """참조 분포(정렬된 metric 값들). 표본<30·파일 부재/손상 → None(무순위·정직)."""
        with self._lock:
            memo = self._xsec_reference
            if trading_date in memo:
                return memo[trading_date]
        values = self._compute_reference_values(trading_date)
        with self._lock:
            self._xsec_reference[trading_date] = values
        return values

    def _compute_reference_values(self, trading_date: str) -> tuple[float, ...] | None:
        ref_date = self._reference_date(trading_date)
        if ref_date is None:
            log.info(
                "%s_percentile_no_reference",
                self._failure_event,
                extra={"trading_date": trading_date, "reason": "NO_PRIOR_SESSION_CACHE"},
            )
            return None
        try:
            payload = read_json_or_none(self.cache_dir / f"{self._cache_prefix}_{ref_date}.json")
        except Exception:
            payload = None
        bars = payload.get("bars") if isinstance(payload, dict) else None
        if not isinstance(bars, dict):
            return None
        values: list[float] = []
        for raw_rows in bars.values():
            if not isinstance(raw_rows, list) or any(not isinstance(r, dict) for r in raw_rows):
                continue
            try:
                rows = [self._deserialize(r) for r in raw_rows]
            except (TypeError, ValueError):
                continue
            v = self._metric(rows)
            if v is not None:
                values.append(v)
        if len(values) < _REFERENCE_MIN_SYMBOLS:
            log.info(
                "%s_percentile_no_reference",
                self._failure_event,
                extra={"trading_date": trading_date, "reference_date": ref_date,
                       "symbols": len(values), "reason": "REFERENCE_SAMPLE_TOO_SMALL"},
            )
            return None
        values.sort()
        return tuple(values)

    def _percentile_of(self, value: float, trading_date: str) -> float | None:
        """참조 분포에서 ``value`` 의 percentile(0-100). 동점은 구간 중앙(left/right 평균)으로 본다."""
        reference = self._reference_values(trading_date)
        if not reference:
            return None
        lo = bisect_left(reference, value)
        hi = bisect_right(reference, value)
        return 100.0 * (lo + hi) / (2.0 * len(reference))


class KisSupplyFlowProvider(_CrossSectionPercentile, DailySeriesProvider[InvestorFlowDay]):
    """KIS 일별 투자자 순매수 provider — 수급 축의 **유일 소스**(RD-8.9).

    ``SupplyFlowProvider`` 프로토콜(``get_investor_flows(symbol, trading_date)``)을 그대로
    만족하므로 소비자(enrich/flow.py)는 소스 전환을 모른다. 캐시/브레이커는 기반 클래스.
    """

    name = "kis_supply_flow"
    capabilities = frozenset({"supply_flow", "supply_strength_percentile"})
    _cache_prefix = "KR_supply_flow_kis"
    _failure_event = "kis_supply_flow"

    def __init__(self, cache_dir: Any, client: KisReadOnlyClient, **kwargs: Any) -> None:
        super().__init__(cache_dir, **kwargs)
        self._client = client
        self._xsec_reference: dict[str, tuple[float, ...] | None] = {}
        self._short_sale: KisShortSaleVolumeProvider | None = None

    def _fetch(self, symbol: str, start: str, end: str) -> Sequence[InvestorFlowDay]:
        return fetch_kis_investor_flow(self._client, symbol, start, end)

    def _metric(self, rows: Sequence[Any]) -> float | None:
        return normalized_supply_strength(rows)

    def supply_strength_percentile(self, symbol: str, trading_date: str) -> float | None:
        """수급 연속 강도의 횡단면 percentile(0-100). 미랭크(참조 부재/시계열 부족) → None.

        ``_get`` 은 (심볼, 거래일) 메모/일캐시라 enrich 가 방금 ``get_investor_flows`` 로 받아 온
        시계열을 그대로 재사용한다 — **추가 콜 0**.
        """
        normalized = trading_date.replace("-", "")
        value = self._metric(self._get(symbol, normalized))
        if value is None:
            return None
        return self._percentile_of(value, normalized)

    def attach_short_sale(self, provider: KisShortSaleVolumeProvider) -> None:
        """공매도 **거래량** provider 를 동반 능력으로 붙인다(조립 경계 = ``scan_orchestration``).

        같은 KIS quote client·같은 daily cadence·같은 상위 N 콜 예산을 쓰는 축이라 수급 provider 에
        실어 ENRICH seam 까지 흘린다. ⚠️ 이것은 공매도 **잔고**(``ShortInterestProvider``) 자리를
        채우는 것이 **아니다** — 잔고 소비자(``compute_short_signal``)는 이 값을 영원히 보지 않으며,
        노출되는 능력은 ``short_sale_ratio_percentile`` 하나뿐이다(모듈 docstring §②).
        """
        self._short_sale = provider

    def short_sale_ratio_percentile(
        self, symbol: str, trading_date: str
    ) -> tuple[float, str] | None:
        """동반 공매도 거래비중 provider 로 위임. 미부착 → None(축 omit·정직)."""
        if self._short_sale is None:
            return None
        return self._short_sale.short_sale_ratio_percentile(symbol, trading_date)

    def peek_investor_flows(
        self, symbol: str, trading_date: str
    ) -> tuple[Sequence[InvestorFlowDay], str] | None:
        """Return only a series already consumed by enrichment; perform no fetch."""
        rows = self._mem.get((symbol, trading_date.replace("-", "")))
        return (list(rows), "kis") if rows else None

    def _deserialize(self, row: dict[str, Any]) -> InvestorFlowDay:
        return InvestorFlowDay(**row)

    def get_investor_flows(
        self, symbol: str, trading_date: str
    ) -> Sequence[InvestorFlowDay]:
        return list(self._get(symbol, trading_date))


class KisShortSaleVolumeProvider(_CrossSectionPercentile, DailySeriesProvider[ShortSaleDay]):
    """KIS 일별 공매도 **거래**(체결) provider.

    ⚠️ ``ShortInterestProvider`` seam 이 **아니다** — ``get_short_balances`` 를 구현하지 않으며
    반환 타입도 ``ShortBalanceDay`` 가 아니다. 공매도 *잔고* 소비자(compute_short_signal)에
    이 값을 먹이면 "급감=커버=스퀴즈" 해석이 거짓이 된다(모듈 docstring §②).

    소비자(DK-18 S12-c): ``short_sale_ratio_percentile`` 능력만 노출하고, 조립 경계가
    ``KisSupplyFlowProvider.attach_short_sale`` 로 실어 보내면 ENRICH 가 ``SHORT_SALE_RATIO_HIGH/
    LOW`` **별 태그**(가중 0 측정축)로만 소비한다 — 잔고 자리는 계속 비어 있다.
    """

    name = "kis_short_sale_volume"
    capabilities = frozenset({"short_sale_volume", "short_sale_ratio_percentile"})
    _cache_prefix = "KR_short_sale_kis"
    _failure_event = "kis_short_sale_volume"

    def __init__(self, cache_dir: Any, client: KisReadOnlyClient, **kwargs: Any) -> None:
        super().__init__(cache_dir, **kwargs)
        self._client = client
        self._xsec_reference: dict[str, tuple[float, ...] | None] = {}

    def _fetch(self, symbol: str, start: str, end: str) -> Sequence[ShortSaleDay]:
        return fetch_kis_short_sale(self._client, symbol, start, end)

    def _deserialize(self, row: dict[str, Any]) -> ShortSaleDay:
        return ShortSaleDay(**row)

    def get_short_sale_days(self, symbol: str, trading_date: str) -> Sequence[ShortSaleDay]:
        return list(self._get(symbol, trading_date))

    def _metric(self, rows: Sequence[Any]) -> float | None:
        return short_sale_ratio_level(rows)

    def short_sale_ratio_percentile(
        self, symbol: str, trading_date: str
    ) -> tuple[float, str] | None:
        """공매도 거래비중의 횡단면 percentile + 그 시계열의 ``data_as_of``(최신 행 날짜).

        미랭크(참조 분포 부재/표본 미달)·데이터 부재 → None. 신선도 판정은 호출자(enrich)가 한다 —
        여기서 조용히 버리면 "왜 태그가 없나"의 사유가 사라진다.
        심볼당 1콜(같은 거래일 재조회는 일 캐시라 0콜).
        """
        normalized = trading_date.replace("-", "")
        rows = self._get(symbol, normalized)
        if not rows:
            return None
        value = self._metric(rows)
        if value is None:
            return None
        pct = self._percentile_of(value, normalized)
        if pct is None:
            return None
        return (pct, rows[-1].date)


__all__ = [
    "INVESTOR_PATH",
    "INVESTOR_TR_ID",
    "SHORT_SALE_PATH",
    "SHORT_SALE_TR_ID",
    "KisShortSaleVolumeProvider",
    "KisSupplyFlowProvider",
    "KisSupplyShortParseError",
    "ShortSaleDay",
    "extract_kis_rows",
    "fetch_kis_investor_flow",
    "fetch_kis_short_sale",
    "normalized_supply_strength",
    "parse_kis_investor_flow",
    "parse_kis_short_sale",
    "require_kis_row_keys",
    "short_sale_ratio_level",
]
