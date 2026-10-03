"""Pure sector-aware filing triage shared by SEC and DART loaders.

The output is deliberately extractive and evidence-addressable. It does not invent a
valuation or ask an LLM to infer facts from a filing title; downstream LLMs receive bounded
findings with stable IDs and must cite those IDs in their rationale.
"""
from __future__ import annotations

import hashlib
import re
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime
from functools import lru_cache
from html.parser import HTMLParser
from typing import Any

from stockbot.shared.contracts.company_analysis import FilingFinding

_UNIVERSAL_LENSES = (
    "유동성·계속기업·현금 runway",
    "희석(ATM·shelf·워런트·전환증권·역분할)",
    "상장유지·거래정지·감사인·내부통제",
    "계약의 금액·지급방향·마일스톤·해지권·IP",
    "특수관계자·우발채무·소송",
)

_SECTOR_LENSES: dict[str, tuple[str, ...]] = {
    "BIO": (
        "임상 단계·endpoint·통계유의성·등록 환자·중단 여부",
        "FDA/EMA 허가·보완요구·clinical hold",
        "현금소진·runway·파트너십 economics·특허 만료",
    ),
    "SOFTWARE": (
        "ARR·NRR·RPO·billings·deferred revenue",
        "SBC·고객집중·해지율·클라우드 원가",
    ),
    "SEMICONDUCTOR": (
        "재고·주문·가동률·고객집중·수출통제",
        "capex·공급계약·공정 수율",
    ),
    "FINANCE": (
        "CET1·NIM·예금·유동성",
        "NPL·charge-off·충당금·CRE 익스포저",
    ),
    "INDUSTRIAL": (
        "backlog·수주금액·취소권·마진",
        "가동능력·원재료·환경부채·capex",
    ),
    "CONSUMER": (
        "동일점매출·traffic·ticket·gross margin",
        "재고·리스·점포수·프로모션",
    ),
    "ENERGY": (
        "매장량·생산량·실현가격·hedge",
        "capex·breakeven·부채 만기",
    ),
    "REIT": (
        "NOI·occupancy·rent spread·AFFO",
        "부채 만기·금리·cap rate·tenant concentration",
    ),
    "GENERAL": (),
}

_SECTOR_MARKERS: tuple[tuple[str, tuple[str, ...]], ...] = (
    ("BIO", ("bio", "pharma", "biotech", "health", "제약", "바이오", "의료")),
    ("SEMICONDUCTOR", ("semiconductor", "chip", "반도체")),
    ("SOFTWARE", ("software", "saas", "cloud", "소프트웨어", "인터넷")),
    ("FINANCE", ("bank", "financial", "insurance", "금융", "은행", "보험")),
    ("ENERGY", ("energy", "oil", "gas", "에너지", "석유", "가스")),
    ("REIT", ("reit", "real estate", "부동산")),
    ("CONSUMER", ("consumer", "retail", "restaurant", "소비", "유통", "식품")),
    ("INDUSTRIAL", ("industrial", "material", "construction", "산업", "소재", "건설")),
)

# category, importance, markers. A sentence may match more than one category; the strongest
# rule wins so one piece of evidence does not flood the capsule with near-duplicates.
_RULES: tuple[tuple[str, str, tuple[str, ...]], ...] = (
    ("going_concern", "CRITICAL", ("going concern", "substantial doubt", "계속기업", "존속능력")),
    ("listing", "CRITICAL", ("delist", "listing compliance", "nasdaq minimum bid", "minimum bid price", "거래정지", "상장폐지", "관리종목")),
    ("financial_restatement", "CRITICAL", ("should no longer be relied", "restatement", "재작성", "신뢰하지")),
    ("internal_control", "CRITICAL", ("material weakness", "material weaknesses", "내부통제 취약", "내부통제의 중요한 취약점")),
    ("liquidity", "HIGH", ("cash runway", "liquidity", "cash and cash equivalents", "working capital deficit", "현금성자산", "유동성")),
    ("dilution", "HIGH", ("at-the-market", "shelf registration", "warrant", "convertible", "reverse stock split", "유상증자", "전환사채", "신주인수권", "주식병합")),
    ("contract", "HIGH", ("agreement", "contract value", "milestone payment", "termination right", "공급계약", "계약금액", "마일스톤", "해지권")),
    ("trading_status", "HIGH", ("trading halt", "trading resumed", "거래 재개", "매매거래정지")),
    ("regulatory", "HIGH", ("fda", "ema", "clinical hold", "approval", "품목허가", "임상시험", "보완요구")),
    ("clinical", "HIGH", ("primary endpoint", "secondary endpoint", "enrollment", "statistically significant", "환자 등록", "유효성 평가")),
    ("capital_adequacy", "HIGH", ("cet1", "tier 1 capital", "capital ratio", "자기자본비율")),
    ("credit_quality", "HIGH", ("nonperforming", "charge-off", "credit loss", "commercial real estate", "부실채권", "대손충당")),
    ("customer_concentration", "HIGH", ("customer concentration", "major customer", "고객 집중", "단일 고객")),
    ("backlog", "MEDIUM", ("backlog", "order book", "수주잔고")),
    ("inventory", "MEDIUM", ("inventory", "재고")),
    ("operating_metrics", "MEDIUM", ("arr", "net revenue retention", "remaining performance obligation", "same-store", "occupancy", "affo", "noi")),
    ("related_party", "HIGH", ("related party", "특수관계자")),
    ("auditor", "HIGH", ("auditor", "independent registered public accounting firm", "감사인")),
    ("litigation", "HIGH", ("litigation", "lawsuit", "legal proceeding", "소송", "가처분")),
    ("debt", "MEDIUM", ("debt maturity", "credit facility", "covenant", "채무", "차입")),
)

