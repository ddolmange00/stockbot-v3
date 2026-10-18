"""KIS 시세 키의 관측 전용 **종목 범위** 계열 → lake ``features`` 종목 파티션(`plan/DAT.md` DAT-24, 매매 가중 0).

시장 범위 묶음(`kis_observe.py`)과 같은 원칙: 응답 필드 이름은 **실호출 전**이라 뜻을 붙이지 않고, 응답 행의 수치 칸을
전부 원문 필드 이름 그대로 옮긴다(``STAT`` · 원문 단위). 날짜·시각·이름·코드·Y/N 칸과 글자 칸은 싣지 않는다. 빈 칸은
값 없는(MISSING) 행이지 0 이 아니다. 어떤 행에서도 수가 오지 않은 칸은 수인지 몰라 싣지 않고 사유만 남긴다.

저장: ``features.v1`` · ``instrument_id`` = symbol master 영구 id(수집 시작 순간에 판정 — 원천이 그 순간의 티커로 답한다),
``feature_id`` = ``<묶음>__<칸>`` → 파티션 ``market=<M>/scope=INSTRUMENT/set=<묶음>/period=<ts_ns 의 UTC 달>``
(`stock_domain::lake::instrument_features_partition`). 판정 못 한 종목은 행 없음 + 사유.

| 묶음 | 시장 | TR | 모양 | ``ts_ns`` |
|---|---|---|---|---|
| ``kr_est`` | KR | ``HHKST668300C0`` 종목추정실적(종목마다) | 스냅샷 — 매일 받아 쌓으면 그날의 추정치 판본 이력이 된다 | 수신 순간 |
| ``kr_pgm_stk`` | KR | ``FHPPG04650201`` 종목별 프로그램매매 일별(종목마다) | 이력(날짜 행) | 그 날짜 개장 |
| ``kr_trdvol`` | KR | ``FHKST03010800`` 종목별 일별 매수·매도 체결량(종목마다) | 이력(날짜 행) | 그 날짜 개장 |
| ``kr_loan`` | KR | ``HHPST074500C0`` 일별 대차거래추이(종목마다, 신규·상환·잔고) — DAT-27 공매도 급증 대용 입력 | 이력(날짜 행) | 그 날짜 개장 |
| ``kr_ssts`` | KR | ``FHPST04830000`` 일별 공매도 체결(종목마다, 체결량·거래량) — DAT-27 | 이력(날짜 행) | 그 날짜 개장 |
| ``kr_status`` | KR | ``FHKST01010100`` 현재가의 종목상태 다섯 칸(종목마다) — 관리·투자경고/위험·정리매매·거래정지 — 와 외국인 두 칸(RPT-N7)·시세 네 칸(종목분석 KR) | 스냅샷 | 수신 순간 |
| ``us_rank_updown`` · ``us_rank_volsurge`` · ``us_rank_amount`` · ``us_rank_newhl`` · ``us_rank_fluct`` | US | ``HHDFS76290000`` 상승률·하락률 · ``76270000`` 거래량급증 · ``76320010`` 거래대금 · ``76300000`` 신고·신저가 · ``76260000`` 급등락(거래소 NAS·NYS·AMS 마다) | 순위 스냅샷 | 수신 순간 |
| ``us_ind`` | US | ``HHDFS76370100`` 업종 목록 → ``HHDFS76370000`` 업종별 종목(거래소·업종마다) | 소속 스냅샷 | 수신 순간 |

* 추정실적의 칸: 블록(``output1``~``output4``)마다 — 목록 블록은 ``o<n>_r<행 번호 2자리>_<칸>``, 객체 블록은 ``o<n>_<칸>``.
  행 번호는 응답의 순서다(행의 뜻 = 계정·결산월은 같은 응답의 다른 블록이 말한다 — 같은 순간의 행으로 함께 남아 복원
  가능). 해가 바뀌어 열(``data1``…)의 결산월이 밀리는지는 실호출 전이라 모른다.
* 추정실적의 결산년월(``output4`` 의 ``dt`` — ``data<k>`` 열 = ``dt`` 행 ``k``): 2026-10-03~13 스냅샷에서 실적 연도는
  ``2025.12`` 처럼 수로 왔고, 추정 연도 행은 한 번도 실리지 않았다(수 아닌 표기 — 추정 표지로 보인다). 그래서 ``dt`` 는
  :func:`settlement_cells` 가 따로 읽는다: ``o4_r<k>_dt`` = 연.월(수) · ``o4_r<k>_dt_e`` = 추정 표지(``E``, 괄호·공백 허용)면
  1 · 없으면 0. 그 밖의 표기는 칸 없음 + 원문 사유(다음 실행이 표기를 말해 준다).
* 외국인 두 칸(``kr_status``, RPT-N7): 같은 현재가 응답의 ``hts_frgn_ehrt``·``frgn_hldn_qty`` 를 원문 수 그대로 —
  이름으로 읽히는 뜻(HTS 외국인 소진율 %, 외국인 보유 주식 수)은 실응답 대조 전이라 확정하지 않는다. 빈 칸·없는 칸·
  수 아닌 표기 = 빈 칸(MISSING, 수 아닌 표기는 사유). 호출이 늘지 않는다. 상태 판정(``classify_features``)은 다섯 칸만 읽는다.
* 시세 네 칸(``kr_status``, company_analysis KR 이관 — 리드 6e 2026-10-15 결정 §5-2): 같은 현재가 응답의 ``lstn_stcn``(상장
  주식 수)·``cpfn``(자본금)·``stck_fcam``(액면가)·``pbr`` 을 외국인 두 칸과 같은 규칙으로(원문 수 · 원문 단위, 빈 칸·수 아닌
  표기 = MISSING). 옛 Python 종목분석이 분석마다 같은 응답에서 읽던 칸(``MarketSnapshot`` 의 ``listed_shares``·
  ``paid_in_capital_raw``·``face_value``·``reference_pbr``)을 Rust 조립기가 lake 에서 읽게 한다. 호출이 늘지 않는다.
* 종목상태(``kr_status``, `STRATEGY.md` §2 종목 상태 · §5-1 A16): 칸 이름이 2026-06-01 실호출(`tests/unit/test_stock_status.py`
  005930 응답)로 확인된 다섯 칸만 — ``iscd_stat_cls_code``·``mrkt_warn_cls_code`` = 두 자리 코드를 수로(``"00"`` → 0, 읽는 쪽이
  두 자리로 되돌린다), ``sltr_yn``·``temp_stop_yn``·``mang_issu_cls_code`` = Y → 1 · N → 0. 빈 칸·모르는 표기 = 빈 칸(MISSING 행 —
  정상으로 접지 않는다, 사유 남김). 다섯 칸이 하나도 없는 응답 = 스키마 표류(구 `kis_stock_status_provider` 의 가드) → 관측 없음 +
  사유. 판정(차단 여부)은 Rust `stock_data::kr_status::classify` 가 한다 — 여기는 옮기기만.
* 이력형은 ``kis_observe`` 와 같은 확정 규칙: 그 날짜 정규장 완료 + 3시간 전에 받은 행은 쓰지 않는다(첫 수신이 서므로).
  대차(``kr_loan``)만 더 보수적으로 **다음 날 07:00 KST**(정규장 완료 + 15시간 30분) 전에 받은 행을 쓰지 않는다 — 예탁원 대차
  집계가 그날 저녁에 확정되는지 실측 전이라, 첫 수신이 미확정 값으로 서는 것을 막는다(DAT-27). 저녁 실행은 전날 행까지 적는다.
* 순위의 순서: ``pos`` = 응답 목록 안의 위치(1부터) — 순위 응답이 말하는 유일한 것을 그대로 남긴다.
* 업종 소속: ``us_ind__icod`` = 업종 코드(분류 번호, 수가 아니다 — 같은 순간 행으로 소속을 남기는 표기). 코드가 숫자가
  아니거나 앞자리가 0 이면(수로 옮기면 표기가 바뀐다) 그 업종은 사유만.
* 신고·신저(``us_rank_newhl``, ``HHDFS76300000``): 2026-10-03(토) 실행에서 6조합 전부 ``OPSQ2001``(입력 오류) — 같은 실행의
  ``MINX=9`` 순위(거래량급증·급등락)는 통과했고, 우리 파라미터는 공식 예제(``examples_llm/overseas_stock/new_highlow``:
  EXCD·MINX·VOL_RANG·GUBN·GUBN2·KEYB·AUTH)와 칸·값이 같다. 가설 = ① 뉴욕 세션 밖(비거래일·장 마감 전) 호출 ② 이 TR 에서만
  ``MINX=9`` 불가 ③ ``GUBN2=1``(돌파유지) 불가. 처리: ①은 호출 전에 거른다(뉴욕 날짜가 거래일이고 그날 정규장 마감 뒤일 때만 —
  예약 슬롯 07:00 KST 화~토 = 전날 18:00 ET 와 맞는다). 그래도 첫 호출이 ``OPSQ2001`` 이면 실행당 한 번만 ``GUBN2=0`` →
  ``MINX=0`` 으로 바꿔 본다(:data:`NEWHL_FALLBACKS`). 통과한 변형이 있으면 그 실행의 나머지를 그 변형으로 받고 칸 앞에 변형
  표지를 붙인다(``high_g0_…`` = 일시돌파 · ``high_m0_…`` = 1분전) — 뜻이 다른 값을 같은 이름에 섞지 않는다. 모두 거절이면
  그 실행의 신고·신저를 멈추고 사유(``msg1`` 포함)를 남긴다.

호출 예산: ``max_calls`` 로 실행당 상한(넘으면 남은 종목·목록을 부르지 않고 사유), 간격·초당 한도 재시도·토큰은
:class:`~stockbot_io.providers.kis.KisQuoteClient`. 처음 5번 연속 실패면 그 묶음을 멈춘다(키·권한 문제를 수천 번 묻지 않게).
"""

