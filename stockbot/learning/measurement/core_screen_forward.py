"""SC-2 — core 스크린 **forward 측정**(등재일 이후 실제로 올랐나).

## 왜 스크린과 같은 슬라이스에 있나

측정 장치 없이 스냅샷만 쌓으면 이 스크린이 쓸모 있는지 **영원히 알 수 없다**(SC 트랙 제약 ⑤).
그래서 스크린 producer 와 같은 슬라이스에서 판정기를 만든다.

## 판정 계약 (결과 확인 **전** 고정 — 2026-08-04 · 원문 = ``flow_V2/strategy/plan.md`` §SC-2)

* **primary = +21거래일 · ``NEXT_OPEN_TO_CLOSE`` · 전 단면 rank-IC(Spearman)**.
* 판정 시점 = **월 단위 독립 관측 12개(≈1년)** 축적 후 mean IC 의 t ≥ 2. 그 전에는 어떤 방향도
  결론이 아니다(표본 1~2개로 "된다/안 된다"를 말하지 않는다).
* secondary(참고) = 5분위 스프레드(Q1-Q5) · +5/+63 지평 · 상위/중위 2군 비교 ·
  **2층(SC-3) 점수 컬럼**(``score_layer="L2"``). 2층은 1층 상위 N 만 대상이라 표본의 점수 범위가
  잘려 있고, 범위 제한은 상관계수를 구조적으로 낮춘다 — 그래서 L1 IC 와 크기를 직접 비교하지
  않는다. 판정 계약의 primary 는 계속 1층 하나다(§SC-2 를 이 컬럼이 바꾸지 않는다).
* 헤드라인은 **평균이 아니라 중앙값과 IC** 다 — 수익률 분포의 꼬리가 두꺼워 평균은 한두 종목이
  좌우한다.
* 이 계약 이후 지표를 바꾸려면 **사유를 plan.md 에 등재**해야 한다(결과를 보고 유리한 지표로
  갈아타는 것 = 사후 선택 편의).

이 계약을 코드로 옮긴 것이 :class:`ForwardCrossSection`(primary) 와 :class:`ForwardCell`(secondary)
의 분리다. 등재일마다 상위 N·중위 대조군과 **전 단면 전부**를 +5/+21/+63 거래일에 대해 잰다.

## 판정 규약 (날조 금지)

* **거래일 = 일봉 캐시에 실제로 존재하는 날짜의 순서**다. 별도 휴장 캘린더를 만들지 않는다 —
  캐시에 없는 날은 잴 수 없는 날이고, 그것이 곧 이 측정의 정직한 한계다.
* 지평이 **아직 도래하지 않았으면 ``PENDING``** 이고 그 사유(언제 판정 가능해지는지)를 함께
  적는다. 부분 표본으로 미리 결론 내지 않는다.
* 종목이 빠지면(등재일 봉 부재·지평일 봉 부재·구간 내 corporate action) **사유별로 센다** —
  조용히 표본에서 사라지면 생존편향이 그대로 결과가 된다.

## 기준가격 2종 — 왜 둘 다 내나

======================  =======================================  ==============================
basis                   진입가                                    성격
======================  =======================================  ==============================
``CLOSE_TO_CLOSE``      등재일 **종가**                            신호 그 자체의 forward 수익.
                                                                 스크린이 그 종가로 만들어지므로
                                                                 **실행 불가능한 가격**이다.
``NEXT_OPEN_TO_CLOSE``  등재일 **다음 거래일 시가**                 가격 as-of 이후 **첫 개장가**.
                                                                 보수적 방향 보장 **없음**(갭업이면
                                                                 불리·갭다운이면 유리) + 아래 ⚠️.
======================  =======================================  ==============================

⚠️ **"실행 가능한 최초 가격"이라고 부르지 않는다**(2026-08-04 정정). 이 시가는 등재일 다음 개장가일
뿐이고, 스냅샷이 **그 개장 이후에 생성됐다면 실제로는 체결할 수 없었던 가격**이다 — 실제 운영에서
밸류 마스터는 장중·장마감 후에 갱신되므로 이 경우가 흔하다(예: price_asof 08-03 · 스냅샷 생성
08-04 14:37 KST → 08-04 09:00 시가는 이미 과거). 즉 이 기준도 **낙관 쪽 상한**이며, 진짜 실행
가능한 첫 가격은 ``generated_at_utc`` 이후의 첫 개장가다. 그 시각까지 반영한 기준은 스냅샷 생성
시각이 거래일 안 어디인지에 의존하므로 이 슬라이스에서 계산하지 않고, 위 사실을 화면과 문서에
명시하는 것으로 처리한다(숨기지 않되 없는 정밀도를 만들지 않는다).

두 기준의 종료 시점은 **같은 날짜**(등재일 + 지평)다 — 진입가만 다르게 해서 "신호의 힘"과
"실행 후 남는 것"을 분리해 본다. 어느 쪽도 비용(세금·수수료·슬리피지)을 차감하지 않은 gross 다.

## look-ahead 감사

이 모듈은 등재일 **이후** 가격만 만진다(정의상 forward). 반대로 스냅샷 자체가 과거 날짜로 소급
생성되면 그때의 재무·업종이 아니라 **오늘의** 것을 쓰게 되어 look-ahead 가 된다 — 그래서 스크린
producer 는 소급 생성 경로를 갖지 않는다(``scripts/run_core_screen.py`` 는 항상 최신 완료
거래일로만 만든다). 이 리포트의 표본은 그래서 오늘부터 앞으로 쌓인다.
"""
from __future__ import annotations

