"""KIS 실시간 미국 지수·우량 섹터 시세 — Yahoo 일 캐시 대체 (SH-8.14-A).

owner 2026-07-22: *"이거도 실시간으로 바꿔놔 kis로 해서 하면 되지 않을까? … 봇이 실시간으로 보는게
뭔지 제대로 확실히 하고 … 미국지수 변동성, 미국 우량 섹터 (이거도 실시간) 진짜 좀 제대로"*

그동안 미국 지수·섹터는 ``us_market_brief.json`` **일 캐시(전일 종가)** 였고 화면 라벨도
"표시 전용"이었다. 이 모듈은 그 두 축을 KIS 해외주식 시세로 **실시간화**하고,
``interpretation_brief`` 입력에 실려 **봇이 실제로 읽는다**(모듈 하단 §소비 경로).

계약은 `kis_index_realtime`(국장 축)과 동일하다 — 이원화 0:
**값과 관측시각(`fetched_at_utc`)을 항상 같이 낸다.** 조회 실패 시 마지막 성공값을 **그때의 시각
그대로** 돌려준다(현재시각으로 갱신하면 옛 값이 방금 값으로 위장된다 — owner 가 지적한 결함의
핵심). 한 번도 성공한 적 없으면 `blank_reason` 에 사유가 남는다(조용한 ``x or {}`` 폴백 없음).

## 실응답 확정 (2026-07-22 실측 — **재조사 금지**, 아래가 결론이다)

TR ``HHDFS00000300`` · path ``/uapi/overseas-price/v1/quotations/price``
params ``{"AUTH": "", "EXCD": <거래소>, "SYMB": <심볼>}`` → ``output`` **dict**:

```
SPY@AMS = {rsym: "DAMSSPY", base: "742.0900", last: "748.0000", sign: "2",
           diff: "5.9100", rate: "+0.80", pvol: "50422324", tvol: "18318811", zdiv: "4"}
```

· ``last`` = 현재가 · ``base`` = 전일종가 · ``rsym`` = ``"D" + EXCD + SYMB`` (요청 에코).
· ``diff`` 는 **부호 없는 절대값**이다 — XLRE@AMS 실측 ``sign="5"``(하락)인데 ``diff="0.0300"``
  (last 45.20 < base 45.23). 그래서 부호를 ``diff``/``sign`` 에 의존하지 않고 **``last - base``
  로 파생**한다. 파생 등락률은 KIS 자신의 ``rate`` 와 14종목 전수 대조에서 0.01%p 안으로 일치했다
  (SPY +0.796 vs "+0.80" · XLK +2.851 vs "+2.85" · XLC -0.695 vs "-0.69").
· 실시간 반영 확인: 같은 시각 Yahoo SPY 746.70 ↔ KIS 748.07, 그리고 수 초 간격 재조회에서
  QQQ 708.56 → 708.54 로 변했다(일 캐시가 아니라 틱).

## ⚠️ EXCD 는 심볼마다 다르다 — 틀리면 ``rt_cd=0`` 인데 **빈 문자열**이 온다

실측(2026-07-22, 전수 확인):

| 심볼 | EXCD | 근거 |
|---|---|---|
| SPY · DIA · 섹터 SPDR 11종 | ``AMS`` | 전 종목 값 수신 확인 |
| QQQ | ``NAS`` | ``AMS``/``NYS`` 는 ``rt_cd=0`` + **전 필드 빈 문자열** |

``QQQ@AMS`` 응답 = ``{rsym: "", last: "", diff: "", sign: ""}`` + ``rt_cd="0" 정상처리``.
즉 **rt_cd 만 보면 성공으로 오독한다.** 빈 값은 값이 아니므로 그 행을 폐기하고 사유를 남긴다
(0 으로 강등 금지 — 원칙 D).

## ⚠️ 진위 2중 검증 — KIS 는 틀린 요청에도 그럴듯한 값을 준 전례가 있다

2026-07-22 코스닥 실사고: 업종 TR 이 ISCD 와 무관하게 코스피 6747.95 를 실어 화면에 "코스닥
실시간"으로 코스피가 떴다(`kis_index_realtime.parse_category_composite` 주석). 같은 사고를
이 축에서 막는 장치 2개:

1. **``rsym`` 신원 대조**(1차·강함): 응답의 ``rsym`` 이 요청한 ``"D"+EXCD+SYMB`` 와 정확히
   일치할 때만 채택한다. 4종목 실측 확인(``DNASQQQ``·``DAMSDIA``·``DAMSXLK``·``DAMSXLRE``).
   응답이 ``rsym`` 을 안 실으면 이 검사는 건너뛴다(없는 필드로 폐기하지 않는다).
2. **값 범위**(2차·보조): 심볼별 기대 범위를 못박는다. 아래 표의 기준값은 2026-07-22 실측이고
   밴드는 그 값의 약 ``1/2.6 ~ 2.6배`` 다. 이 밴드가 잡는 것은 **다른 종목이 실려 온 경우**
   (예: SPY 748 이 XLK 자리에 오면 상한 500 초과로 폐기)이지, 시세 드리프트가 아니다.
   ⚠️ 한계 명시: 가격대가 비슷한 이웃 섹터끼리의 뒤바뀜(XLF 56 ↔ XLU 45)은 밴드로 못 잡는다 —
   그 계열은 ``rsym`` 검사가 담당한다. 장기 강세로 밴드 상단에 닿으면 값을 조용히 버리지 않고
   ``blank_reason`` 으로 드러나므로, 그때 실측으로 밴드를 재조정한다.

## 실제 소비 경로 (2026-07-22 배선 — "호출부 0" 아님)

    trade/infra/surface_export.py::_us_realtime_live   (지수 60s TTL · 섹터 300s TTL)
      → build_surface_snapshot 의 ``us_market.index_live`` / ``us_market.sectors_live``
        → trade/observe/market_context/interpretation_brief.py::_facts_from_snapshot
          의 ``실시간_미국지수`` · ``실시간_미국섹터`` = **봇 실소비**(표시 전용 아님)

## 시장 구분(색 규약)

각 행에 ``market="US"`` 를 싣는다. 국장은 한국식(빨강↑/파랑↓)이고 미장은 **서양식(초록↑/빨강↓)**
이라 표면이 색을 맞추려면 데이터에 시장이 실려 있어야 한다(표면이 심볼명으로 추측하면 안 된다).

## 미확인 (추측 등재 금지)

- ``zdiv``(소수 자릿수 추정)·``ordy``("매도불가") 의 정확한 의미 — 쓰지 않으므로 파싱하지 않는다.
- ``sign`` 코드의 전 범위(실측된 것은 ``2``=상승 · ``5``=하락뿐). 부호를 ``last-base`` 로
  파생하므로 이 코드에 의존하지 않는다 — 미관측 코드가 와도 결과가 틀어지지 않는다.
- 미국장 **정규장 개장 중**의 갱신 주기(관측은 프리마켓/장 마감 무렵 시간대에서 이뤄졌다).
  값이 멈추면 ``fetched_at_utc`` 로 나이가 드러난다(값을 지어내지 않는다).
"""
from __future__ import annotations

