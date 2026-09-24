"""KOSPI 공포·탐욕 — lake 의 시장 범위 feature(`MKT:KR`)로 0(공포)~100(탐욕) 점수를 산출한다
(`plan/DAT.md` DAT-22 · 2026-09-24 대표님 "실시간 공탐지수로 해야지 … 낮동안의 실시간으로도 나오게").

kospi-fear-greed-index.co.kr 은 CNN 과 같은 7지표 이름과 20점 구간만 공개하고, 지표별 원자료와 점수화
방식은 공개하지 않는다(2026-09-24 확인). 그래서 지표마다 우리가 가진 원자료로 값을 만들고 점수화 방식을
여기 한 곳에 고정한다:

======================  ===============================================  =========================
지표                     원자료(우리 feature)                               점수(0 공포 · 100 탐욕)
======================  ===============================================  =========================
모멘텀 momentum          KOSPI ÷ 125거래일 평균 - 1                          250거래일 분포 안 백분위
주가 강도 strength       KOSPI 의 250거래일 종가 범위 안 위치(0~1)            × 100
시장 폭 breadth          KOSPI (상승 - 하락) ÷ (상승 + 하락) 종목 수           50 × (1 + 값)
변동성 volatility        VKOSPI ÷ 50거래일 평균 - 1                           100 - 백분위
안전자산 수요 safe_haven  KOSPI 20거래일 수익률 - 국고채10년 ETF 20거래일 수익률  백분위
풋/콜 · 정크본드          원자료 미수집                                        산출 안 함
======================  ===============================================  =========================

* 주가 강도의 본뜻(52주 신고가·신저가 종목 수)과 시장 폭의 본뜻(상승·하락 거래량 누적)은 종목 일봉이
  필요하다. 그 일봉이 lake 에 없어 지수 위치·당일 종목 수로 대신한다(DAT-22 잔여).
* 백분위 = 창(그 시점까지 250거래일, 자기 포함) 안의 중간 순위 — (더 작은 값 수 + 같은 값 수 ÷ 2) ÷ 창
  표본 × 100. 같은 값이 이어지는 구간(평탄한 변동성 등)이 0 이나 100 으로 쏠리지 않게 한다. 실시간은 창
  표본 120 이상이면 점수를 내고, 일별 행은 창이 250 으로 꽉 찬 때만 쓴다 — 일별 행은 다시 쓰지 않으므로
  이력이 짧아 창이 덜 찬 점수를 영구히 남기지 않는다.
* 입력은 lake 와 같은 규칙으로 읽는다 — 같은 순간의 값이 커밋된 것과 이번 실행 것이 다르면 커밋된 첫 수신이
  이긴다(job 병합이 이번 값을 쓰지 않으므로, 점수도 lake 에 남는 값으로만 만든다).
* 지수 = 산출된 지표 점수의 산술 평균, ``sample_n`` = 지표 수. 3개 미만이면 값이 없다(MISSING 행).
  4개 이상 = HEALTHY, 3개 = DEGRADED.

행 두 갈래:

* **실시간** ``kr_mkt_fear_greed_kospi`` + 지표별 ``kr_mkt_fear_greed_kospi_<지표>`` — 이번 실행이 받은
  장중 현재값(``*_last``·폭)으로 계산한다. 과거 창 = lake 의 일봉(요청일 이전), 현재 점 = 현재값. ``ts_ns`` =
  KOSPI 현재값을 받은 시각.
* **일별** ``kr_mkt_fear_greed_kospi_daily`` + 산출된 지표만 ``kr_mkt_fear_greed_kospi_daily_<지표>`` — 각
  거래일 종가로 계산한 같은 지수(폭은 그날 15:30 이후 마지막 수집값이 있을 때만). ``ts_ns`` = 그 거래일 개장(일봉
  라벨 규칙), 이미 있는 날은 다시 쓰지 않는다. 빠진 지표는 행을 쓰지 않으므로 읽는 쪽은 지수와 같은 ``ts_ns``
  의 지표 행만 그 지수의 구성으로 본다.

판단 권한 0: 매매 임계나 해석은 여기서 만들지 않는다. 점수만 만든다.
"""

from __future__ import annotations

