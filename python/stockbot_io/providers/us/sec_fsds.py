"""SEC Financial Statement (and Notes) Data Sets → lake ``fundamentals.v1`` — as-filed 분기 재무(DAT-24 US ②, 관측 전용 · 가중 0).

원천(SEC DERA, 키 없음 · SEC 공정 이용 = 연락처 있는 User-Agent): 분기 zip
``https://www.sec.gov/files/dera/data/financial-statement-data-sets/<YYYY>q<N>.zip`` (``--dataset fsds``) 또는 월별 Notes
``…/financial-statement-notes-data-sets/<YYYY>_<MM>_notes.zip`` (``--dataset fsn`` — 2026-10-08 실측: 예전
``financial-statement-and-notes-data-sets`` 주소는 404). 안의 탭 구분 UTF-8 ``sub.txt``
(제출 한 건 = 한 행) · ``num.txt``(수치 사실). 칸 정의 = SEC readme(``aqfsn_1.pdf``, 2026-10-03 실독): ``sub.accepted`` =
"acceptance date and time … (yyyy-mm-dd hh:mm:ss)" — **EDGAR 접수 순간(미 동부)**, ``num`` 키 = adsh·tag·version·ddate·
qtrs·uom·(coreg | dimh·iprx), 값은 "as filed"(정정 전 원문, 소수 4자리 반올림).

* **가용 시각** = ``accepted`` 를 America/New_York 으로 읽은 정확한 순간(EXACT). 데이터셋 게시가 늦어도 그 값은 접수 순간에
  공개됐다(DART 의 접수일과 같은 축). 우리가 받은 순간은 ``ingested_at_ns`` — 둘을 섞지 않는다.
* **as-filed 보존**: 사실 하나 = 제출 하나의 값. 같은 논리 사실(종목·지표·기간·단위)의 같은 값이 뒤 제출에 다시 오면 재관측,
  다른 값이면 다음 revision(나중 제출 = 정정, ``supersedes``) — 커밋된 원래 값은 남는다(`jobs/_open_commit.merge_fundamental_rows`).
* 범위(기본): 그 제출의 **자기 기간** 사실만(``ddate`` = ``sub.period``) — 비교 기간(전년 같은 분기 등)은 그 기간의
  원 제출이 이미 원 값을 남긴다. ``--with-comparatives`` 면 비교 기간도(뒤 제출의 재표시가 revision 이 된다). 연결 실체만
  (``coreg`` 빈 칸 · 차원 없음), 표준 택소노미(``version`` ≠ adsh)만, 핵심 태그(:data:`CORE_TAGS`, ``--all-tags`` 면 전부).
* 기간: ``qtrs`` 0 = 시점(대차, ``fiscal_start`` 없음 · ``fiscal_kind`` = 제출 ``fp``: FY→FY · Q1~Q4→Q · H1/H2→H) ·
  1 = Q · 2 = H · 4 = FY · 3(9개월 누적)·그 밖 = ``fundamentals.v1`` 에 없는 기간이라 사유만. ``fiscal_start`` 는 원천이
  주지 않아(``ddate`` 는 월말 반올림) 없음.
* 단위: ``uom`` 그대로(``USD`` = 통화 → ``currency`` 같은 값 · ``shares`` · ``USD/shares`` · ``pure``). 값 없는 사실 = 사실이
  아니다(fundamentals 계약) → 사유만.
* 종목: SEC ``company_tickers.json`` 의 CIK → 그 CIK 의 **첫 티커**(파일 순서 = 대표 클래스) → symbol master(수집 시작 순간).
  기본 범위 = 유니버스(``--universe``, 기본 패키지 US) + ``--symbols``; ``--all-filers`` = 판정되는 모든 제출자(행 수가
  수백만이 될 수 있다 — 메모리 경고는 manifest).
"""

from __future__ import annotations

import csv
import io
import zipfile
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass
from datetime import date, datetime
from pathlib import Path
from typing import Any

from ...normalize.relations import exact_decimal
from ..base import ProviderError, as_text
from ..open_data import NY, Collected, Pending, day_of, ns_of
from ..public_http import PublicHttp

