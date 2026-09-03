"""미장(US) shadow 실매매 성과 reader — US counterfactual trade_events + us_shadow_book 집계(read-only).

국장 :class:`~dashboard.shadow_perf_reader.ShadowPerfReader` 의 US 미러. 미장 shadow 러너가
``data/us/ledger/counterfactual/trade_events-<date>.jsonl`` 에 ENTRY_SNAPSHOT/FILL/TRADE_CLOSED 를
남기고 ``data/us/state/us_shadow_book.json`` 에 오픈 포지션·running realized 를 영속한다 —
이 reader 가 그 둘을 읽어 오픈/청산/KPI 를 서빙한다.

**국장과의 결정적 차이 = 통화·P&L 소스(원칙 A — 실스키마 확인):**
  - TradeEvent/EntrySnapshot/ClosedOutcome 계약은 **byte-호환** → 구조 페어링(:func:`build_closed_trades`)과
    파티션 탐색(:func:`trade_event_partition_paths`)은 국장 SSOT 를 그대로 **재사용**(이원화 금지).
  - 그러나 US 청산 손익은 payload 의 ``net_usd`` 에 실린다(``pnl`` 은 None). ``ClosedOutcome`` 엔
    ``net_usd`` 필드가 없어(국장 gross_pnl/gross_r 경로가 None 반환) → **원장 raw TRADE_CLOSED 에서
    ``net_usd`` 를 직접 추출**한다. US 는 net(비용 반영)이라 ``net_available=True``·통화=USD.
  - 오픈 포지션 book 스키마도 국장(nested ``{position:{...}, last_seen_price}``)과 달리 flat
    (``{trade_id, symbol, qty, avg_price, stop, last_price, ...}``) → US 전용 파싱.

경계(architecture.md·security.md): 대시보드는 ``us_trade`` 를 **import 하지 않는다**(표면 소비 허용
범위 = ``trade.shared`` 뿐). US 원장/상태 경로는 us_trade/paths.py 리터럴을 **값 미러**하고 env 로 오버라이드한다.

정직(offline-honest·날조 금지):
  - 원장 파티션 부재(러너 미가동)·book 부재/손상 → ``available=False`` + 빈 집계(가짜 0 아님).
  - malformed 라인은 honest-skip(전체 죽이지 않음).
"""
from __future__ import annotations

import json
import math
from collections import defaultdict
from pathlib import Path
from typing import Any

from trade.learn.deny_ledger import read_deny_ledger_health
from trade.learn.exit_attribution import build_closed_trades, trade_event_partition_paths
from trade.shared.contracts.trade_journal import (
    ClosedTrade,
    TradeEvent,
    TradeEventType,
    TradeStatus,
)
from trade.shared.utils.log_partition import dated_log_partition_paths

# us_trade/paths.py US_DATA_LEDGER_DIR / US_DATA_STATE_DIR 와 동일 리터럴(대시보드는 us_trade 를
# import 하지 않는다 — 값만 미러·env US_DASHBOARD_LEDGER_DIR / US_DASHBOARD_STATE_DIR 오버라이드).
DEFAULT_US_LEDGER_DIR = "data/us/ledger"
DEFAULT_US_STATE_DIR = "data/us/state"
# us_trade/infra/us_shadow_runner.py US_SHADOW_BOOK_FILENAME 와 동일 리터럴.
_US_SHADOW_BOOK_FILENAME = "us_shadow_book.json"
# 비교군(LLM 증분가치 대조) book 루트 — us_shadow_runner 의 comparison arm 파티션과 동일 리터럴.
# 본장부와 분리 노출한다: "봇이 고른 보유"와 "규칙 적격 전체가 들었을 보유"를 섞으면 owner 가
# 봇 성과를 오독한다(2026-09-03 실사고 — 비교군 RPRX 관리 로그를 본장부 보유로 오인).
_COMPARISON_ARMS_DIRNAME = "comparison_arms"

_FEED_LIMIT = 50  # 청산 피드 최근 N건
# round-trip 페어링엔 ENTRY_SNAPSHOT + TRADE_CLOSED 만 필요하고, US FILL payload 는 ``price``/``qty`` 키를
# 쓴다(국장 TradeFill 의 ``price_krw`` 계약과 불일치 → build_closed_trades 가 매 poll 마다 honest-skip 경고
# 폭주). 이 reader 는 fill 데이터를 소비하지 않으므로(오픈 qty 는 book 이 권위) fill 이벤트를 페어링 전 제외한다.
_FILL_EVENT_TYPES = frozenset({TradeEventType.FILL, TradeEventType.PARTIAL_FILL})
_ENTRY_DENY_STEM = "entry_deny"
_ENTRY_DENY_SCHEMA = "entry_deny.v1"


