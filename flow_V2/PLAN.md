# flow_V2 — 통일 작업 계획 설계 (SSOT)

> **작성 2026-07-14 · owner 지시**:  
> (1) 스캔전략×시나리오 완전성 먼저 → (2) flow map 갱신 → (3) 잔여 작업 종합·계획 통일.  
> **이 파일 = 국장 매매 엔진의 열린 작업·착수 순서·게이트 단일 SSOT.**  
> 흐름·완전성 표 = [`FLOW_MAP.md`](FLOW_MAP.md). 계층 원리 = 각 `*/README.md`.  
> 구 분산: `BACKLOG.md`(알파 루프 잔여) · `manage/plan.md`(관리 상세) · `strategy/plan_stop_placement.md`(스탑) · STATUS 다중 트랙 → **여기서 우선순위로 통합**. 상세 설계 본문은 원 파일 유지·이 문서는 **순서·게이트·완료정의**만.

---

## 0. 북극성 · 완료 정의

### 0-1. owner 목표 흐름

```
스캔 후보 생성(커버) → 스캔별 진입전략 시나리오 → 진입 전 YES/NO
  YES → 진입 → 관리
  NO+괜찮음 → 워치리스트 / NO+별로 → 폐기
→ (그 다음) 스캔 공급 알파 확대
```

### 0-2. “뼈대 완료” 검증 가능 상태

| # | 완료 조건 (사실로 확인) | 귀속 |
|---|---|---|
| B1 | 11 playbook 경로에서 레벨+ATR 있으면 **entry+stop 시나리오 큐 적재율** 관측·스킵 사유 분해 | FLOW_MAP §2–3 |
| B2 | matrix stop_source / archetype / level_tf 가 시나리오·사이징에 **소비되거나**, 문서상 폐기 명시 | G1–G3 |
| B3 | SCREENER primary 시 라벨·기하 분열(G5) 해소 또는 정직 표시 계약 | strategy/entry |
| B4 | 진입 전 YES / WATCH / DISCARD 분기표가 코드+문서 일치 · do_not_chase 소비 | entry |
| B5 | 통과 트레이드(activation+watch 실경로) shadow expectancy 측정 harness 존재 | learn |
| B6 | manage 핵심 레버 동적화는 **B5 플러스/0 근처 후** (I6 재개 조건 유지) | manage |

### 0-3. 우선순위 고정 (어기지 말 것)

```
Phase S  시나리오 뼈대 (완전성 G1–G10)
Phase E  진입 전 최종 판정 (YES/WATCH/DISCARD)
Phase M  측정 harness (실 shadow / activation-watch replay)
Phase A  스캔 공급 알파 (후보 질·양 — 판정기 통과용)
Phase P  포지션 관리 동적화 (21결정 · 승자 레버)
Phase L  라이브 점화 게이트 (Grok + safety)
(US)     미장 = 국장 공유 프로세스 후 · 현 wipe/off
```

**금지 순서:** manage 전면 동적화 → 그다음 시나리오 / 스캔 알파만 키우기(선택기 없이 쓰레기 공급).

---

## 1. Phase S — 시나리오 뼈대 (지금 1순위)

> 근거: [`FLOW_MAP.md`](FLOW_MAP.md) §3 감사. **0/11 playbook COMPLETE**, 전부 PARTIAL. SCREENER 15 = TRADE-INERT(설계).

### S0 — 감사 박제 ✅ (2026-07-14)

- [x] 스캔전략×시나리오 필드 완전성 표 → FLOW_MAP §3
- [x] 관통 갭 G1–G10 목록화
- [x] flow map + 본 PLAN 통일

### S1 — 시나리오 스탑 = 구조 소스 정합 (G1·G7 · plan_stop_placement)

| 항목 | 내용 |
|---|---|
| 목표 | 시나리오 `scenario_stop` 과 라이브 사이징 구조 스탑이 **같은 원리**(진입 TF 구조 · stop_source) |
| 상세 SSOT | [`strategy/plan_stop_placement.md`](strategy/plan_stop_placement.md) |
| 작업 | ① `prefer_stop_source`/resolve_stop_source 를 스캔 `build_trade_plan` 경로에 정합 ② 과대 스탑(−22~43%) 재발 방지 = 진입 TF pivot + min/max 규율 ③ 드리프트 가드 테스트 |
| 게이트 | 단위 테스트 · 기존 RiskSizer 계약 회귀 0 · shadow 스탑폭 분포 관측 |
| 비범위 | manage 동적화 · 신규 스캔 전략 |

### S2 — matrix 필드 소비 또는 폐기 명시 (G2·G3)

| 항목 | 내용 |
|---|---|
| 목표 | `fallback_archetype` · `level_tf` · SCREENER stop_source 시드가 **코드 소비자**를 갖거나 README/FLOW_MAP에 “표시-only”로 정직 폐기 |
| 권고 | SCREENER archetype 은 **라벨 전용** 유지 + G5 분열 시 entry_strategy를 underlay playbook 정합으로 재유도(C1-3축과 합류) |
| 게이트 | matrix import 가드 + 문서 1:1 |

### S3 — premarket_low 생산자 (G6) 🟡 producer 완료·활성 게이트만 (2026-07-14)

**완료(오프라인)**: `compute_premarket_low`(순수 detector·프리마켓 윈도우 [08:00,09:00) 저가·honest-None) + intraday_vote fail-soft stamp + 4 TDD. ranker `_LEVEL_MIN_KEYS` premarket_low 기존 편입 → candidate_writer 전파 정합(추가 배선 0). **활성 게이트(진짜)**: intraday provider stop_at="090000" → 프리마켓 봉 미fetch → detector None(support 폴백·거동 무변). 활성 = fetch 08:00 확장(비용: top-20 각 ~2페이지↑) + 평일 KIS UN NXT 프리 반환 실측(별도 결정). owner 지적대로 **뼈대는 오프라인 완료**, 실데이터만 평일.


| 항목 | 내용 |
|---|---|
| 목표 | EVENT_GAP_FILL 1순위 트리거 `premarket_low` 파이프 생산 |
| 귀속 | observe provider / key_levels stamp |
| 게이트 | 스캔 후보 필드 실측 >0 비율 · scenario_entry 폴백 빈도 감소 |
| **차단(2026-07-14)** | 분봉 provider `_SESSION_OPEN_HHMMSS="090000"`(kis_intraday_provider.py:39) = **프리마켓(08:xx) 미fetch**. premarket_low 생산 = ①fetch stop_at 을 08:00 확장 + ②**KIS UN 피드가 NXT 프리(08:00-08:50) 분봉을 실제 반환하는지 라이브 probe(평일)**. 미확인 데이터에 생산자 날조 금지(원칙 A). = attended/weekday probe 소관. 현재는 trigger_chain 이 support 폴백(strategy_spec.py:268 명시)이라 시스템 동작(degraded). |

### S4 — 시나리오 적재 관측 대시보드/로그 (B1) ✅ 2026-07-14

| 항목 | 내용 |
|---|---|
| 목표 | `scenario_intake_skipped` 사유별 비율 · playbook별 entry+stop 적재율을 **상시 관측** |
| 게이트 | 1회 실 스캔 로그 또는 EOD 집계 스크립트 · honest-skip 기회비용 수치 |
| 완료 | `scenario_intake_summary`(구 `_skipped`) **매 스캔 항상 방출**(구 `if skipped:` 게이트 폐지). 필드 = candidates·converted·skipped_total·**intake_rate**(기회비용 수치)·skipped_by_reason·**intake_by_playbook**(playbook별 converted/skipped 적재율). trade-inert·+3 TDD. EOD 집계 스크립트는 로그 rollup 필요 시 추가(현 per-scan 로그로 게이트 충족). |

### S5 — 라벨/기하 분열 해소 (G5 · C1-3축) ✅ 2026-07-14 (safety-audit No-S0)

**완료(`구현`)**: candidate_writer `_to_candidate_item` 에서 scan_strategy ∈ SCREENER_TAGS ∧ allowed_playbooks 비면 entry_strategy 를 watcher·시나리오와 **동일** select_primary_playbook(thesis.style) → derive_entry_strategy_v0 → trendline 재적용으로 재유도. label/좌표/기하 archetype 일치 → C1a scenario-first 활성. +3 TDD(재유도·non-SCREENER 무변경·빈 grant 폴백). safety-auditor: **No S0**·안전 불변식 무접촉·primary 정합(writer=watcher 동일 입력)·게이트 우회 없음(legacy도 playbook archetype 라우팅이라 진입 archetype 불변).
**⚠️ 잔여(safety-audit S2·정직화)**: 표시-only 아님 — SCREENER pullback 후보(지지 zone override)는 legacy `_pullback`(support_floor=zone_lo)→scenario-first(support_floor=None)로 라우팅되어 RiskSizer 사이징 stop 이 zone_lo→ATR-only 전환(수량 변화). 안전 위반 아니나 라이브 진입 기하/사이징 변경 → **방향(개선/악화)=shadow net-R 실측이 닫음(귀속 M-manage)**.


