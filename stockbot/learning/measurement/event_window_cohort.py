"""L4 이벤트 창 코호트 — **창 안에서 한 진입과 창 밖에서 한 진입의 net R 을 비교**한다(가중 0).

## 왜 있나

``trade.infra.runtime.event_window_stamp`` 는 진입 1건마다 "이 진입이 알려진 일정 이벤트(FOMC·
CPI·KR 옵션만기·MSCI 리밸·실적시즌)의 창 안이었나"를 ``entry_meta["event_window"]`` 로 **기록만**
하고, 그 모듈 스스로 "나중에 창 안/밖 진입의 net R 을 비교할 수 있게 한다"고 적어 두었다. 그
비교기가 없었다 — 즉 기록은 쌓이는데 **아무도 읽지 않는 관측**이었고, 창 게이트를 켤지 말지는
영원히 판정 불가였다. 이 모듈이 그 소비자다(생산자만 만들고 멈추지 않는다).

## 관측 단위 = DAY_LEVEL 처치, 표본 단위 = 청산된 거래

이벤트 창은 그날 모든 종목에 같은 값이라 종목 간 대조가 없다(스탬프 자신이
``analysis_unit="DAY_LEVEL"`` 로 각인한다). 그래서 후보 태그 2x2 경로
(``reject_tracker.tag_day_stratified``)로 보내지 않는다 — 여기서 세는 것은 **그 처치 아래에서
실제로 청산된 거래**이고, 값은 계획이 아니라 실체결 net R(``TRADE_CLOSED`` 의
``pnl.realized_r_multiple`` = net/(R·수량))이다.

## 재사용(재구현 아님)

* 원장 → 거래 조립 = ``read_trade_events_span`` + ``build_closed_trades``(exit_attribution)
* 팔별 기술통계(n·승률·평균 net R) = ``build_cohort_stats``(shrinkage 0 = raw 평균 · 같은 자격
  판정: ``alpha_eligible`` ∧ 유한 realized_r)
* 유의성 = ``newey_west_t`` / ``iid_t``(``trade.shared.quant.direction_grade`` 커널)
* 판정 어휘 = 같은 커널의 ``UNDETECTABLE_AT_THIS_N``/``NOT_SIGNIFICANT``/``SIGNIFICANT_*``

``direction_grade.conclude`` 를 직접 부르지 않는 이유는 그 함수가 ``DirectionGradeContract``
(revision·features·분위·지평 — 종목 등급 축 전용)를 요구하기 때문이다. 그 계약을 가짜로 채워
넣으면 리포트가 자기와 무관한 계약을 싣게 된다. 임계 3개만 이 리포트가 소유하고
(:class:`EventWindowCohortContract`) 계산 커널과 어휘는 전부 공유한다.

## 결과를 보기 전에 고정한 것(원칙 E)

* 팔별 표본 하한 = 저장소가 이미 쓰는 코호트 셀 하한(``SITUATION_COHORT_MIN_N`` = 10). 새 숫자를
  지어내지 않는다. 하한 미만이면 **양쪽 다** ``UNDETECTABLE_AT_THIS_N`` 이고 부분 표본의 평균으로
  방향을 말하지 않는다.
* 유의 임계 = |NW t| >= 2.0, Bartlett lag = 3(인접 3건 — 같은 날 진입이 붙어 있는 클러스터 폭).
* 두 팔의 **차이**에는 유의성을 붙이지 않는다. 팔별 NW t 는 "그 팔의 평균 net R 이 0 인가"를 볼
  뿐 차이의 표준오차가 아니다. 차이는 기술 수치(``delta_mean_net_r``)로만 내고, 창 게이트 승격은
  이 리포트가 아니라 owner 가 판정한다(가중 0 불변).

## 정직성

* 스탬프가 없는 거래(스탬프 배선 이전 · 실패로 ``None``)는 **어느 팔에도 넣지 않는다** —
  ``unstamped`` 로 세어 진행도를 드러낸다(창 밖으로 강등하면 대조군이 오염된다).
* 창 종류별 팔은 "그 종류의 창 안" vs "어떤 창에도 없음"만 비교한다. 다른 종류의 창 안에서 한
  진입은 그 종류 비교에서 제외한다(처치가 섞이면 무엇을 잰 것인지 말할 수 없다).

주문·가중 무접촉. 순수 계산 + 판독 전용 I/O(측정물).
"""
from __future__ import annotations

