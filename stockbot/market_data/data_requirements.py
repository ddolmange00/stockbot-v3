"""DAT-0 요구 입력표 — 지금 **가동 중인** 생산자가 내야 할 사실과, 그것을 어디서 재는가.

`PLAN.md` BP-2(데이터 수집 완결)의 완성 기준은 "요구 입력 전축 생산자·신선도·채움률 100%"다. 그 기준을
사람이 문서로 세지 않고 코드가 세게 하려고, 축마다 생산자·신선도·측정 자리를 선언하고 채움률 측정기
(:mod:`stockbot.learning.measurement.data_completeness`)가 같은 표를 읽어 실산출물과 대조한다.

## 2026-10-04 재정의 — 퇴역 생산자를 재지 않는다

이전 표(99축)는 구 Python 스캔·러너의 후보 파일(``observe/candidates/<M>_<PROFILE>_<날>.json``)과 구
거래 원장 ``MANAGE_DECISION`` 을 쟀다. 그 생산자는 STR-25 S1·S4 로 퇴역했다(국장 스캔 export·미장 표시
스캔·구 러너) — 표가 그대로면 리포트는 매일 "전 축 데이터 없음"을 내고, 실제로 돌고 있는 수집기의
결손은 아무도 재지 않는다. 그래서 축 1개 = **예약 작업(또는 Rust 러너) 하나가 lake·런타임에 남기는
사실 1개**로 다시 썼다:

* ``producer`` — 그 사실을 만드는 실재 진입점(저장소 상대 스크립트 경로 또는 ``module:attr``). 존재하지
  않는 경로를 적으면 :mod:`tests.unit.test_data_requirements` 가 red 다(발명 금지).
* ``task`` — 그 진입점을 부르는 Windows 예약 작업 이름(``\\STOCK\\…``, 러너는 ``STOCK Rust runner``).
  표와 등록이 갈리면 리포트가 "생산자는 있는데 돌지 않음"을 결손으로 보여 준다.
* ``evidence`` — 채움을 세는 자리(lake 계보·파티션·feature 행·런타임 행). 축의 의미 규칙(임계·가중)은
  담지 않는다 — 그것은 각 생산자가 소유한다.
* ``lag_sessions`` — 그 사실이 **다음 날 아침에** 수집되는 축(예: 국장 일별 마감값 07:30)은 리포트 시점의
  최신 완료 세션이 아직 비어 있는 것이 정상이다. 창을 그만큼 앞당겨 잰다(새 임계가 아니라 예약 시각의 사실).

## 신선도 규칙

* :data:`FRESH_SESSION` — 창의 **세션마다** 채워져야 한다(attempted = 창 세션 수).
* :data:`FRESH_PERIODIC` — 사건형·주간·월 2회 원천(공시·예탁원 일정·COT·FINRA)은 날마다 행이 생기지 않는 것이
  정상이라, 창 전체에 한 번이라도 커밋이 있으면 채움이다(attempted = 1).

판단 권한 0: 이 표는 무엇이 있어야 하나만 센다.
"""
from __future__ import annotations

import importlib
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path

_REPO = Path(__file__).resolve().parents[2]

# ── 단계 어휘(데스크 `pipelineStage` 와 같은 낱말) ─────────────────────────────────────────
STAGE_SCAN = "scan"
STAGE_SCORE = "score"
STAGE_SCENARIO = "scenario"
STAGE_ENTRY = "entry"
STAGE_MANAGE = "manage"
STAGES: tuple[str, ...] = (STAGE_SCAN, STAGE_SCORE, STAGE_SCENARIO, STAGE_ENTRY, STAGE_MANAGE)

# ── 1차 출처 어휘 ────────────────────────────────────────────────────────────────────────
SOURCE_KIS = "KIS"
SOURCE_KRX = "KRX"
SOURCE_ECOS = "ECOS"
SOURCE_CNN = "CNN"
SOURCE_CBOE = "Cboe"
SOURCE_CFTC = "CFTC"
SOURCE_DART = "DART"
SOURCE_KOFIA = "KOFIA"
SOURCE_MASSIVE = "Massive"
SOURCE_DERIVED = "derived"
SOURCE_RUNNER = "runner"
SOURCES: frozenset[str] = frozenset({
    SOURCE_KIS, SOURCE_KRX, SOURCE_ECOS, SOURCE_CNN, SOURCE_CBOE, SOURCE_CFTC, SOURCE_DART,
    SOURCE_KOFIA, SOURCE_MASSIVE, SOURCE_DERIVED, SOURCE_RUNNER,
})