# 실제 추출 규칙도 sector를 소비한다. 렌즈만 LLM에 건네고 모든 업종에 같은 키워드를 쓰면
# "sector-aware"가 표시뿐인 계약이 되므로, 업종별 핵심 KPI/사건 문장을 여기서 선별한다.
_SECTOR_RULES: dict[str, tuple[tuple[str, str, tuple[str, ...]], ...]] = {
    "BIO": (
        ("clinical", "HIGH", ("phase 1", "phase 2", "phase 3", "pivotal trial", "clinical trial", "adverse event")),
        ("regulatory", "HIGH", ("pdufa", "complete response letter", "breakthrough therapy", "orphan drug")),
        ("patent", "HIGH", ("patent expiry", "patent expiration", "exclusivity")),
    ),
    "SOFTWARE": (
        ("operating_metrics", "MEDIUM", ("annual recurring revenue", "net retention", "rpo", "billings", "deferred revenue")),
        ("stock_compensation", "MEDIUM", ("stock-based compensation", "share-based compensation")),
        ("customer_concentration", "HIGH", ("largest customer", "top customer")),
    ),
    "SEMICONDUCTOR": (
        ("capacity", "MEDIUM", ("utilization", "wafer capacity", "fab capacity", "process yield")),
        ("export_control", "HIGH", ("export control", "entity list", "export restriction")),
        ("customer_concentration", "HIGH", ("foundry customer", "single customer")),
    ),
    "FINANCE": (
        ("capital_adequacy", "HIGH", ("common equity tier 1", "risk-weighted assets", "liquidity coverage ratio")),
        ("credit_quality", "HIGH", ("net charge-off", "non-performing", "allowance for credit losses", "cre exposure")),
        ("operating_metrics", "MEDIUM", ("net interest margin", "deposit outflow", "uninsured deposits")),
    ),
    "INDUSTRIAL": (
        ("backlog", "MEDIUM", ("book-to-bill", "order cancellation", "remaining backlog")),
        ("capacity", "MEDIUM", ("capacity expansion", "plant utilization", "raw material")),
    ),
    "CONSUMER": (
        ("operating_metrics", "MEDIUM", ("comparable sales", "same store sales", "customer traffic", "average ticket")),
        ("inventory", "MEDIUM", ("inventory markdown", "promotional activity")),
    ),
    "ENERGY": (
        ("reserves", "HIGH", ("proved reserves", "reserve replacement", "production volume", "realized price")),
        ("debt", "MEDIUM", ("hedging program", "breakeven", "drilling capex")),
    ),
    "REIT": (
        ("operating_metrics", "MEDIUM", ("same store noi", "rent spread", "lease expiration", "tenant concentration")),
        ("debt", "HIGH", ("debt maturity", "weighted average interest rate", "secured debt")),
    ),
    "GENERAL": (),
}

_IMPORTANCE_ORDER = {"CRITICAL": 4, "HIGH": 3, "MEDIUM": 2, "INFO": 1}
FILING_EXTRACTION_REVISION = "filing_semantics.v2"
FILING_DIGEST_PROMPT_REVISION = f"filing_digest.v2:{FILING_EXTRACTION_REVISION}"
_RISK_ORDER = {"INFO": 1, "CAUTION": 2, "RISK": 3, "CRITICAL": 4}


def filing_sector_key(sector: str | None, industry: str | None) -> str:
    haystack = f"{sector or ''} {industry or ''}".lower()
    for key, markers in _SECTOR_MARKERS:
        if any(marker in haystack for marker in markers):
            return key
    return "GENERAL"


def filing_analysis_lenses(
    sector: str | None,
    industry: str | None,
    *,
    market_cap_usd: float | None = None,
) -> tuple[str, ...]:
    key = filing_sector_key(sector, industry)
    lenses = [*_UNIVERSAL_LENSES, *_SECTOR_LENSES[key]]
    if market_cap_usd is not None and market_cap_usd < 300_000_000:
        lenses.append("마이크로캡 오버레이: runway·ATM/shelf·워런트·상장유지·역분할")
    return tuple(lenses)


@dataclass(frozen=True)
class _EvidenceUnit:
    text: str
    locator: str