SOURCE_ID = "sec_fsds"
PROVIDER_VERSION = "1.0.0"
URLS = {
    "fsds": "https://www.sec.gov/files/dera/data/financial-statement-data-sets/{period}.zip",
    "fsn": "https://www.sec.gov/files/dera/data/financial-statement-notes-data-sets/{period}_notes.zip",
}
FORMS = frozenset(
    {
        "10-K",
        "10-K/A",
        "10-Q",
        "10-Q/A",
        "10-KT",
        "10-KT/A",
        "10-QT",
        "10-QT/A",
        "20-F",
        "20-F/A",
        "40-F",
        "40-F/A",
    }
)
QTRS_KIND = {"1": "Q", "2": "H", "4": "FY"}
FP_KIND = {"FY": "FY", "Q1": "Q", "Q2": "Q", "Q3": "Q", "Q4": "Q", "H1": "H", "H2": "H"}
CORE_TAGS = frozenset(
    {
        # 손익
        "Revenues",
        "RevenueFromContractWithCustomerExcludingAssessedTax",
        "RevenueFromContractWithCustomerIncludingAssessedTax",
        "SalesRevenueNet",
        "CostOfRevenue",
        "CostOfGoodsAndServicesSold",
        "GrossProfit",
        "OperatingExpenses",
        "ResearchAndDevelopmentExpense",
        "SellingGeneralAndAdministrativeExpense",
        "OperatingIncomeLoss",
        "InterestExpense",
        "IncomeTaxExpenseBenefit",
        "NetIncomeLoss",
        "NetIncomeLossAvailableToCommonStockholdersBasic",
        "EarningsPerShareBasic",
        "EarningsPerShareDiluted",
        "WeightedAverageNumberOfSharesOutstandingBasic",
        "WeightedAverageNumberOfDilutedSharesOutstanding",
        "DepreciationDepletionAndAmortization",
        "ShareBasedCompensation",
        # 대차
        "Assets",
        "AssetsCurrent",
        "Liabilities",
        "LiabilitiesCurrent",
        "StockholdersEquity",
        "StockholdersEquityIncludingPortionAttributableToNoncontrollingInterest",
        "CashAndCashEquivalentsAtCarryingValue",
        "CashCashEquivalentsRestrictedCashAndRestrictedCashEquivalents",
        "ShortTermInvestments",
        "MarketableSecuritiesCurrent",
        "AccountsReceivableNetCurrent",
        "InventoryNet",
        "PropertyPlantAndEquipmentNet",
        "Goodwill",
        "LongTermDebt",
        "LongTermDebtNoncurrent",
        "LongTermDebtCurrent",
        "ShortTermBorrowings",
        "CommercialPaper",
        "CommonStockSharesOutstanding",
        # 현금흐름
        "NetCashProvidedByUsedInOperatingActivities",
        "NetCashProvidedByUsedInInvestingActivities",
        "NetCashProvidedByUsedInFinancingActivities",
        "PaymentsToAcquirePropertyPlantAndEquipment",
        "PaymentsForRepurchaseOfCommonStock",
        "PaymentsOfDividends",
        # IFRS(20-F·40-F 제출자)
        "Revenue",
        "ProfitLoss",
        "Equity",
        "CashAndCashEquivalents",
        "BasicEarningsLossPerShare",
        "DilutedEarningsLossPerShare",
    }
)
#: 차원 없음 표기(FSN ``dimh``).
NO_DIMENSION = {"", "0", "0x00000000000000000000000000000000", "0x0"}


#: 부문 매출 사실을 읽는 태그(us-gaap · ifrs-full 매출).
SEGMENT_REVENUE_TAGS = frozenset(
    {
        "Revenues",
        "RevenueFromContractWithCustomerExcludingAssessedTax",
        "RevenueFromContractWithCustomerIncludingAssessedTax",
        "SalesRevenueNet",
        "Revenue",
    }
)
#: 부문 축(DIM ``segments`` 의 축 이름 = 태그에서 앞 "Statement" · 끝 "Axis" 를 뗀 것, SEC readme §5.3).
SEGMENT_AXES = frozenset({"BusinessSegments", "ProductOrService", "Geographical"})


@dataclass(frozen=True)
class SegmentFact:
    """한 제출의 한 부문 매출 사실(차원 하나) — 원문 그대로(축·멤버는 DIM 표기)."""

    cik: int
    adsh: str
    form: str
    fiscal_end: date
    fiscal_kind: str
    metric_id: str
    axis: str
    member: str
    value_raw: int
    value_scale: int
    unit: str
    currency: str | None
    accepted_ns: int
    #: 같은 제출·태그·기간의 차원 없는 값(연결 합계) — 원천에 없으면 None(지어내지 않는다).
    total: tuple[int, int] | None


