"""STR-8 — 주간 회고(일요일) producer. `STRATEGY.md` §13 의 7절을 **원장 사실로만** 조립한다.

§11 이 못박은 성격: *"주간 회고는 규칙 변경 장치가 아니라 **실행 준수 점검 장치**"*. 그래서 이
모듈은 어떤 임계·가중·파라미터도 바꾸지 않는다 — 분류·집계·기한 판정만 하고, 규칙 변경은
``rule_change_proposals`` 에 **제안으로만** 싣는다(적용은 월간 판정 창, §11 "월간 변경 창").

입력(전부 이미 디스크에 있다 — 새 fetch 0):
  · ``<ledger_partition>/trade_events*.jsonl`` → ClosedTrade (``shadow_trade_summary`` 로더 공유)
  · ``<ledger_partition>/entry_deny-*.jsonl`` → 진입 거절 사유 분포(§13 "규칙 준수율"의 분모 밖
    맥락 — 무엇이 막혔나)
  · ``<ledger_partition>/review_agenda-*.jsonl`` → 자본보존 경고·실적 재평가 의제(S3-b·STR-10)
  · ``data/learning/capital_samples/*.json`` + ``capital_flows-*.jsonl`` → NAV·입금 사건(STR-1)
  · ``data/state/holding_events.v1.json`` → 보유 이벤트·ACCUMULATE 재평가 기한(STR-9·STR-10)
  · ``data/observe/candidates/KR_*.json`` → 다음 주 관심종목(등급 A 잔여)

**LLM 을 부르지 않는다**: §13 이 "원장 사실만, LLM 은 요약·날조 금지"라고 못박았고, 이 산출은
기계 분류(어떤 손실이 규칙 위반인가)가 본체다. 서술이 필요한 자리는 EOD 브리핑
(``eod_review_brief``)이 이미 소유한다 — 이 모듈은 그 일일 3축(매매 복기·자가 점검·owner 보완
요청)을 **주 단위 사실 집계**로 승계한다(``daily_review_rollup``).

**trade-inert · never-raises 아님**: 산출 실패는 호출자(러너 일요일 슬롯)의 슬롯 재시도 경로로
올라간다 — 조용한 빈 회고보다 실패가 정직하다. 파일 부재·표본 0 은 실패가 아니라 사유다.
"""
from __future__ import annotations

import json
import math
from collections import defaultdict
from collections.abc import Iterable, Sequence
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.learning.measurement.shadow_trade_summary import (
    exit_date,
    gross_pnl,
    load_shadow_closed_trades,
    net_pnl,
    net_r,
)
from stockbot.markets.kr.calendar.market_session import KST as _KST
from stockbot.shared.contracts.trade_journal import ClosedTrade, TradeStatus
from stockbot.shared.paths import (
    candidates_dir,
    entry_deny_log_path,
    holding_events_path,
    review_agenda_log_path,
    weekly_review_dir,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.log_partition import dated_log_partition_paths
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)

WEEKLY_REVIEW_SCHEMA = "weekly_review.v1"

#: 손실 4분류. §13 은 ①규칙 위반 ②규칙 준수했으나 규칙이 틀림 ③정상 분산 세 가지를 말하는데,
#: §11 의 측정 모집단 계약이 **제외 청산사유**(alpha_eligible=False)를 따로 떼어놓으므로 그것을
#: 네 번째 통으로 둔다 — 셋 중 하나에 섞으면 "규칙이 틀렸다"는 판정이 데이터 결함으로 오염된다.
BUCKET_RULE_VIOLATION = "rule_violation"
BUCKET_RULE_WRONG = "rule_wrong"
BUCKET_NORMAL_VARIANCE = "normal_variance"
BUCKET_DATA_DEFECT = "data_execution_defect"
LOSS_BUCKETS = (
    BUCKET_RULE_VIOLATION, BUCKET_RULE_WRONG, BUCKET_NORMAL_VARIANCE, BUCKET_DATA_DEFECT,
)

