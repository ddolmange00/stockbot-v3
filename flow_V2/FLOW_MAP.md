# flow_V2 — 매매 전과정 FLOW MAP + 시나리오 완전성 감사

> **SSOT (2026-07-14)**: 이 파일 = **끝→끝 흐름 지도** + **스캔전략×시나리오 필드 완전성(작업 1번)**.  
> 코드가 1차 진실. 이 문서는 코드 대조 미러 — 엔진/매트릭스/시나리오 계약 변경 시 같은 커밋에서 갱신.  
> 작업 계획(무엇을 어떤 순서로) = [`PLAN.md`](PLAN.md). 계층 엔진 사전 = 각 `*/README.md`.

---

## 0. 목표 흐름 (owner 모델 · 합의안)

```
① 스캔 전략으로 후보 생성(커버리지)     ← 많이 생성 = 유니버스 커버, 많이 진입 ≠
② 스캔 전략 → 진입 전략(playbook) 부착  ← matrix SSOT
③ 시나리오 좌표 생성(진입/손절/타깃)     ← trade_plan · 즉시매수 아님
④ 시나리오 큐 적재                        ← zone 전 발주 금지(R4)
⑤ 진입 전 데이터 수집 → 최종 YES/NO
     YES  → 사이징·risk → 진입
     NO + 괜찮음 → 워치리스트 유지
     NO + 별로   → 폐기(TTL/장마감)
⑥ 포지션 관리 → 학습(측정·환류)
```

**우선순위 규율(owner 합의 2026-07-14)**  
뼈대 정합(①~③ 시나리오) → 진입 전 판정(⑤) → 실측 expectancy → 스캔 공급 알파 → manage 동적화.  
관리는 승자 위에서 빛남 — entry 적자 위에서 manage 완벽을 선결로 두지 않음.

---

## 1. 런타임 끝→끝 지도 (코드 경로)

```
trade.infra.runner  (단일 프로세스 · env/trade.env)
  ├─ ScanScheduler  → observe.scan_orchestrator.run_scan
  │     universe → quality → scout → specialists → enrich
  │     → ranker(grant+label) → thesis/scenario stamp
  │     → candidate_writer → scenario_queue.enqueue
  │     → watchlist curation seed
  │
  └─ trade tick
        shadow → observe_loop
        live   → order_loop.order_tick
              SYNC → PROTECT(manage) → ASSESS
              → PYRAMID/LADDER → ENTRY(activation→watch→grade→size→risk→decide)
              → REPORT → journal/learn(offline)
```

| 단계 | 계층 | 핵심 모듈 | 출력 |
|---|---|---|---|
| 후보 생성 | observe | `scan_orchestrator` · providers | 유니버스 통과 종목 |
| 신호·검색식 | strategy | specialists · `screeners` · ranker | votes · SCREENER · rank |
| 스캔→진입 정합 | strategy | `matrix.SCAN_ENTRY_MATRIX` | entry_strategy · grant |
| 시나리오 좌표 | strategy | `trade_plan` · `thesis_classifier` | scenario_entry/stop/target |
| 큐 적재 | entry | `scenario_intake` · `scenario_queue` | ScenarioRecord |
| 진입 전 판정 | entry | activation · watch · confirm · invalidation | YES/NO intent |
| 사이즈·리스크 | entry+risk | conviction · RiskSizer · RiskEngine · allocator | qty / BLOCK |
| 발주 | execute | `KisOrderClient` (유일) | 주문(게이트 잠김 기본) |
| 관리 | manage | `PositionManager` | EXIT/TRAIL/ADD(정적) |
| 학습 | learn | journal · cohort · resim | **오프라인 only** |

표면(discord/dashboard) = export 직독 · KIS 키 0. 현행 아키텍처 규칙 =
[`.claude/rules/architecture.md`](../.claude/rules/architecture.md). 현재 열린 재설계는
[`PLAN.md`](PLAN.md), 완료 이력은 [archive](../docs/phases_archive.md)가 소유한다.