def parse_segments(text: str) -> list[tuple[str, str]] | None:
    """DIM ``segments`` (``"{axis}={member};"`` 를 축 사전순으로 이은 것) → (축, 멤버) 목록. 형식 밖 = None."""
    out: list[tuple[str, str]] = []
    for part in (p for p in as_text(text).split(";") if p):
        axis, sep, member = part.partition("=")
        if not sep or not axis or not member:
            return None
        out.append((axis, member))
    return out


def dimensions(archive: zipfile.ZipFile) -> dict[str, tuple[str, bool]]:
    """FSN ``dim.txt`` → ``dimh`` → (``segments``, 잘림 여부 ``segt``). FSDS 에는 없다(행의 ``segments`` 칸)."""
    if not any(n.lower().rsplit("/", 1)[-1] == "dim.txt" for n in archive.namelist()):
        return {}
    out: dict[str, tuple[str, bool]] = {}
    for row in read_tsv(archive, "dim.txt"):
        dimh = as_text(row.get("dimh")).lower()
        if dimh:
            out[dimh] = (as_text(row.get("segments")), as_text(row.get("segt")) in ("1", "TRUE", "true"))
    return out


def segment_facts(
    archive: zipfile.ZipFile,
    subs: Mapping[str, Submission],
    *,
    axes: frozenset[str] = SEGMENT_AXES,
    out: Collected,
) -> dict[int, list[SegmentFact]]:
    """CIK → 그 제출의 **자기 기간** 부문 매출 사실(차원 하나 · 연결 실체 · 표준 태그 · 기간 Q/H/FY).

    ``fact_rows`` 가 버리는 차원 사실(``sec_fsds.py`` 의 ``dimension``)을 여기서 읽는다. 축이 둘 이상인 조합(부문 × 제품
    등) · 잘린 ``segments`` · 관심 축 밖은 사유만 세고 싣지 않는다. 같은 제출·태그·기간의 차원 없는 값을 ``total`` 로 붙인다.
    """
    dims = dimensions(archive)
    counts = {"multi_axis": 0, "axis": 0, "truncated": 0, "unknown_dim": 0, "malformed": 0, "coreg": 0}
    parts: dict[tuple[str, str, date, str, str], tuple[str, str, int, int, str]] = {}
    totals: dict[tuple[str, str, date, str, str], tuple[int, int]] = {}
    for row in read_tsv(archive, "num.txt"):
        sub = subs.get(row.get("adsh", ""))
        if sub is None:
            continue
        version, tag = row.get("version", ""), row.get("tag", "")
        if not version or version == sub.adsh or tag not in SEGMENT_REVENUE_TAGS:
            continue
        if as_text(row.get("iprx")) not in ("", "0", "1"):
            continue
        fiscal_end = day_of(row.get("ddate"))
        if fiscal_end is None or (sub.period is not None and fiscal_end != sub.period):
            continue
        kind = QTRS_KIND.get(as_text(row.get("qtrs")))
        if kind is None:
            continue
        exact = exact_decimal(row.get("value"))
        if exact is None:
            continue
        uom = as_text(row.get("uom"))
        metric = f"{version.split('/')[0]}:{tag}"
        key = (sub.adsh, metric, fiscal_end, kind, uom)
        if as_text(row.get("coreg")):
            counts["coreg"] += 1
            continue
        text = as_text(row.get("segments"))
        dimh = as_text(row.get("dimh")).lower()
        if not text and dimh not in NO_DIMENSION:
            found = dims.get(dimh)
            if found is None:
                counts["unknown_dim"] += 1
                continue
            text, truncated = found
            if truncated:
                counts["truncated"] += 1
                continue
        if not text:
            totals.setdefault(key, exact)
            continue
        pairs = parse_segments(text)
        if pairs is None:
            counts["malformed"] += 1
            continue
        if len(pairs) != 1:
            counts["multi_axis"] += 1
            continue
        axis, member = pairs[0]
        if axis not in axes:
            counts["axis"] += 1
            continue
        parts.setdefault((*key[:4], f"{axis}={member}|{uom}"), (axis, member, exact[0], exact[1], uom))
    by_cik: dict[int, list[SegmentFact]] = {}
    for (adsh, metric, fiscal_end, kind, _), (axis, member, raw, scale, uom) in sorted(parts.items(), key=lambda kv: kv[0][:2] + (kv[0][2].isoformat(),) + kv[0][3:]):
        sub = subs[adsh]
        by_cik.setdefault(sub.cik, []).append(
            SegmentFact(
                cik=sub.cik,
                adsh=adsh,
                form=sub.form,
                fiscal_end=fiscal_end,
                fiscal_kind=kind,
                metric_id=metric,
                axis=axis,
                member=member,
                value_raw=raw,
                value_scale=scale,
                unit=uom,
                currency=uom if len(uom) == 3 and uom.isalpha() and uom.isupper() else None,
                accepted_ns=sub.accepted_ns,
                total=totals.get((adsh, metric, fiscal_end, kind, uom)),
            )
        )
    labels = {
        "multi_axis": "축이 둘 이상인 부문 조합",
        "axis": "부문·제품·지역 밖 축",
        "truncated": "segments 가 잘린 차원(segt)",
        "unknown_dim": "dim.txt 에 없는 dimh",
        "malformed": "segments 형식 밖",
        "coreg": "공동 등록인 부문 사실",
    }
    for key, count in counts.items():
        if count:
            out.note(f"sec_fsds 부문: {labels[key]} {count}건 — 싣지 않음")
    return by_cik