import math
import statistics
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from stockbot.learning.direction_grade import (
    ARM_NOT_SIGNIFICANT,
    ARM_SIGNIFICANT_NEGATIVE,
    ARM_SIGNIFICANT_POSITIVE,
    ARM_UNDETECTABLE,
    iid_t,
    newey_west_t,
    round_or_none,
)
from stockbot.learning.exit_attribution.closed_trade_builder import build_closed_trades
from stockbot.learning.exit_attribution.cohort_report import (
    SITUATION_COHORT_MIN_N,
    read_trade_events_span,
)
from stockbot.learning.trade_journal_cohort import build_cohort_stats
from stockbot.shared.contracts.trade_journal import ClosedTrade, TradeEvent, TradeStatus
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json

EVENT_WINDOW_COHORT_SCHEMA = "event_window_cohort.v1"
#: 산출 파일명(``data/observe/`` 아래 — 워커 슬롯이 루트를 주입한다).
EVENT_WINDOW_COHORT_FILENAME = "event_window_cohort.json"

#: 팔 이름. 창 밖 = 대조군.
ARM_INSIDE = "inside_event_window"
ARM_OUTSIDE = "outside_event_window"
#: 종합 판정 — 두 팔이 다 하한을 넘었을 때만 "쟀다"고 말한다.
VERDICT_UNDETECTABLE = ARM_UNDETECTABLE
VERDICT_MEASURED = "MEASURED"

#: 진입 저널에서 스탬프가 사는 자리(``event_window_stamp`` 계약).
_ENTRY_META_KEY = "entry_meta"
_STAMP_KEY = "event_window"
_WOULD_BLOCK_KEY = "would_block"

_CAVEATS = (
    "이벤트 창은 DAY_LEVEL 처치다 — 같은 날 진입들은 독립 표본이 아니고, NW(Bartlett) 보정은 "
    "인접 클러스터만 다룬다. 표본이 며칠에 몰려 있으면 유의성은 여전히 낙관적이다.",
    "두 팔의 차이(delta_mean_net_r)에는 유의성을 붙이지 않는다 — 팔별 NW t 는 각 팔의 평균이 "
    "0 인가를 볼 뿐 차이의 표준오차가 아니다.",
    "이 리포트는 관측이다. 창 게이트의 가중은 0 이며 판정이 나와도 자동으로 올라가지 않는다.",
)


class EventWindowCohortError(ValueError):
    """리포트 계약 위반. 조용한 강등 대신 fail-loud."""


@dataclass(frozen=True)
class EventWindowCohortContract:
    """이 리포트가 소유하는 임계 3개(계산 커널·어휘는 공유). 결과를 보기 전에 고정한다."""

    min_trades: int = SITUATION_COHORT_MIN_N
    min_abs_t: float = 2.0
    newey_west_lag: int = 3
    significance_estimator: str = "newey_west_bartlett"
    #: 진입·사이징·랭킹에 들어가는 몫. 판정이 나와도 자동으로 올라가지 않는다(owner 판정).
    weight: float = 0.0

    def __post_init__(self) -> None:
        if self.min_trades < 1:
            raise EventWindowCohortError("min_trades must be >= 1")
        if not (self.min_abs_t > 0):
            raise EventWindowCohortError("min_abs_t must be positive")
        if self.newey_west_lag < 0:
            raise EventWindowCohortError("newey_west_lag must be >= 0")
        if self.weight != 0.0:
            raise EventWindowCohortError("event window observation must stay weight 0")

    def to_dict(self) -> dict[str, Any]:
        return {
            "min_trades": self.min_trades,
            "min_abs_t": self.min_abs_t,
            "newey_west_lag": self.newey_west_lag,
            "significance_estimator": self.significance_estimator,
            "weight": self.weight,
        }


@dataclass(frozen=True)
class EventWindowArm:
    """한 팔의 net R 판정. ``conclusion`` 은 표본이 하한을 넘은 뒤에만 유의성을 말한다."""

    arm: str
    n_trades: int
    required_trades: int
    mean_net_r: float | None
    win_rate: float | None
    t_iid: float | None
    t_newey_west: float | None
    conclusion: str
    detail: Mapping[str, Any] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return {
            "arm": self.arm,
            "n_trades": self.n_trades,
            "required_trades": self.required_trades,
            "mean_net_r": round_or_none(self.mean_net_r, 4),
            "win_rate": round_or_none(self.win_rate, 4),
            "t_iid": round_or_none(self.t_iid, 3),
            "t_newey_west": round_or_none(self.t_newey_west, 3),
            "conclusion": self.conclusion,
            "detail": dict(sorted(self.detail.items())),
        }


