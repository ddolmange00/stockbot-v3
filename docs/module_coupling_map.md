# STOCKBOT V3 모듈 결합 지도 (as-is, 실측 file:line)

> **SUPERSEDED / 역사 참고자료.** 2026-06 당시 삭제된 `engine/`, `v3_trader/`, `v3_discord/` 구조의
> 결합 실측이다. 현재 결합관계로 해석하지 않는다. 현행 규칙은
> [`.claude/rules/architecture.md`](../.claude/rules/architecture.md), 현재 코드는
> `trade/`, `dashboard/`, `telegram/`, `discord/`를 직접 대조한다.
>
> 작성: 2026-06-17
> 목적: "누가 누구를 import/호출하고, 데이터가 어디로 흐르고, 어디가 엉켜 있나"를 **실제 코드 기준**으로 그린다.
> 위치: `docs/module_map.md`는 **파일별 역할 카탈로그**, 이 문서는 **참조·결합 관계 + 엉킴 핫스팟**(리팩토링 대상 식별).
> 근거: 4-에이전트 read-only 매핑 + 메인 교차검증(원칙 A, file:line). 동작 변경 0(읽기 매핑).
> 설계 SSOT: `docs/trading_system_skeleton.md`(척추·통합 설계를 흡수한 통합 뼈대). 이 지도는 그 설계의 grounding.

---

## 0. 전체 골격 (3 프로세스 + 파일 경계)

```text
v3_discord (스캔/측정/브리핑)            v3_trader (진입/리스크/주문/포지션)
  scan_runner.py (CLI)                     order_loop.py (CLI, 실주문 루프)
  main.py (Discord bot)                    observe_loop.py (CLI, read-only 관찰)
  scanner/ (펀넬)                          main.py (intake-only, 주문 안 함)
  reject_tracker/ (측정)                   risk/ activation/ entry/ watch/ position/ execution/
        │                                        │
        └──────── shared/candidates/*.json ──────┘   (파일 경계, import 없음)
                  dashboard/ (read-only 소비, 양쪽 산출 파일만 읽음)
```

**경계 건강함(검증됨)**: `v3_trader → v3_discord` import = **0건**(`tests/unit/test_process_boundary.py` AST+텍스트 2벡터 강제). grep 6건은 전부 주석/docstring. trader는 `shared/candidates`만 glob, thesis store 미접근. → **이 경계는 리팩토링에서 절대 깨지 말 것**(통합 설계 §7-5 정합).

---

## 1. 스캐너 펀넬 — 중심 엉킴: provider 폭증

### 1.1 호출 체인 (`scan_orchestrator.py:169`)
```text
run_scan
 → provider.get_universe_bars              :249
 → filter_universe                         :255 (gates/universe_filter)
 → check_quality                           :264 (gates/data_quality_gate)
 → run_scout                               :278 (gates/cheap_scout_runner)
 → status_provider.get_status [HARD R1]    :291
 → for sc in scouts:                       :321
     → classify                            :322 (candidate_type_classifier)
     → route(classified, engine_toggle)    :335 (engine_router) → list[str]
     → run_all_specialists                 :336 (specialist_runner._ENGINES)
     → [ENRICH 12분기 try/except]          :344-419
 → rank                                    :422 (candidate_ranker → family_score_aggregator)
 → _collect_reject_records → reject_sink   :433-451 (측정 캡처)
 → market_breadth_provider.get_…[log only] :465
 → write_candidate_file                    :486 (candidate_writer)
 → _update_thesis_tracking                 :505 (thesis_store, fail-soft)
```

