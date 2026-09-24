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
                         (장중 = KIS 업종 현재지수 · 일별 = KRX 종가 기준)
풋/콜 put_call           KOSPI200 옵션 정규장 풋 ÷ 콜 거래량(KRX 일별)의       100 - 백분위
                         5거래일 평균
변동성 volatility        VKOSPI ÷ 50거래일 평균 - 1                           100 - 백분위
정크본드 수요 junk_bond   회사채 BBB- 3년 - AA- 3년 금리차(KIS 금리 종합)        100 - 백분위
안전자산 수요 safe_haven  KOSPI 20거래일 수익률 - 국고채10년 ETF 20거래일 수익률  백분위
======================  ===============================================  =========================

* 주가 강도의 본뜻(52주 신고가·신저가 종목 수)과 시장 폭의 본뜻(상승·하락 거래량 누적)은 종목 일봉이
  필요하다. 그 일봉이 lake 에 없어 지수 위치·종목 수로 대신한다(DAT-22 잔여).
* 백분위 = 창(그 시점까지 250거래일, 자기 포함) 안의 중간 순위 — (더 작은 값 수 + 같은 값 수 ÷ 2) ÷ 창
  표본 × 100. 같은 값이 이어지는 구간(평탄한 변동성 등)이 0 이나 100 으로 쏠리지 않게 한다. 실시간은 창
  표본 120 이상이면 점수를 낸다. 일별 행은 다시 쓰지 않으므로 원자료 이력이 창(250거래일)보다 짧으면 쓰지
  않고, 창을 덮는 이력이어도 창 안 표본이 225(90%) 이상일 때만 쓴다 — 짧은 이력의 점수를 영구히 남기지 않으면서,
  과거를 다시 받을 수 없는 원자료(KIS 금리)의 빠진 날 하나가 이후 250거래일의 일별 점수를 막지 않게.
* 입력은 lake 와 같은 규칙으로 읽는다 — 같은 순간의 값이 커밋된 것과 이번 실행 것이 다르면 커밋된 첫 수신이
  이긴다(job 병합이 이번 값을 쓰지 않으므로, 점수도 lake 에 남는 값으로만 만든다). 값 없음(MISSING) 첫 수신도
  자리를 잡는다.
* 풋/콜·정크본드는 하루 한 번 정해지는 값(일별 원자료)이라 실시간 지수에는 마지막 거래일의 점수가 들어간다 —
  그날 원자료가 아직 안 왔으면 한 거래일 앞의 점수까지만(더 오래된 점수는 쓰지 않는다, 쓴 날은 job manifest 에).
* 일별 행은 KOSPI 종가와 따로 오는 일별 원자료를 기다린다 — 그 지표가 앞선 거래일에 점수가 있었는데 이 거래일에
  없으면 이 거래일의 일별 행은 쓰지 않고 다음 실행이 다시 본다. 기다리는 거래일 수 = 그 원천을 다시 받을 수 있는
  동안: KRX 폭·풋/콜은 krx job 이 매일 다시 받는 최근 ``KRX_RECHECK_SESSIONS``(5)거래일, 다시 받을 수 없는 KIS 금리는
  가장 최근 거래일만. 그 창을 지나면 있는 지표로 쓴다 — 수집 job 의 순서나 하루 이틀의 실패가 일별 행의 구성을
  바꾸지 않게. KRX 원자료가 lake 에 하나도 없으면(첫 채움 전) 일별 행을 아예 쓰지 않는다 — 한 번 쓴 날은 다시 쓰지
  않으므로 채움 전에 쓰면 이력 전체가 KRX 지표 없이 굳는다.
* 정크본드 금리차는 KIS 가 현재값만 주므로 과거가 매일 쌓이고, 이력이 창을 덮을 때까지 점수가 없다. 금리차는
  소수 6자리로 반올림한다 — 같은 금리차(예: 10.504-4.702 와 10.491-4.689)가 부동소수 오차로 다른 순위가 되지
  않게.
