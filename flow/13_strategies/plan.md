# flow/13 — 전략 레이어 (L1) · plan (구현현황·계약)

> stage 세부 설계·구현현황 SSOT. 관통 계약·불변식·로드맵은 최상위 `flow/system_flow_map.md`(§2 stage 13·
> §6 매매 로직 관통·§7 multi-sleeve)에만 — 여기서 중복 서술 안 함(포인터로 연결).
> 근거·prior·출처 = `flow/13_strategies/research.md` · 전략별 3단 기록 = `S##_*/{research,plan,result}`.
> 표기: ✅ 구현·가동 / 🔶 부분(한쪽 경로·훅만) / ◻ 목표형(코드 0). 검수 = self-reviewed, no cross-model.

---

## 1. L1 전략 계층 — StrategySpec 레지스트리 계약

**전략 1개 = 선언 단위 1개(`StrategySpec`).** `engine/strategy/strategy_spec.py` 레지스트리가 유일 SSOT —
9 spec 이 9 playbook 을 전량커버(import-time assert·전략 삭제 침묵 무트리거 차단). L1 불변식 5 =
전략은 주문을 모른다 · 실행은 전략을 모른다 · 리스크 한도는 전략 위 · 정체성 키 = strategy_id 단일 ·
같은 기하 계산은 한 곳(§system_flow_map §1·§5).

**StrategySpec 필드(현행)**: `strategy_id` · `playbooks` · `archetype` · `trigger_chain`(R2 흡수) ·
`activation_required`(R2 흡수) · `stop_source`(D0) · `eod_flatten`(Q2) · `manage: ManageParams|None`(P4 훅·
값 0) · `grade_risk_mult: dict|None`(P2 훅·값 0). 트리거 기하·확인 조건은 레지스트리 파생
(`derive_watcher_spec`·`derive_scenario_geometry`·`derive_activation_by_playbook`) — watcher·thesis·
activation 은 손댈 필요 없다(단일 소스).

**신규 전략 추가 절차(2단·동커밋)**:
1. `strategy_spec.py` 레지스트리에 `StrategySpec(...)` 1줄 등록(playbook·archetype·trigger_chain·
   activation_required + 관리/사이징 오버라이드).
2. `tests/unit/test_entry_authority_firewall.py` firewall pin 을 **같은 커밋**에서 갱신(진입권한 부여·
   diff 가시화 — 누락 시 진입권한 미개방으로 votes-only 에 머묾. S02 사고 = b0977a8).
   근거 이력용 `S##_*/` 3단 폴더는 선택(대표님 기록 계약).

## 2. 전략 카탈로그 · 진행 상태 (2026-07-05 현행화)

> 상태: ⬜ 선언만(레지스트리 등록·3단 미착수) · 🔍 자료조사 · 📐 plan · 🔨 구현중 · 🟢 shadow 가동 · ✅ result 박제
> **"선언"은 9/9 전량**(레지스트리) · **"3단 기록·차등 실값"은 S01 만 진행** — 나머지는 글로벌 기본으로 작동.

| ID | 전략 | playbook | 선언 | stop_source | eod_flatten | 3단·차등 |
|---|---|---|---|---|---|---|
| S01 | ORB 돌파(개장 레인지 단타) | INTRADAY_ORB | ✅ | `orb_low` ✅유일실값 | true | 🔨 plan✅·Q0/Q1/Q2✅·result◻·Q3◻ |
| S02 | VWAP 리클레임(단타 회복) | INTRADAY_VWAP_RECLAIM | ✅ | ◻(None) | true | 🔶 진입권한 개방 ✅(b0977a8)·3단◻ |
| S03d | 눌림 단타 | INTRADAY_PULLBACK_RETEST | ✅ | ◻ | true | ⬜ (S03 day/swing 분리=Q2) |
| S03s | 눌림 스윙 | SWING_PULLBACK_BUY | ✅ | ◻ | false | ⬜ |
| S04 | 스윙 돌파 | SWING_BREAKOUT | ✅ | ◻ | false | ⬜ (실후보 편향 원천 §5) |
| S05 | 모멘텀 추격(단타) | INTRADAY_MOMENTUM_CHASE | ✅ | ◻ | true | ⬜ |
| S06 | 추세추종 스윙 | SWING_TREND_FOLLOW | ✅ | ◻ | false | ⬜ |
| S07 | 갭 되돌림 | EVENT_GAP_FILL | ✅ | ◻ | false | ⬜ |
| S08 | 이벤트 연속 | EVENT_CONTINUATION | ✅ | ◻ | false | ⬜ |

