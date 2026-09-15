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
NAV_BASIS_KR_ONLY = "KR_ONLY"         # US 장부 판독 불가/부재 → US 항 **제외**(0 강등 아님)
# 두 장부 다 미확인 → 분모는 **명목자본만**이다. 이것을 ``US_ONLY``/``KR_ONLY`` 로 표기하면
# "그쪽 장부는 읽었다"는 거짓 provenance 가 된다(측정·사후 재현이 어느 항을 봤는지 잃는다).
NAV_BASIS_NOMINAL_ONLY = "NOMINAL_ONLY"

# 단일 장부의 US 배분 목표(`STRATEGY.md` §1 "시장 배분 KR:US = 7:3 목표"). 밴드(KR 55~85%)
# 이탈 교정 곱수는 STR-2 본체 몫이라 여기서는 **목표 비율 곱**만 쓴다. 명목자본은 장부 하나뿐이고
# (KR 측 ``nominal_equity_for_shadow_budget``) US 는 그 NAV 의 이 비율을 사이징 분모로 받는다 —
# 시장별 고정 명목자본(구 ``US_SHADOW_EQUITY_USD``)은 자본 칸막이라 §1 "칸막이 없음"과 충돌했다.
US_TARGET_ALLOCATION_FRAC = 0.30

# NAV **기준(basis)** 스탬프. 영속된 앵커·HWM 이 "어떤 자본 정의로 잰 KRW 값인가"를 식별한다.
# 값 자체가 계약이다: ``single_nominal.v1`` = 명목자본은 장부 속성 1개(KR 측이 든다) · 시장별
# 명목자본 없음 · NAV = 명목 + KR 손익 + US 손익 x FX.
#
# 왜 필요한가(실사고 2026-09-15): 구 기준(US 가 자기 명목자본 100k USD 를 들던 시절)으로 영속된
# ``session_anchor_nav_krw`` 1.53억·``peak_kr_krw``/``peak_us_usd`` 쌍이 남은 채 새 코드가 뜨면,
# 같은 거래일이라 앵커가 롤하지 않아 NAV 1,750만원 대 앵커 1.53억 = 일손실 -88% 가 산출된다
# (일손실 정지·자동 kill 즉시 발화 + 누적 DD 88% 경고). 스키마 버전은 **필드 모양**만 담고
# 이 값들의 **기준**은 담지 않으므로 별도 스탬프가 필요하다. 기준이 바뀌면 이 문자열을 올리고,
# 복원기는 불일치/부재를 만나면 기준 종속 필드(앵커·HWM 구성분·상대 시장 동결값)를 버린다.
NAV_BASIS_VERSION = "single_nominal.v1"


@dataclass(frozen=True)
class ShadowSideTotals:
    """한 시장 섀도우 장부의 자본 축 합계. **통화 중립**(KR=KRW · US=USD — 환산은 합산기가 한다).

    **명목자본은 여기 없다.** 장부가 하나(`STRATEGY.md` §1 "자본 칸막이 없음")이므로 명목자본도
    하나이고, 그것은 시장의 속성이 아니라 장부의 속성이라 합산기(:func:`compose_shadow_nav_krw`)가
    ``nominal_krw`` 로 직접 받는다. 시장마다 명목을 들려주면 ① 그 합이 곧 자본 칸막이가 되고
    ② 한쪽 장부를 못 읽는 순간 명목자본까지 사라져 분모가 0 이 된다(= 상시 정지).

    ``unrealized`` = 보유분 시가평가 합(mark 불가 포지션은 제외 — 날조 금지). ``gross`` = 약정
    notional(보유 + 무장 지정가 + 사다리 미체결 leg). ``open_risk`` = 같은 범위의 stop 기준
    at-risk 합.

    ``realized_net_today=None`` = **당일 실현 미확인**(구 장부 승계 — 그 날의 이전 실현이 기록에
    없다). 0 으로 적으면 "오늘 손실 없음"이 되므로 그대로 들고 올라가 daily 판정을 skip 시킨다.
    """

    realized_net_total: float
    realized_net_today: float | None
    unrealized: float
    gross: float
    open_risk: float

    def pnl_total(self) -> float:
        """이 시장 장부가 단일 장부 자본에 기여한 몫(누적 실현 + 미실현). 명목자본은 미포함."""
        return self.realized_net_total + self.unrealized

    def is_inert(self) -> bool:
        """환산할 것이 **하나도 없는** 장부인가(전 축 0 · 당일 실현은 0 또는 미확인).

        참이면 어떤 환율을 곱해도 결과가 같으므로(0 x fx = 0) 환율 조회·환산이 불필요하다.
        "장부가 없다"(``None`` = 미확인)와는 다른 사실이다 — 이쪽은 **읽었고 기여가 0**이다.
        """
        return (
            self.gross == 0.0
            and self.open_risk == 0.0
            and self.unrealized == 0.0
            and self.realized_net_total == 0.0
            and (self.realized_net_today is None or self.realized_net_today == 0.0)
        )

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
    #: KR 구성분 = **명목자본 + KR 손익**(KR 미확인이면 명목자본만).
    kr_equity_krw: float = 0.0
    #: US 구성분 = US 손익(USD). 명목자본은 장부에 하나뿐이라 KR 구성분이 든다.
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


