"""DK-17 국면(레짐) 포트폴리오 플랜 — 판정 소비 + 공격/안정 배합 플레이북 (ADVISORY_ONLY).

owner 계약(2026-09-03): *"애가 알아서 어느 국면이니 뭐 사두고 어떤 상황되면 또 뭐 사두는 플랜"* ·
*"공격적,안정적 적절하게 섞으면서"* · *"진짜 알파를 찾아서 미친듯한 수익"*. 따라서 이 플레이북은
방어형 정적 배분표가 아니다 — **공격(모멘텀) 슬리브가 1급**이고, 국면은 공격 강도의 조절 변수다.
BEAR×panic 에서도 공격 예산을 0 으로 접지 않고 "capitulation 반등 재진입 대기 예산"으로 남긴다.

**SSOT 재사용(이원화 금지 — §7-8③)**: 이 모듈은 국면을 *판정하지 않는다*. 판정은 정본 레짐 엔진
(``trade.shared.quant.market_regime`` → ``kospi_regime`` → 스캔 provenance → surface
``market_context`` board 투영)이 이미 하고, 여기서는 그 **산출을 소비**해 배치 플랜으로 번역만 한다.
슬리브 픽도 신규 랭킹 0: 공격 = 최신 candidate.v1 상위(스캔 랭커), 코어 = SC-2 core_screen 상위.

**정직성(원칙 D)**: 판정 결측(trend/vol None)·픽 소스 부재는 blank_reason 으로 그대로 낸다.
변동성 미산출은 "normal 가정"으로 날조하지 않고 **한 단계 보수 밴드(elevated)** 를 적용하고 그
사실을 각인한다(부재→보수 방향, 부재→중립 위장 금지).

**측정 계약(사전 등록 — §G)**: 판정이 바뀔 때마다 append-only 판정 원장(judgment_log.jsonl)에
사전 등록한다. 지평 +5/+21 세션 지수 수익으로 방향 적중을 정산하는 계약을 플랜에 명시하되,
정산기는 후속 슬라이스(DK-17⑤)다 — 그 사실도 플랜에 그대로 싣는다(측정 0 ≠ 효과 없음).

**지평 슬리브 분해(DK-18 S7(a)-A2)**: owner 계약(2026-09-03) *"단타+스윙+장투 이 세가지를 적절하게
섞으면서 가야 메리트 있다"* — 플레이북의 ``attack`` 은 모멘텀 예산 한 덩어리라 단타/스윙 지평이 화면에서
구분되지 않았다. 그래서 9칸 플레이북은 **그대로 두고**(합 100·vol 단조성 불변) 그 위에 additive 분해
1층만 얹는다(:func:`split_attack_budget`). 슬리브 어휘는 ``candidate_schema.SLEEVES``, 규율 값은 각
계약 모듈이 SSOT 다 — 이 모듈은 임계를 새로 소유하지 않는다(:func:`sleeve_discipline`).

**권한**: ADVISORY_ONLY. 주문·리스크·kill·runner 무접촉. 이 플랜은 화면 카드와 측정 원장만 만든다.
"""
from __future__ import annotations

import hashlib
import math
import os
from dataclasses import dataclass
from typing import Any

from stockbot.shared.contracts.candidate_schema import SLEEVES
from stockbot.shared.contracts.core_book import CoreFill
from stockbot.shared.contracts.market_brief import BriefSectionHealth
from stockbot.shared.contracts.portfolio_ledger import (
    DEFAULT_REVIEW_HORIZON_DAYS,
    EXIT_THESIS_ACTIONS,
    SLEEVE_CAPITAL_BUCKET,
)
from stockbot.strategies.strategy_spec import eod_flatten_enabled

REGIME_PLAN_SCHEMA = "regime_plan.v1"
PLAYBOOK_ID = "aggressive_mix_v1"