전 전략 `enabled=true` 기본(shadow=실자본 아님·매매 돌려 데이터 축적·[[feedback-kill-measure-first-20260702]]).
false = 성과 부진 전략 일시 격리·수리 중만. **공통 능력(전략 아님)** = S00(graded conviction 사이징 +
레지스트리 + 관리 차등 훅 · 🟢 P0~P5 완료 `S00_common/result.md`) · S0D(동적 진입·청산 계획 · D0/D1 ✅ ·
D3=R3 TradePlan 위에서 ✅). 상세 = §2 아래 폴더.

## 3. R-트랙 R1~R4 완료 요지 (구 plan/ 4파일 압축 — 상세는 해당 파일)

| R | 요지 | 커밋 |
|---|---|---|
| R1 | 정체성 통일 — EntrySnapshot.strategy_id 1급화(구레코드→None 하위호환)·live 제출 직전 None 진입 거부 게이트(shadow f6d94cc 미러)·cohort strategy_cohorts 축 | `00f21b8` |
| R2 | 분산 테이블 흡수 — watcher `_PLAYBOOK_SPEC`·thesis `_SCENARIO_GEOMETRY`·activation `by_playbook` 3개를 StrategySpec 파생 단일 소스로(값 EQUAL 기계증명·전략 추가=레지스트리 1곳) | `ffb2738` |
| R3 | TradePlan 단일화 — `engine/strategy/trade_plan.py` 신설(진입 기하 L1 1곳·thesis thin adapter)·D3 사다리+2차 앞당김 shadow 가동(60/40·1R 고정·내림차순·비증가 property) | `4868cdf`·`e10a154` |
| R4 | 실행 얇게 — eod_flatten L1 위임(byte-identical)·orphan evict 강제청산 이벤트화(EVICTED_NO_STRATEGY·alpha-excluded)·plans-before-manage 재배선 + shadow 충실도 회계 정합(MTM 게이트·low_liquidity 미러) | `efc8bda`·`106f1eb` |

R0(문서 정지)·R5(system_flow_map 흡수)는 문서작업. 검수 = v3-safety(fable) 6라운드(FAIL 2 적발→수정→PASS).

## 4. 01_IMPL_SPEC 잔여 단계 (git·실코드 대조 2026-07-05)

| 단계 | 내용 | 상태 |
|---|---|---|
| 0 (D0) | 전략별 구조 스톱 훅 | ✅ 완료(S01 orb_low 소비) |
| 1 (Q2) | S03 day/swing 분리 + EOD 15:19 하드컷 | ✅ 완료(`0a435f1`·`96acdd9`) |
| 2 (D1) | 선제 손절(anticipatory·3중 게이트) | ✅ 완료(`63c0825`·`76eba98`) |
| 3 (D3) | TranchePlan shadow 사다리 + 2차 앞당김 | ✅ 완료(shadow — `e10a154`·`ShadowPlan`/`consider_plan(_entry)` 실존·live◻ 후속) |
| 4 (Q3) | 측정 축(orb_range_pct·vs_orb15) + 첫5분 vol persist | ◻ **미착수**(grep 0건: `first5m_volume`·`orb_range_pct`·`auction_in_first_bar` 부재) — S01 result 박제의 잔여 1건 |

## 5. sleeve 배선 현황 (§system_flow_map §7 아키텍처 — 여기는 배선 상태만)

