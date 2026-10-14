"""KIS 마스터 파일 provider — 종목→업종 분류(SH-8.15) + 전 유니버스 밸류 벌크(SC-1②).

같은 zip 을 두 번 받지 않는다: 한 번의 다운로드·한 번의 파싱 루프가 업종코드와 재무·시총
필드를 **동시에** 뽑는다(:func:`parse_master_mst`). 업종 스냅샷은 ``kis_sector_master.json``,
밸류 스냅샷은 ``kis_value_master.json`` 으로 갈라 쓰되 소스는 하나다.

--------------------------------------------------------------------------------
종목→업종 분류(SH-8.15)
--------------------------------------------------------------------------------

**왜(owner 2026-07-22)**: 업종 분류를 KRX MDC 스크래핑에서 받아 오던 경로가 로그인 실패
(``runner_krx_mdc_login_failed`` · ``JSONDecodeError``)로 통째로 죽었고, 소비자가 fail-soft 라
**섹터 축을 쓰는 전략이 눈이 먼 채 판정했다**. KRX 는 로그인+HTML 스크래핑 의존이라 이 실패가
반복된다. owner: *"etf 상품이나 그런거 조사해서 직접 종목들 섹터별로 구축하면 되는거 아니야?
kis로?"* → 조사 결과 ETF 를 볼 것도 없이 **KIS 가 마스터 파일로 직접 배포**하고 있었다.

두 소스를 합쳐 ``{종목코드: KisSectorRow}`` 를 만든다.

1. **마스터 파일**(로그인·API 콜 0 · rate-limit 무관 · 정적 zip 다운로드)::

       https://new.real.download.dws.co.kr/common/master/kospi_code.mst.zip
       https://new.real.download.dws.co.kr/common/master/kosdaq_code.mst.zip

   종목코드 · 종목명 · 그룹코드 · 지수업종 대/중/소분류 코드를 준다.

2. **업종명 스윕**(인증 콜 · TR ``FHPUP02140000``): 업종코드 → 한글 업종명.
   코드 체계가 마스터와 **일치**함을 실측 확인했다(2026-07-22): 삼성전자 대분류 ``0027`` →
   ``"제조"`` · 중분류 ``0013`` → ``"전기·전자"``.

   ⚠️ 이 TR 이 **모든** 업종코드의 이름을 주지는 않는다(실측: 파라미터 그리드 24조합에서 344개
   코드 수집, 그 안에 코스닥 대분류 ``1009``·``1010`` 부재). 그래서 RS 그룹핑 축은 이름이 전부
   발행되는 **중분류**를 우선한다 — 근거는 :func:`_sector_axis`.

⚠️ **파싱은 반드시 바이트 기준**(공식 파서를 그대로 베끼면 조용히 어긋난다). KIS 공식 파서
(``stocks_info/kis_kospi_code_mst.py``)는 **cp949 로 디코드한 문자열**에서 ``row[-228:]`` 을 자르는데,
한글은 cp949 에서 2바이트지만 디코드하면 1글자라 **줄 길이가 종목마다 변한다**(디코드 후 실측
281~284자). 이 모듈은 원시 bytes 에서 자른 뒤 종목명 부분만 cp949 로 디코드한다. 꼬리 길이도
시장마다 다르다(공식 파서의 -228/-222 가 아니다 — 실측값은 :data:`_MASTER_TAIL_BYTES`).

실측 커버리지(2026-07-22 · 원본 다운로드 + 라이브 스윕 1회)::

    KOSPI   그룹 ST 917종목  → 분류됨  915(업종 미부여   2) · 24 섹터 · 한글명 915/915 (100.0%)
    KOSDAQ  그룹 ST 1802종목 → 분류됨 1557(업종 미부여 245) · 19 섹터 · 한글명 1529/1557 (98.2%)
    합계 2472 종목 · 한글명 미해석 28종목(코스닥 ``1010`` 1종 — 코드값 그대로 노출)

**정직성**: 업종코드 ``0000`` = KIS 가 업종을 부여하지 않은 종목(대부분 스팩류)이다. 이를 조용히
"미분류" 섹터로 뭉치면 존재하지 않는 섹터 그룹이 생겨 RS 벤치마크를 오염시키므로, sector 를 ""
로 두고 :attr:`KisSectorRow.blank_reason` 에 사유를 남긴다(소비자가 drop). 업종코드는 있는데
한글명을 못 받은 경우는 **코드값을 그대로 sector 로 노출**하고 blank_reason 에 '이름 미확인'을
남긴다 — 그룹핑은 코드로 정확히 되고, 없는 이름을 지어내지 않는다.

--------------------------------------------------------------------------------
전 유니버스 밸류 벌크(SC-1② — 재무·시총 필드)
--------------------------------------------------------------------------------

같은 마스터 레코드 꼬리에 **기준가·상장주수·시가총액·매출액·영업이익·경상이익·당기순이익·ROE**
가 들어 있다. 인증 콜 0 으로 전 종목(2,700+) 밸류 축을 얻는 유일한 무료 경로다.

**오프셋 확정(2026-08-04 원본 다운로드 실측 — 추정 0)**. 꼬리는 시장마다 길이가 다르고
(KOSPI 227 / KOSDAQ 221), 그 6바이트 차이가 **앞뒤로 나뉘어** 들어간다::

    앞 블록(기준가~결산월)    KOSDAQ 이 KOSPI 보다 5바이트 앞선다 → _MASTER_VALUE_FRONT_SHIFT
    뒤 블록(매출액~시가총액)  두 시장이 **레코드 끝 기준으로 동일** → 음수 오프셋으로 잡는다
                              (남은 1바이트 = KOSPI 전용 'KOSPI여부' 필드가 매출액 직전에 있다)

실측 검증(2,718 ST 레코드 전수):

===================================  ==========================================
검증                                  결과
===================================  ==========================================
상장일자 8자리 날짜 유효               2,718 / 2,718
기준년월 8자리 날짜 유효 또는 공백       2,718 / 2,718 (공백 151)
결산월 01~12                          2,718 / 2,718
액면가 값 집합                         {100, 200, 500, 1000, 2500, 5000} 만 관측
**기준가 x 상장주수 / 1e5 = 시가총액**  2,712 / 2,716 (허용 = max(1억, 2%))
===================================  ==========================================

세 필드가 모두 있는 2,716 행 중 오차 1억 이내가 2,673 · 2% 이내가 2,712 이고, 남은 4건은 전부
거래정지 종목(083660·148780·066790·047920)의 기준가/시총 갱신 시차다.

마지막 항등식이 이 파서의 **자가 검증 장치**다(:func:`_verify_market_cap_identity`) — KIS 가
레이아웃을 바꾸면 오프셋이 밀리며 항등식이 즉시 붕괴하므로, 매 파싱마다 일치율을 재고 90%
미만이면 조용히 어긋난 밸류를 발행하는 대신 :class:`KisMasterParseError` 로 죽는다.

**단위**(전부 실측 교차검증):

* 기준가·액면가 = 원 · 상장주수 = **천주**(005930 = 5,846,278 → 58.5억주) · 시가총액 = **억원**
  (005930 = 14,001,837 → 1,400조). 셋의 항등식이 위 표대로 성립해 세 단위가 동시에 확정된다.
* 매출액·영업이익·경상이익·당기순이익 = **억원**. 실측 교차: 현대차 매출 459,389(=45.9조·분기),
  NAVER 32,411(=3.2조), LG화학 122,468(=12.2조) — 억원 외 단위로는 실제 규모와 맞지 않는다.
* 재무 수치는 **기준년월까지의 누적**이다(12월 결산사 기준년월 03 = 3개월). 그래서 같은
  cross-section 에 3개월·9개월·12개월 누적이 섞이므로 :func:`derive_value_metrics` 가
  ``12/누적개월`` 로 연환산한 뒤에만 비율을 만든다 — 연환산 없이 섞으면 3월 결산 종목이
  12월 결산 종목보다 4배 싸 보인다. 근거: 연환산 P/B 중앙값 0.73(원시 2.38)이고 현대차
  P/B 0.58·NAVER 1.82 로 실제 시장값과 정합.
* ROE = **연율 %**(KOSPI 는 소수 2자리, KOSDAQ 은 정수 반올림 — 실측 KOSPI 912/915 소수점 존재,
  KOSDAQ 0/1,803). 자기자본 = 연환산 순이익 / (ROE/100) 로 **역산**한 추정치이며 마스터에
  자기자본 필드는 없다 — B/P 는 그 역산 위에 선다(필드명·주석에 역산임을 명시).

**5바이트 당기순이익 필드의 조용한 절단(실측 확인 — 이 파일에서 가장 위험한 지점)**::

    005930  경상이익 588,284억 / 당기순이익 필드 "47225"  → 비율 0.080
    000660  경상이익 516,169억 / 당기순이익 필드 "40345"  → 비율 0.078
    (모집단 중앙값 비율 0.80 — 정확히 1/10)

당기순이익은 5바이트뿐이라 |값| >= 100,000억(10조) 을 표현할 수 없고, KIS 는 **왼쪽 5자리만
남긴 절단본**을 쓴다(삼성전자 실제 ~472,25X억 → "47225"). 절단 여부를 필드만 보고 확정할 수는
없으므로 이 파서는 **복원하지 않고 폐기**한다: ``경상이익 >= 10조 && |순이익| < 경상이익의 30%``
이면 :attr:`MasterRow.net_income_100m` 을 None + ``net_income_five_digit_overflow`` 로 남긴다
(관측 분리폭 0.08 vs 0.85 = 10배라 오탐·미탐 여유가 크다). 결과로 삼성전자·SK하이닉스의 E/P·B/P
는 이 소스에서 비고 그 사유가 남는다 — 10배 틀린 값을 발행하는 것보다 낫다. 복원 경로는 마스터가
아니라 KIS 재무비율 TR·DART 다 — 후자는 상위 N 에 한해 ``dart_deep_financials``(SC-3)가 정본을 만든다.

관측된 sentinel: ROE ``-36100000``(17건) — 자본잠식 종목에 KIS 가 넣는 값으로 보이며 |ROE| > 1000
은 밸류 축으로 쓸 수 없어 None + ``roe_out_of_range`` 로 폐기한다.
"""
from __future__ import annotations

