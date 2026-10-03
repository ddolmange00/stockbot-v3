"""DAT-0 요구 입력표 — "플레이북×지표가 무엇을 먹고 사는가"를 코드로 둔 단일 표.

`PLAN.md` BP-2(데이터 수집 완결)의 완성 기준은 "요구 입력 전축 생산자·신선도·채움률 100%"다.
그 기준을 사람이 문서로 세는 한 표기와 상태가 갈린다(원칙 §1-6 표기 ≠ 상태). 그래서 요구 입력을
**코드 계약**으로 두고, 채움률 측정기(:mod:`stockbot.learning.measurement.data_completeness`)가
같은 표를 읽어 일자별 실산출물과 대조한다.

## 이 표가 담는 것

축 1개 = 판단에 실제로 들어가는 **입력 사실 1개**다. 각 축은 다음을 선언한다.

* ``stage`` — 어느 단계가 이 사실을 먹는가(scan → score → scenario → entry → manage).
* ``producer`` — 그 사실을 만드는 **실재 코드 지점**(``module:함수`` 또는 ``module:Class.method``).
  ``None`` = **생산자 부재**(그 사실을 만드는 코드가 이 저장소에 없다). 발명 금지: 존재하지 않는
  경로를 적으면 :mod:`tests.unit.test_data_requirements` 가 importlib 해석에 실패해 red 가 된다.
* ``consumers`` — 그 사실을 읽는 지점(빈 tuple 금지 — 아무도 안 읽는 데이터는 요구 입력이 아니다).
* ``freshness`` — 신선도 규칙. **새 임계를 만들지 않고** 각 소스의 현행 규칙 어휘만 쓴다.
* ``source`` — 1차 출처(KIS·KRX 아카이브·yfinance·DART·ECOS·SEC·Naver·인박스·파생).
* ``market`` — KR / US / both.
* ``evidence`` — 채움률을 **어디서 세는가**. 관측 아티팩트에 그 축을 기록하는 자리가 없으면
  :data:`EV_NONE` 이고, 측정기는 그것을 0% 로 강등하지 않고 ``absent_imprint``(측정 불가)로 낸다.
  "생산자가 없다"·"데이터가 없다"·"각인 자리가 없다"는 서로 다른 사실이다(원칙 D).

## 이 표가 담지 않는 것

임계·가중·판정식은 담지 않는다. 그것들은 각 생산자 모듈이 소유하고, 여기는 **무엇이 있어야 하나**
만 센다. 값 규칙을 여기 복제하면 SSOT 가 둘이 된다.
"""
from __future__ import annotations

import importlib
from collections.abc import Iterator
from dataclasses import dataclass

# ── 단계 어휘 ────────────────────────────────────────────────────────────────────────────
STAGE_SCAN = "scan"
STAGE_SCORE = "score"
STAGE_SCENARIO = "scenario"
STAGE_ENTRY = "entry"
STAGE_MANAGE = "manage"
STAGES: tuple[str, ...] = (STAGE_SCAN, STAGE_SCORE, STAGE_SCENARIO, STAGE_ENTRY, STAGE_MANAGE)

# ── 1차 출처 어휘 ────────────────────────────────────────────────────────────────────────
SOURCE_KIS = "KIS"
SOURCE_KRX_ARCHIVE = "pykrx archive"
SOURCE_YFINANCE = "yfinance"
SOURCE_DART = "DART"
SOURCE_ECOS = "ECOS"
SOURCE_SEC = "SEC"
SOURCE_NAVER = "Naver"
SOURCE_INBOX = "inbox"
SOURCE_DERIVED = "derived"
SOURCES: frozenset[str] = frozenset({
    SOURCE_KIS, SOURCE_KRX_ARCHIVE, SOURCE_YFINANCE, SOURCE_DART, SOURCE_ECOS,
    SOURCE_SEC, SOURCE_NAVER, SOURCE_INBOX, SOURCE_DERIVED,
})

# ── 신선도 규칙 어휘 (전부 현행 코드 규칙 이름 — 새 임계 도입 0) ───────────────────────────
#: 최신 **완료 세션** 일봉과 정확히 일치해야 한다(``market_data.gates.data_quality_gate._is_stale``).
FRESH_COMPLETED_SESSION = "completed_session_exact"
#: 완료된 분봉만(``get_completed_bars``) — 진행 중 봉은 쓰지 않는다.
FRESH_COMPLETED_MINUTE = "completed_minute_bar"
#: 러너 틱 스냅샷 나이 상한(구 shadow 러너 ``_max_snapshot_age_sec`` 규칙 — 그 러너는 STR-25 삭제).
FRESH_TICK_SNAPSHOT = "tick_snapshot_age"
#: 하루 1회 산출(스캔 슬롯·EOD 배치).
FRESH_DAILY_ONCE = "daily_once"
#: 이벤트 발생 시(공시·뉴스 폴). 신선도 판정은 각 소비자의 age 상한이 소유한다.
FRESH_EVENT = "event_driven"
#: 월 경계 재교정(``scripts/measure_kr_liquidity_floor.py``).
FRESH_MONTHLY = "monthly_recalibration"
#: 진입 시점 동결(look-ahead-safe provenance) — 이후 갱신하지 않는 것이 정상이다.
FRESH_FROZEN_AT_ENTRY = "frozen_at_entry"
FRESHNESS_RULES: frozenset[str] = frozenset({
    FRESH_COMPLETED_SESSION, FRESH_COMPLETED_MINUTE, FRESH_TICK_SNAPSHOT, FRESH_DAILY_ONCE,
    FRESH_EVENT, FRESH_MONTHLY, FRESH_FROZEN_AT_ENTRY,
})

