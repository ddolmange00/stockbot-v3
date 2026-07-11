"""주식봇 섀도우/성과 리더 — read-only 집계 (V2 섀도우 대시보드 이식·업그레이드).

V2의 섀도우 "기록" 알고리즘은 두 층이었다:
  (a) shadow_logger.py — 레코드마다 ``mode`` 텍스트 플래그를 박아 BUY/SELL을 한 파일에
      append. ⚠️ 이게 V2를 죽인 설계다(phantom fill·혼합 P&L이 mode 경계를 넘음).
      V3는 이걸 *구조적* 파티션 방화벽(``trade/infra/runtime/run_mode.py`` ModePartitionGuard
      + run_id mode-stamp + PaperBroker/PaperFill)으로 이미 대체했다 → (a)는 이식하지 않는다.
  (b) shadow_analysis.py / pnl_server.py — BUY↔SELL FIFO 페어링·win-rate·성과 집계를 대시보드에
      노출. 이게 V3에 빠진 갭이고, 이식 가치가 있는 알고리즘이다. 여기서 V3로 *업그레이드*한다:
        · V2는 gross pnl_pct(수수료 무시). V3는 PaperFill.net_cash_krw(수수료·증권거래세·슬리피지
          반영)로 **net-of-cost** 실현손익을 계산 → 정직.
        · V2는 단일 mode 파일에서 FIFO 추정. V3는 mode 파티션이 분리돼 paper 로그만 읽으므로
          mode 혼합 위험 없음.

이 리더는 *생산자가 스냅샷 파일을 쓰는* 계약(DashboardState)이 아니라, 기존 로그/리포트를
**읽으며 집계**한다(crypto_reader.py와 동형). 그래서 별도 contract 데이터클래스는 두지 않는다
(over-abstraction 금지, 원칙 D). 두 데이터 소스:

  1. 페이퍼 트레이드 원장 — ``<log_dir>/paper_order_log.jsonl``(PaperFill) + ``entry_decision_log``
     (entry action 조인). 라이브 점화(셰이크아웃) 전엔 비어 있음 → 정직 offline.
  2. reject_tracker forward 측정 — ``<verdict_dir>/*eod*.json``(over-filter) +
     ``*tag_verdict*.json``(tag lift). verdict runner가 이미 계산한 리포트를 **읽기만** 한다
     (대시보드에서 재계산 금지 = look-ahead 오염·중복 방지).

모든 경로는 호출자가 주입(env). 파일 부재/손상/구스키마 → 정직 offline(절대 raise/날조 안 함).
"""
from __future__ import annotations

import json
import re
from collections import defaultdict, deque
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from trade.learn.measurement.event_logs import ENTRY_DECISION_LOG, PAPER_ORDER_LOG
from trade.shared.quant.cost_model import DEFAULT_KR_COST
from trade.shared.utils.atomic_json import read_jsonl

SHADOW_DASHBOARD_SCHEMA = "shadow_dashboard.v1"

# 페어링/집계가 잘라내는 출력 상한(대시보드 표시용 — 전체 집계는 항상 전수로 계산하고
# 행 리스트만 자른다). closed_trades는 newest-first.
_MAX_CLOSED_ROWS = 200
_MAX_OPEN_ROWS = 100
_MAX_TAG_ROWS = 40


# --------------------------------------------------------------------------- #
# 순수 헬퍼 (날조 없음 · 0-나눗셈/NaN 가드)
# --------------------------------------------------------------------------- #
def _float_or_none(v: Any) -> float | None:
    try:
        f = float(v)
    except (TypeError, ValueError):
        return None
    return f if f == f and f not in (float("inf"), float("-inf")) else None


def _int_or_zero(v: Any) -> int:
    try:
        return int(v)
    except (TypeError, ValueError):
        return 0


def _int_or_none(v: Any) -> int | None:
    """정수면 int, 부재/비정수면 None. 리포트 필드 부재를 '0건'으로 날조하지 않음(unknown≠0)."""
    try:
        return int(v)
    except (TypeError, ValueError):
        return None


