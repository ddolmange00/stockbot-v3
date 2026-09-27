# stockbot/analysis — 종목 분석·데스크 생산자·LLM 어드바이저

**"이 종목이 무엇인가"** 를 point-in-time 정본으로 만들고, 데스크(대시보드)가 읽을 뷰와
LLM 어드바이저의 사실 시트를 생산한다. 주문·진입 결정권은 없다 — 읽기·생산·조언까지다.

```
공시·재무·뉴스·리포트·시세 ─▶ 분석 정본(CompanyAnalysis) ─▶ 의사결정 패킷
   ─▶ 데스크 뷰 빌더 / LLM 어드바이저(사실 시트 → 조언) ─▶ surface 표시
```

- 입력: `../markets` 소스, `../shared/contracts`, 시나리오 큐·원장, `data/inbox` 리포트 PDF
- 출력: `CompanyAnalysis`·`MarketBrief`·`ChartSeries` 정본, 데스크 섹션, 조언 레코드
- 소비자: `surface`(데스크·디스코드) · `app`(러너 슬롯) · `portfolio` · `entry` · `markets` · `learning` · `scripts`

## 모듈 (63)

- **분석 정본 (9)**: `produce_company_analysis.py`(`produce_company_analysis` — 섹션 조립 진입점), `build_company_analysis.py`, `company_analysis_store.py`(`CompanyAnalysisStore` — 분석 lake `analysis_deep.v1`, revision 누적), `analysis_context.py`, `analyze_symbol.py`(`build_quick_analysis_view`·`build_full_analysis_view`), `analyze_symbol_jobs.py`(`submit_analyze_symbol` — 요청·영수증), `company_decision_packet.py`, `decision_feature_bundle.py`(`evaluate_eligibility`), `horizon_scoring.py`
- **차트·시세 (5)**: `build_chart_series.py`, `chart_series_store.py`, `quote_poll.py`(`parse_kr_quote`·세션 판정), `benchmark_race.py`, `open_gap_forecast.py`
- **공시·리포트·지식 (10)**: `filing_digest.py`(`produce_filing_digest`), `filing_intelligence.py`(`build_filing_findings`·`deterministic_filing_gate`), `broker_report_intake.py`(PDF 인박스 — 네트워크 0), `discover_broker_reports.py`, `watchlist_disclosure_feed.py`, `news_analysis_loaders.py`, `knowledge_base.py`(`register_knowledge`·`search_knowledge`), `knowledge_index.py`(임베딩 하이브리드 랭크), `strategy_extraction.py`, `strategy_proposal_store.py`
- **브리핑·매크로·외부 컨텍스트 (11)**: `build_market_brief.py`, `market_brief_store.py`, `market_flow_analysis.py`, `macro_interpretation.py`, `interpretation_brief.py`, `us_market_brief.py`, `us_research_bundle.py`, `refresh_desk_market_data.py`(데스크 데이터 새로고침 영수증), `external_context_features.py`, `external_context_judgment.py`, `external_context_policy.py`
- **LLM 어드바이저 (7)**: `desk_trader_advisor.py`(`build_trader_fact_sheet_plan`·`build_llm_request`), `company_research_advisor.py`, `position_advisor.py`, `us_trader_advisor.py`(`produce_us_shadow_plan`), `thesis_draft.py`, `explain_snapshot.py`, `llm_prompt_budget.py`(토큰 예산·스키마 불일치 fail-loud)
- **데스크 뷰 빌더 (9)**: `build_auto_detail.py`, `build_instrument_workspace.py`, `build_trade_timeline.py`, `build_trading_scenario_view.py`, `position_narrative.py`, `trade_plan_review.py`, `desk_methodology.py`, `desk_source_health_store.py`, `linked_ideas.py`
- **보유 이벤트 캘린더 (1)**: `holding_events.py`(`refresh_holding_events`·`build_holding_events`·`earnings_today` — STR-9/STR-10. 관리종목·거래정지(KIS 상태)·실적 예정일(DART 패턴 역산)·ACCUMULATE 재평가 기한을 `data/state/holding_events.v1.json` 에 일 1회 영속. **배당락 축은 소스 미배선 = `ABSENT`**(0건 아님) · 상태 축은 조회 실패율 50% 이상이면 `DEGRADED`·대상 0종목이면 `EMPTY` 로 `attempted`/`failed` 와 함께 난다. 실적 당일이면 회고 의제 원장에 `earnings_review` 각인 — 멱등 키 = `(kind, trading_date, symbol)` JSON 필드)
- **평가 요청·후보 지명 (4)**: `nominate_candidate.py`(`ScenarioEvaluationStore`·후보 정합 검사), `evaluate_scenarios_jobs.py`, `prepare_shadow_evaluations.py`, `core_screen_analysis_trigger.py`(`plan_analysis_triggers`)
- **외부 포지션·소유 구조 (7)**: `review_external_position.py`(`decide_position_review`·`suggest_position_plan`), `stock_ownership_radar.py`, `stock_whale_positions.py`, `tokenized_markets.py`, `public_figure_digest.py`, `public_figure_feed.py`, `public_figure_store.py`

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
| `external_context_features.py` · `external_context_judgment.py` | 외부 축 → `decision_feature_bundle.v1`(score[-1,1]·confidence·LLM delta[-10,10]·abstain) | **허용**(수치화 계약이 경계를 구조로 강제) | 가동 |
| `knowledge_index.py` · `knowledge_base.py` | 임베딩 색인·검색 | **허용**(검색 인프라 — 매매 판단 무접촉) | 가동 |
| `llm_prompt_budget.py` · `../shared/local_llm.py` | 토큰 예산·엔드포인트 상수 | **중립 유틸** | 가동 |
| `broker_report_intake.py` · `public_figure_digest.py` · `strategy_extraction.py` | 리포트·발언 원문 → 구조화 | **허용**(원문 판독. 신호 가중 0 — `STRATEGY.md` §9) | 가동 |
| `desk_trader_advisor.py` · `company_research_advisor.py` · `position_advisor.py` · `us_trader_advisor.py` · `thesis_draft.py` · `explain_snapshot.py` · `position_narrative.py` | 데스크 자연어 조언·서술 | **금지 분류**(관리·시나리오·대시보드 자연어) | **S6 알고리즘화 대상** — 이번 슬라이스는 분류만. 판단 경로 침투는 경계 테스트가 이미 0 으로 잠금 |
| `../learning/measurement/eod_review_brief.py` | EOD 리뷰 자연어 | **금지 분류**(대시보드 자연어) | S6 대상 |
| 구 `../surface/discord/llm/OllamaAdvisor` | 후보 브리핑 자연어 | **금지**(선정 표면) | **삭제 완료**(STR-18) — 호출부 0 이었고 `llm_summary` 는 항상 None |