import math
import statistics
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Protocol

from stockbot.shared.contracts.core_screen import (
    CORE_SCREEN_PRESENT,
    CoreScreenSnapshot,
    core_screen_snapshot_files,
    read_core_screen_snapshot,
)
from stockbot.shared.contracts.core_screen_deep import load_deep_scores_by_date
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.paths import core_screen_forward_path
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json

CORE_SCREEN_FORWARD_SCHEMA = "core_screen_forward.v1"

# 측정 지평(거래일) — 주·월·분기 상당. 장기 편입 후보라 일 단위 지평은 두지 않는다.
DEFAULT_HORIZONS: tuple[int, ...] = (5, 21, 63)

BASIS_CLOSE_TO_CLOSE = "CLOSE_TO_CLOSE"
BASIS_NEXT_OPEN_TO_CLOSE = "NEXT_OPEN_TO_CLOSE"
ALL_BASES: tuple[str, ...] = (BASIS_CLOSE_TO_CLOSE, BASIS_NEXT_OPEN_TO_CLOSE)

GROUP_TOP = "TOP"
GROUP_CONTROL = "CONTROL"
ALL_GROUPS: tuple[str, ...] = (GROUP_TOP, GROUP_CONTROL)

# 점수 층(SC-3) — 같은 forward 수익을 **어느 층의 점수**로 정렬해 쟀는지. 두 층을 한 필드에 섞으면
# "이 IC 가 어느 점수의 선별력인지"를 알 수 없다.
LAYER_1 = "L1"   # 전 유니버스 횡단면 스크린(1층) — §SC-2 판정 계약의 primary
LAYER_2 = "L2"   # DART 정본 재무 심화(2층) — 대상이 1층 상위 N 이라 **범위 제한 표본**
ALL_LAYERS: tuple[str, ...] = (LAYER_1, LAYER_2)

STATUS_MEASURED = "MEASURED"
STATUS_PENDING = "PENDING"

# 5분위(Q1 = 점수 상위 20%). 전 단면을 5등분해 단조성을 본다 — 2군 비교보다 표본을 다 쓴다.
QUINTILE_COUNT = 5

# 표본 탈락 사유(센다 — 조용한 소멸 금지).
DROP_NO_ENTRY_BAR = "no_entry_bar"
DROP_NO_EXIT_BAR = "no_exit_bar"
DROP_NO_NEXT_OPEN = "no_next_open_bar"
DROP_CORPORATE_ACTION = "corporate_action_gap_or_no_history"
DROP_BAD_PRICE = "non_positive_price"

# ``(start, end, symbol) -> 완료봉`` — **인자 순서는 ``KrLakeDailyBars.history_fetch`` 와 동일**하다
# (RS/factor 가 이미 쓰는 주입 계약). 세 인자가 전부 str 이라 순서가 어긋나도 타입으로는 안 잡히고
# "이력 없음"으로 조용히 강등되므로(실제로 한 번 그랬다), 어댑터를 두지 않고 **기존 계약에 맞춘다**.
# 라이브 = 그 메서드 그대로 주입(corporate action 구간은 빈 시퀀스), 테스트 = fixture 주입.
PriceLookup = Callable[[str, str, str], Sequence[DailyBar]]


class CoreScreenForwardError(ValueError):
    """forward 리포트 계약 위반. 조용한 강등 대신 fail-loud."""


def _round_or_none(value: float | None, digits: int) -> float | None:
    return None if value is None else round(value, digits)


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 집계 단위
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class ForwardCell:
    """한 (지평 × 기준가격 × 군)의 집계. ``n`` 은 **실제로 잰** 종목 수다(등재 수가 아니다).

    평균만 보면 한 종목의 +300% 가 군 전체를 대표하게 되므로 **중앙값과 분산·꼬리(p10/p90)를 함께**
    싣는다(F14). ``dropped_partial`` 은 표본에서 빠진 종목들이 **빠지기 직전까지 어느 방향이었는지**다
    — 탈락이 한쪽으로 쏠렸는지(생존편향의 방향)를 보는 유일한 단서라 0 으로 감추지 않는다(F20).
    """

    basis: str
    group: str
    n: int
    listed: int
    mean_return: float | None
    median_return: float | None
    hit_rate: float | None
    dropped: Mapping[str, int]
    sd_return: float | None = None
    p10_return: float | None = None
    p90_return: float | None = None
    dropped_partial_n: int = 0
    dropped_partial_mean: float | None = None

    def __post_init__(self) -> None:
        if self.basis not in ALL_BASES:
            raise CoreScreenForwardError(f"unknown basis {self.basis!r}")
        if self.group not in ALL_GROUPS:
            raise CoreScreenForwardError(f"unknown group {self.group!r}")
        if self.n < 0 or self.listed < 0 or self.n > self.listed:
            raise CoreScreenForwardError("require 0 <= n <= listed")
        if self.dropped_partial_n < 0:
            raise CoreScreenForwardError("dropped_partial_n must be >= 0")

    def to_dict(self) -> dict[str, Any]:
        return {
            "basis": self.basis,
            "group": self.group,
            "n": self.n,
            "listed": self.listed,
            "mean_return": _round_or_none(self.mean_return, 6),
            "median_return": _round_or_none(self.median_return, 6),
            "sd_return": _round_or_none(self.sd_return, 6),
            "p10_return": _round_or_none(self.p10_return, 6),
            "p90_return": _round_or_none(self.p90_return, 6),
            "hit_rate": _round_or_none(self.hit_rate, 4),
            "dropped": dict(sorted(self.dropped.items())),
            "dropped_partial_n": self.dropped_partial_n,
            "dropped_partial_mean": _round_or_none(self.dropped_partial_mean, 6),
        }


