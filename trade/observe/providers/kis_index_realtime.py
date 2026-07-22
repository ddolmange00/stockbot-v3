"""KIS 실시간 지수·업종(섹터) 시세 — KRX 스크래핑 대체 (SH-8.12 그룹 C).

owner 2026-07-22: *"krx가 하고있는거 kis로 대체할수있는거 전부 대체하자 실시간으로 파악가능하게"*
그리고 대시보드 지적: *"장마감해도 코스피 선물이나 코스닥 선물로 실시간 확인할 수 있잖아"* ·
*"장마감 이후면 그냥 마지막 포착된 지수값 보여주고 그걸 기록하면 되는거지"*.

→ 이 모듈의 계약: **값과 관측시각(`fetched_at_utc`)을 항상 같이 낸다.** 장중이면 방금 값, 마감
후면 마지막 포착값 + 그때의 시각(나이 노출). 조용한 폴백(`x or {}`)으로 실패를 정상 빈값으로
둔갑시키지 않는다 — 못 받으면 `blank_reason` 에 사유가 남는다(`surface_export` 의 honest-blank
관례와 동일: `error`=고장 의심 / `blank_reason`=사유 있는 빈값).

## 실응답 확정 (2026-07-22 · `scripts/probe_kis_krx_replacement.py --fields`, 역할당 1콜)

**실시간 지수** — TR ``FHMIF10000000`` · ``/uapi/domestic-futureoption/v1/quotations/inquire-price``
params ``{FID_COND_MRKT_DIV_CODE: F, FID_INPUT_ISCD: 101W09}`` → rt_cd=0. ``output1``(선물 본체)은
항상 공백이고(선물 종목코드 체계 미확정 — `trade/infra/surface_export.py` §KR 지수선물 참조)
**지수는 output2/output3 dict 로 온다**:
```
output2 = {bstp_cls_code: 0001, hts_kor_isnm: 종합,     bstp_nmix_prpr: 6747.95,
           prdy_vrss_sign: 2, bstp_nmix_prdy_vrss: 231.68, bstp_nmix_prdy_ctrt: 3.56}
output3 = {bstp_cls_code: 2001, hts_kor_isnm: KOSPI200, bstp_nmix_prpr: 1073.39,
           prdy_vrss_sign: 2, bstp_nmix_prdy_vrss: 40.87,  bstp_nmix_prdy_ctrt: 3.96}
```
장 마감 후 조회에서도 값이 왔다(= owner 가 요구한 "마지막 포착값"이 이 경로로 충족된다).

**업종(섹터) 시세** — TR ``FHPUP02140000`` ·
``/uapi/domestic-stock/v1/quotations/inquire-index-category-price`` params
``{FID_COND_MRKT_DIV_CODE: U, FID_INPUT_ISCD: 0001, FID_COND_SCR_DIV_CODE: 20214,
FID_MRKT_CLS_CODE: K, FID_BLNG_CLS_CODE: 0}`` → rt_cd=0 · ``output2`` **38행**, 행 필드 =
``bstp_cls_code · hts_kor_isnm · bstp_nmix_prpr · bstp_nmix_prdy_vrss · prdy_vrss_sign ·
bstp_nmix_prdy_ctrt · acml_vol · acml_tr_pbmn · acml_vol_rlim · acml_tr_pbmn_rlim``.
같은 응답의 ``output1`` 은 코스피 자체의 확장 시세(OHLC + ``ascn_issu_cnt``/``down_issu_cnt``/
``stnr_issu_cnt`` 등락종목수 = breadth)인데 **여기서는 배선하지 않는다** — breadth 는 SH-8.12
그룹 B(`krx_breadth_provider`) 소관이라 소유 경계를 넘지 않는다. 필드는 위에 기록해 두었으니
그룹 B 는 재probe 없이 쓰면 된다.

## 실제 소비 경로 (2026-07-22 배선 완료 — "호출부 0" 아님)

    trade/infra/surface_export.py::_kr_index_live  (60s TTL · 모듈 싱글턴 provider · 3콜)
      → build_surface_snapshot 의 ``kr_index_live`` 섹션
        → dashboard/surface_reader.py (_SECTION_KEYS · offline 미러)
        → trade/observe/market_context/interpretation_brief.py::_facts_from_snapshot
          의 ``실시간_국장지수`` = **봇 실소비**(표시 전용 아님)

## 이 모듈은 여전히 krx_sector 의 대체가 아니다 — 단, 이유가 바뀌었다 (SH-8.15, 2026-07-22)

이 모듈(``FHPUP02140000``)은 **업종 지수 시세**만 주고 종목→업종 매핑은 주지 않는다. 그 점은
그대로다. 다만 *"그래서 종목→업종 분류는 KRX 가 계속 필요하다"* 던 옛 판정은 **틀렸다** — KIS 는
그 매핑을 **마스터 파일**(``{kospi,kosdaq}_code.mst.zip`` · 로그인·API 콜 0)로 배포하고 있었고,
SH-8.15 가 그걸 1차 소스로 배선했다(`kis_sector_master`). 이제 KRX 분류 프레임은 **폴백**이며
수치 축(등락률·시가총액)만 필수로 남는다.

옛 "taxonomy 일치 여부 **미확인**" 도 해소됐다 — 마스터의 업종코드와 이 TR 의 ``bstp_cls_code``
는 **같은 체계**임을 실측 확인했다(삼성전자 대분류 ``0027`` → ``"제조"`` · 중분류 ``0013`` →
``"전기·전자"``). 그래서 `kis_sector_master` 는 이름이 아니라 **코드로 join** 한다(이름 join 은
여전히 금지 — 틀린 join 은 조용히 잘못된 섹터 RS 를 만든다).

## 코스닥 실시간 — **확정**(2026-07-22 `scripts/probe_kis_kosdaq_realtime.py` 실행)

``FHMIF10000000`` 응답에는 코스피/KOSPI200 만 있고 코스닥이 없다. 코스닥은 업종 TR
``FHPUP02140000`` + ``FID_INPUT_ISCD=1001`` 로 받는다 → **753.34 실측**(코스닥 범위 700~900.
코스피였다면 6000 대가 왔을 것이므로 값 자체가 진위 증거 — probe 의 판별법이 그것이다).
``FID_MRKT_CLS_CODE`` 는 ``K``/``Q`` 어느 값이든 같은 응답이지만 **생략하면 ``OPSQ2001``** 이라
필수다. → ``SECTOR_KOSDAQ_PARAMS`` · ``fetch_kosdaq_index`` · ``get_kosdaq_index``.

## 미확인 (추측 등재 금지)

- **코스닥 응답의 컨테이너 배치**: 종합지수가 ``output1``(시장 자체 시세)에 오는지 ``output2`` 의
  ``종합`` 행으로 오는지 확인하지 않았다(코스피는 ``output2`` 첫 행이 ``0001 종합`` 실측).
  → 찍지 않고 **둘 다 본다**(``parse_category_composite``: output1 → 실패 시 output2 의 ``종합``
  행). 어느 쪽이든 파싱은 같은 ``parse_index_quote`` 라 필드명을 새로 추측하지 않으며, 둘 다 없으면
  값을 지어내지 않고 ``blank_reason`` 을 남긴다.
- **종합 행의 코드값**: 시장마다 다르다(코스피 ``0001``). 코스닥 코드값은 미확인이라 **코드가 아니라
  이름(``종합``)으로** 찾는다 — 추측한 코드로 고르면 엉뚱한 업종을 종합이라 부르게 된다.
- **하락일의 부호**: 관측된 것은 상승일(``prdy_vrss_sign=2``)뿐이라 ``bstp_nmix_prdy_vrss`` 원본이
  음수를 담는지 절대값인지 미확인. → 부호는 원본 값에 의존하지 않고 ``prdy_vrss_sign`` 으로만
  판정한다(``_signed`` — 원본이 어느 쪽이든 결과가 같아지도록 abs 후 부호 적용).
- ``output2`` 38행 중 어디까지가 규모지수(0001 종합·0002 대형주·0003 중형주 실측)이고 어디부터가
  산업 업종인지의 코드 경계 — 전 행을 그대로 싣고 분류하지 않는다(호출자가 판단).
"""
from __future__ import annotations

