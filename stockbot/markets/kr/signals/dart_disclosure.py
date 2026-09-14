"""DART 공시 severity 분류 — 부정공시 hard-risk 필터 (T6/AB-0004, 순수).

V2 `data/providers/dart_api.classify_filing` + `_DART_SEVERITY_CATEGORIES`를 포팅. DART 공시 1건의
표제(report_nm)를 severity(-100~+100)로 분류 → 가장 심각한 부정공시(상폐/거래정지/횡령/감사거절/부도)는
**hard 차단**(거래불가 객관사실, stock_status와 동류 hard 필터 — soft sentiment 아님). 강한 학술 backing:
Kothari-Lys(1996) 감사거절 후 1년 -30% · Karpoff-Lott(1993) 횡령/배임 -38% · Macey-O'Hara(2010)
상폐발표 D+1 -50%.

키워드 테이블(`_SEVERITY_CATEGORIES`)은 stable DART 공시명 기반 = V2 검증 production 매칭(추정 아님,
원칙 A). 임계값(block ≤-70 / warn ≤-40)만 config로 분리(매직넘버 금지). 라이브 fetch(corp_code 매핑 +
공시검색 API)는 network-gated 후속 슬라이스 — 이 모듈은 순수 분류만(parser/signal 분리, 원칙 D).

순수·외부의존0. 입력=공시 표제 문자열. 차단=block_entry(가장 부정 severity ≤ block_threshold).
"""
from __future__ import annotations

from dataclasses import dataclass, field
from datetime import datetime

from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

# 부정 공시를 **중화**하는 KR 공시명 polarity 역전어(Codex MAJOR): "거래정지 해제"(halt LIFTED=호재)가
# "거래정지" 부분매칭으로 hard-block되는 false-positive 방지. 해제/해소/철회/취소/거래재개 포함 시
# 음수 severity → neutral(하드필터의 잘못된 배제 회피 = 안전 방향, scanner는 high-recall).
#
# ⚠️ "정정"(correction)은 역전어가 **아니다**(Codex 2차, 2026-06-08): "[기재정정]주요사항보고서(횡령ㆍ배임
# 혐의발생)"처럼 부정 사건의 정정공시는 사건 자체를 되돌리지 않는다(정정=수치/오기 수정). 진입 hard-filter는
# 정정 여부와 무관하게 살아있는 상폐/횡령/거래정지를 차단해야 한다. V2가 정정에 reactive-cancel 했던 것은
# **보유 청산** 뉘앙스라 진입 필터로 그대로 옮기면 범주 오류. 실제 반전("정정 ... 거래정지 해제")은 "해제"/
# "거래재개"가 이미 중화한다.
_REVERSAL_TERMS: tuple[str, ...] = ("해제", "해소", "철회", "취소", "거래재개")

# 호재를 **중화**하는 negation 어(I1·2026-07-14, negative reversal 대칭). 실 report_nm 검증:
# "자기주식취득신탁계약**해지**결정"(바이백 신탁 종료=매집 끝·비호재)이 "자기주식취득" 부분매칭으로 treasury
# +30 오분류되는 것 차단. "공급계약 해지/해제"(계약 파기)·"무상증자 철회/취소"도 동류. "정정"(기재정정)은
# 부정형 아님(계약 체결 정정=여전히 체결·negative 규약과 동일) → 제외. "처분"(자기주식 처분=매도)은 "취득"
# 키워드에 매칭 안 되나 방어적 포함(진짜 "취득결정"엔 미출현 → false-중화 무위험).
_POSITIVE_REVERSAL_TERMS: tuple[str, ...] = ("해지", "해제", "철회", "취소", "처분")