* 지수 = 산출된 지표 점수의 산술 평균, ``sample_n`` = 지표 수. 3개 미만이면 값이 없다(MISSING 행).
  5개 이상 = HEALTHY, 3~4개 = DEGRADED.
* 산출 행의 판본 = ``DERIVED_VERSION``(2.0.0 — 풋/콜·정크본드 추가 · 일별 폭 = KRX 종가 기준 · 일별 창 규칙 ·
  일별 원자료 대기). 판본이 lake 키에 들어가므로 옛 판본 행(1.0.0, 지표 5개 방식)은 남고 같은 날의 새 판본 행이
  따로 쌓인다 — 읽는 쪽은 같은 순간이면 높은 판본을 쓴다.

행 두 갈래:

* **실시간** ``kr_mkt_fear_greed_kospi`` + 지표별 ``kr_mkt_fear_greed_kospi_<지표>`` — 이번 실행이 받은
  장중 현재값(``*_last``·폭)으로 계산한다. 과거 창 = lake 의 일봉(요청일 이전), 현재 점 = 현재값. ``ts_ns`` =
  KOSPI 현재값을 받은 시각.
* **일별** ``kr_mkt_fear_greed_kospi_daily`` + 산출된 지표만 ``kr_mkt_fear_greed_kospi_daily_<지표>`` — 각
  거래일 종가로 계산한 같은 지수. ``ts_ns`` = 그 거래일 개장(일봉 라벨 규칙), 이미 있는 날은 다시 쓰지 않는다.
  빠진 지표는 행을 쓰지 않으므로 읽는 쪽은 지수와 같은 ``ts_ns`` 의 지표 행만 그 지수의 구성으로 본다.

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
#: 산출하는 지표(피처 id 꼬리) — 7지표 순서.
COMPONENTS = (
    "momentum",
    "strength",
    "breadth",
    "put_call",
    "volatility",
    "junk_bond",
    "safe_haven",
)
#: 하루 한 번 정해지는 지표 — 실시간 지수에는 마지막 거래일의 점수가 들어간다.
DAILY_ONLY = ("put_call", "junk_bond")
#: krx job 이 매일 다시 받는 최근 거래일 수(`ingest_market_context` 의 krx 기본값) — KRX 원자료를 기다리는 창.
KRX_RECHECK_SESSIONS = 5
#: KOSPI 종가와 따로 오는 일별 원자료의 지표 → (Session 필드, 원천, 기다리는 최근 거래일 수).
LATE_DAILY = {
    "breadth": ("breadth", "KRX 유가증권 일별(상승·하락 종목 수)", KRX_RECHECK_SESSIONS),
    "put_call": ("pcr", "KRX 옵션 일별", KRX_RECHECK_SESSIONS),
    "junk_bond": ("credit", "KIS 회사채 금리차", 1),
}
#: 다시 받을 수 있는 원천(KRX)의 Session 필드 — lake 에 하나도 없으면 일별 행을 쓰지 않는다.
REFETCHABLE = ("breadth", "pcr")
#: 산출 행의 판본(1.0.0 = 지표 5개 방식 · 2.0.0 = 모듈 설명).
DERIVED_VERSION = "2.0.0"
MA_MOMENTUM = 125
PUT_CALL_AVERAGE = 5
RANGE_WINDOW = 250
MA_VOLATILITY = 50
RETURN_LAG = 20
RANK_WINDOW = 250
MIN_RANK = 120
#: 일별 행이 요구하는 창 안 표본(창 250 의 90%) — 원자료 이력이 창을 덮은 뒤에.
DAILY_MIN_RANK = 225
#: 실시간 지수에 일별 지표 점수를 이어 붙일 때 거슬러 보는 거래일(마지막 거래일과 그 앞 하루).
CARRY_SESSIONS = 2
#: 금리차 반올림 자리 — 부동소수 뺄셈 오차가 같은 금리차를 다른 값으로 만들지 않게.
SPREAD_DIGITS = 6
MIN_COMPONENTS = 3
HEALTHY_COMPONENTS = 5

KST = timezone(timedelta(hours=9))