# US 장부의 mark 를 NAV 로 인정하는 유일한 세션(``UsSessionPhase.REGULAR.value`` 와 같은 값 —
# portfolio 층은 markets 층을 import 하지 않으므로 리터럴로 두고 테스트가 두 값을 대조해 잠근다).
_US_REGULAR_PHASE = "regular"


@dataclass(frozen=True)
class UsSideOverlay:
    """단일 장부의 **US 항을 KRW 로 환산한 것**. KR 게이트가 자기 라이브 회계에 더해 쓴다.

    KR 게이트(``shadow_lifecycle._entry_risk_gate_blocked``)는 패스 안에서 포지션이 늘어나므로
    KR 항을 **호출마다 라이브로** 재계산해야 한다(한 패스에 N 건을 몰아 넣어 캡을 우회하는 경로
    차단). 반면 US 항은 다른 프로세스의 파일이라 패스 상단에서 1회 판독해 이 오버레이로 얼린다.
    같은 (장부, FX) 입력이면 :func:`compose_shadow_nav_krw` 가 내는 수치와 항별로 동일하다.

    ``today_pnl_krw=None`` = US 당일 실현 미확인 → 합산 daily 판정 불가(0 강등 금지).
    ``untrusted_reason`` 이 있으면 US 노출 크기를 못 믿는 상태이므로 소비자는 그 틱 신규 진입을
    보류한다(수치 항은 전부 0 이고 그 0 을 "노출 없음"으로 읽으면 안 된다).
    """

    equity_krw: float
    gross_krw: float
    open_risk_krw: float
    today_pnl_krw: float | None
    equity_usd: float
    #: 이 오버레이를 만든 환율. ``None`` = **환율 없이 만들었다**(기여가 전 축 0 이라 환산이
    #: 항등인 장부 — :meth:`ShadowSideTotals.is_inert`). 소비자는 이 값이 None 이면 과거 HWM 의
    #: US 구성분을 재평가할 수 없으므로 그 판정을 보류해야 한다(옛 환율 재사용 금지).
    fx_rate: float | None
    nav_basis: str
    untrusted_reason: str | None = None


#: US 장부 **부재**(이 프로세스가 US 레인을 한 번도 못 봤다) — KR 항만으로 판정한다.
#: ``today_pnl_krw=0.0`` 은 여기서만 정직하다: US 장부가 없으면 US 당일 손익은 **없는 것**이지
#: 모르는 것이 아니다(첫 가동·US 레인 미가동 설치). 아래 untrusted 와 이 점이 다르다.
US_SIDE_ABSENT = UsSideOverlay(
    equity_krw=0.0, gross_krw=0.0, open_risk_krw=0.0, today_pnl_krw=0.0,
    equity_usd=0.0, fx_rate=1.0, nav_basis=NAV_BASIS_KR_ONLY,
)


def us_side_untrusted_overlay(reason: str) -> UsSideOverlay:
    """US 노출을 **못 믿는** 상태의 오버레이(수치 0 + 사유). 소비자는 신규 진입을 보류한다.

    ``today_pnl_krw=None`` = US 당일 손익 **미확인**(safety-audit F1). 0.0 을 실으면 소비자가
    그것을 유효값으로 읽어 합산 daily 를 "한도 미달"로 판정하고 이미 열려 있던 일손실 정지를
    해소(``capital_halt_active.discard`` · 회고 의제 clear)해 버린다 — US 노출을 못 믿는 상태가
    오히려 보호를 **끄는** 방향이 된다. 다른 수치 축(0.0)은 게이트가 ``untrusted_reason`` 으로
    신규 진입을 이미 보류하므로 합산에 쓰이지 않는다.
    """
    return UsSideOverlay(
        equity_krw=0.0, gross_krw=0.0, open_risk_krw=0.0, today_pnl_krw=None,
        equity_usd=0.0, fx_rate=1.0, nav_basis=NAV_BASIS_KR_ONLY,
        untrusted_reason=reason,
    )