import io
import zipfile
from collections.abc import Callable, Iterable
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path

from stockbot.shared.contracts import etp_universe
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date, utc_now_iso

log = get_logger(__name__)

_CACHE_VERSION = 1

MASTER_URLS: dict[str, str] = {
    "KOSPI": "https://new.real.download.dws.co.kr/common/master/kospi_code.mst.zip",
    "KOSDAQ": "https://new.real.download.dws.co.kr/common/master/kosdaq_code.mst.zip",
}

# 레코드 꼬리(고정폭 ascii 블록)의 **바이트** 길이. ⚠️ KIS 공식 파서의 228/222 가 아니다 —
# 2026-07-22 원본 실측: 이 값으로 잘라야 005930→(0027,0013) · 247540→(1009,1028) 가 맞는다.
_MASTER_TAIL_BYTES: dict[str, int] = {"KOSPI": 227, "KOSDAQ": 221}

# 꼬리 블록 내 오프셋(전부 ascii).
_OFF_GROUP = (0, 2)          # 그룹코드 — 'ST' 만 주식(ETF/ETN/펀드/리츠 등 제외)
_OFF_MCAP_SCALE = (2, 3)     # 시가총액 규모
_OFF_SECTOR_LARGE = (3, 7)   # 지수업종 대분류
_OFF_SECTOR_MID = (7, 11)    # 지수업종 중분류
_OFF_SECTOR_SMALL = (11, 15)  # 지수업종 소분류

# 밸류 앞 블록(SC-1②) — **KOSPI 절대 오프셋**. KOSDAQ 은 _MASTER_VALUE_FRONT_SHIFT 를 더해 읽는다.
_OFF_BASE_PRICE = (41, 50)          # 기준가(원)
_OFF_PAR_VALUE = (93, 105)          # 액면가(원)
_OFF_LIST_DATE = (105, 113)         # 상장일자(YYYYMMDD)
_OFF_LISTED_SHARES_K = (113, 128)   # 상장주수(**천주**)
_OFF_SETTLE_MONTH = (149, 151)      # 결산월(MM)

# 밸류 뒤 블록 — **레코드 끝 기준**(두 시장 동일. 모듈 docstring 의 앞/뒤 분할 표 참조).
_OFF_REVENUE = (-64, -55)           # 매출액(억원·기준년월까지 누적)
_OFF_OPERATING_PROFIT = (-55, -46)  # 영업이익(억원·누적)
_OFF_PRETAX_PROFIT = (-46, -37)     # 경상이익(억원·누적)
_OFF_NET_INCOME = (-37, -32)        # 당기순이익(억원·누적) — ⚠️ 5바이트 절단(docstring 참조)
_OFF_ROE = (-32, -23)               # ROE(연율 %)
_OFF_FISCAL_PERIOD_END = (-23, -15)  # 기준년월(YYYYMMDD — 위 재무 수치의 기준일)
_OFF_MARKET_CAP = (-15, -6)         # 시가총액(억원)

_MASTER_VALUE_FRONT_SHIFT: dict[str, int] = {"KOSPI": 0, "KOSDAQ": -5}

# 자가 검증(기준가 x 상장주수 / 1e5 = 시가총액) 임계. 실측 일치율 99.85% 라 90% 는 넉넉한 하한이고,
# 오프셋이 1바이트만 밀려도 일치율은 0 에 수렴한다. 표본이 작으면(테스트 픽스처) 판정하지 않는다.
_MCAP_IDENTITY_MIN_SAMPLE = 50
_MCAP_IDENTITY_MIN_AGREEMENT = 0.90
_MCAP_IDENTITY_REL_TOL = 0.02

# ROE sentinel 폐기 임계(관측: -36100000 이 17건). 밸류 축에 |ROE| > 1000% 는 존재하지 않는다.
_ROE_ABS_LIMIT = 1000.0

# 5바이트 당기순이익 필드가 표현 못 하는 경계(억원)와, 절단 판정에 쓰는 경상이익 대비 하한.
_NET_INCOME_FIELD_LIMIT = 100_000
_NET_INCOME_MIN_RATIO_TO_PRETAX = 0.30

# 머리 블록: [0:9]=단축코드(ascii·9자리 표준코드 슬롯) · [21:]=종목명(cp949)
_OFF_CODE = (0, 9)
_NAME_START = 21

_STOCK_GROUP_CODE = "ST"
_UNCLASSIFIED_SECTOR_CODE = "0000"

# 업종명 스윕 — TR/파라미터는 2026-07-22 실측 확정.
SECTOR_NAME_TR_ID = "FHPUP02140000"
SECTOR_NAME_PATH = "/uapi/domestic-stock/v1/quotations/inquire-index-category-price"
_SECTOR_NAME_BASE_PARAMS = {
    "FID_COND_MRKT_DIV_CODE": "U",
    "FID_COND_SCR_DIV_CODE": "20214",
}
_MARKET_INDEX_ISCD: dict[str, str] = {"K": "0001", "Q": "1001"}