DAILY_INPUTS = {
    "kr_mkt_kospi": "kospi",
    "kr_mkt_vkospi": "vkospi",
    "kr_mkt_ktb10y_etf": "etf",
    "kr_breadth_kospi_adv_close": "adv",
    "kr_breadth_kospi_dec_close": "dec",
    "kr_opt_k200_put_call": "pcr",
    "kr_rate_corp_aa_3y": "aa",
    "kr_rate_corp_bbb_3y": "bbb",
}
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
    #: (상승 - 하락) ÷ (상승 + 하락) — KOSPI 종목 수.
    breadth: float | None
    #: KOSPI200 옵션 풋 ÷ 콜 거래량(그날).
    pcr: float | None = None
    #: 회사채 BBB- 3년 금리 빼기 AA- 3년 금리(%p, 그날).
    credit: float | None = None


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


def _ratio(adv: float | None, dec: float | None) -> float | None:
    if adv is None or dec is None or adv + dec <= 0:
        return None
    return (adv - dec) / (adv + dec)


def _first(raw: list[float | None]) -> int:
    """처음 값이 있는 자리(없으면 길이)."""
    return next((i for i, y in enumerate(raw) if y is not None), len(raw))


def _rank(raw: list[float | None], i: int, *, daily: bool, first: int) -> float | None:
    """``raw[i]`` 의 창 안 중간 순위 백분위. ``first`` = ``raw`` 에서 처음 값이 있는 자리."""
    x = raw[i]
    if x is None:
        return None
    window = [y for y in raw[max(0, i - RANK_WINDOW + 1) : i + 1] if y is not None]
    if daily:
        if i - first + 1 < RANK_WINDOW or len(window) < DAILY_MIN_RANK:
            return None
    elif len(window) < MIN_RANK:
        return None
    below = sum(1 for y in window if y < x)
    equal = sum(1 for y in window if y == x)
    return (below + equal / 2) / len(window) * 100.0


def _full(values: list[float | None]) -> list[float] | None:
    return None if any(v is None for v in values) else values  # type: ignore[return-value]