# ── 신선도 규칙 ──────────────────────────────────────────────────────────────────────────
FRESH_SESSION = "every_session"
FRESH_PERIODIC = "periodic"
FRESHNESS_RULES: frozenset[str] = frozenset({FRESH_SESSION, FRESH_PERIODIC})

# ── 채움 증거 종류 ───────────────────────────────────────────────────────────────────────
#: ``bars/market=<M>/tf=D1`` 계보의 ``coverage:D1:<날>:<source>:<scope…>`` 표지. keys = (source_id, scope 머리).
EV_BARS_COVERAGE = "bars_coverage"
#: 그 세션의 D1 행 종목 수 ≥ 창 안 최대치의 절반(시장 단면 — 아틀라스 적재). keys = ().
EV_BARS_CROSS_SECTION = "bars_cross_section"
#: ``bars/market=<M>/tf=<tf>/date=<날>`` 일 파티션이 커밋돼 있다. keys = (tf,).
EV_BARS_DAY_PARTITION = "bars_day_partition"
#: ``features`` ``MKT:<M>`` 에 그 세션(UTC 날짜)의 행이 있는 feature id 머리. keys = 머리들(하나라도).
EV_MARKET_FEATURE = "market_feature"
#: ``features`` ``scope=INSTRUMENT/set=<set>`` 에 그 세션(UTC 날짜)의 행이 있다. keys = (set,).
EV_INSTRUMENT_FEATURE_SET = "instrument_feature_set"
#: ``events/market=<M>/source=<src>`` 의 현재 세대가 창 안에 커밋됐다(사건형). keys = (src,).
EV_EVENTS_COMMIT = "events_commit"
#: Rust 러너 ``runtime.sqlite`` ``candidate_record`` 에 그 세션(시장 날짜)에 생긴 그 시장 후보가 있다. keys = ().
EV_RUNNER_CANDIDATES = "runner_candidates"
EVIDENCE_KINDS: frozenset[str] = frozenset({
    EV_BARS_COVERAGE, EV_BARS_CROSS_SECTION, EV_BARS_DAY_PARTITION, EV_MARKET_FEATURE,
    EV_INSTRUMENT_FEATURE_SET, EV_EVENTS_COMMIT, EV_RUNNER_CANDIDATES,
})
_KEYLESS = frozenset({EV_BARS_CROSS_SECTION, EV_RUNNER_CANDIDATES})


@dataclass(frozen=True)
class Evidence:
    """이 축의 채움을 어디서 세는가."""

    kind: str
    keys: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        if self.kind not in EVIDENCE_KINDS:
            raise ValueError(f"Evidence: unknown kind {self.kind!r}")
        if self.kind in _KEYLESS:
            if self.keys:
                raise ValueError(f"Evidence({self.kind}) takes no keys")
        elif not self.keys:
            raise ValueError(f"Evidence({self.kind}) requires at least one key")


