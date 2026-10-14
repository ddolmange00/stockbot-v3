"""DAT-0 채움률 측정기 — 요구 입력표(:mod:`stockbot.market_data.data_requirements`) × 가동 생산자의 실산출물.

`PLAN.md` BP-2 의 완성 기준은 "완결성 리포트 결손 0"이다. 이 모듈은 그 리포트(``data_completeness.v1``)를
만든다: 시장 달력의 최근 N 완료 세션마다 각 축의 생산자가 lake·런타임에 사실을 남겼는지 세고
``{attempted, filled, fill_rate, last_seen_at, freshness_status}`` 와 결손 사유를 낸다.

2026-10-04 전에는 구 스캔의 후보 파일과 구 거래 원장을 쟀다 — 그 생산자는 퇴역했다(표 머리말 참조). 지금은
예약 작업과 Rust 러너가 실제로 쓰는 자리만 읽는다:

* lake ``bars`` — ``D1`` 월 파티션 계보의 ``coverage:`` 표지(manifest 만 읽는다) · 세션별 종목 수
  (``stockcore.bars_daily_panel`` 의 행 없는 판독) · ``M1`` 일 파티션의 커밋 여부;
* lake ``features`` — ``MKT:<M>`` 월 파티션 행과 ``scope=INSTRUMENT/set=<set>`` 파티션 행(``ts_ns`` 의 UTC 날짜 =
  수집기 규약의 세션 날짜);
* lake ``events`` — ``market=<M>/source=<src>/period=<해>`` 현재 세대의 커밋 시각;
* Rust 러너 ``runtime.sqlite``(``mode=ro``) ``candidate_record`` — 배포 인자를 줄 때만.

## 패키지 요구 절 (DAT-14, 2026-10-07)

가동 생산자 축만으로는 "활성 전략의 필수 입력이 이 세션에 다 있었나"를 답하지 못한다(진입·관리 단계 축 0).
``packages`` 를 주면(작업 스크립트 기본 = :data:`~stockbot.learning.measurement.package_requirements.DEFAULT_PACKAGES`)
패키지 원문의 ``data_contract`` 를 실행 시점에 읽어 시장 × 최근 세션마다 축을 더한다(``group`` 필드로 구분):

* ``package`` — lake 로 잴 수 있는 선언 입력을 **배포 유니버스**(shadow config ``instruments``) 분모로 잰다:
  ``OHLCV.D1`` = 창 안에 일봉이 한 번이라도 있는 유니버스 종목 중 그 세션 일봉이 있는 수 · 장중 TF
  (``H1``/``M15``/``M30``) = 그 세션 거래(일봉 거래량 > 0) 유니버스 종목 중 lake ``bars/tf=M1`` 이력(러너
  부팅 시드)이 있는 수. ``attempted``/``filled`` 는 종목-세션 합이다(임계 없음). 러너 안에서만 계산되는
  사실(존·돌파·세션 활동·주봉 = 일봉 집계)은 lake 산출물이 없어 ``runner_derived`` 다 — 채움도 결손도 아니다.
  배포가 결합하지 않은 선언(예: ``derivations.facts`` 밖 optional)은 ``absent_producer``.
* ``deployment`` — 선언은 아니지만 배포가 진입에 쓰는 입력: 호가(``runner.quotes`` LAKE, 진입 계획 게이트) ·
  장중 꼬리 테이프(레인·세션 활동의 라이브 원천). 세션 파티션 커밋 여부만 잰다(HOT 종목만 쌓인다).
* ``runtime`` — 러너가 돈 세션의 판정 기록: 필수 capability 마다 판정 중 "blocked required capabilities"
  에 걸리지 않은 비율 · 시장 사건 시계 낡음 · 시나리오 좌표 · 진입/관리 판정 입력 각인. 러너가 창 안에서
  돌지 않았으면 ``absent_imprint``(사유 "러너 미가동") — 0% 가 아니다.

``package`` 블록은 패키지 원문·러너 레지스트리의 실제 활성 집합(``runtime_active``)·세션별 판정
(``COMPLETE``/``GAP``/``UNKNOWN``)을 담는다.

``package.readiness`` (2026-10-08) 는 "이 패키지가 최근 완료 세션에 신규 진입을 할 수 있었나"를 러너 자신의
판정으로 답한다: Rust ``stock-research readiness`` 가 배포 설정으로 러너를 새 상태 폴더에 부팅해 그 세션 개장
5분 전의 유니버스 종목마다 capability 준비도를 내고(``scan.rs`` "Readiness" 와 같은 판정), 여기서는 그것을
패키지 × capability(READY/NOT_READY · 사유 · 첫 결손의 원천과 세션 · HOLD_NEW_ENTRY/DEGRADE_GRADE)와 종목 수
(진입 가능·차단·테이프 대기·모름)로 접는다(:mod:`~stockbot.learning.measurement.package_readiness`).
``summary.package_readiness`` 는 그 요약이다. 탐침이 없거나 실패하면 ``not_measured`` + 사유 — 0 이 아니다.

## 정직성 규율 (원칙 D — 0 강등 금지)

* ``absent_data`` — 잴 자리는 있는데 창 안에서 한 번도 안 찼다.
* ``partial_fill`` — 창의 일부 세션만 찼다.
* ``stale`` — 창은 찼는데 창의 마지막 세션이 비었다(``FRESH_SESSION`` 축만).
* ``absent_imprint`` — 잴 자리를 읽지 못했다(lake 판독 실패 · 러너 배포 인자 없음). 채움률 0% 가 아니라
  **측정 불가**이고, 사유는 ``errors`` 에 남는다.
* ``absent_producer`` — 표가 가동 생산자만 담으므로 나오지 않는다(리포트 계약상 어휘만 남는다).

기준선(최신 완료 세션)은 시장 달력이 소유한다 — 관측 최신을 기준으로 잡으면 수집이 멈춰도 자기참조로
fresh 가 된다. 축의 ``lag_sessions`` 만큼 그 축의 창을 앞당긴다(다음 날 아침에 수집되는 축).

읽기 전용이다. 이 모듈은 어떤 판정도 바꾸지 않는다(측정 부산물).
"""
from __future__ import annotations

import math
import sqlite3
import sys
import time
from collections import defaultdict
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any, Protocol
from zoneinfo import ZoneInfo

from stockbot.learning.measurement import package_readiness as readiness
from stockbot.learning.measurement.package_requirements import (
    QUOTES_DATASET,
    TAPE_DATASET,
    DeploymentView,
    Package,
    Requirement,
    RunnerRecords,
    load_package,
    read_active_packages,
    read_deployment,
    read_runner_records,
)
from stockbot.market_data.data_requirements import (
    EV_BARS_COVERAGE,
    EV_BARS_CROSS_SECTION,
    EV_BARS_DAY_PARTITION,
    EV_EVENTS_COMMIT,
    EV_INSTRUMENT_FEATURE_SET,
    EV_MARKET_FEATURE,
    EV_RUNNER_CANDIDATES,
    FRESH_PERIODIC,
    FRESH_SESSION,
    SOURCE_KIS,
    SOURCE_RUNNER,
    STAGE_ENTRY,
    STAGE_MANAGE,
    STAGE_SCAN,
    STAGE_SCENARIO,
    STAGES,
    DataAxis,
    axes_for,
    requirements_summary,
)
from stockbot.shared.paths import data_completeness_dir

SCHEMA_VERSION = "data_completeness.v1"

#: 기본 관측 창(거래일).
DEFAULT_SESSIONS = 5
#: 시장 단면 판정 — 그 세션 종목 수 ≥ 기준(지난 :data:`CROSS_SECTION_REFERENCE_DAYS` 일 중 가장 많은 세션) × 이 값
#: (옛 미장 원장의 ``MIN_ROW_COVERAGE`` 와 같은 선). 기준을 창 안에서만 잡으면 아틀라스가 몇 주 멈춘 창은 러너
#: 135 종목만 있는 날끼리 비교돼 "단면"이 된다.
CROSS_SECTION_SHARE = 0.5
CROSS_SECTION_REFERENCE_DAYS = 365

REASON_ABSENT_PRODUCER = "absent_producer"
REASON_ABSENT_IMPRINT = "absent_imprint"
REASON_ABSENT_DATA = "absent_data"
REASON_PARTIAL_FILL = "partial_fill"
REASON_STALE = "stale"
#: 러너 안에서만 계산되는 입력 — lake 산출물이 없어 lake 로는 채움도 결손도 아니다(``group=package``).
REASON_RUNNER_DERIVED = "runner_derived"
GAP_REASONS: tuple[str, ...] = (
    REASON_ABSENT_PRODUCER, REASON_ABSENT_IMPRINT, REASON_ABSENT_DATA,
    REASON_PARTIAL_FILL, REASON_STALE, REASON_RUNNER_DERIVED,
)

# ── 축 묶음(``group``) ────────────────────────────────────────────────────────────────────
GROUP_PRODUCER = "producer"
GROUP_PACKAGE = "package"
GROUP_DEPLOYMENT = "deployment"
GROUP_RUNTIME = "runtime"
GROUPS: tuple[str, ...] = (GROUP_PRODUCER, GROUP_PACKAGE, GROUP_DEPLOYMENT, GROUP_RUNTIME)

# ── 패키지 요구 절의 증거 종류(요구 입력표 ``EVIDENCE_KINDS`` 밖 — 실행 시점에 패키지에서 생긴다) ──
#: 창 안에 일봉이 있는 배포 유니버스 종목 중 그 세션 일봉이 있는 수.
EV_UNIVERSE_D1 = "universe_d1"
#: 그 세션 거래(일봉 거래량 > 0) 유니버스 종목 중 lake ``bars/tf=M1`` 이 있는 수(장중 레인 부팅 시드).
EV_UNIVERSE_MINUTE_SEED = "universe_minute_seed"
#: 러너 안에서만 계산(lake 산출물 없음).
EV_RUNNER_DERIVED = "runner_derived"
#: 배포가 결합하지 않은 선언.
EV_UNBOUND = "unbound"
#: 버킷 파티션(``quotes`` · 장중 꼬리 테이프)이 그 세션에 하나라도 커밋됐다.
EV_SESSION_BUCKETS = "session_buckets"
#: 러너 ``runtime.sqlite`` 판정 기록.
EV_RUNNER_VERDICTS = "runner_verdicts"
EV_RUNNER_SCENARIOS = "runner_scenarios"
EV_RUNNER_NOT_IMPRINTED = "runner_not_imprinted"