def component_scores(
    sessions: list[Session], *, daily: bool = False
) -> list[dict[str, float | None]]:
    """세션 순서(오래된 것부터)대로 지표 점수. 각 점의 창은 그 점까지다(미래 값을 쓰지 않는다).
    ``daily`` = 일별 행 규칙(이력이 창을 덮고 창 안 표본 225 이상), 아니면 실시간(창 안 표본 120 이상)."""
    n = len(sessions)
    k = [s.kospi for s in sessions]
    v = [s.vkospi for s in sessions]
    e = [s.etf for s in sessions]
    pcr = [s.pcr for s in sessions]
    credit = [s.credit for s in sessions]
    momentum: list[float | None] = [None] * n
    strength: list[float | None] = [None] * n
    volatility: list[float | None] = [None] * n
    safe: list[float | None] = [None] * n
    put_call: list[float | None] = [None] * n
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
        if i >= PUT_CALL_AVERAGE - 1 and (w := _full(pcr[i - PUT_CALL_AVERAGE + 1 : i + 1])):
            put_call[i] = fmean(w)

    def ranks(raw: list[float | None]) -> list[float | None]:
        first = _first(raw)
        return [_rank(raw, i, daily=daily, first=first) for i in range(n)]

    momentum_ranks, volatility_ranks, safe_ranks = ranks(momentum), ranks(volatility), ranks(safe)
    put_call_ranks, credit_ranks = ranks(put_call), ranks(credit)
    out: list[dict[str, float | None]] = []
    for i, session in enumerate(sessions):
        vol_rank = volatility_ranks[i]
        pc_rank = put_call_ranks[i]
        credit_rank = credit_ranks[i]
        out.append(
            {
                "momentum": momentum_ranks[i],
                "strength": None if strength[i] is None else strength[i] * 100.0,
                "breadth": None if session.breadth is None else 50.0 * (1.0 + session.breadth),
                "put_call": None if pc_rank is None else 100.0 - pc_rank,
                "volatility": None if vol_rank is None else 100.0 - vol_rank,
                "junk_bond": None if credit_rank is None else 100.0 - credit_rank,
                "safe_haven": safe_ranks[i],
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


def _spread(bbb: float | None, aa: float | None) -> float | None:
    return None if bbb is None or aa is None else round(bbb - aa, SPREAD_DIGITS)


def _history(rows: Iterable[dict[str, Any]]) -> tuple[list[Session], set[int]]:
    """lake 행 → 일봉 세션(KOSPI 종가가 있는 날) + 이미 있는 일별 지수(이 판본)의 ts."""
    daily: dict[str, dict[str, float | None]] = {}
    done: set[int] = set()
    for row in rows:
        if row.get("instrument_id") != "MKT:KR":
            continue
        feature_id = row["feature_id"]
        if feature_id == DAILY_ID:
            if row.get("feature_version") == DERIVED_VERSION:
                done.add(int(row["ts_ns"]))
            continue
        slot = DAILY_INPUTS.get(feature_id)
        if slot is not None:
            # 첫 수신이 이긴다(커밋된 행이 먼저 온다, 값 없음도 자리를 잡는다) — lake 병합과 같은 규칙.
            day = _kst(int(row["ts_ns"])).date().isoformat()
            daily.setdefault(day, {}).setdefault(slot, _number(row))
    sessions = [
        Session(
            day=day,
            kospi=values.get("kospi"),
            vkospi=values.get("vkospi"),
            etf=values.get("etf"),
            breadth=_ratio(values.get("adv"), values.get("dec")),
            pcr=values.get("pcr"),
            credit=_spread(values.get("bbb"), values.get("aa")),
        )
        for day, values in sorted(daily.items())
        if values.get("kospi") is not None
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
    if adv is not None and dec is not None and adv[0] == dec[0]:
        breadth = _ratio(adv[1], dec[1])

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


def _missing_reason(name: str, now: Session, past: list[Session]) -> str:
    if name == "breadth":
        return "KOSPI 상승·하락 종목 수 없음"
    if name in DAILY_ONLY:
        field, source, _wait = LATE_DAILY[name]
        window = past[-RANK_WINDOW:]
        raw = [getattr(s, field) for s in window]
        # 순위에 드는 값 = 풋/콜은 5거래일이 다 있는 평균, 정크본드는 그날 금리차.
        average = PUT_CALL_AVERAGE if name == "put_call" else 1
        filled = sum(
            1
            for j in range(average - 1, len(raw))
            if all(v is not None for v in raw[j - average + 1 : j + 1])
        )
        if filled < MIN_RANK:
            return f"{source} 이력 부족(최근 {RANK_WINDOW}거래일 중 {filled}개 — 점수는 {MIN_RANK}개부터)"
        # 이어 붙이는 두 거래일의 점수가 모두 없다 = 그 두 날(풋/콜은 그 5거래일 평균까지)의 원자료가 빠졌다.
        span = average + CARRY_SESSIONS - 1
        gaps = [s.day for s, v in zip(window[-span:], raw[-span:], strict=True) if v is None]
        return f"{source} — 최근 거래일 원자료 빠짐({', '.join(gaps)})"
    if name == "volatility" and now.vkospi is None:
        return "VKOSPI 현재값 없음"
    if name == "safe_haven" and now.etf is None:
        return "국고채10년 ETF 현재가 없음"
    return f"일봉 이력 부족(요청일 이전 {len(past)}거래일)"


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

    # 일별 — 아직 없는 거래일만. 따로 오는 일별 원자료가 늦으면 기다린다(모듈 설명).
    written = waiting = 0
    krx_seen = any(getattr(s, field) is not None for s in sessions for field in REFETCHABLE)
    if sessions and not krx_seen:
        report.skipped.append(
            f"{DAILY_ID}: KRX 일별 원자료(폭·풋/콜)가 lake 에 없다 — 첫 채움(--provider krx"
            " --history-sessions 725 --derive) 전에는 일별 행을 쓰지 않는다"
        )
    daily_sessions = sessions if krx_seen else []
    daily_scores = component_scores(daily_sessions, daily=True)
    n = len(daily_sessions)
    # 지표마다 처음 점수가 난 거래일 — 그 뒤에 점수가 없는 날이 원자료를 기다린다.
    scored_from = {
        name: next((i for i, row in enumerate(daily_scores) if row[name] is not None), n)
        for name in LATE_DAILY
    }
    for i, (session, scores) in enumerate(zip(daily_sessions, daily_scores, strict=True)):
        at = session_open_ns(MARKET, session.day)
        if at in done:
            continue
        late = [
            name
            for name, (_field, _source, wait) in LATE_DAILY.items()
            if i >= n - wait and scores[name] is None and scored_from[name] < i
        ]
        if late:
            waiting += 1
            sources = ", ".join(LATE_DAILY[name][1] for name in late)
            report.skipped.append(
                f"{DAILY_ID} {session.day}: {sources} 원자료 미수신 — 다음 실행이 다시 본다"
                "(KRX 는 최근 5거래일, KIS 금리는 최근 거래일까지 기다린 뒤 있는 지표로 쓴다)"
            )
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
                version=DERIVED_VERSION,
            )
        )
        for name in COMPONENTS:
            if scores[name] is not None:
                report.rows.append(
                    feature_row(
                        MARKET,
                        f"{DAILY_ID}_{name}",
                        at,
                        now_ns,
                        kind="STAT",
                        value=scores[name],
                        version=DERIVED_VERSION,
                    )
                )
        written += 1
    kept = len(done & {session_open_ns(MARKET, s.day) for s in daily_sessions})
    short = len(daily_sessions) - written - waiting - kept
    if short:
        report.skipped.append(
            f"{DAILY_ID}: {short}거래일 — 창을 덮는 이력(창 {RANK_WINDOW}거래일 · 표본 {DAILY_MIN_RANK} 이상)의"
            f" 지표 {MIN_COMPONENTS}개 미만"
        )

    # 실시간 — 이번 실행이 KOSPI 현재값을 받았을 때만.
    live = _live(incoming)
    if live is None:
        return report
    at, now = live
    past = [s for s in sessions if s.day < now.day]
    scores = component_scores([*past, now])[-1]
    if past:
        # 하루 한 번 정해지는 지표는 마지막 거래일의 점수(지금 점에는 그 원자료가 없다) — 그날 원자료가 늦으면
        # 한 거래일 앞 점수까지.
        recent = component_scores(past)[-CARRY_SESSIONS:]
        for name in DAILY_ONLY:
            if scores[name] is not None:
                continue
            for back, prior in enumerate(reversed(recent)):
                if prior[name] is not None:
                    scores[name] = prior[name]
                    if back:
                        report.skipped.append(
                            f"{INDEX_ID}_{name}: {past[-1].day} {LATE_DAILY[name][1]} 원자료 미수신"
                            f" — {past[-1 - back].day} 점수를 씀"
                        )
                    break
    value, count = index_of(scores)
    for name in COMPONENTS:
        score = scores[name]
        feature_id = f"{INDEX_ID}_{name}"
        report.rows.append(
            feature_row(
                MARKET, feature_id, at, now_ns, kind="STAT", value=score, version=DERIVED_VERSION
            )
        )
        if score is None:
            reason = _missing_reason(name, now, past)
            report.skipped.append(f"{feature_id}: {reason} — 값 없음(MISSING 행)")
    if value is None:
        report.rows.append(
            feature_row(MARKET, INDEX_ID, at, now_ns, kind="STAT", version=DERIVED_VERSION)
        )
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
                version=DERIVED_VERSION,
            )
        )
    return report


__all__ = [
    "COMPONENTS",
    "DAILY_ID",
    "DAILY_ONLY",
    "DERIVED_VERSION",
    "INDEX_ID",
    "KRX_RECHECK_SESSIONS",
    "LATE_DAILY",
    "Session",
    "component_scores",
    "derive",
    "index_of",
]