def us_side_overlay_krw(
    us: ShadowSideTotals | None,
    *,
    fx_rate: float | None,
    realized_today_override: float | None = None,
) -> UsSideOverlay:
    """US 합계(USD) x FX -> KRW 오버레이. ``us=None`` = 미확인 -> :data:`US_SIDE_ABSENT`.

    환산은 **여기 한 곳**에서만 한다 — :func:`compose_shadow_nav_krw` 도 이 함수를 쓰므로 KR
    게이트와 US 등록 게이트가 같은 입력에서 같은 수치를 본다(파리티의 구조적 근거).

    ``fx_rate=None``(또는 비유한/<=0)은 :meth:`ShadowSideTotals.is_inert` 장부에서만 허용한다 —
    전 축이 0 이라 어떤 환율을 곱해도 결과가 같으므로 환율 조회 자체가 불필요하다(safety-audit
    F6: US 레인을 안 돌리는 설치가 매 패스 외부 조회를 하지 않게). 기여가 있는 장부에 환율이
    없으면 분모를 만들 수 없다는 뜻이라 :class:`ValueError` 로 fail-loud 한다.
    """
    if us is None:
        return US_SIDE_ABSENT
    usable_fx = fx_rate is not None and math.isfinite(fx_rate) and fx_rate > 0.0
    if not usable_fx and not us.is_inert():
        raise ValueError(f"fx_rate must be finite > 0 for a non-inert US side, got {fx_rate!r}")
    rate = fx_rate if usable_fx else None
    scale = rate if rate is not None else 1.0    # inert 장부에서만 쓰이는 항등 배수(0 x 1 = 0)
    realized_today = (
        us.realized_net_today if realized_today_override is None else realized_today_override
    )
    today_usd = None if realized_today is None else realized_today + us.unrealized
    return UsSideOverlay(
        equity_krw=us.pnl_total() * scale,
        gross_krw=us.gross * scale,
        open_risk_krw=us.open_risk * scale,
        today_pnl_krw=None if today_usd is None else today_usd * scale,
        equity_usd=us.pnl_total(),
        fx_rate=rate,
        nav_basis=NAV_BASIS_KR_PLUS_US,
    )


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


def read_kr_shadow_side(book_path: Path, *, today_kr: str) -> ShadowSideTotals | None:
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
        realized_net_total=realized_total,
        realized_net_today=realized_today,
        unrealized=unrealized_mark_krw(marks),
        gross=gross,
        open_risk=open_risk,
    )


class UsSideUntrusted(RuntimeError):
    """US 장부가 **존재하되 신뢰 불가**(판독 실패·최상위 구조 파손).

    :class:`KrSideUntrusted` 의 대칭이고 근거도 같다: 부재(``None``)는 "US 노출이 없다"에 가까운
    보수 방향이지만, 이쪽은 **US 노출이 실재할 수 있는데 그 크기를 못 믿는** 상태다. US 러너
    자신이 같은 조건에서 ``RuntimeError("us_shadow_book 손상 — 수동 확인 필요")`` 로 사람 개입을
    요구한다(``execution.us_shadow_book.UsShadowBook._load``) — 그 파일 위에 KR 신규 진입을
    얹으면 모르는 노출 위에 얹는 것이다. 호출자는 이 예외를 잡아 그 틱 KR 신규 진입을 보류한다.
    """


