"""US-1 — 미장 스크린 **forward 판정 등록·정산부**.

## 왜 정산보다 등록이 먼저인가

미장 가격 원장(``UsMarketOhlcvStore``)은 2026-08-23 에 신설돼 완료 세션을 축적한다. 아직 +21일이
도래하지 않았더라도 결과를 본 뒤 지표를 바꾸는 길은 먼저 막아야 한다 — KR §SC-2 와 같은 이유로
스크린이 나올 때마다 그날의 예측을 계약과 함께 등록한다. 정산기는 거래소 캘린더상 +5/+21/+63
세션이 도래하고 그 구간의 날짜 원장이 모두 있을 때만 ``NEXT_OPEN_TO_CLOSE`` 를 계산한다.

## 판정 계약 (결과 확인 **전** 고정 — 2026-08-23)

* **primary = +21거래일 · ``NEXT_OPEN_TO_CLOSE`` · 전 단면 rank-IC(Spearman)** — KR §SC-2 와 같다.
  두 시장에서 다른 지표를 쓰면 "미장이 국장보다 낫다"를 비교할 근거가 사라진다.
* 판정 시점 = **월 단위 독립 관측 12개**(≈1년) 축적 후 mean IC 의 t ≥ 2. 그 전에는 어떤 방향도
  결론이 아니다(겹치는 21일 창은 서로 독립이 아니므로 월 1관측으로 환산해 센다).
* secondary(참고) = 5분위 스프레드 · +5/+63 지평 · 상위/중위 2군 비교.
* 이 계약을 바꾸려면 사유를 ``us_flow/plan.md`` 에 등재해야 한다.

## 계약 동결 (소급 변경 차단 — 2026-08-23 quant 감사 A5)

계약을 사후에 갈아끼우면 위 규율이 통째로 무의미해진다(등록은 구 계약으로 해놓고 판정만 새 계약으로
하면 그게 곧 사후 선택이다). 그래서 두 겹으로 막는다.

1. **등록 항목마다 ``contract_hash``** — 그 등재일의 예측이 **어느 계약 아래에서** 이뤄졌는지 항목이
   스스로 들고 있다. 문서 상단 계약이 바뀌어도 옛 항목의 결속은 남는다.
2. **문서 레벨 계약은 첫 기록 시 동결** — 이후 다른 계약으로 쓰려 하면 :class:`UsForwardContractChanged`
   로 **fail-loud** 한다. 정말 바꿔야 하면 호출자가 ``allow_contract_change=True`` 를 명시해야 하고,
   그때 ``contract_revision`` 이 1 오르며 구 계약은 ``contract_history`` 에 보존된다(등록 항목의
   ``contract_hash`` 로 어느 항목이 어느 revision 소속인지 추적 가능).

``frozen_at`` 은 리터럴이 아니라 **그 계약이 이 문서에 처음 기록된 날**이다 — 코드에 날짜를 박아
두면 계약을 바꾼 뒤에도 옛 날짜가 남아 "그때 고정했다"는 거짓이 된다.

## 이 파일이 담는 것 / 담지 않는 것

담는 것 = 등재일별 **예측 등록**(어느 스냅샷을, 어느 계약으로, 상위 N 은 누구였나), 각 지평의
``PENDING``/``MEASURED`` 상태, 전 단면 rank-IC·5분위와 상위/중위군 참고 통계다. 담지 **않는** 것 =
전 단면 점수 사본이다 — 그것은 스냅샷(분석 lake ``core_screen``)이 이미 갖고 있고, 두 곳에 두면 정산이
어느 쪽을 믿을지 갈린다. 정산기는 등록의 등재일로 lake 의 그날 스냅샷을 읽는다(``snapshot_file`` = 기록
당시 위치 표기).

## 정직 규약

* 원장 세션이 부족하면 값을 만들지 않고 지평을 ``PENDING`` 으로 둔다. 종목별 봉 결측·가격 이상·
  조정기준 불연속은 drop 사유와 표본 수로 남긴다.
* 등록은 upsert 다(같은 등재일 재실행 = 그 항목만 교체). 스냅샷이 남아 있으므로 어떤 항목도
  스냅샷에서 재생 가능하다 — 원장이 아니라 파생물이다.
* 이미 ``MEASURED`` 인 지평은 불변 스냅샷·원장으로 계산된 파생값이므로 재실행 때 보존한다. 아직
  ``PENDING`` 인 지평만 도래 여부를 다시 확인한다.
"""
from __future__ import annotations

import hashlib
import json
import math
import statistics
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from itertools import pairwise
from pathlib import Path
from typing import Any