# 스윕 조합 (FID_MRKT_CLS_CODE, FID_BLNG_CLS_CODE) — 10 콜. 2026-07-22 그리드 실측 기준.
# ⚠️ ``FID_MRKT_CLS_CODE=K`` 는 ISCD 와 무관하게 **코스피 업종만** 반환한다 — 코스닥 업종명은
# ``Q`` 조합이 반드시 있어야 얻어진다(K 만 돌리면 코스닥이 전부 '이름 미확인'이 된다).
# ⚠️ 이 TR 이 모든 코드의 이름을 갖고 있지는 **않다**: Q x BLNG 0~7 x ISCD{1001,2001,0001} =
# 24조합을 전수 조회해 344개 코드를 모아도 코스닥 **대분류** ``1009``·``1010`` 은 끝내 안 나온다
# (BLNG=2 는 항상 0건). 그래서 그룹핑 축을 중분류로 잡았고(:func:`_sector_axis`), 중분류
# 1019~1031 은 이 스윕으로 전부 이름이 채워진다.
SECTOR_NAME_SWEEP: tuple[tuple[str, str], ...] = (
    ("K", "0"), ("K", "1"), ("K", "2"), ("K", "3"),
    ("Q", "0"), ("Q", "1"), ("Q", "3"), ("Q", "4"), ("Q", "5"), ("Q", "7"),
)


class KisMasterParseError(RuntimeError):
    """마스터 레코드가 기대 레이아웃과 다르다(fail-loud — 조용한 오프셋 드리프트 금지)."""


@dataclass(frozen=True)
class MasterRow:
    """마스터 파일 한 줄에서 뽑은 종목 사실(업종명 해석 전) + 밸류 원시 필드(SC-1②).

    밸류 필드는 **공백·0·비숫자·sentinel 이면 전부 None** 이다 — KIS 는 '값 없음'을 0/공백으로
    쓰므로 0 으로 두면 "매출 0원인 회사"가 되어 랭킹을 오염시킨다. 왜 비었는지는
    :attr:`value_blank_reasons` 에 남는다(조용한 결측 금지).

    단위·절단 위험은 모듈 docstring 의 밸류 절을 따른다: 상장주수 = 천주 · 시가총액과 손익 =
    억원 · 손익은 :attr:`fiscal_period_end` 까지의 **누적**(연환산 전) · ROE = 연율 %.
    """

    code: str
    name: str
    group_code: str
    sector_large: str
    sector_mid: str
    sector_small: str
    base_price: int | None = None            # 기준가(원)
    listed_shares_k: int | None = None       # 상장주수(천주)
    market_cap_100m: int | None = None       # 시가총액(억원)
    revenue_100m: int | None = None          # 매출액(억원·누적)
    operating_profit_100m: int | None = None  # 영업이익(억원·누적)
    pretax_profit_100m: int | None = None    # 경상이익(억원·누적)
    net_income_100m: int | None = None       # 당기순이익(억원·누적) — 절단 의심 시 None
    roe_pct: float | None = None             # ROE(연율 %)
    fiscal_period_end: str = ""              # 기준년월(YYYYMMDD) — 위 손익의 기준일
    par_value: int | None = None             # 액면가(원)
    list_date: str = ""                      # 상장일자(YYYYMMDD)
    settle_month: int | None = None          # 결산월(1~12)
    value_blank_reasons: tuple[str, ...] = ()


@dataclass(frozen=True)
class KisSectorRow:
    """종목 1건의 업종 귀속. ``sector`` 가 ""이면 :attr:`blank_reason` 이 반드시 사유를 갖는다."""

    code: str
    name: str
    sector: str
    sector_code: str
    market: str
    blank_reason: str = ""


@dataclass(frozen=True)
class KisValueRow:
    """종목 1건의 밸류 사실(SC-1②) — 원시 시총 + 파생 비율 + 왜 비었는지."""

    code: str
    name: str
    market: str
    market_cap_100m: int | None
    fiscal_period_end: str
    metrics: ValueMetrics
    settle_month: int | None = None          # 결산월(1~12) — 1단 identity.fiscal_month 의 KR 원천


@dataclass(frozen=True)
class KisValueSnapshot:
    """전 유니버스 밸류 스냅샷 + 신선도(값과 as-of 는 항상 함께 — provenance envelope 관례)."""

    rows: dict[str, KisValueRow]
    fetched_at_utc: str
    asof: str

    def __len__(self) -> int:
        return len(self.rows)


# 밸류 스냅샷 행 직렬화 순서(위치 리스트 — 마스터 캐시와 같은 관례. 길이 불일치 행은 판독에서 omit).
_VALUE_ROW_FIELDS: tuple[str, ...] = (
    "name", "market", "market_cap_100m", "fiscal_period_end", "months_accumulated",
    "earnings_yield", "sales_yield", "operating_yield", "book_to_price", "roe_pct",
    "equity_100m", "blank_reasons", "settle_month",
)


@dataclass(frozen=True)
class KisSectorTaxonomy:
    """종목→업종 분류 스냅샷 + 신선도(값과 as-of 는 항상 함께 — provenance envelope 관례)."""

    rows: dict[str, KisSectorRow]
    fetched_at_utc: str
    asof: str
    sector_names_fetched_at_utc: str = ""
    unresolved_sector_codes: tuple[str, ...] = ()

    def __len__(self) -> int:
        return len(self.rows)


def unzip_master(zip_bytes: bytes) -> bytes:
    """마스터 zip → 내부 ``*.mst`` 원시 bytes(단일 엔트리). 비거나 손상 → KisMasterParseError."""
    try:
        archive = zipfile.ZipFile(io.BytesIO(zip_bytes))
        names = archive.namelist()
    except (zipfile.BadZipFile, OSError) as exc:
        raise KisMasterParseError(f"master zip unreadable: {type(exc).__name__}") from exc
    if not names:
        raise KisMasterParseError("master zip has no entries")
    return archive.read(names[0])


def parse_master_mst(raw: bytes, market: str) -> dict[str, MasterRow]:
    """마스터 ``*.mst`` 원시 bytes → ``{종목코드: MasterRow}`` (그룹코드 'ST' = 주식만).

    **바이트 기준 슬라이싱**(모듈 docstring ⚠️ 참조). 종목명만 cp949 로 디코드한다.
    꼬리보다 짧은 줄은 레이아웃 위반이므로 KisMasterParseError(조용한 오프셋 드리프트 금지).

    업종코드와 밸류 필드를 **한 루프에서 함께** 뽑는다(같은 zip 2회 파싱 금지). 밸류 오프셋은
    ①날짜 필드 형식 검사(레코드 단위) ②시가총액 항등식 일치율(파일 단위)로 자가 검증하며,
    어느 쪽이든 깨지면 조용히 어긋난 값을 발행하지 않고 KisMasterParseError 로 죽는다.
    """
    tail = _MASTER_TAIL_BYTES.get(market)
    shift = _MASTER_VALUE_FRONT_SHIFT.get(market)
    if tail is None or shift is None:
        raise KisMasterParseError(f"unknown master market {market!r} (expect KOSPI/KOSDAQ)")
    out: dict[str, MasterRow] = {}
    for line in raw.split(b"\n"):
        if not line.strip():
            continue
        if len(line) <= tail:
            raise KisMasterParseError(
                f"{market} master record shorter than the {tail}-byte tail (got {len(line)}) — "
                "layout drift; refusing to parse rather than emit silently misaligned sectors"
            )
        head, block = line[:-tail], line[-tail:]
        group_code = _ascii(block, _OFF_GROUP)
        if group_code != _STOCK_GROUP_CODE:
            continue  # ETF/ETN/펀드/리츠/신주인수권 등 — 주식 업종 분류 대상 아님
        code = _ascii(head, _OFF_CODE)
        if not code:
            continue
        out[code] = MasterRow(
            code=code,
            name=head[_NAME_START:].decode("cp949", errors="replace").strip(),
            group_code=group_code,
            sector_large=_ascii(block, _OFF_SECTOR_LARGE),
            sector_mid=_ascii(block, _OFF_SECTOR_MID),
            sector_small=_ascii(block, _OFF_SECTOR_SMALL),
            **_parse_value_fields(block, market=market, code=code, shift=shift),
        )
    if not out:
        # ST 행이 하나도 없다 = ①빈/오류 응답(HTML 에러 페이지 등) ②KIS 가 레코드 폭을 바꿔 꼬리
        # 창이 통째로 밀린 경우. 후자는 그룹코드 자리부터 어긋나서 **모든 행이 '주식 아님'으로
        # 걸러지며 조용히 빈 결과가 된다** — 그대로 두면 빈 업종 분류·빈 밸류 스냅샷을 '오늘
        # 신선한 것'으로 저장한다. 빈 성공보다 시끄러운 실패가 옳다(호출자는 마지막 성공본 유지).
        raise KisMasterParseError(
            f"{market} master produced 0 stock rows — empty download or record-width drift; "
            "refusing to publish an empty snapshot as a fresh one"
        )
    _verify_market_cap_identity(out, market)
    return out