from __future__ import annotations

import re
import time
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date, timedelta
from typing import Any

from ..normalize.bars import NormalizeError, session_close_ns, session_open_ns
from ..normalize.features import FEATURE_VERSION
from .base import CallBudget, ProviderError, as_text, payload_sha256
from .kis import KisQuoteClient, KisRejected
from .kis_observe import (
    BLANKS,
    SETTLE_MARGIN,
    _dated_rows,
    _is_value_field,
    _number,
    _value_of,
)

PROVIDER_ID = "kis_symbol_observe"
PROVIDER_VERSION = "1.0.0"
SEPARATOR = "__"
EST = ("/uapi/domestic-stock/v1/quotations/estimate-perform", "HHKST668300C0")
PGM_STK = ("/uapi/domestic-stock/v1/quotations/program-trade-by-stock-daily", "FHPPG04650201")
TRDVOL = ("/uapi/domestic-stock/v1/quotations/inquire-daily-trade-volume", "FHKST03010800")
LOAN = ("/uapi/domestic-stock/v1/quotations/daily-loan-trans", "HHPST074500C0")
SSTS = ("/uapi/domestic-stock/v1/quotations/daily-short-sale", "FHPST04830000")
#: 이력형 묶음 → (경로, TR). 대차는 1콜 100행·공매도는 30행 상한(2026-10-06 연구 수집 실측) — 창은 그보다 짧다.
HISTORY_SETS: dict[str, tuple[str, str]] = {
    "kr_pgm_stk": PGM_STK,
    "kr_trdvol": TRDVOL,
    "kr_loan": LOAN,
    "kr_ssts": SSTS,
}
#: 묶음별 확정 여유(없으면 ``SETTLE_MARGIN``) — 대차 = 다음 날 07:00 KST.
HISTORY_SETTLE_NS = {"kr_loan": (15 * 3_600 + 30 * 60) * 10**9}
#: 백필 페이지(``history_pages`` > 1)를 받는 날짜 구간 묶음 → 구간 끝 칸(company_analysis KR 이관, 리드 2026-10-18 —
#: 종목분석 공매도·대차 180 일). 한 콜의 가장 오래된 행이 구간 시작보다 늦으면(행 상한 — 대차 100 · 공매도 30) 그 전날을
#: 끝으로 다시 묻고, 행이 없거나 새 날짜가 없거나 시작에 닿으면 멈춘다.
PAGED_HISTORY_SETS: dict[str, str] = {"kr_loan": "END_DATE", "kr_ssts": "FID_INPUT_DATE_2"}