@dataclass(frozen=True)
class EventWindowCohortReport:
    schema_version: str
    generated_at_utc: str
    contract: dict[str, Any]
    population: dict[str, Any]
    arms: tuple[EventWindowArm, ...]
    by_kind: tuple[dict[str, Any], ...]
    delta_mean_net_r: float | None
    verdict: str
    blank_reason: str | None = None
    caveats: tuple[str, ...] = _CAVEATS

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "generated_at_utc": self.generated_at_utc,
            "contract": self.contract,
            "population": self.population,
            "arms": [arm.to_dict() for arm in self.arms],
            "by_kind": list(self.by_kind),
            "delta_mean_net_r": round_or_none(self.delta_mean_net_r, 4),
            "verdict": self.verdict,
            "blank_reason": self.blank_reason,
            "caveats": list(self.caveats),
        }


# ── 스탬프 판독 ──────────────────────────────────────────────────────────────

def event_window_kinds(trade: ClosedTrade) -> tuple[str, ...] | None:
    """이 거래 진입 시각의 활성 창 종류들. 스탬프가 없으면 ``None``(창 밖과 **다른 사실**).

    빈 튜플 = "확인했는데 창이 없었다"(대조군), ``None`` = "확인한 적이 없다"(표본 제외).
    """
    meta = trade.entry.feature_snapshot.get(_ENTRY_META_KEY)
    if not isinstance(meta, Mapping):
        return None
    stamp = meta.get(_STAMP_KEY)
    if not isinstance(stamp, Mapping):
        return None
    raw = stamp.get(_WOULD_BLOCK_KEY)
    if not isinstance(raw, (list, tuple)):
        return None  # 스탬프는 있는데 목록이 없다 = 계약 위반 기록 → 지어내지 않고 제외
    return tuple(sorted({str(item) for item in raw if str(item).strip()}))


def _arm_key(trade: ClosedTrade) -> str | None:
    kinds = event_window_kinds(trade)
    if kinds is None:
        return None  # honest-skip(build_cohort_stats 의 미상 축 규약과 동일)
    return ARM_INSIDE if kinds else ARM_OUTSIDE


def _kind_key(kind: str):
    """그 종류의 창 안 vs 어떤 창에도 없음. 다른 종류의 창 안은 제외(처치 혼합 금지)."""

    def key(trade: ClosedTrade) -> str | None:
        kinds = event_window_kinds(trade)
        if kinds is None:
            return None
        if kind in kinds:
            return ARM_INSIDE
        return ARM_OUTSIDE if not kinds else None

    return key


def _net_r(trade: ClosedTrade) -> float | None:
    pnl = trade.outcome.pnl if trade.outcome is not None else None
    value = pnl.realized_r_multiple if pnl is not None else None
    # bool 제외(True 가 1.0 으로 오염) · 비수치·비유한 제외 — ``build_cohort_stats`` 와 같은 규약.
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    return float(value) if math.isfinite(float(value)) else None


def _series(trades: Sequence[ClosedTrade], key) -> dict[str, list[float]]:
    """팔별 net R 시계열(진입 결정 시각 오름차순 — NW 자기상관 보정은 순서가 있어야 뜻이 있다).

    자격 판정은 ``build_cohort_stats`` 와 **같은 계약**(alpha_eligible ∧ 유한 realized_r)이고,
    두 경로가 갈라지지 않는지는 :func:`_arm` 이 n 을 대조해 fail-loud 로 잠근다.
    """
    out: dict[str, list[float]] = {}
    for trade in sorted(trades, key=lambda t: str(t.entry.entry_decision_ts)):
        if not trade.alpha_eligible:
            continue
        arm = key(trade)
        if not arm:
            continue
        value = _net_r(trade)
        if value is None:
            continue
        out.setdefault(arm, []).append(value)
    return out


