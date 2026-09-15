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
import re
from collections import defaultdict
from pathlib import Path
from typing import Any

from stockbot.learning.deny_ledger import read_deny_ledger_health
from stockbot.learning.exit_attribution import build_closed_trades, trade_event_partition_paths
from stockbot.learning.measurement.shadow_trade_summary import exit_date as _exit_date
from stockbot.shared.contracts.candidate_schema import SLEEVES
from stockbot.shared.contracts.event_reasons import describe_reason
from stockbot.shared.contracts.trade_journal import (
    ClosedTrade,
    TradeEvent,
    TradeEventType,
    TradeStatus,
)
from stockbot.shared.contracts.us_core_book import (
    US_CORE_BOOK_UNREADABLE,
    UsCoreBookError,
    UsCoreStatus,
    load_us_core_book,
    load_us_core_fills,
    load_us_core_status,
    monthly_traded_notional_usd,
    rebuild_us_core_book_from_fills,
    us_core_holdings_value_usd,
    us_core_realized_legs,
)
from stockbot.shared.utils.log_partition import dated_log_partition_paths
from stockbot.strategies.us_catalog import (
    US_LEDGER_SLEEVES,
    US_SLEEVE_DECLARATION_REVISION,
    US_STRATEGY_SEEDS,
    seed_sleeve,
    strategy_sleeve_revision,
)

# stockbot/shared/us_paths.py US_DATA_LEDGER_DIR / US_DATA_STATE_DIR 와 동일 리터럴(경로는 실행 계층에서
# 끌어오지 않고 값만 미러 — env US_DASHBOARD_LEDGER_DIR / US_DASHBOARD_STATE_DIR 오버라이드).
DEFAULT_US_LEDGER_DIR = "data/us/ledger"
DEFAULT_US_STATE_DIR = "data/us/state"
# stockbot/app/us_shadow_runner.py US_SHADOW_BOOK_FILENAME 와 동일 리터럴.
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
# 진입 거부 원장의 갈래(생산자 SSOT = ``stockbot.learning.us_entry_deny`` — 값 미러).
# TOUCH_FILL = kill/이벤트 보류가 막은 touch · FILL_GATE = 체결 게이트(rung/cost-R/ATR 하한)가
# 거절한 touch. 구 reader 는 TOUCH_FILL 하나만 통과시켜 새 갈래를 **손상 행으로 세었다**.
_ENTRY_DENY_STAGES = frozenset({"TOUCH_FILL", "FILL_GATE"})

# ── 상태 원장 사고 영수증(``state_incident.v1``) ─────────────────────────────────────
# 2026-09-06 정전으로 book 3개가 전량 NUL 이 됐고 비교군 2팔의 잔여 레그가 유실됐다. 그 레그는
# TRADE_CLOSED 가 **영원히 없다** — 그냥 사라지게 두면 화면엔 "없는 포지션"이 되고, 저널만 보는
# 소비자에겐 "영구 미종결 오픈"이 된다. 둘 다 거짓이다. 영수증을 읽어 그 trade_id 를
# ``LOST_TO_CRASH`` 로 **이름 붙여** 보이고, 성과 표본에서는 뺀다(생존편향과 반대 방향의 오염
# 방지 — 유실은 결과가 아니다).
_STATE_INCIDENT_SCHEMA = "state_incident.v1"
_STATE_INCIDENT_GLOB = "us_shadow_book.incident-*.json"
LOST_TO_CRASH = "LOST_TO_CRASH"
#: 영수증의 ``lost_state`` 서술에서 유실 trade_id 를 뽑는 형태 — ``<arm>=<12자리 hex>``.
#: 사람이 쓴 문장이라 자유 서술이지만 식별자 표기는 이 한 형태이고, 매칭 실패는 "없음"이 아니라
#: ``lost_state`` 원문을 그대로 실어 사람이 읽게 한다(파싱 실패를 0 으로 강등하지 않는다).
_LOST_TRADE_ID_RE = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)\s*=\s*([0-9a-f]{12})(?![0-9a-f])")


# ══════════════════════════════════════════════════════════════════════════════════════
# A7 — 미장 지평 슬리브(DAY/SWING/CORE) 분리 측정 계약 (국장 A5 = stockbot/surface/dashboard/shadow_perf_reader.py)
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
# 생산자 = ``stockbot/execution/us_shadow_book.py`` 의 ENTRY_SNAPSHOT 발행부(feature_snapshot =
# plan_id·leg_index·sleeve_revision·llm_selection·entry_meta). ``sleeve_revision`` 은 **찍고**
# (W7 2026-09-05~ 값 = 그 전략 1건의 지평 지문 us-sleeve1-*), ``strategy_revision`` 은 안 찍는다 →
# 아래 revision_check 의 strategy_revision_stamped_n 은 구조적으로 0 이고, 그 결과가 시드축의
# geometry 게이트 부재다(:data:`_SEED_GEOMETRY_REVISION_NOTE`). 스탬프 없는 표본 수는
# coverage.revision_check 에 숫자로 실린다(0 으로 감추지 않는다).
_SLEEVE_REVISION_KEY = "sleeve_revision"
_STRATEGY_REVISION_KEY = "strategy_revision"