import math
from collections.abc import Callable
from dataclasses import dataclass

from trade.shared.kis.order_records import _to_float
from trade.shared.utils.logging import get_logger
from trade.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)

# TR/path 는 모듈 상수로 둔다(`krx_index_history._KIS_INDEX_PATH` 와 같은 관례). 둘 다 ``FH*``
# 시세 TR 이고 KIS 시세 TR_ID 는 paper/prod 공용이라(config.py PAPER_TR_IDS 주석) 환경 분기가
# 필요 없다 — 공유 `TrIds` dataclass 를 넓히지 않아 다른 작업과의 충돌면을 만들지 않는다.
REALTIME_INDEX_TR = "FHMIF10000000"
REALTIME_INDEX_PATH = "/uapi/domestic-futureoption/v1/quotations/inquire-price"
REALTIME_INDEX_PARAMS: dict[str, str] = {
    "FID_COND_MRKT_DIV_CODE": "F",
    "FID_INPUT_ISCD": "101W09",
}

SECTOR_TR = "FHPUP02140000"
SECTOR_PATH = "/uapi/domestic-stock/v1/quotations/inquire-index-category-price"
SECTOR_KOSPI_PARAMS: dict[str, str] = {
    "FID_COND_MRKT_DIV_CODE": "U",
    "FID_INPUT_ISCD": "0001",
    "FID_COND_SCR_DIV_CODE": "20214",
    "FID_MRKT_CLS_CODE": "K",
    "FID_BLNG_CLS_CODE": "0",
}
# 코스닥 — ``scripts/probe_kis_kosdaq_realtime.py`` 실행으로 확정(2026-07-22, SH-8.12 배선).
# ISCD=1001 → 753.34 실측(코스닥 종합 범위 700~900. 코스피였다면 6000 대가 왔을 것이므로 값 자체가
# 진위 증거다 — probe 의 판별법). ``FID_MRKT_CLS_CODE`` 는 ``K``/``Q`` 어느 쪽이든 같은 응답이지만
# **생략하면 ``OPSQ2001``** 이라 필수다. 그래서 코스피와 같은 ``K`` 를 싣는다(둘 다 통과한 값 중
# 이미 실측된 쪽 — 임의 변형 금지).
SECTOR_KOSDAQ_PARAMS: dict[str, str] = {
    "FID_COND_MRKT_DIV_CODE": "U",
    "FID_INPUT_ISCD": "1001",
    "FID_COND_SCR_DIV_CODE": "20214",
    "FID_MRKT_CLS_CODE": "K",
    "FID_BLNG_CLS_CODE": "0",
}
# 시장 자체(종합) 행의 종목명. 코스피 응답 ``output2`` 첫 행이 ``bstp_cls_code=0001 · 종합`` 으로
# 실측됐다(모듈 docstring §업종). 코드값은 시장마다 다르므로(코스피 0001) **코드가 아니라 이름으로**
# 찾는다 — 코스닥 종합의 코드값은 미확인이고, 추측한 코드로 조회하면 엉뚱한 행을 종합이라 부르게 된다.
_COMPOSITE_NAME = "종합"
# 코스닥 output1 은 이름을 안 실어 온다(실측 2026-07-22) — 화면에서 코스피 "종합"과 구분되도록
# 명시 라벨을 붙인다. 그냥 "종합"으로 두면 두 시장이 같은 이름으로 떠 오배선을 눈으로 못 잡는다.
_KOSDAQ_COMPOSITE_NAME = "코스닥 종합"