#: 규칙 위반 판정 사유 코드(원장만으로 재현 가능한 **불변식 위반**만).
VIOLATION_RISK_BUDGET = "risk_budget_exceeded"
VIOLATION_STOP_LOWERED = "stop_lowered"
#: 손실이 1R 예산의 이 배수를 넘으면 "집행이 명세와 다르다"로 올린다. 1.0 이 아닌 이유 = 슬리피지·
#: 갭으로 1R 을 조금 넘기는 것은 정상 범위이고, 1.5R 은 그 폭을 넘어선 값이다 [prior].
#: ⚠️ 이 판정은 **고발이 아니라 의제**다 — 갭 하락은 코드 결함 없이도 이 값을 넘길 수 있고,
#: 원장만으로 둘을 가르지 못한다. 회고의 일은 사람이 그 건을 보게 만드는 것이다.
RISK_BUDGET_VIOLATION_R = 1.5
#: stop 하향 판정의 가격 허용오차(원). 호가 단위 반올림·부동소수 잔차를 위반으로 읽지 않는다.
#: 이 값을 넘는 하향은 §7 불변식(``raise_only``) 위반이라 코드 결함 외의 설명이 없다.
STOP_LOWERED_TOLERANCE_KRW = 0.5
#: "규칙이 틀렸다"(②)로 올리기 위한 셋업 최소 표본. 1~2건은 분산이라 반응하면 노이즈 과적합(§13).
RULE_WRONG_MIN_SAMPLE = 3


def iso_week_key(day: date) -> str:
    iso = day.isocalendar()
    return f"{iso.year}-W{iso.week:02d}"


def review_period(day: date) -> tuple[date, date]:
    """``day`` 가 속한 ISO 주(월~일)의 (시작, 끝).

    일요일 10:00 에 돌면 그 주는 **이미 닫혀 있다**(KR·US 둘 다 주말). 그래서 다음 주로 넘기지
    않고 지금 속한 주를 본다 — 회고 대상은 방금 끝난 5거래일이다.
    """
    monday = day - timedelta(days=day.weekday())
    return monday, monday + timedelta(days=6)


def monthly_decision_window(day: date) -> dict[str, Any]:
    """월 첫 일요일 = 규칙 변경 판정 창(§12 "매월 첫 일요일 월간 판정")."""
    first = day.replace(day=1)
    offset = (6 - first.weekday()) % 7          # weekday(): 월=0 … 일=6
    first_sunday = first + timedelta(days=offset)
    return {
        "is_window": day == first_sunday,
        "month": f"{day.year:04d}-{day.month:02d}",
        "first_sunday": first_sunday.isoformat(),
    }


def _in_period(trade: ClosedTrade, start: date, end: date) -> bool:
    day = exit_date(trade)
    if day is None:
        return False
    try:
        parsed = date.fromisoformat(day)
    except ValueError:
        return False
    return start <= parsed <= end


def _realized(trade: ClosedTrade) -> float | None:
    """이 거래의 손익(net 우선, 없으면 gross). 둘 다 없으면 None(분류 제외)."""
    value = net_pnl(trade)
    return value if value is not None else gross_pnl(trade)


def _violation_reasons(trade: ClosedTrade) -> list[str]:
    """원장만으로 재현되는 규칙 위반 사유(없으면 빈 목록)."""
    reasons: list[str] = []
    r = net_r(trade)
    if r is not None and r <= -RISK_BUDGET_VIOLATION_R:
        reasons.append(VIOLATION_RISK_BUDGET)
    # §7 불변식: 롱 스탑은 **올릴 수만 있다**. 청산 시 최종 스탑이 진입 스탑보다 낮으면 그건
    # 시장 사건이 아니라 집행이 명세를 어긴 것이다(계약상 PositionError 가 나야 하는 상태).
    # ⚠️ 계획 1R vs 정산 1R 의 차이(planned_risk_per_share vs risk_per_share)는 **위반이 아니다**
    # — 진입 체결가가 계획가와 다르면 정상적으로 벌어지는 분모 차이라(U7-i 주석) 그것을 위반으로
    # 세면 사다리·슬리피지 거래가 전부 오탐으로 잡힌다.
    outcome = trade.outcome
    final_stop = getattr(outcome, "final_stop_price_krw", None) if outcome else None
    initial_stop = trade.entry.initial_stop_price_krw
    if (
        isinstance(final_stop, (int, float)) and isinstance(initial_stop, (int, float))
        and math.isfinite(final_stop) and math.isfinite(initial_stop)
        and final_stop > 0 and initial_stop > 0
        and (initial_stop - final_stop) > STOP_LOWERED_TOLERANCE_KRW
    ):
        reasons.append(VIOLATION_STOP_LOWERED)
    return reasons