class _StructuralTextExtractor(HTMLParser):
    """Turn filing HTML/XHTML into auditable blocks without flattening table rows."""

    _BLOCK_TAGS = frozenset({
        "address", "article", "br", "div", "h1", "h2", "h3", "h4", "h5", "h6",
        "li", "p", "section", "table", "tr",
    })
    _HEADINGS = frozenset({"h1", "h2", "h3", "h4", "h5", "h6"})

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.blocks: list[tuple[str | None, str]] = []
        self._parts: list[str] = []
        self._hidden = 0
        self._heading_tag: str | None = None
        self._section: str | None = None

    def _flush(self) -> None:
        text = re.sub(r"[ \t\f\v]+", " ", "".join(self._parts))
        text = re.sub(r"\s*\|\s*", " | ", text).strip(" |\r\n\t")
        self._parts.clear()
        if not text:
            return
        self.blocks.append((self._section, text))
        if self._heading_tag is not None:
            self._section = text[:180]

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        del attrs
        tag = tag.lower()
        if tag in {"script", "style", "noscript", "ix:hidden"}:
            self._hidden += 1
            return
        if self._hidden:
            return
        if tag in self._BLOCK_TAGS:
            self._flush()
        if tag in self._HEADINGS:
            self._heading_tag = tag
        elif tag in {"td", "th"} and self._parts:
            self._parts.append(" | ")

    def handle_endtag(self, tag: str) -> None:
        tag = tag.lower()
        if tag in {"script", "style", "noscript", "ix:hidden"}:
            if self._hidden:
                self._hidden -= 1
            return
        if self._hidden:
            return
        if tag in self._BLOCK_TAGS or tag in self._HEADINGS:
            self._flush()
        if tag == self._heading_tag:
            self._heading_tag = None

    def handle_data(self, data: str) -> None:
        if not self._hidden:
            self._parts.append(data)

    def close(self) -> None:
        super().close()
        self._flush()


_PLAIN_HEADING = re.compile(
    r"^(?:item\s+\d+(?:\.\d{1,2}|[a-z])?\b|제\s*\d+\s*조\b|\[exhibit\b)", re.I,
)


def _split_block(text: str) -> tuple[str, ...]:
    """Split prose but keep table rows and short numeric clauses as one evidence unit."""
    normalized = re.sub(r"[ \t\f\v]+", " ", text).strip()
    if not normalized:
        return ()
    if " | " in normalized or len(normalized) <= 520:
        return (normalized,)
    parts = re.split(r"(?<=[.!?。])\s+|\s+(?=(?:Item\s+\d|제\s*\d+\s*조))", normalized)
    return tuple(part.strip() for part in parts if part.strip())


def _evidence_units(text: str) -> tuple[_EvidenceUnit, ...]:
    raw = str(text or "")
    blocks: list[tuple[str | None, str]] = []
    if re.search(r"<\s*(?:html|body|div|p|table|tr|td|h[1-6])\b", raw, re.I):
        parser = _StructuralTextExtractor()
        parser.feed(raw)
        parser.close()
        blocks = parser.blocks
    else:
        section: str | None = None
        for line in re.split(r"[\r\n]+", raw):
            normalized = re.sub(r"\s+", " ", line).strip()
            if not normalized:
                continue
            if _PLAIN_HEADING.search(normalized):
                section = normalized[:180]
            blocks.append((section, normalized))
        if not blocks:
            normalized = re.sub(r"\s+", " ", raw).strip()
            if normalized:
                blocks.append((None, normalized))
    units: list[_EvidenceUnit] = []
    for block_index, (section, block) in enumerate(blocks, start=1):
        for part_index, part in enumerate(_split_block(block), start=1):
            # Narrative boilerplate shorter than 30 chars has too little context.  Table rows often
            # carry a label and number in fewer characters, so retain those from 12 chars.
            if len(part) < (12 if " | " in part else 30):
                continue
            locator = f"block:{block_index}"
            if section:
                locator = f"section:{section}|{locator}"
            if part_index > 1:
                locator += f"|part:{part_index}"
            units.append(_EvidenceUnit(text=part, locator=locator[:260]))
    return tuple(units)


def _negated_or_resolved(category: str, text: str) -> bool:
    """Recognize narrow, high-cost false-positive phrases; preserve them as resolved INFO facts."""
    lower = text.lower()
    patterns = {
        "going_concern": (
            r"\bno\s+substantial\s+doubt\b",
            r"\b(?:has|have)\s+alleviated\s+substantial\s+doubt\b",
            r"\bdoes\s+not\s+raise\s+substantial\s+doubt\b",
            r"\bno\s+material\s+uncertaint(?:y|ies).{0,40}\bgoing\s+concern\b",
            r"계속기업.{0,30}(?:불확실성|의문).{0,12}(?:없|해소)",
            r"존속능력.{0,30}(?:의문|불확실성).{0,12}(?:없|해소)",
        ),
        "listing": (
            r"\bregained\s+compliance\b",
            r"\bcompliance\s+(?:has\s+been\s+)?restored\b",
            r"상장유지.{0,20}(?:충족|회복)",
        ),
        "financial_restatement": (
            r"\b(?:will|would|does)\s+not\s+require\s+(?:a\s+)?restatement\b",
            r"\bno\s+restatement\s+(?:is|was)\s+required\b",
            r"재작성.{0,15}(?:필요하지|불필요)",
        ),
        "internal_control": (
            r"\bno\s+material\s+weakness(?:es)?\b",
            r"material\s+weakness(?:es)?.{0,40}\b(?:remediated|resolved)\b",
            r"내부통제.{0,30}취약점.{0,15}(?:없|해소)",
        ),
    }
    return any(re.search(pattern, lower, re.I) for pattern in patterns.get(category, ()))