@dataclass(frozen=True)
class DataAxis:
    """요구 입력 1축 = 가동 중인 생산자 하나가 내는 사실 하나."""

    id: str
    stage: str
    producer: str
    task: str
    consumers: tuple[str, ...]
    freshness: str
    source: str
    market: str
    evidence: Evidence
    lag_sessions: int = 0
    note: str = ""

    def __post_init__(self) -> None:
        if not self.id.strip():
            raise ValueError("DataAxis.id must be non-empty")
        if self.stage not in STAGES:
            raise ValueError(f"DataAxis {self.id}: unknown stage {self.stage!r}")
        if self.source not in SOURCES:
            raise ValueError(f"DataAxis {self.id}: unknown source {self.source!r}")
        if self.freshness not in FRESHNESS_RULES:
            raise ValueError(f"DataAxis {self.id}: unknown freshness {self.freshness!r}")
        if self.market not in {"KR", "US"}:
            raise ValueError(f"DataAxis {self.id}: unknown market {self.market!r}")
        if not self.consumers:
            raise ValueError(f"DataAxis {self.id}: consumers must be non-empty")
        if not self.producer.strip() or not self.task.strip():
            raise ValueError(f"DataAxis {self.id}: producer and task are required")
        if self.lag_sessions not in (0, 1):
            raise ValueError(f"DataAxis {self.id}: lag_sessions must be 0 or 1")

    @property
    def has_producer(self) -> bool:
        return True

    def to_dict(self) -> dict[str, object]:
        return {
            "id": self.id,
            "stage": self.stage,
            "producer": self.producer,
            "task": self.task,
            "consumers": list(self.consumers),
            "freshness": self.freshness,
            "source": self.source,
            "market": self.market,
            "evidence": {"kind": self.evidence.kind, "keys": list(self.evidence.keys)},
            "lag_sessions": self.lag_sessions,
            "note": self.note,
        }


_RUNNER = "rust/stock-host/src/composition/runner.rs"
_RUNNER_TASK = "STOCK Rust runner"
_INGEST_DAILY = "scripts/ops/ingest_daily.py"
_MARKET_CONTEXT = "scripts/ops/data_jobs/market_context.py"
_DESK = "rust/stock-host/src/surface_http/market_context.rs"
_BRIEF = "stockbot.analysis.session_brief_inputs:read_market_features"

