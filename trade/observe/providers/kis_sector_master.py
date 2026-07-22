"""종목→업종 분류의 KIS 소스(SH-8.15) — 마스터 파일 + 업종명 스윕. KRX 스크래핑 교체.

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
"""
from __future__ import annotations

import io
import zipfile
from collections.abc import Callable, Iterable
from dataclasses import dataclass
from pathlib import Path

from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.logging import get_logger
from trade.shared.utils.time_utils import market_trading_date, utc_now_iso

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
    """마스터 파일 한 줄에서 뽑은 종목 사실(업종명 해석 전)."""

    code: str
    name: str
    group_code: str
    sector_large: str
    sector_mid: str
    sector_small: str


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
    """
    tail = _MASTER_TAIL_BYTES.get(market)
    if tail is None:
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
        )
    return out


def _ascii(buf: bytes, span: tuple[int, int]) -> str:
    return buf[span[0]:span[1]].decode("ascii", errors="replace").strip()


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
    """캐시 → ({market: {code: MasterRow}}, fetched_at_utc, asof). 손상 행은 omit(재다운로드 유도)."""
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
) -> KisSectorTaxonomy | None:
    """일 캐시 우선 종목→업종 분류 로드. 신선하면 네트워크 0콜. 실패 → 마지막 성공본.

    ``today`` (기본 = KR 거래일) 과 캐시 ``asof`` 가 같으면 그대로 쓴다. 다르면 ①마스터 zip 을
    다시 받고(로그인·API 콜 0) ②``client`` 가 있으면 업종명 스윕(:data:`SECTOR_NAME_SWEEP`,
    10콜)을 돌린다. 어느 쪽이든 실패하면 **마지막 성공본을 그 취득 시각 그대로** 쓴다 —
    신선도를 오늘 날짜로 갈아끼우지 않는다. 마스터가 캐시에도 없고 다운로드도 실패하면 None
    (호출자는 KRX 폴백으로 강등).

    ``client`` 가 None 이면 이름 스윕만 건너뛴다 — 마스터는 무인증이라 분류 자체는 얻어지고,
    이름은 마지막 성공 캐시로 채워진다(둘 다 없으면 코드값 노출 + '이름 미확인').
    """
    wanted = tuple(markets)  # Iterable 소진 방지(아래서 두 번 센다)
    today = today or market_trading_date("KR").replace("-", "")
    cached_markets, master_fetched_at, master_asof = load_master_cache(master_cache_path)
    cached_names, names_fetched_at, names_asof = load_sector_names_cache(names_cache_path)

    if master_asof != today or not cached_markets:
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
        # 성공 필수 계약과 동형).
        if len(fresh) == len(wanted):
            cached_markets = fresh
            master_fetched_at, master_asof = utc_now_iso(), today
            save_master_cache(
                master_cache_path, cached_markets,
                fetched_at_utc=master_fetched_at, asof=master_asof,
            )
        elif cached_markets:
            log.warning(
                "kis sector master refresh incomplete (%d/%d markets) — keeping last-good "
                "snapshot (asof=%s)", len(fresh), len(wanted), master_asof,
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


__all__ = [
    "MASTER_URLS",
    "SECTOR_NAME_PATH",
    "SECTOR_NAME_SWEEP",
    "SECTOR_NAME_TR_ID",
    "KisMasterParseError",
    "KisSectorRow",
    "KisSectorTaxonomy",
    "MasterRow",
    "build_taxonomy",
    "fetch_sector_names",
    "load_master_cache",
    "load_or_build_taxonomy",
    "load_sector_names_cache",
    "parse_master_mst",
    "parse_sector_names",
    "save_master_cache",
    "save_sector_names_cache",
    "unzip_master",
]