def _arm(
    name: str,
    values: Sequence[float],
    stats_n: int | None,
    win_rate: float | None,
    *,
    contract: EventWindowCohortContract,
    detail: Mapping[str, Any] | None = None,
) -> EventWindowArm:
    if stats_n is not None and stats_n != len(values):
        # 두 자격 경로(코호트 커널 vs 시계열)가 갈라졌다 = 계약 드리프트. 숫자를 내지 않는다.
        raise EventWindowCohortError(
            f"eligibility drift on arm {name}: cohort n={stats_n} vs series n={len(values)}"
        )
    if not values:
        return EventWindowArm(
            arm=name, n_trades=0, required_trades=contract.min_trades, mean_net_r=None,
            win_rate=None, t_iid=None, t_newey_west=None, conclusion=ARM_UNDETECTABLE,
            detail=dict(detail or {}),
        )
    mean = statistics.fmean(values)
    t_nw = newey_west_t(values, lag=contract.newey_west_lag)
    conclusion = ARM_UNDETECTABLE
    if len(values) >= contract.min_trades:
        if t_nw is None or abs(t_nw) < contract.min_abs_t:
            conclusion = ARM_NOT_SIGNIFICANT
        else:
            conclusion = ARM_SIGNIFICANT_POSITIVE if t_nw > 0 else ARM_SIGNIFICANT_NEGATIVE
    return EventWindowArm(
        arm=name, n_trades=len(values), required_trades=contract.min_trades, mean_net_r=mean,
        win_rate=win_rate, t_iid=iid_t(values), t_newey_west=t_nw, conclusion=conclusion,
        detail=dict(detail or {}),
    )


def build_event_window_cohort_report(
    events: Iterable[TradeEvent],
    *,
    generated_at_utc: str,
    contract: EventWindowCohortContract | None = None,
    malformed_events: int = 0,
) -> EventWindowCohortReport:
    """TradeEvent[] → 창 안/밖 net R 코호트 리포트(순수·결정론).

    같은 입력 → 같은 dict. 표본이 없어도 리포트는 나온다 — "아직 없다"와 "쟀는데 차이 없다"는
    화면에서 같은 그림이면 안 되고, 그 구분은 ``verdict``/``blank_reason`` 이 소유한다.
    """
    c = contract or EventWindowCohortContract()
    trades = build_closed_trades(events)
    closed = [t for t in trades if t.status is TradeStatus.CLOSED]
    eligible = [t for t in trades if t.alpha_eligible and _net_r(t) is not None]
    stamped = [t for t in eligible if event_window_kinds(t) is not None]

    stats = {row.setup_archetype: row for row in build_cohort_stats(
        trades, shrinkage_k=0.0, key_fn=_arm_key,
    )}
    series = _series(trades, _arm_key)
    arms = tuple(
        _arm(
            name,
            series.get(name, []),
            stats[name].n if name in stats else None,
            stats[name].win_rate if name in stats else None,
            contract=c,
        )
        for name in (ARM_INSIDE, ARM_OUTSIDE)
    )
    by_arm = {arm.arm: arm for arm in arms}

    kinds = sorted({kind for t in stamped for kind in (event_window_kinds(t) or ())})
    by_kind: list[dict[str, Any]] = []
    for kind in kinds:
        key = _kind_key(kind)
        kind_stats = {row.setup_archetype: row for row in build_cohort_stats(
            trades, shrinkage_k=0.0, key_fn=key,
        )}
        kind_series = _series(trades, key)
        inside = _arm(
            ARM_INSIDE, kind_series.get(ARM_INSIDE, []),
            kind_stats[ARM_INSIDE].n if ARM_INSIDE in kind_stats else None,
            kind_stats[ARM_INSIDE].win_rate if ARM_INSIDE in kind_stats else None,
            contract=c, detail={"event_kind": kind},
        )
        control = by_arm[ARM_OUTSIDE]
        by_kind.append({
            "event_kind": kind,
            "inside": inside.to_dict(),
            "control_arm": ARM_OUTSIDE,
            "control_n_trades": control.n_trades,
            "delta_mean_net_r": round_or_none(
                None if inside.mean_net_r is None or control.mean_net_r is None
                else inside.mean_net_r - control.mean_net_r, 4,
            ),
        })

    inside_arm, outside_arm = by_arm[ARM_INSIDE], by_arm[ARM_OUTSIDE]
    measured = (
        inside_arm.n_trades >= c.min_trades and outside_arm.n_trades >= c.min_trades
    )
    delta = (
        inside_arm.mean_net_r - outside_arm.mean_net_r
        if measured and inside_arm.mean_net_r is not None and outside_arm.mean_net_r is not None
        else None
    )
    blank_reason = None
    if not measured:
        blank_reason = (
            f"창 안 {inside_arm.n_trades}건 · 창 밖 {outside_arm.n_trades}건 — 두 팔이 각각 "
            f"{c.min_trades}건을 넘기 전에는 창 안팎의 net R 차이를 말하지 않습니다."
        )
    return EventWindowCohortReport(
        schema_version=EVENT_WINDOW_COHORT_SCHEMA,
        generated_at_utc=generated_at_utc,
        contract=c.to_dict(),
        population={
            "trades_total": len(trades),
            "closed_trades": len(closed),
            "eligible_trades": len(eligible),
            "stamped_trades": len(stamped),
            # 스탬프 없는 청산 거래 = 배선 이전 기록·스탬프 실패. 창 밖으로 강등하지 않는다.
            "unstamped_trades": len(eligible) - len(stamped),
            "malformed_events_skipped": malformed_events,
        },
        arms=arms,
        by_kind=tuple(by_kind),
        delta_mean_net_r=delta,
        verdict=VERDICT_MEASURED if measured else VERDICT_UNDETECTABLE,
        blank_reason=blank_reason,
    )


