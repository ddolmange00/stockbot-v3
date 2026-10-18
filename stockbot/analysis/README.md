# stockbot/analysis — 종목 분석·데스크 생산자·LLM 해석

**"이 종목이 무엇인가"** 를 point-in-time 정본으로 만들고, 데스크(Rust `stock-surface`)가 읽는 원천과
LLM 해석(세션 브리핑·전망 해설·공시/뉴스 다이제스트)을 생산한다. 주문·진입 결정권은 없다 — 읽기·생산·해석까지다.

```
공시·재무·뉴스·리포트·시세 ─▶ 분석 정본(CompanyAnalysis, 분석 lake) ─▶ Rust 데스크 조회 모델
   ─▶ LLM 해석(사실 묶음 → 한국어 서술, 표시 전용)
```

- 입력: `../markets` 소스, `../shared/contracts`, `data/inbox` 리포트 PDF
- 출력: `CompanyAnalysis`·`ChartSeries` 정본(분석 lake), 세션 브리핑·전망 해설·해석 브리핑, 데스크 수집 원천
- 소비자: `scripts/ops/data_jobs/*`(company_analysis·analysis_requests·analysis_universe·market_brief·outlook_summaries·desk_sections 등) · Rust 데스크(파일·lake 직독)

## 모듈 (45)

- **분석 정본·요청 (10)**: `produce_company_analysis.py`(섹션 조립 진입점), `build_company_analysis.py`, `company_analysis_store.py`(`CompanyAnalysisStore` — 분석 lake `analysis_deep.v1`, revision 누적), `analyze_symbol_jobs.py`(`submit_analyze_symbol` — 요청·영수증), `daily_analysis_basis.py`, `daily_history_reuse.py`, `refill_company_technicals.py`·`restore_sec_dimension_contexts.py`(정본 보정 자식 revision), `universe_inputs.py`(전 종목 1단 분석 입력), `horizon_scoring.py` (지표 판정 `metric_evaluations.py` 는 점수 작업과 함께 Rust `stock_analysis::score_formulas::metric_evaluations` 로 이관·삭제 — `stock-analysis scores`, 2026-10-18)
- **리서치 축 (6)**: `company_macro_context.py`, `company_candidate_review.py`, `business_comparison.py`, `financial_comparison.py`, `macro_economic_reading.py`, `macro_labor_context.py`
- **차트 (2)**: `build_chart_series.py`, `chart_series_store.py` (시세 폴 루프 `quote_poll.py` 는 STR-25 S3 에서 삭제 — 현재가는 Rust `stock-stream` `quotes.v1`, 미장 표시 세션 판정은 `markets/us/calendar/us_session.expected_us_display_session`)
- **공시·리포트·지식 (10)**: `filing_digest.py`(`produce_filing_digest`), `filing_intelligence.py`(`build_filing_findings`·`deterministic_filing_gate`), `broker_report_intake.py`(PDF 인박스 — 네트워크 0), `discover_broker_reports.py`, `knowledge_base.py`(`register_knowledge`·`search_knowledge`), `knowledge_index.py`(임베딩 하이브리드 랭크), `knowledge_history.py`, `knowledge_publication.py`, `analysis_artifact_history.py`, `strategy_extraction.py`·`strategy_catalog_match.py`(추출 후보 ↔ 카탈로그 키 대조, 구 `strategies/catalog_match.py`) (네이버 뉴스 로더 `news_analysis_loaders.py` 는 KR 생산자와 함께 삭제 — 뉴스 = Rust `company_kr/news.rs`·`news_tone.rs`, 2026-10-18)
- **브리핑·매크로·해석 (7)**: `session_brief.py`·`session_brief_inputs.py`(세션 브리핑 `session_brief.v1`), `outlook_summary.py`(전망 해설), `interpretation_brief.py`, `macro_interpretation.py`, `refresh_desk_market_data.py`(데스크 시장 데이터 축 새로고침 — `us_market_brief`·`kr_market_news`·`kr_earnings`·`public_figures`·`open_gap_forecast`·`linked_ideas` 6축은 Rust `stock-surface desk-collect`, 2026-10-14 Python 원본 삭제), `llm_runtime.py`·`llm_prompt_budget.py`(로컬 LLM 런타임·토큰 예산)
- **데스크 원천 (2)**: `desk_source_health_store.py`(축 lease 표 — Rust `desk-collect` 와 같은 표를 쓴다), `holding_events.py`(STR-9 수집 축 — KR 보유 종목 KIS 상태만 수집, 보유×이벤트 결합은 Rust `/api/v1/runtime/holding-events`; 러너 관심 판독 `read_runner_interest` = 보유(수량 있는 `open_positions`)·열린 후보·heartbeat as-of — Python 소비자가 관심 종목을 읽는 유일한 곳, 구 스캔 후보 파일은 읽지 않음, 리드 6e 2026-10-14)
- **요청 트리거 (1)**: `core_screen_analysis_trigger.py`(`plan_analysis_triggers`) (외부 컨텍스트 판단 특징 `decision_feature_bundle.py`·정책 `external_context_policy.py` 는 Rust `stock_strategy::external_context` 로 이관·삭제(STR-25 (C)); 구 러너용 후보 지명·시나리오 평가 요청·Shadow 평가 준비 `nominate_candidate`·`evaluate_scenarios_jobs`·`prepare_shadow_evaluations` 는 소비자가 사라져 STR-25 S3 에서 삭제)
- **외부 포지션·소유 구조 (3)**: `public_figure_digest.py`, `public_figure_feed.py`, `public_figure_store.py` (토큰화 주식 · 대형 계좌 포지션 축은 Rust `stock-surface desk-collect`)

