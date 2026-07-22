"""주식 대시보드 S1 — Gen2 실매매 성과 reader (shadow/counterfactual trade_events 기반·read-only).

대표님 철학: "후보 잘 뽑아도 매매 못하면 꽝" → 후보 성과가 아니라 **실제(반사실) 매매 성과**를 집계한다.
소스 = ``<log_dir>/<mode>/trade_events.jsonl``(Gen2·D0 shadow가 counterfactual 파티션에 기록) →
:func:`build_closed_trades`(멱등 페어링·OPEN 포함) → ClosedTrade[] → P&L 시계열·KPI·오픈/청산·archetype 집계.

옛 Gen1(paper_order_log·shadow_reader.py)은 라이브 死(2026-06-28 감사). 이 reader가 Gen2 대체. (docs/dashboard_redesign.md S1.)

정직(날조 금지):
  - **persisted net**: 비용(commission/STT)은 청산 시 이미 확정돼 TRADE_CLOSED attribution 에 영속된다 —
    ``net_pnl``/``net_r`` 로 그 값을 직독한다(재계산 금지·이원화 방지, shadow_trade_summary SSOT 공유).
    ``net_available`` = 집계 대상 closed 가 전부 net 을 가질 때만 True. gross 진단축은 병행 보존.
  - **offline-honest**: trade_events 파일 부재(봇 미가동) → ``available=False`` + 빈 집계(가짜 0 아님).
  - malformed 라인은 honest-skip(전체 죽이지 않음).
"""
from __future__ import annotations

import json
import math
from collections import defaultdict
from collections.abc import Callable
from pathlib import Path
from typing import Any

from trade.infra.surface_export import journal_health_summary
from trade.learn.deny_ledger import read_deny_ledger_health
from trade.learn.exit_attribution import trade_event_partition_paths
from trade.learn.measurement.promotion_report import (
    build_promotion_report,
    load_promotion_availability,
)
from trade.learn.measurement.shadow_trade_summary import entry_date as _entry_date
from trade.learn.measurement.shadow_trade_summary import exit_date as _summary_exit_date
from trade.learn.measurement.shadow_trade_summary import gross_pnl as _gross_pnl
from trade.learn.measurement.shadow_trade_summary import gross_r as _gross_r
from trade.learn.measurement.shadow_trade_summary import (
    load_shadow_closed_trade_build_result_with_malformed,
    load_shadow_closed_trades,
)
from trade.learn.measurement.shadow_trade_summary import net_pnl as _net_pnl
from trade.learn.measurement.shadow_trade_summary import net_r as _net_r
from trade.shared.contracts.trade_journal import ClosedTrade, TradeStatus
from trade.shared.quant.risk_metrics import unrealized_r_multiple

_FEED_LIMIT = 50  # 청산 피드 최근 N건
# ShadowBook D7 영속 파일(= trade.infra.runtime.shadow_lifecycle._BOOK_FILENAME 의 파일 계약).
# 이 reader 가 last_seen_price(shadow observe 루프가 관측한 실시간 가격)를 읽어 오픈 포지션 미실현 손익을
# 산출한다 → 별도 시세 피드 불요(no-secrets 대시보드 불변 보존). round-trip 테스트가 파일명 drift 를 잡는다.
_SHADOW_BOOK_FILENAME = "shadow_book.json"


