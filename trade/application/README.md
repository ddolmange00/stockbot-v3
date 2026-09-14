# trade/application — 유스케이스 조립(분석·데스크·잡)

**역할**: 도메인 계약을 조합해 유스케이스 하나를 실행한다. provider 를 주입받으며 **주문을 만들 수 없다**.

```
입력  주입된 조회 전용 소스(KIS·DART·토스) · 영속 계약 · 로컬 LLM
결정  시점고정 사실 조립 → 순수 투영 → LLM 해석 검증 → typed job 제출·적용
출력  CompanyAnalysis 리비전 · 데스크 스냅샷/브리핑 · 평가 요청 · 원장 갱신
```


## 모듈 (워커 = `scripts/ops/*` 분석 워커, infra = 러너)

### 종목분석 (소비자: dashboard·워커·infra·us_trade)

`produce_company_analysis.py` one-shot producer · `produce_kr_company_analysis.py`·`produce_us_company_analysis.py` KR·US 배선 · `build_company_analysis.py` 내용주소 리비전 · `company_analysis_store.py` 원자 저장 · `analyze_symbol.py` quick/full 투영 · `analyze_symbol_jobs.py` typed 잡 · `analysis_context.py` 횡단면 맥락 · `dart_analysis_loaders.py`·`finnhub_analysis_loaders.py`·`news_analysis_loaders.py` PIT 어댑터 · `horizon_scoring.py` 지평 점수 · `build_chart_series.py`·`chart_series_store.py` 차트

### 시나리오·후보 (소비자: infra·워커)

`nominate_candidate.py` 운영자 지명→평가 요청 · `evaluate_scenarios_jobs.py` fail-closed 영수증 잡 · `prepare_shadow_evaluations.py` 큐→분석→평가→지명 루프 · `build_trading_scenario_view.py` 사람이 읽는 투영 · `build_auto_detail.py` AUTO 목록·상세 · `build_instrument_workspace.py` 워크스페이스 · `build_trade_timeline.py` 타임라인

### 포트폴리오·포지션 (소비자: dashboard·워커)

`portfolio_admission_jobs.py` 편입·재목표·제거 잡 · `position_advisor.py` 보유 1건 조언 · `position_narrative.py` 서술 payload · `review_external_position.py` 비집행 리뷰 · `toss_account_ledger.py` 토스 체결·일별 P&L · `trade_plan_review.py` 체결×계획 조인 · `thesis_draft.py` 논지 초안 · `regime_plan_runner.py` 국면 플랜

### 데스크 표면·시세 (소비자: dashboard·infra·워커)

`refresh_desk_market_data.py` `surface_snapshot` 공통 사전 갱신 · `quote_poll.py` 시세 폴 루프 · `live_chart_bars.py`·`kis_live_chart_stream.py` 실시간 1분봉·프레임 검증 · `build_market_brief.py`·`market_brief_store.py` 브리핑 · `desk_methodology.py` 방법론 계약 · `desk_trader_advisor.py` 승인 전략만 논평하는 LLM · `company_decision_packet.py`·`company_research_advisor.py` 결정 패킷·리서치 · `watchlist_disclosure_feed.py` 공시 피드 · `us_index_history.py` SPY 일봉 · `explain_snapshot.py` 설명 요청 · `operator_commands.py` keyless 커맨드

### 외부 컨텍스트 (소비자: entry·infra)

`decision_feature_bundle.py` 권한 방화벽 있는 시점고정 피처 · `external_context_features.py` 런타임 조립 · `external_context_judgment.py` 증거 결박 LLM 판단 · `external_context_policy.py` 정책 검증

### 리포트·지식·전략 (소비자: dashboard·워커)

`broker_report_intake.py` owner PDF→사실 기록 · `discover_broker_reports.py` 네이버 탐색→인테이크 · `filing_digest.py` 공시 원문→LLM 다이제스트 · `filing_intelligence.py` 섹터 인지 트리아지 · `public_figure_digest.py` 인물 원문+반응 · `knowledge_base.py`·`knowledge_index.py` 지식 축적·검색 · `strategy_extraction.py`·`strategy_proposal_store.py` 전략 후보 추출·적용

### LLM 예산·실험 (소비자: 내부·infra·워커)

`llm_prompt_budget.py` 컨텍스트 창 사전 회계 · `run_experiment.py` LAB 실험 러너 · `core_screen_analysis_trigger.py` 상위 종목 심층분석 자동 제출

## 계약·불변식

- **주문 능력 0**: 발주 경로가 없다. `nominate_candidate` 는 평가 요청까지만 만들고 진입 권위는 `entry` 큐다.
- **LLM은 어드바이저**: 산출은 JSON 스키마 검증 통과 필수(`validate_*_advice`), 불법 액션은 무시·로그만. 사실 조립과 해석이 분리돼 있다.
- **프롬프트 예산 선점검**: 요구 토큰을 먼저 계산해 초과면 `PromptBudgetExceeded`. 잘린 답은 쓰지 않는다.
- **시점고정(PIT)**: 분석 리비전은 내용주소이고 결정 시점 이후 데이터를 섞지 않는다. 없는 섹션은 `SectionUnavailable`·`SectionNoData`.
- **typed job = 단일 writer**: 데스크는 잡 파일만 제출하고 원장 적용은 워커 한 곳(`drain_*`).
- **텍스트 위생**: 외부 텍스트는 `text_hygiene` 로 검사한 뒤 LLM 에 넣는다.

## 상태 파일·원장 (`trade/shared/paths.py`)

`company_analysis_dir` · `chart_series_dir` · `analysis_jobs_dir` · `scenario_evaluations_dir`·`scenario_evaluation_jobs_dir` · `portfolio_admission_jobs_dir` · `market_briefs_dir` · `knowledge_dir`·`knowledge_index_path` · `strategy_proposals_dir` · `inbox_reports_dir`→`broker_reports_dir` · `toss_orders_dir`·`toss_entry_reviews_dir`·`toss_pnl_samples_dir` · `quote_poll_path`·`quote_watch_dir` · `live_chart_bars_path` · `external_context_bundles_path`·`external_context_policy_path` · `position_advice_path`·`desk_trader_advice_path`

## 테스트

`tests/unit/` 평면·모듈명 대응 — `test_produce_kr_company_analysis.py`·`test_analyze_symbol_jobs.py`·`test_nominate_candidate.py`·`test_portfolio_admission_jobs.py`·`test_position_advisor.py`·`test_broker_report_intake.py`·`test_llm_prompt_budget.py`. 끝→끝 = `tests/integration/test_stock_desk_workflow.py`.

## 알려진 한계

- LLM 모듈(`*_advisor`·`*_digest`·`thesis_draft`·`strategy_extraction`)은 로컬 Ollama 가 필요하다. 없으면 `*Unavailable`.
- `refresh_desk_market_data.py`·`external_context_features.py`·`desk_trader_advisor.py` 는 1,400~2,800줄대 조립 모듈이라 채워진 축은 영수증으로 본다.
- `finnhub_analysis_loaders.py` 의 소비자는 이 패키지 내부(US producer)뿐이다.

구조 지도 = `../../ARCHITECTURE.md`
