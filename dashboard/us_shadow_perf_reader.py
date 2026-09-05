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

경계(architecture.md·security.md): 이 reader 는 ``us_trade`` 의 **실행 계층**(infra/execute/manage/
observe)을 import 하지 않는다 — 원장/상태 경로는 us_trade/paths.py 리터럴을 **값 미러**하고 env 로
오버라이드한다. 유일한 예외 = ``us_trade.strategy.us_catalog``(A7): 시드의 지평 슬리브 선언을 여기서
다시 적으면 어느 전략이 단타인지가 두 곳에서 갈리므로(성과 축 이원화) 선언 SSOT 를 직접 읽는다.
그 모듈은 순수 선언 레지스트리라 I/O·쓰기 능력이 없고, ``tests/unit/test_us_layer_boundary.py`` 가
us_trade → (trade.shared 외) 전 계층 import 를 막고 있어 전이 order-path 도달도 구조적으로 0 이다
(``dashboard/app.py`` 도 이미 ``us_trade.strategy.us_portfolio`` 를 같은 이유로 직접 읽는다).
잠금 = ``tests/unit/test_us_shadow_perf_reader.py::test_reader_imports_only_the_pure_us_strategy_registry``.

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
from trade.learn.measurement.shadow_trade_summary import exit_date as _exit_date
from trade.shared.contracts.candidate_schema import SLEEVES
from trade.shared.contracts.trade_journal import (
    ClosedTrade,
    TradeEvent,
    TradeEventType,
    TradeStatus,
)
from trade.shared.utils.log_partition import dated_log_partition_paths

from us_trade.strategy.us_catalog import (
    US_SLEEVE_DECLARATION_REVISION,
    US_STRATEGY_SEEDS,
    seed_sleeve,
)

# us_trade/paths.py US_DATA_LEDGER_DIR / US_DATA_STATE_DIR 와 동일 리터럴(경로는 실행 계층에서
# 끌어오지 않고 값만 미러 — env US_DASHBOARD_LEDGER_DIR / US_DASHBOARD_STATE_DIR 오버라이드).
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


# ══════════════════════════════════════════════════════════════════════════════════════
# A7 — 미장 지평 슬리브(DAY/SWING/CORE) 분리 측정 계약 (국장 A5 = dashboard/shadow_perf_reader.py)
# ══════════════════════════════════════════════════════════════════════════════════════
# 국장과 **같은 계약·같은 키 이름**을 쓴다(행 순서·판정 문턱·payload 형상). 다른 것은 통화(USD)와
# 귀속 소스(US 시드 선언)뿐이다 — 두 시장의 지평 성과를 같은 자로 읽기 위한 의도적 대칭.
_UNKNOWN_SLEEVE = "UNKNOWN"
_SLEEVE_ROW_ORDER: tuple[str, ...] = ("DAY", "SWING", "CORE", _UNKNOWN_SLEEVE)
if set(_SLEEVE_ROW_ORDER) - {_UNKNOWN_SLEEVE} != set(SLEEVES):
    raise RuntimeError(
        "_SLEEVE_ROW_ORDER must cover exactly candidate_schema.SLEEVES (+UNKNOWN) — 슬리브 하나가 "
        "행에서 빠지면 그 슬리브의 성과가 화면에서 통째로 사라진다: "
        f"missing={sorted(set(SLEEVES) - set(_SLEEVE_ROW_ORDER))} "
        f"extra={sorted(set(_SLEEVE_ROW_ORDER) - set(SLEEVES) - {_UNKNOWN_SLEEVE})}"
    )

# 사전 등록 판정 계약 — 국장 A5 와 동일 값(시장이 다르다고 문턱을 낮추지 않는다).
_SLEEVE_MIN_CLOSED = 30
_SLEEVE_MIN_OBSERVATION_MONTHS = 3

