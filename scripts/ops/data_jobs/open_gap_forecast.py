#!/usr/bin/env python3
"""국장 시가 갭 예보(`open_gap_forecast.v1`) — 과거 세션 walk-forward 로 검증한 뒤에만 예보를 쓴다.

    python scripts/ops/data_jobs/open_gap_forecast.py                 # 장전 07:40 KST(다음 국장 세션 예보)
    python scripts/ops/data_jobs/open_gap_forecast.py --lane US       # 미장 시가 갭 — 검증 기록만(아래 "미장")

권한 = ``OBSERVE_ONLY``. 이 작업의 값은 데스크 브리핑 B 구획(시가 갭)의 관측·설명이며 선정·진입·사이징·발주
어디에도 들어가지 않는다(러너·집행 DB 에 쓰지 않는다). lake 는 읽기만 한다.

목표값과 입력
=============

* 목표 = 세션 t 의 KOSPI 시가 ÷ 직전 세션 p 의 KOSPI 종가 - 1(%). lake 완료 일봉(`KOSPI` D1)에서 가장 높은
  revision(`open_gap_series.daily_revisions` · `kospi_daily` 와 같은 규칙). p = XKRX 달력의 t 직전 세션이고,
  lake 에 p·t 둘 다 있어야 한다(빠진 세션 사이에는 목표값을 만들지 않는다).
* 입력 = 미장 정규장 일봉(lake US D1: SPY · QQQ · 반도체 바스켓 NVDA·AMD·AVGO·MU·TSM·ASML·INTC)의 수익률과
  직전 국장 일 수익률. 원천 = lake 에 이미 적재된 KIS 해외 일봉(`kis_overseas_dailyprice`, 2025-09 이후)과
  그 이전 백필(`tiingo_eod`) · KOSPI = `kis_index_daily`/`krx_openapi`. Yahoo·FRED·Cboe 는 쓰지 않는다(약관).
  USD/KRW 일봉 · 코스피200 야간선물 · 미 지수선물(ES/NQ) · EWY/KORU/SOXX 는 lake 에 이력이 없다 — 입력이 아니다
  (데스크 야간 축 `desk_collect::night`·`fx` 는 실시간 값만 낸다, 이력 원장 없음).

미래 정보 금지 규칙(코드 = :func:`require_available` · :func:`leader_window` · :func:`pick_asof`)
=================================================================================================

1. 마감 시각 C(t) = 세션 t 날짜의 **08:00 KST**. 입력으로 쓰는 일봉마다 구조적 가용 시각
   A = 그 거래소의 그 세션 마감(`exchange_calendars` session_close, 조기 마감 포함) + 15분 정산 여유.
   ``A < C(t)`` 가 아니면 :class:`LookAheadRefused` — 그 입력은 거부된다(예: 미장 세션 t 일봉 = t+1 05:00 KST 마감,
   국장 세션 t 자체 일봉 = t 15:45 KST → 둘 다 거부).
2. 미장 창 W(t) = 마감이 국장 p 마감(15:30 KST) **뒤**이고 C(t) **앞**인 XNYS 세션들(0 개 · 1 개 · 여러 개 —
   추석·미 공휴일 주를 달력으로 맞춘다, 한 줄 밀기가 아니다). ``pre`` = ln(W 첫 세션 시가 ÷ 그 직전 미장 세션 종가)
   (일부는 국장 p 세션 동안 이미 반영됨), ``post`` = ln(W 마지막 종가 ÷ W 첫 시가)(전부 국장 p 마감 뒤 정보),
   ``c2c`` = pre + post. 단위 = ×100(%). |값| > 25 면 그 세션 입력 결손(분할·병합 오염 가드).
3. revision 선택(같은 일봉의 정정): 가용 기록 시각(``pit_available_at_ns``)이 C(t) 앞인 revision 중 가장 높은 것.
   C(t) 앞 revision 이 없으면 — 과거 이력은 2026-09 이후 일괄 백필이라 pit 이 적재 시각이다 — 가장 낮은 revision 을
   ``STRUCTURAL_BACKFILL``(그 세션 마감 뒤 공표된 공식 종가, 규칙 1 로만 가용)로 쓴다. **실가동 예보 입력은 pit 기준만**
   허용한다(pit < C(t) 이고 pit ≤ 지금; 없으면 ``UNAVAILABLE_INPUT_MISSING``). 학습과 예보는 같은 선택 함수를 쓰고,
   C(t) 뒤에 들어온 정정(예: 미장 일봉 rev 2 = 다음 날 20:3x KST)은 그 세션 입력에 섞이지 않는다.
   남는 차이(숨기지 않는다): 2025-09 전 학습 행은 백필된 공식 종가, 실가동 예보는 07:00 KST 에 적재되는 KIS 해외 일봉
   rev 0 이다 — 2026-09-28~10-23 SPY 에서 rev 0 종가와 최종 rev 의 차이는 대개 0.1% 안(10-20 0.38%), 10-19 rev 0 은
   종가 = 시가였다. 그 rev 0 이 마감 전 값인지는 적재 쪽 확인 사항이다.

검증 규칙(결과를 보기 전에 고정 · 2026-10-25)
=============================================

* walk-forward, 확장 창: 세션 t 예측 = t **앞** 세션들로만 적합(학습 최소 60 세션). 평가 창 = 모든 명세의 입력이
  있는 공통 세션 중 마지막 :data:`EVAL_SESSIONS` (250) 세션. 그 앞 :data:`BAND_RESIDUALS` (120) 세션은 구간 예열용
  표본외 예측이다(평가 지표에 들어가지 않는다).
* 지표(평가 창, 명세마다 같은 세션): MAE · RMSE(%p) 와 무예측 0 의 MAE · RMSE, 방향 적중률(|실제 갭| > 0.2% 세션에서
  예보 부호 = 실제 부호), 80% 구간 적중률.
* 구간 = 예보 + 직전 120 세션 표본외 잔차의 10% · 90% 분위(경험적, t 앞 잔차만). 상승 확률 = 같은 잔차로
  ``예보 + 잔차 > 0`` 비율. 변동 국면(2026 KOSPI 갭 표준편차 2.2% · 2010-2025 0.35-1.2%)을 따라가도록 최근 잔차만 쓴다.
* 통과 = walk-forward MAE < 무예측 0 MAE **그리고** 80% 구간 적중률 0.75-0.85. 통과 못 하면 예보를 쓰지 않고
  ``UNAVAILABLE_VALIDATION_FAILED`` + 잰 지표와 사유를 쓴다.
* 명세(:data:`SPECS`, 이 넷만 — 더 찾지 않는다, 모두 기록): A = OLS[spy_c2c] · B = OLS[spy_pre, spy_post] ·
  C = ridge[spy_pre, spy_post, qqq_post, semis_post] · E = ridge[C + kospi_prev]. ridge = 표준화 입력, 벌점
  λ = 0.01 × n_train, 절편 벌점 없음. E 의 kospi_prev 는 lake 적재가 다음 날 08:15 KST(국장 아침 체인)라 07:40 실가동에
  없다 → **측정만**(선정 대상 아님). 선정 = 실가동 가능하고 통과한 명세 중 MAE 최소(동률이면 입력 적은 쪽). 앙상블 없음.

2차(1차 결과를 본 뒤 한 번만 선언 · 2026-10-25 · 더 돌리지 않는다)
-------------------------------------------------------------------

1차 결과(평가 2025-10-10~2026-10-23 · 250 세션): 네 명세 모두 MAE 는 무예측 0 보다 12-16% 낮고 방향 적중 72-80% 지만
80% 구간 적중 64-66% 로 **불합격**. 진단 두 가지: ① 평가 창에서 실제 갭 ~ 예보 기울기 2.9 — 2010 부터의 확장 창
적합이 2026 국면의 민감도를 1/3 로 깎는다(방향은 맞고 크기가 작다). ② 구간이 변동 국면을 늦게 따라간다(25 세션 묶음
적중 2026-01~03 0.36-0.40, 2026-04·09 0.88-0.92). 그래서 2차는 이 두 가지만 바꾼다(입력·명세·통과 규칙은 그대로):

* 적합 = 가중 최소제곱, 가중 0.5^(나이/120 세션) — 여전히 t 앞 **모든** 세션(확장 창), 나이 = 대상 세션까지의 행 수.
  ridge 벌점 = 0.01 × Σ가중. 반감기는 120 하나로 선언한다(여러 값을 돌려 고르지 않는다).
* 구간 = 잔차를 그 세션의 척도 s(그 세션 **앞** 20 세션 실제 |갭| 중앙값)로 나눈 표준화 잔차의 직전 120 세션
  10% · 90% 분위 × 대상 세션의 s. 상승 확률도 같은 표준화 잔차.
* 명세 B2 · C2(선정 후보) · E2(측정만) — 1차 B · C · E 와 같은 입력.
* 결과 지표는 1차와 나란히 기록한다(``<lane>_validation.json`` ``rounds``). 2차 설계가 평가 창 진단에서 나왔으므로 낙관
  편향이 있다 — 그 앞 370 세션(구간 예열 120 + 250)을 같은 방식으로 돌린 **앞 구간 점검**(비관문)을 함께 쓴다.
* 2차도 불합격이면 예보를 쓰지 않는다(``UNAVAILABLE_VALIDATION_FAILED`` + 두 차례 지표).

산출
====

* ``<data-root>/state/open_gap_forecast.json`` (`open_gap_forecast.v1`) — Rust `desk_collect::market_data::open_gap_forecast`
  가 있는 그대로 보고하고 데스크 GapZone 이 그린다: ``target_session`` · ``forecast_pct`` · ``interval_low/high`` ·
  ``prob_gap_up`` · ``inputs_used``(입력마다 값·원천·as-of·revision·세션) · ``model``(명세·계수·검증 지표·n_train·
  walk-forward 창) · ``validation_summary``(한 줄, 서버가 만든 문장) · ``authority: OBSERVE_ONLY``.
* ``<data-root>/learning/open_gap/<lane>_validation.json`` — 명세 전부의 지표와 평가 창 세션별 예측(작은 표).

실행 시간: lake 일봉을 종목별(``lake_read_bars_instrument``)로 읽어 수십 초. 장전 07:40 KST 한 번(미장 rev 0 일봉 07:00 적재 뒤).

미장(``--lane US``): 미장 시가 갭(SPY 시가 ÷ 직전 종가 - 1) 도 같은 틀로 정직하게 잴 수 있다 — 국장 정규장(15:30 KST =
01:30/02:30 ET 마감)은 09:00 ET 마감 시각 앞에 끝난다. 그러나 lake 의 앞선 시장 입력은 국장(KOSPI · KOSDAQ · 삼성전자 ·
SK하이닉스)뿐이고 유럽 지수 · 미 지수선물 · 환율은 없다. 이 작업은 미장 검증 기록만 쓰고 데스크 파일은 쓰지 않는다
(소비자 없음 — 미장 시가 갭 계약은 정의돼 있지 않다).
"""

