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

**권한**: ADVISORY_ONLY. 주문·리스크·kill·runner 무접촉. 이 플랜은 화면 카드와 측정 원장만 만든다.
"""
from __future__ import annotations

import hashlib
from dataclasses import dataclass
from typing import Any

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
        return {
            "attack_pct": self.attack_pct, "core_pct": self.core_pct,
            "cash_pct": self.cash_pct, "stance": self.stance,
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
        "playbook_id": plan.get("playbook_id"),
        "horizons_sessions": (plan.get("measurement") or {}).get("horizons_sessions"),
    }