# 역전어가 **절대 중화할 수 없는** 실존 위험 카테고리(Codex 종합감사 MAJOR, fail-OPEN 차단):
# any()-over-text 역전 매칭은 역전어를 부정 키워드에 묶지 않아, "횡령ㆍ배임 혐의발생 및 고소 취소"
# (고소 취소=형사고소 철회, 횡령은 그대로) / "상장폐지 관련 이의신청 취소"(이의신청 취소=상폐 가능성↑)
# 같은 표제를 라이브 상폐/횡령인데 block=False로 풀어버린다. 상폐·횡령·감사거절·부도는 표제 수준
# 역전어로 사실이 되돌려지지 않으므로 **항상 차단**(안전 하드필터=보수 차단; high-recall 스캐너는
# 회복 중인 상폐 후보 1개를 건너뛰는 비용 << 진짜 상폐 진입 비용). 거래정지(해제)·유증/감자(철회)
# 같은 **가역 이벤트**만 역전 중화 유지.
_NON_REVERSIBLE_CATEGORIES: frozenset[str] = frozenset(
    {"audit_rejection", "embezzlement", "delisting", "bankruptcy"}
)

# (category, severity, [keywords]). severity 최소값(가장 부정)이 primary. 학술 backing은 docstring.
# V2 _DART_SEVERITY_CATEGORIES 1:1 — DART 공시 표제 규칙 기반(stable, 검증 production 매칭).
_SEVERITY_CATEGORIES: tuple[tuple[str, int, tuple[str, ...]], ...] = (
    # ── BLOCK 등급 (≤ -70) ──
    ("audit_rejection", -100, (
        "감사의견 거절", "감사의견거절", "감사의견 부적정", "감사의견부적정",
        "감사의견한정", "감사의견 한정",
    )),
    ("embezzlement", -95, ("횡령", "배임", "횡령·배임", "횡령ㆍ배임")),
    ("delisting", -90, ("상장폐지", "상장 폐지", "상폐", "관리종목지정", "관리종목 지정")),
    ("bankruptcy", -90, ("부도", "회생절차", "회생개시", "파산", "기업회생")),
    ("trading_halt", -75, ("거래정지", "매매정지")),
    # ── 경고 등급 (-69 ~ -40) ──
    ("capital_reduction", -50, ("감자결정", "주식병합")),
    # 불성실공시법인 지정(예고 포함) = 공시 신뢰성 훼손. "지정 해제"(_REVERSAL_TERMS)면 중화(가역).
    # 실 report_nm 검증(2026-07 probe): "불성실공시법인지정예고".
    ("unfaithful_disclosure", -50, ("불성실공시",)),
    ("rights_issue", -40, ("유상증자결정", "유상증자")),
    # CB/BW **발행**(희석/오버행) — rights_issue 동류 자본조달. ⚠️"발행결정" suffix 로 한정(bare "전환사채"는
    # 만기전취득·재매각[=바이백, 비희석]을 오탐 → 실 report_nm 검증: "전환사채권발행결정"만 매칭). 정정(기재정정)
    # 은 사건 미반전(모듈 규약)이라 dilution 유지, 실 반전은 없음(발행 취소 시 "취소"=_REVERSAL_TERMS 중화).
    ("dilutive_bond", -40, ("전환사채권발행결정", "신주인수권부사채권발행결정")),
    # ── 참고 (-30 ~ +30) ── (분류·표시만·warn 미만이라 자동 청산 안 함 — graded conviction 축의 미래 입력)
    ("ownership_change", -30, ("주식등의대량보유", "대량보유상황보고", "최대주주변경")),
    # 조회공시(현저한시황변동) = 변동성/주목 신호·방향 불명(답변 "중요정보없음" 다수) → 참고(무자동조치).
    ("inquiry", -30, ("조회공시",)),
    # 소송/가처분 판결·결정 = 방향·규모 불명 → 참고. 실 report_nm 검증: "소송등의판결ㆍ결정".
    ("litigation", -30, ("소송등의", "가처분")),
    # ── 호재 (+) ──
    ("major_contract", 20, ("단일판매ㆍ공급계약", "단일판매·공급계약", "공급계약체결")),
    ("treasury_acquire", 30, ("자기주식취득결정", "자기주식취득", "자사주취득")),
    ("free_share", 10, ("무상증자",)),
)