# ── 채움 증거 종류 ───────────────────────────────────────────────────────────────────────
#: 후보 레코드 최상위 필드가 유한/비어있지 않다.
EV_CANDIDATE_FIELD = "candidate_field"
#: 후보 ``key_levels`` 의 키가 유한하다.
EV_KEY_LEVEL = "key_level"
#: 후보 ``engine_votes`` 에 이 prefix 로 시작하는 태그가 있다 = **검출 층이 돌았다**
#: (``*_DETECTED`` 든 ``*_EVALUATED_FALSE`` 든 관측이 있었다는 사실이다).
EV_VOTE_PREFIX = "vote_prefix"
#: 후보 ``score_breakdown.axes[]`` 의 그 축 상태가 ``scored`` 다.
EV_SCORE_AXIS = "score_axis"
#: 후보 파일 **헤더**(파일당 1회) 필드.
EV_SCAN_HEADER = "scan_header"
#: 후보 ``scenario_match_set.outcomes[]`` 필드.
EV_MATCH_OUTCOME = "match_outcome"
#: 거래 원장 ``MANAGE_DECISION`` payload 의 점 경로.
EV_MANAGE_PAYLOAD = "manage_payload"
#: 관측 아티팩트에 이 축을 기록하는 자리가 **없다** → 채움률 측정 불가(0% 아님).
EV_NONE = "none"
EVIDENCE_KINDS: frozenset[str] = frozenset({
    EV_CANDIDATE_FIELD, EV_KEY_LEVEL, EV_VOTE_PREFIX, EV_SCORE_AXIS, EV_SCAN_HEADER,
    EV_MATCH_OUTCOME, EV_MANAGE_PAYLOAD, EV_NONE,
})


@dataclass(frozen=True)
class Evidence:
    """이 축의 채움을 어디서 세는가. ``keys`` = 그 자리의 이름들(하나라도 차면 filled)."""

    kind: str
    keys: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        if self.kind not in EVIDENCE_KINDS:
            raise ValueError(f"Evidence: unknown kind {self.kind!r}")
        if self.kind == EV_NONE:
            if self.keys:
                raise ValueError("Evidence(EV_NONE) must not carry keys")
        elif not self.keys:
            raise ValueError(f"Evidence({self.kind}) requires at least one key")


@dataclass(frozen=True)
class DataAxis:
    """요구 입력 1축."""

    id: str
    stage: str
    producer: str | None
    consumers: tuple[str, ...]
    freshness: str
    source: str
    market: str
    evidence: Evidence
    note: str = ""
    #: 생산자가 **값을 못 내도 키는 항상 직렬화되는** 자리인가(``CandidateItem.to_dict`` 의
    #: 무조건 블록 = symbol·rank·context_score·candidate_types·allowed_playbooks·key_levels·
    #: activation_required·risk_flags·engine_votes). 이런 축의 100% 채움률은 "늘 채워진다"가
    #: 아니라 "키가 늘 있다"는 뜻이라, 표시하지 않으면 총계가 완결성을 과대평가한다(원칙 §1-6).
    always_present: bool = False

    def __post_init__(self) -> None:
        if not self.id.strip():
            raise ValueError("DataAxis.id must be non-empty")
        if self.stage not in STAGES:
            raise ValueError(f"DataAxis {self.id}: unknown stage {self.stage!r}")
        if self.source not in SOURCES:
            raise ValueError(f"DataAxis {self.id}: unknown source {self.source!r}")
        if self.freshness not in FRESHNESS_RULES:
            raise ValueError(f"DataAxis {self.id}: unknown freshness {self.freshness!r}")
        if self.market not in {"KR", "US", "both"}:
            raise ValueError(f"DataAxis {self.id}: unknown market {self.market!r}")
        if not self.consumers:
            raise ValueError(f"DataAxis {self.id}: consumers must be non-empty")
        if self.producer is None and self.evidence.kind != EV_NONE and not self.note:
            raise ValueError(f"DataAxis {self.id}: producer=None requires a note (왜 없는가)")

    @property
    def has_producer(self) -> bool:
        return self.producer is not None

    def to_dict(self) -> dict[str, object]:
        return {
            "id": self.id,
            "stage": self.stage,
            "producer": self.producer,
            "consumers": list(self.consumers),
            "freshness": self.freshness,
            "source": self.source,
            "market": self.market,
            "evidence": {"kind": self.evidence.kind, "keys": list(self.evidence.keys)},
            "always_present": self.always_present,
            "note": self.note,
        }


def score_axis_id(axis_name: str) -> str:
    """``playbook_score`` 축 이름 → 이 표의 축 id(단계 접두사로 전역 유일성 확보)."""
    return f"{STAGE_SCORE}.{axis_name}"


