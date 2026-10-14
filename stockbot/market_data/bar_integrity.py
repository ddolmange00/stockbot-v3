"""TF 정합성 커널 — "있어야 할 봉이 실제로 있나"를 판정하는 순수 함수(KR/US 공용·무IO).

값객체는 :mod:`trade.shared.contracts.bar_integrity` 가 소유하고, 이 모듈은 **판정 산식**만 갖는다.
네트워크·파일·시계(now) 접근이 없다 — 기준 시각·캘린더 사실(거래일·조기폐장)은 전부 호출자가
주입한다. 그래서 같은 입력이면 언제 돌려도 같은 판정이 나오고(측정 substrate 의 전제),
provider·producer·오프라인 dry-run 이 **같은 산식 한 벌**을 쓴다.

세션 시각 상수는 재선언하지 않는다 — KR 은 :mod:`trade.shared.market_session`
(``KR_CONTINUOUS_OPEN``·``KR_CONTINUOUS_CLOSE``·``KR_SESSION_COMPLETE``), US 는
:mod:`trade.shared.us_session`(``US_REGULAR_OPEN``·``US_REGULAR_CLOSE``·``US_EARLY_CLOSE``·
``us_session_phase``)가 SSOT 다.

**분업(중복 아님)**: 한 시계열 **내부**의 인접봉 corporate-action 점프 가드는 이미 두 곳이
소유한다 — KR lake 일봉의 기업행위 view(``stock_analysis::price_basis`` · 날짜별 가격제한폭 ±15/±30%)
과 US ``stockbot.markets.us.sources.us_market_daily.has_corporate_action_jump``(|log return| ≥ 0.4 — Rust
``stock_data::breadth::log_return_jump`` · 미장 core 스크린 ``stock_analysis::us_core_screen``). 이 커널은
그 둘이 구조적으로 볼 수 없는 축, 즉 **서로 다른 시계열 사이**(1m ↔ 1d)의 조정기준 불일치만
판정한다(:func:`cross_tf_basis_deviation`). 임계·구현을 이쪽으로 복제하지 않는다.
"""
from __future__ import annotations

from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass
from datetime import date, datetime, timedelta, tzinfo
from datetime import time as dtime
from statistics import median

from stockbot.markets.kr.calendar.market_session import (
    KR_CONTINUOUS_CLOSE,
    KR_CONTINUOUS_OPEN,
    KR_SESSION_COMPLETE,
)
from stockbot.markets.us.calendar.us_session import (
    ET,
    US_EARLY_CLOSE,
    US_REGULAR_CLOSE,
    US_REGULAR_OPEN,
    UsSessionPhase,
    us_session_phase,
)
from stockbot.shared.contracts.bar_integrity import (
    CODE_AS_OF_AGE_EXCEEDED,
    CODE_BAR_AFTER_PIT_CUTOFF,
    CODE_BAR_LABEL_OFF_GRID,
    CODE_CROSS_TF_CONSTANT_BASIS_DEVIATION,
    CODE_CROSS_TF_INSUFFICIENT_OVERLAP,
    CODE_CROSS_TF_VARYING_DEVIATION,
    CODE_EXPECTED_BARS_UNKNOWN,
    CODE_INTERIOR_BAR_MISSING,
    CODE_PRICE_BASIS_BOUNDARY_CROSSED,
    CODE_PRICE_BASIS_UNKNOWN,
    CODE_SERIES_BEHIND_LATEST_SESSION,
    CODE_SESSION_BARS_MISSING,
    CODE_SESSION_MIX_UNTAGGED,
    MISSING_SAMPLE_CAP,
    PRICE_BASIS_UNKNOWN,
    SUSPECT_CA_PRECISION_FLOOR,
    SUSPECT_CA_RECONCILE_HORIZON_SESSIONS,
    BarIntegrity,
    BarIntegrityError,
    BarIntegrityVerdict,
    worst_verdict,
)

