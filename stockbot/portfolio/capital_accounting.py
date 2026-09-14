"""capital_accounting — 포트폴리오 gross 노출 SSOT (flow/07, order_loop에서 추출).

skeleton CX-3: Allocator 선결 = Risk·Allocator·report 가 공유하는 gross 계산기를 한 곳으로(드리프트 차단).
order_loop._compute_gross_exposure + GrossExposure 를 verbatim 이동(로직 0 변경·byte-identity). RG-M2
하드닝 이력(Codex /codex-safety)이 본문 주석에 박혀 있다 — 그대로 보존. order_loop 은 이 모듈을 import.

의존: Holding(trade.shared.kis.order_records) + OpenBuyIntent(trade.manage.position_store) +
PriceSnapshot(trade.shared.contracts.feed_models) — 전부 engine 타입(단방향). 이 모듈은 order_loop 을 import 하지 않는다(순환 0).
"""

from __future__ import annotations

import math
from dataclasses import dataclass
from pathlib import Path

from stockbot.position.position_store import OpenBuyIntent
from stockbot.risk.portfolio_gates import unrealized_mark_krw
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.kis.order_records import Holding
from stockbot.shared.utils.atomic_json import read_json_or_none


@dataclass(frozen=True)
class GrossExposure:
    """Aggregate committed portfolio notional (RG-M2). ``gross_krw`` sums the market value of
    managed positions + in-flight/open BUY commitments (deduped per symbol). ``priced_fully`` is
    False when ANY component fell back off a live snapshot price (the sum is then a best-estimate,
    surfaced so an operator/report knows the gross is approximate). Used both for the
    OrderTickReport observation (Stage A) and, GROWN per same-tick BUY, the RiskEngine gross-cap
    (Stage B) — one computation, two consumers (single source)."""

    gross_krw: float
    priced_fully: bool

def compute_gross_exposure(
    holdings: tuple[Holding, ...],
    external: frozenset[str],
    open_buys: dict[str, OpenBuyIntent],
    snapshots: dict[str, PriceSnapshot | None],
    last_price: dict[str, float],
) -> GrossExposure:
    """Aggregate committed gross portfolio exposure (KRW) — RG-M2. Sibling of :func:`_compute_mtm`.

    Counts EVERY bot-owned exposure that ties up capital, not just managed positions:
      1. bot-owned HELD inventory = broker ``holdings`` minus ``external``. The balance is the
         authoritative truth and naturally includes managed positions AND naked / boot-blocked
         (clamp/surplus) holdings that have NO managed Position. Counting only ``managed`` would let
         a new entry on another symbol pile risk on top of an unmanaged held position while the cap
         read the portfolio as empty (Codex /codex-safety CRITICAL — a cap bypass exactly when the
         account is in its most dangerous state).
      2. open / working BUY commitments (resting LIMIT / in-flight MARKET) not yet reflected in the
         balance — each carries ``commit_price`` (the limit / entry it fills at) so its notional is
         deterministic even with no live snapshot.

    Per symbol the notional is the MAX of its held and its open-BUY contribution, so a partial fill
    (some shares held, remainder still working) counts ONCE at the larger (full intended)
    commitment — never double-counted, never under-counted.

    Pricing — market value, with finite fallbacks (never skip, never fabricate):
      - held:    ``qty * snap.price`` (priced) else ``* last_price`` (last seen) else
        ``* current_price`` (broker live ``prpr`` from the same balance) else ``* avg_price``
        (broker purchase-avg cost basis). The broker current price is preferred over the cost basis
        because gross is a MARKET-value cap: a position up since entry has higher exposure than its
        cost (Codex /codex-safety MAJOR — avg-only fallback under-counts an appreciated holding).
      - open BUY: ``qty * commit_price`` (durable commitment — deterministic) else
        snap / last_price / ``stop_loss`` floor (legacy intents persisted before ``commit_price``).
    ``priced_fully`` is False if any component used a non-snapshot, non-commit fallback.

    Returns the gross KRW + ``priced_fully``. The caller derives pct against equity (equity may be
    0 live; pct is then reported 0 and the RiskEngine gross check is inert — no fabricated mark).
    """
    per_symbol: dict[str, float] = {}
    priced_fully = True

    for h in holdings:
        if h.symbol in external:
            continue  # operator-declared / non-bot inventory — not the bot's exposure
        snap = snapshots.get(h.symbol)
        if snap is not None and snap.has_finite_price():
            px = snap.price
        elif h.symbol in last_price and math.isfinite(last_price[h.symbol]):
            px = last_price[h.symbol]  # last PRICED sighting (transient gap this tick)
            priced_fully = False
        elif h.current_price is not None and math.isfinite(h.current_price) and h.current_price > 0:
            px = h.current_price  # broker live price (prpr) — market value, beats cost basis
            priced_fully = False
        else:
            px = h.avg_price  # broker cost basis (parse_balance_holdings guarantees finite >= 0)
            priced_fully = False
        per_symbol[h.symbol] = h.qty * px

    for symbol, intent in open_buys.items():
        if intent.commit_price is not None and math.isfinite(intent.commit_price):
            px = intent.commit_price  # deterministic commitment (limit / entry) — not a fallback
        else:
            snap = snapshots.get(symbol)
            if snap is not None and snap.has_finite_price():
                px = snap.price
            elif symbol in last_price and math.isfinite(last_price[symbol]):
                px = last_price[symbol]
            else:
                px = intent.stop_loss  # legacy floor: pre-RG-M2 intent has no commit price
            priced_fully = False
        notional = intent.qty * px
        # MAX per symbol: a partial-build (held) + still-working BUY (open_buy) of the SAME symbol
        # must count once, at the larger commitment (the full intended position).
        prev = per_symbol.get(symbol)
        if prev is None or notional > prev:
            per_symbol[symbol] = notional

    return GrossExposure(gross_krw=sum(per_symbol.values()), priced_fully=priced_fully)