# 진입 스냅샷(EntrySnapshot.feature_snapshot)에서 찾는 귀속 계보 키.
# 실측 재확인(2026-09-05 — 구 주석은 생산자를 us_shadow_runner 로 적고 "둘 다 안 찍는다"고 했으나
# 코드 사실이 갈렸다): 생산자는 ``us_trade/manage/us_shadow_book.py`` 의 ENTRY_SNAPSHOT 발행부이고
# ``sleeve_revision`` 은 **찍는다**(feature_snapshot = plan_id·leg_index·sleeve_revision·
# llm_selection·entry_meta). ``strategy_revision`` 은 여전히 안 찍는다 → 아래 revision_check 의
# strategy_revision_stamped_n 은 구조적으로 0 이고, 그 결과가 시드축의 geometry 게이트 부재다
# (:data:`_SEED_GEOMETRY_REVISION_NOTE`). 스탬프 없는 표본은 스탬프 도입 이전 원장뿐이며 그 수는
# coverage.revision_check 에 숫자로 실린다(0 으로 감추지 않는다).
_SLEEVE_REVISION_KEY = "sleeve_revision"
_STRATEGY_REVISION_KEY = "strategy_revision"

_SLEEVE_ATTRIBUTION_NOTE = (
    "슬리브 귀속 = EntrySnapshot.strategy_id(진입 시점 동결)를 US 시드 선언(us_trade/strategy/"
    "us_catalog.py::seed_sleeve)에 대조한 값이다. 보유 중 값이 바뀔 여지가 없다 — 미장에는 국장의 "
    "보유 중 전략 승격(PROMOTE_TO_SWING) 경로 자체가 없다(us_shadow_book 상태축 = initial_risk/"
    "tp1_locked/runner). 미등록 strategy_id 는 SWING 으로 추정하지 않고 UNKNOWN 으로 남긴다."
)

_SLEEVE_REVISION_GATE_NOTE = (
    "재귀속 감지 기준 = 슬리브 **선언** revision(us_catalog.US_SLEEVE_DECLARATION_REVISION = "
    "{strategy_id: sleeve} 해시)이지 시드 전 필드 해시(us_shadow_approval.strategy_revision)가 아니다. "
    "후자는 geometry 를 한 번만 조정해도 바뀌므로(DK-18 S4 에서 3종 전부 변경 — S02 c003f333→현행) "
    "그것으로 게이트하면 지평과 무관한 튜닝마다 과거 표본이 통째로 UNKNOWN 이 되어 축이 죽는다. "
    "선언 revision 이 달라진 표본만 UNKNOWN(SLEEVE_REVISION_MISMATCH)으로 격리한다."
)

_SLEEVE_REVISION_UNSTAMPED_REASON = (
    "진입 스냅샷에 슬리브 선언 revision 이 없다(생산자 us_trade/infra/us_shadow_runner.py 가 아직 "
    "feature_snapshot 에 적지 않는다 — 2026-09-03 실원장 확인). 이 표본은 **현재** 선언으로 귀속되며, "
    "그 사이 지평이 재선언됐다면 조용히 재귀속된다. 검증 불가를 검증됨으로 올리지 않고 여기 센다."
)

_CORE_UNSUPPORTED_REASON = (
    "미장에는 코어(장기 모아가기) 체결 장부가 존재하지 않는다 — 국장의 core_fills.jsonl → "
    "core_book.json 에 대응하는 US 원장·편입 경로가 없고, 미장 코어는 현재 발굴 스크린"
    "(us_trade/learn/us_core_screen_forward.py → dashboard/us_core_screen_reader.py)까지만 있다. "
    "그래서 이 행은 0 이 아니라 UNSUPPORTED 다. 시드가 CORE 를 선언하는 것도 us_catalog 가 막는다."
)

_CORE_R_BLANK_REASON = (
    "코어는 종목별 하드 스탑을 두지 않는 자본 버킷이라 1R 분모가 정의되지 않는다 — R 축 지표"
    "(avg_net_r·profit_factor·max_drawdown_r)는 코어에 존재하지 않는 값이라 0 으로 채우지 않는다."
)

_US_PROMOTED_AXIS_ABSENT_REASON = (
    "미장에는 보유 중 전략 승격 축이 없다(us_trade 전역에 PROMOTE_TO_SWING·MANAGE_DECISION 생산자 "
    "0건 — us_shadow_runner 의 'promoted' 는 관심종목 등록 승격이라 다른 축이다). 0 은 '승격이 "
    "없었다'는 관측이므로 쓰지 않고, 축 부재는 None 으로 표기한다."
)