# KIS 등락 부호 코드. 1=상한 2=상승 3=보합 4=하한 5=하락.
# ⚠️ 실측된 것은 '2'(상승)뿐이다 — 나머지는 KIS 표준 규약이며 라이브 미확인. 미지의 코드는
# 부호 판정 불가로 보고 그 행을 버린다(0 으로 강등하지 않는다 — 원칙 D).
_SIGN_UP = frozenset({"1", "2"})
_SIGN_FLAT = frozenset({"3"})
_SIGN_DOWN = frozenset({"4", "5"})


@dataclass(frozen=True)
class IndexQuote:
    """지수/업종 1건의 실시간 시세. ``change``/``change_pct`` 는 부호 정규화된 값."""

    code: str            # bstp_cls_code (예 0001=종합 · 2001=KOSPI200)
    name: str            # hts_kor_isnm  (예 종합 · KOSPI200 · 대형주)
    current: float       # bstp_nmix_prpr  (지수 포인트 — 주가 아님)
    change: float        # bstp_nmix_prdy_vrss  (전일 대비 · 부호 정규화)
    change_pct: float    # bstp_nmix_prdy_ctrt  (전일 대비 % · 부호 정규화)


@dataclass(frozen=True)
class IndexSnapshot:
    """지수/업종 시세 묶음 + **관측 시각**.

    owner 요구의 핵심이 이 envelope 다 — 값만 들고 다니면 화면에서 "이게 지금 건지 어제 건지"를
    알 수 없다. ``fetched_at_utc`` 는 ``quotes`` 가 **실제로 관측된** 시각이다(재사용된 마지막
    성공값이면 그때의 시각 그대로 = 나이가 드러난다. 현재시각으로 갱신하지 않는다).

    ``quotes`` 가 비면 ``fetched_at_utc is None`` 이고 ``blank_reason`` 에 사유가 있다.
    불변식: ``bool(quotes) == (fetched_at_utc is not None) == (blank_reason is None)``.
    """

    quotes: tuple[IndexQuote, ...]
    fetched_at_utc: str | None
    source: str                  # "kis"
    blank_reason: str | None