def _parse_iso(ts: Any) -> datetime | None:
    """ISO8601(Z 또는 offset) → aware datetime. 못 parse하면 None(holding=None으로 정직 degrade)."""
    if not isinstance(ts, str) or not ts:
        return None
    raw = ts.strip()
    if raw.endswith("Z"):
        raw = raw[:-1] + "+00:00"
    try:
        dt = datetime.fromisoformat(raw)
    except ValueError:
        return None
    # naive(타임존 없음)는 UTC로 정규화 — aware/naive 혼합 빼기 TypeError(대시보드 크래시) 차단.
    return dt if dt.tzinfo is not None else dt.replace(tzinfo=UTC)


def _holding_minutes(entry_ts: Any, exit_ts: Any) -> float | None:
    a, b = _parse_iso(entry_ts), _parse_iso(exit_ts)
    if a is None or b is None:
        return None
    delta = (b - a).total_seconds() / 60.0
    return round(delta, 1)


# --------------------------------------------------------------------------- #
# 페어링 + P&L (V2 shadow_analysis 이식 · net-of-cost 업그레이드)
# --------------------------------------------------------------------------- #
def pair_fills(fills: list[dict[str, Any]]) -> tuple[list[dict], list[dict], dict[str, int]]:
    """PaperFill 레코드를 심볼별 FIFO로 BUY↔SELL 매칭해 closed_trades/open_legs 산출.

    net_cash_krw는 signed(매수 음수 유출, 매도 양수 순수익). 매칭 수량 q에 대해
        net_pnl = (sell.net_cash/sell.qty + buy.net_cash/buy.qty) * q   ← net-of-cost 실현손익
        gross_pnl = (sell.fill_price - buy.fill_price) * q              ← 가격만(비용 제외)
        costs = gross_pnl - net_pnl                                     ← 수수료·세금·슬리피지 드래그
    look-ahead 없음: 기록된 과거 체결만 사용. 부분체결=FIFO 분할로 leg당 closed 1행.

    오버셀(매수 없는/초과 매도)·qty<=0 = anomaly로 집계(날조 금지, 조용히 버리지 않음).
    """
    open_buys: dict[str, deque[dict[str, Any]]] = defaultdict(deque)
    closed: list[dict[str, Any]] = []
    orphan_sells = 0
    orphan_sell_qty = 0
    bad_rows = 0

    for f in fills:
        side = f.get("side")
        symbol = f.get("symbol")
        qty = _int_or_zero(f.get("qty"))
        fill_price = _float_or_none(f.get("fill_price"))
        net_cash = _float_or_none(f.get("net_cash_krw"))
        if not symbol or qty <= 0 or fill_price is None or net_cash is None:
            bad_rows += 1
            continue

        if side == "buy":
            # 매수 net_cash는 항상 음수(유출+수수료). 부호 깨진 corrupt row를 페어링하면 P&L이
            # 뒤집히므로(예: +10000) 매칭하지 않고 bad_rows로 집계(조용히 통과 금지).
            if net_cash >= 0:
                bad_rows += 1
                continue
            open_buys[symbol].append({
                "remaining": qty,
                "fill_price": fill_price,
                "net_cash_per_share": net_cash / qty,  # 음수(유출/주)
                "filled_at_utc": f.get("filled_at_utc"),
                "run_id": f.get("run_id", ""),
            })
        elif side == "sell":
            # 매도 net_cash는 양수(순수익). 부호 깨진 row는 P&L 왜곡 → bad_rows.
            if net_cash <= 0:
                bad_rows += 1
                continue
            sell_remaining = qty
            sell_net_per_share = net_cash / qty  # 양수(순수익/주)
            q = open_buys[symbol]
            while sell_remaining > 0 and q:
                leg = q[0]
                matched = min(sell_remaining, leg["remaining"])
                buy_notional = leg["fill_price"] * matched
                net_pnl = (sell_net_per_share + leg["net_cash_per_share"]) * matched
                gross_pnl = (fill_price - leg["fill_price"]) * matched
                closed.append({
                    "symbol": symbol,
                    "qty": matched,
                    "buy_fill_price": leg["fill_price"],
                    "sell_fill_price": fill_price,
                    "entry_at_utc": leg["filled_at_utc"],
                    "exit_at_utc": f.get("filled_at_utc"),
                    "holding_minutes": _holding_minutes(leg["filled_at_utc"], f.get("filled_at_utc")),
                    "gross_pnl_krw": round(gross_pnl, 2),
                    "net_pnl_krw": round(net_pnl, 2),
                    "costs_krw": round(gross_pnl - net_pnl, 2),
                    "net_pnl_pct": round(net_pnl / buy_notional * 100.0, 4) if buy_notional > 0 else None,
                    "run_id": leg["run_id"],
                })
                leg["remaining"] -= matched
                sell_remaining -= matched
                if leg["remaining"] <= 0:
                    q.popleft()
            if sell_remaining > 0:
                orphan_sells += 1            # 매칭 매수 없음 / 초과 매도(행 수)
                orphan_sell_qty += sell_remaining  # 미매칭 수량(규모 — 숨기지 않음)
        else:
            bad_rows += 1

    open_legs: list[dict[str, Any]] = []
    for symbol, q in open_buys.items():
        for leg in q:
            if leg["remaining"] > 0:
                open_legs.append({
                    "symbol": symbol,
                    "qty_open": leg["remaining"],
                    "avg_buy_price": leg["fill_price"],
                    "entry_at_utc": leg["filled_at_utc"],
                    "run_id": leg["run_id"],
                })

    return closed, open_legs, {
        "orphan_sells": orphan_sells,
        "orphan_sell_qty": orphan_sell_qty,
        "bad_rows": bad_rows,
    }