_SLEEVE_ATTRIBUTION_NOTE = (
    "슬리브 귀속 = EntrySnapshot.strategy_id(진입 시점 동결)를 US 시드 선언(stockbot/shared/strategy/"
    "us_catalog.py::seed_sleeve)에 대조한 값이다. 보유 중 값이 바뀔 여지가 없다 — 미장에는 국장의 "
    "보유 중 전략 승격 경로 자체가 없다(us_shadow_book 상태축 = initial_risk/"
    "tp1_locked/runner). 미등록 strategy_id 는 SWING 으로 추정하지 않고 UNKNOWN 으로 남긴다."
)

_SLEEVE_REVISION_GATE_NOTE = (
    "재귀속 감지 기준 = **그 전략 1건**의 지평 지문(us_catalog.strategy_sleeve_revision = "
    "{strategy_id: sleeve} 단일 항목 해시)이다. 두 가지가 아니다: ①시드 전 필드 해시"
    "(us_shadow_approval.strategy_revision)가 아니다 — 그것은 geometry 를 한 번만 조정해도 바뀌므로"
    "(DK-18 S4 에서 3종 전부 변경) 지평과 무관한 튜닝마다 과거 표본이 통째로 UNKNOWN 이 된다 "
    "②맵 **전체** 해시(US_SLEEVE_DECLARATION_REVISION)도 아니다 — 기존 시드의 지평을 하나도 바꾸지 "
    "않고 새 시드를 추가하기만 해도 회전해 같은 몰살이 난다(W7 2026-09-05 수리 전 실제 거동, S05 "
    "추가가 그 회전을 일으켰다). 아래 current 는 표시용 선언 좌표이고 게이트 값이 아니다. 구 형식"
    "(맵 전체) 스탬프는 현행 선언 전체와 일치할 때만 통과한다 — 그때만 그 사이 선언이 안 바뀌었음이 "
    "증명된다."
)

_SLEEVE_REVISION_UNSTAMPED_REASON = (
    "진입 스냅샷에 슬리브 revision 이 없다. 생산자(stockbot/execution/us_shadow_book.py 의 "
    "ENTRY_SNAPSHOT 발행부)는 **찍는다** — 스탬프가 없는 표본은 ①스탬프 도입 이전 원장이거나 "
    "②strategy_id 가 시드 레지스트리에 없어 지평 지문 자체가 성립하지 않는 표본(그 경우 이 행은 "
    "어차피 UNREGISTERED_STRATEGY_ID 로 UNKNOWN 이다). 전자는 **현재** 선언으로 귀속되며 그 사이 "
    "지평이 재선언됐다면 조용히 재귀속된다 — 검증 불가를 검증됨으로 올리지 않고 여기 센다."
)

# W7(2026-09-05) — CORE 행은 UNSUPPORTED 를 벗었다. 구 사유("미장에 코어 체결 장부가 없다")는
# 장부 신설로 소멸했고, 그 자리에 **실집계 + 표본 부족의 정직한 라벨**이 들어간다.
_CORE_STATUS_INSUFFICIENT = "INSUFFICIENT_SAMPLE"
_CORE_STATUS_UNREADABLE = "UNREADABLE"

_CORE_SOURCE_LABEL = (
    "us_core_fills.jsonl(저널 = SSOT) → us_core_book.json(파생 투영) · 마크·자본은 레인 영수증 "
    "us_core_status.json. 단타/스윙 원장(trade_events*.jsonl)과 **완전히 분리**된 장부이므로 이 "
    "행의 어떤 값도 DAY/SWING 행과 더하지 않는다(두 버킷은 자본도 회계도 분리)."
)

_CORE_N_CLOSED_LABEL = (
    "CORE 의 n_closed = **청산 leg 수**(스크린 탈락 = 전량 매도 1건)이지 DAY/SWING 의 왕복 트레이드 "
    "수와 같은 자가 아니다. 월 1회 리밸런스 버킷이라 표본이 자연히 희소하다 — 두 축의 n 을 나란히 "
    "놓고 크기를 비교하지 않는다."
)

_CORE_NO_FILLS_REASON = (
    "CORE 체결이 아직 0 건이다(장부는 있고 표본이 없다). 원인은 둘 중 하나이며 영수증"
    "(us_core_status.json)의 status·reason 이 어느 쪽인지 말한다: 레인 미가동(러너 정지·정규장 "
    "밖) 또는 첫 리밸런스 전(스크린 스냅샷·마크 결손으로 보류). 0 건을 '성과 0' 으로 읽지 않는다."
)

