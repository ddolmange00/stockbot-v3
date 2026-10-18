"""US D1 재구축 대조 규칙 — 지금 독자가 읽는 lane(A, yfinance 이관 행이 든 lake)과 KIS 원가로 다시 지은 lane(B)을
**같은 커널 뷰**(`stock_data::adjust` · `stockcore.bars_view_panel`)로 읽어, 겹친 세션의 하루 수익률이 같은지 본다
(`docs/research/2026-10-18-us-d1-rebuild.md` §6, 규칙 :data:`PARITY_RULE`).

왜 수익률인가: 두 뷰는 각자 마지막 봉 기준으로 소급 조정되므로 수준은 상수배만큼 다를 수 있다 — 하루 수익률은 그 상수와
무관하고, 두 원천이 같은 세션을 같은 값으로 봤는지(또는 조정이 다른지)를 그 세션에서 드러낸다.

원인 판정은 뷰가 각 lane 에 곱한 배수의 **걸음**으로 한다(파이썬에서 계수를 다시 계산하지 않는다 — 계수는 커널 몫):

* ``mA`` = A 의 뷰 배수(뷰 종가 / 저장 종가)가 그 세션에서 바뀐 비 — 원장 배당을 Yahoo 행에서 되돌린 자리(자본 행위는 A 에서
  되돌림·재적용이 상쇄돼 걸음이 없다);
* ``mB`` = B 의 같은 비 — 원장의 자본 계수가 원가 lane 에 곱해진 자리(원가에 배당을 곱하는 정책은 없다).

판정(:func:`compare_lane`)은 종목마다 ``PASS`` · ``FAIL`` · ``INSUFFICIENT`` · ``NOT_FETCHED`` 이고, 실패 사유와 계단 목록,
그리고 전환이 매매 입력을 얼마나 바꾸는지(수준 변화·거래대금 획득·이음매)를 함께 낸다. 판단 권한 0 — 사실 대조만 한다.
"""

from __future__ import annotations

import math
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from fractions import Fraction
from statistics import median
from typing import Any

#: 이 규칙의 이름·판(바뀌면 이전 보고로는 전환할 수 없다 — `rebuild_us_d1.py commit` 이 맞춰 본다).
#: ``.2`` = Yahoo 원가 반올림 허용(:data:`YAHOO_ROUNDING`) · :data:`A_BREAK_REMOVED` (실 lane 대조 2026-10-18 뒤).
PARITY_RULE = "us-d1-rebuild-parity.2026-10-18.2"
#: Yahoo 이관 원천(`bars_ingest/merge.rs` `MIGRATED_SOURCES` 의 총수익 쪽, `adjust/view.rs` `TOTAL_RETURN_SOURCES`).
YAHOO_SOURCE = "yfinance_adjusted_history"
#: 같은 lane 의 다른 이관 원천 — 이음매 앵커를 고를 때 원가 봉이 아니다(merge.rs `MIGRATED_SOURCES`).
MIGRATED_SOURCES = frozenset({YAHOO_SOURCE, "kis_us_daily_history"})

#: 일치 허용 — 상대 0.2 % + A 저장 눈금(소수 넷째 자리) + **Yahoo 의 원가 반올림**(:data:`YAHOO_ROUNDING`).
TOL_REL = 0.002
TICK = 1e-4
#: Yahoo 이관 이력은 조정 전 원가를 센트로 반올림한 뒤 계수를 곱했다 — 실 lake 2026-10-18: TNXP 2020-02-12 원가 0.468
#: (Tiingo) 에 Yahoo 300800 = 0.47 × 640000(뒤의 병합 계수). 그래서 봉마다 원가 기준 반 센트의 상대 오차가 있다 — 원가
#: (B 저장 종가) 0.47 이면 ±1.06 %, 20 달러면 ±0.025 %. 저장된 조정값의 눈금(:data:`TICK`)으로는 이것을 볼 수 없다.
YAHOO_ROUNDING = 0.005
#: 뷰 배수 걸음 판정 — 뷰 가격은 저장 scale + 4 자리라 정상 가격의 반올림은 1e-8 수준이다.
MULTIPLIER_TOL = 1e-5
#: 배당 크기 띠: 원장이 되돌리지 못한 Yahoo 배당 계수(1 - D/C)의 하한 — 분기 배당 4.5 % 까지.
DIVIDEND_LOW = 0.955
#: 원장 배당 되돌림이 Yahoo 와 어긋난 잔차 상한.
UNDO_RESIDUE_MAX = 0.06
#: 한 봉·두 봉만 다른 것(되돌아오는 계단)으로 보는 걸음 수 상한.
MAX_ISOLATED_STEPS = 3
#: 봉 값 차이 허용 = max(3, 겹친 세션의 0.2 %).
BAR_VALUE_MIN = 3
BAR_VALUE_SHARE = 0.002
#: Yahoo 세션 중 B 가 덮은(행 또는 체결 없음) 몫의 하한 — 그 밖은 전환 뒤 규칙 7 의 빈칸이 된다.
MIN_COVERAGE = 0.98
#: 이보다 겹친 세션이 적으면 판정하지 않는다.
MIN_SHARED = 20
#: 분할 계수 힌트 — p:1 · 1:q(q ≤ 1000) · p:q(둘 다 ≤ 25), 1 % 안.
HINT_MAX_INTEGER = 1000
HINT_MAX_PAIR = 25
HINT_TOL = 0.01