@dataclass(frozen=True)
class DartSeverityParams:
    block_threshold: int = -70   # severity ≤ → 진입 hard 차단
    warn_threshold: int = -40    # severity ≤ → soft 경고(차단 미만)
    max_age_days: int = 90       # as_of 주입 시 이보다 오래된 공시는 차단서 제외(stale, Codex)

    def __post_init__(self) -> None:
        if not (self.block_threshold <= self.warn_threshold <= 0):
            raise ValueError("require block_threshold <= warn_threshold <= 0")
        if self.max_age_days < 1:
            raise ValueError("max_age_days must be >= 1")


@dataclass(frozen=True)
class DisclosureClassification:
    category: str            # "neutral" if no match; "reversed" if a negative was polarity-reversed
    severity: int            # -100 ~ +100 (음수=부정)
    matched_keyword: str
    block_entry: bool        # severity ≤ block_threshold (hard 차단)
    warn: bool               # severity ≤ warn_threshold
    reversed_polarity: bool = False  # 부정 키워드가 해제/철회/정정 등으로 중화됨(Codex)


@dataclass(frozen=True)
class DisclosureRecord:
    report_nm: str
    rcept_dt: str = ""       # YYYYMMDD (공시 접수일)
    rcept_no: str = ""       # DART 원문 접수번호(종목분석 provenance; 구 호출은 빈 값 호환)


@dataclass(frozen=True)
class DisclosureAssessment:
    """한 종목의 최근 공시 묶음 판정. block_entry=가장 부정 공시가 차단 등급."""

    block_entry: bool
    min_severity: int                 # 공시 0건이면 0(neutral)
    n_filings: int
    worst: DisclosureClassification | None = None  # 가장 부정 공시(없으면 None)
    categories: list[str] = field(default_factory=list)
    # I1(2026-07-14): 가장 **긍정** 공시(severity>0·자사주/공급계약/무상증자). 호재 소비자(스캔 양수
    # 태그·불타기 add 촉매)가 소비. worst 와 대칭 — 호재 없으면 None(negation 중화분은 severity 0 이라 제외).
    best_positive: DisclosureClassification | None = None
    max_severity: int = 0             # 가장 긍정 severity(공시 0건·호재 없으면 0)
    # 구조화 endpoint는 title feed와 별도 실패면을 가진다. PARTIAL을 CLEAR로 오인하지 않도록
    # 평가 상태와 endpoint 영수증을 assessment 자체에 보존한다(구 positional 생성자 호환을 위해 끝).
    evaluation_status: str = "COMPLETE"
    structured_sources: tuple[str, ...] = field(default_factory=tuple)
    structured_errors: tuple[str, ...] = field(default_factory=tuple)

    def __post_init__(self) -> None:
        if self.evaluation_status not in {"COMPLETE", "PARTIAL"}:
            raise ValueError("evaluation_status must be COMPLETE or PARTIAL")