from stockbot.learning.information_coefficient import spearman_ic
from stockbot.shared.contracts.core_screen import (
    CORE_SCREEN_PRESENT,
    FAMILY_MOMENTUM,
    MARKET_US,
    CoreScreenSnapshot,
    read_core_screen,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.paths import us_core_screen_forward_path
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.strategies.us_core_screen import has_corporate_action_jump

US_CORE_SCREEN_FORWARD_SCHEMA = "us_core_screen_forward.v1"

# 측정 지평(거래일) — 주·월·분기 상당(KR DEFAULT_HORIZONS 와 같은 축).
DEFAULT_HORIZONS: tuple[int, ...] = (5, 21, 63)

PRIMARY_HORIZON_DAYS = 21
BASIS_NEXT_OPEN_TO_CLOSE = "NEXT_OPEN_TO_CLOSE"
PRIMARY_ESTIMATOR = "rank_ic_spearman"
REQUIRED_MONTHLY_OBSERVATIONS = 12
SCORE_LAYER = "L1"

STATUS_PENDING = "PENDING"
STATUS_MEASURED = "MEASURED"

GROUP_TOP = "TOP"
GROUP_CONTROL = "CONTROL"

DROP_NO_NEXT_OPEN = "NO_NEXT_OPEN"
DROP_NO_EXIT_BAR = "NO_EXIT_BAR"
DROP_BAD_PRICE = "BAD_PRICE"
DROP_CORPORATE_ACTION = "CORPORATE_ACTION_SUSPECT"

_SETTLEMENT_OWNER = "stockbot.learning.us_core_screen_forward"

PriceLookup = Callable[..., Mapping[str, Sequence[DailyBar]]]


class UsForwardContractChanged(ValueError):
    """동결된 판정 계약과 다른 계약으로 쓰려 했다 — 조용한 소급 변경 대신 fail-loud."""


class UsForwardSettlementError(ValueError):
    """정산 입력 계약이 깨졌다 — 손상 상태를 새 정상 파일로 덮지 않고 fail-loud."""


@dataclass(frozen=True)
class UsForwardSettlementResult:
    """정산 1회의 관측값. 파일을 다시 읽지 않고 워커 로그가 상태를 말하게 한다."""

    path: Path
    screen_count: int
    measured_cell_count: int
    pending_cell_count: int


@dataclass(frozen=True)
class UsForwardRegistration:
    """한 등재일의 예측 등록 1건 — 무엇을 언제 어떤 기준으로 판정할지."""

    screen_date: str
    generated_at_utc: str
    price_asof: str
    snapshot_file: str
    universe_count: int
    ranked_count: int
    top_n: int
    top_symbols: tuple[str, ...]
    horizons: tuple[int, ...] = DEFAULT_HORIZONS
    contract_hash: str = ""
    contract_revision: int = 1
    # 표본 구성 사실(감사 A6) — 축이 몇 개 살아 있는 단면이었나. 이것 없이 등록만 쌓으면 모멘텀
    # 0% 단면과 22% 단면이 한 표본으로 섞여, 나중에 잰 IC 가 무엇의 IC 인지 말할 수 없게 된다.
    families_present_counts: Mapping[str, int] = field(default_factory=dict)
    momentum_coverage_pct: float | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "screen_date": self.screen_date,
            "generated_at_utc": self.generated_at_utc,
            "price_asof": self.price_asof,
            "snapshot_file": self.snapshot_file,
            "universe_count": self.universe_count,
            "ranked_count": self.ranked_count,
            "top_n": self.top_n,
            "score_layer": SCORE_LAYER,
            "contract_hash": self.contract_hash,
            "contract_revision": self.contract_revision,
            "families_present_counts": dict(sorted(self.families_present_counts.items())),
            "momentum_coverage_pct": self.momentum_coverage_pct,
            "top_symbols": list(self.top_symbols),
            "horizons": [
                {
                    "horizon_days": days,
                    "status": STATUS_PENDING,
                    "pending_reason": f"등재일 +{days}거래일 종가 미도래",
                }
                for days in self.horizons
            ],
        }


