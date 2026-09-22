"""US cash/BP ledger (U5·§6-6 hard gate) — 체결이 현금을 차감하는 fundable 장부 (durable).

★ shadow 의 고정-equity 장부는 **fundable 하지 않은 노출**을 기록할 수 있다(P-U4-4): 현금 브로커에서
BP 초과로 거부될 주문이 shadow 에선 전부 체결로 남는다. 라이브 사이징은 이 원장 없이 배선 금지(§6-6).

역할(SSOT = 현금·주식 코스트베이시스만): ①발주 前 BP 게이트(``can_afford``) ②체결 시 현금 차감/증가
(``on_buy_fill``/``on_sell_fill`` — 브로커 진실이라 무조건 반영·과커밋은 log warn) ③equity = cash +
Σ qty*mark ④daily-loss 분모 = **당일 첫 소싱 equity 로 동결한 anchor**(재소싱으로 % 흔들림 방지·KR 동형)
⑤DD 분모 = durable HWM peak.

순수(네트워크·시계 무관·now/date 주입). durable = atomic write_json(crash-only). v1 = 현금계좌(무차입 —
BP = cash·거버너 gross 100% cap 과 정합). 초기 seed = inquire-balance 또는 env(러너가 주입·미도달 = HALT).
"""
from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

_EPS = 1e-6


@dataclass
class _LedgerPos:
    qty: int
    avg_price: float