_CORE_SHORT_HISTORY_REASON = (
    "관측 개월수가 사전 등록 문턱(min_observation_months)에 못 미친다 — 값은 실제 원장 집계이지만 "
    "그 위에서 슬리브 존폐를 판정하지 않는다(문턱은 결과를 보기 전에 고정한 값이다)."
)

_CORE_PERIOD_RETURN_BASIS = (
    "REALIZED_PLUS_UNREALIZED — 실현(청산 leg 합) + 미실현(마크 평가 - 취득원가). 마크 없는 보유는 "
    "취득원가로 평가되므로 그 종목의 미실현은 0 이고(가격 날조 금지) 그 수는 unmarked_n 이 센다. "
    "비용(수수료·SEC fee·TAF)은 매수분이 취득원가에, 매도분이 실현손익에 이미 반영돼 있다(net)."
)

_CORE_TURNOVER_BLANK_REASON = (
    "회전율 분모(레인의 반사실 자본)를 영수증에서 읽지 못했다 — us_core_status.json 부재/손상이거나 "
    "params.equity_usd 결손이다. 분자(그 달 매수·매도 명목)는 원장에 있으나 분모를 화면에서 "
    "발명하면 자본의 SSOT 가 둘이 되므로 UNKNOWN 으로 둔다."
)

_CORE_N_GATE_NOT_APPLICABLE = (
    "min_closed(30 청산)는 R 축 슬리브의 문턱이다. CORE 는 월 1회 리밸런스라 이 문턱을 적용하면 "
    "구조적으로 영구 INSUFFICIENT 이고 판정 정보가 0 이다 — 사전 등록 계약이 CORE 축을 "
    "period_return·turnover 로 지정했으므로 이 행은 관측 개월수로만 게이트한다."
)

# 화면이 읽는 재생 스냅샷의 관측 스탬프. reader 는 원장을 **쓰지 않으므로**(read-only) 이 값은
# 저장되지 않고, 고정 문자열이라 같은 원장에 대해 payload 가 매 poll 마다 흔들리지 않는다.
_CORE_REPLAY_STAMP = "1970-01-01T00:00:00+00:00"

_CORE_R_BLANK_REASON = (
    "코어는 종목별 하드 스탑을 두지 않는 자본 버킷이라 1R 분모가 정의되지 않는다 — R 축 지표"
    "(avg_net_r·profit_factor·max_drawdown_r)는 코어에 존재하지 않는 값이라 0 으로 채우지 않는다."
)

_US_PROMOTED_AXIS_ABSENT_REASON = (
    "보유 중 전략 승격(단타→스윙) 축은 STR-3(2026-09-15 단타 폐기)으로 저장소 전역에서 삭제됐다 "
    "— 어휘·생산자·관리 판정이 모두 없다(us_shadow_runner 의 'promoted' 는 관심종목 등록 승격이라 "
    "다른 축이다). 0 은 '승격이 없었다'는 관측이므로 쓰지 않고, 축 부재는 None 으로 표기한다."
)