from collections.abc import Iterable
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta, timezone
from statistics import fmean
from typing import Any

from ..normalize.bars import session_open_ns
from ..normalize.features import NormalizedFeatures, feature_row

MARKET = "KR"
INDEX_ID = "kr_mkt_fear_greed_kospi"
DAILY_ID = "kr_mkt_fear_greed_kospi_daily"
#: 산출하는 지표(피처 id 꼬리). 풋/콜·정크본드는 원자료가 없어 목록에 없다.
COMPONENTS = ("momentum", "strength", "breadth", "volatility", "safe_haven")
MA_MOMENTUM = 125
RANGE_WINDOW = 250
MA_VOLATILITY = 50
RETURN_LAG = 20
RANK_WINDOW = 250
MIN_RANK = 120
#: 일별 행이 요구하는 창 표본(꽉 찬 창).
DAILY_MIN_RANK = RANK_WINDOW
MIN_COMPONENTS = 3
HEALTHY_COMPONENTS = 4

KST = timezone(timedelta(hours=9))
#: 일별 폭으로 쓰는 수집값의 최소 시각(KST) — 종가 단일가가 끝난 뒤.
CLOSE_BREADTH_FROM = (15, 30)

DAILY_INPUTS = {"kr_mkt_kospi": "kospi", "kr_mkt_vkospi": "vkospi", "kr_mkt_ktb10y_etf": "etf"}
LIVE_INPUTS = {
    "kr_mkt_kospi_last": "kospi",
    "kr_mkt_vkospi_last": "vkospi",
    "kr_mkt_ktb10y_etf_last": "etf",
}
BREADTH_INPUTS = ("kr_breadth_kospi_adv", "kr_breadth_kospi_dec")


@dataclass(frozen=True)
class Session:
    """한 거래일(또는 지금 이 순간)의 입력."""

    day: str
    kospi: float | None
    vkospi: float | None
    etf: float | None
    breadth: float | None


def _number(row: dict[str, Any]) -> float | None:
    if row.get("quality") not in ("HEALTHY", "DEGRADED"):
        return None
    if row.get("value") is not None:
        return float(row["value"])
    if row.get("value_raw") is not None:
        return int(row["value_raw"]) / 10 ** int(row.get("value_scale") or 0)
    return None


def _kst(ts_ns: int) -> datetime:
    return datetime.fromtimestamp(ts_ns / 1_000_000_000, UTC).astimezone(KST)


def _rank(raw: list[float | None], i: int, min_rank: int) -> float | None:
    x = raw[i]
    if x is None:
        return None
    window = [y for y in raw[max(0, i - RANK_WINDOW + 1) : i + 1] if y is not None]
    if len(window) < min_rank:
        return None
    below = sum(1 for y in window if y < x)
    equal = sum(1 for y in window if y == x)
    return (below + equal / 2) / len(window) * 100.0


def _full(values: list[float | None]) -> list[float] | None:
    return None if any(v is None for v in values) else values  # type: ignore[return-value]


def component_scores(
    sessions: list[Session], *, min_rank: int = MIN_RANK
) -> list[dict[str, float | None]]:
    """세션 순서(오래된 것부터)대로 지표 점수. 각 점의 창은 그 점까지다(미래 값을 쓰지 않는다).
    ``min_rank`` = 백분위를 내는 최소 창 표본(실시간 120 · 일별 250)."""
    n = len(sessions)
    k = [s.kospi for s in sessions]
    v = [s.vkospi for s in sessions]
    e = [s.etf for s in sessions]
    momentum: list[float | None] = [None] * n
    strength: list[float | None] = [None] * n
    volatility: list[float | None] = [None] * n
    safe: list[float | None] = [None] * n
    for i in range(n):
        if i >= MA_MOMENTUM - 1 and (w := _full(k[i - MA_MOMENTUM + 1 : i + 1])):
            momentum[i] = w[-1] / fmean(w) - 1.0
        if i >= RANGE_WINDOW - 1 and (w := _full(k[i - RANGE_WINDOW + 1 : i + 1])):
            hi, lo = max(w), min(w)
            if hi > lo:
                strength[i] = (w[-1] - lo) / (hi - lo)
        if i >= MA_VOLATILITY - 1 and (w := _full(v[i - MA_VOLATILITY + 1 : i + 1])):
            volatility[i] = w[-1] / fmean(w) - 1.0
        if i >= RETURN_LAG:
            ends = (k[i], k[i - RETURN_LAG], e[i], e[i - RETURN_LAG])
            if all(x is not None and x > 0 for x in ends):
                k1, k0, e1, e0 = ends  # type: ignore[misc]
                safe[i] = (k1 / k0 - 1.0) - (e1 / e0 - 1.0)
    out: list[dict[str, float | None]] = []
    for i, session in enumerate(sessions):
        vol_rank = _rank(volatility, i, min_rank)
        out.append(
            {
                "momentum": _rank(momentum, i, min_rank),
                "strength": None if strength[i] is None else strength[i] * 100.0,
                "breadth": None if session.breadth is None else 50.0 * (1.0 + session.breadth),
                "volatility": None if vol_rank is None else 100.0 - vol_rank,
                "safe_haven": _rank(safe, i, min_rank),
            }
        )
    return out