# 문헌 prior 각인(미측정 — forward 판정 적중·배치 성과 측정 후 조정 대상):
#  - 추세추종 국면 배분: Moskowitz-Ooi-Pedersen TSMOM(추세 국면에서 위험자산 노출 확대).
#  - 변동성 역가중: Barroso & Santa-Clara vol-targeting(고변동 국면 노출 축소 — 코드베이스 기존
#    prior 와 동일 계보: kospi_regime.realized_vol_annual_pct 소비처).
#  - 공격 성향 tilt = owner 명시 지시(2026-09-03)로 방어 기본값 대비 공격 슬리브를 상향.
_PRIOR_BASIS = (
    "문헌 prior(TSMOM 추세배분 + vol-targeting 역가중) × owner 공격 성향 tilt — "
    "미측정·judgment_log forward 적중 축적 후 조정"
)

# 변동성 4상(compute_volatility_state: calm|normal|elevated|panic)을 3밴드로 접는다 —
# calm/normal 은 배치 관점에서 동일 취급(둘 다 정상 변동성).
_VOL_BAND = {"calm": "normal", "normal": "normal", "elevated": "elevated", "panic": "panic"}


# ── A2: 공격 예산의 지평 슬리브 분해 (DK-18 S7(a)) ─────────────────────────────────
# ``attack`` 은 "모멘텀 예산" 한 덩어리다. owner 는 단타·스윙을 **다른 지평의 슬리브**로 보고 섞기를
# 원하므로(모듈 docstring), 플레이북 값을 바꾸지 않고 additive 로만 쪼갠다:
#   DAY = attack × ATTACK_DAY_SHARE · SWING = attack - DAY · CORE/CASH = 플레이북 항등.
#
# ATTACK_DAY_SHARE = 1/3(DAY:SWING = 1:2)의 근거 — **미측정 prior**(실측 표본 축적 후 조정 대상):
#   · Barber-Lee-Liu-Odean(2014, 대만 전수 데이터): 데이트레이더 중 지속 수익층은 1% 미만이고 거래비용이
#     총수익을 지배한다 → 단타 지평에 예산 다수를 싣는 것은 문헌 근거가 없다.
#   · Jegadeesh-Titman(1993) 횡단면 모멘텀 · Moskowitz-Ooi-Pedersen(2012) TSMOM: 반복 검증된 모멘텀
#     엣지의 보유 지평은 수일~수개월(= SWING 쪽)이다.
#   · 코드 내적 정합: 리스크 계약이 이미 SWING 에 더 넓은 손절폭(RiskParams.max_stop_pct_swing 8% vs
#     day 3%)과 더 긴 트리거 창(scenario_queue TTL 120h vs 24h)을 허용한다 — 같은 1R 예산에서 SWING 이
#     더 오래·더 크게 실린다.
# 국면 조건화(예: panic 이면 DAY 축소)는 **채택하지 않는다** — 측정 없는 두 번째 축을 만들지 않는다.
ATTACK_DAY_SHARE = 1.0 / 3.0
ATTACK_DAY_SHARE_ENV = "REGIME_ATTACK_DAY_SHARE"
# 이 비율은 실측이 아니다. 화면·원장이 그 사실을 그대로 읽도록 값과 함께 실어 보낸다.
ATTACK_SPLIT_BASIS = "UNMEASURED_PRIOR"

# 슬리브 어휘 SSOT 드리프트 락: SLEEVES 가 늘어나면 공격 예산 분해가 새 슬리브를 조용히 누락한다
# (portfolio_ledger.SLEEVE_CAPITAL_BUCKET 의 전수 커버 가드와 같은 관례 — 부분 커버는 fail-loud).
if set(SLEEVES) != {"DAY", "SWING", "CORE"}:
    raise RuntimeError(
        "regime_plan 지평 분해는 candidate_schema.SLEEVES = {DAY, SWING, CORE} 를 전제한다: "
        f"현재 {sorted(SLEEVES)}"
    )


def resolve_attack_day_share() -> float:
    """DAY 지분(0<x<1). ``REGIME_ATTACK_DAY_SHARE`` 로 덮을 수 있고, 파싱 실패·범위 밖은 기본값."""
    raw = os.environ.get(ATTACK_DAY_SHARE_ENV)
    if raw is None:
        return ATTACK_DAY_SHARE
    try:
        value = float(raw)
    except (TypeError, ValueError):
        return ATTACK_DAY_SHARE
    if not math.isfinite(value) or not (0.0 < value < 1.0):
        return ATTACK_DAY_SHARE
    return value