def parse_master_names(raw: bytes, market: str) -> dict[str, tuple[str, str]]:
    """마스터 ``*.mst`` → ``{종목코드: (이름, 그룹코드)}`` — **모든 그룹**(주식 ``ST`` · ETF ``EF`` ·
    ETN ``EN`` · 리츠 등). 종목명 사전 전용이다(업종·밸류 축은 :func:`parse_master_mst` 가 주식만).

    같은 바이트 레이아웃·같은 실패 규칙: 꼬리보다 짧은 줄은 레이아웃 위반 → KisMasterParseError,
    주식 행이 하나도 없으면(빈 응답·레코드 폭 이동) 빈 사전을 신선한 것으로 내지 않고 실패한다.
    """
    tail = _MASTER_TAIL_BYTES.get(market)
    if tail is None:
        raise KisMasterParseError(f"unknown master market {market!r} (expect KOSPI/KOSDAQ)")
    out: dict[str, tuple[str, str]] = {}
    for line in raw.split(b"\n"):
        if not line.strip():
            continue
        if len(line) <= tail:
            raise KisMasterParseError(
                f"{market} master record shorter than the {tail}-byte tail (got {len(line)})"
            )
        head, block = line[:-tail], line[-tail:]
        code = _ascii(head, _OFF_CODE)
        name = head[_NAME_START:].decode("cp949", errors="replace").strip()
        if code and name:
            out.setdefault(code, (name, _ascii(block, _OFF_GROUP)))
    if not any(group == _STOCK_GROUP_CODE for _name, group in out.values()):
        raise KisMasterParseError(
            f"{market} master produced 0 stock rows — empty download or record-width drift"
        )
    return out


def _ascii(buf: bytes, span: tuple[int, int]) -> str:
    return buf[span[0]:span[1]].decode("ascii", errors="replace").strip()


def _shifted(span: tuple[int, int], delta: int) -> tuple[int, int]:
    return (span[0] + delta, span[1] + delta)


def _int_field(buf: bytes, span: tuple[int, int]) -> int | None:
    """고정폭 정수 필드 → int. 공백·0·비숫자는 None (KIS 의 '값 없음' 표기를 0 으로 강등 금지)."""
    raw = _ascii(buf, span)
    if not raw:
        return None
    try:
        value = int(raw)
    except ValueError:
        return None
    return value or None


def _float_field(buf: bytes, span: tuple[int, int]) -> float | None:
    raw = _ascii(buf, span)
    if not raw:
        return None
    try:
        value = float(raw)
    except ValueError:
        return None
    return value or None


def _date_field(buf: bytes, span: tuple[int, int], *, market: str, code: str, field: str) -> str:
    """YYYYMMDD 고정폭 필드 → 8자리 문자열. 공백·전부 0 = KIS 미발행 → "".

    형식이 깨지면 그 레코드만 조용히 비우지 않고 **파일 전체를 실패**시킨다 — 여기가 깨졌다는 건
    값 하나가 없다는 뜻이 아니라 오프셋이 밀렸다는 뜻이고(1바이트만 밀려도 연도가 9750 이 된다),
    그 상태로 통과시키면 엉뚱한 자리의 숫자가 밸류로 발행된다.
    """
    raw = _ascii(buf, span)
    if not raw or set(raw) == {"0"}:
        return ""
    valid = (
        len(raw) == 8 and raw.isdigit()
        and "1900" <= raw[:4] <= "2100"
        and "01" <= raw[4:6] <= "12"
        and "01" <= raw[6:8] <= "31"
    )
    if not valid:
        raise KisMasterParseError(
            f"{market} master {code}: {field}={raw!r} is not a YYYYMMDD date — value-block offset "
            "drift; refusing to parse rather than emit silently misaligned fundamentals"
        )
    return raw


def _parse_value_fields(block: bytes, *, market: str, code: str, shift: int) -> dict[str, object]:
    """꼬리 블록 → 밸류 원시 필드 dict(:class:`MasterRow` 생성자 kwargs). 사유 없는 결측 금지."""
    reasons: list[str] = []

    roe = _float_field(block, _OFF_ROE)
    if roe is not None and abs(roe) > _ROE_ABS_LIMIT:
        reasons.append("roe_out_of_range")   # 관측 sentinel -36100000(자본잠식 종목)
        roe = None

    pretax = _int_field(block, _OFF_PRETAX_PROFIT)
    net_income = _int_field(block, _OFF_NET_INCOME)
    if (
        net_income is not None
        and pretax is not None
        and abs(pretax) >= _NET_INCOME_FIELD_LIMIT
        and abs(net_income) < _NET_INCOME_MIN_RATIO_TO_PRETAX * abs(pretax)
    ):
        # 5바이트 필드가 표현 못 하는 규모 → KIS 가 왼쪽 5자리만 남긴 절단본이다(모듈 docstring).
        # 복원하지 않는다: 10배 틀린 순이익 하나가 랭킹 상단을 통째로 뒤집는다.
        reasons.append("net_income_five_digit_overflow")
        net_income = None

    settle_month = _int_field(block, _shifted(_OFF_SETTLE_MONTH, shift))
    if settle_month is not None and not 1 <= settle_month <= 12:
        reasons.append("settle_month_invalid")
        settle_month = None

    return {
        "base_price": _int_field(block, _shifted(_OFF_BASE_PRICE, shift)),
        "listed_shares_k": _int_field(block, _shifted(_OFF_LISTED_SHARES_K, shift)),
        "market_cap_100m": _int_field(block, _OFF_MARKET_CAP),
        "revenue_100m": _int_field(block, _OFF_REVENUE),
        "operating_profit_100m": _int_field(block, _OFF_OPERATING_PROFIT),
        "pretax_profit_100m": pretax,
        "net_income_100m": net_income,
        "roe_pct": roe,
        "fiscal_period_end": _date_field(
            block, _OFF_FISCAL_PERIOD_END, market=market, code=code, field="기준년월"
        ),
        "par_value": _int_field(block, _shifted(_OFF_PAR_VALUE, shift)),
        "list_date": _date_field(
            block, _shifted(_OFF_LIST_DATE, shift), market=market, code=code, field="상장일자"
        ),
        "settle_month": settle_month,
        "value_blank_reasons": tuple(reasons),
    }


def _verify_market_cap_identity(rows: dict[str, MasterRow], market: str) -> None:
    """``기준가 x 상장주수 / 1e5 == 시가총액`` 일치율로 밸류 오프셋을 **매 파싱마다** 자가 검증한다.

    세 필드는 서로 다른 위치(앞 블록 2개·뒤 블록 1개)에 있어서, 어느 한쪽 오프셋만 밀려도 이
    항등식이 무너진다. 하드코딩한 오프셋을 영원히 믿는 대신 실데이터로 확인하는 지점이다
    (실측 일치율 99.85% — 불일치 4건은 거래정지 종목의 기준가/시총 갱신 시차).
    """
    agree = total = 0
    for row in rows.values():
        if row.base_price is None or row.listed_shares_k is None or row.market_cap_100m is None:
            continue
        total += 1
        calc = row.base_price * row.listed_shares_k / 100_000
        if abs(calc - row.market_cap_100m) <= max(1.0, row.market_cap_100m * _MCAP_IDENTITY_REL_TOL):
            agree += 1
    if total < _MCAP_IDENTITY_MIN_SAMPLE:
        return
    rate = agree / total
    if rate < _MCAP_IDENTITY_MIN_AGREEMENT:
        raise KisMasterParseError(
            f"{market} master value-block identity broken: 기준가 x 상장주수 / 1e5 == 시가총액 "
            f"holds for only {agree}/{total} ({rate:.1%}) rows — layout drift; refusing to emit "
            "silently misaligned fundamentals"
        )