#: 러너가 파생하는 사실의 입력 — 패키지 원문 주석(``strategy.toml`` "생산자 = composition/derive.rs …")의
#: 옮김이고 설명용이다(측정 규칙 아님).
DERIVED_INPUTS: dict[str, tuple[str, ...]] = {
    "STRUCTURE.ZONES": ("OHLCV.D1", "OHLCV.W1", "OHLCV.H1"),
    "STRUCTURE.BREAKOUT": ("OHLCV.D1",),
    "SESSION.ACTIVITY": ("장중 꼬리 테이프", "과거 정규장 합계(lake bars/tf=M1)"),
    "HIDDEN_GEM.GRADE": ("acc_inputs 스냅샷",),
    "OHLCV.W1": ("OHLCV.D1",),
}
_DERIVE = "rust/stock-host/src/composition/derive.rs"
_RUNNER_RS = "rust/stock-host/src/composition/runner.rs"
_RUNNER_TASK = "STOCK Rust runner"
_COLLECTOR_TASK = "STOCK Rust runner · STOCK Collector standalone"
#: 일봉이 없는 유니버스 종목의 구조적 분류(리드 2026-10-07 — 분봉 백필 ec3991a4 와 같은 규칙):
#: 첫 일봉 전 = 상장 전 · 거래정지(kr_status) = 정지 · 마지막 일봉 뒤 ∧ 종목 마스터가 그날 판정 못 함 = 상폐 ·
#: 체결 없음(그 세션 행의 거래량 0 — d1-session 규칙 6, KIS 의 직전 종가 평봉, 2026-10-07) = 무거래.
#: 그 밖은 진짜 결손이고 분모·세션 판정에는 진짜 결손만 들어간다.
STRUCT_PRELISTING = "prelisting"
STRUCT_HALTED = "halted"
STRUCT_DELISTED = "delisted"
STRUCT_NO_TRADE = "no_trade"
STRUCTURAL_CLASSES: tuple[str, ...] = (
    STRUCT_PRELISTING,
    STRUCT_HALTED,
    STRUCT_DELISTED,
    STRUCT_NO_TRADE,
)
#: 상장 전 판정용으로 창 앞에서 더 읽는 달력 일수 — ``scripts/ops/backfill_minute_bars.py``
#: ``LISTING_LOOKBACK_DAYS`` 와 같은 값(같은 규칙).
LISTING_LOOKBACK_DAYS = 120
#: KIS 현재가 ``iscd_stat_cls_code`` 의 거래정지 코드(lake ``kr_status``). 10-06 실측: 그날 일봉 없는 유니버스
#: 종목 43 중 33 이 58, 58 인 종목 76 중 그날 일봉이 있는 종목 0.
KR_STATUS_HALTED_CODE = 58.0
KR_STATUS_SET = "kr_status"
KR_STATUS_FEATURE = "kr_status__iscd_stat_cls_code"
#: 종목 마스터 판정 provider(``ingest_bars`` ``--symbol-provider`` 기본).
SYMBOL_PROVIDER = "kis"
#: 세션 판정.
VERDICT_COMPLETE = "COMPLETE"
VERDICT_GAP = "GAP"
VERDICT_UNKNOWN = "UNKNOWN"

FRESHNESS_FRESH = "fresh"
FRESHNESS_STALE = "stale"
FRESHNESS_UNKNOWN = "unknown"
FRESHNESS_NA = "not_applicable"

STATUS_OK = "ok"
STATUS_GAP = "gap"
#: 채움도 결손도 아님 — 러너 안에서만 계산되는 입력(``runner_derived``). 데스크는 결손으로 세지 않는다.
STATUS_NOT_MEASURED = "not_measured"
STATUSES: tuple[str, ...] = (STATUS_OK, STATUS_GAP, STATUS_NOT_MEASURED)
#: 결손 중 수집·적재로 고칠 수 있는 것(데스크 결손 수 = 이것만).
ACTIONABLE_REASONS: tuple[str, ...] = (REASON_ABSENT_DATA, REASON_PARTIAL_FILL, REASON_STALE)

#: 달력상 최신 완료 세션을 찾기 위해 오늘부터 거슬러 훑는 달력일 수(탐색 범위 — 판정 임계가 아님).
_CALENDAR_SCAN_DAYS = 30

BASELINE_CALENDAR = "market_calendar"
_NS = 1_000_000_000
#: ``stockcore.bars_partition`` 이 주는 domain 경로의 머리(``stockbot_io.jobs.ingest_bars.bars_partition`` 과 같은 절삭).
_BARS_DOMAIN_PREFIX = "lake/canonical/bars/"
_TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}


# ── 달력 ────────────────────────────────────────────────────────────────────────────────
def calendar_sessions(market: str, now: datetime, count: int) -> list[str]:
    """``now`` 에 끝난 최근 ``count`` 거래 세션(``YYYY-MM-DD``, 오름차순). 모르면 빈 목록.

    KR = 개장일 술어 ``kr_calendar.kr_is_open_day`` + 당일 완료 규칙 ``market_session.latest_completed_session``.
    US = ``UsTradingCalendar`` 의 개장일 중 오늘(ET) **직전**까지(미장 당일 완료 시각 규칙을 새로 만들지 않는다 —
    보수적으로 어제까지만 완료).
    """
    span = max(_CALENDAR_SCAN_DAYS, count * 2 + 14)
    if market == "KR":
        from stockbot.markets.kr.calendar.kr_calendar import kr_is_open_day
        from stockbot.markets.kr.calendar.market_session import KST, latest_completed_session

        today = now.astimezone(KST).date()
        days = [
            d for i in range(span)
            if kr_is_open_day((d := today - timedelta(days=i)).strftime("%Y%m%d")) is True
        ]
        latest = latest_completed_session(now, days)
        if latest is None:
            return []
        done = sorted(d for d in days if d <= latest)
        return [d.isoformat() for d in done[-count:]]
    if market == "US":
        from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar

        today = now.astimezone(_TZ["US"]).date()
        days = UsTradingCalendar().trading_days_between(today - timedelta(days=span), today - timedelta(days=1))
        return [d.isoformat() for d in days[-count:]]
    return []


def calendar_latest_completed_session(market: str, now: datetime) -> str | None:
    """``now`` 시점에 달력상 마지막으로 끝난 거래 세션(``YYYY-MM-DD``). 모르면 None."""
    sessions = calendar_sessions(market, now, 1)
    return sessions[-1] if sessions else None


# ── lake·런타임 판독 seam ─────────────────────────────────────────────────────────────────
class ProbeNotEnabled(RuntimeError):
    """준비도 탐침을 이 실행에서 켜지 않았다(옵트인) — 오류가 아니라 측정 안 함의 사유. 메시지는 화면에 그대로
    실리는 사람 말이다(예외 이름·경로를 담지 않는다)."""


class LakeProbe(Protocol):
    """측정기가 읽는 자리. 실구현 = :class:`StockcoreProbe`, 테스트 = 사전 고정 값."""

    def coverage(self, market: str, day: str) -> set[tuple[str, str]]: ...

    def session_rows(self, market: str, start: str, end: str) -> dict[str, int]: ...

    def day_partition(self, market: str, timeframe: str, day: str) -> bool: ...

    def market_feature_days(self, market: str, start: str, end: str) -> dict[str, set[str]]: ...

    def instrument_set_days(self, market: str, set_name: str, start: str, end: str) -> set[str]: ...

    def events_committed_ns(self, market: str, source: str, years: Sequence[int]) -> int | None: ...

    def runner_candidate_days(self, market: str, start: str, end: str) -> set[str] | None: ...

    # 패키지 요구 절(``packages`` 를 줄 때만 부른다)
    def deployment(self) -> DeploymentView | None: ...

    def d1_volumes(self, market: str, start: str, end: str, instruments: frozenset[str]) -> dict[str, dict[str, int]]: ...

    def d1_no_trade(self, market: str, start: str, end: str, instruments: frozenset[str]) -> dict[str, set[str]]: ...

    def minute_instruments(self, market: str, day: str) -> set[str]: ...

    def session_buckets(
        self, dataset: str, market: str, timeframe: str, day: str, instruments: frozenset[str], buckets: int,
    ) -> int: ...

    def runner_records(self, market: str, start: str, end: str, strategy_id: str) -> RunnerRecords | None: ...

    def active_packages(self) -> list[str] | None: ...

    def listed(self, market: str, day: str, instruments: frozenset[str]) -> set[str] | None: ...

    def halted(self, market: str, start: str, end: str, instruments: frozenset[str]) -> dict[str, set[str]] | None: ...

    def package_readiness(
        self, market: str, at: datetime, packages: Sequence[Package],
    ) -> Mapping[str, Any] | None: ...


def _months(start: str, end: str) -> list[datetime]:
    first = date.fromisoformat(start).replace(day=1)
    last = date.fromisoformat(end)
    out: list[datetime] = []
    while first <= last:
        out.append(datetime(first.year, first.month, 1, tzinfo=UTC))
        first = (first.replace(day=28) + timedelta(days=4)).replace(day=1)
    return out


