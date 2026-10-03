"""D5 경로 SSOT — data/ 4계층 crash-only 루트 아래 전 영속 경로(파일/디렉토리).

신 영속 경로(파일/디렉토리)를 추가할 때는 **여기서만** 정의한다. research §1-4가 확인한 통점 =
"data/learning/watchlist_thesis" 같은 리터럴이 6개 진입점에 산재해 재발했다는 것. 이 모듈이 그 SSOT다.
S7-W2(D5)에서 구 ``shared/`` 13디렉토리를 data/ 4계층으로 일원화하며 개별 아티팩트 리터럴을 전부
여기의 리졸버로 흡수했다(구 ``SHARED_*`` env 키는 부팅 fail-loud — env_loader.reject_legacy_shared_dirs).

env 오버라이드 관례: 이 모듈은 **기본 상대경로 상수 + 조립 함수**만 제공하고, env 오버라이드는
호출자(러너)가 ``settings.get(LAYER_KEY, DEFAULT_CONST)`` 로 **계층 루트만** 적용한다(``DATA_STATE_DIR``·
``DATA_LEDGER_DIR``·``DATA_LEARNING_DIR``·``DATA_OBSERVE_DIR``). 개별 아티팩트 env 키는 신설하지 않는다
(산재 재발 방지) — 서브디렉토리 이름은 이 모듈의 리졸버가 소유한다. observe/strategy 모듈이 ``os.environ``
을 직접 읽지 않게 하기 위함(파일-기반 env_loader 규율).
"""
from __future__ import annotations

import re
from pathlib import Path
from typing import Protocol

__all__ = [
    "ALPHA_VANTAGE_ARTIFACTS",
    "ANALYSIS_JOBS_DIRNAME",
    "BAND_TRANSITION_LOG_FILENAME",
    "BAR_INTEGRITY_VERDICT_LOG_FILENAME",
    "BROKER_REPORTS_DIRNAME",
    "CANDIDATES_DIRNAME",
    "CANDIDATE_GRADE_FORWARD_FILENAME",
    "CAPITAL_FLOW_LOG_FILENAME",
    "CAPITAL_SAMPLES_DIRNAME",
    "CHART_SERIES_DIRNAME",
    "COMPANY_DECISION_PACKET_DIRNAME",
    "CONFIG_DIRNAME",
    "CONTROL_REQUESTS_DIRNAME",
    "CORE_BOOK_FILENAME",
    "CORE_FILLS_FILENAME",
    "CORE_REBALANCE_STATUS_FILENAME",
    "CORE_SCREEN_DIRNAME",
    "CORE_SCREEN_FORWARD_FILENAME",
    "DASHBOARD_CACHE_DIRNAME",
    "DATA_COMPLETENESS_DIRNAME",
    "DATA_INBOX_DIR",
    "DATA_KNOWLEDGE_DIR",
    "DATA_LEARNING_DIR",
    "DATA_LEDGER_DIR",
    "DATA_OBSERVE_DIR",
    "DATA_ROOT",
    "DATA_STATE_DIR",
    "DESK_LEDGER_DIR_ENV",
    "DESK_STATE_DIR_ENV",
    "DESK_SURFACE_SNAPSHOT_FILENAME",
    "DESK_TRADER_ADVICE_FILENAME",
    "DISPLAY_EXTENDED_CHART_DIRNAME",
    "ENTRY_DENY_LOG_FILENAME",
    "ENTRY_PAUSE_FILENAME",
    "EOD_REVIEW_DIRNAME",
    "EQUITY_CURVE_DIRNAME",
    "EXTERNAL_BROKER_SNAPSHOT_FILENAME",
    "EXTERNAL_BROKER_SYNC_RECEIPTS_DIRNAME",
    "EXTERNAL_CONTEXT_BUNDLES_FILENAME",
    "EXTERNAL_CONTEXT_POLICY_FILENAME",
    "EXTERNAL_POSITION_ANNOTATIONS_FILENAME",
    "FACTOR_SNAPSHOTS_DIRNAME",
    "FIRST5M_VOLUME_DIRNAME",
    "GATE_FUNNEL_LOG_FILENAME",
    "HOLDING_EVENTS_FILENAME",
    "IMPROVEMENT_DIRNAME",
    "INBOX_PROCESSED_DIRNAME",
    "INBOX_REPORTS_DIRNAME",
    "INTAKE_SUMMARY_FILENAME",
    "KIS_SECTOR_MASTER_FILENAME",
    "KIS_SECTOR_NAMES_FILENAME",
    "KR_LIQUIDITY_FLOOR_FILENAME",
    "LIVE_SESSION_AUDIT_DIRNAME",
    "MANUAL_POSITIONS_FILENAME",
    "MARKET_BRIEFS_DIRNAME",
    "MARKET_CONTEXT_FALLBACK_FILENAME",
    "MARKS_FILENAME",
    "MEASUREMENT_CANDIDATES_DIRNAME",
    "MEASUREMENT_FACTOR_SNAPSHOTS_DIRNAME",
    "MEASUREMENT_REJECT_RECORDS_DIRNAME",
    "MEASUREMENT_WATCHLIST_THESIS_DIRNAME",
    "PORTFOLIO_ADMISSION_JOBS_DIRNAME",
    "PORTFOLIO_EVENTS_FILENAME",
    "PORTFOLIO_TARGETS_FILENAME",
    "POSITION_ADVICE_DIRNAME",
    "QUOTE_POLL_FILENAME",
    "QUOTE_WATCH_DIRNAME",
    "REGIME_PLAN_DIRNAME",
    "REGIME_PLAN_JUDGMENT_LOG_FILENAME",
    "REJECT_RECORDS_DIRNAME",
    "REVIEW_AGENDA_LOG_FILENAME",
    "SCAN_MARKERS_DIRNAME",
    "SCAN_REQUESTS_DIRNAME",
    "SCENARIO_EVALUATIONS_DIRNAME",
    "SCENARIO_EVALUATION_JOBS_DIRNAME",
    "SCENARIO_QUEUE_FILENAME",
    "SECTOR_FLOW_SNAPSHOT_FILENAME_TMPL",
    "SECTOR_RS_SNAPSHOT_FILENAME_TMPL",
    "SHADOW_APPROVAL_CLAIMS_FILENAME",
    "SHADOW_APPROVAL_MANIFEST_FILENAME",
    "SHADOW_BOOK_FILENAME",
    "SHADOW_COMPARISON_BOOKS_DIRNAME",
    "SIGNAL_SCORECARD_FILENAME",
    "STRATEGY_PROPOSALS_DIRNAME",
    "SURFACE_COMMAND_RECEIPTS_DIRNAME",
    "SURFACE_SNAPSHOT_FILENAME",
    "TOSS_ENTRY_REVIEWS_DIRNAME",
    "TOSS_FOLLOWUP_REQUESTS_DIRNAME",
    "TOSS_ORDERS_DIRNAME",
    "TOSS_PNL_SAMPLES_DIRNAME",
    "TOSS_REFRESH_REQUESTS_DIRNAME",
    "US_BREADTH_DAILY_FILENAME",
    "US_MARKET_OHLCV_CACHE_DIRNAME",
    "US_UNIVERSE_MASTER_FILENAME",
    "VERDICT_REPORTS_DIRNAME",
    "WATCHLIST_DISCLOSURES_FILENAME",
    "WATCHLIST_NEWS_FILENAME",
    "WATCHLIST_REQUESTS_DIRNAME",
    "WATCHLIST_STATE_FILENAME",
    "WATCHLIST_THESIS_DIRNAME",
    "WATCH_MARKS_FILENAME",
    "WEEKLY_REVIEW_DIRNAME",
    "aaii_sentiment_path",
    "alpha_vantage_state_path",
    "analysis_artifact_lake_dir",
    "analysis_job_path",
    "analysis_jobs_dir",
    "analysis_lake_dir",
    "analysis_symbol",
    "band_transition_log_path",
    "bar_integrity_verdict_log_path",
    "broker_report_path",
    "broker_report_symbol_dir",
    "broker_reports_dir",
    "candidate_grade_forward_path",
    "candidates_dir",
    "capital_flow_log_path",
    "capital_samples_dir",
    "chart_series_dir",
    "chart_series_path",
    "chart_series_revision_dir",
    "chart_series_revision_path",
    "company_decision_packet_dir",
    "company_decision_packet_path",
    "company_research_advice_dir",
    "company_research_advice_path",
    "control_requests_dir",
    "core_book_path",
    "core_fills_path",
    "core_rebalance_status_path",
    "core_screen_deep_dir",
    "core_screen_deep_snapshot_path",
    "core_screen_dir",
    "core_screen_forward_path",
    "core_screen_snapshot_path",
    "dashboard_cache_dir",
    "data_completeness_dir",
    "desk_surface_snapshot_path",
    "desk_trader_advice_path",
    "display_extended_chart_path",
    "entry_deny_log_path",
    "entry_pause_path",
    "eod_review_dir",
    "equity_curve_dir",
    "equity_curve_path",
    "external_broker_snapshot_path",
    "external_broker_sync_attempt_receipts_dir",
    "external_broker_sync_event_receipts_dir",
    "external_broker_sync_receipts_dir",
    "external_context_bundles_path",
    "external_context_policy_path",
    "external_position_annotations_path",
    "factor_snapshots_dir",
    "first5m_volume_dir",
    "gate_funnel_log_path",
    "holding_events_path",
    "improvement_dir",
    "inbox_krx_short_balance_dir",
    "inbox_krx_short_balance_processed_dir",
    "inbox_reports_dir",
    "inbox_reports_processed_dir",
    "index_history_cache_path",
    "intake_summary_path",
    "kis_sector_master_cache_path",
    "kis_sector_names_cache_path",
    "kis_value_master_cache_path",
    "knowledge_dir",
    "knowledge_history_lake_dir",
    "knowledge_item_path",
    "knowledge_kind_dir",
    "kr_liquidity_floor_path",
    "krx_short_balance_ledger_dir",
    "krx_supply_short_cache_dir",
    "live_chart_bars_path",
    "live_session_audit_dir",
    "live_session_audit_path",
    "manual_positions_path",
    "market_briefs_dir",
    "market_context_fallback_path",
    "market_internals_history_path",
    "market_ohlcv_cache_dir",
    "marks_path",
    "measurement_candidates_dir",
    "measurement_factor_snapshots_dir",
    "measurement_reject_records_dir",
    "measurement_watchlist_thesis_dir",
    "owner_requests_path",
    "portfolio_admission_job_path",
    "portfolio_admission_jobs_dir",
    "portfolio_events_path",
    "portfolio_targets_path",
    "position_advice_dir",
    "position_advice_path",
    "quote_poll_path",
    "quote_watch_dir",
    "regime_plan_dir",
    "reject_records_dir",
    "resolve_desk_ledger_dir",
    "resolve_desk_state_dir",
    "resolve_inbox_dir",
    "resolve_knowledge_dir",
    "resolve_learning_dir",
    "resolve_state_dir",
    "review_agenda_log_path",
    "runner_watchdog_log_path",
    "scan_markers_dir",
    "scan_requests_dir",
    "scenario_evaluation_job_path",
    "scenario_evaluation_jobs_dir",
    "scenario_evaluation_path",
    "scenario_evaluations_dir",
    "scenario_queue_path",
    "sector_flow_snapshot_path",
    "sector_rs_snapshot_path",
    "shadow_approval_claims_path",
    "shadow_approval_manifest_path",
    "shadow_book_path",
    "shadow_comparison_book_dir",
    "signal_scorecard_path",
    "stock_direction_grade_ledger_path",
    "stock_direction_grade_report_path",
    "strategy_proposal_path",
    "strategy_proposals_dir",
    "surface_command_receipt_path",
    "surface_command_receipts_dir",
    "surface_snapshot_path",
    "toss_entry_reviews_dir",
    "toss_followup_requests_dir",
    "toss_orders_dir",
    "toss_pnl_samples_dir",
    "toss_refresh_requests_dir",
    "us_8k_event_index_path",
    "us_breadth_daily_path",
    "us_cik_map_cache_path",
    "us_core_book_path",
    "us_core_fills_path",
    "us_core_screen_forward_path",
    "us_core_status_path",
    "us_index_history_cache_path",
    "us_intraday_evidence_log_path",
    "us_market_ohlcv_cache_dir",
    "us_sec_facts_dir",
    "us_sec_facts_path",
    "us_sector_etf_holdings_path",
    "us_stock_direction_grade_ledger_path",
    "us_stock_direction_grade_report_path",
    "us_universe_master_cache_path",
    "verdict_reports_dir",
    "watch_marks_path",
    "watchlist_disclosures_path",
    "watchlist_news_path",
    "watchlist_path",
    "watchlist_requests_dir",
    "watchlist_thesis_dir",
    "weekly_review_dir",
]

# data/ 4계층 crash-only 루트 (MASTER §4 D5). 상대경로 기본값 — 절대화는 호출자 cwd/설정 소관.
DATA_ROOT = "data"
DATA_STATE_DIR = "data/state"        # 시나리오 큐·워치리스트·북 (재기동 복구용 내부 영속)
DATA_LEDGER_DIR = "data/ledger"      # 체결·포지션·realized 원장
DATA_LEARNING_DIR = "data/learning"  # thesis·측정·forward 학습 저널
DATA_OBSERVE_DIR = "data/observe"    # 스캔 산출·reject·factor 관측
# owner 가 직접 넣는 **입력물** 루트(2026-08-05 증권사 리포트 인박스). 4계층과 성격이 다르다 —
# state/ledger/learning/observe 는 전부 봇이 만든 산출물이고 여기 파일은 **사람이 넣은 원본 자산**
# 이라 봇이 지우지 않는다(처리 후 ``processed/`` 로 이동만). 소비 산출물은 4계층(observe)에 쓴다.
DATA_INBOX_DIR = "data/inbox"
# KN-2 지식 베이스(축적된 금융 지식 — advisor 프롬프트 주입 재료). 4계층과 다른 자리인 이유:
# 이것은 스캔 산출(observe)도 원장(ledger)도 아니고 **문서에서 파생돼 계속 쌓이는 참조 자산**이며,
# 성장 시계열(KN-3 시각화)의 소스다. 계약 SSOT = stockbot/shared/contracts/knowledge_item.py.
DATA_KNOWLEDGE_DIR = "data/knowledge"
# 버전관리되는 **정책 파일** 디렉터리(리포지토리 루트 ``config/``). data/ 4계층과 성격이 다르다 —
# 4계층은 런타임 산출물이라 지워도 다시 만들어지지만 여기 파일은 사람이 검토·승인해 커밋한 계약
# (외부 컨텍스트 정책·연계 자산 registry·공인 인물 소스)이라 봇이 쓰지 않는다(읽기 전용).
# 리터럴 ``Path(__file__).parents[2] / "config"`` 가 호출부에 산재하던 것을 여기로 모은다.
CONFIG_DIRNAME = "config"
_REPO_ROOT = Path(__file__).resolve().parents[2]