def _signed(magnitude: float, sign_code: str) -> float | None:
    """``prdy_vrss_sign`` 으로 부호를 확정한다. 미지 코드 → None(그 행 폐기·honest).

    원본 필드가 음수를 담든 절대값을 담든 결과가 같도록 **abs 후 부호 적용**한다 — 하락일
    응답을 못 봤기 때문에(모듈 docstring §미확인) 원본 부호에 의존하지 않는 쪽이 안전하다.
    """
    m = abs(magnitude)
    if sign_code in _SIGN_UP:
        return m
    if sign_code in _SIGN_DOWN:
        return -m
    if sign_code in _SIGN_FLAT:
        return 0.0
    return None


def parse_index_quote(row: object, *, default_name: str | None = None) -> IndexQuote | None:
    """지수/업종 응답 1행(dict) → ``IndexQuote``. 파싱 불가 → None(로그 후 폐기·날조 금지).

    폐기 조건: dict 아님 · 이름 공백(``default_name`` 미지정 시) · 현재가 비유한/≤0 ·
    대비/등락률 비유한 · 부호코드 미지.

    ``default_name`` = 응답이 이름을 안 실을 때 호출자가 아는 사실로 채우는 라벨. **호출자가
    무엇을 요청했는지 알 때만** 쓴다(실측: 코스닥 ``output1`` 은 ``hts_kor_isnm``·``bstp_cls_code``
    가 둘 다 ``None`` 이고 값만 온다 — 아래 ``parse_category_composite`` 주석 참조). 이름이 없다는
    이유로 폐기하면 **값이 있는데 버리고 엉뚱한 컨테이너로 폴백**하는 사고가 난다.
    """
    if not isinstance(row, dict):
        return None
    name = str(row.get("hts_kor_isnm", "")).strip() or (default_name or "")
    if not name:
        return None
    current = _to_float(row.get("bstp_nmix_prpr"))
    if current is None or not math.isfinite(current) or current <= 0.0:
        log.debug("kis index quote %s has unusable price, skipping", name)
        return None
    raw_change = _to_float(row.get("bstp_nmix_prdy_vrss"))
    raw_pct = _to_float(row.get("bstp_nmix_prdy_ctrt"))
    if raw_change is None or raw_pct is None:
        log.debug("kis index quote %s missing change fields, skipping", name)
        return None
    if not math.isfinite(raw_change) or not math.isfinite(raw_pct):
        log.debug("kis index quote %s has non-finite change, skipping", name)
        return None
    sign_code = str(row.get("prdy_vrss_sign", "")).strip()
    change = _signed(raw_change, sign_code)
    change_pct = _signed(raw_pct, sign_code)
    if change is None or change_pct is None:
        log.warning("kis index quote %s has unknown sign code %r, skipping", name, sign_code)
        return None
    return IndexQuote(
        code=str(row.get("bstp_cls_code", "")).strip(),
        name=name,
        current=current,
        change=change,
        change_pct=change_pct,
    )


def parse_realtime_index(payload: object) -> list[IndexQuote]:
    """``FHMIF10000000`` 응답 → 지수 목록(코스피 종합 · KOSPI200).

    지수는 ``output2``/``output3`` **dict** 에 있다(``output1`` 은 선물 본체이며 항상 공백 —
    모듈 docstring). 파싱 불가 행은 건너뛰고, 아무것도 못 건지면 ``[]``(honest).
    """
    if not isinstance(payload, dict):
        return []
    out: list[IndexQuote] = []
    for key in ("output2", "output3"):
        quote = parse_index_quote(payload.get(key))
        if quote is not None:
            out.append(quote)
    return out


