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

from trade.observe.market_context.theme_cluster import tokenize_title


@dataclass(frozen=True)
class NewsArticleRow:
    """API 파싱 결과 단일 기사. pub_date는 반드시 tz-aware. title = 표제(유형 조분류·측정 채널, 기본 빈값)."""
    pub_date: datetime
    title: str = ""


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