| 항목 | 내용 |
|---|---|
| 목표 | primary SCREENER 일 때 entry_strategy ↔ primary playbook archetype 정합 |
| 원 BACKLOG | C1-3축 |
| 게이트 | 불일치 시 fail-soft 정책 문서화 + 테스트 · watcher C1a 정합 게이트와 상류 통일 |
| **실측(2026-07-14)** | ①watcher `_scenario_evaluate:353` 에 **이미 C1a 정합 게이트**(label archetype ≠ playbook archetype → scenario-first 폴백) = **오기하 안전 차단 존재**. 분열의 실피해 = (a)표시 라벨 오도 (b)scenario-first 정밀경로 상실(legacy `_PLAYBOOK_SPEC` 폴백). ②SCREENER 행 entry_strategy = grant=() 자세 seed(matrix) → 언더레이 engine-grant playbook 기하와 분열 가능. |
| **설계(구현 스펙)** | scan_strategy ∈ SCREENER_TAGS ∧ allowed_playbooks 비면 → entry_strategy 를 언더레이 primary playbook 기하로 재유도(`derive_entry_strategy_v0((primary,))` 재사용). **급소(§3-J)**: primary 는 반드시 watcher C1a 게이트·시나리오 record 가 쓰는 **`select_primary_playbook(allowed_playbooks, style)`** 와 동일해야(그냥 `[0]` 쓰면 SWING 후보서 재분열 — style=="SWING"이면 첫 SWING_* 선택). **∴ ranker 아님 candidate_writer 에서 배선**(ranker 시점엔 최종 style 미확정). |
| **상호작용** | ranker(779)가 이미 `_refine_entry_strategy_trendline`(SUPPORT_WAIT→TRENDLINE_WAIT 최근접 추세선) 적용 → 재유도 시 그 정밀화를 재적용해야 손실 없음(`_refine_entry_strategy_trendline(aligned, key_levels, bar.close)`). |
| **잔여 위험** | entry_strategy 는 표시뿐 아니라 watcher geometry 선택에 소비(trade-inert 아님) → 정렬 시 scenario-first 활성 = entry 거동변경 → 테스트 + entry-path 검수. 단 라벨/좌표/기하 archetype 이 전부 일치하게 되므로 방향은 coherence↑. |
| **구현 위치** | candidate_writer `_to_candidate_item`(thesis.style 확정 후·line 317~429) — SCREENER_TAGS·select_primary_playbook·derive_entry_strategy_v0·_refine_entry_strategy_trendline import. +테스트(SCREENER 정렬·SWING primary·trendline 보존·non-SCREENER 무변경). |

---

## 2. Phase E — 진입 전 최종 판정 (시나리오 다음)

> owner 모델: 데이터 수집 → YES / (WATCH 유지) / DISCARD.

### E1 — YES/WATCH/DISCARD 분기표 코드 매핑 ✅문서 / ⬜코드 보강

| 결과 | 현재 코드 대응 | 갭 |
|---|---|---|
| YES | ACTIVATED ∧ trigger fire ∧ confirm pass ∧ ¬invalidation ∧ risk pass | 기준 분산 |
| WATCH 유지 | WATCH_TRIGGER / QUEUE / activation PENDING · 워치리스트 seed | “괜찮음” 품질 등급 약함 |
| DISCARD | 큐 TTL · thesis RETIRED · hard risk block | 장마감 일괄 폐기 정책 미명시 |

**산출물:** `entry/` 분기표 1장(FLOW_MAP 또는 entry/README §) + 미구현 행만 슬라이스화.

### E2 — do_not_chase_above 소비 (G8) ★고레버리지·저범위 ✅ 2026-07-14

| 항목 | 내용 |
|---|---|
| 목표 | watcher 또는 hard veto: `price > do_not_chase_above` → IMMEDIATE 금지/QUEUE/WATCH |
| 근거 | 필드 stamp 완료 · entry 소비 0 · UP 레짐 체이스 취약 |
| 게이트 | 단위 테스트 · shadow intent 분포 · order-path 검수(자체 스택) |
| 완료 | watcher `_chase_demoted` 5번째 데모션 사유 배선(R:R·상한가·VI·lunch 형제) — `price > do_not_chase_above` → IMMEDIATE→QUEUE(리테스트) 강등. **demote-only**(유일 호출부=IMMEDIATE 게이트·구조적 safety 회귀 불가·fail-open None·경계 price==cap 허용). % chase 밴드와 별개 절대 가격 축. +4 TDD·10520 passed. shadow intent 분포=평일 관측 잔여. |

### E3 — A등급 IMMEDIATE chase 규율

| 항목 | 내용 |
|---|---|
| 목표 | C1b가 B/C만 강등하는 구멍 보완 — extension/R:R/과열을 A에도 적용 실험 |
| 게이트 | shadow demote 빈도 · net-R (원칙 G prior 후 조정) |

### E4 — close-confirm live 파리티

| 항목 | 내용 |
|---|---|
| 목표 | shadow-only close_confirm → live manage/entry 경로 정합 여부 결정 |
| 게이트 | order-path 검수 |

### E5 — BACKLOG 진입 잔여 (게이트 유지)

| ID | 내용 | 게이트 |
|---|---|---|
| **C1c** | RETEST 2-phase 상태머신 | ✅ **매매 루프 기본 경로**(design_C1.md §C1c) — 1a·1b-i·1b-ii observe+order 동일·`RETEST_LATCH_ENABLED` default **True**(opt-out only). 잔여=평일 표본 |
| **B3-집행** | 종가배팅 15:20–15:30 집행 + overnight 분해 | 평일 probe |
| **loose_entry** | 기본 OFF · shadow 검증 후 | env |

---

## 3. Phase M — 측정 (알파 진단 해금)

| ID | 내용 | 왜 선결 | 상태 |
|---|---|---|---|
| **M-harness** | real-path(실 shadow book) vs enter-at-open expectancy 비교 comparator | enter-at-open 하네스는 선택층 우회(§11-12) | ✅ 도구 완료 (`entry_selection_report.py`·`174e698`). **실측(06-30~07-06·fwd5): real-path −0.041R(n7) vs enter-at-open −0.410R(n93)**. **정직 결론(quant 검수)**: lift +0.37R 은 **선별 알파 아님** — 이 기간 atr_at_scan 전무라 baseline 이 전부 wide fallback stop(13~86%)·open 처리 비대칭(baseline MTM 66% vs real drop 42%)·win% gross-vs-net → **confound 지배**. 지지 범위 = "universe 균일 −0.4R = enter-at-open-wide-stop **artifact** 반증"까지. **선별 vs 스탑 vs 승자실현 미귀속.** |
| **M-harness-v2** | confound-통제 재run: ①atr_at_scan 역사 백필→동일 tight 실행스탑 baseline ②open 대칭 처리(양쪽 MTM/drop) ③multi-week n↑ | clean 선별-알파 귀속 = 위 3 confound 제거 후에만 | ⬜ (quant 검수 2026-07-15 도출) |
| **M-book** | counterfactual 실진입 expectancy · 스킵 사유 분해 | ground-truth | 🟡 exit_reason_distribution(`fede0b3`)·실측 -0.041R·TIME_STOP 5/7 |
| ~~M-excursions~~ | shadow 청산 **MFE/MAE(full Excursions)** ✅ 2026-07-14 | 완료·safety No-S0 | Position.low_water_price 추적(진입가 init·consider_manage 매 priced tick min·position_store 영속 backward-compat) → `_build_closed_outcome` full Excursions(정본 클램프 [-2,+10]R 통일). **safety-auditor: order-path CLEAR(S0/S1/S2=0)**·measurement-only 실증(low_water 판정 미소비·불변식/live 무접촉·크래시 벡터 없음). +3 TDD. **잔여 S3(defer·라이브 무관)**: L1=mfe_bar/mae_bar=-1 sentinel 의미 오버로드(bar 소비자 0=현재 무해·코드 문서화) · L3=강제청산/leg-rebuild tick 저가 미접힘 → MAE 과소평가 edge(alpha-excluded 사유라 영향축소·후속 배선 시 _force_full_exit 에 low_water fold). |
| **M-stop** | production stop vs swinglo10 · S1 표본 확대 | stop은 2차(+0.05R) · entry 후 배선 | 🟡 1차 실측 |
| **M-manage** | manage-resim 표본 확대 · 레버 ablation | I6/M3 입력 | 🟡 |