_SLEEVE_TURNOVER_BLANK_REASON = (
    "슬리브 회전율(= 그 달 매도·매수 notional / 월초 자본)은 미장에서 두 축이 모두 없다: ①분자의 "
    "진입·청산 fill 분해 SSOT 는 trade/risk/portfolio_rebalance.py::monthly_turnover_from_closed_trades "
    "(order-path — read-only 대시보드가 import 할 수 없다) ②분모의 자본 시계열은 us_trade/execute/"
    "us_cash_ledger.py 가 실주문 러너용으로만 갖고 있어 counterfactual shadow book 이 소비하지 않는다. "
    "재구현하면 회전율 정의가 이원화되므로 미상을 0 으로 채우지 않는다."
)

_SLEEVE_MDD_LABEL = (
    "슬리브 단독 청산곡선 MDD(net R) — 그 슬리브의 청산만 이어 붙인 곡선의 낙폭이지 포트폴리오 "
    "낙폭 기여분이 아니다(슬리브 MDD 를 더해도 전체 MDD 가 되지 않는다). 국장은 같은 정의를 gross R "
    "로 그리지만(원장에 gross 가 실린다) 미장 원장은 net 만 실리므로 net R 곡선이다."
)

_SLEEVE_REALIZED_BLANK_REASON = (
    "book 의 running realized(realized_net_usd_total)는 전 세션 누적 **단일 값**이라 슬리브로 분해되지 "
    "않는다 — 슬리브별 실현손익은 같은 행의 total_net_usd(청산 원장 합)로 읽는다."
)


# ══════════════════════════════════════════════════════════════════════════════════════
# U-C — 시드(strategy_id) 축 net-R 분리 측정
# ══════════════════════════════════════════════════════════════════════════════════════
# 왜 슬리브축으로 충분하지 않나: 지평 슬리브는 한 칸에 여러 시드를 담는다. SWING 행 하나에
# US-S02(52주 고점 눌림)와 US-S05(이벤트 지속)가 섞이면 **어느 시드를 살리고 죽일지**를 그 행으로
# 판정할 수 없다 — 두 시드는 셋업 전제·geometry·time-stop 이 다르고 (U-C 오프라인 재계산 실측)
# 계획 cost/R 중앙값도 0.2756 vs 0.0769 로 자릿수가 다르다. 시드 신설·폐기 판정의 모수는 시드다.
# by_sleeve 와 **분리된 키**로 낸다(합산·대체 금지 — 같은 청산을 두 축으로 각각 자른 것이다).
_SEED_UNKNOWN = "UNKNOWN"

_SEED_ATTRIBUTION_NOTE = (
    "시드 귀속 = EntrySnapshot.strategy_id(진입 시점 동결) 그대로다. 슬리브축(by_sleeve)이 그 값을 "
    "us_catalog.seed_sleeve 로 한 번 접어 DAY/SWING 으로 만든다면 이 축은 접지 않은 원본이다 — 두 축의 "
    "n 합은 같은 청산 집합이므로 서로 더하지 않는다. 미등록 strategy_id 는 어느 시드로도 추정하지 않고 "
    "UNKNOWN 행에 남긴다(구 KR 형식 id 'S01' 등이 US 격리 원장에 실존)."
)

_SEED_GEOMETRY_REVISION_NOTE = (
    "⚠️ 이 축에는 geometry revision 게이트가 없다. 시드 성과는 좌표 규칙(1차 오프셋·사다리 깊이·스톱 "
    "버퍼·target·time-stop)의 함수인데, 그 지문(us_shadow_approval.strategy_revision)은 현재 진입 "
    "스냅샷에 실리지 않는다(생산자 us_trade/manage/us_shadow_book.py 의 feature_snapshot = plan_id·"
    "leg_index·sleeve_revision·llm_selection·entry_meta — 2026-09-05 코드 확인). 따라서 geometry 를 "
    "조정하면 조정 전후 표본이 한 행에 섞이고 이 reader 는 그것을 감지하지 못한다. 감지되지 않는 "
    "한계를 0 으로 감추지 않고 여기 명시한다 — 판정 전에 생산자가 strategy_revision 을 찍어야 한다."
)

