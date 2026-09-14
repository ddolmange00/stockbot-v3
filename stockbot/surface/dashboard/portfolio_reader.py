"""KP-4.2/KP-3a 포트폴리오 운용 계기판 reader — 원장 직독(read-only·무네트워크·재계산 0).

소스는 파일 4개다(전부 읽기만 — 이 모듈은 아무것도 쓰지 않는다).

  · ``data/learning/equity_curve/<mode>.json`` — KP-2a producer(``trade.learn.measurement.equity_curve``)
    가 쌓는 일별 **시가평가 자본** 원장(basis=MARK_TO_MARKET_EQUITY). 파싱은 producer 의 로더
    (:func:`load_equity_curve`)를 그대로 쓴다 — 화면이 자기 규칙으로 다시 읽으면 같은 원장에서 두 진실이
    나온다(§7-8③ SSOT).
  · ``data/ledger/<mode>/shadow_book.json`` — 현재 보유. **원장 최신행에 종목별 분해
    (``position_weights``)가 없을 때만**(KP-2b 이전에 쓰인 구 행) producer 의 같은 함수쌍
    (:func:`read_shadow_book_equity` → :func:`build_equity_point`)으로 인메모리 산출한다. 새 산식을
    만들지 않는다 = 이원화 0.
  · ``data/ledger/<mode>/portfolio_targets.json`` + ``portfolio_events.jsonl`` — KP-2b 목표 원장.
    드리프트 4열(``목표% | 현재% | 드리프트 | 상태``)과 저널↔스냅샷 정합 센서의 입력.
  · ``data/state/portfolio_admission_jobs/*.json`` — KP-3b 편입/재목표/제거 요청 마커. **아직 적용되지 않은
    요청**(PENDING/RUNNING)과 **실패한 요청**(FAILED, 사유 포함)을 화면이 알아야 한다: 목표 표에
    안 보이는 이유가 "요청이 큐에 있다"인지 "요청이 거부됐다"인지를 구분하지 못하면 사용자는 버튼이
    먹통이라고 읽는다(§3-O ⑤ 숨김 금지). 이 reader 는 job 도 **읽기만** 한다 — 적용은 워커 소관.
  · ``data/ledger/<mode>/core_fills.jsonl`` + ``core_book.json`` + ``core_rebalance_status.json`` —
    KP-3d core(장기 적립) 체결 원장·보유 스냅샷·마지막 실행 영수증(노출 거버너·집행/스킵 사유·
    **계획 익절 체결** ``thesis_fills``). core 보유는 드리프트·집중도의 **분자에 합류**한다(같은
    종목이면 satellite 와 합산) — 두 원장을 따로 보여주면 같은 화면에서 종목 비중이 둘로 갈린다.
  · ``data/observe/core_screen/KR_<date>.json`` — SC-2 횡단면 스크린 스냅샷. KP-5c 리뷰 카드의
    **선별 맥락**(지금 이 종목이 스크린 몇 위인가 · 편입일 대비 올랐나 내렸나 · 스크린에서
    빠졌는가)이 여기서 나온다. 전 유니버스 2,400여 행이라 파일당 파싱이 ~80ms 이므로 **경로+mtime
    키로 파생 순위표만 캐시**한다(15초 폴링에서 같은 파일을 다시 파싱하지 않는다).
  · 표면 스냅샷(``surface_snapshot.v1``)의 ``positions.rows``·``performance`` — 보유행 메타(수량·단가·
    전략)와 book HWM(``peak_equity_krw``), 그리고 위 둘이 모두 불가할 때의 마지막 폴백. 스냅샷은
    ``snapshot_fn`` 으로 **주입**받는다: ``dashboard.surface_reader`` 를 import 하는 파일은
    ``dashboard/app.py`` 하나여야 한다
    (tests/unit/test_process_boundary.py::test_web_desk_reads_one_snapshot_through_a_single_reader_owner
    가 기계 강제 — StockChartReader 와 동형 규약). 구성 조언의 **선별 근거 축**도 이 한 스냅샷에서
    읽는다 — ``company_analysis.items[].context.screen.deep``(SC-3 2층 정본)과
    ``external_context_features``(외부 컨텍스트 신호층 · **부재가 정상**). 새 파일을 열지 않는다.

정직 규약(날조·강등 금지):

  · 원장 부재 = ``MISSING``(러너가 아직 한 줄도 안 썼다) · 손상 = ``BROKEN``. 어느 쪽도 0·빈 정상으로
    강등하지 않고 사유를 그대로 싣는다.
  · 표본이 :data:`MIN_MARK_TO_MARKET_DAYS` 일 미만이면 곡선을 숨기지 않고 "축적 중 N/5일"로 표기한다
    (임계 SSOT = 레이스 보드 승격 게이트 ``benchmark_race.MIN_MARK_TO_MARKET_DAYS`` — 같은 원장을
    두 화면이 다른 기준으로 판정하지 않게 상수를 import 한다).
  · 보유 분자의 출처는 3단 사다리이고 **어느 단을 썼는지 라벨로 관통 표기**한다
    (:data:`HOLDINGS_SOURCE_LEDGER_ROW` → :data:`HOLDINGS_SOURCE_BOOK` → :data:`HOLDINGS_SOURCE_SNAPSHOT`).
    표면 스냅샷과 원장의 기준시각이 달라 생기는 **보유가치 괴리**(``value_divergence_pct``)는 어느
    단을 쓰든 함께 싣는다(조용한 불일치 금지).
  · 현재가 마크가 없는 보유는 취득가로 평가하고 ``price_basis="COST"`` 로 각인한다 — producer 의
    ``last_seen→entry`` 폴백과 **같은 값**이며, 마크가 있는 척하지 않는다. 그 사다리·라벨의 단일
    구현은 계약 모듈(:func:`trade.shared.contracts.portfolio_ledger.position_row_market_value`)이고
    LLM 사실시트도 같은 함수를 부른다(DK-5 ⓑ — 화면과 LLM 이 같은 보유를 다른 크기로 보지 않는다).
  · 현금성 = ``equity - 보유평가액`` = 명목자본 + 실현 - 취득원가. 섀도우에는 브로커 예수금이 없으므로
    이것은 **미투입 명목자본**이지 계좌 잔고가 아니다(라벨로 관통 표기).
  · 목표 미설정(``MISSING``)은 정상 초기 상태이므로 드리프트 표를 숨기지 않고 "편입 대기"로 말한다.
    목표 원장 손상(``UNREADABLE``)은 사유를 그대로 싣고 빈 목표로 강등하지 않는다.

경계: 이 모듈은 **주문·제안·체결을 만들지 않는다**(리밸런스 제안 = KP-3c · 집행 = KP-3d 러너).
드리프트는 "무엇이 목표에서 얼마나 벗어났나"의 관측이고 그 다음 행동은 여기서 결정하지 않는다.
core 원장도 **읽기만** 한다 — 스냅샷이 저널보다 뒤처져 있으면 저널 재생값을 화면에 쓰되 파일에
저장하지 않는다(단일 writer = 러너의 집행기).

KP-5c 리뷰 카드의 수익률 표시에 대하여: 매도 입력 하드 차단
(``portfolio_ledger.FORBIDDEN_REMOVE_INPUTS``)이 금지하는 것은 **집행 입력**이지 표시가 아니다.
리뷰 카드는 사람이 "편입 근거가 아직 살아 있나"를 판단하는 자리라 취득 대비 수익률을 싣는다
(§운용 철학 재정의 — owner 가 성과를 본다). 기계 매도는 여전히 계획(``ExitThesis``)의 목표가
도달만 따르며, 이 payload 의 어떤 필드도 집행기의 입력이 아니다(집행기는 이 파일을 읽지 않는다).
"""
from __future__ import annotations

import math
import re
from collections.abc import Callable
from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.analysis.benchmark_race import MIN_MARK_TO_MARKET_DAYS
from stockbot.markets.kr.calendar.market_session import KST
from stockbot.portfolio.equity_curve import (
    BASIS_MARK_TO_MARKET_EQUITY,
    EquityPoint,
    build_equity_point,
    load_equity_curve,
    read_shadow_book_equity,
)
from stockbot.portfolio.portfolio_admission_jobs import (
    PortfolioAdmissionJobError,
    PortfolioAdmissionJobStatus,
    PortfolioAdmissionJobStore,
)
from stockbot.shared.contracts.core_book import (
    CORE_BOOK_MISSING,
    CORE_BOOK_UNREADABLE,
    CoreBook,
    CoreBookError,
    CoreFill,
    core_holdings_value_by_symbol,
    load_core_book,
    load_core_fills,
    merge_position_values,
    read_live_marks,
    rebuild_core_book_from_fills,
)
from stockbot.shared.contracts.core_screen import (
    CORE_SCREEN_PRESENT,
    FAMILY_MOMENTUM,
    FAMILY_QUALITY,
    FAMILY_VALUE,
    FLAG_ANNUALIZATION_TAIL,
    FLAG_CONSOLIDATED_SCALE,
    FLAG_STALE_FISCAL,
    FLAG_THIN_LIQUIDITY,
    core_screen_snapshot_files,
    read_core_screen_snapshot,
)
from stockbot.shared.contracts.market_brief import BriefSectionHealth
from stockbot.shared.contracts.portfolio_ledger import (
    ADMIT_REASONS,
    CONCENTRATED_NAME_FRAC,
    CONCENTRATED_TOTAL_CAP_FRAC,
    CORE_MIN_TOTAL_FRAC,
    DEFAULT_CORE_TARGET_WEIGHT_FRAC,
    DEFAULT_DRIFT_ABS_BAND_PP,
    DEFAULT_DRIFT_REL_BAND_FRAC,
    DEFAULT_EXIT_ACTION,
    DEFAULT_REVIEW_HORIZON_DAYS,
    DRIFT_BAND_EXCEEDED,
    DRIFT_IN_BAND,
    DRIFT_NOT_HELD,
    DRIFT_UNTARGETED,
    EXIT_ACTION_FULL_EXIT,
    EXIT_ACTION_TRIM_TO_HALF,
    EXIT_THESIS_ACTIONS,
    LEDGER_MISSING,
    LEDGER_UNREADABLE,
    MAX_THESIS_NOTE_CHARS,
    REASON_THESIS_TARGET_REACHED,
    REMOVE_REASONS,
    SINGLE_NAME_ENTRY_CAP_FRAC,
    SLEEVE_CAPITAL_BUCKET,
    TARGETS_RECONCILE_UNKNOWN,
    ExitThesis,
    PortfolioLedgerError,
    compute_drift,
    load_ledger_events,
    load_target_set,
    position_row_market_value,
    reconcile_targets_with_journal,
    sector_by_symbol,
)
from stockbot.shared.paths import (
    DATA_LEDGER_DIR,
    DATA_OBSERVE_DIR,
    DATA_STATE_DIR,
    core_rebalance_status_path,
    core_screen_snapshot_path,
    regime_plan_dir,
    shadow_book_path,
)
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state
from stockbot.surface.dashboard.position_narrative_reader import kr_narrative_coverage
from stockbot.surface.dashboard.regime_plan_reader import RegimePlanReader

PORTFOLIO_SCHEMA = "portfolio_dashboard.v1"

# 원장 판독 결과 코드 — 화면이 "왜 비었나"를 이 값으로 분기한다(빈 카드 소멸 금지).
STATUS_LIVE = "LIVE"          # 행이 1개 이상 — 계기판 렌더 가능
STATUS_MISSING = "MISSING"    # 파일 부재 = 첫 기록 전(정상 결손)
STATUS_BROKEN = "BROKEN"      # 손상/스키마 불일치 = 사문 유실 방지용 명시 오류

# 보유 분자 출처 라벨(3단 사다리). 어느 단을 썼는지 숨기면 화면의 비중이 무엇 기준인지 알 수 없다.
HOLDINGS_SOURCE_LEDGER_ROW = "EQUITY_LEDGER_ROW"   # 자본곡선 최신행의 종목별 분해(KP-2b 필드)
HOLDINGS_SOURCE_BOOK = "SHADOW_BOOK_INMEMORY"      # book 직독 + producer 함수로 즉석 산출
HOLDINGS_SOURCE_SNAPSHOT = "SURFACE_SNAPSHOT"      # 표면 export 보유행 재계산(마지막 폴백)

# core 원장 블록 상태(드리프트 블록과 같은 3분류 + 미가용).
CORE_STATUS_PRESENT = "PRESENT"
CORE_STATUS_MISSING = "MISSING"          # 아직 core 체결이 한 건도 없다(정상 초기)
CORE_STATUS_UNREADABLE = "UNREADABLE"
CORE_STATUS_UNAVAILABLE = "UNAVAILABLE"

# 화면에 싣는 최근 core 체결 수. 전량을 그리면 원장이 커질수록 payload 가 선형으로 부푼다.
CORE_RECENT_FILL_LIMIT = 20

# 드리프트 블록 상태 — 목표 원장 판독 결과를 그대로 투영하되, 목표는 있는데 **자본을 몰라**
# 비중을 낼 수 없는 경우를 따로 구분한다(0·빈 표로 강등 금지).
DRIFT_STATUS_PRESENT = "PRESENT"
DRIFT_STATUS_MISSING = "MISSING"
DRIFT_STATUS_UNREADABLE = "UNREADABLE"
DRIFT_STATUS_UNAVAILABLE = "UNAVAILABLE"

# 목표 목록·편입 job 블록 상태(드리프트 블록 어휘와 같은 3분류 + 미가용).
TARGETS_STATUS_PRESENT = DRIFT_STATUS_PRESENT
TARGETS_STATUS_MISSING = DRIFT_STATUS_MISSING
TARGETS_STATUS_UNREADABLE = DRIFT_STATUS_UNREADABLE
TARGETS_STATUS_UNAVAILABLE = DRIFT_STATUS_UNAVAILABLE

# ── KP-5c 리뷰 카드 어휘 ──────────────────────────────────────────────────────────────
# 리뷰 블록 상태는 목표 블록과 **같은 3분류 + 미가용**을 쓴다(목표 원장이 소스라 다른 어휘를 만들면
# 같은 결손을 두 카드가 다르게 말한다).
REVIEW_STATUS_PRESENT = TARGETS_STATUS_PRESENT
REVIEW_STATUS_MISSING = TARGETS_STATUS_MISSING
REVIEW_STATUS_UNREADABLE = TARGETS_STATUS_UNREADABLE
REVIEW_STATUS_UNAVAILABLE = TARGETS_STATUS_UNAVAILABLE

# 재평가 기한 판정 3분류. 기한이 없거나 편입일을 못 읽으면 **UNKNOWN** 이다 — 날짜를 지어내
# "아직 여유 있음"으로 위장하지 않는다.
REVIEW_DUE_ON_TIME = "ON_TIME"
REVIEW_DUE_OVERDUE = "OVERDUE"
REVIEW_DUE_UNKNOWN = "UNKNOWN"

# 선별 맥락(스크린 순위) 3분류. DROPPED = 최신 스크린 랭킹에 그 종목이 **없다**(제외 사유가 있으면
# 함께 싣는다) — owner 의 기회비용 축("다른 오르는 종목을 매수할 기회")이 여기서 읽힌다.
SCREEN_RANKED = "RANKED"
SCREEN_DROPPED = "DROPPED"
SCREEN_UNAVAILABLE = "UNAVAILABLE"

# 리뷰 카드가 보는 스크린 시장. 목표 원장이 KR·KRW 전용이므로(KP-2b 계약) 스크린도 KR 하나다 —
# US 축은 ``us_flow`` 별도 트랙 소관이라 여기서 섞지 않는다.
REVIEW_SCREEN_MARKET = "KR"

# ── DK-5 구성 제안(ADVISORY_ONLY) 어휘 ────────────────────────────────────────────────
# 상태 어휘는 위 블록들과 같은 3분류 + 미가용을 쓴다(같은 결손을 카드마다 다르게 말하지 않는다).
COMPOSITION_STATUS_PRESENT = DRIFT_STATUS_PRESENT
COMPOSITION_STATUS_MISSING = DRIFT_STATUS_MISSING
COMPOSITION_STATUS_UNAVAILABLE = DRIFT_STATUS_UNAVAILABLE

# 이 카드의 집행 권한. 문자열을 payload 가 소유해 화면이 자기 라벨을 지어내지 않게 한다 —
# 편입·비중 확정은 사람이 분석 화면 폼에서 하고, 이 블록의 어떤 필드도 집행기 입력이 아니다.
COMPOSITION_AUTHORITY = "ADVISORY_ONLY"

# 단일종목 캡 "근접" 판정 = 캡의 이 비율 이상. **표시 관례이지 계약 임계가 아니다**(계약이 아는
# 것은 캡 하나뿐) — 캡을 이미 넘은 것과 다가가는 것을 화면에서 나누기 위한 눈금이라 payload 에
# 값을 실어 화면이 자기 눈금을 만들지 않게 한다.
COMPOSITION_NEAR_CAP_FRAC_OF_CAP = 0.8

# 섹터 노출 관례선(%). **문헌 근거가 아니라 업계 관례다** — 2026-08-16 조사에서 20~25% 대역을
# 뒷받침하는 1차 측정 근거를 찾지 못했다. 그래서 위반 판정을 만들지 않고 참고선으로만 그리며,
# 라벨에 "관례 기준, 근거 아님"을 함께 싣는다(임계처럼 읽히면 안 되는 숫자다).
COMPOSITION_SECTOR_CONVENTION_PCT = (20.0, 25.0)

# 카드 행 상한(payload 선형 성장 방지). 총계·전체 건수는 상한과 무관하게 항상 싣는다.
COMPOSITION_MAX_SECTOR_ROWS = 8
COMPOSITION_MAX_DEVIATION_ROWS = 5
COMPOSITION_MAX_SCREEN_ROWS = 5

# ── 선별 근거(evidence) 어휘 ──────────────────────────────────────────────────────────
# "왜 이 후보인가"를 payload 가 **축과 값으로** 말하게 하는 자리다. 새 점수·새 가중을 만들지
# 않는다 — 이미 디스크에 있는 산출물(1층 스크린 percentile · 2층 DART 정본 · 섹터 색인 · 외부
# 컨텍스트 신호층)을 종목에 조인해 **그대로** 싣고, 순서·필터·캡만 그 위에 얹는다.
EVIDENCE_STATUS_PRESENT = "PRESENT"
EVIDENCE_STATUS_INSUFFICIENT = "INSUFFICIENT"   # 축이 하나도 안 붙었다(제외하지 않고 표기만)

# 축 id — 화면·테스트가 문자열을 지어내지 않도록 payload 가 소유한다.
EVIDENCE_AXIS_VALUE = "value_percentile"
EVIDENCE_AXIS_QUALITY = "quality_percentile"
EVIDENCE_AXIS_MOMENTUM = "momentum_percentile"
EVIDENCE_AXIS_DEEP_VALUE = "deep_value_percentile"
EVIDENCE_AXIS_DEEP_QUALITY = "deep_quality_percentile"
EVIDENCE_AXIS_SECTOR = "sector"
EVIDENCE_AXIS_EXTERNAL = "external_context"

# 축의 1차 출처 라벨. 같은 이름의 두 값(1층 근사 vs 2층 정본)을 **병기**하므로 어느 소스에서 온
# 값인지 행마다 각인한다(analysis_context 규약과 같은 정직 규칙 — 덮어쓰기 금지).
EVIDENCE_SOURCE_SCREEN_L1 = "CORE_SCREEN_L1"          # SC-2 산업내 percentile(1층)
EVIDENCE_SOURCE_SCREEN_L2 = "CORE_SCREEN_DEEP_L2"     # SC-3 DART 정본 재무(2층)
EVIDENCE_SOURCE_SECTOR_INDEX = "SURFACE_SECTOR_INDEX"  # 계약 색인(보유행·분석 identity)
EVIDENCE_SOURCE_SCREEN_SECTOR = "CORE_SCREEN_SECTOR"   # 스크린 행의 업종 마스터 값
EVIDENCE_SOURCE_EXTERNAL = "EXTERNAL_CONTEXT_FEATURES"

# 외부 컨텍스트 신호층(별도 트랙 생산자)이 표면에 싣는 섹션. **부재가 정상 케이스**다 — 생산자가
# 아직 안 돌았거나 그 트랙이 꺼져 있으면 이 축만 빠지고 나머지 축은 그대로 산출된다.
EXTERNAL_CONTEXT_SECTION = "external_context_features"
EXTERNAL_CONTEXT_SCHEMA = "external_context_features.v1"

# 제안 슬레이트 제약 — **순위·필터·캡만**이고 가중은 등가중 그대로다(새 가중 공식 금지).
#   · 섹터 캡 2 = "한 섹터가 제안의 과반을 먹지 않는다"의 최소 표현이다(슬레이트 상한 5 기준 40%).
#     이것은 **측정된 최적값이 아니라 표시 관례**이므로 payload 에 값과 그 사실을 함께 싣고,
#     캡에 걸린 후보는 버리지 않고 사유(:data:`SLATE_DEFER_SECTOR_CAP`)와 함께 보류로 남긴다.
#   · 슬레이트 상한은 기존 스크린 후보 칩 수(:data:`COMPOSITION_MAX_SCREEN_ROWS`)를 그대로 쓴다 —
#     현행 관례를 바꾸지 않는다(카드 한 줄 분량).
COMPOSITION_SLATE_SECTOR_CAP = 2
COMPOSITION_SLATE_MAX_NAMES = COMPOSITION_MAX_SCREEN_ROWS
# 슬레이트를 채우려 훑는 풀 상한. 캡에 걸리면 다음 후보로 내려가야 하므로 상한 없이 훑으면
# 2,400 행 전수를 매 요청마다 조인한다 — 슬레이트 5칸을 채우기에 충분한 깊이만 본다.
COMPOSITION_SLATE_SCAN_LIMIT = 50

# 보류 사유 코드(화면이 "왜 이 상위 후보가 칩에 없나"를 말할 수 있어야 한다).
SLATE_DEFER_SECTOR_CAP = "SECTOR_CAP"
SLATE_DEFER_MAX_NAMES = "MAX_NAMES"

# 근거 행(보유 축) 상한. 보유 수는 현실이 제한하지만 payload 는 상한을 갖는다(선형 성장 금지) —
# 잘린 사실은 ``truncated``·총계로 남는다.
COMPOSITION_MAX_EVIDENCE_ROWS = 12

# 스크린 행 태그 → 사람이 읽는 주의 문구. 어휘는 계약이 소유하고 여기서는 옮기기만 한다 —
# 새 태그가 생기면 라벨 없이 코드 그대로 노출된다(조용히 사라지지 않는다).
SCREEN_FLAG_LABELS: dict[str, str] = {
    FLAG_ANNUALIZATION_TAIL: "1분기 실적 연환산 꼬리(외삽 의심)",
    FLAG_CONSOLIDATED_SCALE: "연결매출·지주 스케일 의심",
    FLAG_STALE_FISCAL: "재무 기준일 노후",
    FLAG_THIN_LIQUIDITY: "거래대금 얇음",
}

# 스크린 순위 색인 캐시 상한(파일 수). 등재일 스냅샷은 2,400여 행·2MB 라 파싱이 ~80ms 이고 데스크는
# 15초마다 다시 읽는다 — 경로+mtime 이 같으면 파생 순위표를 재사용한다. 상한은 "최신 1건 + 편입일
# 몇 건"을 담을 정도면 충분하고, 넘치면 가장 먼저 넣은 것을 버린다(무한 성장 금지).
_SCREEN_INDEX_CACHE_MAX = 8

# 리뷰 행 1건에 싣는 계획 익절 체결 수 상한. 전량을 실으면 오래 굴린 종목의 payload 가 선형으로
# 부푼다 — 총 건수(``thesis_fill_count``)는 그대로 싣는다(잘린 사실이 숨지 않는다).
REVIEW_THESIS_FILL_LIMIT = 10

# ── DK-18 S7 A4/D3: 국면 플랜 슬리브 목표 vs 실보유 갭 ────────────────────────────────
# 국면 플랜(``stockbot.portfolio.regime_plan`` — A2)은 "어느 지평에 얼마"를 말하고 이 계기판은 "지금
# 실제로 얼마"를 안다. 두 값이 서로 다른 카드에 살아 있어 **갭이 아무 데도 없었다** — 여기서 한 표로
# 합친다. 목표는 플랜 파일을 그대로 읽고(재계산 0), 실보유는 이미 해소된 버킷 비중
# (:func:`_bucket_weights`)을 쓴다 — 새 분모·새 산식 0(§7-8③ 소스 이원화 금지).
SLEEVE_PLAN_SCHEMA = "portfolio_sleeve_plan.v1"

# 갭 표 행 순서(짧은 지평 → 긴 지평 → 현금). 앞 3개 어휘는 sleeve 축 SSOT 를 그대로 쓰고, 현금은
# 플레이북 배치의 네 번째 칸이다(sleeve 가 아니라 미투입 자본 — 라벨로 구분한다).
SLEEVE_PLAN_ROWS: tuple[str, ...] = ("DAY", "SWING", "CORE", "CASH")
SLEEVE_PLAN_CASH = "CASH"
SLEEVE_PLAN_LABELS: dict[str, str] = {
    "DAY": "단타", "SWING": "스윙", "CORE": "장투(코어)", "CASH": "현금",
}
# 어휘 드리프트 락: sleeve 축이 늘어나면 이 표가 새 슬리브를 조용히 누락한다(regime_plan.A2 ·
# portfolio_ledger.SLEEVE_CAPITAL_BUCKET 의 전수 커버 가드와 같은 관례 — 부분 커버는 fail-loud).
if set(SLEEVE_PLAN_ROWS) - {SLEEVE_PLAN_CASH} != set(SLEEVE_CAPITAL_BUCKET):
    raise RuntimeError(
        "슬리브 갭 표는 portfolio_ledger.SLEEVE_CAPITAL_BUCKET 의 sleeve 전수 + 현금 1칸을 전제한다: "
        f"표={sorted(SLEEVE_PLAN_ROWS)} · 계약={sorted(SLEEVE_CAPITAL_BUCKET)}"
    )

# 플랜 판독 상태 — "목표를 낼 수 있나" 하나로 요약한다. OK 가 아니면 갭 표는 **사유와 함께** 빈다
# (빈 표를 0% 목표로 강등하지 않는다). DEGRADED = 플랜 파일은 있으나 목표가 없다(국면 판정 결측 ·
# A2 이전 플랜) — 사유 문자열이 그 둘을 구분한다.
SLEEVE_PLAN_OK = "OK"
SLEEVE_PLAN_DEGRADED = "DEGRADED"
SLEEVE_PLAN_MISSING = "MISSING"
SLEEVE_PLAN_UNREADABLE = "UNREADABLE"

# 갭 부호. **밴드를 만들지 않는다** — 드리프트 밴드(5/25 룰)는 종목 축 계약이고 슬리브 축 밴드는
# 어느 계약에도 없다. 없는 임계를 화면이 지어내면 그것이 곧 두 번째 SSOT 다.
SLEEVE_GAP_UNDER = "UNDER"          # 목표 > 실보유(채워야 함)
SLEEVE_GAP_OVER = "OVER"            # 목표 < 실보유(과다)
SLEEVE_GAP_ON_TARGET = "ON_TARGET"

# 슬리브 미상 보유. **어느 슬리브 갭에도 합산하지 않는다** — 모르는 것을 DAY 로 접으면 관리 사다리
# 해석이 통째로 틀어지고(원칙 D), 목표 쪽에 얹으면 갭이 실제보다 작아 보인다.
SLEEVE_UNKNOWN = "UNKNOWN"
SLEEVE_UNKNOWN_FIELD_ABSENT = "SLEEVE_FIELD_ABSENT"          # 표면 행에 sleeve 키 자체가 없다(A3 이전)
SLEEVE_UNKNOWN_STYLE_MISSING = "STYLE_AT_ENTRY_MISSING"      # 원장에 진입 시점 style 이 없다
SLEEVE_UNKNOWN_UNRECOGNIZED = "UNRECOGNIZED_SLEEVE"          # 어휘 밖 값
SLEEVE_UNKNOWN_CORE_IN_SATELLITE = "CORE_LABEL_IN_SATELLITE_BOOK"  # satellite 장부에 CORE 라벨
SLEEVE_UNKNOWN_ROWS_ABSENT = "SURFACE_ROWS_ABSENT"           # 원장 satellite > 0 인데 표면 행 0건