**완료 정의:** “실 경로 진입” mean net-R / win / n 보고 가능 · universe 나쁨 vs timing 나쁨 분리.

---

## 4. Phase A — 스캔 공급 알파 (판정기 통과 후보 늘리기)

> **Phase E·M 이전 대규모 신규 검색식 금지.** 선택기 없으면 쓰레기 공급.

| ID | 내용 | 게이트 | 원 출처 |
|---|---|---|---|
| **A-rank** | DART/news/theme 랭킹 prior 유지 · shadow 보정 | 커트오버 후 cohort | iter9–10 완료분 운영 |
| ~~A-scout~~ | RVOL-first 편향 완화 — 구조 근접 structural rescue ✅ 2026-07-14 (prior-first) | shadow 보정 | `16e152d`·구조 근접(level≥70)이면 완화 RVOL floor(1.0)·recall만↑·하류 activation 게이트·+6 TDD. 잔여=rescued-cohort forward edge 측정·임계 shadow 보정 |
| **B2** | LIMIT_UP·DAY_SCALP 장중 완성(체결강도·OBI·분봉) | 평일 KIS probe | BACKLOG |
| **B1-obs** | trendline prior forward 보정 | shadow | BACKLOG |
| **A-screener** | 검색식 15 prior edge · CMH day-층화 | learn per-tag | quant latent |
| **I3b** | 후보 sector 필드 KR plumbing | deferred | STATUS |

---

## 5. Phase P — 포지션 관리 동적화

> 상세 설계 SSOT = [`manage/plan.md`](manage/plan.md) §11. **재개 조건 = Phase M에서 승자/발화 표면 유의미.**

| ID | 내용 | 상태 |
|---|---|---|
| M0 resim 하네스 | manage_resim + replay | ✅ |
| M1 leg 메타 | TradeFill tranche/pyramid | ✅ |
| M2 S1 baseline | 1차 실측 mean −0.4R 급 | 🟡 표본 확대 |
| **I6 보류** | exit_forecast → 불타기 conviction only | ⛔ 발화≈0·소프트청산 −0.062R 금지 |
| M3 conviction 변형 비교 | winner-timing · TP 상호작용 | M2 후 |
| M4 배선 | #11 게이트 우선 + 2렌즈 + **Grok 점화직전** | M3 후 |
| #8 trail defer | 승자 쪽 only | M4 계열 |
| #12 ladder wait/cancel | 가격-only → conviction | M4 계열 |
| MISSING #6/#19/#20 | 역신호·이벤트·스타일승격 | 후순위 |

**red line:** forecast **소프트 FULL_EXIT** 부활 금지 · raise-only · 1R · anti-martingale.

---

## 6. Phase L — 라이브 · 인프라 · 안전

| ID | 내용 | 게이트 |
|---|---|---|
| **점화** | ENABLE_TRADING 전: safety-auditor + **Grok 교차 실소환** + TR_ID/rate/regime probe | owner |
| **regime live 파리티** | order_loop KRX 264 경로 vs KIS inert | I4 shadow 완료 · live gated |
| **C2 crash-window** | OpenBuyIntent threading | 점화 전 |
| **risk_cut_done 영속** | position_store 1필드 | manage |
| **C3 ADV cap** | N일 평균 turnover producer | observe |
| **trading_arm** | unattended BUY 만료 | 운영 |
| **봇 PID** | restart_bot.sh only · ad-hoc 금지 | 운영 |

### 6-1. F — 신선도(staleness) 감사 결과 (2026-07-17 · owner 지시 "실시간 감시 못 하고 있지 않나")

> 감사 = researcher 신선도 매트릭스 + safety-auditor 적대감사(2렌즈) + lead 직접 대조(원칙 A).
> **owner 가설 CONFIRMED**: 공칭 5s 틱은 N≥2 에서 허구. 실측 종목 재폴 28s(후보50)~76s(후보38) vs
> 설계 목표 HOT 단타 2.0s(`observe_scheduler.py:39`) = **14~38배**. 근거 = `observation_history/2026-07-{10,15}.json`.
> 정당 판정(기각): 일봉 ATR·레벨·레짐의 전일 기준 = look-ahead 차단 의도(`_drop_todays_bar`) · 확정봉
> 필터 fetch-시점 고정(`kis_indicator_feed.py:231-249`) = 모범 · kill_switch/equity 매틱 재독 = 정당.
> **틱 콜 산식 = `1 + 2(N+C) + 13N`** — N 이 무감시 구간의 유일한 선형 증폭 인자.

> **W0 진행 (2026-07-17 저녁 · owner "W0 진행해")** — F-1 ✅ / F-3 ✅ / F-2 🟡(계측만·차단 보류) / S2-1 신설.
> 검증: **11575 passed / 0 failed · ruff clean** · 신규 테스트 32(`test_manage_freshness.py`·`test_risk_max_positions.py`).
> safety-auditor 적대검수가 **초판에서 S1 2건을 잡아냈고 전부 수정**(실행 재현으로 반증 확인):
> ①`ShadowBook(max_positions=)` 오배선 크래시(테스트 5건 red) → 올바른 생성자 + shadow 캡 미러로 해소(S3-2 동시 해결)
> ②**F-2 가 프로덕션에서 완전 inert 였음** — `ts_iso` 는 fetch 시각인데 틱 클럭 `now` 는 그 前 캡처 →
> `age = now - ts_iso` 항상 **음수** → 상한 비교 영원히 False. 게다가 초판 테스트가 프로덕션이 만들 수
> 없는 배치(ts_iso 를 now 보다 과거로 손수 구성)로 초록불을 냈다 = **거짓 통과**. → 나이 클럭을
> **manage 시점 벽시계**로 이전(이 함수는 구조상 fetch 뒤에만 실행 = 순서 보장), 부호 회귀 테스트 고정.
> ③캡 카운트 축이 제안의 `strategy_id` 를 따라가 과소집계 → 축을 **포트폴리오 상태만으로** 고정.
> 교훈(§5 fold 대상): "소스 문자열 assert"(`test_*_wires_env`)는 *부르긴 부르는데 기준점이 no-op* 인
> 한 단계 깊은 거짓 통과를 못 잡는다 — 배선 테스트는 **프로덕션 배치를 재현**해야 한다.