WATCHLIST_STATE_FILENAME = "watchlist.json"
# 관심종목별 최신 기사 캐시(watchlist_news.v1). 데스크 refresh coordinator 가 라운드로빈으로 채우고
# surface_export 가 판독해 관심종목 화면에 헤드라인을 붙인다. 시장 전체 피드(kr_market_news.json)와
# 축이 다르다 — 이쪽은 대표님이 보고 있는 종목만 담는다.
WATCHLIST_NEWS_FILENAME = "watchlist_news.json"
# 진입 전 시나리오 큐(crash-only 내부 영속). candidate 파일경계(shared/candidates/*.json)를 대체하는
# in-process 큐의 백킹 스토어 — S4 시나리오 큐(stockbot/scenario/scenario_queue.py)가 SSOT. 프로세스 경계가
# 아니라 러너 재기동 복구용 내부 상태이므로 data/state/ 아래.
SCENARIO_QUEUE_FILENAME = "scenario_queue.json"
# 라이브 시세 마크맵(symbol→{price,at}). observe 루프가 매 패스 영속(fail-soft), surface_export 가 읽어
# 시나리오/워치리스트 행에 current_price 조인 → 대시보드 표시. 봇 off 시 stale/부재 = 정직한 blank(원칙 A·D).
MARKS_FILENAME = "marks.json"
# QL(2026-08-05) 데스크 시세 폴 산출 + "보는 중" 마커. **러너의 marks.json 과 다른 파일**인 이유:
# marks 는 러너 observe 루프가 매매 판단용으로 쌓는 값이고 이것은 **러너가 꺼져 있어도** 조회 화면이
# 현재가를 보여주기 위해 워커가 만드는 표시용 산출이다(생산자·수명·소비자가 전부 다르다).
QUOTE_POLL_FILENAME = "quote_poll.json"
QUOTE_WATCH_DIRNAME = "quote_watch"
LIVE_CHART_BARS_FILENAME = "live_chart_bars.json"
DISPLAY_EXTENDED_CHART_DIRNAME = "display_extended_charts"

# S6-A(D4) 운영표면 export 스냅샷. 러너가 durable 소스(워치리스트·시나리오 큐·포지션/성과·후보)에서
# 주기적으로 1개 JSON 을 export 하고, 운영표면(대시보드/discord/telegram)이 이 파일만 직독한다 — 코어
# 미기동(봇 off)에도 렌더. observe 산출 계층(data/observe/)에 두어 스캔 관측물과 동거(crypto
# crypto_dashboard_state 패턴 = 코어가 주기 스냅샷 1개 export → 웹앱은 그 파일만 read).
SURFACE_SNAPSHOT_FILENAME = "surface_snapshot.json"
DESK_SURFACE_SNAPSHOT_FILENAME = "surface_desk_snapshot.json"
WATCHLIST_DISCLOSURES_FILENAME = "watchlist_disclosures.json"
EXTERNAL_BROKER_SNAPSHOT_FILENAME = "external_broker_snapshot.json"
EXTERNAL_BROKER_SYNC_RECEIPTS_DIRNAME = "external_broker_sync_receipts"
EXTERNAL_POSITION_ANNOTATIONS_FILENAME = "external_position_annotations.json"
# 운영자가 화면에서 직접 입력한 보유(평단·수량·선택 stop/target) 원장. symbol 키의 **로컬 lane**으로,
# 브로커가 관측한 EXTERNAL_BROKER_SNAPSHOT(Toss position_id 체계)과 섞이지 않는다 — 여기 기록은
# 사람이 타이핑한 값이고 체결 증거가 아니다. 소비 = 대응 판정(review_manual_position, 조언 전용).
MANUAL_POSITIONS_FILENAME = "manual_positions.json"
# DK-8 외부 컨텍스트 결정 피처 번들(심볼별 PIT bundle + 증거 id 합집합). 러너/워커의 표면 export 가
# 매 사이클 갱신하는 **파생 관측물**이고(원장 아님), 소비자는 분석 맥락·후속 LLM 판단의 allowed_evidence
# 결속이다. 재기동으로 사라지면 다음 export 가 다시 만든다.
EXTERNAL_CONTEXT_BUNDLES_FILENAME = "external_context_bundles.json"
# 위 번들이 따르는 정책 계약(가중·필수 그룹·최소 커버리지·authority). config/ 소속 = 사람이 승인해
# 커밋하는 파일이며 봇은 읽기만 한다.
EXTERNAL_CONTEXT_POLICY_FILENAME = "external_context_policy.json"
# 보유 종목 1건에 대한 로컬 LLM 조언 캐시(symbol 파일 1개·입력 지문이 같으면 재호출 0).
# 조언은 ADVISORY_ONLY 이고 주문 경로가 읽지 않는다 — 표시·기록 전용 산출물이라 state 계층에 둔다.
POSITION_ADVICE_DIRNAME = "position_advice"
# 종목 검색/분석 1건에 대한 독립 LLM 리서치 브리핑 캐시. 보유 포지션이나 Shadow 상태가 없어도
# CompanyAnalysis revision만 있으면 만들 수 있고, 주문/시나리오 소비자는 읽지 않는다.
COMPANY_RESEARCH_ADVICE_DIRNAME = "company_research_advice"
# 데스크 전체 LLM 트레이더 조언 캐시. 파생 표시물이며 주문/시나리오 원장이 읽지 않는다.
DESK_TRADER_ADVICE_FILENAME = "desk_trader_advice.json"
SHADOW_APPROVAL_MANIFEST_FILENAME = "approved_shadow_scenario_manifest.json"
SHADOW_APPROVAL_CLAIMS_FILENAME = "shadow_scenario_claims.json"

# 섹터 RS 스냅샷(대시보드 섹터 우세 보드). 스캐너가 매 스캔 이미 계산하고 버리던 per-sector RS 맵
# (stockbot/market_data/sector_rs.py)을 producer-측에서 영속 — 표면은 읽기만(재계산 0). surface_snapshot 동거.
# 파일명은 market 네임스페이스(검수 L1 — KR/US 스캔이 같은 observe 루트를 쓸 때 last-writer-wins 차단).
SECTOR_RS_SNAPSHOT_FILENAME_TMPL = "sector_rs_snapshot_{market}.json"
SECTOR_FLOW_SNAPSHOT_FILENAME_TMPL = "sector_flow_snapshot_{market}.json"

# W6-S4 후보→시나리오 전환 요약(scenario_intake_summary.v1). scenario_intake 가 매 스캔 산출하던 전환
# 퍼널(후보 수·시나리오 적재 수·skip 사유 분포·entry2 소스 분포)을 로그로만 emit 하던 것을 durable 로도
# 영속 — surface_export 가 읽어 대시보드 전환 퍼널에 투영(관측 전용·trade-inert). surface_snapshot 동거.
INTAKE_SUMMARY_FILENAME = "scenario_intake_summary.json"
WATCH_MARKS_FILENAME = "watch_marks.json"

# W5-L2 armed-but-denied 진입 원장(entry_deny.jsonl). EntryAction.BLOCK/REJECT(진입 게이트가 would_trigger
# 후보를 거절)를 mode 파티션 log_dir(order=data/ledger/<mode>·shadow=counterfactual — risk_score.jsonl·
# reconcile 형제)에 append_dated_jsonl 로 일단위 영속한다. 파일명만 SSOT(base_dir 는 이미 해소된 파티션을
# 호출자가 전달 — risk_score/reconcile 형제 관례). stockbot/learn/deny_ledger 가 소비.
ENTRY_DENY_LOG_FILENAME = "entry_deny.jsonl"

# SH-3.6 1단계 진입 게이트 유지율 r 계측 원장(gate_funnel.jsonl). pass 별 stage 집계(entered/passed/
# 사유별 denied)를 mode 파티션 log_dir(entry_deny.jsonl 형제)에 append_dated_jsonl 로 일단위 영속한다.
# 취지: entry_deny.v1 은 armed-but-denied 만 담아 **분모**가 없어 유지율 r 을 못 낸다(plan.md SH-3.6).
# 스캔 단계 분모는 reject_records 가 이미 갖고 있어 이 원장은 진입 단계(activation/entry_confirm/
# entry_gate)만 담는다. 파일명만 SSOT(base_dir 는 이미 해소된 파티션을 호출자가 전달 — entry_deny 동형).
# stockbot/learn/gate_funnel 이 소비. 관측 전용(trade-inert).
GATE_FUNNEL_LOG_FILENAME = "gate_funnel.jsonl"

# STR-5 회고 의제 원장(review_agenda.jsonl). 자본보존 한도가 **차단이 아니라 경고**로 발화한 사건
# (누적 DD 8% 경고 · 일손실 2% 당일 정지)을 주간 회고(STRATEGY §13)가 재구성할 수 있게 남기는 원장.
# mode 파티션 log_dir(entry_deny.jsonl·gate_funnel.jsonl 형제)에 ``append_dated_jsonl`` 일자 파티션.
# 계약 SSOT = stockbot/risk/review_agenda.py. 관측 전용(trade-inert).
REVIEW_AGENDA_LOG_FILENAME = "review_agenda.jsonl"

# DK-18 S2-① band 전이 관측 원장(band_transitions.jsonl). ``advance_band`` 1-pass 가 낸 상태 전이
# (→IN_BAND / →TRIGGERED / →ABORTED)를 사유·마크·좌표·쿨다운과 함께 mode 파티션 log_dir
# (order=data/ledger/<mode>·shadow=counterfactual — entry_deny.jsonl·risk_score.jsonl 형제)에
# append_dated_jsonl 로 일단위 영속한다. 파일명만 SSOT(base_dir 는 이미 해소된 파티션을 호출자가 전달 —
# entry_deny 동형 관례). 취지: ABORT 가 어디에도 남지 않아 쿨다운 skip 이라는 간접 증상으로만 보이던
# 관측 공백(2026-09-03 프리마켓 104건 일괄 ABORT)을 1차 증거로 만든다. trade-inert(측정 substrate).
BAND_TRANSITION_LOG_FILENAME = "band_transitions.jsonl"

# U-D 미장 DAY 레인 장중 관측 원장(us_intraday_evidence.jsonl). REGULAR 슬롯마다 KIS 완료 1분봉으로
# 계산한 gap/projected_rvol/return_from_open/near_high 와 임계 도달 여부를 **탈락분까지 전건** 남긴다
# (entry_deny·band_transitions 형제 — base_dir 는 이미 해소된 파티션을 호출자가 전달). 후보 파일은
# 슬롯마다 덮어써지므로 그날의 관측 이력은 이 원장에만 남는다. 임계 재교정의 유일한 1차 근거이며
# trade-inert(측정 substrate — 주문·시나리오 소비자 0).
US_INTRADAY_EVIDENCE_LOG_FILENAME = "us_intraday_evidence.jsonl"

# W9 러너 워치독 관측 원장(runner_watchdog.jsonl · data/observe 루트). 워커 슬롯이 "가동 요구 창에서
# 러너가 죽었나"를 판정한 사건(재기동 위임·검증 결과·breaker·hung 경보)을 append 한다. 러너가 죽어
# 있을 때도 읽혀야 하므로 **러너가 쓰는 surface 스냅샷이 아니라** 워커가 직접 쓰는 파일이다
# (`data/state/runtime_watchdog.json` 은 breaker 회계 = stockbot/app/runtime/runtime_watchdog.py 소유).
RUNNER_WATCHDOG_LOG_FILENAME = "runner_watchdog.jsonl"

# W3-T2/T3 봉 무결성 관측 원장(bar_integrity_verdicts.jsonl · data/observe 루트). 시계열 하나당
# 1행 = {market, symbol, interval, bar_set_id} + BarIntegrity.to_dict(). 시장 중립(KR/US 공용)이고
# **주문·시나리오 소비자 0**(관측 substrate — 차단 승격은 후속 T4). 일자 파티션은
# ``append_dated_jsonl``(KST) 이 라우팅한다: bar_integrity_verdicts-<date>.jsonl.
BAR_INTEGRITY_VERDICT_LOG_FILENAME = "bar_integrity_verdicts.jsonl"

# S6-B2 표면→코어 요청 마커 디렉토리(파일 경계). keyless 운영표면(discord)은 KIS 키가 없어 스캔/워치
# 큐레이션을 직접 실행할 수 없다 → 요청을 이 디렉토리에 JSON 마커로 write 하고, 트레이드 러너가
# fail-soft 로 drain 해 집행한다("러너/스캔 실행은 trade 소관"). data/state/ 아래(러너 소유 내부 상태).
WATCHLIST_REQUESTS_DIRNAME = "watchlist_requests"
SCAN_REQUESTS_DIRNAME = "scan_requests"
# 조작 레이어 B(2026-07-19): 대시보드 조작 요청 마커(집행형 — manual_exit 등). kill/pause 는 마커가
# 아니라 운영자 상태 파일 직접 write(kill_switch.json·entry_pause.json — 즉시성·러너 재시작 무관).
CONTROL_REQUESTS_DIRNAME = "control_requests"
TOSS_REFRESH_REQUESTS_DIRNAME = "toss_refresh_requests"
# 토스 폴러(자격증명 보유) → keyless 후속 소비자(scripts/ops/toss_snapshot_consumer.py) 핸드오프
# 마커. 폴러는 GET·스냅샷·영수증까지만 하고 원장/자본/표면 재생성은 이 마커를 소비하는 무키
# 프로세스가 한다 — 같은 write/consume 계약(stockbot/surface/surface_requests.py)을 쓴다.
TOSS_FOLLOWUP_REQUESTS_DIRNAME = "toss_followup_requests"
# STR-1 실계좌 자본 SSOT. ``capital_samples`` = 토스 GET 스냅샷 1일 1파일(NAV = 예수금 + 보유
# 평가, 원화 환산), ``capital_flows`` = 매매 외 현금 증감(CAPITAL_DEPOSIT/CAPITAL_WITHDRAWAL)
# append-only 원장. 둘 다 learning 계층인 이유 = ``toss_pnl_samples`` 와 **같은 계열의 계좌 관측
# 표본**이고 매매 원장(ledger, mode 파티션)과 달리 shadow/live 구분이 없기 때문이다.
CAPITAL_SAMPLES_DIRNAME = "capital_samples"
CAPITAL_FLOW_LOG_FILENAME = "capital_flows.jsonl"
TOSS_ENTRY_REVIEWS_DIRNAME = "toss_entry_reviews"
TOSS_ORDERS_DIRNAME = "toss_orders"
TOSS_PNL_SAMPLES_DIRNAME = "toss_pnl_samples"
# 운영자 진입 일시정지 상태 파일(계약·fail-safe 리더 = stockbot/risk/kill_switch.py read_pause_active).
ENTRY_PAUSE_FILENAME = "entry_pause.json"
# S6-B2 on-demand 스캔 완료 마커 디렉토리(러너 in-process 스케줄러가 slot-per-day .done 를 찍어
# 재기동 시 같은 슬롯을 재실행하지 않음). data/state/ 아래(러너 소유 내부 상태).
SCAN_MARKERS_DIRNAME = "scan_markers"
# STR-9 보유 종목 이벤트 캘린더(배당락·관리종목 지정·거래정지·실적일) 일 1회 스냅샷.
# state 계층인 이유 = 매일 통째로 덮어쓰는 **현재 상태**지 시계열 원장이 아니다.
HOLDING_EVENTS_FILENAME = "holding_events.v1.json"

