"""RiskSizer -- ATR-based initial stop + risk-budget-fixed position sizing.

Produces the (proposed_stop_loss, proposed_qty) pair that RiskEngine.evaluate() validates.

Two coupled decisions, both anchored to a FIXED risk budget (memory feedback-sl-philosophy:
never block SL/sizing by rule, adjust dynamically around a fixed risk budget):

1. Initial stop distance = atr_mult x ATR, where atr_mult is tier-based (smaller cap -> wider).
   ATR already widens in volatile regimes, so the absolute stop adapts to the market without
   any fitted parameter.  Tier multiples are grounded in V2 (buy_handler.py:223-227, the
   sup_mult_1 column that defines the support-cluster SL basis -- line 259).

2. Position size = floor(risk_budget_krw / per_share_risk).  Because per_share_risk == the
   stop distance, a WIDER stop automatically yields a SMALLER size for the same krw risk
   (architecture.md position rule 3: "SL 폭이 넓어지면 수량 줄임").  This is the whole point:
   we hold krw-at-risk constant and let quantity float, instead of holding quantity constant
   and letting risk float.

Long-only for the KR cash market (no shorting).  This sizes the INITIAL entry stop; the
ratchet-up trailing stop ("SL 올리기만") is a separate later concern (stop_manager).

DEFERRED to Phase 4 (recorded in PHASES.md): making atr_mult itself dynamic via a percentile
of realized adverse-excursion-in-ATR over CLOSED trades.  That needs trade outcomes the paper
loop has not yet produced -- building the tracker now would be dead code running on a permanent
cold-start fallback, and fitting a multiple on zero data invites overfitting.  The tier base
IS the honest current value; the dynamic layer is an extension point, not a present feature.
"""
from __future__ import annotations

import math
from dataclasses import dataclass, field

from stockbot.shared.quant.setup_geometry import apply_stop_atr_floor
from stockbot.shared.quant.slippage import DEFAULT_MAX_PARTICIPATION_PCT, compute_liquidity_cap
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

# V2-grounded tier ATR multiples (buy_handler.py:223-227, sup_mult_1 column; support cluster
# is the SL basis per line 259).  Smaller cap -> wider stop, matching KR microstructure.
_V2_ATR_SL_MULT_BY_TIER: dict[str, float] = {
    "mega": 1.0,
    "large": 1.2,
    "mid": 1.5,
    "small": 2.0,
    "micro": 2.5,
}
_DEFAULT_TIER = "large"

# V2-grounded KR market-cap tier boundaries (engine/tier_config.py:_BOUNDARIES_KR, USD:
# mega $200B / large $30B / mid $5B / small $500M, micro below).  V2 converted KR caps to
# USD at runtime FX; V3 has no FX feed, so the KRW defaults below freeze a documented
# REFERENCE rate of 1,400 KRW/USD (assumption, not V2-verbatim -- override via
# TierBoundaries if the rate drifts materially).  Note honestly: V2's *scanner-side*
# estimate_tier (scanner_common.py:604) returned a hardcoded "mid" for every KR ticker --
# _BOUNDARIES_KR is the real V2 classification source (engine side).
_V2_KR_TIER_FLOORS_KRW: tuple[tuple[str, float], ...] = (
    ("mega", 280_000_000_000_000),   # $200B x 1400
    ("large", 42_000_000_000_000),   # $30B  x 1400
    ("mid", 7_000_000_000_000),      # $5B   x 1400
    ("small", 700_000_000_000),      # $500M x 1400
    # micro: below small floor
)

# S0D Phase0 P0-2/P0-3 문헌 prior(2026-07-07). structure stop 버퍼·최소거리 floor 의 단일 default.
# trade_plan._K_STOP_ATR 이 이 값을 참조(SSOT — 드리프트 가드 테스트가 두 곳 동일 강제). env
# STOP_BUFFER_ATR / STOP_MIN_ATR 로 조정, shadow forward 로 튜닝(원칙 G).
#   STOP_BUFFER_ATR 0.4  = 구조 하단 아래 버퍼(stop-hunt·위꼬리 흡수·Bulkowski 0.3~0.5 중앙·합의밴드).
#   STOP_MIN_ATR    1.0  = 구조 스톱이 진입가에 초근접(예: 눌림 앵커≈support)할 때 (entry-stop) 최소
#                          거리 = 1.0*ATR14 보장(과타이트 whipsaw 방지·research/03 E2 §1 이견 채택).
DEFAULT_STOP_BUFFER_ATR = 0.4
DEFAULT_STOP_MIN_ATR = 1.0


@dataclass(frozen=True)
class TierBoundaries:
    """KR market-cap tier floors (KRW), descending.  Defaults = V2 _BOUNDARIES_KR x 1400."""

    floors_krw: tuple[tuple[str, float], ...] = _V2_KR_TIER_FLOORS_KRW

    def __post_init__(self) -> None:
        prev = math.inf
        for name, floor in self.floors_krw:
            if not (isinstance(floor, (int, float)) and math.isfinite(floor) and floor > 0):
                raise ValueError(f"TierBoundaries floor for {name!r} must be positive finite")
            if floor >= prev:
                raise ValueError("TierBoundaries floors must be strictly descending")
            prev = floor


def classify_market_cap_tier(
    market_cap_krw: float | None, boundaries: TierBoundaries | None = None
) -> str:
    """Market cap (KRW) -> tier string (mega/large/mid/small/micro).

    None / non-finite / <=0 -> "unknown" -- NOT a fabricated "large" (audit 2026-06-10 M4:
    every entry was sized as "large" = 1.2xATR, under-stopping small caps ~2x).  "unknown"
    rides each consumer's documented conservative fallback: sizer atr_mult_fallback=2.0
    (wider stop, fewer shares), activation spread_reject_bps_fallback=25 / vwap cap 22
    (= the STRICTEST rows — an unknown cap must never ride a gate looser than any real tier).
    """
    if market_cap_krw is None or not (
        isinstance(market_cap_krw, (int, float)) and not isinstance(market_cap_krw, bool)
        and math.isfinite(market_cap_krw) and market_cap_krw > 0
    ):
        return "unknown"  # bool 포함 — True는 int 서브클래스라 가드를 새면 'micro' 라벨 날조
    b = boundaries or TierBoundaries()
    for name, floor in b.floors_krw:
        if market_cap_krw >= floor:
            return name
    return "micro"