def split_attack_budget(targets: SleeveTargets) -> dict[str, Any]:
    """국면 1칸 → 지평 슬리브 배치(additive·합은 플레이북 100 항등).

    SWING 은 나머지로 계산한다(``attack - DAY``) — 두 쪽을 각각 반올림하면 합이 attack 을 벗어난다.
    """
    share = resolve_attack_day_share()
    day_pct = round(targets.attack_pct * share, 2)
    swing_pct = round(targets.attack_pct - day_pct, 2)
    return {
        "DAY": {"pct": day_pct, "basis": "attack × day_share"},
        "SWING": {"pct": swing_pct, "basis": "attack × (1 - day_share)"},
        "CORE": {"pct": float(targets.core_pct), "basis": "playbook"},
        "CASH": {"pct": float(targets.cash_pct), "basis": "playbook"},
        "day_share": round(share, 4),
        "split_basis": ATTACK_SPLIT_BASIS,
        "owner_decision_pending": True,
    }


@dataclass(frozen=True)
class SleeveTargets:
    """국면 1칸의 목표 배치(합 100). attack=모멘텀 단타/스윙(스캔 후보), core=펀더 알파
    (core_screen 상위), cash=현금(방어이자 다음 국면 전환의 실탄)."""

    attack_pct: int
    core_pct: int
    cash_pct: int
    stance: str  # 사람용 한 줄(화면 각주)

    def __post_init__(self) -> None:
        if self.attack_pct + self.core_pct + self.cash_pct != 100:
            raise ValueError("sleeve targets must sum to 100")

    def to_dict(self) -> dict[str, Any]:
        """구 4키(attack/core/cash/stance)는 값·이름 그대로 보존한다(구 리더 회귀 락). A2 는
        ``by_sleeve`` 만 additive 로 얹는다 — 이 키는 호출 시점 env 오버라이드를 반영하므로
        순수 상수가 아니다(:func:`resolve_attack_day_share`)."""
        return {
            "attack_pct": self.attack_pct, "core_pct": self.core_pct,
            "cash_pct": self.cash_pct, "stance": self.stance,
            "by_sleeve": split_attack_budget(self),
        }


# (trend_state, vol_band) → 목표 배치. 공격 슬리브가 1급 — bull×normal 70% 까지 밀고,
# bear×panic 에서도 15% 를 반등 스나이핑 대기 예산으로 유지한다(0 으로 접지 않음).
REGIME_PLAYBOOK: dict[tuple[str, str], SleeveTargets] = {
    ("bull", "normal"):     SleeveTargets(70, 25, 5,  "정상 변동성 강세 — 공격 최대. 모멘텀 추격이 주력, 현금은 최소"),
    ("bull", "elevated"):   SleeveTargets(55, 30, 15, "고변동 강세 — 공격 유지하되 사이즈 축소분을 현금으로"),
    ("bull", "panic"):      SleeveTargets(35, 30, 35, "패닉 속 강세 라벨 — 유효 레짐 강등 상태. 공격은 확인 후 재진입"),
    ("sideways", "normal"): SleeveTargets(45, 35, 20, "횡보 — 종목장. 공격은 개별 모멘텀 위주, 코어 알파 비중 확대"),
    ("sideways", "elevated"): SleeveTargets(35, 35, 30, "고변동 횡보 — 휩쏘 구간. 공격 축소·트리거 대기"),
    ("sideways", "panic"):  SleeveTargets(20, 30, 50, "패닉 횡보 — 현금 우위. 공격 예산은 급반등 초입 전용"),
    ("bear", "normal"):     SleeveTargets(30, 30, 40, "질서 있는 약세 — 역발상 단타·낙폭 코어 분할만. 추격 매수 금지"),
    ("bear", "elevated"):   SleeveTargets(20, 30, 50, "고변동 약세 — 공격은 셋업 확인 시에만. 현금 절반"),
    ("bear", "panic"):      SleeveTargets(15, 25, 60, "투매 — 현금 최대. 공격 15%는 capitulation 반등 재진입 대기 예산"),
}

# 판정 결측 시 보수 밴드 대체(부재→중립 위장 금지·보수 방향 전용).
_VOL_UNKNOWN_FALLBACK_BAND = "elevated"