import math
from collections.abc import Callable
from dataclasses import dataclass

from stockbot.shared.kis.order_records import _to_float
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)

US_QUOTE_TR = "HHDFS00000300"
US_QUOTE_PATH = "/uapi/overseas-price/v1/quotations/price"

# 시장 구분자 — 표면 색 규약(미장 = 서양식 초록↑/빨강↓)의 입력. 추측 금지용으로 데이터에 싣는다.
US_MARKET_TAG = "US"


@dataclass(frozen=True)
class UsSymbolSpec:
    """조회 계약 1건 — 심볼·거래소·라벨·기대 범위를 **한 자리에** 못박는다.

    ``excd`` 는 전부 2026-07-22 실측이다(모듈 docstring §EXCD 표). 추측한 거래소를 넣으면
    ``rt_cd=0`` + 빈 문자열이 와서 조용히 결손된다.

    ``lo``/``hi`` = 기대 가격 범위. ``ref`` 는 그 밴드를 만든 실측 기준값(관측일 = 2026-07-22)이며
    코드에 남겨 두어 다음 세션이 밴드의 출처를 추정하지 않게 한다.
    """

    symb: str
    excd: str
    label: str
    ref: float      # 2026-07-22 실측값(밴드 근거 — 판정에는 쓰지 않는다)
    lo: float
    hi: float