@dataclass
class StockcoreProbe:
    """lake(``stockcore``, 읽기 전용) + 러너 ``runtime.sqlite``(``mode=ro``) 판독."""

    lake_root: Path
    features_root: Path
    deployments: Sequence[tuple[Path, Sequence[Path]]] = ()
    #: Rust 준비도 탐침(``stock-research``) — None 이면 탐침을 돌리지 않는다(옵트인, 측정 안 됨 + 사유).
    readiness_bin: Path | None = None
    #: 탐침의 새 상태 폴더를 만들 곳(끝나면 지운다) — None 이면 시스템 임시 폴더. ``data/`` 를 주지 않는다.
    readiness_scratch: Path | None = None
    _no_trade: dict[tuple[str, str, str, frozenset[str]], dict[str, set[str]]] = field(
        default_factory=dict, init=False, repr=False
    )
    _coverage: dict[tuple[str, str], set[tuple[str, str]]] = field(default_factory=dict)
    _feature_months: dict[tuple[str, str], dict[str, set[str]]] = field(default_factory=dict)

    @staticmethod
    def _bars_partition(market: str, timeframe: str, day: str) -> str:
        import stockcore

        domain = stockcore.bars_partition(market, timeframe, day)
        if not domain.startswith(_BARS_DOMAIN_PREFIX):
            raise RuntimeError(f"bars 파티션 경로가 {_BARS_DOMAIN_PREFIX} 로 시작하지 않는다: {domain}")
        return domain[len(_BARS_DOMAIN_PREFIX) :]

    def coverage(self, market: str, day: str) -> set[tuple[str, str]]:
        import stockcore

        partition = self._bars_partition(market, "D1", day)
        if (partition, day) not in self._coverage:
            lineage = stockcore.lake_generation_lineage(str(self.lake_root), "bars", partition)
            by_day: dict[str, set[tuple[str, str]]] = defaultdict(set)
            if lineage is not None:
                coverage, _statuses = stockcore.bars_coverage_of(list(lineage["source_revisions"]))
                for timeframe, day_iso, sources in coverage:
                    if timeframe == "D1":
                        by_day[day_iso].update((src, scope) for src, scope in sources)
            for key, value in by_day.items():
                self._coverage[(partition, key)] = value
            self._coverage.setdefault((partition, day), set())
        return self._coverage[(partition, day)]

    def session_rows(self, market: str, start: str, end: str) -> dict[str, int]:
        import stockcore

        panel = stockcore.bars_daily_panel(str(self.lake_root), market, start, end, symbols=[])
        rows = {f"{k[:4]}-{k[4:6]}-{k[6:]}": int(v) for k, v in panel["session_rows"].items()}
        # A session nothing traded in (d1-session rule 6: volume 0 — KIS's previous-close carry-forward on a
        # halt / delisting / untraded day) is not a bar but a known session fact: it counts as covered, not as a gap.
        for day, n in (panel.get("d1_sessions", {}).get("no_trade_by_day") or {}).items():
            rows[day] = rows.get(day, 0) + int(n)
        return rows

    def day_partition(self, market: str, timeframe: str, day: str) -> bool:
        import stockcore

        partition = self._bars_partition(market, timeframe, day)
        return stockcore.lake_current_generation(str(self.lake_root), "bars", partition) is not None

    # features 월 파티션은 행을 dict 로 올리지 않는다(메모리 인벤토리 #18, 리드 2026-10-14 — kr_est 월 ~166k 행 ·
    # kr_status ~115k 행을 고유 날짜 몇 개를 얻으려 통째로 list[dict] 로 만들었다). stockcore 의 날짜 집계가 Rust 에서
    # 지금 generation 을 sha256 검증해 읽고(격리 파일 = RuntimeError, 커밋 없음 = None) 날짜·id 만 돌려준다.

    def market_feature_days(self, market: str, start: str, end: str) -> dict[str, set[str]]:
        import stockcore

        out: dict[str, set[str]] = defaultdict(set)
        for month in _months(start, end):
            partition = stockcore.market_features_partition(market, int(month.timestamp()) * _NS)
            days = stockcore.features_feature_days(str(self.features_root), partition, start, end)
            for feature_id, seen in (days or {}).items():
                out[str(feature_id)].update(seen)
        return out

    def instrument_set_days(self, market: str, set_name: str, start: str, end: str) -> set[str]:
        import stockcore

        out: set[str] = set()
        for month in _months(start, end):
            partition = stockcore.instrument_features_partition(market, set_name, int(month.timestamp()) * _NS)
            out.update(stockcore.features_set_days(str(self.features_root), partition, start, end) or ())
        return out

    def events_committed_ns(self, market: str, source: str, years: Sequence[int]) -> int | None:
        import stockcore

        latest: int | None = None
        for year in years:
            partition = f"market={market}/source={source}/period={year}"
            lineage = stockcore.lake_generation_lineage(str(self.lake_root), "events", partition)
            if lineage is not None:
                at = int(lineage["committed_at_ns"])
                latest = at if latest is None else max(latest, at)
        return latest

    def runner_candidate_days(self, market: str, start: str, end: str) -> set[str] | None:
        if not self.deployments:
            return None
        from stockbot.analysis.session_brief_inputs import (
            SUPPORTED_RUNTIME_SCHEMA_VERSIONS,
            _instrument_markets,
        )

        tz = _TZ[market]
        out: set[str] = set()
        for state_dir, configs in self.deployments:
            instruments, _notes = _instrument_markets(configs)
            ours = {iid for iid, (m, _sym) in instruments.items() if m == market}
            db = Path(state_dir) / "runtime.sqlite"
            if not ours or not db.exists():
                continue
            conn = sqlite3.connect(f"file:{db.as_posix()}?mode=ro", uri=True, timeout=0.25)
            try:
                conn.execute("PRAGMA query_only = 1")
                version = conn.execute("PRAGMA user_version").fetchone()[0]
                if version not in SUPPORTED_RUNTIME_SCHEMA_VERSIONS:
                    raise RuntimeError(f"러너 기록 판본 {version} — 지원 {SUPPORTED_RUNTIME_SCHEMA_VERSIONS}")
                for instrument_id, created in conn.execute(
                    "SELECT instrument_id, created_at_ns FROM candidate_record"
                ):
                    if instrument_id not in ours:
                        continue
                    day = datetime.fromtimestamp(int(created) / _NS, tz).date().isoformat()
                    if start <= day <= end:
                        out.add(day)
            finally:
                conn.close()
        return out

    # ── 패키지 요구 절 ──
    def deployment(self) -> DeploymentView | None:
        configs = [Path(c) for _state, cs in self.deployments for c in cs]
        return read_deployment(configs) if configs else None

    def d1_volumes(self, market: str, start: str, end: str, instruments: frozenset[str]) -> dict[str, dict[str, int]]:
        import stockcore

        if not instruments:
            return {}
        panel = stockcore.bars_daily_panel(str(self.lake_root), market, start, end, symbols=sorted(instruments))
        out: dict[str, dict[str, int]] = defaultdict(dict)
        for iid, bars in panel["bars"].items():
            for day, volume in zip(bars["days"], bars["volume"], strict=True):
                out[f"{day[:4]}-{day[4:6]}-{day[6:]}"][iid] = int(volume)
        # 같은 판독이 본 체결 없음 세션(d1-session 규칙 6 — 봉이 아닌 세션 사실).
        no_trade: dict[str, set[str]] = defaultdict(set)
        for iid, day in panel.get("d1_sessions", {}).get("no_trade") or []:
            if iid in instruments:
                no_trade[day].add(iid)
        self._no_trade[(market, start, end, instruments)] = dict(no_trade)
        return dict(out)

    def d1_no_trade(self, market: str, start: str, end: str, instruments: frozenset[str]) -> dict[str, set[str]]:
        """세션 → 그날 체결이 없던(거래량 0 행) 종목 — :meth:`d1_volumes` 와 같은 판독(없으면 그것을 먼저 읽는다)."""
        key = (market, start, end, instruments)
        if key not in self._no_trade:
            self.d1_volumes(market, start, end, instruments)
        return self._no_trade.get(key, {})

    def package_readiness(
        self, market: str, at: datetime, packages: Sequence[Package],
    ) -> Mapping[str, Any] | None:
        """``stock-research readiness`` — 배포 설정 하나로 러너를 새 상태 폴더에 부팅해 ``at`` 의 판정.
        배포 인자가 없으면 None(측정 안 함), 탐침이 없거나 실패하면 예외(사유는 호출자가 적는다)."""
        configs = [Path(c) for _state, cs in self.deployments for c in cs]
        if not configs:
            return None
        if len(configs) != 1:
            raise ValueError(f"배포 설정이 {len(configs)}개 — 탐침은 설정 하나로 러너 하나를 부팅한다")
        if self.readiness_bin is None:
            # 옵트인(리드 2026-10-08): 전 유니버스 부팅 한 번이 ~3.5 GB·4~6 분(release 실측 10-08)이라 매일 예약
            # 실행이 러너 옆에서 탐침을 돌리지 않는다 — `--readiness-bin` 을 준 실행만 판정한다.
            raise ProbeNotEnabled(
                "준비도 탐침이 아직 켜지지 않음(옵트인 — 한 번에 메모리 약 3.5 GB 를 써서 매일 실행은 여유를 확인한 뒤 켠다)"
            )
        binary = self.readiness_bin
        if not binary.is_file():
            raise FileNotFoundError(f"준비도 탐침 {binary} 가 설치돼 있지 않다")
        return readiness.run_probe(
            binary=binary, config=configs[0], packages=[(p.ref, p.source) for p in packages],
            market=market, at=at, scratch=self.readiness_scratch,
        )

    def minute_instruments(self, market: str, day: str) -> set[str]:
        import stockcore

        return set(stockcore.bars_instruments(str(self.lake_root), market, "M1", day))

    def session_buckets(
        self, dataset: str, market: str, timeframe: str, day: str, instruments: frozenset[str], buckets: int,
    ) -> int:
        """그 세션의 버킷 파티션 중 커밋된 수. 파티션 = 유니버스 종목이 놓이는 자리(``bars_partition_bucketed`` —
        ``quotes``·``bars_rest`` 도 같은 상대 경로, ``stock_stream::quotes::quotes_partition``)."""
        import stockcore

        partitions: set[str] = set()
        for iid in sorted(instruments):
            domain = stockcore.bars_partition_bucketed(market, timeframe, day, iid, buckets)
            if not domain.startswith(_BARS_DOMAIN_PREFIX):
                raise RuntimeError(f"bars 파티션 경로가 {_BARS_DOMAIN_PREFIX} 로 시작하지 않는다: {domain}")
            partitions.add(domain[len(_BARS_DOMAIN_PREFIX) :])
            if len(partitions) >= buckets:
                break
        return sum(
            stockcore.lake_current_generation(str(self.lake_root), dataset, p) is not None for p in partitions
        )

    def _runtime_dbs(self) -> list[tuple[Path, list[Path]]]:
        return [(Path(s) / "runtime.sqlite", [Path(c) for c in cs]) for s, cs in self.deployments
                if (Path(s) / "runtime.sqlite").exists()]

    def runner_records(self, market: str, start: str, end: str, strategy_id: str) -> RunnerRecords | None:
        if not self.deployments:
            return None
        from stockbot.analysis.session_brief_inputs import SUPPORTED_RUNTIME_SCHEMA_VERSIONS

        merged: RunnerRecords | None = None
        for db, configs in self._runtime_dbs():
            view = read_deployment(configs)
            if view is None:
                continue
            instruments = {iid: m for m, ids in view.universe.items() for iid in ids}
            read = read_runner_records(
                db, market=market, start=start, end=end, strategy_id=strategy_id, instruments=instruments,
                accounts=view.accounts, supported_versions=SUPPORTED_RUNTIME_SCHEMA_VERSIONS,
            )
            merged = read if merged is None else _merge_records(merged, read)
        return merged if merged is not None else RunnerRecords()

    def active_packages(self) -> list[str] | None:
        if not self.deployments:
            return None
        from stockbot.analysis.session_brief_inputs import SUPPORTED_RUNTIME_SCHEMA_VERSIONS

        out: list[str] = []
        for db, _configs in self._runtime_dbs():
            out.extend(read_active_packages(db, SUPPORTED_RUNTIME_SCHEMA_VERSIONS))
        return sorted(set(out))

    def _resolved(self, market: str, day: str, instruments: frozenset[str]) -> dict[str, str]:
        """종목 → 그날 종목 마스터 영구 id(판정된 것만). 종목 id = 배포의 instrument_id(= KIS 심볼)."""
        import stockcore

        if not instruments:
            return {}
        noon = datetime.combine(date.fromisoformat(day), datetime.min.time(), _TZ[market]) + timedelta(hours=12)
        verdicts = stockcore.symbol_resolve(
            str(self.lake_root), market, sorted(instruments), provider=SYMBOL_PROVIDER,
            at_ns=int(noon.timestamp()) * _NS,
        )
        return {str(v["symbol"]): str(v["instrument_id"]) for v in verdicts if v.get("status") == "RESOLVED"}

    def listed(self, market: str, day: str, instruments: frozenset[str]) -> set[str] | None:
        return set(self._resolved(market, day, instruments))

    def halted(self, market: str, start: str, end: str, instruments: frozenset[str]) -> dict[str, set[str]] | None:
        """세션(현지 날짜) → 거래정지 종목(``kr_status`` 수집 아침의 상태). 국장만 — 미장은 원천 없음(None)."""
        import stockcore

        if market != "KR":
            return None
        by_day: dict[str, set[str]] = defaultdict(set)
        seen: set[str] = set()
        # 날짜 = 한국 시각(KST, 서머타임 없음) — 수집 아침의 현지 날짜.
        offset = int(datetime(2026, 1, 1, tzinfo=_TZ[market]).utcoffset().total_seconds())
        for month in _months(start, end):
            partition = stockcore.instrument_features_partition(market, KR_STATUS_SET, int(month.timestamp()) * _NS)
            read = stockcore.features_value_days(
                str(self.features_root), partition, KR_STATUS_FEATURE, KR_STATUS_HALTED_CODE, start, end,
                utc_offset_s=offset,
            )
            if read is None:
                continue
            seen.update(read["seen"])
            for day, ids in read["matched"].items():
                by_day[day].update(str(i) for i in ids)
        out: dict[str, set[str]] = {}
        for day in sorted(seen):
            ids = by_day.get(day, set())
            reverse = {iid: sym for sym, iid in self._resolved(market, day, instruments).items()} if ids else {}
            out[day] = {reverse[i] for i in ids if i in reverse}
        return out