def _trade_row(trade: ClosedTrade, *, bucket: str, reasons: Sequence[str]) -> dict[str, Any]:
    outcome = trade.outcome
    return {
        "trade_id": trade.entry.trade_id,
        "symbol": trade.entry.symbol,
        "setup": trade.entry.setup_archetype,
        "strategy_id": trade.entry.strategy_id,
        "exit_reason": outcome.exit_reason.value if outcome is not None else None,
        "exit_date": exit_date(trade),
        "net_krw": net_pnl(trade),
        "gross_krw": gross_pnl(trade),
        "net_r": net_r(trade),
        "bucket": bucket,
        "reasons": list(reasons),
    }


def classify_losses(trades: Sequence[ClosedTrade]) -> dict[str, Any]:
    """§13 손실 분류 — 4통 + 규칙 준수율의 분모.

    판정 순서(겹치면 앞이 이긴다): ④데이터·집행 결함(측정 제외 사유) → ①규칙 위반 →
    ②규칙이 틀림(같은 셋업 반복 손실) → ③정상 분산.

    **분류 버킷은 손실만, 위반 판정은 청산 전수**다: 1R 예산 초과·스톱 하향은 결과와 무관한
    집행 위반이고, 수익으로 끝난 위반을 세지 않으면 준수율이 실제보다 높게 나온다(규칙 준수
    점검 장치가 운 좋은 위반을 못 본다·§11).
    """
    closed = [t for t in trades if t.status == TradeStatus.CLOSED and t.outcome is not None]
    losses = [t for t in closed if (_realized(t) or 0.0) < 0.0]
    # ②판정을 위한 셋업 코호트: 이 주간의 alpha_eligible 거래만(손실·이익 모두).
    by_setup_r: dict[str, list[float]] = defaultdict(list)
    for trade in closed:
        if not trade.alpha_eligible:
            continue
        value = net_r(trade)
        if value is not None and trade.entry.setup_archetype:
            by_setup_r[trade.entry.setup_archetype].append(value)
    negative_setups = {
        setup for setup, values in by_setup_r.items()
        if len(values) >= RULE_WRONG_MIN_SAMPLE and sum(values) < 0.0
    }

    # 위반 판정 = **측정 가능한 청산 전수**(손익 부호 무관). 준수율의 분자가 여기서 나온다.
    violation_rows: list[dict[str, Any]] = []
    violating_ids: set[str] = set()
    for trade in closed:
        if not trade.alpha_eligible:
            continue
        reasons = _violation_reasons(trade)
        if not reasons:
            continue
        violating_ids.add(trade.entry.trade_id)
        violation_rows.append(
            _trade_row(trade, bucket=BUCKET_RULE_VIOLATION, reasons=reasons)
        )

    buckets: dict[str, list[dict[str, Any]]] = {name: [] for name in LOSS_BUCKETS}
    for trade in losses:
        if not trade.alpha_eligible:
            reason = trade.outcome.exit_reason.value if trade.outcome else "unknown"
            buckets[BUCKET_DATA_DEFECT].append(
                _trade_row(trade, bucket=BUCKET_DATA_DEFECT, reasons=[reason])
            )
            continue
        violations = _violation_reasons(trade)
        if violations:
            buckets[BUCKET_RULE_VIOLATION].append(
                _trade_row(trade, bucket=BUCKET_RULE_VIOLATION, reasons=violations)
            )
        elif trade.entry.setup_archetype in negative_setups:
            buckets[BUCKET_RULE_WRONG].append(_trade_row(
                trade, bucket=BUCKET_RULE_WRONG,
                reasons=[f"setup_cohort_negative:{trade.entry.setup_archetype}"],
            ))
        else:
            buckets[BUCKET_NORMAL_VARIANCE].append(
                _trade_row(trade, bucket=BUCKET_NORMAL_VARIANCE, reasons=[])
            )
    eligible = [t for t in closed if t.alpha_eligible]
    return {
        "closed_total": len(closed),
        "eligible_total": len(eligible),
        "loss_total": len(losses),
        "buckets": buckets,
        "counts": {name: len(rows) for name, rows in buckets.items()},
        "negative_setups": sorted(negative_setups),
        # 청산 전수 위반(수익 거래 포함) — 준수율·행동 항목의 소스.
        "violations": violation_rows,
        "violation_total": len(violation_rows),
        "compliance_rate": (
            None if not eligible else round(1.0 - len(violating_ids) / len(eligible), 4)
        ),
        "compliance_blank_reason": (
            None if eligible else "이번 주 측정 가능한 청산이 없어 준수율을 만들지 않습니다."
        ),
        "action_items": violation_rows + buckets[BUCKET_RULE_WRONG],
    }