def parse_sector_quotes(payload: object) -> list[IndexQuote]:
    """``FHPUP02140000`` 응답 → 업종 목록(``output2`` 38행 · 규모지수 행 포함).

    규모지수(종합/대형주/중형주)와 산업 업종의 코드 경계가 미확인이라 **분류하지 않고 전 행을**
    그대로 싣는다(호출자 판단). 파싱 불가 행은 건너뛴다.
    """
    if not isinstance(payload, dict):
        return []
    rows = payload.get("output2")
    if not isinstance(rows, list):
        return []
    return [q for q in (parse_index_quote(r) for r in rows) if q is not None]


def parse_category_composite(
    payload: object, *, default_name: str | None = None, allow_sector_fallback: bool = True
) -> IndexQuote | None:
    """``FHPUP02140000`` 응답 → 그 시장의 **종합지수** 1건(코스피 ISCD=0001 / 코스닥 ISCD=1001).

    ⚠️ **실사고(2026-07-22) — 이 함수가 코스피 값을 코스닥이라고 반환했다.** 최초 구현은 "어느
    컨테이너에 실리는지 단정하지 않는다"는 이유로 ``output1`` 실패 시 ``output2`` 의 ``종합`` 행으로
    폴백했는데, ISCD=1001(코스닥) 응답의 실덤프는 이렇다:

    ``output1`` = ``{hts_kor_isnm: None, bstp_cls_code: None, bstp_nmix_prpr: "753.34"}``  ← 코스닥 정답
    ``output2`` = 38행 **전부 코스피 업종**(``0001 종합 6747.95`` · ``0002 대형주`` …)

    즉 ``output2`` 는 ISCD 와 무관하게 코스피 업종을 싣는다. ``output1`` 이 이름을 안 실어
    ``parse_index_quote`` 가 폐기하자 폴백이 발동해 **코스피 6747.95 를 코스닥으로 반환**했고,
    화면에는 "코스닥 실시간"이라며 코스피가 떴다(값 자체로만 판별 가능한 조용한 거짓값).

    그래서 컨테이너 폴백은 **호출자가 명시적으로 허용할 때만** 한다:
    · 코스피(``allow_sector_fallback=True``) — ``output2`` 첫 행이 종합으로 실측됨
    · 코스닥(``allow_sector_fallback=False``) — ``output1`` 전용. 없으면 값을 지어내지 않고 ``None``

    ``default_name`` 은 이름을 안 싣는 ``output1`` 에 호출자가 아는 라벨을 붙이는 용도다.
    """
    if not isinstance(payload, dict):
        return None
    quote = parse_index_quote(payload.get("output1"), default_name=default_name)
    if quote is not None:
        return quote
    if not allow_sector_fallback:
        return None
    for row in parse_sector_quotes(payload):
        if row.name == _COMPOSITE_NAME:
            return row
    return None


def _snapshot(quotes: list[IndexQuote], blank_reason: str) -> IndexSnapshot:
    """파싱 결과 → envelope. 값이 있으면 **지금이 관측 시각**이고, 없으면 사유만 남는다."""
    if not quotes:
        return IndexSnapshot(quotes=(), fetched_at_utc=None, source="kis", blank_reason=blank_reason)
    return IndexSnapshot(
        quotes=tuple(quotes), fetched_at_utc=utc_now_iso(), source="kis", blank_reason=None
    )


def fetch_realtime_index(client) -> IndexSnapshot:
    """KIS 실시간 지수 1콜 → ``IndexSnapshot``(값 + 관측시각). fail-soft: 예외/빈응답 → honest blank.

    ``client`` = 계좌없는 quote-only 클라이언트(``build_quote_client`` — 주문능력 구조적 0),
    ``client.query(tr_id=..., path=..., params=...) -> dict`` 계약만 사용한다.
    """
    try:
        payload = client.query(
            tr_id=REALTIME_INDEX_TR, path=REALTIME_INDEX_PATH, params=dict(REALTIME_INDEX_PARAMS)
        )
    except Exception as exc:
        log.warning("kis realtime index fetch failed: %s", type(exc).__name__)
        return IndexSnapshot(
            quotes=(), fetched_at_utc=None, source="kis",
            blank_reason=f"KIS 실시간 지수 조회 실패({type(exc).__name__}).",
        )
    return _snapshot(
        parse_realtime_index(payload),
        f"KIS 실시간 지수 응답에 사용 가능한 행 없음(rt_cd={str(payload.get('rt_cd'))[:8]})."
        if isinstance(payload, dict) else "KIS 실시간 지수 응답 형식 오류.",
    )