@dataclass(frozen=True)
class SizingParams:
    """Sizing configuration.  risk_per_trade_pct and max_position_pct are reasoned defaults
    (NOT V2-validated) -- expose via env and tune; they bound risk, not alpha."""

    # base krw-at-risk per trade as % of equity. 0.5 = 문헌 prior(Qullamaggie envelope 0.25~1%·
    # flow/13 S00 research 02, 2026-07-02 P2) — grade multiplier(A1.5/B1.0/C0.5)와 곱해
    # A=0.75%/B=0.5%/C=0.25%. env SIZING_RISK_PER_TRADE_PCT, shadow 조정 대상.
    risk_per_trade_pct: float = 0.5
    max_position_pct: float = 20.0    # hard cap on single-position notional vs equity
    atr_mult_by_tier: dict[str, float] = field(
        default_factory=lambda: dict(_V2_ATR_SL_MULT_BY_TIER)
    )
    atr_mult_fallback: float = 2.0    # unknown tier -> V2 default sl_atr_mult (buy_handler.py:72)
    # 지지 zone(L2): support_floor(zone_lo)이 주어지면 stop을 zone 하단보다 이 ATR 배수만큼 아래로
    # 내릴 수 있다(진짜 zone 이탈 vs wick 구분). ConfluenceParams.tolerance_atr_mult(0.5)와 동일 스케일
    # 재사용(zone 폭<=0.5 ATR과 정합). lowering-only(stop을 절대 올리지 않음). >=0(0=zone 하단 정각).
    zone_stop_buffer_atr: float = 0.5
    # S0D-D0(flow/13, 2026-07-03) + P0-2(2026-07-07): 구조 스톱(structure_stop) 배치 시 구조 하단 아래
    # 버퍼(stop-hunt·위꼬리 흡수·Bulkowski 0.3~0.5 중앙 0.4). env STOP_BUFFER_ATR·기본=DEFAULT_STOP_BUFFER_ATR.
    # trade_plan._K_STOP_ATR 이 같은 default 를 참조(SSOT — 시나리오 stop == 실행 structure stop).
    structure_buffer_atr: float = DEFAULT_STOP_BUFFER_ATR
    # S0D Phase0 P0-3(2026-07-07): 구조 스톱 최소거리 floor. (entry - structure_stop_after_buffer) 이
    # 이 값*ATR14 보다 작으면 stop 을 entry - stop_min_atr*ATR 로 내린다(과타이트 whipsaw 방지). 구조
    # 경로에만 적용(tier ATR 은 이미 배수 1.0~2.5 라 floor 불요). env STOP_MIN_ATR·기본=DEFAULT_STOP_MIN_ATR.
    stop_min_atr: float = DEFAULT_STOP_MIN_ATR
    # 2026-09-06 유동성 참여율 상한(%): 주문 notional 이 그 종목 20일 평균 거래대금(ADV)의 이 비율을
    # 넘으면 **수량을 줄인다**(차단 아님 — 기회는 살리고 체결 충격만 깎는다). 수식·기본값 SSOT =
    # stockbot.shared.quant.slippage.compute_liquidity_cap (Bouchaud √(Q/ADV) 임팩트와 같은 축 · 구
    # portfolio_allocator liquidity cap 과 한 구현). 유니버스 유동성 하한이 시장 축소에 맞춰
    # 낮아지면 저유동 종목이 후보에 늘어나는데, 그 종목에 같은 금액을 넣으면 참여율이 올라간다 —
    # 하한 완화의 짝이 되는 안전장치다. env KR_MAX_PARTICIPATION_PCT.
    max_participation_pct: float = DEFAULT_MAX_PARTICIPATION_PCT

    def __post_init__(self) -> None:
        # P3-1: env-tunable이므로 risk%/notional%는 boot에서 범위검증(<=0이면 무포지션/음수 사이징,
        # 비유한이면 NaN 전파). 기본 1.0/20.0은 통과.
        for _name, _val in (
            ("risk_per_trade_pct", self.risk_per_trade_pct),
            ("max_position_pct", self.max_position_pct),
            # 0/음수/비유한 참여율 = 전 진입 봉쇄이거나 침묵 무력화(NaN 비교는 항상 False) →
            # boot fail-loud(gross cap 교훈 동형).
            ("max_participation_pct", self.max_participation_pct),
        ):
            if not (math.isfinite(_val) and _val > 0):
                raise ValueError(f"SizingParams.{_name} must be a finite number > 0, got {_val!r}")
        # review 2026-06-10: _atr_mult's invalid-multiple guard falls back to THIS value —
        # a non-positive fallback would pass the guard and crash size_long mid-tick
        # (ZeroDivisionError). Validate at construction (fail-loud at boot, not in the order tick).
        if not (isinstance(self.atr_mult_fallback, (int, float))
                and math.isfinite(self.atr_mult_fallback) and self.atr_mult_fallback > 0):
            raise ValueError(f"atr_mult_fallback must be positive finite, got {self.atr_mult_fallback!r}")
        # zone_stop_buffer_atr는 0 허용(zone 하단 정각 stop)이나 음수/비유한이면 stop을 zone 위로
        # 올려(min이 무효) 의도와 어긋남 → boot fail-loud.
        if not (isinstance(self.zone_stop_buffer_atr, (int, float))
                and math.isfinite(self.zone_stop_buffer_atr) and self.zone_stop_buffer_atr >= 0):
            raise ValueError(
                f"zone_stop_buffer_atr must be a finite number >= 0, got {self.zone_stop_buffer_atr!r}"
            )
        # S0D-D0: structure_buffer_atr >= 0(0=구조 하단 정각 stop). 음수/비유한이면 stop 을 구조 위로
        # 올려 의도와 어긋남 → boot fail-loud.
        if not (isinstance(self.structure_buffer_atr, (int, float))
                and math.isfinite(self.structure_buffer_atr) and self.structure_buffer_atr >= 0):
            raise ValueError(
                f"structure_buffer_atr must be a finite number >= 0, got {self.structure_buffer_atr!r}"
            )
        # P0-3: stop_min_atr > 0 (0 이면 floor 무력·음수면 stop 을 위로 올림 = 의도 위반) → boot fail-loud.
        if not (isinstance(self.stop_min_atr, (int, float))
                and math.isfinite(self.stop_min_atr) and self.stop_min_atr > 0):
            raise ValueError(
                f"stop_min_atr must be a finite number > 0, got {self.stop_min_atr!r}"
            )