def hypothesis_scoreboard(trades: Sequence[ClosedTrade]) -> dict[str, Any]:
    """§13 가설 스코어보드 — setup · strategy 축 net R(표본·평균·합).

    §11 의 측정 모집단 계약(alpha_eligible ∧ 유한 net R)을 그대로 쓴다. 승격 판정은 하지 않는다
    (그건 cohort/promotion 리포트 소관이고, 주 단위 표본으로 할 일이 아니다).
    """
    eligible = [
        t for t in trades
        if t.status == TradeStatus.CLOSED and t.alpha_eligible and net_r(t) is not None
    ]

    def by(axis: str) -> list[dict[str, Any]]:
        grouped: dict[str, list[float]] = defaultdict(list)
        for trade in eligible:
            key = getattr(trade.entry, axis, None) or "UNKNOWN"
            grouped[str(key)].append(float(net_r(trade)))
        rows = [
            {
                "key": key,
                "n": len(values),
                "net_r_sum": round(sum(values), 4),
                "net_r_avg": round(sum(values) / len(values), 4),
                "wins": sum(1 for v in values if v > 0),
            }
            for key, values in grouped.items()
        ]
        rows.sort(key=lambda row: (-row["n"], row["key"]))
        return rows

    return {
        "sample": len(eligible),
        "blank_reason": (
            None if eligible
            else "net R 을 가진 측정 대상 청산이 이번 주 0건입니다(표본 부족 — 방향 언급 금지)."
        ),
        "by_setup": by("setup_archetype"),
        "by_strategy": by("strategy_id"),
    }


def _read_jsonl_rows(base: Path, *, start: date, end: date, date_key: str) -> list[dict]:
    """일자파티션 jsonl 에서 기간 내 행만(손상 라인 skip · 표시·회고 전용)."""
    rows: list[dict] = []
    for path in dated_log_partition_paths(base.parent, base.stem):
        try:
            text = path.read_text(encoding="utf-8")
        except OSError:
            continue
        for line in text.splitlines():
            line = line.strip()
            if not line:
                continue
            try:
                row = json.loads(line)
            except ValueError:
                continue
            if not isinstance(row, dict):
                continue
            stamp = str(row.get(date_key) or row.get("at_utc") or "")[:10]
            try:
                day = date.fromisoformat(stamp)
            except ValueError:
                continue
            if start <= day <= end:
                rows.append(row)
    return rows


def deny_rollup(ledger_partition_dir: Path, *, start: date, end: date) -> dict[str, Any]:
    """진입 거절 사유 분포(무엇이 이번 주 진입을 막았나). 원장 부재 = 0건 + 사유."""
    rows = _read_jsonl_rows(
        entry_deny_log_path(ledger_partition_dir), start=start, end=end, date_key="trading_date",
    )
    counts: dict[str, int] = defaultdict(int)
    for row in rows:
        counts[str(row.get("reason") or row.get("stage") or "UNKNOWN")] += 1
    return {
        "total": len(rows),
        "by_reason": [
            {"reason": key, "n": value}
            for key, value in sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))
        ],
        "blank_reason": None if rows else "이번 주 진입 거절 원장 행이 없습니다.",
    }