from __future__ import annotations

import argparse
import math
import sys
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, time, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd
from open_gap_series import daily_revisions

JOB = "open_gap_forecast"
SCHEMA = "open_gap_forecast.v1"
VALIDATION_SCHEMA = "open_gap_validation.v1"
AUTHORITY = "OBSERVE_ONLY"
MODEL_FAMILY = "open-gap-wf.v1"

MIN_TRAIN = 60
EVAL_SESSIONS = 250
BAND_RESIDUALS = 120
BAND_QUANTILES = (0.10, 0.90)
INTERVAL_LEVEL = 0.80
COVERAGE_PASS = (0.75, 0.85)
DIRECTION_MIN_ABS_PCT = 0.2
RIDGE_PER_SAMPLE = 0.01
EXTREME_PCT = 25.0
#: Round 2 (module doc): the fit's half-life in sessions and the trailing sessions of the band's gap scale.
HALF_LIFE = 120
SCALE_SESSIONS = 20
ROUND_TWO_DECLARED = (
    "1차(2026-10-25) 불합격 진단 뒤 한 번 선언: 평가 창 실제~예보 기울기 2.9(확장 창 적합이 2026 민감도를 깎음) · "
    "구간이 변동 국면을 늦게 따라감(25 세션 묶음 적중 0.36-0.92) → 가중 적합(반감기 120) + 갭 척도 구간"
)
SETTLE = timedelta(minutes=15)
HISTORY_START = "2010-01"
ACCEPTED_QUALITY = frozenset({"HEALTHY", "DEGRADED"})

SEMIS = ("NVDA", "AMD", "AVGO", "MU", "TSM", "ASML", "INTC")


class LookAheadRefused(ValueError):
    """An input whose availability time is not before the target session's cutoff."""


class InputMissing(LookupError):
    """A bar the feature needs is not in the lake (or, live, not recorded before the cutoff)."""