def _entry_action_index(decisions: list[dict[str, Any]]) -> dict[tuple[str, str], list[tuple[datetime, str]]]:
    """entry_decision_log → (run_id, symbol) → [(decided_at, action), ...] (ENTER_* 만, 시간순).

    closed/open 매수에 진입 액션을 붙이기 위한 인덱스. 매수 시각 이전(<=)의 최신 ENTER 결정만
    매칭(look-ahead 없음)."""
    idx: dict[tuple[str, str], list[tuple[datetime, str]]] = defaultdict(list)
    for d in decisions:
        action = d.get("action")
        if not isinstance(action, str) or not action.startswith("ENTER"):
            continue
        run_id = str(d.get("run_id", ""))
        symbol = str(d.get("symbol", ""))
        ts = _parse_iso(d.get("decided_at_utc"))
        if not symbol or ts is None:
            continue
        idx[(run_id, symbol)].append((ts, action))
    for key in idx:
        idx[key].sort(key=lambda x: x[0])
    return idx


def _attach_actions(rows: list[dict[str, Any]], idx: dict) -> None:
    """rows(closed/open)에 entry_action을 in-place 부여. 매칭 실패 = 'UNKNOWN'(날조 금지)."""
    for r in rows:
        key = (str(r.get("run_id", "")), r.get("symbol", ""))
        buy_ts = _parse_iso(r.get("entry_at_utc"))
        candidates = idx.get(key, [])
        action = "UNKNOWN"
        if buy_ts is not None:
            for ts, act in candidates:  # 시간순 → 매수시각 이전(<=) 최신만
                if ts <= buy_ts:
                    action = act
                else:
                    break  # 첫 미래 결정에서 중단(look-ahead 차단)
        # buy_ts parse 실패 시 latest fallback 금지 — 매수 이후 결정을 붙일 수 있어 UNKNOWN 유지.
        r["entry_action"] = action