_SCAN: tuple[DataAxis, ...] = (
    DataAxis(
        "scan.universe_daily_bars", STAGE_SCAN,
        "stockbot.markets.kr.sources.krx_bar_provider:KrxBarProvider.get_universe_bars",
        ("stockbot.app.scan.scan_orchestrator:run_scan",),
        FRESH_COMPLETED_SESSION, SOURCE_KRX_ARCHIVE, "KR",
        Evidence(EV_CANDIDATE_FIELD, ("capture_price", "capture_volume")),
        "완료 일봉 ≥21봉이 없으면 종목 자체가 유니버스에서 빠진다(honest None).",
    ),
    DataAxis(
        "scan.market_cap", STAGE_SCAN,
        "stockbot.markets.kr.sources.krx_universe:fetch_universe",
        ("stockbot.markets.kr.gates.universe_filter:filter_universe",),
        FRESH_DAILY_ONCE, SOURCE_KIS, "KR",
        Evidence(EV_CANDIDATE_FIELD, ("market_cap_krw",)),
    ),
    DataAxis(
        "scan.turnover", STAGE_SCAN,
        "stockbot.markets.kr.sources.krx_universe:fetch_universe",
        ("stockbot.markets.kr.gates.universe_filter:filter_universe",),
        FRESH_COMPLETED_SESSION, SOURCE_KRX_ARCHIVE, "KR",
        Evidence(EV_NONE),
        "공식 ACC_TRDVAL 은 게이트 통과 후 후보 레코드에 각인되지 않는다(필터 내부 소비).",
    ),
    DataAxis(
        "scan.liquidity_floor", STAGE_SCAN,
        "stockbot.markets.kr.sources.krx_universe:LiquidityFloor",
        ("stockbot.markets.kr.gates.universe_filter:filter_universe",),
        FRESH_MONTHLY, SOURCE_KRX_ARCHIVE, "KR",
        Evidence(EV_NONE),
        "원장(data/state/kr_liquidity_floor.json) 은 스캔 전역 1값이라 후보별 각인이 없다.",
    ),
    DataAxis(
        "scan.data_quality_verdict", STAGE_SCAN,
        "stockbot.market_data.gates.data_quality_gate:check_quality",
        ("stockbot.app.scan.candidate_writer:write_candidate_file",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_SCAN_HEADER, ("data_quality.status",)),
    ),
    DataAxis(
        "scan.atr_14", STAGE_SCAN,
        "stockbot.market_data.indicators.daily_indicators:wilder_atr",
        ("stockbot.strategies.signals.route.cheap_scout_runner:run_scout",
         "stockbot.structure.level_map:build_level_map"),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_CANDIDATE_FIELD, ("atr_at_scan",)),
    ),
    DataAxis(
        "scan.rvol", STAGE_SCAN,
        "stockbot.market_data.indicators.daily_indicators:avg_volume",
        ("stockbot.strategies.signals.route.cheap_scout_runner:run_scout",
         "stockbot.strategies.classify.candidate_type_classifier:classify"),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_CANDIDATE_FIELD, ("approach_facts.rvol",)),
    ),
    DataAxis(
        "scan.scout_score", STAGE_SCAN,
        "stockbot.strategies.signals.route.cheap_scout_runner:run_scout",
        ("stockbot.strategies.ranking.candidate_ranker:rank",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_CANDIDATE_FIELD, ("context_score",)),
        always_present=True,
    ),
    DataAxis(
        "scan.candidate_types", STAGE_SCAN,
        "stockbot.strategies.classify.candidate_type_classifier:classify",
        ("stockbot.strategies.matrix:resolve_entry_strategy",
         "stockbot.shared.quant.candidate_grade:compute_candidate_grade"),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_CANDIDATE_FIELD, ("candidate_types",)),
        always_present=True,
    ),
    DataAxis(
        "scan.level_map_zones", STAGE_SCAN,
        "stockbot.structure.level_map:build_level_map",
        ("stockbot.scenario.trade_plan:resolve_scenario_trigger",
         "stockbot.strategies.ranking.playbook_score:score_playbook"),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "KR",
        Evidence(EV_KEY_LEVEL, ("support_zone_lo", "resistance_zone_lo")),
    ),
    DataAxis(
        "scan.weekly_levels", STAGE_SCAN,
        "stockbot.structure.producers.weekly_levels:compute_weekly_levels",
        ("stockbot.structure.level_map:build_level_map",),
        FRESH_COMPLETED_SESSION, SOURCE_KRX_ARCHIVE, "KR",
        Evidence(EV_KEY_LEVEL, ("weekly_support", "weekly_resistance")),
    ),
    DataAxis(
        "scan.ma_levels", STAGE_SCAN,
        "stockbot.structure.producers.ma_levels:compute_ma_levels",
        ("stockbot.structure.level_map:build_level_map",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "KR",
        Evidence(EV_KEY_LEVEL, ("ma_support", "ma_resistance")),
    ),
    DataAxis(
        "scan.fibonacci_levels", STAGE_SCAN,
        "stockbot.structure.producers.fibonacci_levels:compute_fibonacci_levels",
        ("stockbot.structure.level_map:build_level_map",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "KR",
        Evidence(EV_KEY_LEVEL, ("fib_support", "fib_resistance")),
    ),
    DataAxis(
        "scan.trendline_levels", STAGE_SCAN,
        "stockbot.structure.trendline:compute_trendlines",
        ("stockbot.structure.level_map:build_level_map",
         "stockbot.strategies.ranking.candidate_ranker:rank"),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "KR",
        Evidence(EV_KEY_LEVEL, ("trendline_support", "trendline_resistance")),
    ),
    DataAxis(
        "scan.overhead_supply", STAGE_SCAN,
        "stockbot.structure.producers.overhead_supply:compute_overhead_supply",
        ("stockbot.strategies.ranking.screeners:compute_screener_cohorts",
         "stockbot.strategies.ranking.playbook_score:score_playbook"),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "KR",
        Evidence(EV_VOTE_PREFIX, ("OVERHEAD_SUPPLY_",)),
    ),
    DataAxis(
        "scan.volume_profile", STAGE_SCAN,
        "stockbot.structure.producers.overhead_supply:compute_value_area",
        ("stockbot.structure.level_map:build_level_map",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "KR",
        Evidence(EV_KEY_LEVEL, ("vp_poc", "vp_vah", "vp_val")),
    ),
    DataAxis(
        "scan.intraday_orb", STAGE_SCAN,
        "stockbot.strategies.signals.specialists.intraday_signals:compute_orb",
        ("stockbot.entry.watch.watcher:Watcher.evaluate",),
        FRESH_COMPLETED_MINUTE, SOURCE_KIS, "KR",
        Evidence(EV_KEY_LEVEL, ("orb_high", "orb_low")),
    ),
    DataAxis(
        "scan.intraday_vwap", STAGE_SCAN,
        "stockbot.strategies.signals.specialists.intraday_signals:compute_vwap",
        ("stockbot.entry.activation.conditions:VwapControl",),
        FRESH_COMPLETED_MINUTE, SOURCE_KIS, "KR",
        Evidence(EV_KEY_LEVEL, ("vwap",)),
    ),
    DataAxis(
        "scan.premarket_low", STAGE_SCAN,
        "stockbot.strategies.signals.specialists.intraday_signals:compute_premarket_low",
        ("stockbot.scenario.trade_plan:resolve_scenario_trigger",),
        FRESH_COMPLETED_MINUTE, SOURCE_KIS, "KR",
        Evidence(EV_KEY_LEVEL, ("premarket_low",)),
        "PREMARKET 프로파일에서는 분봉이 없어 0%, INTRADAY 프로파일에서는 실제로 채워진다"
        "(실측 2026-09-14 176/236 · 09-15 184/236) — '구조적으로 항상 None'(R5 §10-3·W3-1)은 "
        "현재 데이터와 어긋난다. 프로파일별 분모 분리는 미구현(현재 채움률은 두 프로파일 합산).",
    ),
    DataAxis(
        "scan.order_book_imbalance", STAGE_SCAN,
        None,
        ("stockbot.strategies.ranking.approach_router:classify_approach",),
        FRESH_TICK_SNAPSHOT, SOURCE_KIS, "KR",
        Evidence(EV_VOTE_PREFIX, ("OBI_",)),
        "|OBI| 임계 초과(BID/ASK_HEAVY)만 태그 → 채움률 = 임밸런스 발생률. 생산자(구 스캔 OBI enrich·"
        "``compute_obi``)는 STR-25 (C)에서 삭제 — 정본 = Rust ``stock_data::order_book``(수집기 ``quotes.v2`` "
        "상위 5단 잔량 합). 과거 후보의 ``OBI_*`` 태그만 남는다.",
    ),
    DataAxis(
        "scan.execution_strength", STAGE_SCAN,
        "stockbot.strategies.signals.flow_signals.execution_strength:compute_execution_strength",
        ("stockbot.strategies.ranking.approach_router:classify_approach",),
        FRESH_COMPLETED_MINUTE, SOURCE_KIS, "KR",
        Evidence(EV_VOTE_PREFIX, ("EXEC_",)),
        "강매수/강매도만 태그(EXEC_STRONG_*)하고 중립 구간은 태그가 없다 → 채움률 = 강신호 발생률.",
    ),
    DataAxis(
        "scan.close_strength", STAGE_SCAN,
        "stockbot.strategies.signals.flow_signals.close_strength:compute_close_strength",
        ("stockbot.strategies.ranking.screeners:compute_screener_cohorts",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "KR",
        Evidence(EV_VOTE_PREFIX, ("CLOSE_STRONG", "CLOSE_WEAK", "CLOSE_NEUTRAL")),
    ),
    DataAxis(
        "scan.supply_flow", STAGE_SCAN,
        "stockbot.strategies.signals.flow_signals.supply_flow:compute_supply_flow_signal",
        ("stockbot.strategies.ranking.screeners:compute_screener_cohorts",),
        FRESH_DAILY_ONCE, SOURCE_KIS, "KR",
        Evidence(EV_VOTE_PREFIX, ("SUPPLY_",)),
    ),
    DataAxis(
        "scan.short_interest", STAGE_SCAN,
        "stockbot.strategies.signals.flow_signals.short_interest:compute_short_signal",
        ("stockbot.strategies.ranking.screeners:compute_screener_cohorts",),
        FRESH_DAILY_ONCE, SOURCE_INBOX, "KR",
        Evidence(EV_VOTE_PREFIX, ("SHORT_",)),
    ),
    DataAxis(
        "scan.credit_balance", STAGE_SCAN,
        "stockbot.strategies.signals.enrich.flow:enrich_credit_balance",
        ("stockbot.strategies.ranking.candidate_ranker:rank",),
        FRESH_DAILY_ONCE, SOURCE_KIS, "KR",
        Evidence(EV_VOTE_PREFIX, ("CREDIT_",)),
        "태그 어휘가 **급감 1종**뿐이라(CREDIT_BALANCE_DROP) 채움률 = 신호 발생률이다 — "
        "'생산자가 몇 종목에서 돌았나'가 아니다.",
    ),
    DataAxis(
        "scan.foreign_member_trend", STAGE_SCAN,
        "stockbot.strategies.signals.flow_signals.foreign_member_trend:compute_foreign_member_trend",
        ("stockbot.strategies.ranking.candidate_ranker:rank",),
        FRESH_DAILY_ONCE, SOURCE_KIS, "KR",
        Evidence(EV_VOTE_PREFIX, ("FOREIGN_MEMBER_",)),
    ),
    DataAxis(
        "scan.broker_flow", STAGE_SCAN,
        "stockbot.strategies.signals.flow_signals.broker_flow:compute_broker_flow_signal",
        ("stockbot.strategies.ranking.candidate_ranker:rank",),
        FRESH_DAILY_ONCE, SOURCE_KIS, "KR",
        Evidence(EV_VOTE_PREFIX, ("FOREIGN_BROKER_",)),
        "순매수 우위일 때만 태그(FOREIGN_BROKER_NET_BUY) → 채움률 = 우위 발생률.",
    ),
    DataAxis(
        "scan.news_velocity", STAGE_SCAN,
        "stockbot.strategies.signals.event.news_velocity:compute_news_velocity",
        ("stockbot.strategies.ranking.candidate_ranker:rank",
         "stockbot.strategies.ranking.playbook_score:score_playbook"),
        FRESH_EVENT, SOURCE_NAVER, "KR",
        Evidence(EV_VOTE_PREFIX, ("NEWS_VELOCITY_",)),
        "surge 임계 초과만 태그 → 채움률 = 급증 발생률.",
    ),
    DataAxis(
        "scan.catalyst_age", STAGE_SCAN,
        "stockbot.strategies.signals.event.news_velocity:compute_news_velocity",
        ("stockbot.entry.activation.conditions:CatalystConfirm",
         "stockbot.strategies.ranking.playbook_score:score_playbook"),
        FRESH_EVENT, SOURCE_NAVER, "KR",
        Evidence(EV_KEY_LEVEL, ("catalyst_age_sec",)),
    ),
    DataAxis(
        "scan.theme_cluster", STAGE_SCAN,
        "stockbot.market_data.market_context.theme_cluster:detect_theme_clusters",
        ("stockbot.strategies.ranking.screeners:compute_screener_cohorts",),
        FRESH_DAILY_ONCE, SOURCE_NAVER, "KR",
        Evidence(EV_VOTE_PREFIX, ("THEME_",)),
        "클러스터 소속 종목만 태그 → 채움률 = 테마 소속률.",
    ),
    DataAxis(
        "scan.limit_up_distance", STAGE_SCAN,
        "stockbot.markets.kr.signals.limit_up:compute_limit_up_distance",
        ("stockbot.strategies.ranking.screeners:compute_screener_cohorts",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "KR",
        Evidence(EV_KEY_LEVEL, ("limit_up_price",)),
    ),
    DataAxis(
        "scan.market_regime", STAGE_SCAN,
        "stockbot.market_data.market_regime:compute_trend_state",
        ("stockbot.strategies.signals.route.specialist_runner:run_all_specialists",),
        FRESH_COMPLETED_SESSION, SOURCE_KIS, "KR",
        Evidence(EV_VOTE_PREFIX, ("KOSPI_REGIME_",)),
    ),
    DataAxis(
        "scan.sector_rs", STAGE_SCAN,
        "stockbot.market_data.sector_rs:compute_sector_rs_map",
        ("stockbot.strategies.ranking.screeners:compute_screener_cohorts",
         "stockbot.strategies.ranking.playbook_score:score_playbook"),
        FRESH_COMPLETED_SESSION, SOURCE_KRX_ARCHIVE, "KR",
        Evidence(EV_VOTE_PREFIX, ("SECTOR_",)),
        "LEADING/LAGGING 밴드만 태그 → 채움률 = 밴드 진입률.",
    ),
    DataAxis(
        "scan.rs_rating", STAGE_SCAN,
        "stockbot.strategies.signals.factors.rs_rating:compute_rs_ratings",
        ("stockbot.shared.quant.candidate_grade:compute_candidate_grade",
         "stockbot.strategies.ranking.playbook_score:score_playbook"),
        FRESH_COMPLETED_SESSION, SOURCE_KRX_ARCHIVE, "KR",
        Evidence(EV_VOTE_PREFIX, ("RS_LEADER", "RS_LAGGARD")),
        "상위/하위 밴드만 태그 → 채움률 = 리더·래거드 비중(랭크 산출률 아님).",
    ),
    DataAxis(
        "scan.residual_momentum", STAGE_SCAN,
        "stockbot.market_data.factor_momentum:compute_residual_momentum_map",
        ("stockbot.shared.quant.candidate_grade:compute_candidate_grade",
         "stockbot.strategies.ranking.playbook_score:score_playbook"),
        FRESH_COMPLETED_SESSION, SOURCE_KRX_ARCHIVE, "both",
        Evidence(EV_VOTE_PREFIX, ("RESIDUAL_MOMENTUM_", "COUNTER_TREND_")),
        "리더/래거드 밴드만 태그 → 채움률 = 밴드 진입률.",
    ),
    DataAxis(
        "scan.fundamentals", STAGE_SCAN,
        "stockbot.strategies.signals.enrich.fundamentals:enrich_fundamentals",
        ("stockbot.strategies.ranking.screeners:compute_screener_cohorts",),
        FRESH_DAILY_ONCE, SOURCE_DART, "KR",
        Evidence(EV_VOTE_PREFIX, ("FUND_",)),
        "Piotroski coverage 미달 종목은 태그가 없다(honest omit) → 채움률 = 재무 커버리지율. "
        "커버리지 밖 후보는 candidate_evidence.missing_capabilities=fundamentals 로 각인된다.",
    ),
    DataAxis(
        "scan.earnings_surprise", STAGE_SCAN,
        "stockbot.strategies.signals.enrich.fundamentals:enrich_fundamentals",
        ("stockbot.strategies.ranking.screeners:compute_screener_cohorts",),
        FRESH_DAILY_ONCE, SOURCE_KIS, "KR",
        Evidence(EV_VOTE_PREFIX, ("SUE_",)),
        "실 std 기반 SUE 만 태그하고 fallback proxy 는 omit 한다 → 채움률 = 실 SUE 산출률.",
    ),
    DataAxis(
        "scan.governance_events", STAGE_SCAN,
        "stockbot.strategies.signals.enrich.fundamentals:enrich_disclosure",
        ("stockbot.strategies.ranking.candidate_ranker:rank",),
        FRESH_EVENT, SOURCE_DART, "KR",
        Evidence(EV_VOTE_PREFIX, ("GOVERNANCE_",)),
        "이벤트 발생 종목만 태그된다 → 채움률 = 이벤트 발생률(생산자 가동률 아님).",
    ),
    DataAxis(
        "scan.disclosure_flags", STAGE_SCAN,
        "stockbot.strategies.signals.enrich.fundamentals:enrich_disclosure",
        ("stockbot.strategies.ranking.candidate_ranker:rank",),
        FRESH_EVENT, SOURCE_DART, "KR",
        Evidence(EV_VOTE_PREFIX, ("DISCLOSURE_",)),
        "최근 공시가 있는 종목만 태그된다 → 채움률 = 공시 보유율. 조회 실패 종목은 "
        "candidate_evidence.missing_capabilities=disclosures 로 각인된다.",
    ),
    DataAxis(
        "scan.us_daily_bars", STAGE_SCAN,
        "stockbot.markets.us.sources.yf_bar_provider:fetch_yf_daily_bars_bulk",
        ("stockbot.markets.us.sources.us_market_daily:collect_us_market_daily",),
        FRESH_COMPLETED_SESSION, SOURCE_YFINANCE, "US",
        Evidence(EV_NONE),
        "미장 표시 스캔과 후보 파일은 STR-25 S4 에서 퇴역 — 일봉은 OHLCV 원장(``us_market_daily``)으로만 "
        "남고 후보 행 각인(capture_price)은 더 없다.",
    ),
    DataAxis(
        "scan.us_universe", STAGE_SCAN,
        "stockbot.markets.us.sources.nasdaq_universe:load_nasdaq_universe",
        ("stockbot.markets.us.sources.us_market_daily:collect_us_market_daily",),
        FRESH_DAILY_ONCE, SOURCE_YFINANCE, "US",
        Evidence(EV_NONE),
        "유니버스는 일 수집(원장·시장 폭)의 모집단이라 후보별 각인이 없다.",
    ),
    DataAxis(
        "scan.us_screener_layer", STAGE_SCAN, None,
        ("stockbot.shared.quant.candidate_grade:compute_candidate_grade",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "US",
        Evidence(EV_VOTE_PREFIX, ("SCREENER_",)),
        "미장에는 검색식 층 자체가 없다 → 등급 SCREENER_HIT 축이 구조적 결측(candidate_grade:14-19).",
    ),
)

#: STR-17 채점 축 → 요구 입력표 행. ``playbook_score.AXIS_SCORERS`` 와 **같은 어휘**를 쓰고
#: 계약 테스트가 양쪽 집합의 일치를 강제한다(축을 새로 만들면 여기도 반드시 는다).
_SCORE_SPECS: tuple[tuple[str, str | None, str, str, str, str], ...] = (
    # (axis_name, producer, freshness, source, market, note)
    # market 은 전부 ``both`` 다: 채점기(``score_playbook``)와 전략 레지스트리는 **시장 중립**이고
    # KR 랭커(``candidate_ranker``)와 US 스캔(``us_scan`` — STR-25 S4 퇴역) 이 같은 스펙의 같은 축으로 채점했다
    # (실측 2026-09-15 US 후보: level_strength·money_surge·catalyst_freshness·news_velocity·
    # overhead_room 이 score_breakdown 에 실림). 어느 시장에서 그 축이 실제로 차는가는 선언이
    # 아니라 **채움률이 답할 문제**다 — 여기서 미리 KR 전용으로 접으면 US 결손이 안 보인다.
    ("level_strength", "stockbot.structure.producers.level_confluence:compute_level_confluence",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("level_distance", "stockbot.scenario.trade_plan:resolve_scenario_trigger",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("rvol", "stockbot.market_data.indicators.daily_indicators:avg_volume",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("trend", "stockbot.strategies.signals.specialists.trend_state:compute_trend_state",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("trend_template",
     "stockbot.strategies.signals.specialists.trend_template:compute_trend_template",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("leadership", "stockbot.strategies.signals.factors.rs_rating:compute_rs_ratings",
     FRESH_COMPLETED_SESSION, SOURCE_KRX_ARCHIVE, "both", ""),
    ("sector_rs", "stockbot.market_data.sector_rs:compute_sector_rs_map",
     FRESH_COMPLETED_SESSION, SOURCE_KRX_ARCHIVE, "both", ""),
    ("overhead_room",
     "stockbot.structure.producers.overhead_supply:compute_overhead_supply",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("base_structure", "stockbot.strategies.signals.specialists.vcp:detect_vcp",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("pullback_depth",
     "stockbot.strategies.signals.specialists.pullback:detect_52w_high_pullback",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("volume_dryup",
     "stockbot.strategies.signals.specialists.volume_dryup:detect_volume_dryup",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("support_state",
     "stockbot.strategies.signals.specialists.htf_support:compute_support_zone_state_tags",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("oversold_reversion",
     "stockbot.strategies.signals.specialists.connors_rsi:compute_connors_rsi",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("reversal_confirm",
     "stockbot.strategies.signals.specialists.reversal_confirmation:compute_reversal_signal",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("spring_shape",
     "stockbot.strategies.signals.specialists.wyckoff_spring:detect_wyckoff_spring",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("money_surge",
     "stockbot.strategies.signals.specialists.volume_surge:detect_volume_money_surge",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("gap_reclaim", "stockbot.strategies.signals.specialists.gapdown:detect_gapdown_reclaim",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both", ""),
    ("catalyst_freshness",
     "stockbot.strategies.signals.event.news_velocity:compute_news_velocity",
     FRESH_EVENT, SOURCE_NAVER, "both", ""),
    ("news_velocity", "stockbot.strategies.signals.event.news_velocity:compute_news_velocity",
     FRESH_EVENT, SOURCE_NAVER, "both", ""),
    ("premarket_range", None, FRESH_COMPLETED_MINUTE, SOURCE_KIS, "both",
     "S07 이 ScoreAxis(absent=True) 로 **명시 선언**한 생산자 부재 축이라 표도 그 선언을 미러한다"
     "(선언 SSOT = strategy_spec, 이원화 금지). 다만 그 선언의 근거였던 'premarket_low 가 "
     "구조적으로 항상 None'(R5 §10-3)은 실데이터와 어긋난다 — scan.premarket_low 참조. "
     "재판정은 STR-17 소관(여기서 선언을 뒤집지 않는다)."),
)

_SCORE: tuple[DataAxis, ...] = tuple(
    DataAxis(
        score_axis_id(name), STAGE_SCORE, producer,
        ("stockbot.strategies.ranking.playbook_score:score_playbook",
         "stockbot.entry.conviction:grade_entry"),
        freshness, source, market,
        Evidence(EV_SCORE_AXIS, (name,)),
        note,
    )
    for name, producer, freshness, source, market, note in _SCORE_SPECS
)

_SCENARIO: tuple[DataAxis, ...] = (
    DataAxis(
        "scenario.entry_price", STAGE_SCENARIO,
        "stockbot.scenario.trade_plan:resolve_scenario_trigger",
        ("stockbot.scenario.scenario_queue:ScenarioRecord",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_CANDIDATE_FIELD, ("scenario_entry",)),
    ),
    DataAxis(
        "scenario.stop_price", STAGE_SCENARIO,
        "stockbot.scenario.trade_plan:resolve_plan_stop_floor",
        ("stockbot.scenario.scenario_queue:ScenarioRecord",
         "stockbot.shared.quant.risk_sizer:RiskSizer.size_long"),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_CANDIDATE_FIELD, ("scenario_stop",)),
    ),
    DataAxis(
        "scenario.target_price", STAGE_SCENARIO,
        "stockbot.scenario.trade_plan:resolve_target_policy",
        ("stockbot.scenario.scenario_queue:ScenarioRecord",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_MATCH_OUTCOME, ("target",)),
    ),
    DataAxis(
        "scenario.rr", STAGE_SCENARIO,
        "stockbot.scenario.trade_plan:resolve_target_policy",
        ("stockbot.risk.portfolio_gates:rr_too_low",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_MATCH_OUTCOME, ("rr",)),
    ),
    DataAxis(
        "scenario.template_id", STAGE_SCENARIO,
        "stockbot.scenario.scenario_template:resolve_scenario_template",
        ("stockbot.scenario.scenario_queue:ScenarioRecord",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_CANDIDATE_FIELD, ("scenario_template_id",)),
    ),
    DataAxis(
        "scenario.ladder_legs", STAGE_SCENARIO,
        "stockbot.entry.tranche_plan:build_tranche_plan",
        ("stockbot.scenario.scenario_queue:ScenarioRecord",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "KR",
        Evidence(EV_CANDIDATE_FIELD, ("ladder_leg1", "ladder_leg2")),
    ),
    DataAxis(
        "scenario.invalidation", STAGE_SCENARIO,
        "stockbot.strategies.strategy_spec:resolve_strategy",
        ("stockbot.scenario.scenario_queue:ScenarioRecord",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_CANDIDATE_FIELD, ("invalidation",)),
    ),
    DataAxis(
        "scenario.match_set", STAGE_SCENARIO,
        "stockbot.strategies.matrix:resolve_entry_strategy",
        ("stockbot.analysis.company_candidate_review:review_candidate_source",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_CANDIDATE_FIELD, ("scenario_match_set.match_set_id",)),
    ),
)

_ENTRY: tuple[DataAxis, ...] = (
    DataAxis(
        "entry.activation_required", STAGE_ENTRY,
        "stockbot.strategies.strategy_spec:derive_activation_by_playbook",
        ("stockbot.entry.activation.activation_policy:ActivationPolicy",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_CANDIDATE_FIELD, ("activation_required",)),
        always_present=True,
    ),
    DataAxis(
        "entry.rvol_band", STAGE_ENTRY,
        "stockbot.entry.activation.rvol_band:RvolBandClassifier.classify",
        ("stockbot.entry.activation.conditions:build_default_conditions",),
        FRESH_TICK_SNAPSHOT, SOURCE_KIS, "KR",
        Evidence(EV_NONE),
        "밴드 판정은 data/ledger/<mode>/rvol_band_log 에 metric 값만 남고 후보·거래 축으로 각인되지 "
        "않아 축 단위 채움률을 셀 자리가 없다.",
    ),
    DataAxis(
        "entry.spread_bps", STAGE_ENTRY,
        None,
        ("stockbot.entry.activation.conditions:SpreadOk",),
        FRESH_TICK_SNAPSHOT, SOURCE_KIS, "KR",
        Evidence(EV_NONE),
        "호가 스프레드는 틱 시점 값이라 후보 파일·거래 원장 어디에도 각인 자리가 없다. Python 생산자(구 KR "
        "스캔 호가 enrich ``kis_order_book_provider``)는 STR-25 에서 삭제됐다 — 러너의 진입 스프레드 원천은 "
        "Rust stock-stream 최우선 호가(quotes.v1)다.",
    ),
    DataAxis(
        "entry.level_respect_anchor", STAGE_ENTRY,
        "stockbot.scenario.trade_plan:resolve_scenario_trigger",
        ("stockbot.entry.activation.conditions:LevelRespect",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_KEY_LEVEL, ("support", "resistance")),
    ),
    DataAxis(
        "entry.do_not_chase_above", STAGE_ENTRY,
        "stockbot.strategies.strategy_spec:derive_watcher_spec",
        ("stockbot.entry.watch.watcher:Watcher.evaluate",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_CANDIDATE_FIELD, ("do_not_chase_above",)),
    ),
    DataAxis(
        "entry.conviction_grade", STAGE_ENTRY,
        "stockbot.shared.quant.candidate_grade:compute_candidate_grade",
        ("stockbot.entry.conviction:grade_entry",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_CANDIDATE_FIELD, ("candidate_grade.grade",)),
    ),
    DataAxis(
        "entry.risk_flags", STAGE_ENTRY,
        "stockbot.strategies.ranking.candidate_ranker:rank",
        ("stockbot.risk.portfolio_gates:risk_flag_blocked",),
        FRESH_COMPLETED_SESSION, SOURCE_DERIVED, "both",
        Evidence(EV_CANDIDATE_FIELD, ("risk_flags",)),
        always_present=True,
    ),
)

#: 관리 단계 = :class:`stockbot.position.models.ManageContext` 의 축 전수. 계약 테스트가
#: dataclass 필드 집합과 이 표의 일치를 강제한다.
_MANAGE_SPECS: tuple[tuple[str, str | None, str, str, Evidence, str], ...] = (
    ("last_price", "stockbot.markets.kr.feed.kis_feed:KisDataFeed.get_snapshot",
     FRESH_TICK_SNAPSHOT, SOURCE_KIS, Evidence(EV_MANAGE_PAYLOAD, ("priced",)), ""),
    ("data_ok", "stockbot.markets.kr.feed.kis_feed:KisDataFeed.get_snapshot",
     FRESH_TICK_SNAPSHOT, SOURCE_KIS,
     Evidence(EV_MANAGE_PAYLOAD, ("snapshot_age_sec",)),
     "payload 는 나이만 싣고 data_ok 판정 자체는 각인하지 않는다(나이 존재 = 판정 재료 존재)."),
    ("bars_held", None,
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, Evidence(EV_NONE),
     "MANAGE_DECISION payload 에 관리 입력축 각인 자리가 없다(symbol·decision·priced·age 뿐). Python 생산자"
     "(구 shadow 러너 ``ShadowBook``)는 STR-25 에서 삭제 — 러너 host 가 거래 세션 수로 산출한다."),
    ("trading_days_held", "stockbot.markets.kr.calendar.kr_calendar:trading_days_between",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("rvol", "stockbot.market_data.indicators.daily_indicators:avg_volume",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("rsi", "stockbot.market_data.indicators.daily_indicators:wilder_rsi",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("vwap", "stockbot.strategies.signals.specialists.intraday_signals:compute_vwap",
     FRESH_TICK_SNAPSHOT, SOURCE_KIS, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("day_high", "stockbot.markets.kr.feed.kis_feed:KisDataFeed.get_snapshot",
     FRESH_TICK_SNAPSHOT, SOURCE_KIS, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("day_low", "stockbot.markets.kr.feed.kis_feed:KisDataFeed.get_snapshot",
     FRESH_TICK_SNAPSHOT, SOURCE_KIS, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("regime_state", "stockbot.market_data.market_regime:compute_trend_state",
     FRESH_COMPLETED_SESSION, SOURCE_KIS, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("anticipatory_below_streak", None,
     FRESH_TICK_SNAPSHOT, SOURCE_DERIVED, Evidence(EV_NONE),
     "동상(각인 자리 부재). 생산자(구 러너 선제 손절 ``anticipatory_exit``)는 STR-25 에서 삭제됐다."),
    ("anticipatory_confirm_polls", None,
     FRESH_FROZEN_AT_ENTRY, SOURCE_DERIVED, Evidence(EV_NONE),
     "설정 상수(파라미터) — 관측 아티팩트 각인 대상이 아니다. 생산자(구 ``anticipatory_exit``)는 "
     "STR-25 에서 삭제됐다."),
    ("pattern_snapshot", "stockbot.position.pattern_reeval:reeval_patterns",
     FRESH_COMPLETED_SESSION, SOURCE_DERIVED, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("orb_low", "stockbot.strategies.signals.specialists.intraday_signals:compute_orb",
     FRESH_FROZEN_AT_ENTRY, SOURCE_KIS, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("orb_high", "stockbot.strategies.signals.specialists.intraday_signals:compute_orb",
     FRESH_FROZEN_AT_ENTRY, SOURCE_KIS, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("live_swing_low",
     "stockbot.strategies.signals.specialists.intraday_signals:compute_intraday_swing_low",
     FRESH_COMPLETED_MINUTE, SOURCE_KIS, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("positive_catalyst_severity", "stockbot.markets.kr.signals.dart_disclosure:assess_recent_disclosures",
     FRESH_EVENT, SOURCE_DART, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("sector_strength", "stockbot.market_data.sector_rs:normalize_sector_strength",
     FRESH_COMPLETED_SESSION, SOURCE_KRX_ARCHIVE, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("news_velocity_surge", "stockbot.strategies.signals.event.news_velocity:compute_news_velocity",
     FRESH_EVENT, SOURCE_NAVER, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("news_catalyst_age_sec",
     "stockbot.strategies.signals.event.news_velocity:compute_news_velocity",
     FRESH_EVENT, SOURCE_NAVER, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("interpretation_catalyst_severity",
     "stockbot.analysis.interpretation_brief:load_severity_map",
     FRESH_EVENT, SOURCE_DERIVED, Evidence(EV_NONE), "동상(각인 자리 부재)."),
    ("interpretation_add_caution", "stockbot.analysis.interpretation_brief:load_add_caution",
     FRESH_EVENT, SOURCE_DERIVED, Evidence(EV_NONE), "동상(각인 자리 부재)."),
)

# 관리 단계 축 = ``ManageContext`` 필드(관리 결정이 읽는 입력 계약). 이 계약을 읽던 Python
# ``PositionManager.manage`` 는 STR-25 S3(2026-10-03)에서 삭제됐고, 관리 정책은 Rust
# ``stock-position`` (policies) 포트가 소유한다.
_MANAGE: tuple[DataAxis, ...] = tuple(
    DataAxis(
        f"{STAGE_MANAGE}.{name}", STAGE_MANAGE, producer,
        ("stockbot.position.models:ManageContext",),
        freshness, source, "both", evidence, note,
    )
    for name, producer, freshness, source, evidence, note in _MANAGE_SPECS
)

#: 요구 입력표 정본. 단계 순서 = 매매 흐름 순서.
DATA_AXES: tuple[DataAxis, ...] = _SCAN + _SCORE + _SCENARIO + _ENTRY + _MANAGE

_BY_ID: dict[str, DataAxis] = {}
for _axis in DATA_AXES:
    if _axis.id in _BY_ID:
        raise ValueError(f"data_requirements: duplicate axis id {_axis.id!r}")
    _BY_ID[_axis.id] = _axis

SCHEMA_VERSION = "data_requirements.v1"


def axis_by_id(axis_id: str) -> DataAxis | None:
    return _BY_ID.get(axis_id)


def axes_for(
    *, stage: str | None = None, market: str | None = None
) -> tuple[DataAxis, ...]:
    """단계·시장으로 거른 축 목록. ``market`` 은 ``both`` 축을 항상 포함한다."""
    def keep(axis: DataAxis) -> bool:
        if stage is not None and axis.stage != stage:
            return False
        return not (market is not None and axis.market not in (market, "both"))

    return tuple(a for a in DATA_AXES if keep(a))


def axes_without_producer() -> tuple[DataAxis, ...]:
    """생산자 부재 축(= 그 사실을 만드는 코드가 없다)."""
    return tuple(a for a in DATA_AXES if not a.has_producer)


def resolve_producer(producer: str) -> object:
    """``module:attr`` 또는 ``module:Class.method`` 를 실제 객체로 해석한다.

    해석 실패는 예외로 낸다 — 표가 존재하지 않는 경로를 가리키면 그 사실이 조용히 통과하면
    안 된다(발명 금지 강제 지점). 계약 테스트가 전 축에 대해 이 함수를 돌린다.
    """
    module_name, _, attr_path = producer.partition(":")
    if not module_name or not attr_path:
        raise ValueError(f"producer must be 'module:attr', got {producer!r}")
    obj: object = importlib.import_module(module_name)
    for part in attr_path.split("."):
        obj = getattr(obj, part)
    return obj


def iter_axes() -> Iterator[DataAxis]:
    yield from DATA_AXES


def requirements_summary() -> dict[str, object]:
    """표의 **머리말만**(축 본문 없이). 리포트 헤더가 쓰는 자리 — 99축 dict 를 만들고 버리지 않는다."""
    stage_counts = {
        stage: sum(1 for a in DATA_AXES if a.stage == stage) for stage in STAGES
    }
    return {
        "schema_version": SCHEMA_VERSION,
        "axis_count": len(DATA_AXES),
        "stage_counts": stage_counts,
        "axes_without_producer": [a.id for a in axes_without_producer()],
        "axes_always_present": [a.id for a in DATA_AXES if a.always_present],
    }


def requirements_table() -> dict[str, object]:
    """머리말 + 축 본문 전량(표 자체를 내보낼 때만 — 리포트 헤더는 :func:`requirements_summary`)."""
    return {**requirements_summary(), "axes": [a.to_dict() for a in DATA_AXES]}


__all__ = [
    "DATA_AXES",
    "EVIDENCE_KINDS",
    "EV_CANDIDATE_FIELD",
    "EV_KEY_LEVEL",
    "EV_MANAGE_PAYLOAD",
    "EV_MATCH_OUTCOME",
    "EV_NONE",
    "EV_SCAN_HEADER",
    "EV_SCORE_AXIS",
    "EV_VOTE_PREFIX",
    "FRESHNESS_RULES",
    "FRESH_COMPLETED_MINUTE",
    "FRESH_COMPLETED_SESSION",
    "FRESH_DAILY_ONCE",
    "FRESH_EVENT",
    "FRESH_FROZEN_AT_ENTRY",
    "FRESH_MONTHLY",
    "FRESH_TICK_SNAPSHOT",
    "SCHEMA_VERSION",
    "SOURCES",
    "STAGES",
    "STAGE_ENTRY",
    "STAGE_MANAGE",
    "STAGE_SCAN",
    "STAGE_SCENARIO",
    "STAGE_SCORE",
    "DataAxis",
    "Evidence",
    "axes_for",
    "axes_without_producer",
    "axis_by_id",
    "iter_axes",
    "requirements_summary",
    "requirements_table",
    "resolve_producer",
    "score_axis_id",
]