def _assess_evidence(
    category: str, text: str, *, evidence_basis: str | None, locator: str | None = None,
) -> tuple[str, str, str, str | None]:
    """Category, confirmation, direction, adverse risk. Absence of proof stays UNKNOWN.

    This deliberately does not infer direction from relevance or a filing's title. Table
    labels and corporate-document restatements are retained as addressable references.
    """
    text = re.sub(r"\s+", " ", text).strip()
    lower = text.lower()
    # Legacy extraction merged control weaknesses with statement restatements. Re-assess
    # that object's evidence without changing the original finding or its address.
    if category == "financial_restatement" and "material weakness" in lower and not re.search(
        r"restat|should no longer be relied|재작성|신뢰하지", lower,
    ):
        category = "internal_control"
    if category.endswith("_resolved") or _negated_or_resolved(category, text):
        resolved = category if category.endswith("_resolved") else f"{category}_resolved"
        recovered = bool(re.search(r"alleviated|regained|restored|remediated|resolved|회복|해소", lower))
        return resolved, "RESOLVED" if recovered else "NEGATED", "FAVORABLE" if recovered else "UNKNOWN", "INFO"
    if evidence_basis == "METADATA":
        return category, "REFERENCE", "UNKNOWN", None
    cells = [re.sub(r"\s+", "", cell) for cell in text.split("|")]
    audit_labels = {
        "사업연도", "구분", "감사인", "감사의견", "의견변형사유",
        "계속기업관련중요한불확실성", "강조사항", "핵심감사사항",
    }
    audit_header = len(cells) >= 3 and all(cell in audit_labels for cell in cells)
    contents = bool(re.search(r"\.{3,}\s*\d+\s*$", text))
    # A contents heading is not enough to dismiss narrative beneath that heading.
    if audit_header or contents:
        return category, "REFERENCE", "UNKNOWN", None
    hypothetical = bool(re.search(
        r"\b(?:if|could|may|might|would)\b.{0,100}(?:going concern|substantial doubt|"
        r"restatement|material weakness)|(?:발생할\s*경우|발생할\s*수|가능성)", lower,
    ))
    if category == "financial_restatement":
        financial = bool(re.search(
            r"financial statements?|financial results?|accounting|internal control|"
            r"재무제표|회계|재무보고", lower,
        ))
        corporate = bool(re.search(
            r"(?:amendment and )?restatement of (?:our |the |its |an? )?"
            r"(?:charter|articles|bylaws|by-laws|certificate|agreement)|"
            r"(?:amended and restated).{0,30}(?:charter|articles|bylaws|by-laws|certificate|agreement)|정관.{0,20}재작성",
            lower,
        ))
        if corporate and not financial:
            return "corporate_document_restatement", "CONFIRMED", "UNKNOWN", None
        if financial and not hypothetical and re.search(r"should no longer be relied|\b(?:has|have|identified|exists?)\b"
                         r".{0,80}material weakness|material weakness.{0,80}"
                         r"\b(?:identified|exists?)\b|"
                         r"\b(?:will|must|has|have|requires?|required|announced)\b"
                         r".{0,100}restat|재무제표.{0,50}(?:재작성하기로|재작성하였|신뢰하지)", lower):
            return category, "CONFIRMED", "ADVERSE", "CRITICAL"
    elif category == "internal_control" and not hypothetical:
        if re.search(r"\b(?:has|have|identified|exists?)\b.{0,80}material weakness|"
                     r"material weakness.{0,80}\b(?:identified|exists?)\b|"
                     r"내부통제.{0,30}취약점.{0,15}(?:발견|존재|있음)", lower):
            return category, "CONFIRMED", "ADVERSE", "CRITICAL"
    elif category == "going_concern" and not hypothetical:
        if re.search(r"\b(?:identified|raises?|raised|concluded|there is|there was|exists?)\b"
                     r".{0,80}(?:substantial doubt|material uncertaint)|"
                     r"(?:substantial doubt|material uncertaint).{0,100}"
                     r"\b(?:exists?|was identified|has been raised)\b|"
                     r"(?:계속기업|존속능력).{0,80}(?:불확실성|의문).{0,30}"
                     r"(?:존재|제기|있습니다|있음|있다)", lower):
            return category, "CONFIRMED", "ADVERSE", "CRITICAL"
    elif category in {"listing", "trading_status"}:
        if not hypothetical and re.search(
            r"received.{0,80}(?:notice|notification)|\bwas delisted\b|"
            r"(?:nasdaq|exchange).{0,30}notified.{0,80}(?:no longer|non.compliance)|"
            r"trading (?:was |is |has been )?halted|거래정지.{0,20}(?:결정|발생)|상장폐지.{0,20}결정",
            lower,
        ):
            return category, "CONFIRMED", "ADVERSE", "CRITICAL"
    elif category == "dilution":
        if re.search(r"\b(?:issued|issuance|offering|will issue|may issue|registered)\b|"
                     r"(?:유상증자|전환사채|신주인수권).{0,30}(?:발행|결정)", lower):
            return category, "CONFIRMED", "ADVERSE", "RISK"
    elif category in {"liquidity", "debt"}:
        if not hypothetical and re.search(r"working capital deficit|defaulted|"
                                         r"breached.{0,30}covenant|유동성.{0,20}부족|채무불이행", lower):
            return category, "CONFIRMED", "ADVERSE", "RISK"
    elif category in {"regulatory", "clinical"}:
        if not hypothetical and re.search(r"(?:placed|imposed).{0,40}clinical hold|"
                                         r"(?:failed|did not meet).{0,40}endpoint|임상.{0,20}중단", lower):
            return category, "CONFIRMED", "ADVERSE", "RISK"
    # Contracts, inventories, cash balances and approvals may be material, without
    # establishing an adverse event. Do not manufacture a healthy risk assessment either.
    return category, "UNKNOWN", "UNKNOWN", None


