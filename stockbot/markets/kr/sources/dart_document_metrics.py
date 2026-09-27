"""OpenDART ``document.xml`` 에서 공급계약·잠정실적 **숫자 필드**를 뽑는다.

사실(2026-08-07 라이브 probe):
- DS005 주요사항보고서 typed JSON 목록에 **단일판매·공급계약 엔드포인트가 없다**.
  추정 endpoint 다수 호출 → 전부 status=101(잘못된 URL).
- 잠정실적(공정공시) 역시 전용 JSON API 가 없고, 원문은 ``document.xml`` ZIP 안 HTML.
- 따라서 “typed API” 역할은 OpenDART 공식 **공시서류원본(document.xml)** 이 맡는다.
  표 라벨 옆 ``xforms_input`` 값을 규칙 추출한다(추정·LLM 없음).

캐시: receipt + parser_revision + source sha 로 동일 문서 재파싱 생략.
"""
from __future__ import annotations

import hashlib
import io
import re
import zipfile
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path, PurePosixPath

from stockbot.markets.kr.sources.dart_client import DartApiError
from stockbot.shared.analysis_lake import (
    AnalysisLakeUnavailable,
    filing_documents,
    store_filing_document,
)

_BASE_URL = "https://opendart.fss.or.kr/api"
_DOCUMENT_URL = f"{_BASE_URL}/document.xml"
_PARSER_REVISION = "dart_document_metrics.v2.primary_receipt_first"
_NO_DATA = frozenset({"013", "014"})

_TR_RE = re.compile(r"<tr\b[^>]*>(.*?)</tr\s*>", re.IGNORECASE | re.DOTALL)
_SPAN_RE = re.compile(r"<span\b([^>]*)>(.*?)</span\s*>", re.IGNORECASE | re.DOTALL)
_TAG_RE = re.compile(r"<[^>]+>")
_UNIT_RE = re.compile(r"단위\s*:\s*([^,<]+)", re.IGNORECASE)


def _clean(text: str) -> str:
    return " ".join(_TAG_RE.sub(" ", text).replace("\xa0", " ").split())


def _dart_error_payload(data: bytes) -> str | None:
    try:
        import xml.etree.ElementTree as ET

        root = ET.fromstring(data)
    except Exception:
        return None
    status = root.findtext("status")
    return status.strip() if isinstance(status, str) else None


def _decode(data: bytes) -> str:
    for encoding in ("utf-8", "euc-kr", "cp949"):
        try:
            return data.decode(encoding)
        except UnicodeDecodeError:
            continue
    raise DartApiError("DART document encoding is unsupported")


def extract_document_html(
    payload: bytes,
    *,
    receipt_no: str,
    max_uncompressed_bytes: int = 20_000_000,
    max_files: int = 30,
) -> str:
    """document.xml ZIP → primary HTML/XML, preferring the receipt-named document."""
    if len(receipt_no) != 14 or not receipt_no.isdigit():
        raise ValueError("receipt_no must be fourteen digits")
    if not isinstance(payload, bytes) or not payload:
        raise DartApiError("DART document payload is empty")
    stream = io.BytesIO(payload)
    if not zipfile.is_zipfile(stream):
        status = _dart_error_payload(payload)
        if status in _NO_DATA:
            return ""
        raise DartApiError(f"DART document status={status or 'MALFORMED'}")
    stream.seek(0)
    try:
        with zipfile.ZipFile(stream) as archive:
            infos = archive.infolist()
            if len(infos) > max_files:
                raise DartApiError("DART document archive file count exceeds limit")
            if sum(info.file_size for info in infos) > max_uncompressed_bytes:
                raise DartApiError("DART document uncompressed size exceeds limit")
            candidates: list[tuple[int, int, str]] = []
            for info in infos:
                path = PurePosixPath(info.filename)
                if path.is_absolute() or ".." in path.parts:
                    raise DartApiError("DART document archive contains unsafe path")
                if info.is_dir() or path.suffix.lower() not in {".xml", ".html", ".htm"}:
                    continue
                document = _decode(archive.read(info))
                name = path.name.lower()
                stem = path.stem.lower()
                receipt = receipt_no.lower()
                priority = 3 if stem == receipt else 2 if receipt in name else 1
                candidates.append((priority, len(document), document))
    except (zipfile.BadZipFile, OSError, KeyError) as exc:
        raise DartApiError(f"DART document archive is unreadable: {exc}") from exc
    if not candidates:
        return ""
    # Attachments can be larger than the submitted primary document.  Size is a tie-breaker only;
    # otherwise a large audit/report attachment can replace the actual event filing body.
    return max(candidates, key=lambda item: (item[0], item[1]))[2]