# ── data/observe/ 서브디렉토리 (스캔 산출·관측물) ──────────────────────────────
CANDIDATES_DIRNAME = "candidates"                # candidate.v1 파일(스캔 상위 후보·표면 export 소스)
ANALYSIS_JOBS_DIRNAME = "analysis_jobs"          # Desk ANALYZE_SYMBOL request + terminal receipt
# KP-3b 편입/제거 요청 + terminal receipt(analysis_jobs 형제). 데스크는 이 마커만 쓰고 목표 원장
# (data/ledger/<mode>/)에는 절대 쓰지 않는다 — 원장 쓰기는 worker 단일 writer 소관(2-writer TOCTOU 차단).
PORTFOLIO_ADMISSION_JOBS_DIRNAME = "portfolio_admission_jobs"
CHART_SERIES_DIRNAME = "chart_series"            # 판단에 사용한 symbol별 typed OHLCV 최신 revision
SURFACE_COMMAND_RECEIPTS_DIRNAME = "surface_command_receipts"
SCENARIO_EVALUATIONS_DIRNAME = "scenario_evaluations"
SCENARIO_EVALUATION_JOBS_DIRNAME = "scenario_evaluation_jobs"
MARKET_BRIEFS_DIRNAME = "market_briefs"
COMPANY_DECISION_PACKET_DIRNAME = "company_decision_packets"  # 분석 정본+live overlay의 공통 LLM 입력
REJECT_RECORDS_DIRNAME = "reject_records"        # 거래 코호트 reject jsonl(forward-IC substrate)
FACTOR_SNAPSHOTS_DIRNAME = "factor_snapshots"    # 거래 코호트 per-factor 스냅샷 jsonl
FIRST5M_VOLUME_DIRNAME = "first5m_volume"        # 첫5분 거래량 원장(RVOL warm-up)
# 실가동 세션 감사 원장(장 마감 후 워커 슬롯이 시장·세션당 1파일). 그날의 1차 원장
# (band_transitions·entry_deny·bar_integrity_verdicts·availability·trade_events 등)을 읽어
# 항목별 PASS/FAIL/INSUFFICIENT 판정을 남긴다 — 사람이 파일을 하나씩 열어 보던 실측을
# 봇이 대신한다. 파일 1개 = 시장 1개 x 세션 1개(``<market>_<YYYY-MM-DD>.json``, 불변).
LIVE_SESSION_AUDIT_DIRNAME = "live_session_audit"
DASHBOARD_CACHE_DIRNAME = "dashboard_cache"      # 대시보드 런타임 캐시(ticker 한글명 등)
CORE_SCREEN_DIRNAME = "core_screen"              # SC-2 횡단면 core 편입 후보 스크린(per-date 스냅샷)
CORE_SCREEN_DEEP_DIRNAME = "core_screen_deep"    # SC-3 2층 DART 정본 재무 심화(per-date 스냅샷)
US_SEC_FACTS_DIRNAME = "sec_facts"               # US-1 SEC companyfacts 정규화 compact 캐시(심볼당 1파일)
MARKET_OHLCV_CACHE_DIRNAME = "market_ohlcv_history"  # per-date 전시장 OHLCV 캐시(RS/factor 백엔드)
# L1 유동성 하한 재교정 원장(SH-2.7 델타). per-date OHLCV 캐시(위)의 거래대금 분포에서 산출한
# **적용 하한 1건**과 그 계보(표본일·분위·원값·클램프·사유)를 담는다 — 스캔이 쓰고 데스크가 읽는다.
KR_LIQUIDITY_FLOOR_FILENAME = "kr_liquidity_floor.json"
US_MARKET_OHLCV_CACHE_DIRNAME = "us_market_ohlcv_history"  # per-date 전유니버스 US OHLCV 원장(미장)
US_BREADTH_DAILY_FILENAME = "us_breadth_daily.json"  # 미장 시장 내부지표 일 원장(원장 파생·콜 0)
KRX_SUPPLY_SHORT_CACHE_DIRNAME = "krx_supply_short"  # per-date·per-symbol KRX 일별 수급 캐시
# 공매도 **순보유잔고** 원장(W11-C). 같은 루트의 형제 `short/`(구 KRX MDC 자동수집 일 캐시)·
# `short_sale/`(KIS 공매도 거래량)와 **다른 축**이라 디렉토리를 분리한다 — 특히 `short/` 와
# 섞으면 인박스 임포터와 구 캐시 write-back 이 같은 파일의 두 writer 가 된다.
KRX_SHORT_BALANCE_LEDGER_DIRNAME = "short_balance"
# 증권사 리포트 처리 결과(2026-08-05). ``broker_reports/<종목코드|UNMATCHED>/<파일sha256>.json`` —
# 계약 SSOT = stockbot/shared/contracts/broker_report.py. 스캔 산출과 같은 관측 계층에 두는 이유:
# 사람이 넣은 **원본**은 인박스(data/inbox/)에 남고, 여기 있는 것은 봇이 뽑아낸 파생 관측물이다.
BROKER_REPORTS_DIRNAME = "broker_reports"
# KN-1 전략 제안(외부 자료에서 추출한 매매 전략 후보). **원장이 아니라 제안 기록**이라 목표·체결
# 원장의 단일 writer 규율 밖이다 — 워커는 새 파일을 만들기만 하고(해시 이름 = 중복 생성 0), 데스크는
# 이미 있는 파일의 status 만 바꾼다(같은 필드를 두 프로세스가 쓰지 않는다).
# 계약 SSOT = stockbot/shared/contracts/strategy_proposal.py.
STRATEGY_PROPOSALS_DIRNAME = "strategy_proposals"
KIS_SECTOR_MASTER_FILENAME = "kis_sector_master.json"  # SH-8.15 종목→업종코드(KIS 마스터·일 캐시)
KIS_SECTOR_NAMES_FILENAME = "kis_sector_names.json"    # SH-8.15 업종코드→한글명(KIS TR 스윕·일 캐시)
KIS_VALUE_MASTER_FILENAME = "kis_value_master.json"    # SC-1② 전 유니버스 밸류(같은 마스터 zip 파생)
US_UNIVERSE_MASTER_FILENAME = "us_universe_master.json"  # SU-1 미장 티커→회사명(NASDAQ 심볼 디렉터리)
US_CIK_MAP_FILENAME = "us_cik_map.json"  # SU-3 미장 티커→SEC CIK(company_tickers.json 파생·일 캐시)

# ── data/inbox/ 서브디렉토리 (owner 가 직접 넣는 원본 자산) ────────────────────
INBOX_REPORTS_DIRNAME = "reports"        # 증권사 리포트 PDF 를 드롭하는 자리(데스크 업로드도 여기)
INBOX_PROCESSED_DIRNAME = "processed"    # 처리 끝난 원본. **삭제하지 않는다** — owner 자산이다.
# W11-C 공매도 순보유잔고 CSV 드롭 자리. KRX MDC `[33001]` 화면은 로그인 세션이 있어야 열리므로
# 자동 수집이 불가하다(S8 에서 provider 삭제 사유). owner/lead 가 세션으로 내려받은 CSV 를 여기에
# 떨어뜨리면 인박스 임포터가 원장으로 옮긴다 — 수집 절차 SSOT =
# stockbot/markets/kr/sources/krx_short_balance_inbox.py 모듈 docstring.
INBOX_KRX_MDC_DIRNAME = "krx_mdc"
INBOX_KRX_SHORT_BALANCE_DIRNAME = "short_balance"

# ── data/learning/ 서브디렉토리 (thesis·측정·forward 학습) ─────────────────────
WATCHLIST_THESIS_DIRNAME = "watchlist_thesis"                        # durable 워치리스트 thesis 층(스캐너-private)
MEASUREMENT_CANDIDATES_DIRNAME = "measurement_candidates"           # 측정 코호트 candidate(거래 코호트와 분리)
MEASUREMENT_REJECT_RECORDS_DIRNAME = "measurement_reject_records"   # 측정 코호트 reject jsonl
MEASUREMENT_FACTOR_SNAPSHOTS_DIRNAME = "measurement_factor_snapshots"  # 측정 코호트 factor 스냅샷
MEASUREMENT_WATCHLIST_THESIS_DIRNAME = "measurement_watchlist_thesis"  # 측정 코호트 thesis 층
VERDICT_REPORTS_DIRNAME = "verdict_reports"                        # EOD forward-measurement 리포트(over-filter/tag-lift)
IMPROVEMENT_DIRNAME = "improvement"                                # improvement_loop promotion 기록(DSR/PBO 캘리브 증거)
DATA_COMPLETENESS_DIRNAME = "data_completeness"                    # DAT-0 요구 입력 채움률 리포트(일 1파일 dated)
EOD_REVIEW_DIRNAME = "eod_review"                                  # SH-8.3 장마감 로컬 LLM 매매 회고 브리핑(dated)
WEEKLY_REVIEW_DIRNAME = "weekly_review"                            # STR-8 주간 회고(일요일, dated)
EQUITY_CURVE_DIRNAME = "equity_curve"                              # KP-2 일별 시가평가 자본곡선 원장(모드별 1파일)
CORE_SCREEN_FORWARD_FILENAME = "core_screen_forward.json"          # SC-2 스크린 forward 측정(전 등재일 1파일)
US_CORE_SCREEN_FORWARD_FILENAME = "us_core_screen_forward.json"    # US-1 미장 스크린 forward 예측 등록부
# W6-g 미장 월말 횡단면 등급(KR W6-b 자매). 원장 = append-only, 리포트 = 원장에서 전량 재생되는
# 파생물. 계약·판독 SSOT = stockbot/learning/us_stock_direction_grade.py.
US_STOCK_DIRECTION_GRADE_LEDGER_FILENAME = "us_stock_direction_grade_observations.jsonl"
US_STOCK_DIRECTION_GRADE_REPORT_FILENAME = "us_stock_direction_grade_forward.json"
CANDIDATE_GRADE_FORWARD_FILENAME = "candidate_grade_forward.json"   # S9(d) 후보 등급/역행 태그 forward 정산
# W6-b 종목 상대방향 등급(월말 횡단면 관측) — 등록 원장 + 2팔 정산 리포트. 등록은 관측일마다
# append-only 로 쌓고(일봉 캐시가 보존 창을 넘겨 지워져도 관측이 남아야 한다) 리포트는 그 원장에서
# 재생되는 파생물이다. 계약·판독 SSOT = stockbot/learn/measurement/stock_direction_grade.py.
STOCK_DIRECTION_GRADE_LEDGER_FILENAME = "stock_direction_grade_observations.jsonl"
STOCK_DIRECTION_GRADE_REPORT_FILENAME = "stock_direction_grade_forward.json"
# DK-17 국면 포트폴리오 플랜 — 판정+배치 플랜(당일 1파일·장중 갱신) + 판정 이력(append-only·측정용).
REGIME_PLAN_DIRNAME = "regime_plan"
REGIME_PLAN_JUDGMENT_LOG_FILENAME = "judgment_log.jsonl"
# DK-8 신호 스코어카드(불변 발행 + exact-session 결과 정산). 측정물이라 learning 계층이다
# (core_screen_forward 형제) — 계약·판독기 SSOT = stockbot/infra/signal_scorecard_store.py.
SIGNAL_SCORECARD_FILENAME = "signal_scorecard.sqlite3"

# ShadowBook D7 영속 파일명. **writer SSOT = ``stockbot/infra/runtime/shadow_lifecycle._BOOK_FILENAME``**
# 이고 이 상수는 그 파일을 읽는 소비자(자본곡선 producer 등)가 경로를 조립하기 위한 리졸버다 —
# 값이 갈리면 ``tests/unit/test_equity_curve.py`` 의 drift lock 이 잡는다(구 사본:
# surface_export.SHADOW_BOOK_FILENAME · stockbot.surface.dashboard.shadow_perf_reader._SHADOW_BOOK_FILENAME).
SHADOW_BOOK_FILENAME = "shadow_book.json"
SHADOW_COMPARISON_BOOKS_DIRNAME = "comparison_arms"

# KP-2b 포트폴리오 목표 원장(mode 파티션 = data/ledger/<mode>/). 저널이 SSOT 이고 targets 스냅샷은
# 그 파생 투영이다 — 계약·판독기 SSOT = stockbot/shared/contracts/portfolio_ledger.py.
PORTFOLIO_TARGETS_FILENAME = "portfolio_targets.json"
PORTFOLIO_EVENTS_FILENAME = "portfolio_events.jsonl"

# KP-3d core 전용 체결 원장(같은 mode 파티션). ``core_fills.jsonl`` 이 append-only SSOT 이고
# ``core_book.json`` 은 그것을 재생한 파생 스냅샷이다(portfolio_events↔portfolio_targets 와 같은 관계).
# **shadow book 과 별도 원장인 이유**: ``Position`` 계약은 stop 을 필수로 요구하는데(stockbot/position/
# models.py) 설계 §KP ⑦ 은 core 종목별 스탑을 금지한다(Kaminski-Lo) — 계약이 양립하지 않는다.
# 계약·판독기 SSOT = stockbot/shared/contracts/core_book.py.
CORE_FILLS_FILENAME = "core_fills.jsonl"
CORE_BOOK_FILENAME = "core_book.json"
# core 리밸런스 1회 실행 영수증(마지막 plan·노출 거버너·집행/스킵 사유). 원장이 아니라 **관측**이라
# 소비자(데스크)가 "오늘 왜 샀나/왜 안 샀나"를 읽는 자리다 — 값 판정에 쓰지 않는다.
CORE_REBALANCE_STATUS_FILENAME = "core_rebalance_status.json"

# W7 미장 CORE 슬리브 체결 원장(같은 mode 파티션 규약 · 값은 USD). KR 형제와 **파일명을 분리**하는
# 이유 = 두 시장의 원장이 같은 디렉토리에 놓이는 사고(계층 루트 오버라이드 실수)에서 섞이면 원화
# 체결과 달러 체결이 한 스냅샷으로 재생돼 회계가 조용히 틀리기 때문이다. 계약·판독기 SSOT =
# stockbot/shared/contracts/us_core_book.py(KR stockbot/shared/contracts/core_book.py 의 미장 자매).
US_CORE_FILLS_FILENAME = "us_core_fills.jsonl"
US_CORE_BOOK_FILENAME = "us_core_book.json"
# 미장 CORE 레인 1회 실행 영수증 + 마지막 관측 마크(원장 아님 = 관측). 마크가 여기 사는 이유:
# 스냅샷(``us_core_book.json``)은 저널의 **순수 재생**이라 관측값을 담으면 같은 fill_count 재생이
# 매번 다른 payload 가 되어 멱등 계약이 깨진다(save 거부).
US_CORE_STATUS_FILENAME = "us_core_status.json"


class _SettingsGet(Protocol):
    """duck-type: ``settings.get(key, default)`` — Settings 구체 타입에 layer 의존하지 않기 위한 최소 계약."""

    def get(self, key: str, default: str | None = ...) -> str | None: ...


def resolve_state_dir(settings: _SettingsGet) -> Path:
    """env ``DATA_STATE_DIR`` 오버라이드를 계층 루트 :data:`DATA_STATE_DIR` 로 해석(SSOT 헬퍼).

    ``settings.get("DATA_STATE_DIR", DATA_STATE_DIR)`` 이 **빈문자열**(env 에 ``DATA_STATE_DIR=`` 설정)을
    돌려주면 일부 호출부는 ``or DATA_STATE_DIR`` 폴백으로 기본 복원, 일부는 그대로 ``Path("")``(=cwd) 로
    해석해 split-brain(서로 다른 state 루트)이 났다. 이 헬퍼가 그 해석을 한 곳에 모은다 — 빈문자/None →
    기본 :data:`DATA_STATE_DIR`. 반환은 :class:`Path`(경로 조립 함수들이 ``str | Path`` 를 받으므로 호환).
    """
    return Path(settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR)


def resolve_learning_dir(settings: _SettingsGet) -> Path:
    """env ``DATA_LEARNING_DIR`` 오버라이드를 계층 루트 :data:`DATA_LEARNING_DIR` 로 해석(SSOT 헬퍼).

    :func:`resolve_state_dir`·:func:`resolve_observe_dir` 와 동일 계약 — 빈문자/None → 기본 상수
    (cwd-상대 ``Path("")`` split-brain 차단). 자본곡선 원장의 writer(러너 훅)와 reader(레이스 보드)가
    같은 해석을 쓰도록 이 함수가 유일 지점이다.
    """
    return Path(settings.get("DATA_LEARNING_DIR", DATA_LEARNING_DIR) or DATA_LEARNING_DIR)