def filing_finding_assessment(finding: FilingFinding) -> dict[str, Any]:
    """Read explicit semantics, or re-assess legacy evidence without rewriting its row."""
    if finding.confirmation_status is not None:
        category, status, direction, risk = (
            finding.category, finding.confirmation_status,
            finding.impact_direction or "UNKNOWN", finding.risk_level,
        )
    else:
        category, status, direction, risk = _assess_evidence(
            finding.category, finding.text, evidence_basis=finding.evidence_basis,
            locator=finding.source_locator,
        )
    return {
        "category": category, "confirmation_status": status,
        "impact_direction": direction, "risk_level": risk,
        "assessment_revision": finding.extraction_revision or FILING_EXTRACTION_REVISION,
    }


def filing_finding_risk_rank(finding: FilingFinding) -> int:
    assessment = filing_finding_assessment(finding)
    if assessment["confirmation_status"] != "CONFIRMED" or assessment["impact_direction"] not in {
        "ADVERSE", "MIXED",
    }:
        return 0
    return _RISK_ORDER.get(assessment["risk_level"], 0)


def _contract_direction(sentence: str) -> str | None:
    lower = sentence.lower()
    if not any(marker in lower for marker in ("agreement", "contract", "계약")):
        return None
    if any(marker in lower for marker in ("paid by the company", "company shall pay", "지급하기로", "지급할 예정")):
        return "계약 현금방향: 회사의 지급/비용 가능성 — 매출 계약으로 오독 금지"
    if any(marker in lower for marker in ("payable to the company", "customer shall pay", "수령", "매출")):
        return "계약 현금방향: 회사 수취/매출 가능성 — 인식 조건 별도 확인"
    return None


@lru_cache(maxsize=1024)
def _markers_matcher(markers: tuple[str, ...]) -> Callable[[str], bool]:
    """Does lowercased ``text`` contain any of ``markers``? Compiled once per rule.

    ASCII filing terms match on token boundaries (``EMA`` must not match ``remained``); they form
    one alternation whose every alternative keeps its own boundaries, so it matches exactly where
    a separate search per marker would. Other markers are substring tests. Building and escaping
    a pattern per marker per sentence was most of a filing's parse time.
    """
    ascii_markers = [marker for marker in markers if marker.isascii()]
    other_markers = tuple(marker for marker in markers if not marker.isascii())
    pattern = (
        re.compile("|".join(
            rf"(?<![a-z0-9]){re.escape(marker.lower())}(?![a-z0-9])" for marker in ascii_markers
        ))
        if ascii_markers else None
    )

    def matches(text: str) -> bool:
        if pattern is not None and pattern.search(text) is not None:
            return True
        return any(marker in text for marker in other_markers)

    return matches


def _evidence_excerpt(text: str, markers: Sequence[str], *, limit: int = 520) -> str:
    """Bound evidence around the matched phrase instead of blindly keeping the opening."""
    normalized = re.sub(r"[ \t\f\v]+", " ", text).strip()
    if len(normalized) <= limit:
        return normalized
    lower = normalized.lower()
    positions: list[int] = []
    for marker in markers:
        if marker.isascii():
            match = re.search(
                rf"(?<![a-z0-9]){re.escape(marker.lower())}(?![a-z0-9])", lower,
            )
            if match is not None:
                positions.append(match.start())
        else:
            position = lower.find(marker.lower())
            if position >= 0:
                positions.append(position)
    anchor = min(positions) if positions else 0
    start = max(0, min(anchor - 180, len(normalized) - limit))
    excerpt = normalized[start:start + limit]
    if start > 0:
        excerpt = "…" + excerpt[1:]
    if start + limit < len(normalized):
        excerpt = excerpt[:-1] + "…"
    return excerpt


