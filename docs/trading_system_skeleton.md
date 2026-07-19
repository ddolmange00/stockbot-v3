# STOCKBOT V3 매매 시스템 통합 뼈대 설계 (skeleton)

> **SUPERSEDED / 역사 참고자료.** 본문은 2026-06 당시 삭제된 `engine/`, `v3_trader/` 구조를
> 전제로 하므로 현재 코드 설명이나 작업 지시로 사용하지 않는다. 현행 아키텍처 규칙은
> [`.claude/rules/architecture.md`](../.claude/rules/architecture.md), 제품 계획은
> [`PHASES.md`](../PHASES.md)와 [`flow_V2/PLAN.md`](../flow_V2/PLAN.md)를 따른다.
>
> 작성: 2026-06-19
> 당시 지위: 통합 뼈대 설계.
> 방법: 4 관점 제안(P1 퀀트-아키텍처·P2 KR트레이더·P3 안전-주문경로·P4 측정-과적합) + 2 적대 비평을 종합. 비평이 제기한 충돌은 §0.3에서 명시 해소(채택 안 + 1줄 근거). 코드 사실은 `module_coupling_map.md` + 이번 턴 직접 grep(원칙 A) 기준.

---

## 0. 설계 원칙·전제

### 0.1 불변 전제 (대표님 확정 결정 A–D — 재논의 금지)

- **A. NXT = 시세 read-only 측정만.** 거래 X. 기준가·상한가·시나리오 클램프·세션 정의 전부 **KRX 종가 기준**. NXT 시세는 측정 cohort 축으로만(가치 미입증 → family={} dangling, R4/R1 venue 비대칭 마스킹 필요).
- **B. 보유기간 = DAY / SWING 2종만.** POSITION 없음. spine §8-1 결정 확정.
- **C. 역할분담 = 4-job.** EOD precompute / pre-open delta+invalidation / intraday trigger+execution / close-review attribution. 시나리오 레벨 = **EOD carry + 장전 invalidation**.
- **D. Allocator = Risk 앞 별도 cross-candidate 자본배분 층.** 파이프라인 = `ranking → Allocator → Risk → Execution`. Risk는 차단/축소 전담(배분 안 함).

### 0.2 V3 불변 원칙 (모든 섹션에 우선)

- **원칙 G (prior-first, 2026-07-02 개정 — measure-first 폐기):** 새 신호/축의 가중은 자료조사 기반 **이론 prior**로 시작하고 shadow 매매 성과(forward: DSR/PBO/purged-CPCV/≥2 disjoint cohort/net-of-cost/day-cluster)로 **조정**한다. 손추측(무근거) 가중 금지는 유지. 이 문서의 임계값·계수·lookback 범위는 prior(출발점)다.
- **프로세스 경계:** `v3_trader ↛ v3_discord` import = 0건(`test_process_boundary.py` AST+텍스트 2벡터 강제, coupling_map §0 검증). trader는 `shared/candidates`만 glob, thesis store 미접근. **절대 보존.**
- **order-path 안전 무약화:** `env!='paper'` 방화벽 3중(OrderGateError/KisConfigError/CONFIRM)·합성스톱·kill·UNKNOWN을 flat/held 추정 금지·working BUY 중 보호 SELL defer·외부 보유 ↔ bot-owned 분리. 절대 약화 금지.
- **동작불변 우선:** 리팩토링은 랭킹/측정/주문 동작 변경 없이 구조만. scanner-side(T1–T5)는 byte-동작불변 가능. order-path(T6–T9)는 골든 시퀀스 핀 + 모델-독립 교차 + attended.
- **dangling 삭제 금지:** 봇 off라 측정 substrate 미생산 — dangling runner는 설계가 승격 게이트로 요구. 데이터 대기지 쓰레기 아님(직전 세션 사고, memory `project-refactor-recovery`).

### 0.3 비평이 적발한 충돌 해소 (채택 안 + 근거 1줄)

> 두 적대 비평은 4 제안의 **공통 맹점**(같은 Claude 계열이 같은 추정을 반복)을 적발했다. 이번 턴 직접 grep으로 재검증 후 아래대로 확정한다. **이 절이 4 제안 간 모든 분기의 최종 판정이다.**

| # | 충돌/오류 | 판정 | 근거(직접 grep) |
|---|---|---|---|
| **C0-1** | P1 `snapshot.is_continuous_session` 필드 신설 | **기각(원칙 A 위반)**. 그 필드는 존재하지 않음. 다만 `common/utils/time_utils.py:54 is_kr_continuous_session(dt)`가 이미 있고 **order_loop이 이미 소비**(`order_loop.py:2362 session_open = is_kr_continuous_session(effective_now)`). → 진입 세션 게이트는 **이미 부분 존재**. 갭은 VI/단일가 하위상태지 "신설"이 아님 | grep: 필드 0건, 함수·소비 실재 |
| **C0-2** | 4 제안 공통 "EOD precompute job 부재→신설" | **"신설"을 "확장"으로 재정의**. 평일 **16:10 KST EOD 측정 배치가 이미 존재**(`scripts/launchd/com.stockbot.v3.discord.scan.measurement.plist` + `scan_runner.py:359 execute_measurement_scan`, `scan_mode="CLOSE"`). 갭 = 이 배치가 **측정-전용**이고 **carry-seed 생성·thesis 전이·pre-open delta 체인이 그 위에 없음** | ls plist + grep scan_runner |
| **C0-3** | 4 제안 공통 "Candidate에 trade_id 외래키 신규 배선" | **trade_id 발급조차 만들지 않음**. SUBMITTED 이후 진실은 **이미** `position_store`/`open_buys`/`sidecar`/OSM 소유(candidate file은 진입 후 상태 미보유, coupling_map §2.3). Candidate↛Trade 분리는 **신규 order-path 코드가 아니라 spine §6.1 derived-view-only**로 닫는다(비평 1 A-1 채택) | coupling_map §2.3 |
| **C0-4** | READY owner = scanner label(파일 영속) vs derived-only | **derived-only 채택**(P2 근접·P4 정합, P1/P3 정정). READY를 파일에 쓰면 두 번째 권위원 생성→drift. spine §S1대로 단일 reducer(observe_loop)가 SSOT | spine §S1/§6.1 |
| **C0-5** | "pre-trade 15c3-5를 단일 게이트 함수로 응집" | **계약(checklist)으로 명문화, 구현은 분산 유지 + 드리프트 가드**(비평 1 A-3 채택). 단일 함수 응집은 분산 fail-safe(kill_switch·gross·decider stop 독립성)를 단일 실패점으로 붕괴 | memory kill_switch/gross fail-safe 독립 |
| **C0-6** | Allocator를 `_evaluate_and_submit_entry`(T8) 인라인 seam에 통합(P1/P2) vs 사이징 앞 read-only 격리(P3/P4) | **P3/P4 채택(격리)**. T7/T8 분해에 묶으면 Allocator 도입이 최고위험 슬라이스가 되어 동작불변 위반. Allocator = ranking↔risk 사이 **read-only cap-dict 생산자**, T7 분해와 분리 | coupling_map §6 |
| **C0-7** | DAY/SWING 진입 임계 즉시 차등(P1/P2/P3) vs cohort+안전분기만(P4) | **P4 채택**. trigger freshness/chase cap 차등은 측정 전 행동 차등=원칙 G 위반. DAY/SWING은 **carry 정책·관리 정책(time-stop)·cohort 축**에만 즉시 적용 | 원칙 G |
| **C0-8** | FIX "CumQty/LeavesQty 분리 신설" | **재명명 기각, 보강은 cancel/replace non-terminal만**. 분리는 이미 구현(C3 S6b `_build_position_on_fill`/working-BUY 게이팅). 신규 갭 = `CANCEL_PENDING`/`REPLACE_PENDING` non-terminal·cancel-reject (L3 probe 게이트 뒤) | memory C3 S6b |
| **C0-9** | manifest 6필드·triple-barrier·NXT venue 필드를 지금 모든 산출물에 강제 | **EOD job 산출물/runner 배선 시점으로 연기**(비평 1 C-1/C-2 채택). 봇 off·소비자 dangling 단계의 과축조 회피. 기존 candidate/reject에 소급 강제 금지(측정 누적 호환 깨짐) | coupling_map §4.2/§5 |
| **C0-10** | order_tick 분해 순서 = scanner-side 다음 | **SHADOW_RECORD 실데이터 누적 다음으로 보강**(비평 1 B-3 채택). 봇 off라 골든 입력이 합성→증명력 약함. 실 order_tick 시퀀스 며칠 기록 후 분해 | CLAUDE.md "봇 off" |

