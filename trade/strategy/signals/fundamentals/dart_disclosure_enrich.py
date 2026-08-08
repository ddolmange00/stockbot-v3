"""DART 공시 표제 → kind·요약·섹터 우선순위 (종목분석 데스크 표시용, 순수).

네트워크 0. OpenDART list.json 표제(report_nm)와 기존 severity 분류만 입력으로 쓴다.
원문 ZIP/PDF 파싱·LLM 호출은 이 모듈 범위 밖이다.

설계 근거(2026-08-06 실캐시·OpenDART pblntf_detail_ty 대조):
- 목록의 90%+ 가 severity 키워드 미적중(특히 D002 임원소유상황 등 루틴).
- 바이오 촉매는 ``투자판단관련주요경영사항`` 표제 괄호에 이미 재료가 실려 있다.
- 수주/산업은 공급계약·잠정실적, 금융은 지분·자본 이벤트가 상대적으로 중요하다.
- HARD(상폐·횡령 등)는 섹터와 무관하게 최우선이다.
"""
from __future__ import annotations

import re
from dataclasses import dataclass

from trade.strategy.signals.fundamentals.dart_disclosure import (
    DisclosureClassification,
    classify_disclosure,
)

# ── kind 계약 (KR form_type 슬롯에 기록) ─────────────────────────────────────

KIND_HARD = "HARD"
KIND_CAPITAL = "CAPITAL"
KIND_CATALYST = "CATALYST"
KIND_EARNINGS = "EARNINGS"
KIND_OWNERSHIP = "OWNERSHIP"
KIND_OPS = "OPS"
KIND_ROUTINE = "ROUTINE"
KIND_OTHER = "OTHER"

KIND_ORDER: tuple[str, ...] = (
    KIND_HARD,
    KIND_CAPITAL,
    KIND_CATALYST,
    KIND_EARNINGS,
    KIND_OWNERSHIP,
    KIND_OPS,
    KIND_OTHER,
    KIND_ROUTINE,
)

KIND_LABEL_KO: dict[str, str] = {
    KIND_HARD: "위험",
    KIND_CAPITAL: "자본·희석",
    KIND_CATALYST: "촉매",
    KIND_EARNINGS: "실적",
    KIND_OWNERSHIP: "지분",
    KIND_OPS: "운영·리스크",
    KIND_ROUTINE: "루틴",
    KIND_OTHER: "기타",
}

CATEGORY_LABEL_KO: dict[str, str] = {
    "audit_rejection": "감사의견 거절·부적정",
    "embezzlement": "횡령·배임",
    "delisting": "상장폐지·관리종목",
    "bankruptcy": "부도·회생",
    "trading_halt": "거래정지",
    "capital_reduction": "감자",
    "unfaithful_disclosure": "불성실공시",
    "rights_issue": "유상증자",
    "dilutive_bond": "CB·BW 발행",
    "ownership_change": "대량보유·최대주주",
    "inquiry": "조회공시",
    "litigation": "소송·가처분",
    "major_contract": "공급·판매계약",
    "treasury_acquire": "자사주 취득",
    "free_share": "무상증자",
    "neutral": "일반",
    "reversed": "해제·철회(중화)",
}

# ── 표제 패턴 ────────────────────────────────────────────────────────────────

_ROUTINE_MARKERS: tuple[str, ...] = (
    "임원ㆍ주요주주특정증권등소유상황보고서",
    "임원·주요주주특정증권등소유상황보고서",
    "대규모기업집단현황공시",
    "기업지배구조보고서공시",
    "지속가능경영보고서",
    "동일인등출자계열회사와의상품",
    "약관에의한금융거래",
    "기업설명회(IR)개최",
    "기업설명회개최",
    # 정기 보고서 표제 자체는 재무 탭·사업 탭이 소비 — 공시 피드에서는 노이즈.
    "분기보고서",
    "반기보고서",
    "사업보고서",
    "감사보고서",
    "연결감사보고서",
)