AGREE = "AGREE"
BAR_VALUE = "BAR_VALUE"
YAHOO_DIVIDEND = "YAHOO_DIVIDEND"
DIVIDEND_UNDO_RESIDUE = "DIVIDEND_UNDO_RESIDUE"
LEDGER_GAP = "LEDGER_GAP"
CAPITAL_FACTOR_MISMATCH = "CAPITAL_FACTOR_MISMATCH"
DISAGREE = "DISAGREE"
#: 지금 lane(A)에서 커널이 이미 끊거나 검증 대기로 표시한 자리인데 B 는 이어진다 — 전환이 그 끊김을 없앤다
#: (실례: PSHG 2020-11-02 — Yahoo 가 1:10 병합을 조정하지 않았는데 뷰가 원장 계수를 Yahoo 봉에서 되돌려 ×100 단절).
A_BREAK_REMOVED = "A_BREAK_REMOVED"
#: 판정을 FAIL 로 만드는 계단.
FAILING = frozenset({LEDGER_GAP, CAPITAL_FACTOR_MISMATCH, DISAGREE})
#: 적고 넘어가는 계단(B 가 정책 기준이다).
BENIGN = frozenset({YAHOO_DIVIDEND, DIVIDEND_UNDO_RESIDUE, A_BREAK_REMOVED})

PASS = "PASS"
FAIL = "FAIL"
INSUFFICIENT = "INSUFFICIENT"
NOT_FETCHED = "NOT_FETCHED"
VIEW_REFUSED = "VIEW_REFUSED"
VERDICTS = (PASS, FAIL, INSUFFICIENT, NOT_FETCHED, VIEW_REFUSED)


@dataclass(frozen=True)
class Lane:
    """한 종목의 한 lane — `bars_view_panel` / `bars_daily_panel` 의 항목 하나(날짜 = ``YYYYMMDD``)."""

    days: tuple[str, ...]
    close: tuple[float, ...]
    volume: tuple[float, ...] = ()
    turnover: tuple[float | None, ...] = ()
    source: tuple[str, ...] = ()
    cuts: frozenset[str] = frozenset()
    pending: frozenset[str] = frozenset()

    @classmethod
    def from_panel(cls, entry: Mapping[str, Any] | None) -> Lane:
        if not entry:
            return cls(days=(), close=())
        return cls(
            days=tuple(str(d) for d in entry.get("days") or ()),
            close=tuple(float(c) for c in entry.get("close") or ()),
            volume=tuple(float(v) for v in entry.get("volume") or ()),
            turnover=tuple(None if t is None else float(t) for t in entry.get("turnover") or ()),
            source=tuple(str(s) for s in entry.get("source") or ()),
            cuts=frozenset(str(d) for d in entry.get("cuts") or ()),
            pending=frozenset(str(d) for d in entry.get("pending_breaks") or ()),
        )

    def index(self) -> dict[str, int]:
        return {day: i for i, day in enumerate(self.days)}