> **공통 정직 표기:** C0-1/C0-2/C0-3/C0-8은 4 제안 전원이 공유한 추정 오류였다. 이 문서의 비용·우선순위는 "신설"이 아니라 "기존 확장"으로 재산정됐다. order-path 핵심 불변식은 Codex/gemini 모델-독립 교차로 재검 권장(Claude 맹점).

### 0.4 Codex 모델-독립 적대검수 반영 (2026-06-19, GPT-5.5 xhigh, read-only)

> SOP 최종검수. CRITICAL 0. MAJOR 5 + MINOR 1 전건 **메인이 직접 grep 재검증 후 채택**(원칙 A 2단계). 이 절이 아래 섹션 본문보다 우선하는 amendment다.

| # | 검수 지적 | 판정 | 근거(메인 grep) | 반영 |
|---|---|---|---|---|
| **CX-1** | 스켈레톤 lifecycle `READY`가 기존 파일 필드 `thesis_state=READY`(W2 성숙도)와 네임스페이스 충돌 → 이중 SSOT 오해 | **채택** | `candidate_schema.py:275 thesis_state(WATCHING\|READY\|RETIRED)` 파일 기록·trader 미소비 | 새 reducer 상태명 = **`runtime_candidate_state`**(파일 `thesis_state`와 분리). thesis_state=scanner-private W2 provenance로 문서화. 회귀 테스트: trader가 thesis_state를 진입권한으로 안 씀(§2.1·§7.2) |
| **CX-2 (최고위험)** | `order_tick` phase 추출이 **calendar/holiday blocking read를 protective SELL 앞으로** 재배치하면 합성스톱 지연 | **채택** | `module_map.md:75`("session_open 휴장차단=섹션 F[protect] **뒤** 배치=Codex HIGH")·`order_loop.py:2819` 안전주석 | §4.1 phase 계약 = `sync_minimal(balance/reconcile) → protect → assess → entry_pre_gate(calendar) → entry`. **어떤 blocking read도 protect 앞 금지** golden-order 테스트(§4.1) |
| **CX-3** | Allocator gross/cash SSOT는 현 코드만으론 불가(gross=order_loop private `:1855`, `ord_psbl_cash` 미배선) → Risk와 드리프트 | **채택** | `order_loop.py:1855`(private gross)·`order_records.py:142`(ord_psbl_cash 미배선) | **선결 슬라이스 = `capital_accounting` 순수 모듈 추출**(Risk·Allocator·report 공유) → Allocator는 그 위에서. buying-power cap은 ord_psbl_cash probe 전까지 SHADOW-only(§4.1·§9) |
| **CX-4** | carry+delta manifest 게이트가 consumption보다 늦으면 stale carry가 order-path 진입(`CandidateReloader`는 mtime/size만) | **채택** | `observe_loop.py:1094/1131`(signature reload)·`order_loop.py:3213` | §9에서 **manifest 검증을 carry consumption보다 앞당김** — EOD/pre-open 산출물이 order-loop 후보경로에 들어가는 **첫 슬라이스**에서 loader/reloader가 manifest mismatch fail-closed(§1.2 S-A를 Phase 2 내 재배치) |
| **CX-5** | 측정-우선 방화벽이 `family_scores={}`만으론 부족 — vote의 `activation_required`·`risk_flags`·`allowed_playbooks`·trader-소비 `key_levels`가 order-path에 직접 영향 | **채택(중요)** | `activation_engine.py:52,66`(activation_required=HARD block)·`risk_engine.py:423`(risk_flags 소비)·`candidate_ranker.py:89,172` | PromotionGate/REFERENCE_ON 방화벽이 **family_scores뿐 아니라 allowed_playbooks·activation_required·risk_flags·trader-key_levels까지 strip/forbid**(기존 production 엔진=명시 allowlist). S-E2 테스트 확장(§5) |
| **CX-6** | C0-8 cancel/replace "OSM 신설" 과장 — OSM에 `PENDING_CANCEL`/`PENDING_REPLACE`/reject 이미 존재 | **채택(MINOR)** | `order_state_machine.py:50,123`·`order_sidecar.py:7` | 문서 용어를 실제 상태명으로. L3 목표 = "OSM 신설"이 아니라 **live consumer/reaper wiring + KIS paper visibility probe**(§4.1·§4.4) |

**검수가 확인한 건전 섹션(SOUND)**: C0-3 후보파일 post-entry state 0(`candidate_schema.py:229,380`)·프로세스 경계 가드(`test_process_boundary.py:49`)·`derive_scenario` 실재 trade-inert(`thesis_classifier.py:248`)·`overhead_supply` scalar zone_strength decomposition 대상(`overhead_supply.py:85`)·15c3-5 분산+드리프트가드 방향.

**Phase 0 착수 가능(조건부)**: U0·S-E1는 안전. **S-B1은 `runtime_candidate_state` 네임스페이스 분리 선행**(CX-1). **S-E2는 trader-authority 필드 차단까지 검증**(CX-5). 최고위험=order_tick 분해(CX-2)는 Phase 3·SHADOW 데이터 후·attended 유지.

---

## 1. S-A 시간대 아키텍처 (4-job + manifest + carry/delta)

### 1.1 핵심 구조

4-job. **주문권은 intraday job 단독 소유**(P3 안전 핵심). EOD/pre-open/close job은 order-path 무접촉(KisOrderClient 생성 경로 구조적 부재 — 방화벽의 시간축 확장).