---

## 2. 시나리오 생산 체인 (작업 1번 감사 대상)

```
engine DETECTED tags
    → ranker reconstruct grant  (matrix.granted_playbooks identity)
    → SCREENER cohort tags      (grant=() · provenance only)
    → derive_scan_strategy      (1차 라벨 · SCREENER 우선)
    → resolve_entry_strategy    (2차 라벨 · matrix)
    → classify_thesis
         → build_trade_plan(primary_playbook, key_levels, atr)
         → scenario_entry / stop / target / rr / gap_reason
         → invalidation · do_not_chase_above
    → candidate_writer
    → scenarios_from_candidates  [hard gate: playbook + entry + stop]
    → scenario_queue.enqueue     [TTL: DAY 24h / SWING 120h]
```

### 2-1. 큐 적재 hard gate (`scenario_intake.py`)

| 조건 | skip reason | 결과 |
|---|---|---|
| `allowed_playbooks` 없음 | `no_primary_playbook` | 큐 미적재 · export 후보만 잔존 |
| primary 미등록 | `unregistered_playbook` | 동일 |
| `scenario_entry` 또는 `scenario_stop` 부재/≤0 | `no_entry_or_stop_coords` | 동일 |
| stop ≥ entry 등 geometry 붕괴 | `degenerate_geometry` | 동일 |
| target 부재 | (허용) | 적재 가능 · gap=`trail_mode` 가능 |

**핵심:** SCREENER 태그만으로는 **절대 큐 적재 불가**. 밑단 playbook grant + 좌표가 필수.

### 2-2. 시나리오 필드 계약

| 필드 | CandidateItem | ScenarioRecord | 생산 경로 | 상태 |
|---|---|---|---|---|
| trigger (`scenario_entry`) | ✅ | entry1 | playbook `trigger_chain` 레벨 | **PARTIAL** (레벨 부재 시 generic/skip) |
| stop (`scenario_stop`) | ✅ | stop | ATR-floor(구조 하단−0.4ATR) | **PARTIAL** · **≠ matrix stop_source** |
| target | ✅ | target optional | 위 저항 level_map | **PARTIAL** (없으면 trail_mode) |
| invalidation (라벨) | ✅ | ✅ | thesis 테이블 | COMPLETE when thesis |
| invalidation (가격) | ❌ | ❌ | — | **ABSENT** (스캔 시점) |
| do_not_chase_above | ✅ stamp | candidate_view 내 | thesis | **PARTIAL** · **entry 소비 0** |
| ladder_leg2 | ✅ | entry2 optional | place_dynamic_ladder | **PARTIAL** |
| atr / structure_lo | ❌ 후보 | ❌ | atr는 빌드 시 소비만 | 미영속 |
| TTL | ❌ | expires_at | enqueue style | COMPLETE at enqueue |
| entry_strategy | ✅ | ✅ | matrix | COMPLETE (라벨) |
| playbook | allowed_playbooks | playbook | grant 경로 | **필수** |

---

## 3. 스캔전략 × 시나리오 완전성 표 (실측 2026-07-14)

### 3-A. 판정 범례

| 코드 | 의미 |
|---|---|
| **COMPLETE** | 라벨·grant·기하 경로가 정의되고 happy-path(레벨+ATR)에서 좌표 생산 |
| **PARTIAL** | 경로 있으나 레벨/ATR/underlay grant 의존 · 또는 stop_source 미배선 |
| **TRADE-INERT** | 단독으로 진입 권한·큐 적재 불가(표시/측정/랭킹 provenance) |
| **BROKEN** | 선언됐으나 생산자 또는 소비자가 끊김 |

### 3-B. Playbook 행 (11) — grant SSOT · 실제 진입 권한