@dataclass(frozen=True)
class ForwardQuintile:
    """전 단면을 점수순 5등분한 한 분위. ``rank`` 1 = 점수 상위 20%."""

    rank: int
    n: int
    listed: int
    mean_return: float | None
    median_return: float | None

    def to_dict(self) -> dict[str, Any]:
        return {
            "rank": self.rank,
            "n": self.n,
            "listed": self.listed,
            "mean_return": _round_or_none(self.mean_return, 6),
            "median_return": _round_or_none(self.median_return, 6),
        }


@dataclass(frozen=True)
class ForwardCrossSection:
    """**전 단면** 추정량 — primary 판정 지표(F15/F16).

    상·중위 2군 비교는 표본의 4%만 쓰고 컷 위치에 민감하다. 전 단면 rank-IC(Spearman)는 등재된
    2,400여 종목 **전부**를 쓰고 단조 변환에 불변이라 같은 표본에서 훨씬 안정적인 신호를 준다.
    5분위 스프레드(Q1-Q5)는 그 IC 가 단조에서 오는지 꼬리에서 오는지를 갈라 보여준다.

    ``score_layer`` 는 **어느 점수로 정렬했나**다(SC-3). ``L1`` = 전 유니버스 스크린 점수 ·
    ``L2`` = DART 정본 심화 점수. ⚠️ 둘의 IC 를 나란히 놓고 크기를 직접 비교하면 안 된다 — L2 의
    모집단은 L1 상위 N 뿐이라 **점수 범위가 잘린 표본**이고, 범위 제한은 상관계수를 구조적으로
    낮춘다(같은 선별력이어도 작게 나온다). L2 IC 가 답하는 질문은 "1층 상위 안에서 정본 재무가
    순서를 더 잘 매기나"이지 "어느 층이 더 센가"가 아니다.
    """

    basis: str
    n: int
    listed: int
    rank_ic: float | None
    quintiles: tuple[ForwardQuintile, ...]
    spread_mean: float | None
    spread_median: float | None
    dropped: Mapping[str, int]
    score_layer: str = LAYER_1

    def __post_init__(self) -> None:
        if self.basis not in ALL_BASES:
            raise CoreScreenForwardError(f"unknown basis {self.basis!r}")
        if self.score_layer not in ALL_LAYERS:
            raise CoreScreenForwardError(f"unknown score_layer {self.score_layer!r}")
        if self.rank_ic is not None and not -1.0 <= self.rank_ic <= 1.0:
            raise CoreScreenForwardError("rank_ic must be within [-1, 1]")

    def to_dict(self) -> dict[str, Any]:
        return {
            "basis": self.basis,
            "score_layer": self.score_layer,
            "n": self.n,
            "listed": self.listed,
            "rank_ic": _round_or_none(self.rank_ic, 6),
            "quintiles": [q.to_dict() for q in self.quintiles],
            "spread_mean": _round_or_none(self.spread_mean, 6),
            "spread_median": _round_or_none(self.spread_median, 6),
            "dropped": dict(sorted(self.dropped.items())),
        }


@dataclass(frozen=True)
class ForwardHorizon:
    """한 지평의 판정. ``PENDING`` 이면 ``cells`` 는 비어 있고 사유가 채워진다."""

    horizon_days: int
    status: str
    exit_date: str = ""
    pending_reason: str = ""
    cells: tuple[ForwardCell, ...] = ()
    cross_sections: tuple[ForwardCrossSection, ...] = ()

    def __post_init__(self) -> None:
        if self.horizon_days < 1:
            raise CoreScreenForwardError("horizon_days must be >= 1")
        if self.status not in (STATUS_MEASURED, STATUS_PENDING):
            raise CoreScreenForwardError(f"unknown status {self.status!r}")
        if self.status == STATUS_PENDING and not self.pending_reason:
            raise CoreScreenForwardError("PENDING must carry a reason")
        if self.status == STATUS_MEASURED and not self.exit_date:
            raise CoreScreenForwardError("MEASURED must carry an exit_date")

    def cell(self, basis: str, group: str) -> ForwardCell | None:
        for cell in self.cells:
            if cell.basis == basis and cell.group == group:
                return cell
        return None

    def cross_section(
        self, basis: str, *, score_layer: str = LAYER_1
    ) -> ForwardCrossSection | None:
        for section in self.cross_sections:
            if section.basis == basis and section.score_layer == score_layer:
                return section
        return None

    def spreads(self) -> dict[str, dict[str, float | None]]:
        """기준가격별 상위-대조 차이(평균·중앙값). 한쪽 군이 비면 None(0 으로 위장 금지)."""
        out: dict[str, dict[str, float | None]] = {}
        for basis in ALL_BASES:
            top = self.cell(basis, GROUP_TOP)
            control = self.cell(basis, GROUP_CONTROL)
            if top is None or control is None:
                continue
            out[basis] = {
                "mean": (
                    None
                    if top.mean_return is None or control.mean_return is None
                    else round(top.mean_return - control.mean_return, 6)
                ),
                "median": (
                    None
                    if top.median_return is None or control.median_return is None
                    else round(top.median_return - control.median_return, 6)
                ),
            }
        return out

    def to_dict(self) -> dict[str, Any]:
        return {
            "horizon_days": self.horizon_days,
            "status": self.status,
            "exit_date": self.exit_date,
            "pending_reason": self.pending_reason,
            "cross_sections": [section.to_dict() for section in self.cross_sections],
            "cells": [cell.to_dict() for cell in self.cells],
            "spreads": self.spreads(),
        }