def judgment_contract_terms() -> dict[str, Any]:
    """판정 계약의 **내용**(동결 대상). ``frozen_at``·revision 같은 기록 메타는 포함하지 않는다."""
    return {
        "primary_horizon_days": PRIMARY_HORIZON_DAYS,
        "primary_basis": BASIS_NEXT_OPEN_TO_CLOSE,
        "primary_estimator": PRIMARY_ESTIMATOR,
        "required_monthly_observations": REQUIRED_MONTHLY_OBSERVATIONS,
        "secondary": [
            "quintile_spread_q1_q5",
            "horizon_5d",
            "horizon_63d",
            "top_vs_control_median",
        ],
        "note": (
            "월 독립관측 12개 축적 후 mean IC 의 t ≥ 2 로 판정한다. 그 전 표본으로 방향을 "
            "말하지 않는다. 지표 변경은 us_flow/plan.md 에 사유 등재 필수."
        ),
        "cohort_note": (
            "축 구성 국면이 바뀌면(예: 모멘텀 결측 100% → 0%) 그 전후는 서로 다른 신호이므로 "
            "관측 카운터를 분리해 센다 — 항목의 families_present_counts·momentum_coverage_pct 가 "
            "그 분리 키다. 두 국면을 한 표본으로 합쳐 t 를 만들지 않는다."
        ),
    }