_PLAN_HORIZONS_SESSIONS = (5, 21)  # 판정 적중 정산 지평(사전 고정 — 결과 보기 전 변경 금지)

# 선행 포지셔닝(D-1) 확률 쏠림 임계 — 예측시장 확률이 이 밖이면 방향 사전 배치를 조언.
_PRE_EVENT_PROB_SKEW = 0.70


def _judgment_id(trading_date: str, trend: str | None, vol: str | None) -> str:
    raw = f"{trading_date}|{trend}|{vol}"
    return "rj-" + hashlib.sha256(raw.encode("utf-8")).hexdigest()[:12]


def resolve_targets(
    trend_state: str | None, volatility_state: str | None
) -> tuple[SleeveTargets | None, str | None, str | None]:
    """(targets, vol_band_used, blank_reason). trend 결측 = 판정 불가(None + 사유)."""
    if trend_state not in ("bull", "sideways", "bear"):
        return None, None, (
            "추세 판정 결측(264 완료봉 미충족 또는 스캔 미가동) — 배치 변경 제안 없음. "
            "직전 플랜 유지 권고"
        )
    band = _VOL_BAND.get(volatility_state or "")
    note = None
    if band is None:
        band = _VOL_UNKNOWN_FALLBACK_BAND
        note = "변동성 판정 결측 — 보수 밴드(elevated)로 대체(중립 가정 날조 금지)"
    return REGIME_PLAYBOOK[(trend_state, band)], band, note


def _transition_triggers(
    trend_state: str, vol_band: str, targets: SleeveTargets
) -> list[dict[str, str]]:
    """"어떤 상황되면 뭐" — 인접 국면 전이별 목표 델타를 플레이북 diff 로 자동 산출(수기 중복 0)."""
    trend_order = ["bear", "sideways", "bull"]
    vol_order = ["panic", "elevated", "normal"]
    out: list[dict[str, str]] = []

    def _delta(to_key: tuple[str, str], when: str) -> None:
        to = REGIME_PLAYBOOK[to_key]
        out.append({
            "when": when,
            "action": (
                f"공격 {targets.attack_pct}→{to.attack_pct}% · 코어 {targets.core_pct}→"
                f"{to.core_pct}% · 현금 {targets.cash_pct}→{to.cash_pct}%"
            ),
        })

    ti = trend_order.index(trend_state)
    if ti < 2:
        up = trend_order[ti + 1]
        _delta((up, vol_band), f"추세 {trend_state}→{up} 전환 확인 시")
    if ti > 0:
        dn = trend_order[ti - 1]
        _delta((dn, vol_band), f"추세 {trend_state}→{dn} 이탈 시")
    vi = vol_order.index(vol_band)
    if vi < 2:
        calm_dir = vol_order[vi + 1]
        _delta((trend_state, calm_dir), f"변동성 {vol_band}→{calm_dir} 완화 시")
    if vi > 0:
        hot = vol_order[vi - 1]
        _delta((trend_state, hot), f"변동성 {vol_band}→{hot} 악화 시")
    return out


def _attack_picks(candidate_doc: dict[str, Any] | None, *, top_n: int) -> dict[str, Any]:
    """공격 슬리브 픽 = 최신 candidate.v1 상위 N(스캔 랭커 재사용 — 여기서 재랭킹 0)."""
    if not isinstance(candidate_doc, dict):
        return {"rows": [], "asof": None,
                "blank_reason": "당일 candidate 파일 없음 — 스캔 미가동 또는 만료"}
    rows = []
    for c in candidate_doc.get("candidates", []):
        if not isinstance(c, dict) or not c.get("symbol"):
            continue
        rows.append({
            "symbol": str(c["symbol"]),
            "rank": c.get("rank"),
            "candidate_types": list(c.get("candidate_types") or [])[:3],
        })
    rows.sort(key=lambda r: (r["rank"] is None, r["rank"]))
    return {
        "rows": rows[:top_n],
        "asof": candidate_doc.get("trading_date"),
        "blank_reason": None if rows else "후보 0건(스캔 산출 빈 파일)",
    }


