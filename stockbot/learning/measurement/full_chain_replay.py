"""Full-chain replay — 전략-시나리오 번들 백테스트 (SB-6, owner 2026-09-04).

owner 계약(HANDOFF-sb6-full-chain-replay.md): "구현한 전략-시나리오 번들을 넣었을 때의
백테스트 결과를 자세하게" — 태그 필터·고정 배리어 근사가 아니라, 라이브가 실제로 도는
판정 체인(후보→시나리오 큐→진입 밴드 상태기계→shadow 진입→관리→청산)을 과거 5분봉
위에서 그대로 돌린다.

재구현 금지(원칙 D) — 이 파일은 **조립만** 한다:
  후보→시나리오   = scenario_intake.reintake_from_candidate_file  (라이브 동일)
  큐 전진/밴드    = ScenarioQueueStore.advance_all / advance_band  (라이브 동일)
  wait-better     = advance_band(wait_enabled=True) 내부 배선       (라이브 동일)
  conviction 강등 = grade_entry + demote_immediate_for_conviction 규칙(B/C→QUEUE)
  진입·관리·청산  = observe_loop._run_shadow_step → ShadowBook      (라이브 동일,
                    발주 코드 0 — shadow_lifecycle 은 broker 를 보유/호출하지 않는다)

look-ahead 규율:
  * 5분봉 라벨 = **종료 시각**(2026-09-04 실측: 09:05 첫 봉 open == 일봉 open,
    15:30 봉 close == 일봉 close, 77봉 = 380/5+1). 라벨 t 의 close 를 t 시점 마크로
    쓰는 것은 안전하고, 시작-시각으로 오독하면 정확히 5분 룩어헤드다.
  * 모든 판정 시각은 봉 라벨(t)로 주입: enqueue(now=)·advance_*(now=)·
    _run_shadow_step(now)·ShadowBook(age_now_fn=) — 벽시계 오염 지점은
    decided_at/evaluated_at 스탬프뿐이며 판정에 쓰이지 않는다(조사 2026-09-04).
  * 코호트는 historical_replay 산출물(as-of 2중 배리어 통과분)만 받는다.

정직 낙인(산출물 summary.limitations 에 항상 실린다):
  * cohort_source=historical_replay_reduced_funnel — 수급·공시·뉴스·장중 provider 부재
    스캔이라 INTRADAY 4종·EVENT_CONTINUATION playbook 은 구조적으로 표본에 없다.
  * mark=5m_close — bid/ask/호가깊이/VI 부재(전부 None-safe: WB_SPREAD 는 어느 family
    정책에도 없음, 깊이는 full-fill 폴백, VI 는 fail-open).
  * news/sector/LLM 해석 축 미평가(news_monitor=None → 라이브 코드가 스스로 skip).
  * rvol/rsi indicator 미공급(None) — 관련 축은 라이브 계약대로 중립.
  * activation 미재생 — 밴드 TRIGGERED 를 격발로 쓰며 EntryEvalRow 는 합성이다.

데이터 창: 5분봉은 2021-07-22 이후만 존재(전수 실측) — 그 이전 코호트는 거부한다.
"""
from __future__ import annotations

import argparse
import json
import sqlite3
import sys
from collections import defaultdict
from datetime import datetime
from pathlib import Path

from stockbot.app.runtime.observe_loop import (
    EntryEvalRow,
    _run_shadow_step,
    make_band_transition_sink,
)
from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.entry.conviction import grade_entry
from stockbot.learning.deny_ledger import deny_stage, filter_deny_stage
from stockbot.markets.kr.calendar.market_session import KST
from stockbot.scenario.scenario_intake import reintake_from_candidate_file
from stockbot.scenario.scenario_queue import ScenarioQueueStore, ScenarioState
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.utils.logging import configure_logging, get_logger
from stockbot.shared.utils.time_utils import (
    is_kr_continuous_session,
    is_kr_manage_session,
)

log = get_logger(__name__)

FIVE_MIN_DATA_START = "2021-07-22"  # bars(5m) 전수 실측 최초일 — 이전 구간은 fail-loud