# ── 미국 지수 대용 ETF (owner: "미국지수 변동성") ────────────────────────────────────────────
# 지수 자체(^GSPC 등)가 아니라 ETF 를 쓰는 이유: KIS 해외주식 시세 TR 이 받는 것이 상장 종목이다.
# SPY/QQQ/DIA 는 각각 S&P500·나스닥100·다우 추종이라 방향·변동성 대리로 충분하다.
US_INDEX_SPECS: tuple[UsSymbolSpec, ...] = (
    UsSymbolSpec("SPY", "AMS", "S&P500 (SPY)", ref=748.00, lo=290.0, hi=1950.0),
    UsSymbolSpec("QQQ", "NAS", "나스닥100 (QQQ)", ref=708.56, lo=270.0, hi=1850.0),
    UsSymbolSpec("DIA", "AMS", "다우존스 (DIA)", ref=521.38, lo=200.0, hi=1360.0),
)

# ── 미국 우량 섹터 SPDR 11종 (owner: "미국 우량 섹터 (이거도 실시간)") ──────────────────────────
# 구성은 기존 화면의 "섹터 로테이션" 항목과 동일하다 — 그 자리를 실시간으로 대체한다.
# 전 종목 EXCD=AMS 실측 확인(2026-07-22). ref = 같은 날 실측 종가/현재가.
US_SECTOR_SPECS: tuple[UsSymbolSpec, ...] = (
    UsSymbolSpec("XLK", "AMS", "기술", ref=180.72, lo=69.0, hi=470.0),
    UsSymbolSpec("XLF", "AMS", "금융", ref=56.04, lo=21.0, hi=146.0),
    UsSymbolSpec("XLE", "AMS", "에너지", ref=58.50, lo=22.0, hi=152.0),
    UsSymbolSpec("XLV", "AMS", "헬스케어", ref=160.25, lo=61.0, hi=417.0),
    UsSymbolSpec("XLI", "AMS", "산업재", ref=178.66, lo=68.0, hi=465.0),
    UsSymbolSpec("XLY", "AMS", "경기소비", ref=114.87, lo=44.0, hi=299.0),
    UsSymbolSpec("XLP", "AMS", "필수소비", ref=84.75, lo=32.0, hi=220.0),
    UsSymbolSpec("XLU", "AMS", "유틸리티", ref=44.95, lo=17.0, hi=117.0),
    UsSymbolSpec("XLRE", "AMS", "리츠", ref=45.20, lo=17.0, hi=118.0),
    UsSymbolSpec("XLB", "AMS", "소재", ref=49.97, lo=19.0, hi=130.0),
    UsSymbolSpec("XLC", "AMS", "커뮤니케이션", ref=110.03, lo=42.0, hi=286.0),
)


@dataclass(frozen=True)
class UsQuote:
    """미국 종목(지수 ETF·섹터 ETF) 1건의 실시간 시세.

    ``change``/``change_pct`` 는 ``last - base`` 파생이다(KIS ``diff`` 는 부호 없는 절대값이라
    쓰지 않는다 — 모듈 docstring §실응답).
    """

    symbol: str
    label: str
    current: float
    prev_close: float
    change: float
    change_pct: float
    market: str = US_MARKET_TAG


@dataclass(frozen=True)
class UsQuoteSnapshot:
    """시세 묶음 + **관측 시각**.

    ``fetched_at_utc`` 는 ``quotes`` 가 실제로 관측된 시각이다. 재사용된 마지막 성공값이면
    그때의 시각 그대로다(나이가 드러난다 — 현재시각으로 갱신하지 않는다).

    불변식: ``bool(quotes) == (fetched_at_utc is not None) == (blank_reason is None)``.
    """

    quotes: tuple[UsQuote, ...]
    fetched_at_utc: str | None
    source: str                  # "kis"
    blank_reason: str | None
    market: str = US_MARKET_TAG