@dataclass(frozen=True)
class Feature:
    """One input: ``kind`` ∈ pre · post · c2c (leader-window returns averaged over ``instruments``) or
    ``target_prev`` (the target index's own close-to-close return of session p)."""

    name: str
    kind: str
    instruments: tuple[str, ...] = ()
    source_label: str = ""


@dataclass(frozen=True)
class Spec:
    """One model spec. ``round`` 1 = fixed before any result, 2 = the one change set declared after round 1
    (module doc): ``half_life`` (sessions) weights the fit, ``band_scaled`` scales the band by the trailing gap size."""

    id: str
    features: tuple[str, ...]
    ridge: bool
    live_feasible: bool
    note: str = ""
    round: int = 1
    half_life: int | None = None
    band_scaled: bool = False

    def estimator(self) -> str:
        base = "ridge(λ=0.01·Σw, 표준화)" if self.ridge else "OLS"
        return base + (f" · 가중 0.5^(나이/{self.half_life})" if self.half_life else "")

    def band_rule(self) -> str:
        if self.band_scaled:
            return (f"예보 + s × 직전 {BAND_RESIDUALS} 세션 표준화 잔차(잔차 ÷ 그 세션 앞 {SCALE_SESSIONS} 세션 |갭| 중앙값) "
                    f"{BAND_QUANTILES[0]:.0%}·{BAND_QUANTILES[1]:.0%} 분위, s = 대상 세션 앞 {SCALE_SESSIONS} 세션 |갭| 중앙값")
        return f"예보 + 직전 {BAND_RESIDUALS} 세션 표본외 잔차 {BAND_QUANTILES[0]:.0%}·{BAND_QUANTILES[1]:.0%} 분위"


def _round_two(spec: Spec) -> Spec:
    return Spec(f"{spec.id}2", spec.features, spec.ridge, spec.live_feasible, spec.note, round=2,
                half_life=HALF_LIFE, band_scaled=True)


@dataclass(frozen=True)
class Lane:
    market: str
    target_instrument: str
    target_calendar: str
    tz: str
    cutoff_local: time
    open_local: time
    leader_market: str
    leader_calendar: str
    features: tuple[Feature, ...]
    specs: tuple[Spec, ...]
    writes_desk_file: bool

    def feature(self, name: str) -> Feature:
        return next(f for f in self.features if f.name == name)


KR_LANE = Lane(
    market="KR",
    target_instrument="KOSPI",
    target_calendar="XKRX",
    tz="Asia/Seoul",
    cutoff_local=time(8, 0),
    open_local=time(9, 0),
    leader_market="US",
    leader_calendar="XNYS",
    features=(
        Feature("spy_c2c", "c2c", ("SPY",), "SPY 종가→종가(미장 일봉)"),
        Feature("spy_pre", "pre", ("SPY",), "SPY 시가 갭(직전 종가→시가, 미장 일봉)"),
        Feature("spy_post", "post", ("SPY",), "SPY 장중(시가→종가, 미장 일봉)"),
        Feature("qqq_post", "post", ("QQQ",), "QQQ 장중(시가→종가, 미장 일봉)"),
        Feature("semis_post", "post", SEMIS, "미 반도체 7종 장중 평균(시가→종가, 미장 일봉)"),
        Feature("kospi_prev", "target_prev", (), "코스피 직전 세션 등락(종가→종가, 국장 일봉)"),
    ),
    specs=(
        Spec("A", ("spy_c2c",), ridge=False, live_feasible=True),
        Spec("B", ("spy_pre", "spy_post"), ridge=False, live_feasible=True),
        Spec("C", ("spy_pre", "spy_post", "qqq_post", "semis_post"), ridge=True, live_feasible=True),
        Spec(
            "E", ("spy_pre", "spy_post", "qqq_post", "semis_post", "kospi_prev"), ridge=True, live_feasible=False,
            note="kospi_prev 의 lake 적재 = 다음 날 08:15 KST(국장 아침 체인) — 07:40 실가동에 없음, 측정만",
        ),
    ),
    writes_desk_file=True,
)

US_LANE = Lane(
    market="US",
    target_instrument="SPY",
    target_calendar="XNYS",
    tz="America/New_York",
    cutoff_local=time(9, 0),
    open_local=time(9, 30),
    leader_market="KR",
    leader_calendar="XKRX",
    features=(
        Feature("kospi_c2c", "c2c", ("KOSPI",), "코스피 종가→종가(국장 일봉)"),
        Feature("kospi_pre", "pre", ("KOSPI",), "코스피 시가 갭(직전 종가→시가, 국장 일봉)"),
        Feature("kospi_post", "post", ("KOSPI",), "코스피 장중(시가→종가, 국장 일봉)"),
        Feature("kosdaq_post", "post", ("KOSDAQ",), "코스닥 장중(시가→종가, 국장 일봉)"),
        Feature("krsemis_post", "post", ("005930", "000660"), "삼성전자·SK하이닉스 장중 평균(시가→종가, 국장 일봉)"),
        Feature("spy_prev", "target_prev", (), "SPY 직전 세션 등락(종가→종가, 미장 일봉)"),
    ),
    specs=(
        Spec("A", ("kospi_c2c",), ridge=False, live_feasible=True),
        Spec("B", ("kospi_pre", "kospi_post"), ridge=False, live_feasible=True),
        Spec("C", ("kospi_pre", "kospi_post", "kosdaq_post", "krsemis_post"), ridge=True, live_feasible=True),
        Spec("E", ("kospi_pre", "kospi_post", "kosdaq_post", "krsemis_post", "spy_prev"), ridge=True, live_feasible=True),
    ),
    writes_desk_file=False,
)

def _with_round_two(lane: Lane) -> Lane:
    """Round 2 = B · C · E again under the declared change set (module doc) — A (c2c) is not repeated."""
    from dataclasses import replace

    extra = tuple(_round_two(spec) for spec in lane.specs if spec.round == 1 and spec.id in {"B", "C", "E"})
    return replace(lane, specs=lane.specs + extra)


KR_LANE = _with_round_two(KR_LANE)
US_LANE = _with_round_two(US_LANE)
LANES = {"KR": KR_LANE, "US": US_LANE}


# ── 가용 시각 ───────────────────────────────────────────────────────────────


def cutoff_for(lane: Lane, session: date) -> datetime:
    """C(t) — the target session's local cutoff as an aware UTC instant."""
    return datetime.combine(session, lane.cutoff_local, ZoneInfo(lane.tz)).astimezone(UTC)