@dataclass(frozen=True)
class ForwardEvaluation:
    """한 등재일의 전 지평 판정 + 그날의 군 구성(재현 가능하도록 종목까지 남긴다)."""

    market: str
    screen_date: str
    entry_date: str
    top_symbols: tuple[str, ...]
    control_symbols: tuple[str, ...]
    horizons: tuple[ForwardHorizon, ...]
    blank_reason: str = ""
    cross_section_size: int = 0
    ineligible_count: int = 0
    deep_cross_section_size: int = 0

    def to_dict(self) -> dict[str, Any]:
        return {
            "market": self.market,
            "screen_date": self.screen_date,
            "entry_date": self.entry_date,
            "cross_section_size": self.cross_section_size,
            "ineligible_count": self.ineligible_count,
            "deep_cross_section_size": self.deep_cross_section_size,
            "top_symbols": list(self.top_symbols),
            "control_symbols": list(self.control_symbols),
            "blank_reason": self.blank_reason,
            "horizons": [h.to_dict() for h in self.horizons],
        }


@dataclass(frozen=True)
class ForwardReport:
    """전 등재일 판정 묶음. 스냅샷 + 일봉 캐시에서 **전량 재생되는 파생물**이라 매번 통째로 쓴다."""

    market: str
    generated_at_utc: str
    horizons: tuple[int, ...]
    control_size: int
    calendar_last_date: str
    evaluations: tuple[ForwardEvaluation, ...] = ()

    def to_dict(self) -> dict[str, Any]:
        measured = sum(
            1
            for e in self.evaluations
            for h in e.horizons
            if h.status == STATUS_MEASURED
        )
        return {
            "schema": CORE_SCREEN_FORWARD_SCHEMA,
            "market": self.market,
            "generated_at_utc": self.generated_at_utc,
            "horizons": list(self.horizons),
            "control_size": self.control_size,
            "calendar_last_date": self.calendar_last_date,
            "screen_count": len(self.evaluations),
            "measured_cell_count": measured,
            "evaluations": [e.to_dict() for e in self.evaluations],
        }


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 판정
# ══════════════════════════════════════════════════════════════════════════════════════


def _bar_on(bars: Sequence[DailyBar], date: str) -> DailyBar | None:
    for bar in bars:
        if bar.date == date:
            return bar
    return None


def eligible_rows(snapshot: CoreScreenSnapshot) -> tuple[list[Any], int]:
    """등재일 봉이 **실제로 있는** 행만 (rows, 제외 수). 랭킹 순서는 보존한다.

    스크린 자체는 재무·모멘텀으로 순위를 매기므로 등재일에 거래가 없던 종목(거래정지·미수정 갭)도
    랭킹에 남는다 — 그건 옳다. 하지만 **forward 군을 그 종목으로 채우면** 첫날부터 판정 불가로
    빠져 표본이 조용히 줄고(F19), 그만큼 다른 종목이 군에 들어오지 못한다. 그래서 군 구성은
    "등재일 종가가 있는 행"으로만 한다. 제외 수는 리포트에 그대로 실린다(숨김 아님).
    """
    rows = [
        row for row in snapshot.rows
        if row.close is not None and row.close_date == snapshot.price_asof
    ]
    return rows, len(snapshot.rows) - len(rows)