def resolve_observe_dir(settings: _SettingsGet) -> Path:
    """env ``DATA_OBSERVE_DIR`` 오버라이드를 계층 루트 :data:`DATA_OBSERVE_DIR` 로 해석(SSOT 헬퍼).

    :func:`resolve_state_dir` 와 동일 계약 — 빈문자/None → 기본 상수(cwd-상대 ``Path("")`` split-brain
    차단). O-1(2026-07-19): 표면 스냅샷의 writer(surface_export)·shadow reader(observe main)·live
    reader(order main) 세 소비처가 각자 env 를 재해석하다 live 만 모듈 상수를 읽는 파리티 드리프트가
    났다 — env 해석은 이 함수가 유일 지점이며 소비처는 리터럴 재해석하지 않는다.
    """
    return Path(settings.get("DATA_OBSERVE_DIR", DATA_OBSERVE_DIR) or DATA_OBSERVE_DIR)


# 데스크 계열 프로세스(대시보드·분석/편입 워커)가 쓰는 env 키. 코어의 ``DATA_*`` 키와 **다른**
# 네임스페이스라 한 자리에 모은다 — 두 프로세스가 각자 리터럴로 읽으면 한쪽만 오버라이드를 적용해
# 서로 다른 원장을 본다(워커가 쓴 목표를 데스크가 못 읽는 split-brain). KP-3b 에서 실제로 그 위험이
# 생겼다: 데스크가 job 을 쓰고 워커가 그것을 읽어 원장에 적용하므로 **두 프로세스의 경로가 같아야만**
# 기능이 성립한다(계약 테스트 = tests/unit/test_portfolio_admission_jobs.py 의 경로 정합 절).
DESK_STATE_DIR_ENV = "DASHBOARD_STATE_DIR"
DESK_LEDGER_DIR_ENV = "DASHBOARD_LOG_DIR"


def resolve_desk_state_dir(settings: _SettingsGet) -> Path:
    """데스크 계열 state 루트(``DASHBOARD_STATE_DIR`` → 기본 :data:`DATA_STATE_DIR`)."""
    return Path(settings.get(DESK_STATE_DIR_ENV, DATA_STATE_DIR) or DATA_STATE_DIR)


def resolve_desk_ledger_dir(settings: _SettingsGet) -> Path:
    """데스크 계열 ledger 루트(``DASHBOARD_LOG_DIR`` → 기본 :data:`DATA_LEDGER_DIR`)."""
    return Path(settings.get(DESK_LEDGER_DIR_ENV, DATA_LEDGER_DIR) or DATA_LEDGER_DIR)


def _under(root: str | Path | None, default_const: str, subdir: str) -> Path:
    """계층 루트(env 오버라이드된 값 또는 기본 상수) 아래 고정 서브디렉토리 경로를 조립.

    ``root`` 미지정 시 ``default_const`` 를 기본 계층 루트로 쓴다. 서브디렉토리 이름은 이 모듈이
    소유하므로(SSOT) 호출자가 리터럴을 들고 다니지 않는다.
    """
    base = Path(root) if root is not None else Path(default_const)
    return base / subdir


def scan_markers_dir(state_dir: str | Path | None = None) -> Path:
    """스캔 완료 마커 디렉토리(러너 스케줄러 slot-per-day .done). state_dir 미지정 시 기본."""
    return _under(state_dir, DATA_STATE_DIR, SCAN_MARKERS_DIRNAME)


def external_broker_snapshot_path(state_dir: str | Path | None = None) -> Path:
    """Credential-isolated Toss producer output consumed by read-only surfaces."""
    return _under(state_dir, DATA_STATE_DIR, EXTERNAL_BROKER_SNAPSHOT_FILENAME)


def external_broker_sync_receipts_dir(ledger_dir: str | Path | None = None) -> Path:
    return _under(ledger_dir, DATA_LEDGER_DIR, EXTERNAL_BROKER_SYNC_RECEIPTS_DIRNAME)


def external_broker_sync_event_receipts_dir(ledger_dir: str | Path | None = None) -> Path:
    return external_broker_sync_receipts_dir(ledger_dir) / "events"


def external_broker_sync_attempt_receipts_dir(ledger_dir: str | Path | None = None) -> Path:
    return external_broker_sync_receipts_dir(ledger_dir) / "attempts"


def external_context_policy_path() -> Path:
    """버전관리된 외부 컨텍스트 정책 파일(``config/external_context_policy.json``).

    ``config/`` 는 env 로 옮기지 않는다 — 정책은 실행 환경이 아니라 **커밋된 계약**이고, 번들 identity
    (``policy_version``)와 스코어카드 표본이 이 파일 하나에 묶여 있어야 세션 간 비교가 성립한다.
    """
    return _REPO_ROOT / CONFIG_DIRNAME / EXTERNAL_CONTEXT_POLICY_FILENAME


def external_context_bundles_path(state_dir: str | Path | None = None) -> Path:
    """심볼별 외부 컨텍스트 결정 피처 번들 스냅샷(``data/state/external_context_bundles.json``)."""
    return _under(state_dir, DATA_STATE_DIR, EXTERNAL_CONTEXT_BUNDLES_FILENAME)


def signal_scorecard_path(learning_dir: str | Path | None = None) -> Path:
    """신호 스코어카드 sqlite(``data/learning/signal_scorecard.sqlite3``). 미지정 시 기본 계층 루트."""
    return _under(learning_dir, DATA_LEARNING_DIR, SIGNAL_SCORECARD_FILENAME)


def external_position_annotations_path(state_dir: str | Path | None = None) -> Path:
    """Operator-authored thesis/levels for advisory-only external position review."""
    return _under(state_dir, DATA_STATE_DIR, EXTERNAL_POSITION_ANNOTATIONS_FILENAME)


def manual_positions_path(state_dir: str | Path | None = None) -> Path:
    """Operator-typed holdings (평단·수량) keyed by symbol; never a broker execution record."""
    return _under(state_dir, DATA_STATE_DIR, MANUAL_POSITIONS_FILENAME)


def position_advice_dir(state_dir: str | Path | None = None) -> Path:
    """보유 종목 LLM 조언 캐시 디렉토리(symbol 당 파일 1개)."""
    return _under(state_dir, DATA_STATE_DIR, POSITION_ADVICE_DIRNAME)


def position_advice_path(state_dir: str | Path | None, symbol: str) -> Path:
    """Return traversal-safe ``position_advice/<SYMBOL>.json``(대문자 정규화 = 저장소 키와 동일)."""
    normalized = str(symbol).strip().upper()
    if re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,31}", normalized) is None:
        raise ValueError(f"unsafe position advice symbol: {symbol!r}")
    return position_advice_dir(state_dir) / f"{normalized}.json"


def company_research_advice_dir(state_dir: str | Path | None = None) -> Path:
    """검색 종목 LLM 리서치 브리핑 캐시 디렉토리(시장+심볼당 파일 1개)."""
    return _under(state_dir, DATA_STATE_DIR, COMPANY_RESEARCH_ADVICE_DIRNAME)


def company_decision_packet_dir(state_dir: str | Path | None = None) -> Path:
    """기업 리서치·포지션 조언이 함께 읽는 감사 가능한 공통 판단 패킷 디렉토리."""
    return _under(state_dir, DATA_STATE_DIR, COMPANY_DECISION_PACKET_DIRNAME)


def company_decision_packet_path(
    state_dir: str | Path | None, market: str, symbol: str,
) -> Path:
    """Return traversal-safe ``company_decision_packets/<MARKET>_<SYMBOL>.json``."""
    normalized_market = str(market).strip().upper()
    normalized_symbol = str(symbol).strip().upper()
    if normalized_market not in {"KR", "US"}:
        raise ValueError(f"unsupported company decision packet market: {market!r}")
    if re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,31}", normalized_symbol) is None:
        raise ValueError(f"unsafe company decision packet symbol: {symbol!r}")
    return company_decision_packet_dir(state_dir) / (
        f"{normalized_market}_{normalized_symbol}.json"
    )


def company_research_advice_path(
    state_dir: str | Path | None, market: str, symbol: str,
) -> Path:
    """Return traversal-safe ``company_research_advice/<MARKET>_<SYMBOL>.json``."""
    normalized_market = str(market).strip().upper()
    normalized_symbol = str(symbol).strip().upper()
    if normalized_market not in {"KR", "US"}:
        raise ValueError(f"unsupported company research market: {market!r}")
    if re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,31}", normalized_symbol) is None:
        raise ValueError(f"unsafe company research symbol: {symbol!r}")
    return company_research_advice_dir(state_dir) / (
        f"{normalized_market}_{normalized_symbol}.json"
    )


def desk_trader_advice_path(state_dir: str | Path | None = None) -> Path:
    """Read-only 데스크 트레이더 조언의 단일 파생 캐시 경로."""
    return _under(state_dir, DATA_STATE_DIR, DESK_TRADER_ADVICE_FILENAME)


def shadow_approval_manifest_path(state_dir: str | Path | None = None) -> Path:
    """Revision-pinned LLM approval consumed only by the KR Shadow loop."""
    return _under(state_dir, DATA_STATE_DIR, SHADOW_APPROVAL_MANIFEST_FILENAME)


def shadow_approval_claims_path(state_dir: str | Path | None = None) -> Path:
    """Durable FIRST_VALID_WINS claims for the active Shadow approval manifest."""
    return _under(state_dir, DATA_STATE_DIR, SHADOW_APPROVAL_CLAIMS_FILENAME)


def candidates_dir(observe_dir: str | Path | None = None) -> Path:
    """스캔 candidate.v1 산출 디렉토리(``data/observe/candidates``). observe_dir 미지정 시 기본."""
    return _under(observe_dir, DATA_OBSERVE_DIR, CANDIDATES_DIRNAME)


def resolve_inbox_dir(settings: _SettingsGet) -> Path:
    """env ``DATA_INBOX_DIR`` 오버라이드를 :data:`DATA_INBOX_DIR` 로 해석(SSOT 헬퍼).

    인박스는 **두 프로세스가 반대 방향으로** 쓰는 유일한 자리다 — 데스크가 업로드를 넣고(write)
    분석 워커가 그것을 빼 간다(drain). 둘이 각자 리터럴을 들면 업로드한 PDF 를 워커가 영영 못 봐
    "업로드했는데 아무 일도 안 일어남"이 된다(KP-3b job 경로와 같은 계열의 split-brain).
    """
    return Path(settings.get("DATA_INBOX_DIR", DATA_INBOX_DIR) or DATA_INBOX_DIR)


def inbox_reports_dir(inbox_dir: str | Path | None = None) -> Path:
    """증권사 리포트 PDF 드롭 디렉토리(``data/inbox/reports``)."""
    return _under(inbox_dir, DATA_INBOX_DIR, INBOX_REPORTS_DIRNAME)


def inbox_reports_processed_dir(inbox_dir: str | Path | None = None) -> Path:
    """처리 끝난 원 PDF 보관 디렉토리(``data/inbox/reports/processed``).

    드레인은 :func:`inbox_reports_dir` 를 **비재귀**로 훑으므로 이 하위 디렉토리는 재처리되지 않는다.
    """
    return inbox_reports_dir(inbox_dir) / INBOX_PROCESSED_DIRNAME


def broker_reports_dir(observe_dir: str | Path | None = None) -> Path:
    """증권사 리포트 처리 결과 루트(``data/observe/broker_reports``)."""
    return _under(observe_dir, DATA_OBSERVE_DIR, BROKER_REPORTS_DIRNAME)


def broker_report_symbol_dir(
    observe_dir: str | Path | None, storage_symbol: str,
) -> Path:
    """Return traversal-safe ``broker_reports/<6자리코드|UNMATCHED>``."""
    normalized = str(storage_symbol).strip().upper()
    if re.fullmatch(r"\d{6}|UNMATCHED", normalized) is None:
        raise ValueError(f"unsafe broker report symbol dir: {storage_symbol!r}")
    return broker_reports_dir(observe_dir) / normalized


def broker_report_path(
    observe_dir: str | Path | None, storage_symbol: str, file_sha256: str,
) -> Path:
    """Return traversal-safe ``broker_reports/<symbol|UNMATCHED>/<sha256>.json``.

    파일명이 내용 해시라 같은 PDF 를 다시 드롭해도 같은 자리에 떨어진다(디듀프 키 = 저장 키).
    """
    digest = str(file_sha256).strip().lower()
    if re.fullmatch(r"[0-9a-f]{64}", digest) is None:
        raise ValueError(f"unsafe broker report digest: {file_sha256!r}")
    return broker_report_symbol_dir(observe_dir, storage_symbol) / f"{digest}.json"


def resolve_knowledge_dir(settings: _SettingsGet) -> Path:
    """env ``DATA_KNOWLEDGE_DIR`` 오버라이드를 :data:`DATA_KNOWLEDGE_DIR` 로 해석(SSOT 헬퍼).

    지식은 **두 프로세스가 함께 본다** — 워커가 쓰고(리포트/제안 처리 시), 러너의 해석 브리핑과
    데스크의 조언·현황 카드가 읽는다. 해석기가 갈리면 "쌓았는데 판단에 안 들어가는" 상태가 된다.
    """
    return Path(settings.get("DATA_KNOWLEDGE_DIR", DATA_KNOWLEDGE_DIR) or DATA_KNOWLEDGE_DIR)


def knowledge_dir(knowledge_root: str | Path | None = None) -> Path:
    """지식 베이스 루트(``data/knowledge``)."""
    return Path(knowledge_root) if knowledge_root is not None else Path(DATA_KNOWLEDGE_DIR)


def knowledge_index_path(knowledge_root: str | Path | None = None) -> Path:
    """Rebuildable SQLite FTS/vector cache over canonical knowledge JSON items."""
    return knowledge_dir(knowledge_root) / "knowledge_index.sqlite3"


def knowledge_history_lake_dir(knowledge_root: str | Path | None = None) -> Path:
    """Knowledge revision Parquet: standard data lake, or an explicitly private root's lake."""
    root = knowledge_dir(knowledge_root)
    return (root.parent if root.name == "knowledge" else root) / "lake" / "analysis"


def knowledge_kind_dir(knowledge_root: str | Path | None, kind: str) -> Path:
    """Return traversal-safe ``knowledge/<KIND>``(대문자 라틴+밑줄만)."""
    normalized = str(kind).strip().upper()
    if re.fullmatch(r"[A-Z_]{3,32}", normalized) is None:
        raise ValueError(f"unsafe knowledge kind: {kind!r}")
    return knowledge_dir(knowledge_root) / normalized


def knowledge_item_path(
    knowledge_root: str | Path | None, kind: str, item_id: str,
) -> Path:
    """Return traversal-safe ``knowledge/<KIND>/<item_id>.json``(id = hex 해시)."""
    normalized = str(item_id).strip().lower()
    if re.fullmatch(r"[0-9a-f]{16,64}", normalized) is None:
        raise ValueError(f"unsafe knowledge item id: {item_id!r}")
    return knowledge_kind_dir(knowledge_root, kind) / f"{normalized}.json"


def quote_poll_path(state_dir: str | Path | None = None) -> Path:
    """데스크 시세 폴 산출(``data/state/quote_poll.json``)."""
    return _under(state_dir, DATA_STATE_DIR, QUOTE_POLL_FILENAME)


def quote_watch_dir(state_dir: str | Path | None = None) -> Path:
    """"보는 중" 마커 디렉토리(``data/state/quote_watch``) — 데스크가 쓰고 워커가 읽는다."""
    return _under(state_dir, DATA_STATE_DIR, QUOTE_WATCH_DIRNAME)