_SLEEVE_TURNOVER_BLANK_REASON = (
    "슬리브 회전율(= 그 달 매도·매수 notional / 월초 자본)은 미장에서 두 축이 모두 없다: ①분자의 "
    "진입·청산 fill 분해 SSOT 는 stockbot/portfolio/portfolio_rebalance.py::monthly_turnover_from_closed_trades "
    "(order-path — read-only 대시보드가 import 할 수 없다) ②분모의 자본 시계열은 stockbot/shared/execute/"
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
    "스냅샷에 실리지 않는다(생산자 stockbot/execution/us_shadow_book.py 의 feature_snapshot = plan_id·"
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


def _core_equity_usd(status: UsCoreStatus) -> float | None:
    """레인 영수증이 각인한 CORE 반사실 자본. 부재·비수치는 None(화면이 분모를 발명하지 않는다)."""
    payload = status.payload if isinstance(status.payload, dict) else {}
    params = payload.get("params")
    if not isinstance(params, dict):
        return None
    equity = _finite(params.get("equity_usd"))
    return equity if equity and equity > 0.0 else None


def _core_price_basis(n_holdings: int, unmarked: int) -> str | None:
    """보유 평가에 쓴 가격의 출처 라벨 — 국장 집중도 카드와 **같은 어휘**(MARK/COST/MIXED).

    화면이 "현재가 기준"이라 말할 수 있는지를 이 한 값이 판정한다: 마크가 하나도 없으면 COST,
    전부 있으면 MARK, 섞이면 MIXED 다. 보유가 없으면 라벨 자체가 성립하지 않아 None.
    """
    if n_holdings <= 0:
        return None
    if unmarked == 0:
        return "MARK"
    if unmarked >= n_holdings:
        return "COST"
    return "MIXED"


def _core_marks(status: UsCoreStatus) -> dict[str, float]:
    """영수증의 관측 마크 → ``{symbol: price_usd}``. 형식이 어긋난 행은 조용히 버리지 않고 **뺀다**.

    뺀 종목은 평가에서 취득원가 폴백을 타고 ``unmarked_n`` 에 잡히므로, 마크 결손이 "미실현 0"으로
    보이되 그 사실이 숫자로 남는다(없는 가격을 지어내지 않는다).
    """
    out: dict[str, float] = {}
    for symbol, entry in (status.marks or {}).items():
        if not isinstance(symbol, str) or not isinstance(entry, dict):
            continue
        price = _finite(entry.get("price_usd"))
        if price is not None and price > 0.0:
            out[symbol] = price
    return out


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
        # CORE 원장(``<ledger_dir>/<mode>/us_core_*``)은 경로 계약이 루트+mode 를 따로 받으므로
        # 파티션이 아니라 **루트**를 보관한다(경로 조립 SSOT = stockbot.shared.paths).
        self._ledger_root = Path(ledger_dir)
        self._state_dir = Path(state_dir)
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
                    and features.get("stage") in _ENTRY_DENY_STAGES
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
                    "stage": features.get("stage"),
                })
        rows.sort(key=lambda row: str(row.get("at_utc") or ""))
        by_reason: dict[str, int] = {}
        by_stage: dict[str, int] = {}
        for row in rows:
            reason = str(row.get("reason") or "unknown")
            by_reason[reason] = by_reason.get(reason, 0) + 1
            stage = str(row.get("stage") or "unknown")
            by_stage[stage] = by_stage.get(stage, 0) + 1
        status = "BROKEN" if errors else health.tracking_status
        return {
            "schema": _ENTRY_DENY_SCHEMA,
            "tracking_status": status,
            "total": len(rows),
            "by_reason": dict(sorted(by_reason.items())),
            "by_stage": dict(sorted(by_stage.items())),
            "recent": rows[-20:],
            "latest_at_utc": rows[-1].get("at_utc") if rows else None,
            "malformed": malformed,
            "write_failure_total": health.write_failure_total,
            "error": ", ".join(errors) if errors else None,
            "blank_reason": (
                "실제 limit touch가 보류 게이트나 체결 게이트로 막힌 기록이 없습니다."
                if not rows and not errors else None
            ),
        }

    # ------------------------------------------------------------------ public
    def state(self) -> dict[str, Any]:
        trades, net_by_tid = self._load()
        book, book_loaded = self._load_book()
        incidents = self._state_incidents()
        lost_to_crash = incidents["lost_to_crash"]
        # 유실 trade 는 표본에서 뺀다 — 크래시로 상태가 사라진 거래의 부분 청산만 남으면 그 거래는
        # "부분 익절만 하고 끝난 승자"로 집계된다(생존편향과 같은 방향의 오염).
        closed = [
            t for t in trades
            if t.status == TradeStatus.CLOSED
            and net_by_tid.get(t.entry.trade_id) is not None
            and t.entry.trade_id not in lost_to_crash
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
            "comparison": self._comparison_state(lost_to_crash),
            # 상태 원장 사고(정전 NUL 등) — 빈 book 을 "보유 없음"으로 읽지 않게 하는 사유 축.
            "state_incidents": incidents,
        }

    def _state_incidents(self) -> dict[str, Any]:
        """상태 원장 사고 영수증(``state_incident.v1``) 판독 — 유실을 **이름으로** 보인다.

        영수증이 없으면 빈 목록이 정상이다(사고가 없었다). 있으면 그 사고에서 유실된 trade_id 를
        :data:`LOST_TO_CRASH` 로 분류해 돌려준다 — 소비자는 그 trade 를 "영구 미종결 오픈"이나
        "없었던 거래"로 보지 않고 **유실**로 읽고, 성과 표본에서 뺀다(유실은 결과가 아니다).

        ``lost_state`` 는 사람이 쓴 서술이라 원문을 그대로 싣고, 식별자만 정규식으로 뽑는다.
        식별자를 하나도 못 뽑으면 그 사실을 ``unparsed`` 로 남긴다(0 으로 강등 금지).
        """
        receipts: list[dict[str, Any]] = []
        lost: dict[str, dict[str, Any]] = {}
        try:
            paths = sorted(self._state_dir.glob(_STATE_INCIDENT_GLOB))
        except OSError:
            return {"receipts": [], "lost_to_crash": {}, "error": "영수증 디렉토리를 읽지 못했습니다."}
        for path in paths:
            try:
                raw = json.loads(path.read_text(encoding="utf-8"))
            except (OSError, ValueError):
                receipts.append({"file": path.name, "error": "영수증을 문서로 읽지 못했습니다."})
                continue
            if not isinstance(raw, dict) or raw.get("schema_version") != _STATE_INCIDENT_SCHEMA:
                receipts.append({"file": path.name, "error": "영수증 스키마가 아닙니다."})
                continue
            lost_state = raw.get("lost_state")
            lost_state = lost_state if isinstance(lost_state, dict) else {}
            found: list[str] = []
            # 명시 배열이 있으면 그것이 권위(서술 정규식은 폴백) — 서술 속 우연한 12hex 가 실제 청산을
            # 표본에서 조용히 빼지 않게 한다(safety S3-D).
            explicit = raw.get("lost_trade_ids")
            if isinstance(explicit, list) and all(isinstance(t, str) for t in explicit):
                for trade_id in explicit:
                    lost[trade_id] = {
                        "trade_id": trade_id, "status": LOST_TO_CRASH, "scope": "explicit",
                        "label": "lost_trade_ids", "incident": raw.get("incident"),
                        "detected_at_utc": raw.get("detected_at_utc"),
                    }
                    found.append(trade_id)
                lost_state_items = []
            else:
                lost_state_items = list(lost_state.items())
            for scope, described in lost_state_items:
                for label, trade_id in _LOST_TRADE_ID_RE.findall(str(described)):
                    lost[trade_id] = {
                        "trade_id": trade_id,
                        "status": LOST_TO_CRASH,
                        "scope": str(scope),
                        "label": label,
                        "incident": raw.get("incident"),
                        "detected_at_utc": raw.get("detected_at_utc"),
                    }
                    found.append(trade_id)
            receipts.append({
                "file": path.name,
                "incident": raw.get("incident"),
                "detected_at_utc": raw.get("detected_at_utc"),
                "restored_as_empty": list(raw.get("restored_as_empty") or []),
                # 원문 보존 — 사람이 읽어야 하는 사실이고 요약하면 사유가 사라진다.
                "lost_state": {str(k): str(v) for k, v in lost_state.items()},
                "lost_trade_ids": found,
                "unparsed": (
                    "유실 서술에서 거래 식별자를 찾지 못했습니다(원문을 확인하십시오)."
                    if lost_state and not found else None
                ),
            })
        return {"receipts": receipts, "lost_to_crash": lost, "error": None}

    def _comparison_state(self, lost_to_crash: dict[str, dict[str, Any]]) -> dict[str, Any]:
        """비교군 arm 별 book 오픈 포지션(관측 전용). arm 디렉토리 부재 = 빈 dict(비교 미가동 정상).

        정전으로 유실된 arm 은 book 이 비어 있어 구 코드에서는 "보유 0" 으로만 보였다 — 그건
        "들고 있던 것이 없었다"와 구분되지 않는다. 영수증이 그 arm 의 유실을 말하면 그 사실을
        ``lost_to_crash`` 로 나란히 싣는다(빈 값에 사유를 붙이는 §3-O② 규율).
        """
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
            arm_lost = [
                row for row in lost_to_crash.values()
                if str(row.get("label") or "").lower() == arm_dir.name.lower()
            ]
            out[arm_dir.name.upper()] = {
                "execution_authority": "OBSERVATION_ONLY",
                "open_positions": self._open_rows(raw),
                "realized_net_usd_total": _finite(raw.get("realized_net_usd_total")),
                "lost_to_crash": arm_lost,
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

        판정 순서: ①strategy_id 부재 ②시드 미등록 ③스탬프가 있는데 **이 전략의 현행 지평 지문과
        다르면** 그 표본은 지금 선언으로 귀속할 수 없다(SLEEVE_REVISION_MISMATCH — 날조 대신
        UNKNOWN). 어느 경우도 DAY/SWING 으로 추정하지 않는다.

        W7(2026-09-05) 게이트 정정 — 구 코드는 **맵 전체** 지문(US_SLEEVE_DECLARATION_REVISION)과
        비교해서, 기존 시드의 지평을 하나도 바꾸지 않고 *새 시드를 추가*하기만 해도 과거 표본 전부가
        UNKNOWN 으로 격리됐다(축이 통째로 죽는 과잉 발화 — S05 추가가 실제로 그 회전을 일으켰다).
        비교 대상을 :func:`us_catalog.strategy_sleeve_revision`(그 전략 1건의 지문)으로 좁혀 게이트가
        "이 전략의 지평이 재선언됐나" 정확히 그 사건에만 반응한다.

        구 형식(맵 전체) 스탬프는 **현행 선언 전체와 일치할 때만** 통과시킨다: 그때는 선언 맵이 그
        표본 이후 한 번도 바뀌지 않았다는 뜻이라 귀속이 성립한다. 일치하지 않으면 그 표본만으로는
        "지평이 바뀐 것"과 "시드가 늘어난 것"을 구분할 수 없으므로 정직하게 UNKNOWN 이다.
        """
        strategy_id = t.entry.strategy_id
        if not strategy_id:
            return _UNKNOWN_SLEEVE, "MISSING_STRATEGY_ID"
        sleeve = seed_sleeve(strategy_id)
        if sleeve is None:
            return _UNKNOWN_SLEEVE, "UNREGISTERED_STRATEGY_ID"
        snapshot = t.entry.feature_snapshot
        stamped = snapshot.get(_SLEEVE_REVISION_KEY) if isinstance(snapshot, dict) else None
        if isinstance(stamped, str) and stamped and stamped not in (
            strategy_sleeve_revision(strategy_id), US_SLEEVE_DECLARATION_REVISION,
        ):
            return _UNKNOWN_SLEEVE, "SLEEVE_REVISION_MISMATCH"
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
        """CORE 행 — **실집계**(W7). 소스 = 형제 원장 ``us_core_fills.jsonl`` -> ``us_core_book.json``.

        W7(2026-09-05) 이전에는 UNSUPPORTED 였고 사유는 "미장에 코어 체결 장부가 없다"였다. 장부가
        생겼으므로 그 사유는 소멸했다 — 대신 **표본이 아직 없다**는 사실을 0 이 아니라
        ``INSUFFICIENT_SAMPLE`` 로 낸다(레인 미가동과 첫 리밸런스 전이 같은 라벨로 읽히지 않게
        ``blank_reason`` 이 어느 쪽인지 말한다).

        국장은 같은 자리를 UNSUPPORTED 로 두는데 그 사유는 "장부가 없다"가 아니라 **소유자가 다르다**
        는 것이다(KR core 회계는 dashboard/portfolio_reader.py 가 이미 소유 → 여기서 또 집계하면 같은
        값의 출처가 둘). 미장에는 그 소유자가 없어(US portfolio reader 부재 — 2026-09-05 확인) 이
        reader 가 유일한 소비 표면이므로, 여기서 집계하는 것이 이원화가 아니라 그 반대다.

        R 축(avg_net_r·profit_factor·max_drawdown_r)은 계속 None 이다 — CORE 에 스톱이 없어 1R 분모가
        **존재하지 않는** 값이지 미측정이 아니다(:data:`_CORE_R_BLANK_REASON`).
        """
        row: dict[str, Any] = {"sleeve": "CORE"}
        row.update(dict.fromkeys(self._kpis([], {}, None)))
        row["max_drawdown_r"] = None
        row["max_drawdown_label"] = _SLEEVE_MDD_LABEL
        row["promoted_n"] = None
        row["promoted_blank_reason"] = _US_PROMOTED_AXIS_ABSENT_REASON
        row["r_blank_reason"] = _CORE_R_BLANK_REASON
        row["unsupported_reason"] = None       # 키 뼈대 유지(형상 drift 금지) · 사유는 소멸했다
        row["source"] = _CORE_SOURCE_LABEL

        journal = load_us_core_fills(mode=self._mode, ledger_dir=self._ledger_root)
        book_read = load_us_core_book(mode=self._mode, ledger_dir=self._ledger_root)
        status = load_us_core_status(mode=self._mode, ledger_dir=self._ledger_root)

        # (1) 원장 손상은 "표본 0"과 절대 같은 라벨을 쓰지 않는다(fail-loud 표시).
        error = journal.error or (
            book_read.error if book_read.status == US_CORE_BOOK_UNREADABLE else None
        )
        if error is None and (journal.malformed or journal.mode_mismatch):
            error = (
                f"체결 저널에 판독 불가 줄이 있다(malformed={journal.malformed} "
                f"mode_mismatch={journal.mode_mismatch}) — 부분 집계로 성과를 말하지 않는다."
            )
        if error is not None:
            return self._core_unreadable_row(row, error)

        # (2) 재생의 권위는 저널이다. 스냅샷은 파생 투영이라 뒤처질 수 있다(append 직후 크래시).
        # 재생은 원장이 자기모순이면(보유 없는 매도 등) **fail-loud** 로 raise 한다 — 그 계약은 쓰기
        # 경로에 필요한 것이고, read-only 화면에서는 예외가 나가면 대시보드 전체가 500 이 된다.
        # 여기서만 잡아 그 행을 UNREADABLE 로 낸다(사유 보존 · 다른 카드는 계속 뜬다).
        fills = journal.fills
        try:
            book = (
                rebuild_us_core_book_from_fills(
                    fills, mode=self._mode, asof_utc=_CORE_REPLAY_STAMP,
                ) if fills else None
            )
            legs = us_core_realized_legs(fills, mode=self._mode)
        except UsCoreBookError as exc:
            return self._core_unreadable_row(row, f"CORE 원장 재생 실패: {exc}")
        marks = _core_marks(status)
        values, cost_basis, unmarked = us_core_holdings_value_usd(book, marks)
        holdings_value = round(math.fsum(values.values()), 2) if values else 0.0
        realized = book.realized_net_usd if book is not None else 0.0
        nets = [leg.realized_net_usd for leg in legs]
        wins = [x for x in nets if x > 0]
        losses = [x for x in nets if x < 0]
        win_loss = len(wins) + len(losses)
        months = sorted({leg.sell_trade_date[:7] for leg in legs})
        n_holdings = len(book.holdings) if book is not None else 0

        row["n_closed"] = len(legs)
        row["n_closed_label"] = _CORE_N_CLOSED_LABEL
        row["win_rate"] = round(len(wins) / win_loss, 4) if win_loss else None
        row["total_net_usd"] = round(math.fsum(nets), 2) if nets else 0.0
        row["realized_net_usd_total"] = round(realized, 2)
        row["realized_blank_reason"] = None      # CORE 원장은 이 슬리브 전용이라 분해가 성립한다
        row["avg_holding_min"] = None            # 분 단위는 월 단위 버킷에 의미 없는 자다
        row["avg_holding_days"] = (
            round(sum(leg.holding_days for leg in legs) / len(legs), 1) if legs else None
        )
        row["observation_months"] = len(months)
        row["first_exit_month"] = months[0] if months else None
        row["last_exit_month"] = months[-1] if months else None
        row["holdings"] = {
            "n": n_holdings,
            "symbols": [h.symbol for h in book.holdings] if book is not None else [],
            "market_value_usd": holdings_value,
            "cost_basis_usd": round(cost_basis, 2),
            "unmarked_n": unmarked,
            "marks_asof_utc": status.last_run_at_utc,
            "price_basis": _core_price_basis(n_holdings, unmarked),
        }
        row["period_return"] = self._core_period_return(
            realized=realized, holdings_value=holdings_value, cost_basis=cost_basis,
            unmarked=unmarked, status=status,
        )
        row["turnover"] = self._core_turnover(fills, months, status)
        row["decision_gate"] = self._core_decision_gate(len(months))
        if not fills:
            row["status"] = _CORE_STATUS_INSUFFICIENT
            row["blank_reason"] = _CORE_NO_FILLS_REASON
        elif len(months) < _SLEEVE_MIN_OBSERVATION_MONTHS:
            row["status"] = _CORE_STATUS_INSUFFICIENT
            row["blank_reason"] = _CORE_SHORT_HISTORY_REASON
        else:
            row["status"] = "MEASURED"
            row["blank_reason"] = None
        return row

    def _core_unreadable_row(self, row: dict[str, Any], error: str) -> dict[str, Any]:
        """CORE 행 UNREADABLE 형상 — 값 전건 None + 사유. "표본 0"과 절대 같은 라벨을 쓰지 않는다."""
        detail = error[:400]
        row["status"] = _CORE_STATUS_UNREADABLE
        row["blank_reason"] = detail
        row["observation_months"] = None
        row["first_exit_month"] = None
        row["last_exit_month"] = None
        row["holdings"] = None
        row["period_return"] = {
            "basis": _CORE_PERIOD_RETURN_BASIS, "realized_net_usd": None,
            "unrealized_net_usd": None, "total_net_usd": None, "cost_basis_usd": None,
            "on_cost_pct": None, "equity_usd": None, "on_equity_pct": None,
            "unmarked_n": None, "blank_reason": detail,
        }
        row["turnover"] = {
            "status": _CORE_STATUS_UNREADABLE, "bought_frac": None, "sold_frac": None,
            "year_month": None, "blank_reason": detail,
        }
        row["decision_gate"] = self._core_decision_gate(None)
        return row

    def _core_period_return(
        self, *, realized: float, holdings_value: float, cost_basis: float,
        unmarked: int, status: UsCoreStatus,
    ) -> dict[str, Any]:
        """CORE 의 1차 축 — 기간수익률(사전 등록 ``core_axis``). R 축이 없는 슬리브의 크기 자다.

        분모를 두 개 싣고 라벨로 구분한다: ``on_cost_pct`` 는 **실제로 투입된 취득원가** 대비이고,
        ``on_equity_pct`` 는 레인의 반사실 자본 대비다(미투입분 포함 = 희석된 수익률). 자본 값은
        레인 영수증이 각인한 것을 그대로 읽는다 — 영수증이 없으면 None 이다(자본을 화면에서
        발명하면 그 순간 분모의 SSOT 가 둘이 된다).
        """
        unrealized = holdings_value - cost_basis
        total = realized + unrealized
        equity = _core_equity_usd(status)
        return {
            "basis": _CORE_PERIOD_RETURN_BASIS,
            "realized_net_usd": round(realized, 2),
            "unrealized_net_usd": round(unrealized, 2),
            "total_net_usd": round(total, 2),
            "cost_basis_usd": round(cost_basis, 2),
            "on_cost_pct": round(total / cost_basis * 100.0, 4) if cost_basis > 0 else None,
            "equity_usd": equity,
            "on_equity_pct": round(total / equity * 100.0, 4) if equity else None,
            "unmarked_n": unmarked,
            "blank_reason": (
                None if (cost_basis > 0 or realized) else _CORE_NO_FILLS_REASON
            ),
        }

    def _core_turnover(
        self, fills: tuple[Any, ...], months: list[str], status: UsCoreStatus,
    ) -> dict[str, Any]:
        """CORE 회전율 — DAY/SWING 과 달리 **산출 가능**하다(전용 원장이 fill 을 분해해 갖는다).

        분자 = 그 달의 매수·매도 명목(``monthly_traded_notional_usd`` — 원장 SSOT), 분모 = 레인
        영수증이 각인한 반사실 자본. 자본을 못 읽으면 UNKNOWN 이다(0 이나 임의 분모로 채우지 않는다).
        """
        year_month = (
            status.last_run_date[:7] if status.last_run_date
            else (months[-1] if months else None)
        )
        equity = _core_equity_usd(status)
        if year_month is None or not equity:
            return {
                "status": "UNKNOWN", "bought_frac": None, "sold_frac": None,
                "year_month": year_month, "blank_reason": _CORE_TURNOVER_BLANK_REASON,
            }
        bought, sold = monthly_traded_notional_usd(fills, year_month=year_month)
        return {
            "status": "MEASURED",
            "bought_frac": round(bought / equity, 4),
            "sold_frac": round(sold / equity, 4),
            "year_month": year_month,
            "equity_usd": equity,
            "blank_reason": None,
        }

    def _core_decision_gate(self, observation_months: int | None) -> dict[str, Any]:
        """CORE 판정 게이트 — 문턱은 **사전 등록값 그대로**이고 적용 축만 다르다.

        ``min_closed``(30 청산)는 R 축 슬리브의 문턱이라 월 1회 리밸런스 버킷에는 적용되지 않는다:
        적용하면 CORE 는 구조적으로 영구 INSUFFICIENT 이고 그 판정은 정보가 0 이다. 사전 등록 계약이
        CORE 축을 ``period_return``·``turnover`` 로 지정했으므로(``decision_contract.core_axis``)
        여기서는 **관측 개월수**만 게이트하고, n 축은 적용 불가를 None + 사유로 정직하게 남긴다.
        """
        return {
            "min_closed": _SLEEVE_MIN_CLOSED,
            "min_observation_months": _SLEEVE_MIN_OBSERVATION_MONTHS,
            "meets_min_closed": None,
            "min_closed_blank_reason": _CORE_N_GATE_NOT_APPLICABLE,
            "meets_min_observation_months": (
                None if observation_months is None
                else observation_months >= _SLEEVE_MIN_OBSERVATION_MONTHS
            ),
            "verdict": (
                _CORE_STATUS_UNREADABLE if observation_months is None
                else "EVALUABLE" if observation_months >= _SLEEVE_MIN_OBSERVATION_MONTHS
                else "INSUFFICIENT"
            ),
        }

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
                # W7: 집계 가능 슬리브는 **원장 선언**(us_catalog.US_LEDGER_SLEEVES)에서 파생한다 —
                # 여기서 따로 나열하면 장부 신설·폐기가 화면 라벨에 반영되지 않는다(2026-09-05
                # 이전 하드코딩이 CORE 를 영구 unsupported 로 적고 있었다).
                "measured_sleeves": [s for s in _SLEEVE_ROW_ORDER if s in US_LEDGER_SLEEVES],
                "unsupported_sleeves": [
                    s for s in _SLEEVE_ROW_ORDER
                    if s != _UNKNOWN_SLEEVE and s not in US_LEDGER_SLEEVES
                ],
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
                    "CORE 는 R 축이 없어 지평 행들과 같은 자로 크기 비교하지 않는다 — 한 순위표에 "
                    "세우지 말고 CORE 는 기간수익률·회전율 축으로만 읽는다."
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
            # STR-19(KR 파리티): 원장에 각인된 청산 사유 코드/숫자를 문장·마커로(재계산·날조 0).
            # 구 원장(코드 미각인)은 전 필드 None → "사유 미각인"이 화면에 그대로 남는다.
            **describe_reason(o.reason_code, o.reason_facts),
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


__all__ = ["LOST_TO_CRASH", "UsShadowPerfReader"]