def build_filing_findings(
    text: str,
    *,
    receipt_no: str,
    sector: str | None = None,
    industry: str | None = None,
    market_cap_usd: float | None = None,
    limit: int = 8,
    filing_item: str | None = None,
    evidence_basis: str = "BODY",
) -> tuple[FilingFinding, ...]:
    """Rank bounded, source-addressable filing sentences by universal and sector risk."""
    if limit <= 0:
        return ()
    sector_key = filing_sector_key(sector, industry)
    rules = (*_RULES, *_SECTOR_RULES[sector_key])
    if market_cap_usd is not None and market_cap_usd < 300_000_000:
        rules = (*rules, (
            "microcap_financing", "HIGH",
            ("equity line", "at-the-market", "shelf registration", "reverse split", "minimum bid"),
        ))
    importance_rank = _IMPORTANCE_ORDER
    source_fingerprint = hashlib.sha256(text.encode()).hexdigest()
    ranked: list[tuple[int, int, str, str, str, str, str, str | None]] = []
    for index, unit in enumerate(_evidence_units(text)):
        sentence = unit.text
        lower = sentence.lower()
        matches = [rule for rule in rules if _markers_matcher(tuple(rule[2]))(lower)]
        if not matches:
            continue
        by_category: dict[str, tuple[str, str, tuple[str, ...]]] = {}
        for rule in matches:
            previous = by_category.get(rule[0])
            if previous is None or importance_rank[rule[1]] > importance_rank[previous[1]]:
                by_category[rule[0]] = rule
        for category, importance, markers in by_category.values():
            category, confirmation, impact, risk = _assess_evidence(
                category, sentence, evidence_basis=evidence_basis, locator=unit.locator,
            )
            bounded = _evidence_excerpt(sentence, markers)
            direction = _contract_direction(sentence)
            if direction:
                bounded = f"{direction}. 근거: {bounded}"
                if len(bounded) > 520:
                    bounded = bounded[:519].rstrip() + "…"
            if confirmation in {"RESOLVED", "NEGATED", "REFERENCE"}:
                importance = "INFO"
            elif category == "corporate_document_restatement":
                importance = "HIGH"
            ranked.append((
                importance_rank[importance], -index, category, importance,
                f"{unit.locator}\u241e{bounded}", confirmation, impact, risk,
            ))
    ranked.sort(reverse=True)
    candidates: list[FilingFinding] = []
    seen: set[tuple[str, str]] = set()
    for _score, _position, category, importance, located_sentence, confirmation, impact, risk in ranked:
        locator, sentence = located_sentence.split("\u241e", 1)
        fingerprint = (category, re.sub(r"\W+", "", sentence.lower())[:160])
        if fingerprint in seen:
            continue
        seen.add(fingerprint)
        digest = hashlib.sha256(
            f"{FILING_EXTRACTION_REVISION}|{source_fingerprint}|{receipt_no}|"
            f"{filing_item or ''}|{evidence_basis}|{category}|{sentence}".encode()
        ).hexdigest()[:10]
        candidates.append(FilingFinding(
            finding_id=f"F-{receipt_no[-6:]}-{digest}",
            category=category,
            importance=importance,
            text=sentence,
            filing_item=filing_item,
            evidence_basis=evidence_basis,
            source_locator=locator,
            risk_level=risk,
            confirmation_status=confirmation,
            impact_direction=impact,
            extraction_revision=FILING_EXTRACTION_REVISION,
            source_fingerprint=source_fingerprint,
        ))
    # Preserve at least one finding per category before filling the remaining slots by rank.
    findings: list[FilingFinding] = []
    selected_categories: set[str] = set()
    for finding in candidates:
        if finding.category in selected_categories:
            continue
        findings.append(finding)
        selected_categories.add(finding.category)
        if len(findings) >= limit:
            return tuple(findings)
    selected_ids = {finding.finding_id for finding in findings}
    findings.extend(
        finding for finding in candidates if finding.finding_id not in selected_ids
    )
    return tuple(findings[:limit])


def findings_summary(findings: tuple[FilingFinding, ...], *, limit: int = 3) -> str | None:
    if not findings:
        return None
    return " | ".join(
        f"[{item.finding_id}] {item.text}" for item in findings[:max(1, limit)]
    )


def _digest_projection(raw: Any) -> dict[str, Any] | None:
    """공시 다이제스트 → 프롬프트/화면용 bounded 투영. 값이 없으면 키 자체를 만들지 않는다."""
    if not isinstance(raw, Mapping):
        return None
    summary = str(raw.get("summary") or "").strip()[:300]
    keywords = [
        str(word).strip()[:40]
        for word in (raw.get("keywords") or ())
        if str(word).strip()
    ][:8]
    if not summary and not keywords:
        return None
    return {"summary": summary, "keywords": keywords}