def contract_hash(terms: Mapping[str, Any]) -> str:
    """계약 내용의 정본 해시 — 등록 항목이 이 값으로 자기 계약에 결속된다."""
    encoded = json.dumps(terms, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    return "us-fwd-contract-" + hashlib.sha256(encoded.encode()).hexdigest()[:24]


def judgment_contract(
    *, frozen_at: str = "", revision: int = 1
) -> dict[str, Any]:
    """파일 상단에 실리는 계약 = 내용 + 동결 기록(해시·최초 동결일·revision).

    ``frozen_at`` 은 **문서가 이 계약을 처음 기록한 날**이고 호출자(등록기)가 넘긴다 — 코드에
    리터럴로 박으면 계약을 바꾼 뒤에도 옛 날짜가 남아 거짓이 된다(감사 A5).
    """
    terms = judgment_contract_terms()
    return {
        **terms,
        "contract_hash": contract_hash(terms),
        "contract_revision": revision,
        "frozen_at": frozen_at,
    }


def registration_from_snapshot(
    snapshot: CoreScreenSnapshot,
    *,
    snapshot_file: str | Path,
    horizons: Sequence[int] = DEFAULT_HORIZONS,
    contract_hash_value: str = "",
    contract_revision: int = 1,
) -> UsForwardRegistration:
    """스냅샷 → 등록 1건. 상위 N 심볼만 싣는다(전 단면 사본은 스냅샷이 소유)."""
    families = dict(snapshot.family_row_counts)
    momentum_rows = families.get(FAMILY_MOMENTUM)
    return UsForwardRegistration(
        screen_date=snapshot.trading_date,
        generated_at_utc=snapshot.generated_at_utc,
        price_asof=snapshot.price_asof,
        snapshot_file=str(snapshot_file),
        universe_count=snapshot.universe_count,
        ranked_count=snapshot.ranked_count,
        top_n=snapshot.top_n,
        top_symbols=tuple(row.symbol for row in snapshot.top()),
        horizons=tuple(horizons),
        contract_hash=contract_hash_value or contract_hash(judgment_contract_terms()),
        contract_revision=contract_revision,
        families_present_counts=families,
        momentum_coverage_pct=(
            round(100.0 * momentum_rows / snapshot.ranked_count, 4)
            if momentum_rows is not None and snapshot.ranked_count
            else None
        ),
    )


def read_us_forward_report(path: str | Path) -> dict[str, Any] | None:
    """등록부 판독. 부재·손상·스키마 불일치는 ``None``(빈 정상으로 위장하지 않는다)."""
    try:
        raw = read_json_or_none(path)
    except (OSError, ValueError, TypeError):
        return None
    if not isinstance(raw, dict) or raw.get("schema") != US_CORE_SCREEN_FORWARD_SCHEMA:
        return None
    return raw


def _frozen_contract(
    existing: Mapping[str, Any] | None,
    *,
    generated_at_utc: str,
    allow_contract_change: bool,
) -> tuple[dict[str, Any], list[Mapping[str, Any]]]:
    """(이번에 쓸 계약, 보존할 구 계약 이력) — 첫 기록 시 동결하고 이후 변경은 fail-loud.

    구 문서(계약 해시 이전 판)는 해시가 없으므로 **내용 비교**로 같은 계약인지 본다 — 같으면 그
    문서의 ``frozen_at`` 을 이어받아 최초 동결일을 보존하고, 다르면 변경으로 판정한다.
    """
    terms = judgment_contract_terms()
    digest = contract_hash(terms)
    prior = existing.get("contract") if isinstance(existing, Mapping) else None
    history = [
        item for item in (existing or {}).get("contract_history", [])
        if isinstance(item, Mapping)
    ]
    if not isinstance(prior, Mapping):
        return judgment_contract(frozen_at=generated_at_utc[:10], revision=1), history
    prior_hash = str(prior.get("contract_hash") or "")
    prior_terms = {key: prior.get(key) for key in terms}
    unchanged = prior_hash == digest if prior_hash else prior_terms == terms
    prior_revision = prior.get("contract_revision")
    revision = prior_revision if isinstance(prior_revision, int) and prior_revision >= 1 else 1
    if unchanged:
        frozen = str(prior.get("frozen_at") or "") or generated_at_utc[:10]
        return judgment_contract(frozen_at=frozen, revision=revision), history
    if not allow_contract_change:
        raise UsForwardContractChanged(
            "판정 계약이 동결값과 다르다 — 결과를 본 뒤 지표를 갈아끼우는 경로를 막는다. "
            f"기존 revision={revision} hash={prior_hash or 'n/a'} · 새 hash={digest}. "
            "정말 바꾸려면 us_flow/plan.md 에 사유를 등재하고 allow_contract_change=True 로 "
            "호출한다(구 revision 등록은 그대로 보존된다)."
        )
    return (
        judgment_contract(frozen_at=generated_at_utc[:10], revision=revision + 1),
        [*history, dict(prior)],
    )


def _eligible_rows(snapshot: CoreScreenSnapshot) -> list[Any]:
    """등재일 종가가 실제로 있는 행만, 스냅샷의 점수 순서를 보존한다."""
    return [
        row
        for row in snapshot.rows
        if row.close is not None and row.close_date == snapshot.price_asof
    ]


def _select_groups(
    snapshot: CoreScreenSnapshot, rows: Sequence[Any]
) -> tuple[tuple[str, ...], tuple[str, ...]]:
    """상위 ``top_n`` 과 같은 크기의 순위 중위 대조군(KR §SC-2 대칭)."""
    top = tuple(row.symbol for row in rows[: snapshot.top_n])
    if snapshot.top_n <= 0 or not rows:
        return top, ()
    start = max(0, (len(rows) - snapshot.top_n) // 2)
    middle = [row.symbol for row in rows[start : start + snapshot.top_n]]
    top_set = set(top)
    return top, tuple(symbol for symbol in middle if symbol not in top_set)


def _finite_positive(value: object) -> bool:
    return (
        isinstance(value, (int, float))
        and not isinstance(value, bool)
        and math.isfinite(value)
        and value > 0
    )


def _measure_return(
    bars: Sequence[DailyBar],
    *,
    entry_date: str,
    next_date: str,
    exit_date: str,
    session_index: Mapping[str, int],
) -> tuple[float | None, str | None]:
    """한 종목의 NEXT_OPEN_TO_CLOSE 수익. 불연속 의심이면 값을 통째로 버린다."""
    relevant = sorted(
        (bar for bar in bars if entry_date <= bar.date <= exit_date),
        key=lambda bar: bar.date,
    )
    if any(not _finite_positive(bar.close) for bar in relevant):
        return None, DROP_BAD_PRICE

    # 원장 날짜가 빠진 종목(거래정지 등)의 누적 변화를 하루 점프로 오판하지 않도록 실제 연속
    # 거래소 세션인 쌍만 조정기준 가드에 넣는다.
    for previous, current in pairwise(relevant):
        previous_index = session_index.get(previous.date)
        current_index = session_index.get(current.date)
        if (
            previous_index is not None
            and current_index == previous_index + 1
            and has_corporate_action_jump(
                ((previous.date, previous.close), (current.date, current.close))
            )
        ):
            return None, DROP_CORPORATE_ACTION

    by_date = {bar.date: bar for bar in relevant}
    next_bar = by_date.get(next_date)
    if next_bar is None:
        return None, DROP_NO_NEXT_OPEN
    if not _finite_positive(next_bar.open):
        return None, DROP_BAD_PRICE
    exit_bar = by_date.get(exit_date)
    if exit_bar is None:
        return None, DROP_NO_EXIT_BAR
    if not _finite_positive(exit_bar.close):
        return None, DROP_BAD_PRICE
    forward = exit_bar.close / next_bar.open - 1.0
    return (forward, None) if math.isfinite(forward) else (None, DROP_BAD_PRICE)


def _reason_counts(
    symbols: Sequence[str], reasons: Mapping[str, str | None]
) -> dict[str, int]:
    counts: dict[str, int] = {}
    for symbol in symbols:
        reason = reasons.get(symbol)
        if reason:
            counts[reason] = counts.get(reason, 0) + 1
    return dict(sorted(counts.items()))


def _aggregate_group(
    *,
    group: str,
    symbols: Sequence[str],
    measured: Mapping[str, float],
    reasons: Mapping[str, str | None],
) -> dict[str, Any]:
    values = [measured[symbol] for symbol in symbols if symbol in measured]
    return {
        "basis": BASIS_NEXT_OPEN_TO_CLOSE,
        "group": group,
        "n": len(values),
        "listed": len(symbols),
        "mean_return": statistics.fmean(values) if values else None,
        "median_return": float(statistics.median(values)) if values else None,
        "hit_rate": (
            sum(1 for value in values if value > 0) / len(values) if values else None
        ),
        "dropped": _reason_counts(symbols, reasons),
    }


def _cross_section(
    *,
    rows: Sequence[Any],
    measured: Mapping[str, float],
    reasons: Mapping[str, str | None],
) -> dict[str, Any]:
    ordered_symbols = [row.symbol for row in rows]
    paired = [
        (row.composite_score, measured[row.symbol])
        for row in rows
        if row.symbol in measured
    ]
    rank_ic = (
        spearman_ic(
            [score for score, _return in paired],
            [_return for _score, _return in paired],
        )
        if paired
        else None
    )
    quintiles: list[dict[str, Any]] = []
    for index in range(5):
        start = len(ordered_symbols) * index // 5
        stop = len(ordered_symbols) * (index + 1) // 5
        bucket = ordered_symbols[start:stop]
        values = [measured[symbol] for symbol in bucket if symbol in measured]
        quintiles.append(
            {
                "rank": index + 1,
                "n": len(values),
                "listed": len(bucket),
                "mean_return": statistics.fmean(values) if values else None,
                "median_return": float(statistics.median(values)) if values else None,
            }
        )

    def _spread(field: str) -> float | None:
        high = quintiles[0][field]
        low = quintiles[-1][field]
        return None if high is None or low is None else high - low

    return {
        "basis": BASIS_NEXT_OPEN_TO_CLOSE,
        "score_layer": SCORE_LAYER,
        "n": len(paired),
        "listed": len(ordered_symbols),
        "rank_ic": rank_ic,
        "quintiles": quintiles,
        "spread_mean": _spread("mean_return"),
        "spread_median": _spread("median_return"),
        "dropped": _reason_counts(ordered_symbols, reasons),
    }


def _evaluate_horizon(
    snapshot: CoreScreenSnapshot,
    *,
    horizon_days: int,
    entry_date: str,
    next_date: str,
    exit_date: str,
    bars_by_symbol: Mapping[str, Sequence[DailyBar]],
    session_index: Mapping[str, int],
) -> dict[str, Any]:
    rows = _eligible_rows(snapshot)
    top, control = _select_groups(snapshot, rows)
    measured: dict[str, float] = {}
    reasons: dict[str, str | None] = {}
    for row in rows:
        value, reason = _measure_return(
            bars_by_symbol.get(row.symbol, ()),
            entry_date=entry_date,
            next_date=next_date,
            exit_date=exit_date,
            session_index=session_index,
        )
        reasons[row.symbol] = reason
        if value is not None:
            measured[row.symbol] = value

    top_cell = _aggregate_group(
        group=GROUP_TOP, symbols=top, measured=measured, reasons=reasons
    )
    control_cell = _aggregate_group(
        group=GROUP_CONTROL, symbols=control, measured=measured, reasons=reasons
    )

    def _difference(field: str) -> float | None:
        top_value = top_cell[field]
        control_value = control_cell[field]
        return (
            None
            if top_value is None or control_value is None
            else top_value - control_value
        )

    return {
        "horizon_days": horizon_days,
        "status": STATUS_MEASURED,
        "entry_date": entry_date,
        "next_open_date": next_date,
        "exit_date": exit_date,
        "cross_section_size": len(rows),
        "ineligible_count": len(snapshot.rows) - len(rows),
        "top_symbols": list(top),
        "control_symbols": list(control),
        "cells": [top_cell, control_cell],
        "cross_sections": [
            _cross_section(rows=rows, measured=measured, reasons=reasons)
        ],
        "top_vs_control": {
            "mean_spread": _difference("mean_return"),
            "median_spread": _difference("median_return"),
        },
    }


def _primary_rank_ic(registration: Mapping[str, Any]) -> float | None:
    horizons = registration.get("horizons")
    if not isinstance(horizons, list):
        return None
    for horizon in horizons:
        if not (
            isinstance(horizon, Mapping)
            and horizon.get("horizon_days") == PRIMARY_HORIZON_DAYS
            and horizon.get("status") == STATUS_MEASURED
        ):
            continue
        sections = horizon.get("cross_sections")
        if not isinstance(sections, list):
            return None
        for section in sections:
            if not isinstance(section, Mapping):
                continue
            value = section.get("rank_ic")
            if (
                section.get("basis") == BASIS_NEXT_OPEN_TO_CLOSE
                and section.get("score_layer") == SCORE_LAYER
                and isinstance(value, (int, float))
                and not isinstance(value, bool)
                and math.isfinite(value)
            ):
                return float(value)
    return None


def _cohort_summaries(
    registrations: Sequence[Mapping[str, Any]],
) -> list[dict[str, Any]]:
    """동일 계약·축 구성 안에서 월별 마지막 측정 1건만 독립 관측으로 센다."""
    groups: dict[str, dict[str, Any]] = {}
    for registration in registrations:
        rank_ic = _primary_rank_ic(registration)
        screen_date = str(registration.get("screen_date") or "")
        if rank_ic is None or len(screen_date) < 7:
            continue
        identity = {
            "contract_hash": str(registration.get("contract_hash") or ""),
            "contract_revision": registration.get("contract_revision"),
            "families_present_counts": dict(
                registration.get("families_present_counts")
                if isinstance(registration.get("families_present_counts"), Mapping)
                else {}
            ),
            "momentum_coverage_pct": registration.get("momentum_coverage_pct"),
        }
        key = json.dumps(identity, sort_keys=True, ensure_ascii=False)
        group = groups.setdefault(key, {"identity": identity, "months": {}})
        month = screen_date[:7]
        prior = group["months"].get(month)
        if prior is None or screen_date > prior["screen_date"]:
            group["months"][month] = {
                "screen_date": screen_date,
                "rank_ic": rank_ic,
            }

    summaries: list[dict[str, Any]] = []
    for key in sorted(groups):
        group = groups[key]
        observations = [group["months"][month] for month in sorted(group["months"])]
        count = len(observations)
        summary = {
            **group["identity"],
            "monthly_observation_count": count,
            "required_monthly_observations": REQUIRED_MONTHLY_OBSERVATIONS,
            "judgment_status": (
                "EVALUABLE" if count >= REQUIRED_MONTHLY_OBSERVATIONS else STATUS_PENDING
            ),
            "monthly_observations": observations,
        }
        if count >= REQUIRED_MONTHLY_OBSERVATIONS:
            values = [item["rank_ic"] for item in observations]
            mean_ic = statistics.fmean(values)
            sd = statistics.stdev(values)
            t_stat = mean_ic / (sd / math.sqrt(count)) if sd > 0 else None
            summary.update(
                {
                    "mean_rank_ic": mean_ic,
                    "t_stat": t_stat,
                    "verdict": (
                        "SUPPORTED"
                        if t_stat is not None and t_stat >= 2.0
                        else "NOT_SUPPORTED"
                        if t_stat is not None
                        else "UNDEFINED"
                    ),
                }
            )
        summaries.append(summary)
    return summaries


def _settlement_metadata(
    registrations: Sequence[Mapping[str, Any]],
) -> tuple[dict[str, Any], int, int]:
    measured = 0
    pending = 0
    for registration in registrations:
        horizons = registration.get("horizons")
        if not isinstance(horizons, list):
            continue
        for horizon in horizons:
            if not isinstance(horizon, Mapping):
                continue
            if horizon.get("status") == STATUS_MEASURED:
                measured += 1
            else:
                pending += 1
    return (
        {
            "implemented": True,
            "owner": _SETTLEMENT_OWNER,
            "basis": BASIS_NEXT_OPEN_TO_CLOSE,
            "monthly_selection_rule": (
                "같은 contract_hash·families_present_counts·momentum_coverage_pct 코호트에서 "
                "달력 월별 가장 늦은 MEASURED +21일 rank-IC 1건"
            ),
            "cohorts": _cohort_summaries(registrations),
        },
        measured,
        pending,
    )


def _pending(days: int, reason: str) -> dict[str, Any]:
    return {
        "horizon_days": days,
        "status": STATUS_PENDING,
        "pending_reason": reason,
    }


def settle_us_core_screen_forward(
    *,
    learning_dir: str | Path,
    observe_dir: str | Path,
    calendar: Sequence[str],
    available_dates: Sequence[str],
    price_lookup: PriceLookup,
    generated_at_utc: str,
    analysis_root: str | Path | None = None,
) -> UsForwardSettlementResult:
    """등록부의 도래한 지평만 정산하고 리포트를 atomic 갱신한다.

    등록 스냅샷은 그 등재일(``screen_date``)의 분석 lake 스크린이다(``analysis_root``, 기본 =
    :func:`~stockbot.shared.contracts.core_screen.core_screen_lake_root` ``(observe_dir)``) — 등록부의
    ``snapshot_file`` 은 기록 당시 위치 표기일 뿐 판독 열쇠가 아니다(2026-10-04 전 등록은 옛 파일 경로).

    ``calendar`` 는 거래소 정규 세션, ``available_dates`` 는 실제 per-date 원장 파일 목록이다.
    지평 구간의 정규 세션 파일이 하나라도 없으면 값 계산을 시작하지 않는다.
    """
    path = us_core_screen_forward_path(learning_dir)
    report = read_us_forward_report(path)
    if report is None:
        state = "손상/스키마 불일치" if path.exists() else "부재"
        raise UsForwardSettlementError(f"US forward 등록부 {state}: {path}")

    dates = list(calendar)
    if (
        not dates
        or dates != sorted(set(dates))
        or any(len(value) != 8 or not value.isdigit() for value in dates)
    ):
        raise UsForwardSettlementError("calendar must be sorted unique YYYYMMDD sessions")
    available = set(available_dates)
    session_index = {value: index for index, value in enumerate(dates)}
    raw_registrations = report.get("registrations")
    if not isinstance(raw_registrations, list):
        raise UsForwardSettlementError("registrations must be a list")

    registrations: list[dict[str, Any]] = []
    for raw_registration in raw_registrations:
        if not isinstance(raw_registration, Mapping):
            raise UsForwardSettlementError("registration must be an object")
        registration = dict(raw_registration)
        raw_horizons = registration.get("horizons")
        if not isinstance(raw_horizons, list):
            raise UsForwardSettlementError("registration.horizons must be a list")

        entry_date = str(registration.get("price_asof") or "")
        entry_index = session_index.get(entry_date)
        updated: list[dict[str, Any]] = []
        computable: list[tuple[int, str]] = []
        if entry_index is None:
            for horizon in raw_horizons:
                if isinstance(horizon, Mapping) and horizon.get("status") == STATUS_MEASURED:
                    updated.append(dict(horizon))
                    continue
                days = horizon.get("horizon_days") if isinstance(horizon, Mapping) else None
                if not isinstance(days, int) or days <= 0:
                    raise UsForwardSettlementError("horizon_days must be int > 0")
                updated.append(
                    _pending(days, f"등재 기준일 {entry_date or '—'}이 거래소 캘린더에 없음")
                )
            registration["horizons"] = updated
            registrations.append(registration)
            continue

        next_date = dates[entry_index + 1] if entry_index + 1 < len(dates) else ""
        for horizon in raw_horizons:
            if not isinstance(horizon, Mapping):
                raise UsForwardSettlementError("horizon must be an object")
            if horizon.get("status") == STATUS_MEASURED:
                updated.append(dict(horizon))
                continue
            days = horizon.get("horizon_days")
            if not isinstance(days, int) or days <= 0:
                raise UsForwardSettlementError("horizon_days must be int > 0")
            exit_index = entry_index + days
            if exit_index >= len(dates):
                missing = exit_index - (len(dates) - 1)
                updated.append(
                    _pending(days, f"+{days}거래일 미도래 — {missing}거래일 더 필요")
                )
                continue
            required_dates = dates[entry_index : exit_index + 1]
            missing_dates = [value for value in required_dates if value not in available]
            if missing_dates:
                updated.append(
                    _pending(
                        days,
                        f"+{days}거래일 원장 세션 {len(missing_dates)}개 부족 "
                        f"(첫 결측 {missing_dates[0]})",
                    )
                )
                continue
            computable.append((days, dates[exit_index]))
            updated.append(_pending(days, "정산 준비 중"))

        if computable:
            snapshot_read = read_core_screen(
                MARKET_US,
                str(registration.get("screen_date") or ""),
                observe_dir=observe_dir,
                analysis_root=analysis_root,
            )
            snapshot_path = snapshot_read.path
            snapshot = snapshot_read.snapshot
            invalid_snapshot = (
                snapshot_read.status != CORE_SCREEN_PRESENT
                or snapshot is None
                or snapshot.market != MARKET_US
                or snapshot.trading_date != registration.get("screen_date")
                or snapshot.price_asof != entry_date
            )
            if invalid_snapshot:
                reason = f"등록 스냅샷 부재·손상·계약 불일치({snapshot_path})"
                computable_days = {days for days, _exit in computable}
                updated = [
                    _pending(int(item["horizon_days"]), reason)
                    if item.get("horizon_days") in computable_days
                    else item
                    for item in updated
                ]
            else:
                rows = _eligible_rows(snapshot)
                if not rows:
                    reason = "등재일 종가가 있는 단면 행 0 — 정산 불가"
                    computable_days = {days for days, _exit in computable}
                    updated = [
                        _pending(int(item["horizon_days"]), reason)
                        if item.get("horizon_days") in computable_days
                        else item
                        for item in updated
                    ]
                else:
                    max_exit = max(exit_date for _days, exit_date in computable)
                    symbols = [row.symbol for row in rows]
                    bars_by_symbol = price_lookup(
                        symbols, start=entry_date, end=max_exit
                    )
                    computed = {
                        days: _evaluate_horizon(
                            snapshot,
                            horizon_days=days,
                            entry_date=entry_date,
                            next_date=next_date,
                            exit_date=exit_date,
                            bars_by_symbol=bars_by_symbol,
                            session_index=session_index,
                        )
                        for days, exit_date in computable
                    }
                    updated = [
                        computed.get(int(item["horizon_days"]), item) for item in updated
                    ]

        registration["horizons"] = updated
        registrations.append(registration)

    settlement, measured, pending = _settlement_metadata(registrations)
    payload = dict(report)
    payload.update(
        {
            "generated_at_utc": generated_at_utc,
            "settlement": settlement,
            "screen_count": len(registrations),
            "measured_cell_count": measured,
            "pending_cell_count": pending,
            "registrations": registrations,
        }
    )
    write_json(path, payload)
    return UsForwardSettlementResult(
        path=path,
        screen_count=len(registrations),
        measured_cell_count=measured,
        pending_cell_count=pending,
    )


def register_us_core_screen_forward(
    snapshot: CoreScreenSnapshot,
    *,
    learning_dir: str | Path,
    snapshot_file: str | Path,
    generated_at_utc: str,
    horizons: Sequence[int] = DEFAULT_HORIZONS,
    allow_contract_change: bool = False,
) -> Path:
    """그날의 스크린 예측을 등록부에 upsert 하고 파일 경로를 돌려준다(atomic write).

    같은 등재일이 이미 있으면 **그 항목만** 교체한다 — 하루에 스크린을 두 번 돌리면 나중 것이
    그날의 등록이다(스냅샷도 같은 규칙으로 덮인다). 다른 등재일 항목은 손대지 않는다.

    문서 레벨 계약은 첫 기록 시 동결된다. 코드의 계약이 그와 달라지면
    :class:`UsForwardContractChanged` 로 멈추고, ``allow_contract_change=True`` 일 때만
    ``contract_revision`` 을 올리며 구 계약을 ``contract_history`` 에 보존한다 — 이미 등록된
    항목들은 자기 ``contract_hash`` 를 그대로 갖고 있어 어느 계약 아래 예측인지 잃지 않는다.
    """
    path = us_core_screen_forward_path(learning_dir)
    existing = read_us_forward_report(path)
    contract, history = _frozen_contract(
        existing, generated_at_utc=generated_at_utc,
        allow_contract_change=allow_contract_change,
    )
    registrations: list[Mapping[str, Any]] = []
    if existing is not None and isinstance(existing.get("registrations"), list):
        registrations = [
            item for item in existing["registrations"]
            if isinstance(item, Mapping) and item.get("screen_date") != snapshot.trading_date
        ]
    registrations.append(
        registration_from_snapshot(
            snapshot,
            snapshot_file=snapshot_file,
            horizons=horizons,
            contract_hash_value=str(contract["contract_hash"]),
            contract_revision=int(contract["contract_revision"]),
        ).to_dict()
    )
    registrations.sort(key=lambda item: str(item.get("screen_date", "")))
    settlement, measured, pending = _settlement_metadata(registrations)
    path.parent.mkdir(parents=True, exist_ok=True)
    payload: dict[str, Any] = {
        "schema": US_CORE_SCREEN_FORWARD_SCHEMA,
        "market": snapshot.market,
        "generated_at_utc": generated_at_utc,
        "contract": contract,
        "settlement": settlement,
        "screen_count": len(registrations),
        "measured_cell_count": measured,
        "pending_cell_count": pending,
        "registrations": registrations,
    }
    if history:
        payload["contract_history"] = [dict(item) for item in history]
    write_json(path, payload)
    return path


__all__ = [
    "BASIS_NEXT_OPEN_TO_CLOSE",
    "DEFAULT_HORIZONS",
    "PRIMARY_ESTIMATOR",
    "PRIMARY_HORIZON_DAYS",
    "REQUIRED_MONTHLY_OBSERVATIONS",
    "SCORE_LAYER",
    "STATUS_MEASURED",
    "STATUS_PENDING",
    "US_CORE_SCREEN_FORWARD_SCHEMA",
    "UsForwardContractChanged",
    "UsForwardRegistration",
    "UsForwardSettlementError",
    "UsForwardSettlementResult",
    "contract_hash",
    "judgment_contract",
    "judgment_contract_terms",
    "read_us_forward_report",
    "register_us_core_screen_forward",
    "registration_from_snapshot",
    "settle_us_core_screen_forward",
]