@dataclass(frozen=True)
class SizingResult:
    """Outcome of a sizing request.  qty==0 means "do not enter" (RiskEngine will also
    INVALID_PROPOSAL-block a sub-1 qty); `reason` explains a zero or a cap."""

    qty: int
    stop_loss: float
    atr_mult_used: float
    per_share_risk: float
    risk_amount_krw: float
    notional_krw: float
    # 수량을 줄인 상한: "max_position" / "participation" / 둘 다면 "max_position+participation".
    # None = 어떤 상한도 안 물었다(1R 예산이 그대로 들어갔다).
    capped_by: str | None
    reason: str | None     # set when qty==0 (why no position), else None
    # S0D-D0(flow/13, 2026-07-03): 실제로 어느 기준으로 stop이 배치됐나 — cohort 측정축.
    # "atr_tier"(순수 tier ATR) / "atr_tier+floor"(support_floor lowering 발동) /
    # "structure"(구조 하단-버퍼 기반) / "scenario_stop"(shadow legacy 경로). additive·default
    # "atr_tier"(기존 생성자 무변경).
    stop_basis: str = "atr_tier"
    # 2026-09-06: 이 주문이 그 종목 ADV 에서 차지하는 비율(%) — clip **적용 후** 값. NaN = ADV 미가용
    # (생산자 부재·바 부족)이라 참여율 상한을 적용하지 못했다는 정직한 표시이며, 그때 수량은 구
    # 동작 그대로다(조용한 강등 금지). additive-default 라 기존 생성자는 무변경.
    participation_pct: float = math.nan

    @property
    def sizable(self) -> bool:
        return self.qty >= 1