구 데스크(9101)·그 export 전용이던 분석 뷰 빌더·어드바이저(`analyze_symbol`·`analysis_context`·`company_decision_packet`·
`company_research_advisor`·`position_advisor`·`desk_trader_advisor`·`thesis_draft`·`explain_snapshot`·`build_*_view`·
`position_narrative`·`trade_plan_review`·`desk_methodology`·`benchmark_race`·`external_context_features/judgment`·
`market_brief_store`·`build_market_brief`·`watchlist_disclosure_feed`·`review_external_position`·`stock_ownership_radar`·
`open_gap_forecast`·`market_flow_analysis`·`strategy_proposal_store`)는 STR-25 에서 삭제됐다. 화면 섹션 투영은 Rust
`legacy_import::desk_projection` 이다.

## LLM 소비자 분류표 (STR-18, 대표님 2026-09-15)

> **"LLM 역할은 공시·뉴스 읽고 위험성 판단해서 수치화하는 것뿐, 그 이상 매매 간섭 없음."**

경계는 "어디서 LLM 을 부르나"가 아니라 **"무엇을 결정하는 코드가 LLM 을 볼 수 있나"** 다. 판단·집행
계층(`strategies`·`entry`·`scenario`·`position`·`risk`·`execution`·`shared/quant`)은 LLM 모듈을
**import 조차 못 한다**(`tests/unit/test_llm_boundary.py` AST 잠금). LLM 산출이 그 계층에 들어가는
유일한 형태는 **호출자가 넣는 숫자**다(예: `ManageContext.interpretation_catalyst_severity`).