def _parse_number(raw: str | None) -> float | None:
    if raw is None:
        return None
    text = raw.strip().replace(",", "")
    if not text or text in {"-", "—", "해당없음", "미해당"}:
        return None
    # 괄호 음수
    neg = text.startswith("(") and text.endswith(")")
    if neg:
        text = text[1:-1].strip()
    try:
        value = float(text)
    except ValueError:
        return None
    return -value if neg else value


def _label_value_map(html: str) -> dict[str, str]:
    """행 단위: 라벨 span(들) + xforms_input 값(들)을 순서 매칭해 맵으로 만든다."""
    out: dict[str, str] = {}
    for tr in _TR_RE.findall(html):
        labels: list[str] = []
        values: list[str] = []
        for attrs, body in _SPAN_RE.findall(tr):
            text = _clean(body)
            if not text:
                continue
            if "xforms_input" in attrs:
                values.append(text)
            else:
                labels.append(text)
        if not values:
            continue
        if len(labels) == 1 and len(values) == 1:
            out[labels[0]] = values[0]
            continue
        # 라벨 여러 개: 마지막 비헤더 라벨 ↔ 첫 값 (예: 계약기간 / 시작일 / value)
        for label in labels:
            if label in {"시작일", "종료일", "당해실적", "누계실적"}:
                continue
            if label not in out and values:
                out[label] = values[0]
        # 시작일/종료일 전용
        if "시작일" in labels and values:
            out["시작일"] = values[0]
            if len(values) > 1:
                out.setdefault("종료일", values[1])
        if "종료일" in labels and values and labels[-1] == "종료일":
            # 종료일 행은 값이 하나
            out["종료일"] = values[0]
    return out


def _first_map(mapping: dict[str, str], *keys: str) -> str | None:
    for key in keys:
        if key in mapping:
            value = mapping[key].strip()
            if value and value not in {"-", "—"}:
                return value
        # partial key match
        for mk, mv in mapping.items():
            if key in mk and mv.strip() and mv.strip() not in {"-", "—"}:
                return mv.strip()
    return None


@dataclass(frozen=True)
class SupplyContractFacts:
    """단일판매·공급계약 공시에서 확인된 필드. 없으면 None(정직 결측)."""

    contract_amount_krw: float | None
    recent_sales_krw: float | None
    sales_ratio_pct: float | None
    counterparty: str | None
    region: str | None
    start_date: str | None
    end_date: str | None
    subject: str | None
    currency_note: str | None

    def summary_line(self) -> str:
        parts: list[str] = ["공급계약"]
        if self.contract_amount_krw is not None:
            parts.append(_fmt_krw(self.contract_amount_krw))
        if self.sales_ratio_pct is not None:
            parts.append(f"매출대비 {self.sales_ratio_pct:.2f}%")
        if self.counterparty:
            parts.append(self.counterparty)
        if self.region:
            parts.append(self.region)
        if self.start_date or self.end_date:
            parts.append(f"{self.start_date or '?'}~{self.end_date or '?'}")
        if self.currency_note:
            parts.append(self.currency_note[:40])
        return " · ".join(parts)

    def filing_tags(self) -> tuple[str, ...]:
        tags: list[str] = ["metric:supply_contract"]
        if self.contract_amount_krw is not None:
            tags.append(f"amount_krw:{_int_str(self.contract_amount_krw)}")
        if self.recent_sales_krw is not None:
            tags.append(f"recent_sales_krw:{_int_str(self.recent_sales_krw)}")
        if self.sales_ratio_pct is not None:
            tags.append(f"sales_ratio_pct:{self.sales_ratio_pct:.4f}")
        if self.counterparty:
            tags.append(f"counterparty:{self.counterparty[:80]}")
        if self.region:
            tags.append(f"region:{self.region[:40]}")
        if self.start_date:
            tags.append(f"start:{self.start_date}")
        if self.end_date:
            tags.append(f"end:{self.end_date}")
        return tuple(tags)


