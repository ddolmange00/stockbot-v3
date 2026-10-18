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
params ``{FID_COND_MRKT_DIV_CODE: F, FID_INPUT_ISCD: 101W09}`` → rt_cd=0 이나 ``output1``(선물 본체)
공백 — **원인은 코드 오염이었다(2026-08-02 실측 확정)**: 권위 코드는 마스터 6자리 ``A01``+연도끝자리+
결제월(예 ``A01609``)이며 그 형식이면 output1 31필드가 전부 온다(주간 ``F``·야간 ``CM`` 공용 —
`stockbot/markets/kr/sources/kr_night_futures.py`·`scripts/probe_kis_night_futures.py` 참조).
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
        → dashboard/templates/desk.html ``atlasIndexRow``(통합 지수 보드 — 구 KPI 스트립
          ``liveIdxCell`` 은 2026-08-23 삭제)·``krSectorIndexBlock``(업종 표)
          — 행의 ``suspect``/``suspect_reason``(§등락률 타당성 가드)을 읽어 **수치 대신 사유**를 낸다
        → trade/observe/market_context/interpretation_brief.py::_facts_from_snapshot
          의 ``실시간_국장지수`` = **봇 실소비**(표시 전용 아님. rows 를 그대로 싣기 때문에 판정
          필드도 함께 모델 입력으로 간다 — 의심 행이 사실처럼 들어가지 않는다)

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

## 등락률 타당성 가드 — 관측과 교차 실측 (KP-4.4c · 2026-08-03)

**관측**: 2026-08-02T20:16Z(주말) 에 fetch 된 표면 스냅샷의 국장 지수 행이 종합 ``+17.91%``
(대비 1001.89 · 지수 6595.45) · KOSPI200 ``+19.98%`` · 코스닥 ``+11.63%`` · 업종 전기·전자
``+26.53%`` 였고, 이 값이 데스크 KPI 스트립(랜딩 헤드라인)과 업종 표에 **일간 등락**으로 떴다.
일간 등락으로는 비현실적인 크기다(근거로 제시된 "역대 코스피 최대 일간 상승 ≈ +11.95%/2008-10-30"
은 **이 세션에서 1차 출처로 재확인하지 않았다** — 오프라인 작업. 그래서 가드는 값을 거짓으로
단정하지 않고 표시를 보류할 뿐이다).

**교차 실측(2026-08-03 · 로컬 파일 직독)**: 지수 일봉 캐시
(``data/state/kospi_index_history.json`` · ``provenance`` 전 구간 ``kis``)의 완료봉이 **같은 값을
재현한다** — 20260731 종가 6595.45 · 20260730 종가 5593.56 → 자가계산 ``+17.91%``(= TR 의
``bstp_nmix_prdy_ctrt``). 코스닥도 719.76/644.78 → ``+11.63%`` 일치. 즉 **실시간 파서가 값을
지어낸 것이 아니다.** 위 §실응답의 개발 probe 값(6747.95 · ``+3.56%``)도 모순이 아니라 **다른
거래일**이었다 — 캐시의 20260721 종가가 정확히 6747.95 이고 20260720 종가가 6516.27
(= 6747.95 - 231.68)이다. 두 관측은 각각 자기 거래일과 일치한다.

**그래서 남은 의심**: 이상은 실시간 축의 파싱이 아니라 **지수 데이터 자체**에 있다(같은 캐시가
20260728 -10.84% · 20260729 -5.98% · 20260731 +17.91% 를 담는다). 두 축이 같은 원천(KIS)이라
서로 일치한다는 사실이 진위를 증명하지는 못한다 — 값의 **의미 확정**(주말 기준가 오염 여부·필드
의미)은 장중 실측 probe 가 필요한 별도 트랙(KP-4.4c ②)이다.