def fetch_sector_quotes(client, params: dict[str, str] | None = None) -> IndexSnapshot:
    """KIS 업종 시세 1콜 → ``IndexSnapshot``(값 + 관측시각). fail-soft.

    ``params`` 기본값 = 코스피(``SECTOR_KOSPI_PARAMS``·실측 확정). 코스닥 업종을 원하면
    ``SECTOR_KOSDAQ_PARAMS`` 를 넘긴다(2026-07-22 probe 확정). 코스닥 **종합지수**는 전용 함수
    ``fetch_kosdaq_index`` 를 쓴다 — 이 함수는 ``output2``(업종 행)만 읽기 때문이다.
    """
    try:
        payload = client.query(
            tr_id=SECTOR_TR, path=SECTOR_PATH,
            params=dict(params if params is not None else SECTOR_KOSPI_PARAMS),
        )
    except Exception as exc:
        log.warning("kis sector quotes fetch failed: %s", type(exc).__name__)
        return IndexSnapshot(
            quotes=(), fetched_at_utc=None, source="kis",
            blank_reason=f"KIS 업종 시세 조회 실패({type(exc).__name__}).",
        )
    return _snapshot(
        parse_sector_quotes(payload),
        f"KIS 업종 시세 응답에 사용 가능한 행 없음(rt_cd={str(payload.get('rt_cd'))[:8]})."
        if isinstance(payload, dict) else "KIS 업종 시세 응답 형식 오류.",
    )


def fetch_category_composite(
    client, params: dict[str, str], *,
    default_name: str | None = None, allow_sector_fallback: bool = True,
) -> IndexSnapshot:
    """업종 TR 1콜 → 그 시장의 **종합지수** ``IndexSnapshot``(값 + 관측시각). fail-soft.

    ``params`` 는 필수 인자다(기본값 없음) — 코스피/코스닥 중 무엇을 묻는지가 호출부에서 명시적으로
    읽혀야 한다. 기본값을 두면 호출부만 보고는 어느 시장인지 알 수 없다.

    ``default_name``·``allow_sector_fallback`` 은 ``parse_category_composite`` 로 전달된다 —
    코스닥은 ``output2`` 가 코스피 업종이라 폴백을 반드시 꺼야 한다(그 함수 주석의 실사고 참조).
    """
    try:
        payload = client.query(tr_id=SECTOR_TR, path=SECTOR_PATH, params=dict(params))
    except Exception as exc:
        log.warning("kis category composite fetch failed: %s", type(exc).__name__)
        return IndexSnapshot(
            quotes=(), fetched_at_utc=None, source="kis",
            blank_reason=f"KIS 종합지수 조회 실패({type(exc).__name__}).",
        )
    quote = parse_category_composite(
        payload, default_name=default_name, allow_sector_fallback=allow_sector_fallback
    )
    return _snapshot(
        [quote] if quote is not None else [],
        f"KIS 종합지수 응답에 사용 가능한 행 없음(rt_cd={str(payload.get('rt_cd'))[:8]})."
        if isinstance(payload, dict) else "KIS 종합지수 응답 형식 오류.",
    )


def fetch_kosdaq_index(client) -> IndexSnapshot:
    """코스닥 **종합지수** 실시간 1콜(``FHPUP02140000`` · ISCD=1001). fail-soft.

    ``FHMIF10000000``(코스피 경로) 응답에는 코스닥이 없다 — 그래서 코스닥만 업종 TR 을 탄다.

    ⚠️ ``allow_sector_fallback=False`` 가 **필수**다. 이 응답의 ``output2`` 는 ISCD 와 무관하게
    코스피 업종 38행을 싣기 때문에, 폴백을 켜두면 코스닥 조회가 코스피 6747.95 를 반환한다
    (2026-07-22 실사고 — 화면에 "코스닥 실시간"으로 코스피가 떴다). 값은 ``output1`` 에만 있고
    이름 필드가 비어 오므로 ``default_name`` 으로 라벨을 붙인다.
    """
    return fetch_category_composite(
        client, SECTOR_KOSDAQ_PARAMS,
        default_name=_KOSDAQ_COMPOSITE_NAME, allow_sector_fallback=False,
    )