- eligible_sleeves 라벨 **생산 ✅**(`thesis_classifier.py:209,237`→candidates JSON) · day/swing 분리 점수
  산출 ✅(`candidate_ranker.py:220-221`)이나 정렬키는 scout_score(선별 미구동).
- 트레이더 **소비 0 ◻**(포크·(종목×sleeve)원장·메타-배분기 전부 미배선). **F2 sleeve-aware primary 가 첫
  배선 슬라이스**(§6). 실측 편향: 실후보 SWING_BREAKOUT 4/4·RECLAIM 0·PULLBACK≈0(§2 S04 원천).

## 6. 2026-07-05 감사 findings 귀속 (§system_flow_map §11.2 등록부)

- **F2 (S2) — primary=allowed_playbooks[0] 단일 소비** (6 사이트: `watcher.py:160`·`conviction.py:128`·
  `order_loop.py:2071,2078,2141`·`strategy_spec.py:225`): 복수 playbook 후보의 2번째 진입경로 구조적 부재
  + SWING×RECLAIM 동시 시 스윙 후보가 단타 EOD 강제청산(실측 006040·241710). → **sleeve-aware primary**
  ([[project-multi-sleeve-book-20260623]] F2). allowed_playbooks[0]-only 해소 = 다음 우선순위 ①.
- **F9 (S2) — thesis_classifier 매핑이 레지스트리 파생 밖**: `_PLAYBOOK_THESIS`·`_THESIS_PATH`·
  `_THESIS_INVALIDATION`(`thesis_classifier.py:33,57,74`)는 여전히 손편집 리터럴 → 신규 전략 추가 시
  무효화조건 0으로 진입하는 **드리프트 비대칭**(R2 파생 흡수의 잔여분). → 파생 확장 필요(R2 패턴 재적용).
- **F12 (S2) — inert 훅**: `StrategySpec.manage`·`grade_risk_mult` 소비 훅 실존(`position_manager.py:52-55`·
  `conviction.py:138`)이나 **레지스트리 값 0건**(9 spec 전부 None) = 현재 전 전략 글로벌 기본으로 작동.
  ⚠️ "전략별 차등 관리·사이징 작동"으로 서술 금지 — **이 값들을 채우는 것이 S01~S08 3단의 실작업**.
  time_stop·arm_breakeven 미배선(호출자 0)도 같은 등록부(§9 plan).
- **candidate_types[0] primary 정렬 미보장**(`order_loop.py:1961`): canonical 정렬은 allowed_playbooks
  에만 적용 — candidate_types 순서 의존 시 비결정 primary 선택 가능(S3·정렬 확장 시 해소).

## 7. 발굴 백로그 (담당 트랙 배정)

- [ ] **단타 EOD 마감 규칙** — ✅ Q2 로 소화(eod_flatten 4 단타 전략). 잔여 = pending 사다리 reap 실경로 확인.
- [ ] **sleeve 라우팅·자본 분리**(AB-0009) — eligible_sleeves→트레이더 소비. F2 sleeve-aware primary 가 착수점.
- [ ] **전략 생애주기 v2**(S01~S08 baseline 측정 후) — 장중 재배정·secondary playbook 폴백(돌파실패→눌림
      재진입)·한 종목 복수 전략 동시 arm. 지금 넣으면 측정 귀속 오염 = 의도적 후순위.
- [ ] **장중 시나리오/레벨 갱신** — 11:30 이후 고정 문제. 데이터 계층(웹소켓/분봉)과 묶어 설계.

## 8. 다음 우선순위

① F2 sleeve-aware primary 소비(allowed_playbooks[0]-only 해소) → ② F12 inert 훅 실값 채움(S01~S08
prior-first: research→plan→구현→shadow→cohort 조정→result 박제) → ③ F9 thesis 매핑 파생 흡수 →
④ S01 Q3 측정 축 + result 박제 → ⑤ RECLAIM/PULLBACK 실후보 등장 shadow 확인.
