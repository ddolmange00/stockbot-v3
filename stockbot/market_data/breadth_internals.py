"""시장 내부지표(breadth internals) 커널 — 전시장 일봉 패널 → A/D · 이평 상회 비율 · 52주 신고가/신저가.

**왜 별 모듈인가**: :mod:`trade.observe.market_context.market_breadth` 의 ``compute_market_breadth``
는 **하루치 스냅샷**(심볼별 open/close/시총) 하나만 받는 함수라, 구조적으로 이력이 필요한 축
(이평 상회 비율·52주 신고가/신저가·N세션 이동평균)을 만들 수 없다. 그 모듈 docstring 이 "new-high/
new-low counts ... are dropped"라고 정직하게 적어둔 자리가 바로 이 커널의 대상이다. 그래서 이
모듈은 그 함수를 **대체하지 않고 옆에 선다**:

* ``compute_market_breadth`` = 하루 스냅샷 → 4값 health 라벨(STRONG/NORMAL/WEAK/DETERIORATING) +
  상위 N 시총 집중도. 그 분류·집중도 산식의 SSOT 는 계속 그 모듈이다(여기로 복제하지 않는다).
* 이 커널 = **완료 일봉 패널**(심볼 × 세션) → 이력이 있어야 나오는 수치축. 라벨을 만들지 않는다.

**KR/US 공용·무IO**: ``trade/shared`` 에 있으므로 국장 provider 와 미장 provider(``us_trade`` 는
``trade.shared`` 만 import 가능 — ``tests/unit/test_us_layer_boundary.py``)가 **같은 함수 한 벌**을
부른다. 네트워크·파일·시계(now) 접근이 없고, 거래일 축(``sessions``)과 조정기준 점프 판정
(``ca_jump``)은 전부 호출자가 주입한다 — 이 커널은 달력도 corporate-action 임계도 소유하지 않는다.

**조정기준(corporate action) 분업**: 인접 세션 점프 판정의 임계는 시장마다 근거가 다르다(KR = 제도
가격제한폭(2015-06-15 전 ±15% · 이후 ±30%, Rust ``stock_data::breadth::kr_limit_jump``) · US = |log return| ≥ 0.4
``stockbot.markets.us.sources.us_market_daily.has_corporate_action_jump``). 그래서 임계를 여기로 복사하지 않고
**판정 함수를 주입**받는다(``ca_jump``). 미주입이면 그 가드는 꺼진 채로 계산하고 그 사실을
``blank_reasons`` 에 남긴다 — 조용히 "가드가 있는 것처럼" 굴지 않는다.

**측정 단위 = DAY_LEVEL**: 산출은 그날 시장 전체에 대해 하나다. 후보별 ``engine_votes`` 태그로
만들면 안 된다(``trade.learn.measurement.reject_tracker.signal_unit_registry`` 서두 — 날짜
클러스터라 within-day stratified test 가 무효이고, 시장 타이밍이 종목 선별 edge 로 둔갑한다).
소비 경로는 스캔당 1회 + 파일 레벨 provenance 다.

**정직성**: 못 잰 축은 ``None`` 과 사유이며 0 이 아니다. 분모(``counted``)를 항상 같이 낸다 —
"상회 비율 40%"가 5,000 종목 중인지 30 종목 중인지 구분되지 않으면 그 수치는 사실이 아니다.
"""
from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from typing import Any

from stockbot.shared.contracts.candidate_schema import GradeMeasurementContract
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.quant._numeric import _finite

# 시장 내부지표(DAY_LEVEL) 판정 계약 — 결과를 보기 전에 고정. KR(`krx_breadth_provider`)이 import 하고,
# US 는 같은 산식의 Rust 포트(`stock_data::breadth`, `breadth_measurement_contract` — 2026-10-04 부터 lake
# 일봉 → `stockbot_io.derive.us_breadth`)가 같은 값을 소유한다(사본 금지 — 공용 커널이 소유). W6-e/P0c 정산기는 이 객체를 읽는다. UNMEASURED_PRIOR:
# 250관측·|t|≥2 는 관측 표본이 없는 상태에서 정한 사전 기준이다.
BREADTH_MEASUREMENT_CONTRACT = GradeMeasurementContract(
    metric="spearman_ic_vs_forward_market_return",
    horizon_days=1,
    basis="NEXT_OPEN_TO_CLOSE",
    observation_unit="DAY",
    min_observations=250,
    min_abs_t=2.0,
)