| 소비자 | 산출 | 판정 | 상태 |
|---|---|---|---|
| `filing_digest.py` | 공시 원문 → 항목·severity·방향 | **허용**(공시 수치화) | 가동 |
| `interpretation_brief.py` | 뉴스·스냅샷 → `load_severity_map`·`load_add_caution`·`load_caution_sectors` | **허용**(뉴스 → 관리 해석 축. 소비자 = `app.runtime.order_loop`/`observe_loop` → `ManageContext`) | 가동. 같은 산출물의 **자연어 서술부는 표시 전용**이고 알고리즘화는 S6 |
| `knowledge_index.py` · `knowledge_base.py` | 임베딩 색인·검색 | **허용**(검색 인프라 — 매매 판단 무접촉) | 가동 |
| `llm_prompt_budget.py` · `../shared/local_llm.py` | 토큰 예산·엔드포인트 상수 | **중립 유틸** | 가동 |
| `broker_report_intake.py` · `public_figure_digest.py` · `strategy_extraction.py` | 리포트·발언 원문 → 구조화 | **허용**(원문 판독. 신호 가중 0 — `STRATEGY.md` §9) | 가동 |
| 구 `../learning/measurement/eod_review_brief.py` | EOD 리뷰 자연어 | **금지 분류**(대시보드 자연어) | **삭제 완료**(STR-25 — 구 원장·구 데스크와 함께) |
| 구 `../surface/discord/llm/OllamaAdvisor` | 후보 브리핑 자연어 | **금지**(선정 표면) | **삭제 완료**(STR-18) — 호출부 0 이었고 `llm_summary` 는 항상 None |

- 판단 경로 LLM import 0 · `import ollama` 저장소 전체 0 = `tests/unit/test_llm_boundary.py`.
- 금지 분류 항목은 모두 삭제됐다(STR-18·STR-25). 이 표가 "무엇이 아직 LLM 서술인가"의 정본이다.

## 계약·불변식

- 분석 정본은 **immutable revision** 이다. 같은 심볼의 새 분석은 덮어쓰지 않고 새 리비전으로 쌓인다.
- LLM 은 **해석기**다 — 최종 BUY/SELL, 스탑 무시, 리스크 override, stale 데이터 승인 금지. 출력은 스키마 검증하고 불법 액션은 로그만 남긴다.
- **LLM 은 판단 계층에 import 되지 않는다**(STR-18 경계 테스트). 산출은 숫자로만 주입된다.
- 해석 생산은 **사실 묶음 → 프롬프트 → 검증** 순서다. 사실이 없으면 `*Unavailable` 로 올리고 빈 화면·기본값으로 강등하지 않는다.
- 해설은 **템플릿 문구가 아니라 원문 실독 다이제스트·실관측 판정**으로 만든다(`public_figure_digest` 계층).
- `broker_report_intake` 는 네트워크를 타지 않는다. 원본 PDF 는 owner 자산이라 삭제하지 않고 `processed/` 로만 옮긴다.
- 외부 문서 텍스트는 `../shared/utils/text_hygiene.py` 로 주입·비밀 오염을 검출한 뒤 프롬프트에 넣는다.

## 상태 파일 (`../shared/paths.py`)

`analysis_lake_dir()` · `chart_series_dir()` · `analysis_jobs_dir()` · `scenario_evaluations_dir()`·`scenario_evaluation_jobs_dir()` · `broker_reports_dir()` + `inbox_reports_dir()`/`inbox_reports_processed_dir()` · `knowledge_dir()`·`knowledge_index_path()` · `strategy_proposals_dir()`

## 테스트

`tests/unit/` — `test_analyze_symbol_jobs.py`, `test_company_analysis*.py`, `test_company_macro_context.py`, `test_filing_*.py`, `test_broker_report_intake.py`, `test_knowledge_*.py`, `test_session_brief.py`, `test_outlook_summaries.py`, `test_public_figure_*.py`, `test_llm_boundary.py`(경계 잠금)

## 알려진 한계

- `us_research_bundle.py` 는 유일한 소비자(US 기업분석 Python 생산자)와 함께 T4.1-B(2026-10-18)에 삭제 — 미장 리서치 구획은 Rust `stock-analysis company-us`(`company_us/research.rs`).
- `strategy_extraction.py`·`knowledge_index.py` 는 확인된 소비자가 테스트뿐이다(런타임 배선 `미확인`).
- LLM 어드바이저는 로컬 Ollama 엔드포인트(`../shared/local_llm.py`)에 의존한다. 현재 모델 가동 여부는 `미확인`.

## 관련 문서

`../../ARCHITECTURE.md` §7(LLM) · `../../STRATEGY.md` · `../../PLAN.md`