# ── 밸류 파생(SC-1② · 순수 계산) ────────────────────────────────────────────── #


@dataclass(frozen=True)
class ValueMetrics:
    """시총 대비 밸류 비율(전부 **연환산 후** 계산). 못 만든 항목은 None + :attr:`blank_reasons`.

    분자 = 연환산 손익(억원) · 분모 = 시가총액(억원)이라 비율은 단위 없는 yield 다. 값이 클수록
    싸다(E/P 0.10 = PER 10배). 랭킹은 이 yield 를 그대로 percentile 화하면 되고, PER 처럼
    역수를 쓰면 적자 기업에서 부호가 뒤집히므로 yield 형태를 SSOT 로 둔다.
    """

    earnings_yield: float | None = None    # E/P  = 연환산 당기순이익 / 시총
    sales_yield: float | None = None       # S/P  = 연환산 매출액 / 시총
    operating_yield: float | None = None   # OP/P = 연환산 영업이익 / 시총
    book_to_price: float | None = None     # B/P  = 역산 자기자본 / 시총 (아래 주의)
    roe_pct: float | None = None           # ROE(연율 %) — 마스터 원값
    equity_100m: float | None = None       # 역산 자기자본(억원) = 연환산 순이익 / (ROE/100)
    months_accumulated: int | None = None  # 손익 누적 개월(연환산 계수 = 12/이 값)
    blank_reasons: tuple[str, ...] = ()

    @property
    def is_empty(self) -> bool:
        return all(
            v is None for v in
            (self.earnings_yield, self.sales_yield, self.operating_yield, self.book_to_price)
        )


def accumulated_months(fiscal_period_end: str, settle_month: int | None) -> int | None:
    """기준년월·결산월 → 손익 누적 개월(12월 결산 + 기준년월 03 = 3). 판정 불가면 None.

    한국 공시는 기말부터 **누적**이라 분기마다 개월수가 다르고, 결산월이 12월이 아닌 종목
    (실측 20종)은 같은 기준년월이라도 누적 개월이 다르다. 이 값 없이는 연환산이 불가능하고,
    연환산 없는 비율을 한 cross-section 에 섞으면 결산월만으로 밸류 순위가 뒤바뀐다.
    """
    if len(fiscal_period_end) != 8 or not fiscal_period_end.isdigit():
        return None
    if settle_month is None or not 1 <= settle_month <= 12:
        return None
    month = int(fiscal_period_end[4:6])
    if not 1 <= month <= 12:
        return None
    return ((month - settle_month) % 12) or 12


def derive_value_metrics(row: MasterRow) -> ValueMetrics:
    """:class:`MasterRow` → :class:`ValueMetrics` (순수 함수 · 네트워크·시각 의존 0).

    ``B/P`` 만 성격이 다르다 — 마스터에 **자기자본 필드가 없어서** ``연환산 순이익 / (ROE/100)``
    로 역산한 추정치다(:attr:`ValueMetrics.equity_100m`). 그래서 ①순이익이나 ROE 중 하나만
    비어도 B/P 는 만들지 않고 ②역산값이 0 이하면(순이익·ROE 부호 불일치) 폐기한다. 정확도 한계도
    분명하다: KOSDAQ 은 ROE 가 정수 반올림이라 ROE 3% 면 자기자본 오차가 ±17% 다. 정밀한 장부가는
    DART 재무제표(SC-3)에서 오고, 이 역산은 전 유니버스 1차 스크리닝용이다.
    """
    reasons: list[str] = list(row.value_blank_reasons)

    def note(reason: str) -> None:
        if reason not in reasons:
            reasons.append(reason)

    def note_missing(field: str) -> None:
        """``<field>_missing`` — 단, 그 필드에 더 구체적인 사유가 이미 있으면 덮어쓰지 않는다.

        ``net_income_five_digit_overflow`` 옆에 ``net_income_missing`` 을 또 붙이면 소비자가
        "값이 없다"와 "값이 있었는데 못 믿는다"를 구분하지 못한다(사유를 겹쳐 쌓지 않는다).
        """
        if not any(existing.startswith(field) for existing in reasons):
            reasons.append(f"{field}_missing")

    mcap = row.market_cap_100m
    if mcap is None:
        note("market_cap_missing")
    months = accumulated_months(row.fiscal_period_end, row.settle_month)
    if months is None:
        note("fiscal_period_unknown")
    factor = None if months is None else 12.0 / months

    def yield_of(value: int | None, field: str) -> float | None:
        if value is None:
            note_missing(field)
            return None
        if mcap is None or factor is None:
            return None
        return value * factor / mcap

    earnings = yield_of(row.net_income_100m, "net_income")
    sales = yield_of(row.revenue_100m, "revenue")
    operating = yield_of(row.operating_profit_100m, "operating_profit")

    equity: float | None = None
    book_to_price: float | None = None
    if row.roe_pct is None:
        note_missing("roe")
    elif row.net_income_100m is not None and factor is not None:
        equity = row.net_income_100m * factor / (row.roe_pct / 100.0)
        if equity <= 0:
            # 순이익과 ROE 의 부호가 어긋난 경우 — 역산 자기자본이 음수가 된다(장부가 아님).
            note("equity_inversion_nonpositive")
            equity = None
        elif mcap is not None:
            book_to_price = equity / mcap

    return ValueMetrics(
        earnings_yield=earnings,
        sales_yield=sales,
        operating_yield=operating,
        book_to_price=book_to_price,
        roe_pct=row.roe_pct,
        equity_100m=equity,
        months_accumulated=months,
        blank_reasons=tuple(reasons),
    )


def parse_sector_names(payload: dict) -> dict[str, str]:
    """``FHPUP02140000`` 응답 → ``{업종코드: 한글 업종명}``. 결손 행은 조용히 건너뛴다(부분 수집)."""
    output2 = payload.get("output2") if isinstance(payload, dict) else None
    if not isinstance(output2, list):
        return {}
    names: dict[str, str] = {}
    for row in output2:
        if not isinstance(row, dict):
            continue
        code = str(row.get("bstp_cls_code", "") or "").strip()
        name = str(row.get("hts_kor_isnm", "") or "").strip()
        if code and name:
            names[code] = name
    return names


def fetch_sector_names(client, *, sweep: Iterable[tuple[str, str]] = SECTOR_NAME_SWEEP) -> dict[str, str]:
    """업종코드→한글명 스윕(``client`` = 계좌없는 quote-only read-only). 콜당 실패는 fail-soft.

    한 조합이 실패해도 나머지 조합의 수집분은 살린다 — 이름 맵은 **부분적이어도 유용**하고
    (없는 코드만 '이름 미확인'), 전부 실패하면 호출자가 마지막 성공 캐시로 강등한다.
    """
    names: dict[str, str] = {}
    for mrkt_cls, blng_cls in sweep:
        iscd = _MARKET_INDEX_ISCD.get(mrkt_cls)
        if iscd is None:
            continue
        params = dict(_SECTOR_NAME_BASE_PARAMS)
        params.update({
            "FID_INPUT_ISCD": iscd,
            "FID_MRKT_CLS_CODE": mrkt_cls,
            "FID_BLNG_CLS_CODE": blng_cls,
        })
        try:
            payload = client.query(tr_id=SECTOR_NAME_TR_ID, path=SECTOR_NAME_PATH, params=params)
        except Exception as exc:
            log.warning(
                "kis sector-name sweep leg failed (mrkt=%s blng=%s): %s",
                mrkt_cls, blng_cls, type(exc).__name__,
            )
            continue
        for code, name in parse_sector_names(payload).items():
            names.setdefault(code, name)
    return names