# 창 안에 조정기준 불연속이 있는지 판정하는 주입 함수. 입력 = (YYYYMMDD, 종가) 오름차순 —
# ``us_market_daily.has_corporate_action_jump`` 와 **같은 시그니처**라 US 호출자는 그 함수를
# 그대로 넘긴다(어댑터 0).
CaJump = Callable[[Sequence[tuple[str, float]]], bool]

# blank_reason 어휘(문자열을 호출부에서 재조립하지 않게 상수로 둔다).
REASON_NO_CA_GUARD = "CA_GUARD_NOT_INJECTED"
REASON_SUB_MIN_MEMBERS = "SUB_MIN_MEMBERS"
REASON_AD_NO_PRIOR_SESSION = "AD_NO_PRIOR_SESSION"
REASON_AD_CORPORATE_ACTION = "AD_CORPORATE_ACTION_SUSPECT"
REASON_SMOOTHING_WINDOW_SHORT = "SMOOTHING_WINDOW_SHORT"
REASON_WINDOW_SESSIONS_SHORT = "WINDOW_SESSIONS_SHORT"


@dataclass(frozen=True)
class BreadthInternalsParams:
    """내부지표 창·하한. 전부 **미측정 출발점**(UNMEASURED_PRIOR)이며 재보정 대상이다.

    창 길이는 시장 관례를 그대로 쓴다(20/50/200일 이평 · 52주 = 252 거래일 · 10세션 평활).
    ``min_members`` 는 ``MarketBreadthParams.min_members`` 와 같은 20 — 같은 질문("이 표본으로
    시장 폭을 말할 수 있나")에 두 개의 답을 두지 않는다.
    ``min_window_coverage`` = 한 심볼이 그 창의 축(세션 수) 대비 실제 몇 %의 봉을 갖고 있어야
    그 축에 계상되는가. 1.0(전 세션 보유 강제)은 거래정지·상장 공백이 흔한 전시장 패널에서
    분모를 비현실적으로 깎고, 낮추면 짧은 이력이 "200일 이평"을 참칭한다 — 0.9 는 그 사이의
    판정선이다(측정 전 prior).
    """

    ma_windows: tuple[int, ...] = (20, 50, 200)
    high_low_window: int = 252
    ad_smoothing_sessions: int = 10
    min_members: int = 20
    min_window_coverage: float = 0.9

    def __post_init__(self) -> None:
        if not self.ma_windows or any(w < 2 for w in self.ma_windows):
            raise ValueError("ma_windows must be non-empty and every window >= 2")
        if list(self.ma_windows) != sorted(set(self.ma_windows)):
            raise ValueError("ma_windows must be strictly increasing and unique")
        if self.high_low_window < 2:
            raise ValueError("high_low_window must be >= 2")
        if self.ad_smoothing_sessions < 1:
            raise ValueError("ad_smoothing_sessions must be >= 1")
        if self.min_members < 1:
            raise ValueError("min_members must be >= 1")
        if not (0.0 < self.min_window_coverage <= 1.0):
            raise ValueError("min_window_coverage must be in (0, 1]")

    @property
    def required_sessions(self) -> int:
        """이 파라미터가 요구하는 최소 세션 축 길이(가장 긴 창 + A/D 의 직전 세션 1)."""
        return max(max(self.ma_windows), self.high_low_window, self.ad_smoothing_sessions) + 1


@dataclass(frozen=True)
class MovingAverageBreadth:
    """한 이평 창의 상회 비율. ``counted`` = 그 창을 실제로 잰 심볼 수(분모)."""

    window: int
    above: int
    counted: int
    pct: float | None            # None = 표본 미달(사유는 blank_reason) — 0.0 아님
    blank_reason: str | None = None


