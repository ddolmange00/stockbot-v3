"""Trade journal substrate — closed-trade record + event ledger (flow/10, pure·trade-inert).

수익 학습 루프(flow 19 청산 → attribution → 04 랭킹 환류)의 스키마 레이어. 현 청산 경로
(``order_loop._apply_exit_fills``)는 gross ``realized_krw``만 남기고 exit_reason 라벨·MFE/MAE
경로·비용 6분해·진입 feature snapshot을 버린다 — 이 모듈은 그것을 한 행으로 봉인하는 **컨테이너**다.

설계(원칙 A/G, research/exit_attribution.md·trade_journal_standard.md 종합):
  - **look-ahead 구조 분리**: :class:`EntrySnapshot`(진입 시점에 아는 것만 동결) vs
    :class:`ClosedOutcome`(청산 후에만 아는 것 — exit_reason·MFE/MAE·realized). 한 dataclass에 섞으면
    feature_snapshot에 미래값이 새어 거짓 edge. V3 ``TradeAttribution``의 features/excursions 분리 계승.
  - **per-leg exit_reason**: TP1/TP2 scale-out은 trade-level로 뭉개지 말고 ``exit_tier``로 leg 보존.
  - **MFE/MAE·6-way IS 재사용**: :class:`Excursions`·:class:`PnlAttribution`(engine/shared/quant/trade_attribution)
    을 필드로 가짐(contracts → quant 단방향, 순환 없음). IS 분해 계산은 slice 3, 여기는 보관만.
  - **None = 산출 불가 정직**(날조 금지). open trade는 ``status=OPEN``으로 명시(cohort 제외).

라이브 미배선: 이 모듈은 contracts(컨테이너)만 — order_loop/v3_trader/v3_discord 무접촉(byte-identity).
sink 배선(order_loop 청산 경로 → JSONL)은 slice 5(별도, attended). 단일 writer = order_loop 프로세스.
"""

from __future__ import annotations

import dataclasses
import hashlib
import json
import math
from collections.abc import Mapping
from dataclasses import dataclass, field
from enum import Enum, StrEnum

from stockbot.shared.quant.trade_attribution import Excursions, PnlAttribution

# --------------------------------------------------------------------------------------------------
# Enums
# --------------------------------------------------------------------------------------------------


class TradeSide(StrEnum):
    """V3 long-only. SHORT는 예약하지 않는다(현 order-path가 long 기준 가드)."""

    LONG = "LONG"


class Market(StrEnum):
    KOSPI = "KOSPI"
    KOSDAQ = "KOSDAQ"
    # US markets (us_flow 미장 독립 시스템). additive — 기존 KR 직렬화/파싱 무영향(미지 값은 여전히
    # _parse_enum → UNKNOWN 폴백). 값 문자열 = 거래소 코드 대문자 동형.
    NASDAQ = "NASDAQ"
    NYSE = "NYSE"
    AMEX = "AMEX"
    UNKNOWN = "UNKNOWN"  # 미매핑 — 날조 금지(원칙 A)


class TradeStatus(StrEnum):
    OPEN = "OPEN"      # 미청산 — cohort 통계 제외(round-trip 오염 차단, research §7-2)
    CLOSED = "CLOSED"