def index_of(scores: dict[str, float | None]) -> tuple[float | None, int]:
    """(지수, 지표 수). 지표가 3개 미만이면 지수는 None."""
    present = [value for value in scores.values() if value is not None]
    if len(present) < MIN_COMPONENTS:
        return None, len(present)
    return fmean(present), len(present)


def _quality(count: int) -> str:
    return "HEALTHY" if count >= HEALTHY_COMPONENTS else "DEGRADED"


def _history(rows: Iterable[dict[str, Any]]) -> tuple[list[Session], set[int]]:
    """lake 행 → 일봉 세션(KOSPI 종가가 있는 날) + 이미 있는 일별 지수의 ts."""
    daily: dict[str, dict[str, float]] = {}
    breadth: dict[str, tuple[int, float]] = {}
    counts: dict[tuple[int, str], int] = {}
    done: set[int] = set()
    for row in rows:
        if row.get("instrument_id") != "MKT:KR":
            continue
        feature_id = row["feature_id"]
        ts = int(row["ts_ns"])
        if feature_id == DAILY_ID:
            done.add(ts)
            continue
        slot = DAILY_INPUTS.get(feature_id)
        if slot is not None:
            value = _number(row)
            if value is not None:
                # 첫 수신이 이긴다(커밋된 행이 먼저 온다) — lake 병합과 같은 규칙.
                daily.setdefault(_kst(ts).date().isoformat(), {}).setdefault(slot, value)
            continue
        if feature_id in BREADTH_INPUTS:
            count = _number(row)
            if count is not None:
                counts.setdefault((ts, feature_id), int(count))
    for (ts, feature_id), adv in counts.items():
        if feature_id != "kr_breadth_kospi_adv":
            continue
        dec = counts.get((ts, "kr_breadth_kospi_dec"))
        local = _kst(ts)
        if dec is None or adv + dec == 0 or (local.hour, local.minute) < CLOSE_BREADTH_FROM:
            continue
        day = local.date().isoformat()
        if day not in breadth or breadth[day][0] < ts:
            breadth[day] = (ts, (adv - dec) / (adv + dec))
    sessions = [
        Session(
            day=day,
            kospi=values.get("kospi"),
            vkospi=values.get("vkospi"),
            etf=values.get("etf"),
            breadth=breadth[day][1] if day in breadth else None,
        )
        for day, values in sorted(daily.items())
        if "kospi" in values
    ]
    return sessions, done


def _live(rows: Iterable[dict[str, Any]]) -> tuple[int, Session] | None:
    """이번 실행의 장중 현재값 → (KOSPI 수신 시각, 지금 점). KOSPI 현재값이 없으면 None."""
    latest: dict[str, tuple[int, float]] = {}
    for row in rows:
        feature_id = row["feature_id"]
        if feature_id in LIVE_INPUTS or feature_id in BREADTH_INPUTS:
            value = _number(row)
            ts = int(row["ts_ns"])
            if value is not None and (feature_id not in latest or latest[feature_id][0] < ts):
                latest[feature_id] = (ts, value)
    if "kr_mkt_kospi_last" not in latest:
        return None
    at = latest["kr_mkt_kospi_last"][0]
    adv = latest.get("kr_breadth_kospi_adv")
    dec = latest.get("kr_breadth_kospi_dec")
    breadth = None
    if adv is not None and dec is not None and adv[0] == dec[0] and adv[1] + dec[1] > 0:
        breadth = (adv[1] - dec[1]) / (adv[1] + dec[1])

    def pick(feature_id: str) -> float | None:
        hit = latest.get(feature_id)
        return None if hit is None else hit[1]

    return at, Session(
        day=_kst(at).date().isoformat(),
        kospi=pick("kr_mkt_kospi_last"),
        vkospi=pick("kr_mkt_vkospi_last"),
        etf=pick("kr_mkt_ktb10y_etf_last"),
        breadth=breadth,
    )