class RiskSizer:
    def __init__(self, params: SizingParams | None = None) -> None:
        self._p = params or SizingParams()

    @property
    def params(self) -> SizingParams:
        """Read-only access to the sizing config (e.g. shadow ladder notional-cap reuse)."""
        return self._p

    def _atr_mult(self, tier: str) -> float:
        mult = self._p.atr_mult_by_tier.get(tier, self._p.atr_mult_fallback)
        # A non-positive or non-finite multiple would yield a zero/negative stop distance
        # (ZeroDivisionError at sizing, or a stop at/above entry).  Fall back to the V2 default.
        if not math.isfinite(mult) or mult <= 0:
            log.error(
                "risk_sizer_bad_atr_mult",
                extra={"tier": tier, "mult": mult, "fallback": self._p.atr_mult_fallback},
            )
            return self._p.atr_mult_fallback
        return mult

    def size_long(
        self,
        *,
        entry_price: float,
        atr: float,
        account_equity: float,
        tier: str = _DEFAULT_TIER,
        support_floor: float | None = None,
        risk_multiplier: float = 1.0,
        structure_stop: float | None = None,
        avg_daily_turnover_krw: float | None = None,
    ) -> SizingResult:
        """Compute (stop_loss, qty) for a long entry under a fixed krw risk budget.

        ``support_floor`` (지지 zone 하단 = zone_lo, L1 watcher가 운반): 주어지면 초기 stop을 zone
        하단 - 버퍼까지 LOWERING-ONLY로 내릴 수 있다(진짜 zone 이탈에서만 손절). per_share_risk는
        실제 stop 거리로 재계산되어 qty가 줄어 예산을 지킨다. None(기본·IMMEDIATE·breakout)이면
        순수 ATR stop = 기존 동작 byte-동일.

        ``structure_stop`` (S0D-D0, flow/13·2026-07-03): 전략별 구조 스톱 기준 레벨(예: ORB 레인지
        하단 orb_low). 주어지면 stop = 구조 - structure_buffer_atr*ATR (버퍼 0.4가 최소거리 보장자 —
        별도 ATR floor 는 FINDING-1 로 제거됨·2026-07-05 검수 docstring 정정). ``support_floor`` 와
        **상호배타**(둘 다 non-None = ValueError·설계 충돌: 호출부가 전략 stop_source 유무로 택일).

        ``avg_daily_turnover_krw`` (2026-09-06 유동성 참여율 상한): 그 종목의 N일 평균 거래대금
        (:func:`average_daily_turnover` 산출 — 세션 값은 공식 체결대금 우선·근사 폴백).
        주어지면 최종 수량을 ``max_participation_pct``% x ADV 로 **줄인다**(차단이 아니라 clip —
        기회는 살리고 체결 충격만 깎는다). None/비유한/<=0 = ADV 생산자 부재 → **기존 동작 그대로**
        이고 ``participation_pct`` 가 NaN 으로 남아 "적용 못 했다"가 결과에 보인다(조용한 강등 금지).
        결과의 ``participation_pct``·``capped_by`` 는 로그로만 끝나지 않고 진입 저널
        (``ENTRY_SNAPSHOT.feature_snapshot.entry_meta.liquidity``)과 deny 원장 ``features`` 로
        영속된다(L1-3 — 세션 감사 ``participation_cap_applied`` 의 입력)."""
        if structure_stop is not None and support_floor is not None:
            raise ValueError(
                "size_long: structure_stop and support_floor are mutually exclusive "
                "(caller picks one by strategy stop_source)"
            )
        atr_mult = self._atr_mult(tier)

        # --- boundary cases (architecture rule H: enumerate before computing) ---
        # NaN is unordered: every `<= 0` comparison is False, so a NaN from an upstream feed
        # gap would slip past a bare sign check and crash math.floor() later.  Reject non-finite
        # inputs up front (fold into invalid_inputs) so the sizing path is total.
        if (
            not math.isfinite(entry_price)
            or not math.isfinite(atr)
            or not math.isfinite(account_equity)
            or not math.isfinite(risk_multiplier)
            or entry_price <= 0
            or atr <= 0
            or account_equity <= 0
            or risk_multiplier <= 0
        ):
            return self._no_entry(atr_mult, "invalid_inputs")

        stop_distance = atr_mult * atr
        stop_loss = entry_price - stop_distance
        stop_basis = "atr_tier"
        # S0D-D0: 구조 스톱 경로(structure_stop 유효 시). stop = 구조 하단 - buffer*ATR.
        # ⚠️ buffer 자체가 최소거리 보장자: entry-stop = (entry-structure) + buffer*ATR >= buffer*ATR
        # (structure<entry 가드) → stop 은 항상 buffer*ATR 이상 진입가 아래(과타이트 방지). 별도 ATR
        # floor 는 buffer 와 잉여(safety-auditor FINDING-1 대수증명: buffer>=floor_mult 면 사문) →
        # 제거. 구조가 진입가에 근접하는 전략(D3 pullback)에서 별도 최소거리가 필요하면 그때 재도입
        # (원칙 D — 소비자 없는 기제 선제 배선 금지). 구조가 진입가 위/비유한/<=0 이면 무시 → tier ATR.
        if (
            structure_stop is not None
            and math.isfinite(structure_stop)
            and 0.0 < structure_stop < entry_price
        ):
            stop_loss = structure_stop - self._p.structure_buffer_atr * atr
            stop_basis = "structure"
            # P0-3 min-floor: 구조 스톱이 진입가에 초근접(눌림 앵커≈support 등)하면 (entry-stop) 이
            # 과도하게 타이트(whipsaw) → 최소거리 보장(구조 경로에만·tier 는 불요). W2-S5: 하한을 style
            # STR-3(단타 폐기): style split 제거 — 지평은 SWING/ACCUMULATE 뿐이라 하한은 1.0ATR 단일.
            min_stop_atr = self._p.stop_min_atr
            # W2-7(2026-09-06): 하한 규칙은 공용 커널이 소유한다(setup_geometry.apply_stop_atr_floor —
            # 스캐너 표시 stop[trade_plan._finish_plan]·US 계획과 **한 구현**). 연산 순서까지 동일해
            # 값은 byte-identical 이며, 세 곳이 따로 진화하던 창(표시-실행 파리티 붕괴)이 닫힌다.
            floored = apply_stop_atr_floor(
                entry=entry_price, stop=stop_loss, atr=atr, min_stop_atr=min_stop_atr,
            )
            if floored.widened:
                stop_loss = floored.stop
                stop_basis = "structure+floor"
        # 지지 zone stop floor(L2): support_floor(zone_lo)이 유효하면 stop을 zone 하단 - 버퍼까지
        # 내릴 수 있다(LOWERING-ONLY: ATR stop보다 깊을 때만 채택, 절대 위로 안 올림 = 진입 시점 초기
        # stop 선택일 뿐 "SL 올리기만" 위반 아님). support_floor가 비유한/<=0/>=entry면 무시 — zone이
        # 진입가 위면 지지가 아니다. 깊어진 stop은 아래 per_share_risk 재계산이 qty로 흡수.
        elif (
            support_floor is not None
            and math.isfinite(support_floor)
            and 0.0 < support_floor < entry_price
        ):
            floored = support_floor - self._p.zone_stop_buffer_atr * atr
            if floored < stop_loss:
                stop_loss = floored
                stop_basis = "atr_tier+floor"
        if stop_loss <= 0:
            # ATR(또는 zone floor)이 너무 깊어 stop이 0 이하 -- 유효한 long stop 불가.
            return self._no_entry(atr_mult, "stop_below_zero")

        # per_share_risk = 실제 stop 거리(entry - stop_loss). zone floor가 stop을 ATR 거리보다 깊게
        # 내리면 risk/share가 커지므로 qty가 줄어야 예산을 지킨다(이전엔 stop_distance로 굳어 zone-
        # floored 깊은 stop에서 qty 미축소 → 실위험 예산초과 = 적대검증·실측 확인 버그). support_floor
        # None이면 stop_loss = entry - stop_distance라 per_share_risk == stop_distance = 기존과 동일.
        per_share_risk = entry_price - stop_loss
        # P2(flow/13 S00): risk_multiplier = graded conviction 등급 배수(x context 체인, P3). 리스크
        # **예산에만** 곱한다 — stop 기하(stop_loss/per_share_risk)는 절대 불변(불변식·narrow-verify 대상).
        risk_amount = account_equity * self._p.risk_per_trade_pct / 100.0 * risk_multiplier
        raw_qty = math.floor(risk_amount / per_share_risk)
        if raw_qty < 1:
            return self._no_entry(
                atr_mult, "risk_budget_below_one_share", stop_loss=stop_loss,
                per_share_risk=per_share_risk, risk_amount=risk_amount,
            )

        # --- notional cap: never let a single position exceed max_position_pct of equity ---
        max_notional = account_equity * self._p.max_position_pct / 100.0
        capped_by: str | None = None
        qty = raw_qty
        if qty * entry_price > max_notional:
            qty = math.floor(max_notional / entry_price)
            capped_by = "max_position"
            if qty < 1:
                return self._no_entry(
                    atr_mult, "notional_cap_below_one_share", stop_loss=stop_loss,
                    per_share_risk=per_share_risk, risk_amount=risk_amount,
                )

        # --- participation cap: 주문이 그 종목 하루 거래대금을 과점하지 않게 수량을 줄인다 ---
        # 순서가 중요하다: notional cap 뒤에 둔다(둘 다 축소만 하므로 결과는 min() 이고, 이 순서면
        # 참여율 스탬프가 **최종 수량 기준**이 된다). ADV 부재는 clip 미적용 + NaN 스탬프.
        participation_pct = math.nan
        if avg_daily_turnover_krw is not None and (
            math.isfinite(avg_daily_turnover_krw) and avg_daily_turnover_krw > 0.0
        ):
            liq = compute_liquidity_cap(
                qty * entry_price,
                avg_daily_turnover_krw,
                max_participation_pct=self._p.max_participation_pct,
            )
            if liq.capped_notional_krw < qty * entry_price:
                qty = math.floor(liq.capped_notional_krw / entry_price)
                # 두 상한이 동시에 물면 **둘 다** 남긴다(덮어쓰면 사후에 "명목 상한은 안 물었다"로
                # 오독된다 — 사다리 계획 스탬프 tranche_plan.CAP_* 와 같은 어휘).
                capped_by = "max_position+participation" if capped_by else "participation"
                if qty < 1:
                    # 1주조차 참여율 상한을 넘는다 = 우리 최소 단위가 그 종목 유동성을 과점한다.
                    # 무진입(기존 notional cap 규약 동형) — 상한을 몰래 넘기지 않는다.
                    return self._no_entry(
                        atr_mult, "participation_cap_below_one_share", stop_loss=stop_loss,
                        per_share_risk=per_share_risk, risk_amount=risk_amount,
                    )
            participation_pct = qty * entry_price / avg_daily_turnover_krw * 100.0

        notional = qty * entry_price
        log.info(
            "risk_sizer_sized",
            extra={
                "tier": tier,
                "atr_mult": atr_mult,
                "entry_price": entry_price,
                "stop_loss": stop_loss,
                "per_share_risk": per_share_risk,
                "qty": qty,
                "risk_amount_krw": risk_amount,
                "notional_krw": notional,
                "capped_by": capped_by,
                "stop_basis": stop_basis,
                "adv_krw": avg_daily_turnover_krw,
                "participation_pct": participation_pct,
            },
        )
        return SizingResult(
            qty=qty,
            stop_loss=stop_loss,
            atr_mult_used=atr_mult,
            per_share_risk=per_share_risk,
            risk_amount_krw=risk_amount,
            notional_krw=notional,
            capped_by=capped_by,
            reason=None,
            stop_basis=stop_basis,
            participation_pct=participation_pct,
        )

    def _no_entry(
        self,
        atr_mult: float,
        reason: str,
        *,
        stop_loss: float = 0.0,
        per_share_risk: float = 0.0,
        risk_amount: float = 0.0,
    ) -> SizingResult:
        log.info("risk_sizer_no_entry", extra={"reason": reason, "atr_mult": atr_mult})
        return SizingResult(
            qty=0,
            stop_loss=stop_loss,
            atr_mult_used=atr_mult,
            per_share_risk=per_share_risk,
            risk_amount_krw=risk_amount,
            notional_krw=0.0,
            capped_by=None,
            reason=reason,
        )


