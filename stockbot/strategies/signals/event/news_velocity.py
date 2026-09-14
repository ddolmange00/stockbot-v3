"""뉴스 velocity 시그널 — 순수 로직(데이터소스 무관).

Naver News Search API(공식 REST, 무료 25k/일) 기사 건수에서 시간당 velocity를 산출.
soft 태그(NEWS_VELOCITY_SURGE)만 부착 — family_scores 비움 = 랭킹 무영향(§6.7).
예측력 가중 배선은 prior-first(이론 prior→shadow 조정)로 진행.

학술 근거(Ding-Simonoff 2012): 검색량↑ = 실적발표 반응 강화 + PEAD 약화(이벤트 주변).
일반 방향성 알파 미확인 → soft 태그 한정 + forward verdict 필수.
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from datetime import datetime, timedelta

from stockbot.market_data.market_context.theme_cluster import tokenize_title


@dataclass(frozen=True)
class NewsArticleRow:
    """API 파싱 결과 단일 기사. pub_date는 반드시 tz-aware. title = 표제(유형 조분류·측정 채널, 기본 빈값)."""
    pub_date: datetime
    title: str = ""
    # 원문 URL(originallink) — 섹션 판별용(2026-07-18). NAVER 검색 API 는 섹션/카테고리 메타를
    # 주지 않으므로(items 키 = title/originallink/link/description/pubDate·probe 실측) 원문
    # 도메인/경로가 유일한 섹션 신호다. 스포츠(sports.*·/sports/)·연예 기사 판별의 실측 축.
    # 기본 "" = 구 경로/미보존(하위호환).
    url: str = ""


@dataclass(frozen=True)
class NewsVelocityParams:
    """임계값 config — 매직넘버 금지(§6.7). V3 출발점, calibration 대상."""
    window_hours: float = 3.0      # 기사 카운트 윈도우(시간)
    surge_threshold: float = 5.0   # 이상 시 surge = True (기사/시간)


@dataclass(frozen=True)
class NewsVelocitySignal:
    velocity_per_hour: float   # window 내 기사/시간
    articles_in_window: int    # window 내 기사 수
    qualifies: bool            # velocity >= surge_threshold
    # window 내 최신 기사 시각(catalyst age 산출용·tz-aware) + 그 표제(유형 조분류용). surge 자격과
    # 분리 — fresh 기사만 있어도(surge 미달) catalyst 인프라가 이 둘로 age/유형을 스탬프한다.
    latest_pub_date: datetime | None = None
    latest_title: str | None = None


# ── 촉매 유형 조분류 (측정 전용·랭킹 무영향) ─────────────────────────────────────────────────
# 키워드 세트 = `S07_gap_fill/research/01_manage_priors.md` §1 prior(어닝 PEAD 보유·KR 수주공시 익일
# 반전·정치테마 배제)에 근거한 MEASUREMENT 휴리스틱 — theme_cluster.DEFAULT_STOPWORDS 동형의 "작은
# honest 기본"이지 큐레이션된 알파 사전이 아니다(원칙 A: cohort 층화용·calibration 확장 대상). 유형별
# shadow cohort net-R 로 익절 프로파일 차등을 사후 측정하기 위한 provenance 축(진입/랭킹 무영향).
CATALYST_EARNINGS = "earnings"
CATALYST_ORDER_WIN = "order_win"
CATALYST_POLITICAL = "political"
CATALYST_OTHER = "other"

# 우선순위 순(중복 표제의 결정론 분류: earnings > order_win > political). 값은 tokenize_title 산출과
# 대조되는 토큰(ASCII 는 소문자·KR 은 원형). 과·오분류는 측정 채널이라 안전(진입 무관).
_CATALYST_KEYWORDS: tuple[tuple[str, frozenset[str]], ...] = (
    (CATALYST_EARNINGS, frozenset(
        {"실적", "어닝", "영업이익", "순이익", "흑자", "적자", "서프라이즈", "잠정실적", "earnings"})),
    (CATALYST_ORDER_WIN, frozenset({"수주", "공급계약", "납품", "수주계약"})),
    (CATALYST_POLITICAL, frozenset({"정치", "대선", "대통령", "총선", "테마"})),
)


# ── 관련성 필터 (W2 후속 — 신호 품질·2026-07-18 owner) ──────────────────────────────────────
# 실측(첫 news_digest): NAVER 종목명 검색이 문자열 매칭이라 무관 기사가 velocity/촉매에 혼입 —
# 카카오←축구(쿠쿠레야), 파라다이스←007 영화. 클래스 = "검색 매칭 **위치**를 안 보는 것":
# 종목명이 제목에 없는 기사는 description 부수 언급(공유문구·시황 나열)일 확률이 높다.
# 판정 = 위치 기반(키워드 블랙리스트 아님 — 엔터 종목의 연예 뉴스는 관련이라 스포츠/연예 블랙리스트는
# 역오탐. 하이브 콘서트 기사는 제목에 "하이브"가 있어 위치 기준으로 자연 통과):
#   ① 제목에 종목명 → 관련(유지)
#   ② description 에만 → 금융 문맥 키워드 있어야 유지(시황/공유문구 부수 언급 차단)
#   ③ 둘 다 없음 → 제외(검색 아티팩트)
# 한계(정직): 부분 문자열 포함이라 "카카오"가 "카카오뱅크" 기사에 매칭되는 계열사 혼동은 남는다
# (동일 그룹 뉴스 = 약한 관련이라 수용). 규칙은 prior — 필터 전/후 카운트 로그로 shadow 관측·보정.
# 튜닝(2026-07-18 실측 — 스캔 1회 desc-only 발화 히스토그램+표본, 로그 desc_kw= 관측축):
#   제거 5어 = 시황/나열 기사 상투어로 지배 실증 — "증권"(118건·언론사명/증권가 매칭: "인공위성
#   스타트업"·"해진공 공급망" 무관 표본), "상장"(158건·상장사/상장기업 상투어), "매수"/"매도"
#   (121/111건·"매수세 확산"·"외국인 매수" 시황 상투어), "인수"(55건·"월가의 야만인" 무관 실증).
#   "계약"(44건) → "공급계약" 으로 좁힘(전속/광고/선수 계약 오염 차단 — 수주 계열은 "수주" 48건이
#   별도 커버). 진성 신호어(급등 157·급락 165 등)는 나열 기사에도 많지만 "대한광통신 주가 급등"
#   같은 진성 desc-only 와 같은 단어라 제거 = 위음성 — high-recall 원칙으로 유지. 잔여 지배 모드
#   (여러 종목 나열 시황 기사)는 단어 제거로 못 잡는다(정직) — desc_kw 로그 상시 관측으로 재평가.
_FINANCIAL_CONTEXT_KEYWORDS: frozenset[str] = frozenset({
    "주가", "급등", "급락", "상한가", "하한가", "신고가", "거래량", "공시", "실적", "영업이익",
    "순이익", "매출", "수주", "공급계약", "유상증자", "무상증자", "자사주", "배당", "지분",
    "합병", "목표가", "투자의견",
})

_MARKUP_RE = None  # lazy compile (아래 _clean_text)


def _clean_text(raw: str) -> str:
    """NAVER 하이라이트(<b></b>)·HTML 엔티티 제거 — 관련성 매칭은 평문 기준."""
    global _MARKUP_RE
    import html as _html
    import re as _re

    if _MARKUP_RE is None:
        _MARKUP_RE = _re.compile(r"</?b>")
    return _html.unescape(_MARKUP_RE.sub("", raw))


# explain_relevance 의 branch 라벨(관측 로그·튜닝 증거 축 — 판정과 1:1).
RELEVANCE_TITLE = "title"                  # 제목에 종목명 → 유지
RELEVANCE_DESC_FINANCIAL = "desc_financial"  # desc 에만 + 금융 문맥 → 유지(튜닝 대상 브랜치)
RELEVANCE_DROP_DESC = "drop_desc"          # desc 에만 + 금융 문맥 무 → 제외
RELEVANCE_DROP_ENUMERATION = "drop_enumeration"  # desc 에만 + 전 등장이 나열 문맥 → 제외
RELEVANCE_DROP_NO_MENTION = "drop_no_mention"  # 어디에도 없음 → 제외
RELEVANCE_FAIL_OPEN = "fail_open"          # name 빈값 → 판정 불가·유지


# 나열 표지: 종목명 직전/직후의 가운뎃점·콤마(리스트 구분자) 또는 직후 " 등"(집합 축약).
# '와/과'는 조사 겸용("카카오와 협력" = 주체 문맥 가능)이라 제외 — 보수적 최소 집합(§7-6).
_ENUM_SEPARATORS = ("·", ",", "、")

# 계열사 부분매칭 차단(2026-07-18): "카카오" ⊂ "카카오페이" 오귀속의 클래스 = 종목명이 다른
# 실존 종목명의 **접두사**(KR 그룹명 체계 만연 — 카카오/한화/SK/LG 지주사류). 사전 없이 토큰
# 일치로 해결: name 등장 위치의 한글/영숫자 연속을 토큰으로 확장해, 토큰 == name 이거나
# name + 조사(아래 유한 집합·명사 후행 조사만)일 때만 진짜 언급으로 인정.
# "카카오페이는" → suffix "페이는" ∉ 조사 → 비매칭 · "한화에서" → "에서" ∈ 조사 → 매칭 ·
# "한화에어로스페이스" → "에어로스페이스" ∉ → 비매칭. 희귀 조사 누락 = 그 기사 1건 위음성(수용·
# 형태소 분석 없는 결정론의 정직한 한계 — 리스트는 desc_kw 류 관측으로 보정 가능).
_PARTICLE_SUFFIXES: frozenset[str] = frozenset({
    "는", "은", "이", "가", "을", "를", "의", "와", "과", "도", "만", "로", "에", "랑",
    "에서", "에게", "으로", "부터", "까지", "마저", "조차", "라며", "라는", "이라", "처럼",
})
def _is_token_char(ch: str) -> bool:
    return ("가" <= ch <= "힣") or ch.isalnum()


def _mention_indices(
    text: str, name: str, *, longer_names: tuple[str, ...] = ()
) -> list[int]:
    """``text`` 안 ``name`` 의 **토큰-일치** 등장 인덱스들(계열사 접두 확장 배제).

    등장 위치에서 좌우로 토큰 문자(한글/영숫자)를 확장 — 왼쪽 확장이 있으면 다른 단어의 꼬리
    ("신카카오"류·희귀) = 기각. 오른쪽 확장(suffix) 판정은 2모드:

    · **사전 모드**(``longer_names`` 주입 = name 으로 시작하는 타 상장사명들): 그 위치가 실존
      타 상장사명("카카오페이")의 시작이면 기각, 아니면 **인정** — 서비스명("카카오톡 먹통" =
      본체 관련 기사)과 희귀 조사가 위음성 클래스째 소멸(2026-07-18 보정의 본체). 사전 소스 =
      KRX 섹터 분류 부산물(추가 콜 0)·상장사명만 담으므로 비상장 자회사(카카오모빌리티)는
      인정 = 모회사 재료로 수용.
    · **폴백 모드**(사전 미주입 — sector fetch 실패/테스트): 종전 조사-완전-일치 규칙 유지
      (fail-soft — 사전 결손이 필터 무력화로 새지 않음).
    """
    out: list[int] = []
    start = 0
    while True:
        idx = text.find(name, start)
        if idx < 0:
            return out
        start = idx + 1
        if idx > 0 and _is_token_char(text[idx - 1]):
            continue  # 왼쪽으로 이어짐 = 다른 토큰의 일부
        end = idx + len(name)
        j = end
        while j < len(text) and _is_token_char(text[j]):
            j += 1
        suffix = text[end:j]
        if suffix:
            if longer_names:
                if any(text.startswith(ln, idx) for ln in longer_names):
                    continue  # 실존 타 상장사명(카카오페이 등)의 시작 = 비언급
            elif suffix not in _PARTICLE_SUFFIXES:
                continue  # 폴백: 조사 아니면 확장 이름으로 간주(종전 규칙)
        out.append(idx)


def _is_enumeration_mention(
    text: str, name: str, *, longer_names: tuple[str, ...] = ()
) -> bool:
    """``text`` 안 ``name`` 의 **모든 토큰-일치 등장**이 나열 문맥인가(주체 문맥 1회면 False).

    나열 시황 기사 판별(2026-07-18 잔여 지배 모드): "삼성전자·카카오 등 대형주 일제 급락" 류
    기사가 진성어(급락) 경유로 desc-only 를 통과해 velocity 를 시장 전체 뉴스량으로 오염시켰다.
    등장 집합 = _mention_indices(계열사 접두 확장은 애초에 등장이 아님). 등장 0회 → False
    (판별 대상 아님 — caller 가 언급 유무를 먼저 확인).
    """
    indices = _mention_indices(text, name, longer_names=longer_names)
    if not indices:
        return False
    for idx in indices:
        before = text[idx - 1] if idx > 0 else ""
        after = text[idx + len(name):]
        enum_before = before in _ENUM_SEPARATORS
        enum_after = after.startswith(_ENUM_SEPARATORS) or after.startswith(" 등")
        if not (enum_before or enum_after):
            return False  # 주체 문맥 등장 → 나열 기사 아님
    return True


def explain_relevance(
    name: str, title: str, description: str = "",
    *, longer_names: tuple[str, ...] = (),
) -> tuple[bool, str, str | None]:
    """관련성 판정 + 근거(branch·발화 키워드) — 순수·결정론. 판정 로직의 단일 소스.

    반환 = (관련 여부, branch 라벨, desc_financial 일 때 첫 발화 키워드). 키워드는 desc-only
    게이트의 **튜닝 증거 축**(2026-07-18 quant MINOR: 광의어 과대 — 어떤 단어가 실제로 무엇을
    통과시키는지 실측해야 자를 수 있다). is_relevant_article 는 이 함수의 bool 투영.
    """
    name = (name or "").strip()
    if not name:
        return True, RELEVANCE_FAIL_OPEN, None
    title_c = _clean_text(title or "")
    if _mention_indices(title_c, name, longer_names=longer_names):
        return True, RELEVANCE_TITLE, None
    desc_c = _clean_text(description or "")
    if _mention_indices(desc_c, name, longer_names=longer_names):
        # 나열 시황 판별(잔여 지배 모드): 전 등장이 리스트 구분자/" 등" 문맥이면 부수 언급 —
        # 금융 문맥(진성어 포함)이 있어도 제외. 주체 문맥 등장이 하나라도 있으면 아래로.
        if _is_enumeration_mention(desc_c, name, longer_names=longer_names):
            return False, RELEVANCE_DROP_ENUMERATION, None
        for k in sorted(_FINANCIAL_CONTEXT_KEYWORDS):  # 결정론(첫 발화 키워드 안정)
            if k in title_c or k in desc_c:
                return True, RELEVANCE_DESC_FINANCIAL, k
        return False, RELEVANCE_DROP_DESC, None
    return False, RELEVANCE_DROP_NO_MENTION, None


def is_relevant_article(
    name: str, title: str, description: str = "",
    *, longer_names: tuple[str, ...] = (),
) -> bool:
    """종목명 검색 결과 1건의 관련성 판정(순수·결정론). True = velocity/촉매/digest 에 산입.

    name 공백/빈 → True(판정 불가 = fail-open — 필터 장애가 뉴스 신호 전체를 죽이면 안 됨).
    상세 근거가 필요하면 explain_relevance(단일 소스).
    """
    return explain_relevance(name, title, description, longer_names=longer_names)[0]


def classify_catalyst_type(title: str | None) -> str | None:
    """뉴스 표제 → 촉매 유형 조분류(측정 전용). 표제 부재/토큰 0 → None(honest); 매칭 없음 → other.

    tokenize_title(theme_cluster) 재사용 = 표제 토큰화(stopword/min-len 필터)·대소문자 정규화. 우선순위
    순서로 첫 매칭 유형 반환(결정론). 이 값은 cohort 태그로만 쓰이며 랭킹·진입에 영향이 없다(원칙 G).
    """
    if not title:
        return None
    tokens = tokenize_title(title)
    if not tokens:
        return None
    for label, keywords in _CATALYST_KEYWORDS:
        if tokens & keywords:
            return label
    return CATALYST_OTHER


def extract_theme_keywords(
    articles: Sequence[NewsArticleRow],
    now: datetime,
    params: NewsVelocityParams | None = None,
) -> set[str]:
    """Fresh, look-ahead-safe theme keyword set for one symbol (A1 theme clustering input).

    Windows ``cutoff < pub_date <= now`` (tz-aware only; same bounds as compute_news_velocity —
    future-dated titles excluded for look-ahead safety, stale titles outside the window excluded) and tokenizes each
    in-window title via ``tokenize_title`` (stopword/min-len filter, ASCII lowercased). The caller
    (scan_orchestrator) unions these per-symbol sets into ``symbol_keywords`` for ``detect_theme_clusters``.
    Empty/degenerate input → empty set (honest omit). now must be tz-aware.
    """
    if now.tzinfo is None:
        raise ValueError("now must be tz-aware")
    if params is None:
        params = NewsVelocityParams()
    if params.window_hours <= 0:
        raise ValueError("window_hours must be > 0")
    cutoff = now - timedelta(hours=params.window_hours)
    keywords: set[str] = set()
    for a in articles:
        if a.pub_date.tzinfo is None or not (cutoff < a.pub_date <= now):
            continue
        keywords |= tokenize_title(a.title)
    return keywords


def compute_news_velocity(
    articles: Sequence[NewsArticleRow],
    now: datetime,
    params: NewsVelocityParams | None = None,
) -> NewsVelocitySignal:
    """최신순(newest-first) 기사 목록으로 window 내 velocity 계산.

    now는 tz-aware 필수. pub_date tz-naive 기사는 skip(honest).
    window ``cutoff < pub_date <= now`` — window_hours 바깥(오래된) 기사와 now 초과(시계 왜곡·미래 표제)
    기사는 제외(look-ahead-safe · extract_theme_keywords 와 동일 상한). 라이브(wall-clock now)에선 미래
    표제가 존재하지 않아 상한은 거동 불변, replay(as-of now)에서만 미래 표제 계상을 차단한다.
    """
    if now.tzinfo is None:
        raise ValueError("now must be tz-aware")
    if params is None:
        params = NewsVelocityParams()
    if params.window_hours <= 0:
        raise ValueError("window_hours must be > 0")

    cutoff = now - timedelta(hours=params.window_hours)
    in_window = [
        a for a in articles
        if a.pub_date.tzinfo is not None and cutoff < a.pub_date <= now
    ]

    count = len(in_window)
    velocity = count / params.window_hours
    # window 내 최신 기사(catalyst age·표제 산출). newest-first 입력이라도 max로 결정론 확정.
    latest = max(in_window, key=lambda a: a.pub_date) if in_window else None
    return NewsVelocitySignal(
        velocity_per_hour=velocity,
        articles_in_window=count,
        qualifies=velocity >= params.surge_threshold,
        latest_pub_date=latest.pub_date if latest is not None else None,
        latest_title=(latest.title or None) if latest is not None else None,
    )