# 교차 TF 판정의 기본 파라미터(UNMEASURED_PRIOR — 결과를 보기 전에 고정한 값이다).
#   * 겹침일 3일 미만이면 "상수인지"를 말할 수 없다 → UNKNOWN.
#   * 같은 조정기준이면 1m 마지막 종가와 1d 종가는 **같은 체결가**라 편차가 정확히 0 이어야 한다.
#     0.5% 는 그 0 과 실제 기준 불일치(최소 액면분할 2:1 = 50%, 무상증자 5% 안팎)를 가르는 하한이며
#     호가단위 반올림·부분정정 노이즈를 넉넉히 덮는다.
#   * 0.1%p 밴드 = "상수인가" 판정폭. 실측 052710 은 5일 편차 9.9785~9.9848%(폭 0.0063%p)로 통과하고,
#     stale·날짜 어긋남 같은 비-CA 불일치는 날마다 편차가 흩어져 이 밴드를 넘는다.
CROSS_TF_MIN_OVERLAP_SESSIONS = 3
CROSS_TF_MATERIAL_DEV_PCT = 0.5
CROSS_TF_CONSTANT_BAND_PP = 0.1

_MINUTE_LABEL = "%Y-%m-%d %H:%M"
_DATE_LABEL = "%Y-%m-%d"


# ── 라벨 파싱(계약 형식 2종) ─────────────────────────────────────────────────────────────────
def parse_bar_label(label: str) -> datetime:
    """``YYYY-MM-DD HH:MM`` 또는 ``YYYY-MM-DD`` 라벨 → naive 거래소-로컬 datetime.

    타임존은 시계열의 ``timezone`` 필드가 소유하므로(ChartSeries 계약) 라벨 자체는 로컬 벽시계다.
    형식 위반은 예외 — 읽히지 않는 라벨을 임의 시각으로 지어내지 않는다.
    """
    text = str(label).strip()
    fmt = _MINUTE_LABEL if len(text) == len("YYYY-MM-DD HH:MM") else _DATE_LABEL
    try:
        return datetime.strptime(text, fmt)
    except ValueError as exc:
        raise BarIntegrityError(f"unparseable bar label: {label!r}") from exc


def _as_local_naive(value: datetime, tz: tzinfo | None = None) -> datetime:
    """**봉 라벨**을 격자 비교용 naive 로. 봉 시각은 계약상 이미 거래소-로컬이다.

    (``ChartSeries`` 의 라벨은 ``timezone`` 필드가 소유하는 로컬 벽시계이고 ``MinuteBar.timestamp``
    도 "tz-aware (exchange-local)" 계약이다.) 그래서 tz 를 주면 변환하고, 없으면 벽시계를 그대로
    쓴다. 다른 tz 에서 올 수 있는 **컷오프**는 :func:`_cutoff_local` 이 엄격하게 다룬다.
    """
    if value.tzinfo is None:
        return value
    if tz is not None:
        return value.astimezone(tz).replace(tzinfo=None)
    return value.replace(tzinfo=None)


def _cutoff_local(value: datetime, tz: tzinfo | None) -> datetime:
    """**PIT 컷오프**를 거래소-로컬 naive 로. tz-aware 인데 ``tz`` 가 없으면 예외.

    컷오프는 UTC 로 오는 경우가 많다(``pit_cutoff``). 그것을 KST 라벨과 그대로 비교하면 9 시간이
    밀려 정상 세션이 통째로 LOOKAHEAD 로 뒤집힌다(2026-09-05 dry-run 에서 KR 53건 오판으로 실제
    관측). 그래서 여기서는 조용한 폴백 없이 호출자에게 tz 를 요구한다.
    """
    if value.tzinfo is None:
        return value
    if tz is None:
        raise BarIntegrityError(
            "tz-aware cutoff requires the exchange timezone (naive local comparison is unsafe)"
        )
    return value.astimezone(tz).replace(tzinfo=None)


def _compact(value: str | date) -> str:
    if isinstance(value, date):
        return value.strftime("%Y%m%d")
    text = str(value).strip()
    return text.replace("-", "")[:8]


