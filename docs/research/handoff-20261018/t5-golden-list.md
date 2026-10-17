# T5.3 골든 재생성 목록 (빌드 단계 G4 에서 실행 — 지금은 목록만)

> 작성 = T5(stockbot-v3-82) 2026-10-18. cargo 실행 0, git 판독만. 기준 머리 = 통합 `wk/33-tonight-base` **a99062857**(6a14831de + 84 KR 뉴스 병합 2). 기준 이후 비교 출발점 = `9284119cb`(태그 `pre-restructure-20261014`, 마지막 Windows 골든 쓰기 — level_engine_real_golden).
> 원천: `docs/research/handoff-20261014/6e-lead.md` §2-9 · `build-checklist.md` §4 · `git log 9284119cb..wk/33-tonight-base -i --grep=golden`(108 커밋) · 시험 소스의 갱신 환경변수(`git grep 'env::var' wk/33-tonight-base -- rust/`). 골든 ↔ 시험 대응은 scratchpad 스크립트(`golden_fns.py`, 아래 §5)로 뽑고 손으로 검토했다.
> **앞으로**: T1–T4 가 골든을 바꾸는 커밋(시험 기대값·직렬화 모양·사유 코드·조회 모델 칸)을 내면 이 파일 §2 표에 줄을 더한다 — T5 가 트랙 인계 노트(`handoff-20261018/t1.md`·`t3.md`·`t4.md`)와 리드 노트에서 모은다. 트랙이 직접 더해도 된다(줄 끝에 커밋 해시).

## 0. 규칙 — 환경변수의 실제 동작 (소스 확인)

| 변수 | 읽는 곳 | 켜지는 조건 | 한정 방법 |
|---|---|---|---|
| `STOCK_HOST_UPDATE_GOLDEN` | stock-host `tests/surface_*.rs`·`derive.rs`·`review_attribution_kernel.rs`·`src/surface_http/symbol_plan/tests.rs` 의 `golden()` 헬퍼 | **값과 무관 — 설정만 돼 있으면**(`var_os(..).is_some()`) 그 실행에서 `golden()` 을 부르는 모든 시험이 파일을 덮어씀. `review_attribution_kernel.rs`·`surface_review_attribution.rs` 는 파일이 없을 때도 씀 | cargo 시험 이름 필터 + `-- --exact`. 시험 하나가 골든 여러 개를 씀(예 `golden_instrument_models_for_both_markets` = SECTIONS × kr/us + chart·runtime_instrument·symbol_quick) → 그 묶음 전체가 다시 쓰임 |
| `STOCK_DATA_UPDATE_GOLDEN` | stock-data `golden_level_engine_real.rs`·`golden_adjust_total_return.rs`·`golden_adjust_unaffected.rs` | 값 무관(`is_some`) | 이름 필터 + `--exact` |
| `STOCK_FILINGS_UPDATE_GOLDEN` | stock-filings `sec_nport_parity.rs` `golden()` | 값 무관, 디렉터리도 만듦 | 이름 필터 + `--exact` |
| `STOCK_ANALYSIS_UPDATE_GOLDEN` | stock-analysis `company_us_golden.rs`(값 == `company_us`) · `report_layout.rs`(쉼표 목록에 `report_layout`) | **값으로 한정** | 값 자체가 한정자. 그래도 이름 필터를 같이 줌 |
| `STOCK_REASONS_UPDATE` | stock-reasons `tests/document.rs`·`coverage.rs` | 값 무관 | `cargo test -p stock-reasons` (crate 전체 = 생성물 2개) |
| `SB6_NATIVE_VALUATION_FIXTURE_DIR` | stock-analysis `tests/pipeline.rs` `export_valuation_fixture` | 경로가 `%TEMP%` 아래·이미 있는 폴더일 때만 거기로 내보냄(저장소에 직접 쓰지 않음) | §3 참조 — 조립은 손 |

명령 모양(PowerShell, 빌드 트리 `C:\t\33-int` 에서, 무거운 cargo 는 한 번에 하나):