def aggregate_by_action(closed: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """진입 액션별 성과 집계(V2 signal_aggregate의 V3 등가 — signal=entry action)."""
    buckets: dict[str, dict[str, Any]] = defaultdict(
        lambda: {"n": 0, "wins": 0, "losses": 0, "total_net_pnl_krw": 0.0, "_pcts": []}
    )
    for t in closed:
        b = buckets[t.get("entry_action", "UNKNOWN")]
        b["n"] += 1
        net = t.get("net_pnl_krw") or 0.0
        if net > 0:
            b["wins"] += 1
        elif net < 0:
            b["losses"] += 1
        b["total_net_pnl_krw"] += net
        if t.get("net_pnl_pct") is not None:
            b["_pcts"].append(t["net_pnl_pct"])
    out = []
    for action, b in buckets.items():
        decided = b["wins"] + b["losses"]
        pcts = b["_pcts"]
        out.append({
            "entry_action": action,
            "n": b["n"],
            "wins": b["wins"],
            "losses": b["losses"],
            "win_rate": round(b["wins"] / decided, 4) if decided else None,
            "total_net_pnl_krw": round(b["total_net_pnl_krw"], 2),
            "avg_net_pnl_pct": round(sum(pcts) / len(pcts), 4) if pcts else None,
        })
    out.sort(key=lambda r: r["total_net_pnl_krw"], reverse=True)
    return out


def equity_curve(closed: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """청산 트레이드를 청산일별로 묶어 일별 실현손익 + 누적 곡선 산출 (P1-4 PnL 그래프 소스).

    crypto의 daily P&L 곡선과 동형 — bar(기간 실현) + line(누적 실현). 청산일 = ``exit_at_utc``의
    날짜(앞 10자 ``YYYY-MM-DD``). KR 정규장 청산은 KST 09:00~15:30 = UTC 00:00~06:30이라 UTC 날짜 ==
    KST 날짜(eod_series·observation_history와 동일 일자 정의). ``net_pnl_krw``를 일별 합산하고 시간순
    누적한다. look-ahead 없음(기록된 과거 청산만). 점화 전이면 빈 리스트(정직 offline).

    타임스탬프가 없는/깨진 청산(``exit_at_utc`` 부재)은 시간축에 놓을 수 없어 곡선에서 제외된다 —
    헤드라인 합계(``summarize.total_net_pnl_krw``)는 전수라, 그런 행이 있으면 곡선 최종 누적이 헤드라인과
    미세하게 어긋날 수 있다(페이퍼 fill은 항상 ``filled_at_utc``를 찍어 실무상 0건). 조용히 버리지 않고
    이 docstring으로 표면화한다(날조 금지).
    """
    by_date: dict[str, dict[str, Any]] = defaultdict(
        lambda: {"realized_pnl_krw": 0.0, "closed_count": 0}
    )
    for t in closed:
        exit_at = t.get("exit_at_utc")
        date = exit_at[:10] if isinstance(exit_at, str) and len(exit_at) >= 10 else None
        if date is None:
            continue
        b = by_date[date]
        b["realized_pnl_krw"] += t.get("net_pnl_krw") or 0.0
        b["closed_count"] += 1
    series: list[dict[str, Any]] = []
    cumulative = 0.0
    for date in sorted(by_date):
        b = by_date[date]
        cumulative += b["realized_pnl_krw"]
        series.append({
            "date": date,
            "realized_pnl_krw": round(b["realized_pnl_krw"], 2),
            "cumulative_pnl_krw": round(cumulative, 2),
            "closed_count": b["closed_count"],
        })
    return series


def summarize(closed: list[dict[str, Any]], open_legs: list[dict[str, Any]]) -> dict[str, Any]:
    """원장 헤드라인 KPI(win-rate·net P&L·profit factor·평균 보유)."""
    wins = [t for t in closed if (t.get("net_pnl_krw") or 0.0) > 0]
    losses = [t for t in closed if (t.get("net_pnl_krw") or 0.0) < 0]
    decided = len(wins) + len(losses)
    gross_win = sum(t["net_pnl_krw"] for t in wins)
    gross_loss = sum(t["net_pnl_krw"] for t in losses)  # <= 0
    pcts = [t["net_pnl_pct"] for t in closed if t.get("net_pnl_pct") is not None]
    holds = [t["holding_minutes"] for t in closed if t.get("holding_minutes") is not None]
    return {
        "closed_count": len(closed),
        "open_count": len(open_legs),
        "win_count": len(wins),
        "loss_count": len(losses),
        "win_rate": round(len(wins) / decided, 4) if decided else None,
        "total_net_pnl_krw": round(sum(t.get("net_pnl_krw") or 0.0 for t in closed), 2),
        "avg_net_pnl_pct": round(sum(pcts) / len(pcts), 4) if pcts else None,
        "avg_holding_minutes": round(sum(holds) / len(holds), 1) if holds else None,
        "gross_win_krw": round(gross_win, 2),
        "gross_loss_krw": round(gross_loss, 2),
        "profit_factor": round(gross_win / abs(gross_loss), 3) if gross_loss < 0 else None,
        # expectancy = 청산 1건당 기대 net 손익(전수 평균). win-rate*avg_win - loss-rate*avg_loss와 동치.
        "expectancy_net_krw": round(sum(t.get("net_pnl_krw") or 0.0 for t in closed) / len(closed), 2) if closed else None,
        "avg_win_krw": round(gross_win / len(wins), 2) if wins else None,
        "avg_loss_krw": round(gross_loss / len(losses), 2) if losses else None,
    }


# --------------------------------------------------------------------------- #
# 비용모델 (net-of-cost 정직성 — verdict/원장이 실제로 쓰는 단일 요율을 그대로 노출)
# --------------------------------------------------------------------------- #
def cost_model_block() -> dict[str, Any]:
    """**forward verdict**(과필터·tag lift)가 net-of-cost를 계산할 때 쓰는 요율(DEFAULT_KR_COST).

    verdict_runner·tag_verdict·multi_horizon이 ``DEFAULT_KR_COST``/``DEFAULT_ROUND_TRIP_PCT``를 단일
    소스로 쓴다. 페이퍼 원장 P&L을 기록하는 ``PaperBroker``의 ``PaperBrokerParams``도 이제 이 인스턴스에서
    기본 요율을 *파생*한다(import로 묶임, Codex 검수 2026-06-08 통합) — 두 경로의 기본 비용 가정이 조용히
    어긋날 수 없다. 그래서 화면이 보여주는 이 요율 = 페이퍼 체결의 기본 비용. (잔여: PaperBroker에 튜닝된
    PaperBrokerParams를 *주입*하면 분기 가능하나 현재 주입 배선 없음 — 켜질 때 이 패널이 주입값을 반영해야.)
    tax_rate_pct=0.18은 placeholder이며 요율을 묻어두지 않고 드러낸다(비용모델 노후화 은폐 금지)."""
    cm = DEFAULT_KR_COST
    return {
        "commission_rate_pct": cm.commission_rate_pct,  # 양방향(매수+매도) 각 부과, % of notional
        "tax_rate_pct": cm.tax_rate_pct,                # 증권거래세, 매도만, % of notional (placeholder)
        "slippage_bps": cm.slippage_bps,               # MARKET 체결 1면당, bps of price
        "round_trip_market_pct": round(cm.round_trip_pct(market_entry=True, market_exit=True), 4),
        "round_trip_limit_pct": round(cm.round_trip_pct(market_entry=False, market_exit=False), 4),
    }


# --------------------------------------------------------------------------- #
# verdict 리포트 로딩 (read-only passthrough — 재계산 금지)
# --------------------------------------------------------------------------- #
def _latest_report(verdict_dir: Path, needle: str) -> tuple[dict[str, Any] | None, str | None]:
    """verdict_dir에서 파일명에 `needle`을 포함하는 *.json 중 최신(mtime) 1개를 parse.

    파일명 날짜 포맷이 이질적(KR_eod_2026-06-05.json vs KR_eod_<sha>_20260605.json)이라
    이름 정렬 대신 mtime으로 최신 선택. 리포트의 자체 label을 함께 노출해 cohort 모호성 제거.
    """
    try:
        files = [p for p in verdict_dir.glob("*.json") if needle in p.name and p.is_file()]
        # stat()을 try 안에 둠 — glob 직후 파일 삭제 race(FileNotFoundError=OSError) 방어.
        files.sort(key=lambda p: (p.stat().st_mtime, p.name), reverse=True)
    except OSError:
        return None, None
    if not files:
        return None, None
    chosen = files[0]
    try:
        with chosen.open(encoding="utf-8") as fh:
            data = json.load(fh)
    except (OSError, ValueError):  # ValueError = JSONDecodeError + UnicodeDecodeError(깨진 UTF-8)
        return None, None
    return (data if isinstance(data, dict) else None), chosen.name


_EOD_DATE_RE = re.compile(r"(\d{4})-?(\d{2})-?(\d{2})")


def _eod_date_from_name(name: str) -> str | None:
    """eod 리포트 파일명에서 거래일(YYYY-MM-DD) 추출. eod 리포트엔 날짜 필드가 없어 파일명에서 도출.

    KR_eod_2026-06-05.json / KR_eod_<sha>_20260604.json 둘 다 매칭.
    """
    m = _EOD_DATE_RE.search(name or "")
    return f"{m.group(1)}-{m.group(2)}-{m.group(3)}" if m else None


def eod_series(verdict_dir: Path) -> list[dict[str, Any]]:
    """모든 eod 리포트를 거래일별로 묶어(같은 날 중복은 최신 mtime) 적중률 시계열 산출.

    스캐너의 실측 성과 추이 = 채택 후보 적중률 vs universe 기회율(베이스라인 초과 여부)을
    날짜순으로. 페이퍼 매매 P&L 곡선이 셰이크아웃 전 비어 있는 동안 이게 '성과 그래프'.
    read-only passthrough(재계산 금지).
    """
    try:
        files = [p for p in verdict_dir.glob("*.json") if "eod" in p.name and p.is_file()]
    except OSError:
        return []
    by_date: dict[str, tuple[float, Path]] = {}
    for p in files:
        date = _eod_date_from_name(p.name)
        if date is None:
            continue
        try:
            mt = p.stat().st_mtime
        except OSError:
            continue
        prev = by_date.get(date)
        if prev is None or mt > prev[0]:
            by_date[date] = (mt, p)
    series: list[dict[str, Any]] = []
    for date in sorted(by_date):
        _, p = by_date[date]
        try:
            with p.open(encoding="utf-8") as fh:
                d = json.load(fh)
        except (OSError, ValueError):
            continue
        if not isinstance(d, dict):
            continue
        series.append({
            "date": date,
            "accepted_hit_rate": _float_or_none(d.get("accepted_hit_rate")),
            "universe_opportunity_rate": _float_or_none(d.get("universe_opportunity_rate")),
            "rejected_missed_rate": _float_or_none(d.get("rejected_missed_rate")),
            "total_rejects": _int_or_none(d.get("total_rejects")),
            "missed_rejects": _int_or_none(d.get("missed_rejects")),
        })
    return series


def shape_over_filter(report: dict[str, Any], source_file: str | None) -> dict[str, Any]:
    """eod verdict 리포트 → over-filter 요약(필드 선별 passthrough)."""
    per_gate = report.get("per_gate")
    gates = []
    if isinstance(per_gate, list):
        for g in per_gate:
            if not isinstance(g, dict):
                continue
            gates.append({
                "gate": g.get("gate"),
                "is_hard": bool(g.get("is_hard", False)),
                "blocked_count": _int_or_none(g.get("blocked_count")),
                "missed_count": _int_or_none(g.get("missed_count")),
                "good_count": _int_or_none(g.get("good_count")),
                "recoverable_missed_per_100_admitted": _float_or_none(
                    g.get("recoverable_missed_per_100_admitted")
                ),
            })
    baseline_raw = report.get("baseline")
    baseline = None
    if isinstance(baseline_raw, dict):
        baseline = {
            "universe_size": _int_or_none(baseline_raw.get("universe_size")),
            "accepted_count": _int_or_none(baseline_raw.get("accepted_count")),
            "rejected_count": _int_or_none(baseline_raw.get("rejected_count")),
        }
    return {
        "label": report.get("label"),
        "source_file": source_file,
        "report_date": _eod_date_from_name(source_file or ""),
        "total_rejects": _int_or_none(report.get("total_rejects")),
        "missed_rejects": _int_or_none(report.get("missed_rejects")),
        "good_rejects": _int_or_none(report.get("good_rejects")),
        "neutral_rejects": _int_or_none(report.get("neutral_rejects")),
        "unknown_rejects": _int_or_none(report.get("unknown_rejects")),
        "rejected_missed_rate": _float_or_none(report.get("rejected_missed_rate")),
        "universe_opportunity_rate": _float_or_none(report.get("universe_opportunity_rate")),
        "accepted_hit_rate": _float_or_none(report.get("accepted_hit_rate")),
        "per_gate": gates,
        "baseline": baseline,
    }


def shape_tag_verdict(report: dict[str, Any], source_file: str | None) -> dict[str, Any]:
    """tag_verdict 리포트 → tag lift 요약(lift 내림차순)."""
    per_tag = report.get("per_tag")
    tags = []
    if isinstance(per_tag, list):
        for t in per_tag:
            if not isinstance(t, dict):
                continue
            tags.append({
                "tag": t.get("tag"),
                "n": _int_or_none(t.get("n")),
                "hits": _int_or_none(t.get("hits")),
                "hit_rate": _float_or_none(t.get("hit_rate")),
                "lift": _float_or_none(t.get("lift")),
            })
    tags.sort(key=lambda r: (r["lift"] if r["lift"] is not None else -1.0), reverse=True)
    return {
        "label": report.get("label"),
        "source_file": source_file,
        "total_candidates": _int_or_none(report.get("total_candidates")),
        "known": _int_or_none(report.get("known")),
        "overall_hit_rate": _float_or_none(report.get("overall_hit_rate")),
        "candidate_dates": _int_or_zero(report.get("candidate_dates")),
        "git_shas": report.get("git_shas") if isinstance(report.get("git_shas"), list) else [],
        "per_tag": tags[:_MAX_TAG_ROWS],
    }


# --------------------------------------------------------------------------- #
# Reader
# --------------------------------------------------------------------------- #
class ShadowReader:
    """페이퍼 원장 + reject_tracker forward 측정을 read-only로 집계.

    log_dir = 다른 로그-소싱 리더(ShadowPerfReader 등)와 동일(단일 진실원 — fill 출처를 공유).
    verdict_dir = verdict runner의 리포트 디렉토리(gitignored).
    """

    def __init__(self, log_dir: str | Path, verdict_dir: str | Path) -> None:
        self._log_dir = Path(log_dir)
        self._verdict_dir = Path(verdict_dir)

    # --- I/O (절대 raise 안 함) ---
    def _read_log(self, name: str) -> list[dict[str, Any]]:
        try:
            rows = read_jsonl(self._log_dir / name)
        except (ValueError, OSError):  # ValueError = JSONDecodeError + UnicodeDecodeError
            return []
        return [r for r in rows if isinstance(r, dict)]

    def ledger(self) -> dict[str, Any]:
        fills = self._read_log(PAPER_ORDER_LOG)
        decisions = self._read_log(ENTRY_DECISION_LOG)
        closed, open_legs, anomalies = pair_fills(fills)
        idx = _entry_action_index(decisions)
        _attach_actions(closed, idx)
        _attach_actions(open_legs, idx)
        summary = summarize(closed, open_legs)
        by_action = aggregate_by_action(closed)
        # closed_trades는 newest-first(exit 기준), 표시 상한 적용.
        closed_sorted = sorted(
            closed, key=lambda t: t.get("exit_at_utc") or "", reverse=True
        )[:_MAX_CLOSED_ROWS]
        return {
            "summary": summary,
            "closed_trades": closed_sorted,
            "open_legs": open_legs[:_MAX_OPEN_ROWS],
            "by_action": by_action,
            # P1-4: 일별 실현/누적 손익 곡선 — FULL closed(상한 미적용)에서 산출(곡선은 전수, 행 표시만 캡).
            "pnl_curve": equity_curve(closed),
            "anomalies": anomalies,
            "has_data": bool(fills),
        }

    def over_filter(self) -> dict[str, Any] | None:
        report, name = _latest_report(self._verdict_dir, "eod")
        return shape_over_filter(report, name) if report is not None else None

    def tag_verdict(self) -> dict[str, Any] | None:
        report, name = _latest_report(self._verdict_dir, "tag_verdict")
        return shape_tag_verdict(report, name) if report is not None else None

    def performance_series(self) -> list[dict[str, Any]]:
        """일별 스캐너 성과 시계열(채택 적중률 vs universe 기회율) — 성과 그래프 소스."""
        return eod_series(self._verdict_dir)

    def state(self) -> dict[str, Any]:
        """대시보드 `/api/shadow` 엔벨로프 — 항상 정직(offline 섹션은 None/빈 표시)."""
        ledger = self.ledger()
        over = self.over_filter()
        tags = self.tag_verdict()
        series = self.performance_series()
        return {
            "schema_version": SHADOW_DASHBOARD_SCHEMA,
            "ledger": ledger,
            "over_filter": over,
            "tag_verdict": tags,
            "performance_series": series,
            "cost_model": cost_model_block(),
            "data_status": {
                "ledger": "live" if ledger["has_data"] else "offline",
                "over_filter": "live" if over is not None else "offline",
                "tag_verdict": "live" if tags is not None else "offline",
                "performance_series": "live" if series else "offline",
            },
        }