def live_chart_bars_path(state_dir: str | Path | None = None) -> Path:
    """분석 워커가 쓰고 keyless 데스크가 읽는 KR/US 실시간 1분봉 스냅샷."""
    return _under(state_dir, DATA_STATE_DIR, LIVE_CHART_BARS_FILENAME)


def display_extended_chart_path(
    observe_dir: str | Path | None, market: str, symbol: str,
) -> Path:
    """Display-only extended-session minute bars, isolated from decision ChartSeries."""
    board = str(market).strip().upper()
    code = str(symbol).strip().upper()
    if board not in {"KR", "US"}:
        raise ValueError(f"unsupported display chart market: {market!r}")
    if re.fullmatch(r"[A-Z0-9._-]{1,24}", code) is None:
        raise ValueError(f"unsafe display chart symbol: {symbol!r}")
    return _under(observe_dir, DATA_OBSERVE_DIR, DISPLAY_EXTENDED_CHART_DIRNAME) / f"{board}_{code}.json"


def strategy_proposals_dir(observe_dir: str | Path | None = None) -> Path:
    """KN-1 전략 제안 디렉토리(``data/observe/strategy_proposals``)."""
    return _under(observe_dir, DATA_OBSERVE_DIR, STRATEGY_PROPOSALS_DIRNAME)


def strategy_proposal_path(observe_dir: str | Path | None, proposal_id: str) -> Path:
    """Return traversal-safe ``strategy_proposals/<proposal_id>.json``(id = hex 해시)."""
    normalized = str(proposal_id).strip().lower()
    if re.fullmatch(r"[0-9a-f]{16,64}", normalized) is None:
        raise ValueError(f"unsafe strategy proposal id: {proposal_id!r}")
    return strategy_proposals_dir(observe_dir) / f"{normalized}.json"


def analysis_jobs_dir(state_dir: str | Path | None = None) -> Path:
    """Typed ANALYZE_SYMBOL request/receipt jobs owned by the external analysis worker."""
    return _under(state_dir, DATA_STATE_DIR, ANALYSIS_JOBS_DIRNAME)


def analysis_job_path(state_dir: str | Path | None, request_id: str) -> Path:
    """Return traversal-safe ``analysis_jobs/<request_id>.json``."""
    normalized = str(request_id).strip()
    if re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,127}", normalized) is None:
        raise ValueError(f"unsafe analysis request_id: {request_id!r}")
    return analysis_jobs_dir(state_dir) / f"{normalized}.json"


def portfolio_admission_jobs_dir(state_dir: str | Path | None = None) -> Path:
    """KP-3b 편입/제거 job 디렉토리(:func:`analysis_jobs_dir` 형제 · state 계층).

    job 은 **요청 마커**라 러너 내부 상태(state)에 살고, 그 job 이 적용한 결과(목표 스냅샷·사건
    저널)는 원장 계층(``data/ledger/<mode>/``)에 산다 — 요청과 원장을 같은 자리에 두면 어느 쪽이
    사실인지 흐려진다.
    """
    return _under(state_dir, DATA_STATE_DIR, PORTFOLIO_ADMISSION_JOBS_DIRNAME)


def portfolio_admission_job_path(state_dir: str | Path | None, request_id: str) -> Path:
    """Return traversal-safe ``portfolio_admission_jobs/<request_id>.json``."""
    normalized = str(request_id).strip()
    if re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,127}", normalized) is None:
        raise ValueError(f"unsafe portfolio admission request_id: {request_id!r}")
    return portfolio_admission_jobs_dir(state_dir) / f"{normalized}.json"


def chart_series_dir(observe_dir: str | Path | None = None) -> Path:
    """종목별 ChartSeries 최신 revision 디렉토리."""
    return _under(observe_dir, DATA_OBSERVE_DIR, CHART_SERIES_DIRNAME)


def surface_command_receipts_dir(state_dir: str | Path | None = None) -> Path:
    """Desk command request/terminal receipt ledger directory."""
    return _under(state_dir, DATA_STATE_DIR, SURFACE_COMMAND_RECEIPTS_DIRNAME)


def scenario_evaluations_dir(state_dir: str | Path | None = None) -> Path:
    """Operator-created scenario evaluation requests; never order requests."""
    return _under(state_dir, DATA_STATE_DIR, SCENARIO_EVALUATIONS_DIRNAME)


def scenario_evaluation_path(state_dir: str | Path | None, request_id: str) -> Path:
    """Return traversal-safe ``scenario_evaluations/<request_id>.json``."""
    normalized = str(request_id).strip()
    if re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,127}", normalized) is None:
        raise ValueError(f"unsafe scenario evaluation request_id: {request_id!r}")
    return scenario_evaluations_dir(state_dir) / f"{normalized}.json"


def scenario_evaluation_jobs_dir(state_dir: str | Path | None = None) -> Path:
    """Explicit EVALUATE_SCENARIOS request and terminal receipt directory."""
    return _under(state_dir, DATA_STATE_DIR, SCENARIO_EVALUATION_JOBS_DIRNAME)


def scenario_evaluation_job_path(state_dir: str | Path | None, request_id: str) -> Path:
    """Return traversal-safe ``scenario_evaluation_jobs/<request_id>.json``."""
    normalized = str(request_id).strip()
    if re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,127}", normalized) is None:
        raise ValueError(f"unsafe scenario evaluation job request_id: {request_id!r}")
    return scenario_evaluation_jobs_dir(state_dir) / f"{normalized}.json"


def market_briefs_dir(state_dir: str | Path | None = None) -> Path:
    """Immutable PREMARKET/INTRADAY/POSTMARKET brief documents."""
    return _under(state_dir, DATA_STATE_DIR, MARKET_BRIEFS_DIRNAME)


def surface_command_receipt_path(
    state_dir: str | Path | None,
    request_id: str,
) -> Path:
    """Return traversal-safe ``surface_command_receipts/<request_id>.json``."""
    normalized = str(request_id).strip()
    if re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,127}", normalized) is None:
        raise ValueError(f"unsafe surface request_id: {request_id!r}")
    return surface_command_receipts_dir(state_dir) / f"{normalized}.json"


def chart_series_revision_dir(observe_dir: str | Path | None = None) -> Path:
    """후보·시나리오·포지션이 pin한 ChartSeries 불변 revision 디렉토리."""
    return chart_series_dir(observe_dir) / "by_id"


def chart_series_revision_path(
    observe_dir: str | Path | None,
    bar_set_id: str,
) -> Path:
    """Return a traversal-safe immutable ``by_id/<bar_set_id>.json`` path."""
    normalized_id = str(bar_set_id).strip()
    if (
        not normalized_id.startswith("bars_")
        or re.fullmatch(r"bars_[A-Fa-f0-9]{24}", normalized_id) is None
    ):
        raise ValueError(f"unsafe chart bar_set_id: {bar_set_id!r}")
    return chart_series_revision_dir(observe_dir) / f"{normalized_id}.json"


def chart_series_path(
    observe_dir: str | Path | None,
    market: str,
    symbol: str,
    interval: str,
) -> Path:
    """Return a traversal-safe ``<market>_<symbol>_<interval>.json`` chart path."""
    normalized_market = str(market).upper()
    normalized_symbol = str(symbol).strip()
    normalized_interval = str(interval).strip()
    if normalized_market not in {"KR", "US", "CRYPTO"}:
        raise ValueError(f"unsupported chart market: {market!r}")
    for value, name in ((normalized_symbol, "symbol"), (normalized_interval, "interval")):
        if (
            not value or value.startswith(".")
            or re.fullmatch(r"[A-Za-z0-9_-]+", value) is None
        ):
            raise ValueError(f"unsafe chart {name}: {value!r}")
    return chart_series_dir(observe_dir) / (
        f"{normalized_market}_{normalized_symbol}_{normalized_interval}.json"
    )


def analysis_lake_dir(observe_dir: str | Path | None = None) -> Path:
    """분석 lake 루트 — ``<data>/observe`` 의 형제 ``<data>/lake/analysis``.

    종목분석 정본(``analysis_deep.v1``, :class:`~stockbot.analysis.company_analysis_store.CompanyAnalysisStore`)·
    1단 전 종목 분석·공시 원문/요지(``filing_documents.v1`` · ``filing_digests.v1``)가 여기 산다. 규칙과 쓰기는
    Rust ``stock_analysis``(``stockcore.analysis_*`` 바인딩)가 소유하고 Rust 표면도 ``<data>/lake/analysis``
    를 읽는다.

    이름이 ``observe`` 가 아닌 관측 폴더(테스트·도구의 개별 폴더)는 자기 안에 ``lake/analysis`` 를 둔다 —
    형제에 두면 같은 부모를 쓰는 다른 폴더(pytest 의 ``tmp_path`` 들은 부모가 같다)와 lake 가 섞인다. 운영
    관측 루트는 언제나 ``<data>/observe`` 라 운영 경로는 하나다.
    """
    base = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    if base.name == Path(DATA_OBSERVE_DIR).name:
        return base.parent / "lake" / "analysis"
    return base / "lake" / "analysis"


def analysis_artifact_lake_dir(state_dir: str | Path | None = None) -> Path:
    """Same project analysis lake, resolved from a research producer's state root.

    Custom non-state roots remain isolated within themselves, as observe roots do.
    """
    base = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    if base.name == "state":
        return base.parent / "lake" / "analysis"
    return base / "lake" / "analysis"


def analysis_symbol(market: str, symbol: str) -> tuple[str, str]:
    """종목분석 신원 ``(market, symbol)`` 을 검증해 돌려준다(시장 대문자, 기호는 공백 제거).

    시장은 분석 lake 가 받는 ``KR`` · ``US`` 만, 기호는 ``[A-Za-z0-9._-]+``(``.`` 로 시작 금지) — 옛 JSON
    저장 경로 검증기와 같은 규칙이라 요청·편입 job 의 기호 판정이 바뀌지 않는다.
    """
    normalized_market = str(market).upper()
    normalized_symbol = str(symbol).strip()
    if normalized_market not in {"KR", "US"}:
        raise ValueError(f"unsupported analysis market: {market!r}")
    if (
        not normalized_symbol
        or normalized_symbol.startswith(".")
        or re.fullmatch(r"[A-Za-z0-9._-]+", normalized_symbol) is None
    ):
        raise ValueError(f"unsafe analysis symbol: {symbol!r}")
    return normalized_market, normalized_symbol


def reject_records_dir(observe_dir: str | Path | None = None) -> Path:
    """거래 코호트 reject jsonl 디렉토리(``data/observe/reject_records``). observe_dir 미지정 시 기본."""
    return _under(observe_dir, DATA_OBSERVE_DIR, REJECT_RECORDS_DIRNAME)


def entry_deny_log_path(base_dir: str | Path) -> Path:
    """W5-L2 armed-but-denied 진입 원장 base 경로(``<base_dir>/entry_deny.jsonl``).

    ``base_dir`` = 이미 해소된 mode 파티션 log_dir(order 러너=data/ledger/<mode>·shadow=counterfactual) —
    risk_score.jsonl·reconcile 형제 위치라 파티션 firewall 을 그대로 승계한다(계층 루트를 이 함수가 다시
    풀지 않음). ``append_dated_jsonl`` 이 이 base 를 일자 파티션(entry_deny-<date>.jsonl)으로 라우팅한다."""
    return Path(base_dir) / ENTRY_DENY_LOG_FILENAME


def review_agenda_log_path(base_dir: str | Path) -> Path:
    """STR-5 회고 의제 원장 base 경로(``<base_dir>/review_agenda.jsonl``).

    ``base_dir`` = 이미 해소된 mode 파티션 log_dir(:func:`entry_deny_log_path` 동형 규약).
    ``append_dated_jsonl`` 이 일자 파티션(review_agenda-<date>.jsonl)으로 라우팅한다."""
    return Path(base_dir) / REVIEW_AGENDA_LOG_FILENAME


def gate_funnel_log_path(base_dir: str | Path) -> Path:
    """SH-3.6 게이트 유지율 계측 원장 base 경로(``<base_dir>/gate_funnel.jsonl``).

    ``base_dir`` = 이미 해소된 mode 파티션 log_dir(:func:`entry_deny_log_path` 동형 규약 — 계층 루트를
    이 함수가 다시 풀지 않는다). ``append_dated_jsonl`` 이 일자 파티션(gate_funnel-<date>.jsonl)으로
    라우팅한다."""
    return Path(base_dir) / GATE_FUNNEL_LOG_FILENAME


def band_transition_log_path(base_dir: str | Path) -> Path:
    """DK-18 S2-① band 전이 원장 base 경로(``<base_dir>/band_transitions.jsonl``).

    ``base_dir`` = 이미 해소된 mode 파티션 log_dir(order 러너=data/ledger/<mode>·shadow=counterfactual)
    또는 리플레이 run 디렉토리 — 계층 루트를 이 함수가 다시 풀지 않는다(:func:`entry_deny_log_path`
    동형 규약). ``append_dated_jsonl`` 이 이 base 를 일자 파티션(band_transitions-<date>.jsonl)으로
    라우팅한다."""
    return Path(base_dir) / BAND_TRANSITION_LOG_FILENAME


def us_intraday_evidence_log_path(base_dir: str | Path) -> Path:
    """U-D 미장 장중 관측 원장 base 경로(``<base_dir>/us_intraday_evidence.jsonl``).

    ``base_dir`` = 이미 해소된 US 원장 파티션(``<US ledger>/observe``) — 계층 루트를 이 함수가
    다시 풀지 않는다(:func:`entry_deny_log_path` 동형 규약). 일자 파티션은
    ``append_dated_jsonl``(KST 기준)이 아니라 **US 거래일**로 라우팅한다 — 14:00 ET 슬롯은 이미
    KST 익일이라 KST 파티션을 쓰면 한 세션이 두 파일로 쪼개진다.
    """
    return Path(base_dir) / US_INTRADAY_EVIDENCE_LOG_FILENAME


def runner_watchdog_log_path(observe_dir: str | Path | None = None) -> Path:
    """W9 러너 워치독 관측 원장(``data/observe/runner_watchdog.jsonl``).

    ``observe_dir`` 미지정 시 :data:`DATA_OBSERVE_DIR` 기본(:func:`surface_snapshot_path` 동형 규약).
    일자 파티션을 두지 않는 이유 = 사건이 드물고(정상 가동이면 0행) "언제부터 러너가 없었나"를
    한 파일에서 이어 읽어야 하기 때문이다.
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / RUNNER_WATCHDOG_LOG_FILENAME


def bar_integrity_verdict_log_path(observe_dir: str | Path | None = None) -> Path:
    """W3 봉 무결성 원장 base 경로(``data/observe/bar_integrity_verdicts.jsonl``).

    ``observe_dir`` 미지정 시 :data:`DATA_OBSERVE_DIR` 기본(:func:`runner_watchdog_log_path` 동형).
    ``append_dated_jsonl`` 이 이 base 를 일자 파티션으로 라우팅하므로 닫힌 날짜는 불변이 되고
    SUSPECT_CA 사후 대조(D+5 precision)가 그 날짜 파일만 읽으면 된다.
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / BAR_INTEGRITY_VERDICT_LOG_FILENAME


def factor_snapshots_dir(observe_dir: str | Path | None = None) -> Path:
    """거래 코호트 factor 스냅샷 디렉토리(``data/observe/factor_snapshots``). observe_dir 미지정 시 기본."""
    return _under(observe_dir, DATA_OBSERVE_DIR, FACTOR_SNAPSHOTS_DIRNAME)