```powershell
$env:STOCK_HOST_UPDATE_GOLDEN = '1'
cargo test -p stock-host --test surface_analysis golden_instrument_models_for_both_markets -- --exact
Remove-Item Env:STOCK_HOST_UPDATE_GOLDEN
```

lib 안 시험(symbol_plan): `cargo test -p stock-host --lib surface_http::symbol_plan::tests:: ` (모듈 경로 필터 — 이 모듈의 시험 15개가 symbol_plan 골든 7개를 씀).

재생성 뒤 확인(모든 줄 공통):
1. **줄바꿈만 바뀐 골든 되돌림**: `git diff --ignore-cr-at-eol --quiet -- <파일>` 이 0(차이 없음)이면 `git checkout -- <파일>`. 남은 것만 검토 대상.
2. `git diff --stat` 이 아래 '바뀔 파일' 열 밖의 골든을 건드렸으면 멈추고 그 골든의 주인 트랙에 묻는다(뜻밖의 변화 = 회귀일 수 있음).
3. 변경 이유와 diff 가 맞는지 확인: 새 칸 추가·문구 변경이 커밋 설명과 일치, 숫자(가격·수량·R·시각)가 바뀌었으면 사람 검토 표시(★) 줄로 올린다.
4. 같은 시험을 환경변수 **없이** 다시 돌려 통과 확인 → 그 골든을 읽는 데스크 vitest·pytest 실행.

## 1. 실행 순서 (G4 빌드 직후, 재생 비교 전)

1. 생성물 먼저: `STOCK_REASONS_UPDATE` (§2 R1) — 다른 골든의 사유 문구가 이 레지스트리에서 옴.
2. 탐지: 골든을 쓰는 시험 바이너리(§4 색인)를 환경변수 없이 실행 → 실패 메시지 `golden <name> differs` / `missing golden` 를 모은다. (빌드 체크리스트의 crate 별 cargo 시험 단계와 같은 회차로 돌리면 추가 비용 없음.)
3. 실패 목록을 §2 표와 대조: 표에 있는 것 = 예상 → 그 시험 이름으로 재생성 · 표에 없는 것 = **멈춤**, 주인 트랙 확인.
4. 재생성 → §0 확인 1–4 → 골든만 모은 커밋(빌드 트리에서 detached 커밋 → 통합 트리 merge, build-checklist §4 방법).

## 2. 재생성 예상 목록

★ = 사람 검토 필수(누가). 커밋 = 골든을 바꾸게 만든 코드 커밋(통합 머리에 있음, 미빌드).