def bar_available_at(calendar: Any, session: date) -> datetime:
    """A — a D1 bar's structural availability: that exchange's session close (early closes included) + settle."""
    close = calendar.session_close(session.isoformat()).to_pydatetime()
    return close.astimezone(UTC) + SETTLE


def require_available(name: str, available_at: datetime, cutoff: datetime) -> None:
    """Rule 1 (module doc): refuse any input not available strictly before the cutoff."""
    if not available_at < cutoff:
        raise LookAheadRefused(
            f"{name}: 가용 {rd.utc_iso(available_at)} ≥ 마감 {rd.utc_iso(cutoff)} — 미래 정보라 입력 거부"
        )


def leader_window(lane: Lane, calendars: Mapping[str, Any], prev_target: date, target: date) -> list[date]:
    """W(t) — the leader sessions that closed after the target's session p close and before C(t)."""
    leader = calendars[lane.leader_calendar]
    after = bar_available_at(calendars[lane.target_calendar], prev_target) - SETTLE
    cutoff = cutoff_for(lane, target)
    start = (prev_target - timedelta(days=1)).isoformat()
    end = target.isoformat()
    out = []
    for stamp in leader.sessions_in_range(start, end):
        session = stamp.date()
        close = leader.session_close(session.isoformat()).to_pydatetime().astimezone(UTC)
        if after < close and close + SETTLE < cutoff:
            out.append(session)
    return out


# ── lake 읽기 ───────────────────────────────────────────────────────────────


@dataclass(frozen=True)
class BarRev:
    session: date
    open: float
    close: float
    revision: int
    pit_ns: int | None
    source_id: str
    quality: str


def _months(start: str, end: date) -> list[str]:
    year, month = (int(part) for part in start.split("-"))
    out = []
    while (year, month) <= (end.year, end.month):
        out.append(f"{year:04d}-{month:02d}")
        month += 1
        if month == 13:
            year, month = year + 1, 1
    return out


def read_series(
    lake_root: Path, market: str, instrument: str, months: Sequence[str], read_bars: Callable[..., Mapping[str, Any]],
) -> dict[date, list[BarRev]]:
    """{session date (market local): revisions ascending} for one instrument."""
    tz = ZoneInfo(rd.MARKET_TZ[market])
    out: dict[date, list[BarRev]] = {}
    for _ts, revisions in daily_revisions(lake_root, market, instrument, list(months), read_bars).items():
        for row in revisions:
            scale = 10 ** int(row["price_scale"])
            session = datetime.fromtimestamp(int(row["ts_ns"]) / 1e9, tz).date()
            pit = row.get("pit_available_at_ns")
            out.setdefault(session, []).append(BarRev(
                session=session,
                open=int(row["open"]) / scale,
                close=int(row["close"]) / scale,
                revision=int(row.get("revision") or 0),
                pit_ns=int(pit) if pit is not None else None,
                source_id=str(row.get("source_id") or ""),
                quality=str(row.get("quality") or ""),
            ))
    for revisions in out.values():
        revisions.sort(key=lambda bar: bar.revision)
    return out


def pick_asof(revisions: Sequence[BarRev], cutoff: datetime, *, live: bool, now: datetime | None = None) -> tuple[BarRev, str] | None:
    """Rule 3 (module doc): the highest revision recorded before the cutoff (``PIT``); history falls back to
    the lowest revision as ``STRUCTURAL_BACKFILL``; live never does."""
    cutoff_ns = int(cutoff.timestamp() * 1e9)
    limit_ns = cutoff_ns if now is None else min(cutoff_ns, int(now.timestamp() * 1e9) + 1)
    usable = [bar for bar in revisions if bar.quality in ACCEPTED_QUALITY]
    timed = [bar for bar in usable if bar.pit_ns is not None and bar.pit_ns < limit_ns]
    if timed:
        return max(timed, key=lambda bar: bar.revision), "PIT"
    if live or not usable:
        return None
    return min(usable, key=lambda bar: bar.revision), "STRUCTURAL_BACKFILL"


# ── 입력 계산 ───────────────────────────────────────────────────────────────


@dataclass
class FeatureValue:
    value: float
    bars: list[dict[str, Any]] = field(default_factory=list)
    sessions: list[str] = field(default_factory=list)


def _bar_record(instrument: str, bar: BarRev, basis: str, available_at: datetime) -> dict[str, Any]:
    return {
        "instrument": instrument,
        "session": bar.session.isoformat(),
        "revision": bar.revision,
        "source_id": bar.source_id,
        "quality": bar.quality,
        "basis": basis,
        "available_at": rd.utc_iso(available_at),
        "recorded_at": rd.utc_iso(datetime.fromtimestamp(bar.pit_ns / 1e9, UTC)) if bar.pit_ns is not None else None,
    }


