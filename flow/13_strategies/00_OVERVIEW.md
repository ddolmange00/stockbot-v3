# flow/13 — 전략 레이어 (Strategy Layer) SSOT

> **대표님 지시(2026-07-02)**: 전략A, 전략B… 매매 전략을 1급 단위로 수립 — 각 전략에 쓰이는 엔진·시장 상황
> 데이터를 종합하고, 새 전략을 추가하면 매매에 자연스럽게 녹아들어가는 구조로. **전략별 enabled=true 기본**
> (shadow=실자본 아님·매매를 돌려 데이터를 쌓는 게 목적). false는 성과 부진 전략을 일시 격리·수리할 때만.
> **prior-first**([[feedback-kill-measure-first-20260702]]): 자료조사→이론값(prior)으로 채움→shadow 매매로 조정.
>
> **기록 계약(대표님 2026-07-02)**: 이 폴더 하나만 정독해도 매매 흐름이 보이게 — 전략별로
> `research/`(자료조사·출처 인용) → `plan/`(구현계획) → `result.md`(완성 결과: 커밋·테스트·shadow 성과)
> 3단을 반드시 채운다. 말로만 하고 파일 미기록 = 안 한 것.

---

## 1. 전략이란 — L1 완결 선언 (2026-07-03 R-트랙 확정)

> **아키텍처 확정(대표님 2026-07-03 — SSOT = `docs/phases_detail.md` §R)**: 전략과 발주는 분리 유지.
> **L1 전략**(선언 StrategySpec + 순수 결정함수: 무엇을·언제·얼마나) / **L2 포트폴리오**(전략-불문
> 하드블록: 해도 되나) / **L3 실행**(단일 발주 경로 order_loop/shadow: 어떻게). 불변식 5 — 전략은 주문을
> 모른다 · 실행은 전략을 모른다 · 리스크 한도는 전략 위 · 정체성 키=strategy_id 단일 · 같은 기하 계산은
> 한 곳. 목표 계약 표의 분산 축(트리거 기하·확인)은 **R2(2026-07-03 완료)**에서 StrategySpec 레지스트리
> 파생 단일 소스로 흡수됨(watcher._PLAYBOOK_SPEC·thesis_classifier._SCENARIO_GEOMETRY·activation_policy.
> by_playbook 3 테이블 → `strategy_spec.derive_*` 파생). 진입 사다리/구조 스톱/동적 수정은 **R3**(TradePlan)으로 귀속.

2026-07-02 전면감사 실측: 현재 "전략"은 클래스가 아니라 **8개 분산 문자열 매핑 테이블**이고,
차별화는 진입 앞단(트리거 기하·activation·무효화)에만 존재 — 관리(스톱/TP/사이징)는 전 전략 단일 글로벌.
(`watcher.py:37 _PLAYBOOK_SPEC` · `thesis_classifier.py:37` · `activation_policy.py:41` ·
`models.py:62 ManageParams` 글로벌 1개 · `Position`에 playbook 필드 없음)

**목표 계약 — 전략 1개 = 선언 단위 1개(StrategySpec)**:

| 축 | 내용 | 현 위치(분산) |
|---|---|---|
| 선별 | 이 전략 후보를 만드는 엔진 셋(specialist/enrich) | engine_registry + adapters |
| 트리거 기하 | archetype(BREAKOUT/RECLAIM/PULLBACK/…)·레벨 소스 체인·chase band | ✅ R2 흡수 = StrategySpec.trigger_chain (파생 → watcher._PLAYBOOK_SPEC) |
| 확인 조건 | activation_required 토큰(rvol_confirm·orb_hold…) | ✅ R2 흡수 = StrategySpec.activation_required (파생 → activation_policy.by_playbook) |
| 무효화 | thesis별 invalidation 토큰 | thesis_classifier |
| **관리(신설)** | 전략별 ManageParams(tp1/tp2/trail)·time-stop·스톱 소스 | 現 글로벌 1개 → 차등 훅 신설 |
| **사이징(신설)** | conviction grade(A/B/C)→리스크 배수 | 現 고정 1%R + 상시 ENTER_SMALL 버그 |
| 컨텍스트 | 요구 시장상황 축(레짐·시간대·breadth) — 소프트 가중 | 現 배선 없음 |
| enabled | **기본 true** · false=격리·수리 중 | 現 스캐너 토글만(SCAN_DISABLED_ENGINES) |
| 측정 | setup_archetype cohort net-R (이미 관통) | trade_journal_cohort ✅ |