FILING_CAPSULE_CITATION_RULE = (
    "공시 근거는 [finding_id]를 명시. METADATA는 Item 존재만, BODY/STRUCTURED는 "
    "해당 text 내용만 증명"
)
FILING_CAPSULE_SELECTION_RULE = "risk_then_recency; per_filing_category_diversity_then_severity"


def build_filing_capsule(
    disclosures: Sequence[Mapping[str, Any]],
    *,
    max_filings: int = 8,
    max_findings_per_filing: int = 4,
    as_of: str | None = None,
    hard_block_max_age_days: int = 90,
) -> dict[str, Any]:
    """Bounded prompt projection with explicit document coverage and stable finding IDs."""
    rows = [row for row in disclosures if isinstance(row, Mapping)]
    status_counts: dict[str, int] = {}
    for row in rows:
        status = str(row.get("document_status") or "METADATA_ONLY")
        status_counts[status] = status_counts.get(status, 0) + 1
    risk_rank = {"CRITICAL": 4, "RISK": 3, "CAUTION": 2, "INFO": 1}
    ranked = sorted(
        rows,
        key=lambda row: (
            risk_rank.get(str(row.get("risk_level") or "INFO"), 0),
            str(row.get("filed_at") or ""),
            str(row.get("receipt_no") or ""),
        ),
        reverse=True,
    )
    substantive = [
        row for row in ranked
        if row.get("document_status") in {"PARSED", "STRUCTURED"}
        or row.get("findings") or row.get("filing_items")
    ]
    gate = deterministic_filing_gate(
        rows, as_of=as_of, max_age_days=hard_block_max_age_days,
    )
    if not substantive:
        return {
            "coverage": {
                "total_filings": len(rows),
                "included_filings": 0,
                "substantive_filings": 0,
                "unusable_filings": len(rows),
                "status_counts": status_counts,
                "omitted_by_prompt_budget": 0,
                "total_findings": 0,
                "included_findings": 0,
                "omitted_findings": 0,
                "included_category_counts": {},
                "included_importance_counts": {},
                "included_evidence_basis_counts": {},
                "digested_filings": 0,
                "selection": "no_substantive_filing_evidence",
            },
            "status": "NO_FILINGS" if not rows else "NO_USABLE_FILING_EVIDENCE",
            "deterministic_gate": gate,
            "citation_rule": "본문/구조화 finding 없음 — 공시 제목만으로 판단 금지",
        }
    selected = substantive[:max(0, max_filings)]
    lenses: list[str] = []
    items: list[dict[str, Any]] = []
    total_findings = sum(
        len(row.get("findings") or ()) for row in substantive
        if isinstance(row.get("findings") or (), (list, tuple))
    )
    included_finding_count = 0
    digested_filings = 0
    category_counts: dict[str, int] = {}
    importance_counts: dict[str, int] = {}
    evidence_basis_counts: dict[str, int] = {}
    for row in selected:
        for lens in row.get("analysis_lenses") or ():
            if isinstance(lens, str) and lens and lens not in lenses:
                lenses.append(lens)
        all_findings = [
            {
                "finding_id": finding.get("finding_id"),
                "category": finding.get("category"),
                "importance": finding.get("importance"),
                "text": str(finding.get("text") or "")[:520],
                "filing_item": finding.get("filing_item"),
                "evidence_basis": finding.get("evidence_basis"),
                "source_locator": finding.get("source_locator"),
                **filing_finding_assessment(FilingFinding.from_dict(dict(finding))),
                "source_fingerprint": finding.get("source_fingerprint"),
            }
            for finding in (row.get("findings") or ())
            if isinstance(finding, Mapping) and finding.get("finding_id")
        ]
        all_findings.sort(
            key=lambda finding: (
                _IMPORTANCE_ORDER.get(str(finding.get("importance") or "INFO"), 0),
                str(finding.get("evidence_basis") or "") in {"BODY", "STRUCTURED"},
                str(finding.get("finding_id") or ""),
            ),
            reverse=True,
        )
        # First pass maximizes category coverage, second pass fills remaining slots by severity.
        findings: list[dict[str, Any]] = []
        seen_categories: set[str] = set()
        for finding in all_findings:
            category = str(finding.get("category") or "")
            if category in seen_categories:
                continue
            seen_categories.add(category)
            findings.append(finding)
            if len(findings) >= max(0, max_findings_per_filing):
                break
        if len(findings) < max(0, max_findings_per_filing):
            selected_ids = {str(finding.get("finding_id")) for finding in findings}
            findings.extend(
                finding for finding in all_findings
                if str(finding.get("finding_id")) not in selected_ids
            )
            findings = findings[:max(0, max_findings_per_filing)]
        included_finding_count += len(findings)
        for finding in findings:
            for counts, key in (
                (category_counts, str(finding.get("category") or "UNKNOWN")),
                (importance_counts, str(finding.get("importance") or "UNKNOWN")),
                (evidence_basis_counts, str(finding.get("evidence_basis") or "UNKNOWN")),
            ):
                counts[key] = counts.get(key, 0) + 1
        item = {
            "receipt_no": row.get("receipt_no"),
            "form_type": row.get("form_type"),
            "filed_at": row.get("filed_at"),
            "risk_level": row.get("risk_level"),
            "document_status": row.get("document_status") or "METADATA_ONLY",
            "title": row.get("title"),
            "filing_items": list(row.get("filing_items") or ()),
            "deterministic_block_reasons": list(
                row.get("deterministic_block_reasons") or ()
            ),
            "findings": findings,
            "summary_line": row.get("summary_line"),
            "source_url": row.get("source_url"),
        }
        # DK-3 원문 다이제스트(서술 전용). 판정은 계속 finding·deterministic gate 가 소유하고,
        # 여기서는 사람이 원문을 훑는 요약·키워드만 bounded 로 싣는다.
        raw_digest = row.get("llm_digest")
        current_ids = {str(finding.get("finding_id")) for finding in all_findings}
        digest_current = (
            isinstance(raw_digest, Mapping)
            and raw_digest.get("prompt_revision") == FILING_DIGEST_PROMPT_REVISION
            and set(raw_digest.get("cited_finding_ids") or ()) <= current_ids
        )
        item["llm_digest_status"] = (
            "CURRENT" if digest_current else "STALE_FACTS_OR_POLICY" if raw_digest else "NOT_GENERATED"
        )
        projected_digest = _digest_projection(raw_digest) if digest_current else None
        if projected_digest is not None:
            item["llm_digest"] = projected_digest
            digested_filings += 1
        items.append(item)
    return {
        "coverage": {
            "total_filings": len(rows),
            "included_filings": len(items),
            "status_counts": status_counts,
            "omitted_by_prompt_budget": max(0, len(substantive) - len(items)),
            "substantive_filings": len(substantive),
            "unusable_filings": max(0, len(rows) - len(substantive)),
            "total_findings": total_findings,
            "included_findings": included_finding_count,
            "omitted_findings": max(0, total_findings - included_finding_count),
            "included_category_counts": category_counts,
            "included_importance_counts": importance_counts,
            "included_evidence_basis_counts": evidence_basis_counts,
            "digested_filings": digested_filings,
            "selection": FILING_CAPSULE_SELECTION_RULE,
        },
        "analysis_lenses": lenses,
        "filings": items,
        "deterministic_gate": gate,
        "citation_rule": FILING_CAPSULE_CITATION_RULE,
    }