# ── 5분봉 로드 ────────────────────────────────────────────────────────────────
def _kst_epoch(day: str, hh: int, mm: int) -> int:
    d = datetime.strptime(day, "%Y-%m-%d").replace(hour=hh, minute=mm, tzinfo=KST)
    return int(d.timestamp())


def load_day_bars_5m(
    con: sqlite3.Connection, symbols: list[str], day: str
) -> dict[int, dict[str, tuple]]:
    """{봉 종료 라벨 ts → {symbol → (o,h,l,c,v)}}. bars 심볼 표기는 'A'+코드."""
    lo, hi = _kst_epoch(day, 9, 0), _kst_epoch(day, 15, 40)
    out: dict[int, dict[str, tuple]] = defaultdict(dict)
    for sym in symbols:
        rows = con.execute(
            "SELECT ts, open, high, low, close, volume FROM bars "
            "WHERE symbol=? AND timeframe='5m' AND ts BETWEEN ? AND ? ORDER BY ts",
            (f"A{sym}", lo, hi),
        ).fetchall()
        for ts, o, h, low_, c, v in rows:
            out[ts][sym] = (o, h, low_, c, v)
    return dict(sorted(out.items()))


# ── 리플레이 본체 ─────────────────────────────────────────────────────────────
def replay_cohort(
    *,
    archive: Path,
    cohort_dir: Path,
    risk_budget_krw: float,
    account_equity: float,
) -> dict:
    cohort_files = sorted(cohort_dir.glob("KR_PREMARKET_*.json"))
    if not cohort_files:
        raise SystemExit(f"코호트 파일 없음: {cohort_dir}")

    days = [f.stem.replace("KR_PREMARKET_", "") for f in cohort_files]
    if min(days) < FIVE_MIN_DATA_START:
        raise SystemExit(
            f"코호트 {min(days)} 는 5분봉 데이터 시작({FIVE_MIN_DATA_START}) 이전입니다 — "
            "장중 밴드 재생 불가(일봉 근사는 다른 체결 모델이라 만들지 않는다)."
        )

    out_dir = cohort_dir / "full_chain"
    if out_dir.exists():
        # 이전 실행 산출(큐·shadow_book·trade_events)이 남으면 이벤트가 append 누적되고
        # 포지션이 복원돼 결정론이 깨진다(실측: 재실행에서 trades 11→24) — 통째로 재생성.
        import shutil
        shutil.rmtree(out_dir)
    out_dir.mkdir()
    queue_path = out_dir / "replay_scenario_queue.json"
    store = ScenarioQueueStore(path=queue_path, lock_path=out_dir / "replay_queue.lock")

    # 리플레이 클럭 — ShadowBook age 판정이 벽시계를 보면 전 스냅샷이 stale 로 죽는다
    # (조사 2026-09-04 §6-5). age_now_fn 으로 봉 시각을 주입한다.
    clock = {"now": datetime.strptime(days[0], "%Y-%m-%d").replace(hour=8, tzinfo=KST)}
    book = ShadowBook(
        out_dir,
        run_id=f"fullchain-{cohort_dir.name}",
        risk_budget_krw=risk_budget_krw,
        age_now_fn=lambda: clock["now"],
    )

    # DK-18 S2-①: 밴드 전이 원장 sink — 라이브(mode 파티션)와 같은 규약·같은 스키마로 run 디렉토리에.
    band_transition_sink = make_band_transition_sink(out_dir)

    con = sqlite3.connect(f"file:{archive}?mode=ro", uri=True)
    transitions_log: list[dict] = []
    intake_log: list[dict] = []
    ticks = 0
    try:
        for f, day in zip(cohort_files, days, strict=True):
            # Phase 0 — 프리마켓: 후보 파일 → 시나리오 큐 (라이브 reintake 그대로)
            premarket = datetime.strptime(day, "%Y-%m-%d").replace(
                hour=8, minute=30, tzinfo=KST
            )
            clock["now"] = premarket
            raw = json.loads(f.read_text(encoding="utf-8"))
            res = reintake_from_candidate_file(
                raw, store, now=premarket,
                risk_budget_krw=risk_budget_krw, account_equity=account_equity,
            )
            intake_log.append({"date": day, **res})

            # Phase 1 — 5분봉 순회 (봉 라벨 = 종료 시각 = 판정 시각)
            symbols = sorted({r.symbol for r in store.active_records()}
                             | set(book.open_symbols()))
            day_bars = load_day_bars_5m(con, symbols, day)
            if not day_bars:
                intake_log[-1]["note"] = "이 날짜 5분봉 0건 — 장중 재생 생략(사유 기록)"
                continue

            acc: dict[str, dict] = {}  # 심볼별 당일 누적(high/low/vol/pv)
            for ts, by_sym in day_bars.items():
                now = datetime.fromtimestamp(ts, KST)
                clock["now"] = now
                marks: dict[str, float] = {}
                snapshots: dict[str, PriceSnapshot] = {}
                for sym, (_o, h, lo_, c, v) in by_sym.items():
                    a = acc.setdefault(sym, {"hi": h, "lo": lo_, "vol": 0, "pv": 0.0})
                    a["hi"] = max(a["hi"], h)
                    a["lo"] = min(a["lo"], lo_)
                    a["vol"] += v
                    a["pv"] += c * v
                    marks[sym] = float(c)
                    snapshots[sym] = PriceSnapshot(
                        symbol=sym, ts_iso=now.isoformat(), price=float(c),
                        day_high=float(a["hi"]), day_low=float(a["lo"]),
                        volume=float(a["vol"]),
                        vwap=(a["pv"] / a["vol"]) if a["vol"] else None,
                    )
                mark_fn = lambda s, _m=marks: _m.get(s)  # noqa: E731

                # A. 큐 전진 — 진입 평가보다 반드시 먼저(observe_loop 파리티)
                trans = store.advance_all(mark_fn, now=now)
                trans += store.advance_band(
                    mark_fn, now=now,
                    wait_enabled=True,
                    use_scenario_invalidation=True,
                    use_entry_gate_profile=True,
                    # DK-18 S2-①: 라이브와 같은 전이 원장(사유·마크·좌표·쿨다운)을 run 디렉토리에
                    # 남긴다 — entry_deny-*.jsonl 와 같은 자리(summarize 가 이미 읽는 축).
                    transition_sink=band_transition_sink,
                )
                for t in trans:
                    transitions_log.append({
                        "scenario_id": t.scenario_id, "symbol": t.symbol,
                        "from": t.from_state.value, "to": t.to_state.value,
                        "reason": t.reason, "at": now.isoformat(),
                    })

                # B. TRIGGERED → 진입 후보 (conviction B/C 는 IMMEDIATE→QUEUE 강등:
                # demote_immediate_for_conviction 과 동일 규칙 — watcher 미재생이라
                # WatchResult 대신 규칙을 caller-side 로 적용. 낙인 대상.)
                candidates, entry_evals = [], {}
                triggered = [r for r in store.records_watching()
                             if r.state is ScenarioState.TRIGGERED]
                for rec in triggered:
                    mark = marks.get(rec.symbol)
                    if mark is None:
                        continue
                    cand = rec.to_candidate_view()
                    grade = grade_entry(
                        cand, entry_price=mark, trigger_level=rec.entry1, rvol_band=None,
                    )
                    intent = ("immediate" if grade.grade == "A"
                              else "queue")  # TriggerIntent StrEnum 값(소문자) — B/C 강등
                    candidates.append(cand)
                    entry_evals[rec.symbol] = EntryEvalRow(
                        symbol=rec.symbol,
                        activation_state="replay_band_triggered",
                        activated=True, unmet=(),
                        trigger_intent=intent,
                        limit_price=(rec.entry1 if intent == "queue" else None),
                        gate_allowed=True, would_trigger=True,
                        conviction_grade=grade.grade,
                        conviction_score=grade.score,
                        conviction_mult=grade.risk_multiplier,
                        conviction_inputs=grade.inputs,
                    )

                # C. 관리 + 진입 (PROTECT-before-ENTRY — 라이브 함수 그대로)
                _run_shadow_step(
                    book, candidates, entry_evals, snapshots, now,
                    session_open=is_kr_continuous_session(now),
                    manage_session_open=is_kr_manage_session(now),
                    news_monitor=None,
                )
                ticks += 1
    finally:
        con.close()

    (out_dir / "full_chain_transitions.json").write_text(
        json.dumps(transitions_log, ensure_ascii=False, indent=1), encoding="utf-8")
    (out_dir / "full_chain_intake.json").write_text(
        json.dumps(intake_log, ensure_ascii=False, indent=1), encoding="utf-8")
    summary = summarize(out_dir, days=days, ticks=ticks,
                        transitions=transitions_log, intake=intake_log)
    (out_dir / "full_chain_summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=1), encoding="utf-8")
    return summary


# ── 집계 — 매매 원장 → 전략(playbook)·시나리오별 분해 ────────────────────────
def summarize(out_dir: Path, *, days, ticks, transitions, intake) -> dict:
    """ShadowBook 이 방출한 trade_events 를 매매 원장으로 접는다.

    owner 계약: "전체 전략 평균"이 아니라 전략·시나리오·매매 단위 분해가 1급 산출이다.
    """
    # 이벤트 스키마(실물 검증 2026-09-04): {event_id, event_type, trade_id, ts, payload}
    # ENTRY_SNAPSHOT.payload = strategy_id·setup_archetype·entry_avg_fill_price_krw·target_qty·
    # feature_snapshot(scenario_entry/stop·conviction) / TRADE_CLOSED.payload = exit_reason·
    # excursions(mfe/mae)·pnl(realized_net_pnl_krw·realized_r_multiple·commission_krw)·holding_seconds
    events: list[dict] = []
    for ev_file in sorted(out_dir.glob("trade_events*.jsonl")) + sorted(
            out_dir.glob("*/trade_events*.jsonl")):
        for line in ev_file.read_text(encoding="utf-8").splitlines():
            if line.strip():
                events.append(json.loads(line))

    entries = {e["trade_id"]: e for e in events if e["event_type"] == "ENTRY_SNAPSHOT"}
    trades = []
    for e in (x for x in events if x["event_type"] == "TRADE_CLOSED"):
        p = e.get("payload") or {}
        ent = entries.get(e.get("trade_id"), {})
        ep = ent.get("payload") or {}
        feat = ep.get("feature_snapshot") or {}
        pnl = p.get("pnl") or {}
        exc = p.get("excursions") or {}
        trades.append({
            "trade_id": e.get("trade_id"),
            "symbol": ep.get("symbol") or e.get("trade_id", ":").split(":")[1],
            "strategy_id": ep.get("strategy_id"),
            "archetype": ep.get("setup_archetype"),
            "entry_at": ep.get("entry_decision_ts"),
            "entry_price": ep.get("entry_avg_fill_price_krw"),
            "qty": p.get("closed_qty") or ep.get("target_qty"),
            "scenario_entry": feat.get("scenario_entry"),
            "scenario_stop": feat.get("scenario_stop"),
            "initial_stop": ep.get("initial_stop_price_krw"),
            "conviction": feat.get("conviction"),
            "exit_at": p.get("exit_decision_ts") or e.get("ts"),
            "exit_price": p.get("exit_avg_fill_price_krw"),
            "exit_reason": p.get("exit_reason"),
            "holding_seconds": p.get("holding_seconds"),
            "mfe_r": exc.get("mfe_r"), "mae_r": exc.get("mae_r"),
            "net_r": pnl.get("realized_r_multiple"),
            "net_pnl_krw": pnl.get("realized_net_pnl_krw"),
            "commission_krw": pnl.get("commission_krw"),
        })
    (out_dir / "full_chain_trades.json").write_text(
        json.dumps(trades, ensure_ascii=False, indent=1), encoding="utf-8")

    # 진입 거부(사이징·게이트)도 원장이다 — "진입이 왜 안 됐나"가 성과만큼 정보다(§3-O⑤)
    # A3: 이 원장에는 stage 가 다른 갈래(entry_gate 진입 게이트 거절 / retest_confirm 확증 보류 /
    # rescue_stop 스톱 재산출 스킵)가 섞여 들어온다. 사유별 집계는 **진입 게이트 축만** 세고
    # (filter_deny_stage 기본), 나머지 갈래는 숨기지 않고 stage 별 총계로 따로 낸다.
    deny_rows: list[dict] = []
    for f in out_dir.glob("entry_deny-*.jsonl"):
        for line in f.read_text(encoding="utf-8").splitlines():
            if line.strip():
                deny_rows.append(json.loads(line))
    deny_counts: dict[str, int] = defaultdict(int)
    for d in filter_deny_stage(deny_rows):
        deny_counts[d.get("reason") or "?"] += 1
    deny_stage_counts: dict[str, int] = defaultdict(int)
    for d in deny_rows:
        deny_stage_counts[deny_stage(d)] += 1

    by_pb: dict[str, list] = defaultdict(list)
    for t in trades:
        by_pb[t["strategy_id"] or "unknown"].append(t)

    def _agg(rows):
        rs = [r["net_r"] for r in rows if isinstance(r.get("net_r"), (int, float))]
        pn = [r["net_pnl_krw"] for r in rows if isinstance(r.get("net_pnl_krw"), (int, float))]
        return {
            "trades": len(rows),
            "net_r_sum": round(sum(rs), 3) if rs else None,
            "net_r_avg": round(sum(rs) / len(rs), 3) if rs else None,
            "win_rate": round(sum(1 for r in rs if r > 0) / len(rs), 3) if rs else None,
            "net_pnl_krw": round(sum(pn)) if pn else None,
        }

    state_counts: dict[str, int] = defaultdict(int)
    for t in transitions:
        state_counts[t["to"]] += 1

    return {
        "run": out_dir.parent.name,
        "days": days,
        "ticks_5m": ticks,
        "scenarios_enqueued": sum(x.get("enqueued_new", 0) for x in intake),
        "intake_by_date": intake,
        "transition_counts": dict(state_counts),
        "trades_closed": len(trades),
        "entries_opened": len(entries),
        # entry_gate stage 만(진입 게이트가 실제로 거절한 건). 다른 갈래는 아래 by_stage 로.
        "entry_deny_by_reason": dict(deny_counts),
        "entry_deny_by_stage": dict(deny_stage_counts),
        "overall": _agg(trades),
        "by_strategy": {pb: _agg(rows) for pb, rows in sorted(by_pb.items())},
        "limitations": [
            "cohort_source=historical_replay_reduced_funnel — 수급·공시·뉴스·장중 provider 부재 "
            "스캔이라 INTRADAY 4종·EVENT_CONTINUATION playbook 은 표본에 없다",
            "mark=5m_close(봉 라벨=종료 시각) — bid/ask·호가깊이·VI 부재(None-safe 폴백)",
            "news/sector/LLM 해석 축 미평가(news_monitor=None — 라이브 코드가 스스로 skip)",
            "indicator(rvol/rsi) 미공급 — 관련 축 중립",
            "activation/watcher 미재생 — 밴드 TRIGGERED=격발, conviction B/C→QUEUE 강등은 "
            "demote_immediate_for_conviction 동일 규칙의 caller-side 적용(합성 EntryEvalRow)",
        ],
    }


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--bars-archive", required=True)
    ap.add_argument("--cohort-dir", required=True)
    ap.add_argument("--risk-budget-krw", type=float, default=100_000.0)
    ap.add_argument("--account-equity", type=float, default=10_000_000.0)
    args = ap.parse_args(argv)
    configure_logging()
    summary = replay_cohort(
        archive=Path(args.bars_archive),
        cohort_dir=Path(args.cohort_dir),
        risk_budget_krw=args.risk_budget_krw,
        account_equity=args.account_equity,
    )
    print(json.dumps(summary, ensure_ascii=False, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