class FeatureBuilder:
    """Computes a lane's inputs for target session t under the module's availability rules."""

    def __init__(
        self, lane: Lane, calendars: Mapping[str, Any], series: Mapping[str, Mapping[date, Sequence[BarRev]]],
    ) -> None:
        self.lane = lane
        self.calendars = calendars
        self.series = series

    def _bar(self, instrument: str, market_calendar: str, session: date, cutoff: datetime, *, live: bool,
             now: datetime | None) -> tuple[BarRev, dict[str, Any]]:
        available_at = bar_available_at(self.calendars[market_calendar], session)
        require_available(f"{instrument} {session.isoformat()}", available_at, cutoff)
        revisions = self.series.get(instrument, {}).get(session)
        if not revisions:
            raise InputMissing(f"{instrument} {session.isoformat()} 일봉이 lake 에 없음")
        picked = pick_asof(revisions, cutoff, live=live, now=now)
        if picked is None:
            raise InputMissing(
                f"{instrument} {session.isoformat()} 일봉이 마감 {rd.utc_iso(cutoff)} 전에 기록되지 않음"
                if live else f"{instrument} {session.isoformat()} 일봉 품질 거부"
            )
        bar, basis = picked
        return bar, _bar_record(instrument, bar, basis, available_at)

    def compute(self, feature: Feature, prev_target: date, target: date, *, live: bool = False,
                now: datetime | None = None) -> FeatureValue:
        lane = self.lane
        cutoff = cutoff_for(lane, target)
        if feature.kind == "target_prev":
            before = self.calendars[lane.target_calendar].previous_session(prev_target.isoformat()).date()
            b0, r0 = self._bar(lane.target_instrument, lane.target_calendar, before, cutoff, live=live, now=now)
            b1, r1 = self._bar(lane.target_instrument, lane.target_calendar, prev_target, cutoff, live=live, now=now)
            value = 100.0 * math.log(b1.close / b0.close)
            return self._guard(feature, FeatureValue(value, [r0, r1], [before.isoformat(), prev_target.isoformat()]))
        window = leader_window(lane, self.calendars, prev_target, target)
        if not window:
            return FeatureValue(0.0, [], [])
        leader = self.calendars[lane.leader_calendar]
        values: list[float] = []
        records: list[dict[str, Any]] = []
        for instrument in feature.instruments:
            first, *_rest = window
            last = window[-1]
            bf, rf = self._bar(instrument, lane.leader_calendar, first, cutoff, live=live, now=now)
            bl, rl = (bf, rf) if last == first else self._bar(instrument, lane.leader_calendar, last, cutoff, live=live, now=now)
            records.extend([rf] if last == first else [rf, rl])
            post = 100.0 * math.log(bl.close / bf.open)
            if feature.kind == "post":
                values.append(post)
                continue
            before = leader.previous_session(first.isoformat()).date()
            bp, rp = self._bar(instrument, lane.leader_calendar, before, cutoff, live=live, now=now)
            records.append(rp)
            pre = 100.0 * math.log(bf.open / bp.close)
            values.append(pre if feature.kind == "pre" else pre + post)
        value = sum(values) / len(values)
        return self._guard(feature, FeatureValue(value, records, [s.isoformat() for s in window]))

    @staticmethod
    def _guard(feature: Feature, value: FeatureValue) -> FeatureValue:
        if not math.isfinite(value.value) or abs(value.value) > EXTREME_PCT:
            raise InputMissing(f"{feature.name} = {value.value!r} — |값| > {EXTREME_PCT:g}% (분할·병합 오염 가드)")
        return value


def gap_targets(lane: Lane, calendars: Mapping[str, Any], target_series: Mapping[date, Sequence[BarRev]]) -> dict[date, tuple[date, float]]:
    """{t: (p, gap %)} — open(t) ÷ close(p) - 1 from the highest revisions, p = the calendar's previous session,
    both in the lake."""
    calendar = calendars[lane.target_calendar]
    out: dict[date, tuple[date, float]] = {}
    for session in sorted(target_series):
        try:
            prev = calendar.previous_session(session.isoformat()).date()
        except Exception:
            continue
        if prev not in target_series:
            continue
        today = max(target_series[session], key=lambda bar: bar.revision)
        before = max(target_series[prev], key=lambda bar: bar.revision)
        if before.close > 0 and today.open > 0:
            out[session] = (prev, (today.open / before.close - 1.0) * 100.0)
    return out


# ── 모델 ────────────────────────────────────────────────────────────────────


@dataclass(frozen=True)
class Fit:
    intercept: float
    coefficients: tuple[float, ...]
    penalty: float

    def predict(self, x: Sequence[float]) -> float:
        return float(self.intercept + sum(c * float(v) for c, v in zip(self.coefficients, x, strict=True)))


def decay_weights(n: int, half_life: int | None) -> Any:
    """Row j of n rows, predicting row n: weight 0.5^((n - j)/half_life); ``None`` = equal weights."""
    import numpy as np

    if half_life is None:
        return np.ones(n)
    ages = n - np.arange(n, dtype=float)
    return np.power(0.5, ages / float(half_life))


def fit(x_rows: Any, y: Any, *, ridge: bool, weights: Any = None) -> Fit:
    """(Weighted) OLS, or ridge on (weighted-)standardized inputs with λ = 0.01·Σw; the intercept is not penalized."""
    import numpy as np

    x = np.asarray(x_rows, dtype=float)
    target = np.asarray(y, dtype=float)
    w = np.ones(len(target)) if weights is None else np.asarray(weights, dtype=float)
    total = float(w.sum())
    mean = (w[:, None] * x).sum(axis=0) / total
    scale = np.sqrt((w[:, None] * (x - mean) ** 2).sum(axis=0) / total)
    scale[scale == 0] = 1.0
    z = (x - mean) / scale
    target_mean = float((w * target).sum() / total)
    penalty = RIDGE_PER_SAMPLE * total if ridge else 0.0
    gram = z.T @ (w[:, None] * z) + penalty * np.eye(z.shape[1])
    beta_z = np.linalg.solve(gram, z.T @ (w * (target - target_mean)))
    beta = beta_z / scale
    intercept = float(target_mean - mean @ beta)
    return Fit(intercept, tuple(float(b) for b in beta), penalty)


def fit_spec(spec: Spec, x_rows: Any, y: Any) -> Fit:
    """The one fit path the walk-forward and the forecast share (age = rows before the predicted session)."""
    return fit(x_rows, y, ridge=spec.ridge, weights=decay_weights(len(y), spec.half_life))


def _quantile(values: Sequence[float], q: float) -> float:
    import numpy as np

    return float(np.quantile(np.asarray(values, dtype=float), q))


def gap_scale(targets: Mapping[date, tuple[date, float]], session: date) -> float | None:
    """s — the median |gap| of the SCALE_SESSIONS target sessions strictly before ``session`` (all opens known
    before it), ``None`` with fewer."""
    import bisect

    ordered = sorted(targets)
    k = bisect.bisect_left(ordered, session)
    if k < SCALE_SESSIONS:
        return None
    window = sorted(abs(targets[d][1]) for d in ordered[k - SCALE_SESSIONS:k])
    mid = SCALE_SESSIONS // 2
    median = window[mid] if SCALE_SESSIONS % 2 else (window[mid - 1] + window[mid]) / 2
    return max(median, 0.01)


@dataclass
class Prediction:
    session: date
    actual: float
    forecast: float
    scale: float | None = None
    low: float | None = None
    high: float | None = None


def band(spec: Spec, forecast: float, past: Sequence[Prediction], scale_now: float | None) -> tuple[float, float, float] | None:
    """(low, high, P(gap > 0)) from the BAND_RESIDUALS predictions in ``past`` (all before the session); the
    one band path the walk-forward and the forecast share. ``None`` = not enough history."""
    recent = list(past)[-BAND_RESIDUALS:]
    if len(recent) < BAND_RESIDUALS:
        return None
    if spec.band_scaled:
        if scale_now is None or any(p.scale is None for p in recent):
            return None
        draws = [scale_now * (p.actual - p.forecast) / p.scale for p in recent]  # type: ignore[operator]
    else:
        draws = [p.actual - p.forecast for p in recent]
    low = forecast + _quantile(draws, BAND_QUANTILES[0])
    high = forecast + _quantile(draws, BAND_QUANTILES[1])
    return low, high, sum(1 for d in draws if forecast + d > 0) / len(draws)