| job | 트리거(KRX) | 책임 | 산출 | 주문권 | 멱등키 |
|---|---|---|---|---|---|
| **EOD_PRECOMPUTE** | 마감 후(현 16:10 배치 **확장**) | heavy: 완료 일봉 유니버스·팩터·랭킹·watch seed·scenario level·thesis 전이 | `candidates/<D+1>.seed` + thesis_store + scenario carry | 없음 | `(asof_session=D, code_sha)` |
| **PRE_OPEN_DELTA** | 08:00–08:50 | light: 갭·오버나이트 뉴스·정지/관리·장전호가가 carry seed를 **무효화했나만**(재계산 아님) | carry seed + invalidation delta patch | 없음 | `(trading_session=D+1, base_precompute_id)` |
| **INTRADAY** | 09:00:30–15:20, tick cadence | 트리거 모니터·activation·risk·execution·top/rising capped refresh | order decisions·observation_history | **단독** | tick mono(재진입 무손상) |
| **CLOSE_REVIEW** | 마감 후(EOD 직전, 분리) | attribution: 놓침·thesis 전이·miss/fill 측정(**생성 아님**=selection bias 차단) | tag/cohort evidence·tomorrow seed 트리거 | 없음 | `(asof_session=D)` |

체인: `EOD(D) → seed(D+1) → PRE_OPEN(D+1) delta → INTRADAY(D+1) → CLOSE(D+1) → EOD(D+1)`.

**Manifest(PIT, EOD job부터 — C0-9):** 산출물 헤더 `asof_session · cutoff_ts · source_snapshot · code_sha · selection_policy · scan_profile · base_artifact_id`. R2 3축(event_time/availability_time/decision_time) 강제. late data는 덮어쓰지 말고 `revision_n+1` append. **소급 강제 금지**(기존 candidate/reject 포맷 불변).

**Carry+delta 불변식:** `pre_open(D+1) = EOD_carry(D) ⊕ invalidation_delta`. 같은 완료봉이면 EOD와 pre-open의 시나리오 레벨이 **byte-동일**(다르면 revision 아닌 버그/누수 신호 = look-ahead 탐지기, P4). pre-open은 carry 재산출 금지, 무효화만. 무효화 재사용 = `evaluate_candidate_invalidation`(S2-b 기존).

**단일가/VI 진입배제(C0-1 — 부분 존재):** order_loop은 이미 `is_kr_continuous_session(effective_now)`로 연속세션을 게이팅한다. 보강 갭:
- (a) 08:30–09:00·15:20–15:30·NXT 애프터 단일가 = `is_kr_continuous_session=False`로 이미 배제(요일/시각 기반).
- (b) **VI 2분 단일가**는 시각 무관·종목별 실시간 = `session_phase`로 못 잡음 → **별도 신호 필요**(데이터-게이트, R1 미확인 → KIS 세션코드/VI 상태 probe 후). probe 전엔 불변식으로 격상 금지(비평 1 B-2).
- 근거: 스냅샷가가 "체결가능 진입가"가 아닌 구간 = "계획 진입가==노릴 진입가" 불변식의 1차 방어선.

**NXT read-only(A):** intraday execution은 **KRX session_phase만** 게이트. NXT phase는 무시(측정 라벨로만). NXT 시세 cohort는 `venue` 필드 + NXT VI 정지(호가 stale) 마스킹 필수.

**launchd 체인:** 4 plist + `flock`(현 `kis_token.*.lock` 패턴) + manifest 멱등(같은 asof_session+code_sha면 no-op exit 0). job 간 의존 = **시간 트리거 + 선행 manifest 존재 게이트**(직접 프로세스 의존 금지, 재시작 견고). pre-open이 EOD manifest 없으면 fail-loud(carry 없이 진입 금지).

### 1.2 상태/계약·불변식

- **PIT 강제:** manifest 없는 산출물은 측정 입력 불가. intraday가 carry를 읽을 때 `availability_time > cutoff_ts` assert(D 종가/고가가 D 장중 결정에 새는 것 차단).
- **carry 단방향:** EOD 권위, pre-open 무효화만.
- **manifest mismatch = 진입 금지:** intraday가 carry candidate 로드 시 `asof_session==직전 거래일 ∧ code_sha==현재` 아니면 SCANNED 강등(fail-loud, flat 추정 금지). ⚠️ **`CandidateReloader`는 현재 mtime 시그니처만 읽고 manifest를 안 본다**(비평 1 B-1) → reloader가 manifest를 읽게 하는 것은 **trader-side order-path 변경**이므로 별도 슬라이스 + attended.

### 1.3 기존문서 대비 변경

- spine §3은 PREMARKET/INTRADAY/CLOSE 3-profile만 명문화 + EOD를 §8-2 결정 fork로 남김 → **EOD_PRECOMPUTE를 1급 job으로 명문화하되 "기존 16:10 측정 배치 확장"으로**(C0-2).
- spine은 manifest/PIT를 §6 데이터 계약에만 둠 → **intraday 진입 직전 manifest 게이트** 추가(stale carry 차단), 단 EOD 산출물부터(C0-9).
- CLOSE_REVIEW와 EOD_PRECOMPUTE는 둘 다 마감 후 → **분리 launchd**(attribution 실패가 seed 생성을 막으면 안 됨). 순서 lock(close→eod, 오늘 miss를 내일 seed에 반영).

### 1.4 구현 순서 (S-A)

1. EOD 측정 배치를 carry-seed 생성으로 **확장**(thesis 전이는 이미 `_update_thesis_tracking`에 있음 — 그 cadence가 마감후 봉으로 도는지 확인).
2. pre-open delta job(별도 patch 파일 + intraday merge, 원본 carry 불변 — 비평 1 Q1).
3. manifest 헤더(EOD 산출물부터).
4. (게이트) VI 하위상태 probe → intraday 진입배제 정밀화.
5. (order-path, attended) reloader manifest 인지.

---

## 2. S-B Candidate Lifecycle 상태기계

### 2.1 핵심 구조

```text
Candidate Lifecycle (관찰축, scanner+trader 공유):
UNIVERSE → SCANNED → QUALIFIED → THESIS_TRACKED → WATCHING
  → READY → ARMED → ENTRY_ELIGIBLE → CONVERTED_TO_TRADE(trade_id)   [여기서 종료]
                                            │
Trade Lifecycle (별도 원장, OSM/sidecar/position_store SSOT — derived view로만 표시):
NO_ORDER → INTENT → SUBMITTING → ACKED|UNKNOWN_BLOCKING
  → PARTIAL(CumQty/LeavesQty) → FILLED|CANCEL_PENDING|REPLACE_PENDING
  → POSITION_BUILT → MANAGED → EXIT_* → CLOSED_ATTRIBUTED
```