def _exit_date(t: ClosedTrade) -> str | None:
    """청산 귀속일(YYYY-MM-DD). 구형 원장 누락은 진입일로 추정하지 않는다."""
    return _summary_exit_date(t)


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

    def _live_positions(self) -> tuple[dict[str, dict[str, Any]], bool, dict[str, object]]:
        """shadow_book.json(ShadowBook D7 영속) → (trade_id별 라이브 오픈 상태, book 로드 성공 여부).

        ``last_seen_price`` = shadow observe 루프가 마지막으로 관측한 실시간 가격(reader 자체 시세 fetch 0).
        부재(봇 미가동)/손상 → ({}, False) (fail-soft·라이브 UI 가 절대 500 안 나게·trade_events honest-skip 동형).
        loaded=False 면 orphan 필터(state)를 적용하지 않는다(파일 부재/손상 시 실제 오픈 오숨김 방지).
        한 번만 읽어 out·loaded 를 함께 판정(observe 가 2초마다 재기록 → 두 번 읽기의 TOCTOU 회피)."""
        path = self._dir / _SHADOW_BOOK_FILENAME
        try:
            raw = json.loads(path.read_text(encoding="utf-8"))
        except FileNotFoundError:
            return {}, False, {"tracking_status": "UNKNOWN"}
        except (OSError, ValueError):
            return {}, False, {"tracking_status": "BROKEN"}
        positions = raw.get("positions") if isinstance(raw, dict) else None
        if not isinstance(positions, dict):
            return {}, False, {"tracking_status": "BROKEN"}
        journal_health = journal_health_summary(raw)
        integrity: dict[str, object] = {
            "tracking_status": journal_health["tracking_status"],
            "emit_failure_total": journal_health["emit_failure_total"],
        }
        out: dict[str, dict[str, Any]] = {}
        for entry in positions.values():
            if not isinstance(entry, dict):
                continue
            pos = entry.get("position")
            tid = entry.get("trade_id")
            if not isinstance(pos, dict) or not isinstance(tid, str):
                continue
            _tr = entry.get("last_forecast")
            out[tid] = {
                "last_seen_price": entry.get("last_seen_price"),
                "qty_open": pos.get("qty_open"),
                "current_stop": pos.get("current_stop"),
                "high_water_price": pos.get("high_water_price"),
                # 슬라이스 D: 마지막 manage 판정의 실소비 forecast attribution(봇 사고과정 —
                # shadow_lifecycle 스탬프 그대로·reader 재계산 0). 부재/비dict = None(honest 미표시).
                "forecast_trace": _tr if isinstance(_tr, dict) else None,
            }
        return out, True, integrity

    # ------------------------------------------------------------------ load
    def _load_trades(self) -> list[ClosedTrade]:
        # SSOT 로더(honest-skip span-glob) = trade.learn.measurement.shadow_trade_summary — /pnl·digest 와 동일
        # 파서(이원화 금지). 대시보드는 라이브 UI 라 손상 라인 skip(cohort 의 raise-on-corrupt 와 정책 구분).
        return load_shadow_closed_trades(self._dir)

    # ------------------------------------------------------------------ public
    def state(self) -> dict[str, Any]:
        build_result, malformed = load_shadow_closed_trade_build_result_with_malformed(self._dir)
        trades = list(build_result.trades)
        live, book_loaded, integrity = self._live_positions()
        integrity["malformed"] = malformed
        integrity.update(build_result.integrity_counts())
        deny_health = read_deny_ledger_health(self._dir)
        integrity.update(deny_health.integrity_counts())
        integrity["deny_tracking_status"] = deny_health.tracking_status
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
        # net 은 청산 시 영속된 attribution 직독 — 집계 대상 closed 가 전부 net 을 가질 때만 완전.
        # 이 단일 게이트를 모든 net-표시 메서드에 주입한다(스코프별 재계산 금지 → 부분 net 누출 차단).
        net_available = self._net_available(closed)
        trade_dates = sorted(
            date_value
            for trade in trades
            if (date_value := _entry_date(trade)) is not None
        )
        availability = load_promotion_availability(
            self._dir,
            required_start_date=trade_dates[0] if trade_dates else None,
            required_end_date=trade_dates[-1] if trade_dates else None,
            required_session_dates=tuple(sorted(set(trade_dates))),
        )
        return {
            "mode": self._mode,
            "available": self._available(),
            "net_available": net_available,
            "kpis": self._kpis(closed, net_available),
            "pnl_series": self._pnl_series(closed, net_available),
            "growth": self._growth(closed),
            "entries": self._entries(open_trades, closed),
            "open_positions": open_rows,
            "closed_feed": closed_rows,
            "by_archetype": self._by_archetype(closed, net_available),
            "by_strategy": self._by_strategy(closed, net_available),  # D4: 정책축 병기
            "r_distribution": self._r_distribution(closed),
            "monthly_returns": self._monthly_returns(closed),
            "by_setup": self._by_setup(closed),
            "reasoning_feed": reasoning_rows,
            # SH-7.4: Tier-1 승격 판정(순수 측정·근거 제공만·auto-promotion 없음). 로드된 trades 재사용.
            "promotion_report": build_promotion_report(
                build_result, integrity=integrity, availability=availability
            ).to_dict(),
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
    @staticmethod
    def _net_available(closed: list[ClosedTrade]) -> bool:
        """집계 대상 closed 가 전부 net(P&L·R)을 가질 때만 True — 부분/legacy 는 False.

        전 net-표시 스코프(kpis·pnl_series·grouped)가 이 하나의 판정을 공유한다(shadow_trade_summary
        SSOT 와 동일 규약). 하나라도 net 결측이면 어느 표면도 net 을 보이지 않는다(부분 net 오표시 금지)."""
        return bool(closed) and all(
            _net_pnl(t) is not None and _net_r(t) is not None for t in closed
        )

    def _kpis(self, closed: list[ClosedTrade], net_available: bool) -> dict[str, Any]:
        n = len(closed)
        if n == 0:
            return {"n_closed": 0, "win_rate": None, "net_win_rate": None,
                    "avg_gross_r": None, "avg_net_r": None, "profit_factor": None,
                    "net_profit_factor": None, "expectancy_r": None,
                    "max_drawdown_krw": None, "sqn": None,
                    "total_gross_krw": 0.0, "total_net_krw": None, "avg_holding_min": None}
        gross = [g for g in (_gross_pnl(t) for t in closed) if g is not None]
        rs = [r for r in (_gross_r(t) for t in closed) if r is not None]
        # net = 청산 시 영속값 직독. 전역 게이트(net_available)가 True 일 때만 net 지표 산출 —
        # 스코프별 재판정 금지(부분 net 누출 차단·state 와 동일 판정).
        net = [v for v in (_net_pnl(t) for t in closed) if v is not None]
        net_rs = [v for v in (_net_r(t) for t in closed) if v is not None]
        net_complete = net_available
        net_wins = [v for v in net if v > 0]
        net_losses = [v for v in net if v < 0]
        net_win_loss = len(net_wins) + len(net_losses)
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
            # net_win_rate 분모 = net_wins+net_losses(breakeven 제외) — 인접 gross win_rate 와 동일 관습.
            "net_win_rate": (
                round(len(net_wins) / net_win_loss, 4) if net_complete and net_win_loss else None
            ),
            "avg_gross_r": round(expectancy_r, 4) if expectancy_r is not None else None,
            "avg_net_r": round(sum(net_rs) / len(net_rs), 4) if net_complete and net_rs else None,
            "profit_factor": round(profit_factor, 3) if profit_factor is not None else None,
            "net_profit_factor": (
                round(sum(net_wins) / abs(sum(net_losses)), 3)
                if net_complete and net_losses else None
            ),
            "expectancy_r": round(expectancy_r, 4) if expectancy_r is not None else None,
            "max_drawdown_krw": self._max_drawdown(closed),
            "sqn": round(sqn, 3) if sqn is not None else None,
            "total_gross_krw": round(sum(gross), 2),
            "total_net_krw": round(sum(net), 2) if net_complete else None,
            "avg_holding_min": round(avg_holding_min, 1) if avg_holding_min is not None else None,
        }

    def _pnl_series(
        self, closed: list[ClosedTrade], net_available: bool = False
    ) -> list[dict[str, Any]]:
        """일별 실현 gross+net + 누적(PnL 그래프: 막대=일별·선=누적). 청산일(entry date 근사) 오름차순.

        net 계열은 전역 게이트(net_available)가 True 일 때만 채운다 — 스코프별 재판정 대신 state 의
        단일 판정을 받는다(net 없는 trade 가 date 필터로 먼저 빠져 net_missing 을 못 마킹하는 누출 차단).
        _max_drawdown 은 gross 만 쓰므로 기본 False 로 호출(net 계열 무시)."""
        by_day_gross: dict[str, float] = defaultdict(float)
        by_day_net: dict[str, float] = defaultdict(float)
        for t in closed:
            d = _exit_date(t)
            g = _gross_pnl(t)
            if d is None or g is None:
                continue
            by_day_gross[d] += g
            nv = _net_pnl(t)
            if nv is not None:
                by_day_net[d] += nv
        net_complete = net_available
        cumulative_gross = 0.0
        cumulative_net = 0.0
        out: list[dict[str, Any]] = []
        for d in sorted(by_day_gross):
            cumulative_gross += by_day_gross[d]
            cumulative_net += by_day_net[d]
            out.append({
                "date": d,
                "realized_gross_krw": round(by_day_gross[d], 2),
                "cumulative_gross_krw": round(cumulative_gross, 2),
                "realized_net_krw": round(by_day_net[d], 2) if net_complete else None,
                "cumulative_net_krw": round(cumulative_net, 2) if net_complete else None,
            })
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
        # 미실현 손익(gross — 오픈 포지션은 청산 비용이 아직 확정 안 돼 net 산출 불가·의도적 gross).
        # 현재가(last_seen_price)·entry 둘 다 유한값일 때만 산출, 아니면 None(봇 미가동·진입 직후
        # 미관측 시 날조 0 금지·정직).
        priced = isinstance(current, (int, float)) and math.isfinite(float(current))
        upnl = ur = upct = None
        if priced and isinstance(entry_px, (int, float)) and math.isfinite(entry_px):
            delta = float(current) - entry_px
            if isinstance(qty_open, int) and qty_open > 0:
                upnl = delta * qty_open
            # R 산출 SSOT = risk_metrics.unrealized_r_multiple (surface_export 반사실 book 과 동일 공식).
            ur = unrealized_r_multiple(current, entry_px, risk)
            if entry_px > 0:
                upct = delta / entry_px * 100.0
        return {
            "trade_id": e.trade_id, "symbol": e.symbol,
            "entry_price_krw": entry_px,
            "current_price_krw": float(current) if priced else None,
            "unrealized_pnl_krw": upnl,   # gross(오픈은 청산비용 미확정 → net 없음)
            "unrealized_r": ur,
            "unrealized_pct": upct,
            "initial_stop_krw": e.initial_stop_price_krw,
            "current_stop_krw": lv.get("current_stop"),
            "high_water_krw": lv.get("high_water_price"),
            "initial_risk_per_share_krw": risk,
            "target_qty": e.target_qty,
            "qty_open": qty_open if isinstance(qty_open, int) else e.target_qty,
            "setup_archetype": e.setup_archetype,
            # ⚠️ 수리(2026-07-22): 오픈 행이 strategy_id/policy_version 을 안 실어(청산 행 `_closed_row`
            # 는 실음) 화면 "전략" 컬럼이 값이 있는데도 "미스탬프"로 떴다(index.html:1617 은 strategy_id
            # 부재를 미스탬프로 렌더). shadow_book 원장엔 S04_swing_breakout 등 실값이 있다 — 표시 결함.
            "strategy_id": e.strategy_id,
            "policy_version": e.policy_version,
            "entry_ts": e.entry_decision_ts,
            # 슬라이스 D: 봇 사고과정(마지막 manage 실소비 forecast). 부재=None(정직 미표시).
            "forecast_trace": lv.get("forecast_trace"),
        }  # 현재가·미실현손익 = shadow_book.json last_seen_price 결합(observe 실시간 관측가). 진입 직후/봇off=None(정직)

    def _closed_row(self, t: ClosedTrade) -> dict[str, Any]:
        e, o = t.entry, t.outcome
        assert o is not None  # closed 필터 통과
        return {
            "trade_id": e.trade_id, "symbol": e.symbol,
            "setup_archetype": e.setup_archetype,
            "strategy_id": e.strategy_id,
            "policy_version": e.policy_version,
            "entry_ts": e.entry_decision_ts,  # 진입 위치 차트(S6b) 마커 배치용
            "exit_ts": o.exit_decision_ts,
            "entry_price_krw": e.entry_avg_fill_price_krw,
            "exit_price_krw": o.exit_avg_fill_price_krw,
            "exit_reason": o.exit_reason.value, "exit_tier": o.exit_tier.value,
            "closed_qty": o.closed_qty,
            "gross_pnl_krw": _gross_pnl(t),
            "gross_r": round(_gross_r(t), 3) if _gross_r(t) is not None else None,
            "holding_min": round(o.holding_seconds / 60.0, 1) if o.holding_seconds is not None else None,
            "net_pnl_krw": _net_pnl(t),  # 청산 시 영속된 net(재계산 금지)
            "net_r": round(_net_r(t), 3) if _net_r(t) is not None else None,
            "mfe_r": o.excursions.mfe_r if o.excursions is not None else None,
            "mae_r": o.excursions.mae_r if o.excursions is not None else None,
            "giveback_r": o.giveback_r,
            "max_data_age_seconds": o.max_data_age_seconds,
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

    def _grouped_gross(
        self, closed: list[ClosedTrade], key_fn: Callable[[ClosedTrade], str], key_name: str,
        net_available: bool,
    ) -> list[dict[str, Any]]:
        """gross+net 성과를 임의 축(key_fn)으로 그룹핑 — by_archetype·by_strategy 공통 로직(SSOT).

        ``key_name`` = 결과 행의 축 필드명(setup_archetype / strategy_id). win_rate = wins / 집계가능
        gross 건수(gross 부재는 분모 제외·정직). net 은 **전역 게이트**(net_available)가 True 일 때만
        버킷별 산출 — 버킷별 재판정 대신 state 의 단일 판정을 받는다(부분 net 오표시 차단·F2)."""
        groups: dict[str, list[ClosedTrade]] = defaultdict(list)
        for t in closed:
            groups[key_fn(t)].append(t)
        out: list[dict[str, Any]] = []
        for key, ts in sorted(groups.items()):
            gross = [g for g in (_gross_pnl(t) for t in ts) if g is not None]
            rs = [r for r in (_gross_r(t) for t in ts) if r is not None]
            net = [v for v in (_net_pnl(t) for t in ts) if v is not None]
            net_rs = [v for v in (_net_r(t) for t in ts) if v is not None]
            wins = sum(1 for g in gross if g > 0)
            net_wins = sum(1 for v in net if v > 0)
            net_losses = sum(1 for v in net if v < 0)
            net_win_loss = net_wins + net_losses
            out.append({
                key_name: key,
                "n": len(ts),
                "win_rate": round(wins / len(gross), 4) if gross else None,
                "avg_gross_r": round(sum(rs) / len(rs), 4) if rs else None,
                "total_gross_krw": round(sum(gross), 2) if gross else 0.0,
                # net_win_rate 분모 = net_wins+net_losses(breakeven 제외) — gross win_rate 관습 일치.
                "net_win_rate": (
                    round(net_wins / net_win_loss, 4) if net_available and net_win_loss else None
                ),
                "avg_net_r": round(sum(net_rs) / len(net_rs), 4) if net_available and net_rs else None,
                "total_net_krw": round(sum(net), 2) if net_available else None,
            })
        return out

    def _by_archetype(
        self, closed: list[ClosedTrade], net_available: bool
    ) -> list[dict[str, Any]]:
        return self._grouped_gross(
            closed, lambda t: t.entry.setup_archetype or "UNKNOWN", "setup_archetype", net_available
        )

    def _by_strategy(
        self, closed: list[ClosedTrade], net_available: bool
    ) -> list[dict[str, Any]]:
        # D4: 정책축(strategy_id) 병기 — 측정축(setup_archetype)과 별개(둘은 의도적으로 다른 축, R-트랙).
        return self._grouped_gross(
            closed, lambda t: t.entry.strategy_id or "UNKNOWN", "strategy_id", net_available
        )

    # ---- 분석 블록(대시보드 표시 전용·측정/order-path 무접촉) --------------------
    # 고정 R 구간(엣지 mutually-exclusive·gap 0): r 하나가 정확히 한 bin 에만 귀속.
    _R_BINS: tuple[tuple[str, Callable[[float], bool]], ...] = (
        ("≤-2R", lambda r: r <= -2),
        ("-2~-1R", lambda r: -2 < r <= -1),
        ("-1~0R", lambda r: -1 < r < 0),
        ("0~1R", lambda r: 0 <= r < 1),
        ("1~2R", lambda r: 1 <= r < 2),
        ("2~3R", lambda r: 2 <= r < 3),
        ("≥3R", lambda r: r >= 3),
    )

    def _r_distribution(self, closed: list[ClosedTrade]) -> dict[str, Any]:
        """per-trade gross R 히스토그램(고정 구간). gross R 부재(None)는 분모서 제외·정직.
        빈 bin 은 count 0·sum_r 0.0 로 항상 전 구간 표시(offline 도 동일 뼈대)."""
        rs = [r for r in (_gross_r(t) for t in closed) if r is not None]
        buckets: dict[str, list[float]] = {label: [] for label, _ in self._R_BINS}
        for r in rs:
            for label, pred in self._R_BINS:
                if pred(r):
                    buckets[label].append(r)
                    break
        bins = [
            {"label": label, "count": len(buckets[label]),
             "sum_r": round(sum(buckets[label]), 3) if buckets[label] else 0.0}
            for label, _ in self._R_BINS
        ]
        mean_r = round(sum(rs) / len(rs), 4) if rs else None
        return {"bins": bins, "mean_r": mean_r, "n": len(rs)}

    def _monthly_returns(self, closed: list[ClosedTrade]) -> list[dict[str, Any]]:
        """월별(YYYY-MM) gross R 합·건수·승률. 귀속월 = 실제 ``_exit_date``.
        구형 원장의 exit_decision_ts 누락 trade는 진입월로 추정하지 않고 제외한다.
        월 오름차순. win_rate = wins/(wins+losses) — _gross_pnl 부호 0 제외(무손익=미결정)·_kpis 규약과 동일."""
        by_month: dict[str, list[ClosedTrade]] = defaultdict(list)
        for t in closed:
            d = _exit_date(t)
            if d is None:
                continue
            by_month[d[:7]].append(t)
        out: list[dict[str, Any]] = []
        for month in sorted(by_month):
            ts = by_month[month]
            rs = [r for r in (_gross_r(t) for t in ts) if r is not None]
            gross = [g for g in (_gross_pnl(t) for t in ts) if g is not None]
            wins = sum(1 for g in gross if g > 0)
            losses = sum(1 for g in gross if g < 0)
            win_loss = wins + losses
            out.append({
                "month": month,
                "sum_r": round(sum(rs), 3) if rs else 0.0,
                "count": len(ts),
                "win_rate": round(wins / win_loss, 4) if win_loss > 0 else None,
            })
        return out

    def _by_setup(self, closed: list[ClosedTrade]) -> list[dict[str, Any]]:
        """전략(strategy_id)별 확장 성과(win_rate·expectancy_r·profit_factor·total_r·avg_hold_min).
        win/loss/PF/expectancy 규약 = _kpis 와 동일(0-PnL 은 win/loss 제외·손실 0 → PF None). total_r 내림차순."""
        groups: dict[str, list[ClosedTrade]] = defaultdict(list)
        for t in closed:
            groups[t.entry.strategy_id or "UNKNOWN"].append(t)
        out: list[dict[str, Any]] = []
        for strategy_id, ts in groups.items():
            gross = [g for g in (_gross_pnl(t) for t in ts) if g is not None]
            rs = [r for r in (_gross_r(t) for t in ts) if r is not None]
            wins = [g for g in gross if g > 0]
            losses = [g for g in gross if g < 0]
            win_loss = len(wins) + len(losses)
            win_rate = (len(wins) / win_loss) if win_loss > 0 else None
            expectancy_r = (sum(rs) / len(rs)) if rs else None
            profit_factor = (sum(wins) / abs(sum(losses))) if losses else None  # 손실 0 → None(소표본)
            holds = [t.outcome.holding_seconds for t in ts
                     if t.outcome is not None and t.outcome.holding_seconds is not None]
            avg_hold_min = (sum(holds) / len(holds) / 60.0) if holds else None
            out.append({
                "strategy_id": strategy_id,
                "count": len(ts),
                "win_rate": round(win_rate, 4) if win_rate is not None else None,
                "expectancy_r": round(expectancy_r, 4) if expectancy_r is not None else None,
                "profit_factor": round(profit_factor, 3) if profit_factor is not None else None,
                "total_r": round(sum(rs), 3) if rs else 0.0,
                "avg_hold_min": round(avg_hold_min, 1) if avg_hold_min is not None else None,
            })
        out.sort(key=lambda row: row["total_r"], reverse=True)
        return out


__all__ = ["ShadowPerfReader"]