### 1.2 엉킴 핫스팟 (실측 수치)
| # | 엉킴 | 위치 | 영향 |
|---|---|---|---|
| **T1** | `run_scan` = 5 위치 + **32 키워드, 19개가 provider/sink** | `scan_orchestrator.py:169-208` | 새 신호 추가마다 시그니처 확장 |
| **T2** | **ENRICH 12분기** 단일 try/except, 각 `if provider and _enrich_on(name)` | `:344-414` | 새 enrich = 분기 1개 + import 추가 |
| **T3** | provider 패스스루 **2중 중복**(capture / non-capture 블록) | `scan_runner.py:764-800, 802-841` | 새 provider = 양쪽 다 수정 |
| **T4** | **profile별 provider 조립 10+ if 산재** | `scan_runner.py:606-750` | profile 추가 = ad-hoc 분기 누적 |
| **T5** | 새 ENRICH 신호 1개 추가 = **~6-7 파일 수정** | (signal_enrichment + __init__ + orchestrator import + run_scan 시그니처 + 분기 + registry + live_providers + scan_runner ×2) | 통합 설계가 지목한 근본 문제 |

→ **통합 설계 §U1(ProviderBundle)·§U2(ENRICH_RUNNERS 테이블)·§U3(live assembly 테이블)이 정확히 이 T1-T5를 겨냥.**

### 1.3 registry ↔ runner ↔ router (string-name join)
- `engine_registry.py` = 선언 SSOT. EngineSpec(name·category[ALWAYS/DAILY_STRUCTURE/ENRICH]·role·pattern·emits_playbooks·default_enabled·measured). **등록 ~49엔진**(ALWAYS 3 + DAILY_STRUCTURE 32 + ENRICH 14; ⚠️ STATUS "50"과 미세 드리프트 — 소스 손집계 49).
- `engine_router.route()` (`:31`) = registry에서 ALWAYS+DAILY_STRUCTURE enabled 파생.
- `specialist_runner._ENGINES` (`:170`) = 실제 함수 테이블. **string name으로 join.**
- ENRICH는 `_ENGINES`에 함수 없음 → 별도 `enrich_*` 경로 + `_enrich_on` 토글(route 미경유).
- **드리프트 가드**: `test_engine_registry.py`가 `SPECIALIST_CATEGORIES`(ALWAYS+DAILY만) == `_ENGINES.keys()` 강제. ENRICH 제외.

---

## 2. 트레이더 order-path — god-function 엉킴

### 2.1 진입점 (중요 정정)
- **`v3_trader/main.py` = intake-only**(`run_once`가 candidate 읽고 audit+Telegram, **주문 안 함**, `main.py:12-16`).
- **실주문 루프 = `order_loop.py:main()` (`:3569`)**, `python -m v3_trader.runtime.order_loop`(order.plist 확인).
- **관찰 루프 = `observe_loop.py:main()` (`:1202`)**, read-only DASH 누적.

### 2.2 엉킴 핫스팟 (실측)
| # | 엉킴 | 위치 | 영향 |
|---|---|---|---|
| **T6** | `order_loop.py` = **3837줄, 55 import(10 서브모듈)**, execution 13 import 지배 | 파일 전체 | 단일 파일 과집중 |
| **T7** | `order_tick` = **~733줄 god-function**(auth/balance/ownership/poll/reconcile/fill/naked/manage/stale/MTM/gross/entry-loop 한 몸) | `:2291-3024` | 책임 최대 집중·테스트/수정 위험 |
| **T8** | `_evaluate_and_submit_entry` = ~225줄(activation→watcher→invalidation→sizing→risk→decide→submit 인라인) | `:1950-2175` | 진입 결정 전 단계 한 함수 |
| **T9** | typed-param dataclass **6종을 main() 인라인 env 로드**(build_order_runtime 밖) | `:3670-3739` | 부팅 배선과 런타임 구성 분리 안 됨 |

### 2.3 진입 서브-파이프라인 (`_evaluate_and_submit_entry`)
```text
get_rvol → classify_market_cap_tier → activation.evaluate(activation_engine)
 → watcher.evaluate(watch/watcher) → would_trigger
 → evaluate_candidate_invalidation(watch/invalidation, tri-state)
 → [veto: inval.invalidated → no_submit, sizing 前, entry-only]
 → sizer.size_long(position/risk_sizer) → risk_engine.evaluate(risk/risk_engine)
 → decider.decide(entry/entry_decider) → _submit_entry_buy
     → osm.register → sidecar.register_intent → ledger.open_buys → order_client.submit_buy
```
**OrderRuntime(`:266`)** = 11 collaborator 집약 hub(observe·order_client·sidecar·position_store·position_manager·indicators·sizer·risk_engine·decider·risk_tracker·kospi_regime_feed).