_EARNINGS_MARKERS: tuple[str, ...] = (
    "잠정실적",
    "영업(잠정)실적",
    "연결재무제표기준영업",
    "실적공시예고",
    "결산실적공시예고",
    "영업실적등에대한전망",
)

_CATALYST_MARKERS: tuple[str, ...] = (
    "투자판단관련주요경영사항",
    "단일판매ㆍ공급계약",
    "단일판매·공급계약",
    "공급계약체결",
    "수주",
    "특허",
    "품목허가",
    "임상",
    "신약",
    "기술이전",
    "라이선스",
    "계약체결",
)

_OPS_MARKERS: tuple[str, ...] = (
    "채무보증",
    "금전대여",
    "담보제공",
    "중대재해",
    "생산중단",
    "생산재개",
    "영업정지",
    "공장가동",
    "유형자산취득",
    "신규시설투자",
    "풍문또는보도에대한해명",
    "특수관계인에대한",
    "특수관계인으로부터",
    "특수관계인과의",
)

_CAPITAL_EXTRA_MARKERS: tuple[str, ...] = (
    "증권신고서",
    "투자설명서",
    "자기주식처분",
    "주식소각",
    "DR)발행",
    "증권예탁증권",
    "유상증자",
    "전환사채",
    "신주인수권부사채",
    "감자결정",
    "무상증자",
    "자기주식취득",
)

_OWNERSHIP_MARKERS: tuple[str, ...] = (
    "주식등의대량보유",
    "대량보유상황보고",
    "최대주주등소유주식변동",
    "최대주주변경",
    "공개매수",
    "임원ㆍ주요주주특정증권등거래계획",
)

# 촉매 행동 (표제 부분문자열)
_ACTION_PATTERNS: tuple[tuple[str, str, str], ...] = (
    ("자진취하", "WITHDRAW", "자진취하"),
    ("취하", "WITHDRAW", "취하"),
    ("조기종료", "TERMINATE", "조기종료"),
    ("승인 만료", "EXPIRE", "승인 만료"),
    ("승인만료", "EXPIRE", "승인 만료"),
    ("품목허가 신청", "APPLY", "품목허가 신청"),
    ("허가 신청", "APPLY", "허가 신청"),
    ("시험계획 신청", "APPLY", "임상시험계획 신청"),
    ("변경신청", "AMEND", "변경신청"),
    ("승인", "APPROVE", "승인"),
    ("체결", "SIGN", "체결"),
    ("해지", "CANCEL", "해지"),
    ("해제", "LIFT", "해제"),
)

_PAREN_RE = re.compile(r"\(([^)]{4,200})\)")
_PREFIX_RE = re.compile(
    r"^\[(?:기재정정|첨부정정|첨부추가|발행조건확정|연장결정|정정명령부과|정정제출요구)\]\s*"
)

# ── 섹터 포커스 (KIS sector 표기 기준, 부분매칭) ─────────────────────────────

FOCUS_BIO = "bio"
FOCUS_TECH = "tech"
FOCUS_INDUSTRIAL = "industrial"
FOCUS_FINANCE = "finance"
FOCUS_CONSUMER = "consumer"
FOCUS_TRANSPORT = "transport"
FOCUS_GENERAL = "general"

FOCUS_LABEL_KO: dict[str, str] = {
    FOCUS_BIO: "바이오·헬스케어",
    FOCUS_TECH: "전기전자·IT",
    FOCUS_INDUSTRIAL: "산업·소재·건설",
    FOCUS_FINANCE: "금융",
    FOCUS_CONSUMER: "소비재·서비스",
    FOCUS_TRANSPORT: "운송·물류",
    FOCUS_GENERAL: "일반",
}