class ExitReason(StrEnum):
    """청산 사유 (research §1 taxonomy). "체결 후 가격 모양"이 아니라 "청산 주문을 만든 원인".

    per exit-leg 기준 정확히 하나(mutually-exclusive). V3 ``position_manager.py`` 실 reason 문자열
    (stop_hit/TP1/TP2/trail/data_unreliable_hold/…)의 enum 매핑 함수는 slice 5(라이브 배선) 시
    실코드 grep 후 verbatim 작성(추정 금지). ``stop_hit`` 하나가 보호/트레일 stop을 혼재하므로
    ``current_stop == initial_stop``(보호) vs ``> initial_stop``(트레일)로 분리(Position 모델에 두
    필드 이미 존재 → 추가 데이터 없이 분류).
    """

    PROTECTIVE_STOP_HIT = "PROTECTIVE_STOP_HIT"        # 보호 stop(current==initial) 발화
    TRAILING_STOP_HIT = "TRAILING_STOP_HIT"            # 트레일 stop(RUNNER trail_stop raise) 발화
    BREAKEVEN_STOP_HIT = "BREAKEVEN_STOP_HIT"          # 선제 breakeven arm(INITIAL_RISK, pre-TP1 giveback) stop 발화
    TAKE_PROFIT = "TAKE_PROFIT"                        # 사전 target/R 도달(exit_tier로 leg 구분)
    TIME_STOP = "TIME_STOP"                            # max bars/days 초과·MFE 미달 dead money(M-7 time-stop)
    # STR-16 보유 상한(거래일) 초과. ``TIME_STOP`` 과 **별 사유**다 — time-stop 은 "한 번도 안 움직였다"
    # (정체 ∧ MFE 미달 조건부)이고 이쪽은 "SWING 지평이 만료됐다"(무조건 달력 상한)로, 두 축을 한
    # 어휘로 접으면 코호트에서 구분이 불가능해진다(``position/time_stop.py`` 모듈 선언과 정합).
    HOLDING_LIMIT = "HOLDING_LIMIT"
    GIVEBACK_EXIT = "GIVEBACK_EXIT"                    # MFE 도달 후 고점 대비 반납률 초과 이익보호 청산(M-3)
    PARTIAL_RISK_CUT = "PARTIAL_RISK_CUT"              # S0D M-9: 미실현 손실 중 스탑 침투 → 수량 축소(리스크 예산 고정·부분 청산)
    SIGNAL_INVALIDATION = "SIGNAL_INVALIDATION"        # thesis 무효화(flow/09 invalidation 연계)
    # STR-19: 역신호 청산(`position_manager` branch 3.42 reason="reverse_signal" — 구조 붕괴 ∧ 다축
    # EXIT lean ∧ 패자). 구 매핑엔 이 행이 없어 실발화 청산이 전부 ``UNKNOWN_RECONCILED_EXIT`` 로
    # 새고 alpha cohort 에서도 제외됐다(사유 미기록 결함). 셋업 신호에서 나온 청산이라 제외 목록엔
    # 넣지 않는다(SIGNAL_INVALIDATION 과 같은 축).
    REVERSE_SIGNAL = "REVERSE_SIGNAL"
    ANTICIPATORY_STOP = "ANTICIPATORY_STOP"            # S0D-D1: 구조(지지) 확정 붕괴 → 스톱 前 선제청산
    CLOSE_CONFIRM_BREAK = "CLOSE_CONFIRM_BREAK"        # S0D M-8: 구조(지지) 세션 마감 확정가 이탈 → 전량 청산(override)
    NEWS_INVALIDATION = "NEWS_INVALIDATION"            # S0D M-6: 보유 중 DART 악재공시 → 즉시 전량 청산(override)
    SESSION_FORCED_FLAT = "SESSION_FORCED_FLAT"        # 구 원장 판독 전용(STR-3 로 생산자 삭제)
    RISK_GOVERNOR_FLATTEN = "RISK_GOVERNOR_FLATTEN"    # kill-switch/daily-loss/gross cap/DD breaker
    DATA_STALE_FORCED_EXIT = "DATA_STALE_FORCED_EXIT"  # quote/bar age > threshold
    # OWN-9(대표님 승인 2026-09-16): 자본 기준(분모) 전환 정리 청산. 구 기준으로 사이징된 보유는
    # 새 분모의 gross 캡을 통째로 먹어 신규 진입을 전면 정지시키므로 **셋업 판단과 무관하게**
    # 한 번 비운다. ``RISK_GOVERNOR_FLATTEN``(계좌 보호 트립)과 별 사유다 — 저것은 손실·노출
    # 임계 발화이고 이쪽은 회계 정의 변경이라, 한 어휘로 접으면 코호트에서 구분이 불가능해진다.
    NAV_BASIS_MIGRATION = "NAV_BASIS_MIGRATION"
    MANUAL_OVERRIDE = "MANUAL_OVERRIDE"                # 사람 명령 — 모델 성과 오염
    UNKNOWN_RECONCILED_EXIT = "UNKNOWN_RECONCILED_EXIT"  # broker 잔고 변동 + 신뢰가능 intent 없음
    EVICTED_NO_STRATEGY = "EVICTED_NO_STRATEGY"        # R4-orphan: 관리 정책 부재(strategy_id=None) leg 강제 evict


class ExitTier(StrEnum):
    TP1 = "TP1"
    TP2 = "TP2"
    FINAL = "FINAL"  # 최종 청산 leg(잔량 전량)
    NONE = "NONE"    # 단일 청산(분할 아님)