> ⚠️ `v3_trader/runtime/trading_system_mode.py`는 **main 트리에 없음**(wip 전용). 통합 설계 §1.0의 SHADOW_RECORD/PAPER_EXECUTION 런타임모드 enum은 **미구현 상태**.

---

## 3. env 인벤토리 (4분류, 전수 실측)

전부 `load_env(explicit)`→`Settings.get*` 단일 경로(raw `os.environ` 미사용 = security.md 정합).

| 분류 | 카운트 | 대표 키 | 처리(통합 설계 §5) |
|---|---|---|---|
| ① 안전/환경 게이트 | ~41 | KIS/quote 키, KILL_SWITCH_PATH, TRADING_ARM, SHARED_*_DIR, 시크릿 | **유지**(레지스트리 밖) |
| ② 운영 예산/임계 | 18 | SCAN_TOP_N, INTRADAY_FETCH_TOP_N, ORDER_CANDIDATE_SNAPSHOTS_PER_TICK, KIS_CALLS_PER_SEC | typed config로 묶음 |
| ③ typed params | 39 | RiskParams 17·Manage 5·Sizing 4·Decider 1·Stale 4·Activation 9 (order_loop.py:3670-3739) | dataclass 유지 |
| ④ 알고리즘 선택 | 9 | SCAN_DISABLED_ENGINES, OLLAMA_ENABLED, SCAN_CLASSIFY_* 7 | **중앙 registry/runtime config로 통합 대상** |

### 3.1 doc-lie (env example ↔ 코드 reader 불일치) — 정리 후보
**예시에 있으나 reader 0**: `CANDIDATE_OUTPUT_DIR`, `CANDIDATE_MAX_AGE_SEC`, `CANDIDATE_EXPIRE_HOURS`, `SCAN_INTERVAL_SEC`, `SCOUT_MIN_SCORE`, `UNIVERSE_SIZE_*`, `TOP_CANDIDATES_TO_REPORT`, `PAPER_COMMISSION_RATE_PCT`/`PAPER_SLIPPAGE_BPS`/`PAPER_TAX_RATE_PCT`(비용=DEFAULT_KR_COST SSOT), `FINNHUB/POLYGON/YAHOO`(US), `ABSOLUTE_MIN_RR`(→MIN_RR_RATIO), `MAX_POSITION_SIZE_PCT`(→SIZING_MAX_POSITION_PCT), `DISCORD_*_CHANNEL_ID`(AB-0007 추적중).
**CLAUDE.md/STATUS ↔ 소스**: `--system-mode paper_execution`/`--enable-live-indicators` = **코드에 없음**(섀도우 전환으로 `--no-live-indicators` opt-OUT만). 엔진 "50" vs 소스 49.

---

## 4. 측정 substrate — 소비자 그래프 + dangling

### 4.1 wired (소비자 있음)
- `common/quant/cost_model` → multi_horizon·verdict_runner·tag_verdict·improvement_loop·paper_broker·shadow_reader (널리 사용)
- `verdict_runner` → tag_verdict·improvement_loop·backtest_overfitting_runner·**`scripts/run_eod_verdict.py:31`(CLI)**
- `recorder` → `scan_orchestrator`(스캔 시 reject 생산)
- `verdict` → tag_edge_report·baseline·**`dashboard/app.py`**
- 측정 리포트 소비: `dashboard/shadow_reader`(eod/tag_verdict passthrough)·`improvement_reader`(promotion_record)·`scripts/aibrain/validate_state`

### 4.2 **dangling (프로덕션 runner 미배선 — 데이터 대기, 쓰레기 아님)**
| 모듈 | 비-test 소비자 | 상태 |
|---|---|---|
| `reject_tracker/tag_edge_report` | 0 | edge table 완성, runner 미배선 |
| `reject_tracker/sector_cohort`·`flow_cohort`·`breadth_cohort` | 0(정밀) | cohort 측정, runner 미배선 |
| `scanner/thesis_cohort` | 0 | M1 core, forward runner 데이터-게이트 |
| `scanner/theme_cluster` | 0 | P8-2 substrate, title 피드 미배선 |
| `common/quant/cross_validation` | 0(test만) | backtest 내부 호출 여부 미확인 |
| `improvement_loop`·`backtest_overfitting_runner`·`historical_replay` | CLI/동적 import만 | 자가발전 루프, attended/데이터-게이트 |