def _window_end_params(name: str, end: date) -> dict[str, str]:
    """다음 페이지의 구간 끝 인자(:data:`PAGED_HISTORY_SETS`)."""
    return {PAGED_HISTORY_SETS[name]: end.strftime("%Y%m%d")}
STATUS = ("/uapi/domestic-stock/v1/quotations/inquire-price", "FHKST01010100")
#: ``kr_status`` 의 칸 — (칸, 종류). 코드 = 두 자리 숫자 코드, 플래그 = Y/N.
STATUS_FIELDS: tuple[tuple[str, str], ...] = (
    ("iscd_stat_cls_code", "code"),
    ("mrkt_warn_cls_code", "code"),
    ("sltr_yn", "flag"),
    ("temp_stop_yn", "flag"),
    ("mang_issu_cls_code", "flag"),
)
#: ``kr_status`` 에 함께 남기는 외국인 칸(RPT-N7, 모듈 문서) — 원문 수, 뜻 미확정.
FOREIGN_FIELDS = ("hts_frgn_ehrt", "frgn_hldn_qty")
#: ``kr_status`` 에 함께 남기는 시세 칸(모듈 문서) — 원문 수 · 원문 단위.
QUOTE_FIELDS = ("lstn_stcn", "cpfn", "stck_fcam", "pbr")
#: 추정실적 결산년월 표기(모듈 문서) — 연 · 월 · 추정 표지.
SETTLEMENT_LABEL = re.compile(r"(\d{4})[./]?(\d{2})\s*(?:\(\s*([Ee])\s*\)|([Ee]))?")
IND_LIST = ("/uapi/overseas-price/v1/quotations/industry-price", "HHDFS76370100")
IND_MEMBERS = ("/uapi/overseas-price/v1/quotations/industry-theme", "HHDFS76370000")
US_EXCHANGES = ("NAS", "NYS", "AMS")
#: 거래소 코드 → symbol master venue.
US_VENUE = {"NAS": "NAS", "NYS": "NYS", "AMS": "AMS"}
#: 순위 응답의 종목 칸 후보(앞의 것부터 — 실호출 전).
US_SYMBOL_FIELDS = ("symb", "rsym")
#: 업종 목록 응답의 업종 코드 칸 후보.
INDUSTRY_CODE_FIELDS = ("icod",)
MAX_CONSECUTIVE_FAILURES = 5
DEFAULT_MAX_CALLS = 3_000
DEFAULT_HISTORY_SESSIONS = 5
#: 순위 묶음 — 묶음 → (경로, TR, [(변형 이름, 추가 인자)]).
RANKINGS: dict[str, tuple[str, str, tuple[tuple[str, dict[str, str]], ...]]] = {
    "us_rank_updown": (
        "/uapi/overseas-stock/v1/ranking/updown-rate",
        "HHDFS76290000",
        (("up", {"NDAY": "0", "GUBN": "1"}), ("down", {"NDAY": "0", "GUBN": "0"})),
    ),
    "us_rank_volsurge": (
        "/uapi/overseas-stock/v1/ranking/volume-surge",
        "HHDFS76270000",
        (("all", {"MINX": "9"}),),
    ),
    "us_rank_amount": (
        "/uapi/overseas-stock/v1/ranking/trade-pbmn",
        "HHDFS76320010",
        (("all", {"NDAY": "0", "PRC1": "", "PRC2": ""}),),
    ),
    "us_rank_newhl": (
        "/uapi/overseas-stock/v1/ranking/new-highlow",
        "HHDFS76300000",
        (
            ("high", {"MINX": "9", "GUBN": "1", "GUBN2": "1"}),
            ("low", {"MINX": "9", "GUBN": "0", "GUBN2": "1"}),
        ),
    ),
    "us_rank_fluct": (
        "/uapi/overseas-stock/v1/ranking/price-fluct",
        "HHDFS76260000",
        (("surge", {"MINX": "9", "GUBN": "1"}), ("plunge", {"MINX": "9", "GUBN": "0"})),
    ),
}
NEWHL_SET = "us_rank_newhl"
#: ``OPSQ2001`` 가설 사다리(실행당 한 번, 첫 거절 자리에서) — (표지, 바꾸는 칸).
NEWHL_FALLBACKS: tuple[tuple[str, dict[str, str]], ...] = (
    ("g0", {"GUBN2": "0"}),
    ("m0", {"MINX": "0"}),
)
KR_SETS = ("kr_est", "kr_pgm_stk", "kr_trdvol", "kr_status", "kr_loan", "kr_ssts")
US_SETS = (*RANKINGS, "us_ind")
SETS = (*KR_SETS, *US_SETS)
SET_MARKET = {**dict.fromkeys(KR_SETS, "KR"), **dict.fromkeys(US_SETS, "US")}
#: ``--set`` 묶음 이름 → 실제 묶음(``us_rank`` = 순위 5종).
SET_GROUPS = {"us_rank": tuple(RANKINGS)}