| # | 바뀔 파일 | 시험(crate · 바이너리 · 이름) | 변수 | 왜(커밋 · 트랙) | 재생성 뒤 확인 |
|---|---|---|---|---|---|
| R1 | `ui/desk/src/lib/generated/reasons.v1.json` · 대응표 | stock-reasons `document`·`coverage` | `STOCK_REASONS_UPDATE=1`, `cargo test -p stock-reasons` | 사유 코드 레지스트리 G14(baa4788ad) 뒤 추가된 코드 전부 — owner nport(bfc3d561f 병합), live execd(c4c134c09), IR·report(4bfaaa26b), kr_earnings 은퇴(b2c93d3bd) · **T2.2 venue 새 코드 3 도 여기**(FINAL-FORM T2.2 빌드 차단) · **`LIVE_OUTBOX_FULL` 이 8f741fec0(레지스트리 등록) 이후 reasons.v1.json 에 없음** — `rust/stock-reasons/tests/document.rs` 가 잡음, I1-A(통합 35296920d = wk/6e-i1a 96faff323)가 그 코드의 `registry/gate.toml` ko·detail 문구도 바꿈 → T2.2 와 같은 한 번의 재생성 | 같은 시험 무변수 통과 → 데스크 vitest 전체(`src/lib/registry.setup.ts` 가 사전을 읽는 setup). T2.2 병합 전이면 venue 코드 빠짐 → T2.2 병합 뒤 실행. 생성물에 `LIVE_OUTBOX_FULL` 이 I1-A 문구로 들어갔는지 확인 |
| H1 | `stock-host/tests/fixtures/stage6/golden/stack_health_cases.json` | stock-host · `surface_account_system` · `stack_health_is_200_only_while_every_child_serves` | `STOCK_HOST_UPDATE_GOLDEN` | c4c134c09(84): 실거래 execd 단독 미가동 → 200 + `live_execd` 경고, 다른 행 장애 → 503 | ★ 리드(T2): 200/503 경계가 커밋 설명과 같은지 · `vitest data/runtime.test.ts`·`stage6.test.ts` |
| H2 | `analysis/golden/instrument_{overview,news,financials,evidence,flow,consensus,relations,chart}_{kr,us}.json` · `symbol_quick_{kr,us}.json` · `runtime_instrument_{kr,us,untracked}.json` | stock-host · `surface_analysis` · `golden_instrument_models_for_both_markets` (+ `golden_financial_comparison_for_both_markets` 가 `instrument_financials_*` 를 씀) | `STOCK_HOST_UPDATE_GOLDEN` | 9f983ed5c 공시 kernel 칸(overview·news, G12) · 1867c91fc·24b515e63 1단 없는 심층(valuation null + `VALUATION_STAGE1_MISSING`) · 80dfcb636 `period_returns`(chart, G5) · 8cdfab15d·061bfaff4 `instrument_class`·N-PORT 보유 블록 · 565d6c453 봇 구획 judge_view 표·'동결'(runtime_instrument_*, G13) · b122b66b6 미장 업종 한국어(overview_us, G10) · **c94ed3996(T1.2 1단계) `SETUP_RULE` scan-setups.2026-10-13.7 → 2026-10-18.8**: `rule_version` 칸이 옛 판으로 박힌 골든 = instrument_chart_kr·_us · symbol_quick_kr·_us(+ H3 의 chart_daily_first_page 4곳·chart_unaffected_split_lane·minute_chart_unaffected_split_lane 2곳) | ★ 84/T3: `runtime_instrument_*` 판단 문구 · overview_us 업종명 · 그 밖은 칸 추가만인지. vitest `data/instrument.test.ts`·`pages/analysis/*.test.ts`·`fixtures/realism.test.ts` |
| H3 | `analysis/golden/chart_daily_first_page.json` · `chart_unaffected_split_lane.json` · `minute_chart_unaffected_split_lane.json` | stock-host · `surface_analysis` · `daily_first_page_is_unchanged_by_paging` · `chart_of_a_lane_no_ledger_row_reaches_is_unchanged` · `minute_chart_of_a_lane_no_ledger_row_reaches_is_unchanged` | `STOCK_HOST_UPDATE_GOLDEN` | 6e-lead '84 데스크 chart 골든 5'(overlay 규칙 판·period_returns, 80dfcb636) — 5개 = H2 의 chart_kr/us 2 + 이 3 | 시험 이름이 '바뀌지 않는다'를 주장 → diff 는 **overlay·period_returns 칸 추가만**이어야 함. 봉 값이 바뀌면 멈춤 |
| H4 | `symbol_plan/golden/symbol_plan_{none,gaps,kr,kr_runner,kr_x,us,us_x}.json` | stock-host · `--lib` · `surface_http::symbol_plan::tests::` | `STOCK_HOST_UPDATE_GOLDEN` | e2e5b7c4e(G1): 문장에 원시 전략 id·버전·사유 코드 없음 → `symbol_plan_none`·사유 있는 골든(gaps 등) | 문장에서 코드 머리만 빠졌는지(의미 동일). `vitest data/symbolPlan.test.ts`·`pages/analysis/plan.test.ts` |
| H5 | `commands/golden/human_command_*.json`(9개) · `runtime_auto_kr_unreadable.json` | stock-host · `surface_command` · `the_desk_is_told_what_the_runtime_allows_and_why_not` · `a_kill_is_released_and_new_risk_resumed_only_by_current_revision_manual_commands` · `a_brake_is_forwarded_whatever_the_health_says_and_a_shutdown_needs_the_supervisor` · `a_brake_on_a_moved_revision_passes_and_the_waiver_is_on_the_receipt` · `a_post_from_a_process_that_is_not_the_operators_is_refused` · `after_a_restart_an_unanswered_command_is_unknown_not_unsent` · `rows_the_runtime_cannot_read_are_shown_unreadable_never_open` | `STOCK_HOST_UPDATE_GOLDEN` | 1953c54f6·b6b7ee8aa `order_accounts`(§9-6) · a98483f26 LIVE_ENABLE/DISABLE · 087f06ce7 ORDER_CANCEL/MODIFY(HumanCommandKind 19) · 38b23f63c STOP_RAISE(U8) · 9f26e9bd9 접수증의 러너 답 · **T2.5·T2.6(매도 하나·시장가 제거)이 다시 바꿈** → T2 병합 뒤 | ★ 리드(T2, 안전): 명령 목록·계좌 칸·거부 사유. vitest `data/commands.test.ts`·`pages/auto/live.test.ts`·`pages/analysis/orderTicket.test.ts` |
| H6 | `discover/golden/{discover_kr,discover_us,screener,watchlist}.json` · `legacy/golden/{candidates_top5_now_a,candidates_full_now_b,briefing_now_a}.json` · `runtime/golden/runtime_candidate_kr.json` | stock-host · `surface_discover` · `golden_discover_models_are_the_runners_list` · `surface_briefing` · `briefing_models_match_their_goldens` · `surface_runtime` · `golden_runner_models_for_both_markets` | `STOCK_HOST_UPDATE_GOLDEN` | e99086187·527f6b384(84 ③): 옛 KR 표시 스캔 구획·candidate_detail 삭제, 후보 상세 = 러너 기록 · 1ae13cb12 D-2: briefing us_sectors 행의 `atlas_sector` | 삭제된 구획이 빠지고 러너 기록 칸만 남았는지. `briefing_models_match_their_goldens` 는 legacy 골든 10개를 함께 씀 → 나머지(calendar·event_radar·sector_flow·session_report_*)는 줄바꿈 외 변화 없어야 함. vitest `data/discover.test.ts`·`briefing.test.ts` |
| H7 | `atlas/golden/{market_map_us,sector_tree,field_us_semis,…}.json`(golden_atlas 묶음 16) | stock-host · `surface_atlas` · `golden_atlas_models_for_both_markets` | `STOCK_HOST_UPDATE_GOLDEN` | b122b66b6 G10 미장 업종·산업 한국어(atlas 분류표 152 라벨) · 2f1d8d675 fund-positioning 경로(골든 영향 여부 미확인) | 한국어 이름 칸만 바뀌었는지(KR 쪽 무변화). vitest `pages/atlas/view.test.ts` |
| H8 | `runtime/golden/runtime_{auto,position,account,health,lane,no_trade}_*.json` · `safety_runner_rust.json` | stock-host · `surface_runtime` · `golden_runner_models_for_both_markets` | `STOCK_HOST_UPDATE_GOLDEN` | 759a548a4(맥 n25)에서 auto/position 재생성 뒤에도 바뀐 코드: 79e636b35 사람/자동 로트 · 35cb2d223 X 를 ManageMemory 로 · 6fde47687 live 패널 · G13 judge_view · **T1·T2 가 다시 바꿈** | ★ T1(b0): lot·zone 칸 의미. vitest `data/runtime.test.ts`·`pages/auto/decisionPath.test.ts` |
| H9 | `runtime/golden/runtime_measure_{kr,us}.json` · `runtime_{portfolio,review}_{kr,us}.json` | stock-host · `surface_review` · `golden_measure_for_both_markets` · `golden_portfolio_and_review_for_both_markets` | `STOCK_HOST_UPDATE_GOLDEN` | 51f0fdb4d(맥 n17 생성) 뒤 d25439465·cf47242ab §16 측정 구획 — 골든도 커밋에서 같이 고쳤으나 미빌드 | 탐지에서 실패할 때만. 수치 바뀌면 ★ T4 |
| H10 | `runtime/golden/runtime_holding_events_{kr,us,kr_stopped}.json` | stock-host · `surface_holding_events` · `golden_holding_events_serving_and_stopped` | `STOCK_HOST_UPDATE_GOLDEN` | 기준 이후 골든 커밋 있음(미빌드). T1.5 악재 축소가 다시 바꿀 수 있음 | 탐지 실패 때만 |
| H11 | `semantic/golden/calendar_semantic_now_a.json` · `legacy/golden/calendar_now_a.json` · `legacy/golden/safety_now_{a,b}.json` | `surface_semantic` · `golden_semantic_joins_for_both_markets` · `surface_briefing` · `briefing_models_match_their_goldens` · `surface_read_models` · `read_models_match_their_goldens` | `STOCK_HOST_UPDATE_GOLDEN` | 기준 이후 골든 직접 커밋(4개, 미빌드) — 재생성보다 **확인** 대상 | 무변수 통과가 목표. 실패하면 커밋 diff 와 대조 |
| H12 | (판독 결과: **바뀔 골든 없음**) stock-judge 표·카탈로그 해시 | stock-judge · `tables_gate` 등 · stock-host `manage`(`table_hashes`)·`judge_view` | — | I1-A(35296920d)가 `strategies/judge/gate.toml` g4l **주석**과 `catalogue.toml` `account_frames_held` 의 **note** 만 바꿈. 해시 정의(`rust/stock-judge/src/table.rs:447` `table_hash` = machine·version·params·events·classes·row 의 id/state/event/when/next/actions/code/independent/protective/refusal_codes, `catalogue.rs:370` `catalogue_hash` = value·predicate 의 name/definition/unknown/…basis·level)는 TOML 주석·note 를 읽지 않음 → 해시 불변. 해시를 64자 문자열로 고정한 골든도 stock-judge·stock-host 시험·runtime 골든에서 못 찾음(시험은 `table_hashes()` 를 그 자리에서 계산해 비교) | 트랙이 표의 **행 칸**(when·do·code·next·state 등)이나 predicate definition 을 바꾸면 그때는 judge_view·결정 지문 골든이 움직임 — 그 커밋이 오면 줄 추가 |
| S1 | (재생성 아님 — 시험 안 기대값) stock-data `golden_scan_setups.rs` · stock-strategy `golden_setup_rules.rs`·`golden_policy_resolve.rs`·`golden_candidate_tags.rs`·`golden_invalidation_model.rs` · stock-host `runner.rs` | §6 B6 | — | c94ed3996 = wk/ff-t1 7dd7e658b(T1.2 1단계): `SETUP_RULE` scan-setups.2026-10-18.8 · `PLAYBOOK_RULE` playbook.2026-10-18.1 · `CANDIDATE_TAGS_RULE` candidate-tags.2026-10-18.1(태그 67 → 77) — 같은 병합이 이 시험들의 기대값을 이미 고침(미빌드). **패키지 지문**: `stock-strategy/src/fingerprint.rs:171` 이 플레이북 패키지(`SETUP_SCENARIO_FACTORY_V2` 를 핀한 S03S·S04·S04R·S06·S09·S10·S11 판들)의 scenario_factory_version 에 `PLAYBOOK_RULE` 을 넣음 → 그 패키지들의 지문이 움직임. 64자 지문을 고정한 골든·deploy 표는 못 찾음(`strategies/`·`config/`·시험 fixture 판독) | ★ T1(b0)·리드: ① 지문이 움직인 같은 패키지 **판 번호를 올려야 하는지**(같은 판·다른 지문을 registry 가 받는지)는 판독으로 확정 못 함 — 설치 step o 전에 확인 ② `strategies/capital/setup_priority.v1.json` 에 새 쌍(C7·C8·D4·E5·F4) 행이 없으면 자본 순서가 그 쌍을 어떻게 다루는지 — 표는 Rust 시험 입력이기도 함(plan.rs·deploy.rs include_bytes) ③ 데스크 vitest 입력 `discover.test.ts:241`·`candidateGrade.test.ts:154` 가 옛 판 'candidate-tags.2026-10-13.1' 을 문자열로 가짐 — 입력 예시라 통과할 가능성이 높으나 판 비교 로직이 있으면 실패 |
| D1 | `stock-data/tests/fixtures/level_engine_real_golden.json` | stock-data · `golden_level_engine_real` · `real_chart_bands_in_both_width_modes_are_the_reviewed_ones` | `STOCK_DATA_UPDATE_GOLDEN=1` | f5128e8a4 띠 서로소·포함 금지 — 9284119cb 에서 쓴 골든은 이 수정 **전** 것 | ★ af→**T4**(af 세션 소멸): 일 앵커 SINGLE == PER_TF(5종목), 시간 앵커 PER_TF 가 H1 구조를 좁은 띠로 유지(TSLA 3.6 → 0.47 D1-ATR) — a912638df 판독 메모와 대조. 같은 파일의 `real_chart_bands_never_overlap_nest_or_reach_into_the_price_band` 무변수 통과 |
| F1 | `stock-filings/tests/fixtures/sec_nport/golden/*.json`(4개, **아직 없음 — 새로 생김**) | stock-filings · `sec_nport_parity` · `the_desk_goldens_are_the_models_answers` | `STOCK_FILINGS_UPDATE_GOLDEN=1` | 62d06c549(8f N-PORT) — 데스크 N-PORT 시험이 이 경로로 전환(그 전엔 8f 계획 예시 사용) | ★ T4(8f 몫): 4개 검토·커밋 → 84 데스크 시험 전환(`vitest data/nport.test.ts`) |
| A1 | `stock-analysis/tests/fixtures/report/report_layout.v1.json` (+ `company_report.example.{kr,us}.json` 은 비교만) | stock-analysis · `report_layout` · `the_layout_document_is_its_golden` | `STOCK_ANALYSIS_UPDATE_GOLDEN=report_layout` | 28b60040e·d0ca415f4·ab6a1c999 레이아웃 .2(fund_holders·risk_factors·분류 칸) — 8f 가 손 편집. 다른 단위가 올렸으면 **높은 번호 + 재생성** | ★ T4: `LAYOUT_REVISION` = `report-layout.2026-10-15.2` 이상인지, 데스크 사본(`ui/desk` companyReportLayout) 동기 · vitest `data/companyReport.test.ts` |
| A2 | `stock-analysis/tests/fixtures/company_us/AAPL.json`·`AAPL.chart_raw.json`·`AAPL.chart_completed.json`·`AAPL.benchmark.json` | stock-analysis · `company_us_golden` · `the_document_of_a_fixed_draft_is_the_golden` | `STOCK_ANALYSIS_UPDATE_GOLDEN=company_us` | 46b14cc98 병합(company_us 조립기) · 4f5b05b5d·eeb145ef5·37144cdec·fe78d7658 구획 추가 · 9d7188afb `name_queried` · **T4.1 남은 6구획이 다시 바꿈** → T4.1 병합 뒤 | ★ T4: 구획별 값. 뒤에 `pytest tests/unit/test_company_us_golden.py`(재생성 전엔 실패가 정상) |
| P1 | `stock-analysis/tests/fixtures/valuation_input_cases.json`(문서 4: VALUE + FOREIGN·OVERFLOW·UNKNOWN_SCOPE) · `reference_metadata_documents.json`(문서 2: SOURCE_WAVG·SOURCE_COMMON) | stock-analysis · `pipeline` · `valuation_pins_annual_income_quarter_equity_and_actual_share_reference_separately`(→ normal.json) · `native_currency_conflict_and_scaled_denominator_overflow_are_not_normal_values`(→ invalid.json) · `original_sec_share_metadata_survives_staging_schema_upgrade_and_native_valuation`(→ reference-metadata.json) (`original_account_durations_exclusions_and_both_pins_survive_native_pipeline` 의 piotroski_account_period_documents.json 은 받는 fixture 없음 — 버림) | `SB6_NATIVE_VALUATION_FIXTURE_DIR=<%TEMP% 아래 미리 만든 빈 폴더>`(시험이 `std::env::temp_dir()` 아래·이미 있는 폴더만 받음). 명령: `cargo test -p stock-analysis --test pipeline -- --exact <위 세 이름>` → `C:\stock\venv-dev\Scripts\python.exe -X utf8 -I scripts/ops/assemble_valuation_fixtures.py --export-dir <그 폴더> --fixtures rust/stock-analysis/tests/fixtures --check`(차이 출력) → `--check` 빼고 실행 | 1867c91fc·24b515e63 밸류 생산자 = 1단 하나(6e-lead §2-9 '8f 밸류 fixture') | ★ T4: 조립 규칙 = 겉 칸(schema·scope / schema·producer)은 지금 파일 값 유지, documents = normal + invalid(내보낸 순서), cases 는 압축 한 줄·끝 줄바꿈 없음, reference 는 들여쓰기 2·끝 LF, 한글 그대로. 초안 `docs/research/handoff-20261018/drafts/assemble_valuation_fixtures.py`(지금 fixture 로 왕복 = 바이트 동일 확인, 10-18). `--check` 의 '다름' 문서·키를 보고 VALUE 는 PER/PBR 값 그대로, 나머지 셋은 valuation null + NOT_READY 사유인지 확인 → `pytest tests/unit/test_valuation_inputs.py tests/unit/test_reference_valuation_metadata.py` |