# ══════════════════════════════════════════════════════════════════════════════════════
# 단일 장부(KR+US) NAV 조립 — S2-B ② 자본·리스크 분모 통합
# ══════════════════════════════════════════════════════════════════════════════════════
# 왜 여기인가: KR shadow 는 ``app.runtime.shadow_lifecycle``, US shadow 는
# ``execution.us_shadow_book`` 이 각자 자기 원장만 안다. 두 장부를 합산하는 **판정 분모**는 어느
# 한쪽 런타임의 것이 아니라 포트폴리오 층의 계산이므로 gross 계산기(위)와 같은 집에 둔다.
# portfolio 층은 app 층을 import 하지 않으므로 KR 측은 **영속 JSON 을 직접 판독**한다(키 계약은
# 테스트가 ``shadow_lifecycle._persist`` 출력과 대조해 잠근다).

NAV_BASIS_KR_PLUS_US = "KR_PLUS_US"   # 두 장부를 모두 읽어 합산한 분모
NAV_BASIS_US_ONLY = "US_ONLY"         # KR 장부 판독 불가/부재 → KR 항 **제외**(0 강등 아님)


@dataclass(frozen=True)
class ShadowSideTotals:
    """한 시장 섀도우 장부의 자본 축 합계. **통화 중립**(KR=KRW · US=USD — 환산은 합산기가 한다).

    ``nominal_equity`` = 그 시장의 명목 자본(KR ``nominal_equity_for_shadow_budget`` ·
    US ``US_SHADOW_EQUITY_USD``). ``unrealized`` = 보유분 시가평가 합(mark 불가 포지션은 제외 —
    날조 금지). ``gross`` = 약정 notional(보유 + 무장 지정가 + 사다리 미체결 leg).
    ``open_risk`` = 같은 범위의 stop 기준 at-risk 합.

    ``realized_net_today=None`` = **당일 실현 미확인**(구 장부 승계 — 그 날의 이전 실현이 기록에
    없다). 0 으로 적으면 "오늘 손실 없음"이 되므로 그대로 들고 올라가 daily 판정을 skip 시킨다.
    """

    nominal_equity: float
    realized_net_total: float
    realized_net_today: float | None
    unrealized: float
    gross: float
    open_risk: float

    def equity(self) -> float:
        """이 시장 장부의 현재 자본(명목 + 누적 실현 + 미실현) — KR ``eq_now`` 동형."""
        return self.nominal_equity + self.realized_net_total + self.unrealized

    def today_pnl(self) -> float | None:
        """당일 손익(당일 실현 + 미실현) — KR ``_entry_risk_gate_blocked`` daily 분자 동형.
        당일 실현이 미확인이면 합도 미확인(``None``)이다."""
        if self.realized_net_today is None:
            return None
        return self.realized_net_today + self.unrealized