def _merge_records(a: RunnerRecords, b: RunnerRecords) -> RunnerRecords:
    """두 배포의 기록 합(같은 시장을 두 러너가 돌리는 일은 드물다 — 그래도 버리지 않는다)."""
    a.observed |= b.observed
    a.last_run = max(filter(None, (a.last_run, b.last_run)), default=None)
    for day, n in b.verdicts.items():
        a.verdicts[day] += n
    for day, caps in b.blocked.items():
        for cap, n in caps.items():
            a.blocked[day][cap] += n
    for day, caps in b.blocked_states.items():
        for cap, states in caps.items():
            for state, n in states.items():
                a.blocked_states[day][cap][state] += n
    for day, n in b.tape_age.items():
        a.tape_age[day] += n
    for day, names in b.undecidable.items():
        for name, n in names.items():
            a.undecidable[day][name] += n
    for day, row in b.scenarios.items():
        a.scenarios[day] = [x + y for x, y in zip(a.scenarios[day], row, strict=True)]
    a.positions += b.positions
    a.versions |= b.versions
    return a


# ── 축별 계수 ────────────────────────────────────────────────────────────────────────────
@dataclass
class _Tally:
    attempted: int = 0
    filled: int = 0
    per_date: dict[str, dict[str, int]] = field(default_factory=dict)
    last: str | None = None
    unreadable: str | None = None

    def add(self, day: str, filled: bool) -> None:
        self.attempted += 1
        self.filled += int(filled)
        self.per_date[day] = {"attempted": 1, "filled": int(filled)}
        if filled and (self.last is None or day > self.last):
            self.last = day

    def add_count(self, day: str, attempted: int, filled: int, **detail: Any) -> None:
        """종목·판정 단위 계수 — ``attempted``/``filled`` 는 그 세션의 분모·분자(임계 없음)."""
        self.attempted += attempted
        self.filled += filled
        self.per_date[day] = {"attempted": attempted, "filled": filled, **detail}
        if filled and (self.last is None or day > self.last):
            self.last = day


def _axis_window(axis: DataAxis, sessions: Sequence[str], count: int) -> list[str]:
    """그 축이 재는 세션 — 창 끝에서 ``lag_sessions`` 만큼 앞당긴 ``count`` 세션."""
    end = len(sessions) - axis.lag_sessions
    return list(sessions[max(0, end - count) : end])


def _measure(axis: DataAxis, window: Sequence[str], probe: LakeProbe, now: datetime, market: str) -> _Tally:
    tally = _Tally()
    if not window:
        tally.unreadable = "창에 세션이 없다(달력)"
        return tally
    kind, keys = axis.evidence.kind, axis.evidence.keys
    start, end = window[0], window[-1]
    if axis.freshness == FRESH_PERIODIC:
        if kind == EV_EVENTS_COMMIT:
            years = sorted({int(start[:4]), int(end[:4]), now.astimezone(UTC).year})
            at = probe.events_committed_ns(market, keys[0], years)
            begin_ns = int(datetime.combine(date.fromisoformat(start), datetime.min.time(), _TZ[market]).timestamp()) * _NS
            filled = at is not None and at >= begin_ns
            day = datetime.fromtimestamp(at / _NS, _TZ[market]).date().isoformat() if at else None
        elif kind == EV_MARKET_FEATURE:
            seen = probe.market_feature_days(market, start, end)
            days = sorted(d for fid, ds in seen.items() if fid.startswith(keys) for d in ds)
            filled, day = bool(days), (days[-1] if days else None)
        else:
            raise ValueError(f"{axis.id}: periodic 축이 모르는 증거 {kind}")
        tally.attempted, tally.filled = 1, int(filled)
        tally.per_date[end] = {"attempted": 1, "filled": int(filled)}
        tally.last = day if filled else None
        return tally
    if kind == EV_BARS_COVERAGE:
        source, scope = keys
        for day in window:
            tally.add(day, any(s == source and sc.startswith(scope) for s, sc in probe.coverage(market, day)))
    elif kind == EV_BARS_CROSS_SECTION:
        reference_start = (date.fromisoformat(end) - timedelta(days=CROSS_SECTION_REFERENCE_DAYS)).isoformat()
        rows = probe.session_rows(market, min(start, reference_start), end)
        floor = math.ceil(CROSS_SECTION_SHARE * max(rows.values(), default=0)) or 1
        for day in window:
            tally.add(day, rows.get(day, 0) >= floor)
    elif kind == EV_BARS_DAY_PARTITION:
        for day in window:
            tally.add(day, probe.day_partition(market, keys[0], day))
    elif kind == EV_MARKET_FEATURE:
        seen = probe.market_feature_days(market, start, end)
        for day in window:
            tally.add(day, any(fid.startswith(keys) and day in ds for fid, ds in seen.items()))
    elif kind == EV_INSTRUMENT_FEATURE_SET:
        # every named set must hold the session (a job that writes several sets is filled only when all are)
        days = set.intersection(*(probe.instrument_set_days(market, name, start, end) for name in keys))
        for day in window:
            tally.add(day, day in days)
    elif kind == EV_RUNNER_CANDIDATES:
        days = probe.runner_candidate_days(market, start, end)
        if days is None:
            tally.unreadable = "러너 배포 인자(--runtime-state · --shadow-config)가 없어 runtime.sqlite 를 읽지 않음"
            return tally
        for day in window:
            tally.add(day, day in days)
    else:
        raise ValueError(f"{axis.id}: 모르는 증거 {kind}")
    return tally


def _resolve(axis: DataAxis, tally: _Tally, window: Sequence[str]) -> tuple[str | None, str]:
    """(결손 사유 | None, 신선도)."""
    if tally.unreadable is not None:
        return REASON_ABSENT_IMPRINT, FRESHNESS_UNKNOWN
    if axis.freshness == FRESH_PERIODIC:
        return (None if tally.filled else REASON_ABSENT_DATA), FRESHNESS_NA
    if tally.filled == 0:
        return REASON_ABSENT_DATA, FRESHNESS_STALE
    fresh = tally.last == window[-1]
    if tally.filled < tally.attempted:
        return REASON_PARTIAL_FILL, (FRESHNESS_FRESH if fresh else FRESHNESS_STALE)
    return None, FRESHNESS_FRESH


# ── 패키지 요구 절 ──────────────────────────────────────────────────────────────────────────
#: 수집기 버킷 수 기본값(``stockcore.lake_constants()["intraday_default_buckets"]`` = 16,
#: ``shadow_config.rs`` "``buckets`` is the collector's bucket count, 16 by default").
_DEFAULT_BUCKETS = 16


def _producer_axis(market: str, kind: str, key: str | None = None) -> DataAxis | None:
    """같은 사실을 내는 가동 생산자 축(생산자·예약 작업·lag 의 단일 출처)."""
    for axis in axes_for(market=market):
        if axis.evidence.kind == kind and (key is None or key in axis.evidence.keys):
            return axis
    return None


def _lagged(calendar: Sequence[str], count: int, lag: int) -> list[str]:
    end = len(calendar) - lag
    return list(calendar[max(0, end - count) : end])


def _resolve_counts(tally: _Tally, window: Sequence[str]) -> tuple[str | None, str]:
    """종목·판정 단위 계수의 (결손 사유 | None, 신선도). 창 끝 세션이 0 이면 stale."""
    if tally.unreadable is not None:
        return REASON_ABSENT_IMPRINT, FRESHNESS_UNKNOWN
    if tally.filled == 0:
        return REASON_ABSENT_DATA, FRESHNESS_STALE
    fresh = bool(window) and tally.last == window[-1]
    if tally.filled < tally.attempted:
        return REASON_PARTIAL_FILL, (FRESHNESS_FRESH if fresh else FRESHNESS_STALE)
    if not fresh:
        return REASON_STALE, FRESHNESS_STALE
    return None, FRESHNESS_FRESH


def _section_row(
    *, row_id: str, stage: str, group: str, market: str, producer: str, task: str,
    consumers: Sequence[str], source: str, lag: int, kind: str, keys: Sequence[str],
    window: Sequence[str], tally: _Tally, note: str, extra: Mapping[str, Any] | None = None,
    reason: str | None = None, freshness: str | None = None,
) -> dict[str, Any]:
    """패키지 요구 절의 축 1행 — 생산자 축과 같은 필드(데스크 ``AXIS_FIELDS``) + ``group`` 과 출처 필드."""
    if reason is None and freshness is None:
        reason, freshness = _resolve_counts(tally, window)
    fill_rate = (tally.filled / tally.attempted) if tally.attempted else None
    text = note if tally.unreadable is None else f"{tally.unreadable} — {note}" if note else tally.unreadable
    return {
        "id": row_id,
        "stage": stage,
        "group": group,
        "producer": producer,
        "task": task,
        "consumers": list(consumers),
        "source": source,
        "market": market,
        "freshness_rule": FRESH_SESSION,
        "lag_sessions": lag,
        "evidence_kind": kind,
        "evidence_keys": list(keys),
        "always_present": False,
        "window": list(window),
        "attempted": tally.attempted,
        "filled": tally.filled,
        "fill_rate": round(fill_rate, 4) if fill_rate is not None else None,
        "last_seen_at": tally.last,
        "freshness_status": freshness,
        "status": (STATUS_OK if reason is None else STATUS_NOT_MEASURED if reason == REASON_RUNNER_DERIVED
                   else STATUS_GAP),
        "reason": reason,
        "note": text,
        "per_profile": {},
        "per_date": dict(sorted(tally.per_date.items())),
        **(extra or {}),
    }