def first5m_volume_dir(observe_dir: str | Path | None = None) -> Path:
    """첫5분 거래량 원장 디렉토리(``data/observe/first5m_volume``). observe_dir 미지정 시 기본."""
    return _under(observe_dir, DATA_OBSERVE_DIR, FIRST5M_VOLUME_DIRNAME)


def live_session_audit_dir(observe_dir: str | Path | None = None) -> Path:
    """실가동 세션 감사 원장 디렉토리(``data/observe/live_session_audit``). 미지정 시 계층 기본.

    ``first5m_volume_dir`` 동형 규약(관측 계층 산출물). 생산자 = 분석 워커의 세션 감사 슬롯,
    소비자 = 데스크 시스템 화면 카드. 파일은 세션이 닫힌 뒤 한 번만 쓰이므로 닫힌 날짜는
    불변이다 — 사후에 "그날 무엇이 어긋났나"를 되물을 수 있는 유일한 근거다.
    """
    return _under(observe_dir, DATA_OBSERVE_DIR, LIVE_SESSION_AUDIT_DIRNAME)


def live_session_audit_path(
    observe_dir: str | Path | None, market: str, session_date: str
) -> Path:
    """한 시장·한 세션의 감사 파일(``live_session_audit/<market>_<YYYY-MM-DD>.json``).

    시장·날짜는 파일명 1컴포넌트가 되므로 여기서 fail-loud 검증한다(:func:`chart_series_path`
    동형 — 경로 조립으로 위험 문자를 흘리지 않는다). 시장 축을 파일명에 두는 이유 = KR/US 는
    캘린더가 달라 같은 날짜여도 다른 세션이고, 한 파일에 섞으면 판정이 뒤엉킨다.
    """
    normalized_market = str(market).upper()
    if normalized_market not in {"KR", "US"}:
        raise ValueError(f"unsupported live session audit market: {market!r}")
    normalized_date = str(session_date).strip()
    if re.fullmatch(r"\d{4}-\d{2}-\d{2}", normalized_date) is None:
        raise ValueError(f"unsafe live session audit date: {session_date!r}")
    return live_session_audit_dir(observe_dir) / f"{normalized_market}_{normalized_date}.json"


def dashboard_cache_dir(observe_dir: str | Path | None = None) -> Path:
    """대시보드 런타임 캐시 디렉토리(``data/observe/dashboard_cache``). observe_dir 미지정 시 기본."""
    return _under(observe_dir, DATA_OBSERVE_DIR, DASHBOARD_CACHE_DIRNAME)


def core_screen_dir(observe_dir: str | Path | None = None) -> Path:
    """SC-2 횡단면 core 편입 후보 스크린 디렉토리(``data/observe/core_screen``). 미지정 시 기본.

    per-date 스냅샷(:func:`core_screen_snapshot_path`)이 쌓이는 자리다 — 하루치를 덮어쓰지 않고
    날짜별로 남기는 이유는 forward 측정(``core_screen_forward``)이 **과거 등재일**을 판정 기준으로
    쓰기 때문이다(스냅샷을 지우면 그날의 forward 근거가 함께 사라진다).
    """
    return _under(observe_dir, DATA_OBSERVE_DIR, CORE_SCREEN_DIRNAME)


def core_screen_snapshot_path(
    observe_dir: str | Path | None = None, *, market: str = "KR", trading_date: str
) -> Path:
    """per-date core 스크린 스냅샷 경로(``<observe>/core_screen/<market>_<YYYY-MM-DD>.json``).

    파일명 규약은 candidate/verdict 산출물(``KR_<date>``)과 같다 — 날짜 정렬이 곧 파일 정렬이라
    최신본 선택이 glob+sort 로 끝난다.
    """
    return core_screen_dir(observe_dir) / f"{market}_{trading_date}.json"


def core_screen_deep_dir(observe_dir: str | Path | None = None) -> Path:
    """SC-3 2층 심화 스냅샷 디렉토리(``data/observe/core_screen_deep``). 미지정 시 계층 기본.

    1층(:func:`core_screen_dir`)과 **같은 계층에 나란히** 둔다 — 2층은 1층 스냅샷을 덮어쓰지 않고
    그날의 상위 N 만 DART 정본 재무로 다시 잰 별도 산출물이라, 두 파일을 같은 거래일 키로 짝지어
    읽는다(소비자 = 데스크 카드·forward 측정). 1층 파일이 그대로 남아 있어야 "정본화 전후"가
    화면에서 대조된다.
    """
    return _under(observe_dir, DATA_OBSERVE_DIR, CORE_SCREEN_DEEP_DIRNAME)


def core_screen_deep_snapshot_path(
    observe_dir: str | Path | None = None, *, market: str = "KR", trading_date: str
) -> Path:
    """per-date 2층 심화 스냅샷 경로(``<observe>/core_screen_deep/<market>_<YYYY-MM-DD>.json``).

    파일명 규약을 1층과 동일하게 두는 이유 = 같은 거래일 키로 두 층을 짝지어 판독하기 위해서다.
    """
    return core_screen_deep_dir(observe_dir) / f"{market}_{trading_date}.json"


def core_screen_forward_path(learning_dir: str | Path | None = None) -> Path:
    """SC-2 core 스크린 forward 측정 리포트 경로(``data/learning/core_screen_forward.json``).

    측정물이라 observe 가 아니라 learning 계층이다(verdict_reports 형제). 파일 하나에 전 등재일의
    판정을 모아 두는 이유는 이 리포트가 **스냅샷 + 일봉 캐시에서 전량 재생되는 파생물**이기
    때문이다 — 원장이 아니므로 매 실행에서 통째로 다시 쓰는 것이 안전하다(부분 상태 없음).
    """
    return _under(learning_dir, DATA_LEARNING_DIR, CORE_SCREEN_FORWARD_FILENAME)


def candidate_grade_forward_path(learning_dir: str | Path | None = None) -> Path:
    """S9(d) 후보 등급/역행 태그 forward 정산 리포트(``data/learning/candidate_grade_forward.json``).

    측정물이라 observe 가 아니라 learning 계층이다(:func:`core_screen_forward_path` 형제). 후보
    파일 + 일봉 캐시에서 **전량 재생되는 파생물**이라 파일 하나에 전 스캔 판정을 모아 두고 매
    실행에서 통째로 다시 쓴다(원장이 아니므로 부분 상태가 없다).
    """
    return _under(learning_dir, DATA_LEARNING_DIR, CANDIDATE_GRADE_FORWARD_FILENAME)


def stock_direction_grade_ledger_path(learning_dir: str | Path | None = None) -> Path:
    """W6-b 월말 횡단면 등급 **등록 원장**(``data/learning/stock_direction_grade_observations.jsonl``).

    append-only 인 이유: 등급은 그 관측일의 일봉으로 산출되는데 per-date 일봉 캐시는 보존 창이
    있어(:func:`market_ohlcv_cache_dir`) 오래된 날짜가 사라질 수 있다. 리포트만 두면 그때 이미
    측정된 관측이 조용히 증발한다(``core_screen_forward`` F17 과 같은 계열의 사고). 한 줄 = 한
    관측일 전체(부분 관측이 생기지 않는다).
    """
    return _under(learning_dir, DATA_LEARNING_DIR, STOCK_DIRECTION_GRADE_LEDGER_FILENAME)


def stock_direction_grade_report_path(learning_dir: str | Path | None = None) -> Path:
    """W6-b 등급 2팔 정산 리포트(``data/learning/stock_direction_grade_forward.json``).

    :func:`candidate_grade_forward_path` 형제 — 원장에서 **전량 재생되는 파생물**이라 매 실행에서
    통째로 다시 쓴다(부분 상태 없음).
    """
    return _under(learning_dir, DATA_LEARNING_DIR, STOCK_DIRECTION_GRADE_REPORT_FILENAME)


def us_sec_facts_dir(observe_dir: str | Path) -> Path:
    """US-1 SEC 정규화 재무 compact 캐시 디렉토리(``<us observe>/sec_facts``).

    :func:`us_market_ohlcv_cache_dir` 과 같은 이유로 **observe_dir 이 필수**다 — US 데이터 루트
    SSOT 는 ``us_trade/paths.py``(``data/us/observe``)이고, KR 기본값으로 폴백하면 미장 재무가
    국장 트리에 조용히 섞인다. 파일 = 심볼당 1개(``<SYMBOL>.json``, 심볼은 대문자 시작)이고
    수집 영수증만 ``_receipt.json`` 으로 같은 자리에 놓인다(밑줄 접두 = 심볼과 충돌 불가).
    생산자·판독 계약 SSOT = ``us_trade/observe/providers/sec_facts_store.py``.
    """
    return Path(observe_dir) / US_SEC_FACTS_DIRNAME


def us_sec_facts_path(observe_dir: str | Path, symbol: str) -> Path:
    """한 심볼의 compact SEC 재무 캐시 경로. 심볼은 상장 dot form(``BRK.A``) 그대로 쓴다.

    NASDAQ 심볼 디렉터리가 이미 ``$``·``/``·공백을 걸러낸 뒤라 파일명에 쓸 수 없는 문자는 남지
    않는다(실측 2026-08-23: 유니버스 6,175 전건이 ``[A-Z0-9][A-Z0-9.-]*``). 생산자가 그 규칙을
    한 번 더 검사하고 어긋나면 수집에서 제외한다(경로 조립으로 위험 문자를 흘리지 않는다).
    """
    return us_sec_facts_dir(observe_dir) / f"{symbol}.json"


def us_core_screen_forward_path(learning_dir: str | Path) -> Path:
    """US-1 미장 스크린 forward 예측 등록부(``<us learning>/us_core_screen_forward.json``).

    KR :func:`core_screen_forward_path` 의 미장 자매다. 여기서도 **learning_dir 이 필수** —
    미장 측정물이 국장 learning 계층에 섞이면 두 시장의 판정 계약이 한 파일에서 뒤엉킨다.
    """
    return Path(learning_dir) / US_CORE_SCREEN_FORWARD_FILENAME


def us_stock_direction_grade_ledger_path(learning_dir: str | Path) -> Path:
    """W6-g 미장 월말 횡단면 등급 **등록 원장**(``<us learning>/us_stock_direction_grade_observations.jsonl``).

    KR :func:`stock_direction_grade_ledger_path` 의 미장 자매다. ``learning_dir`` 이 **필수**인
    이유는 :func:`us_core_screen_forward_path` 와 같다 — 기본값으로 폴백하면 미장 관측이 국장
    원장에 섞이고, 캘린더가 다른 두 시장을 한 파일에 섞으면 월 단위 관측 축이 무너진다.
    """
    return Path(learning_dir) / US_STOCK_DIRECTION_GRADE_LEDGER_FILENAME


def us_stock_direction_grade_report_path(learning_dir: str | Path) -> Path:
    """W6-g 미장 등급 2팔 정산 리포트(``<us learning>/us_stock_direction_grade_forward.json``).

    원장에서 **전량 재생되는 파생물**이라 매 실행에서 통째로 다시 쓴다(부분 상태 없음).
    """
    return Path(learning_dir) / US_STOCK_DIRECTION_GRADE_REPORT_FILENAME


def watchlist_thesis_dir(learning_dir: str | Path | None = None) -> Path:
    """durable 워치리스트 thesis 디렉토리(``data/learning/watchlist_thesis``). learning_dir 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, WATCHLIST_THESIS_DIRNAME)


def measurement_candidates_dir(learning_dir: str | Path | None = None) -> Path:
    """측정 코호트 candidate 디렉토리(``data/learning/measurement_candidates``). learning_dir 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, MEASUREMENT_CANDIDATES_DIRNAME)


def measurement_reject_records_dir(learning_dir: str | Path | None = None) -> Path:
    """측정 코호트 reject 디렉토리(``data/learning/measurement_reject_records``). learning_dir 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, MEASUREMENT_REJECT_RECORDS_DIRNAME)


def measurement_factor_snapshots_dir(learning_dir: str | Path | None = None) -> Path:
    """측정 코호트 factor 스냅샷 디렉토리(``data/learning/measurement_factor_snapshots``). 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, MEASUREMENT_FACTOR_SNAPSHOTS_DIRNAME)


def measurement_watchlist_thesis_dir(learning_dir: str | Path | None = None) -> Path:
    """측정 코호트 thesis 디렉토리(``data/learning/measurement_watchlist_thesis``). learning_dir 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, MEASUREMENT_WATCHLIST_THESIS_DIRNAME)


def verdict_reports_dir(learning_dir: str | Path | None = None) -> Path:
    """EOD forward-measurement 리포트 디렉토리(``data/learning/verdict_reports``). learning_dir 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, VERDICT_REPORTS_DIRNAME)