## 3. 다시 돌리지 말 것 · 특수 생성기

| 파일 | 생성 방법 | 판단 |
|---|---|---|
| `stock-filings/tests/fixtures/sec_nport/expected.json` | `gen_expected.py` — **Python provider 가 남아 있는 커밋에서만** 실행 가능(fdcb632dc 에서 provider 삭제) | 동결. 재생성 금지(파이썬 오라클이 없음) |
| `stock-host/tests/fixtures/desk_projection/expected.json` | `gen_expected.py`(Python 오라클 `stockbot.surface.desk_sections.reference`). 스크립트 안내문은 `.venv\Scripts\python.exe` 라고 적혀 있으나 **저장소 .venv 금지** → `C:\stock\venv-dev\Scripts\python.exe` | e99086187 에서 이미 재생성·커밋. `surface_desk_projection` 이 실패할 때만, venv-dev 로 |
| `rust/*/tests/golden_*.rs`(stock-domain·lake·execution·strategy·stream·surface·position·migrate 등 28 파일 기준 이후 변경) | 기대값이 시험 코드 안에 있음(갱신 변수 없음) | 재생성 대상 아님 — 실패 = 코드나 시험 수정. 예: stock-lake `golden_manifest`·`every_known_dataset_declares_its_row_rules`(KNOWN 68 / NO_ROW_RULES 54), stock-surface `golden_human_command`(HumanCommandKind 19) |
| stock-analysis fixtures 원문(`customers_us/*.htm`·`dilution/*.html`·`relations_kr/*`·`risk_factors/*`·`segments_kr/*`) | 공개 원문·오라클 출력(손으로 받은 입력) | 입력이지 골든 아님 |
| `analysis_request/golden/analysis_requests_schema.sql` · `semantic/golden/instrument_news_semantic_{kr,us}.json` | 시험이 이름으로 읽지 않음(대응 0) | 사용처 확인 대상 — 죽은 파일이면 T5 가 리드에 정리 제안 |