@dataclass(frozen=True)
class Submission:
    adsh: str
    cik: int
    form: str
    period: date | None
    fy: int | None
    fp: str
    accepted_ns: int


def accepted_ns(text: str) -> int | None:
    """``2026-08-01 16:05:12`` (``.0`` 꼬리 허용) → 미 동부 벽시계의 UTC ns. 형식 밖 = None."""
    raw = as_text(text).split(".")[0]
    try:
        moment = datetime.strptime(raw, "%Y-%m-%d %H:%M:%S")
    except ValueError:
        return None
    return ns_of(moment.replace(tzinfo=NY))


def read_tsv(archive: zipfile.ZipFile, name: str) -> Iterable[dict[str, str]]:
    """zip 안 탭 구분 파일을 줄 단위로(메모리에 통째로 올리지 않는다). 첫 줄 = 소문자 칸 이름."""
    member = next((n for n in archive.namelist() if n.lower().rsplit("/", 1)[-1] == name), None)
    if member is None:
        raise ProviderError(f"zip 에 {name} 이 없다")
    with archive.open(member) as raw:
        text = io.TextIOWrapper(raw, encoding="utf-8", errors="replace", newline="")
        reader = csv.DictReader(text, delimiter="\t", quoting=csv.QUOTE_NONE)
        for row in reader:
            yield {(k or "").strip().lower(): (v or "") for k, v in row.items()}


def submissions(
    archive: zipfile.ZipFile, wanted_ciks: set[int] | None, out: Collected
) -> dict[str, Submission]:
    subs: dict[str, Submission] = {}
    bad_accept = other_form = 0
    for row in read_tsv(archive, "sub.txt"):
        try:
            cik = int(row.get("cik", ""))
        except ValueError:
            continue
        if wanted_ciks is not None and cik not in wanted_ciks:
            continue
        form = as_text(row.get("form")).upper()
        if form not in FORMS:
            other_form += 1
            continue
        stamp = accepted_ns(row.get("accepted", ""))
        if stamp is None:
            bad_accept += 1
            continue
        fy_text = as_text(row.get("fy"))
        subs[as_text(row["adsh"])] = Submission(
            adsh=as_text(row["adsh"]),
            cik=cik,
            form=form,
            period=day_of(row.get("period")),
            fy=int(fy_text) if fy_text.isdigit() else None,
            fp=as_text(row.get("fp")).upper(),
            accepted_ns=stamp,
        )
    if bad_accept:
        out.note(
            f"sec_fsds: accepted 시각을 읽지 못한 제출 {bad_accept}건 — 가용 시각을 지어내지 않고 버림"
        )
    if other_form:
        out.note(f"sec_fsds: 정기 보고서(10-K·10-Q·20-F·40-F) 밖 제출 {other_form}건 — 범위 밖")
    return subs