class RMultipleBasis(StrEnum):
    """청산 R-multiple 분모의 의미.

    통화는 ``EntrySnapshot.market`` 문맥을 따른다(KR=KRW, US=USD). 구 원장은 이 필드가 없어
    ``None``으로 복원되며, 그 레코드의 기존 ``realized_r_multiple`` 값은 변경하지 않는다.
    """

    REALIZED_ENTRY_MINUS_INITIAL_STOP = "REALIZED_ENTRY_MINUS_INITIAL_STOP"
    PLAN_ENTRY_SNAPSHOT = "PLAN_ENTRY_SNAPSHOT"


class TradeEventType(StrEnum):
    """append-only 이벤트 원장(``trade_events.jsonl``). research §5.1."""

    ORDER_SUBMITTED = "ORDER_SUBMITTED"
    ORDER_ACKED = "ORDER_ACKED"
    FILL = "FILL"
    # Shadow L1에서 실행 가능 수량 0이 관측된 주문 시도. 실제 체결이 아니며 성과 조립에서 무시하고,
    # fill-rate/limit-lock 편향 측정에만 사용한다.
    FILL_ATTEMPT = "FILL_ATTEMPT"
    PARTIAL_FILL = "PARTIAL_FILL"
    # entry BUY terminal(VWAP 확정·flow/10 §2)에서 1회 emit — payload = EntrySnapshot.to_dict().
    # builder(build_closed_trades)가 trade의 진입 동결을 식별하는 계약 이벤트. STATUS "어느 event가
    # EntrySnapshot 담는지 규약 부재" 해소(builder·sink 공유 계약, slice 5 sink가 이 타입으로 emit).
    ENTRY_SNAPSHOT = "ENTRY_SNAPSHOT"
    MANAGE_DECISION = "MANAGE_DECISION"
    STOP_MOVED = "STOP_MOVED"
    EXIT_SIGNAL = "EXIT_SIGNAL"
    TRADE_CLOSED = "TRADE_CLOSED"  # payload = ClosedOutcome.to_dict() (완전 청산)
    CORRECTION = "CORRECTION"  # overwrite 아님 — correction_of로 정정 대상 참조


# setup alpha 랭킹에서 제외할 청산 사유(setup edge 오염 차단, research §5). risk/data/manual/unknown은
# 셋업 신호가 아니라 portfolio/system/사람 이벤트 → cohort 통계에서 빼거나 별도 cohort.
# ⚠️ SESSION_FORCED_FLAT(구 원장의 장 마감 강제청산)은 §5 verbatim 제외 목록엔 없어 여기 미포함 —
# STR-3 이후 새 표본은 생기지 않고, 남은 구 표본은 setup 의 자연 결말이 아닌 정책 청산이므로 cohort
# 레이어에서 별도 "policy exit" 로 stratify 권장(Codex MINOR-2).
ALPHA_EXCLUDED_EXIT_REASONS: frozenset[ExitReason] = frozenset(
    {
        ExitReason.RISK_GOVERNOR_FLATTEN,
        ExitReason.DATA_STALE_FORCED_EXIT,
        ExitReason.MANUAL_OVERRIDE,
        ExitReason.UNKNOWN_RECONCILED_EXIT,
        # R4-orphan: 전략 부재(strategy_id=None) leg 의 evict 청산 — setup 신호가 아닌 관리불가 leg 의
        # 정리이므로 setup edge cohort net-R 을 오염시키지 않게 제외(R1 sink governor 매핑과 정합).
        ExitReason.EVICTED_NO_STRATEGY,
        # OWN-9: 자본 기준 전환 정리 청산 — 셋업의 결말이 아니라 회계 정의 변경이 만든 청산이므로
        # setup edge cohort net-R 에서 뺀다(운영 청산과 같은 축).
        ExitReason.NAV_BASIS_MIGRATION,
    }
)


# --------------------------------------------------------------------------------------------------
# tolerant 복원 헬퍼 (from_dict — 미상/손상 필드는 default·None, raise 안 함)
# --------------------------------------------------------------------------------------------------


def _parse_enum(cls: type[Enum], value: object, default: Enum | None) -> Enum | None:
    try:
        return cls(value)
    except (ValueError, KeyError):
        return default


def _excursions_from_dict(d: object) -> Excursions | None:
    if not isinstance(d, dict):
        return None
    keys = ("mfe_pct", "mae_pct", "mfe_r", "mae_r", "mfe_bar", "mae_bar")
    try:
        return Excursions(**{k: d[k] for k in keys})
    except (KeyError, TypeError):
        return None