def _missing_reason(name: str, now: Session, history: int) -> str:
    if name == "breadth":
        return "KOSPI 상승·하락 종목 수 없음"
    if name == "volatility" and now.vkospi is None:
        return "VKOSPI 현재값 없음"
    if name == "safe_haven" and now.etf is None:
        return "국고채10년 ETF 현재가 없음"
    return f"일봉 이력 부족(요청일 이전 {history}거래일)"


def derive(
    committed: Iterable[dict[str, Any]],
    incoming: Iterable[dict[str, Any]],
    now_ns: int,
) -> NormalizedFeatures:
    """커밋된 행 + 이번 실행의 행 → 공포·탐욕 행(실시간 · 아직 없는 일별).

    ``committed`` 를 먼저 읽으므로 같은 순간의 값이 둘이면 커밋된 첫 수신이 쓰인다.
    """
    incoming = list(incoming)
    sessions, done = _history([*committed, *incoming])
    report = NormalizedFeatures()

    # 일별 — 아직 없는 거래일만.
    written = 0
    daily_scores = component_scores(sessions, min_rank=DAILY_MIN_RANK)
    for session, scores in zip(sessions, daily_scores, strict=True):
        at = session_open_ns(MARKET, session.day)
        if at in done:
            continue
        value, count = index_of(scores)
        if value is None:
            continue
        report.rows.append(
            feature_row(
                MARKET,
                DAILY_ID,
                at,
                now_ns,
                kind="STAT",
                value=value,
                sample_n=count,
                quality=_quality(count),
            )
        )
        for name in COMPONENTS:
            if scores[name] is not None:
                report.rows.append(
                    feature_row(
                        MARKET, f"{DAILY_ID}_{name}", at, now_ns, kind="STAT", value=scores[name]
                    )
                )
        written += 1
    short = len(sessions) - written - len(done & {session_open_ns(MARKET, s.day) for s in sessions})
    if short:
        report.skipped.append(
            f"{DAILY_ID}: {short}거래일 — 꽉 찬 창({DAILY_MIN_RANK}거래일)의 지표 {MIN_COMPONENTS}개 미만"
        )

    # 실시간 — 이번 실행이 KOSPI 현재값을 받았을 때만.
    live = _live(incoming)
    if live is None:
        return report
    at, now = live
    past = [s for s in sessions if s.day < now.day]
    scores = component_scores([*past, now])[-1]
    value, count = index_of(scores)
    for name in COMPONENTS:
        score = scores[name]
        feature_id = f"{INDEX_ID}_{name}"
        report.rows.append(feature_row(MARKET, feature_id, at, now_ns, kind="STAT", value=score))
        if score is None:
            reason = _missing_reason(name, now, len(past))
            report.skipped.append(f"{feature_id}: {reason} — 값 없음(MISSING 행)")
    if value is None:
        report.rows.append(feature_row(MARKET, INDEX_ID, at, now_ns, kind="STAT"))
        report.skipped.append(
            f"{INDEX_ID}: 지표 {count}개 — {MIN_COMPONENTS}개 미만이라 값 없음(MISSING 행)"
        )
    else:
        report.rows.append(
            feature_row(
                MARKET,
                INDEX_ID,
                at,
                now_ns,
                kind="STAT",
                value=value,
                sample_n=count,
                quality=_quality(count),
            )
        )
    return report


__all__ = [
    "COMPONENTS",
    "DAILY_ID",
    "INDEX_ID",
    "Session",
    "component_scores",
    "derive",
    "index_of",
]