def fact_rows(
    archive: zipfile.ZipFile,
    subs: Mapping[str, Submission],
    *,
    source_revision: str,
    received: int,
    all_tags: bool,
    with_comparatives: bool,
    out: Collected,
) -> dict[int, list[dict[str, Any]]]:
    """CIK → (영구 id 를 기다리는) 사실 행. ``instrument_id`` 는 판정 뒤 채운다."""
    by_cik: dict[int, list[dict[str, Any]]] = {}
    counts = {
        "custom": 0,
        "dimension": 0,
        "coreg": 0,
        "tag": 0,
        "empty": 0,
        "qtrs": 0,
        "comparative": 0,
        "iprx": 0,
        "exact": 0,
        "fp": 0,
    }
    seen: set[tuple[Any, ...]] = set()
    for row in read_tsv(archive, "num.txt"):
        sub = subs.get(row.get("adsh", ""))
        if sub is None:
            continue
        version, tag = row.get("version", ""), row.get("tag", "")
        if not version or version == sub.adsh:
            counts["custom"] += 1
            continue
        if as_text(row.get("coreg")):
            counts["coreg"] += 1
            continue
        if as_text(row.get("dimh")).lower() not in NO_DIMENSION or as_text(row.get("segments")):
            counts["dimension"] += 1
            continue
        if as_text(row.get("iprx")) not in ("", "0", "1"):
            counts["iprx"] += 1
            continue
        if not all_tags and tag not in CORE_TAGS:
            counts["tag"] += 1
            continue
        fiscal_end = day_of(row.get("ddate"))
        if fiscal_end is None:
            counts["empty"] += 1
            continue
        if not with_comparatives and sub.period is not None and fiscal_end != sub.period:
            counts["comparative"] += 1
            continue
        qtrs = as_text(row.get("qtrs"))
        if qtrs == "0":
            kind = FP_KIND.get(sub.fp)
            if kind is None:
                counts["fp"] += 1
                continue
        else:
            kind = QTRS_KIND.get(qtrs)
            if kind is None:
                counts["qtrs"] += 1
                continue
        exact = exact_decimal(row.get("value"))
        if exact is None:
            counts["empty" if not as_text(row.get("value")) else "exact"] += 1
            continue
        uom = as_text(row.get("uom"))
        namespace = version.split("/")[0]
        key = (sub.adsh, namespace, tag, fiscal_end, kind, qtrs == "0", uom)
        if key in seen:
            continue  # 같은 제출의 같은 사실(우선순위 낮은 iprx 사본 등) — 첫 행
        seen.add(key)
        currency = uom if len(uom) == 3 and uom.isalpha() and uom.isupper() else None
        by_cik.setdefault(sub.cik, []).append(
            {
                "fact_id": "",
                "instrument_id": "",
                "fiscal_start": None,
                "fiscal_end": fiscal_end.isoformat(),
                "fiscal_kind": kind,
                "metric_id": f"{namespace}:{tag}",
                "source_metric_id": f"{version}/{tag}",
                "value_raw": exact[0],
                "value_scale": exact[1],
                "unit": uom,
                "currency": currency,
                "source_id": SOURCE_ID,
                "source_revision": source_revision,
                "occurred_at_ns": None,
                "available_at_ns": sub.accepted_ns,
                "available_date": None,
                "availability_policy": "EXACT",
                "ingested_at_ns": received,
                "quality": "HEALTHY",
                "revision": 0,
                "supersedes": None,
                "source_filing_id": sub.adsh,
                "source_form": sub.form,
                "source_fy": sub.fy,
                "source_fp": sub.fp or None,
                "_rev": source_revision,
            }
        )
    labels = {
        "custom": "회사 고유 태그",
        "dimension": "차원(세그먼트) 사실",
        "coreg": "공동 등록인 사실",
        "tag": "핵심 태그 밖",
        "empty": "값·기간 없음",
        "qtrs": "fundamentals 에 없는 기간(9개월 등)",
        "comparative": "비교 기간",
        "iprx": "우선순위 낮은 중복(iprx>1)",
        "exact": "정확 십진으로 못 옮김",
        "fp": "시점 사실인데 제출 fp 가 기간 종류가 아님",
    }
    for key, count in counts.items():
        if count:
            out.note(f"sec_fsds: {labels[key]} {count}건 — 싣지 않음")
    return by_cik