# 포커스별 kind 가중 (높을수록 요약·주목 큐 상위). HARD 는 전 포커스 최상단 근처.
_FOCUS_KIND_WEIGHT: dict[str, dict[str, int]] = {
    FOCUS_BIO: {
        KIND_HARD: 1100,
        KIND_CATALYST: 920,
        KIND_CAPITAL: 720,
        KIND_EARNINGS: 640,
        KIND_OPS: 520,
        KIND_OWNERSHIP: 400,
        KIND_OTHER: 200,
        KIND_ROUTINE: 0,
    },
    FOCUS_TECH: {
        KIND_HARD: 1100,
        KIND_CATALYST: 880,
        KIND_EARNINGS: 760,
        KIND_CAPITAL: 700,
        KIND_OPS: 540,
        KIND_OWNERSHIP: 420,
        KIND_OTHER: 200,
        KIND_ROUTINE: 0,
    },
    FOCUS_INDUSTRIAL: {
        KIND_HARD: 1100,
        KIND_CATALYST: 900,  # 수주·공급계약
        KIND_EARNINGS: 740,
        KIND_OPS: 680,  # 생산중단·투자
        KIND_CAPITAL: 640,
        KIND_OWNERSHIP: 400,
        KIND_OTHER: 200,
        KIND_ROUTINE: 0,
    },
    FOCUS_FINANCE: {
        KIND_HARD: 1100,
        KIND_CAPITAL: 860,
        KIND_OWNERSHIP: 800,
        KIND_EARNINGS: 720,
        KIND_OPS: 500,
        KIND_CATALYST: 420,
        KIND_OTHER: 200,
        KIND_ROUTINE: 0,
    },
    FOCUS_CONSUMER: {
        KIND_HARD: 1100,
        KIND_EARNINGS: 820,
        KIND_CAPITAL: 700,
        KIND_CATALYST: 640,
        KIND_OPS: 560,
        KIND_OWNERSHIP: 420,
        KIND_OTHER: 200,
        KIND_ROUTINE: 0,
    },
    FOCUS_TRANSPORT: {
        KIND_HARD: 1100,
        KIND_EARNINGS: 800,
        KIND_OPS: 720,
        KIND_CATALYST: 680,
        KIND_CAPITAL: 640,
        KIND_OWNERSHIP: 400,
        KIND_OTHER: 200,
        KIND_ROUTINE: 0,
    },
    FOCUS_GENERAL: {
        KIND_HARD: 1100,
        KIND_CAPITAL: 820,
        KIND_CATALYST: 760,
        KIND_EARNINGS: 700,
        KIND_OPS: 560,
        KIND_OWNERSHIP: 480,
        KIND_OTHER: 220,
        KIND_ROUTINE: 0,
    },
}

# 포커스별 “왜 중요한지” 한 줄 (UI 설명)
_FOCUS_KIND_WHY: dict[str, dict[str, str]] = {
    FOCUS_BIO: {
        KIND_CATALYST: "임상·허가·라이선스 등 파이프라인 이벤트",
        KIND_CAPITAL: "희석·자금조달이 연구비 런웨이에 직결",
        KIND_EARNINGS: "실적 가시성(아직 적자 구간이 흔함)",
        KIND_HARD: "존속·거래 가능 여부",
        KIND_OPS: "가동·안전·생산 이슈",
    },
    FOCUS_TECH: {
        KIND_CATALYST: "대형 공급·수주·기술 계약",
        KIND_EARNINGS: "사이클·가이던스 민감",
        KIND_CAPITAL: "설비·R&D 자금 조달",
        KIND_HARD: "존속·거래 가능 여부",
    },
    FOCUS_INDUSTRIAL: {
        KIND_CATALYST: "수주·공급계약이 실적의 선행지표",
        KIND_OPS: "생산·CAPEX·보증 부담",
        KIND_EARNINGS: "잠정실적·수주 반영",
        KIND_HARD: "존속·거래 가능 여부",
    },
    FOCUS_FINANCE: {
        KIND_CAPITAL: "자본비율·증자·사채",
        KIND_OWNERSHIP: "지배구조·지분 변동",
        KIND_EARNINGS: "실적·배당 가시성",
        KIND_HARD: "건전성·거래 가능 여부",
    },
    FOCUS_CONSUMER: {
        KIND_EARNINGS: "수요·마진 확인",
        KIND_CATALYST: "계약·신제품 이벤트",
        KIND_CAPITAL: "자금조달·자사주",
        KIND_HARD: "존속·거래 가능 여부",
    },
    FOCUS_TRANSPORT: {
        KIND_EARNINGS: "운임·물동 민감 실적",
        KIND_OPS: "운항·설비·안전",
        KIND_CATALYST: "장기 운송·용선 계약",
        KIND_HARD: "존속·거래 가능 여부",
    },
    FOCUS_GENERAL: {
        KIND_HARD: "존속·거래 가능 여부",
        KIND_CAPITAL: "희석·자본 이벤트",
        KIND_CATALYST: "재료성 경영 공시",
        KIND_EARNINGS: "실적 공정공시",
    },
}