@dataclass(frozen=True)
class PreliminaryEarningsFacts:
    """잠정실적(공정공시) 표 — 단위는 문서 표기(보통 억원)."""

    unit: str | None
    revenue: float | None
    operating_income: float | None
    net_income: float | None
    revenue_yoy_pct: float | None
    operating_income_yoy_pct: float | None
    net_income_yoy_pct: float | None
    period_start: str | None
    period_end: str | None

    def summary_line(self) -> str:
        unit = self.unit or "원"
        parts = ["잠정실적"]
        if self.period_start and self.period_end:
            parts.append(f"{self.period_start}~{self.period_end}")
        if self.revenue is not None:
            chunk = f"매출 {_fmt_num(self.revenue)}{unit}"
            if self.revenue_yoy_pct is not None:
                chunk += f" (YoY {_fmt_signed_pct(self.revenue_yoy_pct)})"
            parts.append(chunk)
        if self.operating_income is not None:
            chunk = f"영업이익 {_fmt_num(self.operating_income)}{unit}"
            if self.operating_income_yoy_pct is not None:
                chunk += f" (YoY {_fmt_signed_pct(self.operating_income_yoy_pct)})"
            parts.append(chunk)
        if self.net_income is not None:
            chunk = f"순이익 {_fmt_num(self.net_income)}{unit}"
            if self.net_income_yoy_pct is not None:
                chunk += f" (YoY {_fmt_signed_pct(self.net_income_yoy_pct)})"
            parts.append(chunk)
        return " · ".join(parts)

    def filing_tags(self) -> tuple[str, ...]:
        tags: list[str] = ["metric:prelim_earnings"]
        if self.unit:
            tags.append(f"unit:{self.unit}")
        for key, value in (
            ("revenue", self.revenue),
            ("op_income", self.operating_income),
            ("net_income", self.net_income),
            ("revenue_yoy_pct", self.revenue_yoy_pct),
            ("op_yoy_pct", self.operating_income_yoy_pct),
            ("net_yoy_pct", self.net_income_yoy_pct),
        ):
            if value is not None:
                tags.append(f"{key}:{value}")
        if self.period_start:
            tags.append(f"period_start:{self.period_start}")
        if self.period_end:
            tags.append(f"period_end:{self.period_end}")
        return tuple(tags)


def _int_str(value: float) -> str:
    return str(round(value))


def _fmt_num(value: float) -> str:
    if abs(value - round(value)) < 1e-9:
        return f"{round(value):,}"
    return f"{value:,.2f}"


def _fmt_signed_pct(value: float) -> str:
    sign = "+" if value > 0 else ""
    return f"{sign}{value:.2f}%"


def _fmt_krw(value: float) -> str:
    """원 단위 → 사람이 읽는 억/조."""
    abs_v = abs(value)
    sign = "-" if value < 0 else ""
    if abs_v >= 1_0000_0000_0000:  # 조
        return f"{sign}{abs_v / 1_0000_0000_0000:.2f}조원"
    if abs_v >= 1_0000_0000:  # 억
        return f"{sign}{abs_v / 1_0000_0000:.1f}억원"
    if abs_v >= 1_0000:
        return f"{sign}{abs_v / 1_0000:.0f}만원"
    return f"{sign}{abs_v:,.0f}원"