def improvement_dir(learning_dir: str | Path | None = None) -> Path:
    """improvement_loop promotion 기록 디렉토리(``data/learning/improvement``). learning_dir 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, IMPROVEMENT_DIRNAME)


def regime_plan_dir(learning_dir: str | Path | None = None) -> Path:
    """DK-17 국면 포트폴리오 플랜 디렉토리(``data/learning/regime_plan``).

    플랜(당일 1파일 ``regime_plan_<KR_date>.json``·장중 덮어쓰기)과 판정 이력
    (:data:`REGIME_PLAN_JUDGMENT_LOG_FILENAME` — append-only·forward 측정 원장)이 함께 산다.
    learning 계층(측정물·core_screen_forward 형제). learning_dir 미지정 시 기본.
    """
    return _under(learning_dir, DATA_LEARNING_DIR, REGIME_PLAN_DIRNAME)


def equity_curve_dir(learning_dir: str | Path | None = None) -> Path:
    """KP-2 일별 시가평가 자본곡선 원장 디렉토리(``data/learning/equity_curve``).

    ``verdict_reports_dir``/``eod_review_dir`` 동형 규약(learning 계층 산출물). learning_dir 미지정 시 기본.
    """
    return _under(learning_dir, DATA_LEARNING_DIR, EQUITY_CURVE_DIRNAME)


def _safe_mode_component(mode: str, *, label: str) -> str:
    """run 파티션 모드를 경로 1컴포넌트로 정규화(traversal-safe). 위반은 fail-loud.

    ``mode`` = :class:`RunMode` 의 value(``counterfactual``/``live``). 파일명으로 쓰든 디렉토리로
    쓰든 같은 규칙이라 이 함수가 유일 지점이다(:func:`analysis_job_path` 동형 검증).
    """
    normalized = str(mode).strip()
    if re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,31}", normalized) is None:
        raise ValueError(f"unsafe {label} mode: {mode!r}")
    return normalized


def equity_curve_path(learning_dir: str | Path | None = None, *, mode: str) -> Path:
    """모드별 자본곡선 원장 파일(``equity_curve/<mode>.json``).

    ``mode`` = run 파티션 모드 값(``counterfactual``/``live`` — :class:`RunMode` 의 value). 파티션이
    물리적으로 분리된 원장(``data/ledger/<mode>/``)에서 나온 회계를 하나의 파일에 섞지 않는다.
    """
    return equity_curve_dir(learning_dir) / f"{_safe_mode_component(mode, label='equity curve')}.json"


def portfolio_targets_path(ledger_dir: str | Path | None = None, *, mode: str) -> Path:
    """KP-2b 목표비중 스냅샷(``data/ledger/<mode>/portfolio_targets.json``).

    ``mode`` 는 파일명이 아니라 **파티션 디렉토리**다(shadow_book·trade_events 형제 위치) — 목표는
    그 파티션의 회계와 같은 자리에 있어야 대조가 성립한다. ``ledger_dir`` 미지정 시 계층 기본.
    """
    return (
        _under(ledger_dir, DATA_LEDGER_DIR, _safe_mode_component(mode, label="portfolio ledger"))
        / PORTFOLIO_TARGETS_FILENAME
    )


def portfolio_events_path(ledger_dir: str | Path | None = None, *, mode: str) -> Path:
    """KP-2b 목표 사건 저널(``data/ledger/<mode>/portfolio_events.jsonl``) — append-only SSOT."""
    return (
        _under(ledger_dir, DATA_LEDGER_DIR, _safe_mode_component(mode, label="portfolio ledger"))
        / PORTFOLIO_EVENTS_FILENAME
    )


def core_fills_path(ledger_dir: str | Path | None = None, *, mode: str) -> Path:
    """KP-3d core 체결 저널(``data/ledger/<mode>/core_fills.jsonl``) — append-only SSOT.

    ``portfolio_events_path`` 동형 규약(같은 파티션 디렉토리) — core 체결은 그 파티션의 목표·회계와
    같은 자리에 있어야 대조가 성립한다.
    """
    return (
        _under(ledger_dir, DATA_LEDGER_DIR, _safe_mode_component(mode, label="core book"))
        / CORE_FILLS_FILENAME
    )


def core_book_path(ledger_dir: str | Path | None = None, *, mode: str) -> Path:
    """KP-3d core 보유 스냅샷(``data/ledger/<mode>/core_book.json``) — 저널의 파생 투영."""
    return (
        _under(ledger_dir, DATA_LEDGER_DIR, _safe_mode_component(mode, label="core book"))
        / CORE_BOOK_FILENAME
    )


def core_rebalance_status_path(ledger_dir: str | Path | None = None, *, mode: str) -> Path:
    """KP-3d core 리밸런스 실행 영수증(``data/ledger/<mode>/core_rebalance_status.json``).

    원장이 아니라 **마지막 1회 실행의 관측**이다(덮어쓰기·atomic). 데스크가 노출 거버너 상태와
    집행/스킵 사유를 읽는 자리이며, 어떤 회계 판정도 이 파일을 근거로 하지 않는다.
    """
    return (
        _under(ledger_dir, DATA_LEDGER_DIR, _safe_mode_component(mode, label="core book"))
        / CORE_REBALANCE_STATUS_FILENAME
    )


def us_core_fills_path(ledger_dir: str | Path, *, mode: str) -> Path:
    """W7 미장 CORE 체결 저널(``<us ledger>/<mode>/us_core_fills.jsonl``) — append-only SSOT.

    ``ledger_dir`` 이 **필수**인 것은 :func:`us_sec_facts_dir` 과 같은 이유다: US 데이터 루트 SSOT 는
    ``us_trade/paths.py``(``data/us/ledger``)이고, KR 기본값으로 폴백하면 달러 체결이 원화 원장
    디렉토리에 쌓인다(파일명은 달라도 파티션이 섞이는 순간 회계·백업 경계가 무너진다).
    """
    return (
        Path(ledger_dir) / _safe_mode_component(mode, label="us core book")
        / US_CORE_FILLS_FILENAME
    )


def us_core_book_path(ledger_dir: str | Path, *, mode: str) -> Path:
    """W7 미장 CORE 보유 스냅샷(``<us ledger>/<mode>/us_core_book.json``) — 저널의 파생 투영."""
    return (
        Path(ledger_dir) / _safe_mode_component(mode, label="us core book")
        / US_CORE_BOOK_FILENAME
    )


def us_core_status_path(ledger_dir: str | Path, *, mode: str) -> Path:
    """W7 미장 CORE 레인 실행 영수증(``<us ledger>/<mode>/us_core_status.json``).

    KR :func:`core_rebalance_status_path` 동형 — **원장이 아니라 마지막 실행의 관측**이다(덮어쓰기·
    atomic). 리밸런스 판정 사유·스킵 사유와 그날 관측한 마크가 실리며, 어떤 회계 판정도 이 파일을
    근거로 하지 않는다(보유·실현손익의 권위는 저널과 그 재생 스냅샷이다).
    """
    return (
        Path(ledger_dir) / _safe_mode_component(mode, label="us core book")
        / US_CORE_STATUS_FILENAME
    )


def shadow_book_path(log_dir: str | Path) -> Path:
    """ShadowBook D7 영속 파일 경로(``<mode 파티션 log_dir>/shadow_book.json``).

    ``log_dir`` = 이미 해소된 mode 파티션(``resolve_partition(...).log_dir``) — 계층 루트를 이 함수가
    다시 풀지 않는다(:func:`entry_deny_log_path` 동형 규약).
    """
    return Path(log_dir) / SHADOW_BOOK_FILENAME


def shadow_comparison_book_dir(log_dir: str | Path, arm: str) -> Path:
    """독립 자본 LLM 비교 arm의 격리 원장 디렉토리.

    arm 문자열을 경로 컴포넌트로 직접 쓰지 않고 공유 계약의 고정 slug로 변환해 path traversal과
    런타임/측정 리더의 이름 드리프트를 함께 막는다.
    """
    from stockbot.shared.contracts.shadow_comparison import shadow_comparison_arm_slug

    return Path(log_dir) / SHADOW_COMPARISON_BOOKS_DIRNAME / shadow_comparison_arm_slug(arm)


def capital_samples_dir(learning_dir: str | Path | None = None) -> Path:
    """STR-1 실계좌 자본 스냅샷 디렉토리(``data/learning/capital_samples``, 하루 1파일).

    ``toss_pnl_samples_dir`` 동형 규약(계좌 관측 표본 계열). learning_dir 미지정 시 기본.
    """
    return _under(learning_dir, DATA_LEARNING_DIR, CAPITAL_SAMPLES_DIRNAME)


def capital_flow_log_path(learning_dir: str | Path | None = None) -> Path:
    """STR-1 매매 외 현금흐름 원장 base 경로(``data/learning/capital_flows.jsonl``).

    ``append_dated_jsonl`` 이 이 base 를 일자 파티션(capital_flows-<date>.jsonl)으로 라우팅한다.
    mode 파티션이 없는 이유 = 실계좌 입출금은 shadow/live 구분이 없는 계좌 사실이다.
    """
    base = Path(learning_dir) if learning_dir is not None else Path(DATA_LEARNING_DIR)
    return base / CAPITAL_FLOW_LOG_FILENAME


def weekly_review_dir(learning_dir: str | Path | None = None) -> Path:
    """STR-8 주간 회고 산출 디렉토리(``data/learning/weekly_review``, 주 1파일 dated).

    ``eod_review_dir`` 동형 규약(dated 회고 아티팩트 계열).
    """
    return _under(learning_dir, DATA_LEARNING_DIR, WEEKLY_REVIEW_DIRNAME)


def data_completeness_dir(learning_dir: str | Path | None = None) -> Path:
    """DAT-0 요구 입력 완결성 리포트 디렉터리(``data/learning/data_completeness``).

    ``eod_review_dir``/``weekly_review_dir`` 동형 규약(dated learning 산출물 계열).
    """
    return _under(learning_dir, DATA_LEARNING_DIR, DATA_COMPLETENESS_DIRNAME)


def eod_review_dir(learning_dir: str | Path | None = None) -> Path:
    """SH-8.3 장마감 로컬 LLM 매매 회고 브리핑 디렉토리(``data/learning/eod_review``).

    ``verdict_reports_dir``/``improvement_dir`` 동형 규약(dated EOD 아티팩트 계열). learning_dir
    미지정 시 기본.
    """
    return _under(learning_dir, DATA_LEARNING_DIR, EOD_REVIEW_DIRNAME)


def scenario_queue_path(state_dir: str | Path | None = None) -> Path:
    """시나리오 큐 영속 파일 경로.

    ``state_dir`` 미지정 시 :data:`DATA_STATE_DIR` 기본. 러너는 env 오버라이드된 state dir을
    넘기고, 테스트는 tmp_path 를 넘겨 격리한다(전역 파일 미접촉·:func:`watchlist_path` 동형).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / SCENARIO_QUEUE_FILENAME


def index_history_cache_path(market: str = "KOSPI", state_dir: str | Path | None = None) -> Path:
    """regime 백필 지수 history 캐시 경로(I4·재기동 복구용 time-series·market 별 파일).

    KRX OpenAPI 지수 264봉 warmup 을 1회화(디스크 캐시·증분). ``state_dir`` 미지정 시 기본.
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / f"{market.lower()}_index_history.json"


# SH-8.9: 스캔-비의존 시장 레짐 폴백. market_context(코스피/코스닥 trend/vol/composite)의 유일
# producer(build_market_context)는 스캔 경로 안에서만 호출돼, 스캔이 안 돈 동안(재기동 직후·장전·
# 야간) 대시보드 "오늘의 판"이 계산 가능한데도 빈칸이었다(index_history_cache_path 캐시에 264봉
# 이상 이미 있어도 아무도 계산을 안 시킴). 이 파일 = 그 캐시만으로 계산한 MarketContext 산출물
# (후보 파일과 독립 — 후보 파일에 market_context 가 있으면 그쪽이 항상 우선).
MARKET_CONTEXT_FALLBACK_FILENAME = "market_context_fallback.json"


def market_context_fallback_path(state_dir: str | Path | None = None) -> Path:
    """SH-8.9 시장 레짐 폴백 영속 경로. ``state_dir`` 미지정 시 기본(:func:`index_history_cache_path`
    동형 규약 — 같은 캐시 계열이라 같은 루트에 둔다)."""
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / MARKET_CONTEXT_FALLBACK_FILENAME


# W6-e: 시장 내부지표 일 단위 관측 원장(세션 → 20/50/200일선 위 비율·52주 신고/신저·세션간 A/D·
# 쏠림 HHI). market_context_fallback 은 **당일 1건**만 들고 덮어쓰므로 방향 측정의 시계열이 되지
# 못한다 — forward 정산기(learn/measurement/market_direction_forward)가 읽는 축적 원장이 이 파일이다.
MARKET_INTERNALS_HISTORY_FILENAME = "market_internals_history.json"


def market_internals_history_path(state_dir: str | Path | None = None) -> Path:
    """시장 내부지표 일 원장 경로(:func:`market_context_fallback_path` 동형 규약·같은 루트)."""
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / MARKET_INTERNALS_HISTORY_FILENAME


def market_ohlcv_cache_dir(state_dir: str | Path | None = None) -> Path:
    """per-date 전시장 OHLCV 스냅샷 캐시 디렉터리(RS/factor per-symbol history 백엔드).

    날짜별 파일(``{market}_{YYYYMMDD}.json`` = {ticker: [o,h,l,c,v]}) — 완료 거래일당 1 벌크
    fetch 를 1회화(증분·재기동 복구). index_history_cache_path 동형(지수→전시장 확장). warmup 은
    별도 CLI(bulk backfill), 런타임 스캔은 신규 날짜만 증분. ``state_dir`` 미지정 시 기본.
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / MARKET_OHLCV_CACHE_DIRNAME


def kr_liquidity_floor_path(state_dir: str | Path | None = None) -> Path:
    """KR 유동성 하한 재교정 원장 경로(:data:`KR_LIQUIDITY_FLOOR_FILENAME`).

    writer = 라이브 스캔 조립(``scan_orchestration.execute_live_scan``) · reader = 유니버스 하한
    로더·발화 확인 게이트·데스크 방법론. 세 소비자가 같은 파일을 읽어야 하나의 하한이 적용되므로
    경로 해석은 이 함수가 유일 지점이다(리터럴 산재 금지 — 모듈 docstring 규약).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / KR_LIQUIDITY_FLOOR_FILENAME


def us_market_ohlcv_cache_dir(state_dir: str | Path) -> Path:
    """per-date 전유니버스 **US** OHLCV 원장 디렉터리(``US_YYYYMMDD.json``·미장 스캔 write-through).

    :func:`market_ohlcv_cache_dir` 의 미장 자매다. 차이는 **state_dir 이 필수**라는 점 하나 —
    US 데이터 루트 SSOT 는 ``us_trade/paths.py``(``data/us/state``)이고, 여기서 KR 기본값
    (``data/state``)으로 폴백하면 미장 봉이 국장 트리에 조용히 섞인다. 그래서 기본값을 두지 않고
    호출자(US 러너)가 자기 계층 루트를 넘기게 강제한다. 생산자·판독 계약은
    ``us_trade/observe/providers/us_ohlcv_history_store.py`` 가 소유한다.
    """
    return Path(state_dir) / US_MARKET_OHLCV_CACHE_DIRNAME


def us_breadth_daily_path(state_dir: str | Path) -> Path:
    """미장 **시장 내부지표 일 원장** 경로(A/D·이평 상회 비율·52주 신고가저가 — 세션당 1행).

    :func:`us_market_ohlcv_cache_dir` 와 같은 규약이다(``state_dir`` 필수 — US 루트 SSOT 는
    ``us_trade/paths.py``, KR 기본값으로 폴백하면 미장 관측이 국장 트리에 섞인다). 내용은 그
    OHLCV 원장에서 **계산된 파생 관측물**이라 신규 네트워크 콜이 없고, 세션 키는 한 번 쓰이면
    덮이지 않는다(불변 — 측정의 전제). 생산·판독 계약은
    ``us_trade/observe/providers/us_breadth_provider.py`` 가 소유한다.
    """
    return Path(state_dir) / US_BREADTH_DAILY_FILENAME


def krx_supply_short_cache_dir(state_dir: str | Path | None = None) -> Path:
    """KRX 수급·공매도 일 캐시 공통 루트(하위 provider별 per-date 파일)."""
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / KRX_SUPPLY_SHORT_CACHE_DIRNAME


def krx_short_balance_ledger_dir(state_dir: str | Path | None = None) -> Path:
    """공매도 순보유잔고 원장 루트(``data/state/krx_supply_short/short_balance``).

    파일 1개 = 공표일 1개(``KR_short_balance_<YYYYMMDD>.json``). 유일 writer 는 인박스 임포터
    (:mod:`trade.observe.providers.krx_short_balance_inbox`)이고 provider 는 판독만 한다.
    """
    return krx_supply_short_cache_dir(state_dir) / KRX_SHORT_BALANCE_LEDGER_DIRNAME


def inbox_krx_short_balance_dir(inbox_dir: str | Path | None = None) -> Path:
    """공매도 순보유잔고 CSV 드롭 디렉토리(``data/inbox/krx_mdc/short_balance``)."""
    return (
        _under(inbox_dir, DATA_INBOX_DIR, INBOX_KRX_MDC_DIRNAME)
        / INBOX_KRX_SHORT_BALANCE_DIRNAME
    )


def inbox_krx_short_balance_processed_dir(inbox_dir: str | Path | None = None) -> Path:
    """처리 끝난 원 CSV 보관 디렉토리. 드레인은 비재귀라 여기 파일은 재처리되지 않는다."""
    return inbox_krx_short_balance_dir(inbox_dir) / INBOX_PROCESSED_DIRNAME


def kis_sector_master_cache_path(state_dir: str | Path | None = None) -> Path:
    """SH-8.15 종목→업종코드 마스터 캐시 경로(KIS ``*_code.mst`` 파싱 결과·일 단위 갱신).

    마스터 원본은 로그인·API 콜 없는 정적 zip 다운로드라 rate-limit 과 무관하다. 캐시는 매 스캔
    재다운로드를 막고, 다운로드 실패 시 **마지막 성공본을 그 취득 시각(``fetched_at_utc``) 그대로**
    쓰기 위한 것이다(값과 as-of 는 항상 함께 — 신선도를 날조하지 않는다).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / KIS_SECTOR_MASTER_FILENAME