# 실보유 슬리브 배분의 근거. satellite 총액은 자본 버킷(원장)이 소유하고, 그 안의 DAY/SWING 비율만
# 표면 보유행에서 온다 — 행 평가액을 그대로 쓰면 분모(자본)와 다른 시각의 합이 섞인다.
SLEEVE_MIX_BASIS = "SURFACE_POSITION_ROWS"

# 구축 국면. 보유가 하나도 없으면 갭 = 목표 전액이고 화면은 "벗어났다"가 아니라 "아직 구축 전"으로
# 읽어야 한다(같은 숫자, 다른 의미).
SLEEVE_PHASE_PRE_BUILD = "PRE_BUILD"
SLEEVE_PHASE_HELD = "HELD"

# ── D3 브리핑 문장(결정론·날조 3중 차단) ──────────────────────────────────────────────
# 규율 SSOT = ``stockbot/analysis/position_narrative.py``(D1). 그 모듈의 ``PositionFact`` 를 그대로
# import 하지 않는 이유는 **계약이 포지션 전용**이기 때문이다: ``SOURCE_ROOTS`` 화이트리스트에
# 국면 플랜·자본곡선 뿌리가 없고(있는 척 라벨을 바꾸면 그게 날조다), ``SECTION_ORDER`` 6섹션·
# ``market``/``position_id`` 필수 필드도 포트폴리오 축에는 없다. 그래서 **같은 규율의 최소 helper**
# 만 여기 둔다 — 값 없으면 fact 없음 · 문장은 fact.render() 만 끼움 · 조립 후 숫자 토큰 대조.
SLEEVE_NARRATIVE_SCHEMA = "sleeve_plan_narrative.v1"
SLEEVE_NARRATIVE_AUTHORITY = "ADVISORY_ONLY"
SLEEVE_NARRATIVE_NOTE = (
    "표시용 — 이 문장의 수치는 전부 인용한 원장 사실에서 나오며 집행 입력이 아닙니다."
)
#: fact ``source`` 뿌리 화이트리스트(실명만 — 어디서 온 값인지 문장 옆에 남는다).
SLEEVE_FACT_SOURCE_ROOTS: frozenset[str] = frozenset({
    "regime_plan",       # data/learning/regime_plan/regime_plan_<date>.json
    "equity_curve",      # data/learning/equity_curve/<mode>.json (버킷 비중의 분모·분자)
    "core_book",         # <partition>/core_book.json (core 평가액)
    "shadow_positions",  # 표면 파생 보유행(surface_export._shadow_position_view)
})
_SLEEVE_NUMBER_RE = re.compile(r"\d+(?:\.\d+)?")

# 서술 커버리지 2축(DK-18 S9-e 로 분자 배선 완료). 분자는 **포지션 서술 조립기가 낸 값**만 쓴다
# (``stockbot.surface.dashboard.position_narrative_reader.kr_narrative_coverage`` → ``PositionNarrative.coverage()``) —
# 여기서 "서술이 있다"를 다시 판정하면 같은 보유가 /api/position_narrative 와 이 카드에서 다르게
# 세어진다(§7-8③). 분모 0(보유 없음)은 0% 가 아니라 사유 문자열이다(원칙 D).
#: 분자별 (정의, 커버리지 payload 의 분자 키).
SLEEVE_NARRATIVE_METRICS: dict[str, dict[str, str]] = {
    "narrative_coverage": {
        "definition": (
            "VALID 섹션이 1개 이상인 국장 보유 포지션 수 ÷ 국장 보유 포지션 수"
        ),
        "numerator_key": "narrative_covered",
    },
    "entry_rationale_coverage": {
        "definition": (
            "ENTRY_RATIONALE 섹션이 VALID 인 국장 보유 포지션 수 ÷ 국장 보유 포지션 수"
        ),
        "numerator_key": "entry_rationale_covered",
    },
}

# ── KP-5d 시드 조언의 슬리브 축 ───────────────────────────────────────────────────────
# 충전 우선순위. **측정값이 아니라 운용 규율**이다: core 는 적립 사다리가 자동으로 소비하는 자리라
# 돈이 들어오면 먼저 그쪽으로 가고(장기 지평·종목별 스탑 없음), 스윙·단타는 진입 게이트가 후보를
# 고른 뒤에야 자본이 나가므로 예산만 확충한다.
SEED_SLEEVE_PRIORITY: dict[str, int] = {"CORE": 1, "SWING": 2, "DAY": 3}
SEED_SLEEVE_FILL_PATH: dict[str, str] = {
    "CORE": (
        "목표 원장 편입(portfolio_targets) → core 적립 사다리가 트랜치로 채웁니다."
    ),
    "SWING": (
        "예산 확충까지가 이 조언의 몫이고, 종목·수량 배정은 진입 게이트 소관입니다."
    ),
    "DAY": (
        "예산 확충까지가 이 조언의 몫이고, 종목·수량 배정은 진입 게이트 소관입니다."
    ),
}
# 배분 근거 = 슬리브 갭 금액(현금 슬리브 제외 — 충전은 그 자체로 현금을 늘리므로 현금 갭을 충전
# 대상으로 세면 같은 돈을 두 번 배분한다).
SEED_ALLOCATION_BASIS = "SLEEVE_GAP_KRW"
# 입출금 축은 이 원장에 **존재하지 않는다**(``_nav_bridge`` 가 같은 사실을 note 로 말한다). 월 적립
# 금액을 지어내지 않고 능력 부재로 남긴다 — 0 원으로 적으면 "적립을 안 했다"로 읽힌다.
SEED_DEPOSIT_AXIS: dict[str, Any] = {
    "health": BriefSectionHealth.UNSUPPORTED.value,
    "missing_capabilities": ["deposit_ledger_event"],
    "note": (
        "섀도우 원장에 입출금 사건 축이 없어 월 적립액을 원장으로 확정할 수 없습니다"
    ),
}

# 사유 코드 → 화면 라벨(표시 전용). **어휘 자체는 계약이 소유**하고 여기는 그것을 사람이 읽는 말로
# 옮기기만 한다 — 옵션 목록을 계약의 frozenset 에서 생성하므로(:func:`_reason_options`) 새 코드가
# 추가되면 라벨이 없어도 코드 그대로 노출된다(조용히 사라지지 않는다).
REASON_LABELS: dict[str, str] = {
    # 편입·증액(ADMIT_REASONS)
    "quality_composite": "퀄리티 종합",
    "value_composite": "밸류 종합",
    "momentum_intermediate": "중간 모멘텀(12-7)",
    "momentum_12_1": "모멘텀(12-1)",
    "low_asset_growth": "저자산성장",
    "dividend_tax_qualified": "배당 분리과세 적격",
    "core_accumulation": "코어 장기 모아가기",
    "satellite_tactical": "위성 전술 편입",
    # 제거·감축(REMOVE_REASONS)
    "fundamental_deterioration": "펀더멘털 훼손",
    "momentum_bottom_decile": "모멘텀 최하위 십분위",
    "cluster_cap_exceeded": "클러스터 한도 초과",
    "liquidity_degraded": "유동성 악화",
    "data_integrity": "데이터 무결성 결함",
    "thesis_invalidated": "투자 논거 무효화",
    "thesis_target_reached": "계획 목표가 도달(계획된 익절)",
    "tax_threshold_met": "세금 문턱 도달",
    # 양쪽 공통
    "owner_directive": "대표님 지시",
}

# 퇴출 계획의 도달 행동 라벨(표시 전용 — 어휘 SSOT 는 계약 :data:`EXIT_THESIS_ACTIONS`).
EXIT_ACTION_LABELS: dict[str, str] = {
    EXIT_ACTION_TRIM_TO_HALF: "절반 축소",
    EXIT_ACTION_FULL_EXIT: "전량 청산",
}

# 보유 as-of 의 정직 caveat. producer 의 ``mark_asof`` 는 **shadow_book.json 이 마지막으로 영속된
# 시각**이지 종목별 시세 관측 시각이 아니다(equity_curve 모듈 §mark_asof) — 즉 "관측은 이보다
# 오래되지 않았다"는 **상한**이다. 이 문구 없이 시각만 보이면 화면이 그것을 관측 시각으로 읽는다.
_MARK_ASOF_CAVEAT = (
    "보유 마크 기준시각 = shadow_book 영속 시각(개별 시세 관측 시각의 상한)입니다."
)

# 재목표(RETARGET) 입력 격자 — **화면 편의값이지 계약 임계가 아니다**. 계약이 강제하는 것은 상한
# (:data:`SINGLE_NAME_ENTRY_CAP_FRAC`)과 "0 초과"뿐이고, 그 사이를 0.5%p 단위로 끊는 것은 오타
# (0.004 를 0.04 로, 0.4% 를 4% 로)를 줄이려는 입력 UI 규칙이다. 기본 편입 비중은 여전히 4% 고정
# (동일가중 1/25)이며 재목표는 owner 재량 조정 경로다 — 기계가 자동으로 비중을 흔들지 않는다.
RETARGET_STEP_FRAC = 0.005
RETARGET_MIN_WEIGHT_FRAC = 0.005

# 편입/제거 요청이 이 시간을 넘겨 진행 중이면 "중단된 요청"으로 본다. 근거는 실측 소요가 아니라
# **구조**다: 워커 루프는 idle 1.5초 폴링이고 한 요청의 적용은 파일 read/write 몇 번이라 정상이면
# 초 단위로 끝난다. 10분은 그 정상 범위의 두 자릿수 배수라 "느린 것"과 "죽은 것"을 가른다.
# 임계를 넘겨도 job 을 자동으로 되돌리지 않는다 — 표시만 바꾸고 판단은 사람이 한다.
STALLED_JOB_AFTER_SECONDS = 600

# 기초자본 + 실현 + 미실현 = 자본 항등식 허용 오차(KRW). producer 가 소수 4자리로 반올림해 저장하므로
# 완전 일치가 아니라 근사 일치를 본다. 이 폭을 넘으면 원장이 자기모순이라는 뜻이라 화면에 각인한다.
_NAV_IDENTITY_TOLERANCE_KRW = 0.05

# 보유가치 괴리 경고 임계(%). 원장 행(러너 기록 시점)과 표면 스냅샷(export 시점)은 기준시각이 달라
# 소폭 차이는 정상이다. 이 폭을 넘으면 둘 중 하나가 stale 이라는 신호이므로 사유를 붙인다.
_VALUE_DIVERGENCE_WARN_PCT = 1.0