- 판단 경로 LLM import 0 · `import ollama` 저장소 전체 0 = `tests/unit/test_llm_boundary.py`.
- 금지 분류 중 "S6 대상"은 **아직 비활성화하지 않았다** — 데스크 표면이 죽기 때문이며 결정론 서술로
  대체하는 것이 S6 슬라이스의 일이다. 그 사이 이 표가 "무엇이 아직 LLM 서술인가"의 정본이다.

## 계약·불변식

- 분석 정본은 **immutable revision** 이다. 같은 심볼의 새 분석은 덮어쓰지 않고 새 리비전으로 쌓인다.
- LLM 은 **어드바이저**다 — 최종 BUY/SELL, 스탑 무시, 리스크 override, stale 데이터 승인 금지. 출력은 스키마 검증하고 불법 액션은 로그만 남긴다.
- **LLM 은 판단 계층에 import 되지 않는다**(STR-18 경계 테스트). 산출은 숫자로만 주입된다.
- 조언 생산은 **사실 시트 → 프롬프트 → 검증** 순서다. 사실이 없으면 `*Unavailable` 로 올리고 빈 화면·기본값으로 강등하지 않는다.
- 해설은 **템플릿 문구가 아니라 원문 실독 다이제스트·실관측 판정**으로 만든다(`public_figure_digest` 계층).
- `broker_report_intake` 는 네트워크를 타지 않는다. 원본 PDF 는 owner 자산이라 삭제하지 않고 `processed/` 로만 옮긴다.
- 외부 문서 텍스트는 `../shared/utils/text_hygiene.py` 로 주입·비밀 오염을 검출한 뒤 프롬프트에 넣는다.

## 상태 파일 (`../shared/paths.py`)

`analysis_lake_dir()` · `company_decision_packet_dir()` · `chart_series_dir()` · `market_briefs_dir()` · `analysis_jobs_dir()` · `scenario_evaluations_dir()`·`scenario_evaluation_jobs_dir()` · `broker_reports_dir()` + `inbox_reports_dir()`/`inbox_reports_processed_dir()` · `knowledge_dir()`·`knowledge_index_path()` · `strategy_proposals_dir()` · `position_advice_dir()`·`company_research_advice_dir()`·`desk_trader_advice_path()` · `external_context_bundles_path()`·`external_context_policy_path()`

## 테스트

`tests/unit/` — `test_analyze_symbol.py`, `test_analyze_symbol_jobs.py`, `test_analysis_context.py`, `test_company_analysis*.py`, `test_filing_*.py`, `test_broker_report_intake.py`, `test_knowledge_*.py`, `test_desk_*.py`, `test_position_advisor*.py`, `test_evaluate_scenarios_jobs.py`, `test_trade_plan_review.py`, `test_public_figure_*.py`, `test_llm_boundary.py`(경계 잠금)

## 알려진 한계

- `us_research_bundle.py` 의 확인된 소비자는 `markets` 뿐이다(전용 단위 테스트 미발견).
- `external_context_judgment.py`·`linked_ideas.py`·`open_gap_forecast.py`·`strategy_extraction.py`·`knowledge_index.py`·`llm_prompt_budget.py` 는 확인된 소비자가 테스트뿐이다(런타임 배선 `미확인`).
- LLM 어드바이저는 로컬 Ollama 엔드포인트(`../shared/local_llm.py`)에 의존한다. 현재 모델 가동 여부는 `미확인`.

## 관련 문서

`../../ARCHITECTURE.md` §7(LLM) · `../../STRATEGY.md` · `../../PLAN.md`