@dataclass(frozen=True)
class Step:
    """겹친 두 세션 사이의 일치하지 않는 걸음 하나."""

    day: str
    prev_day: str
    cls: str
    s: float
    m_a: float
    m_b: float
    tol: float
    a_prev_stored: float
    a_stored: float
    b_prev_stored: float
    b_stored: float
    #: 분할 계수 힌트 ``1/s`` 의 단순비(이후:이전 주식수), 없으면 None.
    hint: tuple[int, int] | None = None


@dataclass
class LaneResult:
    """한 종목의 대조 결과."""

    instrument_id: str
    verdict: str
    reasons: list[str] = field(default_factory=list)
    yahoo_sessions: int = 0
    yahoo_in_span: int = 0
    outside_span: int = 0
    shared: int = 0
    no_trade_covered: int = 0
    missing: int = 0
    #: B 범위 안에서 B 에는 봉이 있고 A 에는 없는 세션 — 지금은 체결 없음으로 읽히는 Yahoo 행(분할 조정으로 반올림된
    #: 거래량 0, 규칙 6)이 전환 뒤 KIS 봉이 된다. 매매 입력의 변화라 센다.
    gained_bars: int = 0
    #: 겹친 걸음의 허용 중앙값 — 크면(원가 몇 센트의 lane) 이 대조가 볼 수 있는 것이 적다.
    tol_median: float | None = None
    span_first: str | None = None
    span_last: str | None = None
    classes: dict[str, int] = field(default_factory=dict)
    bar_value_sessions: int = 0
    steps: list[Step] = field(default_factory=list)
    level_change_window: float | None = None
    level_change_all: float | None = None
    turnover_gained: int = 0
    volume_ratio_median: float | None = None
    cuts_added: int = 0
    cuts_removed: int = 0
    pending_added: int = 0
    pending_removed: int = 0
    seam_day: str | None = None
    seam_now: float | None = None
    seam_raw: float | None = None


def tolerance(a_prev: float, a_cur: float, b_prev: float, b_cur: float) -> float:
    """한 걸음의 일치 허용 — :data:`TOL_REL` + A 저장 종가마다 :data:`TICK` / 가격 + B 원가마다
    :data:`YAHOO_ROUNDING` / 원가(Yahoo 가 조정 전에 센트로 반올림했다)."""
    a_part = sum(TICK / value for value in (a_prev, a_cur) if value > 0)
    b_part = sum(YAHOO_ROUNDING / value for value in (b_prev, b_cur) if value > 0)
    return TOL_REL + a_part + b_part


def _agrees(ratio: float, tol: float) -> bool:
    return ratio > 0 and abs(math.log(ratio)) <= math.log1p(tol)


def simple_ratio(value: float) -> tuple[int, int] | None:
    """`value` 에 :data:`HINT_TOL` 안으로 가까운 단순비(1 제외) — p:1 · 1:q(≤ :data:`HINT_MAX_INTEGER`) · p:q(≤ :data:`HINT_MAX_PAIR`)."""
    if not value > 0 or not math.isfinite(value):
        return None
    candidates: list[Fraction] = []
    if value >= 1:
        candidates.append(Fraction(max(1, min(HINT_MAX_INTEGER, round(value))), 1))
    else:
        candidates.append(Fraction(1, max(1, min(HINT_MAX_INTEGER, round(1 / value)))))
    near = Fraction(value).limit_denominator(HINT_MAX_PAIR)
    if near.numerator <= HINT_MAX_PAIR and near.denominator <= HINT_MAX_PAIR:
        candidates.append(near)
    best: tuple[float, Fraction] | None = None
    for cand in candidates:
        if cand == 1 or cand <= 0:
            continue
        err = abs(math.log(value / float(cand)))
        if best is None or err < best[0]:
            best = (err, cand)
    if best is None or best[0] > math.log1p(HINT_TOL):
        return None
    return best[1].numerator, best[1].denominator


def classify(s: float, m_a: float, m_b: float, tol: float) -> str:
    """끊김 없이 이어진(되돌아오지 않는) 걸음 하나의 원인(모듈 설명 · 설계 노트 §6 표)."""
    if _agrees(s, tol):
        return AGREE
    a_step = abs(math.log(m_a)) > MULTIPLIER_TOL if m_a > 0 else True
    b_step = abs(math.log(m_b)) > MULTIPLIER_TOL if m_b > 0 else True
    if b_step:
        return CAPITAL_FACTOR_MISMATCH
    if a_step:
        return DIVIDEND_UNDO_RESIDUE if abs(s - 1) <= UNDO_RESIDUE_MAX else DISAGREE
    if DIVIDEND_LOW <= s < 1:
        return YAHOO_DIVIDEND
    if (
        (s < DIVIDEND_LOW or s > 1)
        and simple_ratio(1 / s) is not None
        and abs(math.log(s)) >= -math.log(DIVIDEND_LOW)
    ):
        return LEDGER_GAP
    return DISAGREE