def _guarded(tally: _Tally, fn: Any) -> None:
    """한 행의 판독 실패가 절 전체를 지우지 않는다 — 측정 불가로 남긴다."""
    try:
        fn()
    except Exception as exc:
        tally.unreadable = f"{type(exc).__name__}: {exc}"[:300]


def _cell(row: Mapping[str, Any] | None, day: str) -> str:
    """세션 판정표의 한 칸(lake 쪽)."""
    if row is None:
        return "unmeasured"
    if row["reason"] == REASON_RUNNER_DERIVED:
        return "runner_derived"
    if row["reason"] == REASON_ABSENT_PRODUCER:
        return "unbound"
    if day not in row["window"]:
        return "pending"
    counts = row["per_date"].get(day)
    if row["reason"] == REASON_ABSENT_IMPRINT or not counts or not counts.get("attempted"):
        return "unmeasured"
    if counts["filled"] == counts["attempted"]:
        return "ok"
    return "missing" if counts["filled"] == 0 else "partial"


def _runtime_cell(row: Mapping[str, Any] | None, day: str) -> str | None:
    if row is None or row["reason"] == REASON_ABSENT_IMPRINT:
        return None
    counts = row["per_date"].get(day)
    if not counts or not counts.get("attempted"):
        return None
    return "ok" if counts["filled"] == counts["attempted"] else "blocked"


def _runtime_tally(
    records: RunnerRecords | None, absent: str | None, window: Sequence[str], series: Mapping[str, int] | None,
    blocked_of: Any, detail: Any = None,
) -> _Tally:
    """러너가 돈 세션마다 판정 수(``series``, 기본 = 판정 수)와 막힌 수(``blocked_of(day)``)."""
    tally = _Tally()
    if absent is not None or records is None:
        tally.unreadable = absent or "러너 기록 없음"
        return tally
    for day in window:
        if day not in records.observed:
            tally.per_date[day] = {"attempted": 0, "filled": 0, "runner": "absent"}
            continue
        n = (records.verdicts if series is None else series).get(day, 0)
        if n == 0:
            tally.per_date[day] = {"attempted": 0, "filled": 0, "runner": "no_verdict"}
            continue
        tally.add_count(day, n, n - blocked_of(day), **(detail(day) if detail else {}))
    if tally.attempted == 0:
        tally.unreadable = "러너가 돈 세션에 판정 기록 0"
    return tally


def _d1_structural(
    tally: _Tally, market: str, window: Sequence[str], volumes: Mapping[str, Mapping[str, int]],
    universe: frozenset[str], probe: LakeProbe, read_start: str, read_end: str,
) -> tuple[dict[str, int], list[str]]:
    """일봉 축 계수 — 일봉 없는 유니버스 종목을 상장 전·거래정지·상폐·진짜 결손으로 가른다(결손만 분모에)."""
    notes: list[str] = []
    bars: dict[str, list[str]] = defaultdict(list)
    for day, names in volumes.items():
        for iid in names:
            bars[iid].append(day)
    first = {iid: min(days) for iid, days in bars.items()}
    last = {iid: max(days) for iid, days in bars.items()}
    try:
        no_trade = probe.d1_no_trade(market, read_start, read_end, universe)
    except Exception as exc:
        no_trade = {}
        notes.append(f"체결 없음 세션 판독 실패({type(exc).__name__}) — 무거래 구분 없음")
    try:
        halts = probe.halted(market, read_start, read_end, universe)
    except Exception as exc:
        halts = None
        notes.append(f"거래정지 판독 실패({type(exc).__name__}) — 정지 구분 없음")
    if halts is None and market == "KR" and not notes:
        notes.append("거래정지 원천 없음 — 정지 구분 없음")
    status_days = sorted(halts) if halts else []
    if halts is not None and window and (not status_days or status_days[-1] < window[0]):
        notes.append("창 뒤 kr_status 관측 없음 — 정지 구분 못 함")

    def halted(iid: str, day: str) -> bool:
        for seen in status_days:
            if seen >= day and iid in halts[seen]:  # type: ignore[index]
                return not any(day <= b <= seen for b in bars.get(iid, ()))
        return False

    totals = dict.fromkeys(STRUCTURAL_CLASSES, 0)
    master_failed = False
    for day in window:
        present = universe & volumes.get(day, {}).keys()
        missing = sorted(universe - present)
        try:
            listed = probe.listed(market, day, frozenset(missing)) if missing else set()
        except Exception:
            listed = None
        master_failed = master_failed or listed is None
        classes: dict[str, list[str]] = {c: [] for c in (*STRUCTURAL_CLASSES, "gap")}
        for iid in missing:
            if iid in no_trade.get(day, ()):
                kind = STRUCT_NO_TRADE
            elif iid in first and day < first[iid]:
                kind = STRUCT_PRELISTING
            elif halted(iid, day):
                kind = STRUCT_HALTED
            elif (iid not in last or day > last[iid]) and (listed is None or iid not in listed):
                kind = STRUCT_DELISTED
            else:
                kind = "gap"
            classes[kind].append(iid)
        for kind in STRUCTURAL_CLASSES:
            totals[kind] += len(classes[kind])
        tally.add_count(
            day, len(present) + len(classes["gap"]), len(present),
            **{kind: len(classes[kind]) for kind in STRUCTURAL_CLASSES}, gap_first=classes["gap"][:5],
        )
    if master_failed:
        notes.append("종목 마스터 판독 실패 — 상폐 = 마지막 일봉 뒤 규칙만")
    return totals, notes