def _facts_from_dict(d: object) -> dict[str, object]:
    """STR-19 ``reason_facts`` 복원 — 숫자/문자 스칼라만 통과(중첩·bool·비유한은 버린다).

    이 dict 는 문장 렌더의 유일한 입력이라 값이 오염되면 화면이 거짓말을 한다. ``bool`` 은 숫자로
    위장해 ``True → 1`` 로 렌더되므로 배제하고, 비유한(NaN/Inf)은 담지 않는다(미상 = 키 부재 =
    렌더 시 ``—``).
    """
    if not isinstance(d, dict):
        return {}
    out: dict[str, object] = {}
    for key, value in d.items():
        if not isinstance(key, str):
            continue
        if isinstance(value, bool):
            continue
        if isinstance(value, (int, float)):
            if math.isfinite(value):
                out[key] = value
        elif isinstance(value, str):
            out[key] = value
    return out


def _pnl_from_dict(d: object) -> PnlAttribution | None:
    if not isinstance(d, dict):
        return None
    # PnlAttribution 전 필드가 float | None — 복원 시 numeric 정규화로 bool/str/nan을 None으로 만든다.
    # 검증 없이 raw 주입하면 realized_r_multiple=True가 1.0으로 오염되거나 "1.0"(str)이 하류 집계기를
    # 크래시시킨다(Codex MAJOR). _opt_float: bool/비numeric/non-finite → None, int/float → float.
    names = {f.name for f in dataclasses.fields(PnlAttribution)}
    return PnlAttribution(**{k: _opt_float(d[k]) for k in names if k in d})


# --------------------------------------------------------------------------------------------------
# Records
# --------------------------------------------------------------------------------------------------


@dataclass(frozen=True)
class TradeFill:
    """한 logical trade 아래 1 체결(부분체결 보존). research §5.1 fills[].

    **leg 정체성 (M1·#12t traceability 복구·2026-07-14)**: 사다리 2차진입·불타기 add 를 1급 필드로
    보존한다. 구: emit 이 payload ad-hoc ``"leg"``/``"pyramid"`` 키로만 넣고 ``from_dict`` 가 스키마 필드만
    읽어 폐기 → ``ClosedTrade`` 원장에서 add/leg 발화를 셀 수 없었다(owner "leg 메타 0" 결함). 이제
    ``tranche_id``/``is_pyramid``/``pyramid_count`` 를 round-trip 한다. ``from_dict`` 는 구 ad-hoc 키
    (``"leg"``/``"pyramid"``)도 폴백 판독(과거 저널 무손실). 일반 진입/청산 fill 은 default → to_dict 가
    이 키들을 omit(payload byte-identical 유지·非결합).
    """

    side: TradeSide
    qty: int
    price_krw: float
    ts: str
    fill_id: str | None = None
    tranche_id: int | None = None       # 사다리 leg 인덱스(1-based·2차진입 add). 진입 leg1/불타기/청산 = None
    is_pyramid: bool = False            # 불타기(pyramid) add leg 인가
    pyramid_count: int | None = None    # 불타기 누적 횟수(1-based, is_pyramid 일 때만 의미)
    # STR-19 사유 각인(대표님 2026-09-15 "모든 포지션관리 이벤트는 그 사유가 기록되어야 해"):
    # ``reason_code`` = :class:`stockbot.shared.contracts.event_reasons.EventReason` 값,
    # ``reason_facts`` = 그 판정이 **실제로 소비한 숫자**(레벨·R·RVOL…). **자연어 문장은 저장하지
    # 않는다** — 소비 시 ``render_reason`` 이 만든다(어휘를 고치면 과거 원장도 새 문장으로 읽힌다).
    # 구 원장(필드 없음)은 None/빈 dict 로 복원 = "사유 미각인"이 화면에 그대로 보인다(0 강등 금지).
    reason_code: str | None = None
    reason_facts: Mapping[str, object] = field(default_factory=dict)

    def to_dict(self) -> dict[str, object]:
        d: dict[str, object] = {
            "side": self.side.value,
            "qty": self.qty,
            "price_krw": self.price_krw,
            "ts": self.ts,
            "fill_id": self.fill_id,
        }
        # leg 메타는 non-default 일 때만 각인 — 일반 진입/청산 fill 은 5-키 그대로(byte-identical).
        if self.tranche_id is not None:
            d["tranche_id"] = self.tranche_id
        if self.is_pyramid:
            d["is_pyramid"] = True
        if self.pyramid_count is not None:
            d["pyramid_count"] = self.pyramid_count
        if self.reason_code is not None:
            d["reason_code"] = self.reason_code
        if self.reason_facts:
            d["reason_facts"] = dict(self.reason_facts)
        return d

    @classmethod
    def from_dict(cls, d: Mapping[str, object]) -> TradeFill:
        return cls(
            side=_parse_enum(TradeSide, d.get("side"), TradeSide.LONG) or TradeSide.LONG,
            qty=_req_int(d, "qty"),
            price_krw=_req_float(d, "price_krw"),
            ts=_req_str(d, "ts"),
            fill_id=d.get("fill_id") if isinstance(d.get("fill_id"), str) else None,
            # 신 1급 키 우선, 구 ad-hoc 키("leg"/"pyramid") 폴백(과거 저널 무손실).
            tranche_id=_opt_int(d["tranche_id"] if "tranche_id" in d else d.get("leg")),
            is_pyramid=bool(d.get("is_pyramid") or d.get("pyramid")),
            pyramid_count=_opt_int(d.get("pyramid_count")),
            reason_code=d.get("reason_code") if isinstance(d.get("reason_code"), str) else None,
            reason_facts=_facts_from_dict(d.get("reason_facts")),
        )