def compare_lane(
    instrument_id: str,
    *,
    a_view: Lane,
    a_stored: Lane,
    b_view: Lane,
    b_stored: Lane,
    b_no_trade: Iterable[str] = (),
    window_start: str | None = None,
) -> LaneResult:
    """A(지금 읽는 lane)와 B(재구축 원가 lane)를 대조한다(모듈 설명). 날짜는 모두 ``YYYYMMDD``.

    `b_no_trade` = B 원천이 체결 없음이라 한 세션(규칙 6 이 뷰에서 뺀 거래량 0 행) — 덮은 것으로 센다.
    `window_start` = 러너 창의 첫 세션(수준 변화 창 지표)."""
    a_at = a_view.index()
    a_raw = dict(zip(a_stored.days, a_stored.close, strict=True))
    b_at = b_view.index()
    b_raw = dict(zip(b_stored.days, b_stored.close, strict=True))
    no_trade = set(b_no_trade)
    yahoo = [d for d, src in zip(a_view.days, a_view.source, strict=True) if src == YAHOO_SOURCE]
    out = LaneResult(instrument_id=instrument_id, verdict=NOT_FETCHED, yahoo_sessions=len(yahoo))
    b_days = set(b_view.days) | no_trade
    if not b_days:
        out.reasons.append("KIS 행 없음")
        return out
    first, last = min(b_days), max(b_days)
    out.span_first, out.span_last = first, last
    in_span = [d for d in yahoo if first <= d <= last]
    out.outside_span = len(yahoo) - len(in_span)
    out.yahoo_in_span = len(in_span)
    shared = [d for d in in_span if d in b_at and d in a_raw and d in b_raw]
    out.shared = len(shared)
    out.no_trade_covered = sum(1 for d in in_span if d not in b_at and d in no_trade)
    out.missing = out.yahoo_in_span - out.shared - out.no_trade_covered
    out.gained_bars = sum(1 for d in b_view.days if first <= d <= last and d not in a_at)

    # 걸음.
    raw_steps: list[tuple[int, float, float, float, float]] = []  # (k, s, mA, mB, tol)
    for k in range(1, len(shared)):
        p, d = shared[k - 1], shared[k]
        ap, ac = a_view.close[a_at[p]], a_view.close[a_at[d]]
        bp, bc = b_view.close[b_at[p]], b_view.close[b_at[d]]
        sp, sc, rp, rc = a_raw[p], a_raw[d], b_raw[p], b_raw[d]
        if min(ap, ac, bp, bc, sp, sc, rp, rc) <= 0:
            raw_steps.append((k, float("nan"), float("nan"), float("nan"), TOL_REL))
            continue
        s = (bc / bp) / (ac / ap)
        m_a = (ac / sc) / (ap / sp)
        m_b = (bc / rc) / (bp / rp)
        raw_steps.append((k, s, m_a, m_b, tolerance(sp, sc, rp, rc)))

    def step_of(k: int, cls: str, s: float, m_a: float, m_b: float, tol: float) -> Step:
        p, d = shared[k - 1], shared[k]
        return Step(
            day=d, prev_day=p, cls=cls, s=s, m_a=m_a, m_b=m_b, tol=tol,
            a_prev_stored=a_raw[p], a_stored=a_raw[d], b_prev_stored=b_raw[p], b_stored=b_raw[d],
            hint=simple_ratio(1 / s) if cls == LEDGER_GAP else None,
        )  # fmt: skip

    tolerances = [step[4] for step in raw_steps if math.isfinite(step[1])]
    out.tol_median = median(tolerances) if tolerances else None
    classes: dict[str, int] = {}
    bar_sessions: set[str] = set()
    i = 0
    while i < len(raw_steps):
        k, s, m_a, m_b, tol = raw_steps[i]
        if math.isfinite(s) and _agrees(s, tol):
            i += 1
            continue
        # 되돌아오는 계단(한두 봉만 다름): 뒤 걸음들과 곱이 다시 맞으면 그 사이 봉들이 다르다.
        run_end = None
        product = s if math.isfinite(s) else float("nan")
        for j in range(i + 1, min(i + MAX_ISOLATED_STEPS, len(raw_steps))):
            sj, tj = raw_steps[j][1], raw_steps[j][4]
            product = product * sj if math.isfinite(product) and math.isfinite(sj) else float("nan")
            if math.isfinite(product) and _agrees(product, max(tol, tj)):
                run_end = j
                break
        if run_end is not None:
            for j in range(i, run_end + 1):
                kj, sj, maj, mbj, tj = raw_steps[j]
                out.steps.append(step_of(kj, BAR_VALUE, sj, maj, mbj, tj))
            for j in range(i, run_end):
                bar_sessions.add(shared[raw_steps[j][0]])
            classes[BAR_VALUE] = classes.get(BAR_VALUE, 0) + 1
            i = run_end + 1
            continue
        cls = classify(s, m_a, m_b, tol) if math.isfinite(s) else DISAGREE
        if (
            cls in FAILING
            and _marked(a_view, shared[k - 1], shared[k])
            and not _marked(b_view, shared[k - 1], shared[k])
        ):
            cls = A_BREAK_REMOVED
        if cls != AGREE:
            classes[cls] = classes.get(cls, 0) + 1
            out.steps.append(step_of(k, cls, s, m_a, m_b, tol))
        i += 1
    out.classes = dict(sorted(classes.items()))
    out.bar_value_sessions = len(bar_sessions)

    # 판정.
    if out.shared < MIN_SHARED:
        out.verdict = INSUFFICIENT
        out.reasons.append(f"겹친 세션 {out.shared} < {MIN_SHARED}")
    else:
        failing = {c: n for c, n in classes.items() if c in FAILING}
        out.reasons.extend(f"{c}:{n}" for c, n in sorted(failing.items()))
        budget = max(BAR_VALUE_MIN, int(BAR_VALUE_SHARE * out.shared))
        if out.bar_value_sessions > budget:
            out.reasons.append(f"BAR_VALUE:{out.bar_value_sessions}>{budget}")
        coverage = (
            (out.shared + out.no_trade_covered) / out.yahoo_in_span if out.yahoo_in_span else 0.0
        )
        if coverage < MIN_COVERAGE:
            out.reasons.append(f"COVERAGE:{coverage:.4f}<{MIN_COVERAGE}")
        out.verdict = FAIL if out.reasons else PASS

    # 전환이 바꾸는 것(보고만).
    _input_change(out, shared, a_view, b_view, a_at, b_at, a_raw, b_raw, window_start)
    return out