## 4. 골든을 쓰는 시험 바이너리 색인 (탐지 단계용)

stock-host(`STOCK_HOST_UPDATE_GOLDEN`): `surface_analysis` · `surface_analysis_request` · `surface_atlas` · `surface_briefing` · `surface_command` · `surface_discover` · `surface_holding_events` · `surface_market_context` · `surface_market_session` · `surface_read_models` · `surface_review` · `surface_review_attribution` · `surface_runtime` · `surface_semantic` · `surface_session_briefs` · `surface_account_system` · `review_attribution_kernel` · `derive` · `--lib`(symbol_plan) ‖ stock-data(`STOCK_DATA_UPDATE_GOLDEN`): `golden_level_engine_real` · `golden_adjust_total_return` · `golden_adjust_unaffected` ‖ stock-filings: `sec_nport_parity` ‖ stock-analysis: `report_layout` · `company_us_golden` · (`pipeline` 내보내기) ‖ stock-reasons: crate 전체.

골든 디렉터리 → 시험(같은 머리 기준): analysis/golden → surface_analysis · analysis_request/golden → surface_analysis_request · atlas/golden → surface_atlas · commands/golden → surface_command · discover/golden → surface_discover · legacy/golden → surface_briefing·surface_read_models·surface_market_context·surface_session_briefs (`health.json` 은 stockctl·safety_counters) · market_session/golden → surface_market_session · runtime/golden → surface_runtime·surface_review·surface_holding_events·surface_review_attribution·review_attribution_kernel · semantic/golden → surface_semantic · stage6/golden → surface_account_system · symbol_plan/golden → lib symbol_plan::tests.