def agenda_rollup(ledger_partition_dir: Path, *, start: date, end: date) -> list[dict[str, Any]]:
    """회고 의제 원장(자본보존 경고·실적 재평가) 이번 주 행 — 그대로 싣는다(재해석 0)."""
    rows = _read_jsonl_rows(
        review_agenda_log_path(ledger_partition_dir), start=start, end=end, date_key="trading_date",
    )
    rows.sort(key=lambda row: str(row.get("at_utc") or ""))
    return rows


def _holding_events(state_dir: Path) -> dict[str, Any]:
    events = read_json_or_none(holding_events_path(state_dir))
    return events if isinstance(events, dict) else {}


def _grade_a_watchlist(observe_dir: Path, *, held: Iterable[str]) -> dict[str, Any]:
    """다음 주 관심종목 = 최신 후보 파일의 등급 A 중 **아직 보유하지 않은** 종목."""
    try:
        files = sorted(candidates_dir(observe_dir).glob("KR_*.json"))
    except OSError:
        files = []
    if not files:
        return {"rows": [], "blank_reason": "후보 파일이 없습니다(스캔 미산출)."}
    doc = read_json_or_none(files[-1])
    if not isinstance(doc, dict):
        return {"rows": [], "blank_reason": f"최신 후보 파일을 읽지 못했습니다({files[-1].name})."}
    held_set = set(held)
    rows = []
    for row in doc.get("candidates") or []:
        if not isinstance(row, dict):
            continue
        grade = ((row.get("candidate_grade") or {}) or {}).get("grade")
        symbol = row.get("symbol")
        if grade == "A" and isinstance(symbol, str) and symbol not in held_set:
            rows.append({"symbol": symbol, "rank": row.get("rank"), "grade": grade})
    return {
        "source_file": files[-1].name,
        "rows": rows,
        "blank_reason": None if rows else "최신 후보 파일에 미보유 A 등급이 없습니다.",
    }