def classify_disclosure(
    report_nm: str, params: DartSeverityParams | None = None
) -> DisclosureClassification:
    """공시 표제 → severity 분류. 다중 매칭 시 가장 부정(severity 최소) primary. 무매칭→neutral 0."""
    p = params or DartSeverityParams()
    text = (report_nm or "").strip()
    matches: list[tuple[str, int, str]] = []
    if text:
        for cat, sev, keywords in _SEVERITY_CATEGORIES:
            for kw in keywords:
                if kw in text:
                    matches.append((cat, sev, kw))
                    break  # 카테고리당 1매칭이면 충분
    if not matches:
        return DisclosureClassification("neutral", 0, "", False, False)
    primary_cat, primary_sev, primary_kw = min(matches, key=lambda x: x[1])
    # polarity 역전 가드(Codex MAJOR): 음수 공시가 해제/철회 등 역전어 포함 시 중화(neutral).
    # "거래정지 해제"(호재)를 trading_halt로 hard-block하는 false-positive 방지. 단 실존 위험
    # 카테고리(상폐/횡령/감사거절/부도)는 역전어로 중화 금지(_NON_REVERSIBLE_CATEGORIES, fail-OPEN 차단).
    if (primary_sev < 0
            and primary_cat not in _NON_REVERSIBLE_CATEGORIES
            and any(rt in text for rt in _REVERSAL_TERMS)):
        return DisclosureClassification(
            category="reversed", severity=0, matched_keyword=primary_kw,
            block_entry=False, warn=False, reversed_polarity=True,
        )
    # 호재 negation 가드(I1): 양수 primary(=양성 키워드만 매칭)에 부정형(해지/처분 등) 포함 시 중화.
    # primary_sev>0 은 매칭이 전부 양성일 때만(min 이 음수를 우선하므로) → "자기주식취득신탁계약해지결정"
    # 처럼 매집 종료를 +30 호재로 오각인하는 것 차단(neutral).
    if primary_sev > 0 and any(pt in text for pt in _POSITIVE_REVERSAL_TERMS):
        return DisclosureClassification(
            category="reversed", severity=0, matched_keyword=primary_kw,
            block_entry=False, warn=False, reversed_polarity=True,
        )
    return DisclosureClassification(
        category=primary_cat,
        severity=primary_sev,
        matched_keyword=primary_kw,
        block_entry=primary_sev <= p.block_threshold,
        warn=primary_sev <= p.warn_threshold,
    )


def _within_age(rcept_dt: str, as_of: str, max_age_days: int) -> bool:
    """rcept_dt(YYYYMMDD)가 as_of 기준 max_age_days 이내인가. 파싱불가→True(보수적 유지)."""
    try:
        d = datetime.strptime(rcept_dt.strip(), "%Y%m%d").date()
        a = datetime.strptime(as_of.strip(), "%Y%m%d").date()
    except (ValueError, AttributeError):
        return True  # 날짜 불명 → 유지(차단 후보로 남김, fetcher가 window 보장 가정)
    return 0 <= (a - d).days <= max_age_days


def assess_recent_disclosures(
    records: list[DisclosureRecord],
    params: DartSeverityParams | None = None,
    *,
    as_of: str | None = None,
) -> DisclosureAssessment:
    """최근 공시 list → 종목 판정. 가장 부정 공시 기준 block_entry. 0건→neutral(차단 안 함).

    recency 방어선(Codex): ``as_of``(YYYYMMDD) 주입 시 ``max_age_days`` 초과 stale 공시는 제외
    (6개월 전 상폐 키워드가 오늘 hard-block하는 것 방지). 미주입 시 fetcher가 window-filter했다고 가정.
    ⚠️ as_of 미주입(None) 상태로 block_entry가 나오면 recency가 강제되지 않은 것이라 stale 차단
    위험이 있다 → loud WARNING(Codex 종합감사 MINOR: 라이브 경로는 항상 as_of 주입이라 안전하나,
    미래 호출자가 조용히 stale hard-block 받지 않게 표면화). block 경로는 as_of 주입이 계약.
    """
    p = params or DartSeverityParams()
    if as_of is not None:
        records = [r for r in records if _within_age(r.rcept_dt, as_of, p.max_age_days)]
    if not records:
        return DisclosureAssessment(block_entry=False, min_severity=0, n_filings=0)
    classified = [classify_disclosure(r.report_nm, p) for r in records]
    worst = min(classified, key=lambda c: c.severity)
    best = max(classified, key=lambda c: c.severity)  # 가장 긍정(호재)
    cats = sorted({c.category for c in classified if c.category != "neutral"})
    if as_of is None and worst.block_entry:
        log.warning(
            "disclosure_block_without_recency",
            extra={"category": worst.category, "severity": worst.severity,
                   "note": "as_of not provided — max_age_days recency unenforced; "
                           "block may be on a stale disclosure (pass as_of=YYYYMMDD)"},
        )
    return DisclosureAssessment(
        block_entry=worst.block_entry,
        min_severity=worst.severity,
        n_filings=len(records),
        worst=worst if worst.severity < 0 else None,
        categories=cats,
        best_positive=best if best.severity > 0 else None,
        max_severity=best.severity if best.severity > 0 else 0,
    )