| ID | 결함 | 근거 | 닫는 법 | 게이트 |
|---|---|---|---|---|
| **S2-1** ✅ | **priced-but-stale = 무음 관리동결** — priced 틱은 매번 `ledger.staleness=0` 리셋하고 `_stale_protection`(DATA_STALE 경보)은 **unpriced 전용** → 나이 차단만 켜면 지속 stale 포지션이 트레일·TP 정지 + 경보 0 = `StaleProtectionParams` 자신이 명시한 *"never SILENTLY held forever"* 위반. **이것 때문에 F-2 차단을 기본 off 로 두었다**(계측은 on) | `order_loop.py:4494-4500`(리셋) vs `:2058-2069`(경보=unpriced 전용) · 주석 `:388-390` | 나이-stale 을 unpriced 와 **같은 카운터·같은 DATA_STALE 에스컬레이션**으로 라우팅(단 `_stale_protection` 으로 라우팅하면 안 됨 — 그쪽은 "last≤stop 이면 이미 청산됐을 것"이라 가정해 stale+스톱아래를 건너뛴다). 그 뒤 F-2 차단 on | ✅ **완료(2026-07-17 저녁)** — `_note_snapshot_age`(order_loop): `age_staleness` 연속 카운터 + data_stale_ticks 도달 시 DATA_STALE CRITICAL 1회/에피소드(`alerted_stale` dedup 공유)·fresh 재무장. **F-2 차단 동시 활성**(기본 120.0 prior). 좁은 검수 apply-now. 잔여(MINOR·관측성): age-stale 로 alerted 된 심볼이 완전 unpriced 로 **상향**되면 unpriced 경보가 dedup 에 억제됨(보호청산은 무관·정보 경보만) — 별 dedup 축 검토 |
| **F-1** ✅ | **하드스톱 평가 前 blocking 분봉 fetch** — `live_swing_low=` 가 `ManageContext(...)` 생성자 인자라 `manage()` 前 평가. TTL 90s 미스 시 ~13콜 페이지네이션이 스톱 판정 앞에 동기 블로킹. 정작 보호스톱은 `price` 만 소비 | `order_loop.py:1577` · `position_manager.py:233` · `kis_indicator_feed.py:157` · 자기인지 주석 `order_loop.py:1546-1548`(baseline 케이스만 등재 = 클래스 미승격 §3-K) | 분기 3(`price <= current_stop`) 을 지표 fetch **前** 선평가, 또는 `live_swing_low` lazy(callable) | **S1 · 점화 차단** |
| **F-2** ✅ | **스냅샷 나이 상한 부재** — `PriceSnapshot.ts_iso` 생산하나 **프로덕션 소비자 0건**(grep 확정). 유일 staleness 축 `ledger.staleness` 는 "None 스냅샷 틱 수"라 *조회 성공했지만 3분 묵은* 가격이 `staleness=0`=신선 판정 | `feed_models.py:20` · `kis_feed.py:91` · `order_loop.py:4519` | `manage` 진입 시 `now - ts_iso > max_age` → `data_ok=False` → 기존 `data_unreliable_hold`(`position_manager.py:222`) 라우팅. **신규 상태 불요** | ✅ **계측+차단 on**(S2-1 완료로 활성 — 기본 `DEFAULT_MAX_SNAPSHOT_AGE_SEC=120.0`[feed_models SSOT·순환 import 로 공통 기저 소유]·env `STALE_PROTECTION_MAX_AGE_SEC` 양 루프 SAME[<=0=off·nan/inf=fail-loud]·shadow 는 ShadowBook 생성자 소유+`age_now_fn` 벽시계[per-call 파라미터 제거=드리프트 표면 해소]·임계는 shadow `snapshot_age_sec` 분포로 보정) |
| **F-3** ✅ | **MAX_POSITIONS 게이트 소실 = 회귀** — `HardBlockCode.MAX_POSITIONS_REACHED` 부재 · `max_positions` 코드 0건·**테스트 0건** · `env/trade.env:55 MAX_POSITIONS=100` = reader 없는 죽은 env. 2026-06-02 적대감사 **must-fix 로 구현됐던 것**을 flow_V2 재설계(2026-07-12)가 미승계(§6 반쪽 이행) | `risk/models.py:13-45` · `risk_engine.py:216-239`(17체크) · 과거 구현 기록 `docs/phases_archive.md:37` | `_chk_max_positions` + `HardBlockCode` 복원 + env 로드 + within-tick `committed_open` 성장 + **회귀 테스트**(테스트가 같이 사라져 아무도 못 잡음). env 값 100 은 신선도 관점 무의미 → 재산정 | ✅ 복원(env `MAX_POSITIONS`·shadow 미러·회귀 테스트 13) |
| **F-4** ✅ | **TTL 90s 자기무력화 루프** — 틱 길이 > 90s 면 매 틱 전 포지션 TTL 미스 → 13N 콜 상각 0 → 틱이 더 길어짐(양성 피드백). N≥2 에서 상시 미스 | `kis_indicator_feed.py:157` | TTL 을 틱 주기와 무관하게(마지막 확정봉 분 경계 기준), 또는 분봉 fetch 를 manage 경로에서 분리(저빈도 스레드) | ✅ **완료(2026-07-17 저녁)** — TTL 만료 = 풀 재페이지가 아니라 **증분 fetch**(`_intraday_bars`: 당일 캐시의 마지막 봉 시각을 `stop_at` 으로 → 대개 1콜·timestamp-dedup 병합 신규 우선·날짜 넘김/캐시 None 은 풀). 콜 수가 틱 길이와 무관해져 루프 절단. code-reviewer 좁은 검수가 **MAJOR 1건**(빈 증분 transient 가 fetched_at 전진 → forming 봉 stale-partial 승격 = C1c 확증 오염) 적발 → 마지막 캐시 봉 재전송 시에만 fetched_at 전진으로 수정·테스트 5종 잠금 |
| **F-5** 🟡(계측 완료·집행 재정의 = 벌크 후) | **예산 회계에 manage-path 누락** — `ObserveScheduler` 예산은 후보 스냅샷만 셈(주석 목표 "~25콜/틱"). `mandatory_watch`(2N)+manage 분봉(13N) 미계상 → N=12 실제 205콜 = 목표의 **8배**. `KIS_CALLS_PER_SEC` proactive cap 이 "감축 후 켠다" 전제로 기본 OFF 인데 감축은커녕 증가 | `order_loop.py:7097-7114` · `rate_limiter.py:26-31` | 예산 단위를 "틱 총 KIS 콜"로 재정의 + manage-path 포함. **KIS 벌크 시세(FHKST11300006·30종목/콜)로 2(N+C) 항 붕괴** | 🟡 **계측 완료(2026-07-18)** — `KisRateLimiter.total_calls`(단조·리텐션 무관) + 틱 전후 차 = `kis_calls_this_tick`/`kis_calls_this_pass` 리포트 필드(양 앱키 합산·F-8 공유로 스캔 스레드 포함 정확). rate_limiter "~121콜/틱" 문서 드리프트 정정(현행 산식 ≈ 1+2(N+C=8)+~N — F-4/F-7 반영). **잔여 = 집행 재정의 본체**: W1 벌크가 2(N+C) 항을 붕괴시킨 뒤 실측(`kis_calls_this_tick` 분포)으로 예산 단위·cap 활성을 재평가(월요일 probe 게이트 — 벌크 前 스케줄러 정교화는 곧 버릴 구조물이라 기각) | S2 |
| **F-6** ✅ | **heartbeat 임계 모순** — `_DEFAULT_THRESHOLD_SEC=180.0  # a healthy loop ticks every 2-5s`. 구조 실측은 N≥5 에서 150~220s → 정상 틱이 오탐 발화 + 진짜 hang 이 오탐에 묻힘. `StaleProtectionParams(ticks=3, data_stale_ticks=12)` 도 틱 단위라 실측 pass 16.4s 기준 선제 flatten ~50s·알림 ~3.3분 | `heartbeat_check.py:43` · `order_loop.py:382-387` | 신선도 SLA 확정 후 틱 단위 → **경과 초** 기준 전환(= 정책 판정·owner) | ✅ **완료(2026-07-18·owner "F-6 진행" 위임)** — ①stale 판정 축 = 경과 초 전면 교체: `unpriced_grace_sec=60.0`(구 ticks=3 x 실측 pass p50 16s ≈ 48s → margin 라운드)·`stale_alert_sec=180.0`(heartbeat 정렬). `blind_since`/`age_stale_since` 에피소드 시각(setdefault/pop/prune 백스톱 전수). env = STALE_PROTECTION_GRACE_SEC/ALERT_SEC(구 TICKS 계열 폐기). ②heartbeat = **진행 심장**(`make_progress_pulse` 30s 스로틀 — 틱 내부 폴/manage 루프가 스탬프) → 긴 정상 틱의 checker 오탐 제거·임계 180s 유지(미탐 없음·데몬 스레드 심장은 hang 감지 훼손이라 기각). safety-auditor 6/6 통과 + latent 1건(prune 백스톱 미커버) 즉시 봉합. **잔여**: shadow ShadowBook stale_ticks 미러 = 아직 틱 축(counterfactual·persist 스키마 결부라 별도 슬라이스 — F-7 파리티 등재) · grace/alert prior 는 shadow 관측으로 보정(원칙 G) |
| **F-7** ✅(체결 모델링 제외) | **shadow-live 신선도 파리티 갭** — 소스·구조는 파리티(동일 `get_snapshot`·둘 다 보유분 예산 밖 강제 폴). 잔여 델타 = 후보 예산 shadow 8 vs live 12 → live 틱이 구조적으로 더 김 + shadow 청산 즉시체결 vs live deferred-fill 1틱 → **shadow 성과가 live 대비 낙관 편향**(= prior 보정 입력 오염, **지금 진행 중인 손해**) | `observe_loop.py:2756,2918-2922` vs `order_loop.py:6780,7110` · `shadow_lifecycle.py:2872-2876` | 예산·interval 단일 env + shadow stale 초 축 | ✅ **완료(2026-07-18)** — ①shadow stale flatten = 초 축(`ShadowBook.unpriced_grace_sec` 60s·`SetupPosition.blind_since` ISO persist 라운드트립·구 파일 graceful·SAME env STALE_PROTECTION_GRACE_SEC) ②후보 폴 예산 = 공통 키 `CANDIDATE_SNAPSHOTS_PER_TICK` 우선·기본 **8 통일**(구 order 12 — 후보 4개 감축 = 틱 ~8콜 절약·스톱 감시는 mandatory_watch 라 무관[검수 확인]) ③`--interval` 기본 2.0 통일. safety-auditor apply-now(발주·kill 무접촉·persist 2지점 배선·미래시각 자기회복 확인). **잔여**: ⓐshadow 즉시체결 vs live deferred-fill 1틱 = 체결 모델링 재설계(별도 슬라이스·[[feedback-two-trading-modes]] 거동 파리티 등재분) ⓑ트레이더 env 파일에 구 모드별 키(ORDER_/OBSERVE_ 접두 예산 키)가 공통 키 없이 단독 설정돼 있으면 파리티 무효 — **owner 1회 확인**(비밀 파일 판독 금지라 코드측 확인 불가) | S3 |
| **F-8** ✅ | **rate limiter 미공유** — 스캔 스레드가 호출마다 `KisRateLimiter()` 신규 생성하나 **같은 `KIS_QUOTE_*` 앱키** 사용. KIS 스로틀은 앱키 단위 → 두 limiter 가 서로의 브레이크를 못 봄 + `kis_calls_in_window` 과소보고 | `kis_quote_feed.py:71,80` vs `rate_limiter.py:3-8` | 앱키당 limiter 단일 인스턴스 공유 | ✅ **완료(2026-07-18)** — `shared_limiter(app_key)` 레지스트리(SHA-256 지문 키·앱키당 1개·cap 충돌 = 최초 승자+warning 으로 env 불일치[KIS_CALLS_PER_SEC vs KIS_QUOTE_CALLS_PER_SEC] 표면화) + `KisRateLimiter` 스레드 안전(락·sleep 은 락 밖·후 재검사 — 구 "single-threaded" 가정은 D1 재설계로 깨졌던 것). 생성 지점 5곳 전수 배선(kis_quote_feed env 정정 포함). safety-auditor PASS(6/6 refuted·발주 경로 = 락 밖 sleep 이라 비블로킹·쿨다운 공유는 KIS 현실 반영 = storm 증폭 제거). 잔여 latent: quote-split 미구성 시 주 키 쿨다운(≤2s)이 보호 SELL acquire 지연 가능 — **주/시세 키 분리(월요일·owner)가 원천 제거**(STATUS 귀속) |
| **F-P** | **prod 콜 지연 미실측** — 위 초 단위 환산의 유일한 미확정 인자. paper 실측 1.5~2.2s/콜([[reference-kis-paper-probe-20260601]] §D)만 존재. **prod ≤0.3s/콜이면 S2 3건 강등** | — | 장중 prod quote 키로 `inquire-price` ×20 순차 probe → p50/p95 | **월요일 개장** |

