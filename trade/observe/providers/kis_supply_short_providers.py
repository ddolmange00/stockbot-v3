"""KIS 일별 수급(투자자 순매수)·공매도 거래 provider — KRX 스크래핑 대체 (SH-8.12 그룹 A).

**목적**(owner 2026-07-22): *"krx가 하고있는거 kis로 대체할수있는거 전부 대체하자 실시간으로
파악가능하게"*. KRX 경로(pykrx/MDC)는 로그인 스크래핑 의존이라 SH-8.5 에서 코스닥 지수를
5거래일 연속 결손시켰다. 같은 시각 KIS 는 정상 반환했다 → 수급도 **KIS 1차 · KRX 폴백**.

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

**대금(``_tr_pbmn``)을 쓴다 — 수량이 아니라.** KRX 어댑터가 ``get_market_trading_value_by_date``
= 순매수 *거래대금* 을 쓰므로(krx_investor_flow.py) 폴백 전환 시 지표 의미가 바뀌지 않게 맞춘다.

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
KIS 에 공매도 *잔고* TR 이 있는지는 **미확인**(probe 한 것은 daily-short-sale 하나뿐).
→ ``KrxShortInterestProvider`` 가 잔고의 유일 소스로 계속 유지된다.

대신 KIS 쪽 강점은 **신선도**다: KRX 잔고는 공시지연 T+6 인데(krx_supply_short_providers 의
``_SHORT_LOOKBACK_CALENDAR_DAYS`` 주석) 이 응답은 당일(20260721) 행을 준다 — owner 의
*"실시간으로 파악가능하게"* 에 해당하는 축.

## 실제 소비 경로 (2026-07-22 배선 완료 — "호출부 0" 아님)

    trade/observe/orchestration/live_providers.py::build_supply_flow_provider(client=...)
      → KisThenKrxSupplyFlowProvider (KIS 1차 · KRX 폴백)
      → trade/infra/scan_orchestration.py::_build_krx_flow_providers → ScannerProviderBundle(supply=)
        → run_scan → enrich → 수급 soft 태그
    관측: 같은 파일의 ``supply_flow_systemic_failure`` back-stop 이 ``had_systemic_failure``
    (두 소스 동시 전멸)와 ``blank_reasons``/``provenance`` 를 읽는다.

⚠️ ``KisShortSaleVolumeProvider``(공매도 **거래량**)는 **의도적으로 미배선**이다 — 공매도 *잔고*
소비자(``compute_short_signal``)에 먹이면 "급감=커버=스퀴즈" 해석이 거짓이 된다(§②). 잔고의 유일
소스는 KRX 이고, 이 provider 의 소비자 배선은 별도 판정 사항으로 남는다(누락이 아니라 판정 결과).

## 설계
순수 파서 + thin fetch 래퍼 분리(krx_investor_flow / kis_frgnmem_provider 동형) → 무네트워크
테스트. 캐시·프로세스락·scan-scoped breaker 는 소스 중립 기반 ``DailySeriesProvider`` 재사용
(이원화 0). fail-loud: 필수 필드 부재 = 스키마 드리프트 → ``KisSupplyShortParseError``(조용한
0 강등 금지). 빈 ``output`` = 실패로 계수(기반 클래스 계약 — 빈 응답을 성공으로 캐시하면
그날 내내 빈 값을 서빙한다).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass
from typing import Any

from trade.observe.providers.krx_supply_short_providers import DailySeriesProvider
from trade.shared.kis.client import KisReadOnlyClient
from trade.shared.utils.logging import get_logger
from trade.strategy.signals.flow_signals.supply_flow import InvestorFlowDay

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


def _rows(payload: Any, container: str) -> list[dict[str, Any]]:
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


def _require_keys(rows: Sequence[dict[str, Any]], keys: Sequence[str], container: str) -> None:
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
    rows = _rows(payload, "output")
    _require_keys(rows, (_KEY_DATE, _KEY_FOREIGN_NET, _KEY_INST_NET), "output")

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
    rows = _rows(payload, "output2")
    _require_keys(rows, (_KEY_DATE, _KEY_SHORT_VOL_RATIO), "output2")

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


class KisSupplyFlowProvider(DailySeriesProvider[InvestorFlowDay]):
    """KIS 일별 투자자 순매수 provider — ``KrxSupplyFlowProvider`` 와 **동일 seam**.

    ``SupplyFlowProvider`` 프로토콜(``get_investor_flows(symbol, trading_date)``)을 그대로
    만족하므로 소비자(enrich/flow.py) 수정 없이 교체된다. 캐시/브레이커는 기반 클래스.
    """

    name = "kis_supply_flow"
    capabilities = frozenset({"supply_flow"})
    _cache_prefix = "KR_supply_flow_kis"
    _failure_event = "kis_supply_flow"

    def __init__(self, cache_dir: Any, client: KisReadOnlyClient, **kwargs: Any) -> None:
        super().__init__(cache_dir, **kwargs)
        self._client = client

    def _fetch(self, symbol: str, start: str, end: str) -> Sequence[InvestorFlowDay]:
        return fetch_kis_investor_flow(self._client, symbol, start, end)

    def _deserialize(self, row: dict[str, Any]) -> InvestorFlowDay:
        return InvestorFlowDay(**row)

    def get_investor_flows(
        self, symbol: str, trading_date: str
    ) -> Sequence[InvestorFlowDay]:
        return list(self._get(symbol, trading_date))


class KisShortSaleVolumeProvider(DailySeriesProvider[ShortSaleDay]):
    """KIS 일별 공매도 **거래**(체결) provider.

    ⚠️ ``ShortInterestProvider`` seam 이 **아니다** — ``get_short_balances`` 를 구현하지 않으며
    반환 타입도 ``ShortBalanceDay`` 가 아니다. 공매도 *잔고* 소비자(compute_short_signal)에
    이 값을 먹이면 "급감=커버=스퀴즈" 해석이 거짓이 된다(모듈 docstring §②). 소비자 배선은
    별도 판정 사항이다.
    """

    name = "kis_short_sale_volume"
    capabilities = frozenset({"short_sale_volume"})
    _cache_prefix = "KR_short_sale_kis"
    _failure_event = "kis_short_sale_volume"

    def __init__(self, cache_dir: Any, client: KisReadOnlyClient, **kwargs: Any) -> None:
        super().__init__(cache_dir, **kwargs)
        self._client = client

    def _fetch(self, symbol: str, start: str, end: str) -> Sequence[ShortSaleDay]:
        return fetch_kis_short_sale(self._client, symbol, start, end)

    def _deserialize(self, row: dict[str, Any]) -> ShortSaleDay:
        return ShortSaleDay(**row)

    def get_short_sale_days(self, symbol: str, trading_date: str) -> Sequence[ShortSaleDay]:
        return list(self._get(symbol, trading_date))


class KisThenKrxSupplyFlowProvider:
    """SH-8.12: 수급 **KIS 1차 · KRX 폴백** — 심볼 단위 전환(시리즈 혼합 금지).

    지수(``build_kis_then_krx_fetch_one``)는 *날짜* 단위로 두 소스를 섞어도 무해하다 — 지수
    종가는 어느 소스든 같은 값이기 때문이다. **수급은 다르다**: KRX 는 원 단위 순매수대금,
    KIS 는 백만원 단위라 한 시계열 안에 두 소스를 섞으면 가속(accelerating) 판정이 스케일
    점프로 오염된다. 그래서 여기서는 **한 심볼의 시계열 전체를 한 소스에서만** 가져온다.

    폴백 조건 = KIS 가 빈 결과(예외·빈 응답·breaker 차단 전부 기반 클래스에서 ``()`` 로
    수렴)일 때. 실패는 ``blank_reasons`` 에 사유 문자열로 드러낸다(조용한 폴백 금지 —
    ``x or {}`` 로 덮으면 "정상적 빈 화면"이 된다).
    """

    name = "kis_krx_supply_flow"
    capabilities = frozenset({"supply_flow"})

    def __init__(
        self,
        kis_provider: KisSupplyFlowProvider,
        krx_provider: Any,
    ) -> None:
        self._kis = kis_provider
        self._krx = krx_provider
        self._provenance: dict[str, str] = {}
        self._blank_reasons: dict[str, str] = {}

    @property
    def provenance(self) -> dict[str, str]:
        """``{symbol: "kis"|"krx"}`` — 이 스캔에서 각 종목의 수급이 실제로 어디서 왔는지."""
        return dict(self._provenance)

    @property
    def blank_reasons(self) -> dict[str, str]:
        """``{symbol: 사유}`` — 두 소스 모두 빈 결과였던 종목. 조용한 0 대신 사유를 남긴다."""
        return dict(self._blank_reasons)

    @property
    def had_systemic_failure(self) -> bool:
        """두 소스가 **모두** systemic 하게 죽었을 때만 True(한쪽이 살아있으면 스캔은 정상)."""
        return bool(
            getattr(self._kis, "had_systemic_failure", False)
            and getattr(self._krx, "had_systemic_failure", False)
        )

    @property
    def failure_summary(self) -> str:
        return (
            f"kis={getattr(self._kis, 'failure_summary', 'n/a')} "
            f"krx={getattr(self._krx, 'failure_summary', 'n/a')}"
        )

    def get_investor_flows(
        self, symbol: str, trading_date: str
    ) -> Sequence[InvestorFlowDay]:
        # 예외를 여기서 잡지 않는다 — ``DailySeriesProvider._get_locked`` 가 fetch 예외를 이미
        # ``()`` 로 수렴시키고 breaker 에 계수한다(krx_supply_short_providers.py). 여기서 또 잡으면
        # 도달 불가능한 방어코드가 되고, 실패가 breaker 를 우회하는 착시를 만든다.
        rows = self._kis.get_investor_flows(symbol, trading_date)
        if rows:
            self._provenance[symbol] = "kis"
            self._blank_reasons.pop(symbol, None)
            return list(rows)

        krx_rows = self._krx.get_investor_flows(symbol, trading_date)
        if krx_rows:
            self._provenance[symbol] = "krx"
            self._blank_reasons.pop(symbol, None)
            log.debug("supply flow fell back to KRX for %s", symbol)
            return list(krx_rows)

        self._provenance.pop(symbol, None)
        self._blank_reasons[symbol] = (
            f"KIS 빈 결과({getattr(self._kis, 'failure_summary', 'n/a')}) "
            f"이후 KRX 폴백도 빈 결과({getattr(self._krx, 'failure_summary', 'n/a')})"
        )
        return []


def build_kis_krx_supply_flow_provider(
    cache_dir: Any,
    client: KisReadOnlyClient,
    krx_provider: Any,
    **kwargs: Any,
) -> KisThenKrxSupplyFlowProvider:
    """``SupplyFlowProvider`` seam 을 만족하는 **KIS 1차 · KRX 폴백** 수급 provider 조립.

    ``cache_dir`` = KRX provider 와 **같은 디렉터리를 써도 안전**하다(캐시 파일 prefix 가
    ``KR_supply_flow_kis`` vs ``KR_supply_flow`` 로 분리돼 서로 덮어쓰지 않는다).
    ``krx_provider`` = 기존 ``KrxSupplyFlowProvider`` 인스턴스(폴백). ``kwargs`` 는 KIS 쪽
    ``DailySeriesProvider`` 로 전달된다(``max_consecutive_failures``·``lookback_calendar_days``).
    """
    return KisThenKrxSupplyFlowProvider(
        KisSupplyFlowProvider(cache_dir, client, **kwargs), krx_provider
    )


__all__ = [
    "INVESTOR_PATH",
    "INVESTOR_TR_ID",
    "SHORT_SALE_PATH",
    "SHORT_SALE_TR_ID",
    "KisShortSaleVolumeProvider",
    "KisSupplyFlowProvider",
    "KisSupplyShortParseError",
    "KisThenKrxSupplyFlowProvider",
    "ShortSaleDay",
    "build_kis_krx_supply_flow_provider",
    "fetch_kis_investor_flow",
    "fetch_kis_short_sale",
    "parse_kis_investor_flow",
    "parse_kis_short_sale",
]