def _package_section(
    market: str, sessions: int, calendar: Sequence[str], probe: LakeProbe, refs: Sequence[str],
) -> tuple[list[dict[str, Any]], dict[str, Any], list[str]]:
    """활성 패키지 선언 입력 × 시장 × 최근 세션 → (축 행, ``package`` 블록, 오류)."""
    errors: list[str] = []
    rows: list[dict[str, Any]] = []
    packages: list[Package] = []
    for ref in refs:
        try:
            packages.append(load_package(ref))
        except Exception as exc:
            errors.append(f"package {ref}: {type(exc).__name__}: {exc}"[:300])
    base_window = _lagged(calendar, sessions, 0)
    block: dict[str, Any] = {
        "requested": list(refs),
        "packages": [p.to_dict() for p in packages],
        "runtime_active": None,
        "runtime_active_note": None,
        "deployment": None,
        "sessions": {},
        "not_applicable": [],
    }
    try:
        active = probe.active_packages()
    except Exception as exc:
        active = None
        errors.append(f"package runtime_active: {type(exc).__name__}: {exc}"[:300])
    block["runtime_active"] = active
    if active is not None:
        live = {a.rsplit("=", 1)[0] for a in active if not a.endswith("=RETIRED")}
        stray = [p.ref for p in packages if p.ref not in live]
        if stray:
            block["runtime_active_note"] = (
                f"잰 패키지 {stray} 는 러너 레지스트리의 현재 배포 집합이 아니다(배포 = {active}) — "
                "선언 입력은 같은 원문에서 읽었고, 러너 판정 기록(runtime 행)은 그 전략의 기록 버전을 versions 에 적는다"
            )
    if not packages:
        tally = _Tally(unreadable="패키지 원문을 하나도 읽지 못했다")
        rows.append(_section_row(
            row_id="pkg.load", stage=STAGE_SCAN, group=GROUP_PACKAGE, market=market, producer="strategies/packages",
            task="-", consumers=(_RUNNER_RS,), source=SOURCE_RUNNER, lag=0, kind=EV_UNBOUND, keys=list(refs),
            window=base_window, tally=tally, note="; ".join(errors),
        ))
        return rows, block, errors

    try:
        view = probe.deployment()
    except Exception as exc:
        view = None
        errors.append(f"package deployment: {type(exc).__name__}: {exc}"[:300])
    universe: frozenset[str] = view.universe.get(market, frozenset()) if view is not None else frozenset()
    if view is not None:
        block["deployment"] = {
            "universe": len(universe), "lane_timeframes": sorted(view.lane_timeframes),
            "lane_tape": view.tape(market), "derived_facts": sorted(view.derived_facts),
            "weekly_from_daily": view.weekly_from_daily, "quotes": view.quotes_source,
            "tails": list(view.tails.get(market, ())), "notes": list(view.notes),
        }
    no_view = "배포 설정(--shadow-config)을 읽지 못했다 — 유니버스·레인·파생 결합을 모른다"
    no_universe = no_view if view is None else (
        None if universe else f"배포 유니버스에 {market} 종목이 없다(shadow config instruments)"
    )

    # 패키지들의 선언을 capability 하나로 묶는다(같은 capability 를 둘이 선언해도 축은 하나)
    merged: dict[str, dict[str, Any]] = {}
    for package in packages:
        for req in package.requirements:
            slot = merged.setdefault(req.capability, {"req": req, "required": False, "by": [], "stage": STAGE_SCAN,
                                                      "strategies": set()})
            slot["required"] = slot["required"] or req.required
            slot["by"].append(f"{package.ref}:{'required' if req.required else 'optional'}")
            slot["strategies"].add(package.strategy_id)
            if (req.timeframe and req.timeframe in package.trigger_tfs) or req.capability == "SESSION.ACTIVITY":
                slot["stage"] = STAGE_ENTRY
        if package.coordinates.get("target") == "NONE":
            block["not_applicable"].append(
                f"{package.ref}: scenario.coordinates.target = NONE — 시나리오 target·RR 결측은 계약(DAT-14 ②)"
            )

    d1_axis = _producer_axis(market, EV_BARS_COVERAGE)
    m1_axis = _producer_axis(market, EV_BARS_DAY_PARTITION, "M1")
    d1_lag = d1_axis.lag_sessions if d1_axis else 0
    m1_lag = m1_axis.lag_sessions if m1_axis else 0
    d1_window = _lagged(calendar, sessions, d1_lag)
    m1_window = _lagged(calendar, sessions, m1_lag)
    span = sorted(set(d1_window) | set(m1_window))
    volumes: dict[str, dict[str, int]] = {}
    volume_error: str | None = None
    # 상장 전(창 앞 LISTING_LOOKBACK_DAYS)·상폐(창 뒤 최신 완료 세션까지)를 가르려고 창보다 넓게 읽는다
    read_start = (date.fromisoformat(span[0]) - timedelta(days=LISTING_LOOKBACK_DAYS)).isoformat() if span else ""
    read_end = calendar[-1] if calendar else ""
    if universe and span:
        try:
            volumes = probe.d1_volumes(market, read_start, read_end, universe)
        except Exception as exc:
            volume_error = f"{type(exc).__name__}: {exc}"[:300]
            errors.append(f"pkg D1 판독: {volume_error}")

    minute_tally: _Tally | None = None

    def minute_seed() -> _Tally:
        tally = _Tally()
        if no_universe or volume_error:
            tally.unreadable = no_universe or volume_error
            return tally

        def count() -> None:
            for day in m1_window:
                traded = {iid for iid, v in volumes.get(day, {}).items() if v > 0}
                if not traded:
                    tally.per_date[day] = {"attempted": 0, "filled": 0, "note": "그 세션 일봉이 없어 거래 종목 분모를 못 정함"}
                    continue
                tally.add_count(day, len(traded), len(probe.minute_instruments(market, day) & traded))
            if tally.attempted == 0:
                tally.unreadable = "창 세션들의 일봉이 없어 분모를 못 정함"

        _guarded(tally, count)
        return tally

    for cap, slot in merged.items():
        req: Requirement = slot["req"]
        stage = slot["stage"]
        extra = {
            "capability": cap, "required": slot["required"], "required_by": slot["by"],
            "max_staleness_ms": req.max_staleness_ms, "warmup_bars": req.warmup_bars,
            "derived_from": list(DERIVED_INPUTS.get(cap, ())),
        }
        tf = cap.removeprefix("OHLCV.") if cap.startswith("OHLCV.") else None
        common = {"row_id": f"pkg.{cap}", "stage": stage, "group": GROUP_PACKAGE, "market": market,
                  "consumers": (_RUNNER_RS,)}
        if tf == "D1":
            tally = _Tally()
            if no_universe or volume_error:
                tally.unreadable = no_universe or volume_error
            elif not d1_window:
                tally.unreadable = "창에 세션이 없다(달력)"
            structural: dict[str, int] = dict.fromkeys(STRUCTURAL_CLASSES, 0)
            d1_notes: list[str] = []
            if tally.unreadable is None:
                structural, d1_notes = _d1_structural(
                    tally, market, d1_window, volumes, universe, probe, read_start, read_end,
                )
            rows.append(_section_row(
                **common, producer=d1_axis.producer if d1_axis else "-", task=d1_axis.task if d1_axis else "-",
                source=d1_axis.source if d1_axis else SOURCE_KIS, lag=d1_lag, kind=EV_UNIVERSE_D1, keys=("D1",),
                window=d1_window, tally=tally, extra={**extra, "structural": structural},
                note="분모 = 배포 유니버스(shadow config instruments) 중 그 세션 일봉이 있는 종목 + 진짜 결손. 일봉 없는 종목은 "
                     "상장 전(첫 일봉 전, 창 앞 120일부터) · 거래정지(kr_status 58 — 그날, 또는 일봉 없이 이어진 뒤의 관측) · "
                     "상폐(마지막 일봉 뒤 ∧ 종목 마스터가 그날 판정 못 함)로 따로 세고(per_date·structural), 그 밖만 결손이다. "
                     "러너 일봉 = lake D1(LAKE_D1)" + "".join(f" · {n}" for n in d1_notes),
            ))
        elif tf is None or tf == "W1":
            bound = view is not None and (
                (tf == "W1" and view.weekly_from_daily) or (tf is None and cap in view.derived_facts)
            )
            tally = _Tally()
            if view is None:
                tally.unreadable = no_view
                reason, fresh, note = None, None, "러너가 파생하는 입력 — 배포 결합 여부를 모른다"
            elif bound:
                reason, fresh = REASON_RUNNER_DERIVED, FRESHNESS_NA
                note = ("러너 안에서만 계산 — lake 산출물이 없다(입력 행과 runtime 행이 대신 잰다)"
                        if tf is None else "주봉 = 일봉 집계(weekly_from_daily) — lake W1 없음, 입력은 pkg.OHLCV.D1 행")
            else:
                reason, fresh = REASON_ABSENT_PRODUCER, FRESHNESS_NA
                note = ("배포가 결합하지 않은 선언 — runner.derivations.facts·weekly_from_daily 밖"
                        "(deploy.rs plan 의 unbound)")
            rows.append(_section_row(
                **common, extra=extra, producer=_DERIVE, task=_RUNNER_TASK, source=SOURCE_RUNNER, lag=0,
                kind=EV_RUNNER_DERIVED if bound else EV_UNBOUND, keys=(cap,), window=base_window, tally=tally,
                note=note, reason=reason, freshness=fresh,
            ))
        else:
            tally = _Tally()
            reason = fresh = None
            if view is not None and tf not in view.lane_timeframes:
                reason, fresh = REASON_ABSENT_PRODUCER, FRESHNESS_NA
            else:
                minute_tally = minute_tally or minute_seed()
                tally = minute_tally
            tape = view.tape(market) if view is not None else "?"
            rows.append(_section_row(
                **common, extra=extra, producer=m1_axis.producer if m1_axis else "-", task=m1_axis.task if m1_axis else "-",
                source=SOURCE_KIS, lag=m1_lag, kind=EV_UNIVERSE_MINUTE_SEED if reason is None else EV_UNBOUND,
                keys=("M1", tf), window=m1_window, tally=tally, reason=reason, freshness=fresh,
                note=(f"배포 bar_lanes.timeframes 에 {tf} 가 없다 — 레인이 만들어지지 않는다" if reason else
                      f"장중 {tf} 레인 = {tape} 테이프 롤업(라이브 = deploy.live_tape 행), 부팅 시드 = lake bars/tf=M1 — "
                      "분모 = 그 세션 거래(D1 거래량>0) 유니버스 종목, 분자 = 그 세션 분봉 이력이 있는 종목. "
                      f"신선도 예산 {req.max_staleness_ms} ms 는 장중 나이라 lake 세션으로 재지 않는다(runtime 행)"),
            ))

    # 배포 입력: 호가(진입 계획 게이트) · 장중 꼬리 테이프
    if view is not None:
        tally = _Tally()
        reason = fresh = None
        if view.quotes_source == "LAKE":
            buckets = view.quotes_buckets or _DEFAULT_BUCKETS

            def quotes() -> None:
                if no_universe:
                    tally.unreadable = no_universe
                    return
                for day in base_window:
                    n = probe.session_buckets(QUOTES_DATASET, market, "S1", day, universe, buckets)
                    tally.add_count(day, 1, int(n > 0), buckets=n)

            _guarded(tally, quotes)
        else:
            reason, fresh = REASON_ABSENT_PRODUCER, FRESHNESS_NA
        rows.append(_section_row(
            row_id="deploy.quotes", stage=STAGE_ENTRY, group=GROUP_DEPLOYMENT, market=market,
            producer="rust/stock-stream/src/quotes.rs", task=_COLLECTOR_TASK, consumers=(_RUNNER_RS,),
            source=SOURCE_KIS, lag=0, kind=EV_SESSION_BUCKETS, keys=(QUOTES_DATASET, "S1"), window=base_window,
            tally=tally, reason=reason, freshness=fresh,
            extra={"capability": None, "required": True, "required_by": ["deployment:runner.quotes"]},
            note=("진입 계획 게이트의 호가(runner.quotes LAKE) — 세션 버킷 파티션 커밋 여부만, 종목 커버리지는 "
                  "재지 않는다(HOT 종목만 수집)" if reason is None else
                  f"runner.quotes = {view.quotes_source} — 호가 없음이면 진입 계획이 없다(shadow_config.rs)"),
        ))
        tape = view.tape(market)
        dataset = TAPE_DATASET.get(tape)
        tally = _Tally()
        reason = fresh = None
        if dataset is None or tape not in view.tails.get(market, ()):
            reason, fresh = REASON_ABSENT_PRODUCER, FRESHNESS_NA
        else:

            def live_tape() -> None:
                if no_universe:
                    tally.unreadable = no_universe
                    return
                for day in base_window:
                    n = probe.session_buckets(dataset, market, tape, day, universe, _DEFAULT_BUCKETS)
                    tally.add_count(day, 1, int(n > 0), buckets=n)

            _guarded(tally, live_tape)
        rows.append(_section_row(
            row_id="deploy.live_tape", stage=STAGE_ENTRY, group=GROUP_DEPLOYMENT, market=market,
            producer="rust/stock-stream/src/tape.rs" if tape == "M1" else "rust/stock-stream/src/pipeline.rs",
            task=_COLLECTOR_TASK, consumers=(_RUNNER_RS,), source=SOURCE_KIS, lag=0, kind=EV_SESSION_BUCKETS,
            keys=(dataset or "?", tape), window=base_window, tally=tally, reason=reason, freshness=fresh,
            extra={"capability": None, "required": True, "required_by": ["deployment:runner.feeds"]},
            note=(f"장중 레인·세션 활동의 라이브 원천({dataset} {tape}) — 러너가 이끄는 수집기(--rest-tape 포함)가 돌 때만 "
                  "쌓인다. 세션 버킷 커밋 여부만" if reason is None else
                  f"runner.feeds 에 {market} {tape} TAIL 이 없다 — 장중 레인이 라이브로 차지 않는다"),
        ))

    # 러너 판정 기록
    strategies = sorted({p.strategy_id for p in packages})
    has_target = {p.strategy_id for p in packages if p.coordinates.get("target", "NONE") != "NONE"}
    runtime_rows: dict[str, dict[str, Any]] = {}
    for strategy_id in strategies:
        start, end = (base_window[0], base_window[-1]) if base_window else ("", "")
        records: RunnerRecords | None = None
        absent: str | None = None
        if not base_window:
            absent = "창에 세션이 없다(달력)"
        else:
            try:
                records = probe.runner_records(market, start, end, strategy_id)
            except Exception as exc:
                absent = f"{type(exc).__name__}: {exc}"[:300]
                errors.append(f"runtime {strategy_id}: {absent}")
            if absent is None and records is None:
                absent = "러너 배포 인자(--runtime-state · --shadow-config)가 없어 runtime.sqlite 를 읽지 않음"
            elif absent is None and records is not None and not records.observed:
                absent = (f"러너 미가동 — 창 {start}..{end} 에 {market} decision_run 없음"
                          f"(마지막 기록 {records.last_run or '없음'})")
        prefix = "runtime." if len(strategies) == 1 else f"runtime.{strategy_id}."
        tail_note = ""
        if records is not None and records.observed and base_window[-1] not in records.observed:
            tail_note = f" · 마지막 세션 {base_window[-1]} 러너 미가동"
        versions = sorted(records.versions) if records is not None else []

        def counted(series: Mapping[str, int] | None, blocked_of: Any, *, detail: Any = None,
                    absent: str | None = absent, records: RunnerRecords | None = records) -> _Tally:
            return _runtime_tally(records, absent, base_window, series, blocked_of, detail)

        for cap, slot in merged.items():
            if not slot["required"] or strategy_id not in slot["strategies"]:
                continue
            tally = counted(
                None, lambda day, c=cap, r=records: r.blocked.get(day, {}).get(c, 0) if r else 0,
                detail=lambda day, c=cap, r=records: {
                    "blocked_states": dict(r.blocked_states.get(day, {}).get(c, {})) if r else {}},
            )
            row = _section_row(
                row_id=f"{prefix}{cap}", stage=slot["stage"], group=GROUP_RUNTIME, market=market,
                producer=_RUNNER_RS, task=_RUNNER_TASK, consumers=("rust/stock-host/src/surface_http/runtime/review.rs",),
                source=SOURCE_RUNNER, lag=0, kind=EV_RUNNER_VERDICTS, keys=("no_trade_record", "ENTRY_PM_INTENT"),
                window=base_window, tally=tally,
                extra={"capability": cap, "required": True, "required_by": slot["by"], "versions": versions},
                note=("판정(no_trade_record + ENTRY_PM_INTENT) 중 'blocked required capabilities' 에 이 capability 가 "
                      f"없는 비율 — 러너가 본 사용 가능성(신선도 {slot['req'].max_staleness_ms} ms 포함){tail_note}"),
            )
            rows.append(row)
            runtime_rows[cap] = row
        tally = counted(None, lambda day, r=records: r.tape_age.get(day, 0) if r else 0)
        rows.append(_section_row(
            row_id=f"{prefix}tape_age", stage=STAGE_ENTRY, group=GROUP_RUNTIME, market=market,
            producer=_RUNNER_RS, task=_RUNNER_TASK, consumers=("rust/stock-host/src/surface_http/runtime/review.rs",),
            source=SOURCE_RUNNER, lag=0, kind=EV_RUNNER_VERDICTS, keys=("no_trade_record", "market event old"),
            window=base_window, tally=tally, extra={"capability": None, "required": True, "versions": versions},
            note=f"판정 중 시장 사건 시계 낡음('market event … old, new risk stops')으로 막히지 않은 비율{tail_note}",
        ))
        need_target = strategy_id in has_target
        scen = records.scenarios if records is not None else {}
        tally = counted(
            {d: v[0] for d, v in scen.items()},
            lambda day, sc=scen, i=2 if need_target else 1: (sc[day][0] - sc[day][i]) if day in sc else 0,
        )
        if tally.unreadable == "러너가 돈 세션에 판정 기록 0":
            tally.unreadable = "러너가 돈 세션에 새 시나리오 0"
        rows.append(_section_row(
            row_id=f"{prefix}scenario_coordinates", stage=STAGE_SCENARIO, group=GROUP_RUNTIME, market=market,
            producer=_RUNNER_RS, task=_RUNNER_TASK, consumers=("rust/stock-host/src/surface_http/scenario.rs",),
            source=SOURCE_RUNNER, lag=0, kind=EV_RUNNER_SCENARIOS, keys=("candidate_record",),
            window=base_window, tally=tally, extra={"capability": None, "required": True, "versions": versions},
            note=("그 세션에 준비된 시나리오 중 entry·stop" + ("·target" if need_target else "")
                  + " 좌표가 다 있는 비율" + ("" if need_target else " — target 은 패키지가 NONE 으로 선언(결측이 계약)")
                  + tail_note),
        ))
        positions = records.positions if records is not None else 0
        for row_id, stage, what in (
            ("entry_inputs", STAGE_ENTRY,
             "진입 판정 입력값(rvol_band·tick_rvol·session_turnover·호가 스프레드) 각인 자리 없음 — 판정 기록은 사실 id 와 "
             "read 해시뿐(candidate_record.decision.read), decisions.v1 Parquet 생산자 없음(TODO: 필드 목록 확정)"),
            ("manage_inputs", STAGE_MANAGE,
             ("보유 0 — 관리 판정이 없다" if positions == 0 else
              "관리 판정 입력 각인 자리 미확정 — position_state.state_json 필드 목록 미확정, decisions.v1 Parquet 생산자 "
              "없음(TODO)")),
        ):
            tally = _Tally(unreadable=absent or what)
            rows.append(_section_row(
                row_id=f"{prefix}{row_id}", stage=stage, group=GROUP_RUNTIME, market=market, producer=_RUNNER_RS,
                task=_RUNNER_TASK, consumers=("rust/stock-host/src/surface_http/runtime/review.rs",),
                source=SOURCE_RUNNER, lag=0, kind=EV_RUNNER_NOT_IMPRINTED, keys=(row_id,), window=base_window,
                tally=tally, extra={"capability": None, "required": True, "versions": versions,
                                    "positions": positions},
                note="" if absent else "러너 판정 기록에 이 입력의 값이 남지 않는다",
            ))

    block["readiness"] = _readiness_block(
        market, calendar, probe, packages, view, universe, volumes, volume_error, read_start, read_end, errors,
    )

    # 세션 판정표(필수 capability 만)
    package_rows = {row["capability"]: row for row in rows if row["group"] == GROUP_PACKAGE and row.get("capability")}
    for day in base_window:
        cells: dict[str, dict[str, str | None]] = {}
        for cap, slot in merged.items():
            if slot["required"]:
                cells[cap] = {"lake": _cell(package_rows.get(cap), day), "runtime": _runtime_cell(runtime_rows.get(cap), day)}
        gap = sorted(c for c, v in cells.items()
                     if v["lake"] in ("missing", "partial", "unbound") or v["runtime"] == "blocked")
        unknown = sorted(c for c, v in cells.items() if c not in gap and (
            v["lake"] in ("pending", "unmeasured") or (v["lake"] == "runner_derived" and v["runtime"] is None)))
        verdict = VERDICT_GAP if gap else VERDICT_UNKNOWN if unknown else VERDICT_COMPLETE
        block["sessions"][day] = {"verdict": verdict, "gap": gap, "unknown": unknown, "cells": cells}
    return rows, block, errors