**가드**: 이 모듈은 값을 고치거나 버리지 않고 **판정만 덧댄다** — 아래 §타당성 가드 블록.
``rt_cd=0`` 은 진위 증거가 아니라는 이 저장소의 확립된 결함 클래스
([[feedback-kis-response-truth-20260722]])의 값-검증 표준(기대범위 + 교차검증 2중) 적용이다.
**단 위 실측이 판정 우선순위를 정한다(lead 2026-08-03)**: 일봉 캐시가 값을 재현하면(교차검증
PASS) 역대 범위를 넘더라도 ``suspect`` 가 아니라 ``plausibility_note`` 만 붙는다 — 화면은 수치를
정상 표시한다. 이 데이터 계열에서 일간 ±5~11% 는 상시라(캐시 실측) 크기만 보고 "검증 실패"를
띄우면 **진짜 값을 가리는 과검출**이 되고, 그것은 이 프로젝트가 막으려는 정직성 결함의 역방향
버전이다. 보류(``suspect``)는 재현 실패(FAIL)이거나 기준 자체가 없을 때(UNKNOWN + 범위 초과)만이다.

## 미확인 (추측 등재 금지)

- ~~코스닥 응답의 컨테이너 배치~~ **해소(2026-07-22 실덤프)** — 여기 있던 "output1 인지 output2 인지
  확인하지 않았다 → 둘 다 본다" 는 서술은 **폐기**한다. 실덤프로 확정됐다: ISCD=1001 응답의
  ``output1`` 이 코스닥 정답(753.34 · 이름·코드 필드는 ``None``)이고 ``output2`` 는 ISCD 와 무관하게
  **코스피 업종 38행**이다. "둘 다 본다"는 그래서 안전장치가 아니라 사고의 원인이었다(코스피
  6747.95 를 코스닥이라 반환). 현재 규약 = 코스닥은 ``output1`` 전용
  (``allow_sector_fallback=False``), 코스피만 ``output2`` 폴백 허용 —
  근거·실덤프는 ``parse_category_composite`` 도크스트링에 있다.
- **종합 행의 코드값**: 시장마다 다르다(코스피 ``0001`` 실측). 코스닥 종합의 코드값은 여전히 미확인이며
  (실덤프의 ``output1`` 은 ``bstp_cls_code`` 가 ``None``) ``output2`` 안에서 종합 행을 고를 때는
  **코드가 아니라 이름(``종합``)으로** 찾는다 — 추측한 코드로 고르면 엉뚱한 업종을 종합이라 부르게 된다.
- **하락일의 부호**: 관측된 것은 상승일(``prdy_vrss_sign=2``)뿐이라 ``bstp_nmix_prdy_vrss`` 원본이
  음수를 담는지 절대값인지 미확인. → 부호는 원본 값에 의존하지 않고 ``prdy_vrss_sign`` 으로만
  판정한다(``_signed`` — 원본이 어느 쪽이든 결과가 같아지도록 abs 후 부호 적용).
- ``output2`` 38행 중 어디까지가 규모지수(0001 종합·0002 대형주·0003 중형주 실측)이고 어디부터가
  산업 업종인지의 코드 경계 — 전 행을 그대로 싣고 분류하지 않는다(호출자가 판단).