@dataclass(frozen=True)
class NewHighLowBreadth:
    """52주(``window`` 세션) 신고가/신저가. **직전 창** 고가/저가 갱신 기준(종가 기준 아님)."""

    window: int
    new_highs: int
    new_lows: int
    counted: int
    new_high_pct: float | None = None
    new_low_pct: float | None = None
    net_new_high_pct: float | None = None   # (nh - nl) / counted x 100
    nh_nl_ratio: float | None = None        # nh / (nh + nl) — 0~1, 둘 다 0 이면 None
    blank_reason: str | None = None


@dataclass(frozen=True)
class SessionAdvanceDecline:
    """한 세션의 등락 종목 수(**직전 완료 세션 종가 대비**)."""

    session: str
    advances: int
    declines: int
    unchanged: int
    net_advance_pct: float | None = None    # (adv - dec) / (adv + dec) x 100


@dataclass(frozen=True)
class BreadthInternalsSnapshot:
    """한 완료 세션의 시장 내부지표(DAY_LEVEL). 라벨 없음 — 수치와 분모, 그리고 결손 사유뿐."""

    session: str
    # 판정 세션의 A/D 에 실제로 계상된 심볼 수(= adv+dec+unc). 그 세션 봉이 없거나·직전 봉이
    # 없거나·조정기준 점프로 빠진 심볼은 여기 없다 — 각 사유는 아래 카운터가 따로 든다.
    member_count: int
    advance_decline: SessionAdvanceDecline
    advance_decline_ratio: float | None    # adv/dec (dec==0 이면 adv, adv==dec==0 이면 None)
    net_advance_pct_ma: float | None       # 최근 N 세션 net_advance_pct 평균
    smoothing_sessions: int
    smoothing_sessions_used: int
    smoothing_blank_reason: str | None
    moving_average: tuple[MovingAverageBreadth, ...]
    new_high_low: NewHighLowBreadth
    session_advance_decline: tuple[SessionAdvanceDecline, ...]  # 평활 창의 일별 원자료
    symbols_seen: int                     # 패널에 들어온 심볼 수(분모의 분모)
    absent_at_session: int                # 그 세션 봉이 없어 전 축에서 빠진 심볼 수
    ad_missing_prior: int                 # 그 세션 봉은 있으나 직전 세션 봉이 없어 A/D 에서 빠진 수
    ad_corporate_action_suspect: int      # 직전 종가 대비 조정기준 점프로 A/D 에서 빠진 수
    corporate_action_suspect: int         # 조정기준 점프로 **한 축 이상**에서 빠진 심볼 수
    blank_reasons: tuple[str, ...] = ()

    def to_dict(self) -> dict[str, Any]:
        """provenance/캐시 직렬화용 평면 dict. 결정론(키 순서 고정).

        이평 축은 ``above_ma{N}_pct`` 로 편다 — ``BoardContext.above_ma200_pct``
        (``trade.shared.contracts.market_context``)와 **같은 이름**이라 국장 market_context 의
        null 축을 그대로 채울 수 있다(필드명 정합).
        """
        out: dict[str, Any] = {
            "session": self.session,
            "member_count": self.member_count,
            "advances": self.advance_decline.advances,
            "declines": self.advance_decline.declines,
            "unchanged": self.advance_decline.unchanged,
            "advance_decline_ratio": self.advance_decline_ratio,
            "net_advance_pct": self.advance_decline.net_advance_pct,
            "net_advance_pct_ma": self.net_advance_pct_ma,
            "smoothing_sessions": self.smoothing_sessions,
            "smoothing_sessions_used": self.smoothing_sessions_used,
        }
        for ma in self.moving_average:
            out[f"above_ma{ma.window}_pct"] = ma.pct
            out[f"above_ma{ma.window}_counted"] = ma.counted
        nhl = self.new_high_low
        out.update({
            "high_low_window": nhl.window,
            "new_high_count": nhl.new_highs,
            "new_low_count": nhl.new_lows,
            "new_high_low_counted": nhl.counted,
            "new_high_pct": nhl.new_high_pct,
            "new_low_pct": nhl.new_low_pct,
            "net_new_high_pct": nhl.net_new_high_pct,
            "nh_nl_ratio": nhl.nh_nl_ratio,
            "symbols_seen": self.symbols_seen,
            "absent_at_session": self.absent_at_session,
            "ad_missing_prior": self.ad_missing_prior,
            "ad_corporate_action_suspect": self.ad_corporate_action_suspect,
            "corporate_action_suspect": self.corporate_action_suspect,
        })
        reasons = [*self.blank_reasons]
        for ma in self.moving_average:
            if ma.blank_reason:
                reasons.append(f"ma{ma.window}:{ma.blank_reason}")
        if nhl.blank_reason:
            reasons.append(f"nhnl:{nhl.blank_reason}")
        if self.smoothing_blank_reason:
            reasons.append(f"smoothing:{self.smoothing_blank_reason}")
        out["blank_reasons"] = reasons
        return out