## 5. 이 목록을 다시 뽑는 법

- 대응표 스크립트: `C:\Users\ddolm\AppData\Local\Temp\claude\C--Users-ddolm-orca-stockbot-v3\e488f2f2-bd35-4193-84dd-10296f76597f\scratchpad\t5\golden_fns.py` (git 판독만, `HEAD`·`BASE` 상수 수정) → 골든마다 `[C=기준 이후 변경] 경로 변수 시험::fn`. scratchpad 는 세션용이라, 다음 세션이 필요하면 이 절의 방법(골든 파일명 문자열을 같은 crate 시험 소스에서 찾고 감싼 `#[test] fn` 을 고름)으로 다시 만든다.
- 골든 관련 커밋: `git log 9284119cb..wk/33-tonight-base -i --grep=golden --format='%h %s'`.
- 골든을 바꾸는 트랙 커밋이 들어오면 §2 에 `| #n | 파일 | 시험 | 변수 | 왜(커밋·트랙) | 확인 |` 한 줄.

## 6. 빌드 확인 시험 (트랙이 넘긴 '빌드 때 돌릴 시험' — 골든 재생성과 같은 회차에 무변수로)

줄마다 = 넘긴 트랙·커밋 · 명령. 실패하면 그 트랙에 돌려줌(골든 재생성으로 덮지 않음). 무거운 cargo 는 한 번에 하나.