_SEED_INSUFFICIENT_STATUS = "INSUFFICIENT_SAMPLE"
_SEED_INSUFFICIENT_NOTE = (
    "시드 행의 status 는 슬리브 행과 달리 표본 미달을 **행 자체의 라벨**로 낸다. 이 축은 '이 시드를 "
    "계속 쓸 것인가'를 판정하는 자리라, n=3 짜리 avg_net_r 이 'MEASURED' 로 읽히면 그 숫자 위에서 "
    "시드가 죽거나 살아난다. 문턱은 슬리브축과 같은 값(사전 등록 계약 — 축이 다르다고 낮추지 않는다)."
)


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
            # A7: 지평 슬리브축(DAY/SWING/CORE) — 기존 키는 무변경(additive).
            "by_sleeve": self._by_sleeve(closed, net_by_tid),
            # U-C: 시드축(strategy_id) — 슬리브축과 **분리**(같은 청산을 다른 자로 자른 것).
            "by_strategy": self._by_strategy(closed, net_by_tid),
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

    # ---- A7: 지평 슬리브(DAY/SWING/CORE) 분리 측정 -------------------------------
    def _sleeve_attribution(self, t: ClosedTrade) -> tuple[str, str | None]:
        """청산 1건 → (슬리브, UNKNOWN 사유코드). 귀속에 성공하면 사유코드는 None.

        판정 순서: ①진입 스냅샷에 슬리브 선언 revision 이 **찍혀 있고 현행과 다르면** 그 표본은
        지금 선언으로 귀속할 수 없다(SLEEVE_REVISION_MISMATCH — 날조 대신 UNKNOWN) ②strategy_id
        부재 ③시드 미등록. 어느 경우도 DAY/SWING 으로 추정하지 않는다.
        """
        snapshot = t.entry.feature_snapshot
        stamped = snapshot.get(_SLEEVE_REVISION_KEY) if isinstance(snapshot, dict) else None
        if isinstance(stamped, str) and stamped and stamped != US_SLEEVE_DECLARATION_REVISION:
            return _UNKNOWN_SLEEVE, "SLEEVE_REVISION_MISMATCH"
        strategy_id = t.entry.strategy_id
        if not strategy_id:
            return _UNKNOWN_SLEEVE, "MISSING_STRATEGY_ID"
        sleeve = seed_sleeve(strategy_id)
        if sleeve is None:
            return _UNKNOWN_SLEEVE, "UNREGISTERED_STRATEGY_ID"
        return sleeve, None

    def _sleeve_max_drawdown_r(
        self, subset: list[ClosedTrade], net_by_tid: dict[str, float],
    ) -> float | None:
        """슬리브 단독 청산곡선의 최대 낙폭(net R·≤0). 정의는 국장 ``_growth.underwater_r`` 과 동일.

        누적 net R 에서 running peak 를 뺀 값의 최소치다. R 산출 불가 청산(분모 0 등)은 제외하고
        (날조 금지) 정렬은 청산일→trade_id 결정론이다. 표본이 없으면 0.0 이 아니라 None.
        """
        seq = sorted(
            ((t, self._net_r(t, net_by_tid)) for t in subset),
            key=lambda pair: (_exit_date(pair[0]) or "", pair[0].entry.trade_id),
        )
        cum = peak = 0.0
        worst: float | None = None
        for _t, r in seq:
            if r is None:
                continue
            cum += r
            peak = max(peak, cum)
            underwater = cum - peak  # ≤ 0
            worst = underwater if worst is None else min(worst, underwater)
        return round(worst, 4) if worst is not None else None

    def _sleeve_row(
        self,
        sleeve: str,
        subset: list[ClosedTrade],
        net_by_tid: dict[str, float],
        *,
        unknown_reasons: dict[str, int] | None = None,
    ) -> dict[str, Any]:
        """한 슬리브 행 — 통계는 이 reader 의 기존 ``_kpis`` SSOT 재사용(새 산식 0).

        ``realized_total`` 에 None 을 주는 이유 = :data:`_SLEEVE_REALIZED_BLANK_REASON`(book running
        realized 는 슬리브로 분해되지 않는다). 유일한 신규 계산은 슬리브 단독 곡선 MDD 이며 정의는
        국장 ``_growth`` 와 같다.
        """
        row: dict[str, Any] = {"sleeve": sleeve, "status": "MEASURED"}
        row.update(self._kpis(subset, net_by_tid, None))
        row["realized_blank_reason"] = _SLEEVE_REALIZED_BLANK_REASON
        row["max_drawdown_r"] = self._sleeve_max_drawdown_r(subset, net_by_tid)
        row["max_drawdown_label"] = _SLEEVE_MDD_LABEL
        months = sorted({d[:7] for t in subset if (d := _exit_date(t)) is not None})
        row["observation_months"] = len(months)
        row["first_exit_month"] = months[0] if months else None
        row["last_exit_month"] = months[-1] if months else None
        # 미장은 승격 축 자체가 없다 → 0(관측)이 아니라 None(축 부재) + 사유.
        row["promoted_n"] = None
        row["promoted_blank_reason"] = _US_PROMOTED_AXIS_ABSENT_REASON
        row["r_blank_reason"] = None
        if sleeve == _UNKNOWN_SLEEVE:
            row["unknown_reasons"] = dict(sorted((unknown_reasons or {}).items()))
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
        """CORE 행 — 미장에는 코어 체결 장부가 없다(사유 명시). 지표를 0 으로 채우지 않는다."""
        row: dict[str, Any] = {"sleeve": "CORE", "status": "UNSUPPORTED"}
        # 키 뼈대는 MEASURED 행과 같게 두되 값은 전부 None — _kpis 의 빈-집합 0.0(="거래 0건")은
        # 코어에서 "측정 안 됨"과 뜻이 달라 쓰지 않는다.
        row.update(dict.fromkeys(self._kpis([], {}, None)))
        row["realized_blank_reason"] = _CORE_UNSUPPORTED_REASON
        row["max_drawdown_r"] = None
        row["max_drawdown_label"] = _SLEEVE_MDD_LABEL
        row["observation_months"] = None
        row["first_exit_month"] = None
        row["last_exit_month"] = None
        row["promoted_n"] = None
        row["promoted_blank_reason"] = _CORE_UNSUPPORTED_REASON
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

    def _by_sleeve(
        self, closed: list[ClosedTrade], net_by_tid: dict[str, float],
    ) -> dict[str, Any]:
        """미장 지평 슬리브별 분리 성과 — 단타와 스윙이 한 평균에 섞이지 않게 한다.

        표본 = **본장부 청산만**이다. 비교군 arm(``comparison_arms/<arm>/trade_events-*.jsonl``)은
        ``trade_event_partition_paths``(include_comparison_arms 기본 False)가 애초에 열지 않으므로 이
        집계에 들어오지 않는다 — "규칙 적격 전체가 들었을 가상 보유"를 봇 성과에 섞으면 슬리브 판정이
        통째로 오염된다(2026-09-03 비교군 오인 실사고와 같은 계열).

        ``coverage`` = 청산 보존식: DAY/SWING/UNKNOWN 의 n 합 == 집계 대상 청산 수.
        """
        groups: dict[str, list[ClosedTrade]] = defaultdict(list)
        unknown_reasons: dict[str, int] = defaultdict(int)
        stamped = mismatched = strategy_revision_stamped = 0
        for t in closed:
            sleeve, reason = self._sleeve_attribution(t)
            groups[sleeve].append(t)
            if reason is not None:
                unknown_reasons[reason] += 1
            snapshot = t.entry.feature_snapshot if isinstance(t.entry.feature_snapshot, dict) else {}
            if isinstance(snapshot.get(_SLEEVE_REVISION_KEY), str):
                stamped += 1
                if reason == "SLEEVE_REVISION_MISMATCH":
                    mismatched += 1
            if isinstance(snapshot.get(_STRATEGY_REVISION_KEY), str):
                strategy_revision_stamped += 1
        rows: list[dict[str, Any]] = []
        attributed = 0
        for sleeve in _SLEEVE_ROW_ORDER:
            if sleeve == "CORE":
                rows.append(self._core_sleeve_row())
                continue
            subset = groups.get(sleeve, [])
            attributed += len(subset)
            rows.append(self._sleeve_row(
                sleeve, subset, net_by_tid, unknown_reasons=dict(unknown_reasons),
            ))
        return {
            "market": "US",
            "attribution_basis": "ENTRY_FROZEN_STRATEGY_ID",
            "attribution_note": _SLEEVE_ATTRIBUTION_NOTE,
            "net_available": True,  # 미장 원장은 net(net_usd) 전용 — 국장 gross 게이트와 다름
            "currency": "USD",
            "coverage": {
                "n_closed_total": len(closed),
                "n_attributed_total": attributed,
                "measured_sleeves": [s for s in _SLEEVE_ROW_ORDER if s != "CORE"],
                "unsupported_sleeves": ["CORE"],
                "revision_check": {
                    "basis": "SLEEVE_DECLARATION_REVISION",
                    "current": US_SLEEVE_DECLARATION_REVISION,
                    "stamped_n": stamped,
                    "unstamped_n": len(closed) - stamped,
                    "mismatched_n": mismatched,
                    # 관측만(판정 아님): 시드 전 필드 해시가 스냅샷에 실려 있는지. 실려 있어도
                    # 슬리브 귀속 게이트로는 쓰지 않는다 — 사유 = gate_note.
                    "strategy_revision_stamped_n": strategy_revision_stamped,
                    "unstamped_reason": (
                        _SLEEVE_REVISION_UNSTAMPED_REASON if stamped < len(closed) else None
                    ),
                    "gate_note": _SLEEVE_REVISION_GATE_NOTE,
                },
            },
            "rows": rows,
            # 결과를 보기 전에 고정한 판정 계약(원칙 E) — 국장 A5 와 같은 값·같은 키.
            "decision_contract": {
                "min_closed_per_sleeve": _SLEEVE_MIN_CLOSED,
                "min_observation_months": _SLEEVE_MIN_OBSERVATION_MONTHS,
                "primary_metric": "avg_net_r",
                "secondary_metric": "profit_factor",
                "risk_metric": "max_drawdown_r",
                "core_axis": ["period_return", "turnover"],
                "cross_sleeve_note": (
                    "CORE 는 R 축이 없어 DAY/SWING 과 같은 자로 크기 비교하지 않는다 — 세 슬리브를 한 "
                    "순위표에 세우지 말고 CORE 는 기간수익률·회전율 축으로만 읽는다."
                ),
            },
        }

    # ---- U-C: 시드(strategy_id) 축 분리 측정 -------------------------------------
    def _strategy_row(
        self,
        strategy_id: str,
        subset: list[ClosedTrade],
        net_by_tid: dict[str, float],
        *,
        sleeve: str | None,
        registered: bool,
    ) -> dict[str, Any]:
        """한 시드 행 — 통계 산식은 슬리브축과 **같은** ``_kpis``/``_sleeve_max_drawdown_r`` 재사용.

        새 산식을 만들지 않는 이유 = 두 축이 다른 자를 쓰면 "SWING 행 합"과 "S02+S05 행 합"이
        어긋나 어느 쪽이 맞는지 판정 불가가 된다(축은 절단면만 다르고 자는 하나여야 한다).
        """
        months = sorted({d[:7] for t in subset if (d := _exit_date(t)) is not None})
        meets_closed = len(subset) >= _SLEEVE_MIN_CLOSED
        meets_months = len(months) >= _SLEEVE_MIN_OBSERVATION_MONTHS
        row: dict[str, Any] = {
            "strategy_id": strategy_id,
            "sleeve": sleeve,
            "registered": registered,
            "status": "MEASURED" if (meets_closed and meets_months) else _SEED_INSUFFICIENT_STATUS,
        }
        row.update(self._kpis(subset, net_by_tid, None))
        row["realized_blank_reason"] = _SLEEVE_REALIZED_BLANK_REASON
        row["max_drawdown_r"] = self._sleeve_max_drawdown_r(subset, net_by_tid)
        row["max_drawdown_label"] = _SLEEVE_MDD_LABEL
        row["observation_months"] = len(months)
        row["first_exit_month"] = months[0] if months else None
        row["last_exit_month"] = months[-1] if months else None
        row["decision_gate"] = {
            "min_closed": _SLEEVE_MIN_CLOSED,
            "min_observation_months": _SLEEVE_MIN_OBSERVATION_MONTHS,
            "meets_min_closed": meets_closed,
            "meets_min_observation_months": meets_months,
            "verdict": "EVALUABLE" if (meets_closed and meets_months) else "INSUFFICIENT",
        }
        return row

    def _by_strategy(
        self, closed: list[ClosedTrade], net_by_tid: dict[str, float],
    ) -> dict[str, Any]:
        """시드별 분리 성과 — 등록 시드는 청산 0건이어도 **행을 낸다**(빈 행 = 아직 표본 없음).

        행을 표본이 있는 시드만 내면 신설 시드(예: US-S05)가 화면에서 통째로 사라져 "아직 한 번도
        체결되지 않았다"와 "그런 시드가 없다"가 구분되지 않는다. 순서 = 레지스트리 순서(= match_seed
        우선순위)라 표시 순서가 곧 매칭 우선순위다.
        """
        groups: dict[str, list[ClosedTrade]] = defaultdict(list)
        unknown_reasons: dict[str, int] = defaultdict(int)
        for t in closed:
            strategy_id = t.entry.strategy_id
            if not strategy_id:
                groups[_SEED_UNKNOWN].append(t)
                unknown_reasons["MISSING_STRATEGY_ID"] += 1
                continue
            if seed_sleeve(strategy_id) is None:
                groups[_SEED_UNKNOWN].append(t)
                unknown_reasons["UNREGISTERED_STRATEGY_ID"] += 1
                continue
            groups[strategy_id].append(t)
        rows: list[dict[str, Any]] = []
        attributed = 0
        for seed in US_STRATEGY_SEEDS:
            subset = groups.get(seed.strategy_id, [])
            attributed += len(subset)
            rows.append(self._strategy_row(
                seed.strategy_id, subset, net_by_tid, sleeve=seed.sleeve, registered=True,
            ))
        unknown_subset = groups.get(_SEED_UNKNOWN, [])
        attributed += len(unknown_subset)
        unknown_row = self._strategy_row(
            _SEED_UNKNOWN, unknown_subset, net_by_tid, sleeve=None, registered=False,
        )
        unknown_row["unknown_reasons"] = dict(sorted(unknown_reasons.items()))
        rows.append(unknown_row)
        return {
            "market": "US",
            "attribution_basis": "ENTRY_FROZEN_STRATEGY_ID",
            "attribution_note": _SEED_ATTRIBUTION_NOTE,
            "net_available": True,  # 미장 원장은 net(net_usd) 전용 — 국장 gross 게이트와 다름
            "currency": "USD",
            "coverage": {
                "n_closed_total": len(closed),
                "n_attributed_total": attributed,
                "registered_strategy_ids": [s.strategy_id for s in US_STRATEGY_SEEDS],
                "geometry_revision_check": {
                    "basis": "NONE",
                    "stamped_n": 0,
                    "note": _SEED_GEOMETRY_REVISION_NOTE,
                },
            },
            "rows": rows,
            # 결과를 보기 전에 고정한 판정 계약(원칙 E) — 슬리브축과 같은 값.
            "decision_contract": {
                "min_closed_per_strategy": _SLEEVE_MIN_CLOSED,
                "min_observation_months": _SLEEVE_MIN_OBSERVATION_MONTHS,
                "primary_metric": "avg_net_r",
                "secondary_metric": "profit_factor",
                "risk_metric": "max_drawdown_r",
                "insufficient_status_note": _SEED_INSUFFICIENT_NOTE,
                "cross_axis_note": (
                    "by_sleeve 와 같은 청산 집합을 다른 축으로 자른 결과다 — 두 축의 행을 더하거나 "
                    "한 축으로 다른 축을 대체하지 않는다."
                ),
            },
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