def build_weekly_review(
    *,
    trades: Sequence[ClosedTrade],
    ledger_partition_dir: Path,
    learning_dir: Path,
    state_dir: Path,
    observe_dir: Path,
    nominal_equity_krw: float | None,
    today: date,
) -> dict[str, Any]:
    """§13 7절 + 강제 의제 = ``weekly_review.v1`` 1건(순수 조립 — 파일 쓰기는 호출자)."""
    from stockbot.portfolio.toss_account_ledger import build_capital_view

    start, end = review_period(today)
    period_trades = [t for t in trades if _in_period(t, start, end)]
    losses = classify_losses(period_trades)
    scoreboard = hypothesis_scoreboard(period_trades)
    events = _holding_events(state_dir)
    axes = events.get("axes") or {}
    reviews = ((axes.get("accumulate_review") or {}).get("rows")) or []
    expired = [row for row in reviews if isinstance(row, dict) and row.get("due")]
    agenda = agenda_rollup(ledger_partition_dir, start=start, end=end)
    capital = build_capital_view(
        learning_dir=learning_dir,
        nominal_equity_krw=nominal_equity_krw,
        nominal_source="equity_curve.equity_base_krw",
    )
    held = list(events.get("symbols") or [])
    # 강제 의제 = 원장 경고 + 기한 만료 ACCUMULATE(§7-2 "주간 회고가 만료 항목을 강제 의제로").
    # ``enforced`` = 이 항목이 **자동으로 집행되는가**. 전 항목 False 다 — 이 모듈은 분류·집계만
    # 하고 어떤 게이트도 닫지 않는다(§11 "규칙 변경 장치가 아니라 실행 준수 점검 장치").
    forced_agenda: list[dict[str, Any]] = [
        {"kind": row.get("kind"), "source": row.get("source"), "detail": row.get("detail"),
         "trading_date": row.get("trading_date"), "enforced": False}
        for row in agenda
    ]
    forced_agenda.extend({
        "kind": "accumulate_review_due",
        "source": "holding_events",
        "detail": (
            f"{row.get('symbol')} 재평가 기한 경과(next_review_at={row.get('next_review_at')}"
            + (", hard_review_at 경과" if row.get("hard_due") else "")
            + ") — §7-2 신규 트랜치 매수 정지는 **정지 미배선**이라 수동 판단이 필요합니다"
            "(STR-10 잔여)"
        ),
        "trading_date": today.isoformat(),
        "enforced": False,
    } for row in expired)

    return {
        "schema_version": WEEKLY_REVIEW_SCHEMA,
        "week": iso_week_key(today),
        "period": {"start": start.isoformat(), "end": end.isoformat()},
        "generated_at_utc": utc_now_iso(),
        "monthly_decision_window": monthly_decision_window(today),
        "loss_classification": losses,
        "rule_compliance": {
            "compliance_rate": losses["compliance_rate"],
            "blank_reason": losses["compliance_blank_reason"],
            # 손실 버킷이 아니라 **전수 위반**이다(수익으로 끝난 위반도 준수율 분자에 든다).
            "violations": losses["violations"],
            "entry_denies": deny_rollup(ledger_partition_dir, start=start, end=end),
        },
        "hypothesis_scoreboard": scoreboard,
        "position_review": {
            "symbols": held,
            "accumulate_reviews": reviews,
            "events": axes,
        },
        "portfolio": capital,
        "next_week": {
            "watchlist": _grade_a_watchlist(observe_dir, held=held),
            "event_calendar": {
                axis: {"status": body.get("status"), "rows": body.get("rows") or [],
                       "blank_reason": body.get("blank_reason")}
                for axis, body in axes.items()
                if isinstance(body, dict)
            },
        },
        "forced_agenda": forced_agenda,
        # §13 "규칙 변경 제안 — ②로 분류된 항목만. 적용은 월간 판정 창에서만".
        # 이 producer 는 **제안 문장을 만들지 않는다**: ②로 분류된 셋업 목록을 그대로 올리고
        # 판단은 사람이 한다(승인 전 파라미터 변경 0 = §11 evidence-only).
        "rule_change_proposals": [
            {
                "setup": setup,
                "evidence": "이번 주 net R 합계 음수 · 표본 >= "
                            f"{RULE_WRONG_MIN_SAMPLE}",
                "apply_window": "monthly_decision_window",
                "status": "PROPOSED_ONLY",
            }
            for setup in losses["negative_setups"]
        ],
        # 구 일일 복기 3축(SH-8.3)의 주 단위 승계 — 서술이 아니라 사실 집계다.
        "daily_review_rollup": {
            "trade_recap": {
                "closed": losses["closed_total"],
                "losses": losses["loss_total"],
                "net_krw": round(
                    sum(v for v in (net_pnl(t) for t in period_trades) if v is not None), 2,
                ),
            },
            "self_audit": {
                "data_execution_defects": losses["counts"][BUCKET_DATA_DEFECT],
                "capital_status": capital.get("status"),
                "holding_events_axes": {
                    axis: (body or {}).get("status") for axis, body in axes.items()
                },
            },
            "owner_asks": [row["detail"] for row in forced_agenda if row.get("detail")],
        },
    }


def refresh_weekly_review(
    *,
    learning_dir: str | Path,
    ledger_partition_dir: str | Path,
    state_dir: str | Path,
    observe_dir: str | Path | None = None,
    nominal_equity_krw: float | None = None,
    now: datetime | None = None,
) -> dict[str, Any]:
    """주간 회고 1건을 조립해 ``data/learning/weekly_review/<주 끝 날짜>.json`` 에 영속.

    ``nominal_equity_krw`` 미주입이면 자본곡선 원장의 ``equity_base_krw`` 를 읽는다(명목자본
    SSOT 를 이 모듈이 재정의하지 않는다). 읽히지 않으면 괴리 계산만 비고 나머지는 그대로 난다.

    ``now`` 미주입이면 **KST 현재**다. 이 산출의 주 경계는 거래일(KST)이라 tz 없는 로컬 시계를
    쓰면 다른 tz 의 호스트에서 일요일 10:00 슬롯이 전 주 파일을 덮어쓴다.
    """
    from stockbot.shared.paths import DATA_OBSERVE_DIR

    moment = now or datetime.now(_KST)
    today = moment.date()
    ledger_dir = Path(ledger_partition_dir)
    learning = Path(learning_dir)
    if nominal_equity_krw is None:
        nominal_equity_krw = _nominal_equity_from_curve(learning, ledger_dir.name)
    review = build_weekly_review(
        trades=load_shadow_closed_trades(ledger_dir),
        ledger_partition_dir=ledger_dir,
        learning_dir=learning,
        state_dir=Path(state_dir),
        observe_dir=Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR),
        nominal_equity_krw=nominal_equity_krw,
        today=today,
    )
    dest = weekly_review_dir(learning) / f"{review['period']['end']}.json"
    write_json(dest, review)
    log.info(
        "weekly_review_written",
        extra={"path": str(dest), "week": review["week"], "agenda": len(review["forced_agenda"])},
    )
    return review