> **verdict**: self-reviewed, no cross-model. F-1·F-2 는 order-path S1 → **점화 직전 Grok(`grok-4.5`) 교차 예약**(internal_review.md §8). 미소환 상태이므로 `+ cross-model` 표기 금지.

### 6-2. O — 전면 최적화 감사 결과 (2026-07-19 · owner 지시 "최적화할 것 싹 찾아봐" · 스냅샷 = `f56f30a`)

> 감사 = researcher ×4 병렬(dead-code / 계획↔코드 갭 / 데스크 프로세스 매핑 / 꼬임·파리티·위생) +
> **lead 전건 ground-truth 대조**(원칙 A — 아래 근거 file:line 은 전부 lead 직접 재확인).
> **총평**: 뼈대(진입·관리·집행·측정) = 데스크급 두께. 얇은 곳 3 = ①매크로 오버레이(부재) ②자가발전
> 폐회로(측정 산출은 풍부하나 EOD 배선·prior 환류 미연결 = 반자동) ③live 한도 캘리브레이션(고정%).
> 결함 = R3 커밋이 품은 live 파리티 드리프트 S2 + NaN 직렬화 S2. 죽은 코드는 소수(재설계가 잘 청소됨).
> **승인 4건(2026-07-12 C1b·C3 Allocator·C4 3-leg·validate_state)은 전부 구현 완료 확인** — 승인 대기열 실질 공백.
> ⚠️ **착수 규율**: 본 트랙은 /loop 자율 트랙(R-슬라이스)과 같은 working tree 를 쓴다 — **한 번에 한
> writer**(진행 중 슬라이스 커밋 후 삽입)·커밋은 명시 pathspec. 완료 정의(§3-K) = O 전 항목 닫힘 +
> 포인터 항목은 소유 트랙에서 진행 확인(어떤 finding 도 소유 트랙 없이 떠 있지 않음).