@dataclass
class UsCashLedger:
    """현금·코스트베이시스·anchor·peak 의 durable SSOT. mark 는 러너가 주입(원장은 시세를 모름)."""

    path: Path
    cash_usd: float = 0.0
    positions: dict[str, _LedgerPos] = field(default_factory=dict)
    day_anchor_date: str = ""
    day_anchor_equity_usd: float = 0.0
    peak_equity_usd: float = 0.0

    # ── 로드/영속(crash-only) ────────────────────────────────────────────────────
    def __post_init__(self) -> None:
        self.path = Path(self.path)

    @classmethod
    def load_or_seed(cls, path: str | Path, *, seed_cash_usd: float | None) -> UsCashLedger:
        """durable 있으면 로드, 없으면 seed 로 신규. seed_cash_usd None + durable 부재 = fail-loud
        (현금 미지로 라이브 사이징 금지 — 러너가 balance/env 로 seed 를 확정해야 함·§6-6)."""
        p = Path(path)
        try:
            doc = read_json_or_none(p)
        except (OSError, ValueError) as exc:
            raise RuntimeError(f"us_cash_ledger 손상 — 수동 확인 필요: {exc}") from exc
        if doc is None:
            if seed_cash_usd is None:
                raise RuntimeError(
                    "us_cash_ledger 부재 + seed_cash_usd 미지 — 라이브 현금 원장 seed 필요(§6-6)"
                )
            return cls(path=p, cash_usd=float(seed_cash_usd), peak_equity_usd=float(seed_cash_usd))
        led = cls(path=p)
        led.cash_usd = float(doc.get("cash_usd", 0.0))
        led.positions = {
            sym: _LedgerPos(qty=int(d.get("qty", 0)), avg_price=float(d.get("avg_price", 0.0)))
            for sym, d in (doc.get("positions") or {}).items()
        }
        led.day_anchor_date = str(doc.get("day_anchor_date", ""))
        led.day_anchor_equity_usd = float(doc.get("day_anchor_equity_usd", 0.0))
        led.peak_equity_usd = float(doc.get("peak_equity_usd", 0.0))
        return led

    def persist(self) -> None:
        from stockbot.shared.legacy_retirement import (
            require_legacy_authority_for_protective_write,
        )
        require_legacy_authority_for_protective_write()
        write_json(self.path, {
            "schema_version": "us_cash_ledger.v1",
            "cash_usd": self.cash_usd,
            "positions": {s: {"qty": p.qty, "avg_price": p.avg_price}
                          for s, p in self.positions.items()},
            "day_anchor_date": self.day_anchor_date,
            "day_anchor_equity_usd": self.day_anchor_equity_usd,
            "peak_equity_usd": self.peak_equity_usd,
        })

    # ── BP 게이트 + 체결 반영 ─────────────────────────────────────────────────────
    def buying_power_usd(self) -> float:
        """v1 현금계좌 = 가용 현금(무차입). 음수면 과커밋 상태 → 0 으로 바닥(신규 발주 차단)."""
        return max(0.0, self.cash_usd)

    def can_afford(self, qty: int, price: float, cost: float) -> bool:
        """발주 前 BP 게이트(러너가 submit 전 호출). 애매하면 차단(fail-safe·order-path floor)."""
        if qty < 1 or price <= 0:
            return False
        return qty * price + cost <= self.buying_power_usd() + _EPS

    def on_buy_fill(self, symbol: str, qty: int, price: float, cost: float) -> None:
        """매수 체결 = 현금 차감(브로커 진실이라 무조건 반영·과커밋은 warn). 코스트베이시스 갱신."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        sym = symbol.upper()
        self.cash_usd -= qty * price + cost
        if self.cash_usd < -_EPS:
            log.warning("us_cash_ledger: cash negative after buy %s (%.2f) — 과커밋", sym, self.cash_usd)
        pos = self.positions.get(sym)
        if pos is None or pos.qty <= 0:
            self.positions[sym] = _LedgerPos(qty=qty, avg_price=price)
        else:
            new_qty = pos.qty + qty
            pos.avg_price = (pos.avg_price * pos.qty + price * qty) / new_qty
            pos.qty = new_qty

    def on_sell_fill(self, symbol: str, qty: int, price: float, cost: float) -> None:
        """매도 체결 = 현금 증가. 포지션 수량 감소(전량 시 제거·avg 는 코스트베이시스 유지)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        sym = symbol.upper()
        self.cash_usd += qty * price - cost
        pos = self.positions.get(sym)
        if pos is None:
            log.warning("us_cash_ledger: sell fill for untracked %s (qty=%d) — reconcile 유령?", sym, qty)
            return
        pos.qty -= qty
        if pos.qty <= 0:
            del self.positions[sym]

    # ── equity / daily-loss / DD ─────────────────────────────────────────────────
    def equity_usd(self, mark_fn: Callable[[str], float | None]) -> float:
        """cash + Σ qty*mark. mark 미가용(None/≤0) 심볼은 avg_price 폴백(날조 아닌 코스트베이시스)."""
        mv = 0.0
        for sym, pos in self.positions.items():
            m = mark_fn(sym)
            mark = m if (m is not None and m > 0) else pos.avg_price
            mv += pos.qty * mark
        return self.cash_usd + mv

    def roll_day(self, trading_date: str, equity_usd: float) -> None:
        """새 거래일이면 anchor 재동결(당일 첫 소싱 equity = daily-loss 분모·KR session_anchor 동형)."""
        if trading_date and trading_date != self.day_anchor_date:
            self.day_anchor_date = trading_date
            self.day_anchor_equity_usd = equity_usd

    def update_peak(self, equity_usd: float) -> None:
        """durable HWM 전진(DD 분모). equity 신뢰 가능할 때만 러너가 호출."""
        if equity_usd > self.peak_equity_usd:
            self.peak_equity_usd = equity_usd

    def daily_loss_pct(self, equity_usd: float) -> float:
        """당일 손실 비율(양수 = 손실). anchor 0 이면 0(첫 소싱 전)."""
        a = self.day_anchor_equity_usd
        return (a - equity_usd) / a if a > _EPS else 0.0

    def drawdown_pct(self, equity_usd: float) -> float:
        """peak 대비 낙폭(양수 = 하락). peak 0 이면 0."""
        p = self.peak_equity_usd
        return (p - equity_usd) / p if p > _EPS else 0.0

    def snapshot(self) -> dict[str, Any]:
        """러너 로그/리포트용(비-durable)."""
        return {
            "cash_usd": round(self.cash_usd, 2),
            "positions": {s: {"qty": p.qty, "avg_price": round(p.avg_price, 4)}
                          for s, p in self.positions.items()},
            "day_anchor_equity_usd": round(self.day_anchor_equity_usd, 2),
            "peak_equity_usd": round(self.peak_equity_usd, 2),
        }