def _marked(lane: Lane, after: str, through: str) -> bool:
    """그 lane 의 뷰가 (`after`, `through`] 안에 끊김(`cuts`)이나 US 검증 대기(`pending`)를 두었는가."""
    return any(after < day <= through for day in lane.cuts | lane.pending)


def _input_change(
    out: LaneResult,
    shared: Sequence[str],
    a_view: Lane,
    b_view: Lane,
    a_at: Mapping[str, int],
    b_at: Mapping[str, int],
    a_raw: Mapping[str, float],
    b_raw: Mapping[str, float],
    window_start: str | None,
) -> None:
    if not shared:
        return
    last_b = out.span_last
    # 이음매: B 범위 뒤 A 의 첫 봉.
    after = [d for d in a_view.days if last_b is not None and d > last_b]
    anchor = 1.0
    anchor_known = True
    if after:
        seam = after[0]
        out.seam_day = seam
        if last_b in a_at and seam in a_raw and last_b in b_raw:
            out.seam_now = a_view.close[a_at[seam]] / a_view.close[a_at[last_b]]
            out.seam_raw = a_raw[seam] / b_raw[last_b]
        # 전환 뒤 뷰 = B 뷰 × (B 끝 뒤 자본 행위들의 곱). 이음매 봉이 원가면 그 곱 = 그 봉의 뷰 배수(이음매 세션 자체에
        # 행위가 없을 때 정확). 이음매 봉이 다른 이관 원천이면 그 사이 행위를 이 대조가 알 수 없다 — 수준 지표를 내지 않는다.
        if a_view.source[a_at[seam]] not in MIGRATED_SOURCES and a_raw.get(seam, 0) > 0:
            anchor = a_view.close[a_at[seam]] / a_raw[seam]
        else:
            anchor_known = False
    if anchor_known:
        changes_all: list[float] = []
        changes_window: list[float] = []
        for d in shared:
            a, b = a_view.close[a_at[d]], b_view.close[b_at[d]]
            if a <= 0 or b <= 0:
                continue
            change = abs(b * anchor / a - 1)
            changes_all.append(change)
            if window_start is not None and d >= window_start:
                changes_window.append(change)
        out.level_change_all = max(changes_all) if changes_all else None
        out.level_change_window = max(changes_window) if changes_window else None
    gained = 0
    ratios: list[float] = []
    for d in shared:
        ia, ib = a_at[d], b_at[d]
        ta = a_view.turnover[ia] if a_view.turnover else None
        tb = b_view.turnover[ib] if b_view.turnover else None
        if tb is not None and tb > 0 and (ta is None or ta <= 0):
            gained += 1
        if a_view.volume and b_view.volume and a_view.volume[ia] > 0:
            ratios.append(b_view.volume[ib] / a_view.volume[ia])
    out.turnover_gained = gained
    out.volume_ratio_median = median(ratios) if ratios else None
    first, last = out.span_first or "", out.span_last or ""

    def within(days: Iterable[str]) -> set[str]:
        return {d for d in days if first <= d <= last}

    a_cuts, b_cuts = within(a_view.cuts), within(b_view.cuts)
    a_pend, b_pend = within(a_view.pending), within(b_view.pending)
    out.cuts_added, out.cuts_removed = len(b_cuts - a_cuts), len(a_cuts - b_cuts)
    out.pending_added, out.pending_removed = len(b_pend - a_pend), len(a_pend - b_pend)