def _structural_on(
    market: str, day: str, universe: frozenset[str], volumes: Mapping[str, Mapping[str, int]],
    probe: LakeProbe, read_start: str, read_end: str, errors: list[str],
) -> dict[str, str]:
    """종목 → ``day`` 의 lake 구조 사유(:data:`package_readiness.STRUCTURAL_REASONS`) — 일봉 축과 같은 판독
    (거래량 0 행 = 무거래 · ``kr_status`` 의 그날 이후 첫 관측 = 정지 · 첫 일봉이 그날 뒤 = 상장 전)."""
    out: dict[str, str] = {}
    first: dict[str, str] = {}
    for d in sorted(volumes):
        for iid in volumes[d]:
            first.setdefault(iid, d)
    try:
        no_trade = probe.d1_no_trade(market, read_start, read_end, universe).get(day, set())
    except Exception as exc:
        no_trade = set()
        errors.append(f"readiness 무거래 판독: {type(exc).__name__}: {exc}"[:300])
    try:
        halts = probe.halted(market, read_start, read_end, universe) or {}
    except Exception as exc:
        halts = {}
        errors.append(f"readiness 거래정지 판독: {type(exc).__name__}: {exc}"[:300])
    seen = next((d for d in sorted(halts) if d >= day), None)
    for iid in universe:
        if iid in first and day < first[iid]:
            out[iid] = readiness.REASON_NOT_YET_LISTED
        elif seen is not None and iid in halts[seen] and iid not in volumes.get(day, {}):
            out[iid] = readiness.REASON_HALTED
        elif iid in no_trade or volumes.get(day, {}).get(iid) == 0:
            out[iid] = readiness.REASON_NO_TRADE
    return out


def _readiness_block(
    market: str, calendar: Sequence[str], probe: LakeProbe, packages: Sequence[Package],
    view: DeploymentView | None, universe: frozenset[str], volumes: Mapping[str, Mapping[str, int]],
    volume_error: str | None, read_start: str, read_end: str, errors: list[str],
) -> dict[str, Any]:
    """``package.readiness`` — 최근 완료 세션 개장 5분 전의 러너 판정(모듈 머리말)."""
    session = calendar[-1] if calendar else None
    prior = calendar[-2] if len(calendar) >= 2 else None
    if session is None:
        return readiness.not_measured(None, None, "시장 달력의 완료 세션이 없다")
    try:
        at = readiness.probe_instant(market, session)
    except Exception as exc:
        return readiness.not_measured(session, None, f"개장 시각을 못 정함: {type(exc).__name__}: {exc}"[:300])
    if view is None:
        return readiness.not_measured(session, at, "배포 설정(--shadow-config)을 읽지 못했다")
    fn = getattr(probe, "package_readiness", None)
    if fn is None:
        return readiness.not_measured(session, at, "이 판독기에 준비도 탐침이 없다")
    try:
        report = fn(market, at, packages)
    except ProbeNotEnabled as exc:
        # 꺼 둔 것은 오류가 아니다 — 사람이 읽는 사유만 싣는다.
        return readiness.not_measured(session, at, str(exc))
    except Exception as exc:
        reason = f"{type(exc).__name__}: {exc}"[:300]
        errors.append(f"readiness: {reason}")
        return readiness.not_measured(session, at, reason)
    if report is None:
        return readiness.not_measured(session, at, "배포 인자(--runtime-state · --shadow-config)가 없어 탐침을 돌리지 않음")
    structural: dict[str, str] = {}
    if prior is not None and volume_error is None:
        structural = _structural_on(market, prior, universe, volumes, probe, read_start, read_end, errors)
    return readiness.summarize(
        report, market=market, session=session, prior_session=prior, at=at, structural=structural,
    )