# ADV(참여율 상한 분모)의 계보 어휘 — 세션마다 어느 축을 썼는지가 값과 함께 남는다.
ADV_BASIS_OFFICIAL = "official"       # 전 세션 공식 체결대금(KRX ACC_TRDVAL)
ADV_BASIS_MIXED = "mixed"             # 일부 세션만 공식, 나머지는 종가x거래량 근사
ADV_BASIS_PROXY = "proxy"             # 전 세션 근사(공식 원장 부재)
ADV_BASIS_UNAVAILABLE = "unavailable"  # 값 자체가 NaN(표본 부족·비유한) — 상한 미적용


@dataclass(frozen=True)
class AdvEstimate:
    """N일 평균 거래대금 + 그 계보. ``value_krw`` NaN = 미가용(0 으로 강등 금지)."""

    value_krw: float
    basis: str
    official_days: int = 0
    proxy_days: int = 0

    def __post_init__(self) -> None:
        if self.basis not in (
            ADV_BASIS_OFFICIAL, ADV_BASIS_MIXED, ADV_BASIS_PROXY, ADV_BASIS_UNAVAILABLE
        ):
            raise ValueError(f"unknown adv basis: {self.basis!r}")


def average_daily_turnover(
    bars, window: int = 20, *, official_lookup=None
) -> AdvEstimate:
    """완료 일봉 → **N일 평균 거래대금 + 계보**. 표본 부족·비유한이면 NaN(0 으로 강등 금지).

    ``bars`` = ``.date``/``.close``/``.volume`` 을 가진 완료 일봉 시퀀스(오름차순 · 예:
    ``IndicatorFeed.get_completed_bars`` — ATR 과 **같은 캐시 baseline** 이라 추가 조회 0).

    **분모의 조정기준(2026-09-07 L1-2)**: 세션 값은 ①있으면 그 세션의 **공식 체결대금**
    (KRX ``ACC_TRDVAL`` · ``official_lookup(date) -> float``, per-date 캐시 원장 판독)
    ②없으면 종가x거래량 근사다. 근사만 쓰면 액면분할·병합 창에서 **수정주가 close x 원시 volume**
    이 곱해져 분모가 배수만큼 왜곡된다(일봉 캐시의 bars 는 원주가 계약이나 feed 경로에 따라
    수정주가가 섞일 수 있고, 그 혼합이 바로 이 곱을 깨뜨린다). 공식값은 그 세션에 실제로 오간
    금액이라 조정기준과 무관하다. 계보는 :class:`AdvEstimate` 에 남는다(공식/혼합/근사).

    look-ahead 0: 조회 날짜는 **입력 봉의 date 뿐**이다 — 완료봉 시퀀스 밖의 세션(결정 시점
    이후·미완료 당일)은 어떤 경로로도 읽지 않는다.

    창(window)보다 봉이 적으면 있는 만큼 쓰지 않고 **NaN** 이다 — 표본이 3일뿐인 신규 상장의
    '평균'은 평균이 아니고, 그 값으로 참여율을 계산하면 상한이 근거 없는 숫자가 된다.
    """
    if window < 1:
        return AdvEstimate(math.nan, ADV_BASIS_UNAVAILABLE)
    recent = list(bars)[-window:]
    if len(recent) < window:
        return AdvEstimate(math.nan, ADV_BASIS_UNAVAILABLE)
    total = 0.0
    official_days = 0
    proxy_days = 0
    for bar in recent:
        close, volume = getattr(bar, "close", math.nan), getattr(bar, "volume", math.nan)
        if not (isinstance(close, (int, float)) and math.isfinite(close) and close > 0):
            return AdvEstimate(math.nan, ADV_BASIS_UNAVAILABLE)
        if not (isinstance(volume, (int, float)) and math.isfinite(volume) and volume >= 0):
            return AdvEstimate(math.nan, ADV_BASIS_UNAVAILABLE)
        official = math.nan
        if official_lookup is not None:
            date = getattr(bar, "date", None)
            if isinstance(date, str) and date:
                official = _to_float_or_nan(official_lookup(date))
        if math.isfinite(official) and official > 0.0:
            total += official
            official_days += 1
        else:
            total += float(close) * float(volume)
            proxy_days += 1
    avg = total / len(recent)
    if not (math.isfinite(avg) and avg > 0.0):
        return AdvEstimate(math.nan, ADV_BASIS_UNAVAILABLE)
    if official_days and not proxy_days:
        basis = ADV_BASIS_OFFICIAL
    elif official_days:
        basis = ADV_BASIS_MIXED
    else:
        basis = ADV_BASIS_PROXY
    return AdvEstimate(avg, basis, official_days=official_days, proxy_days=proxy_days)