def expand_sets(names: Iterable[str]) -> list[str]:
    out: list[str] = []
    for name in names:
        for item in SET_GROUPS.get(name, (name,)):
            if item not in SETS:
                raise ProviderError(
                    f"모르는 묶음: {item!r} (가능: {', '.join([*SETS, *SET_GROUPS])})"
                )
            if item not in out:
                out.append(item)
    return out


@dataclass
class Observation:
    """한 종목·한 순간의 원문 칸들(정규화 전)."""

    symbol: str
    venue: str | None
    ts_ns: int
    received_ns: int
    cells: dict[str, str]


@dataclass
class SetReport:
    """한 묶음의 관측 + 부르지 못한 것과 사유."""

    name: str
    observations: list[Observation] = field(default_factory=list)
    skipped: list[str] = field(default_factory=list)
    revisions: list[str] = field(default_factory=list)
    calls: int = 0


def value_cells(row: Mapping[str, Any]) -> dict[str, str]:
    """수치 칸(수이거나 빈 칸인 값 필드) — `kis_observe` 와 같은 규칙."""
    out = {}
    for name, raw in row.items():
        if not isinstance(name, str) or not _is_value_field(name):
            continue
        text = as_text(raw)
        if text in BLANKS or _number(text) is not None:
            out[name] = text
    return out


