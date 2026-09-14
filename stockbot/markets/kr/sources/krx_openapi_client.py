"""KRX 데이터 Open API client — 지수(regime) + 일별매매(OHLCV) (I2·greenfield·§14).

owner 가 KRX 정보데이터시스템 Open API 전서비스 구독(2026-07-14). base=``data-dbg.krx.co.kr/svc/apis/``,
인증=헤더 ``AUTH_KEY``(env ``KRX_OPENAPI_KEY``). 순수 파서(``parse_*``·외부의존0) + thin fetch
(``get_json`` 주입=무네트워크 테스트) — ``dart_client`` 패턴 동일. 응답 = ``{"OutBlock_1": [row...]}``,
값은 문자열(안전 파싱·빈 문자열→None). 오류(예 401)는 ``respCode``/``respMsg`` 만 오고 OutBlock_1 부재.

⚠️ **SECT_TP_NM 은 KOSPI 0/945**(코스닥만 채움·I2 probe 실측)라 이 API 는 섹터 분류의 소스가 아니다 —
분류는 KIS 종목 마스터(``krx_sector.sector_taxonomy_from_kis_master``) 단일 소스다(DK-18 S8: pykrx 경로
삭제). 이 client 실가치 = **지수(regime·I4)·공식 OHLCV/거래대금/시총(K3)**이며, 공식 거래대금·시총은
per-date 캐시 envelope v2 에 그대로 보존된다(S8-e). 파생/채권/ESG = via-negativa(§7-6·미배선).
"""
from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass

from stockbot.shared.contracts.daily_bar import DailyBar, daily_bar_issue_values
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

_BASE_URL = "https://data-dbg.krx.co.kr/svc/apis/"
# 검증된 엔드포인트(I2 probe·HTTP200). 지수=regime·주식=OHLCV.
_INDEX_ENDPOINTS = {"KOSPI": "idx/kospi_dd_trd", "KOSDAQ": "idx/kosdaq_dd_trd"}
_STOCK_ENDPOINTS = {"KOSPI": "sto/stk_bydd_trd", "KOSDAQ": "sto/ksq_bydd_trd"}

# KRX Open API get_json 주입 시그니처: (endpoint_url, params, headers) → dict.
GetJson = Callable[[str, dict[str, str], dict[str, str]], dict]

# 라이브 HTTP 상한(초). KRX 실측 응답 ~0.1~2.5s(2026-09-03 probe: KOSPI 1.98s·KOSDAQ 2.47s)라
# 넉넉하되, hang 이 스캔 예산을 잡아먹지 않도록 유한값을 **항상** 건다.
DEFAULT_HTTP_TIMEOUT_S = 30.0


class KrxOpenApiError(Exception):
    """KRX Open API 오류(인증/한도/서버) — respMsg 정규화. 비밀(AUTH_KEY) 미포함."""


@dataclass(frozen=True)
class KrxIndexBar:
    """한 지수의 일별 시세(regime 입력). close None = 원시 빈값(예 '외국주포함' 행·honest)."""

    idx_name: str        # IDX_NM (예 "코스피")
    date: str            # BAS_DD (YYYYMMDD)
    open: float | None
    high: float | None
    low: float | None
    close: float | None
    change_pct: float | None
    value_krw: float | None   # ACC_TRDVAL (거래대금)


@dataclass(frozen=True)
class KrxStockDaily:
    """한 종목의 일별 매매(공식 OHLCV·거래대금·시총). 파싱 불가 가격은 None(honest)."""

    symbol: str          # ISU_CD — 6자리 단축코드(2026-09-03 probe 실측: KOSPI 943·KOSDAQ 1,822행 전부 len 6)
    name: str            # ISU_NM
    market: str          # MKT_NM
    date: str            # BAS_DD
    open: float | None
    high: float | None
    low: float | None
    close: float | None
    volume: float | None      # ACC_TRDVOL
    value_krw: float | None    # ACC_TRDVAL (거래대금)
    change_pct: float | None   # FLUC_RT
    market_cap: float | None   # MKTCAP

    def to_daily_bar(self) -> DailyBar | None:
        """완전한 OHLCV → DailyBar(스캔/replay 소비). 결측 가격/음수 거래량 → None(honest-skip)."""
        vals = (self.open, self.high, self.low, self.close)
        if any(v is None for v in vals) or self.volume is None or self.volume < 0:
            return None
        if daily_bar_issue_values(*vals, self.volume) is not None:
            return None
        return DailyBar(
            date=self.date, open=self.open, high=self.high, low=self.low,
            close=self.close, volume=self.volume,
        )


def _f(v: object) -> float | None:
    """KRX 문자열 값 → float | None. 빈 문자열·비수치·콤마 표기 안전 처리(honest-None)."""
    if v is None:
        return None
    s = str(v).strip().replace(",", "")
    if not s:
        return None
    try:
        return float(s)
    except ValueError:
        return None