def _valid_sessions(sessions: Sequence[str]) -> tuple[str, ...]:
    axis = tuple(sessions)
    if len(axis) < 2:
        raise ValueError("sessions must contain at least 2 completed trading days")
    if any(not (isinstance(s, str) and len(s) == 8 and s.isdigit()) for s in axis):
        raise ValueError("sessions must be YYYYMMDD strings")
    if list(axis) != sorted(set(axis)):
        raise ValueError("sessions must be strictly ascending and unique")
    return axis


def _pct(numerator: int, denominator: int) -> float:
    return round(numerator / denominator * 100.0, 3)


class BreadthInternalsAccumulator:
    """심볼을 하나씩 먹여 내부지표를 누적하는 순수 누산기(패널 전체를 동시에 들지 않아도 된다).

    전시장 패널은 심볼 수천 × 세션 수백이라, 판독기가 한 번에 메모리로 올리면 수백 MB 가 된다.
    이 누산기는 심볼별 기여만 정수 카운터로 접어 넣으므로 **호출자가 청크로 나눠 먹일 수 있고**
    메모리는 세션 축 길이에만 비례한다. 한 번에 다 갖고 있는 호출자(스캔의 벌크 봉)는
    :func:`compute_breadth_internals` 한 줄로 같은 결과를 얻는다.

    같은 심볼을 두 번 먹이면 두 번째는 무시한다(청크 경계 중복 방어 — 이중 계상 금지).
    """

    def __init__(
        self,
        sessions: Sequence[str],
        *,
        params: BreadthInternalsParams | None = None,
        ca_jump: CaJump | None = None,
    ) -> None:
        self._sessions = _valid_sessions(sessions)
        self._params = params or BreadthInternalsParams()
        self._ca_jump = ca_jump
        self._index = {s: i for i, s in enumerate(self._sessions)}
        self._anchor = self._sessions[-1]
        self._seen: set[str] = set()
        self._absent = 0
        self._ad_missing_prior = 0
        self._ad_corporate_action_suspect = 0
        self._ca_suspect = 0
        # 평활 창의 세션별 등락 카운터(길이 = min(ad_smoothing_sessions, 가용 세션-1)).
        smoothing = min(self._params.ad_smoothing_sessions, len(self._sessions) - 1)
        self._smoothing_axis = self._sessions[len(self._sessions) - smoothing :]
        self._adv = dict.fromkeys(self._smoothing_axis, 0)
        self._dec = dict.fromkeys(self._smoothing_axis, 0)
        self._unc = dict.fromkeys(self._smoothing_axis, 0)
        self._ma_above = dict.fromkeys(self._params.ma_windows, 0)
        self._ma_counted = dict.fromkeys(self._params.ma_windows, 0)
        self._new_high = 0
        self._new_low = 0
        self._hl_counted = 0

    @property
    def sessions(self) -> tuple[str, ...]:
        return self._sessions

    @property
    def symbols_seen(self) -> int:
        return len(self._seen)

    def add(self, symbol: str, bars: Sequence[DailyBar]) -> None:
        """한 심볼의 완료 일봉(창 밖 봉이 섞여 있어도 됨 — 세션 축으로 걸러낸다)."""
        if symbol in self._seen:
            return
        self._seen.add(symbol)
        by_date: dict[str, DailyBar] = {}
        for bar in bars:
            if bar.date not in self._index:
                continue
            if not (_finite(bar.close) and _finite(bar.high) and _finite(bar.low)):
                continue
            if bar.close <= 0 or bar.high <= 0 or bar.low <= 0:
                continue
            by_date[bar.date] = bar
        anchor_bar = by_date.get(self._anchor)
        if anchor_bar is None:
            # 그 세션에 봉이 없다 = 그날의 tape 에 없다. 직전 종가로 대체하지 않는다(원칙 D).
            self._absent += 1
            return

        self._accumulate_advance_decline(by_date)

        # 조정기준 점프: 창은 전부 anchor 로 끝나는 suffix 라, 가장 긴 창이 깨끗하면 짧은 창도
        # 깨끗하다. 그래서 큰 창부터 확인하고 통과하는 순간 나머지는 재검하지 않는다.
        windows = sorted({*self._params.ma_windows, self._params.high_low_window}, reverse=True)
        clean_from: int | None = None
        for window in windows:
            if not self._window_dirty(by_date, window):
                clean_from = window
                break
        if clean_from != windows[0]:
            # 가장 긴 창이 오염됐다 = 이 심볼은 최소 한 축에서 빠진다(전부 빠지면 clean_from None).
            self._ca_suspect += 1
        if clean_from is None:
            return

        for window in self._params.ma_windows:
            if window > clean_from:
                continue
            self._accumulate_moving_average(by_date, window, anchor_bar)
        if self._params.high_low_window <= clean_from:
            self._accumulate_new_high_low(by_date, anchor_bar)

    # ── 축별 누적 ────────────────────────────────────────────────────────────────────────
    def _window_bars(self, by_date: Mapping[str, DailyBar], window: int) -> list[DailyBar]:
        axis = self._sessions[max(0, len(self._sessions) - window) :]
        return [bar for s in axis if (bar := by_date.get(s)) is not None]

    def _window_ok(self, count: int, window: int) -> bool:
        if len(self._sessions) < window:   # 세션 축 자체가 창보다 짧다(패널 이력 부족)
            return False
        return count >= self._params.min_window_coverage * window

    def _window_dirty(self, by_date: Mapping[str, DailyBar], window: int) -> bool:
        if self._ca_jump is None:
            return False
        series = [(bar.date, bar.close) for bar in self._window_bars(by_date, window)]
        return bool(series) and self._ca_jump(series)

    def _accumulate_advance_decline(self, by_date: Mapping[str, DailyBar]) -> None:
        """평활 창의 각 세션에서 **직전 세션 종가 대비** 등락을 계상한다.

        직전 세션에 봉이 없으면(신규상장·거래정지) 그 세션의 등락에서 빠진다 — 하루 건너뛴
        종가와 비교해 '등락'이라 부르면 그 값은 하루치가 아니다. 두 종가 사이에 조정기준
        점프가 있으면(2:1 분할 = -50%) 그것도 뺀다 — 그 하락은 시장의 하락이 아니라 기준
        변경이라, 세지 않으면 A/D 가 분할 건수만큼 조용히 왜곡된다.
        """
        for session in self._smoothing_axis:
            i = self._index[session]
            today = by_date.get(session)
            prior = by_date.get(self._sessions[i - 1]) if i >= 1 else None
            if today is None:
                continue
            if prior is None:
                if session == self._anchor:
                    self._ad_missing_prior += 1
                continue
            if self._ca_jump is not None and self._ca_jump(
                [(prior.date, prior.close), (today.date, today.close)]
            ):
                if session == self._anchor:
                    self._ad_corporate_action_suspect += 1
                continue
            if today.close > prior.close:
                self._adv[session] += 1
            elif today.close < prior.close:
                self._dec[session] += 1
            else:
                self._unc[session] += 1

    def _accumulate_moving_average(
        self, by_date: Mapping[str, DailyBar], window: int, anchor_bar: DailyBar
    ) -> None:
        bars = self._window_bars(by_date, window)
        if not self._window_ok(len(bars), window):
            return
        mean_close = sum(bar.close for bar in bars) / len(bars)
        self._ma_counted[window] += 1
        if anchor_bar.close > mean_close:
            self._ma_above[window] += 1

    def _accumulate_new_high_low(
        self, by_date: Mapping[str, DailyBar], anchor_bar: DailyBar
    ) -> None:
        """신고가 = 판정일 고가가 **그 앞 창의 최고가를 넘김**(``>``). 신저가는 대칭.

        판정일을 포함한 최대값과 ``>=`` 로 비교하면 값이 전혀 안 움직인 종목(고가가 창 내내
        같은 값)이 신고가이자 동시에 신저가로 잡힌다 — 갱신이 없었는데 '갱신'으로 세는 것이라
        비교 대상에서 판정일을 뺀다.
        """
        window = self._params.high_low_window
        bars = self._window_bars(by_date, window)
        if not self._window_ok(len(bars), window):
            return
        prior = [bar for bar in bars if bar.date != anchor_bar.date]
        if not prior:
            return
        self._hl_counted += 1
        if anchor_bar.high > max(bar.high for bar in prior):
            self._new_high += 1
        if anchor_bar.low < min(bar.low for bar in prior):
            self._new_low += 1

    # ── 산출 ────────────────────────────────────────────────────────────────────────────
    def snapshot(self) -> BreadthInternalsSnapshot | None:
        """누적 결과 → 스냅샷. 표본이 ``min_members`` 미만이면 None(정직 — 0 이 아니다)."""
        p = self._params
        anchor = self._anchor
        member_count = self._adv[anchor] + self._dec[anchor] + self._unc[anchor]
        if member_count < p.min_members:
            return None

        rows = tuple(
            SessionAdvanceDecline(
                session=session,
                advances=self._adv[session],
                declines=self._dec[session],
                unchanged=self._unc[session],
                net_advance_pct=(
                    round(
                        (self._adv[session] - self._dec[session])
                        / (self._adv[session] + self._dec[session]) * 100.0,
                        3,
                    )
                    if (self._adv[session] + self._dec[session]) > 0
                    else None
                ),
            )
            for session in self._smoothing_axis
        )
        today = rows[-1]
        # dec==0 인 날의 비율은 정의상 무한대라 KR ``compute_market_breadth`` 와 같은 관례를 쓴다
        # (adv 그대로). 두 축의 A/D 비율을 같은 눈금으로 읽게 하기 위함이다.
        if today.declines > 0:
            ad_ratio: float | None = round(today.advances / today.declines, 3)
        elif today.advances > 0:
            ad_ratio = float(today.advances)
        else:
            ad_ratio = None

        usable = [row for row in rows if row.net_advance_pct is not None]
        smoothing_reason: str | None = None
        if len(usable) < p.ad_smoothing_sessions:
            net_ma: float | None = None
            smoothing_reason = (
                f"{REASON_SMOOTHING_WINDOW_SHORT}:{len(usable)}/{p.ad_smoothing_sessions}"
            )
        else:
            net_ma = round(
                sum(row.net_advance_pct or 0.0 for row in usable) / len(usable), 3
            )

        moving_average = tuple(
            self._moving_average_row(window) for window in p.ma_windows
        )
        new_high_low = self._new_high_low_row()

        reasons: list[str] = []
        if self._ad_missing_prior:
            reasons.append(f"{REASON_AD_NO_PRIOR_SESSION}:{self._ad_missing_prior}")
        if self._ad_corporate_action_suspect:
            reasons.append(f"{REASON_AD_CORPORATE_ACTION}:{self._ad_corporate_action_suspect}")
        if self._ca_jump is None:
            reasons.append(REASON_NO_CA_GUARD)
        if len(self._sessions) < p.required_sessions:
            reasons.append(
                f"{REASON_WINDOW_SESSIONS_SHORT}:{len(self._sessions)}/{p.required_sessions}"
            )
        return BreadthInternalsSnapshot(
            session=anchor,
            member_count=member_count,
            advance_decline=today,
            advance_decline_ratio=ad_ratio,
            net_advance_pct_ma=net_ma,
            smoothing_sessions=p.ad_smoothing_sessions,
            smoothing_sessions_used=len(usable),
            smoothing_blank_reason=smoothing_reason,
            moving_average=moving_average,
            new_high_low=new_high_low,
            session_advance_decline=rows,
            symbols_seen=len(self._seen),
            absent_at_session=self._absent,
            ad_missing_prior=self._ad_missing_prior,
            ad_corporate_action_suspect=self._ad_corporate_action_suspect,
            corporate_action_suspect=self._ca_suspect,
            blank_reasons=tuple(reasons),
        )

    def _moving_average_row(self, window: int) -> MovingAverageBreadth:
        counted = self._ma_counted[window]
        above = self._ma_above[window]
        if counted < self._params.min_members:
            return MovingAverageBreadth(
                window=window,
                above=above,
                counted=counted,
                pct=None,
                blank_reason=f"{REASON_SUB_MIN_MEMBERS}:{counted}/{self._params.min_members}",
            )
        return MovingAverageBreadth(
            window=window, above=above, counted=counted, pct=_pct(above, counted)
        )

    def _new_high_low_row(self) -> NewHighLowBreadth:
        window = self._params.high_low_window
        counted = self._hl_counted
        nh, nl = self._new_high, self._new_low
        if counted < self._params.min_members:
            return NewHighLowBreadth(
                window=window,
                new_highs=nh,
                new_lows=nl,
                counted=counted,
                blank_reason=f"{REASON_SUB_MIN_MEMBERS}:{counted}/{self._params.min_members}",
            )
        return NewHighLowBreadth(
            window=window,
            new_highs=nh,
            new_lows=nl,
            counted=counted,
            new_high_pct=_pct(nh, counted),
            new_low_pct=_pct(nl, counted),
            net_new_high_pct=round((nh - nl) / counted * 100.0, 3),
            # 신고가·신저가가 **둘 다 0** 인 날은 비율이 정의되지 않는다 — 0.5(중립)로 접으면
            # "아무 일도 없었다"가 "정확히 균형"으로 둔갑한다.
            nh_nl_ratio=(round(nh / (nh + nl), 4) if (nh + nl) > 0 else None),
        )