@dataclass(frozen=True)
class EnrichedDisclosure:
    """표제 1건의 데스크용 정규화 결과."""

    kind: str
    category: str
    severity: int
    risk_level: str
    summary_line: str
    action: str | None
    action_label: str | None
    filing_items: tuple[str, ...]
    kind_label: str
    category_label: str
    why_for_sector: str | None


def resolve_sector_focus(sector: str | None) -> str:
    """KIS ``identity.sector`` 문자열 → 포커스 버킷."""
    s = (sector or "").replace(" ", "")
    if not s:
        return FOCUS_GENERAL
    if any(tok in s for tok in ("제약", "바이오", "의료", "건강", "생명")):
        return FOCUS_BIO
    if any(
        tok in s
        for tok in (
            "전기·전자",
            "전기전자",
            "반도체",
            "소프트웨어",
            "인터넷",
            "통신",
            "IT",
            "디지털",
        )
    ):
        return FOCUS_TECH
    if any(
        tok in s
        for tok in (
            "기계",
            "장비",
            "운송장비",
            "조선",
            "건설",
            "철강",
            "금속",
            "화학",
            "소재",
            "전기·가스",
            "전기가스",
        )
    ):
        return FOCUS_INDUSTRIAL
    if any(tok in s for tok in ("금융", "은행", "증권", "보험")):
        return FOCUS_FINANCE
    if any(
        tok in s
        for tok in ("음식료", "섬유", "의류", "유통", "서비스", "오락", "문화", "음식")
    ):
        return FOCUS_CONSUMER
    if any(tok in s for tok in ("운송", "창고", "물류")):
        return FOCUS_TRANSPORT
    return FOCUS_GENERAL


def _risk_level(severity: int) -> str:
    if severity <= -70:
        return "CRITICAL"
    if severity <= -40:
        return "RISK"
    if severity < 0:
        return "CAUTION"
    return "INFO"


def _strip_prefix(title: str) -> str:
    return _PREFIX_RE.sub("", (title or "").strip())


def _is_routine(title: str) -> bool:
    return any(marker in title for marker in _ROUTINE_MARKERS)


def _detect_action(title: str) -> tuple[str | None, str | None]:
    for needle, code, label in _ACTION_PATTERNS:
        if needle in title:
            return code, label
    return None, None


def _paren_payload(title: str) -> str | None:
    """표제 괄호 안 재료 문장(투자판단 등). 가장 긴 유의미 괄호를 고른다."""
    matches = [m.group(1).strip() for m in _PAREN_RE.finditer(title)]
    matches = [m for m in matches if m and not re.fullmatch(r"20\d{2}\.\d{2}", m)]
    if not matches:
        return None
    return max(matches, key=len)