| # | 출처 | 명령 |
|---|---|---|
| B1 | I1-A(T2.1) 통합 35296920d · coder 보고 | `cargo test -p stock-host --test manage live_outbox` · `cargo test -p stock-host --test manage live_room` · `cargo test -p stock-host --test manage machine_add_is_held` |
| B2 | 〃 | `cargo test -p stock-host --test runner a_live_link_with_room_for_one_frame` · `cargo test -p stock-host --test runner a_management_cancel_of_a_live_lot` |
| B3 | 〃 | `cargo test -p stock-host --test invalidation_model` · `--test starter_ladder` · `--test us_sec_disclosure`(각 바이너리 전체) |
| B4 | 〃 | `cargo test -p stock-judge --test tables_gate` |
| B5 | 〃 | `cargo clippy -p stock-host --all-targets -- -D warnings` |
| B6 | T1.2 1단계(b0) 통합 c94ed3996 · b0 맥 요청 | `cargo test -p stock-data --lib screen::setups` · `cargo test -p stock-data --test golden_scan_setups` · `cargo test -p stock-strategy --test golden_setup_rules --test golden_policy_resolve --test golden_candidate_tags --test golden_invalidation_model` · `cargo test -p stock-strategy --lib playbook` |

(B1·B2 의 이름은 이름 필터(부분 일치) — 그 문자열을 담은 시험이 모두 돎. 정확한 시험 이름은 coder 보고를 그대로 옮김.)