def walk_forward(
    spec: Spec, rows: Sequence[tuple[date, float, Sequence[float]]], sessions: Sequence[date],
    targets: Mapping[date, tuple[date, float]],
) -> list[Prediction]:
    """Expanding window: each session in ``sessions`` predicted from the rows strictly before it (≥ MIN_TRAIN);
    each prediction then gets the band of the BAND_RESIDUALS out-of-sample predictions before it."""
    import numpy as np

    ordered = sorted(rows, key=lambda row: row[0])
    index = {row[0]: i for i, row in enumerate(ordered)}
    x = np.asarray([r[2] for r in ordered], dtype=float)
    y = np.asarray([r[1] for r in ordered], dtype=float)
    predictions: list[Prediction] = []
    for session in sessions:
        i = index[session]
        if i < MIN_TRAIN:
            continue
        model = fit_spec(spec, x[:i], y[:i])
        predictions.append(Prediction(session, float(y[i]), model.predict(x[i]), gap_scale(targets, session)))
    for k, item in enumerate(predictions):
        banded = band(spec, item.forecast, predictions[:k], item.scale)
        if banded is not None:
            item.low, item.high, _up = banded
    return predictions


def metrics(predictions: Sequence[Prediction]) -> dict[str, Any]:
    """The fixed metrics (module doc) over predictions that carry a band."""
    scored = [p for p in predictions if p.low is not None and p.high is not None]
    n = len(scored)
    if n == 0:
        return {"n_eval": 0, "passed": False, "fail_reasons": ["평가 세션 없음"]}
    errors = [p.actual - p.forecast for p in scored]
    mae = sum(abs(e) for e in errors) / n
    rmse = math.sqrt(sum(e * e for e in errors) / n)
    mae_naive = sum(abs(p.actual) for p in scored) / n
    rmse_naive = math.sqrt(sum(p.actual * p.actual for p in scored) / n)
    directional = [p for p in scored if abs(p.actual) > DIRECTION_MIN_ABS_PCT]
    hits = sum(1 for p in directional if p.forecast != 0 and math.copysign(1, p.forecast) == math.copysign(1, p.actual))
    covered = sum(1 for p in scored if p.low <= p.actual <= p.high)  # type: ignore[operator]
    coverage = covered / n
    passed = bool(mae < mae_naive and COVERAGE_PASS[0] <= coverage <= COVERAGE_PASS[1])
    return {
        "n_eval": n,
        "window_first": scored[0].session.isoformat(),
        "window_last": scored[-1].session.isoformat(),
        "mae": round(mae, 6),
        "rmse": round(rmse, 6),
        "mae_naive_zero": round(mae_naive, 6),
        "rmse_naive_zero": round(rmse_naive, 6),
        "mae_vs_naive": round(mae / mae_naive - 1.0, 6) if mae_naive > 0 else None,
        "direction_sessions": len(directional),
        "direction_hit_rate": round(hits / len(directional), 6) if directional else None,
        "interval_coverage": round(coverage, 6),
        "mean_interval_width": round(sum(p.high - p.low for p in scored) / n, 6),  # type: ignore[operator]
        "passed": passed,
        "fail_reasons": [
            *([] if mae < mae_naive else [f"평균 오차 {mae:.3f}%p ≥ 무예측 {mae_naive:.3f}%p"]),
            *([] if COVERAGE_PASS[0] <= coverage <= COVERAGE_PASS[1]
              else [f"80% 구간 적중 {coverage:.1%} — 통과 범위 {COVERAGE_PASS[0]:.0%}-{COVERAGE_PASS[1]:.0%} 밖"]),
        ],
    }


def validation_summary(spec: Spec, result: Mapping[str, Any]) -> str:
    """The one line the desk shows verbatim (the UI computes nothing)."""
    tail = f"{spec.round}차 명세 {spec.id}"
    if not result.get("n_eval"):
        return f"순차 검증 세션 없음 · {tail}"
    hit = result["direction_hit_rate"]
    hit_text = (
        f"방향 적중 {hit:.0%}(갭 {DIRECTION_MIN_ABS_PCT:g}% 초과 {result['direction_sessions']}세션)"
        if hit is not None else "방향 적중 없음(갭 0.2% 초과 세션 없음)"
    )
    return (
        f"과거 {result['n_eval']}세션 순차 검증({result['window_first']}~{result['window_last']}) · "
        f"평균 오차 {result['mae']:.2f}%p(무예측 {result['mae_naive_zero']:.2f}%p 대비 {result['mae_vs_naive']:+.0%}) · "
        f"{hit_text} · 80% 구간 적중 {result['interval_coverage']:.0%} · {tail}"
    )


# ── 작업 ────────────────────────────────────────────────────────────────────


def next_target_session(lane: Lane, calendars: Mapping[str, Any], now: datetime) -> date:
    """Today when it is a session and its open is still ahead (local), else the next session."""
    calendar = calendars[lane.target_calendar]
    local = now.astimezone(ZoneInfo(lane.tz))
    today = local.date()
    if calendar.is_session(today.isoformat()):
        if local.time() < lane.open_local:
            return today
        return calendar.next_session(today.isoformat()).date()
    return calendar.date_to_session(today.isoformat(), direction="next").date()


def load_calendars(lane: Lane) -> dict[str, Any]:
    import exchange_calendars as xc

    return {name: xc.get_calendar(name) for name in {lane.target_calendar, lane.leader_calendar}}


def _prediction_rows(preds: Sequence[Prediction]) -> list[dict[str, Any]]:
    return [
        {"session": p.session.isoformat(), "actual": round(p.actual, 6), "forecast": round(p.forecast, 6),
         "low": round(p.low, 6), "high": round(p.high, 6)}  # type: ignore[arg-type]
        for p in preds if p.low is not None and p.high is not None
    ]