| playbook (scan key) | entry_strategy | level_tf | trigger_chain | stop_source(spec) | scenario_stop 실제 | 큐 가능 | 판정 | 비고 |
|---|---|---|---|---|---|---|---|---|
| INTRADAY_ORB | BREAKOUT_WAIT | INTRADAY | orb_high | orb_low | ATR-floor(≠orb_low) | 레벨+ATR 시 | **PARTIAL** | 시나리오 스탑 ≠ D0 orb_low |
| INTRADAY_VWAP_RECLAIM | VWAP_RECLAIM_WAIT | INTRADAY | key_levels.vwap | vwap | ATR-floor | vwap stamp 시 | **PARTIAL** | 스캔에 snapshot.vwap 없음 |
| INTRADAY_PULLBACK_RETEST | RETEST_WAIT | INTRADAY | support | support_zone_lo | ATR-floor | support 시 | **PARTIAL** | |
| INTRADAY_MOMENTUM_CHASE | BREAKOUT_WAIT | INTRADAY | prior_high | prior_high | ATR-floor | prior_high 시 | **PARTIAL** | |
| SWING_BREAKOUT | BREAKOUT_WAIT | DAILY | resistance/prior_high | resistance | ATR-floor | 레벨 시 | **PARTIAL** | |
| SWING_PULLBACK_BUY | SUPPORT_WAIT | DAILY | support | support_zone_lo | ATR-floor | support 시 | **PARTIAL** | |
| VALUE_PULLBACK_BUY | REVERSAL_CONFIRM_WAIT | DAILY | support | support_zone_lo | ATR-floor | ranker grant 시 | **PARTIAL** | ranker composite |
| SWING_TREND_FOLLOW | SUPPORT_WAIT | DAILY | support | support | ATR-floor | surge 시 | **PARTIAL** | |
| WYCKOFF_SPRING | REVERSAL_CONFIRM_WAIT | DAILY | support | support_zone_lo | ATR-floor | DETECTED 시 | **PARTIAL** | |
| EVENT_GAP_FILL | SUPPORT_WAIT | DAILY | **premarket_low**, support | support | ATR-floor | support 폴백 | **PARTIAL/BROKEN** | **premarket_low 전 파이프 미생산** |
| EVENT_CONTINUATION | BREAKOUT_WAIT | DAILY | resistance/prior_high | resistance | ATR-floor | ranker 복합 게이트 | **PARTIAL** | ranker composite |

증거: `matrix.py` · `strategy_spec.py` · `trade_plan.py` · `scenario_intake.py` · `thesis_classifier.derive_scenario`.

### 3-C. SCREENER 행 (15) — provenance · grant=()

| SCREENER | entry_strategy 시드 | matrix archetype/stop | 단독 grant | 단독 큐 | 판정 |
|---|---|---|---|---|---|
| SCREENER_SWING_QUALITY | SUPPORT_WAIT | PULLBACK/support | () | ❌ | **TRADE-INERT** |
| SCREENER_SEPA_STAGE2 | BREAKOUT_WAIT | BREAKOUT/resistance | () | ❌ | **TRADE-INERT** |
| SCREENER_MEGA_MULTIDAY | BREAKOUT_WAIT | BREAKOUT/resistance | () | ❌ | **TRADE-INERT** |
| SCREENER_MEGA_MULTIDAY_NEAR | BREAKOUT_WAIT | BREAKOUT/resistance | () | ❌ | **TRADE-INERT** |
| SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR | BREAKOUT_WAIT | BREAKOUT/resistance | () | ❌ | **TRADE-INERT** |
| SCREENER_PULLBACK_MOMENTUM_LEADER | SUPPORT_WAIT | PULLBACK/support | () | ❌ | **TRADE-INERT** |
| SCREENER_THEME_LEADER | BREAKOUT_WAIT | BREAKOUT/resistance | () | ❌ | **TRADE-INERT** |
| SCREENER_LIMIT_UP_IMMINENT | BREAKOUT_WAIT | BREAKOUT/resistance | () | ❌ | **TRADE-INERT** |
| SCREENER_DAY_SCALP_VOLATILITY | **IMMEDIATE** | BREAKOUT/resistance | () | ❌ | **TRADE-INERT** (라벨만) |
| SCREENER_CLOSE_BET_WHIPLASH | **IMMEDIATE** | RECLAIM/support | () | ❌ | **TRADE-INERT** · RECLAIM 기하 미적용 |
| SCREENER_SUPPLY_LEADER | SUPPORT_WAIT | PULLBACK/support | () | ❌ | **TRADE-INERT** |
| SCREENER_SHORT_SQUEEZE_SETUP | BREAKOUT_WAIT | BREAKOUT/resistance | () | ❌ | **TRADE-INERT** |
| SCREENER_EARNINGS_SURPRISE_DRIFT | SUPPORT_WAIT | PULLBACK/support | () | ❌ | **TRADE-INERT** |
| SCREENER_52W_HIGH_LEADER | BREAKOUT_WAIT | BREAKOUT/resistance | () | ❌ | **TRADE-INERT** |
| SCREENER_SECTOR_ROTATION_LEADER | BREAKOUT_WAIT | BREAKOUT/resistance | () | ❌ | **TRADE-INERT** |