def read_us_shadow_side(book_path: Path, *, today_us: str) -> ShadowSideTotals | None:
    """US 섀도우 장부(``data/us/state/us_shadow_book.json``) 판독 → USD 합계. 읽기 전용.

    :func:`read_kr_shadow_side` 의 대칭이고 집계 규약은 US 러너가 자기 게이트에 쓰는 것과 같다
    (``app.us_shadow_runner._us_side_totals`` · ``UsShadowBook.gross_notional_usd`` ·
    ``aggregate_open_risk_usd``):
      - unrealized= Sum (last_price - avg_price) x qty, **정규장 관측 mark 만**
        (``last_price_phase`` != regular 이거나 미확인이면 mark 없음으로 제외 — 얇은 시간외
        프린트로 분모를 흔들지 않는다)
      - gross     = Sum avg_price x qty(보유) + Sum price x qty(미체결 사다리 leg)
      - open_risk = Sum max(0, avg_price - initial_stop) x qty + Sum max(0, price - plan_stop) x qty

    ``None`` = US 항 **미확인**(파일 부재). 호출자는 0 으로 강등하지 말고 ``nav_basis=KR_ONLY`` 로
    표기해 US 항을 분모·노출에서 함께 제외한다.

    ``today_us`` = 호출 시점의 US 거래일(``market_trading_date("US", now)``). 장부의 당일 실현은
    ``today_trading_date`` 에 종속이라 그 날짜가 다르면 ``realized_net_today`` 는 0 이고, 날짜
    자체가 없는 구 장부(= 그날 이전 실현을 이 프로세스가 못 봤다)는 ``None``(미확인)이다.

    판독 실패·최상위 구조 파손은 :class:`UsSideUntrusted` 로 fail-loud 한다(위 docstring 근거).
    """
    try:
        doc = read_json_or_none(book_path)
    except (OSError, ValueError) as exc:
        raise UsSideUntrusted(f"US shadow book 판독 실패: {exc}") from exc
    if doc is None:
        return None                      # 파일 부재 = 미확인(KR_ONLY)
    if not isinstance(doc, dict):
        raise UsSideUntrusted(f"US shadow book 최상위 구조 파손: {type(doc).__name__}")

    equity = doc.get("equity")
    equity = equity if isinstance(equity, dict) else {}
    realized_total = _finite_or(doc.get("realized_net_usd_total"))
    today_date = equity.get("today_trading_date")
    if not isinstance(today_date, str) or not today_date:
        # 날짜를 모르는 장부 = 당일 실현 **미확인**(0 으로 쓰면 "오늘 US 손실 없음"을 날조한다).
        realized_today: float | None = None
    elif today_date != today_us:
        realized_today = 0.0             # 다른 날의 실현은 오늘 분자가 아니다
    else:
        raw_today = equity.get("realized_net_usd_today")
        realized_today = (
            None
            if not isinstance(raw_today, (int, float)) or isinstance(raw_today, bool)
            else _finite_or(raw_today)
        )

    marks: list[tuple[float | None, float, int]] = []
    gross = 0.0
    open_risk = 0.0
    positions = doc.get("positions")
    for row in (positions if isinstance(positions, dict) else {}).values():
        if not isinstance(row, dict):
            continue
        qty = int(_finite_or(row.get("qty")))
        if qty <= 0:
            continue
        avg = _finite_or(row.get("avg_price"))
        last = _finite_or(row.get("last_price"), default=math.nan)
        regular = row.get("last_price_phase") == _US_REGULAR_PHASE and last > 0.0
        marks.append((last if regular else None, avg, qty))
        gross += avg * qty
        open_risk += max(0.0, avg - _finite_or(row.get("initial_stop"))) * qty

    pending = doc.get("pending")
    for leg in pending if isinstance(pending, list) else []:
        if not isinstance(leg, dict):
            continue
        qty = int(_finite_or(leg.get("qty")))
        if qty <= 0:
            continue
        price = _finite_or(leg.get("price"))
        gross += price * qty
        open_risk += max(0.0, price - _finite_or(leg.get("plan_stop"))) * qty

    return ShadowSideTotals(
        realized_net_total=realized_total,
        realized_net_today=realized_today,
        unrealized=unrealized_mark_krw(marks),   # 통화 중립 합산기(이름만 KRW 유산)
        gross=gross,
        open_risk=open_risk,
    )