def _rsym_matches(payload_rsym: object, spec: UsSymbolSpec) -> bool:
    """``rsym`` 신원 대조. 필드가 없거나 빈 값이면 **검사 생략**(True) — 없는 필드로 폐기하지 않는다.

    실측 형식 = ``"D" + EXCD + SYMB``(``DAMSSPY``·``DNASQQQ``·``DAMSXLRE``). 값이 실려 있는데
    다르면 **다른 종목이 온 것**이므로 폐기한다(코스닥 실사고 재발 차단의 1차 장치).
    """
    text = str(payload_rsym or "").strip()
    if not text:
        return True
    return text == f"D{spec.excd}{spec.symb}"


def parse_us_quote(payload: object, spec: UsSymbolSpec) -> UsQuote | None:
    """``HHDFS00000300`` 응답 → ``UsQuote``. 파싱 불가/진위 실패 → None(로그 후 폐기·날조 금지).

    폐기 조건(전부 조용한 0 강등 대신 None):
      · dict 아님 · ``output`` 없음
      · ``rsym`` 이 요청과 불일치(다른 종목)
      · ``last``/``base`` 결측·빈문자열·비유한·≤0  ← EXCD 오류 시 전 필드가 빈 문자열로 온다
      · ``last`` 가 심볼 기대 범위 밖(다른 종목이 실려 온 것)
    """
    if not isinstance(payload, dict):
        return None
    out = payload.get("output")
    if not isinstance(out, dict):
        return None
    if not _rsym_matches(out.get("rsym"), spec):
        log.warning(
            "kis us quote %s rsym mismatch (got %r) — discarding",
            spec.symb, str(out.get("rsym"))[:16],
        )
        return None
    current = _to_float(out.get("last"))
    prev_close = _to_float(out.get("base"))
    # EXCD 가 틀리면 rt_cd=0 인데 last/base 가 빈 문자열이다(_to_float → None). 성공으로 오독 금지.
    if current is None or prev_close is None:
        log.debug("kis us quote %s missing last/base (EXCD %s), skipping", spec.symb, spec.excd)
        return None
    if not math.isfinite(current) or not math.isfinite(prev_close):
        return None
    if current <= 0.0 or prev_close <= 0.0:
        return None
    if not (spec.lo <= current <= spec.hi):
        log.warning(
            "kis us quote %s price %.4f outside expected %.0f~%.0f — discarding (wrong instrument?)",
            spec.symb, current, spec.lo, spec.hi,
        )
        return None
    change = current - prev_close
    return UsQuote(
        symbol=spec.symb,
        label=spec.label,
        current=current,
        prev_close=prev_close,
        change=change,
        change_pct=change / prev_close * 100.0,
    )


def _snapshot(quotes: list[UsQuote], blank_reason: str) -> UsQuoteSnapshot:
    """파싱 결과 → envelope. 값이 있으면 **지금이 관측 시각**이고, 없으면 사유만 남는다."""
    if not quotes:
        return UsQuoteSnapshot(
            quotes=(), fetched_at_utc=None, source="kis", blank_reason=blank_reason
        )
    return UsQuoteSnapshot(
        quotes=tuple(quotes), fetched_at_utc=utc_now_iso(), source="kis", blank_reason=None
    )


def fetch_us_quotes(client, specs: tuple[UsSymbolSpec, ...]) -> UsQuoteSnapshot:
    """``specs`` 종목당 1콜 → ``UsQuoteSnapshot``(값 + 관측시각). fail-soft.

    ⚠️ **콜 수 = len(specs)** 다. KIS rate-limit 은 앱키 단위 프로세스 전역이고 가동 중 러너와
    공유하므로, 호출 주기는 호출자가 TTL 로 조인다(`surface_export._us_realtime_live`).

    한 종목이 실패해도 나머지는 살린다(부분 성공 = 성공). 전멸일 때만 honest blank.
    ``client.query(tr_id=..., path=..., params=...) -> dict`` 계약만 사용한다
    (``build_quote_client`` = 계좌 필드 구조적 부재 · 주문 불가).
    """
    quotes: list[UsQuote] = []
    failures = 0
    for spec in specs:
        try:
            payload = client.query(
                tr_id=US_QUOTE_TR, path=US_QUOTE_PATH,
                params={"AUTH": "", "EXCD": spec.excd, "SYMB": spec.symb},
            )
        except Exception as exc:
            failures += 1
            log.warning("kis us quote %s fetch failed: %s", spec.symb, type(exc).__name__)
            continue
        quote = parse_us_quote(payload, spec)
        if quote is None:
            failures += 1
            continue
        quotes.append(quote)
    return _snapshot(
        quotes,
        f"KIS 미국 시세 {len(specs)}종목 전부 사용 불가(실패 {failures}건).",
    )