def _out_block(payload: dict) -> list[dict]:
    """응답 → OutBlock_1 rows. 부재 시 respMsg 로 KrxOpenApiError(오류를 빈리스트로 중화 금지)."""
    if not isinstance(payload, dict):
        raise KrxOpenApiError(f"KRX Open API non-dict response: {type(payload).__name__}")
    block = payload.get("OutBlock_1")
    if isinstance(block, list):
        return block
    # 오류 응답(예 401): {"respCode": "401", "respMsg": "Unauthorized API Call"}
    msg = payload.get("respMsg") or payload.get("respCode") or "OutBlock_1 missing"
    raise KrxOpenApiError(f"KRX Open API error: {msg}")


def http_get_json(
    url: str,
    params: dict[str, str],
    headers: dict[str, str],
    *,
    timeout: float = DEFAULT_HTTP_TIMEOUT_S,
) -> dict:
    """기본 HTTP 전송(httpx GET) — ``GetJson`` 계약의 라이브 구현.

    이 모듈이 전송을 소유하는 이유: 소비자마다 ``httpx.get`` 클로저를 다시 쓰면 timeout·오류 처리가
    호출부 수만큼 갈린다(실제로 ``live_providers``·``warmup_regime_index`` 가 각자 갖고 있었다).
    AUTH_KEY 는 헤더로만 전달하며 이 함수는 키를 로그·예외 메시지에 넣지 않는다.
    비-JSON 응답(HTML 오류면 등)은 삼키지 않고 :class:`KrxOpenApiError` 로 올린다.
    """
    import httpx

    resp = httpx.get(url, params=params, headers=headers, timeout=timeout)
    try:
        return resp.json()
    except ValueError as exc:  # JSONDecodeError 포함 — 상태코드만 노출(본문·키 미노출)
        raise KrxOpenApiError(
            f"KRX Open API non-JSON response (HTTP {resp.status_code})"
        ) from exc


def parse_index_daily(payload: dict) -> list[KrxIndexBar]:
    """idx/*_dd_trd 응답 → [KrxIndexBar]. 빈 close(예 '외국주포함')는 close=None 로 보존(소비자 필터)."""
    out: list[KrxIndexBar] = []
    for r in _out_block(payload):
        if not isinstance(r, dict):
            continue
        out.append(KrxIndexBar(
            idx_name=str(r.get("IDX_NM", "")).strip(),
            date=str(r.get("BAS_DD", "")).strip(),
            open=_f(r.get("OPNPRC_IDX")), high=_f(r.get("HGPRC_IDX")),
            low=_f(r.get("LWPRC_IDX")), close=_f(r.get("CLSPRC_IDX")),
            change_pct=_f(r.get("FLUC_RT")), value_krw=_f(r.get("ACC_TRDVAL")),
        ))
    return out


def parse_stock_daily(payload: dict) -> list[KrxStockDaily]:
    """sto/*_bydd_trd 응답 → [KrxStockDaily]. 값 문자열 안전 파싱."""
    out: list[KrxStockDaily] = []
    for r in _out_block(payload):
        if not isinstance(r, dict):
            continue
        sym = str(r.get("ISU_CD", "")).strip()
        if not sym:
            continue
        out.append(KrxStockDaily(
            symbol=sym, name=str(r.get("ISU_NM", "")).strip(),
            market=str(r.get("MKT_NM", "")).strip(), date=str(r.get("BAS_DD", "")).strip(),
            open=_f(r.get("TDD_OPNPRC")), high=_f(r.get("TDD_HGPRC")),
            low=_f(r.get("TDD_LWPRC")), close=_f(r.get("TDD_CLSPRC")),
            volume=_f(r.get("ACC_TRDVOL")), value_krw=_f(r.get("ACC_TRDVAL")),
            change_pct=_f(r.get("FLUC_RT")), market_cap=_f(r.get("MKTCAP")),
        ))
    return out


def fetch_index_daily(
    get_json: GetJson, api_key: str, bas_dd: str, *, market: str = "KOSPI"
) -> list[KrxIndexBar]:
    """지수 일별시세(regime 입력). get_json(url, params, headers)→dict 주입(무네트워크 테스트)."""
    ep = _INDEX_ENDPOINTS.get(market)
    if ep is None:
        raise KrxOpenApiError(f"unknown index market {market!r} (expect KOSPI/KOSDAQ)")
    return parse_index_daily(get_json(_BASE_URL + ep, {"basDd": bas_dd}, {"AUTH_KEY": api_key}))


def fetch_stock_daily(
    get_json: GetJson, api_key: str, bas_dd: str, *, market: str = "KOSPI"
) -> list[KrxStockDaily]:
    """종목 일별매매(공식 OHLCV/거래대금/시총). get_json 주입."""
    ep = _STOCK_ENDPOINTS.get(market)
    if ep is None:
        raise KrxOpenApiError(f"unknown stock market {market!r} (expect KOSPI/KOSDAQ)")
    return parse_stock_daily(get_json(_BASE_URL + ep, {"basDd": bas_dd}, {"AUTH_KEY": api_key}))


__all__ = [
    "DEFAULT_HTTP_TIMEOUT_S",
    "KrxIndexBar",
    "KrxOpenApiError",
    "KrxStockDaily",
    "fetch_index_daily",
    "fetch_stock_daily",
    "http_get_json",
    "parse_index_daily",
    "parse_stock_daily",
]