# ── 디스크 캐시 ──────────────────────────────────────────────────────────────── #


def _load_envelope(path: str | Path, key: str) -> tuple[dict, str, str]:
    """캐시 → (payload[key], fetched_at_utc, asof). 부재/구버전/손상 → ({}, "", "")."""
    data = read_json_or_none(path)
    if not isinstance(data, dict) or data.get("version") != _CACHE_VERSION:
        return {}, "", ""
    body = data.get(key)
    if not isinstance(body, dict):
        return {}, "", ""
    return body, str(data.get("fetched_at_utc", "")), str(data.get("asof", ""))


def _save_envelope(path: str | Path, key: str, body: dict, *, fetched_at_utc: str, asof: str) -> None:
    write_json(path, {
        "version": _CACHE_VERSION,
        "fetched_at_utc": fetched_at_utc,
        "asof": asof,
        key: body,
    })


def load_master_cache(path: str | Path) -> tuple[dict[str, dict[str, MasterRow]], str, str]:
    """캐시 → ({market: {code: MasterRow}}, fetched_at_utc, asof). 손상 행은 omit(재다운로드 유도).

    ⚠️ 이 캐시는 **업종 축만** 담는다(밸류 필드는 ``kis_value_master.json`` 이 SSOT). 그래서 여기서
    복원한 행의 밸류 필드는 전부 None 이고, 그 사유가 ``master_cache_value_fields_not_stored`` 로
    각인된다 — 조용히 빈 값이 랭킹에 흘러들지 않게 하기 위함이다. 밸류 스냅샷이 stale 이면
    :func:`load_or_build_taxonomy` 가 마스터 zip 을 다시 받아 원시 필드에서 재생성한다.
    """
    body, fetched_at, asof = _load_envelope(path, "markets")
    out: dict[str, dict[str, MasterRow]] = {}
    for market, rows in body.items():
        if not isinstance(rows, dict):
            continue
        parsed: dict[str, MasterRow] = {}
        for code, row in rows.items():
            if not isinstance(row, list) or len(row) != 5:
                continue
            name, group_code, large, mid, small = (str(x) for x in row)
            parsed[str(code)] = MasterRow(
                code=str(code), name=name, group_code=group_code,
                sector_large=large, sector_mid=mid, sector_small=small,
                value_blank_reasons=("master_cache_value_fields_not_stored",),
            )
        if parsed:
            out[str(market)] = parsed
    return out, fetched_at, asof


def save_master_cache(
    path: str | Path,
    markets: dict[str, dict[str, MasterRow]],
    *,
    fetched_at_utc: str,
    asof: str,
) -> None:
    body = {
        market: {
            r.code: [r.name, r.group_code, r.sector_large, r.sector_mid, r.sector_small]
            for r in rows.values()
        }
        for market, rows in markets.items()
    }
    _save_envelope(path, "markets", body, fetched_at_utc=fetched_at_utc, asof=asof)


def load_sector_names_cache(path: str | Path) -> tuple[dict[str, str], str, str]:
    body, fetched_at, asof = _load_envelope(path, "sector_names")
    return {str(k): str(v) for k, v in body.items() if str(v).strip()}, fetched_at, asof


def save_sector_names_cache(
    path: str | Path, names: dict[str, str], *, fetched_at_utc: str, asof: str
) -> None:
    _save_envelope(path, "sector_names", dict(names), fetched_at_utc=fetched_at_utc, asof=asof)


def build_value_snapshot(
    markets: dict[str, dict[str, MasterRow]], *, fetched_at_utc: str, asof: str
) -> KisValueSnapshot:
    """마스터 파싱 결과 → 전 유니버스 밸류 스냅샷(순수). 시총도 밸류도 없는 행은 담지 않는다."""
    rows: dict[str, KisValueRow] = {}
    for market, master_rows in markets.items():
        for code, row in master_rows.items():
            metrics = derive_value_metrics(row)
            if row.market_cap_100m is None and metrics.is_empty:
                continue  # 밸류 축이 하나도 없는 행(스팩·신규상장 등) — 빈 껍데기 저장 금지
            rows[code] = KisValueRow(
                code=code, name=row.name, market=market,
                market_cap_100m=row.market_cap_100m,
                fiscal_period_end=row.fiscal_period_end,
                metrics=metrics,
                settle_month=row.settle_month,
            )
    return KisValueSnapshot(rows=rows, fetched_at_utc=fetched_at_utc, asof=asof)


def _round_or_none(value: float | None, digits: int) -> float | None:
    return None if value is None else round(value, digits)


def save_value_master_cache(path: str | Path, snapshot: KisValueSnapshot) -> None:
    """밸류 스냅샷 영속(atomic). 행 = :data:`_VALUE_ROW_FIELDS` 순서의 위치 리스트(마스터 캐시 관례)."""
    body = {
        code: [
            row.name, row.market, row.market_cap_100m, row.fiscal_period_end,
            row.metrics.months_accumulated,
            _round_or_none(row.metrics.earnings_yield, 6),
            _round_or_none(row.metrics.sales_yield, 6),
            _round_or_none(row.metrics.operating_yield, 6),
            _round_or_none(row.metrics.book_to_price, 6),
            _round_or_none(row.metrics.roe_pct, 2),
            _round_or_none(row.metrics.equity_100m, 1),
            list(row.metrics.blank_reasons),
            row.settle_month,
        ]
        for code, row in snapshot.rows.items()
    }
    _save_envelope(
        path, "rows", body, fetched_at_utc=snapshot.fetched_at_utc, asof=snapshot.asof
    )


def load_value_master_cache(path: str | Path) -> KisValueSnapshot | None:
    """밸류 스냅샷 판독(소비자 진입점). 부재·구버전·손상 → None(빈 스냅샷으로 위장 금지).

    결산월(``settle_month``)을 싣기 전의 캐시 행(필드 하나 적음)도 읽는다 — 결산월만 None 이고, 다음
    마스터 갱신(하루 한 번)에 채워진다.
    """
    body, fetched_at, asof = _load_envelope(path, "rows")
    if not body:
        return None
    rows: dict[str, KisValueRow] = {}
    for code, raw in body.items():
        if not isinstance(raw, list) or len(raw) not in (len(_VALUE_ROW_FIELDS), len(_VALUE_ROW_FIELDS) - 1):
            continue
        name, market, mcap, fiscal, months, ep, sp, opp, bp, roe, equity, reasons, *rest = raw
        settle = rest[0] if rest else None
        rows[str(code)] = KisValueRow(
            code=str(code), name=str(name), market=str(market),
            market_cap_100m=mcap if isinstance(mcap, int) else None,
            fiscal_period_end=str(fiscal),
            metrics=ValueMetrics(
                earnings_yield=_as_float(ep), sales_yield=_as_float(sp),
                operating_yield=_as_float(opp), book_to_price=_as_float(bp),
                roe_pct=_as_float(roe), equity_100m=_as_float(equity),
                months_accumulated=months if isinstance(months, int) else None,
                blank_reasons=tuple(str(x) for x in reasons) if isinstance(reasons, list) else (),
            ),
            settle_month=(
                settle if isinstance(settle, int) and not isinstance(settle, bool) and 1 <= settle <= 12
                else None
            ),
        )
    if not rows:
        return None
    return KisValueSnapshot(rows=rows, fetched_at_utc=fetched_at, asof=asof)


def _as_float(value: object) -> float | None:
    return float(value) if isinstance(value, (int, float)) and not isinstance(value, bool) else None


# ── 조립 ────────────────────────────────────────────────────────────────────── #