def expected_sessions_between(
    first: str | date, last: str | date, is_open_day: Callable[[str], bool | None]
) -> list[str] | None:
    """``[first, last]`` 의 거래일(YYYYMMDD 오름차순). 캘린더가 **한 날이라도 모르면** ``None``.

    캘린더 자체는 주입한다(이 모듈은 무IO). ``is_open_day`` 는 프로젝트 공통 ``TradingDayCalendar``
    Protocol 의 메서드 시그니처 그대로다(``XkrxHolidayCalendar``·``UsTradingCalendar`` 둘 다 만족).
    미상(None)을 "휴장"으로 접으면 그 날의 결번이 영원히 안 보이므로 전체를 ``None`` 으로 낸다 —
    소비자는 그때 ``UNKNOWN`` 을 받는다(COMPLETE 로 내려가지 않는다).
    """
    start = datetime.strptime(_compact(first), "%Y%m%d").date()
    end = datetime.strptime(_compact(last), "%Y%m%d").date()
    if end < start:
        return []
    out: list[str] = []
    cursor = start
    while cursor <= end:
        key = cursor.strftime("%Y%m%d")
        verdict = is_open_day(key)
        if verdict is None:
            return None
        if verdict:
            out.append(key)
        cursor += timedelta(days=1)
    return out


# ── 축 1: 세션 결번(일봉) ─────────────────────────────────────────────────────────────────────
def interior_session_coverage(
    observed: Iterable[str | date], expected: Iterable[str | date]
) -> tuple[int, int, int, float, int, tuple[str, ...]]:
    """관측 구간 **내부**의 기대/관측/결번/커버리지/최장연속결번/결번목록.

    "내부"의 뜻: 기대 세션 중 첫 관측일과 마지막 관측일 **사이**만 센다. 상장 이전·미수집
    tail 은 결번이 아니다(그걸 세면 전 종목이 GAPPED 가 되어 신호가 사라진다). 이 정의가
    2026-09-05 실측(KR 68/2,498·US 1,358/5,444)의 정의와 같다.
    """
    obs = sorted({_compact(item) for item in observed})
    exp_all = sorted({_compact(item) for item in expected})
    if not obs or not exp_all:
        return 0, len(obs), 0, 0.0, 0, ()
    lo, hi = obs[0], obs[-1]
    exp = [d for d in exp_all if lo <= d <= hi]
    obs_set = set(obs)
    missing = tuple(d for d in exp if d not in obs_set)
    inside = [d for d in obs if lo <= d <= hi]
    expected_bars = len(exp)
    observed_bars = len(inside)
    coverage = observed_bars / expected_bars if expected_bars else 0.0
    run = worst_run = 0
    for d in exp:
        if d in obs_set:
            run = 0
        else:
            run += 1
            worst_run = max(worst_run, run)
    return expected_bars, observed_bars, len(missing), min(coverage, 1.0), worst_run, missing


def daily_series_integrity(
    observed_sessions: Iterable[str | date],
    *,
    expected_sessions: Iterable[str | date] | None,
    latest_completed_session: str | date | None = None,
    pit_cutoff_session: str | date | None = None,
    price_basis: str | None = None,
    price_basis_boundary: bool = False,
    age_seconds: float | None = None,
    max_age_seconds: float | None = None,
) -> BarIntegrity:
    """일봉 시계열 무결성. 캘린더(기대 세션)를 못 받으면 ``UNKNOWN``(0 으로 채우지 않는다).

    ``latest_completed_session`` 을 주면 마지막 봉이 그보다 뒤처진 경우 ``STALE``,
    ``pit_cutoff_session`` 을 주면 그보다 **뒤의** 봉이 섞인 경우 ``LOOKAHEAD`` 로 판정한다.
    ``price_basis_boundary`` = 이 창이 서로 다른 조정기준으로 쓰인 파일을 이어붙였나(US 원장
    envelope ``fetched_at``/``price_basis`` 경계 — 호출자가 판정해 넘긴다).
    """
    obs = sorted({_compact(item) for item in observed_sessions})
    codes: list[str] = []
    verdicts: list[BarIntegrityVerdict] = []

    missing: tuple[str, ...] = ()
    if expected_sessions is None:
        expected_bars = gap_count = max_gap = None
        coverage = None
        codes.append(CODE_EXPECTED_BARS_UNKNOWN)
        verdicts.append(BarIntegrityVerdict.UNKNOWN)
    else:
        expected_bars, _inside, gap_count, coverage, max_gap, missing = (
            interior_session_coverage(obs, expected_sessions)
        )
        if gap_count:
            codes.append(CODE_SESSION_BARS_MISSING)
            verdicts.append(BarIntegrityVerdict.GAPPED)

    if (
        latest_completed_session is not None
        and obs
        and obs[-1] < _compact(latest_completed_session)
    ):
        codes.append(CODE_SERIES_BEHIND_LATEST_SESSION)
        verdicts.append(BarIntegrityVerdict.STALE)
    if pit_cutoff_session is not None and obs and obs[-1] > _compact(pit_cutoff_session):
        codes.append(CODE_BAR_AFTER_PIT_CUTOFF)
        verdicts.append(BarIntegrityVerdict.LOOKAHEAD)
    if max_age_seconds is not None and age_seconds is not None and age_seconds > max_age_seconds:
        codes.append(CODE_AS_OF_AGE_EXCEEDED)
        verdicts.append(BarIntegrityVerdict.STALE)
    if price_basis_boundary:
        codes.append(CODE_PRICE_BASIS_BOUNDARY_CROSSED)
        verdicts.append(BarIntegrityVerdict.MISALIGNED)
    if price_basis == PRICE_BASIS_UNKNOWN:
        codes.append(CODE_PRICE_BASIS_UNKNOWN)
        verdicts.append(BarIntegrityVerdict.UNKNOWN)

    return BarIntegrity(
        verdict=_fold(verdicts),
        codes=tuple(dict.fromkeys(codes)),
        expected_bars=expected_bars,
        observed_bars=len(obs),
        gap_count=gap_count,
        coverage=coverage,
        max_gap_bars=max_gap,
        age_seconds=age_seconds,
        missing_sample=missing[:MISSING_SAMPLE_CAP],
        price_basis=price_basis,
    )