def run(
    lane: Lane, data_root: Path, lake_root: Path, now: datetime, read_bars: Callable[..., Mapping[str, Any]],
    log: Callable[[str], None], *, calendars: Mapping[str, Any] | None = None, history_start: str = HISTORY_START,
) -> tuple[int, dict[str, Any]]:
    calendars = calendars or load_calendars(lane)
    target_session = next_target_session(lane, calendars, now)
    months = _months(history_start, now.astimezone(ZoneInfo(lane.tz)).date())
    instruments: dict[str, str] = {lane.target_instrument: lane.market}
    for feature in lane.features:
        for instrument in feature.instruments:
            instruments[instrument] = lane.leader_market
    series = {
        instrument: read_series(lake_root, market, instrument, months, read_bars)
        for instrument, market in instruments.items()
    }
    builder = FeatureBuilder(lane, calendars, series)
    targets = {d: v for d, v in gap_targets(lane, calendars, series[lane.target_instrument]).items() if d < target_session}

    # 세션마다 입력(실패 = 그 입력 결손, 사유 집계)
    values: dict[str, dict[date, float]] = {f.name: {} for f in lane.features}
    missing: dict[str, int] = {f.name: 0 for f in lane.features}
    for session, (prev, _gap) in targets.items():
        for feature in lane.features:
            try:
                values[feature.name][session] = builder.compute(feature, prev, session).value
            except (InputMissing, LookAheadRefused):
                missing[feature.name] += 1

    def rows_for(spec: Spec) -> list[tuple[date, float, list[float]]]:
        return [
            (session, targets[session][1], [values[name][session] for name in spec.features])
            for session in sorted(targets)
            if all(session in values[name] for name in spec.features)
        ]

    spec_rows = {spec.id: rows_for(spec) for spec in lane.specs}
    common = sorted(set.intersection(*({r[0] for r in rows} for rows in spec_rows.values())))
    span = EVAL_SESSIONS + BAND_RESIDUALS
    predicted_sessions = common[-span:]
    prior_sessions = common[-2 * span:-span]
    results: dict[str, dict[str, Any]] = {}
    predictions: dict[str, list[Prediction]] = {}
    for spec in lane.specs:
        preds = walk_forward(spec, spec_rows[spec.id], predicted_sessions, targets)
        predictions[spec.id] = preds
        result = metrics(preds)
        result["n_train_rows"] = len(spec_rows[spec.id])
        result["train_first"] = spec_rows[spec.id][0][0].isoformat() if spec_rows[spec.id] else None
        prior = metrics(walk_forward(spec, spec_rows[spec.id], prior_sessions, targets))
        result["prior_block"] = {k: prior.get(k) for k in (
            "n_eval", "window_first", "window_last", "mae", "mae_naive_zero", "mae_vs_naive", "direction_hit_rate",
            "interval_coverage", "passed")}
        results[spec.id] = result
        log(
            f"{lane.market} {spec.round}차 명세 {spec.id} {list(spec.features)} · 평가 {result.get('n_eval')} · "
            f"MAE {result.get('mae')} (0 {result.get('mae_naive_zero')}) · RMSE {result.get('rmse')} "
            f"(0 {result.get('rmse_naive_zero')}) · 방향 {result.get('direction_hit_rate')} · 구간 {result.get('interval_coverage')} · "
            f"통과 {result.get('passed')} · 앞 구간 MAE {prior.get('mae')} (0 {prior.get('mae_naive_zero')}) 구간 {prior.get('interval_coverage')}"
        )

    eligible = [s for s in lane.specs if s.live_feasible and results[s.id].get("passed")]
    chosen = min(eligible, key=lambda s: (results[s.id]["mae"], len(s.features), s.round)) if eligible else None
    best_live = min(
        (s for s in lane.specs if s.live_feasible and results[s.id].get("n_eval")),
        key=lambda s: results[s.id]["mae"], default=None,
    )

    def spec_record(spec: Spec) -> dict[str, Any]:
        return {
            "id": spec.id, "features": list(spec.features), "estimator": spec.estimator(), "band": spec.band_rule(),
            "live_feasible": spec.live_feasible, "note": spec.note, "metrics": results[spec.id],
        }

    validation = {
        "schema": VALIDATION_SCHEMA,
        "market": lane.market,
        "generated_at_utc": rd.utc_iso(now),
        "target_definition": f"{lane.target_instrument} 세션 시가 ÷ 직전 세션 종가 - 1(%) — lake D1 가장 높은 revision",
        "rule": {
            "cutoff_local": lane.cutoff_local.isoformat(timespec="minutes"),
            "tz": lane.tz,
            "min_train": MIN_TRAIN,
            "eval_sessions": EVAL_SESSIONS,
            "band_residuals": BAND_RESIDUALS,
            "band_quantiles": list(BAND_QUANTILES),
            "coverage_pass": list(COVERAGE_PASS),
            "direction_min_abs_pct": DIRECTION_MIN_ABS_PCT,
            "ridge_per_sample": RIDGE_PER_SAMPLE,
        },
        "input_missing_sessions": missing,
        "rounds": [
            {"round": 1, "fixed_at": "2026-10-25 (결과 보기 전)",
             "specs": [spec_record(s) for s in lane.specs if s.round == 1]},
            {"round": 2, "declared_after": ROUND_TWO_DECLARED, "half_life": HALF_LIFE, "scale_sessions": SCALE_SESSIONS,
             "specs": [spec_record(s) for s in lane.specs if s.round == 2]},
        ],
        "chosen": chosen.id if chosen else None,
        "predictions": {spec_id: _prediction_rows(preds) for spec_id, preds in predictions.items()},
    }
    rd.write_json(data_root / "learning" / "open_gap" / f"{lane.market}_validation.json", validation)

    document = _forecast_document(lane, now, target_session, chosen, best_live, results, spec_rows, predictions, builder, targets)
    if lane.writes_desk_file:
        rd.write_json(data_root / "state" / "open_gap_forecast.json", document)
    log(f"{lane.market} 대상 {target_session} · 상태 {document['status']} · 예보 {document['forecast_pct']} · 명세 {chosen.id if chosen else None}")
    return rd.EXIT_OK, document


def _compact(value: Any) -> Any:
    """The model block without ``None`` leaves: a measurement the job did not make is absent, not a bare
    null (the desk's every-null-has-a-reason rule applies to the top-level cells, which keep their nulls)."""
    if isinstance(value, Mapping):
        return {k: _compact(v) for k, v in value.items() if v is not None}
    if isinstance(value, list):
        return [_compact(v) for v in value if v is not None]
    return value


