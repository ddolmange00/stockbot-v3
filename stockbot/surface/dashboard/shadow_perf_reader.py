"""주식 대시보드 S1 — Gen2 실매매 성과 reader (shadow/counterfactual trade_events 기반·read-only).

대표님 철학: "후보 잘 뽑아도 매매 못하면 꽝" → 후보 성과가 아니라 **실제(반사실) 매매 성과**를 집계한다.
소스 = ``<log_dir>/<mode>/trade_events.jsonl``(Gen2·D0 shadow가 counterfactual 파티션에 기록) →
:func:`build_closed_trades`(멱등 페어링·OPEN 포함) → ClosedTrade[] → P&L 시계열·KPI·오픈/청산·archetype·
지평 슬리브(DAY/SWING/CORE) 집계.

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

from stockbot.learning.deny_ledger import read_deny_ledger_health
from stockbot.learning.exit_attribution import trade_event_partition_paths
from stockbot.learning.measurement.promotion_report import (
    build_promotion_report,
    load_promotion_availability,
)
from stockbot.learning.measurement.shadow_trade_summary import (
    daily_realized_series,
    load_shadow_closed_trade_build_result_with_malformed,
    load_shadow_closed_trades,
)
from stockbot.learning.measurement.shadow_trade_summary import entry_date as _entry_date
from stockbot.learning.measurement.shadow_trade_summary import exit_date as _summary_exit_date
from stockbot.learning.measurement.shadow_trade_summary import gross_pnl as _gross_pnl
from stockbot.learning.measurement.shadow_trade_summary import gross_r as _gross_r
from stockbot.learning.measurement.shadow_trade_summary import net_pnl as _net_pnl
from stockbot.learning.measurement.shadow_trade_summary import net_r as _net_r
from stockbot.learning.overfitting import (
    probabilistic_sharpe_ratio,
    sample_sharpe,
    sample_skew_kurt,
)
from stockbot.shared.contracts.candidate_schema import STYLES
from stockbot.shared.contracts.event_reasons import describe_reason
from stockbot.shared.contracts.trade_journal import ClosedTrade, TradeStatus
from stockbot.shared.paths import SHADOW_BOOK_FILENAME
from stockbot.shared.quant.risk_metrics import unrealized_r_multiple
from stockbot.strategies.strategy_spec import resolve_horizon, resolve_strategy_id
from stockbot.surface.surface_export import journal_health_summary

_FEED_LIMIT = 50  # 청산 피드 최근 N건
# STR-19 관리 이벤트 피드 상한(최근 N건). 한 trade 가 사다리 3 leg + 불타기 3 + 청산 3 leg 까지
# 낼 수 있어 trade 수보다 큰 창을 둔다.
_EVENT_FEED_LIMIT = 200
# 비율 지표(Sortino·Calmar·Sharpe·PSR)에 "표본 얇음"을 붙이는 하한. 이 미만이면 값을 숨기지 않고
# 그대로 내되 얇다는 사실을 함께 싣는다(빈칸으로 숨기지 않고, 두꺼운 척도 하지 않는다).
_THIN_SAMPLE_N = 20
# 비용 항등식(gross - 비용합 = net) 허용 오차(KRW). 영속값은 float 라 정확히 0 이 아닐 수 있다.
_COST_IDENTITY_TOLERANCE_KRW = 0.05
# 슬리피지가 비용 분해에 없는 이유 — 화면·보고가 같은 문장을 쓰도록 한 곳에 둔다.
_SLIPPAGE_BLANK_REASON = (
    "슬리피지는 별도 항목으로 영속되지 않습니다 — 반사실 체결가에 이미 내재돼 gross 안에 섞여 "
    "있고(MARKET 진입 불리·청산 불리, LIMIT 0), 원장의 슬리피지 필드"
    "(PnlAttribution.entry_slippage_krw/exit_slippage_krw)는 producer 가 arrival 가격을 "
    "compute_pnl_attribution 에 넘기지 않아 전 레코드 비어 있습니다. 분해하려면 producer "
    "(stockbot/app/runtime/shadow_lifecycle.py::_build_closed_outcome)가 이미 계산해 둔 진입·청산 "
    "arrival 가격을 그 호출에 실어야 합니다. 화면이 대신 계산하면 비용 산출이 이원화됩니다."
)
# ShadowBook D7 영속 파일(= stockbot.app.runtime.shadow_lifecycle._BOOK_FILENAME 의 파일 계약).
# 이 reader 가 last_seen_price(shadow observe 루프가 관측한 실시간 가격)를 읽어 오픈 포지션 미실현 손익을
# 산출한다 → 별도 시세 피드 불요(no-secrets 대시보드 불변 보존). KP-2: 파일명 리터럴은 경로 SSOT
# (stockbot.shared.paths)로 승계하고 여기선 별칭만 유지한다(기존 소비자·테스트 이름 보존).
_SHADOW_BOOK_FILENAME = SHADOW_BOOK_FILENAME


def _exit_date(t: ClosedTrade) -> str | None:
    """청산 귀속일(YYYY-MM-DD). 구형 원장 누락은 진입일로 추정하지 않는다."""
    return _summary_exit_date(t)


# ══════════════════════════════════════════════════════════════════════════════════════
# A5 — 지평별 분리 측정 계약
# ══════════════════════════════════════════════════════════════════════════════════════
# 행 어휘의 축 = **지평**(``candidate_schema.STYLES``)이다. 귀속 키(:func:`_sleeve_key`)가
# ``resolve_horizon`` 산출이라 자본 버킷 축(``SLEEVES``)이 아니다 — 구 가드는 SLEEVES 를 강제해
# ``ACCUMULATE`` 청산이 어느 행에도 못 들어가고 coverage 보존식에서 조용히 새는 형상이었다.
# 행 순서는 고정이라 화면 형상이 표본에 따라 흔들리지 않는다.
_UNKNOWN_SLEEVE = "UNKNOWN"
#: STR-3 으로 삭제된 지평 — 생산자는 없고 **구 표본 판독** 전용 행(0 으로 접지 않고 사유를 붙인다).
_LEGACY_SLEEVE_ROWS: tuple[str, ...] = ("DAY",)
_LEGACY_SLEEVE_REASON = "STR-3(2026-09-15) 단타 폐기로 삭제된 지평 — 구 표본 판독 전용 행"
#: 이 원장으로 측정 불가한 **자본 버킷** 행(지평 축이 아니다).
_UNSUPPORTED_SLEEVE_ROWS: tuple[str, ...] = ("CORE",)
_SLEEVE_ROW_ORDER: tuple[str, ...] = (
    "SWING", "ACCUMULATE", *_LEGACY_SLEEVE_ROWS, *_UNSUPPORTED_SLEEVE_ROWS, _UNKNOWN_SLEEVE,
)
_MEASURED_SLEEVE_ROWS = tuple(
    s for s in _SLEEVE_ROW_ORDER
    if s not in {*_LEGACY_SLEEVE_ROWS, *_UNSUPPORTED_SLEEVE_ROWS, _UNKNOWN_SLEEVE}
)
if set(_MEASURED_SLEEVE_ROWS) != set(STYLES):
    raise RuntimeError(
        "_SLEEVE_ROW_ORDER must cover exactly candidate_schema.STYLES (+legacy/unsupported/UNKNOWN) — "
        "지평 하나가 행에서 빠지면 그 지평의 청산이 화면에서 통째로 사라지고 coverage 보존식이 샌다: "
        f"missing={sorted(set(STYLES) - set(_MEASURED_SLEEVE_ROWS))} "
        f"extra={sorted(set(_MEASURED_SLEEVE_ROWS) - set(STYLES))}"
    )

# 사전 등록 판정 계약(결과를 보기 전에 고정 — 원칙 E). 슬리브별로 이 문턱을 넘기 전에는 어느 지평이
# 낫다고 말하지 않는다. payload 에 그대로 실어 화면·보고가 같은 기준을 인용하게 한다.
_SLEEVE_MIN_CLOSED = 30
_SLEEVE_MIN_OBSERVATION_MONTHS = 3

# STR-3(2026-09-15): 단타→스윙 승격(``PROMOTE_TO_SWING``) 축은 단타 폐기와 함께 **삭제**됐다 —
# 생산자·어휘·판정이 전부 사라져 ``promoted_n`` 은 관측 0 이 아니라 **축 부재**(None)다.
_PROMOTED_AXIS_ABSENT_REASON = (
    "보유 중 전략 승격(단타→스윙) 축은 STR-3(2026-09-15 단타 폐기)으로 삭제됐다 — PositionAction "
    "어휘·관리 판정 생산자가 모두 없다. 0 은 '승격이 없었다'는 관측이므로 쓰지 않고, 축 부재는 "
    "None 으로 표기한다."
)

_SLEEVE_ATTRIBUTION_NOTE = (
    "슬리브 귀속 = EntrySnapshot.strategy_id(진입 시점 동결)의 지평(resolve_horizon)이다. 보유 중 "
    "바뀔 수 있는 현재 strategy_id 로 귀속하면 생존편향이 섞이므로 진입 시점 값만 쓴다."
)

_CORE_R_BLANK_REASON = (
    "core 는 종목별 하드 스탑을 두지 않아(Kaminski-Lo 명제 1 — 준랜덤워크+양의 드리프트에서 stopping "
    "premium 은 음수) 1R 분모가 정의되지 않는다. R 축 지표(avg_net_r·profit_factor·MDD_r)는 core 에 "
    "존재하지 않는 값이라 0 으로 채우지 않는다 — core 는 기간수익률·회전율 축으로 읽는다."
)

_CORE_UNSUPPORTED_REASON = (
    "이 reader 의 소스는 <파티션>/trade_events*.jsonl(단타 shadow book)이고 core 체결은 형제 원장"
    "(core_fills.jsonl → core_book.json)에 있다. core 실현/미실현 회계는 stockbot/surface/dashboard/portfolio_reader.py "
    "가 이미 소유하므로(core.book.realized_net_krw) 여기서 다시 집계하면 같은 값의 출처가 둘이 된다. "
    "그래서 이 행은 0 이 아니라 UNSUPPORTED 이고, 값은 포트폴리오 카드에서 읽는다."
)

_SLEEVE_TURNOVER_BLANK_REASON = (
    "슬리브 회전율(= 그 달 매도·매수 notional / 월초 자본)의 분자는 진입·청산 fill 을 회계 항등식으로 "
    "분해해야 나오고(저널은 양쪽 fill 을 모두 side=LONG 으로 적는다), 그 분해의 SSOT 는 "
    "stockbot/portfolio/portfolio_rebalance.py::monthly_turnover_from_closed_trades(_decompose_trade) 다. "
    "read-only 대시보드는 order-path(stockbot.risk)를 import 할 수 없어(tests/unit/test_process_boundary.py"
    "::test_dashboard_holds_no_order_capability) 이 reader 가 그 함수를 호출할 수 없고, 여기서 분해를 "
    "다시 구현하면 회전율 정의가 이원화된다. 산출하려면 그 분해를 order-path 밖(stockbot/learn/measurement)"
    "으로 승격하거나 코어 export 가 슬리브별 회전율을 내려줘야 한다. 미상을 0 으로 채우지 않는다."
)

_SLEEVE_MDD_LABEL = (
    "슬리브 단독 청산곡선 MDD — 그 슬리브의 청산만 이어 붙인 곡선의 낙폭이지 포트폴리오 낙폭 기여분이 "
    "아니다(슬리브 MDD 를 더해도 전체 MDD 가 되지 않는다)."
)


def _sleeve_key(t: ClosedTrade) -> str:
    """청산 1건의 지평 슬리브 — **진입 시점 동결** strategy_id 로만 판정한다(look-ahead 차단).

    ``EntrySnapshot.strategy_id`` 는 ENTRY_SNAPSHOT 이벤트에 동결된 값이라 보유 중 리맵이 있어도
    바뀌지 않는다(사유 = :data:`_SLEEVE_ATTRIBUTION_NOTE`).
    미상/미등록 strategy_id → ``"UNKNOWN"``(SWING 으로 추정하지 않는다).
    """
    sid = t.entry.strategy_id
    horizon = resolve_horizon(spec=resolve_strategy_id(sid)) if sid else None
    return horizon or _UNKNOWN_SLEEVE


def _downside_deviation(values: list[float], *, mar: float = 0.0) -> float | None:
    """목표하방편차(TDD) = sqrt( (1/N)·Σ min(0, r - MAR)² ). Sortino 비율의 분모.

    분모 N 은 **전 관측 수**이지 하방 관측 수가 아니다(Sortino & Price 1994 · Red Rock Capital
    "The Sortino Ratio: Denominator Matters"). 하방 관측만으로 나누면 손실이 드물수록 비율이
    폭증해 얇은 표본에서 거짓 우수 신호가 된다.

    N<2 또는 하방 관측 0(TDD=0) → None. 무한대·0 분모를 만들어 내지 않는다(날조 금지).

    ⚠️ 이 함수는 저장소 안 유일한 하방편차 구현이다 — 2026-08-03 실측으로 ``trade/shared/quant``
    전역에 Sortino/Calmar/하방편차가 **존재하지 않음**을 확인하고(``rg -w sortino|calmar|
    downside_deviation`` 0건) 인접 SQN(:meth:`ShadowPerfReader._kpis`)과 같은 자리에 뒀다. 측정
    엔진이 같은 지표를 쓰게 되면 이 정의를 ``trade/shared/quant/risk_metrics.py`` 로 올리고 여기서
    import 한다(그 전에 두 번째 구현을 만들면 화면과 측정이 다른 Sortino 를 말한다).
    """
    if len(values) < 2:
        return None
    downside = math.fsum(min(0.0, v - mar) ** 2 for v in values) / len(values)
    tdd = math.sqrt(downside)
    return tdd if tdd > 1e-12 else None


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
        # SSOT 로더(honest-skip span-glob) = stockbot.learning.measurement.shadow_trade_summary — /pnl·digest 와 동일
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
        event_rows = self._manage_event_feed(open_trades, closed)
        self._attach_names(open_rows, closed_rows, reasoning_rows, event_rows)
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
        # growth(R 자본곡선)는 risk_ratios(Calmar)의 입력이라 한 번만 만들어 공유한다 — 같은 곡선을
        # 두 번 만들면 두 숫자가 갈릴 수 있다(누적·낙폭 정의 이원화 금지).
        growth = self._growth(closed)
        symbol_rows = self._by_symbol(closed, net_available)
        self._attach_names(symbol_rows)
        return {
            "mode": self._mode,
            "available": self._available(),
            "net_available": net_available,
            "kpis": self._kpis(closed, net_available),
            "pnl_series": self._pnl_series(closed, net_available),
            "growth": growth,
            "risk_ratios": self._risk_ratios(closed, growth, net_available),
            "cost_breakdown": self._cost_breakdown(closed),
            "by_symbol": symbol_rows,
            "entries": self._entries(open_trades, closed),
            "open_positions": open_rows,
            "closed_feed": closed_rows,
            "by_archetype": self._by_archetype(closed, net_available),
            "by_strategy": self._by_strategy(closed, net_available),  # D4: 정책축 병기
            # A5: 지평 슬리브축(DAY/SWING/CORE) — 단타·스윙 성과가 한 평균에 섞이지 않게 분리한다.
            # 기존 키는 무변경(additive).
            "by_sleeve": self._by_sleeve(closed, net_available),
            "r_distribution": self._r_distribution(closed),
            "monthly_returns": self._monthly_returns(closed),
            "by_setup": self._by_setup(closed),
            "reasoning_feed": reasoning_rows,
            # STR-19(대표님 2026-09-15): 포지션 관리 이벤트 타임라인 — 각 체결·청산에 **왜**
            # 그랬는지 문장과 마커가 붙는다. 문장은 원장 코드+숫자에서 순수 함수로 만들고
            # (LLM 0) 화면은 그대로 놓기만 한다.
            "manage_events": event_rows,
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
        """일별 실현 gross+net + 누적(PnL 그래프: 막대=일별·선=누적). 청산일 오름차순.

        KP-2: 집계는 SSOT(:func:`daily_realized_series`)에 위임한다 — 같은 일별 시리즈를 레이스 보드의
        봇 자본곡선도 쓰므로, 두 화면이 다른 숫자를 보이지 않게 집계·반올림을 한 함수가 소유한다.
        net 계열은 전역 게이트(net_available)가 True 일 때만 채워진다(부분 net 오표시 차단).
        _max_drawdown 은 gross 만 쓰므로 기본 False 로 호출(net 계열 무시)."""
        return [
            point.to_dict()
            for point in daily_realized_series(closed, net_available=net_available)
        ]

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

    def _risk_ratios(
        self, closed: list[ClosedTrade], growth: dict[str, Any], net_available: bool
    ) -> dict[str, Any]:
        """심화 성과 비율 — Sortino·Calmar·per-trade Sharpe·PSR. 표본 수(N)를 항상 동봉한다.

        표본 = ``_kpis``/``_growth`` 와 **같은** per-trade R 계열(청산 1건 = 관측 1개)이다. 달력
        시계열이 아니므로 연환산하지 않는다 — 연환산 Sharpe/Calmar 로 읽히지 않게 이름과 ``basis``
        에 R 기준임을 각인한다.

          - ``sortino_r``  = mean(gross R) / TDD(gross R, MAR=0) — 하방 변동만 벌점(SQN 의 전 변동
            벌점과 짝). ``net_sortino_r`` 는 net 이 완전할 때만(부분 net 오표시 차단 — 전역 게이트).
          - ``calmar_r``   = 누적 gross R / |최대 R 낙폭|. 분자·분모 모두 ``growth`` 가 이미 만든
            곡선 값을 그대로 받는다(재계산 0). 정통 Calmar(연환산 수익/최대낙폭)와 달리 **R 단위·
            비연환산**이라 시드 무관이고 거래 순서 축이다.
          - ``psr``        = P(참 Sharpe > 0). 정본 :func:`probabilistic_sharpe_ratio`(Bailey &
            López de Prado 2014)에 관측 Sharpe·왜도·첨도를 넣어 받는다.
          - ``deflated_sharpe`` = **산출 불가**. DSR 은 "N 개 시행 중 최고를 골랐다"는 선택 사건이
            있어야 정의되는데(``n_trials``·시행 간 Sharpe 분산), 라이브 shadow 북은 config sweep 이
            아니라 단일 운용 이력이라 두 입력이 존재하지 않는다. 시행 수를 지어내면 DSR 이 거짓말을
            하므로 값 대신 사유를 싣는다(그 입력을 만드는 producer =
            ``trade/learn/measurement/reject_tracker/backtest_overfitting_runner.py``).

        전 항목이 None 이어도 키 뼈대는 유지한다(화면 형상 drift 방지).
        """
        rs = [r for r in (_gross_r(t) for t in closed) if r is not None]
        net_rs = [v for v in (_net_r(t) for t in closed) if v is not None]
        n = len(rs)
        sharpe = sample_sharpe(rs) if n >= 2 else None
        # PSR 은 왜도·첨도를 요구한다(n>=4·분산>0). 정본이 house style 로 raise 하므로 잡아서
        # honest-None + 사유로 낮춘다(비율 하나 때문에 성과 카드 전체가 죽지 않게).
        psr: float | None = None
        psr_blank: str | None = None
        if sharpe is None:
            psr_blank = f"관측 Sharpe 산출 불가(표본 {n}건·분산 0)."
        else:
            try:
                skew, kurt = sample_skew_kurt(rs)
                psr = probabilistic_sharpe_ratio(sharpe, 0.0, n, skew, kurt)
                if psr is None:
                    psr_blank = "왜도·첨도 조합에서 Sharpe 추정분산이 무효 — PSR 미정의."
            except ValueError as exc:
                psr_blank = f"왜도·첨도 산출 불가({exc})."
        tdd = _downside_deviation(rs)
        net_tdd = _downside_deviation(net_rs) if net_available else None
        cum_r = growth.get("final_cum_r")
        max_dd_r = growth.get("max_drawdown_r")
        calmar: float | None = None
        calmar_blank: str | None = None
        if cum_r is None or max_dd_r is None:
            calmar_blank = "R 자본곡선 표본 0건 — Calmar 분모 없음."
        elif max_dd_r >= 0.0:
            calmar_blank = "낙폭 0(고점 갱신만) — Calmar 분모 없음(무한대를 만들지 않는다)."
        else:
            calmar = cum_r / abs(max_dd_r)
        return {
            "basis": "PER_TRADE_R",  # 관측 1개 = 청산 1건. 달력 시계열·연환산 아님
            "n": n,
            "n_net": len(net_rs) if net_available else 0,
            "min_sample": _THIN_SAMPLE_N,
            "thin_sample": 0 < n < _THIN_SAMPLE_N,
            "sharpe_per_trade": round(sharpe, 4) if sharpe is not None else None,
            "sortino_r": (
                round(math.fsum(rs) / n / tdd, 4) if tdd is not None and n else None
            ),
            "net_sortino_r": (
                round(math.fsum(net_rs) / len(net_rs) / net_tdd, 4)
                if net_tdd is not None and net_rs else None
            ),
            "downside_deviation_r": round(tdd, 4) if tdd is not None else None,
            "sortino_blank_reason": (
                None if tdd is not None
                else (f"표본 {n}건" if n < 2 else "하방 관측 0건 — Sortino 분모(하방편차)가 0.")
            ),
            "calmar_r": round(calmar, 4) if calmar is not None else None,
            "calmar_blank_reason": calmar_blank,
            "cum_r": cum_r,
            "max_drawdown_r": max_dd_r,
            "psr": round(psr, 4) if psr is not None else None,
            "psr_benchmark_sr": 0.0,
            "psr_blank_reason": psr_blank,
            "deflated_sharpe": None,
            "deflated_sharpe_blank_reason": (
                "DSR 미산출 — 선택 시행 수(n_trials)와 시행 간 Sharpe 분산이 라이브 shadow 북에는 "
                "존재하지 않습니다(단일 운용 이력이라 '여러 config 중 최고를 골랐다'는 선택 사건이 "
                "없습니다). 두 입력은 config sweep producer"
                "(stockbot/learning/measurement/reject_tracker/backtest_overfitting_runner.py)가 만듭니다. "
                "대신 같은 계열의 PSR(vs 0)을 싣되 이것은 선택편향 미보정 값입니다."
            ),
        }

    def _cost_breakdown(self, closed: list[ClosedTrade]) -> dict[str, Any]:
        """체결비용 분해 — 청산 시 영속된 ``PnlAttribution`` 자식 필드 합산(재계산 0·원장 직독).

        실물 확인(2026-08-03, data/ledger/counterfactual 청산 20건): ``realized_gross_pnl_krw``·
        ``commission_krw``·``securities_transaction_tax_krw``·``agriculture_surtax_krw``·
        ``realized_net_pnl_krw`` 전부 영속. 농특세는 0.0 인데 **누락이 아니라** 거래세율에 번들된
        결과다(producer ``shadow_lifecycle._build_closed_outcome``: ``agriculture_surtax_krw=0.0``
        주석 "농특세는 tax_rate_pct 에 번들 → 별도 가산 금지") — 라벨로 그 사실을 말한다.

        **슬리피지는 분해되지 않는다**: 반사실 체결가에 이미 내재돼 gross 안에 섞여 있고,
        ``PnlAttribution.entry_slippage_krw``/``exit_slippage_krw`` 는 producer 가 arrival 가격을
        ``compute_pnl_attribution`` 에 넘기지 않아 전 레코드 None 이다(실측 20/20). 원재료(진입
        arrival = ENTRY_SNAPSHOT ``entry_arrival_price_krw`` 25/25 · 청산 arrival =
        ``exit_arrival_price_krw`` 18/20)는 같은 원장에 있으나, 화면이 그것으로 슬리피지를 **직접
        계산하면** 비용 산출이 producer 와 이원화된다(이 reader 의 net 재계산 금지 규약과 동형).
        따라서 값 대신 사유와 필요한 producer 를 싣는다.

        비용 필드가 하나라도 없는 청산은 합계에서 제외하고 그 건수를 ``n_missing`` 으로 드러낸다
        (부분 집계를 전체인 척하지 않는다).
        """
        rows_gross: list[float] = []
        commission: list[float] = []
        tax: list[float] = []
        surtax: list[float] = []
        net: list[float] = []
        for trade in closed:
            pnl = trade.outcome.pnl if trade.outcome is not None else None
            if pnl is None:
                continue
            parts = (
                pnl.realized_gross_pnl_krw, pnl.commission_krw,
                pnl.securities_transaction_tax_krw, pnl.agriculture_surtax_krw,
                pnl.realized_net_pnl_krw,
            )
            if not all(
                isinstance(v, (int, float)) and math.isfinite(v) for v in parts
            ):
                continue
            g, c, s, a, nt = (float(v) for v in parts)  # type: ignore[arg-type]
            rows_gross.append(g)
            commission.append(c)
            tax.append(s)
            surtax.append(a)
            net.append(nt)
        n_costed = len(net)
        n_closed = len(closed)
        if n_costed == 0:
            return {
                "n_closed": n_closed, "n_costed": 0, "n_missing": n_closed,
                "complete": False,
                "gross_krw": None, "commission_krw": None, "tax_krw": None,
                "surtax_krw": None, "cost_total_krw": None, "net_krw": None,
                "cost_ratio_pct": None, "cost_per_trade_krw": None,
                "identity_gap_krw": None, "identity_ok": None,
                "rows": [],
                "slippage_krw": None,
                "slippage_blank_reason": _SLIPPAGE_BLANK_REASON,
                "blank_reason": (
                    "청산 표본 0건 — 비용 분해할 원장이 없습니다." if n_closed == 0
                    else f"청산 {n_closed}건 모두 비용 필드가 없습니다(구형 원장)."
                ),
            }
        gross_sum = math.fsum(rows_gross)
        commission_sum = math.fsum(commission)
        tax_sum = math.fsum(tax)
        surtax_sum = math.fsum(surtax)
        net_sum = math.fsum(net)
        cost_total = commission_sum + tax_sum + surtax_sum
        gap = gross_sum - cost_total - net_sum

        def _minus(value: float) -> float:
            """차감 행 금액(음수 표기). ``+ 0.0`` 은 -0.0 을 0.0 으로 정규화(화면에 '-0' 금지)."""
            return round(-value, 2) + 0.0

        return {
            "n_closed": n_closed,
            "n_costed": n_costed,
            "n_missing": n_closed - n_costed,
            "complete": n_costed == n_closed,
            "gross_krw": round(gross_sum, 2),
            "commission_krw": round(commission_sum, 2),
            "tax_krw": round(tax_sum, 2),
            "surtax_krw": round(surtax_sum, 2),
            "cost_total_krw": round(cost_total, 2),
            "net_krw": round(net_sum, 2),
            # 비용이 gross 대비 얼마나 먹었나. gross 0(정확히 본전)이면 분모 없음 → None.
            "cost_ratio_pct": (
                round(cost_total / abs(gross_sum) * 100.0, 2) if gross_sum != 0.0 else None
            ),
            "cost_per_trade_krw": round(cost_total / n_costed, 2),
            "identity_gap_krw": round(gap, 4) + 0.0,
            "identity_ok": abs(gap) <= _COST_IDENTITY_TOLERANCE_KRW,
            # 워터폴 표시용 행(라벨·금액·성격) — nav_bridge 행 형상과 동일해 화면이 같은 렌더러를 쓴다.
            "rows": [
                {"label": "실현 gross(비용 전)", "amount_krw": round(gross_sum, 2),
                 "kind": "OPENING"},
                {"label": "수수료(진입+청산)", "amount_krw": _minus(commission_sum),
                 "kind": "DELTA"},
                {"label": "증권거래세(매도)", "amount_krw": _minus(tax_sum), "kind": "DELTA"},
                {"label": "농특세(거래세율에 번들 — 별도 계상 0)",
                 "amount_krw": _minus(surtax_sum), "kind": "DELTA"},
                {"label": "실현 net(비용 후)", "amount_krw": round(net_sum, 2), "kind": "CLOSING"},
            ],
            "slippage_krw": None,
            "slippage_blank_reason": _SLIPPAGE_BLANK_REASON,
            "blank_reason": None,
        }

    def _by_symbol(
        self, closed: list[ClosedTrade], net_available: bool
    ) -> list[dict[str, Any]]:
        """종목별 실현 기여(금액). 통계 규약은 ``_by_archetype``·``_by_strategy`` 와 동일(SSOT 공유).

        ``contribution_krw`` = net 이 완전하면 net 합, 아니면 gross 합이고 ``basis`` 가 어느 쪽인지
        말한다. 기여도 내림차순 정렬(동률은 코드 오름차순 — 결정론).

        ⚠️ 이것은 **금액 기여**이지 평균비중 가중 기여가 아니다. 비중 가중 기여는 종목별 일별
        보유 비중 이력이 있어야 하는데 원장에 그 시계열이 없다(자본곡선 원장은 포트폴리오 총액만
        일별로 남긴다) — 그래서 만들지 않고 라벨로 금액 기준임을 관통 표기한다.
        """
        rows = self._grouped_gross(closed, lambda t: t.entry.symbol, "symbol", net_available)
        basis = "NET" if net_available else "GROSS"
        for row in rows:
            row["basis"] = basis
            row["contribution_krw"] = (
                row["total_net_krw"] if net_available else row["total_gross_krw"]
            )
        rows.sort(key=lambda r: (-(r["contribution_krw"] or 0.0), r["symbol"]))
        return rows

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
            "r_multiple_basis": (
                o.r_multiple_basis.value if o.r_multiple_basis is not None else "LEGACY_UNSTAMPED"
            ),
            "risk_per_share_krw": o.risk_per_share,
            "plan_risk_per_share_krw": o.planned_risk_per_share,
            "mfe_r": o.excursions.mfe_r if o.excursions is not None else None,
            "mae_r": o.excursions.mae_r if o.excursions is not None else None,
            "giveback_r": o.giveback_r,
            "max_data_age_seconds": o.max_data_age_seconds,
            # STR-19: 왜 나왔나 — 원장에 각인된 사유 코드/숫자를 문장으로(재계산·날조 0).
            # 구 원장(코드 미각인)은 전 필드 None → 화면이 "사유 미각인"을 그대로 표시한다.
            **describe_reason(o.reason_code, o.reason_facts),
        }

    # ────────────────────────────────────────────────────────────────── STR-19 사유 피드
    def _manage_event_row(
        self, t: ClosedTrade, seq: int, fill: Any
    ) -> dict[str, Any]:
        """체결 1건 → 사유가 붙은 표시 행(재계산 0 — 원장 값 + 순수 렌더)."""
        return {
            "trade_id": t.entry.trade_id,
            "symbol": t.entry.symbol,
            "seq": seq,
            "ts": fill.ts,
            "qty": fill.qty,
            "price_krw": fill.price_krw,
            "tranche_id": fill.tranche_id,
            "is_pyramid": fill.is_pyramid,
            "pyramid_count": fill.pyramid_count,
            "reason_facts": dict(fill.reason_facts),
            **describe_reason(fill.reason_code, fill.reason_facts),
        }

    def _manage_event_feed(
        self, open_trades: list[ClosedTrade], closed: list[ClosedTrade]
    ) -> list[dict[str, Any]]:
        """STR-19 관리 이벤트 타임라인(진입·사다리 leg·불타기·청산 leg + 최종 청산).

        소스 = ``ClosedTrade.fills``(원장 FILL round-trip) + ``ClosedOutcome``(최종 청산). 표면은
        사유 문장을 만들지 않는다 — :func:`describe_reason` 이 원장의 ``reason_code``·
        ``reason_facts`` 만으로 만든다. 사유가 안 박힌 구 이벤트는 ``reason_text=None`` 으로
        남아 화면이 "사유 미각인"을 그대로 보게 한다(빈칸으로 숨기지 않는다).
        """
        rows: list[dict[str, Any]] = []
        for t in (*open_trades, *closed):
            for seq, fill in enumerate(t.fills, start=1):
                rows.append(self._manage_event_row(t, seq, fill))
            o = t.outcome
            if o is not None:
                rows.append({
                    "trade_id": t.entry.trade_id,
                    "symbol": t.entry.symbol,
                    "seq": len(t.fills) + 1,
                    "ts": o.exit_decision_ts,
                    "qty": o.closed_qty,
                    "price_krw": o.exit_avg_fill_price_krw,
                    "tranche_id": None,
                    "is_pyramid": False,
                    "pyramid_count": None,
                    "exit_reason": o.exit_reason.value,
                    "exit_tier": o.exit_tier.value,
                    "reason_facts": dict(o.reason_facts),
                    **describe_reason(o.reason_code, o.reason_facts),
                })
        # 최신 먼저. ts 없는 행(구 원장)은 후순위로 밀되 버리지 않는다.
        rows.sort(key=lambda r: (r.get("ts") or "", r.get("seq") or 0), reverse=True)
        return rows[:_EVENT_FEED_LIMIT]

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

    # ---- A5: 지평 슬리브 분리 측정 -------------------------------------------
    def _sleeve_row(
        self, sleeve: str, subset: list[ClosedTrade], net_available: bool
    ) -> dict[str, Any]:
        """한 슬리브 행 — 통계는 전부 기존 SSOT 재사용(새 산식 0).

        ``_kpis`` 를 슬리브 서브셋에 그대로 적용한다(``_grouped_gross`` 대신 쓰는 이유 = 판정 계약의
        2차 지표 profit_factor 와 리스크 축 max_drawdown 이 이미 ``_kpis``·``_growth`` 안에 있고, 여기서
        따로 만들면 같은 지표가 두 산식을 갖게 된다). net 은 **전역 게이트**(net_available)를 그대로
        주입받아 버킷별 재판정을 하지 않는다(부분 net 오표시 차단·F2 규약).
        """
        row: dict[str, Any] = {
            "sleeve": sleeve,
            "status": "LEGACY" if sleeve in _LEGACY_SLEEVE_ROWS else "MEASURED",
        }
        if sleeve in _LEGACY_SLEEVE_ROWS:
            # 생산자가 없어 신규 표본이 0 인 행이다 — "성과 0"이 아니라 "어휘가 삭제됐다"를 싣는다.
            row["legacy_reason"] = _LEGACY_SLEEVE_REASON
        row.update(self._kpis(subset, net_available))
        row["max_drawdown_r"] = self._growth(subset)["max_drawdown_r"]
        row["max_drawdown_label"] = _SLEEVE_MDD_LABEL
        months = sorted({d[:7] for t in subset if (d := _exit_date(t)) is not None})
        row["observation_months"] = len(months)
        row["first_exit_month"] = months[0] if months else None
        row["last_exit_month"] = months[-1] if months else None
        # STR-3: 승격 축 부재 — 0(관측)이 아니라 None + 사유.
        row["promoted_n"] = None
        row["promoted_blank_reason"] = _PROMOTED_AXIS_ABSENT_REASON
        row["r_blank_reason"] = None
        row["turnover"] = {
            "status": "UNKNOWN",
            "bought_frac": None,
            "sold_frac": None,
            "year_month": months[-1] if months else None,
            "blank_reason": _SLEEVE_TURNOVER_BLANK_REASON,
        }
        row["decision_gate"] = {
            "min_closed": _SLEEVE_MIN_CLOSED,
            "min_observation_months": _SLEEVE_MIN_OBSERVATION_MONTHS,
            "meets_min_closed": len(subset) >= _SLEEVE_MIN_CLOSED,
            "meets_min_observation_months": len(months) >= _SLEEVE_MIN_OBSERVATION_MONTHS,
            "verdict": (
                "EVALUABLE"
                if len(subset) >= _SLEEVE_MIN_CLOSED
                and len(months) >= _SLEEVE_MIN_OBSERVATION_MONTHS
                else "INSUFFICIENT"
            ),
        }
        return row

    def _core_sleeve_row(self) -> dict[str, Any]:
        """CORE 행 — 이 원장으로는 측정 불가(사유 명시). 지표를 0 으로 채우지 않는다.

        core 는 ①체결이 다른 원장(core_fills.jsonl)에 있고 ②종목별 스탑이 없어 R 축 자체가 없다.
        두 사실을 각각 ``unsupported_reason``·``r_blank_reason`` 으로 분리해 싣는다(원인이 하나가 아니다).
        """
        row: dict[str, Any] = {"sleeve": "CORE", "status": "UNSUPPORTED"}
        # 키 뼈대는 MEASURED 행과 동일하게 유지하되 값은 전부 None — _kpis 의 빈-집합 0.0(="거래 0건")
        # 은 core 에서 "측정 안 됨"과 뜻이 달라 쓰지 않는다.
        row.update(dict.fromkeys(self._kpis([], False)))
        row["max_drawdown_r"] = None
        row["max_drawdown_label"] = _SLEEVE_MDD_LABEL
        row["observation_months"] = None
        row["first_exit_month"] = None
        row["last_exit_month"] = None
        row["promoted_n"] = None
        row["promoted_blank_reason"] = _PROMOTED_AXIS_ABSENT_REASON
        row["r_blank_reason"] = _CORE_R_BLANK_REASON
        row["unsupported_reason"] = _CORE_UNSUPPORTED_REASON
        row["turnover"] = {
            "status": "UNSUPPORTED",
            "bought_frac": None,
            "sold_frac": None,
            "year_month": None,
            "blank_reason": _CORE_UNSUPPORTED_REASON,
        }
        row["decision_gate"] = {
            "min_closed": _SLEEVE_MIN_CLOSED,
            "min_observation_months": _SLEEVE_MIN_OBSERVATION_MONTHS,
            "meets_min_closed": None,
            "meets_min_observation_months": None,
            "verdict": "UNSUPPORTED",
        }
        return row

    def _by_sleeve(self, closed: list[ClosedTrade], net_available: bool) -> dict[str, Any]:
        """지평별 분리 성과 — 서로 다른 지평이 한 평균에 섞이지 않게 한다.

        귀속 키 = :func:`_sleeve_key`(진입 동결 strategy_id). 행 어휘·순서는 :data:`_SLEEVE_ROW_ORDER`
        로 고정이며 표본이 없는 슬리브도 뼈대를 유지한다(형상 drift 방지). CORE 는 이 원장에서 측정
        불가라 UNSUPPORTED 행이다(0 아님).

        ``coverage`` = 청산 보존식: 비-CORE 행의 n 합 == 집계 대상 청산 수. 슬리브가 늘거나
        키 함수가 바뀌어 표본이 새면 이 두 수가 갈린다.
        """
        groups: dict[str, list[ClosedTrade]] = defaultdict(list)
        for t in closed:
            groups[_sleeve_key(t)].append(t)
        rows: list[dict[str, Any]] = []
        attributed = 0
        for sleeve in _SLEEVE_ROW_ORDER:
            if sleeve in _UNSUPPORTED_SLEEVE_ROWS:
                rows.append(self._core_sleeve_row())
                continue
            subset = groups.get(sleeve, [])
            attributed += len(subset)
            rows.append(self._sleeve_row(sleeve, subset, net_available))
        return {
            "attribution_basis": "ENTRY_FROZEN_STRATEGY_ID",
            "attribution_note": _SLEEVE_ATTRIBUTION_NOTE,
            "net_available": net_available,
            "coverage": {
                "n_closed_total": len(closed),
                "n_attributed_total": attributed,
                "measured_sleeves": [
                    s for s in _SLEEVE_ROW_ORDER if s not in _UNSUPPORTED_SLEEVE_ROWS
                ],
                "unsupported_sleeves": list(_UNSUPPORTED_SLEEVE_ROWS),
                "legacy_sleeves": list(_LEGACY_SLEEVE_ROWS),
            },
            "rows": rows,
            # 결과를 보기 전에 고정한 판정 계약(원칙 E) — 화면·보고가 이 문장을 그대로 인용한다.
            "decision_contract": {
                "min_closed_per_sleeve": _SLEEVE_MIN_CLOSED,
                "min_observation_months": _SLEEVE_MIN_OBSERVATION_MONTHS,
                "primary_metric": "avg_net_r",
                "secondary_metric": "profit_factor",
                "risk_metric": "max_drawdown_r",
                "core_axis": ["period_return", "turnover"],
                "cross_sleeve_note": (
                    "CORE 는 R 축이 없어 지평 행들과 같은 자로 크기 비교하지 않는다 — 한 순위표에 "
                    "세우지 말고 CORE 는 기간수익률·회전율 축으로만 읽는다."
                ),
            },
        }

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
