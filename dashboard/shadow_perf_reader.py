"""주식 대시보드 S1 — Gen2 실매매 성과 reader (shadow/counterfactual trade_events 기반·read-only).

대표님 철학: "후보 잘 뽑아도 매매 못하면 꽝" → 후보 성과가 아니라 **실제(반사실) 매매 성과**를 집계한다.
소스 = ``<log_dir>/<mode>/trade_events.jsonl``(Gen2·D0 shadow가 counterfactual 파티션에 기록) →
:func:`build_closed_trades`(멱등 페어링·OPEN 포함) → ClosedTrade[] → P&L 시계열·KPI·오픈/청산·archetype 집계.

옛 Gen1(paper_order_log·shadow_reader.py)은 라이브 死(2026-06-28 감사). 이 reader가 Gen2 대체. (docs/dashboard_redesign.md S1.)

정직(날조 금지):
  - **gross 전용**: 비용(commission/STT)은 D2 미배선 → ``realized_net``/``realized_r_multiple`` = None. 여기서는
    **gross R** = realized_gross_pnl / (initial_risk_per_share * closed_qty) 로 집계하고 ``net_available=False`` 명시.
  - **offline-honest**: trade_events 파일 부재(봇 미가동) → ``available=False`` + 빈 집계(가짜 0 아님).
  - malformed 라인은 honest-skip(전체 죽이지 않음).
"""
from __future__ import annotations

import json
import math
from collections import defaultdict
from pathlib import Path
from typing import Any

from engine.exit_attribution import build_closed_trades, trade_event_partition_paths
from engine.shared.contracts.trade_journal import ClosedTrade, TradeEvent, TradeStatus

_FEED_LIMIT = 50  # 청산 피드 최근 N건
# ShadowBook D7 영속 파일(= engine.orchestration.runtime.shadow_lifecycle._BOOK_FILENAME 의 파일 계약).
# 이 reader 가 last_seen_price(shadow observe 루프가 관측한 실시간 가격)를 읽어 오픈 포지션 미실현 손익을
# 산출한다 → 별도 시세 피드 불요(no-secrets 대시보드 불변 보존). round-trip 테스트가 파일명 drift 를 잡는다.
_SHADOW_BOOK_FILENAME = "shadow_book.json"


def _gross_pnl(t: ClosedTrade) -> float | None:
    pnl = t.outcome.pnl if t.outcome is not None else None
    return pnl.realized_gross_pnl_krw if pnl is not None else None


def _gross_r(t: ClosedTrade) -> float | None:
    """gross R = gross_pnl / (1R * closed_qty). 1R = initial_risk_per_share. 산출 불가 시 None(정직)."""
    gross = _gross_pnl(t)
    if gross is None or t.outcome is None:
        return None
    per_share_risk = t.entry.initial_risk_per_share_krw
    qty = t.outcome.closed_qty
    denom = per_share_risk * qty
    if denom <= 0 or not math.isfinite(denom):
        return None
    r = gross / denom
    return r if math.isfinite(r) else None


def _exit_date(t: ClosedTrade) -> str | None:
    """청산 귀속일(YYYY-MM-DD) — TRADE_CLOSED 가 없으면 None. entry_decision_ts 의 date 가 아니라 청산일."""
    ts = t.outcome.exit_decision_ts if t.outcome is not None else None
    # exit_decision_ts 는 현재 None(D0)·holding_seconds 로만 보유시간 — 청산일은 entry date + holding 근사 대신
    # entry_decision_ts 의 날짜를 귀속(intraday day-sleeve 는 진입=청산 같은 날이라 정확; swing 은 D7 후 정밀화).
    ts = t.entry.entry_decision_ts
    if not isinstance(ts, str) or len(ts) < 10:
        return None
    return ts[:10]