**의도(설계):** SCREENER = “왜 뽑혔나” 측정·표시. 진입 권한은 밑단 엔진/랭커 grant.  
**위험:** primary `scan_strategy=SCREENER_*` 인데 underlay playbook이 다르면 **라벨 자세 ≠ 시나리오 기하**(G5).

### 3-D. candidate_type fallback 행 (6 exclusive)

| key | 복사 원본 | grant | 단독 큐 | 판정 |
|---|---|---|---|---|
| INTRADAY_VWAP | VWAP_RECLAIM | () | ❌ | **TRADE-INERT** |
| INTRADAY_MOMENTUM | MOMENTUM_CHASE | () | ❌ | **TRADE-INERT** |
| SWING_PULLBACK | PULLBACK_BUY | () | ❌ | **TRADE-INERT** |
| SWING_TREND | TREND_FOLLOW | () | ❌ | **TRADE-INERT** |
| GAP_FOLLOW | GAP_FILL | () | ❌ | **TRADE-INERT** |
| EVENT_DRIVEN | CONTINUATION | () | ❌ | **TRADE-INERT** |

(INTRADAY_ORB·SWING_BREAKOUT 키는 playbook 행과 겸용.)

### 3-E. 시스템 관통 갭 (시나리오 뼈대)

| ID | 갭 | 심각도 | 증거·영향 |
|---|---|---|---|
| ~~G1~~ | ~~matrix `stop_source` 가 `build_trade_plan` 미소비~~ ✅ 2026-07-14 (S1) | 해소 | 실 스탑은 `spec.stop_source`→`resolve_stop_source_level`(실행 경로)·intraday_swing_low 우선(S-U2). scenario 표시 이원화(G7)는 별개 |
| ~~G2~~ | ~~matrix `fallback_archetype` 미소비~~ ✅ 2026-07-14 (S2·S5) | 해소·정직 | provenance-only(소비자 0). SCREENER×언더레이 archetype 정합 = candidate_writer entry_strategy 재유도(S5)가 담당 — matrix 필드 배선 불요 |
| ~~G3~~ | ~~matrix `level_tf` 미소비~~ ✅ 2026-07-14 (S2·S1) | 해소·정직 | provenance-only(소비자 0). 진입-TF 스탑 = `eod_flatten` 마커 + intraday_swing_low(S-U2)가 담당 — level_tf 배선 불요 |
| **G4** | SCREENER 단독 진입 불가 | 설계·정직 | “검색식=전략” 착각 시 허수 시나리오 기대 |
| ~~G5~~ | ~~SCREENER primary × underlay playbook 라벨/기하 분열~~ ✅ 2026-07-14 (S5) | 해소 | candidate_writer 가 SCREENER primary entry_strategy 를 언더레이 playbook 기하로 재유도(watcher 동일 select_primary_playbook) → C1a 정합·scenario-first 활성 |
| **G6** | `premarket_low` 미생산 → 🟡부분(S3·2026-07-14) | producer ✅·활성 게이트 | `compute_premarket_low` 순수 detector + intraday_vote fail-soft stamp 완료(+4 TDD). **활성 게이트**=intraday fetch 가 09:00~만 커버 → 프리마켓 봉 fetch(stop_at 08:00 확장·비용 tradeoff·평일 KIS UN NXT 반환 실측)해야 값 산출. 그전 support 폴백(거동 무변) |
| **G7** | 스캔 scenario_stop ≠ 라이브 sizer 구조 스탑 → 🟡측정 해소·표시 잔여(F2) | 부분 | **측정 경로**=F2(extract_stop_map 이 실행 stop 재현·`60d34ec`) 해소. **표시 경로**(대시보드 scenario_stop)는 여전히 daily-scale = cosmetic 잔여(build_trade_plan prefer_stop_source=False·측정 무영향) |
| ~~G8~~ | ~~do_not_chase_above 진입 미소비~~ ✅ 2026-07-14 (E2) | 해소 | watcher `_chase_demoted` 5번째 사유 배선 — `price > do_not_chase_above` → IMMEDIATE 강등(QUEUE·demote-only) |
| **G9** | 사다리 invalidation 가격 스캔 미스탬프 | ABSENT | impulse=None 경로 |
| **G10** | generic 시나리오(playbook 無) | display only | 큐 skip · “시나리오 보장” 표시와 혼동 주의 |
| ~~**G11**~~ | ~~돌파 고정-TP R:R hard gate / chase RR 이 열린 상방 돌파를 구조 몰살~~ ✅ 2026-07-15 | 해소 | **EntryGateProfile**(`trade/strategy/entry_gate.py`): BREAKOUT=`open_upside`(enforce_min_rr=OFF·chase_rr_gate=OFF) · RECLAIM/PULLBACK=`fixed_target`(ON). 소비=RiskEngine._chk_min_rr·shadow `_min_rr_blocked`·watcher `_chase_demoted`. 품질 게이트(activation_required·% chase·dnc·VI·상한가 NEAR) 유지. 미등록=보수 기본. |