def _sector_axis(row: MasterRow) -> str:
    """RS 그룹핑에 쓸 업종코드 = **중분류 우선 · 대분류 폴백**(2026-07-22 실측으로 확정).

    대분류만 쓰면 안 되는 이유(측정값):

    ================================  =========================  =========================
    축                                 대분류만                    중분류 우선·대분류 폴백
    ================================  =========================  =========================
    KOSPI  그룹 수 / 최대그룹 비중      11종 / '제조' 61%          24종 / '화학' 13%
    KOSDAQ 그룹 수 / 최대그룹 비중       7종 / '1009' 72%          19종 / '전기·전자' 20%
    KOSDAQ 한글명 해석률                26.5%                      98.2%
    ================================  =========================  =========================

    ①한 그룹이 시장의 61~72% 를 먹으면 그 그룹의 cap-weighted return 이 곧 시장 수익률이라
    RS(섹터-시장)가 0 으로 붕괴한다 — 섹터 RS 신호 자체가 무의미해진다. ②코스닥 대분류 ``1009``
    (1116종목)·``1010`` 은 업종지수 TR(``FHPUP02140000``)이 **이름을 발행하지 않는다**(실측 —
    수집된 344개 코드에 부재). 중분류는 그 1116종목을 화학·제약·기계·장비·전기·전자 등 실제
    산업군으로 쪼개고 이름도 전부 받는다. 커버리지(분류 종목 수)는 두 축이 동일하다.

    중분류 미부여(``0000``) 종목만 대분류로 떨어진다 — 대부분 지주·금융 등 대분류가 곧 산업인 건들.
    """
    mid = row.sector_mid
    if mid and mid != _UNCLASSIFIED_SECTOR_CODE:
        return mid
    return row.sector_large


def build_taxonomy(
    markets: dict[str, dict[str, MasterRow]],
    sector_names: dict[str, str],
    *,
    fetched_at_utc: str,
    asof: str,
    sector_names_fetched_at_utc: str = "",
) -> KisSectorTaxonomy:
    """마스터 + 이름맵 → :class:`KisSectorTaxonomy` (순수). 업종 축 = :func:`_sector_axis`."""
    rows: dict[str, KisSectorRow] = {}
    unresolved: set[str] = set()
    for market, master_rows in markets.items():
        for code, row in master_rows.items():
            sector_code = _sector_axis(row)
            if not sector_code or sector_code == _UNCLASSIFIED_SECTOR_CODE:
                rows[code] = KisSectorRow(
                    code=code, name=row.name, sector="", sector_code=sector_code,
                    market=market, blank_reason="kis_master_sector_unassigned",
                )
                continue
            name = sector_names.get(sector_code, "")
            if name:
                rows[code] = KisSectorRow(
                    code=code, name=row.name, sector=name,
                    sector_code=sector_code, market=market,
                )
                continue
            # 이름 미해석 = 코드값을 그대로 노출(그룹핑은 정확·이름은 날조 금지).
            unresolved.add(sector_code)
            rows[code] = KisSectorRow(
                code=code, name=row.name, sector=sector_code, sector_code=sector_code,
                market=market, blank_reason="sector_name_unresolved",
            )
    return KisSectorTaxonomy(
        rows=rows,
        fetched_at_utc=fetched_at_utc,
        asof=asof,
        sector_names_fetched_at_utc=sector_names_fetched_at_utc,
        unresolved_sector_codes=tuple(sorted(unresolved)),
    )


def load_cached_taxonomy(state_dir: str | Path | None = None) -> KisSectorTaxonomy | None:
    """마지막 성공 업종 분류를 **디스크 캐시에서만** 읽는다(다운로드·KIS 콜·캐시 쓰기 0).

    스캐너가 채워 둔 캐시를 읽기만 하는 소비자용 진입점이다(분석 워커·표면 export). 마스터
    캐시와 이름 캐시의 as-of 가 다를 수 있으므로 **둘 중 오래된 쪽**을 이 분류의 신선도로 쓴다 —
    한쪽이 최신이라고 전체를 최신으로 표기하면 화면이 낡은 업종명을 오늘 것으로 읽는다.
    마스터 캐시가 없으면 None(빈 분류로 위장하지 않는다).
    """
    from stockbot.shared.paths import (
        kis_sector_master_cache_path,
        kis_sector_names_cache_path,
    )

    markets, master_fetched, master_asof = load_master_cache(
        kis_sector_master_cache_path(state_dir)
    )
    names, names_fetched, names_asof = load_sector_names_cache(
        kis_sector_names_cache_path(state_dir)
    )
    if not markets or not master_fetched or not master_asof:
        return None
    return build_taxonomy(
        markets,
        names,
        fetched_at_utc=min(v for v in (master_fetched, names_fetched) if v),
        asof=min(v for v in (master_asof, names_asof) if v),
        sector_names_fetched_at_utc=names_fetched,
    )


def _default_get_bytes(url: str) -> bytes:
    import httpx

    return httpx.get(url, timeout=60.0, follow_redirects=True).content


def load_or_build_taxonomy(
    *,
    master_cache_path: str | Path,
    names_cache_path: str | Path,
    client=None,
    markets: Iterable[str] = ("KOSPI", "KOSDAQ"),
    get_bytes: Callable[[str], bytes] = _default_get_bytes,
    today: str | None = None,
    value_cache_path: str | Path | None = None,
) -> KisSectorTaxonomy | None:
    """일 캐시 우선 종목→업종 분류 로드 + 밸류 스냅샷 동시 갱신. 신선하면 네트워크 0콜.

    ``today`` (기본 = KR 거래일) 과 캐시 ``asof`` 가 같으면 그대로 쓴다. 다르면 ①마스터 zip 을
    다시 받고(로그인·API 콜 0) ②``client`` 가 있으면 업종명 스윕(:data:`SECTOR_NAME_SWEEP`,
    10콜)을 돌린다. 어느 쪽이든 실패하면 **마지막 성공본을 그 취득 시각 그대로** 쓴다 —
    신선도를 오늘 날짜로 갈아끼우지 않는다. 마스터가 캐시에도 없고 다운로드도 실패하면 None
    (호출자는 KRX 폴백으로 강등).

    ``client`` 가 None 이면 이름 스윕만 건너뛴다 — 마스터는 무인증이라 분류 자체는 얻어지고,
    이름은 마지막 성공 캐시로 채워진다(둘 다 없으면 코드값 노출 + '이름 미확인').

    ``value_cache_path`` 를 주면 **같은 다운로드·같은 파싱**에서 밸류 스냅샷(SC-1②)도 함께 쓴다
    (zip 2회 다운로드 금지). 업종 캐시가 오늘 것이어도 밸류 스냅샷이 stale/부재면 재다운로드한다
    — 업종 캐시는 밸류 원시 필드를 담지 않으므로(:func:`load_master_cache`) 캐시만으로는 밸류를
    복원할 수 없기 때문이다. 마스터 zip 은 무인증 정적 파일이라 이 재다운로드에 rate-limit 비용이
    없다.
    """
    wanted = tuple(markets)  # Iterable 소진 방지(아래서 두 번 센다)
    today = today or market_trading_date("KR").replace("-", "")
    cached_markets, master_fetched_at, master_asof = load_master_cache(master_cache_path)
    cached_names, names_fetched_at, names_asof = load_sector_names_cache(names_cache_path)

    value_asof = ""
    if value_cache_path is not None:
        _body, _value_fetched_at, value_asof = _load_envelope(value_cache_path, "rows")
    value_stale = value_cache_path is not None and value_asof != today

    if master_asof != today or not cached_markets or value_stale:
        fresh: dict[str, dict[str, MasterRow]] = {}
        for market in wanted:
            url = MASTER_URLS.get(market)
            if url is None:
                continue
            try:
                fresh[market] = parse_master_mst(unzip_master(get_bytes(url)), market)
            except Exception as exc:
                log.warning(
                    "kis sector master download/parse failed for %s: %s",
                    market, type(exc).__name__,
                )
        # 부분 성공은 채택하지 않는다: 한 시장만 새 것이면 두 시장의 as-of 가 어긋난 채 한
        # cross-section 에 섞인다(RS 벤치마크 오염 — build_sector_rs_provider 의 전-market
        # 성공 필수 계약과 동형). 밸류도 같은 이유로 전-market 성공일 때만 쓴다.
        if len(fresh) == len(wanted):
            cached_markets = fresh
            master_fetched_at, master_asof = utc_now_iso(), today
            save_master_cache(
                master_cache_path, cached_markets,
                fetched_at_utc=master_fetched_at, asof=master_asof,
            )
            if value_cache_path is not None:
                save_value_master_cache(
                    value_cache_path,
                    build_value_snapshot(
                        fresh, fetched_at_utc=master_fetched_at, asof=master_asof
                    ),
                )
        elif cached_markets:
            log.warning(
                "kis sector master refresh incomplete (%d/%d markets) — keeping last-good "
                "snapshot (asof=%s, value asof=%s)",
                len(fresh), len(wanted), master_asof, value_asof or "none",
            )

    if not cached_markets:
        log.warning("kis sector master unavailable (no cache, download failed) — KRX fallback")
        return None

    if client is not None and names_asof != today:
        fetched = fetch_sector_names(client)
        if fetched:
            cached_names = {**cached_names, **fetched}
            names_fetched_at, names_asof = utc_now_iso(), today
            save_sector_names_cache(
                names_cache_path, cached_names,
                fetched_at_utc=names_fetched_at, asof=names_asof,
            )
        elif cached_names:
            log.warning(
                "kis sector-name sweep returned nothing — keeping last-good names (asof=%s)",
                names_asof,
            )

    taxonomy = build_taxonomy(
        cached_markets, cached_names,
        fetched_at_utc=master_fetched_at, asof=master_asof,
        sector_names_fetched_at_utc=names_fetched_at,
    )
    if taxonomy.unresolved_sector_codes:
        log.warning(
            "kis sector taxonomy: %d 업종코드 이름 미확인 %s — 코드값을 그대로 노출(날조 금지)",
            len(taxonomy.unresolved_sector_codes), list(taxonomy.unresolved_sector_codes),
        )
    return taxonomy