_KR: tuple[DataAxis, ...] = (
    DataAxis(
        "scan.kr_d1_board", STAGE_SCAN, _INGEST_DAILY, "STOCK Ingest D1 KR morning",
        (_RUNNER, "stockbot_io.derive.kr_highs_lows:derive_rows"),
        FRESH_SESSION, SOURCE_KRX, "KR", Evidence(EV_BARS_COVERAGE, ("krx_openapi", "ALL")),
        lag_sessions=1, note="KRX 보드 전체 일봉(아침 연쇄 08:15 적재·09:20 재실행 — 2026-10-06 부터 저녁 적재 없음) — 리포트(16:50)는 전 세션까지",
    ),
    DataAxis(
        "scan.kr_m1", STAGE_SCAN, "scripts/ops/backfill_minute_bars.py", "STOCK Ingest M1 KR",
        (_RUNNER,), FRESH_SESSION, SOURCE_KIS, "KR", Evidence(EV_BARS_DAY_PARTITION, ("M1",)),
        lag_sessions=1,
    ),
    DataAxis(
        "scan.kr_market_daily_close", STAGE_SCAN, _MARKET_CONTEXT, "STOCK Data market_context KR daily",
        (_DESK, _BRIEF), FRESH_SESSION, SOURCE_KIS, "KR",
        Evidence(EV_MARKET_FEATURE, ("kr_mkt_kospi", "kr_mkt_kosdaq", "kr_mkt_vkospi")),
        lag_sessions=1, note="전 세션 마감값을 07:30 에 적재",
    ),
    DataAxis(
        "scan.kr_market_session", STAGE_SCAN, _MARKET_CONTEXT, "STOCK Data market_context KR session",
        (_DESK, _BRIEF), FRESH_SESSION, SOURCE_KIS, "KR",
        Evidence(EV_MARKET_FEATURE, ("kr_mkt_kospi_last", "kr_breadth_kospi_adv")),
    ),
    DataAxis(
        "scan.kr_options_breadth_close", STAGE_SCAN, _MARKET_CONTEXT, "STOCK Data market_context KR krx",
        (_DESK, _BRIEF), FRESH_SESSION, SOURCE_KRX, "KR",
        Evidence(EV_MARKET_FEATURE, ("kr_opt_k200_put_call", "kr_breadth_kospi_adv_close")),
        lag_sessions=1,
    ),
    DataAxis(
        "scan.kr_breadth", STAGE_SCAN, _MARKET_CONTEXT, "STOCK Data market_context KR krx",
        ("stockbot.markets.kr.market_context.market_context_builder:refresh_market_context_cache_fallback",
         _DESK),
        FRESH_SESSION, SOURCE_DERIVED, "KR",
        Evidence(EV_MARKET_FEATURE, ("kr_breadth_all_member_count_close",)), lag_sessions=1,
        note="lake KR D1 → 시장 폭(kr_breadth_<kospi|kosdaq|all>_*_close) — krx 단계가 수집 뒤 산출"
        "(전 세션 보드 적재 뒤). 일자별 JSON 원장(market_ohlcv_history)을 대체",
    ),
    DataAxis(
        "scan.kr_rates", STAGE_SCAN, _MARKET_CONTEXT, "STOCK Data market_context KR ecos",
        (_DESK, "stockbot_io.derive.kr_fear_greed:derive"), FRESH_SESSION, SOURCE_ECOS, "KR",
        Evidence(EV_MARKET_FEATURE, ("kr_rate_",)), lag_sessions=1,
    ),
    DataAxis(
        "scan.kr_fear_greed_daily", STAGE_SCAN, _MARKET_CONTEXT, "STOCK Data market_context KR krx",
        (_DESK, _BRIEF), FRESH_SESSION, SOURCE_DERIVED, "KR",
        Evidence(EV_MARKET_FEATURE, ("kr_mkt_fear_greed_kospi_daily",)), lag_sessions=1,
    ),
    DataAxis(
        "scan.kr_kis_observe", STAGE_SCAN, _MARKET_CONTEXT, "STOCK Data market_context KR kis_obs",
        (_DESK,), FRESH_SESSION, SOURCE_KIS, "KR",
        Evidence(EV_MARKET_FEATURE, ("kr_pgm_", "kr_fund_", "kr_fx_")), lag_sessions=1,
        note="관측 전용(DAT-24, 매매 가중 0)",
    ),
    DataAxis(
        "scan.kr_symbol_estimates", STAGE_SCAN, "scripts/ops/data_jobs/symbol_features.py",
        "STOCK Data symbol_features kr_est", (_DESK,), FRESH_SESSION, SOURCE_KIS, "KR",
        Evidence(EV_INSTRUMENT_FEATURE_SET, ("kr_est",)), lag_sessions=1,
        note="관측 전용(DAT-24, 매매 가중 0)",
    ),
    DataAxis(
        "scan.kr_disclosures", STAGE_SCAN, "scripts/ops/data_jobs/kr_events.py",
        "STOCK Data kr_events dart_ds005", (_RUNNER, "stockbot_io.jobs.commit_corporate_actions:main"),
        FRESH_PERIODIC, SOURCE_DART, "KR", Evidence(EV_EVENTS_COMMIT, ("dart_ds005",)),
    ),
    DataAxis(
        "scan.kr_ksd_schedule", STAGE_SCAN, "scripts/ops/data_jobs/kr_events.py",
        "STOCK Data kr_events kis_ksd", ("stockbot_io.jobs.commit_corporate_actions:main",),
        FRESH_PERIODIC, SOURCE_KIS, "KR", Evidence(EV_EVENTS_COMMIT, ("kis_ksd",)),
    ),
    DataAxis(
        "scan.kr_credit_funds", STAGE_SCAN, "scripts/ops/data_jobs/open_data.py",
        "STOCK Data open_data kr_kofia", (_DESK,), FRESH_PERIODIC, SOURCE_KOFIA, "KR",
        Evidence(EV_MARKET_FEATURE, ("kofia_",)), note="공표가 며칠 늦다 — 창 안 한 번",
    ),
    DataAxis(
        "scenario.kr_runner_discovery", STAGE_SCENARIO, _RUNNER, _RUNNER_TASK,
        ("rust/stock-host/src/surface_http/runtime/review.rs", "stockbot.analysis.session_brief_inputs:read_runner"),
        FRESH_SESSION, SOURCE_RUNNER, "KR", Evidence(EV_RUNNER_CANDIDATES),
        note="러너가 그 세션에 새로 발견한 후보(없는 날이 정상일 수도 있다 — 연속 결손이 신호)",
    ),
)