@dataclass(frozen=True)
class ShadowNavView:
    """KR+US 합산 분모·노출(전부 KRW). 판정(breached 술어)은 ``risk.portfolio_gates`` 소관."""

    nav_krw: float
    gross_krw: float
    open_risk_krw: float
    today_pnl_krw: float | None
    nav_basis: str
    fx_rate: float
    fx_as_of: str | None
    # HWM 재평가용 **구성분**(환산 전). ``nav_krw`` 하나만 영속하면 그 값에 관측 시점 환율이
    # 굳어버려, 나중에 환율만 움직여도 매매 손실 없이 누적 DD 가 발화한다(peak 은 내려가지
    # 않으므로 환율 회복 전까지 해제도 불가). 관측 시점의 (KR 자본 KRW, US 자본 USD)를 함께
    # 실어 소비자가 **판정 시점 환율로 peak 를 다시 계산**할 수 있게 한다.
    kr_equity_krw: float = 0.0
    us_equity_usd: float = 0.0

    def daily_pnl_pct(self, anchor_nav_krw: float | None) -> float | None:
        """당일 손익률(%). 앵커 = 그 거래일 첫 관측 NAV 동결(KR R3-s2 L1 동형).

        앵커 미확정/비유한/<=0 이거나 **당일 손익 자체가 미확인**이면 판정 불가(``None``) —
        0 으로 강등하면 "손실 없음"으로 위장된다.
        """
        if anchor_nav_krw is None or not math.isfinite(anchor_nav_krw) or anchor_nav_krw <= 0.0:
            return None
        if self.today_pnl_krw is None:
            return None
        return self.today_pnl_krw / anchor_nav_krw * 100.0

    def drawdown_pct(self, peak_nav_krw: float | None) -> float | None:
        """HWM 대비 누적 드로다운(%). peak 미확정/비유한/<=0 이면 판정 불가(None).
        NAV >= peak 이면 0.0(드로다운 없음).

        ``peak_nav_krw`` 는 **판정 시점 환율로 재평가된** peak 여야 한다(:meth:`UsShadowBook.
        observe_nav` 산출). 관측 시점 환율이 굳은 값을 넣으면 환율 변동분이 그대로 드로다운으로
        읽힌다."""
        if peak_nav_krw is None or not math.isfinite(peak_nav_krw) or peak_nav_krw <= 0.0:
            return None
        if self.nav_krw >= peak_nav_krw:
            return 0.0
        return (peak_nav_krw - self.nav_krw) / peak_nav_krw * 100.0