| ID | 작업(결함) | 근거 | 닫는 법 | 게이트 |
|---|---|---|---|---|
| **O-1** | **R3 파리티 드리프트 — live 만 `DATA_OBSERVE_DIR` env 무시** (S2·latent). env 오버라이드 시 writer/shadow 는 env 경로·live 는 상수 경로의 **다른 스냅샷**을 읽어 kr_flow 위험감소 강등이 live 에서만 누락(= live 가 shadow 보다 공격적). env 미설정 시 inert 라 테스트 11745 가 못 잡음 | `order_loop.py:678-679`(상수 `Path(_DOD)`) vs writer `surface_export.py:1383`·shadow `observe_loop.py:2994`(`settings.get`) | order 도 `settings.get("DATA_OBSERVE_DIR", ...)` 동형 정합 + **프로덕션 배치 재현 파리티 테스트**(env 오버라이드 실배치 — 소스 문자열 assert 금지·§6-1 교훈) + 동형 잔여 `interpretation_path`(order = `partition.state_dir.parent`[:675] vs observe = `resolve_state_dir(settings)`[:2989]) **등치 가드 테스트** 동반. safety-auditor 좁은 감사(order-path) | ✅ **완료(2026-07-19)** — resolve_observe_dir SSOT 신설·3소비처(writer/shadow/live) 단일 해석·main 명시 주입·같은 클래스 잔존 4곳(candidates_dir·sector_rs·intake·rescue) 일괄 봉합·빈문자 split-brain 해소. safety-auditor 6초점 **apply now(S0/S1/S2=0)** — interp 경로 등치 = partition 구조 추적+3케이스 probe 실증. 테스트: paths 4 + 스레딩 가드 1. **잔여(S3·가드)**: main 리터럴-회귀 시나리오는 심볼 is-가드만 커버 — supervised 관통(env override 실배치로 run_supervised→rt 경로 assert) 테스트는 O-7 공유 로더 이관 시 파리티 메타 테스트에 흡수 |
| **O-2** | **`write_json`/`append_jsonl` NaN 누출** (S2·latent). `allow_nan` 미지정(기본 True) → NaN/Inf 가 무효 JSON 리터럴로 직렬화 → 대시보드 `JSON.parse` throw(write_json 소비처 29파일). 기존 "write_json allow_nan latent 별도 태스크"의 실행체 | `atomic_json.py:80`(write_json)·`:122`(append_jsonl) | 순서 고정: ①공용 sanitize(NaN/Inf→None) 를 write 경계에 → ②`allow_nan=False` 활성(fail-loud). ②를 먼저 켜면 러너 export 크래시 경로. NaN 주입 회귀 테스트 + 대시보드 로드 스모크 | ✅ **완료(2026-07-19)** — 쓰기 경계 재귀 정규화(`_drop_non_finite`) + `allow_nan=False` 백스톱(write_json·append_jsonl 동일). 유한 payload = byte-identical 테스트 잠금. 소비처 상류 수정 0(단일 경계)·11749/0 |
| **O-3** | **유효 레짐 표면 미투영 = 거울 red line 저촉**. 표면은 `composite_regime`(cohort 라벨)·`market_regime` 만 투영 — 봇이 manage 에 실소비하는 `effective_manage_regime` 투영 0건 → 패닉 강등 시 화면 "bull_panic" vs 봇 사고 "sideways" ([[feedback-dashboard-mirror-only-20260719]]) | `surface_export.py:814,848` vs 소비 `order_loop.py:1701`·`observe_loop.py:971` | export 에 effective 값 + 강등 사유(vol/수급 어느 축이 강등했나) 투영 → 대시보드 렌더(표시 전용·재계산 0 = 코어 값 passthrough). export 테스트 + 브라우저 실렌더·콘솔 0 | ✅ **완료(2026-07-19)** — `effective_demote_axes` 조건 SSOT 신설(effective_manage_regime 이 소비 = 어긋날 표면 0)·export `_board` 에 effective+demoted_axes 투영·대시보드 "유효 레짐" 행(강등 사유 축 표기·구 스냅샷 = 행 생략 정직). 전 조합 coherence 테스트+export 분기 3+브라우저 콘솔 0·11751/0. 잔여 = 양성 경로 실렌더(월요일 첫 스캔 provenance 부터 — posture 행과 동일 패턴) |
| **O-4** | **Gen1 잔재 reader**: `ShadowReader` 가 never-written `PAPER_ORDER_LOG`(Gen1 死 로그) 를 소비·인스턴스화 잔존(Gen2 = ShadowPerfReader 가 대체) + `RunMode.PAPER` vestigial(order_loop:7181 실질 미도달 분기) | `dashboard/shadow_reader.py:533`·`app.py:96`·`event_logs.py:29`·`run_mode.py:80` | ShadowReader 의 산 소스 소비 여부 전수 확인 후 죽은 분기·상수 제거. RunMode.PAPER = 제거 또는 데이터파티션 라벨 계약 docstring lock(판정을 본 표에 기록). pytest + 대시보드 스모크 | ✅ **완료(2026-07-19)** — 조사 확대 결과 **event_logs.py 모듈 전체 死 확정**(MissedWinner 계약 포함 — 생산자 0·reject_tracker over-filter 가 역할 대체 완료) → 모듈+테스트째 삭제. shadow_reader ledger 死 체인 절제(24.7k→11.2k자·봉투 v2·UI 소비 0 확인). RunMode.PAPER = **유지 판정**(파티션 방화벽 의미론·기존 docstring 계약 충분). 중복 대시보드 데몬(9102 py3.9 ad-hoc) 정리 완료. 11720/0(死 테스트 31 제거) |
| **O-5** | **사장 모듈 삭제**: ①`kis_minute_feed.py` — 프로덕션 호출 0 + 삭제된 2-프로세스 세계관 docstring 잔재(live 분봉 = kis_minute_records) ②`us_trade/observe/providers/kis_us_screener.py` — us_sector_provider(NASDAQ download API SSOT)가 대체·미참조 ③orphan `__pycache__` 화석(삭제된 paper_broker·external_review 등)·`flow/.DS_Store` | dead-code 전수 스캔(427py × importer 대조) + lead 재확인 | producer→consumer 최종 재확인(원칙 E) 후 **테스트째 삭제** + pyc/.DS_Store 정리(로컬 cruft). pytest 전체 + import smoke 회귀 0. ⚠️ **prior-first 스테이징 자산은 삭제 금지**: loose_entry(AB-0009 슬라이스2)·resample(S3 매트릭스)·cross_validation(오프라인 lib)·frgnmem/short provider(→O-11)·us_trade 러너 3종(U6)·reject_tracker 분석층(→O-9) | ✅ **완료(2026-07-19)** — kis_minute_feed·kis_us_screener 테스트째 삭제(재확인 소비 0)·pyc 화석 전체·flow/ 빈 디렉터리 제거. 11702/0 |
| **O-6** | **중복·위생 봉합**: `_parse_iso` 3중 재구현 · `ZoneInfo("Asia/Seoul")` 리터럴 재선언 3곳(SSOT = `market_session.KST:85`) · `except Exception: pass` 1건 · 후보예산 legacy env 키 3변종(`ORDER_`/`OBSERVE_` 접두·`OBSERVE_CALLS_PER_TICK`) | `surface_export.py:150`·`scenario_queue.py:571`·`scan_orchestrator.py:857` / `scan_profile_resolver.py:16`·`runner.py:49`·`krx_ohlcv_cache.py:40` / `wait_features.py:90` | 공용 헬퍼 통일 + KST import + catch 좁히기. **legacy 키 제거는 owner env 1회 확인 후**(F-7ⓑ 동일 — env 실파일에 구 키 단독 설정 여부는 코드측 판독 금지). pytest + ruff | ✅ **완료(2026-07-19·legacy 키 제외)** — `parse_iso_or_none`(time_utils SSOT·Z/naive-UTC 관대 파서) 신설 → 3중 재구현 흡수(+corrupt naive 비교 TypeError latent 봉합) · KST 리터럴 **9곳** 스윕(§3-K — 감사 예시 3곳보다 컸음·record_cycle.py 는 standalone 유지 판정·MARKET_TIMEZONES 경유 2곳 = 정당 SSOT 인정) · wait_features catch = (TypeError, ValueError) 로 좁힘. 11702/0. **잔여 = legacy 예산 키 제거(owner env 확인 게이트 유지)** |
| **O-7** | **SAME-env 이중 파싱 = 드리프트 공장 폐쇄** (구조·O-1 의 클래스 해결). shadow/live 정책이 order_loop(7,621줄)·observe_loop(3,384줄)에 2벌 — SAME-env 노브를 양 루프가 각자 파싱. `load_watcher_params` 공유 로더만 구조 면역(observe:653·양 루프 호출) | O-1 실사고 + SAME-env 노브 파리티 grep 전수 | SAME 계약 노브 **전수 열거 완료(2026-07-19)**: 양 루프 main 인라인 `settings.get*` 교집합 = **52키**(ManageParams 계열 TP/TRAIL/LOCK/GIVEBACK/PYRAMID/TIME_STOP/STOP_*/MIN_RR/CATALYST/SECTOR_BIAS · SizingParams 3 · Anticipatory 3 · NewsInvalidation 3 · RETEST 4 · 기타 CANDIDATE_SNAPSHOTS/EOD_FLATTEN/TRANCHE_SPLIT/STRATEGY_DISABLED/KOSDAQ_ISCD 등 — 열거 명령 = 두 파일 `settings\.get*\("KEY"` grep 교집합·재현 가능). WATCHER_*/CONVICTION_* 등 기존 공유 로더 경유분은 이미 면역(교집합 밖 확인). 이관 = params 소유 모듈에 `load_*_params(settings)` 신설(ManageParams→trade/manage/models.py 등)·양 main 은 호출만 → **완료 정의 = 교집합 재계산 시 잔존 0** + 파리티 메타 테스트. 파일 분할 대리팩터 비채택. safety-auditor | 🟡 **1단계 완료(2026-07-19)** — ①5그룹 공유 로더 이관(sizing 7키·ladder 3·anticipatory 3·news_invalidation 2·retest 5 = RetestKnobs 신설) ②**래칫 테스트**(test_env_parity.py — 멀티라인 대응 regex[구 열거는 과소집계]·잔존 53키 동결 집합 + 식 동일성 불변식 + STALE 2키 동결 쌍[F-7 잔여 영역·값 동치 확인]). 새 이중 파싱 = 즉시 red·값 드리프트 = 즉시 red. **2단계 완료(2026-07-19)**: ManageParams 28키 → `load_manage_params`(models.py) 이관 — RISK_CUT_* 3노브는 의도 제외(live risk_cut_done 영속 미배선·§3-J — shadow 만 replace 오버레이). safety-auditor 5초점 **apply now(S0/S1/S2=0)** — 필드 등가 28/28 정적+런타임 probe 이중 증명·replace() 의 __post_init__ 재검증 실증(검증 우회 반증). KNOWN_DUAL 53→**25**. 구 소스-문자열 배선 테스트 → 로더 기능 검증으로 교체. **잔여 = 3단계(저우선)**: RiskParams 미러(~9)·REAP(2)·STALE(2·동결 쌍)·부트 싱글들 — 식 동일성 불변식이 값 드리프트는 이미 차단 중이라 잔존해도 안전. 11708/0 |
| **O-8** | **경계 테스트 사각 2곳**: 스캔 루트 = trade/+surface/discord 만 — `dashboard/`(실위반 0 확인·가드만 부재)·`surface/telegram`(`notifier.py:34` TYPE_CHECKING 하 infra.runtime import = 런타임 무해·문자적 굴절) | `test_process_boundary.py` 실측 + 수동 grep 전수 | 스캔 루트에 dashboard/·surface/telegram 추가 + AST 가 `TYPE_CHECKING` 블록 제외 처리(오탐 방지). red→green 확인 | ✅ **완료(2026-07-19)** — 가드 4불변식으로 확장(+dashboard ↛ order-path·telegram sink 런타임 ↛ order-path). TYPE_CHECKING 제외 로직 자체의 자기 검증 테스트(notifier 픽스처 실재+제외 확인) + vacuous 가드 확장. 6/6 |
| **O-9** | **측정 분석층 EOD 미배선** (자가발전 얇음의 실체 절반). reject_tracker cohort 3종(breadth/flow/sector)+`tag_edge_report`+`improvement_loop`+`learn/measurement/thesis_cohort` = 전부 test-only — 어느 EOD 러너도 미import(run_eod_cohort 는 별개 exit_attribution 사용) | dead-code 스캔 + 러너 import 대조 | 기존 EOD 러너(run_eod_cohort 우선) **확장 배선**(신규 파일 최후) → 오프라인 실데이터 1회 산출 확인 + launchd 경로 확인 + pytest | ✅ **완료(2026-07-19)** — 배선점 = **run_eod_verdict**(같은 pairs 소비라 cohort 러너보다 정합): tag_verdict CLI 에 `--edge-out` 확장(`build_edge_analysis` — tag/flow/sector/breadth cohort + 가설 그리드 일괄·섹션별 fail-soft error 표면화·추가 KRX 콜 0) + 러너가 룩백 30파일로 일일 자동 산출(`KR_tag_verdict_<date>` = 대시보드 기존 규약 자동 공급 + `KR_edge_<date>` 신설). **실데이터 관통 확증**: 07-17 기준 pairs 528·16일·tag_edges 87행·hypotheses 그리드 4 config(significant 0 = 소표본 정직) + flow 4태그 "provider unwired" 정직 경고(→O-11 확증). 신규 파일 0·신규 테스트 3. **잔여**: thesis_cohort 는 입력이 다름(ThesisRecord) → run_eod_cohort 확장 후속(별도 소슬라이스) |
| **O-10** | **shadow→prior 환류 정식화** (자가발전 얇음의 나머지 절반). 자동 반영 = `dynamic_threshold`→rvol_band 1곳뿐 — 나머지 prior(w_sector·velocity·grace/alert·chase ATR 등)는 전부 "평일 관측 후 수동" | `dynamic_threshold` 소비처 grep(rvol_band.py:34 유일) | O-9 산출(cohort/edge/calibration)을 /loop 사이클이 주기 소비해 prior 조정을 표준 절차화 — shadow prior 조정 = 자유(원칙 G)·**정책급(사이징·리스크)은 §7-8⑤ 오프라인 검증 선행**. **설계 확정(2026-07-19 — 별도 문서 없이 이 행이 SSOT)**: ①입력 = `KR_edge_<date>.json`(일일 자동·O-9) + calibration_report ②주기 = 주 1회 /loop 사이클(월요일 EOD 후)이 최근 5~10일 edge 스위트를 읽어 ⓐsignificant 태그(BHY q≤0.10 + 방향 일관) → 해당 prior env 노브 조정 제안 ⓑhypotheses 그리드 → backtest_overfitting_runner(DSR/PBO) 오프라인 검증 ③집행 = shadow prior(w_*·cap·severity 류) = /loop 자율 조정 + 커밋 로그·**정책급(사이징·리스크·진입 게이트) = owner 승인 게이트** ④기록 = STATUS 커서 + 조정 근거(리포트 파일명·수치) 커밋 메시지 의무 | O-9 ✅ → 산출 1주 축적(첫 실행 = 다음 주 월요일 EOD 후) |
| **O-11** | **수급 provider 미배선**: foreign_member_trend·short_interest **신호는 랭킹 실소비 중**인데 데이터 공급원(`kis_frgnmem_provider`·`krx_short_interest`)이 live_providers 미배선 = 신호 로직만 라이브·실데이터 0 | provider "NOT WIRED" grep + enrich/flow→ranker 소비 확인 | live_providers 배선(fail-soft·None=inert) + **추가 콜 예산 확인(F-5 결부)**. 평일 실응답 확인 후 완료 | 평일 |
| **O-12** | **매크로 오버레이 1차** — 데스크 12단계 중 유일 전면 부재 축. BOK/환율/금리 = probe 스크립트만(신호·게이트·브리핑 소비 0) | `scripts/probe_bok.py` 외 소비 0 grep | §7-8① 이중트랙 자료조사 → prior-first 설계(소비처 = 데스크 브리핑 우선·레짐 결합 여부는 owner 판단) → 슬라이스. FRED 캘린더는 별도(아래 포인터) | 설계 후 owner 1회 |
| **O-13** | **문서 stale 정정** (코드가 문서보다 앞서감): AB-0008/0009 status "backlog"(실제 배선 완료)·touched_paths 사장 경로(v3_trader/·engine/)·memory "Allocator 호출 0"·STATUS "승인됨 4건 구현 대기"(실제 전부 완료)·CLAUDE §1 미러 지연 | 판정표(C1b·C3·C4·validate_state 전부 DONE + `allocator_cap_for_entry` 4곳 실호출) | AB status/경로 현행화(validate_state·manifest 절차 준수) + memory 정정 + STATUS 승인란 완료 표기 + `sync_claude_cursor.py`(`--check` 통과) + module_map 삭제 반영 | ✅ **완료(2026-07-19)** — AB-0008/0009 = done(종결 재동기화 + JOURNAL RECORD 2건·approval/attestation 게이트 정식 통과)·touched_paths/evidence_links 현행화·STATUS 승인란 4건 완료 표기·backlog 표 재생성·module_map 死 행 4개 제거·미러 `--check` 일치. "Allocator 호출 0" stale 판정 확정 기록 |