def fetch_us_index(client) -> UsQuoteSnapshot:
    """미국 지수 대용 ETF(SPY·QQQ·DIA) 실시간 — 3콜. fail-soft."""
    return fetch_us_quotes(client, US_INDEX_SPECS)


def fetch_us_sectors(client) -> UsQuoteSnapshot:
    """미국 우량 섹터 SPDR 11종 실시간 — 11콜. fail-soft."""
    return fetch_us_quotes(client, US_SECTOR_SPECS)


class KisUsRealtimeProvider:
    """미국 지수·섹터 실시간 provider — **마지막 포착값 보존**(정직 계약의 본체).

    이번 조회가 실패하면 마지막 성공 스냅샷을 **그때의 ``fetched_at_utc`` 그대로** 돌려준다
    (현재시각으로 갱신하면 옛 값이 방금 값으로 위장된다). 한 번도 성공한 적 없으면 honest blank.
    `KisIndexRealtimeProvider`(국장 축)와 같은 모양이다 — 이원화 0.

    TTL 캐시는 여기 두지 않는다. 호출 주기는 호출자가 정하고, 여기서 또 캐시하면 "언제 값인지"가
    두 겹으로 흐려진다.
    """

    def __init__(
        self, client, *,
        fetch_index: Callable[[object], UsQuoteSnapshot] | None = None,
        fetch_sectors: Callable[[object], UsQuoteSnapshot] | None = None,
    ) -> None:
        """``fetch_*`` 는 테스트 주입 seam(네트워크 0). 미주입 시 라이브 KIS 조회."""
        self._client = client
        self._fetch_index = fetch_index if fetch_index is not None else fetch_us_index
        self._fetch_sectors = fetch_sectors if fetch_sectors is not None else fetch_us_sectors
        self._last_index: UsQuoteSnapshot | None = None
        self._last_sectors: UsQuoteSnapshot | None = None

    @staticmethod
    def _with_last_good(
        fresh: UsQuoteSnapshot, last: UsQuoteSnapshot | None
    ) -> UsQuoteSnapshot:
        """성공이면 그대로, 실패면 마지막 성공값(시각 보존). 둘 다 없으면 실패 사유 유지."""
        if fresh.quotes:
            return fresh
        if last is not None and last.quotes:
            return last
        return fresh

    def get_index(self) -> UsQuoteSnapshot:
        """미국 지수 ETF 실시간(값 + 관측시각). 마감 후엔 마지막 포착값 + 그때의 시각."""
        fresh = self._fetch_index(self._client)
        if fresh.quotes:
            self._last_index = fresh
        return self._with_last_good(fresh, self._last_index)

    def get_sectors(self) -> UsQuoteSnapshot:
        """미국 우량 섹터 11종 실시간(값 + 관측시각). 마감 후엔 마지막 포착값 + 그때의 시각."""
        fresh = self._fetch_sectors(self._client)
        if fresh.quotes:
            self._last_sectors = fresh
        return self._with_last_good(fresh, self._last_sectors)


__all__ = [
    "US_INDEX_SPECS",
    "US_MARKET_TAG",
    "US_QUOTE_PATH",
    "US_QUOTE_TR",
    "US_SECTOR_SPECS",
    "KisUsRealtimeProvider",
    "UsQuote",
    "UsQuoteSnapshot",
    "UsSymbolSpec",
    "fetch_us_index",
    "fetch_us_quotes",
    "fetch_us_sectors",
    "parse_us_quote",
]