_US: tuple[DataAxis, ...] = (
    DataAxis(
        "scan.us_d1_runner_universe", STAGE_SCAN, _INGEST_DAILY, "STOCK Ingest D1 US",
        (_RUNNER,), FRESH_SESSION, SOURCE_KIS, "US",
        Evidence(EV_BARS_COVERAGE, ("kis_overseas_dailyprice", "LISTED")),
    ),
    DataAxis(
        "scan.us_d1_cross_section", STAGE_SCAN, "scripts/ops/backfill_us_daily.py", "STOCK Ingest D1 US atlas",
        ("rust/stock-analysis/src/us_core_screen.rs", "stockbot_io.derive.us_breadth:derive_rows"),
        FRESH_SESSION, SOURCE_KIS, "US", Evidence(EV_BARS_CROSS_SECTION),
        note="아틀라스 명부 전 종목(≈6,100) — 일자별 JSON 원장(us_market_ohlcv_history)을 대체",
    ),
    DataAxis(
        "scan.us_m1", STAGE_SCAN, "scripts/ops/backfill_minute_bars.py", "STOCK Ingest M1 US",
        (_RUNNER,), FRESH_SESSION, SOURCE_KIS, "US", Evidence(EV_BARS_DAY_PARTITION, ("M1",)),
    ),
    DataAxis(
        "scan.us_breadth", STAGE_SCAN, "scripts/ops/data_jobs/us_market_daily.py", "STOCK Data us_market_daily",
        ("stockbot.analysis.session_brief_inputs:read_us_index", _DESK), FRESH_SESSION, SOURCE_DERIVED, "US",
        Evidence(EV_MARKET_FEATURE, ("us_breadth_member_count",)),
        note="lake US D1 → 시장 폭(us_breadth_*) — 화~토 07:45 KST(07:15 아틀라스 잠정치, 15분 간격 재시도 2) + 20:20 확정 재수집 "
        "연쇄 끝(us-daily-final.cmd — 바뀐 세션은 다음 patch 판본으로 재기록)",
    ),
    DataAxis(
        "scan.us_fear_greed", STAGE_SCAN, _MARKET_CONTEXT, "STOCK Data market_context US cnn",
        (_DESK, _BRIEF), FRESH_SESSION, SOURCE_CNN, "US", Evidence(EV_MARKET_FEATURE, ("us_mkt_fear_greed_cnn",)),
    ),
    DataAxis(
        "scan.us_kis_observe", STAGE_SCAN, _MARKET_CONTEXT, "STOCK Data market_context US kis_obs",
        (_DESK,), FRESH_SESSION, SOURCE_KIS, "US", Evidence(EV_MARKET_FEATURE, ("us_idx_",)),
        note="관측 전용(DAT-24, 매매 가중 0)",
    ),
    DataAxis(
        "scan.us_volatility_indices", STAGE_SCAN, "scripts/ops/data_jobs/open_data.py", "STOCK Data open_data us_cboe",
        (_DESK,), FRESH_SESSION, SOURCE_CBOE, "US", Evidence(EV_MARKET_FEATURE, ("cboe_",)),
    ),
    DataAxis(
        "scan.us_cot", STAGE_SCAN, "scripts/ops/data_jobs/open_data.py", "STOCK Data open_data us_cot",
        (_DESK,), FRESH_PERIODIC, SOURCE_CFTC, "US", Evidence(EV_MARKET_FEATURE, ("cot_",)),
        note="주간 공표",
    ),
    DataAxis(
        "scan.us_symbol_rankings", STAGE_SCAN, "scripts/ops/data_jobs/symbol_features.py",
        "STOCK Data symbol_features us_rank", (_DESK,), FRESH_SESSION, SOURCE_KIS, "US",
        # the job writes four sets (one per KIS ranking TR); a session counts only when all four are in
        Evidence(EV_INSTRUMENT_FEATURE_SET, ("us_rank_amount", "us_rank_fluct", "us_rank_updown", "us_rank_volsurge")),
        note="관측 전용(DAT-24, 매매 가중 0)",
    ),
    DataAxis(
        "scan.us_rights", STAGE_SCAN, "scripts/ops/data_jobs/kr_events.py", "STOCK Data kr_events kis_us_rights",
        ("stockbot_io.jobs.commit_corporate_actions:main",), FRESH_PERIODIC, SOURCE_KIS, "US",
        Evidence(EV_EVENTS_COMMIT, ("kis_us_rights",)),
    ),
    DataAxis(
        "scan.us_corporate_actions", STAGE_SCAN, "scripts/ops/data_jobs/kr_events.py",
        "STOCK Data kr_events massive_ca", ("stockbot_io.jobs.commit_corporate_actions:main",),
        FRESH_PERIODIC, SOURCE_MASSIVE, "US", Evidence(EV_EVENTS_COMMIT, ("massive_ca",)),
    ),
    DataAxis(
        "scenario.us_runner_discovery", STAGE_SCENARIO, _RUNNER, _RUNNER_TASK,
        ("rust/stock-host/src/surface_http/runtime/review.rs", "stockbot.analysis.session_brief_inputs:read_runner"),
        FRESH_SESSION, SOURCE_RUNNER, "US", Evidence(EV_RUNNER_CANDIDATES),
        note="러너가 그 세션에 새로 발견한 후보(없는 날이 정상일 수도 있다 — 연속 결손이 신호)",
    ),
)