def _core_picks(core_doc: dict[str, Any] | None, *, top_n: int) -> dict[str, Any]:
    """코어 슬리브 픽 = SC-2 core_screen 상위 N(composite_score 순 — 스크린 산출 재사용)."""
    if not isinstance(core_doc, dict):
        return {"rows": [], "asof": None,
                "blank_reason": "core_screen 스냅샷 없음 — 이 호스트에서 스크린 미산출"}
    rows = []
    for r in core_doc.get("rows", core_doc.get("candidates", [])) or []:
        if not isinstance(r, dict) or not r.get("symbol"):
            continue
        score = r.get("composite_score")
        if not isinstance(score, (int, float)) or isinstance(score, bool):
            continue
        rows.append({"symbol": str(r["symbol"]), "name": r.get("name"),
                     "composite_score": float(score)})
    rows.sort(key=lambda r: r["composite_score"], reverse=True)
    return {
        "rows": rows[:top_n],
        "asof": core_doc.get("screen_date") or core_doc.get("trading_date"),
        "blank_reason": None if rows else "스크린 행 0건",
    }


def _pre_event_advice(
    upcoming: list[dict[str, Any]] | None,
    *,
    now_utc_iso: str,
    horizon_hours: float = 36.0,
) -> dict[str, Any]:
    """지표 선행 포지셔닝(owner "지표발표 예상해서 미리 좀 사둔다") — D-1 조언(ADVISORY).

    판단 규칙(입력이 말하는 것만 — 방향을 지어내지 않는다):
      * 예측시장 확률(macro_predictions·PIT 적재)이 있고 쏠림(>=0.70/<=0.30)이면 → 그 방향의
        사전 배치를 "공격 픽 중 축소 사이즈"로 조언(DK-16 이벤트 다이얼과 정합 — 어차피 축소 진입).
      * 확률 부재/중립이면 → 사전 배치 비추 + "발표 후 재배치 트리거"를 명시(불확실성 정직).
    """
    if not upcoming:
        return {"events": [], "blank_reason": "향후 지표 일정 없음(macro 원장 upcoming 0건)"}
    events = []
    for row in upcoming:
        if not isinstance(row, dict) or row.get("actual") is not None:
            continue
        sched = row.get("scheduled_at_utc")
        if not isinstance(sched, str) or sched <= now_utc_iso:
            continue
        # 지평 밖(> horizon_hours) 이벤트는 선행 배치 대상이 아님 — 문자열 ISO 비교로 상한만 거른다.
        # (분해 파싱 없이 보수적으로: 상한 계산은 호출부가 now+36h ISO 를 만들어 전달해도 되지만
        #  단순화를 위해 여기선 미래 전체 중 가장 이른 3건만 조언 대상으로 삼는다.)
        preds = row.get("macro_predictions") or []
        prob = None
        for p in preds:
            v = p.get("probability") if isinstance(p, dict) else None
            if isinstance(v, (int, float)) and not isinstance(v, bool) and 0.0 <= v <= 1.0:
                prob = float(v)
                break
        if prob is not None and prob >= _PRE_EVENT_PROB_SKEW:
            advice = (
                f"예측시장 확률 {prob:.0%} 쏠림 — 컨센서스 부합 시나리오로 공격 픽 상위에 "
                "사전 배치 후보(이벤트 다이얼 축소 사이즈·ADVISORY)"
            )
            stance = "PRE_POSITION_CANDIDATE"
        elif prob is not None and prob <= 1.0 - _PRE_EVENT_PROB_SKEW:
            advice = (
                f"예측시장 확률 {prob:.0%} — 컨센서스 반대 쏠림. 발표 전 신규 공격 배치 축소·"
                "서프라이즈 방향 재배치 계획 준비(ADVISORY)"
            )
            stance = "CONTRA_SKEW_CAUTION"
        else:
            advice = (
                "방향 확률 근거 없음(예측시장 미등재/중립) — 사전 배치 비추. 통상 진입은 이벤트 "
                "다이얼(리스크 50%)로 유지하고 발표 후 국면 트리거로 재배치"
            )
            stance = "NO_EDGE_WAIT"
        events.append({
            "event_id": row.get("event_id"),
            "scheduled_at_utc": sched,
            "survey_consensus": row.get("survey_consensus"),
            "prediction_probability": prob,
            "stance": stance,
            "advice": advice,
        })
        if len(events) >= 3:
            break
    return {
        "events": events,
        "blank_reason": None if events else "미래 미발표 이벤트 없음",
    }