def settle_event_window_cohort(
    *,
    generated_at_utc: str,
    log_dir: str | Path,
    observe_dir: str | Path,
    contract: EventWindowCohortContract | None = None,
) -> EventWindowCohortReport:
    """원장 파티션을 읽어 리포트를 만들고 ``data/observe/`` 에 영속한다. 네트워크 0 · 주문 0.

    입력은 이미 쌓인 ``trade_events`` 파티션뿐이라 재수집·재계산이 없고 반복 실행이 멱등이다
    (같은 원장 → 같은 파일). 비교 arm 북(LLM 반사실 파티션)은 읽지 않는다 — 그 북은 선택 계보가
    다른 모집단이라 창 처치와 섞이면 무엇을 잰 것인지 말할 수 없다.
    """
    events, malformed = read_trade_events_span(log_dir)
    report = build_event_window_cohort_report(
        events, generated_at_utc=generated_at_utc, contract=contract,
        malformed_events=malformed,
    )
    path = Path(observe_dir) / EVENT_WINDOW_COHORT_FILENAME
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, report.to_dict())
    return report


# ── 판독·투영(데스크 소비자) ─────────────────────────────────────────────────

def load_event_window_cohort(observe_dir: str | Path) -> dict[str, Any] | JsonStateRead:
    """리포트 판독. 부재·손상을 **구분해서** 돌려준다(둘 다 빈 카드로 뭉개지 않는다)."""
    raw = read_json_state(Path(observe_dir) / EVENT_WINDOW_COHORT_FILENAME)
    if raw is JsonStateRead.MISSING:
        return JsonStateRead.MISSING
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        return JsonStateRead.UNREADABLE
    return raw


def project_event_window_cohort(payload: dict[str, Any] | JsonStateRead) -> dict[str, Any]:
    """API 투영. 부재·손상·구스키마를 서로 다른 ``status`` 와 사유로 낸다."""
    if payload is JsonStateRead.MISSING:
        return {
            "status": "MISSING",
            "blank_reason": (
                "이벤트 창 코호트 리포트가 아직 없습니다 — 분석 워커 슬롯 첫 실행 전입니다"
                "(하루 1회 · 청산 원장만 소비 · 네트워크 0 · 주문 0)."
            ),
            "report": None,
        }
    if payload is JsonStateRead.UNREADABLE or not isinstance(payload, dict):
        return {
            "status": "UNREADABLE",
            "blank_reason": "리포트 파일을 읽지 못했습니다(손상) — 빈 표로 위장하지 않습니다.",
            "report": None,
        }
    if payload.get("schema_version") != EVENT_WINDOW_COHORT_SCHEMA:
        return {
            "status": "UNSUPPORTED",
            "blank_reason": (
                f"리포트 schema 가 {payload.get('schema_version')!r} 입니다 — "
                f"이 화면은 {EVENT_WINDOW_COHORT_SCHEMA} 만 읽습니다."
            ),
            "report": None,
        }
    return {"status": "OK", "blank_reason": payload.get("blank_reason"), "report": payload}


__all__ = [
    "ARM_INSIDE",
    "ARM_OUTSIDE",
    "EVENT_WINDOW_COHORT_FILENAME",
    "EVENT_WINDOW_COHORT_SCHEMA",
    "VERDICT_MEASURED",
    "VERDICT_UNDETECTABLE",
    "EventWindowArm",
    "EventWindowCohortContract",
    "EventWindowCohortError",
    "EventWindowCohortReport",
    "build_event_window_cohort_report",
    "event_window_kinds",
    "load_event_window_cohort",
    "project_event_window_cohort",
    "settle_event_window_cohort",
]