def _utc(value: object) -> datetime | None:
    if not isinstance(value, str):
        return None
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        return None
    return parsed.astimezone(UTC)


def deterministic_filing_gate(
    disclosures: Sequence[Mapping[str, Any]],
    *,
    as_of: str | None,
    max_age_days: int = 90,
) -> dict[str, Any]:
    """Return a fail-auditable gate receipt; only explicit registry/tag facts may block."""
    cutoff = _utc(as_of)
    reasons: list[str] = []
    receipts: list[str] = []
    stale_reasons: list[str] = []
    unknown_items: list[str] = []
    for row in disclosures:
        receipt = str(row.get("receipt_no") or "")
        filed = _utc(row.get("filed_at"))
        current = (
            cutoff is not None and filed is not None
            and 0 <= (cutoff.date() - filed.date()).days <= max_age_days
        )
        row_reasons = [
            str(reason) for reason in (row.get("deterministic_block_reasons") or ())
            if str(reason)
        ]
        items = tuple(str(item) for item in (row.get("filing_items") or ()) if str(item))
        for finding in row.get("findings") or ():
            if (
                isinstance(finding, Mapping)
                and finding.get("category") == "sec_8k_unknown_item"
                and (code := str(finding.get("filing_item") or ""))
                and code not in unknown_items
            ):
                unknown_items.append(code)
        for item in items:
            if item.startswith("deterministic_block:"):
                row_reasons.append(item.split(":", 1)[1])
        for reason in dict.fromkeys(row_reasons):
            if current:
                if reason not in reasons:
                    reasons.append(reason)
                if receipt and receipt not in receipts:
                    receipts.append(receipt)
            elif reason not in stale_reasons:
                stale_reasons.append(reason)
    return {
        "hard_block": bool(reasons),
        "status": "COMPLETE" if cutoff is not None else "AS_OF_REQUIRED",
        "reasons": reasons,
        "receipts": receipts,
        "stale_reasons": stale_reasons,
        "unknown_items": unknown_items,
        "max_age_days": max_age_days,
    }


__all__ = [
    "FILING_CAPSULE_CITATION_RULE",
    "FILING_CAPSULE_SELECTION_RULE",
    "FILING_EXTRACTION_REVISION",
    "build_filing_capsule",
    "build_filing_findings",
    "deterministic_filing_gate",
    "filing_analysis_lenses",
    "filing_finding_assessment",
    "filing_finding_risk_rank",
    "filing_sector_key",
    "findings_summary",
]