def summarize(results: Iterable[LaneResult]) -> dict[str, Any]:
    """종목 결과들 → 판정·계단 원인 건수, PASS lane 의 입력 변화 분포. ``CLEAN`` = FAIL·VIEW_REFUSED 0."""
    verdicts: dict[str, int] = dict.fromkeys(VERDICTS, 0)
    classes: dict[str, int] = {}
    reasons: dict[str, int] = {}
    window: list[float] = []
    whole: list[float] = []
    shared = missing = outside = turnover = gained = 0
    for r in results:
        verdicts[r.verdict] = verdicts.get(r.verdict, 0) + 1
        for c, n in r.classes.items():
            classes[c] = classes.get(c, 0) + n
        for reason in r.reasons:
            key = reason.split(":", 1)[0]
            reasons[key] = reasons.get(key, 0) + 1
        shared += r.shared
        missing += r.missing
        outside += r.outside_span
        if r.verdict == PASS:
            turnover += r.turnover_gained
            gained += r.gained_bars
            if r.level_change_window is not None:
                window.append(r.level_change_window)
            if r.level_change_all is not None:
                whole.append(r.level_change_all)

    def quantiles(values: list[float]) -> dict[str, float] | None:
        if not values:
            return None
        ordered = sorted(values)
        at = lambda q: ordered[min(len(ordered) - 1, int(q * (len(ordered) - 1) + 0.5))]  # noqa: E731
        return {
            "p50": at(0.5),
            "p90": at(0.9),
            "p99": at(0.99),
            "max": ordered[-1],
            "n": len(ordered),
        }

    return {
        "rule": PARITY_RULE,
        "clean": verdicts.get(FAIL, 0) == 0 and verdicts.get(VIEW_REFUSED, 0) == 0,
        "verdicts": verdicts,
        "step_classes": dict(sorted(classes.items())),
        "fail_reasons": dict(sorted(reasons.items())),
        "shared_sessions": shared,
        "missing_sessions": missing,
        "outside_span_sessions": outside,
        "pass_turnover_gained": turnover,
        "pass_gained_bars": gained,
        "pass_level_change_window": quantiles(window),
        "pass_level_change_all": quantiles(whole),
    }


__all__ = [
    "BENIGN",
    "FAILING",
    "PARITY_RULE",
    "VERDICTS",
    "YAHOO_SOURCE",
    "Lane",
    "LaneResult",
    "Step",
    "classify",
    "compare_lane",
    "simple_ratio",
    "summarize",
    "tolerance",
]