# look-ahead 차단: feature_snapshot(scan-time 동결)에 청산 후에만 아는 키가 섞이면 거짓 edge. 생산자
# (slice 5 sink) 버그를 조기 검출하도록 EntrySnapshot 생성 시 fail-loud로 막는다(구조 가드, Codex MAJOR-1).
_LOOKAHEAD_SNAPSHOT_PREFIXES: tuple[str, ...] = (
    "exit_",
    "realized_",
    "mfe",
    "mae",
    "giveback",
    "pnl",
    "implementation_shortfall",
)


@dataclass(frozen=True)
class EntrySnapshot:
    """진입 시점에 아는 것만 동결 (look-ahead 차단 — 청산 후 값 절대 금지).

    ``feature_snapshot`` = scan-time 동결 cohort 축(market_regime/scan_profile/scout_score/rank/
    turnover_krw 등 provenance 파생). ``initial_risk_per_share_krw`` = abs(entry - initial_stop) = 1R
    (R-multiple 정규화 분모). ``entry_arrival_price_krw`` = 진입 결정시 mid/last(슬리피지 측정 a_e),
    미상 None.
    """

    trade_id: str
    symbol: str
    market: Market
    side: TradeSide
    entry_decision_ts: str
    target_qty: int
    entry_avg_fill_price_krw: float
    initial_stop_price_krw: float
    initial_risk_per_share_krw: float
    setup_archetype: str | None = None
    strategy_id: str | None = None
    entry_arrival_price_krw: float | None = None
    feature_snapshot: Mapping[str, object] = field(default_factory=dict)
    policy_version: str | None = None
    policy_config_hash: str | None = None
    policy_code_fingerprint: str | None = None
    policy_trial_id: str | None = None
    policy_effective_at: str | None = None

    def __post_init__(self) -> None:
        # frozen dataclass라 caller dict가 by-reference로 저장됨 → 생성 후 caller가 mutate하면 아래
        # look-ahead guard를 우회(deep-review aliasing hole). defensive copy로 구조 가드를 self-contained
        # 하게(생성 시점 이후 caller mutation이 to_dict 직렬화에 새지 않음).
        object.__setattr__(self, "feature_snapshot", dict(self.feature_snapshot))
        leaked = sorted(
            k for k in self.feature_snapshot if str(k).startswith(_LOOKAHEAD_SNAPSHOT_PREFIXES)
        )
        if leaked:
            raise ValueError(
                f"EntrySnapshot.feature_snapshot has post-exit (look-ahead) keys: {leaked}"
            )
        if self.policy_version is not None and self.policy_version.startswith("policy-v1-"):
            required = {
                "policy_config_hash": self.policy_config_hash,
                "policy_code_fingerprint": self.policy_code_fingerprint,
                "policy_trial_id": self.policy_trial_id,
                "policy_effective_at": self.policy_effective_at,
            }
            missing = sorted(name for name, value in required.items() if not value)
            if missing:
                raise ValueError(f"versioned policy lineage is incomplete: {missing}")

    def to_dict(self) -> dict[str, object]:
        return {
            "trade_id": self.trade_id,
            "symbol": self.symbol,
            "market": self.market.value,
            "side": self.side.value,
            "entry_decision_ts": self.entry_decision_ts,
            "target_qty": self.target_qty,
            "entry_avg_fill_price_krw": self.entry_avg_fill_price_krw,
            "initial_stop_price_krw": self.initial_stop_price_krw,
            "initial_risk_per_share_krw": self.initial_risk_per_share_krw,
            "setup_archetype": self.setup_archetype,
            "strategy_id": self.strategy_id,
            "entry_arrival_price_krw": self.entry_arrival_price_krw,
            "feature_snapshot": dict(self.feature_snapshot),
            "policy_version": self.policy_version,
            "policy_config_hash": self.policy_config_hash,
            "policy_code_fingerprint": self.policy_code_fingerprint,
            "policy_trial_id": self.policy_trial_id,
            "policy_effective_at": self.policy_effective_at,
        }

    @classmethod
    def from_dict(cls, d: Mapping[str, object]) -> EntrySnapshot:
        feat = d.get("feature_snapshot")
        return cls(
            trade_id=_req_str(d, "trade_id"),
            symbol=_req_str(d, "symbol"),
            market=_parse_enum(Market, d.get("market"), Market.UNKNOWN) or Market.UNKNOWN,
            side=_parse_enum(TradeSide, d.get("side"), TradeSide.LONG) or TradeSide.LONG,
            entry_decision_ts=_req_str(d, "entry_decision_ts"),
            target_qty=_req_int(d, "target_qty"),
            entry_avg_fill_price_krw=_req_float(d, "entry_avg_fill_price_krw"),
            initial_stop_price_krw=_req_float(d, "initial_stop_price_krw"),
            initial_risk_per_share_krw=_req_float(d, "initial_risk_per_share_krw"),
            setup_archetype=d.get("setup_archetype") if isinstance(d.get("setup_archetype"), str) else None,
            strategy_id=d.get("strategy_id") if isinstance(d.get("strategy_id"), str) else None,
            entry_arrival_price_krw=_opt_float(d.get("entry_arrival_price_krw")),
            feature_snapshot=dict(feat) if isinstance(feat, dict) else {},
            policy_version=d.get("policy_version") if isinstance(d.get("policy_version"), str) else None,
            policy_config_hash=(
                d.get("policy_config_hash") if isinstance(d.get("policy_config_hash"), str) else None
            ),
            policy_code_fingerprint=(
                d.get("policy_code_fingerprint")
                if isinstance(d.get("policy_code_fingerprint"), str) else None
            ),
            policy_trial_id=(
                d.get("policy_trial_id") if isinstance(d.get("policy_trial_id"), str) else None
            ),
            policy_effective_at=(
                d.get("policy_effective_at")
                if isinstance(d.get("policy_effective_at"), str) else None
            ),
        )