def classify_disclosure_kind(
    title: str,
    classification: DisclosureClassification | None = None,
) -> str:
    """표제 + severity 분류 → kind. HARD는 severity 우선."""
    text = (title or "").strip()
    if not text:
        return KIND_OTHER
    clf = classification if classification is not None else classify_disclosure(text)

    if clf.block_entry or clf.severity <= -40 or clf.category in {
        "audit_rejection",
        "embezzlement",
        "delisting",
        "bankruptcy",
        "trading_halt",
        "capital_reduction",
        "unfaithful_disclosure",
        "rights_issue",
        "dilutive_bond",
    }:
        # warn 이상 자본·위험은 HARD 또는 CAPITAL로 분리
        if clf.category in {
            "rights_issue",
            "dilutive_bond",
            "capital_reduction",
            "treasury_acquire",
            "free_share",
        }:
            return KIND_CAPITAL
        if clf.severity <= -40 or clf.block_entry:
            if clf.category in {"rights_issue", "dilutive_bond", "capital_reduction"}:
                return KIND_CAPITAL
            return KIND_HARD

    if _is_routine(text):
        return KIND_ROUTINE

    if any(m in text for m in _EARNINGS_MARKERS):
        return KIND_EARNINGS

    if clf.category in {"major_contract"} or any(m in text for m in _CATALYST_MARKERS):
        return KIND_CATALYST

    if clf.category in {"ownership_change"} or any(m in text for m in _OWNERSHIP_MARKERS):
        # D002 루틴은 위에서 걸렀다. 대량보유·최대주주 변동만 OWNERSHIP.
        if "임원ㆍ주요주주특정증권등소유상황" in text or "임원·주요주주특정증권등소유상황" in text:
            return KIND_ROUTINE
        return KIND_OWNERSHIP

    if any(m in text for m in _CAPITAL_EXTRA_MARKERS) or clf.category in {
        "treasury_acquire",
        "free_share",
    }:
        return KIND_CAPITAL

    if any(m in text for m in _OPS_MARKERS):
        return KIND_OPS

    if clf.category in {"inquiry", "litigation"}:
        return KIND_OPS

    return KIND_OTHER


def build_summary_line(
    title: str,
    *,
    kind: str,
    classification: DisclosureClassification,
    action_label: str | None,
) -> str:
    """사람이 읽는 한 줄. 표제에 있는 정보만 재배치(추정 숫자 금지)."""
    clean = _strip_prefix(title)
    paren = _paren_payload(clean)
    cat_label = CATEGORY_LABEL_KO.get(classification.category, "")

    def _cat_base(fallback: str) -> str:
        if classification.category in {"", "neutral", "reversed"}:
            return fallback
        return cat_label or fallback

    if kind == KIND_HARD:
        return f"{_cat_base('위험 공시')} — {clean[:80]}"

    if kind == KIND_CAPITAL:
        return f"{_cat_base('자본·희석 이벤트')} — {clean[:80]}"

    if kind == KIND_CATALYST:
        if paren:
            head = action_label or "재료"
            body = paren if len(paren) <= 100 else paren[:97] + "…"
            return f"{head}: {body}"
        if action_label:
            return f"{action_label} — {clean[:90]}"
        return f"촉매 공시 — {clean[:90]}"

    if kind == KIND_EARNINGS:
        return f"실적 관련 공시 — {clean[:90]}"

    if kind == KIND_OWNERSHIP:
        return f"지분·지배구조 변동 — {clean[:90]}"

    if kind == KIND_OPS:
        return f"운영·리스크 공시 — {clean[:90]}"

    if kind == KIND_ROUTINE:
        return f"정례 보고(요약 비대상) — {clean[:60]}"

    return clean[:120]


def enrich_disclosure_title(
    title: str,
    *,
    sector: str | None = None,
    classification: DisclosureClassification | None = None,
) -> EnrichedDisclosure:
    """표제 1건 전체 정규화."""
    text = (title or "").strip()
    clf = classification if classification is not None else classify_disclosure(text)
    kind = classify_disclosure_kind(text, clf)
    action, action_label = _detect_action(text)
    summary = build_summary_line(
        text, kind=kind, classification=clf, action_label=action_label
    )
    focus = resolve_sector_focus(sector)
    why_map = _FOCUS_KIND_WHY.get(focus, _FOCUS_KIND_WHY[FOCUS_GENERAL])
    why = why_map.get(kind)

    items: list[str] = [
        f"kind:{kind}",
        f"cat:{clf.category}",
        f"focus:{focus}",
    ]
    if action:
        items.append(f"action:{action}")
    if action_label:
        items.append(f"action_ko:{action_label}")
    if why:
        items.append(f"why:{why}")
    if clf.matched_keyword:
        items.append(f"kw:{clf.matched_keyword}")
    # filing_items 유일성·공백 금지 계약
    uniq: list[str] = []
    seen: set[str] = set()
    for item in items:
        token = item.strip()
        if not token or token in seen:
            continue
        seen.add(token)
        uniq.append(token)

    return EnrichedDisclosure(
        kind=kind,
        category=clf.category,
        severity=clf.severity,
        risk_level=_risk_level(clf.severity),
        summary_line=summary,
        action=action,
        action_label=action_label,
        filing_items=tuple(uniq),
        kind_label=KIND_LABEL_KO.get(kind, kind),
        category_label=CATEGORY_LABEL_KO.get(clf.category, clf.category),
        why_for_sector=why,
    )