class KisIndexRealtimeProvider:
    """실시간 지수·업종 시세 provider — **마지막 포착값 보존**(owner 요구의 본체).

    owner: *"장마감 이후면 그냥 마지막 포착된 지수값 보여주고 그걸 기록하면 되는거지."*
    → 이번 조회가 실패하면 마지막 성공 스냅샷을 **그때의 ``fetched_at_utc`` 그대로** 돌려준다
    (현재시각으로 갱신하면 옛 값이 방금 값으로 위장된다 — owner 가 지적한 바로 그 결함).
    한 번도 성공한 적 없으면 honest blank(``blank_reason``). 조용한 폴백 없음.

    ``surface_export._us_futures_live`` 의 last-good 관례와 같은 모양이다(이원화 0). 다만 TTL
    캐시는 두지 않는다 — 호출 주기는 호출자(export 데몬/스캔)가 정하고, 여기서 또 캐시하면
    "언제 값인지"가 두 겹으로 흐려진다.
    """

    def __init__(self, client, *, fetch_index: Callable[[object], IndexSnapshot] | None = None,
                 fetch_sectors: Callable[[object], IndexSnapshot] | None = None,
                 fetch_kosdaq: Callable[[object], IndexSnapshot] | None = None) -> None:
        """``fetch_*`` 는 테스트 주입 seam(네트워크 0). 미주입 시 라이브 KIS 조회."""
        self._client = client
        self._fetch_index = fetch_index if fetch_index is not None else fetch_realtime_index
        self._fetch_sectors = fetch_sectors if fetch_sectors is not None else fetch_sector_quotes
        self._fetch_kosdaq = fetch_kosdaq if fetch_kosdaq is not None else fetch_kosdaq_index
        self._last_index: IndexSnapshot | None = None
        self._last_sectors: IndexSnapshot | None = None
        self._last_kosdaq: IndexSnapshot | None = None

    @staticmethod
    def _with_last_good(fresh: IndexSnapshot, last: IndexSnapshot | None) -> IndexSnapshot:
        """성공이면 그대로, 실패면 마지막 성공값(시각 보존). 둘 다 없으면 실패 사유 유지."""
        if fresh.quotes:
            return fresh
        if last is not None and last.quotes:
            return last
        return fresh

    def get_index(self) -> IndexSnapshot:
        """코스피 종합 + KOSPI200 실시간 지수(값 + 관측시각)."""
        fresh = self._fetch_index(self._client)
        if fresh.quotes:
            self._last_index = fresh
        return self._with_last_good(fresh, self._last_index)

    def get_sectors(self) -> IndexSnapshot:
        """코스피 업종별 실시간 시세(값 + 관측시각). ⚠️ 종목→업종 분류는 주지 않는다 — 그 매핑은
        `kis_sector_master`(KIS 마스터 파일·SH-8.15)가 낸다. 업종코드 체계는 서로 같다."""
        fresh = self._fetch_sectors(self._client)
        if fresh.quotes:
            self._last_sectors = fresh
        return self._with_last_good(fresh, self._last_sectors)

    def get_kosdaq_index(self) -> IndexSnapshot:
        """코스닥 종합지수 실시간(값 + 관측시각). 마감 후엔 마지막 포착값 + 그때의 시각.

        코스피(``get_index``)와 **분리된 1콜**이다 — ``FHMIF10000000`` 은 코스피/KOSPI200 만 주고
        코스닥이 없어서(모듈 docstring) 코스닥만 업종 TR 로 따로 받는다.
        """
        fresh = self._fetch_kosdaq(self._client)
        if fresh.quotes:
            self._last_kosdaq = fresh
        return self._with_last_good(fresh, self._last_kosdaq)


__all__ = [
    "REALTIME_INDEX_PARAMS",
    "REALTIME_INDEX_PATH",
    "REALTIME_INDEX_TR",
    "SECTOR_KOSDAQ_PARAMS",
    "SECTOR_KOSPI_PARAMS",
    "SECTOR_PATH",
    "SECTOR_TR",
    "IndexQuote",
    "IndexSnapshot",
    "KisIndexRealtimeProvider",
    "fetch_category_composite",
    "fetch_kosdaq_index",
    "fetch_realtime_index",
    "fetch_sector_quotes",
    "parse_category_composite",
    "parse_index_quote",
    "parse_realtime_index",
    "parse_sector_quotes",
]