**Candidate↛Trade 절단(R6-#4, C0-3):** spine §2.1의 `SUBMITTED→POSITION_OPEN→CLOSED→ATTRIBUTED`를 Candidate 축에서 제거. **단 trade_id 발급·join·derived view는 신규 order-path 코드가 아니다** — 진입 후 상태는 이미 position_store/open_buys/sidecar가 소유한다. 표시는 **dashboard_state에서 그것들을 join한 derived view**(spine §6.1). order_tick에 신규 상태 분기·멱등 레이어 삽입 금지(동작불변).

| 상태 | owner | 주문권 | 의미 |
|---|---|---|---|
| QUALIFIED | scanner | X | hard filter 통과 표본 |
| THESIS_TRACKED | scanner(thesis_store private) | X | 멀티데이 carry cohort |
| WATCHING | trader observe | X | 당일 가격/구간 관찰 |
| **READY** | **derived(단일 reducer=observe_loop, C0-4)** | X | "좋아 보이는" 셋업/thesis 성숙 |
| ARMED | trader watcher(derived) | X | 가격이 zone/trigger 근처 |
| **ENTRY_ELIGIBLE** | trader(런타임 derived, 파일 미영속) | **O** | "지금 체결 가능" |
| CONVERTED_TO_TRADE | trader→ledger | (trade로 이양) | candidate 종료, derived join |

**READY vs ENTRY_ELIGIBLE:** "좋아 보이는 종목"과 "지금 체결할 종목"의 분리(spine §2.1 핵심). 둘을 섞으면 안전 회귀.

**READY drift 해소(C0-4):** spine §2.1 원문은 READY를 "scanner label + trader 공동소유"로 명기 → 이걸 **derived-only로 바꾼다**. owner 분리(scanner 파일 label)는 drift를 옮길 뿐 제거 못 함(비평 2 B-1). **단일 reducer(observe_loop이 candidate file의 thesis 성숙 투영 + live eval 종합)가 WATCHING/READY/ARMED의 유일 SSOT.** 파일에 영속하지 않는다. derived라 틀려도 화면/측정만 틀리고 주문 무영향(spine §S1).
> ⚠️ **네임스페이스 분리(CX-1):** 이 derived 상태의 구현 필드명 = **`runtime_candidate_state`**. 기존 파일 필드 `thesis_state`(`candidate_schema.py:275`, 값 WATCHING/READY/RETIRED)는 **W2 멀티데이 성숙도 = scanner-private provenance**이지 lifecycle 상태가 아니다(이름만 같음). trader는 `thesis_state`를 진입권한으로 **미사용**(현 grep 0건, 회귀 테스트로 고정). 둘을 같은 READY로 섞으면 이중 SSOT.

**DAY/SWING(B, C0-7):** `expected_hold_horizon ∈ {DAY,SWING}`를 THESIS_TRACKED 시점 scanner가 stamp(cohort 분리 가능). **즉시 적용 = carry 정책(DAY=당일 만료, SWING=carry)·관리 정책(time-stop 적용 여부)뿐.** trigger freshness/chase cap 차등은 prior-first(이론 prior→shadow 조정). 같은 order-path, 다른 `activation_required`/`scenario_basis`/cadence(spine §4.3).

### 2.2 불변식

- **CONVERTED_TO_TRADE는 단방향 종료:** trade_id는 INTENT 등록 시점 발급이지 ACK 아님. submit 실패는 Trade Lifecycle의 UNKNOWN_BLOCKING이 흡수. candidate가 working-order/position을 추정하면 두 진실원 분기→reconcile 붕괴.
- **ENTRY_ELIGIBLE 파일 미영속:** 영속 시 stale ENTRY_ELIGIBLE이 재시작 후 즉시 진입 구동(C1 사고 동형). 매 틱 activation+risk 재평가 결과로만.
- **derived 상태는 주문 무영향:** S1 derived-only.

### 2.3 기존문서 대비 변경

- spine §2.1을 CONVERTED_TO_TRADE에서 절단(SUBMITTED~ATTRIBUTED 제거). §6.1 "candidate_state 없다→derived view 먼저"와 정합.
- `primary_playbook` 명시 필드화(spine §6.1 — `allowed_playbooks[0]` 관습 의존 제거). DAY/SWING·scenario basis가 종속.
- `candidate_state`는 v1 스키마 즉시 변경 말고 dashboard_state/observation_history derived 먼저, 안정 후 additive optional(spine §6.1).

### 2.4 구현 순서 (S-B)

1. S1 derived candidate_state reducer(observe_loop, 주문 무영향) — spine §S1 그대로.
2. `expected_hold_horizon`/`primary_playbook` additive(scanner stamp, cohort+carry/관리 분기만).
3. CONVERTED_TO_TRADE derived join(dashboard_state, position_store/open_buys 읽기).

---

## 3. S-C 장전 전략/시나리오 (EOD carry + pre-open invalidation)

### 3.1 핵심 구조

**시나리오 객체(R5 Van Tharp/O'Neil):**
```text
ScenarioObject {
  thesis_ref, style(DAY/SWING),
  entry_mechanism ∈ {BREAKOUT_STOP, PULLBACK_LIMIT, VWAP_RECLAIM},
  entry_price,          # 계획 진입가 == 트레이더가 노릴 가격 (KR tick 정렬 후)
  structural_stop,      # 진입 전 결정가능 (지지하단 - k×ATR[완료봉]) ← 불변식
  target,               # 최근접 저항/매물대 (min, 순서 아닌 nearest; 상한가 클램프)
  do_not_chase_above,   # pivot + buffer (O'Neil "늦음")
  invalidation[],       # 진입 전 thesis 깨짐
  order_type_semantics, # buy_stop=돌파확인·가격양보 / buy_limit=풀백·통제·미체결위험
  no_entry_reason_enum
}
```

**핵심 불변식: entry valid ⟺ structural_stop이 진입 전 결정가능.** stop≥entry면 invalid(naked 차단, spine §4.2 상위 불변식). 현 `derive_scenario`(memory `project-trade-scenario-layer`)는 완료봉 기반 = EOD carry 자연 정합 + watcher `_PLAYBOOK_SPEC`와 동일축 도출(드리프트 가드 유지, 프로세스 경계라 watcher 미러).

> ⚠️ **부분 supersede(2026-07-03 R0 정정)**: ①구조 스톱 최신 구현 = `StrategySpec.stop_source`(전략 선언)
> 기반 구조 레벨 − `structure_buffer_atr`×ATR 버퍼(D0 `8f030e1`+`641e39e` — ATR-floor 하이브리드는 검수에서
> 잉여로 제거). 이 절의 "지지하단 − k×ATR"와 형태는 동일하나 소유가 전략 선언으로 이동. ②"프로세스 경계라
> watcher 미러" 사유는 engine/ 통합 이관으로 유물 — R-트랙 R2(단일 소스 흡수)·R3(TradePlan, ScenarioObject의
> 후계 계약)이 이중 계산을 해소한다. SSOT = `docs/phases_detail.md` §R.

**차트패턴 TF/lookback 메타(R3):** 패턴별 `(timeframe, lookback_min, lookback_max, hold_horizon)`을 EngineSpec/registry에 선언. 플래그≤15봉 vs H&S 40~160봉 미스매치 점검 = **현 16 detector가 단일 lookback 가정인지 코드 점검**(coupling_map 미측정). 패턴=tag/feature, hard truth 아님(KR ±30%·VI 분포왜곡, Bulkowski priors는 미국·완벽거래·저자특이 → KR forward 측정이 유일 정답).

| 패턴군 | TF | lookback(prior) | horizon |
|---|---|---|---|
| 불 플래그/페넌트 | 일봉 단기 | ≤15봉 | DAY/단기 |
| 삼각형/박스/쐐기 | 일봉/주봉 | 20~150봉 | SWING |
| 더블바텀/H&S | 일봉/주봉 | 40~160봉 | SWING 반전 |
| VCP/컵앤핸들 | 주봉+일봉 | 3~65주 | SWING |

**주봉추세 라벨(MTF, R3 Elder):** 신규 주봉 detector 금지, **일봉 `_swings.py`에서 주봉추세 라벨 파생 먼저**(family={} cohort 축). 주봉(추세)→일봉(셋업)→분봉(트리거).

**매물대/S-R(R4):** 현 `overhead_supply.py`(strength scalar)에 보강 —
- **retest 4상태:** naked/untested · touched-rejected · accepted/absorbed · invalidated(flip), look-ahead-safe daily.
- **strength → feature 분해:** mass·recency·distance·untestedness·absorption·confluence·rejection_history(하드결합/임계 없이 별도 축).
- **AVWAP × 매물대 confluence:** 고정 결정론 roster(최근 major swing/major gap/period-start만 — 자유앵커=line soup·누수).
- zone 폭 = source-native(node=bin dispersion, swing=cluster spread), ATR=정규화축.
- 전부 soft cohort 축, **하드필터 금지**.

**책임분리:** EOD가 scenario 전체 산출(carry), pre-open이 invalidation delta만(갭이 stop 관통/지지 붕괴/정지·관리지정).

### 3.2 불변식

- structural_stop 진입 전 결정가능 = ENTRY_ELIGIBLE 필요조건(= triple-barrier stop barrier가 event start에 고정 → 라벨 재현성, S-E).
- "계획 진입가 == 노릴 가격": 단일가/VI 구간 snapshot은 entry_price로 못 씀(S-A 정합).
- pre-open invalidation은 fail-open(데이터 결손 SKIP, S2-b tri-state) — false-veto는 edge 손실(돈 안 잃음)이라 보수적.

### 3.3 기존문서 대비 변경

- spine §4.2 진입유형 표에 `order_type_semantics` 명시(R5).
- spine 미언급: 패턴별 TF/lookback 메타 분리, retest 4상태축, AVWAP×매물대 confluence — 전부 cohort 축 추가(family={}).

### 3.4 구현 순서 (S-C)

1. 차트패턴 TF/lookback 메타를 EngineSpec에 선언(detector 단일-lookback 여부 점검 먼저).
2. retest 4상태 + strength feature 분해(overhead_supply 확장).
3. AVWAP×매물대 confluence(고정 roster).
4. 주봉추세 라벨(일봉 swing 파생).
5. scenario 객체에 `order_type_semantics`/`no_entry_reason` additive(derive_scenario 확장).

---

## 4. S-D 트레이더 파이프라인 + Allocator

### 4.1 핵심 구조

```text
ranking → Allocator → Risk → Execution
```

| 층 | 책임 | 권한 |
|---|---|---|
| **Allocator**(신설, D) | cross-candidate 배분: sector 집중·correlation·가용현금(T+2)·pending working BUY notional | 배분/우선순위(positive) |
| **Risk** | per-order hard block/sizing 축소(RiskEngine, RG-M2 gross·daily/cum drawdown) | 차단/축소(negative) |
| **Execution** | OSM/sidecar/KIS submit | FIX 상태 관리 |

**Allocator 격리(C0-6):** ranking 산출과 Risk 사이 **read-only cap-dict 생산자**(후보집합 → per-candidate cap). `_evaluate_and_submit_entry`(T8) 인라인 삽입 아님(=동작불변 깸). 사이징 직전 순수함수로 격리, order submit 무접촉. **1차 = SHADOW(would-allocate 기록만)** → forward 측정 후 실 cap(원칙 G). 첫 구현은 균등/무제약 passthrough(동작불변).

**Allocator ⊥ protect_phase(비평 1 A-2):** Allocator는 **entry_phase 내부 첫 단계**여야 하고, protect_phase(naked·synthetic stop·working-BUY 보호 SELL)는 **절대 Allocator를 통과하지 않는다**. Allocator 예외/0배분이 보호 SELL을 늦추면 안 됨(fail-open 정의 필수).

**gross/cash 단일소스(비평 2 D-2):** Allocator의 가용현금 = `settled_cash + 오늘 정산분 − pending_buy_notional`(T+2: 매도 현금 즉시 재매수 불가, R1). pending notional은 `OpenBuyIntent.commit_price`(RG-M2 패턴) **단일 계산 소스를 Allocator·Risk가 공유**(이중 차감 금지, 원칙 D). settled vs unsettled는 `ord_psbl_cash` probe(coupling_map A4).

**Trade Lifecycle FIX 상태 (CX-6 — OSM 이미 존재):**
- OSM에 `PENDING_CANCEL`/`PENDING_REPLACE`/reject 이벤트 **이미 구현**(`order_state_machine.py:50,123`·`order_sidecar.py:7`). = terminal 아님(cancel을 cancelled로 가정 금지·cancel-reject 시 still-working, spine §1.3). ⚠️ 실제 갭 = **OSM 신설이 아니라 live order-loop consumer/reaper wiring + KIS paper 미체결 가시성 probe**(L3 BLOCKED 게이트 뒤).
- **CumQty(filled) ⊥ LeavesQty(working):** filled=합성스톱 무장, leaves=working(보호 SELL defer). **이미 구현**(C3 S6b) — 재명명 금지, 보존만.
- UNKNOWN_BLOCKING은 flat/held 추정 금지.

**pre-trade 15c3-5 게이트(C0-5 — 계약, 구현 분산):** 7항목 checklist를 **명문화하되 구현은 분산 유지 + 드리프트 가드 테스트**(7항목이 어딘가에서 반드시 평가됨을 AST/호출 검증). 단일 함수 응집 금지(방어 심층 보존):
1. mode/session(주문권 ∧ session_phase 진입가능, 단일가/VI 제외)
2. 자본/리스크(equity 유효·daily/cum drawdown·gross — RiskEngine)
3. 중복(same-symbol working order/open_buy 없음)
4. size/price/notional(max·KR tick·collar)
5. **stop 수학 present(structural_stop ∧ stop<entry — naked 차단)**
6. throttle(KIS rate budget·idempotency)
7. scale-in 1R 합계

**anti-martingale tranche(R5):** pilot→confirmation→continuation, 수량 비증가, plan_stop 단일, 1R 고정, 무효화 시 pending 전량 cancel(limit_reaper). 손실 중 add 절대 금지(architecture.md §포지션 4). 기존 `TranchePlan`(P6) order-path 배선(S5 L3 reaper 선결).

**order_tick god-function 분해(T7, ~733줄 `:2291-3024`) — phase 추출, 동작불변 (CX-2 반영):**
```text
order_tick(조립자) =
  sync_minimal   (balance·ownership·reconcile — 최소 외부 동기화)
  → protect_phase  (fill·naked·synthetic-stop·manage·stale — 보유 보호, 최우선)
  → assess_phase   (MTM·gross·drawdown)
  → entry_pre_gate (calendar/휴장·session_phase — 진입 전용 blocking read, protect 뒤에만)
  → entry_phase    (Allocator→Risk→decide→submit — 신규 진입, 마지막)
```
**불변식(CX-2, 최고위험): 어떤 blocking read(calendar/holiday/auth)도 protect_phase 앞에 못 온다** — 휴장 read가 합성스톱을 늦추면 안 됨(`module_map.md:75`·`order_loop.py:2819`의 기존 "섹션 F[protect] 뒤 배치" Codex HIGH를 분해 시 보존). protect는 항상 entry보다 먼저(working BUY 중 보호 SELL defer·naked 표면화 우선). **golden-order 핀 테스트**로 분해가 안전 동치임을 고정(순서 회귀 차단).

### 4.2 불변식

- protect ⊥ entry 순서(분해 시 핀 테스트).
- cancel/replace non-terminal(probe 게이트 뒤).
- Allocator는 배분, Risk는 차단(역할 혼동 금지·이중 차단 금지).
- Allocator 측정 전 가중 금지(sector/correlation edge 통과 전 균등/보수).

### 4.3 기존문서 대비 변경

- spine §4.1(ranking→risk 직결)에 Allocator 층 삽입(D).
- spine §2.2에 REPLACE_PENDING 추가, cancel non-terminal 명문화.
- spine §S4 수정(R6-#8): **record 실패 시 신규 BUY block(trade-eligible 모드), 보호 SELL은 fail-open**(P3).
- T9(typed-param 6종 main() 인라인 로드 `:3670-3739`)를 `build_order_runtime`으로 이동(부팅 배선/런타임 구성 분리), `__post_init__` 범위검증 유지.

### 4.4 구현 순서 (S-D) — order-path, 후순위·attended·모델독립 교차

1. (선결) `trading_system_mode` enum(SHADOW_RECORD/PAPER_EXECUTION)을 main에(현 wip 부재, C0/§7).
2. Allocator SHADOW 격리(read-only cap-dict, would-allocate 기록만, passthrough).
3. 15c3-5 드리프트 가드 테스트(기존 분산 체크 고정).
4. order_tick phase 추출 — **SHADOW 실데이터 누적 후**(C0-10), 골든 시퀀스 핀 + Codex/gemini 교차 + attended.
5. (게이트) L3 reaper → cancel/replace non-terminal → tranche order-path 배선.

---

## 5. S-E 측정·승격

### 5.1 핵심 구조

**Promotion 게이트 통일(R6-#2, U7≡S8):** spine S8 권위. U7을 S8 수준으로.
> ✅ **S-E1 정정(2026-06-19, 코드-우선·원칙 A·Codex 독립확인):** PromotionGate는 **이미 사실상 완비**다 — `improvement_loop`의 `ProbationThresholds`(바) + `evaluate_cohort_for_config`(per-cohort) + `adjudicate`(≥2 **disjoint** cohort). **이미 구현·테스트됨**(test_improvement_loop 26): DSR(best-of-N, **full-N deflated**=effective-trials) · **CPCV**(`backtest_overfitting_runner.purged_pbo_splits`=purged+embargo combinatorial splits, `:463`) · **triple-barrier**(`backtest.label_signal`→`triple_barrier.first_touch` net return으로 Sharpe/DSR/PBO 산출, `:48/185`) · **size-aware net-of-cost**(DEFAULT_KR_COST→`VerdictParams.round_trip_for` rebase) · ≥2 disjoint cohort. 비평 2 E-2의 "effective-trials/purged/CPCV/triple-barrier 누락"은 **전부 코드 대비 과장 → 기각**(Codex가 내 1차 정정의 과장도 재교정). **U7 = 이 게이트 참조**(재구현 금지=드리프트). 바는 `test_promotion_gate`가 SSOT로 잠금. **남은 건 미미**(데이터-게이트): ① local CPCV splits를 공통 `common/quant/cross_validation.purged_cpcv_splits`로 통합(중복 제거, 선택) ② triple-barrier **label-count 기반 meta-labeling**(현재는 first_touch net return 사용=충분, label-count는 선택). tag-lift는 **설계상 tag config 전용**(structural all/topk는 DSR/PBO만).
```text
PromotionGate (이미 구현·완비 = improvement_loop.adjudicate + ProbationThresholds):
  n_obs ≥ min_obs_per_cohort(4)
  ∧ DSR(best-of-N, full-N deflated) > 0.95     # effective-trials
  ∧ purged-PBO ≤ 0.20                           # CPCV: purged+embargo combinatorial splits
  ∧ Sharpe > 0  ∧ (tag config만) lift > 1.0     # net: triple-barrier first_touch · size-aware
  ∧ 위를 ≥ 2 DISJOINT cohort에서 clear           # out-of-sample persistence
  → 미달 시 no promotion (≠ family weight)
  [남은(선택·데이터-게이트): local CPCV→shared primitive 통합 · label-count meta-labeling]
```

**4단계 on(unification §1):** OBSERVE_ON → MEASURE_ON → REFERENCE_ON → TRADE_ELIGIBLE. 신규 기본 = OBSERVE_ON+MEASURE_ON. TRADE_ELIGIBLE 자동승격 절대 금지·신규 전략 attended(R6).

**REFERENCE_ON = dashboard-only 못박기(R6-#3, E):** unification §U6 "activation context/risk soft penalty"는 측정 전 sizing leak(원칙 G 위반). REFERENCE_ON은 **화면 표시만, activation/risk/sizing 입력 금지**. soft penalty조차 promotion 후.
> ⚠️ **방화벽이 family_scores={}만으론 불충분(CX-5, 중요):** vote의 `activation_required`(=`activation_engine.py:52,66` HARD block)·`risk_flags`(=`risk_engine.py:423` 소비)·`allowed_playbooks`·trader-소비 `key_levels`는 family_scores가 비어도 **order-path에 직접 영향**(랭킹이 아니라 진입 게이트로). 따라서 진입권한 방화벽은 이 **trader-authority 필드들까지 strip/forbid**해야 한다. 기존 production 엔진은 명시 **allowlist**로 분리(신규 엔진이 권한 필드를 silent 하게 못 채움). 테스트 강제(measured=false인데 activation_required/risk_flags/playbooks 산출 시 CI 실패 — unification §U7 line 548 확장).

**triple-barrier 라벨 계약(R6-#6, AFML):** `event_start/end · profit_barrier · stop_barrier · time_barrier · side · horizon`. stop_barrier = structural_stop(S-C). event_start = entry tag 동결 시점(S-B). 라벨 계약은 **runner 배선 시점에 표준화**(C0-9, 지금 dangling 소비자 0이라 과축조 회피).

**attribution 분해(R6-#5, spine §S6 "이름만"):** slippage·fill_quality·missed_opportunity·cost·tax·market_impact → promotion_state 반영 경로 닫기. close-review job이 trade_journal에서 산출(`common/quant/trade_attribution.py` 소비자 배선). **counterfactual fill 측정(R5 창의):** 미체결 limit/미도달 트리거에 그날 봉이 시나리오대로 갔으면 MFE/MAE 사후계산 → 진입유형별 기회비용 edge. **단일가/VI 배제 + look-ahead gate(last_seen 앵커·완료봉 strict-after) 필수**(same-day high 과대평가 차단).

**dangling runner 배선 순서(데이터-게이트, 봇 off라 지금 불가):**
```text
1. entry_eligibility ledger 생산 (S-B ENTRY_ELIGIBLE 기록, S4) — 봇 켜져야
2. trade_journal 생산 (CONVERTED~CLOSED) — paper/shadow execution 후
3. forward-bar runner 배선 (tag_edge_report/sector·flow·breadth/thesis_cohort) — 데이터 임계 후
4. PromotionGate 실행 (improvement_loop/overfitting_runner) — ≥2 cohort 후
```

### 5.2 불변식

- **REFERENCE_ON ↛ order-path**(가장 교묘한 원칙 G 백도어, 테스트 강제).
- **paper = execution QA지 alpha 아님**(R6 fork-5): promotion 입력은 SHADOW_RECORD forward만. paper 호가/체결 이상이 alpha로 오염 금지(unification §1.0).
- **dangling 삭제 금지**(설계가 승격 게이트로 요구, 직전 세션 사고).
- effective trials(N·H deflation) 추적 = tag registry PER_STOCK 태그 수 × horizon 수.

### 5.3 기존문서 대비 변경

- U7 = **기존 `improvement_loop.adjudicate`+`ProbationThresholds` 게이트를 참조**(S8 권위·재구현 금지). 비평 2 E-2 "S8 본문에 effective-trials/purged 추가"는 **이미 구현됨→기각**(S-E1 정정). 바는 `test_promotion_gate`가 잠금.
- unification §U6의 risk soft penalty 문구 삭제→dashboard-only.
- spine §S6 attribution 6항목 명시.

### 5.4 구현 순서 (S-E)

1. [x] **S-E1 PromotionGate SSOT 잠금**(`test_promotion_gate`, 바 pin+floor) + 스켈레톤 S8 갭 주장 정정. 게이트는 이미 구현(improvement_loop)이라 신설 아님(코드-우선). triple-barrier/CPCV 보강은 데이터-게이트.
2. **S-E2b REFERENCE_ON dashboard-only + 진입권한 필드 방화벽**(CX-5, allowlist) 테스트 강제 — U4(AlgorithmRuntimeConfig) 선행 필요분은 그 후.
3. [x] **S-E2a dangling 삭제금지 가드**(`test_measurement_substrate_present`, 비평 2 E-3·recovery 사고).
4. (게이트, 봇 켜진 후) ledger→journal→runner→promotion 순 배선. triple-barrier 라벨은 runner 배선 시.

---

## 6. S-F 모듈 통합/리팩토링 (U0–U7, T1–T9)

### 6.1 핵심 구조·우선순위

| 슬라이스 | 엉킴 | 위험 | 순서 |
|---|---|---|---|
| **U0** inventory guard | T1–T5 baseline | 낮음(테스트만) | 1 |
| **U1** ProviderBundle | T1(32kw/19provider)·T3(2중복) | 낮음 | 2 |
| **U2** ENRICH_RUNNERS 테이블 | T2(12분기)·T5(6–7파일) | 낮음 | 3 |
| **U3** live assembly 테이블 | T4(profile 10+if) | 중(auth probe 보존) | 4 |
| **U4** AlgorithmRuntimeConfig | env④(9 토글) | 중(SCAN_DISABLED 호환) | 5 |
| **U5** algorithm_outputs 계약 | engine_votes 더미 | 중(byte-identity) | 6 |
| **U6** trader reference bridge | — | 중(경계) | 7 |
| **U7** promotion gate | — | =S8 | 8 |
| **(선결)** mode enum → main | trading_system_mode wip | 중 | order-path 전 |
| **T9** typed-param → build_order_runtime | T9 | 중 | order-path |
| **T6–T8** order_tick 분해 | god-function | **높음** | 모델독립+attended |
| dangling runner 배선 | — | 낮음 | 데이터-게이트 |

**ProviderBundle(U1):** `run_scan` 19 provider 인자 → `ScannerProviderBundle` 단일. 기존 인자 호환 경로(unification §U1). 새 provider = bundle 필드 1개(시그니처 불변).

**ENRICH_RUNNERS(U2):** `if provider and _enrich_on(name)` 12분기 → registry-driven loop. ⚠️ **vote 문자열 byte-identity 골든 테스트 필수**(비평 2 F-3): 한 글자 바뀌면 tag join 깨져 `verdict_reports/` 측정 누적 무효화(봇 off라 지금 무방하나 켜진 후 치명).

**AlgorithmRuntimeConfig(U4):** `EngineToggleConfig` 확장 → ENABLED/TRADE_DISABLED/SHADOW_ONLY/FULL_OFF. `SCAN_DISABLED_ENGINES` 호환·`ALGO_*` additive alias. **unknown name 정책:** U0에서 **현 동작 먼저 grep 고정**(invalid/ignored 처방 전 — 비평 2 F-1, 추정 금지). ⚠️ AlgorithmRuntimeConfig(검수 상태) ≠ runtime mode(SHADOW_RECORD/PAPER_EXECUTION) — 다른 축, 섞지 말 것.

### 6.2 불변식

- **process boundary 0 유지**(U6 bridge는 CandidateFile additive field만, scanner registry import 금지).
- **scanner-side 동작불변**(U0~U4: ranking/측정/주문 무변경, drift guard 고정 후 진행).
- **U3 auth probe 의미 보존:** INTRADAY_HOT minute provider 전면 auth 실패 시 파일 쓰기 전 fail-fast. OBI/broker additive가 새 auth 실패점 추가 금지(unification §U3/§7-4).
- **systemic failure alert 손실 금지**(credit/status/intraday/orderbook/broker, 운영 안전장치).
- **safety env는 registry 밖**(KILL_SWITCH_PATH·KIS 키·--system-mode·quote split, coupling_map ① ~41개 유지).
- **order-path(T6–T9)는 동작불변 + 모델독립 교차 + attended.**

### 6.3 기존문서 대비 변경

- unification §9 "U0+U1" 동의(T1–T5 정확 겨냥).
- T9를 U-슬라이스로 명시(부팅/런타임 분리).
- mode enum을 U/order-path 슬라이스 **선결**로(비평 2 F-2, 현 wip 부재).
- doc-lie 정리(coupling_map §3.1: `--system-mode`/`--enable-live-indicators` 코드 부재·엔진 "50" vs 49) = 별도 저위험 슬라이스.

### 6.4 구현 순서 (S-F)

U0 → U1 → U2(byte-identity 핀) → U3 → U4(unknown-name 현동작 고정) → U5 → U6 → U7(=S8). order-path(T9·T6–T8)는 mode enum 선결 후 별도 attended 세션.

---

## 7. 横단 일관성 (경계·SSOT·동작불변)

### 7.1 프로세스 경계 (절대 보존)

- `v3_trader ↛ v3_discord` import 0. trader는 `shared/candidates`만. thesis_store scanner-private.
- 모든 신규 연결(U6 bridge·Allocator·시나리오 carry)은 **CandidateFile additive field 경유**. registry/thesis import 금지.
- EOD/pre-open/close job ↔ intraday job: **shared/candidates 파일 + manifest**로만 통신(직접 프로세스 의존 금지). 주문권은 intraday 단독.

### 7.2 SSOT 표 (어느 진실이 누구 소유인가)

| 도메인 | SSOT | derived view |
|---|---|---|
| candidate_state(READY/ARMED/WATCHING) | observe_loop 단일 reducer(derived) | dashboard |
| ENTRY_ELIGIBLE | trader 런타임(파일 미영속) | entry_eligibility ledger(S4) |
| 진입 후 상태(fill/position) | position_store/open_buys/sidecar/OSM | dashboard join(trade_id) |
| 주문권 모드 | `trading_system_mode`(신설, main) | — |
| 시나리오 레벨 | EOD precompute(carry) | pre-open delta(무효화만) |
| gross/cash/pending | 단일 계산 소스(Allocator·Risk 공유) | OrderTickReport 관측 |
| promotion 게이트 | PromotionGate(=S8) | U7 alias |
| 비용 | DEFAULT_KR_COST | — |
| 엔진 카운트 | engine_registry 손집계(U0 고정) | /engines |

### 7.3 동작불변 보장

- scanner-side(T1–T5·U0–U4·doc-lie): byte-동작불변(랭킹/측정/emission 무변경). U2는 vote 문자열 byte-identity 핀.
- 측정 substrate: dangling 삭제 금지, runner 배선은 데이터-게이트.
- order-path(T6–T9·Allocator·시나리오 order_type): 골든 시퀀스 핀 + 모델독립 교차 + attended. Allocator·candidate_state·REFERENCE_ON은 **설계상 주문 무영향**(틀려도 화면/측정만).
- env 방화벽 3중·합성스톱·kill·UNKNOWN 비추정 = 전 슬라이스 무약화.

---

## 8. 열린 질문 (대표님 결정 잔여)

1. **NXT 측정 범위:** cohort 축으로 둘 가치가 있나(venue 마스킹 비용) vs dashboard read-only만 (R4 fork-a). — 측정 substrate 비용 대비.
2. **Allocator 초기 정책:** passthrough(균등/무제약) 시작 확정? sector cap·correlation 임계는 forward 측정 후(원칙 G). — D는 층 신설 확정, 정책 수치는 미정.
3. **U4 unknown algorithm name:** 현 동작 고정(U0) 후 invalid/ignored 전환 확정? (오타가 조용히 엔진 켜는 누수 차단).
4. **pre-open delta 파일 구조:** 별도 patch 파일(원본 carry 불변·revision 추적, 권장) vs carry in-place 갱신.
5. **CLOSE_REVIEW ↔ EOD_PRECOMPUTE:** 분리 launchd(권장) vs 단일 2-phase job. 시간 겹침·순서 lock.
6. **대시보드 vs Discord 1차 권위**(spine §8-5): 운영 화면 SSOT.
7. **VI 하위상태 데이터:** KIS API에서 종목별 실시간 VI 정지 판별 가능한가(probe, R1 미확인) — intraday 진입배제 정밀화 게이트.
8. **READY 단일 reducer 소유자 최종 확정:** observe_loop(권장, C0-4)로 못박을지 — scanner-private thesis 성숙도를 candidate file 투영으로 reducer가 읽는 경로 검증.

---

## 9. 구현 슬라이스 순서 (통합 U0부터·order-path 후순위·측정 데이터-게이트)

> 원칙: ①scanner-side 동작불변 먼저(저위험) ②측정 계약 정착(데이터 무관) ③order-path는 mode enum 선결+SHADOW 데이터+attended ④dangling runner는 봇 켜진 후. 각 슬라이스 Codex/deep-review 적대검수(order-path는 모델독립 교차 의무).

```text
── Phase 0: 계약 정착 (저위험, 데이터 무관) ──────────────────
U0   algorithm inventory guard (drift 고정·unknown-name 현동작 grep)
S-B1 derived runtime_candidate_state reducer (observe_loop, 주문 무영향; thesis_state와 네임스페이스 분리 — CX-1)
S-E1 PromotionGate 단일 함수 = S8 (본문에 CPCV/effective trials/triple-barrier 보강)
S-E2 REFERENCE_ON dashboard-only + 진입권한 방화벽(family_scores + activation_required/risk_flags/playbooks/key_levels strip, allowlist) 테스트 강제 + dangling 삭제금지 가드 — CX-5

── Phase 1: scanner-side 통합 (동작불변) ────────────────────
U1   ProviderBundle (T1/T3)
U2   ENRICH_RUNNERS 테이블 (T2/T5, vote byte-identity 핀)
U3   live assembly 테이블 (T4, auth probe·systemic alert 보존)
U4   AlgorithmRuntimeConfig (env④, SCAN_DISABLED 호환)
doc-lie 정리 (저위험 별도)

── Phase 2: 시간대 + 시나리오 (scanner-side, additive) ──────
S-A1 EOD 측정 배치 → carry-seed 생성 확장 (기존 16:10 배치)
S-A2 pre-open delta job (별도 patch + manifest)
S-A3 manifest 헤더 (EOD 산출물부터)
S-C  차트패턴 TF/lookback 메타 · retest 4상태 · AVWAP confluence · 주봉 라벨 · scenario order_type/no_entry (전부 family={})
S-B2 expected_hold_horizon/primary_playbook additive

── Phase 3: order-path (mode enum 선결·attended·모델독립 교차) ─
F-1  trading_system_mode enum → main (SHADOW_RECORD 기본)
T9   typed-param → build_order_runtime
CAP  capital_accounting 순수 모듈 추출 (gross/cash/pending 단일소스, Risk·Allocator·report 공유 — CX-3 선결)
S-A4 reloader manifest 인지 (carry가 order-path 후보경로에 들어가는 첫 슬라이스에서 fail-closed — CX-4, Allocator보다 먼저)
S-D2 Allocator SHADOW 격리 (capital_accounting 위 read-only cap-dict, would-allocate 기록만·passthrough; buying-power cap은 ord_psbl_cash probe 후)
S-D3 15c3-5 드리프트 가드 테스트 (분산 체크 고정 + trader-authority 필드 차단 CX-5)
   [SHADOW_RECORD 실데이터 며칠 누적 — order_tick 골든 입력 확보]
T6-T8 order_tick phase 분해 (sync_minimal→protect→assess→entry_pre_gate→entry, blocking read protect 앞 금지 골든 핀 + Codex/gemini + attended — CX-2)

── 게이트 (데이터/probe 대기, 자율 불가) ────────────────────
VI 하위상태 probe → intraday 진입배제 정밀화
L3 reaper → cancel/replace non-terminal → tranche order-path
ledger(S4)→trade_journal(S6)→forward runner→PromotionGate 실행 (봇 켜진 후 데이터 누적)
attribution 분해 + counterfactual fill (trade_journal 누적 후)
```

**핵심 정합:** prior-first(임계=이론 prior 출발점·손추측 가중 금지) · 프로세스 경계 보존 · order-path 안전 무약화 · 추정 금지(C0 오류 4건 정정, 코드사실=grep). 모든 수치는 prior(출발점)이며 shadow forward 측정(DSR/PBO/≥2 cohort)으로 조정.
```