@dataclass(frozen=True)
class ClosedOutcome:
    """청산 후에만 아는 것 (exit_reason·MFE/MAE·realized — 진입 동결과 구조 분리).

    ``excursions`` = 보유 경로 MFE/MAE(engine/shared/quant Excursions 재사용). ``pnl`` = 6-way IS 분해
    (slice 3 ``compute_pnl_attribution`` 산출). ``giveback_r`` = mfe_r - realized_r(되돌림). 전부
    산출 불가 시 None(날조 금지).
    """

    exit_reason: ExitReason
    exit_tier: ExitTier
    closed_qty: int
    exit_decision_ts: str | None = None
    exit_arrival_price_krw: float | None = None
    exit_avg_fill_price_krw: float | None = None
    final_stop_price_krw: float | None = None
    holding_seconds: int | None = None
    max_data_age_seconds: int | None = None
    excursions: Excursions | None = None
    giveback_r: float | None = None
    pnl: PnlAttribution | None = None
    # U7-i: R 분모를 명시해 계획 전량 기준과 실제 체결 기준이 한 코호트에서 조용히 섞이지 않게 한다.
    # ``risk_per_share`` = pnl.realized_r_multiple가 실제로 사용한 분모, ``planned_risk_per_share`` =
    # ENTRY_SNAPSHOT의 계획/예산 분모(비교·과거 연속성용). 단위는 market 문맥을 따른다.
    risk_per_share: float | None = None
    planned_risk_per_share: float | None = None
    r_multiple_basis: RMultipleBasis | None = None
    # STR-19: 이 청산을 만든 사유 코드 + 그 판정이 소비한 숫자(TradeFill 과 같은 계약·같은 렌더러).
    # ``exit_reason`` 은 코호트 축(taxonomy)이고 이쪽은 **대표님이 읽는 문장의 재료**다 — 예:
    # TIME_STOP 의 bars_held/mfe_r, HOLDING_LIMIT 의 거래일 수. 구 원장 = None/빈 dict(미각인 정직).
    reason_code: str | None = None
    reason_facts: Mapping[str, object] = field(default_factory=dict)

    def to_dict(self) -> dict[str, object]:
        return {
            "exit_reason": self.exit_reason.value,
            "exit_tier": self.exit_tier.value,
            "closed_qty": self.closed_qty,
            "exit_decision_ts": self.exit_decision_ts,
            "exit_arrival_price_krw": self.exit_arrival_price_krw,
            "exit_avg_fill_price_krw": self.exit_avg_fill_price_krw,
            "final_stop_price_krw": self.final_stop_price_krw,
            "holding_seconds": self.holding_seconds,
            "max_data_age_seconds": self.max_data_age_seconds,
            "excursions": self.excursions.to_dict() if self.excursions is not None else None,
            "giveback_r": self.giveback_r,
            "pnl": self.pnl.to_dict() if self.pnl is not None else None,
            "risk_per_share": self.risk_per_share,
            "planned_risk_per_share": self.planned_risk_per_share,
            "r_multiple_basis": (
                self.r_multiple_basis.value if self.r_multiple_basis is not None else None
            ),
            "reason_code": self.reason_code,
            "reason_facts": dict(self.reason_facts),
        }

    @classmethod
    def from_dict(cls, d: Mapping[str, object]) -> ClosedOutcome:
        return cls(
            exit_reason=_parse_enum(ExitReason, d.get("exit_reason"), ExitReason.UNKNOWN_RECONCILED_EXIT)
            or ExitReason.UNKNOWN_RECONCILED_EXIT,
            exit_tier=_parse_enum(ExitTier, d.get("exit_tier"), ExitTier.NONE) or ExitTier.NONE,
            closed_qty=_req_int(d, "closed_qty"),
            exit_decision_ts=d.get("exit_decision_ts") if isinstance(d.get("exit_decision_ts"), str) else None,
            exit_arrival_price_krw=_opt_float(d.get("exit_arrival_price_krw")),
            exit_avg_fill_price_krw=_opt_float(d.get("exit_avg_fill_price_krw")),
            final_stop_price_krw=_opt_float(d.get("final_stop_price_krw")),
            holding_seconds=_opt_int(d.get("holding_seconds")),
            max_data_age_seconds=_opt_int(d.get("max_data_age_seconds")),
            excursions=_excursions_from_dict(d.get("excursions")),
            giveback_r=_opt_float(d.get("giveback_r")),
            pnl=_pnl_from_dict(d.get("pnl")),
            risk_per_share=_opt_float(d.get("risk_per_share")),
            planned_risk_per_share=_opt_float(d.get("planned_risk_per_share")),
            r_multiple_basis=_parse_enum(RMultipleBasis, d.get("r_multiple_basis"), None),
            reason_code=d.get("reason_code") if isinstance(d.get("reason_code"), str) else None,
            reason_facts=_facts_from_dict(d.get("reason_facts")),
        )