def kis_sector_names_cache_path(state_dir: str | Path | None = None) -> Path:
    """SH-8.15 업종코드→한글명 캐시 경로(KIS ``FHPUP02140000`` 스윕 결과·일 단위 갱신).

    스윕은 인증 콜(앱키 rate-limit 을 가동 중 러너와 공유)이라 매 스캔 반복하지 않는다 — 업종
    분류 체계는 거의 안 바뀌므로 하루 1회면 충분하고, 실패 시 마지막 성공본으로 강등한다.
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / KIS_SECTOR_NAMES_FILENAME


def kis_value_master_cache_path(state_dir: str | Path | None = None) -> Path:
    """SC-1② 전 유니버스 밸류 스냅샷 경로(시총·E/P·S/P·OP/P·B/P·ROE — KIS 마스터 파생·일 단위 갱신).

    :func:`kis_sector_master_cache_path` 와 **같은 zip 한 번의 다운로드**에서 나온다(별도 소스가
    아니다). 업종 캐시는 업종 축만 담으므로 이 파일이 밸류의 SSOT 이고, stale 이면 러너가 마스터
    zip 을 다시 받아 재생성한다(무인증 정적 파일 = rate-limit 비용 0).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / KIS_VALUE_MASTER_FILENAME


def us_universe_master_cache_path(state_dir: str | Path | None = None) -> Path:
    """SU-1 미장 검색 유니버스 마스터 경로(NASDAQ 심볼 디렉터리 파싱 결과·일 단위 갱신).

    KR 의 :func:`kis_sector_master_cache_path` 와 같은 자리·같은 규약이다 — 자격증명 없는 정적
    파일에서 producer(분석 워커)가 만들고, keyless 대시보드(``dashboard.universe_reader``)가
    읽기만 한다. 부재는 "US 검색 미준비"라는 사실이지 오류가 아니다(사유와 함께 빈 결과).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / US_UNIVERSE_MASTER_FILENAME


def us_index_history_cache_path(
    symbol: str = "SPY", state_dir: str | Path | None = None
) -> Path:
    """미장 벤치마크 지수(대용 ETF) 일봉 history 캐시 경로 — 베타·잔차변동성의 회귀 대상.

    :func:`index_history_cache_path`(국장 보드별 지수) 의 미장 대응이며 **envelope 스키마도
    같다**(``version``/``idx_name``/``bars``/``provenance`` — codec SSOT =
    ``trade.observe.market_context.krx_index_history``). 파일명을 ``us_`` 로 접두하는 이유는
    보드명(kospi/kosdaq)과 심볼(spy)이 같은 이름공간에 섞이면 "market" 인자에 심볼을 넣는
    호출이 생기기 때문이다 — 두 계열을 파일명에서부터 분리한다. ``state_dir`` 미지정 시 기본.
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / f"us_{symbol.lower()}_index_history.json"


def us_cik_map_cache_path(state_dir: str | Path | None = None) -> Path:
    """SU-3 미장 티커→SEC CIK 맵 경로(``www.sec.gov/files/company_tickers.json`` 파싱·일 갱신).

    :func:`us_universe_master_cache_path` 와 같은 자리·같은 규약이다 — 자격증명 없는 공개 정적
    파일에서 분석 워커가 만들고 읽는다. SEC companyfacts 는 CIK(10자리 zero-pad)로만 조회되므로
    티커→CIK 변환이 재무 배선의 진입점이다. 부재는 "SEC 맵 미준비"라는 사실이지 오류가 아니다.
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / US_CIK_MAP_FILENAME


def us_8k_event_index_path(state_dir: str | Path) -> Path:
    """미장 **8-K 사건 일 색인** 경로(``us_8k_event_index.v1`` — EDGAR 전문검색 파생).

    :func:`us_breadth_daily_path` 와 같은 규약이다(``state_dir`` 필수 — US 데이터 루트 SSOT 는
    ``us_trade/paths.py`` 이고 KR 기본값으로 폴백하면 미장 관측이 국장 트리에 섞인다).
    내용은 거래일별 8-K 제출 목록(항목 코드·CIK·티커·수리시각)이며 생산·판독 계약은
    ``us_trade/observe/providers/us_edgar_fts.py`` 가 소유한다.
    """
    return Path(state_dir) / "us_8k_event_index.json"


ALPHA_VANTAGE_ARTIFACTS: frozenset[str] = frozenset({
    "budget",           # 일 콜 예산 원장(무료 25 req/day 상한 아래 자체 상한)
    "news_sentiment",   # NEWS_SENTIMENT 시장 전체 피드 파생 관측
    "put_call_ratio",   # HISTORICAL_PUT_CALL_RATIO 지수 대용(SPY) 관측
})


def alpha_vantage_state_path(state_dir: str | Path, artifact: str) -> Path:
    """Alpha Vantage 산출물 경로 해석기 — ``alpha_vantage_<artifact>.json`` 한 가족.

    :func:`us_sector_etf_holdings_path` 와 같은 규약(``state_dir`` 필수 — US 데이터 루트 SSOT 는
    ``us_trade/paths.py`` 이고 KR 기본값으로 폴백하면 미장 관측이 국장 트리에 섞인다).  한 소스가
    예산 원장 1개 + 관측 2종을 쓰므로 파일마다 함수를 늘리지 않고 **이름을 화이트리스트로 고정한
    해석기 하나**를 둔다 — 오타로 새 파일이 조용히 생기는 경로를 없앤다(모르는 이름은 ValueError).
    생산·판독 계약은 ``us_trade/observe/providers/alpha_vantage.py`` 가 소유한다.
    """
    name = str(artifact or "").strip()
    if name not in ALPHA_VANTAGE_ARTIFACTS:
        raise ValueError(f"unknown alpha vantage artifact: {artifact!r}")
    return Path(state_dir) / f"alpha_vantage_{name}.json"


def us_sector_etf_holdings_path(state_dir: str | Path) -> Path:
    """미장 **섹터 ETF 보유종목** 관측 경로(``us_sector_etf_holdings.v1`` — SPDR 일간 공시 파생).

    :func:`us_8k_event_index_path` 와 같은 규약(``state_dir`` 필수)이다. 관측 전용 축이라 섹터
    소속 판정의 현행 SSOT(``us_sector_provider`` NASDAQ 스크리너)를 대체하지 않는다 — 두 소스의
    불일치 계량이 용도이며 생산·판독 계약은
    ``us_trade/observe/providers/spdr_sector_holdings.py`` 가 소유한다.
    """
    return Path(state_dir) / "us_sector_etf_holdings.json"


def watchlist_path(state_dir: str | Path | None = None) -> Path:
    """워치리스트 큐레이션 영속 파일 경로.

    ``state_dir`` 미지정 시 :data:`DATA_STATE_DIR` 기본. 러너는 env 오버라이드된 state dir을
    넘기고, 테스트는 tmp_path 를 넘겨 격리한다(전역 파일 미접촉).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / WATCHLIST_STATE_FILENAME


def watchlist_news_path(state_dir: str | Path | None = None) -> Path:
    """관심종목별 뉴스 캐시 경로. ``state_dir`` 미지정 시 :data:`DATA_STATE_DIR`(watchlist_path 동형)."""
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / WATCHLIST_NEWS_FILENAME


def watchlist_requests_dir(state_dir: str | Path | None = None) -> Path:
    """수동 워치리스트 등록/제거 요청 마커 디렉토리(표면 write → 러너 consume). state_dir 미지정 시 기본."""
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / WATCHLIST_REQUESTS_DIRNAME


def marks_path(state_dir: str | Path | None = None) -> Path:
    """라이브 시세 마크맵(symbol→{price,at}) 영속 경로. observe 루프 write → surface_export read.

    ``state_dir`` 미지정 시 :data:`DATA_STATE_DIR` 기본(watchlist_path 동형·테스트 tmp 격리).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / MARKS_FILENAME


def scan_requests_dir(state_dir: str | Path | None = None) -> Path:
    """on-demand 라이브 스캔 요청 마커 디렉토리(표면 write → 러너 consume). state_dir 미지정 시 기본."""
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / SCAN_REQUESTS_DIRNAME


def control_requests_dir(state_dir: str | Path | None = None) -> Path:
    """조작 요청 마커 디렉토리(대시보드 write → 러너 consume — 집행형 요청: manual_exit 등).

    조작 레이어 B(2026-07-19). kill/pause 는 여기가 아니라 상태 파일 직접 write(즉시성) —
    이 디렉토리는 코어 검증·집행이 필요한 요청형만 담는다(scan_requests_dir 동형 규약).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / CONTROL_REQUESTS_DIRNAME


def toss_refresh_requests_dir(state_dir: str | Path | None = None) -> Path:
    """Desk → isolated Toss poller refresh markers. No credentials travel with the file."""
    return _under(state_dir, DATA_STATE_DIR, TOSS_REFRESH_REQUESTS_DIRNAME)


def toss_followup_requests_dir(state_dir: str | Path | None = None) -> Path:
    """Credentialed Toss poller → keyless follow-up consumer markers (sync_id only, no secret)."""
    return _under(state_dir, DATA_STATE_DIR, TOSS_FOLLOWUP_REQUESTS_DIRNAME)


def holding_events_path(state_dir: str | Path | None = None) -> Path:
    """STR-9 보유 종목 이벤트 캘린더 파일(``data/state/holding_events.v1.json``)."""
    base = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return base / HOLDING_EVENTS_FILENAME


def toss_entry_reviews_dir(state_dir: str | Path | None = None) -> Path:
    """Frozen buy-score / scale-in receipts keyed by external position_id."""
    return _under(state_dir, DATA_STATE_DIR, TOSS_ENTRY_REVIEWS_DIRNAME)


def toss_orders_dir(state_dir: str | Path | None = None) -> Path:
    """Idempotent GET /orders history, one file per Toss orderId."""
    return _under(state_dir, DATA_STATE_DIR, TOSS_ORDERS_DIRNAME)


def toss_pnl_samples_dir(learning_dir: str | Path | None = None) -> Path:
    """Daily Toss holdings+cash samples used to grow week/month P&L from today."""
    return _under(learning_dir, DATA_LEARNING_DIR, TOSS_PNL_SAMPLES_DIRNAME)


def entry_pause_path(state_dir: str | Path | None = None) -> Path:
    """운영자 진입 일시정지 상태 파일 경로(kill_switch.json 형제 — 공유 state root).

    대시보드가 write({"active": bool, "reason", "at"}), 러너 진입 게이트가 fail-safe read
    (trade/risk/kill_switch.py read_pause_active — 손상 = paused 보수). EXIT/관리 무접촉.
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / ENTRY_PAUSE_FILENAME


def surface_snapshot_path(observe_dir: str | Path | None = None) -> Path:
    """운영표면 export 스냅샷 파일 경로(S6-A/D4).

    ``observe_dir`` 미지정 시 :data:`DATA_OBSERVE_DIR` 기본. 러너는 env 오버라이드된 observe dir을
    넘기고, 테스트는 tmp_path 를 넘겨 격리한다(전역 파일 미접촉·:func:`watchlist_path` 동형).
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / SURFACE_SNAPSHOT_FILENAME


def desk_surface_snapshot_path(observe_dir: str | Path | None = None) -> Path:
    """Browser boot projection stored beside :func:`surface_snapshot_path`."""
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / DESK_SURFACE_SNAPSHOT_FILENAME


def watchlist_disclosures_path(observe_dir: str | Path | None = None) -> Path:
    """Fast OpenDART/SEC receipt feed for active Desk watchlist symbols."""
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / WATCHLIST_DISCLOSURES_FILENAME


def intake_summary_path(observe_dir: str | Path | None = None) -> Path:
    """후보→시나리오 전환 요약 durable 파일 경로(W6-S4·:func:`surface_snapshot_path` 동형 규약).

    ``observe_dir`` 미지정 시 :data:`DATA_OBSERVE_DIR` 기본. 러너는 env 오버라이드된 observe dir을
    넘기고, 테스트는 tmp_path 를 넘겨 격리한다(전역 파일 미접촉).
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / INTAKE_SUMMARY_FILENAME


def watch_marks_path(observe_dir: str | Path | None = None) -> Path:
    """워치리스트 EOD 종가 마크 파일 경로(감시 품질 슬라이스 — :func:`intake_summary_path` 동형 규약).

    스캔 큐레이션 훅이 universe bulk 에서 조인해 write(추가 API 콜 0) → surface_export 가
    워치리스트 행 current_price 폴백으로 read. ``observe_dir`` 미지정 시 :data:`DATA_OBSERVE_DIR`.
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / WATCH_MARKS_FILENAME


def sector_rs_snapshot_path(
    observe_dir: str | Path | None = None, *, market: str = "KR"
) -> Path:
    """섹터 RS 스냅샷 파일 경로(sector_rs.v1 — :func:`surface_snapshot_path` 동형 규약).

    market 별 파일 분리(검수 L1 사전 해소): US 스캔이 sector RS 를 갖게 돼도(U4+) KR 보드를
    덮어쓰지 않는다 — producer/consumer 가 같은 market 인자로 대칭 해석.
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / SECTOR_RS_SNAPSHOT_FILENAME_TMPL.format(market=market)


def sector_flow_snapshot_path(
    observe_dir: str | Path | None = None, *, market: str = "KR"
) -> Path:
    """섹터 자금흐름 스냅샷 경로(sector_flow.v1 — EOD 배치 산출, sector_rs 동형 market 분리)."""
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / SECTOR_FLOW_SNAPSHOT_FILENAME_TMPL.format(market=market)


def owner_requests_path(observe_dir: str | Path | None = None) -> Path:
    """owner 요청 원장 경로(``data/observe/owner_requests.json``).

    봇이 **사람만 할 수 있는 일**(MDC 로그인 세션 CSV 수집·발행처 약관 확인 등)을 남기는 자리다.
    유일 writer = 분석 워커의 ``_refresh_owner_requests`` 슬롯이고, 소비자 = 데스크
    ``/api/owner_requests``(헤더 배지·지도 화면 요청사항 카드)다. 단일 파일인 이유 =
    항목이 드물고(정상이면 0~3건) "지금 무엇이 나를 기다리나"를 한 번에 읽어야 하기 때문이다.
    ``observe_dir`` 미지정 시 :data:`DATA_OBSERVE_DIR` 기본(:func:`aaii_sentiment_path` 동형 규약).
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / "owner_requests.json"


def aaii_sentiment_path(observe_dir: str | Path | None = None) -> Path:
    """AAII 개인투자자 심리 설문 주간 관측 파일 경로(``aaii_sentiment.v1``).

    :func:`vix_term_structure_path` 와 같은 자리·같은 규약이다 — 시장 전체(DAY_LEVEL) 관측이라
    후보 파일이 아니라 이 단일 파일이 SSOT 이고, 생산자 =
    ``trade/observe/providers/aaii_sentiment.py``, 소비자 = 데스크 사실 시트의 시장 소축이다.
    ``observe_dir`` 미지정 시 :data:`DATA_OBSERVE_DIR` 기본.
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / "aaii_sentiment.json"


def vix_term_structure_path(observe_dir: str | Path | None = None) -> Path:
    """VIX 기간구조 일 관측 파일 경로(vix_term_structure.v1 — :func:`watch_marks_path` 동형 규약).

    생산자 = ``trade/observe/providers/vix_term_structure.py``(무키 Yahoo caret 지수·일 단위),
    소비자 = 데스크 트레이더 사실 시트의 시장 소축. DAY_LEVEL 관측이라 후보 파일이 아니라 이
    단일 파일이 SSOT 이고, ``observe_dir`` 미지정 시 :data:`DATA_OBSERVE_DIR` 기본이다.
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / "vix_term_structure.json"