def _fold(verdicts: Sequence[BarIntegrityVerdict]) -> BarIntegrityVerdict:
    """사유가 하나도 없으면 COMPLETE, 있으면 가장 심각한 것(심각도 표 = 계약 모듈 SSOT)."""
    if not verdicts:
        return BarIntegrityVerdict.COMPLETE
    return worst_verdict(*verdicts)


# ── 축 2: 장중 격자(분봉) ────────────────────────────────────────────────────────────────────
def _grid_starts(open_t: dtime, close_t: dtime, minutes: int) -> list[dtime]:
    """``[open, close)`` 안의 격자 시작 시각(시(hour) 안에서 ``minutes`` 배수로 내림)."""
    if minutes < 1 or 60 % minutes != 0:
        raise BarIntegrityError(f"minutes must divide 60, got {minutes}")
    out: list[dtime] = []
    cursor = datetime(2000, 1, 1, open_t.hour, (open_t.minute // minutes) * minutes)
    end = datetime(2000, 1, 1, close_t.hour, close_t.minute)
    step = timedelta(minutes=minutes)
    while cursor < end:
        out.append(cursor.time())
        cursor += step
    return out


def expected_kr_minute_starts(minutes: int) -> tuple[dtime, ...]:
    """KR 한 세션의 기대 ``minutes`` 봉 시작 시각.

    접속매매 [09:00, 15:20) 격자 + **종가 단일가 봉 1개**(15:30 이 속한 버킷). 15:20~15:29 의
    10 분은 단일가 호가접수 구간이라 체결 봉이 **원래 없다** — 실측(2026-09-05, 005930 등 전
    세션 1m n=381 = 391-10)이 이를 확인한다. 이 10 분을 기대에 넣으면 정상 세션이 전부
    GAPPED 로 오판된다(관측축이 즉시 무의미해지는 지점).
    """
    starts = _grid_starts(KR_CONTINUOUS_OPEN, KR_CONTINUOUS_CLOSE, minutes)
    auction = dtime(
        KR_SESSION_COMPLETE.hour, (KR_SESSION_COMPLETE.minute // minutes) * minutes
    )
    if auction not in starts:
        starts.append(auction)
    return tuple(starts)


def expected_us_minute_starts(minutes: int, *, early_close: bool = False) -> tuple[dtime, ...]:
    """US 한 세션의 기대 ``minutes`` 봉 시작 시각 — **정규장 [09:30, close) 만**.

    확장장(04:00~09:30 · close~20:00)은 기대 집합에 넣지 않는다. 확장장 봉이 데이터에 있으면
    그것은 결번이 아니라 **세션 혼입**이라 ``session_mix`` 로 따로 센다(1m↔1d 종가 비교가
    41/46 심볼에서 어긋난 근본 — 확장장 마지막 봉을 정규장 종가로 읽었다).
    """
    close = US_EARLY_CLOSE if early_close else US_REGULAR_CLOSE
    return tuple(_grid_starts(US_REGULAR_OPEN, close, minutes))


def us_minute_session_tag(stamp: datetime, *, early_close: bool = False) -> str:
    """US 분봉 1개의 세션 태그(PRE/REGULAR/AFTER/CLOSED) — ``us_session_phase`` 재사용.

    입력은 ET 로컬 벽시계(naive 허용). ``us_session_phase`` 는 tz-aware 를 요구하므로 로컬
    시각을 그대로 ET 로 붙여 넘긴다(라벨 자체가 이미 거래소 로컬이라 변환이 아니라 선언이다).
    """
    aware = stamp if stamp.tzinfo is not None else stamp.replace(tzinfo=ET)
    return us_session_phase(aware, is_trading_day=True, early_close=early_close).value.upper()


def intraday_series_integrity(
    labels: Iterable[str | datetime],
    *,
    market: str,
    minutes: int,
    cutoff: datetime | None = None,
    timezone: tzinfo | None = None,
    early_close_sessions: Iterable[str | date] = (),
    require_regular_only: bool = False,
    price_basis: str | None = None,
    age_seconds: float | None = None,
) -> BarIntegrity:
    """분봉 시계열 무결성 — 세션별 기대 격자 대비 결번 + (US) 세션 혼입 계량.

    * 기대 격자는 **관측된 세션 날짜에 대해서만** 만든다(받지 않은 날을 결번으로 세지 않는다).
    * ``cutoff``(PIT) 는 **거래소-로컬**로 해석한다(tz-aware 면 ``timezone`` 필수). 주면 아직
      끝나지 않은 버킷(``start + minutes > cutoff``)은 기대에서
      뺀다 — 리샘플러(``resample_minute_bars``)의 완료 규칙과 **같은 식**이라 당일 장중 분석이
      진행 중 구간 때문에 GAPPED 로 뜨지 않는다. 컷오프 이후 라벨이 실제로 있으면 LOOKAHEAD.
    * ``require_regular_only`` = 이 시계열을 정규장 축으로 소비할 것인가(확장장 혼입 → MISALIGNED).
    """
    market_key = str(market).upper()
    if market_key not in {"KR", "US"}:
        raise BarIntegrityError(f"unsupported market for intraday integrity: {market!r}")
    stamps = sorted(
        _as_local_naive(item, timezone) if isinstance(item, datetime) else parse_bar_label(item)
        for item in labels
    )
    codes: list[str] = []
    verdicts: list[BarIntegrityVerdict] = []
    if not stamps:
        return BarIntegrity(
            verdict=BarIntegrityVerdict.UNKNOWN,
            codes=(CODE_EXPECTED_BARS_UNKNOWN,),
            observed_bars=0,
            price_basis=price_basis,
            age_seconds=age_seconds,
        )

    early = {_compact(item) for item in early_close_sessions}
    local_cutoff = _cutoff_local(cutoff, timezone) if cutoff is not None else None
    span = timedelta(minutes=minutes)

    session_mix: dict[str, int] = {}
    if market_key == "US":
        for stamp in stamps:
            tag = us_minute_session_tag(
                stamp, early_close=_compact(stamp.date()) in early
            )
            session_mix[tag] = session_mix.get(tag, 0) + 1

    # 기대 격자는 **관측 구간 내부**만 만든다(일봉 축의 interior 규칙과 같은 이유). 페이징 상한에
    # 걸려 잘린 가장 오래된 세션의 앞부분과, PIT 컷오프 이후의 뒷부분은 "없어야 할 봉"이지
    # 결번이 아니다 — 실측(2026-09-05 dry-run): 이 절단을 안 하면 US 1m 46/46 이 GAPPED 로 뜨고
    # 그중 대부분이 오래된 세션의 미조회 구간이었다.
    first_seen, last_seen = stamps[0], stamps[-1]
    expected: set[datetime] = set()
    for session in sorted({stamp.date() for stamp in stamps}):
        if market_key == "KR":
            starts = expected_kr_minute_starts(minutes)
        else:
            starts = expected_us_minute_starts(
                minutes, early_close=_compact(session) in early
            )
        for start in starts:
            slot = datetime.combine(session, start)
            if slot < first_seen:
                continue
            if local_cutoff is not None:
                if slot + span > local_cutoff:
                    continue
            elif slot > last_seen:
                continue
            expected.add(slot)

    observed = set(stamps)
    # 정규장 격자에 없는 라벨 = 확장장(US)이거나 격자 밖(off-grid). 결번 계산의 분자에서 빼고
    # 별도 사유로 센다 — "있어야 할 게 없다"와 "없어야 할 게 있다"는 다른 사실이다.
    extra = sorted(observed - expected)
    missing = sorted(expected - observed)
    if local_cutoff is not None:
        late = [stamp for stamp in extra if stamp + span > local_cutoff]
        if late:
            codes.append(CODE_BAR_AFTER_PIT_CUTOFF)
            verdicts.append(BarIntegrityVerdict.LOOKAHEAD)
    off_grid = [stamp for stamp in extra if stamp.minute % minutes != 0]
    if off_grid:
        codes.append(CODE_BAR_LABEL_OFF_GRID)
        verdicts.append(BarIntegrityVerdict.MISALIGNED)
    if missing:
        codes.append(CODE_INTERIOR_BAR_MISSING)
        verdicts.append(BarIntegrityVerdict.GAPPED)
    if require_regular_only and any(
        tag != UsSessionPhase.REGULAR.value.upper() for tag in session_mix
    ):
        codes.append(CODE_SESSION_MIX_UNTAGGED)
        verdicts.append(BarIntegrityVerdict.MISALIGNED)
    if price_basis == PRICE_BASIS_UNKNOWN:
        codes.append(CODE_PRICE_BASIS_UNKNOWN)
        verdicts.append(BarIntegrityVerdict.UNKNOWN)

    expected_bars = len(expected)
    in_grid = len(observed & expected)
    worst_run = _longest_missing_run(sorted(expected), observed)
    return BarIntegrity(
        verdict=_fold(verdicts),
        codes=tuple(dict.fromkeys(codes)),
        expected_bars=expected_bars,
        observed_bars=len(observed),
        gap_count=len(missing),
        coverage=(min(in_grid / expected_bars, 1.0) if expected_bars else None),
        max_gap_bars=worst_run,
        age_seconds=age_seconds,
        session_mix=session_mix,
        missing_sample=tuple(
            slot.strftime(_MINUTE_LABEL) for slot in missing[:MISSING_SAMPLE_CAP]
        ),
        price_basis=price_basis,
    )


def _longest_missing_run(expected_sorted: Sequence[datetime], observed: set[datetime]) -> int:
    run = worst = 0
    for slot in expected_sorted:
        if slot in observed:
            run = 0
        else:
            run += 1
            worst = max(worst, run)
    return worst


# ── 축 3: 교차 TF 조정기준(SUSPECT_CA) ────────────────────────────────────────────────────────
def session_last_close(
    labels_and_closes: Iterable[tuple[str | datetime, float]],
    *,
    market: str = "KR",
    early_close_sessions: Iterable[str | date] = (),
    regular_only: bool = True,
) -> dict[str, float]:
    """분봉 (라벨, 종가) → ``{YYYYMMDD: 그 세션 마지막 종가}``.

    US 는 기본으로 **정규장 봉만** 쓴다(``regular_only``) — 확장장 마지막 봉을 세션 종가로
    읽으면 1d 와의 비교가 조정기준 문제가 아닌 이유로 어긋난다(실측 41/46 심볼의 근본).
    """
    early = {_compact(item) for item in early_close_sessions}
    out: dict[str, tuple[datetime, float]] = {}
    for label, close in labels_and_closes:
        stamp = _as_local_naive(label) if isinstance(label, datetime) else parse_bar_label(label)
        if not (isinstance(close, (int, float)) and close > 0):
            continue
        if str(market).upper() == "US" and regular_only:
            tag = us_minute_session_tag(
                stamp, early_close=_compact(stamp.date()) in early
            )
            if tag != UsSessionPhase.REGULAR.value.upper():
                continue
        key = _compact(stamp.date())
        current = out.get(key)
        if current is None or stamp > current[0]:
            out[key] = (stamp, float(close))
    return {key: value for key, (_stamp, value) in out.items()}


@dataclass(frozen=True)
class CrossTfBasis:
    """교차 TF 조정기준 비교 결과. ``verdict`` 가 판정이고 나머지는 그 근거 수치다."""

    verdict: BarIntegrityVerdict
    code: str | None
    overlap_sessions: int
    dev_pct_median: float | None
    dev_pct_spread_pp: float | None
    per_session: tuple[tuple[str, float], ...]

    def as_integrity(self, *, price_basis: str | None = None) -> BarIntegrity:
        """비교 결과를 시계열 무결성 값으로 — 다른 축과 ``merged_with`` 로 접을 수 있다."""
        return BarIntegrity(
            verdict=self.verdict,
            codes=() if self.code is None else (self.code,),
            observed_bars=self.overlap_sessions,
            cross_tf_dev_pct=self.dev_pct_median,
            price_basis=price_basis,
        )


def cross_tf_basis_deviation(
    lower_tf_session_close: Mapping[str, float],
    upper_tf_session_close: Mapping[str, float],
    *,
    min_overlap_sessions: int = CROSS_TF_MIN_OVERLAP_SESSIONS,
    material_dev_pct: float = CROSS_TF_MATERIAL_DEV_PCT,
    constant_band_pp: float = CROSS_TF_CONSTANT_BAND_PP,
) -> CrossTfBasis:
    """같은 심볼의 하위 TF(분봉) 세션 종가 ↔ 상위 TF(일봉) 종가 비교.

    같은 조정기준이면 두 값은 **같은 체결가**라 편차가 0 이어야 한다. 전 겹침일에서 편차가
    유의미(``material_dev_pct`` 이상)하면서 **상수**(폭 ≤ ``constant_band_pp``)면 그 상수는
    분할·무상증자 계수이므로 ``SUSPECT_CA``. 편차가 날마다 흩어지면 조정기준이 아니라 다른
    불일치(stale·날짜 어긋남·세션 혼입)이므로 ``MISALIGNED`` 로 나눈다 — 두 원인을 한 이름으로
    묶으면 뒤의 대조(precision)가 오염된다.
    """
    devs: list[tuple[str, float]] = []
    for session, lower in lower_tf_session_close.items():
        upper = upper_tf_session_close.get(session)
        if not (isinstance(lower, (int, float)) and lower > 0):
            continue
        if not (isinstance(upper, (int, float)) and upper > 0):
            continue
        devs.append((session, (float(upper) / float(lower) - 1.0) * 100.0))
    devs.sort()
    if not devs:
        return CrossTfBasis(
            BarIntegrityVerdict.UNKNOWN, CODE_CROSS_TF_INSUFFICIENT_OVERLAP, 0, None, None, ()
        )
    values = [value for _session, value in devs]
    spread = max(values) - min(values)
    mid = float(median(values))
    if all(abs(value) < material_dev_pct for value in values):
        return CrossTfBasis(
            BarIntegrityVerdict.COMPLETE, None, len(devs), mid, spread, tuple(devs)
        )
    if len(devs) < min_overlap_sessions:
        return CrossTfBasis(
            BarIntegrityVerdict.UNKNOWN, CODE_CROSS_TF_INSUFFICIENT_OVERLAP,
            len(devs), mid, spread, tuple(devs),
        )
    if all(abs(value) >= material_dev_pct for value in values) and spread <= constant_band_pp:
        return CrossTfBasis(
            BarIntegrityVerdict.SUSPECT_CA, CODE_CROSS_TF_CONSTANT_BASIS_DEVIATION,
            len(devs), mid, spread, tuple(devs),
        )
    return CrossTfBasis(
        BarIntegrityVerdict.MISALIGNED, CODE_CROSS_TF_VARYING_DEVIATION,
        len(devs), mid, spread, tuple(devs),
    )


# ── 축 4: SUSPECT_CA 사후 대조(정산) ──────────────────────────────────────────────────────────
@dataclass(frozen=True)
class SuspectCaPrecision:
    """SUSPECT_CA 플래그 ↔ 실제 CA 공시 대조 결과(사전 고정 기준 대비 판정 포함).

    ``precision`` 이 ``None`` = 표본 0(플래그가 없었다). 0.0 이 아니다 — "아직 잴 것이 없다"와
    "재봤더니 전부 오탐"은 다른 사실이라 기준 미달 판정(:attr:`meets_floor`)도 갈린다.
    """

    flagged: int
    confirmed: int
    precision: float | None
    unmatched: tuple[tuple[str, str], ...]
    horizon_sessions: int
    distance_basis: str
    floor: float = SUSPECT_CA_PRECISION_FLOOR

    @property
    def meets_floor(self) -> bool:
        return self.precision is not None and self.precision >= self.floor

    def to_dict(self) -> dict[str, object]:
        return {
            "flagged": self.flagged,
            "confirmed": self.confirmed,
            "precision": self.precision,
            "unmatched": [list(item) for item in self.unmatched],
            "horizon_sessions": self.horizon_sessions,
            "distance_basis": self.distance_basis,
            "precision_floor": self.floor,
            "meets_floor": self.meets_floor,
        }


def reconcile_suspect_ca(
    flags: Iterable[tuple[str, str | date]],
    ca_events: Iterable[tuple[str, str | date]],
    *,
    sessions: Sequence[str | date] | None = None,
    horizon_sessions: int = SUSPECT_CA_RECONCILE_HORIZON_SESSIONS,
    precision_floor: float = SUSPECT_CA_PRECISION_FLOOR,
) -> SuspectCaPrecision:
    """(심볼, 관측일) 플래그를 (심볼, 공시일) CA 사건과 ±``horizon_sessions`` 창에서 대조.

    ``sessions`` = 거래일 목록(오름차순)을 주면 **세션 거리**로, 없으면 달력일 근사로 잰다
    (근사임을 ``distance_basis`` 에 남긴다 — 조용히 같은 것으로 취급하지 않는다).
    표본이 0 이면 precision 은 ``None`` 이다(0.0 이 아니다 — "없다"와 "0" 은 다르다).
    """
    flag_list = [(str(symbol), _compact(when)) for symbol, when in flags]
    events: dict[str, list[str]] = {}
    for symbol, when in ca_events:
        events.setdefault(str(symbol), []).append(_compact(when))
    if sessions:
        index = {_compact(item): position for position, item in enumerate(sorted(
            {_compact(value) for value in sessions}
        ))}
        basis = "SESSIONS"
    else:
        index = {}
        basis = "CALENDAR_DAYS"

    def within(left: str, right: str) -> bool:
        if basis == "SESSIONS":
            a, b = index.get(left), index.get(right)
            if a is None or b is None:
                return False
            return abs(a - b) <= horizon_sessions
        try:
            delta = datetime.strptime(left, "%Y%m%d") - datetime.strptime(right, "%Y%m%d")
        except ValueError:
            return False
        return abs(delta.days) <= horizon_sessions * 2  # 영업일→달력일 보수 환산(주말 포함)

    confirmed = 0
    unmatched: list[tuple[str, str]] = []
    for symbol, when in flag_list:
        if any(within(when, event) for event in events.get(symbol, ())):
            confirmed += 1
        else:
            unmatched.append((symbol, when))
    precision = confirmed / len(flag_list) if flag_list else None
    return SuspectCaPrecision(
        flagged=len(flag_list),
        confirmed=confirmed,
        precision=precision,
        unmatched=tuple(unmatched),
        horizon_sessions=horizon_sessions,
        distance_basis=basis,
        floor=precision_floor,
    )


__all__ = [
    "CROSS_TF_CONSTANT_BAND_PP",
    "CROSS_TF_MATERIAL_DEV_PCT",
    "CROSS_TF_MIN_OVERLAP_SESSIONS",
    "CrossTfBasis",
    "SuspectCaPrecision",
    "cross_tf_basis_deviation",
    "daily_series_integrity",
    "expected_kr_minute_starts",
    "expected_sessions_between",
    "expected_us_minute_starts",
    "interior_session_coverage",
    "intraday_series_integrity",
    "parse_bar_label",
    "reconcile_suspect_ca",
    "session_last_close",
    "us_minute_session_tag",
]