def _finite(v: Any) -> float | None:
    """유한한 숫자만 float 으로, 아니면 None(날조 0 금지)."""
    if isinstance(v, bool):
        return None
    if isinstance(v, (int, float)) and math.isfinite(float(v)):
        return float(v)
    return None


class UsShadowPerfReader:
    """US counterfactual trade_events + us_shadow_book → 미장 shadow 성과(오픈/청산/KPI·net USD)."""

    def __init__(
        self,
        ledger_dir: str | Path = DEFAULT_US_LEDGER_DIR,
        state_dir: str | Path = DEFAULT_US_STATE_DIR,
        *,
        mode: str = "counterfactual",
    ) -> None:
        self._mode = mode
        # 파티션 디렉토리(<ledger_dir>/<mode>) — 국장 ShadowPerfReader 와 동형(counterfactual=shadow).
        self._dir = Path(ledger_dir) / mode
        self._book_path = Path(state_dir) / _US_SHADOW_BOOK_FILENAME
        self._comparison_root = Path(state_dir) / _COMPARISON_ARMS_DIRNAME

    # ------------------------------------------------------------------ load
    def _load(self) -> tuple[list[ClosedTrade], dict[str, float]]:
        """US 원장 파티션을 1-pass 로 읽어 (ClosedTrade[], trade_id→net_usd 합) 반환.

        구조 페어링은 :func:`build_closed_trades`(SSOT 재사용)로, 손익은 raw TRADE_CLOSED payload 의
        ``net_usd`` 로(ClosedOutcome 이 net_usd 를 버리므로 별도 추출). malformed 라인 honest-skip·부재 시 빈값."""
        events: list[TradeEvent] = []
        net_by_tid: dict[str, float] = defaultdict(float)
        for path in trade_event_partition_paths(self._dir):
            for line in path.read_text(encoding="utf-8").splitlines():
                line = line.strip()
                if not line:
                    continue
                try:
                    raw = json.loads(line)
                    ev = TradeEvent.from_dict(raw)
                except (ValueError, json.JSONDecodeError):
                    continue  # malformed honest-skip
                if ev.event_type in _FILL_EVENT_TYPES:
                    continue  # fill 미소비 + US price_krw 계약 불일치 경고 폭주 차단(위 상수 주석)
                events.append(ev)
                if ev.event_type is TradeEventType.TRADE_CLOSED:
                    net = _finite(ev.payload.get("net_usd")) if isinstance(ev.payload, dict) else None
                    if net is not None:
                        net_by_tid[ev.trade_id] += net
        return build_closed_trades(events), dict(net_by_tid)

    def _load_book(self) -> tuple[dict[str, Any], bool]:
        """us_shadow_book.json → (raw dict, loaded). 부재/손상 → ({}, False)(fail-soft·라이브 UI 무500)."""
        try:
            raw = json.loads(self._book_path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return {}, False
        return (raw, True) if isinstance(raw, dict) else ({}, False)

    def _available(self) -> bool:
        return bool(trade_event_partition_paths(self._dir))

    def _entry_denies(self) -> dict[str, Any]:
        """Read US armed-but-denied limit touches without treating a global hold as an opportunity."""
        health = read_deny_ledger_health(self._dir)
        rows: list[dict[str, Any]] = []
        malformed = 0
        errors: list[str] = []
        for path in dated_log_partition_paths(self._dir, _ENTRY_DENY_STEM):
            try:
                lines = path.read_text(encoding="utf-8").splitlines()
            except OSError as exc:
                errors.append(f"{path.name}:{type(exc).__name__}")
                continue
            for line in lines:
                try:
                    raw = json.loads(line)
                except json.JSONDecodeError:
                    malformed += 1
                    continue
                features = raw.get("features") if isinstance(raw, dict) else None
                if not (
                    isinstance(raw, dict)
                    and raw.get("schema_version") == _ENTRY_DENY_SCHEMA
                    and raw.get("source") == "shadow"
                    and raw.get("action") == "BLOCK"
                    and raw.get("would_trigger") is True
                    and isinstance(features, dict)
                    and features.get("market") == "US"
                    and features.get("stage") == "TOUCH_FILL"
                ):
                    malformed += 1
                    continue
                rows.append({
                    "event_id": raw.get("event_id"),
                    "at_utc": raw.get("at_utc"),
                    "trading_date": raw.get("trading_date"),
                    "symbol": raw.get("symbol"),
                    "reason": raw.get("reason"),
                    "playbook": raw.get("playbook"),
                    "plan_id": features.get("plan_id"),
                    "strategy_id": features.get("strategy_id"),
                    "leg_index": features.get("leg_index"),
                    "limit_price": _finite(features.get("limit_price")),
                    "observed_price": _finite(features.get("observed_price")),
                    "comparison_arm": features.get("comparison_arm"),
                })
        rows.sort(key=lambda row: str(row.get("at_utc") or ""))
        by_reason: dict[str, int] = {}
        for row in rows:
            reason = str(row.get("reason") or "unknown")
            by_reason[reason] = by_reason.get(reason, 0) + 1
        status = "BROKEN" if errors else health.tracking_status
        return {
            "schema": _ENTRY_DENY_SCHEMA,
            "tracking_status": status,
            "total": len(rows),
            "by_reason": dict(sorted(by_reason.items())),
            "recent": rows[-20:],
            "latest_at_utc": rows[-1].get("at_utc") if rows else None,
            "malformed": malformed,
            "write_failure_total": health.write_failure_total,
            "error": ", ".join(errors) if errors else None,
            "blank_reason": (
                "실제 limit touch가 entry hold로 차단된 기록이 없습니다."
                if not rows and not errors else None
            ),
        }

    # ------------------------------------------------------------------ public
    def state(self) -> dict[str, Any]:
        trades, net_by_tid = self._load()
        book, book_loaded = self._load_book()
        closed = [
            t for t in trades
            if t.status == TradeStatus.CLOSED and net_by_tid.get(t.entry.trade_id) is not None
        ]
        open_rows = self._open_rows(book)
        closed_rows = [self._closed_row(t, net_by_tid) for t in closed[-_FEED_LIMIT:]]
        realized_total = _finite(book.get("realized_net_usd_total")) if book_loaded else None
        return {
            "mode": self._mode,
            "currency": "USD",
            "available": self._available(),
            "net_available": True,  # US 는 net(비용 반영·net_usd) — 국장 gross 전용과 다름
            "book_loaded": book_loaded,
            "kpis": self._kpis(closed, net_by_tid, realized_total),
            "open_positions": open_rows,
            "closed_feed": closed_rows,
            "entries": self._entries(trades, closed, open_rows),
            "entry_denies": self._entry_denies(),
            # 비교군(관측 전용) 보유 — 본장부 open_positions 와 절대 합산하지 않는다(봇 성과 아님).
            "comparison": self._comparison_state(),
        }

    def _comparison_state(self) -> dict[str, Any]:
        """비교군 arm 별 book 오픈 포지션(관측 전용). arm 디렉토리 부재 = 빈 dict(비교 미가동 정상)."""
        out: dict[str, Any] = {}
        try:
            arm_dirs = sorted(p for p in self._comparison_root.iterdir() if p.is_dir())
        except OSError:
            return out
        for arm_dir in arm_dirs:
            path = arm_dir / _US_SHADOW_BOOK_FILENAME
            try:
                raw = json.loads(path.read_text(encoding="utf-8"))
            except (OSError, ValueError):
                continue  # book 없는 arm 디렉토리/손상 — honest-skip(비교군은 표시 보조축)
            if not isinstance(raw, dict):
                continue
            out[arm_dir.name.upper()] = {
                "execution_authority": "OBSERVATION_ONLY",
                "open_positions": self._open_rows(raw),
                "realized_net_usd_total": _finite(raw.get("realized_net_usd_total")),
            }
        return out

    # ------------------------------------------------------------------ aggregations
    def _net_usd(self, t: ClosedTrade, net_by_tid: dict[str, float]) -> float | None:
        return net_by_tid.get(t.entry.trade_id)

    def _net_r(self, t: ClosedTrade, net_by_tid: dict[str, float]) -> float | None:
        """net R은 생산자가 비용·실체결 R로 확정한 persisted 값을 우선한다.

        구 US 원장(pnl=None)은 기존 ENTRY_SNAPSHOT 분모 재계산으로만 폴백한다.
        """
        pnl = t.outcome.pnl if t.outcome is not None else None
        persisted = pnl.realized_r_multiple if pnl is not None else None
        if (
            isinstance(persisted, (int, float))
            and not isinstance(persisted, bool)
            and math.isfinite(persisted)
        ):
            return float(persisted)
        net = self._net_usd(t, net_by_tid)
        if net is None or t.outcome is None:
            return None
        denom = t.entry.initial_risk_per_share_krw * t.outcome.closed_qty
        if denom <= 0 or not math.isfinite(denom):
            return None
        r = net / denom
        return r if math.isfinite(r) else None

    def _kpis(
        self, closed: list[ClosedTrade], net_by_tid: dict[str, float], realized_total: float | None
    ) -> dict[str, Any]:
        n = len(closed)
        nets = [x for x in (self._net_usd(t, net_by_tid) for t in closed) if x is not None]
        rs = [r for r in (self._net_r(t, net_by_tid) for t in closed) if r is not None]
        wins = [x for x in nets if x > 0]
        losses = [x for x in nets if x < 0]
        win_loss = len(wins) + len(losses)
        win_rate = (len(wins) / win_loss) if win_loss > 0 else None
        expectancy_r = (sum(rs) / len(rs)) if rs else None
        profit_factor = (sum(wins) / abs(sum(losses))) if losses else None  # 손실 0 → None(소표본)
        holds = [
            t.outcome.holding_seconds for t in closed
            if t.outcome is not None and t.outcome.holding_seconds is not None
        ]
        avg_holding_min = (sum(holds) / len(holds) / 60.0) if holds else None
        return {
            "n_closed": n,
            "win_rate": round(win_rate, 4) if win_rate is not None else None,
            "total_net_usd": round(sum(nets), 2) if nets else 0.0,
            "avg_net_r": round(expectancy_r, 4) if expectancy_r is not None else None,
            "profit_factor": round(profit_factor, 3) if profit_factor is not None else None,
            "avg_holding_min": round(avg_holding_min, 1) if avg_holding_min is not None else None,
            # book 이 영속한 running realized(전 세션 누적·closed_feed 50-cap 과 독립·교차검증용).
            "realized_net_usd_total": round(realized_total, 2) if realized_total is not None else None,
        }

    def _open_rows(self, book: dict[str, Any]) -> list[dict[str, Any]]:
        """us_shadow_book positions(flat 스키마) → 오픈 포지션 행. last_price 로 미실현 손익(USD·net 관점)."""
        positions = book.get("positions")
        if not isinstance(positions, dict):
            return []
        rows: list[dict[str, Any]] = []
        for entry in positions.values():
            if not isinstance(entry, dict):
                continue
            sym = entry.get("symbol")
            if not isinstance(sym, str) or not sym:
                continue
            avg = _finite(entry.get("avg_price"))
            last = _finite(entry.get("last_price"))
            qty = entry.get("qty")
            init_stop = _finite(entry.get("initial_stop"))
            upnl = ur = upct = None
            if avg is not None and last is not None:
                delta = last - avg
                if isinstance(qty, int) and not isinstance(qty, bool) and qty > 0:
                    upnl = round(delta * qty, 2)
                if init_stop is not None and (avg - init_stop) > 0:
                    ur = round(delta / (avg - init_stop), 3)
                if avg > 0:
                    upct = round(delta / avg * 100.0, 2)
            rows.append({
                "trade_id": entry.get("trade_id"),
                "symbol": sym,
                "strategy_id": entry.get("strategy_id"),
                "playbook": entry.get("playbook"),
                "qty": qty if isinstance(qty, int) and not isinstance(qty, bool) else None,
                "avg_price_usd": avg,
                "last_price_usd": last,
                "stop_usd": _finite(entry.get("stop")),
                "target_usd": _finite(entry.get("target")),
                "unrealized_usd": upnl,
                "unrealized_r": ur,
                "unrealized_pct": upct,
                "entry_ts": entry.get("entry_ts"),
                "entry_trading_date": entry.get("entry_trading_date"),
            })
        rows.sort(key=lambda r: r.get("entry_ts") or "")
        return rows

    def _closed_row(self, t: ClosedTrade, net_by_tid: dict[str, float]) -> dict[str, Any]:
        e, o = t.entry, t.outcome
        assert o is not None  # closed 필터 통과
        net = self._net_usd(t, net_by_tid)
        r = self._net_r(t, net_by_tid)
        return {
            "trade_id": e.trade_id,
            "symbol": e.symbol,
            "setup_archetype": e.setup_archetype,
            "strategy_id": e.strategy_id,
            "entry_ts": e.entry_decision_ts,
            "entry_price_usd": _finite(e.entry_avg_fill_price_krw),
            "exit_price_usd": _finite(o.exit_avg_fill_price_krw),
            "exit_reason": o.exit_reason.value,
            "exit_tier": o.exit_tier.value,
            "closed_qty": o.closed_qty,
            "net_usd": round(net, 2) if net is not None else None,
            "net_r": round(r, 3) if r is not None else None,
            "r_multiple_basis": (
                o.r_multiple_basis.value if o.r_multiple_basis is not None else "LEGACY_UNSTAMPED"
            ),
            "risk_per_share_usd": o.risk_per_share,
            "plan_risk_per_share_usd": o.planned_risk_per_share,
            "holding_min": round(o.holding_seconds / 60.0, 1) if o.holding_seconds is not None else None,
        }

    def _entries(
        self, trades: list[ClosedTrade], closed: list[ClosedTrade], open_rows: list[dict[str, Any]]
    ) -> dict[str, Any]:
        """진입 요약(전환율 분모용). n_open = book 오픈(권위)·n_closed = 손익 산출 가능한 청산."""
        symbols = {r["symbol"] for r in open_rows} | {t.entry.symbol for t in closed}
        return {
            "n_open": len(open_rows),
            "n_closed": len(closed),
            "n_total": len(open_rows) + len(closed),
            "n_symbols": len(symbols),
        }


__all__ = ["UsShadowPerfReader"]