class SymbolObserver:
    """묶음별 수집. ``fetch_set`` = 원문 → `Observation` 목록(판정·행 만들기는 job 이 한다)."""

    def __init__(
        self,
        client: KisQuoteClient,
        *,
        budget: CallBudget,
        now_ns: Callable[[], int] = time.time_ns,
        history_sessions: int = DEFAULT_HISTORY_SESSIONS,
        history_pages: int = 1,
    ) -> None:
        self._client = client
        self._budget = budget
        self._now_ns = now_ns
        self._history = history_sessions
        self._pages = history_pages

    # ── 공통 ───────────────────────────────────────────────────────────────
    def _call(
        self, report: SetReport, path: str, tr_id: str, params: Mapping[str, str], what: str
    ) -> dict[str, Any] | None:
        if not self._budget.take():
            report.skipped.append(
                f"{report.name}: 호출 예산 {self._budget.limit}회 소진 — {what} 부터 미수집"
            )
            raise _Exhausted
        report.calls += 1
        try:
            body = self._client.get(path, tr_id, params)
        except ProviderError as exc:
            report.skipped.append(f"{report.name}: {what} 실패 — {exc}")
            return None
        report.revisions.append(f"kis:{tr_id}:{what}:{payload_sha256(body)[:16]}")
        return body

    def fetch_set(self, name: str, *, date_iso: str, symbols: Sequence[str] = ()) -> SetReport:
        report = SetReport(name)
        try:
            if name == "kr_est":
                self._per_symbol(report, symbols, self._estimate)
            elif name == "kr_status":
                self._per_symbol(report, symbols, self._status)
            elif name in HISTORY_SETS:
                end = date.fromisoformat(date_iso)
                start = end - timedelta(days=self._history * 7 // 5 + 7)
                self._per_symbol(
                    report, symbols, lambda r, s: self._history_rows(r, s, name, start, end)
                )
            elif name in RANKINGS:
                self._ranking(report)
            elif name == "us_ind":
                self._industry(report)
            else:
                raise ProviderError(f"모르는 묶음: {name!r}")
        except _Exhausted:
            pass
        return report

    def _per_symbol(
        self,
        report: SetReport,
        symbols: Sequence[str],
        one: Callable[[SetReport, str], bool],
    ) -> None:
        failures = 0
        for symbol in symbols:
            if one(report, symbol):
                failures = 0
            else:
                failures += 1
                if failures >= MAX_CONSECUTIVE_FAILURES and not report.observations:
                    report.skipped.append(
                        f"{report.name}: 처음 {failures}종목 연속 실패 — 묶음 중단(키·권한·TR 확인)"
                    )
                    return

    # ── KR 종목마다 ────────────────────────────────────────────────────────
    def _estimate(self, report: SetReport, symbol: str) -> bool:
        body = self._call(report, *EST, {"SHT_CD": symbol}, symbol)
        if body is None:
            return False
        received = int(self._now_ns())
        cells: dict[str, str] = {}
        for block in ("output1", "output2", "output3", "output4"):
            value = body.get(block)
            tag = "o" + block.removeprefix("output")
            if isinstance(value, Mapping):
                cells.update({f"{tag}_{k}": v for k, v in value_cells(value).items()})
            elif isinstance(value, list):
                for index, row in enumerate(value):
                    if isinstance(row, Mapping):
                        prefix = f"{tag}_r{index:02d}"
                        cells.update({f"{prefix}_{k}": v for k, v in value_cells(row).items()})
                        labels, unread = settlement_cells(prefix, row)
                        cells.update(labels)
                        if unread is not None:
                            report.skipped.append(
                                f"kr_est: {symbol} {prefix}_dt 표기 {unread!r} 모름 — 칸 없음"
                            )
        if cells:
            report.observations.append(Observation(symbol, None, received, received, cells))
        else:
            report.skipped.append(f"kr_est: {symbol} 수치 칸 0(추정치 없는 종목)")
        return True

    def _status(self, report: SetReport, symbol: str) -> bool:
        body = self._call(report, *STATUS, {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": symbol}, symbol)
        if body is None:
            return False
        received = int(self._now_ns())
        output = body.get("output")
        book = output[0] if isinstance(output, list) and output else output
        if not isinstance(book, Mapping) or not any(name in book for name, _ in STATUS_FIELDS):
            report.skipped.append(f"kr_status: {symbol} 상태 칸이 하나도 없는 응답 — 스키마 표류, 관측 없음")
            return False
        cells, odd = status_cells(book)
        foreign, odd_foreign = foreign_cells(book)
        cells.update(foreign)
        odd += odd_foreign
        quote, odd_quote = quote_cells(book)
        cells.update(quote)
        odd += odd_quote
        if odd:
            report.skipped.append(f"kr_status: {symbol} 모르는 표기 {', '.join(odd)} — 빈 칸(MISSING)")
        report.observations.append(Observation(symbol, None, received, received, cells))
        return True

    def _history_rows(
        self, report: SetReport, symbol: str, name: str, start: date, end: date
    ) -> bool:
        if name == "kr_pgm_stk":
            path, tr_id = PGM_STK
            params = {
                "FID_COND_MRKT_DIV_CODE": "J",
                "FID_INPUT_ISCD": symbol,
                "FID_INPUT_DATE_1": end.strftime("%Y%m%d"),
            }
            key = "output"
        elif name == "kr_trdvol":
            path, tr_id = TRDVOL
            params = {
                "FID_COND_MRKT_DIV_CODE": "J",
                "FID_INPUT_ISCD": symbol,
                "FID_PERIOD_DIV_CODE": "D",
                "FID_INPUT_DATE_1": start.strftime("%Y%m%d"),
                "FID_INPUT_DATE_2": end.strftime("%Y%m%d"),
            }
            key = "output2"
        elif name == "kr_loan":
            # 대차: 시장 구분 "3" = 종목 단위(`kis_research_axes.fetch_loan_balances` 와 같은 인자).
            path, tr_id = LOAN
            params = {
                "MRKT_DIV_CLS_CODE": "3",
                "MKSC_SHRN_ISCD": symbol,
                "START_DATE": start.strftime("%Y%m%d"),
                "END_DATE": end.strftime("%Y%m%d"),
                "CTS": "",
            }
            key = "output1"
        else:
            path, tr_id = SSTS
            params = {
                "FID_COND_MRKT_DIV_CODE": "J",
                "FID_INPUT_ISCD": symbol,
                "FID_INPUT_DATE_1": start.strftime("%Y%m%d"),
                "FID_INPUT_DATE_2": end.strftime("%Y%m%d"),
            }
            key = "output2"
        unsettled = closed = 0
        seen: set[date] = set()
        window_end = end
        # 날짜 구간 TR 의 백필 페이지(``history_pages``, :data:`PAGED_HISTORY_SETS`): 가장 오래된 행이 구간 시작보다
        # 늦으면 그 행 전날을 끝으로 다시 묻는다(일별 실행 = 1 페이지 그대로).
        for page in range(self._pages if name in PAGED_HISTORY_SETS else 1):
            if page:
                params = {**params, **_window_end_params(name, window_end)}
            body = self._call(report, path, tr_id, params, symbol)
            if body is None:
                if page == 0:
                    return False
                break  # 앞 페이지의 행은 남는다(실패는 _call 이 사유로 남겼다)
            received = int(self._now_ns())
            try:
                dated = _dated_rows(body, key, strict=True, where=f"{tr_id}:{symbol}")
            except NormalizeError as exc:
                report.skipped.append(f"{name}: {symbol} 응답 형식 — {exc}")
                if page == 0:
                    return False
                break
            before = len(seen)
            for day, row in dated:
                if not start <= day <= end or day in seen:
                    continue
                seen.add(day)
                try:
                    opened = session_open_ns("KR", day.isoformat())
                    closes = session_close_ns("KR", day.isoformat())
                except NormalizeError:
                    closed += 1
                    continue
                if closes + HISTORY_SETTLE_NS.get(name, SETTLE_MARGIN["KR"]) > received:
                    unsettled += 1
                    continue
                cells = value_cells(row)
                if cells:
                    report.observations.append(Observation(symbol, None, opened, received, cells))
            oldest = min((day for day, _row in dated), default=None)
            if oldest is None or oldest <= start or len(seen) == before:
                break
            window_end = oldest - timedelta(days=1)
        if unsettled:
            report.skipped.append(f"{name}: {symbol} 확정 여유 전 행 {unsettled}개 — 쓰지 않음")
        if closed:
            report.skipped.append(f"{name}: {symbol} 개장일 아닌 날짜 행 {closed}개 — 쓰지 않음")
        return True

    # ── US 목록 ────────────────────────────────────────────────────────────
    def _get(self, report: SetReport, path: str, tr_id: str, params: Mapping[str, str], what: str):
        """`_call` 과 같지만 거절을 삼키지 않는다(호출자가 ``msg_cd`` 로 분기한다)."""
        if not self._budget.take():
            report.skipped.append(
                f"{report.name}: 호출 예산 {self._budget.limit}회 소진 — {what} 부터 미수집"
            )
            raise _Exhausted
        report.calls += 1
        body = self._client.get(path, tr_id, params)
        report.revisions.append(f"kis:{tr_id}:{what}:{payload_sha256(body)[:16]}")
        return body

    def _newhl(self, report: SetReport) -> None:
        path, tr_id, variants = RANKINGS[report.name]
        reason = us_session_reason(int(self._now_ns()))
        if reason is not None:
            report.skipped.append(f"{report.name}: {reason} — 호출 안 함(OPSQ2001 가설 ①)")
            return
        override: dict[str, str] = {}
        tag = ""
        probed = False
        for excd in US_EXCHANGES:
            for variant, extra in variants:
                params = {
                    "EXCD": excd,
                    "VOL_RANG": "0",
                    "AUTH": "",
                    "KEYB": "",
                    **extra,
                    **override,
                }
                what = f"{excd}:{variant}" + (f"/{tag}" if tag else "")
                try:
                    body = self._get(report, path, tr_id, params, what)
                except KisRejected as exc:
                    if exc.msg_cd != "OPSQ2001" or probed:
                        report.skipped.append(f"{report.name}: {what} 실패 — {exc}")
                        continue
                    probed = True
                    report.skipped.append(f"{report.name}: {what} 기본 파라미터 거절 — {exc}")
                    found = None
                    for label, change in NEWHL_FALLBACKS:
                        trial = {**params, **change}
                        try:
                            body = self._get(
                                report, path, tr_id, trial, f"{excd}:{variant}/{label}"
                            )
                        except ProviderError as retry_exc:
                            report.skipped.append(
                                f"{report.name}: 가설 {label} {change} 도 거절 — {retry_exc}"
                            )
                            continue
                        found = (label, change, body)
                        break
                    if found is None:
                        report.skipped.append(
                            f"{report.name}: OPSQ2001 — 공식 예제 파라미터·GUBN2=0·MINX=0 모두 거절 → 세션 데이터 없음"
                            " 가설(①), 이번 실행 신고·신저 중단"
                        )
                        return
                    tag, override, body = found
                    report.skipped.append(
                        f"{report.name}: 변형 {tag} {override} 통과 — 이번 실행 나머지를 그 변형으로(칸 앞 '<변형>_{tag}_')"
                    )
                except ProviderError as exc:
                    report.skipped.append(f"{report.name}: {what} 실패 — {exc}")
                    continue
                received = int(self._now_ns())
                prefix = f"{variant}_{tag}_" if tag else f"{variant}_"
                self._members(report, body, excd, received, prefix=prefix)

    def _ranking(self, report: SetReport) -> None:
        if report.name == NEWHL_SET:
            self._newhl(report)
            return
        path, tr_id, variants = RANKINGS[report.name]
        for excd in US_EXCHANGES:
            for variant, extra in variants:
                params = {"EXCD": excd, "VOL_RANG": "0", "AUTH": "", "KEYB": "", **extra}
                body = self._call(report, path, tr_id, params, f"{excd}:{variant}")
                if body is None:
                    continue
                received = int(self._now_ns())
                self._members(report, body, excd, received, prefix=f"{variant}_")

    def _industry(self, report: SetReport) -> None:
        for excd in US_EXCHANGES:
            listing = self._call(report, *IND_LIST, {"EXCD": excd, "AUTH": ""}, f"{excd}:list")
            if listing is None:
                continue
            codes: list[str] = []
            for row in _rows(listing, "output2"):
                code = next(
                    (as_text(row.get(n)) for n in INDUSTRY_CODE_FIELDS if as_text(row.get(n))), ""
                )
                if code:
                    codes.append(code)
            if not codes:
                report.skipped.append(
                    f"us_ind: {excd} 업종 목록에 코드 칸({'·'.join(INDUSTRY_CODE_FIELDS)}) 없음"
                )
                continue
            for code in dict.fromkeys(codes):
                if not code.isdigit() or (len(code) > 1 and code[0] == "0"):
                    # 수로 옮기면 표기가 달라지는 코드(글자·앞자리 0)는 소속을 쓰지 않는다.
                    report.skipped.append(
                        f"us_ind: {excd} 업종 코드 {code!r} 는 수로 옮기면 표기가 바뀐다 — 소속 미기록"
                    )
                    continue
                params = {"EXCD": excd, "ICOD": code, "VOL_RANG": "0", "AUTH": "", "KEYB": ""}
                body = self._call(report, *IND_MEMBERS, params, f"{excd}:{code}")
                if body is None:
                    continue
                received = int(self._now_ns())
                self._members(report, body, excd, received, prefix="", extra={"icod": code})

    def _members(
        self,
        report: SetReport,
        body: Mapping[str, Any],
        excd: str,
        received: int,
        *,
        prefix: str,
        extra: Mapping[str, str] | None = None,
    ) -> None:
        seen: set[str] = set()
        no_symbol = 0
        for position, row in enumerate(_rows(body, "output2"), start=1):
            symbol = next(
                (as_text(row.get(n)) for n in US_SYMBOL_FIELDS if as_text(row.get(n))), ""
            )
            if not symbol:
                no_symbol += 1
                continue
            if symbol in seen:
                continue
            seen.add(symbol)
            cells = {f"{prefix}{k}": v for k, v in value_cells(row).items()}
            if prefix:
                cells[f"{prefix}pos"] = str(position)
            cells.update(extra or {})
            report.observations.append(
                Observation(symbol, US_VENUE[excd], received, received, cells)
            )
        if no_symbol:
            report.skipped.append(
                f"{report.name}: {excd} 종목 칸({'·'.join(US_SYMBOL_FIELDS)}) 없는 행 {no_symbol}개"
            )


def status_cells(book: Mapping[str, Any]) -> tuple[dict[str, str], list[str]]:
    """현재가 응답의 상태 다섯 칸 → 수 표기 칸(빈 칸 = 모름) + 모르는 표기 목록."""
    cells: dict[str, str] = {}
    odd: list[str] = []
    for name, kind in STATUS_FIELDS:
        text = as_text(book.get(name)).strip().upper()
        if not text:
            cells[name] = ""
        elif kind == "code" and len(text) == 2 and text.isdigit():
            cells[name] = text
        elif kind == "flag" and text in ("Y", "N"):
            cells[name] = "1" if text == "Y" else "0"
        else:
            cells[name] = ""
            odd.append(f"{name}={text}")
    return cells, odd


def foreign_cells(book: Mapping[str, Any]) -> tuple[dict[str, str], list[str]]:
    """현재가 응답의 외국인 두 칸(:data:`FOREIGN_FIELDS`) → 원문 수(빈 칸·없는 칸 = 빈 칸) + 수 아닌 표기 목록."""
    return _raw_number_cells(book, FOREIGN_FIELDS)


def quote_cells(book: Mapping[str, Any]) -> tuple[dict[str, str], list[str]]:
    """현재가 응답의 시세 네 칸(:data:`QUOTE_FIELDS`) → :func:`foreign_cells` 와 같은 규칙."""
    return _raw_number_cells(book, QUOTE_FIELDS)


def _raw_number_cells(
    book: Mapping[str, Any], fields: Sequence[str]
) -> tuple[dict[str, str], list[str]]:
    cells: dict[str, str] = {}
    odd: list[str] = []
    for name in fields:
        text = as_text(book.get(name))
        if text in BLANKS or _number(text) is not None:
            cells[name] = text
        else:
            cells[name] = ""
            odd.append(f"{name}={text}")
    return cells, odd


def settlement_cells(prefix: str, row: Mapping[str, Any]) -> tuple[dict[str, str], str | None]:
    """추정실적 결산년월 ``dt``(모듈 문서) → (``<prefix>_dt`` = 연.월 · ``<prefix>_dt_e`` = 추정 표지 1/0, 못 읽은 원문).

    ``dt`` 가 없거나 빈 칸이면 칸도 사유도 없다(빈 칸은 :func:`value_cells` 가 MISSING 으로 남긴다).
    """
    text = as_text(row.get("dt"))
    if text in BLANKS:
        return {}, None
    found = SETTLEMENT_LABEL.fullmatch(text)
    if found is None:
        return {}, text
    year, month, bracketed, bare = found.groups()
    estimate = "1" if (bracketed or bare) else "0"
    return {f"{prefix}_dt": f"{year}.{month}", f"{prefix}_dt_e": estimate}, None


class _Exhausted(Exception):
    """호출 예산 소진 — 묶음을 거기서 끝낸다(사유는 이미 남겼다)."""


def us_session_reason(at_ns: int) -> str | None:
    """신고·신저를 물어도 되는 순간인가 — 뉴욕 날짜가 거래일이고 그날 정규장 마감 뒤면 None, 아니면 사유."""
    from datetime import datetime

    from .kis_observe import ZONES

    day = datetime.fromtimestamp(at_ns / 1_000_000_000, ZONES["US"]).date()
    try:
        closes = session_close_ns("US", day.isoformat())
    except NormalizeError:
        return f"뉴욕 날짜 {day} 는 거래일이 아니다"
    if at_ns < closes:
        return f"뉴욕 {day} 정규장 마감 전"
    return None


def _rows(body: Mapping[str, Any], key: str) -> list[Mapping[str, Any]]:
    block = body.get(key)
    if isinstance(block, Mapping):
        return [block] if block else []
    if isinstance(block, list):
        return [row for row in block if isinstance(row, Mapping) and row]
    return []


def feature_rows(
    report: SetReport, resolved: Mapping[tuple[str, str | None], str]
) -> tuple[list[dict[str, Any]], list[str]]:
    """관측 → ``features.v1`` 행(``resolved`` = (심볼, venue) → 영구 id). 반환 = (행, 사유).

    한 묶음에서 어떤 행에서도 수가 오지 않은 칸은 싣지 않는다(수인지 모른다). 같은 (종목, 순간, 칸)이 두 번 오면 첫 값.
    """
    numeric: set[str] = set()
    blank: set[str] = set()
    for obs in report.observations:
        for name, text in obs.cells.items():
            (blank if text in BLANKS else numeric).add(name)
    reasons: list[str] = []
    never = sorted(blank - numeric)
    if never:
        reasons.append(
            f"{report.name}: 늘 빈 칸 {len(never)}개({', '.join(never[:8])}) — 수인지 몰라 싣지 않음"
        )
    rows: list[dict[str, Any]] = []
    seen: dict[tuple[str, int, str], str] = {}
    missing = degraded = 0
    for obs in report.observations:
        instrument = resolved.get((obs.symbol, obs.venue))
        if instrument is None:
            continue
        for name in sorted(numeric & obs.cells.keys()):
            feature_id = f"{report.name}{SEPARATOR}{name}"
            key = (instrument, obs.ts_ns, feature_id)
            text = obs.cells[name]
            if key in seen:
                if seen[key] != text:
                    reasons.append(
                        f"{feature_id} {obs.symbol} @ {obs.ts_ns}: 응답마다 값이 다르다 — 첫 값"
                    )
                continue
            seen[key] = text
            value, quality = _value_of(text)
            missing += value is None
            degraded += quality == "DEGRADED"
            rows.append(
                {
                    "instrument_id": instrument,
                    "ts_ns": int(obs.ts_ns),
                    "feature_id": feature_id,
                    "feature_version": FEATURE_VERSION,
                    "value_kind": "STAT",
                    "value": value,
                    "value_raw": None,
                    "value_scale": None,
                    "sample_n": 1 if value is not None else None,
                    "confidence": None,
                    "available_at_ns": int(obs.received_ns),
                    "quality": quality or ("HEALTHY" if value is not None else "MISSING"),
                }
            )
    if missing:
        reasons.append(f"{report.name}: 빈 칸 {missing}개 — 값 없는(MISSING) 행")
    if degraded:
        reasons.append(f"{report.name}: 2^53 넘는 정수 {degraded}개 — DEGRADED")
    return rows, reasons


__all__ = [
    "DEFAULT_HISTORY_SESSIONS",
    "DEFAULT_MAX_CALLS",
    "FOREIGN_FIELDS",
    "HISTORY_SETS",
    "HISTORY_SETTLE_NS",
    "KR_SETS",
    "NEWHL_FALLBACKS",
    "NEWHL_SET",
    "PAGED_HISTORY_SETS",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "RANKINGS",
    "SEPARATOR",
    "SETS",
    "SETTLEMENT_LABEL",
    "SET_GROUPS",
    "SET_MARKET",
    "STATUS_FIELDS",
    "US_SETS",
    "Observation",
    "SetReport",
    "SymbolObserver",
    "expand_sets",
    "feature_rows",
    "foreign_cells",
    "settlement_cells",
    "status_cells",
    "us_session_reason",
    "value_cells",
]