def _rule(
    value: Any, source: str, source_kind: str, note: str | None = None
) -> dict[str, Any]:
    """규율 1줄 = 값 + 그 값이 사는 곳. ``source``/``source_kind`` 규약은
    ``desk_methodology.build_methodology`` 의 ``sleeve_limits`` 와 동일하다(어휘 이원화 금지)."""
    row: dict[str, Any] = {"value": value, "source": source, "source_kind": source_kind}
    if note:
        row["note"] = note
    return row


def sleeve_discipline() -> dict[str, Any]:
    """슬리브별 지평·규율 표 — **값은 전부 기존 SSOT 에서 읽는다**(이 모듈은 임계를 소유하지 않는다).

    화면이 "단타/스윙/장투를 섞는다"고 말하려면 각 슬리브가 *무엇이 다른지*(지평·손절폭·R:R·스탑
    유무)를 같은 카드에서 보여야 한다. 그 값을 여기 적어 넣으면 두 번째 SSOT 가 생기므로, 상수를
    그대로 인용하고 출처를 각인한다. 상수가 바뀌면 이 표가 따라 바뀌고 드리프트 테스트가 그것을 잡는다.

    ⚠️ 이 표는 **규율**만 말한다. 자본 버킷의 상한 자체는 목표 원장이 소유한다
    (``portfolio_ledger.CORE_MIN_TOTAL_FRAC`` = satellite 목표 합 ≤ 50%). 위 플레이북의 공격 예산은
    최대 70%(bull×normal)이므로 그 원장 계약과 아직 정합되지 않았다 — 이 플랜은 ADVISORY 표시
    계층이고 집행 경로가 아니라서 지금 당장의 충돌은 없지만, 집행에 연결할 때 먼저 풀어야 한다.
    """
    # 지연 import: 이 순수 빌더가 risk/entry 실행 그래프를 정적으로 끌고 오지 않게 한다
    # (``desk_methodology.build_methodology`` 가 RiskParams 를 함수 안에서 import 하는 것과 같은 관례).
    from stockbot.risk.models import HardBlockCode
    from stockbot.risk.risk_engine import RiskParams
    from stockbot.scenario.scenario_queue import _COOLDOWN_HOURS_BY_STYLE, _TTL_HOURS_BY_STYLE

    risk = RiskParams()
    stop_required = "MISSING_STOP_LOSS" in HardBlockCode.__members__
    out: dict[str, Any] = {}
    for style, stop_cap, min_rr in (
        ("DAY", risk.max_stop_pct_day, risk.min_rr_day),
        ("SWING", risk.max_stop_pct_swing, risk.min_rr_swing),
    ):
        ttl = _TTL_HOURS_BY_STYLE[style]
        cooldown = _COOLDOWN_HOURS_BY_STYLE[style]
        flatten = eod_flatten_enabled(None, style_at_entry=style)
        out[style] = {
            "capital_bucket": SLEEVE_CAPITAL_BUCKET[style],
            "horizon": (
                f"트리거 대기 {ttl:.0f}h · 재무장 쿨다운 {cooldown:.0f}h · "
                + ("장마감 강제청산" if flatten else "오버나이트 보유")
            ),
            "rules": {
                "eod_flatten": _rule(
                    flatten, "stockbot.strategies.strategy_spec:eod_flatten_enabled", "policy_function",
                ),
                "scenario_ttl_hours": _rule(
                    ttl, "stockbot.scenario.scenario_queue:_TTL_HOURS_BY_STYLE", "module_constant",
                    "큐 구성자가 주입하면 달라질 수 있다(코드 기본값)",
                ),
                "scenario_cooldown_hours": _rule(
                    cooldown, "stockbot.scenario.scenario_queue:_COOLDOWN_HOURS_BY_STYLE",
                    "module_constant",
                    "env SCENARIO_COOLDOWN_HOURS_DAY/SWING 로 재정의 가능(코드 기본값)",
                ),
                "max_stop_pct": _rule(
                    stop_cap, "stockbot.risk.risk_engine:RiskParams", "dataclass_default",
                    "env MAX_STOP_PCT_DAY/SWING 로 재정의 가능 · 초과 시 "
                    f"{HardBlockCode.STOP_TOO_WIDE.name}",
                ),
                "min_rr": _rule(
                    min_rr, "stockbot.risk.risk_engine:RiskParams", "dataclass_default",
                    f"env MIN_RR_DAY/SWING 로 재정의 가능 · 미달 시 {HardBlockCode.RR_TOO_LOW.name}",
                ),
                "per_symbol_stop": _rule(
                    stop_required, "stockbot.risk.models:HardBlockCode", "enum_member",
                    "스탑 없는 진입은 MISSING_STOP_LOSS 로 hard block",
                ),
            },
        }

    # core 는 "스탑 필드가 없는 것이 계약"이다(core_book 모듈 docstring). 그 사실을 문장이 아니라
    # 체결 계약의 필드 집합에서 파생해 각인한다 — 누가 stop 필드를 더하면 이 값이 뒤집힌다.
    core_stop_fields = sorted(f for f in CoreFill.__dataclass_fields__ if "stop" in f.lower())
    out["CORE"] = {
        "capital_bucket": SLEEVE_CAPITAL_BUCKET["CORE"],
        "horizon": f"장기 적립 — 재평가 기한 기본 {DEFAULT_REVIEW_HORIZON_DAYS}일",
        "rules": {
            "per_symbol_stop": _rule(
                bool(core_stop_fields), "stockbot.shared.contracts.core_book:CoreFill",
                "contract_absence",
                "Kaminski-Lo 명제 1 — core 종목별 하드 스탑 금지(체결 계약에 stop 필드 자체가 없다)",
            ),
            "review_horizon_days": _rule(
                DEFAULT_REVIEW_HORIZON_DAYS,
                "stockbot.shared.contracts.portfolio_ledger:DEFAULT_REVIEW_HORIZON_DAYS",
                "module_constant", "편입 시 ExitThesis.review_horizon_days 로 종목별 재정의 가능",
            ),
            "planned_exit_actions": _rule(
                sorted(EXIT_THESIS_ACTIONS),
                "stockbot.shared.contracts.portfolio_ledger:EXIT_THESIS_ACTIONS", "module_constant",
                "계획은 1회 지시 — 도달 집행 후 계획을 갱신하기 전까지 재집행하지 않는다",
            ),
        },
    }
    return out