def _forecast_document(
    lane: Lane, now: datetime, target_session: date, chosen: Spec | None, best_live: Spec | None,
    results: Mapping[str, Mapping[str, Any]], spec_rows: Mapping[str, Sequence[tuple[date, float, Sequence[float]]]],
    predictions: Mapping[str, Sequence[Prediction]], builder: FeatureBuilder,
    targets: Mapping[date, tuple[date, float]],
) -> dict[str, Any]:
    base: dict[str, Any] = {
        "schema": SCHEMA,
        "market": lane.market,
        "status": None,
        "as_of": rd.utc_iso(now),
        "target_session": target_session.isoformat(),
        "cutoff_at": rd.utc_iso(cutoff_for(lane, target_session)),
        "authority": AUTHORITY,
        "forecast_pct": None,
        "interval_low": None,
        "interval_high": None,
        "interval_level": INTERVAL_LEVEL,
        "prob_gap_up": None,
        "inputs_used": {},
        "excluded_inputs": {},
        "training_end_session": None,
        "n_train": None,
        "walk_forward_mae": None,
        "direction_hit_rate": None,
        "model_version": None,
        "model": None,
        "validation_summary": None,
        "blank_reason": None,
    }
    shown = chosen or best_live
    if shown is not None:
        result = results[shown.id]
        base["validation_summary"] = validation_summary(shown, result)
        base["walk_forward_mae"] = result.get("mae")
        base["direction_hit_rate"] = result.get("direction_hit_rate")
    if chosen is None:
        def why(spec: Spec) -> str:
            reasons = list(results[spec.id].get("fail_reasons") or [])
            if not spec.live_feasible:
                reasons.append("실가동 불가(측정만)")
            return f"명세 {spec.id} " + (", ".join(reasons) or "통과")

        base["status"] = "UNAVAILABLE_VALIDATION_FAILED"
        base["blank_reason"] = "과거 세션 순차 검증을 통과한 명세 없음 — " + "; ".join(why(s) for s in lane.specs)
        base["model"] = _compact({"family": MODEL_FAMILY, "specs": {s.id: results[s.id] for s in lane.specs}})
        return base

    prev_target = builder.calendars[lane.target_calendar].previous_session(target_session.isoformat()).date()
    used: dict[str, Any] = {}
    x: list[float] = []
    base["model_version"] = f"{MODEL_FAMILY}:{chosen.id}"
    try:
        for name in chosen.features:
            feature = lane.feature(name)
            value = builder.compute(feature, prev_target, target_session, live=True, now=now)
            x.append(value.value)
            used[name] = _compact({
                "feature_value": round(value.value, 6), "return_pct": round(value.value, 6),
                "source": feature.source_label, "sessions": value.sessions, "bars": value.bars,
                "as_of": max((b["recorded_at"] for b in value.bars if b["recorded_at"]), default=None),
                "note": None if value.bars else "창에 미장 세션 없음(휴장) — 값 0",
                "quality": "OK", "normalization": "RAW_MODEL_FEATURE",
            })
    except (InputMissing, LookAheadRefused) as error:
        base["status"] = "UNAVAILABLE_INPUT_MISSING"
        base["blank_reason"] = f"{target_session} 예보 입력 결손 — {error}"
        base["excluded_inputs"] = {name: "MISSING" for name in chosen.features if name not in used}
        return base

    rows = spec_rows[chosen.id]
    model = fit_spec(chosen, [r[2] for r in rows], [r[1] for r in rows])
    for name, coefficient in zip(chosen.features, model.coefficients, strict=True):
        used[name]["weight"] = round(coefficient, 6)
    forecast = model.predict(x)
    scale_now = gap_scale(targets, target_session)
    banded = band(chosen, forecast, predictions[chosen.id], scale_now)
    if banded is None:
        base["status"] = "UNAVAILABLE_INPUT_MISSING"
        base["blank_reason"] = f"{target_session} 구간 표본 부족(직전 {BAND_RESIDUALS} 표본외 예측 · {SCALE_SESSIONS} 세션 갭 척도)"
        return base
    low, high, prob_up = banded
    result = results[chosen.id]
    base.update({
        "status": "OBSERVED",
        "forecast_pct": round(forecast, 6),
        "interval_low": round(low, 6),
        "interval_high": round(high, 6),
        "prob_gap_up": round(prob_up, 6),
        "inputs_used": used,
        "training_end_session": rows[-1][0].isoformat(),
        "n_train": len(rows),
        "model": _compact({
            "family": MODEL_FAMILY,
            "round": chosen.round,
            "spec": chosen.id,
            "features": list(chosen.features),
            "estimator": chosen.estimator(),
            "intercept": round(model.intercept, 6),
            "coefficients": {n: round(c, 6) for n, c in zip(chosen.features, model.coefficients, strict=True)},
            "n_train": len(rows),
            "train_first": rows[0][0].isoformat(),
            "train_last": rows[-1][0].isoformat(),
            "band": chosen.band_rule(),
            "band_scale_now": None if scale_now is None else round(scale_now, 6),
            "band_residuals_through": predictions[chosen.id][-1].session.isoformat() if predictions[chosen.id] else None,
            "validation": dict(result),
            "walk_forward_window": {
                "first": result.get("window_first"), "last": result.get("window_last"), "n": result.get("n_eval"),
                "rule": f"확장 창 · t 앞 세션만 학습(최소 {MIN_TRAIN}) · 마지막 {EVAL_SESSIONS} 세션 평가",
            },
            "other_specs": {s.id: results[s.id] for s in lane.specs if s.id != chosen.id},
        }),
    })
    return base


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="시가 갭 예보(walk-forward 검증 뒤에만, OBSERVE_ONLY)")
    parser.add_argument("--lane", choices=sorted(LANES), default="KR")
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--lake-root", default=None, help="기본 = <data-root>/lake/canonical")
    return parser


def main(
    argv: list[str] | None = None,
    *,
    now: datetime | None = None,
    read_bars: Callable[..., Mapping[str, Any]] | None = None,
    calendars: Mapping[str, Any] | None = None,
    history_start: str = HISTORY_START,
) -> int:
    args = build_parser().parse_args(argv)
    lane = LANES[args.lane]
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    log = rd.JobLog(data_root, JOB, lane.market, moment)
    if read_bars is None:
        import stockcore

        def read_bars(root: str, market: str, tf: str, date_iso: str, instrument: str) -> Mapping[str, Any]:
            return stockcore.lake_read_bars_instrument(root, market, tf, date_iso, instrument)

    lake_root = Path(args.lake_root) if args.lake_root else data_root / "lake" / "canonical"
    code, _document = run(lane, data_root, lake_root, moment, read_bars, log, calendars=calendars, history_start=history_start)
    return code


if __name__ == "__main__":
    raise SystemExit(main())