def parse_supply_contract_html(html: str) -> SupplyContractFacts | None:
    if not html or not html.strip():
        return None
    if "공급계약" not in html and "계약금액" not in html:
        return None
    mapping = _label_value_map(html)
    amount = _parse_number(
        _first_map(mapping, "계약금액 총액(원)", "확정 계약금액", "계약금액")
    )
    sales = _parse_number(_first_map(mapping, "최근 매출액(원)", "최근 매출액"))
    ratio = _parse_number(
        _first_map(mapping, "매출액 대비(%)", "매출액대비(%)", "대비(%)")
    )
    counterparty = _first_map(mapping, "3. 계약상대방", "계약상대방")
    if counterparty in {None, "미해당"}:
        # 일부 서식은 상대방 행 라벨이 다름
        counterparty = _first_map(mapping, "계약상대방")
    region = _first_map(mapping, "4. 판매ㆍ공급지역", "판매ㆍ공급지역", "공급지역")
    start = _first_map(mapping, "시작일")
    end = _first_map(mapping, "종료일")
    subject = _first_map(
        mapping,
        "1. 판매ㆍ공급계약 내용",
        "판매ㆍ공급계약 내용",
        "1. 판매ㆍ공급내역",
        "판매ㆍ공급내역",
        "계약 내용",
    )
    # 본문 주석의 통화 환산 힌트
    note = None
    m = re.search(r"(상기 계약금액은\s*[A-Z]{3}\s*[\d,\.]+[^.<]{0,40})", html)
    if m:
        note = _clean(m.group(1))
    if all(
        v is None
        for v in (amount, sales, ratio, counterparty, region, start, end, subject)
    ):
        return None
    return SupplyContractFacts(
        contract_amount_krw=amount,
        recent_sales_krw=sales,
        sales_ratio_pct=ratio,
        counterparty=counterparty if counterparty not in {"미해당"} else None,
        region=region,
        start_date=start,
        end_date=end,
        subject=subject,
        currency_note=note,
    )


def _metric_current_and_yoy(html: str, metric: str) -> tuple[float | None, float | None]:
    """``매출액`` 등 지표의 당해실적 행: 당기값 + YoY% (공정공시 표준 열).

    열 순서(실측 삼성 잠정): 당해실적 | 직전기 | QoQ% | 흑자적자 | 전년동기 | YoY% | 흑자적자
    """
    # metric label ... 당해실적 ... then xforms values
    pat = re.compile(
        re.escape(metric)
        + r"</span>\s*</td>\s*"
        r'<td[^>]*>\s*<span[^>]*>당해실적</span>\s*</td>\s*'
        r"(.*?)</tr>",
        re.IGNORECASE | re.DOTALL,
    )
    match = pat.search(html)
    if not match:
        return None, None
    values = [
        _clean(body)
        for attrs, body in _SPAN_RE.findall(match.group(1))
        if "xforms_input" in attrs
    ]
    current = _parse_number(values[0]) if values else None
    # YoY % is typically index 5 (0-based) when full columns present
    yoy = None
    if len(values) >= 6:
        yoy = _parse_number(values[5])
    elif len(values) >= 3:
        # shorter layouts: try last percent-looking field
        for item in reversed(values[1:]):
            num = _parse_number(item)
            if num is not None and abs(num) < 10000:
                yoy = num
                break
    return current, yoy


def parse_preliminary_earnings_html(html: str) -> PreliminaryEarningsFacts | None:
    if not html or not html.strip():
        return None
    if "잠정" not in html and "당해실적" not in html:
        return None
    if not any(k in html for k in ("매출액", "영업이익", "당기순이익", "영업수익")):
        return None
    unit_match = _UNIT_RE.search(html)
    unit = None
    if unit_match:
        unit = unit_match.group(1).strip()
        # "억원, %" → 억원
        unit = unit.split(",")[0].strip()

    rev_label = "매출액" if "매출액" in html else ("영업수익" if "영업수익" in html else "매출액")
    revenue, rev_yoy = _metric_current_and_yoy(html, rev_label)
    op, op_yoy = _metric_current_and_yoy(html, "영업이익")
    net, net_yoy = _metric_current_and_yoy(html, "당기순이익")

    mapping = _label_value_map(html)
    period_start = _first_map(mapping, "당기실적")  # often start date on 당기실적 row first value
    # 당기실적 행: 시작일 값만 맵에 잡힐 수 있음 — 날짜 패턴 재스캔
    period_end = None
    m = re.search(
        r"당기실적</span>\s*</td>\s*<td[^>]*>\s*<span class=\"xforms_input\"[^>]*>(\d{4}-\d{2}-\d{2})</span>"
        r".*?<span class=\"xforms_input\"[^>]*>(\d{4}-\d{2}-\d{2})</span>",
        html,
        re.DOTALL,
    )
    if m:
        period_start, period_end = m.group(1), m.group(2)

    if all(v is None for v in (revenue, op, net)):
        return None
    return PreliminaryEarningsFacts(
        unit=unit,
        revenue=revenue,
        operating_income=op,
        net_income=net,
        revenue_yoy_pct=rev_yoy,
        operating_income_yoy_pct=op_yoy,
        net_income_yoy_pct=net_yoy,
        period_start=period_start,
        period_end=period_end,
    )