**포인터(기존 귀속 유지 — §7-3 이원화 금지)**: 발주 TR_ID(`TTTC0802U` 잔존 lead 확정·`TTTC0012U`/`EXCG_ID_DVSN_CD` 0건 — §6 점화 probe 행) · E1 인과 서사/E2 deny 표면 투영(plan_desk_report §5) · ~~R4·R5~~ ✅ 완주(`f09c5dc`·`d4fd6e0` — /loop 종료) · ~~FRED 캘린더~~ ✅ 배선(R5·키 존재 owner 확인·기능 검증 = 월요일 자연 fetch) · KR 실적 캘린더 = ✅ **L3+L4 구현**(2026-07-19 — DART 패턴 역산+법정기한·이벤트 채널 합류. L1 KIND probe·L2 본문 파싱 = §3-1 잔여) · FHPUP02140000 섹터 자금이동(월요일 장중 probe) · shadow deferred-fill(§6-1 F-7ⓐ) · live 한도 등급화(R1 shadow 분포 축적 후) · US 실적 캘린더 신호화(us_flow 트랙) · 실시간 미시구조·청산 거버너(AB-0002/0003).
**조치불요 판정(감사서 기각)**: posture 표시 전용(설계 의도·정직 라벨) · ATR(`wilder_atr` 단일 SSOT)·KIS 파싱 중복 의혹(엔드포인트별 상이 = 중복 아님) · 레짐 3함수(cohort 라벨/표시/실결정 용도 분리 정당 — 단 표시-실결정 불일치는 O-3 이 봉합) · print 15건(CLI 리포트 도구 한정) · TODO/FIXME 실질 0건 · exit_forecast(폐기 잔재 아님 — 좁게 gated 된 reverse_signal + 불타기 conviction 으로 재타깃 완료·LIVE).

> **verdict**: self-reviewed, no cross-model — findings 전건 lead 직접 재확인(grep/Read). O-1 은 order-path → 수정 시 safety-auditor 필수 + 점화 전 Grok 교차 대상에 가산.

### 6-3. 월요일(2026-07-21) 개장 체크리스트 (owner 지시 2026-07-19 "월요일 할 사항 정확히 명시")

> **완료분 명시**: O-트랙 즉시 실행분 O-1~O-9·O-13 + KR-EC = 전부 ✅(§6-2 표 각 행에 커밋 해시와
> 함께 박제·최종 `9a04772`·11721/0·봇 PID 37144 재기동 반영). 승인 4건(C1b·C3·C4·validate_state)도
> ✅ 구현 완료(§6-2 감사 확인·AB-0008/0009 JOURNAL 종결). **아래 = 열린 것만**(중복 등재 없음 —
> 각 항목의 상세는 귀속 § 링크가 SSOT).

**A. 관측 — 주말 배포분 첫 실장중 검증 (코드 0·확인만)**
| # | 항목 | 확인 방법 | 귀속 |
|---|---|---|---|
| A1 | LLM 소비 3채널(D-1 severity→catalyst·D-2 ADD veto·D-3 아침 섹터 chase 강등) 첫 실발화 | 러너 로그 + shadow 기록(발화 카운트·byte-identical 폴백 아님 확인) | plan_desk_report §2 |
| A2 | R-트랙 실장중: R2 chase ATR 밴드·R3 kr_flow 유효레짐 강등·R4 비-BREAKOUT 감쇠·R5 이벤트일 보류 | manage/entry 로그의 유효레짐·eff_cap 실값 | §4 R표 |
| A3 | situational A~D: sector_bias·chase 강등 flip 빈도·velocity catalyst cohort(07-18 필터 후 분포 기준)·forecast trace 칩 실데이터 | shadow 기록 + 대시보드 | plan_situational_context §5·§7 |
| A4 | **유효 레짐(O-3)+국면(posture) 행 양성 실렌더** — 첫 스캔 provenance 부터 | 대시보드 "오늘의 판" 두 행 표시 | §6-2 O-3 |
| A5 | **14b 해석**: 실생성 지연(900s 예산 내)·메모리 압력·틱 지연 영향 | 해석 리포트 model 라벨+생성 시각 · `kis_calls_this_tick`·heartbeat 오탐 0 | 건의사항 2 |
| A6 | **FRED econ_calendar 실적재**(월요일 아침 자연 fetch가 진짜 키 검증) | 대시보드 미 지표 칩 ≥1 — 미적재 시 건의사항 재등재 | §3 |
| A7 | **kr_earnings 첫 장중**: soon 채널 발화 여부·추정일 관측 시작 | 불타기 보류 로그 + 캘린더 칩 | §3-1 |
| A8 | 신선도 계측 분포(snapshot_age·grace/alert 오탐) — F-2/F-6 임계 prior 보정 원천 | shadow `snapshot_age_sec` 분포 | §6-1 |