## 2. 공통 능력(capability) — 전략 아님 (2026-07-03 R0 재분류)

> S00/S0D는 개별 매매 전략이 아니라 **전 전략이 공유하는 L1 기반 능력**이다. 전략 카탈로그(S##)와
> 분리해 여기 둔다 — "전략"의 외연을 흐리지 않기 위함(R-트랙 진단 6). 폴더는 이력 보존을 위해 유지.

| ID | 능력 | 상태 |
|---|---|---|
| **S00** | graded conviction 사이징 + StrategySpec 레지스트리 + 관리 차등 훅 | 🟢 완료 — shadow 조정 단계(P0~P5 ✅·`S00_common/result.md`) |
| **S0D** | 동적 진입·청산 계획(구조 스톱·1차/2차 사다리·선제 손절·2차 앞당김) — **R3에서 TradePlan으로 귀속** | D0·D1 ✅ / D3(사다리)=R3 계약 위에서 |

## 2b. 전략 카탈로그 · 진행 상태

> 상태: ⬜ 미착수 · 🔍 자료조사 · 📐 구현계획 · 🔨 구현 · 🟢 shadow 가동(조정 중) · ✅ result 기록

| ID | 전략 | 현 playbook 매핑 | 상태 | enabled |
|---|---|---|---|---|
| S01 | ORB 돌파 (개장 레인지 돌파 단타) | INTRADAY_ORB | 📐 plan ✅(`S01_orb/plan/01_s01_plan.md` — 5m primary·EOD 15:19·09:06 슬롯·S03 분리)→🔨 Q0/Q1/Q2 ✅ | true |
| S02 | VWAP 리클레임 (단타 회복 매수) | INTRADAY_VWAP_RECLAIM | ⬜ | true |
| S03 | 눌림목 매수 (지지 되돌림, 단타/스윙) | INTRADAY_PULLBACK_RETEST / SWING_PULLBACK_BUY | ⬜ | true |
| S04 | 스윙 돌파 (저항 돌파 보유) | SWING_BREAKOUT | ⬜ | true |
| S05 | 모멘텀 추격 (강세 지속 단타) | INTRADAY_MOMENTUM_CHASE | ⬜ | true |
| S06 | 추세추종 스윙 | SWING_TREND_FOLLOW | ⬜ | true |
| S07 | 갭 되돌림 | EVENT_GAP_FILL | ⬜ | true |
| S08 | 이벤트 연속 (뉴스/공시 모멘텀) | EVENT_CONTINUATION | ⬜ | true |

- 신규 전략 추가 = **strategy_spec 레지스트리 1곳**(StrategySpec 등록: playbook·archetype·trigger_chain·
  activation_required + 관리/사이징 오버라이드) + `tests/unit/test_entry_authority_firewall.py` firewall 핀을
  같은 커밋에서 갱신(진입 권한 부여·차단 아님·diff 가시화). R2 이후 트리거 기하·확인 조건은 레지스트리
  파생이라 watcher/thesis_classifier/activation_policy 를 손댈 필요 없다(단일 소스). 새 S## 폴더
  (research→plan→result)는 근거 이력용.

## 3. 작업 순서 (prior-first)

1. **S00 공통 기반 먼저** (알파-살 A와 동일 트랙) — graded conviction 입력·등급→사이징 매핑·전략별
   관리 차등 훅·S1 버그 수정(rr_ratio=None 상시 반토막·MTF 패널티 하드코딩·shadow 리스크게이트).
   S00 없이는 전략별 차등이 실릴 곳이 없다(감사 결론).
2. S01~S08 전략별: research(이론 prior+출처) → plan → 구현 → **shadow 가동(enabled=true)** →
   cohort net-R로 prior 조정 → result.md 박제.
3. 성과 부진 전략 = enabled=false 격리 → 수리(research/plan 갱신) → 재가동.

## 3.5 S00 자료조사 완료 요지 (2026-07-02 · 상세 = S00_common/research/01~04)

- **①크립토 자매봇**(내부 1차): 이식 패턴 4 — 등급=사이즈 tier(차단은 하드플로어만)·scout floor
  (1/8 Kelly·死의 나선 차단)·net-R cell Kelly 위생·2-Stage prior 규율. 수치는 전원 KR 재도출.
- **②사이징 문헌**: 등급=사이즈 이전에 자격 게이트(REJECT 먼저)·실무 envelope 0.25~1%/스프레드 2~4배
  → prior A=1.5×/B=1.0×/C=0.5×(base 0.5%)·Kelly는 ¼ ceiling sanity-check만·이산 3등급(연속 점수 금지)·
  KR 신규 반영=±30% 갭 명목 캡 ≤10%+VI 슬리피지.
- **③진입 기하**: 현 상수 3%/1.5%/1% **전부 유지 판정**(반박 근거 없음)·**ORB 15분→5분이 유일한 1차
  직접 반박**(Sharpe 2.81 vs 1.43·KR 개장 노이즈 미검증→shadow 병행 측정)·갭 분류=ATR 배수·
  KOSPI200 daytime reversal(KR 1차) = 대형주 갭 fade 지지.
- **④레짐 컨텍스트**: vol-targeting이 학술 최강(1순위 배선·Sharpe ~2배)·BEAR=돌파 ×0.5~0.7 감쇠
  (0 금지·소프트만)·주도 섹터 ×1.1~1.3·테마 클러스터 2번째부터 사이징 체감·수급=스윙만(일간 ≈0).
- **plan 확정(2026-07-02·`S00_common/plan/01_s00_plan.md`)**: C급=scout floor 0.5×(REJECT 아님 —
  死의 나선 차단·shadow 비용 가상)·ORB 5분=S01 이관·등급 입력 5축(confluence·rvol밴드·trend·확장도·
  레짐 정합, 전부 실존 신호) 결정론 점수→A/B/C. 페이즈 P0(왜곡 제거)→P1(StrategySpec overlay)→
  P2(등급 사이징=rr_ratio 버그 구조 해소)→P3(vol-target+레짐 소프트 곱셈 체인)→P4(관리 차등 훅)→P5(검수).

## 3.7 발굴 백로그 (대화·검수·측정에서 표면화 — 담당 트랙에 배정)

- [ ] **단타 전략 EOD 마감 규칙**(S01 착수 시 최우선): INTRADAY_* 포지션의 장마감 청산/축소 —
  현재는 단타도 트레일로 오버나이트 가능 = 단타 shadow 성적 오염 경로(ORB 논문 규칙=EOD·research 03).
  단타/스윙 관리 차등의 첫 실값(S00 P4 훅에 채움).
- [ ] **sleeve 라우팅·자본 분리**(AB-0009·multi-sleeve): eligible_sleeves 라벨→트레이더 소비
  (단타/스윙 독립 슬롯·예산) — flow/MULTI_SLEEVE_BOOK 배선 미완분.
- [ ] **전략 생애주기 v2**(S01~S08 baseline 측정 후): 장중 전략 재배정·secondary playbook 폴백
  (돌파 실패→눌림 재진입)·한 종목 복수 전략 동시 arm — 지금 넣으면 측정 귀속 오염이라 의도적 후순위.
- [ ] **장중 시나리오/레벨 갱신**: 11:30 이후 고정 문제 — 데이터 계층(웹소켓/분봉)과 묶어 설계.

## 4. 근거 문서

- 2026-07-02 전면감사 5보고서(진입경로·전략구조·스캐너점수·하드코딩·측정폐회로) — 세션 기록·STATUS 커서.
- 상위 SSOT: `flow/00_OVERVIEW.md`(뼈대) · memory `project-kr-alpha-flesh-track-20260630`(A~E 살 프로그램).
- 측정 백엔드: `flow/10_exit_attribution/`(trade_events→cohort net-R) — 전략별 성과 귀속 이미 배선.