> ★ **직전 세션이 이 dangling을 "쓰레기"로 오인해 삭제 → 복구함.** 이 substrate는 prior-first 루프의 조정(calibration) 백엔드(§S8/§U7). 미배선은 의도(데이터 누적 대기), 삭제 대상 아님. 리팩토링 시 **runner 배선이 향후 작업**(데이터 누적 후), 삭제 금지.

---

## 5. shared/ 데이터 인벤토리 (쓰레기 데이터 정리 = 대표님 원래 의도)

| 디렉토리 | 분류 | 정리 |
|---|---|---|
| `candidates/`·`measurement_candidates/` | 런타임 데이터 | ✅ 비워도 재생성 |
| `reject_records/`·`measurement_reject_records/` | 런타임 데이터 | ✅ |
| `events/`·`logs/`·`dashboard_cache/` | 런타임 로그/캐시 | ✅ |
| `state/dashboard.json`·`heartbeat_*` | 런타임 | ✅ (파일 선별) |
| `logs/*.out`·`*.err` | launchd stdout/err | ✅ |
| `verdict_reports/` | 산출 리포트 | ⚠️ 과거 forward **측정 누적분** — 정리 시 측정 리셋(데이터-게이트 손실). 봇 off라 무방하나 의도 확인 |
| **`state/kis_token.*`**, **kill_switch/position_store/runtime_state/open_buys/peak_equity** | durable 상태 | ⛔ **삭제 금지**(토큰·포지션·드로다운 HWM·합성스톱) |
| **`watchlist_thesis/`**·`measurement_watchlist_thesis/` | durable(scanner-private) | ⛔ **삭제 금지**(멀티데이 thesis 누적) |

> ⚠️ `shared/state/`는 **혼합 디렉토리** — 통째 비우기 금지, 파일별 선별(dashboard.json·heartbeat만 안전).
> `.gitignore`가 모든 런타임 shared를 추적 제외 = 커밋엔 영향 없음(디스크 정리만).

---

## 6. 리팩토링 우선순위 (엉킴 → 설계 슬라이스 매핑)

| 엉킴 | 설계 슬라이스 | 위험 | 비고 |
|---|---|---|---|
| T1-T5 (스캐너 provider 폭증) | 통합 U0→U1→U2→U3 | 낮음(scanner-side·동작불변 가능) | **착수 1순위**(설계 §9 권고) |
| ④ env 알고리즘 토글 산재 | 통합 U4 (AlgorithmRuntimeConfig) | 중간 | SCAN_DISABLED_ENGINES 호환 유지 |
| T6-T9 (order_tick god-function) | 척추 S1·S4 + 별도 분해 | **높음(order-path·안전 크리티컬)** | Codex/gemini 모델-독립 교차 필수·attended |
| dangling 측정 runner 배선 | 척추 S8 / 통합 U7 | 낮음 | **데이터 누적 후**(봇 off=지금 불가) |
| doc-lie env 정리 | (정리 슬라이스) | 낮음 | example ↔ 코드 정합 |
| 쓰레기 데이터 정리 | (운영 정리) | 낮음 | §5 표, 파일 선별 |

**원칙**: scanner-side(T1-T5·env·doc-lie)는 동작불변 리팩토링이라 안전 — 먼저. order-path(T6-T9)는 안전 크리티컬 god-function 분해라 모델-독립 검증+attended 후순위. 측정 runner 배선은 데이터-게이트(봇 off).

---

## 7. 갱신 규칙
이 지도는 결합관계 변경 시 갱신(파일 역할 추가는 `module_map.md`). 리팩토링이 엉킴을 해소하면 해당 T번호를 `[해소: 커밋]`으로 마킹.