class ShadowPerfReader:
    """Gen2 trade_events → 실매매(반사실) 성과 집계. mode 파티션 인지(기본 counterfactual=shadow)."""

    def __init__(
        self, log_dir: str | Path, *, mode: str = "counterfactual", name_resolver: Any = None
    ) -> None:
        self._mode = mode
        # 파티션 디렉토리(<log_dir>/<mode>). D4: legacy 단일 + trade_events-<date>.jsonl span(reader 관용화).
        self._dir = Path(log_dir) / mode
        # 코드→한글명(TickerNameResolver·ScanReader 동형). None이면 name=코드(테스트=네트워크 회피).
        self._names = name_resolver

    def _available(self) -> bool:
        return bool(trade_event_partition_paths(self._dir))

    def _live_positions(self) -> tuple[dict[str, dict[str, Any]], bool]:
        """shadow_book.json(ShadowBook D7 영속) → (trade_id별 라이브 오픈 상태, book 로드 성공 여부).

        ``last_seen_price`` = shadow observe 루프가 마지막으로 관측한 실시간 가격(reader 자체 시세 fetch 0).
        부재(봇 미가동)/손상 → ({}, False) (fail-soft·라이브 UI 가 절대 500 안 나게·trade_events honest-skip 동형).
        loaded=False 면 orphan 필터(state)를 적용하지 않는다(파일 부재/손상 시 실제 오픈 오숨김 방지).
        한 번만 읽어 out·loaded 를 함께 판정(observe 가 2초마다 재기록 → 두 번 읽기의 TOCTOU 회피)."""
        path = self._dir / _SHADOW_BOOK_FILENAME
        try:
            raw = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return {}, False
        positions = raw.get("positions") if isinstance(raw, dict) else None
        if not isinstance(positions, dict):
            return {}, False
        out: dict[str, dict[str, Any]] = {}
        for entry in positions.values():
            if not isinstance(entry, dict):
                continue
            pos = entry.get("position")
            tid = entry.get("trade_id")
            if not isinstance(pos, dict) or not isinstance(tid, str):
                continue
            out[tid] = {
                "last_seen_price": entry.get("last_seen_price"),
                "qty_open": pos.get("qty_open"),
                "current_stop": pos.get("current_stop"),
                "high_water_price": pos.get("high_water_price"),
            }
        return out, True

    # ------------------------------------------------------------------ load
    def _load_trades(self) -> list[ClosedTrade]:
        # D4 span-glob: legacy + 날짜파티션 전부 읽되, 대시보드는 라이브 UI 라 손상 라인을 honest-skip
        # (cohort 의 raise-on-corrupt 와 달리 한 줄이 패널 전체를 500 으로 죽이지 않게). build_closed_trades 멱등.
        events: list[TradeEvent] = []
        for path in trade_event_partition_paths(self._dir):
            for line in path.read_text(encoding="utf-8").splitlines():
                line = line.strip()
                if not line:
                    continue
                try:
                    events.append(TradeEvent.from_dict(json.loads(line)))
                except (ValueError, json.JSONDecodeError):
                    continue  # malformed 라인 honest-skip
        return build_closed_trades(events)

    # ------------------------------------------------------------------ public
    def state(self) -> dict[str, Any]:
        trades = self._load_trades()
        live, book_loaded = self._live_positions()
        closed = [
            t for t in trades
            if t.status == TradeStatus.CLOSED and t.outcome is not None and _gross_pnl(t) is not None
        ]
        # R4-orphan(표시측 방어): trade_events 엔 ENTRY 만 남고 shadow_book(live)에서 사라진 orphan
        # (구 코드 evict·crash-before-persist)은 봇이 더는 관리하지 않는 유령이므로 '오픈'에서 제외한다.
        # book 이 실제로 로드됐을 때만 필터(파일 부재/손상=loaded False 면 미적용 → 실제 오픈 오숨김 방지).
        # evict 이벤트 backfill(trade_events 소급 청산)과 독립인 defense-in-depth: 저널이 불완전해도
        # 오픈 목록은 live book 기준으로 정직. open_rows·entries·reasoning 전부 이 필터된 집합을 쓴다.
        open_trades = [t for t in trades if t.status == TradeStatus.OPEN]
        if book_loaded:
            open_trades = [t for t in open_trades if t.entry.trade_id in live]
        open_rows = [self._open_row(t, live) for t in open_trades]
        closed_rows = [self._closed_row(t) for t in closed[-_FEED_LIMIT:]]
        reasoning_rows = self._reasoning_feed(open_trades, closed)
        self._attach_names(open_rows, closed_rows, reasoning_rows)
        return {
            "mode": self._mode,
            "available": self._available(),
            "net_available": False,  # 비용 D2 미배선 → net/R None (gross 만 집계·정직)
            "kpis": self._kpis(closed),
            "pnl_series": self._pnl_series(closed),
            "growth": self._growth(closed),
            "entries": self._entries(open_trades, closed),
            "open_positions": open_rows,
            "closed_feed": closed_rows,
            "by_archetype": self._by_archetype(closed),
            "reasoning_feed": reasoning_rows,
        }

    def _attach_names(self, *rowsets: list[dict[str, Any]]) -> None:
        """각 행에 한글 종목명(name) 부착 — ScanReader 동형. resolver 없으면/미해결이면 name=코드(fail-soft).
        name_map 은 한 번만 호출(전 행의 symbol 합집합)·미해결은 백그라운드 조회 트리거 후 다음 호출에 채워진다."""
        syms = sorted({r["symbol"] for rs in rowsets for r in rs if r.get("symbol")})
        nm = self._names.name_map(syms) if (self._names is not None and syms) else {}
        for rs in rowsets:
            for r in rs:
                if r.get("symbol"):
                    r["name"] = nm.get(r["symbol"], r["symbol"])

    # ------------------------------------------------------------------ aggregations
    def _kpis(self, closed: list[ClosedTrade]) -> dict[str, Any]:
        n = len(closed)
        if n == 0:
            return {"n_closed": 0, "win_rate": None, "avg_gross_r": None, "profit_factor": None,
                    "expectancy_r": None, "max_drawdown_krw": None, "sqn": None,
                    "total_gross_krw": 0.0, "avg_holding_min": None}
        gross = [g for g in (_gross_pnl(t) for t in closed) if g is not None]
        rs = [r for r in (_gross_r(t) for t in closed) if r is not None]
        wins = [g for g in gross if g > 0]
        losses = [g for g in gross if g < 0]
        win_loss = len(wins) + len(losses)
        win_rate = (len(wins) / win_loss) if win_loss > 0 else None
        profit_factor = (sum(wins) / abs(sum(losses))) if losses else None  # 손실 0 → 무한대(소표본)=None
        expectancy_r = (sum(rs) / len(rs)) if rs else None
        # SQN(Van Tharp) = sqrt(n)·mean(R)/std(R), sample std(ddof=1), n>=2 & std>0
        sqn: float | None = None
        if len(rs) >= 2 and expectancy_r is not None:
            var = sum((r - expectancy_r) ** 2 for r in rs) / (len(rs) - 1)
            std = math.sqrt(var)
            sqn = math.sqrt(len(rs)) * expectancy_r / std if std > 1e-12 else None
        holds = [t.outcome.holding_seconds for t in closed
                 if t.outcome is not None and t.outcome.holding_seconds is not None]
        avg_holding_min = (sum(holds) / len(holds) / 60.0) if holds else None
        return {
            "n_closed": n,
            "win_rate": round(win_rate, 4) if win_rate is not None else None,
            "avg_gross_r": round(expectancy_r, 4) if expectancy_r is not None else None,
            "profit_factor": round(profit_factor, 3) if profit_factor is not None else None,
            "expectancy_r": round(expectancy_r, 4) if expectancy_r is not None else None,
            "max_drawdown_krw": self._max_drawdown(closed),
            "sqn": round(sqn, 3) if sqn is not None else None,
            "total_gross_krw": round(sum(gross), 2),
            "avg_holding_min": round(avg_holding_min, 1) if avg_holding_min is not None else None,
        }

    def _pnl_series(self, closed: list[ClosedTrade]) -> list[dict[str, Any]]:
        """일별 실현 gross + 누적(PnL 그래프: 막대=일별·선=누적). 청산일(entry date 근사) 오름차순."""
        by_day: dict[str, float] = defaultdict(float)
        for t in closed:
            d = _exit_date(t)
            g = _gross_pnl(t)
            if d is None or g is None:
                continue
            by_day[d] += g
        cumulative = 0.0
        out: list[dict[str, Any]] = []
        for d in sorted(by_day):
            cumulative += by_day[d]
            out.append({"date": d, "realized_gross_krw": round(by_day[d], 2),
                        "cumulative_gross_krw": round(cumulative, 2)})
        return out

    def _max_drawdown(self, closed: list[ClosedTrade]) -> float | None:
        series = self._pnl_series(closed)
        if not series:
            return None
        peak = 0.0
        max_dd = 0.0
        for row in series:
            cum = row["cumulative_gross_krw"]
            peak = max(peak, cum)
            max_dd = min(max_dd, cum - peak)  # 음수(가장 깊은 낙폭)
        return round(max_dd, 2)

    def _growth(self, closed: list[ClosedTrade]) -> dict[str, Any]:
        """R-multiple 성장 시계열(S3·시드 무관·반사실 gross).

        섀도우는 계좌/시드가 없어 TWR(equity 대비)이 정직하게 산출 불가 → 대신 per-trade gross R을
        체결 순서대로 누적한 **R-multiple equity curve**(Van Tharp)를 쓴다(seed-invariant·해석 명확):
          - cum_r       = 누적 gross R(성장)
          - rolling_r   = 직전 window(=20)건 평균 gross R(최근 엣지 추세)
          - underwater_r= cum_r - running_peak(<=0·낙폭)
        gross_r 산출 가능한 청산만 포함(None=비용 아닌 분모 0 등 → 제외·정직). 체결일(없으면 진입일
        근사)·trade_id 로 결정론 정렬.
        """
        rows = sorted(
            ((t, _gross_r(t)) for t in closed),
            key=lambda pair: (_exit_date(pair[0]) or "", pair[0].entry.trade_id),
        )
        seq = [(t, r) for t, r in rows if r is not None]
        window = 20
        trades: list[dict[str, Any]] = []
        cum_r = 0.0
        peak_r = 0.0
        recent: list[float] = []
        for i, (t, r) in enumerate(seq, start=1):
            cum_r += r
            recent.append(r)
            if len(recent) > window:
                recent.pop(0)
            rolling = sum(recent) / len(recent)
            peak_r = max(peak_r, cum_r)
            underwater = cum_r - peak_r  # ≤ 0
            trades.append({
                "i": i,
                "date": _exit_date(t),
                "gross_r": round(r, 4),
                "cum_r": round(cum_r, 4),
                "rolling_r": round(rolling, 4),
                "underwater_r": round(underwater, 4),
            })
        max_dd_r = min((row["underwater_r"] for row in trades), default=None)
        return {
            "window": window,
            "n": len(trades),
            "final_cum_r": round(cum_r, 4) if trades else None,
            "max_drawdown_r": max_dd_r,
            "trades": trades,
        }

    def _entries(self, open_trades: list[ClosedTrade], closed: list[ClosedTrade]) -> dict[str, Any]:
        """반사실 진입 요약(S4 전환율 분모용·전수). closed_feed 가 50건 cap 이라 distinct 종목은 여기서 전수 집계."""
        symbols = {t.entry.symbol for t in open_trades} | {t.entry.symbol for t in closed}
        return {
            "n_open": len(open_trades),
            "n_closed": len(closed),
            "n_total": len(open_trades) + len(closed),
            "n_symbols": len(symbols),
        }

    def _open_row(self, t: ClosedTrade, live: dict[str, dict[str, Any]]) -> dict[str, Any]:
        e = t.entry
        lv = live.get(e.trade_id, {})
        current = lv.get("last_seen_price")
        qty_open = lv.get("qty_open")
        entry_px = e.entry_avg_fill_price_krw
        risk = e.initial_risk_per_share_krw
        # 미실현 손익(gross — net_available=False 와 정합·비용 D2 미차감). 현재가(last_seen_price)·entry 둘 다
        # 유한값일 때만 산출, 아니면 None(봇 미가동·진입 직후 미관측 시 날조 0 금지·정직).
        priced = isinstance(current, (int, float)) and math.isfinite(float(current))
        upnl = ur = upct = None
        if priced and isinstance(entry_px, (int, float)) and math.isfinite(entry_px):
            delta = float(current) - entry_px
            if isinstance(qty_open, int) and qty_open > 0:
                upnl = delta * qty_open
            if isinstance(risk, (int, float)) and risk > 0:
                ur = delta / risk
            if entry_px > 0:
                upct = delta / entry_px * 100.0
        return {
            "trade_id": e.trade_id, "symbol": e.symbol,
            "entry_price_krw": entry_px,
            "current_price_krw": float(current) if priced else None,
            "unrealized_pnl_krw": upnl,   # gross (cost D2 후 net)
            "unrealized_r": ur,
            "unrealized_pct": upct,
            "initial_stop_krw": e.initial_stop_price_krw,
            "current_stop_krw": lv.get("current_stop"),
            "high_water_krw": lv.get("high_water_price"),
            "initial_risk_per_share_krw": risk,
            "target_qty": e.target_qty,
            "qty_open": qty_open if isinstance(qty_open, int) else e.target_qty,
            "setup_archetype": e.setup_archetype,
            "entry_ts": e.entry_decision_ts,
        }  # 현재가·미실현손익 = shadow_book.json last_seen_price 결합(observe 실시간 관측가). 진입 직후/봇off=None(정직)

    def _closed_row(self, t: ClosedTrade) -> dict[str, Any]:
        e, o = t.entry, t.outcome
        assert o is not None  # closed 필터 통과
        return {
            "trade_id": e.trade_id, "symbol": e.symbol,
            "setup_archetype": e.setup_archetype,
            "entry_ts": e.entry_decision_ts,  # 진입 위치 차트(S6b) 마커 배치용
            "entry_price_krw": e.entry_avg_fill_price_krw,
            "exit_price_krw": o.exit_avg_fill_price_krw,
            "exit_reason": o.exit_reason.value, "exit_tier": o.exit_tier.value,
            "closed_qty": o.closed_qty,
            "gross_pnl_krw": _gross_pnl(t),
            "gross_r": round(_gross_r(t), 3) if _gross_r(t) is not None else None,
            "holding_min": round(o.holding_seconds / 60.0, 1) if o.holding_seconds is not None else None,
            "net_pnl_krw": None,  # D2
        }

    def _reasoning_row(self, t: ClosedTrade) -> dict[str, Any]:
        """진입 근거(AI Reasoning·S6) — EntrySnapshot.feature_snapshot(scan-time 동결 provenance)에서
        '왜 진입했나'를 그대로 surface(날조 0·look-ahead-safe). closed면 결과(gross R·사유)도 동봉."""
        e = t.entry
        feat = e.feature_snapshot or {}
        def _f(key: str) -> Any:
            v = feat.get(key)
            return v if isinstance(v, (int, float, str, list)) else None
        row: dict[str, Any] = {
            "trade_id": e.trade_id,
            "symbol": e.symbol,
            "status": t.status.value,
            "entry_ts": e.entry_decision_ts,
            "setup_archetype": e.setup_archetype,
            "entry_price_krw": e.entry_avg_fill_price_krw,
            "candidate_types": _f("candidate_types") or [],
            "allowed_playbooks": _f("allowed_playbooks") or [],
            "scenario_entry": _f("scenario_entry"),
            "scenario_stop": _f("scenario_stop"),
            "scenario_target": _f("scenario_target"),
            "market_cap_krw": _f("market_cap_krw"),
            "gross_r": None,
            "exit_reason": None,
        }
        if t.outcome is not None and _gross_pnl(t) is not None:
            r = _gross_r(t)
            row["gross_r"] = round(r, 3) if r is not None else None
            row["exit_reason"] = t.outcome.exit_reason.value
        return row

    def _reasoning_feed(self, open_trades: list[ClosedTrade], closed: list[ClosedTrade]) -> list[dict[str, Any]]:
        """최근 N건 진입 근거(open + closed). 진입 ts 내림차순(최신 먼저)·날짜 없으면 후순위."""
        rows = [self._reasoning_row(t) for t in (*open_trades, *closed)]
        rows.sort(key=lambda r: r.get("entry_ts") or "", reverse=True)
        return rows[:_FEED_LIMIT]

    def _by_archetype(self, closed: list[ClosedTrade]) -> list[dict[str, Any]]:
        groups: dict[str, list[ClosedTrade]] = defaultdict(list)
        for t in closed:
            groups[t.entry.setup_archetype or "UNKNOWN"].append(t)
        out: list[dict[str, Any]] = []
        for archetype, ts in sorted(groups.items()):
            gross = [g for g in (_gross_pnl(t) for t in ts) if g is not None]
            rs = [r for r in (_gross_r(t) for t in ts) if r is not None]
            wins = sum(1 for g in gross if g > 0)
            out.append({
                "setup_archetype": archetype,
                "n": len(ts),
                "win_rate": round(wins / len(gross), 4) if gross else None,
                "avg_gross_r": round(sum(rs) / len(rs), 4) if rs else None,
                "total_gross_krw": round(sum(gross), 2) if gross else 0.0,
            })
        return out


__all__ = ["ShadowPerfReader"]