def _finite_or(value: object, default: float = 0.0) -> float:
    """JSON 수치 → 유한 float. 비수치/NaN/inf → ``default``(구 파일 키 부재와 같은 정직 복원)."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return default
    f = float(value)
    return f if math.isfinite(f) else default


class KrSideUntrusted(RuntimeError):
    """KR 장부가 **존재하되 신뢰 불가**(복원 BROKEN · 저장 연속 실패 승계).

    ``None``(미확인)과 구분하는 이유: 부재·판독 불가는 US_ONLY 로 분모를 줄이면 게이트가 더
    빡빡해지는 보수 방향이지만, 이쪽은 **KR 노출이 실재하는데 그 크기를 못 믿는** 상태다. 같은
    US_ONLY 로 접으면 모르는 KR 노출 위에 US 신규 등록이 얹힌다(KR 진입 게이트가 같은 상태에서
    ``shadow_book_restore_broken``·``shadow_book_persist_degraded`` 로 신규 진입을 막는 것과 같은
    규율). 호출자는 이 예외를 잡아 US 신규 진입을 보류한다.
    """


def read_kr_shadow_side(
    book_path: Path, *, nominal_equity_krw: float, today_kr: str
) -> ShadowSideTotals | None:
    """KR 섀도우 장부(``<counterfactual 파티션>/shadow_book.json``) 판독 → KRW 합계. 읽기 전용.

    ``None`` = KR 항 **미확인**(파일 부재 · 판독 불가 · 최상위 구조 파손). 호출자는 0 으로 강등하지
    말고 ``nav_basis=US_ONLY`` 로 표기해 KR 항을 분모에서 제외해야 한다 — "KR 장부가 비었다"와
    "KR 장부를 못 읽었다"는 다른 사실이고, 후자를 0 으로 쓰면 없는 여유 자본을 만들어낸다.

    ``today_kr`` = 호출 시점의 KR 거래일(``market_trading_date("KR", now)``). 장부의 당일 실현손익은
    ``realized_today_date`` 에 종속이라 그 날짜가 오늘과 다르면 ``realized_net_today`` 는 0 이다.

    KR 장부가 자기 자신을 못 믿는다고 기록한 상태(``measurement_tracking_status == "BROKEN"`` ·
    ``book_persist_consecutive_failures > 0``)면 :class:`KrSideUntrusted` 를 raise 한다.

    집계 규약은 KR 게이트(``shadow_lifecycle._entry_risk_gate_blocked`` ·
    ``_open_risk_committed_krw``)와 같다:
      - unrealized = Σ (last_seen - entry) × qty_open (last_seen 비유한 포지션은 skip)
      - gross      = Σ (last_seen 우선·부재 시 entry) × qty_open + Σ 무장 limit(limit_price×qty)
                     + Σ 사다리 미체결 leg(trigger_price × 잔량)
      - open_risk  = Σ per_share_risk × qty_open + Σ limit per_share_risk × qty
                     + Σ (leg.trigger_price - plan_stop) × 잔량

    KR core(장기 적립) 슬리브는 여기에 포함하지 않는다 — 그 원장은 별도 파일이고 KR 자신의 게이트가
    ``_core_committed_krw`` 로 가산한다. 그만큼 합산 gross 는 **과소** 계상된다(US 등록 게이트가
    느슨해지는 방향 · 잔여 위험).
    """
    try:
        doc = read_json_or_none(book_path)
    except (OSError, ValueError):
        return None
    if not isinstance(doc, dict):
        return None

    equity = doc.get("equity")
    equity = equity if isinstance(equity, dict) else {}
    persist_failures = _finite_or(equity.get("book_persist_consecutive_failures"))
    if equity.get("measurement_tracking_status") == "BROKEN" or persist_failures > 0:
        raise KrSideUntrusted(
            f"KR shadow book 신뢰 불가 — tracking="
            f"{equity.get('measurement_tracking_status')!r} "
            f"persist_consecutive_failures={persist_failures:g}"
        )
    realized_total = _finite_or(equity.get("realized_net_total_krw"))
    realized_today = _finite_or(equity.get("realized_net_today_krw"))
    if str(equity.get("realized_today_date") or "") != today_kr:
        # 다른 날의 실현손익은 오늘 분자가 아니다(0 = 강등이 아니라 "오늘 KR 실현 0" 이라는 사실).
        realized_today = 0.0

    marks: list[tuple[float | None, float, int]] = []
    gross = 0.0
    open_risk = 0.0
    positions = doc.get("positions")
    for row in (positions if isinstance(positions, dict) else {}).values():
        if not isinstance(row, dict):
            continue
        pos = row.get("position")
        if not isinstance(pos, dict):
            continue
        qty_open = int(_finite_or(pos.get("qty_open")))
        if qty_open <= 0:
            continue
        entry = _finite_or(pos.get("entry_price"))
        last = _finite_or(row.get("last_seen_price"), default=math.nan)
        last_ok = math.isfinite(last)
        marks.append((last if last_ok else None, entry, qty_open))
        gross += (last if last_ok else entry) * qty_open
        open_risk += _finite_or(pos.get("per_share_risk")) * qty_open

    limits = doc.get("pending_limits")
    for row in (limits if isinstance(limits, dict) else {}).values():
        if not isinstance(row, dict):
            continue
        qty = int(_finite_or(row.get("qty")))
        if qty <= 0:
            continue
        gross += _finite_or(row.get("limit_price")) * qty
        open_risk += _finite_or(row.get("per_share_risk")) * qty

    plans = doc.get("plans")
    for row in (plans if isinstance(plans, dict) else {}).values():
        if not isinstance(row, dict):
            continue
        plan = row.get("plan")
        if not isinstance(plan, dict):
            continue
        plan_stop = _finite_or(plan.get("plan_stop"))
        filled = row.get("partial_filled_qty")
        filled = filled if isinstance(filled, dict) else {}
        legs = plan.get("legs")
        for leg in legs if isinstance(legs, list) else []:
            if not isinstance(leg, dict) or str(leg.get("status", "pending")) != "pending":
                continue
            # 미체결 leg 의 **잔량**만 약정으로 센다(부분체결분은 이미 position 이 담는다 —
            # ``shadow_lifecycle._remaining_leg_qty`` 와 같은 식·gross 이중계상 방지).
            already = int(_finite_or(filled.get(str(leg.get("tranche_id")))))
            remaining = max(0, int(_finite_or(leg.get("qty"))) - already)
            if remaining <= 0:
                continue
            trigger = _finite_or(leg.get("trigger_price"))
            gross += trigger * remaining
            open_risk += (trigger - plan_stop) * remaining

    return ShadowSideTotals(
        nominal_equity=nominal_equity_krw,
        realized_net_total=realized_total,
        realized_net_today=realized_today,
        unrealized=unrealized_mark_krw(marks),
        gross=gross,
        open_risk=open_risk,
    )


def compose_shadow_nav_krw(
    *,
    kr: ShadowSideTotals | None,
    us: ShadowSideTotals,
    fx_rate: float,
    fx_as_of: str | None,
    kr_realized_today_override: float | None = None,
) -> ShadowNavView:
    """KR(KRW) + US(USD×FX) → 단일 장부 분모·노출(KRW). 순수 함수(파일·시각 무접촉).

    ``kr=None`` = KR 장부 미확인 → ``nav_basis=US_ONLY`` 로 표기하고 KR 항을 **제외**한다(0 가산이
    아니다 — 분모가 US 명목자본만으로 줄어 게이트가 **더 빡빡**해지는 보수 방향).

    ``fx_rate`` 는 호출자가 유한 > 0 을 보장한다(환율 미확보는 등록 자체를 skip 하는 사유이지
    여기서 1.0 으로 대체할 값이 아니다). 비유한/<=0 이 오면 :class:`ValueError` 로 fail-loud.

    ``kr_realized_today_override`` = KR **당일 실현**을 이 값으로 고정한다(미지정 = 장부 판독값).
    두 시장의 "오늘"이 다른 시계라서 필요하다: US 거래일은 ET 자정에, KR 당일항은 00:00 KST
    (= 미 정규장 한가운데)에 롤한다. 라이브 판독을 그대로 쓰면 같은 US 세션 안에서 KR 항이 0 으로
    리셋돼 **포지션·손익 변화 없이 일손실 hold 가 스스로 풀린다**. 호출자는 그 US 거래일 첫 판독값을
    동결해 여기에 넣는다(KR 미실현은 라이브 유지 — 동결 대상은 확정된 실현손익뿐).
    """
    if not math.isfinite(fx_rate) or fx_rate <= 0.0:
        raise ValueError(f"fx_rate must be finite > 0, got {fx_rate!r}")
    kr_equity = kr.equity() if kr is not None else 0.0
    kr_gross = kr.gross if kr is not None else 0.0
    kr_open_risk = kr.open_risk if kr is not None else 0.0
    if kr is None:
        kr_today: float | None = 0.0        # KR 항 제외(US_ONLY) — 동결값도 쓰지 않는다
    elif kr_realized_today_override is not None:
        kr_today = kr_realized_today_override + kr.unrealized
    else:
        kr_today = kr.today_pnl()
    us_today = us.today_pnl()
    # 어느 한쪽 당일 실현이 미확인이면 합산 당일 손익도 미확인이다(부분 합으로 위장 금지).
    today_pnl_krw = (
        None if kr_today is None or us_today is None else kr_today + us_today * fx_rate
    )
    return ShadowNavView(
        nav_krw=kr_equity + us.equity() * fx_rate,
        gross_krw=kr_gross + us.gross * fx_rate,
        open_risk_krw=kr_open_risk + us.open_risk * fx_rate,
        today_pnl_krw=today_pnl_krw,
        nav_basis=NAV_BASIS_KR_PLUS_US if kr is not None else NAV_BASIS_US_ONLY,
        fx_rate=fx_rate,
        fx_as_of=fx_as_of,
        kr_equity_krw=kr_equity,
        us_equity_usd=us.equity(),
    )


def read_kr_core_committed_krw(book_path: Path) -> tuple[float, str | None]:
    """KR core(장기 적립) 보유가 점유한 자본(원, 취득원가) + 판정 불가 사유. **never raises.**

    core 는 shadow book 밖 전용 원장(``core_fills.jsonl``)에 살지만 **같은 자본**을 쓴다 — 단일
    장부 gross 가 그것을 빼고 세면 합산 노출이 캡 위로 샌다. 집계 규약은 KR 게이트
    ``shadow_lifecycle.ShadowBook._core_committed_krw`` 와 같다: 파티션(``<ledger>/<mode>``) 밖의
    book 은 core 원장이 있을 수 없는 자리라 ``(0.0, None)`` · 파일 부재 = 보유 0 · 판독 불가·손상 =
    ``(0.0, 사유)`` 로 호출자가 그 틱 신규 진입을 보류한다(fail-closed).
    """
    from stockbot.portfolio.core_rebalance import load_core_book_for_accounting
    from stockbot.shared.contracts.core_book import CORE_BOOK_MODES

    log_dir = book_path.parent
    partition: tuple[str, Path] | None = None
    for node in (log_dir, *log_dir.parents):
        if node.name in CORE_BOOK_MODES:
            partition = (node.name, node.parent)
            break
    if partition is None:
        return 0.0, None
    mode, ledger_dir = partition
    try:
        read = load_core_book_for_accounting(mode=mode, ledger_dir=ledger_dir)
    except Exception as exc:  # never-raises 계약 — 관리 틱을 죽이지 않되 사유는 남긴다
        return 0.0, f"core 원장 판독 실패({type(exc).__name__})"
    if read.blocked:
        return 0.0, read.reason or "core 원장 판독 불가"
    if read.book is None:
        return 0.0, None
    return float(read.book.cost_basis_krw), None


__all__ = [
    "NAV_BASIS_KR_PLUS_US",
    "NAV_BASIS_US_ONLY",
    "GrossExposure",
    "KrSideUntrusted",
    "ShadowNavView",
    "ShadowSideTotals",
    "compose_shadow_nav_krw",
    "compute_gross_exposure",
    "read_kr_core_committed_krw",
    "read_kr_shadow_side",
]