def _to_float_or_nan(value) -> float:
    """조회 결과 → float(비수치·None·비유한은 NaN — 결손을 0 으로 강등하지 않는다)."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return math.nan
    return float(value) if math.isfinite(value) else math.nan


def load_sizing_params(settings) -> SizingParams:
    """SIZING_*·STOP_BUFFER_ATR·STOP_MIN_ATR* env → SizingParams.

    O-7(2026-07-19) SAME-env 공유 로더 — 구 order/observe main 이 같은 빌드를 두 벌 인라인해
    키/기본값 드리프트 표면이었다. 파싱은 이 함수가 유일 지점(load_conviction_params 동형 패턴).
    """
    d = SizingParams()
    return SizingParams(
        risk_per_trade_pct=settings.get_float("SIZING_RISK_PER_TRADE_PCT", d.risk_per_trade_pct),
        max_position_pct=settings.get_float("SIZING_MAX_POSITION_PCT", d.max_position_pct),
        atr_mult_fallback=settings.get_float("SIZING_ATR_MULT_FALLBACK", d.atr_mult_fallback),
        zone_stop_buffer_atr=settings.get_float("SIZING_ZONE_STOP_BUFFER_ATR", d.zone_stop_buffer_atr),
        # S0D-D0/P0-2: 구조 스톱 버퍼 — ladder 와 SAME env(STOP_BUFFER_ATR) 단일소스.
        structure_buffer_atr=settings.get_float("STOP_BUFFER_ATR", d.structure_buffer_atr),
        stop_min_atr=settings.get_float("STOP_MIN_ATR", d.stop_min_atr),
        # 유동성 참여율 상한(%) — 유니버스 하한 재교정(KR_LIQUIDITY_*)의 짝. 같은 KR_ 네임스페이스.
        max_participation_pct=settings.get_float(
            "KR_MAX_PARTICIPATION_PCT", d.max_participation_pct
        ),
    )


# ======================================================================================
# STR-14 — 단일 최종배수 함수 (`STRATEGY.md` §5-3)
# ======================================================================================
# 사이징 곱수가 여러 모듈에 흩어져 있으면 "문서 곱수 4종(rr·market_band·dd·streak)이 코드에
# 없다"는 드리프트가 생긴다(codex 계획 감사 S0). 곱셈은 이 파일의 ``final_size_multiplier`` 한
# 곳에서만 일어난다. **현행 호출자는 2곳**(``app.runtime.order_loop`` 라이브 진입 ·
# ``app.runtime.observe_loop`` shadow 진입)이고 둘 다 결과를 ``size_long(risk_multiplier=...)`` 로
# 넘긴다 — 피라미딩·ACCUMULATE 트랜치는 아직 이 함수를 경유하지 않는다(배선 전 과대주장 금지). 등급 배수(A/B/C) 자체는 셋업 질 판정이라
# 상위 레이어(entry.conviction)가 소유하고, 여기에는 **이미 산출된 배수 값**만 들어온다
# (기저 레이어 = 상위 레이어 import 0).
_SIZE_MULT_NEUTRAL = 1.0


@dataclass(frozen=True)
class SizeMultParams:
    """최종배수 체인 파라미터 (전부 env 노출 · prior · shadow 조정 대상).