class SecFsdsSource:
    def __init__(
        self,
        http: PublicHttp,
        *,
        period: str,
        dataset: str,
        cache_dir: Path,
        cik_tickers: Mapping[int, list[str]],
        wanted: Mapping[str, str | None] | None,
        all_tags: bool = False,
        with_comparatives: bool = False,
        keep_cache: bool = False,
        now_ns: Callable[[], int],
    ) -> None:
        if dataset not in URLS:
            raise ProviderError(f"--dataset 는 {sorted(URLS)}")
        self._http = http
        self._period = period
        self._dataset = dataset
        self._cache = cache_dir
        self._cik_tickers = cik_tickers
        self._wanted = wanted  # 티커 → venue(None = 모두) · None = 모든 제출자
        self._all_tags = all_tags
        self._with_comparatives = with_comparatives
        self._keep = keep_cache
        self._now_ns = now_ns

    def collect(self) -> Collected:
        out = Collected(SOURCE_ID, "US")
        url = URLS[self._dataset].format(period=self._period)
        dest = self._cache / f"{self._dataset}_{self._period}.zip"
        fetched = self._http.download(url, dest)
        revision = f"{SOURCE_ID}:{self._dataset}:{self._period}:{fetched.sha256[:16]}"
        out.revisions.append(revision)
        # CIK → (첫 티커, venue)
        ciks: dict[int, tuple[str, str | None]] = {}
        for cik, tickers in self._cik_tickers.items():
            if not tickers:
                continue
            if self._wanted is None:
                ciks[cik] = (tickers[0], None)
                continue
            chosen = next((t for t in tickers if t in self._wanted), None)
            if chosen is not None:
                ciks[cik] = (chosen, self._wanted[chosen])
        if self._wanted is not None:
            known = {t for tickers in self._cik_tickers.values() for t in tickers}
            missing = sorted(t for t in self._wanted if t not in known)
            if missing:
                out.note(
                    f"sec_fsds: company_tickers.json 에 없는 티커 {len(missing)}개 — {missing[:10]}"
                )
        try:
            with zipfile.ZipFile(dest) as archive:
                subs = submissions(archive, set(ciks), out)
                by_cik = fact_rows(
                    archive,
                    subs,
                    source_revision=revision,
                    received=fetched.received_ns,
                    all_tags=self._all_tags,
                    with_comparatives=self._with_comparatives,
                    out=out,
                )
        except zipfile.BadZipFile:
            raise ProviderError(f"{dest.name}: zip 이 아니다") from None
        finally:
            if not self._keep:
                dest.unlink(missing_ok=True)
        out.note(
            f"sec_fsds: 제출 {len(subs)}건 · 사실 {sum(len(v) for v in by_cik.values())}행 · 제출자 {len(by_cik)}"
        )
        for cik, rows in sorted(by_cik.items()):
            symbol, venue = ciks[cik]

            def make(ids, rows=rows):
                return [{**row, "instrument_id": ids[0]} for row in rows]

            out.pending.append(
                Pending("fundamentals", ((symbol, venue),), make, (True,), f"cik:{cik}")
            )
        out.calls = self._http.calls
        return out


def cik_ticker_map(body: Mapping[str, Any]) -> dict[int, list[str]]:
    """``company_tickers.json`` → CIK → 티커 목록(파일 순서 — 첫 것이 대표 클래스)."""
    out: dict[int, list[str]] = {}

    def order(key: str) -> tuple[int, str]:
        return (int(key), key) if str(key).isdigit() else (1 << 62, str(key))

    for key in sorted(body, key=order):
        row = body[key]
        if not isinstance(row, Mapping):
            continue
        cik, ticker = row.get("cik_str"), as_text(row.get("ticker")).upper()
        if isinstance(cik, int) and cik > 0 and ticker and ticker not in out.get(cik, []):
            out.setdefault(cik, []).append(ticker)
    return out


__all__ = [
    "CORE_TAGS",
    "PROVIDER_VERSION",
    "SOURCE_ID",
    "URLS",
    "SEGMENT_AXES",
    "SEGMENT_REVENUE_TAGS",
    "SecFsdsSource",
    "SegmentFact",
    "Submission",
    "accepted_ns",
    "cik_ticker_map",
    "dimensions",
    "fact_rows",
    "parse_segments",
    "read_tsv",
    "segment_facts",
    "submissions",
]