def select_groups(
    snapshot: CoreScreenSnapshot, *, control_size: int | None = None
) -> tuple[tuple[str, ...], tuple[str, ...]]:
    """상위군 = 상위 ``top_n``, 대조군 = **순위 중위** 같은 크기 구간(둘 다 등재일 봉 보유 행에서).

    대조군을 하위가 아니라 중위로 잡는 이유: 하위군은 상장폐지·거래정지 예정 종목이 몰려 표본이
    스스로 사라진다(생존편향이 결과를 부풀린다). 중위는 "평범한 종목"이라 스크린의 선별력을
    보수적으로 잰다. 두 군이 겹치면(등재 수 부족) 겹친 종목은 대조군에서 뺀다.
    """
    rows, _ineligible = eligible_rows(snapshot)
    top = tuple(row.symbol for row in rows[: snapshot.top_n])
    size = snapshot.top_n if control_size is None else control_size
    if size <= 0 or not rows:
        return top, ()
    start = max(0, (len(rows) - size) // 2)
    middle = [row.symbol for row in rows[start : start + size]]
    control = tuple(symbol for symbol in middle if symbol not in set(top))
    return top, control


def _average_ranks(values: Sequence[float]) -> list[float]:
    """동률을 평균 순위로 보정한 rank 벡터(Spearman 의 전제)."""
    order = sorted(range(len(values)), key=lambda i: values[i])
    ranks = [0.0] * len(values)
    index = 0
    while index < len(order):
        stop = index
        while stop + 1 < len(order) and values[order[stop + 1]] == values[order[index]]:
            stop += 1
        average = (index + stop) / 2.0 + 1.0
        for position in range(index, stop + 1):
            ranks[order[position]] = average
        index = stop + 1
    return ranks


def spearman_rank_ic(scores: Sequence[float], returns: Sequence[float]) -> float | None:
    """점수와 forward 수익의 **Spearman 상관**(rank-IC). 표본<3 또는 동률뿐이면 None.

    순위 상관을 쓰는 이유: 점수는 percentile 가중평균이라 크기에 의미가 없고(순서만 의미),
    수익률은 꼬리가 두꺼워 Pearson 이 한두 종목에 끌려간다. 양수 = 점수 높은 종목이 더 올랐다.
    """
    if len(scores) != len(returns):
        raise CoreScreenForwardError("scores/returns length mismatch")
    if len(scores) < 3:
        return None
    x_ranks, y_ranks = _average_ranks(scores), _average_ranks(returns)
    n = len(x_ranks)
    mean_x, mean_y = sum(x_ranks) / n, sum(y_ranks) / n
    cov = sum((a - mean_x) * (b - mean_y) for a, b in zip(x_ranks, y_ranks, strict=True))
    var_x = sum((a - mean_x) ** 2 for a in x_ranks)
    var_y = sum((b - mean_y) ** 2 for b in y_ranks)
    if var_x <= 0 or var_y <= 0:
        return None  # 한쪽이 전부 동률 = 상관 정의 불가(0 으로 위장 금지)
    ic = cov / math.sqrt(var_x * var_y)
    return max(-1.0, min(1.0, ic))


def _percentile_of(values: Sequence[float], fraction: float) -> float | None:
    """정렬 표본의 백분위(선형 보간 없음 — 가장 가까운 아래 관측). 빈 표본 → None."""
    if not values:
        return None
    ordered = sorted(values)
    index = min(len(ordered) - 1, max(0, round(fraction * (len(ordered) - 1))))
    return ordered[index]


@dataclass(frozen=True)
class SymbolMeasure:
    """한 종목·한 지평의 측정 결과. 탈락해도 **직전까지의 방향**(partial)은 남긴다(F20)."""

    returns: Mapping[str, float]
    reasons: tuple[str, ...]
    partial_return: float | None = None


def measure_symbol_forward(
    symbol: str,
    *,
    entry_date: str,
    next_date: str,
    exit_date: str,
    price_lookup: PriceLookup,
) -> SymbolMeasure:
    """한 종목의 기준가격별 forward 수익 + 탈락 사유. 사유는 **기준가격 무관 공통**만 담는다.

    공개 프리미티브다 — 후보 등급 forward 정산기(``candidate_grade_forward``)가 같은 측정·같은
    탈락 어휘를 쓰도록 이 함수를 그대로 호출한다(측정 계산기 이원화 금지).
    """
    bars = price_lookup(entry_date, exit_date, symbol)  # 인자 순서 = history_fetch(start, end, ticker)
    if not bars:
        # 빈 시퀀스 = 이력 없음 **또는** 구간 내 corporate action(캐시 판독기가 통째로 비운다).
        # 이 경우 partial 도 낼 수 없다 — 가격 자체를 신뢰할 수 없기 때문이다(정직한 unknown).
        return SymbolMeasure(returns={}, reasons=(DROP_CORPORATE_ACTION,))
    entry_bar = _bar_on(bars, entry_date)
    exit_bar = _bar_on(bars, exit_date)
    if entry_bar is None:
        return SymbolMeasure(returns={}, reasons=(DROP_NO_ENTRY_BAR,))
    if entry_bar.close <= 0:
        return SymbolMeasure(returns={}, reasons=(DROP_BAD_PRICE,))
    if exit_bar is None:
        # 지평일 봉이 없다(거래정지·상폐 진행). 마지막 관측까지의 수익 = 탈락 방향 진단용.
        last = bars[-1]
        partial = (
            last.close / entry_bar.close - 1.0
            if last.close > 0 and last.date > entry_date else None
        )
        return SymbolMeasure(returns={}, reasons=(DROP_NO_EXIT_BAR,), partial_return=partial)
    if exit_bar.close <= 0:
        return SymbolMeasure(returns={}, reasons=(DROP_BAD_PRICE,))
    returns = {BASIS_CLOSE_TO_CLOSE: exit_bar.close / entry_bar.close - 1.0}
    next_bar = _bar_on(bars, next_date) if next_date else None
    if next_bar is None:
        return SymbolMeasure(
            returns=returns, reasons=(f"{BASIS_NEXT_OPEN_TO_CLOSE}:{DROP_NO_NEXT_OPEN}",)
        )
    if next_bar.open <= 0:
        return SymbolMeasure(
            returns=returns, reasons=(f"{BASIS_NEXT_OPEN_TO_CLOSE}:{DROP_BAD_PRICE}",)
        )
    returns[BASIS_NEXT_OPEN_TO_CLOSE] = exit_bar.close / next_bar.open - 1.0
    return SymbolMeasure(returns=returns, reasons=())


def _aggregate(
    values: Sequence[float],
    *,
    basis: str,
    group: str,
    listed: int,
    dropped: Mapping[str, int],
    partials: Sequence[float] = (),
) -> ForwardCell:
    finite = [v for v in values if math.isfinite(v)]
    partial_finite = [v for v in partials if math.isfinite(v)]
    partial_mean = (
        sum(partial_finite) / len(partial_finite) if partial_finite else None
    )
    if not finite:
        return ForwardCell(
            basis=basis, group=group, n=0, listed=listed,
            mean_return=None, median_return=None, hit_rate=None, dropped=dict(dropped),
            dropped_partial_n=len(partial_finite), dropped_partial_mean=partial_mean,
        )
    return ForwardCell(
        basis=basis,
        group=group,
        n=len(finite),
        listed=listed,
        mean_return=sum(finite) / len(finite),
        median_return=float(statistics.median(finite)),
        hit_rate=sum(1 for v in finite if v > 0) / len(finite),
        dropped=dict(dropped),
        sd_return=float(statistics.stdev(finite)) if len(finite) >= 2 else None,
        p10_return=_percentile_of(finite, 0.10),
        p90_return=_percentile_of(finite, 0.90),
        dropped_partial_n=len(partial_finite),
        dropped_partial_mean=partial_mean,
    )


def _cross_section(
    *,
    basis: str,
    ordered_symbols: Sequence[str],
    scores: Mapping[str, float],
    measured: Mapping[str, float],
    dropped: Mapping[str, int],
    score_layer: str = LAYER_1,
) -> ForwardCrossSection:
    """전 단면 rank-IC + 5분위(점수 내림차순으로 이미 정렬된 ``ordered_symbols`` 기준)."""
    paired = [(scores[s], measured[s]) for s in ordered_symbols if s in measured]
    ic = spearman_rank_ic([p[0] for p in paired], [p[1] for p in paired]) if paired else None

    quintiles: list[ForwardQuintile] = []
    total = len(ordered_symbols)
    for index in range(QUINTILE_COUNT):
        start = total * index // QUINTILE_COUNT
        stop = total * (index + 1) // QUINTILE_COUNT
        bucket = ordered_symbols[start:stop]
        values = [measured[s] for s in bucket if s in measured]
        quintiles.append(
            ForwardQuintile(
                rank=index + 1,
                n=len(values),
                listed=len(bucket),
                mean_return=(sum(values) / len(values)) if values else None,
                median_return=float(statistics.median(values)) if values else None,
            )
        )
    top_q, bottom_q = (quintiles[0], quintiles[-1]) if quintiles else (None, None)

    def _spread(attr: str) -> float | None:
        if top_q is None or bottom_q is None:
            return None
        high, low = getattr(top_q, attr), getattr(bottom_q, attr)
        return None if high is None or low is None else high - low

    return ForwardCrossSection(
        basis=basis,
        score_layer=score_layer,
        n=len(paired),
        listed=total,
        rank_ic=ic,
        quintiles=tuple(quintiles),
        spread_mean=_spread("mean_return"),
        spread_median=_spread("median_return"),
        dropped=dict(dropped),
    )


def evaluate_snapshot(
    snapshot: CoreScreenSnapshot,
    *,
    calendar: Sequence[str],
    price_lookup: PriceLookup,
    horizons: Sequence[int] = DEFAULT_HORIZONS,
    control_size: int | None = None,
    deep_scores: Mapping[str, float] | None = None,
) -> ForwardEvaluation:
    """한 등재일 스냅샷의 전 지평 판정. 도래하지 않은 지평은 ``PENDING`` 으로 남는다.

    지평마다 **전 단면을 한 번** 측정하고(등재일 봉 보유 행 전부), 그 하나의 측정에서 primary
    추정량(rank-IC·5분위)과 참고용 2군 셀을 함께 유도한다 — 같은 종목을 두 번 조회하지 않는다.

    ``deep_scores`` 가 주어지면 **같은 측정**에서 2층(SC-3) 컬럼을 하나 더 낸다: 종목을 2층 점수로
    다시 정렬해 rank-IC·5분위를 잰다(가격은 이미 조회한 것을 재사용하므로 추가 비용 0). 2층 대상이
    아닌 종목은 그 컬럼에서 빠지고, 그래서 그 표본은 **1층 상위 N 으로 범위가 제한**돼 있다.
    """
    eligible, ineligible = eligible_rows(snapshot)
    top, control = select_groups(snapshot, control_size=control_size)
    ordered_symbols = [row.symbol for row in eligible]
    scores = {row.symbol: row.composite_score for row in eligible}
    # 2층은 등재일 봉이 있는 행 중 2층 점수를 가진 것만, **2층 점수 내림차순**으로 다시 세운다.
    deep = {s: float(v) for s, v in (deep_scores or {}).items() if s in scores}
    deep_ordered = sorted(deep, key=lambda symbol: (-deep[symbol], symbol))
    entry_date = snapshot.price_asof
    dates = list(calendar)
    if entry_date not in dates:
        return ForwardEvaluation(
            market=snapshot.market,
            screen_date=snapshot.trading_date,
            entry_date=entry_date,
            top_symbols=top,
            control_symbols=control,
            horizons=(),
            blank_reason=(
                f"등재일 {entry_date} 가 일봉 캐시 거래일 목록에 없다 — 판정 불가"
            ),
        )
    entry_index = dates.index(entry_date)
    next_date = dates[entry_index + 1] if entry_index + 1 < len(dates) else ""

    results: list[ForwardHorizon] = []
    for horizon in horizons:
        exit_index = entry_index + horizon
        if exit_index >= len(dates):
            missing = exit_index - (len(dates) - 1)
            results.append(
                ForwardHorizon(
                    horizon_days=horizon,
                    status=STATUS_PENDING,
                    pending_reason=(
                        f"+{horizon}거래일 미도래 — 캐시 마지막 거래일 {dates[-1]} 이후 "
                        f"{missing}거래일 더 필요"
                    ),
                )
            )
            continue
        exit_date = dates[exit_index]
        measures = {
            symbol: measure_symbol_forward(
                symbol,
                entry_date=entry_date,
                next_date=next_date,
                exit_date=exit_date,
                price_lookup=price_lookup,
            )
            for symbol in ordered_symbols
        }

        def _collect(
            symbols: Sequence[str],
            measures: Mapping[str, SymbolMeasure] = measures,
        ) -> tuple[dict[str, list[float]], dict[str, dict[str, int]], list[float]]:
            per_basis: dict[str, list[float]] = {basis: [] for basis in ALL_BASES}
            dropped: dict[str, dict[str, int]] = {basis: {} for basis in ALL_BASES}
            partials: list[float] = []
            for symbol in symbols:
                measure = measures[symbol]
                for basis in ALL_BASES:
                    if basis in measure.returns:
                        per_basis[basis].append(measure.returns[basis])
                if measure.partial_return is not None:
                    partials.append(measure.partial_return)
                for reason in measure.reasons:
                    basis_scoped, _, scoped_reason = reason.partition(":")
                    if basis_scoped in ALL_BASES and scoped_reason:
                        counts = dropped[basis_scoped]
                        counts[scoped_reason] = counts.get(scoped_reason, 0) + 1
                    else:
                        for basis in ALL_BASES:
                            dropped[basis][reason] = dropped[basis].get(reason, 0) + 1
            return per_basis, dropped, partials

        cells: list[ForwardCell] = []
        for group, symbols in ((GROUP_TOP, top), (GROUP_CONTROL, control)):
            per_basis, dropped, partials = _collect(symbols)
            for basis in ALL_BASES:
                cells.append(
                    _aggregate(
                        per_basis[basis],
                        basis=basis,
                        group=group,
                        listed=len(symbols),
                        dropped=dropped[basis],
                        partials=partials,
                    )
                )
        _all_basis, all_dropped, _all_partials = _collect(ordered_symbols)
        _deep_basis, deep_dropped, _deep_partials = _collect(deep_ordered)
        measured_by_basis = {
            basis: {
                symbol: measure.returns[basis]
                for symbol, measure in measures.items()
                if basis in measure.returns
            }
            for basis in ALL_BASES
        }
        cross_sections = [
            _cross_section(
                basis=basis,
                ordered_symbols=ordered_symbols,
                scores=scores,
                measured=measured_by_basis[basis],
                dropped=all_dropped[basis],
                score_layer=LAYER_1,
            )
            for basis in ALL_BASES
        ]
        if deep_ordered:
            cross_sections.extend(
                _cross_section(
                    basis=basis,
                    ordered_symbols=deep_ordered,
                    scores=deep,
                    measured=measured_by_basis[basis],
                    dropped=deep_dropped[basis],
                    score_layer=LAYER_2,
                )
                for basis in ALL_BASES
            )
        results.append(
            ForwardHorizon(
                horizon_days=horizon,
                status=STATUS_MEASURED,
                exit_date=exit_date,
                cells=tuple(cells),
                cross_sections=tuple(cross_sections),
            )
        )
    return ForwardEvaluation(
        market=snapshot.market,
        screen_date=snapshot.trading_date,
        entry_date=entry_date,
        top_symbols=top,
        control_symbols=control,
        horizons=tuple(results),
        cross_section_size=len(ordered_symbols),
        ineligible_count=ineligible,
        deep_cross_section_size=len(deep_ordered),
    )


def build_forward_report(
    snapshots: Sequence[CoreScreenSnapshot],
    *,
    calendar: Sequence[str],
    price_lookup: PriceLookup,
    generated_at_utc: str,
    market: str = "KR",
    horizons: Sequence[int] = DEFAULT_HORIZONS,
    control_size: int | None = None,
    deep_scores_by_date: Mapping[str, Mapping[str, float]] | None = None,
) -> ForwardReport:
    """전 등재일 스냅샷 → 리포트 1건(등재일 오름차순).

    ``deep_scores_by_date`` = ``{등재일(YYYY-MM-DD): {심볼: 2층 점수}}``. 그날 2층 스냅샷이 없으면
    그 등재일은 1층 컬럼만 나온다(2층을 0 으로 채우지 않는다).
    """
    ordered = sorted(snapshots, key=lambda s: s.trading_date)
    deep_by_date = deep_scores_by_date or {}
    evaluations = tuple(
        evaluate_snapshot(
            snapshot,
            calendar=calendar,
            price_lookup=price_lookup,
            horizons=horizons,
            control_size=control_size,
            deep_scores=deep_by_date.get(snapshot.trading_date),
        )
        for snapshot in ordered
    )
    # 메타의 control_size 는 **최신 등재일** 기준이다(입력 순서가 아니라 날짜 순서 — 같은 입력이면
    # 같은 값이 나오도록).
    resolved_control = control_size if control_size is not None else (
        ordered[-1].top_n if ordered else 0
    )
    return ForwardReport(
        market=market,
        generated_at_utc=generated_at_utc,
        horizons=tuple(horizons),
        control_size=resolved_control,
        calendar_last_date=calendar[-1] if calendar else "",
        evaluations=evaluations,
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 영속
# ══════════════════════════════════════════════════════════════════════════════════════


def save_forward_report(
    report: ForwardReport, *, learning_dir: str | Path | None = None
) -> Path:
    path = core_screen_forward_path(learning_dir)
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, report.to_dict())
    return path


class TradingCalendarSource(Protocol):
    """일봉 원천이 제공해야 하는 최소 능력(``kr_lake_daily.KrLakeDailyBars`` 가 이미 만족한다).

    Protocol 로 두는 이유: 이 모듈이 provider 구현을 직접 import 하면 측정 계층이 수집 계층에
    묶인다. 테스트는 같은 두 메서드만 가진 fixture 를 넣는다.
    """

    def load_cached_trading_days(
        self, *, limit: int | None = ..., end_date: str | None = ..., since: str | None = ...
    ) -> list[str]: ...

    def history_fetch(self, start: str, end: str, ticker: str) -> Sequence[DailyBar]: ...


@dataclass(frozen=True)
class ForwardRebuild:
    """전량 재생 결과 — 리포트 · 기록 경로 · 판독 불가 스냅샷 목록(조용히 버리지 않는다)."""

    report: ForwardReport
    path: Path
    unreadable: tuple[str, ...] = ()

    @property
    def measured_cells(self) -> int:
        return sum(
            1 for e in self.report.evaluations for h in e.horizons if h.status == STATUS_MEASURED
        )

    @property
    def pending_cells(self) -> int:
        return sum(
            1 for e in self.report.evaluations for h in e.horizons if h.status != STATUS_MEASURED
        )


def rebuild_forward_report(
    *,
    cache: TradingCalendarSource,
    calendar: Sequence[str],
    generated_at_utc: str,
    observe_dir: str | Path | None = None,
    learning_dir: str | Path | None = None,
    market: str = "KR",
    horizons: Sequence[int] = DEFAULT_HORIZONS,
    control_size: int | None = None,
) -> ForwardRebuild:
    """디스크의 **전 등재일 스냅샷(1층 + 2층)** 을 다시 읽어 forward 리포트를 통째로 재생한다.

    두 producer(``run_core_screen.py`` 1층 · ``run_core_screen_deep.py`` 2층)가 같은 함수를 부른다 —
    두 곳에 같은 재생 절차를 복붙하면 한쪽만 고쳐져 2층 컬럼이 조용히 빠진다.

    F17: 스크린용 캘린더(최근 263거래일)로만 판정하면 **1년 전 등재일이 캘린더 밖으로 밀려나** 이미
    MEASURED 였던 결과가 다음 실행에서 "판정 불가"로 사라진다(측정 증발). 가장 오래된 등재일까지
    덮도록 캐시를 더 올린다 — 리포트가 전량 재생 파생물인 성질을 유지하면서 과거 판정을 보존한다.
    """
    snapshots: list[CoreScreenSnapshot] = []
    unreadable: list[str] = []
    for path in core_screen_snapshot_files(observe_dir, market=market):
        read = read_core_screen_snapshot(path)
        if read.status == CORE_SCREEN_PRESENT and read.snapshot is not None:
            snapshots.append(read.snapshot)
        else:
            unreadable.append(f"{path.name}({read.status})")

    forward_calendar = list(calendar)
    if snapshots:
        oldest_entry = min(s.price_asof for s in snapshots)
        if forward_calendar and oldest_entry < forward_calendar[0]:
            forward_calendar = cache.load_cached_trading_days(since=oldest_entry)

    report = build_forward_report(
        snapshots,
        calendar=forward_calendar,
        price_lookup=cache.history_fetch,
        generated_at_utc=generated_at_utc,
        market=market,
        horizons=horizons,
        control_size=control_size,
        deep_scores_by_date=load_deep_scores_by_date(observe_dir, market=market),
    )
    path = save_forward_report(report, learning_dir=learning_dir)
    return ForwardRebuild(report=report, path=path, unreadable=tuple(unreadable))


def read_forward_report(path: str | Path) -> dict[str, Any] | None:
    """판독(표시 소비자용) — 부재·손상은 None. 계약 재구성 없이 dict 그대로 돌려준다.

    이 리포트는 **원장이 아니라 파생 집계**라 판정 로직이 재구성을 필요로 하지 않는다(원장인
    ``core_book`` 이 typed 재구성을 하는 것과 다른 이유). 소비자는 화면 투영만 한다.
    """
    raw = read_json_state(Path(path))
    if raw is JsonStateRead.MISSING or raw is JsonStateRead.UNREADABLE:
        return None
    if not isinstance(raw, dict) or raw.get("schema") != CORE_SCREEN_FORWARD_SCHEMA:
        return None
    return raw


__all__ = [
    "ALL_BASES",
    "ALL_GROUPS",
    "ALL_LAYERS",
    "BASIS_CLOSE_TO_CLOSE",
    "BASIS_NEXT_OPEN_TO_CLOSE",
    "CORE_SCREEN_FORWARD_SCHEMA",
    "DEFAULT_HORIZONS",
    "DROP_CORPORATE_ACTION",
    "DROP_NO_ENTRY_BAR",
    "DROP_NO_EXIT_BAR",
    "DROP_NO_NEXT_OPEN",
    "GROUP_CONTROL",
    "GROUP_TOP",
    "LAYER_1",
    "LAYER_2",
    "QUINTILE_COUNT",
    "STATUS_MEASURED",
    "STATUS_PENDING",
    "CoreScreenForwardError",
    "ForwardCell",
    "ForwardCrossSection",
    "ForwardEvaluation",
    "ForwardHorizon",
    "ForwardQuintile",
    "ForwardRebuild",
    "ForwardReport",
    "SymbolMeasure",
    "TradingCalendarSource",
    "build_forward_report",
    "eligible_rows",
    "evaluate_snapshot",
    "measure_symbol_forward",
    "read_forward_report",
    "rebuild_forward_report",
    "save_forward_report",
    "select_groups",
    "spearman_rank_ic",
]