def _nominal_equity_from_curve(learning_dir: Path, mode: str) -> float | None:
    """자본곡선 원장의 마지막 ``equity_base_krw``(명목자본 SSOT). 판독 실패 = None."""
    from stockbot.portfolio.equity_curve import load_equity_curve
    from stockbot.shared.paths import equity_curve_path

    try:
        ledger = load_equity_curve(equity_curve_path(learning_dir, mode=mode), mode=mode)
    except Exception as exc:
        log.info("weekly_review_equity_base_unavailable", extra={"error": type(exc).__name__})
        return None
    rows = getattr(ledger, "rows", ())
    if not rows:
        return None
    base = getattr(rows[-1], "equity_base_krw", None)
    return float(base) if isinstance(base, (int, float)) and base > 0 else None


def format_weekly_review_message(review: dict[str, Any]) -> str:
    """텔레그램 요약(§13 "텔레그램 요약") — 숫자는 산출물에서 그대로 인용한다(재계산 0)."""
    losses = review.get("loss_classification") or {}
    counts = losses.get("counts") or {}
    compliance = (review.get("rule_compliance") or {}).get("compliance_rate")
    portfolio = review.get("portfolio") or {}
    window = (review.get("monthly_decision_window") or {}).get("is_window")
    lines = [
        f"[주간 회고] {review.get('week')} "
        f"({(review.get('period') or {}).get('start')}~{(review.get('period') or {}).get('end')})",
        f"청산 {losses.get('closed_total', 0)}건 · 손실 {losses.get('loss_total', 0)}건",
        f"손실 분류 — 규칙위반 {counts.get(BUCKET_RULE_VIOLATION, 0)} · "
        f"규칙오류 {counts.get(BUCKET_RULE_WRONG, 0)} · "
        f"정상분산 {counts.get(BUCKET_NORMAL_VARIANCE, 0)} · "
        f"데이터·집행 {counts.get(BUCKET_DATA_DEFECT, 0)}",
        (
            f"규칙 준수율 {compliance:.1%}" if isinstance(compliance, float)
            else f"규칙 준수율 미산출({losses.get('compliance_blank_reason')})"
        ),
        (
            f"실계좌 NAV {(portfolio.get('latest') or {}).get('nav_krw')}원 · "
            f"명목 대비 {portfolio.get('gap_krw')}원"
            if portfolio.get("gap_krw") is not None
            else f"자본 대조 미산출({portfolio.get('blank_reason')})"
        ),
        f"강제 의제 {len(review.get('forced_agenda') or [])}건",
    ]
    if window:
        lines.append("이번 주는 **월간 판정 창**입니다(규칙 변경은 여기서만).")
    return "\n".join(lines)


__all__ = [
    "BUCKET_DATA_DEFECT",
    "BUCKET_NORMAL_VARIANCE",
    "BUCKET_RULE_VIOLATION",
    "BUCKET_RULE_WRONG",
    "LOSS_BUCKETS",
    "RULE_WRONG_MIN_SAMPLE",
    "WEEKLY_REVIEW_SCHEMA",
    "agenda_rollup",
    "build_weekly_review",
    "classify_losses",
    "deny_rollup",
    "format_weekly_review_message",
    "hypothesis_scoreboard",
    "iso_week_key",
    "monthly_decision_window",
    "refresh_weekly_review",
    "review_period",
]