@dataclass(frozen=True)
class ClosedTrade:
    """1 logical trade = 1 row. entry(진입 동결) + outcome(청산 후) + fills(부분체결 보존).

    ``status=OPEN`` (outcome is None) = 미청산 → cohort 통계 제외(research §7-2 round-trip 오염 차단).
    """

    entry: EntrySnapshot
    status: TradeStatus = TradeStatus.OPEN
    outcome: ClosedOutcome | None = None
    fills: tuple[TradeFill, ...] = ()

    @property
    def alpha_eligible(self) -> bool:
        """setup edge 랭킹에 쓸 수 있는가 (CLOSED ∧ 비-제외 사유). research §5."""
        return (
            self.status is TradeStatus.CLOSED
            and self.outcome is not None
            and self.outcome.exit_reason not in ALPHA_EXCLUDED_EXIT_REASONS
        )

    def to_dict(self) -> dict[str, object]:
        return {
            "entry": self.entry.to_dict(),
            "status": self.status.value,
            "outcome": self.outcome.to_dict() if self.outcome is not None else None,
            "fills": [f.to_dict() for f in self.fills],
        }

    @classmethod
    def from_dict(cls, d: Mapping[str, object]) -> ClosedTrade:
        entry_d = d.get("entry")
        outcome_d = d.get("outcome")
        fills_d = d.get("fills")
        if not isinstance(entry_d, dict):
            raise ValueError("trade_journal: ClosedTrade requires an 'entry' dict")
        return cls(
            entry=EntrySnapshot.from_dict(entry_d),
            status=_parse_enum(TradeStatus, d.get("status"), TradeStatus.OPEN) or TradeStatus.OPEN,
            outcome=ClosedOutcome.from_dict(outcome_d) if isinstance(outcome_d, dict) else None,
            fills=tuple(TradeFill.from_dict(f) for f in fills_d if isinstance(f, dict))
            if isinstance(fills_d, list)
            else (),
        )