---

## 4. 진입 전 YES/NO · 관리 · 학습 (뼈대 요약 · 상세는 PLAN)

| 층 | 상태 한줄 |
|---|---|
| activation | HARD · required 전 PASS · regime 비게이트 |
| watch | 3 archetype · chase/lunch demote · C1a/C1b |
| confirm/invalidation | soft hold · thesis veto |
| conviction | A/B/C **사이즈** · yes/no 본체 아님 |
| manage | 정적 R 사다리 · exit_forecast **dead** · DYNAMIC 0/19 |
| learn | 측정 풍부 · **자동 환류 0** |

---

## 5. 문서 관계

| 문서 | 역할 |
|---|---|
| **이 파일** | 흐름 지도 + 시나리오 완전성 감사 |
| [`PLAN.md`](PLAN.md) | Phase 1 Shadow의 열린 작업·우선순위·검증 게이트 |
| [`strategy/README.md`](strategy/README.md) | 엔진·검색식 원리 사전 |
| [`strategy/plan.md`](strategy/plan.md) | 전략·시나리오·구조 스탑의 현재 세부계약 |
| [`entry/README.md`](entry/README.md) | 진입 파이프라인 사전 |
| [`manage/plan.md`](manage/plan.md) | 포지션 관리의 현재 세부계약 |
| [archive](../docs/phases_archive.md) | 완료·폐기 기록 압축 인덱스 |

---

## 6. 갱신 규칙

1. matrix 행·playbook·SCREENER 추가/삭제 → §3 표 동시 갱신.
2. `trade_plan` / `scenario_intake` 계약 변경 → §2 동시 갱신.
3. G# 해소 시 판정 코드를 COMPLETE/해소로 바꾸고 [`PLAN.md`](PLAN.md) 해당 슬라이스 닫기.
4. 추정 금지 — 필드 상태는 grep/Read 또는 단위 테스트로 확인 후 기록.