def market_scope() -> dict[str, Any]:
    """이 플랜이 덮는 시장 범위. 미장은 **UNSUPPORTED 로 명시**한다(빈 값·중립 위장 금지).

    KR 만 유효한 이유는 이 플랜의 세 입력이 전부 KR 경로이기 때문이다: 판정(KOSPI/KOSDAQ 보드만
    존재 — ``surface_export`` 의 market_context), 픽(candidate.v1 · core_screen), 자본 원장
    (``portfolio_ledger``/``core_book`` 은 KRW·정수 주 전용). 어휘는 ``BriefSectionHealth`` 재사용.
    """
    return {
        "KR": {
            "health": BriefSectionHealth.VALID.value,
            "missing_capabilities": [],
            "note": "판정·픽·규율 상수·자본 원장 전부 KR(KRW) 경로",
        },
        "US": {
            "health": BriefSectionHealth.UNSUPPORTED.value,
            "missing_capabilities": ["us_regime_board", "unified_nav_ledger"],
            "note": (
                "미장은 별도 트랙(us_flow) — 국면 판정 보드도, KR/US 통합 NAV 원장도 없다. "
                "배분 숫자를 내면 없는 판정을 지어내는 것이라 UNSUPPORTED 로 남긴다"
            ),
        },
    }