@dataclass(frozen=True)
class TradeEvent:
    """append-only 이벤트 원장 1행. ``event_id`` 멱등(같은 이벤트 재수신 = no-op)."""

    event_id: str
    event_type: TradeEventType
    trade_id: str
    ts: str
    payload: Mapping[str, object] = field(default_factory=dict)
    correction_of: str | None = None

    def to_dict(self) -> dict[str, object]:
        return {
            "event_id": self.event_id,
            "event_type": self.event_type.value,
            "trade_id": self.trade_id,
            "ts": self.ts,
            "payload": dict(self.payload),
            "correction_of": self.correction_of,
        }

    @classmethod
    def from_dict(cls, d: Mapping[str, object]) -> TradeEvent:
        payload = d.get("payload")
        event_type = _parse_enum(TradeEventType, d.get("event_type"), None)
        if event_type is None:
            # event_type엔 honest-unknown 멤버가 없다(CORRECTION fallback은 존재하지 않는 정정을
            # 발명 — Codex MINOR-1). required → fail-loud.
            raise ValueError(f"trade_journal: invalid/missing event_type: {d.get('event_type')!r}")
        return cls(
            event_id=_req_str(d, "event_id"),
            event_type=event_type,
            trade_id=_req_str(d, "trade_id"),
            ts=_req_str(d, "ts"),
            payload=dict(payload) if isinstance(payload, dict) else {},
            correction_of=d.get("correction_of") if isinstance(d.get("correction_of"), str) else None,
        )


def make_event_id(
    source: str,
    broker_order_id: str | None,
    fill_id: str | None,
    qty: object,
    price: object,
    ts: str,
) -> str:
    """멱등 event_id = sha1(canonical-json[source,order,fill,qty,price,ts])[:16]. research §5.1.

    같은 (source, order, fill, qty, price, ts) = 같은 id = 재수신 시 no-op dedup. 정정은 overwrite
    아니라 새 CORRECTION 이벤트(correction_of)로 — 이 id 함수는 그 dedup 키 생산자. JSON canonical
    직렬화로 None != "None" · int != str · 구분자(|) 주입 충돌을 차단한다(Codex MAJOR-4): f-string
    concat은 (None vs "None"), (source="a|b"), (1 vs "1")이 같은 키로 뭉개지는 비해시 충돌이 가능했다.
    """
    raw = json.dumps(
        [source, broker_order_id, fill_id, qty, price, ts],
        separators=(",", ":"),
        default=str,
    )
    return hashlib.sha1(raw.encode("utf-8")).hexdigest()[:16]


def _opt_float(v: object) -> float | None:
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v):
        return None
    return float(v)


def _opt_int(v: object) -> int | None:
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v):
        return None
    return int(v)


def _req_str(d: Mapping[str, object], key: str) -> str:
    v = d.get(key)
    if not isinstance(v, str) or not v:
        raise ValueError(f"trade_journal: required str {key!r} missing/empty: {v!r}")
    return v


def _req_int(d: Mapping[str, object], key: str) -> int:
    v = d.get(key)
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v):
        raise ValueError(f"trade_journal: required int {key!r} missing/invalid: {v!r}")
    return int(v)


def _req_float(d: Mapping[str, object], key: str) -> float:
    v = d.get(key)
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v):
        raise ValueError(f"trade_journal: required number {key!r} missing/invalid: {v!r}")
    return float(v)


__all__ = [
    "ALPHA_EXCLUDED_EXIT_REASONS",
    "ClosedOutcome",
    "ClosedTrade",
    "EntrySnapshot",
    "ExitReason",
    "ExitTier",
    "Market",
    "RMultipleBasis",
    "TradeEvent",
    "TradeEventType",
    "TradeFill",
    "TradeSide",
    "TradeStatus",
    "make_event_id",
]