#: KIS 마스터 그룹코드 → ``etp_universe.v1`` 종류(Rust ``stock_symbol::InstrumentClass`` 코드).
#: ``EF``/``EN`` = 상장지수상품. ``RT``/``IF``/``DR``/``FS``/``MF`` = 보통주도 상품 래퍼도 아닌 상장 회사형 증권 —
#: 2026-10-13 원본 실측으로 KRX 증권그룹과 대조: RT 23 = 부동산투자회사 23 · IF 2 = 사회간접자본투융자회사 2 ·
#: DR 10 = 주식예탁증권 10 · MF 1 = 투자회사 1(맵스리얼티) · FS 12 = 외국주권(``900xxx``, KRX 종목기본정보 수집은
#: 비 KR ISIN 이라 건너뛴다). KR 유니버스는 이 다섯을 멤버로 두고 종류로 기록만 한다(리드 46 2026-10-13, 게이트
#: 없음 — ``deploy.rs`` ``MEMBER_CLASS``). 나머지 그룹(수익증권 BC·인수권 SR/SW·PF …)은 싣지 않고 센다.
KR_ETP_GROUP_CLASSES: dict[str, str] = {
    "EF": "ETF",
    "EN": "ETN",
    "RT": "REIT",
    "IF": "INFRA_FUND",
    "DR": "DR",
    "FS": "FOREIGN_SHARE",
    "MF": "INVESTMENT_COMPANY",
}
KR_ETP_FILTER_REVISION = "kis_group_ef_en_rt_if_dr_fs_mf.v1"
#: 이 중 상장지수상품 — 하나도 없으면 빈 다운로드·레이아웃 이동으로 보고 쓰지 않는다.
_KR_PRODUCT_CLASSES = frozenset({"ETF", "ETN"})


def refresh_kr_etp_master(
    master_path: str | Path,
    *,
    asof: str,
    now: datetime,
    get_bytes: Callable[[str], bytes] = _default_get_bytes,
    markets: Iterable[str] = ("KOSPI", "KOSDAQ"),
) -> dict:
    """KR 상장지수상품 마스터(``etp_universe.v1``) — KIS 마스터 그룹 ``EF``(ETF)·``EN``(ETN) 전부, 그리고
    리츠 ``RT``·인프라펀드 ``IF``·예탁증권 ``DR``·외국주 ``FS``·투자회사 ``MF``(:data:`KR_ETP_GROUP_CLASSES`).

    스캔 유니버스(``kis_sector_master.json``)는 주식(``ST``)만이 계약이라 그대로 두고, symbol master 가 ETF·ETN 에
    영구 id 를, 다섯 상장 회사형 증권에 종류를 주도록 별도 문서를 쓴다(``stock-migrate symbols bootstrap`` 만
    읽는다 — 이미 id 가 있는 종목은 ``CLASSIFIED`` 만 더해진다). 같은 무인증 zip·같은
    바이트 레이아웃(:func:`parse_master_names`)이고, 두 보드가 **모두** 성공해야 쓴다 — 한 보드만 새 것이면
    as-of 가 어긋난 목록을 오늘 것으로 내게 된다(실패는 예외, 호출자는 직전 파일 유지).
    코드는 마스터 표기 그대로(ETF ``069500``·``0000D0``, ETN ``Q500023``). 두 보드에 같은 코드면 첫 보드.
    """
    if now.tzinfo is None:
        raise ValueError("now 는 시간대가 있어야 한다")
    rows: dict[str, dict[str, str]] = {}
    groups: dict[str, int] = {}
    for board in markets:
        url = MASTER_URLS.get(board)
        if url is None:
            raise KisMasterParseError(f"unknown master market {board!r} (expect KOSPI/KOSDAQ)")
        for code, (name, group) in parse_master_names(unzip_master(get_bytes(url)), board).items():
            groups[group or "?"] = groups.get(group or "?", 0) + 1
            klass = KR_ETP_GROUP_CLASSES.get(group)
            if klass is None or code in rows:
                continue
            rows[code] = {"symbol": code, "name": name, "exchange": board, "instrument_class": klass}
    if not any(row["instrument_class"] in _KR_PRODUCT_CLASSES for row in rows.values()):
        raise KisMasterParseError("KIS 마스터에 EF/EN 행이 하나도 없다 — 빈 목록을 신선한 것으로 내지 않는다")
    kept: dict[str, int] = {}
    for row in rows.values():
        kept[row["instrument_class"]] = kept.get(row["instrument_class"], 0) + 1
    document = etp_universe.build_document(
        market="KR",
        source="kis_master_mst",
        source_date=asof,
        filter_revision=KR_ETP_FILTER_REVISION,
        fetched_at=now.astimezone(UTC),
        counts={
            "raw": sum(groups.values()),
            **{f"group_{group}": count for group, count in sorted(groups.items())},
            **{f"kept_{klass}": count for klass, count in sorted(kept.items())},
            "kept": len(rows),
        },
        rows=rows.values(),
    )
    write_json(master_path, document)
    return document


__all__ = [
    "MASTER_URLS",
    "SECTOR_NAME_PATH",
    "SECTOR_NAME_SWEEP",
    "SECTOR_NAME_TR_ID",
    "KisMasterParseError",
    "KisSectorRow",
    "KisSectorTaxonomy",
    "KisValueRow",
    "KisValueSnapshot",
    "MasterRow",
    "ValueMetrics",
    "accumulated_months",
    "build_taxonomy",
    "build_value_snapshot",
    "derive_value_metrics",
    "fetch_sector_names",
    "load_cached_taxonomy",
    "load_master_cache",
    "load_or_build_taxonomy",
    "load_sector_names_cache",
    "load_value_master_cache",
    "parse_master_mst",
    "parse_master_names",
    "parse_sector_names",
    "save_master_cache",
    "save_sector_names_cache",
    "save_value_master_cache",
    "unzip_master",
]