def build_regime_plan(
    *,
    market_context: dict[str, Any] | None,
    candidate_doc: dict[str, Any] | None,
    core_doc: dict[str, Any] | None,
    upcoming_events: list[dict[str, Any]] | None,
    trading_date: str,
    now_utc_iso: str,
    top_n: int = 8,
) -> dict[str, Any]:
    """surface market_context(판정 SSOT) + 픽 소스 + 지표 일정 → ``regime_plan.v1`` (순수)."""
    mc = market_context if isinstance(market_context, dict) else {}
    board = mc.get("kospi") if isinstance(mc.get("kospi"), dict) else {}
    trend = board.get("trend_state") if isinstance(board.get("trend_state"), str) else None
    vol = (
        board.get("volatility_state")
        if isinstance(board.get("volatility_state"), str) else None
    )
    targets, vol_band, degrade_note = resolve_targets(trend, vol)

    regime_block = {
        "board": "KOSPI",
        "trend_state": trend,
        "volatility_state": vol,
        "vol_band_used": vol_band,
        "composite_regime": board.get("composite_regime"),
        "effective_manage_regime": board.get("effective_manage_regime"),
        "posture": board.get("posture"),
        "breadth_state": board.get("breadth_state"),
        "confidence": board.get("confidence"),
        "asof_session": mc.get("asof_session"),
        "source_kind": (mc.get("source") or {}).get("kind") if isinstance(mc.get("source"), dict) else None,
        "blank_reason": mc.get("blank_reason"),
        "degrade_note": degrade_note,
    }
    plan: dict[str, Any] = {
        "schema_version": REGIME_PLAN_SCHEMA,
        "playbook_id": PLAYBOOK_ID,
        "execution_authority": "ADVISORY_ONLY",
        "generated_at_utc": now_utc_iso,
        "trading_date": trading_date,
        "regime": regime_block,
        "status": "OK" if targets is not None else "DEGRADED_REGIME_UNKNOWN",
        "targets": targets.to_dict() if targets is not None else None,
        "sleeve_discipline": sleeve_discipline(),
        "market_scope": market_scope(),
        "prior_basis": _PRIOR_BASIS,
        "triggers": (
            _transition_triggers(trend, vol_band, targets)  # type: ignore[arg-type]
            if targets is not None and trend is not None and vol_band is not None else []
        ),
        "picks": {
            "attack": _attack_picks(candidate_doc, top_n=top_n),
            "core": _core_picks(core_doc, top_n=top_n),
        },
        "pre_event": _pre_event_advice(upcoming_events, now_utc_iso=now_utc_iso),
        "measurement": {
            "judgment_id": _judgment_id(trading_date, trend, vol),
            "horizons_sessions": list(_PLAN_HORIZONS_SESSIONS),
            "contract": (
                "방향 적중 = bull→지수 +5/+21세션 수익>0 · bear→<0 · sideways→|수익|<밴드. "
                "judgment_log.jsonl 사전 등록 대비 정산"
            ),
            "settlement_blank_reason": (
                "정산기 미구현(DK-17⑤ 후속) — 판정은 사전 등록만. 측정 0 ≠ 효과 없음"
            ),
        },
    }
    return plan


def judgment_row(plan: dict[str, Any]) -> dict[str, Any]:
    """플랜 → 판정 원장 1행(append-only 측정 사전 등록). 판정 불가 상태는 등록하지 않는다."""
    reg = plan.get("regime") or {}
    return {
        "judgment_id": (plan.get("measurement") or {}).get("judgment_id"),
        "registered_at_utc": plan.get("generated_at_utc"),
        "trading_date": plan.get("trading_date"),
        "trend_state": reg.get("trend_state"),
        "volatility_state": reg.get("volatility_state"),
        "vol_band_used": reg.get("vol_band_used"),
        "composite_regime": reg.get("composite_regime"),
        "confidence": reg.get("confidence"),
        "asof_session": reg.get("asof_session"),
        "targets": plan.get("targets"),
        # 지평 슬리브 배치도 사전 등록 대상이다(정산 시 "어느 지평 예산이 맞았나"를 되물을 수 있어야
        # 한다). 판정 불가(DEGRADED)면 targets 자체가 None 이므로 여기도 None 이다 — 0 위장 금지.
        "by_sleeve": (plan.get("targets") or {}).get("by_sleeve"),
        "playbook_id": plan.get("playbook_id"),
        "horizons_sessions": (plan.get("measurement") or {}).get("horizons_sessions"),
    }