**B. probe·작업 — 장중에만 가능한 측정/구현**
| # | 항목 | 내용 | 귀속 |
|---|---|---|---|
| B-P | **F-P prod 콜지연 probe** | 장중 prod quote 키 `inquire-price` ×20 순차 → p50/p95 (**≤0.3s/콜이면 §6-1 S2 3건 강등** — 유일 미확정 인자) | §6-1 F-P |
| B-W1 | **W1 KIS 벌크 시세 probe→도입**(FHKST11300006·30종목/콜) → **F-5 집행 재정의**(벌크로 2(N+C) 항 붕괴 후 `kis_calls_this_tick` 실측 분포로 예산 단위·cap 활성 재평가 — 벌크 前 스케줄러 정교화는 기각) | §6-1 F-5 |
| B-F | FHPUP02140000 섹터 자금이동 장중 1콜 probe (실시간 섹터 승격 W1 의 전제) | plan_situational_context §7 |
| B-B2 | B2 LIMIT_UP·DAY_SCALP 장중 완성(체결강도·OBI·분봉 — 평일 KIS probe 게이트) | §7-1 B2 |
| B-O11 | O-11 수급 provider 배선(frgnmem·short — 신호는 랭킹 실소비 중·공급원만 미연결. KIS/KRX 실응답 확인 후·콜 예산 = F-5 결부) | §6-2 O-11 |

**C. owner 액션 (봇이 대신 못 하는 것)**
| # | 항목 | 이유 |
|---|---|---|
| C1 | **주/시세 앱키 분리**(신규 실전 앱키 발급·trade.env 배선) | F-8 latent(주 키 쿨다운 공유) 원천 제거·신규 앱키 3일 유예 있으니 조기 발급 유리 |
| C2 | **legacy 예산 키 단독 설정 여부 env 1회 확인**(`ORDER_/OBSERVE_CANDIDATE_SNAPSHOTS_PER_TICK`·`OBSERVE_CALLS_PER_TICK` 이 공통 키 없이 단독 설정돼 있으면 파리티 무효) — 확인해 주시면 코드에서 legacy 키 제거(O-6 잔여 닫힘) | env 비밀 파일 = 봇 판독 금지 |

**D. EOD(월요일 장 마감 후)**
| # | 항목 | 확인 |
|---|---|---|
| D1 | O-9 스케줄 첫 실가동: `KR_eod/tag_verdict/edge_2026-07-21.json` 3종 자동 산출 | verdict_reports 파일 + 대시보드 태그 패널 |
| D2 | O-10 첫 prior 환류는 **내주 월요일**(edge 산출 1주 축적 게이트) — 이번 주는 산출 확인만 | §6-2 O-10 |

---

## 7. 흡수한 구 BACKLOG · 잔여 위험 (한곳)

### 7-1. 열린 슬라이스 (구 BACKLOG 표)

| # | 항목 | Phase | 게이트 |
|---|---|---|---|
| B2 | LIMIT_UP·DAY_SCALP intraday | A | 평일 probe |
| B3-집행 | 종가배팅 집행 | E | 평일 probe |
| C1c | RETEST 2-phase | E | 설계·order-path |
| C1-3축 | 라벨↔playbook 상류 정합 | S5 | 설계 |
| C4a | 3-leg | ✅ 구현 · 잔여 점화 | L |

### 7-2. 잔여 위험 (해소 메커니즘 유지)

| 위험 | 닫는 법 | Phase |
|---|---|---|
| C1b 분포·net-R 미관측 | shadow intent 계수 | E/M |
| C2 crash-window 앵커 | OpenBuyIntent | L |
| risk_cut_done 미영속 | store 필드 | P/L |
| C3 ADV·throttle 실효 | producer + shadow | A/L |
| B1 trendline prior | forward 보정 | A |
| theme day-cluster | CMH · probation | A |
| 랭킹 3-rating 상관 · flow binary | shadow de-dup | A |
| C4a weights/leg3 3건 | 관측 후 판정 | L |
| KR AST 경계 홀 | US 가드 이식 | infra |
| self-reviewed no cross-model | 점화 시 Grok | L |
| **신선도 F-1~F-8 · F-P** (스톱 지연·나이 미검사·N캡 회귀) | **§6-1 F 표** — F-1/F-2/F-3 = 점화 차단 | **L** |
| **최적화 감사 O-1~O-13** (live 파리티 S2·NaN S2·거울·측정 폐회로·수급 provider) | **§6-2 O 표** — O-1/O-2 = 최우선·O-1 은 점화 전 Grok 가산 | 횡단 |

### 7-3. 상세 plan 파일 역할 (이원화 방지)

| 파일 | 이후 역할 |
|---|---|
| **PLAN.md (이 파일)** | 순서·게이트·완료정의 **유일 작업 큐** |
| **FLOW_MAP.md** | 흐름 + 시나리오 완전성 |
| **BACKLOG.md** | 이 파일 §7 포인터(중복 본문 축소) |
| manage/plan.md | 관리 21결정·I6·resim **설계 본문** |
| strategy/plan_stop_placement.md | 스탑 TF **설계 본문** |
| entry/design_C1.md | C1a/b **설계 본문** |
| aibrain STATUS | 세션 커서(작업 큐 아님) |

---

## 8. 권장 착수 시퀀스 (2026-07-19 밤 — O-트랙 완주 반영·현행)

```
✅ 완주(2026-07-19 /loop — §6-2 표에 커밋 해시 박제)
  O-1~O-6·O-13  결함 봉합·청소·문서 (파리티 S2·NaN·거울·Gen1/사장 절제·중복·AB 종결)
  O-7 1~2단계   SAME-env 공유 로더 48키 이관 + 파리티 래칫(잔존 25키 = 식 동일성 잠금)
  O-8·O-9      경계 가드 4불변식 · 측정 분석층 EOD 일일 자동화
  KR-EC L3+L4  국장 실적 캘린더(패턴 역산·첫 실배치 58행) — L1/L2 = §3-1 잔여
  (R2~R5·D-1~D-3·승인 4건 C1b/C3/C4/validate_state 도 전부 ✅ — 봇 PID 37144 반영)

월요일(2026-07-21) = **§6-3 체크리스트가 SSOT** (관측 A1~A8 · probe B-P/B-W1/B-F/B-B2/B-O11 ·
  owner C1~C2 · EOD D1~D2)

그 뒤 게이트 순
  O-10 첫 prior 환류 (내주 월 EOD — edge 1주 축적)
  O-12 매크로 오버레이 1차 (설계 후 owner 1회) · KR-EC L1 KIND probe·L2 본문 파싱
  O-7 3단계(저우선) · thesis_cohort 소슬라이스 · E1 인과 서사·E2 deny 투영(plan_desk_report §5)

점화
  L 전부 + TR_ID 현행화 확인(TTTC0012U·EXCG_ID_DVSN_CD) + Grok (O-1 가산)
```

---

## 9. 슬라이스 완료 보고 템플릿

```
□ 변경 파일 + 핵심 함수
□ FLOW_MAP G# / PLAN ID 닫힘 여부
□ pytest · ruff
□ shared/candidates 무변경(또는 tmp_path)
□ boot guard 영향 여부
□ 다음 PLAN ID
□ verdict: self-reviewed, no cross-model (점화 시 + Grok)
```

---

## 10. 한 줄 상태 (2026-07-14)

**파이프라인은 돌고, 시나리오 뼈대는 PARTIAL, SCREENER는 라벨-only, 진입 전 추격 캡은 미소비, manage 동적 0, 학습 환류 0.**  
다음 가치 = **S1 스탑 정합 + E2 do_not_chase + M-harness** — 스캔 알파 확장·manage 21결정 전면은 그 뒤.