def sector_priority_score(
    kind: str,
    *,
    sector: str | None,
    action: str | None = None,
    category: str = "neutral",
) -> int:
    """요약·주목 정렬용 점수(클수록 상위)."""
    focus = resolve_sector_focus(sector)
    weights = _FOCUS_KIND_WEIGHT.get(focus, _FOCUS_KIND_WEIGHT[FOCUS_GENERAL])
    score = weights.get(kind, 0)
    # 포커스 정합 가산
    if (
        focus == FOCUS_BIO
        and kind == KIND_CATALYST
        and action in {"APPLY", "APPROVE", "WITHDRAW", "TERMINATE", "EXPIRE", "AMEND"}
    ):
        score += 50  # HARD(1100) 아래 유지
    if focus in {FOCUS_INDUSTRIAL, FOCUS_TECH} and category == "major_contract":
        score += 60
    if focus == FOCUS_FINANCE and kind == KIND_OWNERSHIP:
        score += 40
    if action in {"WITHDRAW", "TERMINATE", "EXPIRE", "CANCEL"}:
        score += 30  # 악재성 촉매는 더 잘 보이게
    return score


def sort_enriched_key(
    *,
    kind: str,
    filed_at: str,
    sector: str | None,
    action: str | None,
    category: str,
    receipt_no: str,
) -> tuple:
    """정렬 키: 섹터점수 desc, kind 기본 순위, 날짜 desc, receipt."""
    score = sector_priority_score(
        kind, sector=sector, action=action, category=category
    )
    kind_rank = KIND_ORDER.index(kind) if kind in KIND_ORDER else 50
    return (-score, kind_rank, filed_at, receipt_no)


def dart_viewer_url(receipt_no: str) -> str:
    return f"https://dart.fss.or.kr/dsaf001/main.do?rcpNo={receipt_no}"


def select_summary_highlights(
    rows: list[EnrichedDisclosure],
    *,
    sector: str | None,
    limit: int = 5,
    exclude_routine: bool = True,
) -> list[EnrichedDisclosure]:
    """요약 탭용: 섹터 가중 상위 N (루틴 제외 기본)."""
    pool = [r for r in rows if not (exclude_routine and r.kind == KIND_ROUTINE)]
    pool.sort(
        key=lambda r: (
            -sector_priority_score(
                r.kind, sector=sector, action=r.action, category=r.category
            ),
            KIND_ORDER.index(r.kind) if r.kind in KIND_ORDER else 50,
        )
    )
    return pool[: max(0, limit)]


__all__ = [
    "CATEGORY_LABEL_KO",
    "FOCUS_LABEL_KO",
    "KIND_CAPITAL",
    "KIND_CATALYST",
    "KIND_EARNINGS",
    "KIND_HARD",
    "KIND_LABEL_KO",
    "KIND_OPS",
    "KIND_ORDER",
    "KIND_OTHER",
    "KIND_OWNERSHIP",
    "KIND_ROUTINE",
    "EnrichedDisclosure",
    "build_summary_line",
    "classify_disclosure_kind",
    "dart_viewer_url",
    "enrich_disclosure_title",
    "resolve_sector_focus",
    "sector_priority_score",
    "select_summary_highlights",
    "sort_enriched_key",
]