앞 4축(vol·regime·overheat·clamp)은 구 ``entry.conviction.ContextMultParams`` 체인에서 값
    그대로 이관됐고(그 체인은 STR-3 정리에서 삭제 — 곱셈 지점은 이 파일 하나다), 뒤 4축은
    `STRATEGY.md` 가 선언만 하고 코드에 없던 곱수다:
      · rr          §5-1 "RR 1.5~3.0 구간 0.5x, >=3.0 1.0x" (<1.5 절대 floor 차단은 RiskEngine 소관)
      · market_band §1 "KR:US 밴드(55~85%) 이탈은 신규 진입 사이징 곱수 0.5 로만 교정"
      · drawdown    §8 "누적 DD 8% 초과 -> 신규 진입 사이징 0.5x"(차단 아님)
      · streak      §8 "5연패 -> 다음 진입 0.5x"
    """

    vol_target_annual_pct: float = 12.0
    vol_mult_lo: float = 1.0  # 대표님 2026-10-05: 변동성은 축소 사유가 아니다 (Rust 와 같은 값)
    vol_mult_hi: float = 1.5
    regime_mult_bear_breakout: float = 0.6
    regime_mult_sideways_breakout: float = 0.8
    regime_mult_bear_other: float = 0.8
    regime_mult_sideways_other: float = 0.9
    rsi_overheat_start: float = 70.0
    rsi_overheat_full: float = 85.0
    overheat_mult_floor: float = 0.6
    # §5-1 RR 곱수 — [rr_band_lo, rr_band_hi) 구간은 rr_mult_band, 그 이상은 중립 1.0.
    rr_band_lo: float = 1.5
    rr_band_hi: float = 3.0
    rr_mult_band: float = 0.5
    # §1 KR:US 배분 밴드 이탈 곱수(밴드 안/미상 = 1.0).
    market_band_mult: float = 0.5
    # §8 누적 DD 곱수 — drawdown_trigger_pct 초과 시 적용(고점 대비 % · 양수 규약).
    drawdown_trigger_pct: float = 8.0
    drawdown_mult: float = 0.5
    # §8 연속 손실 곱수 — loss_streak_trigger 이상 연패 시 적용.
    loss_streak_trigger: int = 5
    loss_streak_mult: float = 0.5
    chain_clamp_lo: float = 0.25
    chain_clamp_hi: float = 2.0

    def __post_init__(self) -> None:
        for name, val in (
            ("vol_target_annual_pct", self.vol_target_annual_pct),
            ("vol_mult_lo", self.vol_mult_lo), ("vol_mult_hi", self.vol_mult_hi),
            ("regime_mult_bear_breakout", self.regime_mult_bear_breakout),
            ("regime_mult_sideways_breakout", self.regime_mult_sideways_breakout),
            ("regime_mult_bear_other", self.regime_mult_bear_other),
            ("regime_mult_sideways_other", self.regime_mult_sideways_other),
            ("rsi_overheat_start", self.rsi_overheat_start),
            ("rsi_overheat_full", self.rsi_overheat_full),
            ("overheat_mult_floor", self.overheat_mult_floor),
            ("rr_band_lo", self.rr_band_lo), ("rr_band_hi", self.rr_band_hi),
            ("rr_mult_band", self.rr_mult_band),
            ("market_band_mult", self.market_band_mult),
            ("drawdown_trigger_pct", self.drawdown_trigger_pct),
            ("drawdown_mult", self.drawdown_mult),
            ("loss_streak_mult", self.loss_streak_mult),
            ("chain_clamp_lo", self.chain_clamp_lo), ("chain_clamp_hi", self.chain_clamp_hi),
        ):
            if not (math.isfinite(val) and val > 0):
                raise ValueError(f"SizeMultParams.{name} must be finite > 0, got {val!r}")
        if self.vol_mult_lo > self.vol_mult_hi or self.chain_clamp_lo > self.chain_clamp_hi:
            raise ValueError("SizeMultParams clamp bounds inverted")
        if not (self.rsi_overheat_start < self.rsi_overheat_full):
            raise ValueError("rsi_overheat_start must be < rsi_overheat_full")
        if not (0.0 < self.overheat_mult_floor <= 1.0):
            raise ValueError("overheat_mult_floor must be in (0, 1]")
        # 레짐 감쇠는 0.5 밑으로 못 내려간다(하드 게이트化 금지·전 레짐 표본 보존·research 04 하한).
        for name, val in (
            ("regime_mult_bear_breakout", self.regime_mult_bear_breakout),
            ("regime_mult_sideways_breakout", self.regime_mult_sideways_breakout),
        ):
            if val < 0.5 - 1e-9:
                raise ValueError(f"{name} must be >= 0.5 (soft-only floor)")
        if not (self.rr_band_lo < self.rr_band_hi):
            raise ValueError("rr_band_lo must be < rr_band_hi")
        # 소프트 곱수는 (0, 1] — 0 은 하드 차단(A계열 게이트 소관)이고 > 1 은 "벌점이 증액"이라 모순.
        for name, val in (
            ("rr_mult_band", self.rr_mult_band),
            ("market_band_mult", self.market_band_mult),
            ("drawdown_mult", self.drawdown_mult),
            ("loss_streak_mult", self.loss_streak_mult),
        ):
            if not (0.0 < val <= 1.0):
                raise ValueError(f"SizeMultParams.{name} must be in (0, 1], got {val!r}")
        if (
            type(self.loss_streak_trigger) is bool
            or not isinstance(self.loss_streak_trigger, int)
            or self.loss_streak_trigger < 1
        ):
            raise ValueError(
                f"loss_streak_trigger must be an int >= 1, got {self.loss_streak_trigger!r}"
            )


@dataclass(frozen=True)
class SizeMultInputs:
    """최종배수 입력 8축. 전부 caller-computed — 이 함수는 fetch 하지 않는다.

    None/미상 = 1.0(중립·honest-absent). 부재를 벌점으로 날조하지 않는다.
    """

    #: 등급 배수(A 1.5 / B 1.0 / C 0.5 — ``entry.conviction.ConvictionGrade.risk_multiplier``).
    #: None = 등급 미산출(부재) → 1.0 중립. **불량값**(NaN/0/음수)은 부재와 다르다 — 산출은 됐는데
    #: 깨진 것이므로 중립으로 강등하지 않고 체인 하한(``chain_clamp_lo``)으로 축소 + 경고한다.
    grade_mult: float | None = None
    #: ``StrategySpec.archetype``(BREAKOUT/RECLAIM/PULLBACK). None = 미등록 playbook -> 레짐 감쇠 없음.
    archetype: str | None = None
    #: 시장 레짐 상태(bull/sideways/bear). None = 미분류(264봉 미충족) -> 1.0.
    regime_state: str | None = None
    #: 실현 연변동성(%). None/<=0 = vol-targeting 미적용.
    realized_vol_annual_pct: float | None = None
    #: 진입 틱 Wilder RSI. None = 피드 미배선.
    rsi_14: float | None = None
    #: 계획 R:R(목표/스톱 좌표 기반). None = 목표 미산출(트레일 모드) -> 1.0.
    rr_ratio: float | None = None
    #: KR:US 배분 밴드 안인가. None = 산출 생산자 미배선(STR-2) -> 1.0.
    market_band_ok: bool | None = None
    #: 고점 대비 누적 DD(%, 양수 규약). None = equity 미소싱 -> 1.0.
    cumulative_drawdown_pct: float | None = None
    #: 직전 연속 손실 청산 수. None = 생산자 미배선 -> 1.0.
    loss_streak: int | None = None


def _pos_finite(x: float | None) -> bool:
    return (
        x is not None and isinstance(x, (int, float)) and not isinstance(x, bool)
        and math.isfinite(x) and x > 0
    )


def final_size_multiplier(
    inputs: SizeMultInputs,
    *,
    params: SizeMultParams | None = None,
) -> tuple[float, dict[str, float]]:
    """8축 곱수 체인 -> ``(final_multiplier, breakdown)``. 사이징 곱셈의 유일 지점.

    ``final = clamp(grade x vol x regime x overheat x rr x market_band x dd x streak, lo, hi)``
    (`STRATEGY.md` §5-3). 곱수는 0 이 될 수 없다 — 하드 차단은 A계열 게이트(RiskEngine)만 한다.

    ``breakdown`` 은 축별 분해 + ``raw_multiplier``(clamp 전) + ``final_multiplier``. 진입 원장
    (``EntryEvalRow.context_mults``·``entry_meta``)에 그대로 각인돼 "왜 이 크기로 들어갔나"가
    사후 측정 가능하다.
    """
    p = params or SizeMultParams()

    # 등급 축: 부재(None) 와 불량(NaN/0/음수)을 분리한다. 구 코드는 둘 다 1.0 으로 강등해, 깨진
    # conviction 이 "정상 등급 B"와 **구별 불가**한 크기로 발주됐다(원칙 D — 손상을 정상으로 강등 금지).
    if inputs.grade_mult is None:
        grade_mult = _SIZE_MULT_NEUTRAL
    elif _pos_finite(inputs.grade_mult):
        grade_mult = float(inputs.grade_mult)
    else:
        grade_mult = p.chain_clamp_lo
        log.warning(
            "size_mult_grade_invalid",
            extra={"grade_mult": repr(inputs.grade_mult), "applied": grade_mult},
        )

    vol_mult = _SIZE_MULT_NEUTRAL
    if _pos_finite(inputs.realized_vol_annual_pct):
        vol_mult = min(
            max(p.vol_target_annual_pct / float(inputs.realized_vol_annual_pct), p.vol_mult_lo),
            p.vol_mult_hi,
        )

    # 레짐 축은 여기 한 곳만(등급 축과 이중계상 금지). archetype 미상 = 1.0(감쇠 날조 금지).
    regime_mult = _SIZE_MULT_NEUTRAL
    if inputs.archetype == "BREAKOUT":
        if inputs.regime_state == "bear":
            regime_mult = p.regime_mult_bear_breakout
        elif inputs.regime_state == "sideways":
            regime_mult = p.regime_mult_sideways_breakout
    elif inputs.archetype is not None:
        if inputs.regime_state == "bear":
            regime_mult = p.regime_mult_bear_other
        elif inputs.regime_state == "sideways":
            regime_mult = p.regime_mult_sideways_other

    # RSI 과열: <=start 1.0 · >=full floor · 사이 선형(위치 추격 grade 축과 다른 측정 = 모멘텀 과열).
    overheat_mult = _SIZE_MULT_NEUTRAL
    rsi = inputs.rsi_14
    if rsi is not None and math.isfinite(rsi) and rsi > p.rsi_overheat_start:
        frac = min((rsi - p.rsi_overheat_start) / (p.rsi_overheat_full - p.rsi_overheat_start), 1.0)
        overheat_mult = 1.0 - frac * (1.0 - p.overheat_mult_floor)

    # §5-1 RR 곱수 — [lo, hi) = 감쇠, >= hi = 중립. < lo 는 RiskEngine 절대 floor 가 차단하므로
    # 여기서 더 깎지 않는다(이중 처벌 금지).
    rr_mult = _SIZE_MULT_NEUTRAL
    rr = inputs.rr_ratio
    if rr is not None and math.isfinite(rr) and p.rr_band_lo <= rr < p.rr_band_hi:
        rr_mult = p.rr_mult_band

    # §1 KR:US 배분 밴드 — False(이탈)일 때만 감쇠. None = 생산자 미배선 -> 중립.
    market_band_mult = p.market_band_mult if inputs.market_band_ok is False else _SIZE_MULT_NEUTRAL

    # §8 누적 DD — 임계 **도달** 시 감쇠(차단 아님). 경계는 ``portfolio_gates.
    # cumulative_drawdown_breached``(``>=``)와 같다: 정확히 8.00% 에서 경고·회고 의제는 나는데
    # 사이즈만 1.0× 로 남으면 §8 이 한 숫자로 말하는 규칙이 두 숫자가 된다(safety-audit S3-2).
    drawdown_mult = _SIZE_MULT_NEUTRAL
    dd = inputs.cumulative_drawdown_pct
    # (``stockbot.risk.portfolio_gates`` 를 import 하지는 않는다 — shared 는 상위 레이어 비의존.
    #  경계 부등호만 같은 값을 쓴다.)
    if dd is not None and math.isfinite(dd) and dd >= p.drawdown_trigger_pct:
        drawdown_mult = p.drawdown_mult

    # §8 연속 손실.
    streak_mult = _SIZE_MULT_NEUTRAL
    streak = inputs.loss_streak
    if isinstance(streak, int) and not isinstance(streak, bool) and streak >= p.loss_streak_trigger:
        streak_mult = p.loss_streak_mult

    raw = (
        grade_mult * vol_mult * regime_mult * overheat_mult
        * rr_mult * market_band_mult * drawdown_mult * streak_mult
    )
    final = min(max(raw, p.chain_clamp_lo), p.chain_clamp_hi)
    breakdown = {
        "grade_mult": grade_mult,
        "vol_mult": vol_mult,
        "regime_mult": regime_mult,
        "overheat_mult": overheat_mult,
        "rr_mult": rr_mult,
        "market_band_mult": market_band_mult,
        "drawdown_mult": drawdown_mult,
        "streak_mult": streak_mult,
        "raw_multiplier": raw,
        "final_multiplier": final,
    }
    return final, breakdown


def plan_rr_ratio(
    entry: float | None, stop: float | None, target: float | None
) -> float | None:
    """계획 좌표(시나리오 진입/스톱/목표) -> gross R:R. 좌표 결손/비유한/역전 = None(날조 금지).

    사이징 전에 알 수 있는 유일한 R:R 이라 ``SizeMultInputs.rr_ratio`` 의 생산자다(사이저 stop 은
    사이징 결과라 순환). RiskEngine 의 ``rr_too_low`` 는 체결 좌표 기준 하드 게이트로 별개.
    """
    if not (_pos_finite(entry) and _pos_finite(stop) and _pos_finite(target)):
        return None
    risk = float(entry) - float(stop)
    if risk <= 0:
        return None
    reward = float(target) - float(entry)
    if reward <= 0:
        return None
    return reward / risk


def load_size_mult_params(settings) -> SizeMultParams:
    """env -> SizeMultParams. 앞 4축은 구 ``load_context_mult_params`` 와 같은 키(운영 env 무변경)."""
    d = SizeMultParams()
    return SizeMultParams(
        vol_target_annual_pct=settings.get_float("VOL_TARGET_ANNUAL_PCT", d.vol_target_annual_pct),
        vol_mult_lo=settings.get_float("VOL_MULT_LO", d.vol_mult_lo),
        vol_mult_hi=settings.get_float("VOL_MULT_HI", d.vol_mult_hi),
        regime_mult_bear_breakout=settings.get_float(
            "REGIME_MULT_BEAR_BREAKOUT", d.regime_mult_bear_breakout
        ),
        regime_mult_sideways_breakout=settings.get_float(
            "REGIME_MULT_SIDEWAYS_BREAKOUT", d.regime_mult_sideways_breakout
        ),
        regime_mult_bear_other=settings.get_float(
            "REGIME_MULT_BEAR_OTHER", d.regime_mult_bear_other
        ),
        regime_mult_sideways_other=settings.get_float(
            "REGIME_MULT_SIDEWAYS_OTHER", d.regime_mult_sideways_other
        ),
        rsi_overheat_start=settings.get_float("RSI_OVERHEAT_START", d.rsi_overheat_start),
        rsi_overheat_full=settings.get_float("RSI_OVERHEAT_FULL", d.rsi_overheat_full),
        overheat_mult_floor=settings.get_float("OVERHEAT_MULT_FLOOR", d.overheat_mult_floor),
        rr_band_lo=settings.get_float("RR_SIZE_MULT_BAND_LO", d.rr_band_lo),
        rr_band_hi=settings.get_float("RR_SIZE_MULT_BAND_HI", d.rr_band_hi),
        rr_mult_band=settings.get_float("RR_SIZE_MULT", d.rr_mult_band),
        market_band_mult=settings.get_float("MARKET_BAND_SIZE_MULT", d.market_band_mult),
        drawdown_trigger_pct=settings.get_float(
            "DRAWDOWN_SIZE_MULT_TRIGGER_PCT", d.drawdown_trigger_pct
        ),
        drawdown_mult=settings.get_float("DRAWDOWN_SIZE_MULT", d.drawdown_mult),
        loss_streak_trigger=settings.get_int(
            "LOSS_STREAK_SIZE_MULT_TRIGGER", d.loss_streak_trigger
        ),
        loss_streak_mult=settings.get_float("LOSS_STREAK_SIZE_MULT", d.loss_streak_mult),
        chain_clamp_lo=settings.get_float("SIZING_MULT_CLAMP_LO", d.chain_clamp_lo),
        chain_clamp_hi=settings.get_float("SIZING_MULT_CLAMP_HI", d.chain_clamp_hi),
    )