#: 요구 입력표 정본(시장 순서 = KR, US).
DATA_AXES: tuple[DataAxis, ...] = _KR + _US

_BY_ID: dict[tuple[str, str], DataAxis] = {}
for _axis in DATA_AXES:
    if (_axis.market, _axis.id) in _BY_ID:
        raise ValueError(f"data_requirements: duplicate axis id {_axis.id!r} ({_axis.market})")
    _BY_ID[(_axis.market, _axis.id)] = _axis

SCHEMA_VERSION = "data_requirements.v2"


def axes_for(*, stage: str | None = None, market: str | None = None) -> tuple[DataAxis, ...]:
    """단계·시장으로 거른 축 목록."""
    return tuple(
        a for a in DATA_AXES
        if (stage is None or a.stage == stage) and (market is None or a.market == market)
    )


def axes_without_producer() -> tuple[DataAxis, ...]:
    """생산자 부재 축 — 이 표는 가동 생산자만 담으므로 늘 비어 있다(리포트 계약상 자리만 남는다)."""
    return tuple(a for a in DATA_AXES if not a.has_producer)


def resolve_producer(reference: str) -> object:
    """``module:attr`` 은 import 로, 그 밖은 저장소 상대 파일 경로로 해석한다. 실패 = 예외(발명 금지)."""
    if ":" in reference and not reference.endswith((".py", ".rs")):
        module_name, _, attr_path = reference.partition(":")
        obj: object = importlib.import_module(module_name)
        for part in attr_path.split("."):
            obj = getattr(obj, part)
        return obj
    path = _REPO / reference
    if not path.is_file():
        raise FileNotFoundError(reference)
    return path


def iter_axes() -> Iterator[DataAxis]:
    yield from DATA_AXES


def requirements_summary() -> dict[str, object]:
    """표의 머리말(축 본문 없이)."""
    return {
        "schema_version": SCHEMA_VERSION,
        "axis_count": len(DATA_AXES),
        "stage_counts": {stage: sum(1 for a in DATA_AXES if a.stage == stage) for stage in STAGES},
        "axes_without_producer": [a.id for a in axes_without_producer()],
        "axes_always_present": [],
        "tasks": sorted({a.task for a in DATA_AXES}),
    }


def requirements_table() -> dict[str, object]:
    """머리말 + 축 본문 전량."""
    return {**requirements_summary(), "axes": [a.to_dict() for a in DATA_AXES]}


__all__ = [
    "DATA_AXES",
    "EVIDENCE_KINDS",
    "EV_BARS_COVERAGE",
    "EV_BARS_CROSS_SECTION",
    "EV_BARS_DAY_PARTITION",
    "EV_EVENTS_COMMIT",
    "EV_INSTRUMENT_FEATURE_SET",
    "EV_MARKET_FEATURE",
    "EV_RUNNER_CANDIDATES",
    "FRESHNESS_RULES",
    "FRESH_PERIODIC",
    "FRESH_SESSION",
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
    "iter_axes",
    "requirements_summary",
    "requirements_table",
    "resolve_producer",
]