"""
from __future__ import annotations

import math
from collections.abc import Callable
from dataclasses import dataclass, replace
from datetime import date, datetime
from pathlib import Path

from stockbot.shared.kis.order_records import _to_float
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now, utc_now_iso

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
    # ── 등락률 타당성 판정(KP-4.4c · 아래 §타당성 가드) ──────────────────────────────
    # 값은 **그대로 두고** 신뢰 여부만 덧댄다 — 행을 지우거나 수치를 고치면 원값이 사라져
    # 디버깅 증거가 없어지고(원칙 D) 화면은 결손을 "원래 없는 데이터"로 보이게 한다.
    suspect: bool = False
    suspect_reason: str | None = None   # suspect 면 항상 사유(원값 포함) · 아니면 None
    # 값은 믿을 만한데 **맥락을 알려야 하는** 경우의 주석(예: 역대 범위를 넘지만 일봉 캐시가
    # 같은 값을 재현). suspect 와 배타적이다 — 화면은 수치를 정상 표시하고 이 문구만 덧붙인다.
    plausibility_note: str | None = None
    # 판정의 교차검증 결과(``CROSS_CHECK_PASS`` · ``_FAIL`` · ``_UNKNOWN``) — 화면이 사유 문장을 해석하지 않고
    # "기준 다름(일봉으로 재현 불가)"과 "범위 초과(확인 보류)"를 나눠 말하게 한다(2026-10-12 브리핑 개편).
    cross_check: str | None = None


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


# ══════════════════════════════════════════════════════════════════════════════════════
# 등락률 타당성 가드 (KP-4.4c · 2026-08-03) — 모듈 docstring §등락률 타당성 가드가 관측 근거다
# ══════════════════════════════════════════════════════════════════════════════════════
# ``rt_cd=0`` 은 진위 증거가 아니다([[feedback-kis-response-truth-20260722]]) — **값으로** 판정한다.
# 이 축의 값 판정은 두 겹이고, 어느 쪽도 값을 고치거나 버리지 않는다(원값 보존 + 사유).
#
#   ① 교차검증(1차) — 같은 지수의 **일봉 캐시**(``index_history_cache_path`` · KIS 일봉 warmup 이
#      채우는 완료봉)로 등락률을 자가계산해 TR 의 ``bstp_nmix_prdy_ctrt`` 와 대조한다. 실시간 응답은
#      **자기가 어느 거래일을 읽고 있는지 말하지 않으므로**(거래일 필드 없음) 최근 완료 종가
#      ``DAILY_CLOSE_BASE_CANDIDATES`` 개를 전부 기준으로 시도하고 하나라도 재현되면 PASS 다 —
#      장중이면 직전 거래일 종가가, 마감 후면 그날 종가가 캐시에 들어와 기준이 한 칸 밀리는데,
#      기준을 하나로 찍으면 그 밀림이 그대로 거짓 suspect 가 된다.
#      캐시 부재·손상·낡음은 **UNKNOWN(판정 보류)** 이지 PASS 가 아니다(거짓 통과 금지).
#   ② 기대범위(2차·**폴백**) — ``|등락률| > MAX_DAILY_MOVE_PCT`` 는 ①이 **판정을 내지 못했을 때만**
#      suspect 로 올린다. 우선순위가 이 가드의 핵심이다(lead 판정 2026-08-03):
#        · ① PASS(기준종가로 재현됨) → **suspect 아님**. 범위를 넘었어도 화면은 수치를 정상 표시하고
#          ``plausibility_note`` 로 주석만 단다 — 직접 증거(완료봉으로 재현)가 크기에 대한 prior 를
#          이긴다. 여기서 "검증 실패"를 띄우면 **진짜 값을 가리는 과검출**이고, 그것은 정직성
#          원칙의 역방향 위반이다(이 저장소의 지수 계열은 일간 ±5~11% 가 상시라 흔히 발생한다).
#          단, 두 축이 모두 KIS 라 **독립 소스가 아니다** — 그 한계를 주석 문자열에 같이 싣는다.
#        · ① FAIL(어느 최근 종가로도 재현 불가) → suspect. 기준이 다른 값이라는 직접 증거다.
#        · ① UNKNOWN(기준 없음·낡음·축 없음) → 범위 가드만 남으므로 초과면 suspect.
#      어느 경우든 값을 고치거나 버리지 않는다 — 사유·주석에 원값과 교차검증 결과를 함께 싣는다.

# 역대 최대 일간 변동 기반 상한(%). ⚠️ 출처 표기: "역대 코스피 최대 일간 상승 ≈ +11.95%(2008-10-30)"
# 는 **작업 지시(2026-08-03)가 제시한 근거**이고 이 세션에서 1차 출처로 재확인하지 않았다(오프라인·
# 외부 조회 0). 그래서 이 상수는 값을 거짓으로 판정하는 문턱이 아니라 **표시 보류**의 문턱이다.
# 저장소 안에서 검증 가능한 인접 규제 상수 = 개별종목 일일 가격제한 ±30%
# (``stockbot/markets/kr/signals/limit_up.py`` — 2015-06-15 1차출처 박제). 지수는 그 종목들의
# 시총가중 평균이라 구조적으로 그 안이지만 실제 분포는 훨씬 좁다. 업종(하위)지수는 종합보다 크게
# 움직일 수 있어 이 단일 상한이 다소 보수적이나, 초과의 결과가 "원값 보존 + 사유 표기"라 과검출의
# 대가가 작다(값을 잃지 않는다).
MAX_DAILY_MOVE_PCT = 12.0

# 교차검증 허용 오차(%p). KIS 는 등락률·종가를 소수 2자리로 주므로 반올림 오차는 0.01%p 수준이고,
# 0.5%p 는 그 위의 여유(종가 소급 정정 등)다. 잡으려는 결함 계열의 크기(기준 오적용 = 한 거래일
# 전체 변동폭 = 관측 데이터에서 3~18%p)보다 한참 작아 민감도를 해치지 않는다.
CHANGE_PCT_TOLERANCE_PCT_POINT = 0.5

# 기준 종가 후보 개수. 장중(직전 거래일 종가)·마감 후(그날 종가가 이미 캐시에 있음)·캐시가 하루
# 뒤처진 경우까지 3개면 덮인다. 더 늘리면 "아무 날 종가로든 재현되면 PASS" 가 돼 가드가 무뎌진다.
DAILY_CLOSE_BASE_CANDIDATES = 3

# 일봉 캐시 신선도 한계(달력일). 최신 완료봉이 이보다 오래됐으면 기준 종가가 실시간 행의 전일이
# 아닐 확률이 높아 **판정 보류**한다 — 낡은 기준으로 낸 FAIL 은 거짓 고발이다. 주말(3일)과 연휴
# (설·추석 + 주말 = 최대 5~6일)를 덮는 값.
DAILY_CACHE_MAX_AGE_DAYS = 7

CROSS_CHECK_PASS = "PASS"
CROSS_CHECK_FAIL = "FAIL"
CROSS_CHECK_UNKNOWN = "UNKNOWN"

# 일봉 캐시는 **코스피·코스닥 종합 2축만** 실재한다 — 경로는 market 별로 열려 있지만
# (``index_history_cache_path``) 실제로 채우는 producer 는 그 둘뿐이다
# (``live_providers.py:800·807`` 의 regime bar source · ``scripts/warmup_regime_index.py``).
# KOSPI200·업종 38행은 대조할 캐시가 없다 → 교차검증 UNKNOWN. 없는 캐시를 이름으로 추측해 만들지
# 않는다(추측 금지 — 틀린 기준으로 낸 판정은 조용한 거짓말이다).
_NO_REFERENCE_AXIS_REASON = "이 지수의 일봉 캐시 축 없음(캐시는 코스피·코스닥 종합만 보관)"
_KOSPI_COMPOSITE_CODE = "0001"   # 실측(모듈 docstring §업종) — 코스피 종합 행


@dataclass(frozen=True)
class DailyCloseRef:
    """교차검증 기준 = 최근 완료 거래일 종가(**최신순**) + 판정 보류 사유.

    불변식: ``bool(closes) == (unknown_reason is None)`` — 기준이 없으면 왜 없는지 항상 말한다.
    조용한 빈 튜플은 "기준이 없어서 통과"라는 거짓 PASS 의 통로가 된다.
    """

    closes: tuple[float, ...]
    latest_date: str | None       # 최신 완료봉 거래일(YYYYMMDD) — 사유 문자열의 증거
    unknown_reason: str | None


@dataclass(frozen=True)
class ChangeVerdict:
    """등락률 타당성 판정. ``suspect`` 면 ``reason`` 이 항상 있고 원값은 어디서도 지워지지 않는다.

    ``note`` = suspect 는 아니지만 화면이 알아야 할 맥락(교차검증으로 재현됐으나 역대 범위 초과).
    ``suspect`` 와 ``note`` 는 배타적이다 — 하나의 행은 "보류"이거나 "정상+주석"이지 둘 다일 수 없다.
    """

    suspect: bool
    reason: str | None
    cross_check: str              # CROSS_CHECK_PASS · _FAIL · _UNKNOWN
    note: str | None = None


_NO_REFERENCE_AXIS = DailyCloseRef(closes=(), latest_date=None,
                                   unknown_reason=_NO_REFERENCE_AXIS_REASON)


def _cache_age_days(trading_date: str, now: datetime | None) -> int | None:
    """완료봉 거래일(YYYYMMDD) → 오늘까지의 달력일. 해석 불가면 None.

    비교 기준은 UTC 날짜다. 캐시 날짜는 KST 거래일이라 UTC 가 최대 하루 뒤처지는데, 그 방향은
    나이를 **과소** 계산하므로 거짓 stale(=거짓 판정 보류)을 만들지 않는다. 반대 방향 오차는 없다.
    """
    if len(trading_date) != 8 or not trading_date.isdigit():
        return None
    try:
        parsed = date(int(trading_date[:4]), int(trading_date[4:6]), int(trading_date[6:]))
    except ValueError:
        return None
    today = (now or utc_now()).date()
    return (today - parsed).days


def daily_close_reference(
    market: str,
    state_dir: str | Path | None = None,
    *,
    now: datetime | None = None,
    limit: int = DAILY_CLOSE_BASE_CANDIDATES,
) -> DailyCloseRef:
    """지수 일봉 캐시 → 최근 완료 종가(최신순). 부재·손상·낡음 → 빈 기준 + 사유(판정 보류).

    캐시 로딩·봉 변환은 SSOT 재사용(``krx_index_history.load_cache``/``cache_to_bars`` —
    ``benchmark_race.kr_index_levels`` 와 같은 관례. 같은 파일을 두 벌 파싱하지 않는다).
    **새로 fetch 하지 않는다** — 이 캐시는 warmup/스캔 경로가 채우는 것이고, 가드가 KIS 를 추가로
    부르면 러너와 rate-limit 을 다툰다(가드 때문에 시세가 끊기면 본말전도).
    """
    from stockbot.markets.kr.market_context.krx_index_history import cache_to_bars, load_cache
    from stockbot.shared.paths import index_history_cache_path

    try:
        cache = load_cache(index_history_cache_path(market, state_dir))
    except (OSError, ValueError) as exc:
        log.debug("index_daily_cache_unreadable", extra={"market": market, "error": repr(exc)[:120]})
        return DailyCloseRef((), None, f"{market} 일봉 캐시 판독 실패({type(exc).__name__}) — 교차검증 보류")
    bars = [
        bar for bar in cache_to_bars(cache)
        if math.isfinite(bar.close) and bar.close > 0.0
    ]
    if not bars:
        return DailyCloseRef((), None, f"{market} 일봉 캐시에 유효 완료봉 없음(warmup 미실행) — 교차검증 보류")
    latest = str(bars[-1].date)
    age = _cache_age_days(latest, now)
    if age is None:
        return DailyCloseRef((), None, f"{market} 일봉 캐시 최신 거래일({latest}) 해석 불가 — 교차검증 보류")
    if age > DAILY_CACHE_MAX_AGE_DAYS:
        return DailyCloseRef(
            (), latest,
            f"{market} 일봉 캐시가 {age}일 낡음(최신 {latest}) — 기준 종가 신뢰 불가로 교차검증 보류",
        )
    return DailyCloseRef(tuple(bar.close for bar in reversed(bars[-max(1, limit):])), latest, None)


def _fmt_pct(value: float) -> str:
    return f"{value:+.2f}%"


def check_change_plausibility(quote: IndexQuote, ref: DailyCloseRef | None) -> ChangeVerdict:
    """지수 1행의 등락률 타당성 판정(순수 함수 · 파일·네트워크 접근 0).

    판정표(블록 머리말 ②의 우선순위 — 직접 증거 > 크기 prior):

    ======== ============ =========================================================
    교차검증 범위          결과
    ======== ============ =========================================================
    PASS     이내          정상(표식 없음)
    PASS     초과          **정상 + ``note``**(재현 확인 · 두 축 모두 KIS 라는 한계 명시)
    FAIL     무관          suspect(기준이 다른 값이라는 직접 증거)
    UNKNOWN  이내          정상(단 ``cross_check`` 는 UNKNOWN — PASS 로 위장하지 않는다)
    UNKNOWN  초과          suspect(남은 근거가 크기 prior 뿐)
    ======== ============ =========================================================
    """
    pct = quote.change_pct
    cross = CROSS_CHECK_UNKNOWN
    note = (ref.unknown_reason if ref is not None and ref.unknown_reason else "기준 일봉 없음")
    if ref is not None and ref.closes:
        tried: list[str] = []
        matched: float | None = None
        for base in ref.closes:
            if not math.isfinite(base) or base <= 0.0:
                continue
            self_pct = (quote.current - base) / base * 100.0
            tried.append(f"{base:.2f}→{_fmt_pct(self_pct)}")
            if abs(self_pct - pct) <= CHANGE_PCT_TOLERANCE_PCT_POINT:
                matched = base
                break
        if matched is not None:
            cross = CROSS_CHECK_PASS
            note = f"기준종가 {matched:.2f} · 캐시 최신 {ref.latest_date}"
        elif tried:
            cross = CROSS_CHECK_FAIL
            note = f"일봉 캐시 최근 종가 {'·'.join(tried)} 어느 것으로도 재현 불가"
        # tried 가 비면(전 후보가 비정상 값) 기준이 없는 것과 같다 → UNKNOWN 유지

    out_of_range = abs(pct) > MAX_DAILY_MOVE_PCT
    reasons: list[str] = []
    if cross == CROSS_CHECK_FAIL:
        reasons.append(f"일봉 캐시 교차검증 실패({note})")
        if out_of_range:
            reasons.append(f"역대 최대 일간 변동(±{MAX_DAILY_MOVE_PCT:.1f}%) 초과")
    elif out_of_range and cross == CROSS_CHECK_PASS:
        # 직접 증거(완료봉 재현)가 크기 prior 를 이긴다 → 보류가 아니라 주석. 다만 재현에 쓴
        # 일봉도 KIS 라 **독립 소스가 아니다**(같은 원천의 동반 오염을 배제하지 못한다).
        return ChangeVerdict(
            suspect=False, reason=None, cross_check=cross,
            note=(
                f"원값 {_fmt_pct(pct)} 는 역대 최대 일간 변동(±{MAX_DAILY_MOVE_PCT:.1f}%)을 넘지만 "
                f"KIS 일봉 캐시가 같은 값을 재현({note}) — 같은 KIS 원천이라 독립 검증은 아님"
            ),
        )
    elif out_of_range:
        reasons.append(
            f"역대 최대 일간 변동(±{MAX_DAILY_MOVE_PCT:.1f}%) 초과 · 교차검증 {cross}({note})"
        )
    if not reasons:
        return ChangeVerdict(suspect=False, reason=None, cross_check=cross)
    return ChangeVerdict(
        suspect=True,
        reason=(
            f"등락률 타당성 실패 — 원값 {_fmt_pct(pct)}(지수 {quote.current:.2f}): "
            + " · ".join(reasons)
            + ". 원값 보존"
        ),
        cross_check=cross,
    )


def apply_plausibility(
    snap: IndexSnapshot, ref_for: Callable[[IndexQuote], DailyCloseRef | None]
) -> IndexSnapshot:
    """스냅샷 각 행에 타당성 판정을 붙인다(값 그대로 · 행을 버리거나 rows 에서 빼지 않는다).

    행을 빼지 않는 이유: ①소비자(데스크 KPI 스트립·업종 표·해석 브리핑)가 행 자체를 잃으면 화면이
    "원래 없는 데이터"라고 말한다(§3-O⑤ 숨김 금지) ②스냅샷 불변식(값 ⇔ 관측시각 ⇔ blank_reason)이
    깨져 전 행이 suspect 인 날 "조회 실패"로 위장된다. 대신 표시 계층이 수치 대신 사유를 낸다.

    재적용해도 결과가 같다(판정을 매번 덮어쓴다) — 마지막 포착값을 다시 태워도 표식이 누적되지 않는다.
    """
    if not snap.quotes:
        return snap
    flagged: list[IndexQuote] = []
    for quote in snap.quotes:
        verdict = check_change_plausibility(quote, ref_for(quote))
        if verdict.suspect:
            log.warning(
                "kis index change implausible: %s %s (cross=%s)",
                quote.name, _fmt_pct(quote.change_pct), verdict.cross_check,
            )
        elif verdict.note:
            # 보류가 아니라 맥락 고지 — 값은 그대로 쓴다(과검출로 진짜 값을 가리지 않는다).
            log.info(
                "kis index change out of historical range but reproduced by daily cache: %s %s",
                quote.name, _fmt_pct(quote.change_pct),
            )
        flagged.append(replace(
            quote, suspect=verdict.suspect, suspect_reason=verdict.reason,
            plausibility_note=verdict.note, cross_check=verdict.cross_check,
        ))
    return replace(snap, quotes=tuple(flagged))


def _kospi_composite_market(quote: IndexQuote) -> str | None:
    """일봉 캐시로 대조 가능한 행만 시장명을 준다 — 코스피 종합(``0001`` 종합) 1행뿐이다.

    KOSPI200(``2001``)과 업종 38행은 캐시 축이 없어 ``None``(→ 교차검증 UNKNOWN · 기대범위만 적용).
    코드와 이름을 **둘 다** 본다: 코드만 보면 다른 시장 응답의 같은 코드에 걸리고(모듈 docstring 의
    코스닥 오배선 실사고 계열), 이름만 보면 두 시장의 ``종합`` 이 구분되지 않는다.
    """
    return "KOSPI" if quote.code == _KOSPI_COMPOSITE_CODE and quote.name == _COMPOSITE_NAME else None


def _kosdaq_market(_quote: IndexQuote) -> str:
    """코스닥 종합 전용 조회(``fetch_kosdaq_index``)는 1행만 내므로 그 행이 곧 KOSDAQ 축이다."""
    return "KOSDAQ"


class KisIndexRealtimeProvider:
    """실시간 지수·업종 시세 provider — **마지막 포착값 보존**(owner 요구의 본체).

    owner: *"장마감 이후면 그냥 마지막 포착된 지수값 보여주고 그걸 기록하면 되는거지."*
    → 이번 조회가 실패하면 마지막 성공 스냅샷을 **그때의 ``fetched_at_utc`` 그대로** 돌려준다
    (현재시각으로 갱신하면 옛 값이 방금 값으로 위장된다 — owner 가 지적한 바로 그 결함).
    한 번도 성공한 적 없으면 honest blank(``blank_reason``). 조용한 폴백 없음.

    ``surface_export._us_futures_live`` 의 last-good 관례와 같은 모양이다(이원화 0). 다만 TTL
    캐시는 두지 않는다 — 호출 주기는 호출자(export 데몬/스캔)가 정하고, 여기서 또 캐시하면
    "언제 값인지"가 두 겹으로 흐려진다.

    조회 직후 **등락률 타당성 가드**(§타당성 가드)를 걸어 행에 ``suspect``/``suspect_reason`` 을
    붙인다. 판정은 **관측 시점에** 고정된다(last-good 로 재사용되는 값은 그때의 판정을 그대로
    들고 다닌다 — 값·관측시각과 같은 취급이라 나이가 어긋나지 않는다).
    """

    def __init__(self, client, *, fetch_index: Callable[[object], IndexSnapshot] | None = None,
                 fetch_sectors: Callable[[object], IndexSnapshot] | None = None,
                 fetch_kosdaq: Callable[[object], IndexSnapshot] | None = None,
                 state_dir: str | Path | None = None,
                 close_reference: Callable[[str], DailyCloseRef] | None = None) -> None:
        """``fetch_*``·``close_reference`` 는 테스트 주입 seam(네트워크·디스크 0). 미주입 시 라이브.

        ``state_dir`` = 지수 일봉 캐시(교차검증 기준)의 계층 루트. 미지정이면 ``DATA_STATE_DIR``
        기본이 쓰이는데, 러너가 env 로 state 루트를 옮긴 구성에서는 **다른 파일을 읽게 되므로**
        호출자가 자기 settings 의 값을 넘긴다(``surface_export._kr_index_live``).
        """
        self._client = client
        self._fetch_index = fetch_index if fetch_index is not None else fetch_realtime_index
        self._fetch_sectors = fetch_sectors if fetch_sectors is not None else fetch_sector_quotes
        self._fetch_kosdaq = fetch_kosdaq if fetch_kosdaq is not None else fetch_kosdaq_index
        self._state_dir = state_dir
        self._close_reference = close_reference
        self._last_index: IndexSnapshot | None = None
        self._last_sectors: IndexSnapshot | None = None
        self._last_kosdaq: IndexSnapshot | None = None

    def _reference(self, market: str) -> DailyCloseRef:
        """시장 → 교차검증 기준 종가. 주입 seam 이 있으면 그쪽(테스트·대체 소스).

        가드는 값의 **부속**이다 — 기준 조회가 예기치 않게 터져도 시세 자체를 잃으면 안 된다.
        그래서 여기서만 넓게 잡고 **판정 보류(사유 포함)** 로 내린다(예외 삼키기가 아니라 사유가
        화면까지 간다. 이 catch 가 없으면 캐시 파일 하나가 지수 섹션 전체를 blank 로 만든다).
        """
        try:
            if self._close_reference is not None:
                return self._close_reference(market)
            return daily_close_reference(market, self._state_dir)
        except Exception as exc:  # 사유를 남기고 판정 보류(값 경로 보호) — 삼키지 않는다
            log.warning("index cross-check reference failed: %s %s", market, type(exc).__name__)
            return DailyCloseRef(
                (), None, f"{market} 교차검증 기준 조회 실패({type(exc).__name__}) — 판정 보류",
            )

    def _guarded(
        self, snap: IndexSnapshot, market_of: Callable[[IndexQuote], str | None]
    ) -> IndexSnapshot:
        """스냅샷에 타당성 가드 적용. 기준 조회는 시장당 1회만 한다(같은 응답의 38행이 같은 파일을
        38번 읽지 않도록 — 캐시 판독은 싸지만 반복 I/O 를 습관으로 남기지 않는다)."""
        memo: dict[str, DailyCloseRef] = {}

        def ref_for(quote: IndexQuote) -> DailyCloseRef:
            market = market_of(quote)
            if market is None:
                return _NO_REFERENCE_AXIS
            if market not in memo:
                memo[market] = self._reference(market)
            return memo[market]

        return apply_plausibility(snap, ref_for)

    @staticmethod
    def _with_last_good(fresh: IndexSnapshot, last: IndexSnapshot | None) -> IndexSnapshot:
        """성공이면 그대로, 실패면 마지막 성공값(시각 보존). 둘 다 없으면 실패 사유 유지."""
        if fresh.quotes:
            return fresh
        if last is not None and last.quotes:
            return last
        return fresh

    def get_index(self) -> IndexSnapshot:
        """코스피 종합 + KOSPI200 실시간 지수(값 + 관측시각 + 타당성 판정)."""
        fresh = self._guarded(self._fetch_index(self._client), _kospi_composite_market)
        if fresh.quotes:
            self._last_index = fresh
        return self._with_last_good(fresh, self._last_index)

    def get_sectors(self) -> IndexSnapshot:
        """코스피 업종별 실시간 시세(값 + 관측시각 + 타당성 판정). ⚠️ 종목→업종 분류는 주지 않는다 —
        그 매핑은 `kis_sector_master`(KIS 마스터 파일·SH-8.15)가 낸다. 업종코드 체계는 서로 같다."""
        fresh = self._guarded(self._fetch_sectors(self._client), _kospi_composite_market)
        if fresh.quotes:
            self._last_sectors = fresh
        return self._with_last_good(fresh, self._last_sectors)

    def get_kosdaq_index(self) -> IndexSnapshot:
        """코스닥 종합지수 실시간(값 + 관측시각 + 타당성 판정). 마감 후엔 마지막 포착값 + 그때의 시각.

        코스피(``get_index``)와 **분리된 1콜**이다 — ``FHMIF10000000`` 은 코스피/KOSPI200 만 주고
        코스닥이 없어서(모듈 docstring) 코스닥만 업종 TR 로 따로 받는다.
        """
        fresh = self._guarded(self._fetch_kosdaq(self._client), _kosdaq_market)
        if fresh.quotes:
            self._last_kosdaq = fresh
        return self._with_last_good(fresh, self._last_kosdaq)


__all__ = [
    "CHANGE_PCT_TOLERANCE_PCT_POINT",
    "CROSS_CHECK_FAIL",
    "CROSS_CHECK_PASS",
    "CROSS_CHECK_UNKNOWN",
    "DAILY_CACHE_MAX_AGE_DAYS",
    "DAILY_CLOSE_BASE_CANDIDATES",
    "MAX_DAILY_MOVE_PCT",
    "REALTIME_INDEX_PARAMS",
    "REALTIME_INDEX_PATH",
    "REALTIME_INDEX_TR",
    "SECTOR_KOSDAQ_PARAMS",
    "SECTOR_KOSPI_PARAMS",
    "SECTOR_PATH",
    "SECTOR_TR",
    "ChangeVerdict",
    "DailyCloseRef",
    "IndexQuote",
    "IndexSnapshot",
    "KisIndexRealtimeProvider",
    "apply_plausibility",
    "check_change_plausibility",
    "daily_close_reference",
    "fetch_category_composite",
    "fetch_kosdaq_index",
    "fetch_realtime_index",
    "fetch_sector_quotes",
    "parse_category_composite",
    "parse_index_quote",
    "parse_realtime_index",
    "parse_sector_quotes",
]