def title_wants_supply_metrics(title: str) -> bool:
    t = title or ""
    return any(k in t for k in ("단일판매", "공급계약", "공급계약체결"))


def title_wants_earnings_metrics(title: str) -> bool:
    t = title or ""
    return any(
        k in t
        for k in (
            "잠정실적",
            "영업(잠정)실적",
            "연결재무제표기준영업",
            "연결재무제표기준영업(잠정)",
        )
    )


def load_document_html_cached(
    get_bytes: Callable[[str, dict[str, str]], bytes],
    api_key: str,
    receipt_no: str,
    cache_path: str | Path,
) -> str:
    """The extracted original of ``receipt_no`` from the analysis lake (``filing_documents.v1``,
    this parser revision), or fetched once and stored there. ``cache_path`` names the cache the
    old code kept per receipt (``<cache_dir>/doc_html_<receipt>.json``); its folder selects the
    lake (:func:`~stockbot.shared.analysis_lake.dart_cache_lake`)."""
    if not isinstance(api_key, str) or not api_key.strip():
        raise ValueError("api_key is required")
    if len(receipt_no) != 14 or not receipt_no.isdigit():
        raise ValueError("receipt_no must be fourteen digits")
    cache_dir = Path(cache_path).parent
    try:
        stored = filing_documents(cache_dir, [receipt_no], parser_revision=_PARSER_REVISION)
    except AnalysisLakeUnavailable:
        raise
    except (RuntimeError, ValueError):
        stored = {}  # a partition that cannot be read now: fetch (the write will say more)
    if receipt_no in stored:
        return stored[receipt_no]["document"]
    payload = get_bytes(_DOCUMENT_URL, {"crtfc_key": api_key, "rcept_no": receipt_no})
    html = extract_document_html(payload, receipt_no=receipt_no)
    store_filing_document(
        cache_dir,
        receipt_no,
        parser_revision=_PARSER_REVISION,
        document=html,
        source_sha256=hashlib.sha256(payload).hexdigest(),
    )
    return html


def load_supply_contract_cached(
    get_bytes: Callable[[str, dict[str, str]], bytes],
    api_key: str,
    receipt_no: str,
    cache_dir: str | Path,
) -> SupplyContractFacts | None:
    html = load_document_html_cached(
        get_bytes,
        api_key,
        receipt_no,
        Path(cache_dir) / f"doc_html_{receipt_no}.json",
    )
    return parse_supply_contract_html(html)


def load_preliminary_earnings_cached(
    get_bytes: Callable[[str, dict[str, str]], bytes],
    api_key: str,
    receipt_no: str,
    cache_dir: str | Path,
) -> PreliminaryEarningsFacts | None:
    html = load_document_html_cached(
        get_bytes,
        api_key,
        receipt_no,
        Path(cache_dir) / f"doc_html_{receipt_no}.json",
    )
    return parse_preliminary_earnings_html(html)


__all__ = [
    "PreliminaryEarningsFacts",
    "SupplyContractFacts",
    "extract_document_html",
    "load_document_html_cached",
    "load_preliminary_earnings_cached",
    "load_supply_contract_cached",
    "parse_preliminary_earnings_html",
    "parse_supply_contract_html",
    "title_wants_earnings_metrics",
    "title_wants_supply_metrics",
]