def compose_shadow_nav_krw(
    *,
    nominal_krw: float,
    kr: ShadowSideTotals | None,
    us: ShadowSideTotals | None,
    fx_rate: float,
    fx_as_of: str | None,
    kr_realized_today_override: float | None = None,
    us_realized_today_override: float | None = None,
) -> ShadowNavView:
    """KR(KRW) + US(USD×FX) → 단일 장부 분모·노출(KRW). 순수 함수(파일·시각 무접촉).

    ``nominal_krw`` = **단일 장부의 명목자본**(KR ``nominal_equity_for_shadow_budget``). 장부의
    속성이라 시장 판독과 독립이다 — 한쪽 장부를 못 읽어도 분모의 뼈대는 남는다.

    ``kr=None`` = KR 장부 미확인 → ``nav_basis=US_ONLY`` 로 표기하고 KR **손익·노출**을 제외한다
    (명목자본은 남는다 — 0 가산이 아니라 "모르는 항 제외"다). ``us=None`` 은 ``KR_ONLY`` 로 같은
    규약. 미확인 쪽의 노출이 gross 에서 빠지므로 그만큼 캡이 느슨해진다(잔여 위험·정직 표기).

    ``fx_rate`` 는 호출자가 유한 > 0 을 보장한다(환율 미확보는 등록 자체를 skip 하는 사유이지
    여기서 1.0 으로 대체할 값이 아니다). 비유한/<=0 이 오면 :class:`ValueError` 로 fail-loud.

    ``*_realized_today_override`` = 그 시장의 **당일 실현**을 이 값으로 고정한다(미지정 = 장부
    판독값). 두 시장의 "오늘"이 다른 시계라서 필요하다: US 거래일은 ET 자정(= 13~14시 KST)에,
    KR 당일항은 00:00 KST(= 미 정규장 한가운데)에 롤한다. 라이브 판독을 그대로 쓰면 상대 시장의
    당일항이 세션 도중 0 으로 리셋돼 **포지션·손익 변화 없이 일손실 hold 가 스스로 풀린다**.
    호출자는 자기 거래일의 첫 판독값을 동결해 여기에 넣는다(미실현은 라이브 유지 — 동결 대상은
    확정된 실현손익뿐). ``None`` 을 넣으면 동결하지 않은 것이므로 장부 판독값을 그대로 쓴다.
    """
    if not math.isfinite(fx_rate) or fx_rate <= 0.0:
        raise ValueError(f"fx_rate must be finite > 0, got {fx_rate!r}")
    if not math.isfinite(nominal_krw) or nominal_krw <= 0.0:
        raise ValueError(f"nominal_krw must be finite > 0, got {nominal_krw!r}")
    kr_equity = nominal_krw + (kr.pnl_total() if kr is not None else 0.0)
    kr_gross = kr.gross if kr is not None else 0.0
    kr_open_risk = kr.open_risk if kr is not None else 0.0
    if kr is None:
        kr_today: float | None = 0.0        # KR 항 제외(US_ONLY) — 동결값도 쓰지 않는다
    elif kr_realized_today_override is not None:
        kr_today = kr_realized_today_override + kr.unrealized
    else:
        kr_today = kr.today_pnl()
    us_view = us_side_overlay_krw(
        us, fx_rate=fx_rate, realized_today_override=us_realized_today_override,
    )
    # 어느 한쪽 당일 실현이 미확인이면 합산 당일 손익도 미확인이다(부분 합으로 위장 금지).
    today_pnl_krw = (
        None
        if kr_today is None or us_view.today_pnl_krw is None
        else kr_today + us_view.today_pnl_krw
    )
    return ShadowNavView(
        nav_krw=kr_equity + us_view.equity_krw,
        gross_krw=kr_gross + us_view.gross_krw,
        open_risk_krw=kr_open_risk + us_view.open_risk_krw,
        today_pnl_krw=today_pnl_krw,
        nav_basis=(
            NAV_BASIS_KR_PLUS_US if kr is not None and us is not None
            else NAV_BASIS_NOMINAL_ONLY if kr is None and us is None
            else NAV_BASIS_US_ONLY if kr is None
            else NAV_BASIS_KR_ONLY
        ),
        fx_rate=fx_rate,
        fx_as_of=fx_as_of,
        kr_equity_krw=kr_equity,
        us_equity_usd=us_view.equity_usd,
    )


def us_sizing_equity_usd(nav_krw: float, fx_rate: float) -> float | None:
    """단일 장부 NAV(KRW) -> **US 사이징 분모**(USD) = ``nav x 30% / FX``(`STRATEGY.md` §1 7:3).

    ``None`` = 산출 불가(NAV·환율 비유한/<=0) — 호출자는 그 틱 신규 진입을 보류한다. 기본값·
    마지막 값으로 대체하지 않는다(구 고정 명목자본 env 를 지운 이유와 같다: 조용한 폴백 금지).
    """
    if not math.isfinite(nav_krw) or nav_krw <= 0.0:
        return None
    if not math.isfinite(fx_rate) or fx_rate <= 0.0:
        return None
    equity = nav_krw * US_TARGET_ALLOCATION_FRAC / fx_rate
    return equity if math.isfinite(equity) and equity > 0.0 else None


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
    "NAV_BASIS_KR_ONLY",
    "NAV_BASIS_KR_PLUS_US",
    "NAV_BASIS_NOMINAL_ONLY",
    "NAV_BASIS_US_ONLY",
    "NAV_BASIS_VERSION",
    "US_SIDE_ABSENT",
    "US_TARGET_ALLOCATION_FRAC",
    "GrossExposure",
    "KrSideUntrusted",
    "ShadowNavView",
    "ShadowSideTotals",
    "UsSideOverlay",
    "UsSideUntrusted",
    "compose_shadow_nav_krw",
    "compute_gross_exposure",
    "read_kr_core_committed_krw",
    "read_kr_shadow_side",
    "read_us_shadow_side",
    "us_side_overlay_krw",
    "us_side_untrusted_overlay",
    "us_sizing_equity_usd",
]