def build_data_completeness(
    *,
    market: str = "KR",
    sessions: int = DEFAULT_SESSIONS,
    probe: LakeProbe,
    now: datetime | None = None,
    packages: Sequence[str] = (),
) -> dict[str, Any]:
    """요구 입력표 × 최근 ``sessions`` 거래일의 lake·런타임 → ``data_completeness.v1`` 리포트.

    ``packages`` (``ID@VERSION`` 또는 ``strategy.toml`` 경로)를 주면 패키지 요구 절을 더한다(모듈 머리말)."""
    if sessions <= 0:
        raise ValueError("sessions must be >= 1")
    moment = (now or datetime.now(UTC)).astimezone(UTC)
    started = time.perf_counter()
    errors: list[str] = []
    calendar = calendar_sessions(market, moment, sessions + 1)
    baseline = calendar[-1] if calendar else None
    if baseline is None:
        errors.append(f"{market} 시장 달력을 읽지 못했다 — 창을 정할 수 없다")

    axis_rows: list[dict[str, Any]] = []
    by_reason: dict[str, int] = defaultdict(int)
    observed: set[str] = set()
    axis_ms: dict[str, int] = {}
    for axis in axes_for(market=market):
        window = _axis_window(axis, calendar, sessions)
        axis_started = time.perf_counter()
        try:
            tally = _measure(axis, window, probe, moment, market)
        except Exception as exc:  # 한 축의 판독 실패가 리포트 전체를 지우지 않는다 — 측정 불가로 남긴다
            tally = _Tally(unreadable=f"{type(exc).__name__}: {exc}"[:300])
        axis_ms[axis.id] = _elapsed_ms(axis_started)
        if tally.unreadable is not None:
            errors.append(f"{axis.id}: {tally.unreadable}")
        observed.update(tally.per_date)
        reason, freshness = _resolve(axis, tally, window)
        status = STATUS_OK if reason is None else STATUS_GAP
        if reason is not None:
            by_reason[reason] += 1
        fill_rate = (tally.filled / tally.attempted) if tally.attempted else None
        axis_rows.append({
            "id": axis.id,
            "stage": axis.stage,
            "producer": axis.producer,
            "task": axis.task,
            "consumers": list(axis.consumers),
            "source": axis.source,
            "market": axis.market,
            "freshness_rule": axis.freshness,
            "lag_sessions": axis.lag_sessions,
            "evidence_kind": axis.evidence.kind,
            "evidence_keys": list(axis.evidence.keys),
            "always_present": False,
            "window": list(window),
            "attempted": tally.attempted,
            "filled": tally.filled,
            "fill_rate": round(fill_rate, 4) if fill_rate is not None else None,
            "last_seen_at": tally.last,
            "freshness_status": freshness,
            "status": status,
            "reason": reason,
            "note": tally.unreadable or axis.note,
            "per_profile": {},
            "per_date": dict(sorted(tally.per_date.items())),
            "group": GROUP_PRODUCER,
        })

    package_block: dict[str, Any] | None = None
    package_ms: int | None = None
    if packages:
        package_started = time.perf_counter()
        section, package_block, section_errors = _package_section(market, sessions, calendar, probe, packages)
        package_ms = _elapsed_ms(package_started)
        errors.extend(section_errors)
        for row in section:
            observed.update(day for day, counts in row["per_date"].items() if counts.get("attempted"))
            if row["reason"] is not None:
                by_reason[row["reason"]] += 1
        axis_rows.extend(section)

    gap_ids = [row["id"] for row in axis_rows if row["status"] == STATUS_GAP]

    def counts(rows: Sequence[Mapping[str, Any]]) -> dict[str, int]:
        return {
            "total": len(rows),
            "ok": sum(1 for r in rows if r["status"] == STATUS_OK),
            "gap": sum(1 for r in rows if r["status"] == STATUS_GAP),
            "not_measured": sum(1 for r in rows if r["status"] == STATUS_NOT_MEASURED),
        }

    by_stage = {stage: counts([r for r in axis_rows if r["stage"] == stage]) for stage in STAGES}
    by_group = {group: counts([r for r in axis_rows if r["group"] == group]) for group in GROUPS}
    return {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": moment.isoformat(),
        "market": market,
        "window": {
            "sessions_requested": sessions,
            "sessions_observed": sorted(observed),
            "profiles_observed": [],
            "calendar_latest_session": baseline,
            "baseline_session": baseline,
            "baseline_basis": BASELINE_CALENDAR,
            "candidate_files": [],
        },
        "requirements": requirements_summary(),
        "axes": axis_rows,
        "summary": {
            "total_axes": len(axis_rows),
            "ok": sum(1 for r in axis_rows if r["status"] == STATUS_OK),
            "gaps": len(gap_ids),
            "not_measured": sum(1 for r in axis_rows if r["status"] == STATUS_NOT_MEASURED),
            "by_reason": dict(sorted(by_reason.items())),
            "by_stage": by_stage,
            "actionable": sum(by_reason.get(r, 0) for r in ACTIONABLE_REASONS),
            "actionable_axis_ids": [r["id"] for r in axis_rows if r["reason"] in ACTIONABLE_REASONS],
            "gap_axis_ids": gap_ids,
            "by_group": by_group,
            "package_sessions": (
                {day: s["verdict"] for day, s in package_block["sessions"].items()} if package_block else None
            ),
            "package_readiness": (
                readiness.summary_line(package_block.get("readiness")) if package_block else None
            ),
        },
        "package": package_block,
        "drift": {},
        "errors": errors,
        # 어디에 시간이 갔나(리드 2026-10-14 — KR 실행이 10-06 1초 → 10-14 529초로 늘었다): 축마다 · 패키지 절 · 전체(ms),
        # 그리고 이 프로세스의 정점 메모리. 판정에는 쓰지 않는다(관측).
        "timings": {
            "total_ms": _elapsed_ms(started),
            "axes_ms": axis_ms,
            "package_ms": package_ms,
            **_peak_memory(),
        },
    }


def _elapsed_ms(since: float) -> int:
    return round((time.perf_counter() - since) * 1000)


def _peak_memory() -> dict[str, Any]:
    """이 프로세스의 정점 메모리(바이트) — Windows = 정점 작업 집합(psutil ``peak_wset``), 그 밖 = ``ru_maxrss``.
    재지 못하면 None 과 그 까닭(관측 칸이라 리포트를 막지 않는다)."""
    try:
        import psutil

        peak = getattr(psutil.Process().memory_info(), "peak_wset", None)
        if peak is not None:
            return {"peak_rss_bytes": int(peak), "peak_rss_basis": "peak_working_set"}
    except Exception as exc:  # 관측 칸: 까닭을 남기고 리포트는 계속
        return {"peak_rss_bytes": None, "peak_rss_basis": f"psutil 판독 실패 — {type(exc).__name__}"}
    try:
        import resource

        usage = int(resource.getrusage(resource.RUSAGE_SELF).ru_maxrss)
    except Exception as exc:
        return {"peak_rss_bytes": None, "peak_rss_basis": f"ru_maxrss 판독 실패 — {type(exc).__name__}"}
    # ru_maxrss 단위 = Linux 킬로바이트 · macOS 바이트.
    return {"peak_rss_bytes": usage if sys.platform == "darwin" else usage * 1024, "peak_rss_basis": "ru_maxrss"}


def format_completeness_summary(report: Mapping[str, Any]) -> str:
    """표준출력 요약 — 결손 축을 사유별로 묶어 그대로 보여준다(숨김 0)."""
    summary = report.get("summary", {})
    window = report.get("window", {})
    lines = [
        f"data_completeness {report.get('market')} — "
        f"축 {summary.get('total_axes')}개 · 결손 {summary.get('gaps')}개(조치 {summary.get('actionable')}) "
        f"(기준 세션 {window.get('baseline_session')})",
    ]
    by_reason = summary.get("by_reason", {})
    for reason in GAP_REASONS:
        if reason not in by_reason:
            continue
        ids = [row["id"] for row in report.get("axes", []) if row.get("reason") == reason]
        lines.append(f"  [{reason}] {by_reason[reason]}축: {', '.join(ids)}")
    by_group = summary.get("by_group") or {}
    if by_group:
        lines.append("  묶음: " + " · ".join(
            f"{g} {v['ok']}/{v['total']} 정상" + (f"(러너 내부 {v['not_measured']})" if v.get("not_measured") else "")
            for g, v in by_group.items() if v.get("total")))
    package = report.get("package")
    if package:
        refs = [p["ref"] for p in package.get("packages", [])] or package.get("requested")
        lines.append(f"  패키지 {', '.join(refs)} · 러너 레지스트리 배포 {package.get('runtime_active')}")
        if package.get("runtime_active_note"):
            lines.append(f"    ※ {package['runtime_active_note']}")
        ready = package.get("readiness") or {}
        if ready:
            lines.append(f"  준비도({ready.get('session')} 개장 전 {ready.get('probe_at')}) — {ready.get('status')}"
                         + (f": {ready.get('reason')}" if ready.get("reason") else ""))
            for ref, slot in (ready.get("packages") or {}).items():
                counts = slot["instruments"]
                lines.append(
                    f"    {ref}: 진입 가능 {counts['entry_eligible']} · 차단 {counts['blocked']} · "
                    f"테이프 대기 {counts['awaiting_live_tape']}(lake 준비 {counts['lake_ready']}) · "
                    f"모름 {counts['unknown']} / {counts['total']}"
                )
                for cap, row in slot["capabilities"].items():
                    if row.get("verdict") == readiness.NOT_READY:
                        lines.append(f"      {cap} {'필수' if row['required'] else '선택'} "
                                     f"{row['action_when_missing']}: {row['not_ready']} {row['reasons']}")
        for day, s in (package.get("sessions") or {}).items():
            detail = (f" 결손 {', '.join(s['gap'])}" if s["gap"] else "") + (
                f" 미확인 {', '.join(s['unknown'])}" if s["unknown"] else "")
            lines.append(f"    {day} {s['verdict']}{detail}")
        for row in report.get("axes", []):
            if row.get("group") in (GROUP_PACKAGE, GROUP_DEPLOYMENT, GROUP_RUNTIME) and row.get("attempted"):
                lines.append(f"    {row['id']}: {row['filled']}/{row['attempted']} "
                             f"({(row['fill_rate'] or 0) * 100:.1f}%) {row['reason'] or 'ok'}")
    for err in report.get("errors", []):
        lines.append(f"  ! {err}")
    return "\n".join(lines)


__all__ = [
    "CROSS_SECTION_REFERENCE_DAYS",
    "CROSS_SECTION_SHARE",
    "DEFAULT_SESSIONS",
    "FRESHNESS_FRESH",
    "FRESHNESS_NA",
    "FRESHNESS_STALE",
    "FRESHNESS_UNKNOWN",
    "GAP_REASONS",
    "GROUPS",
    "GROUP_DEPLOYMENT",
    "GROUP_PACKAGE",
    "GROUP_PRODUCER",
    "GROUP_RUNTIME",
    "REASON_ABSENT_DATA",
    "REASON_ABSENT_IMPRINT",
    "REASON_ABSENT_PRODUCER",
    "REASON_PARTIAL_FILL",
    "REASON_RUNNER_DERIVED",
    "REASON_STALE",
    "SCHEMA_VERSION",
    "STATUS_GAP",
    "STATUS_OK",
    "VERDICT_COMPLETE",
    "VERDICT_GAP",
    "VERDICT_UNKNOWN",
    "LakeProbe",
    "StockcoreProbe",
    "build_data_completeness",
    "calendar_latest_completed_session",
    "calendar_sessions",
    "data_completeness_dir",
    "format_completeness_summary",
]