def compute_breadth_internals(
    panel: Mapping[str, Sequence[DailyBar]],
    sessions: Sequence[str],
    *,
    params: BreadthInternalsParams | None = None,
    ca_jump: CaJump | None = None,
) -> BreadthInternalsSnapshot | None:
    """전시장 패널 + 세션 축 → 내부지표 스냅샷(표본 미달이면 None).

    ``panel`` = ``{심볼: 완료 일봉}``(스캔이 이미 들고 있는 벌크 또는 원장 판독 산출). ``sessions``
    = 오름차순 YYYYMMDD 거래일 축이며 **마지막 원소가 판정 세션**이다(달력 소유자는 호출자).
    """
    accumulator = BreadthInternalsAccumulator(sessions, params=params, ca_jump=ca_jump)
    for symbol, bars in panel.items():
        accumulator.add(symbol, bars)
    return accumulator.snapshot()


__all__ = [
    "BREADTH_MEASUREMENT_CONTRACT",
    "REASON_AD_CORPORATE_ACTION",
    "REASON_AD_NO_PRIOR_SESSION",
    "REASON_NO_CA_GUARD",
    "REASON_SMOOTHING_WINDOW_SHORT",
    "REASON_SUB_MIN_MEMBERS",
    "REASON_WINDOW_SESSIONS_SHORT",
    "BreadthInternalsAccumulator",
    "BreadthInternalsParams",
    "BreadthInternalsSnapshot",
    "CaJump",
    "MovingAverageBreadth",
    "NewHighLowBreadth",
    "SessionAdvanceDecline",
    "compute_breadth_internals",
]