def _finite(value: Any) -> float | None:
    """유한 float 이면 그 값, 아니면 None(bool·비수치·NaN/inf 는 값이 아니다)."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    out = float(value)
    return out if math.isfinite(out) else None


def _round2(value: Any) -> float | None:
    """유한 float 을 소수 2자리로(아니면 None). percentile 표기 자릿수를 계약 ``to_dict`` 과 맞춘다."""
    number = _finite(value)
    return None if number is None else round(number, 2)


def _pct(numerator: float | None, denominator: float | None) -> float | None:
    """``numerator/denominator*100`` — 분모가 없거나 0 이면 None(0% 로 위장하지 않는다)."""
    if numerator is None or denominator is None or denominator == 0.0:
        return None
    return round(numerator / denominator * 100.0, 4)


def _snapshot_positions(
    snapshot: dict[str, Any],
) -> tuple[list[dict[str, Any]], dict[str, dict[str, Any]]]:
    """표면 스냅샷 ``positions.rows`` → (표시행 목록, 종목별 메타 색인).

    행 1건의 평가는 계약 모듈의 단일 구현
    (:func:`~trade.shared.contracts.portfolio_ledger.position_row_market_value`)이 한다 — 단가 사다리
    (마크→취득가)와 basis 라벨이 화면과 LLM 사실시트에서 갈라지면 같은 보유가 두 크기로 보인다
    (DK-5 ⓑ 2026-08-17 승격 · 구 로컬 ``_row_market_value``).

    표시행은 **거래 단위**(같은 종목이 sleeve 별로 여러 행일 수 있다)이고, 메타 색인은 **종목 단위**다 —
    원장·book 의 종목별 분해와 조인하려면 후자가 필요하다(포트폴리오 비중은 종목 단위, KP-2b 규약).
    같은 종목이 여러 행이면 수량은 합산하고, 단가는 마크가 있는 행을 우선한다(같은 종목의 시장가는
    하나이므로 값 충돌이 아니다). 전략은 중복 없이 이어 붙인다.

    슬리브 라벨(``sleeve``/``sleeve_source``)은 **행 단위 그대로 통과**시킨다 — 같은 종목을 단타와
    스윙이 나눠 들고 있을 수 있어 종목 단위 색인에 접으면 그 사실이 사라진다(슬리브 갭의 분자는
    행 단위다).
    """
    section = snapshot.get("positions")
    section = section if isinstance(section, dict) else {}
    raw_rows = section.get("rows")
    raw_rows = raw_rows if isinstance(raw_rows, list) else []
    rows: list[dict[str, Any]] = []
    for raw in raw_rows:
        if not isinstance(raw, dict):
            continue
        value, price, qty, basis = position_row_market_value(raw)
        rows.append({
            "symbol": raw.get("symbol"),
            "name": raw.get("name") or raw.get("symbol"),
            "quantity": qty,
            "price_krw": price,
            "price_basis": basis,
            "market_value_krw": value,
            "strategy_id": raw.get("strategy_id"),
            # A3 이 표면 행에 실은 진입 시점 지평 라벨. **여기서 만들지 않고 통과만 시킨다** —
            # 소유자는 ``surface_export._sleeve_of``(style_at_entry)이고, 키가 없는 구 스냅샷은
            # None 으로 남아 슬리브 갭 표에서 미상으로 격리된다(:func:`_sleeve_mix`).
            "sleeve": raw.get("sleeve"),
            "sleeve_source": raw.get("sleeve_source"),
        })
    meta: dict[str, dict[str, Any]] = {}
    for row in rows:
        symbol = row["symbol"]
        if not isinstance(symbol, str) or not symbol:
            continue
        entry = meta.setdefault(symbol, {
            "name": row["name"], "quantity": None, "price_krw": None,
            "price_basis": "UNKNOWN", "strategy_id": None,
        })
        if row["quantity"] is not None:
            entry["quantity"] = (entry["quantity"] or 0) + row["quantity"]
        if row["price_krw"] is not None and (
            entry["price_krw"] is None or (
                entry["price_basis"] != "MARK" and row["price_basis"] == "MARK"
            )
        ):
            entry["price_krw"], entry["price_basis"] = row["price_krw"], row["price_basis"]
        strategy = row["strategy_id"]
        if isinstance(strategy, str) and strategy:
            existing = entry["strategy_id"]
            if existing is None:
                entry["strategy_id"] = strategy
            elif strategy not in existing.split(", "):
                entry["strategy_id"] = f"{existing}, {strategy}"
    return rows, meta


def _book_meta(
    positions: tuple[tuple[str, float | None, float, int], ...],
) -> dict[str, dict[str, Any]]:
    """book 보유 목록 → 종목별 표시 메타(수량 합·평균단가·단가 basis).

    단가는 ``평가액 / 수량`` 이라 화면의 평가금액과 **구조적으로 일치**한다(같은 종목의 sleeve 별
    포지션이 취득가가 달라도 표시 단가와 금액이 어긋나지 않는다). basis 는 그 평가가 무엇에 근거했는지
    그대로 말한다: 전부 마크면 ``MARK`` · 전부 미관측이면 ``COST`` · 섞였으면 ``MIXED``
    (마크가 있는 척도, 없는 척도 하지 않는다).
    """
    grouped: dict[str, list[tuple[float | None, float, int]]] = {}
    for symbol, mark, entry, qty in positions:
        grouped.setdefault(symbol, []).append((mark, entry, qty))
    meta: dict[str, dict[str, Any]] = {}
    for symbol, items in grouped.items():
        qty_total = sum(qty for _mark, _entry, qty in items)
        value = math.fsum((mark if mark is not None else entry) * qty for mark, entry, qty in items)
        marked = sum(1 for mark, _entry, _qty in items if mark is not None)
        meta[symbol] = {
            "quantity": qty_total,
            "price_krw": round(value / qty_total, 4) if qty_total > 0 else None,
            "price_basis": (
                "MARK" if marked == len(items) else ("COST" if marked == 0 else "MIXED")
            ),
        }
    return meta


def _drift_summary(rows: tuple[Any, ...]) -> dict[str, Any]:
    """드리프트 행 → 카드 상단 요약. ``band_exceeded`` 는 status 가 아니라 **플래그**를 센다.

    계약(``DriftRow``)이 ``exceeds_band`` 를 status 와 독립으로 둔 이유가 여기서 살아난다: status 로만
    세면(``== BAND_EXCEEDED``) **목표는 있는데 한 주도 없는 최대 언더웨이트**(NOT_HELD)가 요약에서
    사라진다 — 적립 루프가 가장 먼저 사야 할 종목이 바로 그것이다.
    """
    return {
        "row_count": len(rows),
        "band_exceeded": sum(1 for r in rows if r.exceeds_band),
        "in_band": sum(1 for r in rows if r.status == DRIFT_IN_BAND),
        "not_held": sum(1 for r in rows if r.status == DRIFT_NOT_HELD),
        "untargeted": sum(1 for r in rows if r.status == DRIFT_UNTARGETED),
        "band_exceeded_held": sum(1 for r in rows if r.status == DRIFT_BAND_EXCEEDED),
        "target_weight_total_frac": round(math.fsum(r.target_frac for r in rows), 8),
        "current_weight_total_frac": round(math.fsum(r.current_frac for r in rows), 8),
    }


def _reason_options(codes: frozenset[str]) -> list[dict[str, str]]:
    """계약 어휘 → ``[{code, label}]``(코드 오름차순). 라벨이 없는 코드는 코드 그대로 노출한다."""
    return [{"code": code, "label": REASON_LABELS.get(code, code)} for code in sorted(codes)]


def _exit_action_options() -> list[dict[str, str]]:
    """도달 행동 선택지. 어휘는 계약이 소유하고 여기는 라벨만 붙인다(``_reason_options`` 동형)."""
    return [
        {"code": code, "label": EXIT_ACTION_LABELS.get(code, code)}
        for code in sorted(EXIT_THESIS_ACTIONS)
    ]


def _review_due_date(added_date: str | None, horizon_days: int | None) -> str | None:
    """편입일 + 재평가 기한(달력일) → 기한 만료일. **거래일이 아니라 달력일**이다(휴장 달력 없음).

    산출 불가(편입일 형식 이상·기한 없음)면 ``None`` — 날짜를 지어내지 않는다.
    """
    if not isinstance(added_date, str) or horizon_days is None:
        return None
    try:
        base = datetime.strptime(added_date, "%Y-%m-%d")
    except ValueError:
        return None
    return (base + timedelta(days=int(horizon_days))).strftime("%Y-%m-%d")


def _target_mark_price(
    symbol: str,
    marks: dict[str, float],
    snapshot_meta: dict[str, dict[str, Any]],
) -> tuple[float | None, str | None]:
    """목표·리뷰 카드가 쓰는 **현재가 사다리** — 신선한 라이브 마크 → 표면 스냅샷의 마크 행.

    취득가 폴백은 **쓰지 않는다**: 이 가격이 답하는 질문은 "목표가까지 얼마 남았나"이고 원가로
    계산한 거리는 그냥 틀린 답이다(core 카드는 평가액을 내야 해서 원가로라도 채우지만 여기는 아니다).
    두 카드가 각자 사다리를 만들면 같은 payload 안에서 서로 다른 현재가가 나오므로 함수는 하나다.
    """
    mark = marks.get(symbol)
    if mark is not None:
        return mark, "LIVE_MARK"
    meta = snapshot_meta.get(symbol) or {}
    if meta.get("price_basis") == "MARK":
        return _finite(meta.get("price_krw")), "SNAPSHOT_MARK"
    return None, None


def _calendar_date(value: str | None) -> date | None:
    """``YYYY-MM-DD`` → date. 형식이 아니면 None(날짜를 지어내지 않는다)."""
    if not isinstance(value, str):
        return None
    try:
        return datetime.strptime(value, "%Y-%m-%d").date()
    except ValueError:
        return None


def _review_due_state(due_date: str | None, *, today: date) -> dict[str, Any]:
    """재평가 기한 판정. 경과했으면 **며칠 지났는지**를 말한다(§KP ④ 재구성 분기의 알람).

    기한은 달력일이다(``_review_due_date`` 와 같은 규약 — 휴장 달력이 없다). 기한이 없거나 편입일을
    못 읽어 만료일이 없으면 :data:`REVIEW_DUE_UNKNOWN` 이고, 그것을 "여유 있음"으로 강등하지 않는다.
    """
    due = _calendar_date(due_date)
    if due is None:
        return {
            "status": REVIEW_DUE_UNKNOWN,
            "due_date": due_date,
            "overdue_days": None,
            "days_remaining": None,
            "note": (
                "재평가 기한이 계획에 없거나 편입일을 읽을 수 없어 기한을 낼 수 없습니다"
                "(날짜를 지어내지 않습니다)."
            ),
        }
    elapsed = (today - due).days
    if elapsed > 0:
        return {
            "status": REVIEW_DUE_OVERDUE,
            "due_date": due_date,
            "overdue_days": elapsed,
            "days_remaining": None,
            "note": (
                f"재평가 기한 경과 {elapsed}일 — 편입 논지가 아직 유효한지 다시 판단할 때입니다"
                "(기한 경과 자체는 매도 신호가 아니라 재평가 알람입니다)."
            ),
        }
    return {
        "status": REVIEW_DUE_ON_TIME,
        "due_date": due_date,
        "overdue_days": None,
        "days_remaining": -elapsed,
        "note": None,
    }


def _exit_thesis_payload(
    thesis: ExitThesis | None,
    *,
    added_date: str | None = None,
    price_krw: float | None = None,
    price_basis: str | None = None,
) -> dict[str, Any] | None:
    """퇴출 계획 → 화면 투영(+ 목표가까지 거리). 계획이 없으면 ``None``(호출자가 사유를 붙인다).

    거리(``distance_to_target_pct``)는 **신선한 마크가 있을 때만** 낸다: 취득가·stale 값으로 계산한
    "목표까지 12%" 는 숫자가 있다는 이유로 신뢰받지만 실제로는 옛 가격이다(§D 강등 금지). 마크가
    없으면 값 대신 ``distance_blank_reason`` 을 싣는다.

    ⚠️ 이 함수는 **도달 판정을 하지 않는다** — 거리가 0 이하라고 "익절 대상"이라 말하지 않는다.
    도달 판정·집행은 러너의 장중 집행기(``trade.infra.runtime.core_rebalance``)가 세션 안에서
    수행하고(KP-5b 배선 완료), 여기는 그 계획을 **관측 표시**할 뿐이다. 화면의 거리와 집행기의
    판정은 소스가 달라(화면 = 표면 스냅샷 폴백 허용 · 집행기 = 신선·세션내 마크만) 부호가 잠시
    어긋날 수 있다 — 그때 사실은 집행기 쪽이며 그 결과는 영수증(``core.rebalance``)에 남는다.
    """
    if thesis is None:
        return None
    distance: float | None = None
    reason: str | None = None
    if price_krw is not None and price_krw > 0.0:
        distance = round((thesis.target_price_krw - price_krw) / price_krw * 100.0, 4)
    else:
        reason = "현재가 마크가 없어 목표가까지 거리를 낼 수 없습니다(가격을 지어내지 않습니다)."
    return {
        "target_price_krw": thesis.target_price_krw,
        "target_action": thesis.target_action,
        "target_action_label": EXIT_ACTION_LABELS.get(
            thesis.target_action, thesis.target_action
        ),
        "thesis_note": thesis.thesis_note,
        "invalidation_note": thesis.invalidation_note,
        "review_horizon_days": thesis.review_horizon_days,
        "review_due_date": _review_due_date(added_date, thesis.review_horizon_days),
        "price_krw": price_krw,
        "price_basis": price_basis,
        "distance_to_target_pct": distance,
        "distance_blank_reason": reason,
    }


def _age_seconds(stamp: str | None, *, now: datetime) -> float | None:
    """ISO-8601 스탬프 → 지금까지의 경과 초(음수는 0 으로 접지 않고 그대로 — 시계 어긋남을 숨기지 않는다)."""
    if not isinstance(stamp, str) or not stamp:
        return None
    try:
        parsed = datetime.fromisoformat(stamp.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None:
        return None
    return round((now - parsed).total_seconds(), 3)


def _job_row(job: Any, *, now: datetime) -> dict[str, Any]:
    """편입/재목표/제거 job → 화면 행. 실패 사유(``detail``)를 자르거나 감추지 않는다.

    ``age_seconds``/``stalled`` 를 함께 싣는 이유(CR-4): 워커가 적용 도중 죽으면 job 은 ``RUNNING``
    으로 영원히 남고(자동 재시도 금지 — 중복 사건 방지), 화면이 그것을 "처리 중"으로만 보여주면
    그 종목의 편입/재목표/제거 버튼이 **영구히 봉쇄**된다. 나이를 실어 임계를 넘긴 요청을 "중단된 요청"
    으로 표시하고 버튼을 풀어준다. PENDING 이 오래 묵는 것은 **워커 미가동** 신호다.
    """
    reference = job.started_at if job.status.value == "RUNNING" else job.requested_at
    age = _age_seconds(reference, now=now)
    return {
        "request_id": job.request_id,
        "kind": job.kind.value,
        "symbol": job.symbol,
        "sleeve": job.sleeve,
        "status": job.status.value,
        "requested_at": job.requested_at,
        "started_at": job.started_at,
        "completed_at": job.completed_at,
        "reason_codes": list(job.reason_codes),
        "reason_labels": [REASON_LABELS.get(code, code) for code in job.reason_codes],
        "target_weight_frac": job.target_weight_frac,
        "analysis_revision": job.analysis_revision,
        # 대기 중인 요청이 어떤 계획을 들고 있는지 화면이 볼 수 있어야 한다 — 편입은 계획이 필수라
        # (KP-5a) 그 계획이 큐에만 있고 화면에 없으면 "무엇을 승인한 것인지"가 사라진다. 거리는
        # 아직 목표가 아니라 요청이므로 계산하지 않는다(편입 후 목표 표가 낸다).
        "exit_thesis": _exit_thesis_payload(job.exit_thesis),
        "applied_revision": job.applied_revision,
        "detail": job.detail,
        "actor": job.actor,
        "age_seconds": age,
        "stall_threshold_seconds": STALLED_JOB_AFTER_SECONDS,
        "stalled": bool(age is not None and age > STALLED_JOB_AFTER_SECONDS),
    }


def _curve_points(rows: tuple[EquityPoint, ...]) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """원장 행 → (곡선 포인트, 요약). 드로다운은 **그 시점까지의 고점** 대비(<=0·look-ahead 없음)."""
    points: list[dict[str, Any]] = []
    peak = None
    peak_date = None
    for row in rows:
        if peak is None or row.equity_krw > peak:
            peak, peak_date = row.equity_krw, row.date
        drawdown = None if not peak or peak <= 0.0 else round(
            (row.equity_krw - peak) / peak * 100.0, 4
        )
        points.append({
            "date": row.date,
            "equity_krw": row.equity_krw,
            "equity_base_krw": row.equity_base_krw,
            "return_pct": _pct(row.equity_krw - row.equity_base_krw, row.equity_base_krw),
            "drawdown_pct": drawdown,
            "realized_net_total_krw": row.realized_net_total_krw,
            "unrealized_pnl_krw": row.unrealized_pnl_krw,
            "open_positions_value_krw": row.open_positions_value_krw,
            "position_count": row.position_count,
            "intraday": row.intraday,
        })
    drawdowns = [p["drawdown_pct"] for p in points if p["drawdown_pct"] is not None]
    summary = {
        "n_days": len(points),
        "first_date": points[0]["date"] if points else None,
        "last_date": points[-1]["date"] if points else None,
        "curve_peak_equity_krw": peak,
        "curve_peak_date": peak_date,
        "max_drawdown_pct": min(drawdowns) if drawdowns else None,
        # 레이스 보드가 실현-누적 곡선을 시가평가 곡선으로 갈아타는 표본 하한과 같은 값(SSOT import).
        "min_days_for_full_basis": MIN_MARK_TO_MARKET_DAYS,
        "accumulating": len(points) < MIN_MARK_TO_MARKET_DAYS,
    }
    return points, summary


class _Holdings:
    """해소된 보유 분자 한 벌 — 값(종목별 평가액)·분모(자본)·출처·사유를 한 자리에 묶는다.

    드리프트와 집중도가 **같은 객체**를 소비한다: 두 카드가 서로 다른 사다리 단을 밟으면 같은
    화면에서 "비중 4.4%"와 "비중 0%"가 동시에 뜬다(§7-8③ 소스 이원화).

    ``meta`` = 그 소스가 **직접 아는** 종목별 표시값(수량·단가). book 단에서 채워진다 — 표면 export 가
    stale 해도 book 은 수량·마크를 들고 있으므로 화면의 수량·단가 칸을 비워둘 이유가 없다(빈칸을
    사유 없이 남기지 않는다). 비어 있으면 소비자가 스냅샷 메타로 폴백한다.

    ``asof``/``unmarked`` = **이 분자가 언제 기준인가**와 **그중 현재가를 못 본 보유가 몇 건인가**.
    드리프트 표의 "현재%" 는 목표(as-of = 목표 revision 시각)가 아니라 이 시각 기준이므로, 두 시각을
    구분해 싣지 않으면 화면이 "목표를 정한 시각"을 "보유를 관측한 시각"으로 읽는다(F10).
    """

    __slots__ = (
        "asof", "asof_caveat", "equity_krw", "meta", "reason", "source", "unmarked", "values",
    )

    def __init__(
        self,
        values: dict[str, float],
        equity_krw: float | None,
        source: str,
        reason: str | None = None,
        meta: dict[str, dict[str, Any]] | None = None,
        asof: str | None = None,
        asof_caveat: str | None = None,
        unmarked: int | None = None,
    ) -> None:
        self.values = values
        self.equity_krw = equity_krw
        self.source = source
        self.reason = reason
        self.meta = meta or {}
        self.asof = asof
        self.asof_caveat = asof_caveat
        self.unmarked = unmarked


class _CoreRead:
    """해소된 core 원장 한 벌(보유 스냅샷·체결 저널·판독 사유). **읽기 결과일 뿐 파일을 쓰지 않았다.**

    ``status`` 는 :data:`CORE_STATUS_PRESENT` 계열이고, ``note`` 는 "스냅샷이 저널보다 뒤처져 재생값을
    쓴다" 같은 **정직 사유**다(조용히 다른 값을 쓰지 않는다).
    """

    __slots__ = ("book", "error", "fills", "note", "status")

    def __init__(
        self,
        status: str,
        book: CoreBook | None = None,
        fills: tuple[CoreFill, ...] = (),
        note: str | None = None,
        error: str | None = None,
    ) -> None:
        self.status = status
        self.book = book
        self.fills = fills
        self.note = note
        self.error = error


class _ScreenFacts:
    """스크린 행 1건의 **선별 근거 축**(순위·점수 밖의 값). 구성 조언의 근거 필드가 이것을 읽는다.

    담는 것은 이미 스냅샷에 있는 값뿐이다 — family percentile 3축(밸류·퀄리티 대용·모멘텀),
    업종 라벨, percentile 기준(산업내/전시장)과 그때의 산업 표본 수, 그리고 **값이 있어도 의심할
    이유**(:data:`SCREEN_FLAG_LABELS`). 새 점수를 만들지 않는다.

    ``family_scores`` 는 0~100 percentile 이고 **z-score 도 기대수익률도 아니다**(계약 docstring) —
    필드 이름을 ``*_pctl`` 로 두는 이유다.
    """

    __slots__ = (
        "flags", "momentum_pctl", "name", "percentile_basis", "quality_pctl",
        "sector", "sector_code", "sector_group_size", "value_pctl",
    )

    def __init__(
        self,
        *,
        name: str,
        sector: str,
        sector_code: str,
        percentile_basis: str,
        sector_group_size: int,
        value_pctl: float | None,
        quality_pctl: float | None,
        momentum_pctl: float | None,
        flags: tuple[str, ...],
    ) -> None:
        self.name = name
        self.sector = sector
        self.sector_code = sector_code
        self.percentile_basis = percentile_basis
        self.sector_group_size = sector_group_size
        self.value_pctl = value_pctl
        self.quality_pctl = quality_pctl
        self.momentum_pctl = momentum_pctl
        self.flags = flags


class _ScreenIndex:
    """스크린 스냅샷 1건에서 뽑은 **파생 순위표 + 근거 축**(원본 행 객체는 버린다).

    ``ranks`` = 종목 → (순위, 복합점수). 스냅샷 계약이 "행은 복합점수 내림차순 정렬"을 검증하므로
    (:class:`~trade.shared.contracts.core_screen.CoreScreenSnapshot`) 순위는 행 순서 그대로다 —
    화면이 다시 정렬해 자기 순위를 만들지 않는다.

    ``facts`` = 종목 → :class:`_ScreenFacts`(선별 근거 축). 순위만 남기면 "왜 이 후보인가"를 말할
    수 없어 카드가 등수만 보여주게 된다 — 같은 파싱 1회에서 축까지 함께 뽑는다(파일 재판독 0).
    실측(2026-08-23 · 실 스냅샷 2,422행): ``ranks`` 290KB + ``facts`` 464KB(색인 전체 1.8MB) 이고
    캐시 상한이 :data:`_SCREEN_INDEX_CACHE_MAX` 파일이라 상주 상한도 그 배수로 묶인다.

    ``excluded`` = 랭킹에서 빠진 종목의 **사유**. "스크린 이탈"만 말하고 왜인지 못 말하면 화면이
    이탈을 성과 신호로 오독한다(유동성 결손과 순위 하락은 다른 사건이다).
    """

    __slots__ = ("error", "excluded", "facts", "ranks", "status", "total", "trading_date")

    def __init__(
        self,
        status: str,
        *,
        ranks: dict[str, tuple[int, float]] | None = None,
        facts: dict[str, _ScreenFacts] | None = None,
        excluded: dict[str, tuple[str, ...]] | None = None,
        total: int = 0,
        trading_date: str | None = None,
        error: str | None = None,
    ) -> None:
        self.status = status
        self.ranks = ranks or {}
        self.facts = facts or {}
        self.excluded = excluded or {}
        self.total = total
        self.trading_date = trading_date
        self.error = error


class PortfolioReader:
    """자본곡선·목표·shadow/core 원장 + 표면 보유행 → NAV·성분분해·드리프트·정합·집중도(무네트워크·무키)."""

    def __init__(
        self,
        curve_path: str | Path,
        *,
        snapshot_fn: Callable[[], dict[str, Any]],
        mode: str = "counterfactual",
        ledger_dir: str | Path | None = None,
        state_dir: str | Path | None = None,
        observe_dir: str | Path | None = None,
        plan_dir: str | Path | None = None,
    ) -> None:
        self._path = Path(curve_path)
        self._snapshot = snapshot_fn
        self._mode = mode
        # ``ledger_dir`` = data/ledger 계층 루트(파티션 상위). 미지정 = paths SSOT 기본 —
        # ``load_target_set``/``load_ledger_events`` 의 규약과 같은 자리에서 같은 기본값을 쓴다.
        self._ledger_dir = ledger_dir
        # KP-3b 편입/재목표/제거 요청 마커는 state 계층에 산다(원장과 다른 계층 — 요청 ≠ 사실).
        self._state_dir = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
        self._book_path = shadow_book_path(
            Path(ledger_dir if ledger_dir is not None else DATA_LEDGER_DIR) / mode
        )
        # KP-3d core 원장은 목표 원장과 같은 파티션에 있다(경로 해석은 계약 판독기가 소유).
        self._core_status_path = core_rebalance_status_path(self._ledger_dir, mode=mode)
        # KP-5c 리뷰 카드의 선별 맥락 소스(SC-2 스크린 스냅샷). 원장이 아니라 관측 계층이라 경로가
        # 다르다 — CoreScreenReader 와 **같은 디렉토리**를 봐야 두 화면의 순위가 갈리지 않는다.
        self._observe_dir = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
        # 경로 → (mtime_ns, 파생 순위표). 파일이 바뀌면 자동 무효화된다(내용 해시 불필요 — 스냅샷은
        # atomic write 라 mtime 이 바뀌지 않는 내용 변경이 없다).
        self._screen_cache: dict[str, tuple[int, _ScreenIndex]] = {}
        # DK-18 S7 A4: 국면 플랜 디렉토리. 미지정이면 **자본곡선 경로에서 계층 루트를 되짚는다** —
        # 원장 경로 계약이 ``<learning>/equity_curve/<mode>.json``(``paths.equity_curve_path``)이므로
        # 상위 두 단계가 곧 learning 루트이고, 그 아래 ``regime_plan/`` 이 플랜 자리다
        # (``paths.regime_plan_dir``). 앱은 두 경로를 같은 ``resolve_learning_dir`` 로 풀기 때문에
        # 프로덕션에서 이 파생은 ``/api/regime_plan`` 이 읽는 디렉토리와 **같은 곳**을 가리킨다.
        self._regime_plan_dir = (
            Path(plan_dir) if plan_dir is not None else regime_plan_dir(self._path.parent.parent)
        )

    # ------------------------------------------------------------------ public
    def state(self) -> dict[str, Any]:
        """계기판 payload. 원장이 없거나 깨져도 같은 키 뼈대를 유지한다(§6 형상 drift 가드)."""
        snapshot = self._read_snapshot()
        ledger = load_equity_curve(self._path)
        if ledger.error is not None:
            return self._payload(
                status=STATUS_BROKEN, snapshot=snapshot, error=ledger.error,
                blank_reason=None, malformed=ledger.malformed,
            )
        if not ledger.rows:
            return self._payload(
                status=STATUS_MISSING, snapshot=snapshot, error=None, malformed=ledger.malformed,
                blank_reason=(
                    "일별 시가평가 자본곡선 원장이 아직 없습니다 — 러너가 한 줄도 기록하지 않은 "
                    "상태입니다(첫 기록 전)."
                ),
            )
        return self._payload(
            status=STATUS_LIVE, snapshot=snapshot, error=None, blank_reason=None,
            malformed=ledger.malformed, rows=ledger.rows,
        )

    # ------------------------------------------------------------------ internals
    def _read_regime_plan(self) -> dict[str, Any]:
        """국면 플랜 판독 — ``/api/regime_plan`` 과 **같은 리더**를 부른다(두 화면 두 진실 금지).

        리더가 MISSING/UNREADABLE 을 스스로 판정하므로 여기서 파일을 다시 열지 않는다. 리더가 예상
        밖 IO 로 죽어도 계기판은 500 이 되면 안 되므로 사유로 흡수한다(빈 정상 위장이 아니라 UNREADABLE).
        """
        try:
            return RegimePlanReader(self._regime_plan_dir).state()
        except (OSError, ValueError) as exc:      # pragma: no cover - 리더가 이미 흡수한다
            return {
                "available": False, "status": SLEEVE_PLAN_UNREADABLE, "plan": None,
                "blank_reason": f"국면 플랜 판독 실패({type(exc).__name__}).",
            }

    def _read_snapshot(self) -> dict[str, Any]:
        """표면 스냅샷 1회 읽기. reader 자체가 fail-soft 지만 주입 함수의 IO 실패까지 흡수한다."""
        try:
            snapshot = self._snapshot()
        except (OSError, ValueError):
            return {}
        return snapshot if isinstance(snapshot, dict) else {}

    def _payload(
        self,
        *,
        status: str,
        snapshot: dict[str, Any],
        error: str | None,
        blank_reason: str | None,
        malformed: int,
        rows: tuple[EquityPoint, ...] = (),
    ) -> dict[str, Any]:
        latest = rows[-1] if rows else None
        points, curve_summary = _curve_points(rows)
        performance = snapshot.get("performance")
        performance = performance if isinstance(performance, dict) else {}
        book_peak = _finite(performance.get("peak_equity_krw"))
        snapshot_rows, snapshot_meta = _snapshot_positions(snapshot)
        positions_section = snapshot.get("positions")
        positions_section = positions_section if isinstance(positions_section, dict) else {}
        snapshot_asof = positions_section.get("as_of") or snapshot.get("generated_at_utc")
        core = self._read_core()
        # 라이브 마크는 **한 번만** 읽는다: core 카드와 목표 표가 각자 읽으면 같은 payload 안의 두
        # 카드가 다른 시각의 가격을 쓰게 된다(§7-8③ 소스 이원화 — 같은 화면 두 진실).
        marks = self._core_marks()
        holdings = self._holdings(latest, snapshot_rows, snapshot_asof, core)
        targets_read, event_log, ledger_error = self._read_target_ledger()
        # 드리프트가 실을 괴리 진단은 집중도 카드와 **같은 계산**이어야 한다(정직성 등급 통일 — F11).
        ledger_open_value = latest.open_positions_value_krw if latest is not None else None
        snapshot_total = round(
            math.fsum(row["market_value_krw"] or 0.0 for row in snapshot_rows), 2
        )
        divergence = _pct(
            (snapshot_total - ledger_open_value) if ledger_open_value is not None else None,
            ledger_open_value,
        )
        # core 카드를 **먼저** 만들어 리뷰 카드가 그 행을 그대로 소비한다: 같은 종목의 평가액·현재가
        # basis 를 두 카드가 따로 계산하면 "core 카드는 마크, 리뷰 카드는 취득가" 같은 어긋남이 난다.
        core_block = self._core_block(core, latest, snapshot_meta, marks)
        drift_block = self._drift(
            targets_read, holdings, snapshot_meta, ledger_error,
            value_divergence_pct=divergence,
        )
        # 스크린 순위도 마크와 같은 규약으로 **한 번만** 읽는다 — 리뷰 카드와 구성 조언 카드가 각자
        # 읽으면 같은 payload 안의 두 카드가 다른 거래일 스냅샷을 인용할 수 있다(§7-8③).
        latest_screen = self._latest_screen_index()
        targets_block = self._targets(targets_read, snapshot_meta, ledger_error, marks)
        # DK-18 S7 A4: 자본 버킷을 **먼저** 만들어 슬리브 갭 표가 그 분모·값을 그대로 소비한다
        # (버킷과 갭 표가 각자 자본을 해소하면 같은 화면에 두 분모가 생긴다).
        buckets_block = _bucket_weights(latest, core)
        sleeve_plan_block = _sleeve_plan(self._read_regime_plan(), buckets_block, snapshot_rows)
        concentration_block = self._concentration(
            snapshot, latest, holdings, snapshot_rows, snapshot_meta,
        )
        review_block = self._review(
            targets_read, core_block, core, marks, snapshot_meta, ledger_error,
            latest_screen, now=datetime.now(UTC),
        )
        # DK-18 S9-e: 서술 커버리지 분자. **리뷰 블록을 먼저 만들고 그 행을 그대로 넘긴다** —
        # 서술 판독기(PositionNarrativeReader)는 리뷰를 콜백으로 되받으므로 여기서 그 판독기를
        # 부르면 portfolio.state() ↔ 서술 판독기가 서로를 부르는 무한 재귀가 된다(app.py 배선).
        # 그래서 같은 조립 경로(append_narrative_row)를 **인자 주입 형태로** 재사용한다.
        sleeve_plan_block["narrative_health"] = _sleeve_narrative_health(
            sleeve_plan_block["actual_basis"]["position_count"],
            kr_narrative_coverage(snapshot, _review_index(review_block)),
        )
        return {
            "schema": PORTFOLIO_SCHEMA,
            "mode": latest.mode if latest is not None and latest.mode else self._mode,
            "basis": BASIS_MARK_TO_MARKET_EQUITY,
            "status": status,
            "available": status == STATUS_LIVE,
            "blank_reason": blank_reason,
            "error": error,
            "malformed_rows": malformed,
            "source_file": self._path.name,
            "nav": self._nav(latest, book_peak, curve_summary),
            "curve": {
                "points": points,
                **curve_summary,
                "blank_reason": (
                    None if points else (blank_reason or error or "자본곡선 표본 0일.")
                ),
            },
            "nav_bridge": _nav_bridge(latest),
            "targets": targets_block,
            "pending_jobs": self._admission_jobs(),
            "drift": drift_block,
            "targets_reconcile": self._targets_reconcile(targets_read, event_log, ledger_error),
            "concentration": concentration_block,
            # DK-5 구성 조언(ADVISORY_ONLY) — 집중도·목표 블록이 이미 해소한 값만 소비한다
            # (새 원장 판독 0 · 같은 화면 두 분모 금지).
            "composition_advice": _composition_advice(
                concentration_block, targets_block, snapshot, latest_screen,
            ),
            "core": core_block,
            # KP-5c 편입 근거 대비 성과 리뷰 · KP-5d 시드 충전 조언. 둘 다 위 블록이 이미 해소한
            # 값만 소비한다(스크린 순위는 위에서 한 번 읽어 주입 — 신규 네트워크 호출 0).
            "review": review_block,
            "seed_advice": _seed_advice(
                drift_block, holdings, core_block, sleeve_plan_block,
            ),
            "buckets": buckets_block,
            # DK-18 S7 A4/D3: 국면 플랜 슬리브 목표 vs 실보유 갭 + 구축 계획 브리핑 문장.
            "sleeve_plan": sleeve_plan_block,
            "snapshot": {
                "data_status": snapshot.get("data_status"),
                "generated_at_utc": snapshot.get("generated_at_utc"),
                "performance_as_of": performance.get("as_of"),
                "book_peak_equity_krw": book_peak,
                "book_source": performance.get("book_source"),
            },
        }

    # ------------------------------------------------------- core 원장 판독 (KP-3d · 읽기만)
    def _read_core(self) -> _CoreRead:
        """core 보유 스냅샷 + 체결 저널 + 마지막 실행 영수증. **파일을 쓰지 않는다** · never raises.

        스냅샷이 저널보다 뒤처져 있으면(= 러너가 체결 append 직후 죽은 부분 커밋) 저널을 재생한 값을
        화면에 쓰되 **저장하지 않는다** — 저장은 단일 writer(러너 집행기)의 몫이고, 화면이 그 자리를
        침범하면 두 writer 가 된다(KP-3b 워커 단일 writer 규율과 같은 이유).
        """
        try:
            snapshot = load_core_book(mode=self._mode, ledger_dir=self._ledger_dir)
            journal = load_core_fills(mode=self._mode, ledger_dir=self._ledger_dir)
        except (CoreBookError, OSError, ValueError) as exc:
            reason = f"core 원장 판독 불가({type(exc).__name__}): {exc}"
            return _CoreRead(status=CORE_STATUS_UNAVAILABLE, error=reason)
        if snapshot.status == CORE_BOOK_UNREADABLE:
            return _CoreRead(status=CORE_STATUS_UNREADABLE, error=snapshot.error)

        book = snapshot.book
        note: str | None = None
        if not journal.trustworthy:
            # 🔴 crash-tail·타 파티션 혼입은 **UNREADABLE** 이다 — 스냅샷이 없을 때 이것을 MISSING
            # ("체결 없음")으로 내면 화면이 "아직 안 샀다"고 말하는데 실제로는 원장을 못 읽은 것이다.
            reason = (
                journal.error
                or f"core 체결 저널에 판독 불가 줄 {journal.malformed}건·다른 파티션 체결 "
                   f"{journal.mode_mismatch}건이 있습니다(수리 전까지 집행·재생 보류)."
            )
            if book is None:
                return _CoreRead(
                    status=CORE_STATUS_UNREADABLE, fills=journal.fills, error=reason
                )
            note = f"{reason} 스냅샷 값을 그대로 표시합니다."
        elif book is not None and book.fill_count > len(journal.fills):
            # 역방향 불일치 = 저널 유실 의심(append-only 원장은 줄어들 수 없다). 집행기가
            # fail-closed 로 멈추는 상태이므로 화면도 그 사실을 말해야 한다.
            return _CoreRead(
                status=CORE_STATUS_UNREADABLE, book=book, fills=journal.fills,
                error=(
                    f"core 보유 스냅샷의 기록 수({book.fill_count})가 체결 저널({len(journal.fills)})"
                    "보다 큽니다 — **저널 유실 의심**(append-only 원장은 줄어들 수 없습니다). "
                    "집행은 수리 전까지 멈춰 있습니다."
                ),
            )
        elif journal.fills and (book is None or book.fill_count < len(journal.fills)):
            try:
                book = rebuild_core_book_from_fills(journal.fills, mode=self._mode)
                note = (
                    "core 보유 스냅샷이 체결 저널보다 뒤처져 저널 재생값을 표시합니다 "
                    "(저장은 러너 집행기 소관 — 화면은 원장에 쓰지 않습니다)."
                )
            except CoreBookError as exc:
                return _CoreRead(
                    status=CORE_STATUS_UNREADABLE,
                    error=f"core 체결 저널 재생 실패({exc}) — 보유를 확정할 수 없습니다.",
                    fills=journal.fills,
                )
        if book is None or (not book.holdings and not journal.fills):
            return _CoreRead(
                status=CORE_STATUS_MISSING if snapshot.status == CORE_BOOK_MISSING
                else CORE_STATUS_PRESENT,
                book=book,
                fills=journal.fills,
                note=note,
            )
        return _CoreRead(
            status=CORE_STATUS_PRESENT, book=book, fills=journal.fills, note=note
        )

    def _core_marks(self) -> dict[str, float]:
        """core **몫** 평가에 쓸 신선한 라이브 마크만(나이 판정 SSOT = 계약 판독기).

        stale 마크를 그대로 쓰면 화면이 오래된 가격을 현재가로 표시한다 — 그때는 취득가 폴백이
        정직하고(``price_basis="COST"``), 그 사실이 ``core_unmarked`` 계수로 남는다.

        ⚠️ 같은 종목의 **satellite 몫**은 여전히 book 의 ``last_seen_price`` 로 평가된다(producer 의
        ``_core_mark_source`` 와 같은 한계) — 두 몫이 서로 다른 시각의 가격을 쓸 수 있고, 그 사실은
        집중도 카드의 ``price_basis`` 라벨(MARK/COST/MIXED)이 그대로 드러낸다.
        """
        try:
            marks = read_live_marks(self._state_dir, now=datetime.now(UTC))
        except (OSError, ValueError):
            return {}
        return {symbol: mark.price_krw for symbol, mark in marks.items() if not mark.stale}

    def _core_block(
        self,
        core: _CoreRead,
        latest: EquityPoint | None,
        snapshot_meta: dict[str, dict[str, Any]],
        marks: dict[str, float] | None = None,
    ) -> dict[str, Any]:
        """core 보유·체결·노출 거버너 카드. 값 판정은 하지 않고 원장·영수증을 투영만 한다.

        ``marks`` 는 호출자가 한 번 읽어 넘긴다(목표 표와 같은 마크 — 같은 화면 두 가격 방지).
        직접 호출(테스트)에서 생략하면 여기서 읽는다.
        """
        marks = self._core_marks() if marks is None else marks
        values, cost_basis, unmarked = core_holdings_value_by_symbol(core.book, marks)
        rows: list[dict[str, Any]] = []
        for holding in (core.book.holdings if core.book is not None else ()):
            mark = marks.get(holding.symbol)
            meta = snapshot_meta.get(holding.symbol) or {}
            rows.append({
                "symbol": holding.symbol,
                "name": meta.get("name") or holding.symbol,
                "quantity": holding.qty,
                "avg_cost_krw": holding.avg_cost_krw,
                "price_krw": mark if mark is not None else holding.avg_cost_krw,
                "price_basis": "MARK" if mark is not None else "COST",
                "market_value_krw": round(values.get(holding.symbol, 0.0), 2),
                "cost_basis_krw": round(holding.cost_basis_krw, 2),
                "unrealized_pnl_krw": round(
                    values.get(holding.symbol, 0.0) - holding.cost_basis_krw, 2
                ),
                "last_fill_date": holding.last_fill_date,
            })
        rows.sort(key=lambda r: (r["market_value_krw"] or 0.0), reverse=True)
        recent = [f.to_dict() for f in core.fills[-CORE_RECENT_FILL_LIMIT:]][::-1]
        notes = [note for note in (core.note,) if note]
        if any(row["price_basis"] == "COST" for row in rows):
            notes.append(
                "현재가 사다리 = 신선한 라이브 마크(marks.json) → 없으면 취득가. '취득가' 표시가 붙은 "
                "행은 관측가가 없어 원가로 평가한 것이며, 그 종목의 미실현은 0 으로 나온다(가격을 "
                "지어내지 않습니다)."
            )
        # 자본곡선 최신행이 core 를 아직 안 담았는데 core 보유가 있으면 그 행은 KP-3d 이전에 쓰인
        # 구 행이다 — NAV·비중이 core 를 빼고 계산됐다는 뜻이라 숨기지 않고 말한다.
        if rows and latest is not None and latest.core_position_count == 0:
            notes.append(
                "자본곡선 최신행에 core 축이 없습니다(KP-3d 이전 행) — 이 카드의 core 보유는 원장에서 "
                "직접 읽은 값이고, 위 NAV·비중은 러너가 다음 행을 쓸 때 core 를 반영합니다."
            )
        return {
            "status": core.status,
            "rows": rows,
            "position_count": len(rows),
            "market_value_krw": round(math.fsum(values.values()), 2) if values else 0.0,
            "cost_basis_krw": round(cost_basis, 2),
            "unrealized_pnl_krw": round(math.fsum(values.values()) - cost_basis, 2)
            if values else 0.0,
            "realized_net_krw": core.book.realized_net_krw if core.book is not None else None,
            "unmarked_count": unmarked,
            "fill_count": len(core.fills),
            "recent_fills": recent,
            "rebalance": self._core_rebalance_status(),
            "notes": notes,
            "blank_reason": (
                None if rows
                else (
                    core.error
                    or ("core 적립 체결이 아직 없습니다 — 목표 편입 후 장중 리밸런스가 첫 체결을 "
                        "만듭니다." if core.status != CORE_STATUS_UNREADABLE else None)
                )
            ),
            "error": core.error,
        }

    def _core_rebalance_status(self) -> dict[str, Any]:
        """마지막 core 리밸런스 실행 영수증(노출 거버너·집행/스킵 사유·계획 익절). 부재 = 아직 안 돌았다.

        ``thesis_fills`` = 그 실행이 집행한 **계획 익절 체결**(KP-5b). ``fills`` 에 이미 포함된
        부분집합이라 합산하면 이중 계상이지만, 성격이 다른 매도(적립 리밸런스가 아니라 편입 때
        서명한 계획의 실행)라 화면이 구분해 보여줄 수 있어야 한다 — 영수증이 이 배열을 쓰고 있는데
        화면이 읽지 않으면 "익절이 돌았는지"를 원장을 직접 열어야만 알 수 있다(§3-O ① 소비자 배선).
        """
        blank: dict[str, Any] = {
            "available": False,
            "status": None,
            "trade_date": None,
            "reason": None,
            "governor": None,
            "skipped": [],
            "thesis_fills": [],
            "thesis_fill_count": None,
            "journal_errors": [],
            "recorded_at_utc": None,
            "blank_reason": (
                "core 리밸런스가 아직 실행되지 않았습니다 — 러너가 장중(09:00-15:20 KST)에 하루 한 번 "
                "평가합니다."
            ),
        }
        raw = read_json_state(self._core_status_path)
        if raw is JsonStateRead.MISSING:
            return blank
        if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
            return {
                **blank,
                "blank_reason": (
                    f"core 리밸런스 실행 영수증 판독 불가({self._core_status_path.name})."
                ),
            }
        return {
            "available": True,
            "status": raw.get("status"),
            "trade_date": raw.get("trade_date"),
            "reason": raw.get("reason"),
            "governor": raw.get("governor"),
            "governor_sell_down_pending": raw.get("governor_sell_down_pending"),
            "skipped": raw.get("skipped") if isinstance(raw.get("skipped"), list) else [],
            "thesis_fills": (
                raw.get("thesis_fills") if isinstance(raw.get("thesis_fills"), list) else []
            ),
            "thesis_fill_count": raw.get("thesis_fill_count"),
            "journal_errors": (
                raw.get("journal_errors") if isinstance(raw.get("journal_errors"), list) else []
            ),
            "fill_count": raw.get("fill_count"),
            "tranche_days": raw.get("tranche_days"),
            "recorded_at_utc": raw.get("recorded_at_utc"),
            "blank_reason": None,
        }

    # ------------------------------------------------------- 보유 분자 3단 사다리 (KP-3a)
    def _holdings(
        self,
        latest: EquityPoint | None,
        snapshot_rows: list[dict[str, Any]],
        snapshot_asof: str | None = None,
        core: _CoreRead | None = None,
    ) -> _Holdings:
        """종목별 평가액 + 분모 자본을 한 소스에서 해소한다(드리프트·집중도 공용).

        사다리 순서와 근거:
          ① **자본곡선 최신행의 ``position_weights``** — 러너가 그 시점에 확정해 영속한 값. 재계산 0.
             KP-3d 이후 이 분해에는 **core 보유가 이미 합류**해 있다(producer 가 합산한다).
          ② **shadow_book 인메모리 산출** — 최신행이 KP-2b 이전에 쓰인 **구 행**(분해 필드 부재)일 때.
             producer 와 **같은 함수쌍**(``read_shadow_book_equity`` → ``build_equity_point``)을 그대로
             호출하므로 산식이 갈라지지 않는다. core 원장과 라이브 마크도 같은 함수에 주입해 러너와
             같은 값을 낸다. 명목자본은 원장 최신행에서 가져온다(상수 날조 금지).
          ③ **표면 스냅샷 보유행** — 위 둘이 불가할 때의 마지막 폴백(봇 off·book 부재). 이 단에서도
             core 보유를 **같은 합산 함수**(``core_book.merge_position_values``)로 얹는다 — core 가
             빠지면 드리프트가 "안 산 것"으로 보여 같은 종목을 또 사라고 말한다.

        구 행 판정은 producer 가 정의한 술어 그대로다:
        ``position_count > 0 and equity_krw > 0 and not position_weights``.

        단마다 **기준시각(as-of)** 도 함께 싣는다(F10): ①②는 마크 시각(``mark_asof``) · ③은 표면
        export 시각. 이 값이 드리프트 표의 "현재%" 가 언제 기준인지를 말한다.
        """
        core_book = core.book if core is not None else None
        if latest is not None and latest.equity_krw > 0.0:
            if latest.position_weights:
                return _Holdings(
                    {symbol: value for symbol, value, _frac in latest.position_weights},
                    latest.equity_krw, HOLDINGS_SOURCE_LEDGER_ROW,
                    asof=latest.mark_asof or latest.recorded_at_utc,
                    asof_caveat=(
                        _MARK_ASOF_CAVEAT if latest.mark_asof
                        else "마크 시각이 없어 원장 기록 시각으로 대체했습니다."
                    ),
                    unmarked=latest.unmarked_position_count,
                )
            if latest.position_count == 0:
                # 보유 0 = 분해가 빈 것이 정상(구 행 아님) — 원장 값을 그대로 쓴다.
                return _Holdings(
                    {}, latest.equity_krw, HOLDINGS_SOURCE_LEDGER_ROW,
                    asof=latest.mark_asof or latest.recorded_at_utc,
                    asof_caveat=(
                        _MARK_ASOF_CAVEAT if latest.mark_asof
                        else "마크 시각이 없어 원장 기록 시각으로 대체했습니다."
                    ),
                    unmarked=latest.unmarked_position_count,
                )
        point, book, reason = self._inmemory_point(latest, core_book)
        if point is not None and book is not None and point.equity_krw > 0.0:
            return _Holdings(
                {symbol: value for symbol, value, _frac in point.position_weights},
                point.equity_krw, HOLDINGS_SOURCE_BOOK,
                (
                    f"자본곡선 최신행에 종목별 분해가 없어(구 행) shadow_book({self._book_path.name})"
                    "과 core 원장에서 인메모리로 산출했습니다."
                ),
                meta=_book_meta(book.positions),
                asof=point.mark_asof,
                asof_caveat=_MARK_ASOF_CAVEAT,
                unmarked=point.unmarked_position_count,
            )
        snapshot_values = {
            str(row["symbol"]): float(row["market_value_krw"])
            for row in snapshot_rows
            if row.get("symbol") and row.get("market_value_krw") is not None
        }
        core_values, _core_cost, core_unmarked = core_holdings_value_by_symbol(
            core_book, self._core_marks()
        )
        values = merge_position_values(snapshot_values, core_values).total
        return _Holdings(
            values,
            latest.equity_krw if latest is not None else None,
            HOLDINGS_SOURCE_SNAPSHOT,
            reason,
            asof=snapshot_asof,
            asof_caveat=(
                "표면 스냅샷 export 시각 기준입니다(원장이 아니라 마지막 export 상태)."
            ),
            unmarked=(
                sum(1 for row in snapshot_rows if row.get("price_basis") != "MARK") + core_unmarked
            ),
        )

    def _inmemory_point(self, latest: EquityPoint | None, core_book: CoreBook | None = None):
        """shadow_book(+ core 원장) 직독 → producer 함수로 현재 시점 자본 행(파일에 쓰지 않는다).

        반환 = ``(EquityPoint | None, ShadowBookEquityRead | None, 사유 | None)``. book 을 함께 돌려주는
        이유는 표시 메타(수량·마크)가 거기 있기 때문이다 — 값만 받아오고 수량을 스냅샷에서 다시 찾으면
        표면이 stale 할 때 화면이 사유 없이 빈칸이 된다.
        """
        if latest is None:
            return None, None, (
                "자본곡선 원장 행이 없어 명목자본을 알 수 없습니다 — book 인메모리 산출 불가"
                "(명목자본을 상수로 지어내지 않습니다)."
            )
        base = _finite(latest.equity_base_krw)
        if base is None or base <= 0.0:
            return None, None, "자본곡선 최신행의 명목자본이 유효하지 않아 인메모리 산출을 하지 않습니다."
        book = read_shadow_book_equity(self._book_path)
        if book.error is not None:
            return None, None, book.error
        try:
            point = build_equity_point(
                book, equity_base_krw=base, mode=self._mode, now=datetime.now(UTC),
                core_book=core_book, core_marks=self._core_marks(),
            )
        except (ValueError, OSError) as exc:      # 판독기가 걸러도 화면은 절대 500 이 되면 안 된다
            return None, None, f"book 인메모리 자본 산출 실패({type(exc).__name__})."
        return point, book, None

    # ------------------------------------------------------- 목표 원장 (KP-2b 계약 판독기 재사용)
    def _read_target_ledger(self):
        """목표 스냅샷 + 사건 저널 판독. mode 가 allowlist 밖이면 계약이 raise 하므로 사유로 흡수한다."""
        try:
            return (
                load_target_set(mode=self._mode, ledger_dir=self._ledger_dir),
                load_ledger_events(mode=self._mode, ledger_dir=self._ledger_dir),
                None,
            )
        except (PortfolioLedgerError, OSError) as exc:
            return None, None, f"포트폴리오 목표 원장 판독 불가({type(exc).__name__}): {exc}"

    def _targets(
        self,
        targets_read,
        snapshot_meta: dict[str, dict[str, Any]],
        ledger_error: str | None,
        marks: dict[str, float] | None = None,
    ) -> dict[str, Any]:
        """현재 목표 목록(편입/재목표/제거 UI 의 소스). 드리프트와 **같은 판독 결과**를 투영한다.

        드리프트 표는 "목표 대비 얼마나 벗어났나"라 보유가 없으면 행이 안 생기지만, 편입/재목표/제거는
        보유와 무관하게 **목표 그 자체**를 다룬다 — 그래서 별도 블록이 필요하다(같은 원장·같은
        판독기라 두 표가 다른 목표를 말할 수는 없다).

        ``marks`` = 종목별 **신선한 라이브 마크**(:meth:`_core_marks` 산출을 호출자가 넘긴다 — 같은
        payload 안에서 core 카드와 목표 표가 다른 시각의 가격을 쓰지 않게 한 번만 읽는다). 퇴출 계획의
        "목표가까지 거리" 분모이며, 없으면 거리를 내지 않고 사유를 싣는다.
        """
        blank: dict[str, Any] = {
            "status": TARGETS_STATUS_UNAVAILABLE,
            "rows": [],
            "revision": None,
            "asof_utc": None,
            "mode": self._mode,
            "weight_total_frac": None,
            "weight_by_bucket": {},
            "single_name_cap_frac": SINGLE_NAME_ENTRY_CAP_FRAC,
            "default_admit_weight_frac": DEFAULT_CORE_TARGET_WEIGHT_FRAC,
            # 재목표 입력 격자(화면 편의값 — 계약 임계 아님, 상수 주석 참조).
            "retarget_step_frac": RETARGET_STEP_FRAC,
            "retarget_min_weight_frac": RETARGET_MIN_WEIGHT_FRAC,
            # 제거·감축 사유 선택지·표시 라벨은 계약 어휘에서 생성한다(화면이 자기 목록을 들면 원장이
            # 거부하는 코드를 사용자에게 권하게 된다). 증액 사유는 화면이 고르지 않고 편입과 같은
            # 기본값(core_accumulation)을 job 층이 채운다 — 대신 근거는 분석 revision 이 진다.
            "remove_reason_options": _reason_options(REMOVE_REASONS),
            "admit_reason_options": _reason_options(ADMIT_REASONS),
            # KP-5a 편입 계획 입력 어휘·격자. 도달 행동은 계약 어휘 그대로이고, 기한 기본값은 화면
            # **프리필**이지 임계가 아니다(§KP ④ 재구성 분기 = 90 달력일). 길이 상한은 계약과 같은
            # 값을 내려보내 입력칸이 원장이 거부할 길이를 받지 않게 한다.
            "exit_action_options": _exit_action_options(),
            "default_exit_action": DEFAULT_EXIT_ACTION,
            "default_review_horizon_days": DEFAULT_REVIEW_HORIZON_DAYS,
            "thesis_note_max_chars": MAX_THESIS_NOTE_CHARS,
            "blank_reason": None,
            "error": None,
        }
        if ledger_error is not None or targets_read is None:
            return {**blank, "error": ledger_error, "blank_reason": ledger_error}
        if targets_read.status == LEDGER_UNREADABLE:
            return {
                **blank, "status": TARGETS_STATUS_UNREADABLE,
                "error": targets_read.error, "blank_reason": targets_read.error,
            }
        if targets_read.status == LEDGER_MISSING:
            return {
                **blank, "status": TARGETS_STATUS_MISSING,
                "blank_reason": (
                    "포트폴리오 목표가 아직 없습니다 — 종목분석 화면에서 편입하면 여기에 쌓입니다."
                ),
            }
        target_set = targets_read.target_set
        if target_set is None:
            return {
                **blank,
                "blank_reason": (
                    f"목표 원장 판독 결과가 {targets_read.status} 인데 목표 집합이 비어 있습니다 "
                    "(판독기 계약 위반)."
                ),
            }
        live_marks = marks or {}
        rows = []
        for target in sorted(target_set.targets, key=lambda t: t.symbol):
            meta = snapshot_meta.get(target.symbol) or {}
            admission = target.admission
            # 현재가 사다리 = 신선한 라이브 마크 → 표면 스냅샷의 **마크 행**만(:func:`_target_mark_price`
            # 가 SSOT — 리뷰 카드도 같은 함수를 쓴다).
            price, basis = _target_mark_price(target.symbol, live_marks, snapshot_meta)
            rows.append({
                "symbol": target.symbol,
                "name": meta.get("name") or target.symbol,
                "sleeve": target.sleeve,
                "capital_bucket": target.capital_bucket,
                "target_weight_frac": target.target_weight_frac,
                "added_date": target.added_date,
                "reason_codes": list(target.reason_codes),
                "reason_labels": [
                    REASON_LABELS.get(code, code) for code in target.reason_codes
                ],
                "admission": {
                    "source": admission.source,
                    "asof_utc": admission.asof_utc,
                    "analysis_revision": admission.analysis_revision,
                    "candidate_run_id": admission.candidate_run_id,
                },
                "exit_thesis": _exit_thesis_payload(
                    target.exit_thesis,
                    added_date=target.added_date,
                    price_krw=price,
                    price_basis=basis,
                ),
                # 계획 없는 목표(KP-5a 이전 편입)를 빈칸으로 두지 않는다 — 무엇이 없고 어떻게
                # 채우는지를 말한다(편입 경로가 이제 계획을 의무화하므로 재편입이 그 경로다).
                "exit_thesis_blank_reason": (
                    None if target.exit_thesis is not None
                    else "계획 미기록(KP-5a 이전 편입) — 제거 후 분석 화면에서 재편입하면 "
                         "목표가·도달 행동·무효화 조건이 함께 원장에 남습니다."
                ),
            })
        return {
            **blank,
            "status": TARGETS_STATUS_PRESENT,
            "rows": rows,
            "revision": target_set.revision,
            "asof_utc": target_set.asof_utc,
            "mode": target_set.mode,
            "weight_total_frac": round(
                math.fsum(t.target_weight_frac for t in target_set.targets), 8
            ),
            "weight_by_bucket": target_set.weight_by_bucket(),
            "blank_reason": (
                None if rows
                else f"목표 집합(rev {target_set.revision})에 종목이 없습니다 — 편입 대기."
            ),
        }

    def _admission_jobs(self) -> dict[str, Any]:
        """미적용(PENDING/RUNNING) + 실패(FAILED) 편입/재목표/제거 요청. **읽기만** 한다.

        실패를 함께 싣는 이유: 버튼을 눌렀는데 목표 목록에 안 나타나는 이유가 "아직 워커가 안
        돌았다"인지 "계약이 거부했다"인지를 화면이 구분해야 한다. 실패를 숨기면 사용자는 버튼이
        고장났다고 읽고 같은 요청을 반복한다(§3-O ⑤).
        """
        blank: dict[str, Any] = {
            "status": TARGETS_STATUS_UNAVAILABLE,
            "rows": [],
            "recent_failures": [],
            "failure_count": 0,
            "stalled_count": 0,
            "stall_reason": None,
            "stall_threshold_seconds": STALLED_JOB_AFTER_SECONDS,
            "errors": [],
            "blank_reason": None,
            "error": None,
        }
        try:
            catalog = PortfolioAdmissionJobStore(self._state_dir).load_all()
        except (PortfolioAdmissionJobError, OSError, ValueError) as exc:
            reason = f"편입/재목표/제거 요청 판독 불가({type(exc).__name__}): {exc}"
            return {**blank, "error": reason, "blank_reason": reason}
        now = datetime.now(UTC)
        jobs = [job for job in catalog.jobs if job.mode == self._mode]
        in_flight = [
            _job_row(job, now=now) for job in jobs
            if job.status in (
                PortfolioAdmissionJobStatus.PENDING, PortfolioAdmissionJobStatus.RUNNING
            )
        ]
        failures = [
            _job_row(job, now=now) for job in jobs
            if job.status is PortfolioAdmissionJobStatus.FAILED
        ]
        failures.sort(key=lambda row: row["completed_at"] or "", reverse=True)
        stalled = [row for row in in_flight if row["stalled"]]
        return {
            **blank,
            "status": TARGETS_STATUS_PRESENT,
            "rows": in_flight,
            "recent_failures": failures[:5],
            "failure_count": len(failures),
            "stalled_count": len(stalled),
            # 오래 묵은 PENDING = 아무도 드레인하지 않는다는 뜻(워커 미가동). RUNNING 잔류와 원인이
            # 다르므로 사유를 나눠 싣는다 — 화면이 "기다리세요"만 말하면 사용자는 영원히 기다린다.
            "stall_reason": (
                None if not stalled
                else " · ".join(sorted({
                    (
                        f"{row['symbol']} {row['kind']} 요청이 "
                        f"{int((row['age_seconds'] or 0) // 60)}분째 "
                        + ("적용 중에 멈춰 있습니다(워커가 처리 도중 종료된 것으로 보입니다 — "
                           "원장 정합을 확인하세요)" if row["status"] == "RUNNING"
                           else "대기 중입니다(워커 미가동 의심 — 앱을 재시작하면 워커가 뜹니다)")
                    )
                    for row in stalled
                }))
            ),
            "errors": [list(item) for item in catalog.errors],
            "blank_reason": (
                None if (in_flight or failures) else "대기 중인 편입/재목표/제거 요청이 없습니다."
            ),
        }

    def _drift(
        self,
        targets_read,
        holdings: _Holdings,
        snapshot_meta: dict[str, dict[str, Any]],
        ledger_error: str | None,
        *,
        value_divergence_pct: float | None = None,
    ) -> dict[str, Any]:
        """목표 vs 현재 = 데스크 4열(``목표% | 현재% | 드리프트 | 상태``). 계약 순수함수 위임·주문 0.

        밴드는 KP-2b 계약 기본값(5/25 룰)을 그대로 쓴다 — 화면이 자기 임계를 들면 같은 이탈이
        카드마다 다르게 판정된다.

        **두 시각을 분리해 싣는다(F10)**: ``targets_asof_utc`` = 목표를 정한 시각 · ``holdings_asof``
        = "현재%" 의 기준시각. 하나로 합치면 화면이 목표 revision 시각을 보유 관측 시각으로 읽는다.
        괴리 진단(``value_divergence_pct``)·마크 없는 보유 수·분자 출처도 함께 실어 집중도 카드와
        **같은 정직성 등급**을 준다(F11) — 같은 숫자를 두 카드가 다른 신뢰도로 말하지 않는다.
        """
        holdings_note = holdings.reason
        if holdings.source == HOLDINGS_SOURCE_SNAPSHOT:
            # 3단 사다리 = 분자(보유 평가액)는 표면 스냅샷, 분모(총자본)는 자본곡선 원장이다.
            # 두 소스의 기준시각이 다르므로 비중이 미세하게 어긋날 수 있다 — 그 사실을 말한다(F11③).
            mixed = (
                "현재% 의 분자(보유 평가액)는 표면 스냅샷에서, 분모(총자본)는 자본곡선 원장에서 "
                "왔습니다 — 두 소스의 기준시각이 달라 비중이 어긋날 수 있습니다."
            )
            holdings_note = f"{holdings_note} {mixed}" if holdings_note else mixed
        blank: dict[str, Any] = {
            "status": DRIFT_STATUS_UNAVAILABLE,
            "rows": [],
            "summary": _drift_summary(()),
            "revision": None,
            "asof_utc": None,
            "targets_asof_utc": None,
            "holdings_asof": holdings.asof,
            "holdings_asof_caveat": holdings.asof_caveat,
            "unmarked_position_count": holdings.unmarked,
            "value_divergence_pct": value_divergence_pct,
            "equity_krw": holdings.equity_krw,
            "holdings_source": holdings.source,
            "holdings_note": holdings_note,
            "band": {
                "abs_pp": DEFAULT_DRIFT_ABS_BAND_PP, "rel_frac": DEFAULT_DRIFT_REL_BAND_FRAC,
            },
            "blank_reason": None,
            "error": None,
        }
        if ledger_error is not None or targets_read is None:
            return {**blank, "error": ledger_error, "blank_reason": ledger_error}
        if targets_read.status == LEDGER_UNREADABLE:
            return {
                **blank, "status": DRIFT_STATUS_UNREADABLE,
                "error": targets_read.error,
                "blank_reason": targets_read.error,
            }
        if targets_read.status == LEDGER_MISSING:
            return {
                **blank, "status": DRIFT_STATUS_MISSING,
                "blank_reason": (
                    "포트폴리오 목표 미설정 — 편입 대기(KP-3b). 목표가 없으면 드리프트가 정의되지 "
                    "않습니다(무엇에서 얼마나 벗어났는지가 성립하지 않습니다)."
                ),
            }
        target_set = targets_read.target_set
        if target_set is None:      # PRESENT 인데 목표가 없다 = 판독기 계약 위반(화면은 500 대신 사유)
            return {
                **blank,
                "blank_reason": (
                    f"목표 원장 판독 결과가 {targets_read.status} 인데 목표 집합이 비어 있습니다 "
                    "(판독기 계약 위반)."
                ),
            }
        present = {
            **blank,
            "status": DRIFT_STATUS_PRESENT,
            "revision": target_set.revision,
            # ``asof_utc`` 는 하위호환 키(= 목표 시각)이고, 이름이 모호해 명시 키를 함께 싣는다.
            # 화면은 카드 as-of 로 ``holdings_asof`` 를 쓰고 목표 시각은 별도 라벨로 표기한다(F10).
            "asof_utc": target_set.asof_utc,
            "targets_asof_utc": target_set.asof_utc,
        }
        if holdings.equity_krw is None or holdings.equity_krw <= 0.0:
            return {
                **present,
                "blank_reason": (
                    "총자본을 알 수 없어 비중을 낼 수 없습니다 — "
                    + (holdings.reason or "자본곡선 원장 행이 없습니다.")
                ),
            }
        try:
            rows = compute_drift(target_set, holdings.values, holdings.equity_krw)
        except PortfolioLedgerError as exc:
            return {**present, "error": str(exc), "blank_reason": str(exc)}
        if not rows:
            # 목표 집합은 있는데 종목이 0개이고 보유도 0 — 드리프트 행이 없는 것이 사실이다(사유 동반).
            return {
                **present,
                "blank_reason": (
                    f"목표 집합(rev {target_set.revision})에 종목이 없고 보유도 없습니다 — "
                    "드리프트 행이 만들어질 대상이 아직 없습니다."
                ),
            }
        projected = []
        for row in rows:
            meta = snapshot_meta.get(row.symbol) or {}
            projected.append({**row.to_dict(), "name": meta.get("name") or row.symbol})
        return {**present, "rows": projected, "summary": _drift_summary(rows)}

    def _targets_reconcile(self, targets_read, event_log, ledger_error: str | None) -> dict[str, Any]:
        """저널(SSOT) replay ↔ 목표 스냅샷 대조 결과를 그대로 투영(값 수정 0 — 계약 함수 위임)."""
        if ledger_error is not None or targets_read is None or event_log is None:
            return {
                "status": TARGETS_RECONCILE_UNKNOWN,
                "targets_status": None,
                "snapshot_revision": None,
                "journal_max_revision": None,
                "event_count": 0,
                "replayed_symbol_count": 0,
                "missing_from_snapshot": [],
                "unexpected_in_snapshot": [],
                "weight_mismatches": [],
                "journal_anomalies": [],
                "note": ledger_error or "목표 원장을 읽지 못해 정합을 판정할 수 없습니다.",
            }
        return reconcile_targets_with_journal(targets_read, event_log).to_dict()

    # ------------------------------------------------- KP-5c 선별 맥락 (SC-2 스크린 순위 색인)
    def _read_screen_index(self, path: Path) -> _ScreenIndex:
        """스크린 스냅샷 1건 → 파생 순위표(경로+mtime 캐시). 부재/손상을 섞지 않는다 · never raises."""
        try:
            mtime = path.stat().st_mtime_ns
        except FileNotFoundError:
            # 부재는 사유를 **호출자가** 붙인다(최신본 부재와 편입일 스냅샷 부재는 다른 말이다).
            return _ScreenIndex(SCREEN_UNAVAILABLE)
        except OSError as exc:
            return _ScreenIndex(
                SCREEN_UNAVAILABLE,
                error=f"스크린 스냅샷 접근 불가({type(exc).__name__}): {path.name}",
            )
        cached = self._screen_cache.get(str(path))
        if cached is not None and cached[0] == mtime:
            return cached[1]
        read = read_core_screen_snapshot(path)
        if read.status != CORE_SCREEN_PRESENT or read.snapshot is None:
            index = _ScreenIndex(
                SCREEN_UNAVAILABLE,
                error=read.error or f"스크린 스냅샷을 읽을 수 없습니다({path.name}).",
            )
        else:
            snapshot = read.snapshot
            index = _ScreenIndex(
                SCREEN_RANKED,
                # 계약이 "복합점수 내림차순"을 검증하므로 행 순서가 곧 순위다(재정렬 금지).
                ranks={
                    row.symbol: (rank, round(row.composite_score, 1))
                    for rank, row in enumerate(snapshot.rows, start=1)
                },
                # 선별 근거 축 — 같은 파싱에서 함께 뽑는다(순위만 남기면 "왜"를 못 말한다).
                facts={
                    row.symbol: _ScreenFacts(
                        name=row.name,
                        sector=row.sector,
                        sector_code=row.sector_code,
                        percentile_basis=row.percentile_basis,
                        sector_group_size=row.sector_group_size,
                        # 계약 to_dict 과 **같은 소수 2자리**로 맞춘다(같은 값이 표면마다 다른
                        # 자릿수로 보이지 않게).
                        value_pctl=_round2(row.family_scores.get(FAMILY_VALUE)),
                        quality_pctl=_round2(row.family_scores.get(FAMILY_QUALITY)),
                        momentum_pctl=_round2(row.family_scores.get(FAMILY_MOMENTUM)),
                        flags=tuple(row.flags),
                    )
                    for row in snapshot.rows
                },
                excluded={
                    item.symbol: tuple(item.reasons) for item in snapshot.exclusions
                },
                total=len(snapshot.rows),
                trading_date=snapshot.trading_date,
            )
        if len(self._screen_cache) >= _SCREEN_INDEX_CACHE_MAX:
            self._screen_cache.pop(next(iter(self._screen_cache)))
        self._screen_cache[str(path)] = (mtime, index)
        return index

    def _latest_screen_index(self) -> _ScreenIndex:
        """최신 등재일 스크린의 순위 색인. 디렉토리가 비면 사유를 담은 미가용(빈 표 위장 금지)."""
        try:
            files = core_screen_snapshot_files(self._observe_dir, market=REVIEW_SCREEN_MARKET)
        except OSError as exc:
            return _ScreenIndex(
                SCREEN_UNAVAILABLE, error=f"스크린 디렉토리 접근 불가({type(exc).__name__})."
            )
        if not files:
            return _ScreenIndex(
                SCREEN_UNAVAILABLE,
                error=(
                    "core 스크린 스냅샷이 아직 없습니다 — "
                    ".venv/bin/python scripts/run_core_screen.py 로 생성합니다."
                ),
            )
        return self._read_screen_index(files[-1])

    def _screen_cell(
        self,
        symbol: str,
        added_date: str | None,
        latest: _ScreenIndex,
        admitted_cache: dict[str, _ScreenIndex],
    ) -> dict[str, Any]:
        """"지금 스크린 몇 위인가 + 편입일 대비 어떻게 움직였나" 한 칸.

        owner 의 **기회비용 축**(*"무작정 들고 기다린다는거는 다른 오르는 종목을 매수할 기회가
        적어진다"*)이 여기서 읽힌다: 편입 당시 상위였던 종목이 지금 몇 위인지, 아예 랭킹에서
        빠졌는지를 보면 "이 자리를 계속 이 종목에 줄 것인가"가 판단 가능해진다.

        ⚠️ 순위 하락은 **매도 신호가 아니다** — 스크린 점수는 산업내 percentile 의 가중평균(등수)이지
        기대수익률이 아니고, 기계 매도는 계획(``ExitThesis``) 도달만 따른다. 이 칸은 사람이 읽는다.
        """
        cell: dict[str, Any] = {
            "status": SCREEN_UNAVAILABLE,
            "rank": None,
            "score": None,
            "total": latest.total or None,
            "trading_date": latest.trading_date,
            "admitted_rank": None,
            "admitted_score": None,
            "admitted_trading_date": None,
            "admitted_blank_reason": None,
            "rank_delta": None,
            "direction": None,
            "same_snapshot": False,
            "exclusion_reasons": [],
            "blank_reason": None,
        }
        if latest.status != SCREEN_RANKED:
            cell["blank_reason"] = latest.error or (
                "core 스크린 스냅샷이 없어 선별 순위를 낼 수 없습니다."
            )
            return cell
        hit = latest.ranks.get(symbol)
        if hit is None:
            cell["status"] = SCREEN_DROPPED
            cell["exclusion_reasons"] = list(latest.excluded.get(symbol, ()))
            why = (
                f" 제외 사유: {', '.join(cell['exclusion_reasons'])}."
                if cell["exclusion_reasons"] else ""
            )
            cell["blank_reason"] = (
                f"최신 스크린({latest.trading_date} · {latest.total}종목)의 랭킹에 없습니다 — "
                f"스크린 이탈.{why}"
            )
        else:
            cell["status"] = SCREEN_RANKED
            cell["rank"], cell["score"] = hit

        # 편입일 스냅샷은 **그날 파일**을 직접 연다(등재일별로 영구 보존되는 forward 측정 근거).
        if not isinstance(added_date, str) or not added_date:
            cell["admitted_blank_reason"] = "편입일이 없어 편입 당시 순위를 찾을 수 없습니다."
            return cell
        admitted = admitted_cache.get(added_date)
        if admitted is None:
            admitted = self._read_screen_index(
                core_screen_snapshot_path(
                    self._observe_dir, market=REVIEW_SCREEN_MARKET, trading_date=added_date
                )
            )
            admitted_cache[added_date] = admitted
        if admitted.status != SCREEN_RANKED:
            cell["admitted_blank_reason"] = admitted.error or (
                f"편입일({added_date}) 스크린 스냅샷이 없어 당시 순위와 비교할 수 없습니다"
                "(그날 스크린을 돌리지 않았거나 보관 전 편입입니다)."
            )
            return cell
        cell["admitted_trading_date"] = admitted.trading_date
        past = admitted.ranks.get(symbol)
        if past is None:
            cell["admitted_blank_reason"] = (
                f"편입일({added_date}) 스크린 랭킹에 없던 종목입니다 — 스크린 밖 편입"
                "(분석 화면에서 직접 편입한 경우)."
            )
            return cell
        cell["admitted_rank"], cell["admitted_score"] = past
        cell["same_snapshot"] = admitted.trading_date == latest.trading_date
        if cell["rank"] is None:
            # 스크린 이탈 — 당시 순위는 남기되 화살표는 만들지 않는다(등수가 없으니 차이도 없다).
            return cell
        # 순위는 작을수록 좋다 — 델타는 **개선 폭**(양수 = 순위 상승)으로 부호를 맞춘다.
        delta = cell["admitted_rank"] - cell["rank"]
        cell["rank_delta"] = delta
        cell["direction"] = "UP" if delta > 0 else ("DOWN" if delta < 0 else "FLAT")
        return cell

    # ------------------------------------------------- KP-5c 편입 근거 대비 성과 리뷰 카드
    def _review(
        self,
        targets_read,
        core_block: dict[str, Any],
        core: _CoreRead,
        marks: dict[str, float],
        snapshot_meta: dict[str, dict[str, Any]],
        ledger_error: str | None,
        latest_screen: _ScreenIndex,
        *,
        now: datetime,
    ) -> dict[str, Any]:
        """종목별 "편입 근거 대비 현재" 행(§운용 철학 재정의 3 — 성과 기반 회전 루프의 read 축).

        owner 발화(원문 — flow_V2/strategy/plan.md §운용 철학 재정의): *"성과를 봐야해 좋은 종목을
        들고있는지 … 무작정 들고 기다린다는거는 다른 오르는 종목을 매수할 기회가 적어진다는 거니까
        기회비용을 놓치고 싶지는 않거든."*

        한 행이 답하는 것 5가지: ①언제·무슨 근거로 담았나(편입일·admission·분석 revision)
        ②무엇을 기대했나(퇴출 계획 — 목표가·무효화 조건·재평가 기한) ③지금 어떤가(core 보유 평가·
        취득 대비 수익률·목표가까지 거리) ④선별 맥락은 어떻게 변했나(스크린 순위·이탈)
        ⑤계획이 실제로 집행된 적이 있나(계획 익절 체결 계보).

        결손은 전부 사유를 단다 — 보유가 없으면 "왜 없나", 마크가 없으면 "왜 수익률을 못 내나",
        스냅샷이 없으면 "무엇을 돌려야 하나"를 말한다(빈칸 금지 · §3-O ⑤).

        **집행 무접촉**: 이 함수는 목표·보유·스크린을 읽기만 하고 어떤 제안·주문·요청도 만들지
        않는다. 수익률·순위는 **사람이 보는 표시**이며 기계 매도는 계획 도달만 따른다.
        """
        today = now.astimezone(KST).date()
        blank: dict[str, Any] = {
            "status": REVIEW_STATUS_UNAVAILABLE,
            "rows": [],
            "revision": None,
            "asof_utc": None,
            "today": today.isoformat(),
            "overdue_count": 0,
            "dropped_count": 0,
            "thesis_fill_count": 0,
            "unmarked_count": 0,
            "core_blank_reason": None,
            "screen": {
                "status": latest_screen.status,
                "trading_date": latest_screen.trading_date,
                "ranked_count": latest_screen.total or None,
                "market": REVIEW_SCREEN_MARKET,
                "blank_reason": (
                    None if latest_screen.status == SCREEN_RANKED else latest_screen.error
                ),
            },
            # 표시/집행 경계를 payload 안에 박아 화면이 그대로 인용하게 한다(문구가 화면 하드코딩이면
            # 규약이 바뀔 때 화면만 옛말을 한다).
            "display_only_note": (
                "표시용 — 기계 매도는 계획(thesis)의 목표가 도달만 따르고, 이 카드의 수익률·순위는 "
                "집행 입력이 아닙니다."
            ),
            "blank_reason": None,
            "error": None,
        }
        if ledger_error is not None or targets_read is None:
            return {**blank, "error": ledger_error, "blank_reason": ledger_error}
        if targets_read.status == LEDGER_UNREADABLE:
            return {
                **blank, "status": REVIEW_STATUS_UNREADABLE,
                "error": targets_read.error, "blank_reason": targets_read.error,
            }
        if targets_read.status == LEDGER_MISSING or targets_read.target_set is None:
            return {
                **blank, "status": REVIEW_STATUS_MISSING,
                "blank_reason": (
                    "편입한 종목이 없어 리뷰할 대상이 없습니다 — 종목분석 화면에서 편입하면 "
                    "편입 근거와 계획이 여기에 쌓입니다."
                ),
            }
        target_set = targets_read.target_set
        core_rows = {
            row["symbol"]: row for row in (core_block.get("rows") or [])
            if isinstance(row, dict) and isinstance(row.get("symbol"), str)
        }
        # core 원장을 못 읽은 상태에서 "보유 0주"라고 말하면 화면이 손상을 적립 전으로 강등한다 —
        # 계보(``thesis_fills``)도 그때는 부분 판독이므로 카드 층에서 함께 경고한다.
        core_unreadable = (
            core_block.get("error")
            if core.status in (CORE_STATUS_UNREADABLE, CORE_STATUS_UNAVAILABLE) else None
        )
        # 계획 익절 계보 = core 체결 저널에서 **계획 사유**로 남은 매도만(리밸런스 트림과 다른 축).
        thesis_fills: dict[str, list[CoreFill]] = {}
        for fill in core.fills:
            if fill.reason == REASON_THESIS_TARGET_REACHED:
                thesis_fills.setdefault(fill.symbol, []).append(fill)
        admitted_cache: dict[str, _ScreenIndex] = {}
        rows: list[dict[str, Any]] = []
        for target in sorted(target_set.targets, key=lambda t: t.symbol):
            meta = snapshot_meta.get(target.symbol) or {}
            price, basis = _target_mark_price(target.symbol, marks, snapshot_meta)
            thesis = _exit_thesis_payload(
                target.exit_thesis, added_date=target.added_date,
                price_krw=price, price_basis=basis,
            )
            admission = target.admission
            added = _calendar_date(target.added_date)
            symbol_fills = thesis_fills.get(target.symbol, [])
            rows.append({
                "symbol": target.symbol,
                "name": meta.get("name") or target.symbol,
                "sleeve": target.sleeve,
                "capital_bucket": target.capital_bucket,
                "target_weight_frac": target.target_weight_frac,
                # ① 편입 시점·근거
                "added_date": target.added_date,
                "held_days": (today - added).days if added is not None else None,
                "reason_codes": list(target.reason_codes),
                "reason_labels": [
                    REASON_LABELS.get(code, code) for code in target.reason_codes
                ],
                "admission": {
                    "source": admission.source,
                    "asof_utc": admission.asof_utc,
                    "analysis_revision": admission.analysis_revision,
                    "candidate_run_id": admission.candidate_run_id,
                },
                # ② 계획(논지·목표가·무효화·기한) + 기한 판정
                "exit_thesis": thesis,
                "exit_thesis_blank_reason": (
                    None if target.exit_thesis is not None
                    else "계획 미기록(KP-5a 이전 편입) — 제거 후 분석 화면에서 재편입하면 "
                         "목표가·도달 행동·무효화 조건이 함께 원장에 남습니다."
                ),
                "review_due": _review_due_state(
                    (thesis or {}).get("review_due_date"), today=today
                ),
                # ③ 현재 상태(core 몫 — core 카드와 **같은 행**을 소비한다)
                "position": _review_position(
                    core_rows.get(target.symbol), core_unreadable=core_unreadable
                ),
                # ④ 선별 맥락(기회비용 축)
                "screen": self._screen_cell(
                    target.symbol, target.added_date, latest_screen, admitted_cache
                ),
                # ⑤ 계획 익절 계보
                "thesis_fills": [
                    fill.to_dict() for fill in symbol_fills[-REVIEW_THESIS_FILL_LIMIT:]
                ][::-1],
                "thesis_fill_count": len(symbol_fills),
            })
        return {
            **blank,
            "status": REVIEW_STATUS_PRESENT,
            "rows": rows,
            "revision": target_set.revision,
            "asof_utc": target_set.asof_utc,
            "overdue_count": sum(
                1 for row in rows if row["review_due"]["status"] == REVIEW_DUE_OVERDUE
            ),
            "dropped_count": sum(
                1 for row in rows if row["screen"]["status"] == SCREEN_DROPPED
            ),
            "thesis_fill_count": sum(row["thesis_fill_count"] for row in rows),
            "unmarked_count": sum(
                1 for row in rows
                if row["position"]["held"] is True and not row["position"]["marked"]
            ),
            # 원장 손상은 카드 층에서도 한 번 말한다 — 행마다 사유가 붙어도 "이 표 전체가 미상"이라는
            # 사실은 헤더에서 읽혀야 한다(행을 다 열어봐야 알게 두지 않는다).
            "core_blank_reason": core_unreadable,
            "blank_reason": (
                None if rows
                else f"목표 집합(rev {target_set.revision})에 종목이 없습니다 — 편입 대기."
            ),
        }

    def _nav(
        self,
        latest: EquityPoint | None,
        book_peak: float | None,
        curve_summary: dict[str, Any],
    ) -> dict[str, Any]:
        """헤더 스트립 값. 원장 행이 없으면 전 필드 None(0 위장 금지)."""
        if latest is None:
            return {
                "date": None, "equity_krw": None, "equity_base_krw": None,
                "total_pnl_krw": None, "total_return_pct": None,
                "realized_net_total_krw": None, "unrealized_pnl_krw": None,
                "open_positions_value_krw": None, "cost_basis_krw": None,
                "cash_krw": None, "exposure_pct": None,
                "position_count": None, "unmarked_position_count": None,
                "core_positions_value_krw": None, "core_cost_basis_krw": None,
                "core_unrealized_pnl_krw": None, "core_realized_net_krw": None,
                "core_position_count": None,
                "intraday": None, "mark_asof": None, "recorded_at_utc": None,
                "drawdown_from_curve_peak_pct": None, "drawdown_from_book_peak_pct": None,
                "book_peak_equity_krw": book_peak,
                "curve_peak_equity_krw": None, "curve_peak_date": None,
                "max_drawdown_pct": None, "identity_ok": None,
            }
        equity = latest.equity_krw
        base = latest.equity_base_krw
        cash = round(equity - latest.open_positions_value_krw, 2)
        curve_peak = _finite(curve_summary.get("curve_peak_equity_krw"))
        # 항등식에 **core 실현**이 들어가는 이유(KP-3d): equity 는 satellite 실현 + core 실현 +
        # 미실현(합계)을 다 담는데, core 실현만 별도 필드라(정합 센서가 shadow 스칼라를 그대로 봐야
        # 한다) 여기서 다시 더해야 좌우가 맞는다. core 도입 전 행은 그 값이 0 이라 결과가 같다.
        identity_gap = abs(
            base
            + latest.realized_net_total_krw
            + latest.core_realized_net_krw
            + latest.unrealized_pnl_krw
            - equity
        )
        return {
            "date": latest.date,
            "equity_krw": equity,
            "equity_base_krw": base,
            "total_pnl_krw": round(equity - base, 2),
            "total_return_pct": _pct(equity - base, base),
            "realized_net_total_krw": latest.realized_net_total_krw,
            "unrealized_pnl_krw": latest.unrealized_pnl_krw,
            "open_positions_value_krw": latest.open_positions_value_krw,
            "cost_basis_krw": latest.cost_basis_krw,
            # 현금성 = 미투입 명목자본(브로커 예수금 아님 — 섀도우엔 계좌 잔고가 없다).
            "cash_krw": cash,
            "exposure_pct": _pct(latest.open_positions_value_krw, equity),
            "position_count": latest.position_count,
            "unmarked_position_count": latest.unmarked_position_count,
            # core 축(KP-3d) — 위 집계에 **이미 포함된** 몫의 내역이다(중복 가산 금지).
            "core_positions_value_krw": latest.core_positions_value_krw,
            "core_cost_basis_krw": latest.core_cost_basis_krw,
            "core_unrealized_pnl_krw": latest.core_unrealized_pnl_krw,
            "core_realized_net_krw": latest.core_realized_net_krw,
            "core_position_count": latest.core_position_count,
            "intraday": latest.intraday,
            "mark_asof": latest.mark_asof,
            "recorded_at_utc": latest.recorded_at_utc,
            # 두 고점을 구분해 싣는다: 일별 원장 고점(관측 해상도=하루) vs book HWM(관리 틱 해상도).
            "drawdown_from_curve_peak_pct": (
                None if curve_peak is None or curve_peak <= 0.0
                else round((equity - curve_peak) / curve_peak * 100.0, 4)
            ),
            "drawdown_from_book_peak_pct": (
                None if book_peak is None or book_peak <= 0.0
                else round((equity - book_peak) / book_peak * 100.0, 4)
            ),
            "book_peak_equity_krw": book_peak,
            "curve_peak_equity_krw": curve_peak,
            "curve_peak_date": curve_summary.get("curve_peak_date"),
            "max_drawdown_pct": curve_summary.get("max_drawdown_pct"),
            # 원장 자기정합(기초+실현+미실현=자본). 어긋나면 화면이 그 사실을 말해야 한다.
            "identity_ok": identity_gap <= _NAV_IDENTITY_TOLERANCE_KRW,
        }

    def _concentration(
        self,
        snapshot: dict[str, Any],
        latest: EquityPoint | None,
        holdings: _Holdings,
        snapshot_rows: list[dict[str, Any]],
        snapshot_meta: dict[str, dict[str, Any]],
    ) -> dict[str, Any]:
        """종목별 비중·Top-N·HHI·유효종목수.

        비중(``weight_pct``)의 분모는 **자본**(현금 포함)이라 노출률과 같은 축에서 읽힌다. HHI 와
        유효종목수는 관례대로 **투자분 정규화 비중**(보유 합계=100%)으로 낸다 — 그래야 보유 1건이면
        HHI=1·유효종목수=1 이라는 정의가 성립한다(현금이 섞이면 집중도가 인위적으로 희석된다).

        **KP-3a 재배선**: 분자(평가금액)는 이제 표면 스냅샷 재계산이 아니라 :meth:`_holdings` 가 해소한
        원장 값이다 — 드리프트 표와 **같은 숫자**를 쓴다(같은 화면에서 두 비중이 갈리지 않는다).
        스냅샷은 그때 표시 메타(수량·단가·전략)와 **괴리 진단**의 상대편으로만 쓰이고, 원장·book 이
        둘 다 불가할 때만 분자로 승격한다(그 사실은 ``source`` 라벨로 표기).
        """
        section = snapshot.get("positions")
        section = section if isinstance(section, dict) else {}
        unpriced = sum(1 for r in snapshot_rows if r["market_value_krw"] is None)
        snapshot_total = round(
            math.fsum(r["market_value_krw"] or 0.0 for r in snapshot_rows), 2
        )
        # 분모 = 분자와 **같은 소스가 확정한 자본**(사다리 단마다 시점이 다를 수 있다).
        equity_krw = holdings.equity_krw
        # 🔴 분자는 **어느 단에서든** ``holdings.values`` 하나다(심볼 단위 합산). 폴백 단에서만
        # 스냅샷 행을 그대로 쓰던 구 경로는 두 결함이 있었다: ①core 보유가 통째로 빠지고(그 자리에
        # core 가 이미 있어도 화면은 0 으로 본다) ②같은 종목의 sleeve 별 행이 분리돼 HHI·유효종목수가
        # 실제보다 분산돼 보인다(집중 위험 과소 표시). 스냅샷은 **표시 메타**(이름·전략·단가)로만 쓴다.
        rows = []
        for symbol, value in holdings.values.items():
            # 소스가 직접 아는 값(book 수량·마크)이 우선, 이름·전략은 스냅샷 메타에서 보완.
            meta = {**(snapshot_meta.get(symbol) or {}), **(holdings.meta.get(symbol) or {})}
            rows.append({
                "symbol": symbol,
                "name": meta.get("name") or symbol,
                "quantity": meta.get("quantity"),
                "price_krw": meta.get("price_krw"),
                "price_basis": meta.get("price_basis") or "UNKNOWN",
                "market_value_krw": round(value, 2),
                "strategy_id": meta.get("strategy_id"),
                "weight_pct": _pct(value, equity_krw),
                "invested_weight_pct": None,
            })
        total_value = round(math.fsum(r["market_value_krw"] or 0.0 for r in rows), 2)
        for row in rows:
            row["invested_weight_pct"] = _pct(row["market_value_krw"], total_value or None)
        rows.sort(key=lambda r: (r["market_value_krw"] or 0.0), reverse=True)
        weights = [
            (r["invested_weight_pct"] or 0.0) / 100.0
            for r in rows if r["market_value_krw"] is not None
        ]
        hhi = round(math.fsum(w * w for w in weights), 6) if weights else None
        ledger_value = latest.open_positions_value_krw if latest is not None else None
        # 괴리 진단은 **언제나 표면 스냅샷 합계 vs 원장 보유가치**다(분자를 어디서 가져왔든 두 소스가
        # 어긋났다는 사실 자체가 신호다 — 원장을 분자로 쓴다고 이 진단을 끄면 stale 이 안 보인다).
        divergence = _pct(
            (snapshot_total - ledger_value) if ledger_value is not None else None, ledger_value
        )
        notes: list[str] = []
        if unpriced:
            notes.append(f"가격·수량을 읽을 수 없는 보유 {unpriced}건은 합계에서 제외했습니다.")
        if latest is not None and latest.position_count != len(snapshot_rows):
            notes.append(
                f"원장 보유 {latest.position_count}건 vs 스냅샷 {len(snapshot_rows)}건 — 기준시각 차이"
                "(원장 기록 시점 ≠ 표면 export 시점)."
            )
        if divergence is not None and abs(divergence) > _VALUE_DIVERGENCE_WARN_PCT:
            notes.append(
                f"보유 평가액이 원장 대비 {divergence:+.2f}% 차이 — 둘 중 하나가 stale 입니다."
            )
        if holdings.reason and holdings.source != HOLDINGS_SOURCE_SNAPSHOT:
            notes.append(holdings.reason)
        return {
            "rows": rows,
            "position_count": len(rows),
            "market_value_total_krw": total_value if rows else 0.0,
            "snapshot_value_total_krw": snapshot_total,
            "ledger_open_value_krw": ledger_value,
            "value_divergence_pct": divergence,
            # 분자 출처(3단 사다리 중 어느 단). 화면이 "이 비중이 무엇 기준인가"를 말할 수 있어야 한다.
            "source": holdings.source,
            "source_note": holdings.reason,
            "equity_krw": equity_krw,
            "invested_pct": _pct(total_value, equity_krw),
            "cash_pct": (
                None if equity_krw in (None, 0.0)
                else round(100.0 - (_pct(total_value, equity_krw) or 0.0), 4)
            ),
            "top1_weight_pct": rows[0]["weight_pct"] if rows else None,
            "top3_weight_pct": _pct(
                round(math.fsum(r["market_value_krw"] or 0.0 for r in rows[:3]), 2), equity_krw
            ) if rows else None,
            "hhi": hhi,
            "hhi_basis": "INVESTED",   # 분모 = 보유 합계(현금 제외)
            "effective_positions": (
                round(1.0 / hhi, 2) if hhi is not None and hhi > 0.0 else None
            ),
            "unpriced_count": unpriced,
            "notes": notes,
            "source_as_of": section.get("as_of"),
            "blank_reason": (
                None if rows
                else (section.get("blank_reason") or holdings.reason or "보유 포지션 0건.")
            ),
            "error": section.get("error"),
        }


def _review_position(
    core_row: dict[str, Any] | None, *, core_unreadable: str | None = None
) -> dict[str, Any]:
    """리뷰 행의 "지금 어떤가" 칸 — core 카드 행을 그대로 소비한다(재계산 0 · 두 카드 같은 값).

    **취득 대비 수익률은 신선한 마크가 있을 때만** 낸다: 마크가 없으면 core 카드가 취득가로 평가하고
    (``price_basis="COST"``) 그때 미실현은 구조적으로 0 이라 수익률이 "0.00%"로 나온다 — 손익이 0 인
    것과 관측을 못 한 것은 전혀 다른 사실이므로 값 대신 사유를 싣는다(§D 강등 금지).

    보유가 아예 없는 목표(적립 전 · 계획 익절로 전량 청산 후 목표만 남은 상태)도 빈칸이 아니라
    사유로 말한다 — 그 둘은 "왜 0주인가"가 다르고, 답은 계획 익절 계보(``thesis_fills``)에 있다.

    🔴 ``core_unreadable`` 이 있으면 행이 없는 이유는 "안 샀다"가 **아니라 "못 읽었다"** 이다 —
    원장 손상을 보유 0 으로 강등하면 화면이 "적립 전"이라 말하는데 실제로는 보유를 모르는 상태다.
    """
    if core_row is None:
        if core_unreadable:
            return {
                "held": None,
                "marked": False,
                "quantity": None,
                "avg_cost_krw": None,
                "price_krw": None,
                "price_basis": None,
                "market_value_krw": None,
                "cost_basis_krw": None,
                "unrealized_pnl_krw": None,
                "return_pct": None,
                "return_blank_reason": None,
                "last_fill_date": None,
                "blank_reason": (
                    f"core 원장을 읽지 못해 보유를 확정할 수 없습니다(0주가 아니라 **미상**입니다): "
                    f"{core_unreadable}"
                ),
            }
        return {
            "held": False,
            "marked": False,
            "quantity": None,
            "avg_cost_krw": None,
            "price_krw": None,
            "price_basis": None,
            "market_value_krw": None,
            "cost_basis_krw": None,
            "unrealized_pnl_krw": None,
            "return_pct": None,
            "return_blank_reason": None,
            "last_fill_date": None,
            "blank_reason": (
                "core 보유가 0주입니다 — 아직 적립이 시작되지 않았거나 계획 익절로 전량 청산됐고 "
                "목표만 남아 있습니다(아래 계획 익절 계보로 구분됩니다)."
            ),
        }
    marked = core_row.get("price_basis") == "MARK"
    cost = _finite(core_row.get("cost_basis_krw"))
    pnl = _finite(core_row.get("unrealized_pnl_krw"))
    if not marked:
        return_pct, reason = None, (
            "신선한 현재가 마크가 없어 취득 대비 수익률을 내지 않습니다 — 취득가로 평가하면 "
            "수익률이 언제나 0% 로 나와 '손익 없음'과 구분되지 않습니다."
        )
    elif cost is None or cost <= 0.0 or pnl is None:
        return_pct, reason = None, "취득원가를 읽을 수 없어 수익률이 정의되지 않습니다."
    else:
        return_pct, reason = round(pnl / cost * 100.0, 4), None
    return {
        "held": True,
        "marked": marked,
        "quantity": core_row.get("quantity"),
        "avg_cost_krw": core_row.get("avg_cost_krw"),
        "price_krw": core_row.get("price_krw"),
        "price_basis": core_row.get("price_basis"),
        "market_value_krw": core_row.get("market_value_krw"),
        "cost_basis_krw": core_row.get("cost_basis_krw"),
        "unrealized_pnl_krw": core_row.get("unrealized_pnl_krw"),
        "return_pct": return_pct,
        "return_blank_reason": reason,
        "last_fill_date": core_row.get("last_fill_date"),
        "blank_reason": None,
    }


# ── DK-18 S7 A4/D3: 슬리브 목표 vs 실보유 갭 + 브리핑 문장 ────────────────────────────
@dataclass(frozen=True)
class _PlanFact:
    """서술이 인용하는 **원장 사실 1개**. 결손에서는 만들어지지 않는다(:meth:`_FactSheet.add`).

    규율 SSOT = ``trade/application/position_narrative.py`` 의 ``PositionFact``(D1). 그 클래스를
    그대로 import 하지 않는 이유는 **계약이 포지션 전용**이기 때문이다: ``SOURCE_ROOTS`` 에 국면
    플랜·자본곡선 뿌리가 없고(맞지 않는 뿌리 이름을 빌려 쓰는 순간 출처가 거짓이 된다), 6섹션
    ``SECTION_ORDER``·``position_id``/``market`` 필수 필드도 포트폴리오 축에는 없다. 규율(값 없으면
    fact 없음 · 문장은 :meth:`render` 결과만 끼움 · 조립 후 숫자 토큰 대조)은 동일하게 따른다.
    """

    fact_id: str
    label: str
    value: Any
    unit: str | None
    source: str

    def render(self) -> str:
        """문장에 끼워 넣는 **유일한** 표현. 문장의 숫자는 전부 여기서 나온다(자기검증의 기준)."""
        value = self.value
        if isinstance(value, bool):
            return "예" if value else "아니오"
        if isinstance(value, int):
            return f"{value:,}"
        if isinstance(value, float):
            if self.unit == "KRW":
                return f"{value:,.0f}"
            if self.unit in ("%", "%p"):
                return f"{value:,.2f}"
            return f"{value:,.4f}".rstrip("0").rstrip(".")
        return str(value)

    def to_dict(self) -> dict[str, Any]:
        return {
            "fact_id": self.fact_id, "label": self.label, "value": self.value,
            "unit": self.unit, "source": self.source, "text": self.render(),
        }


class _FactSheet:
    """fact 모음 — **결손에서는 fact 를 만들지 않는다**(그래서 그 값을 쓰는 문장도 못 만들어진다).

    ``add`` 가 ``None`` 을 돌려주면 호출부는 그 문장을 통째로 건너뛴다(:func:`_say` 규약).
    """

    __slots__ = ("_facts",)

    def __init__(self) -> None:
        self._facts: dict[str, _PlanFact] = {}

    def add(
        self, fact_id: str, label: str, value: Any, *, source: str, unit: str | None = None,
    ) -> _PlanFact | None:
        root = source.split(".", 1)[0].split("[", 1)[0]
        if root not in SLEEVE_FACT_SOURCE_ROOTS:
            # 개발 시점 드리프트 가드 — source 인자는 전부 이 모듈의 리터럴이라 런타임 입력이 아니다.
            raise ValueError(f"unknown sleeve fact source root: {root!r}")
        if isinstance(value, bool):
            pass
        elif isinstance(value, str):
            value = value.strip()
            if not value:
                return None
        elif isinstance(value, int | float):
            if not math.isfinite(float(value)):
                return None
        else:
            return None
        fact = _PlanFact(fact_id=fact_id, label=label, value=value, unit=unit, source=source)
        self._facts[fact_id] = fact
        return fact

    def get(self, fact_id: str) -> _PlanFact | None:
        return self._facts.get(fact_id)

    def rows(self) -> list[dict[str, Any]]:
        return [fact.to_dict() for fact in self._facts.values()]


def _number_tokens(text: str) -> set[str]:
    """문자열의 숫자 토큰 집합(천단위 쉼표 제거 — ``12,345`` 와 ``12345`` 를 같게 본다)."""
    return set(_SLEEVE_NUMBER_RE.findall(text.replace(",", "")))


def _sleeve_mix(snapshot_rows: list[dict[str, Any]]) -> dict[str, Any]:
    """표면 보유행 → satellite 안의 **지평 비율**(DAY/SWING/미상)과 그 사유.

    슬리브 라벨의 소유자는 표면 export(``surface_export._sleeve_of`` — 진입 시점 ``style_at_entry``)
    다. 여기서는 라벨을 만들지 않는다: 키가 없거나 ``UNKNOWN`` 이면 **미상**으로 격리하고 왜 미상인지
    코드로 남긴다(모르는 것을 DAY 로 접으면 관리 사다리 해석이 통째로 틀어진다 — 원칙 D).
    satellite 장부에 ``CORE`` 라벨이 오면 그것도 미상이다 — core 평가액은 core 원장이 소유하므로
    여기서 합산하면 같은 돈이 두 번 계상된다.
    """
    values: dict[str, float] = {"DAY": 0.0, "SWING": 0.0, SLEEVE_UNKNOWN: 0.0}
    counts: dict[str, int] = {"DAY": 0, "SWING": 0, SLEEVE_UNKNOWN: 0}
    reasons: dict[str, int] = {}
    unvalued = 0
    for row in snapshot_rows:
        raw = row.get("sleeve")
        source = row.get("sleeve_source")
        if isinstance(raw, str) and raw in ("DAY", "SWING"):
            key = raw
        else:
            key = SLEEVE_UNKNOWN
            if raw is None:
                code = (
                    SLEEVE_UNKNOWN_FIELD_ABSENT if source is None
                    else SLEEVE_UNKNOWN_STYLE_MISSING
                )
            elif raw == SLEEVE_UNKNOWN:
                code = (
                    SLEEVE_UNKNOWN_STYLE_MISSING if source == "MISSING"
                    else SLEEVE_UNKNOWN_UNRECOGNIZED
                )
            elif raw == "CORE":
                code = SLEEVE_UNKNOWN_CORE_IN_SATELLITE
            else:
                code = SLEEVE_UNKNOWN_UNRECOGNIZED
            reasons[code] = reasons.get(code, 0) + 1
        counts[key] += 1
        value = _finite(row.get("market_value_krw"))
        if value is None:
            unvalued += 1
            continue
        values[key] += value
    total = round(math.fsum(values.values()), 2)
    return {
        "values": values, "counts": counts, "reasons": reasons,
        "total_krw": total, "position_count": len(snapshot_rows),
        "unvalued_position_count": unvalued,
    }


def _sleeve_plan(
    plan_read: dict[str, Any],
    buckets: dict[str, Any],
    snapshot_rows: list[dict[str, Any]],
) -> dict[str, Any]:
    """국면 플랜의 슬리브 **목표** vs 자본 버킷의 **실보유** → 4행 갭 표 + 미상 격리 행 + 서술.

    목표는 플랜 파일(``data/learning/regime_plan/regime_plan_<date>.json`` — A2 ``targets.by_sleeve``)
    을 **그대로** 읽는다(재계산 0 · 플랜 생산자의 자본 판독 없음). 실보유는 이미 해소된 버킷 비중
    (:func:`_bucket_weights`)이고 그 분모(시가평가 자본)가 이 표의 유일한 분모다 — 같은 화면이 두
    분모를 쓰면 같은 갭이 카드마다 다르게 보인다(§7-8③).

    satellite(단타+스윙) 총액은 **원장이 소유**하고, 그 안의 DAY:SWING 비율만 표면 보유행에서 온다
    (:func:`_sleeve_mix`). 행 평가액을 그대로 쓰지 않는 이유는 표면 export 시각과 원장 시각이 달라
    합이 어긋나기 때문이다 — 어긋난 정도는 ``mix_divergence_pct`` 로 그대로 싣는다(조용한 오차 금지).
    """
    plan = plan_read.get("plan") if isinstance(plan_read.get("plan"), dict) else None
    reader_status = plan_read.get("status")
    by_sleeve: dict[str, Any] = {}
    plan_blank: str | None = None
    if reader_status == SLEEVE_PLAN_MISSING or (plan is None and reader_status != "OK"):
        plan_status = (
            SLEEVE_PLAN_UNREADABLE if reader_status == SLEEVE_PLAN_UNREADABLE
            else SLEEVE_PLAN_MISSING
        )
        plan_blank = plan_read.get("blank_reason") or "국면 플랜을 읽지 못했습니다."
    else:
        raw_targets = (plan or {}).get("targets")
        raw_by_sleeve = raw_targets.get("by_sleeve") if isinstance(raw_targets, dict) else None
        if isinstance(raw_by_sleeve, dict):
            by_sleeve = raw_by_sleeve
            plan_status = SLEEVE_PLAN_OK
        else:
            plan_status = SLEEVE_PLAN_DEGRADED
            degrade = ((plan or {}).get("regime") or {}).get("degrade_note")
            if isinstance(raw_targets, dict):
                plan_blank = (
                    "플랜에 지평 슬리브 분해(targets.by_sleeve)가 없습니다 — 슬리브 분해 이전에 "
                    "산출된 플랜 파일이라 목표를 슬리브 축으로 낼 수 없습니다."
                )
            elif isinstance(degrade, str) and degrade.strip():
                plan_blank = degrade.strip()
            else:
                plan_blank = (
                    "국면 판정 결측으로 배치 목표가 산출되지 않았습니다 — 판정 불가이므로 "
                    "직전 플랜 유지 권고."
                )

    equity = _finite(buckets.get("equity_krw"))
    available = bool(buckets.get("available")) and equity is not None and equity > 0.0
    actual_blank = None if available else (
        buckets.get("blank_reason") or "자본 버킷 비중이 없어 실보유를 낼 수 없습니다."
    )
    mix = _sleeve_mix(snapshot_rows)
    satellite_value = _finite(buckets.get("satellite_value_krw")) if available else None
    core_value = _finite(buckets.get("core_value_krw")) if available else None
    cash_value = _finite(buckets.get("cash_krw")) if available else None

    # satellite 총액을 표면 행 비율로 배분한다(총액은 원장, 비율만 표면 — 분모 이원화 0).
    rows_total = mix["total_krw"]
    unknown_value: float | None = None
    actual_value: dict[str, float | None] = dict.fromkeys(SLEEVE_PLAN_ROWS)
    mix_note: str | None = None
    if satellite_value is not None:
        if rows_total > 0.0:
            factor = satellite_value / rows_total
            actual_value["DAY"] = round(mix["values"]["DAY"] * factor, 2)
            actual_value["SWING"] = round(mix["values"]["SWING"] * factor, 2)
            unknown_value = round(mix["values"][SLEEVE_UNKNOWN] * factor, 2)
        elif satellite_value > 0.0:
            # 원장은 satellite 를 들고 있는데 표면 행이 없다 — 지평을 알 수 없으므로 전액 미상이다.
            actual_value["DAY"] = 0.0
            actual_value["SWING"] = 0.0
            unknown_value = round(satellite_value, 2)
            mix["reasons"][SLEEVE_UNKNOWN_ROWS_ABSENT] = 1
            mix_note = (
                "원장 satellite 평가액이 남아 있는데 표면 보유행이 0건이라 지평을 나눌 수 없습니다 "
                "— 전액 미상으로 격리했습니다."
            )
        else:
            actual_value["DAY"] = 0.0
            actual_value["SWING"] = 0.0
            unknown_value = 0.0
    actual_value["CORE"] = core_value
    actual_value[SLEEVE_PLAN_CASH] = cash_value

    rows: list[dict[str, Any]] = []
    for sleeve in SLEEVE_PLAN_ROWS:
        entry = by_sleeve.get(sleeve) if isinstance(by_sleeve.get(sleeve), dict) else None
        target_pct = _finite(entry.get("pct")) if entry else None
        value = actual_value.get(sleeve)
        actual_pct = _pct(value, equity) if (available and value is not None) else None
        gap_pp = (
            round(target_pct - actual_pct, 4)
            if target_pct is not None and actual_pct is not None else None
        )
        rows.append({
            "sleeve": sleeve,
            "label": SLEEVE_PLAN_LABELS[sleeve],
            "target_pct": target_pct,
            "target_basis": (entry or {}).get("basis"),
            "target_value_krw": (
                round(target_pct / 100.0 * equity, 2)
                if target_pct is not None and equity is not None else None
            ),
            "actual_pct": actual_pct,
            "actual_value_krw": value,
            "gap_pp": gap_pp,
            "gap_krw": (
                round(gap_pp / 100.0 * equity, 2)
                if gap_pp is not None and equity is not None else None
            ),
            "gap_direction": (
                None if gap_pp is None
                else SLEEVE_GAP_UNDER if gap_pp > 0.0
                else SLEEVE_GAP_OVER if gap_pp < 0.0
                else SLEEVE_GAP_ON_TARGET
            ),
            "blank_reason": (
                None if gap_pp is not None
                else (plan_blank if target_pct is None else actual_blank)
            ),
        })

    unknown_pct = _pct(unknown_value, equity) if available else None
    phase = (
        SLEEVE_PHASE_PRE_BUILD
        if available and mix["position_count"] == 0 and not core_value
        else SLEEVE_PHASE_HELD
    )
    split = {
        "split_basis": by_sleeve.get("split_basis"),
        "owner_decision_pending": by_sleeve.get("owner_decision_pending"),
        "day_share": by_sleeve.get("day_share"),
        "note": (
            "지평 분해 비율은 국면 플랜(regime_plan.split_attack_budget)이 소유합니다 — 이 화면은 "
            "값을 그대로 읽고 다시 계산하지 않습니다."
        ),
        "blank_reason": None if by_sleeve else plan_blank,
    }
    block: dict[str, Any] = {
        "schema": SLEEVE_PLAN_SCHEMA,
        "plan_status": plan_status,
        "plan_source_file": plan_read.get("source_file"),
        "plan_trading_date": (plan or {}).get("trading_date"),
        "plan_generated_at_utc": (plan or {}).get("generated_at_utc"),
        "plan_authority": (plan or {}).get("execution_authority"),
        "regime": {
            key: ((plan or {}).get("regime") or {}).get(key)
            for key in (
                "trend_state", "volatility_state", "vol_band_used", "asof_session",
                "blank_reason", "degrade_note",
            )
        },
        "stance": (
            ((plan or {}).get("targets") or {}).get("stance")
            if isinstance((plan or {}).get("targets"), dict) else None
        ),
        "rows": rows,
        "unknown_sleeve": {
            "sleeve": SLEEVE_UNKNOWN,
            "label": "슬리브 미상",
            "value_krw": unknown_value,
            "actual_pct": unknown_pct,
            "position_count": mix["counts"][SLEEVE_UNKNOWN],
            "reasons": mix["reasons"],
            "note": (
                "어느 슬리브 갭에도 합산하지 않았습니다 — 진입 시점 지평(style_at_entry)을 모르는 "
                "보유를 임의로 단타·스윙에 얹으면 갭이 사실과 달라집니다."
            ),
        },
        "split_source": split,
        "equity_krw": equity,
        "actual_basis": {
            "bucket_source": "CAPITAL_BUCKETS",
            "mix_basis": SLEEVE_MIX_BASIS,
            "position_count": mix["position_count"],
            "unvalued_position_count": mix["unvalued_position_count"],
            "rows_total_krw": rows_total,
            "satellite_value_krw": satellite_value,
            "mix_divergence_pct": (
                _pct(rows_total - satellite_value, satellite_value)
                if satellite_value is not None else None
            ),
            "stale_row": bool(buckets.get("stale_row")),
            "note": mix_note,
        },
        "build_phase": phase,
        "blank_reason": plan_blank or actual_blank,
        "authority": SLEEVE_NARRATIVE_AUTHORITY,
    }
    block["narrative"] = _sleeve_narrative(block)
    # ``narrative_health`` 는 **호출자가** core 리뷰를 만든 뒤에 채운다(:meth:`PortfolioReader._payload`)
    # — 분자가 포지션 서술 조립 결과이고 그 조립이 리뷰 행을 입력으로 받기 때문이다. 여기서는
    # 키 자리를 미리 세워 두지 않는다(빈 dict 를 남기면 화면이 "0% 커버리지"로 읽는다).
    return block


def _sleeve_narrative(block: dict[str, Any]) -> dict[str, Any]:
    """D3 구축 계획 브리핑 — 국면·목표·갭 3축을 **전부 인용하는** 결정론 문장.

    날조 차단은 D1(``position_narrative``)과 같은 3중이다: ①결손에서는 fact 가 없어 그 값을 쓰는
    문장이 구조적으로 만들어지지 않고 ②문장에는 :meth:`_PlanFact.render` 결과만 끼워 넣으며(산문에
    숫자 리터럴 0) ③조립 직후 문장의 숫자 토큰이 인용 fact 의 렌더 토큰에 포함되는지 대조한다.
    검증에 걸리면 문장을 **버리고** 사유를 남긴다 — 화면은 500 이 되면 안 되지만, 근거 없는 숫자를
    내보내는 것은 더 나쁘다.
    """
    facts = _FactSheet()
    sentences: list[str] = []
    cited: list[str] = []
    per_sentence: list[tuple[str, tuple[str, ...]]] = []

    def say(text: str, *used: _PlanFact | None) -> None:
        if any(fact is None for fact in used):
            return
        ids = tuple(fact.fact_id for fact in used if fact is not None)
        sentences.append(text)
        per_sentence.append((text, ids))
        for fact_id in ids:
            if fact_id not in cited:
                cited.append(fact_id)

    regime = block.get("regime") or {}
    status = block.get("plan_status")
    trend = facts.add(
        "regime_trend", "국면 추세 판정", regime.get("trend_state"),
        source="regime_plan.regime.trend_state",
    )
    vol = facts.add(
        "regime_volatility", "국면 변동성 판정", regime.get("volatility_state"),
        source="regime_plan.regime.volatility_state",
    )
    asof = facts.add(
        "regime_asof_session", "국면 판정 기준 세션", regime.get("asof_session"),
        source="regime_plan.regime.asof_session",
    )
    stance = facts.add(
        "plan_stance", "배치 자세", block.get("stance"),
        source="regime_plan.targets.stance",
    )
    equity = facts.add(
        "equity_krw", "시가평가 자본", block.get("equity_krw"), unit="KRW",
        source="equity_curve.equity_krw",
    )
    row_by_sleeve = {row["sleeve"]: row for row in block.get("rows") or []}
    targets = {
        sleeve: facts.add(
            f"target_{sleeve.lower()}_pct", f"{SLEEVE_PLAN_LABELS[sleeve]} 목표 비중",
            row_by_sleeve.get(sleeve, {}).get("target_pct"), unit="%",
            source=f"regime_plan.targets.by_sleeve[{sleeve.lower()}].pct",
        )
        for sleeve in SLEEVE_PLAN_ROWS
    }
    actuals = {
        sleeve: facts.add(
            f"actual_{sleeve.lower()}_pct", f"{SLEEVE_PLAN_LABELS[sleeve]} 실보유 비중",
            row_by_sleeve.get(sleeve, {}).get("actual_pct"), unit="%",
            source=(
                "core_book.holdings_value" if sleeve == "CORE"
                else "equity_curve.cash_krw" if sleeve == SLEEVE_PLAN_CASH
                else "shadow_positions.market_value_krw"
            ),
        )
        for sleeve in SLEEVE_PLAN_ROWS
    }

    if trend is not None and vol is not None:
        say(f"국면은 추세 {trend.render()} · 변동성 {vol.render()} 판정입니다.", trend, vol)
    if asof is not None:
        say(f"판정 기준 세션은 {asof.render()} 입니다.", asof)

    if status == SLEEVE_PLAN_OK and all(targets[s] is not None for s in SLEEVE_PLAN_ROWS):
        body = (
            f"단타 {targets['DAY'].render()}% · 스윙 {targets['SWING'].render()}% · "
            f"장투 {targets['CORE'].render()}% · 현금 {targets['CASH'].render()}% 입니다."
        )
        used = (targets["DAY"], targets["SWING"], targets["CORE"], targets["CASH"])
        if stance is not None:
            say(f"배치 자세: {stance.render()}", stance)
        say("목표 배치는 " + body, *used)
    else:
        reason = facts.add(
            "plan_blank_reason", "목표 결손 사유", block.get("blank_reason"),
            source="regime_plan.blank_reason",
        )
        say("국면 플랜에서 배치 목표를 낼 수 없습니다.")
        if reason is not None:
            say(f"사유: {reason.render()}", reason)

    if block.get("build_phase") == SLEEVE_PHASE_PRE_BUILD:
        say("보유가 아직 없어 구축 전입니다 — 위 목표가 앞으로 채워야 할 배치입니다.")
    if all(actuals[s] is not None for s in SLEEVE_PLAN_ROWS):
        say(
            f"실보유는 단타 {actuals['DAY'].render()}% · 스윙 {actuals['SWING'].render()}% · "
            f"장투 {actuals['CORE'].render()}% · 현금 {actuals['CASH'].render()}% 입니다.",
            actuals["DAY"], actuals["SWING"], actuals["CORE"], actuals["CASH"],
        )
    if equity is not None:
        say(f"비중의 분모는 시가평가 자본 {equity.render()}원입니다.", equity)

    gaps = [
        row for row in block.get("rows") or []
        if row.get("gap_pp") is not None and row["gap_pp"] > 0.0
    ]
    if gaps:
        top = max(gaps, key=lambda row: row["gap_pp"])
        gap_pp = facts.add(
            "top_gap_pp", f"{top['label']} 목표 대비 부족(비중)", top["gap_pp"], unit="%p",
            source=f"regime_plan.targets.by_sleeve[{str(top['sleeve']).lower()}].pct",
        )
        gap_krw = facts.add(
            "top_gap_krw", f"{top['label']} 목표 대비 부족(금액)", top.get("gap_krw"), unit="KRW",
            source="equity_curve.equity_krw",
        )
        if gap_pp is not None and gap_krw is not None:
            say(
                f"가장 큰 갭 — {top['label']}: 목표까지 {gap_pp.render()}%p"
                f"({gap_krw.render()}원) 부족합니다.",
                gap_pp, gap_krw,
            )
    elif any(row.get("gap_pp") is not None for row in block.get("rows") or []):
        say("목표보다 부족한 슬리브는 없습니다.")

    unknown = block.get("unknown_sleeve") or {}
    if (_finite(unknown.get("value_krw")) or 0.0) > 0.0:
        unknown_value = facts.add(
            "unknown_sleeve_krw", "슬리브 미상 보유", unknown.get("value_krw"), unit="KRW",
            source="shadow_positions.market_value_krw",
        )
        if unknown_value is not None:
            say(
                f"슬리브 미상 보유 {unknown_value.render()}원은 어느 슬리브 갭에도 "
                "합산하지 않았습니다.",
                unknown_value,
            )
    split = block.get("split_source") or {}
    if split.get("split_basis") == "UNMEASURED_PRIOR":
        say("이 지평 분해 비율은 실측이 아니라 미측정 prior 이며 owner 결정 대기 상태입니다.")

    # ③ 자기검증: 문장의 숫자 토큰 ⊂ 그 문장이 인용한 fact 의 렌더 토큰.
    unsourced: set[str] = set()
    for text, ids in per_sentence:
        allowed: set[str] = set()
        for fact_id in ids:
            fact = facts.get(fact_id)
            if fact is not None:
                allowed |= _number_tokens(fact.render())
        unsourced |= _number_tokens(text) - allowed
    if unsourced:
        return {
            "schema": SLEEVE_NARRATIVE_SCHEMA,
            "health": BriefSectionHealth.EMPTY.value,
            "sentences": [], "cited_fact_ids": [], "facts": facts.rows(),
            "self_check": {
                "passed": False, "unsourced_tokens": sorted(unsourced),
                "rule": "문장의 모든 숫자 토큰은 그 문장이 인용한 fact 의 렌더 값에서 나와야 한다",
            },
            "authority": SLEEVE_NARRATIVE_AUTHORITY,
            "display_only": True,
            "display_only_note": SLEEVE_NARRATIVE_NOTE,
            "blank_reason": (
                "문장 자기검증 실패 — 인용 근거가 없는 숫자가 섞여 문장을 폐기했습니다"
                f"(토큰 {sorted(unsourced)})."
            ),
        }
    # VALID 은 **목표와 실보유가 둘 다 있을 때만**이다. 목표만 있고 자본을 못 읽은 상태를 VALID 로
    # 두면 부분 결손이 사유 없이 사라진다(``block["blank_reason"]`` 이 그 둘을 이미 합쳐 놓는다).
    valid = (
        status == SLEEVE_PLAN_OK and bool(sentences) and block.get("blank_reason") is None
    )
    return {
        "schema": SLEEVE_NARRATIVE_SCHEMA,
        "health": (
            BriefSectionHealth.VALID.value if valid else BriefSectionHealth.EMPTY.value
        ),
        "sentences": sentences,
        "cited_fact_ids": cited,
        "facts": facts.rows(),
        "self_check": {
            "passed": True, "unsourced_tokens": [],
            "rule": "문장의 모든 숫자 토큰은 그 문장이 인용한 fact 의 렌더 값에서 나와야 한다",
        },
        "authority": SLEEVE_NARRATIVE_AUTHORITY,
        "display_only": True,
        "display_only_note": SLEEVE_NARRATIVE_NOTE,
        "blank_reason": None if valid else (
            block.get("blank_reason") or "배치 목표가 없어 구축 계획 문장을 완성하지 못했습니다."
        ),
    }


def _review_index(review_block: dict[str, Any] | None) -> dict[str, dict[str, Any]]:
    """core 리뷰 블록 → 종목별 행 색인. 서술 조립기가 편입 계획 축을 붙일 때 쓰는 입력이며,
    :class:`~dashboard.position_narrative_reader.PositionNarrativeReader` 의 ``_review_index`` 와
    같은 규약(종목 문자열 키)이다 — 리뷰를 다시 읽지 않고 이미 만든 블록만 인덱싱한다."""
    rows = (review_block or {}).get("rows")
    if not isinstance(rows, list):
        return {}
    return {
        row["symbol"]: row
        for row in rows
        if isinstance(row, dict) and isinstance(row.get("symbol"), str) and row["symbol"]
    }


def _sleeve_narrative_health(
    position_count: int, coverage: dict[str, Any]
) -> dict[str, Any]:
    """서술 커버리지 2축(DK-18 S9-e — 분자 배선 완료).

    분자·분모는 전부 :func:`kr_narrative_coverage` 가 낸 값이고 여기서는 비율만 만든다(재판정 0).
    분모 0 이면 값은 ``None`` + 사유다 — 0/0 을 0% 로 적으면 "서술이 하나도 없다"로 읽힌다(원칙 D).
    조립이 거부된 포지션(``rejected``)은 분모에 남고 분자에서 빠진다(숨김 0).
    """
    denominator = coverage.get("denominator")
    denominator = denominator if isinstance(denominator, int) else 0
    blank = coverage.get("blank_reason")
    metrics: dict[str, Any] = {}
    for name, spec in SLEEVE_NARRATIVE_METRICS.items():
        numerator = coverage.get(spec["numerator_key"])
        numerator = numerator if isinstance(numerator, int) else None
        usable = denominator > 0 and numerator is not None
        metrics[name] = {
            "value": round(numerator / denominator * 100.0, 1) if usable else None,
            "unit": "%",
            "numerator": numerator if usable else None,
            "denominator": denominator if usable else None,
            "definition": spec["definition"],
            "blank_reason": None if usable else (
                blank or "서술 커버리지 분자를 세지 못했습니다(조립 payload 결손)."
            ),
        }
    return {
        "denominator_position_count": position_count,
        "basis": coverage.get("basis"),
        "assembled_count": coverage.get("assembled"),
        "rejected_count": coverage.get("rejected"),
        "metrics": metrics,
        # 분모가 두 경로에서 갈리면(표면 보유행 vs 서술 조립 대상) 숫자를 그대로 두고 사실만 남긴다.
        "denominator_divergence": (
            None if denominator == position_count
            else f"슬리브 표 보유행 {position_count}건 vs 서술 조립 대상 {denominator}건"
        ),
        "note": (
            "분자는 포지션 서술(position_narrative.v1)의 VALID 섹션에서 나옵니다 — 같은 값을 "
            "/api/position_narrative 가 행마다 보여 주며 이 카드가 다시 판정하지 않습니다. "
            "국장 보유행만 셉니다(미장은 별도 장부)."
        ),
    }


def _seed_sleeve_axis(sleeve_plan: dict[str, Any]) -> tuple[dict[str, Any], dict[str, Any]]:
    """시드 충전의 **슬리브 축**(by_sleeve · allocation_ratio). 갭은 :func:`_sleeve_plan` 것을 재사용.

    이 축은 기존 종목 목표 축(``shortfall_krw`` — 드리프트 표의 언더웨이트 합)과 **다른 축**이다.
    둘을 더하지 않는다: 종목 목표는 core 편입 원장에서, 슬리브 갭은 국면 플랜에서 온다.
    현금 슬리브는 배분 대상이 아니다 — 충전은 그 자체로 현금을 늘리므로 현금 갭을 충전 대상으로
    세면 같은 돈을 두 번 배분한다.
    """
    blank_reason = sleeve_plan.get("blank_reason")
    rows_by_sleeve = {row["sleeve"]: row for row in sleeve_plan.get("rows") or []}
    rows: list[dict[str, Any]] = []
    for sleeve, priority in sorted(SEED_SLEEVE_PRIORITY.items(), key=lambda item: item[1]):
        row = rows_by_sleeve.get(sleeve) or {}
        gap_krw = _finite(row.get("gap_krw"))
        rows.append({
            "sleeve": sleeve,
            "label": SLEEVE_PLAN_LABELS[sleeve],
            "priority": priority,
            "gap_pp": row.get("gap_pp"),
            "gap_krw": gap_krw,
            "needs_top_up": bool(gap_krw is not None and gap_krw > 0.0),
            "allocation_ratio": None,
            "fill_path": SEED_SLEEVE_FILL_PATH[sleeve],
            "blank_reason": row.get("blank_reason") if gap_krw is None else None,
        })
    positive = {
        row["sleeve"]: row["gap_krw"] for row in rows
        if row["gap_krw"] is not None and row["gap_krw"] > 0.0
    }
    by_sleeve = {
        "status": (
            TARGETS_STATUS_PRESENT
            if any(row["gap_krw"] is not None for row in rows) else TARGETS_STATUS_UNAVAILABLE
        ),
        "rows": rows,
        "note": (
            "우선순위는 운용 규율입니다(측정값 아님): core 는 적립 사다리가 자동 소비하고, "
            "스윙·단타는 예산만 확충합니다 — 종목·수량 배정은 진입 게이트 소관입니다."
        ),
        "blank_reason": (
            None if any(row["gap_krw"] is not None for row in rows)
            else (blank_reason or "슬리브 갭을 낼 수 없어 충전 배분을 계산하지 않았습니다.")
        ),
    }
    if not positive:
        allocation = {
            "basis": SEED_ALLOCATION_BASIS, "by_sleeve": {}, "total": None,
            "excluded": [SLEEVE_PLAN_CASH],
            "note": (
                "충전액 1원당 배분 비율입니다(합 = 1). 현금 슬리브는 제외합니다 — 충전 자체가 "
                "현금을 늘리므로 현금 갭을 배분 대상으로 세면 같은 돈을 두 번 셉니다."
            ),
            "blank_reason": (
                by_sleeve["blank_reason"]
                or "목표보다 부족한 슬리브가 없어 충전 배분이 정의되지 않습니다."
            ),
        }
        return by_sleeve, allocation
    total = math.fsum(positive.values())
    ratios = {sleeve: round(value / total, 6) for sleeve, value in positive.items()}
    # 반올림 잔차는 **가장 큰 몫**에 흡수시킨다(합 1 항등 — 잔차를 버리면 합이 1 이 아니다).
    largest = max(ratios, key=lambda sleeve: positive[sleeve])
    ratios[largest] = round(ratios[largest] + (1.0 - math.fsum(ratios.values())), 6)
    for row in rows:
        # 갭을 못 낸 슬리브는 0 이 아니라 None 이다("배분 안 함"과 "모름"은 다른 상태).
        row["allocation_ratio"] = (
            None if row["gap_krw"] is None else ratios.get(row["sleeve"], 0.0)
        )
    allocation = {
        "basis": SEED_ALLOCATION_BASIS,
        "by_sleeve": ratios,
        "total": round(math.fsum(ratios.values()), 6),
        "excluded": [SLEEVE_PLAN_CASH],
        "note": (
            "충전액 1원당 배분 비율입니다(합 = 1). 현금 슬리브는 제외합니다 — 충전 자체가 현금을 "
            "늘리므로 현금 갭을 배분 대상으로 세면 같은 돈을 두 번 셉니다."
        ),
        "blank_reason": None,
    }
    return by_sleeve, allocation


def _seed_advice(
    drift: dict[str, Any], holdings: _Holdings, core_block: dict[str, Any],
    sleeve_plan: dict[str, Any],
) -> dict[str, Any]:
    """KP-5d 시드 충전 조언 — **목표를 다 채우려면 얼마가 더 필요한가**.

    owner 발화(원문 — flow_V2/strategy/plan.md §운용 철학 재정의): *"익절을 하면 그돈으로 또
    다른종목 매수하고, 얼마 더 시드 충전해달라 조언도 … 계좌에 넣는 돈은 100프로로 알차게."*

    산식 3줄(전부 이미 해소된 값의 재사용 — 새 판독 0):
      · **언더웨이트 총액** = Σ max(0, 목표비중 - 현재비중) × 자본. 분자는 드리프트 표가 이미 낸
        행(``compute_drift`` 산출)이라 화면의 두 표가 서로 다른 부족분을 말하지 않는다.
      · **가용 현금** = 자본 - 보유평가액(기존 산식 — ``nav.cash_krw``·러너의 ``cash_krw`` 와 같은 자).
        섀도우에는 브로커 예수금이 없으므로 이것은 **미투입 명목자본**이다.
      · **부족분** = max(0, 언더웨이트 총액 - 현금).

    **슬리브 축(DK-18 S7 A4)**: 위 3줄은 *종목 목표* 축(드리프트 표)이고, ``by_sleeve``/
    ``allocation_ratio`` 는 *국면 플랜 슬리브* 축(:func:`_sleeve_plan` 의 갭)이다 — **두 축을 더하지
    않는다**(소스가 다른 두 부족분을 합치면 같은 돈을 두 번 센다). 슬리브 축은 "충전액 1원이 어디로
    가나"만 말하고 종목·수량은 배정하지 않는다(진입 게이트 소관). 월 적립 금액은 원장에 입출금 사건
    축이 없어 **산출하지 않는다**(:data:`SEED_DEPOSIT_AXIS` — 0 원으로 적으면 "적립을 안 했다"로
    읽힌다).

    ⚠️ 부족분은 **"다 채우려면"** 기준이다 — core 적립은 목표까지 트랜치로 나눠 들어가므로 오늘
    당장 그 금액이 필요한 것이 아니다. 그 사실을 문구로 함께 싣는다(급하게 읽히면 안 되는 숫자다).
    이 블록은 조언 텍스트만 만들고 주문·요청·이체를 만들지 않는다.
    """
    tranche_days = ((core_block.get("rebalance") or {}).get("tranche_days"))
    tranche_note = (
        "core 적립은 목표까지 "
        + (f"{int(tranche_days)}분할" if isinstance(tranche_days, int) and tranche_days > 0
           else "여러 날에 걸친 분할")
        + "로 나눠 들어가므로 이 금액이 오늘 당장 필요한 것은 아닙니다 — '다 채우려면' 기준입니다."
    )
    sleeve_rows, allocation = _seed_sleeve_axis(sleeve_plan)
    blank: dict[str, Any] = {
        "status": DRIFT_STATUS_UNAVAILABLE,
        # 슬리브 축은 드리프트(종목 목표) 판독과 **독립**이라 모든 반환 경로에 그대로 실린다 —
        # 목표 원장이 없어도 국면 플랜 갭은 말할 수 있다(한 소스 부재가 카드를 통째로 지우지 않는다).
        "by_sleeve": sleeve_rows,
        "allocation_ratio": allocation,
        "deposit_axis": dict(SEED_DEPOSIT_AXIS),
        "underweight_total_krw": None,
        "underweight_symbol_count": 0,
        "cash_krw": None,
        "equity_krw": drift.get("equity_krw"),
        "shortfall_krw": None,
        "recommendation": None,
        "headline": None,
        "tranche_note": tranche_note,
        "cash_source": holdings.source,
        "blank_reason": None,
    }
    status = drift.get("status")
    if status == DRIFT_STATUS_MISSING:
        return {
            **blank, "status": DRIFT_STATUS_MISSING,
            "blank_reason": (
                "편입한 목표가 없어 부족분을 낼 수 없습니다 — 편입 후 산출됩니다"
                "(목표가 없으면 '얼마가 모자란가'가 정의되지 않습니다)."
            ),
        }
    if status != DRIFT_STATUS_PRESENT:
        return {
            **blank, "status": status or DRIFT_STATUS_UNAVAILABLE,
            "blank_reason": drift.get("blank_reason") or (
                "목표 원장을 읽지 못해 부족분을 낼 수 없습니다."
            ),
        }
    equity = _finite(drift.get("equity_krw"))
    rows = drift.get("rows") or []
    if equity is None or equity <= 0.0:
        return {
            **blank, "status": DRIFT_STATUS_PRESENT,
            "blank_reason": drift.get("blank_reason") or (
                "총자본을 알 수 없어 부족분(비중 × 자본)을 낼 수 없습니다."
            ),
        }
    if not rows:
        return {
            **blank, "status": DRIFT_STATUS_PRESENT, "equity_krw": equity,
            "blank_reason": (
                "목표 집합에 종목이 없습니다 — 편입 후 산출됩니다."
            ),
        }
    gaps = []
    for row in rows:
        target_frac = _finite(row.get("target_frac")) or 0.0
        current_frac = _finite(row.get("current_frac")) or 0.0
        gap = target_frac - current_frac
        if gap > 0.0:
            gaps.append(gap * equity)
    underweight = round(math.fsum(gaps), 2)
    invested = math.fsum(holdings.values.values())
    # 음수 현금은 자본 < 보유평가 라는 뜻이고 그건 원장 자기모순이다 — 0 으로 접되 사유를 남긴다.
    raw_cash = round(equity - invested, 2)
    cash = max(0.0, raw_cash)
    shortfall = round(max(0.0, underweight - cash), 2)
    if shortfall > 0.0:
        recommendation, headline = "TOP_UP", (
            f"시드 충전 권고: {shortfall:,.0f}원(목표 채우기 부족분)"
        )
    else:
        recommendation, headline = "SUFFICIENT", (
            f"현금 {cash:,.0f}원으로 남은 목표({underweight:,.0f}원)를 다 채울 수 있습니다 — "
            "지금은 충전이 필요하지 않습니다."
        )
    return {
        **blank,
        "status": DRIFT_STATUS_PRESENT,
        "underweight_total_krw": underweight,
        "underweight_symbol_count": len(gaps),
        "cash_krw": cash,
        "equity_krw": equity,
        "shortfall_krw": shortfall,
        "recommendation": recommendation,
        "headline": headline,
        "blank_reason": (
            None if raw_cash >= 0.0
            else f"현금 산식이 음수({raw_cash:,.0f}원)입니다 — 자본보다 보유평가가 큰 상태라 "
                 "원장이 자기모순입니다(0 원으로 보고 부족분을 계산했습니다)."
        ),
    }


def _external_context_index(
    snapshot: dict[str, Any],
) -> tuple[dict[str, dict[str, Any]], dict[str, Any]]:
    """표면 ``external_context_features`` 섹션 → (종목별 축, 가용성 메타). **부재 = 정상 케이스**.

    이 축의 생산자는 외부 컨텍스트 신호층(별도 트랙)이다. 그 트랙이 아직 안 돌았거나 꺼져 있으면
    섹션 자체가 없고, 그때는 **이 축만 빠지고** 나머지 근거 축과 슬레이트는 그대로 산출된다 —
    한 소스 부재가 카드를 통째로 지우지 않는다.

    스키마가 :data:`EXTERNAL_CONTEXT_SCHEMA` 가 아니면 값을 **읽지 않는다**: 모양을 모르는 숫자를
    점수로 쓰면 화면이 정체불명의 값을 근거라고 말하게 된다(§A 추정 금지). 그 사실은 사유로 남는다.
    """
    section = snapshot.get(EXTERNAL_CONTEXT_SECTION)
    if not isinstance(section, dict):
        return {}, {
            "available": False,
            "schema": None,
            "row_count": 0,
            "as_of": None,
            "blank_reason": (
                "외부 컨텍스트 신호(external_context_features) 섹션이 표면 스냅샷에 없습니다 — "
                "그 생산자가 아직 돌지 않았습니다(이 축만 빠지고 나머지 근거는 그대로입니다)."
            ),
        }
    schema = section.get("schema") if isinstance(section.get("schema"), str) else None
    as_of = section.get("as_of") or section.get("generated_at_utc")
    as_of = as_of if isinstance(as_of, str) else None
    if schema != EXTERNAL_CONTEXT_SCHEMA:
        return {}, {
            "available": False,
            "schema": schema,
            "row_count": 0,
            "as_of": as_of,
            "blank_reason": (
                f"외부 컨텍스트 섹션 스키마가 {schema!r} 라 {EXTERNAL_CONTEXT_SCHEMA!r} 계약과 "
                "달라 값을 읽지 않았습니다(모양을 모르는 숫자를 근거로 쓰지 않습니다)."
            ),
        }
    index: dict[str, dict[str, Any]] = {}
    for row in section.get("rows") or []:
        if not isinstance(row, dict):
            continue
        symbol = row.get("symbol")
        if not isinstance(symbol, str) or not symbol.strip():
            continue
        score = _finite(row.get("aggregate_score"))
        coverage = _finite(row.get("coverage"))
        quality = row.get("quality_status")
        index.setdefault(symbol.strip(), {
            "aggregate_score": score,
            "coverage": coverage,
            "quality_status": quality if isinstance(quality, str) else None,
        })
    return index, {
        "available": bool(index),
        "schema": schema,
        "row_count": len(index),
        "as_of": as_of,
        "blank_reason": (
            None if index
            else (
                section.get("blank_reason")
                if isinstance(section.get("blank_reason"), str)
                else "외부 컨텍스트 섹션에 종목 행이 없습니다."
            )
        ),
    }


def _deep_evidence_index(snapshot: dict[str, Any]) -> dict[str, dict[str, Any]]:
    """분석 스토어 투영 → 종목별 **2층(SC-3 DART 정본) 밸류·퀄리티 percentile**.

    소스는 ``company_analysis.items[].context.screen.deep`` 하나다(SC-4 가 표면 export 시점에 붙이는
    횡단면 맥락). 1층 percentile 은 여기서 읽지 않는다 — 이 판독기는 같은 값을
    :class:`_ScreenIndex` 에서 이미 뽑았고, 같은 숫자를 두 소스에서 읽으면 한 카드 안에서 두 진실이
    생긴다(§7-8③). 2층은 상위 N 만 다시 재므로 대부분의 종목에 **없는 것이 정상**이다.
    """
    section = snapshot.get("company_analysis")
    section = section if isinstance(section, dict) else {}
    index: dict[str, dict[str, Any]] = {}
    for item in section.get("items") or []:
        if not isinstance(item, dict):
            continue
        symbol = item.get("symbol")
        if not isinstance(symbol, str) or not symbol.strip():
            continue
        context = item.get("context")
        screen = context.get("screen") if isinstance(context, dict) else None
        deep = screen.get("deep") if isinstance(screen, dict) else None
        if not isinstance(deep, dict):
            continue
        families = deep.get("family_scores")
        families = families if isinstance(families, dict) else {}
        value_pctl = _finite(families.get(FAMILY_VALUE))
        quality_pctl = _finite(families.get(FAMILY_QUALITY))
        if value_pctl is None and quality_pctl is None:
            continue
        index.setdefault(symbol.strip(), {
            "value_pctl": value_pctl,
            "quality_pctl": quality_pctl,
            "rank": deep.get("rank"),
            "composite_score": _finite(deep.get("composite_score")),
            "trading_date": (
                deep.get("trading_date") if isinstance(deep.get("trading_date"), str) else None
            ),
        })
    return index


def _selection_evidence(
    symbol: str,
    *,
    facts: _ScreenFacts | None,
    screen_trading_date: str | None,
    deep: dict[str, Any] | None,
    sector: str | None,
    sector_source: str | None,
    external: dict[str, Any] | None,
    external_as_of: str | None,
    absent_reason: str | None,
) -> dict[str, Any]:
    """한 종목의 **"왜 이 종목인가"** — 사용한 축과 그 값(축이 없으면 없다고 말한다).

    ``axes`` 는 화면·LLM 이 그대로 읽는 근거 목록이고 행마다 ``source``/``as_of`` 를 각인한다.
    1층(:data:`EVIDENCE_SOURCE_SCREEN_L1`)과 2층 정본(:data:`EVIDENCE_SOURCE_SCREEN_L2`)은
    **병기**한다 — 2층이 1층을 덮어쓰면 무엇이 교정됐는지 화면에서 사라진다(SC-4 규약과 동일).

    축이 하나도 없으면 상태는 :data:`EVIDENCE_STATUS_INSUFFICIENT` 이고 **그래도 행은 남는다** —
    근거가 없다는 사실 자체가 사용자가 봐야 할 정보라 후보를 조용히 지우지 않는다.

    percentile 은 0~100 **등수**이지 z-score 도 기대수익률도 아니다(계약 docstring) — 값에 단위
    라벨(``PERCENTILE``)을 붙여 화면이 이것을 수익률처럼 읽지 못하게 한다.
    """
    axes: list[dict[str, Any]] = []

    def _add(axis: str, label: str, value: Any, unit: str, source: str, as_of: str | None) -> None:
        if value is None:
            return
        axes.append({
            "axis": axis, "label": label, "value": value,
            "unit": unit, "source": source, "as_of": as_of,
        })

    value_pctl = facts.value_pctl if facts is not None else None
    quality_pctl = facts.quality_pctl if facts is not None else None
    momentum_pctl = facts.momentum_pctl if facts is not None else None
    _add(
        EVIDENCE_AXIS_VALUE, "밸류(산업내 percentile · 1층)", value_pctl,
        "PERCENTILE", EVIDENCE_SOURCE_SCREEN_L1, screen_trading_date,
    )
    _add(
        EVIDENCE_AXIS_QUALITY, "퀄리티 대용(산업내 percentile · 1층)", quality_pctl,
        "PERCENTILE", EVIDENCE_SOURCE_SCREEN_L1, screen_trading_date,
    )
    _add(
        EVIDENCE_AXIS_MOMENTUM, "중간 모멘텀 12-7(산업내 percentile · 1층)", momentum_pctl,
        "PERCENTILE", EVIDENCE_SOURCE_SCREEN_L1, screen_trading_date,
    )
    deep_value = deep.get("value_pctl") if deep else None
    deep_quality = deep.get("quality_pctl") if deep else None
    deep_asof = deep.get("trading_date") if deep else None
    _add(
        EVIDENCE_AXIS_DEEP_VALUE, "밸류(DART 정본 재무 · 2층)", deep_value,
        "PERCENTILE", EVIDENCE_SOURCE_SCREEN_L2, deep_asof,
    )
    _add(
        EVIDENCE_AXIS_DEEP_QUALITY, "퀄리티(DART 정본 재무 · 2층)", deep_quality,
        "PERCENTILE", EVIDENCE_SOURCE_SCREEN_L2, deep_asof,
    )
    _add(
        EVIDENCE_AXIS_SECTOR, "업종", sector or None, "LABEL",
        sector_source or EVIDENCE_SOURCE_SECTOR_INDEX, None,
    )
    external_score = external.get("aggregate_score") if external else None
    _add(
        EVIDENCE_AXIS_EXTERNAL, "외부 컨텍스트 종합(제공자 정의 척도)", external_score,
        "SCORE", EVIDENCE_SOURCE_EXTERNAL, external_as_of,
    )
    cautions = [
        {"flag": flag, "label": SCREEN_FLAG_LABELS.get(flag, flag)}
        for flag in (facts.flags if facts is not None else ())
    ]
    status = EVIDENCE_STATUS_PRESENT if axes else EVIDENCE_STATUS_INSUFFICIENT
    return {
        "symbol": symbol,
        "status": status,
        "axes": axes,
        "axis_count": len(axes),
        # 평탄 접근(화면 편의) — 위 ``axes`` 와 **같은 값**이고 새 계산이 아니다.
        "value_pctl": value_pctl,
        "quality_pctl": quality_pctl,
        "momentum_pctl": momentum_pctl,
        "deep_value_pctl": deep_value,
        "deep_quality_pctl": deep_quality,
        "percentile_basis": facts.percentile_basis if facts is not None else None,
        "sector_group_size": facts.sector_group_size if facts is not None else None,
        "sector": sector or None,
        "sector_source": (sector_source if sector else None),
        "external_score": external_score,
        "external_coverage": external.get("coverage") if external else None,
        "external_quality_status": external.get("quality_status") if external else None,
        "cautions": cautions,
        "blank_reason": (
            None if axes
            else (
                absent_reason
                or f"{symbol}: 로컬 산출물(스크린 1·2층·섹터 색인·외부 컨텍스트) 어디에도 이 종목의 "
                   "선별 축이 없습니다 — 근거 부족으로 표기만 하고 제외하지 않습니다."
            )
        ),
    }


def _evidence_sector(
    symbol: str,
    facts: _ScreenFacts | None,
    sector_index: dict[str, str],
    *,
    prefer_screen: bool,
) -> tuple[str | None, str | None]:
    """(섹터 라벨, 출처) — **두 분류체계를 섞지 않도록** 축마다 기준 소스를 고정한다.

    라벨 소스는 둘이고 어휘가 다르다: 계약 색인
    (:func:`~trade.shared.contracts.portfolio_ledger.sector_by_symbol` — 보유행·분석 identity, 예
    "전기·전자")과 스크린 행의 KIS 업종 마스터(예 "반도체"). 한 목록 안에서 두 어휘를 섞으면 **같은
    산업이 다른 이름으로 두 칸을 차지해** 섹터 캡이 조용히 새고, 비중 합계도 두 갈래로 갈린다
    (§7-8③ 소스 이원화 — "현재 무해"로 넘기지 않는다).

    그래서 ``prefer_screen`` 으로 기준을 고정한다: 후보 슬레이트는 **전원이 스크린 행**이라 스크린
    어휘가 유일하게 전수 커버되고(캡이 성립), 보유 근거표는 섹터 노출 카드와 같은 계약 색인 어휘를
    쓴다(같은 화면 두 합계 금지). 어느 쪽이든 폴백을 쓰면 그 사실이 출처 라벨로 드러난다.
    """
    contract = sector_index.get(symbol)
    contract = contract.strip() if isinstance(contract, str) and contract.strip() else None
    screen_sector = facts.sector if facts is not None else ""
    screen_sector = (
        screen_sector.strip()
        if isinstance(screen_sector, str) and screen_sector.strip() else None
    )
    order = (
        ((screen_sector, EVIDENCE_SOURCE_SCREEN_SECTOR), (contract, EVIDENCE_SOURCE_SECTOR_INDEX))
        if prefer_screen
        else ((contract, EVIDENCE_SOURCE_SECTOR_INDEX), (screen_sector, EVIDENCE_SOURCE_SCREEN_SECTOR))
    )
    for label, source in order:
        if label is not None:
            return label, source
    return None, None


def _held_weight_by_screen_sector(
    rows: list[dict[str, Any]], screen: _ScreenIndex
) -> tuple[dict[str, float], int]:
    """보유 비중을 **스크린 업종 어휘**로 합산 → (섹터→비중%, 그 어휘를 아는 보유 수).

    섹터 노출 카드의 합계는 계약 색인 어휘라(:func:`sector_by_symbol`) 후보 행의 스크린 어휘와 그대로
    비교할 수 없다. "이 후보의 섹터에 이미 몇 % 들고 있나"를 **같은 어휘로** 답하려면 보유 쪽도 그
    어휘로 한 번 더 세야 한다 — 새 분류가 아니라 이미 스냅샷에 있는 라벨의 재집계다.

    스크린에 없는 보유는 이 합계에서 빠지므로 **커버 수를 함께 돌려준다**(부분 합계를 전체처럼
    보이지 않게 — 소비자가 그 수를 payload 에 싣는다).
    """
    totals: dict[str, float] = {}
    known = 0
    for row in rows:
        facts = screen.facts.get(str(row.get("symbol") or ""))
        label = facts.sector.strip() if facts is not None and facts.sector.strip() else ""
        weight = _finite(row.get("weight_pct"))
        if not label or weight is None:
            continue
        known += 1
        totals[label] = round(totals.get(label, 0.0) + weight, 4)
    return totals, known


def _candidate_slate(
    screen: _ScreenIndex,
    *,
    held_symbols: set[str],
    target_symbols: set[str],
    sector_index: dict[str, str],
    held_sector_weight_pct: dict[str, float],
    held_sector_known: int,
    deep_index: dict[str, dict[str, Any]],
    external_index: dict[str, dict[str, Any]],
    external_meta: dict[str, Any],
) -> dict[str, Any]:
    """편입 후보 슬레이트 = **스크린 순위 그대로 + 미보유/미목표 필터 + 섹터 캡**(ADVISORY_ONLY).

    산출 계약:

      · **순위는 스크린 복합점수 순서 그대로**다(재정렬·재가중 0). 이 판독기는 점수를 만들지 않는다.
      · **필터**는 "이미 보유·목표인 종목 제외" 하나(같은 자리를 두 번 제안하지 않는다).
      · **캡**은 슬레이트 안 동일 섹터 :data:`COMPOSITION_SLATE_SECTOR_CAP` 종목·총
        :data:`COMPOSITION_SLATE_MAX_NAMES` 종목이다. 캡에 걸린 후보는 **버리지 않고** 사유와 함께
        ``deferred`` 로 남는다(숨김 금지 — §3-O ⑤).
      · 섹터를 모르는 후보는 캡을 **적용하지 않는다**(모르는 것을 같은 섹터라고 단정하지 않는다).
        그 사실은 행의 ``sector_capped=false`` 와 note 로 드러난다.
      · 섹터 라벨은 **스크린 업종 어휘 하나로** 통일한다(:func:`_evidence_sector`) — 두 분류체계를
        섞으면 같은 산업이 다른 이름으로 두 칸을 차지해 캡이 조용히 샌다. 그 어휘로 잰 **보유
        비중**(``held_sector_weight_pct``)을 행마다 실어 "이 섹터에 이미 얼마나 있나"를 같은 자로
        답한다(커버 수 = ``held_sector_known_count``).
      · 각 행에 **근거 축**(:func:`_selection_evidence`)을 붙인다. 축이 하나도 없으면 상태만
        ``INSUFFICIENT`` 이고 후보에서 빠지지는 않는다.

    **사이징·주문·요청을 만들지 않는다**: 이 목록은 "분석해볼 자리"이고 편입·비중 확정은 사람이
    분석 화면 편입 폼에서 한다.
    """
    rows: list[dict[str, Any]] = []
    deferred: list[dict[str, Any]] = []
    sector_counts: dict[str, int] = {}
    pool_count = 0
    scanned = 0
    unknown_sector_rows = 0
    fallback_label_rows = 0   # 스크린 어휘가 없어 계약 색인 라벨로 채운 행(캡 어휘 혼합 경고용)
    if screen.status == SCREEN_RANKED:
        ordered = sorted(screen.ranks.items(), key=lambda item: item[1][0])
        for symbol, (rank, score) in ordered:
            if symbol in held_symbols or symbol in target_symbols:
                continue
            # 풀 크기는 상한과 무관하게 **전수**를 센다(잘린 사실이 숨지 않는다).
            pool_count += 1
            slate_full = len(rows) >= COMPOSITION_SLATE_MAX_NAMES
            if scanned >= COMPOSITION_SLATE_SCAN_LIMIT or (
                slate_full and len(deferred) >= COMPOSITION_SLATE_MAX_NAMES
            ):
                continue
            scanned += 1
            facts = screen.facts.get(symbol)
            sector, sector_source = _evidence_sector(
                symbol, facts, sector_index, prefer_screen=True
            )
            if sector_source == EVIDENCE_SOURCE_SECTOR_INDEX:
                fallback_label_rows += 1
            evidence = _selection_evidence(
                symbol,
                facts=facts,
                screen_trading_date=screen.trading_date,
                deep=deep_index.get(symbol),
                sector=sector,
                sector_source=sector_source,
                external=external_index.get(symbol),
                external_as_of=external_meta.get("as_of"),
                absent_reason=None,
            )
            cell = {
                # 하위호환 3키(화면 칩이 읽는 것) — 이름·근거는 additive 다.
                "symbol": symbol,
                "rank": rank,
                "score": score,
                "name": (facts.name if facts is not None and facts.name else symbol),
                "sector": sector,
                "sector_source": sector_source,
                "sector_capped": sector is not None,
                # 같은 어휘로 잰 보유 비중만 싣는다(다른 분류의 합계를 이 자리에 넣지 않는다).
                "held_sector_weight_pct": (
                    held_sector_weight_pct.get(sector)
                    if sector is not None and sector_source == EVIDENCE_SOURCE_SCREEN_SECTOR
                    else None
                ),
                "held_sector_known_count": held_sector_known,
                "evidence": evidence,
            }
            if slate_full:
                # 슬레이트가 찼다고 다음 순위를 지우지 않는다 — "다음 차례"를 사유와 함께 보인다.
                deferred.append({
                    **cell,
                    "deferred_reason": SLATE_DEFER_MAX_NAMES,
                    "deferred_note": (
                        f"제안 상한 {COMPOSITION_SLATE_MAX_NAMES}종목이 차서 다음 차례로 "
                        "남겼습니다(후보 자체를 버린 것이 아닙니다)."
                    ),
                })
                continue
            if sector is not None and sector_counts.get(sector, 0) >= COMPOSITION_SLATE_SECTOR_CAP:
                deferred.append({
                    **cell,
                    "deferred_reason": SLATE_DEFER_SECTOR_CAP,
                    "deferred_note": (
                        f"제안 내 '{sector}' 섹터가 이미 {COMPOSITION_SLATE_SECTOR_CAP}종목이라 "
                        "다음 순위로 넘겼습니다(후보 자체를 버린 것이 아닙니다)."
                    ),
                })
                continue
            if sector is None:
                unknown_sector_rows += 1
            else:
                sector_counts[sector] = sector_counts.get(sector, 0) + 1
            rows.append(cell)
    if rows:
        blank = None
    elif screen.status == SCREEN_RANKED:
        blank = "최신 스크린 상위가 모두 이미 보유·목표에 있습니다."
    else:
        blank = screen.error or "core 스크린 스냅샷 부재 — 벌크 백필 후 생성됩니다."
    notes = [
        "스크린 점수는 산업내 percentile 의 가중평균(등수)이지 기대수익률이 아닙니다 — "
        "편입 후보 참고이지 매수 신호가 아닙니다.",
    ]
    if rows:
        notes.append(
            f"제약: 동일 섹터 최대 {COMPOSITION_SLATE_SECTOR_CAP}종목 · 총 "
            f"{COMPOSITION_SLATE_MAX_NAMES}종목. **표시 관례이지 측정된 최적값이 아닙니다** — "
            "캡에 걸린 후보는 아래 보류 목록에 사유와 함께 남습니다."
        )
    if unknown_sector_rows:
        notes.append(
            f"섹터 미상 {unknown_sector_rows}종목에는 섹터 캡을 적용하지 않았습니다 — 모르는 업종을 "
            "같은 섹터로 단정하지 않습니다(분석을 생성하면 채워집니다)."
        )
    if fallback_label_rows:
        notes.append(
            f"{fallback_label_rows}종목은 스크린 업종이 비어 분석 identity 업종 라벨로 채웠습니다 — "
            "두 분류의 어휘가 달라 그 행끼리는 섹터 캡이 겹치지 않을 수 있습니다(보유 비중 비교도 "
            "그 행에서는 생략합니다)."
        )
    insufficient = sum(
        1 for row in rows if row["evidence"]["status"] == EVIDENCE_STATUS_INSUFFICIENT
    )
    if insufficient:
        notes.append(
            f"근거 축이 하나도 없는 후보 {insufficient}종목은 '근거 부족'으로 표기만 하고 "
            "목록에서 빼지 않았습니다."
        )
    return {
        # ── 하위호환 키(기존 소비자) ────────────────────────────────────────────────
        "status": screen.status,
        "trading_date": screen.trading_date,
        "ranked_count": screen.total or None,
        "market": REVIEW_SCREEN_MARKET,
        "rows": rows,
        "note": notes[0],
        "blank_reason": blank,
        # ── additive: 제약 명시 + 보류 사유 ─────────────────────────────────────────
        "sector_cap": COMPOSITION_SLATE_SECTOR_CAP,
        "max_names": COMPOSITION_SLATE_MAX_NAMES,
        "scan_limit": COMPOSITION_SLATE_SCAN_LIMIT,
        "pool_count": pool_count,
        "scanned_count": scanned,
        "deferred": deferred[:COMPOSITION_SLATE_MAX_NAMES],
        "deferred_count": len(deferred),
        "insufficient_evidence_count": insufficient,
        "sector_label_source": EVIDENCE_SOURCE_SCREEN_SECTOR,
        "held_sector_known_count": held_sector_known,
        "notes": notes,
        "external_context": external_meta,
    }


def _holdings_evidence(
    rows: list[dict[str, Any]],
    *,
    screen: _ScreenIndex,
    sector_index: dict[str, str],
    deep_index: dict[str, dict[str, Any]],
    external_index: dict[str, dict[str, Any]],
    external_meta: dict[str, Any],
) -> dict[str, Any]:
    """**보유 축의 같은 근거 표** — "지금 들고 있는 것들은 무슨 근거로 이 자리에 있나".

    후보 슬레이트와 **같은 함수**(:func:`_selection_evidence`)로 만든다: 후보는 축이 있고 보유는
    없는 비대칭이 생기면 화면이 신규만 근거 있는 것처럼 보이게 한다. 스크린에서 이탈한 보유는
    1층 축이 비고(그 사유가 그대로 실린다) 2층·섹터·외부 축은 살아남는다.

    ⚠️ 축이 빠졌다는 것은 **매도 신호가 아니다** — 기계 매도는 계획(``ExitThesis``) 도달만 따르고,
    이 표는 사람이 읽는 관측이다.
    """
    evidence_rows: list[dict[str, Any]] = []
    for row in rows[:COMPOSITION_MAX_EVIDENCE_ROWS]:
        symbol = str(row.get("symbol") or "")
        if not symbol:
            continue
        facts = screen.facts.get(symbol)
        # 보유 축은 섹터 노출 카드와 **같은 계약 색인 어휘**를 쓴다(같은 화면 두 합계 금지).
        sector, sector_source = _evidence_sector(
            symbol, facts, sector_index, prefer_screen=False
        )
        absent = None
        if facts is None:
            absent = (
                screen.error
                or (
                    f"최신 스크린({screen.trading_date})의 랭킹에 없어 1층 축이 없습니다."
                    if screen.status == SCREEN_RANKED
                    else "core 스크린 스냅샷이 없어 1층 축을 낼 수 없습니다."
                )
            )
        cell = _selection_evidence(
            symbol,
            facts=facts,
            screen_trading_date=screen.trading_date,
            deep=deep_index.get(symbol),
            sector=sector,
            sector_source=sector_source,
            external=external_index.get(symbol),
            external_as_of=external_meta.get("as_of"),
            absent_reason=absent,
        )
        rank = screen.ranks.get(symbol)
        evidence_rows.append({
            **cell,
            "name": row.get("name") or symbol,
            "weight_pct": row.get("weight_pct"),
            "screen_rank": rank[0] if rank is not None else None,
            "screen_score": rank[1] if rank is not None else None,
        })
    insufficient = sum(
        1 for row in evidence_rows if row["status"] == EVIDENCE_STATUS_INSUFFICIENT
    )
    return {
        "status": (
            COMPOSITION_STATUS_PRESENT if evidence_rows else COMPOSITION_STATUS_MISSING
        ),
        "rows": evidence_rows,
        "row_count": len(evidence_rows),
        "held_count": len(rows),
        "truncated": len(rows) > len(evidence_rows),
        "insufficient_count": insufficient,
        "axis_note": (
            "축은 로컬 산출물 조인뿐입니다 — 1층 스크린 percentile(산업내 등수) · 2층 DART 정본 "
            "재무 · 섹터 색인 · 외부 컨텍스트 신호. **새 점수·새 가중을 만들지 않습니다.**"
        ),
        "external_context": external_meta,
        "blank_reason": (
            None if evidence_rows else "보유가 없어 근거 표를 만들 수 없습니다."
        ),
    }


def _composition_advice(
    concentration: dict[str, Any],
    targets: dict[str, Any],
    snapshot: dict[str, Any],
    screen: _ScreenIndex,
) -> dict[str, Any]:
    """DK-5 구성 조언 — **제약 관측 + 등가중 참고선 + 선별 근거**(ADVISORY_ONLY · 주문·집행 무접촉).

    산출 계약(무엇을 하고 무엇을 하지 않는가):

      **한다** — ①계약 캡 관측(단일 캡·5/10/40·HHI) ②등가중 편차 ③섹터 노출 관측 ④편입 후보
      슬레이트(스크린 순위 **그대로** + 미보유/미목표 필터 + 섹터 캡·종목 수 캡) ⑤후보·보유 양쪽에
      **근거 축**(1층 스크린 percentile · 2층 DART 정본 · 섹터 · 외부 컨텍스트)을 값·출처·as-of 와
      함께 부착.

      **하지 않는다** — 새 점수·새 가중 공식 발명(순위·필터·캡만 얹는다) · 기대수익·리스크 추정 ·
      **사이징**(수량·금액을 산출하지 않는다) · 주문·편입 요청·원장 쓰기(이 payload 의 어떤 필드도
      집행기·job 층의 입력이 아니다 — 확정은 사람이 분석 화면 편입 폼에서 한다) · 후보 제외
      (근거가 없으면 '근거 부족'으로 **표기**하고 목록에는 남긴다) · 데이터 수집(로컬 산출물 조인뿐,
      네트워크 0).

    **가중은 등가중 그대로다**: 평균수익 추정에 기반한 최적 가중(mean-variance)은 추정오차가
    분산·공분산 오차보다 한 자릿수 크게 지배해 표본외에서 1/N 을 못 이긴다(DeMiguel·Garlappi·Uppal
    2009). 그래서 근거 축은 **무엇을 볼지의 순서·제약**에만 쓰고 비중 계산에는 넣지 않는다 —
    측정 없는 가중 변경 금지(§G).

    임계 SSOT = 계약 상수(:mod:`trade.shared.contracts.portfolio_ledger`)이고, 종목→섹터 조인도 같은
    계약 모듈의 :func:`~trade.shared.contracts.portfolio_ledger.sector_by_symbol` 단일 구현이다(DK-5 ⓐ
    2026-08-17 — 구 대시보드/LLM 두 벌 구현 승격). 스크린 후보는 그 색인에 없으므로(보유도 분석도
    안 한 종목) 그때만 스크린 업종 마스터로 폴백하고 출처를 각인한다(:func:`_slate_sector`). 단,
    **섹터 20~25% 는 계약도 문헌도 아니고 업계 관례**라 위반 판정을 만들지 않고 참고선으로만 그린다.
    슬레이트 섹터 캡 :data:`COMPOSITION_SLATE_SECTOR_CAP` 도 같은 등급의 **표시 관례**다.

    분모는 :meth:`PortfolioReader._concentration` 이 이미 해소한 **자본 기준 비중**(``weight_pct``)이다
    — 같은 화면의 두 카드가 다른 분모를 쓰지 않는다(집중도 카드가 SSOT · 재계산 0).
    """
    cap_pct = round(SINGLE_NAME_ENTRY_CAP_FRAC * 100.0, 4)
    near_pct = round(cap_pct * COMPOSITION_NEAR_CAP_FRAC_OF_CAP, 4)
    concentrated_pct = round(CONCENTRATED_NAME_FRAC * 100.0, 4)
    concentrated_cap_pct = round(CONCENTRATED_TOTAL_CAP_FRAC * 100.0, 4)
    rows = [
        row for row in (concentration.get("rows") or [])
        if isinstance(row, dict) and _finite(row.get("weight_pct")) is not None
    ]
    held_symbols = {
        str(row.get("symbol")) for row in (concentration.get("rows") or [])
        if isinstance(row, dict) and isinstance(row.get("symbol"), str)
    }
    target_rows = [
        row for row in (targets.get("rows") or [])
        if isinstance(row, dict) and _finite(row.get("target_weight_frac")) is not None
    ]
    target_symbols = {str(row.get("symbol")) for row in target_rows}

    constraints: dict[str, Any] = {
        "single_name_cap_pct": cap_pct,
        "near_cap_pct": near_pct,
        "near_frac_of_cap": COMPOSITION_NEAR_CAP_FRAC_OF_CAP,
        "over_cap_rows": [],
        "near_cap_rows": [],
        "concentrated_name_threshold_pct": concentrated_pct,
        "concentrated_total_cap_pct": concentrated_cap_pct,
        "concentrated_sum_pct": None,
        "concentrated_symbol_count": 0,
        "concentrated_over_cap": False,
        "hhi": concentration.get("hhi"),
        "effective_positions": concentration.get("effective_positions"),
        "contract_note": (
            f"단일 {cap_pct:g}% 캡과 5/10/40(>{concentrated_pct:g}% 종목 합 ≤ "
            f"{concentrated_cap_pct:g}%)은 목표 원장 계약이 **목표비중**에 강제하는 값입니다. "
            "이 표는 **실보유** 비중이라 계약의 강제 대상이 아니며 관측입니다 — 평가익으로 자란 "
            "비중을 기계가 강제로 팔지 않습니다."
        ),
        "blank_reason": (
            None if rows
            else (concentration.get("blank_reason") or "자본 기준 비중을 낼 수 없어 제약을 관측할 수 없습니다.")
        ),
    }
    if rows:
        ordered = sorted(rows, key=lambda row: _finite(row["weight_pct"]) or 0.0, reverse=True)
        for row in ordered:
            weight = _finite(row["weight_pct"]) or 0.0
            cell = {
                "symbol": row.get("symbol"),
                "name": row.get("name") or row.get("symbol"),
                "weight_pct": round(weight, 4),
                "over_cap_pp": round(weight - cap_pct, 4),
            }
            if weight > cap_pct:
                constraints["over_cap_rows"].append(cell)
            elif weight >= near_pct:
                constraints["near_cap_rows"].append(cell)
        concentrated_sum = math.fsum(
            _finite(row["weight_pct"]) or 0.0 for row in ordered
            if (_finite(row["weight_pct"]) or 0.0) > concentrated_pct
        )
        constraints.update({
            "concentrated_sum_pct": round(concentrated_sum, 4),
            "concentrated_symbol_count": sum(
                1 for row in ordered if (_finite(row["weight_pct"]) or 0.0) > concentrated_pct
            ),
            "concentrated_over_cap": concentrated_sum > concentrated_cap_pct,
        })

    sector_index = sector_by_symbol(snapshot)
    by_sector: dict[str, list[float]] = {}
    unknown_symbols: list[str] = []
    unknown_weight = 0.0
    for row in rows:
        symbol = str(row.get("symbol") or "")
        weight = _finite(row["weight_pct"]) or 0.0
        sector = sector_index.get(symbol)
        if sector is None:
            unknown_symbols.append(symbol)
            unknown_weight += weight
            continue
        by_sector.setdefault(sector, []).append(weight)
    sector_rows = sorted(
        (
            {
                "sector": sector,
                "weight_pct": round(math.fsum(items), 4),
                "symbol_count": len(items),
            }
            for sector, items in by_sector.items()
        ),
        key=lambda row: row["weight_pct"], reverse=True,
    )
    sectors = {
        "rows": sector_rows[:COMPOSITION_MAX_SECTOR_ROWS],
        "sector_count": len(sector_rows),
        "known_symbol_count": len(rows) - len(unknown_symbols),
        "unknown_symbol_count": len(unknown_symbols),
        "unknown_weight_pct": round(unknown_weight, 4) if unknown_symbols else None,
        "convention_low_pct": COMPOSITION_SECTOR_CONVENTION_PCT[0],
        "convention_high_pct": COMPOSITION_SECTOR_CONVENTION_PCT[1],
        "convention_note": (
            f"섹터 {COMPOSITION_SECTOR_CONVENTION_PCT[0]:g}~"
            f"{COMPOSITION_SECTOR_CONVENTION_PCT[1]:g}% 선은 **업계 관례이지 측정 근거가 아닙니다** "
            "— 위반 판정을 만들지 않고 참고선으로만 표시합니다."
        ),
        "blank_reason": (
            None if sector_rows
            else (
                "보유 종목의 섹터를 하나도 알 수 없습니다 — 해당 종목의 CompanyAnalysis 가 표면 "
                "스냅샷에 없습니다(섹터를 추정하지 않습니다)."
                if rows else "자본 기준 비중이 없어 섹터 노출을 낼 수 없습니다."
            )
        ),
    }
    if unknown_symbols and sector_rows:
        sectors["unknown_note"] = (
            f"섹터 미상 {len(unknown_symbols)}종목(비중 합 {unknown_weight:.2f}%)은 아래 표에서 "
            "빠져 있습니다 — 분석을 생성하면 채워집니다."
        )

    if target_rows:
        budget = math.fsum(_finite(row["target_weight_frac"]) or 0.0 for row in target_rows)
        equal_frac = budget / len(target_rows)
        deviations = sorted(
            (
                {
                    "symbol": row.get("symbol"),
                    "name": row.get("name") or row.get("symbol"),
                    "target_weight_frac": _finite(row["target_weight_frac"]),
                    "equal_weight_frac": round(equal_frac, 8),
                    "deviation_pp": round(
                        ((_finite(row["target_weight_frac"]) or 0.0) - equal_frac) * 100.0, 4
                    ),
                }
                for row in target_rows
            ),
            key=lambda row: abs(row["deviation_pp"]), reverse=True,
        )
        equal_weight = {
            "mode": "VS_TARGETS",
            "target_count": len(target_rows),
            "target_budget_frac": round(budget, 8),
            "equal_weight_frac": round(equal_frac, 8),
            "rows": deviations[:COMPOSITION_MAX_DEVIATION_ROWS],
            # 이름 그대로 **절댓값**이다(부호를 섞으면 "최대 이탈"이 음수로 나와 오독된다).
            "max_abs_deviation_pp": (
                round(abs(deviations[0]["deviation_pp"]), 4) if deviations else None
            ),
            "note": (
                f"현 목표 예산({budget * 100.0:.2f}%)을 {len(target_rows)}종목에 **똑같이** 나눴다면 "
                f"1종목 {equal_frac * 100.0:.2f}% 입니다. 편차는 관측이며 재분배 요청을 만들지 "
                "않습니다(재목표는 사람이 목표 표에서 확정합니다)."
            ),
            "blank_reason": None,
        }
    else:
        equal_weight = {
            "mode": "REFERENCE_LINE",
            "target_count": 0,
            "target_budget_frac": None,
            "equal_weight_frac": DEFAULT_CORE_TARGET_WEIGHT_FRAC,
            "rows": [],
            "max_abs_deviation_pp": None,
            "note": (
                f"목표가 없어 편입 기본값 {DEFAULT_CORE_TARGET_WEIGHT_FRAC * 100.0:.0f}%"
                f"(= 1/{round(1.0 / DEFAULT_CORE_TARGET_WEIGHT_FRAC)} 동일가중)를 참고선으로 "
                "표시합니다 — 편입하면 현 목표 대비 편차로 바뀝니다."
            ),
            "blank_reason": (
                targets.get("blank_reason")
                or "편입한 목표가 없어 등가중 편차를 낼 수 없습니다."
            ),
        }

    # 선별 근거 축의 소스는 **이미 읽은 로컬 산출물**뿐이다(새 파일 판독·네트워크 0):
    # 1층 percentile = 위에서 한 번 읽은 스크린 색인 · 2층 정본·섹터 = 표면 스냅샷 · 외부 컨텍스트
    # = 표면 섹션(부재가 정상).
    external_index, external_meta = _external_context_index(snapshot)
    deep_index = _deep_evidence_index(snapshot)
    # 후보 행의 "이 섹터에 이미 얼마나 있나"는 **후보와 같은 어휘**(스크린 업종)로 잰 보유 비중이다
    # — 섹터 노출 카드의 합계(계약 색인 어휘)를 그 자리에 넣으면 다른 자로 잰 두 수를 비교하게 된다.
    screen_sector_weight, screen_sector_known = _held_weight_by_screen_sector(rows, screen)
    screen_block = _candidate_slate(
        screen,
        held_symbols=held_symbols,
        target_symbols=target_symbols,
        sector_index=sector_index,
        held_sector_weight_pct=screen_sector_weight,
        held_sector_known=screen_sector_known,
        deep_index=deep_index,
        external_index=external_index,
        external_meta=external_meta,
    )
    evidence_block = _holdings_evidence(
        rows,
        screen=screen,
        sector_index=sector_index,
        deep_index=deep_index,
        external_index=external_index,
        external_meta=external_meta,
    )

    status = (
        COMPOSITION_STATUS_PRESENT if (rows or target_rows)
        else COMPOSITION_STATUS_MISSING
    )
    return {
        "status": status,
        "execution_authority": COMPOSITION_AUTHORITY,
        "advisory_note": (
            "ADVISORY_ONLY — 주문·집행과 무관한 관측입니다. 편입·비중 확정은 분석 화면 편입 폼에서 "
            "사람이 합니다."
        ),
        "basis": "CAPITAL",
        "basis_note": (
            "비중 분모 = 현재 자본(현금 포함) — 집중도 카드와 **같은 값**입니다(재계산 0)."
        ),
        "equity_krw": concentration.get("equity_krw"),
        "position_count": len(rows),
        "method_note": (
            "기대수익 추정·최적화를 하지 않습니다(평균수익 추정오차가 표본외에서 1/N 을 못 이깁니다 "
            "— DeMiguel·Garlappi·Uppal 2009). 선별 근거 축은 **순서·필터·캡**에만 쓰고 비중 계산에는 "
            "넣지 않습니다 — 가중은 등가중 그대로이고 사이징·주문은 만들지 않습니다."
        ),
        "constraints": constraints,
        "sectors": sectors,
        "equal_weight": equal_weight,
        "screen": screen_block,
        # 선별 근거(additive) — 보유 축의 "무슨 근거로 이 자리에 있나". 후보 축의 같은 표는
        # ``screen.rows[].evidence`` 에 있다(같은 함수·같은 축 = 두 축의 정직성 등급 통일).
        "evidence": evidence_block,
        "blank_reason": (
            None if status == COMPOSITION_STATUS_PRESENT
            else "보유도 목표도 없어 구성 조언을 낼 수 없습니다 — 편입 후 산출됩니다."
        ),
    }


def _bucket_weights(latest: EquityPoint | None, core: _CoreRead) -> dict[str, Any]:
    """자본 버킷별 **실보유** 비중(core · satellite · 현금) + satellite 초과 경고.

    KP-2b 계약이 강제하는 것은 **목표** satellite 합 ≤ 50% 뿐이다("core 투자비중 ≥ 50%" 는 적립 루프의
    진행형 목표라 계약이 검증하지 않는다 — 그쪽 docstring 참조). 그래서 **실보유가 그 선을 넘었는지**는
    아무도 말해주지 않는 상태였다. 여기서 표시만 한다 — 버킷 강제(단타 사이징 축소)는 리스크 정책
    변경이라 별도 슬라이스 소관이고, 이 카드는 그 판단에 필요한 사실을 화면에 올릴 뿐이다.

    ⚠️ core 값은 **원장 직독**(``core.book``)이고 satellite 는 ``자본곡선 보유가치 - core`` 다 —
    자본곡선 최신행이 core 를 아직 안 담은 구 행이면 satellite 가 그만큼 부풀 수 있어, 그 경우
    ``stale_row`` 로 표기한다(조용한 오차 금지).
    """
    blank = {
        "available": False, "core_pct": None, "satellite_pct": None, "cash_pct": None,
        "core_value_krw": None, "satellite_value_krw": None, "cash_krw": None,
        # 분모를 payload 에 함께 싣는다 — 슬리브 갭 표(:func:`_sleeve_plan`)가 이 값으로 금액을
        # 환산하므로, 분모를 다시 해소하면 같은 화면에 두 자본이 생긴다(§7-8③).
        "equity_krw": None,
        "satellite_cap_pct": round((1.0 - CORE_MIN_TOTAL_FRAC) * 100.0, 2),
        "satellite_over_cap": False, "stale_row": False,
        "blank_reason": "자본곡선 행이 없어 버킷 비중을 낼 수 없습니다.",
    }
    if latest is None or latest.equity_krw <= 0.0:
        return blank
    equity = latest.equity_krw
    core_value = (
        math.fsum(h.cost_basis_krw for h in core.book.holdings) if core.book is not None else 0.0
    )
    # 원장 행이 core 를 담고 있으면 그 값이 더 정확하다(같은 시점 마크 기준).
    if latest.core_positions_value_krw:
        core_value = latest.core_positions_value_krw
    satellite_value = max(0.0, latest.open_positions_value_krw - core_value)
    cash = max(0.0, equity - latest.open_positions_value_krw)
    satellite_pct = _pct(satellite_value, equity) or 0.0
    cap_pct = round((1.0 - CORE_MIN_TOTAL_FRAC) * 100.0, 2)
    return {
        "available": True,
        "equity_krw": round(equity, 2),
        "core_pct": _pct(core_value, equity),
        "satellite_pct": satellite_pct,
        "cash_pct": _pct(cash, equity),
        "core_value_krw": round(core_value, 2),
        "satellite_value_krw": round(satellite_value, 2),
        "cash_krw": round(cash, 2),
        "satellite_cap_pct": cap_pct,
        "satellite_over_cap": satellite_pct > cap_pct,
        "stale_row": bool(core.book is not None and core.book.holdings)
        and latest.core_position_count == 0,
        "blank_reason": None,
    }


def _nav_bridge(latest: EquityPoint | None) -> dict[str, Any]:
    """기초 → 실현 → 미실현 → 기말(IBKR Change in NAV 축약형).

    입출금 축은 이 원장에 **존재하지 않는다**(섀도우는 입출금 사건이 없다) — 0 짜리 행을 만들어
    있는 척하지 않고 생략하고, 그 사실을 note 로 남긴다.
    """
    if latest is None:
        return {"rows": [], "note": None, "blank_reason": "자본곡선 행이 없어 성분분해 불가."}
    rows = [
        {"label": "기초 자본(명목)", "amount_krw": latest.equity_base_krw, "kind": "OPENING"},
        {
            "label": "실현 손익 누적(net)",
            "amount_krw": latest.realized_net_total_krw,
            "kind": "DELTA",
        },
    ]
    # core 실현은 **0 이 아닐 때만** 행을 만든다 — 0짜리 행을 상시 두면 아직 일어나지 않은 사건이
    # 있는 것처럼 읽힌다(입출금 축을 생략하는 것과 같은 규칙).
    if latest.core_realized_net_krw:
        rows.append({
            "label": "core 실현 손익(net)",
            "amount_krw": latest.core_realized_net_krw,
            "kind": "DELTA",
        })
    rows.append(
        {"label": "미실현 평가손익", "amount_krw": latest.unrealized_pnl_krw, "kind": "DELTA"}
    )
    rows.append(
        {"label": "현재 자본(시가평가)", "amount_krw": latest.equity_krw, "kind": "CLOSING"}
    )
    return {
        "rows": rows,
        "note": (
            "입출금 축은 원장에 없어 생략했습니다(섀도우 계좌는 입출금 사건이 없습니다). "
            "실현 net 은 청산 시 확정된 수수료·세금이 이미 차감된 값입니다. "
            "미실현은 단타(satellite)와 core 적립을 합한 값입니다."
        ),
        "blank_reason": None,
    }


__all__ = [
    "COMPOSITION_AUTHORITY",
    "COMPOSITION_MAX_EVIDENCE_ROWS",
    "COMPOSITION_NEAR_CAP_FRAC_OF_CAP",
    "COMPOSITION_SECTOR_CONVENTION_PCT",
    "COMPOSITION_SLATE_MAX_NAMES",
    "COMPOSITION_SLATE_SCAN_LIMIT",
    "COMPOSITION_SLATE_SECTOR_CAP",
    "COMPOSITION_STATUS_MISSING",
    "COMPOSITION_STATUS_PRESENT",
    "COMPOSITION_STATUS_UNAVAILABLE",
    "CORE_RECENT_FILL_LIMIT",
    "CORE_STATUS_MISSING",
    "CORE_STATUS_PRESENT",
    "CORE_STATUS_UNAVAILABLE",
    "CORE_STATUS_UNREADABLE",
    "DRIFT_STATUS_MISSING",
    "DRIFT_STATUS_PRESENT",
    "DRIFT_STATUS_UNAVAILABLE",
    "DRIFT_STATUS_UNREADABLE",
    "EVIDENCE_AXIS_DEEP_QUALITY",
    "EVIDENCE_AXIS_DEEP_VALUE",
    "EVIDENCE_AXIS_EXTERNAL",
    "EVIDENCE_AXIS_MOMENTUM",
    "EVIDENCE_AXIS_QUALITY",
    "EVIDENCE_AXIS_SECTOR",
    "EVIDENCE_AXIS_VALUE",
    "EVIDENCE_SOURCE_EXTERNAL",
    "EVIDENCE_SOURCE_SCREEN_L1",
    "EVIDENCE_SOURCE_SCREEN_L2",
    "EVIDENCE_SOURCE_SCREEN_SECTOR",
    "EVIDENCE_SOURCE_SECTOR_INDEX",
    "EVIDENCE_STATUS_INSUFFICIENT",
    "EVIDENCE_STATUS_PRESENT",
    "EXTERNAL_CONTEXT_SCHEMA",
    "EXTERNAL_CONTEXT_SECTION",
    "HOLDINGS_SOURCE_BOOK",
    "HOLDINGS_SOURCE_LEDGER_ROW",
    "HOLDINGS_SOURCE_SNAPSHOT",
    "PORTFOLIO_SCHEMA",
    "REASON_LABELS",
    "REVIEW_DUE_ON_TIME",
    "REVIEW_DUE_OVERDUE",
    "REVIEW_DUE_UNKNOWN",
    "REVIEW_SCREEN_MARKET",
    "REVIEW_STATUS_MISSING",
    "REVIEW_STATUS_PRESENT",
    "REVIEW_STATUS_UNAVAILABLE",
    "REVIEW_STATUS_UNREADABLE",
    "REVIEW_THESIS_FILL_LIMIT",
    "SCREEN_DROPPED",
    "SCREEN_FLAG_LABELS",
    "SCREEN_RANKED",
    "SCREEN_UNAVAILABLE",
    "SEED_ALLOCATION_BASIS",
    "SEED_DEPOSIT_AXIS",
    "SEED_SLEEVE_FILL_PATH",
    "SEED_SLEEVE_PRIORITY",
    "SLATE_DEFER_MAX_NAMES",
    "SLATE_DEFER_SECTOR_CAP",
    "SLEEVE_GAP_ON_TARGET",
    "SLEEVE_GAP_OVER",
    "SLEEVE_GAP_UNDER",
    "SLEEVE_MIX_BASIS",
    "SLEEVE_NARRATIVE_SCHEMA",
    "SLEEVE_PHASE_HELD",
    "SLEEVE_PHASE_PRE_BUILD",
    "SLEEVE_PLAN_DEGRADED",
    "SLEEVE_PLAN_LABELS",
    "SLEEVE_PLAN_MISSING",
    "SLEEVE_PLAN_OK",
    "SLEEVE_PLAN_ROWS",
    "SLEEVE_PLAN_SCHEMA",
    "SLEEVE_PLAN_UNREADABLE",
    "SLEEVE_UNKNOWN",
    "STATUS_BROKEN",
    "STATUS_LIVE",
    "STATUS_MISSING",
    "TARGETS_STATUS_MISSING",
    "TARGETS_STATUS_PRESENT",
    "TARGETS_STATUS_UNAVAILABLE",
    "TARGETS_STATUS_UNREADABLE",
    "PortfolioReader",
]
