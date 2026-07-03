# Multi-Sleeve Book 아키텍처 — 이론 설계 (AB-0009 확장)

> **상태: 이론 설계 박제 · 미구현.** 뼈대 통합 트랙의 "이론-완벽 설계 먼저 → 갈아엎기 → 봇 가동 후
> 스치값 튜닝" 철학에 따른 **theory-complete + 실매매경로 배선** 설계. 관찰-전용(measure-first 옛
> 철학)이 **아님** — 이 시스템은 켜는 순간 실제 결정을 내린다. 스치값(가중·임계)만 봇 가동 후 실데이터로
> 튜닝(research prior로 시작, 0/off 묵힘 금지). order-path 구현 = attended + 봇 가동 게이트.
> 작성 2026-06-23 (대표님 attended 설계 세션). 근거 = 본문 §10 출처(LEAN·nautilus·pod-shop 실무).
>
> **위치**: 진입-측 디테일(확신도×과열도·candidate_type 차별화)은
> [`08_entry_execution/plan/entry_matrix_policy.md`](08_entry_execution/plan/entry_matrix_policy.md).
> 이 문서는 그 위 **상위 아키텍처**(sleeve 분리·자본배분·포지션 키잉·승격). 둘은 슬롯으로 연결.

---

## 0. 모토 · 목표

**"안정적 고수익 — 비대칭 공격 자동매매."** 승률 100%(불가능)가 아니라 **높은 기댓값 × 통제된
드로다운 × 복리.** 공격성은 **비대칭**: 승자에게 공격적, 패자에게 무자비. 인간이 못 하는 매 틱 데이터
처리로 **규율적 집행**(클레어보이언스 아님 — 사전정의·측정된 규칙을 감정 없이 집행).

---

## 1. 아키텍처

```
[공유 스캐너 펀넬]  ── 쓰레기만 거름(soft-gate) → "좋은 종목" 큰 후보군 (수백)
        │  데이터수집(universe·datasources·gates) 공유, 복제 금지
        │
        ├──→ [DAY sleeve]   day 가중치로 선별 → 단타 진입·관리·청산·자기 데이터 축적
        └──→ [SWING sleeve] swing 가중치로 선별 → 스윙 진입·관리·청산·자기 데이터 축적
                │  선별·실행만 포크 (LEAN: 공유 universe → 독립 alpha)
                │
        [포지션 회계]  (종목 × sleeve) 가상원장 · 단일계좌 · KIS 단일합산과 reconcile
                │     (nautilus NETTING `{instrument}-{sleeve}`)
                │
        [글로벌 거버너]  계좌단위: kill / gross / daily-loss / 종목별 합산 cap
                          동적 자본배분: risk-parity 베이스 + ¼-Kelly 엣지틸트
                                        + 레짐 조건화 + 드로다운 즉시회수 (일 리밸런스)
```

레이어 분할선: **데이터수집 = 공유. 선별·실행 = sleeve 포크. 안전·자본 = 글로벌 1개.**

---

## 2. 불변식 (9 원리 — 위반 시 설계 무효)

| # | 원리 | 강제 |
|---|---|---|
| 1 | 단일계좌 multi-sleeve | 계좌분리 금지. (종목×sleeve) 가상원장으로 분리 |
| 2 | 공유펀넬 → sleeve 포크 | 데이터수집 공유(복제 금지), 선별·실행만 포크 |
| 3 | 진입 문턱 = 쓰레기 거르기만 | 전략신호는 soft-gate(하드차단 금지). 선별은 타이밍·관리로 |
| 4 | 진입 = 계획된 분할 | tranche 사전약정·anti-martingale(q1≥q2≥q3)·총 ≤1R·단일 stop |
| 5 | 관리 = 매 틱 재평가 + ratchet | 결정 latch 금지. reference만 단조(raise-only) 이동 |
| 6 | 무효화 = 확인기반 | 종가+거래량+버퍼. 단 넓은 stop=사이즈↓ + 재난 backstop + 측정 |
| 7 | 자본배분 = 리스크·엣지·레짐·드로다운 | 최근 P&L 추종 금지(레짐 mean-reversion 블로업) |
| 8 | 승격 = 비대칭 | 승자만 공격적 승격. 패자 라벨갈이 금지. 스타일 진입시 확정 |
| 9 | theory-complete + 실경로 배선 | 관찰-전용 금지. 스치값만 봇 가동 후 실데이터 튜닝 |

---

## 3. 확정 결정 (owner, 2026-06-23)

### (a) 동적 메타-배분기 [확정]
- **베이스 = Equal Risk Contribution(risk-parity)**: 각 sleeve가 *동일 리스크 기여*가 되도록 사이징.
  notional dollar risk 기준(자본·마진 아님 — pod-shop 표준). 변동성 큰 sleeve의 지배 차단.
- **틸트 = ¼-Kelly × 위험조정 엣지**: 비상관 가정 시 Kelly ≈ Sharpe 비례. 엣지 = sleeve cohort
  expectancy_R/SQN([[trade_journal_cohort]]). fractional(¼)로 공격성 제어·파산 회피.
- **레짐 조건화**: 추세장→swing 비중↑ / 횡보·변동장→day 비중↑. 입력 = [[market_context]]
  (trend_state·volatility_state·kospi_regime). "최근 성과 추종"이 아니라 "지금 어느 엣지가 살아있나".
- **드로다운 즉시회수 (비대칭·지배 레버)**: sleeve가 드로다운 한도 도달 → 자본 즉시 축소.
  승자 추가보다 패자 컷이 우선(pod-shop 무관용). [[portfolio_allocator]]의 drawdown throttle 확장.
- **리밸런스 = 일 단위** (연속 아님 — 회전비용/whipsaw 회피). per-sleeve min/max bounded.
- 스치값(목표 리스크·Kelly 분수·레짐 틸트 폭·드로다운 한도·min/max)= research prior 시작, 봇 가동 후 튜닝.

### (b) 종목 충돌 = 공존 + 글로벌 종목 cap [확정]
- **공존**: 같은 종목을 day·swing이 **별개 논리 포지션**으로 보유([[position_ownership]] (종목×sleeve)).
  독립성·승격 자연. nautilus NETTING `{instrument}-{sleeve}` 패턴.
- **글로벌 종목 cap**: 거버너가 *종목별 합산 노출 상한*을 강제 — 두 sleeve가 한 종목에 동시 집중해도
  계좌 단일종목 리스크가 한도 초과 못 함(공존의 대가=집중리스크를 글로벌에서 통제).
- 대가: 체결→sleeve 귀속 reconciliation 복잡도(§4-D, 최난관).

---

## 4. 핵심 메커니즘

### A. `sleeve_id` 관통
신규 차원을 전 경로에 threading: 후보 라우팅 → 포지션 키 → cohort 태그 → 자본예산. style(DAY/SWING)
substrate는 이미 있음(`candidate_schema.py` STYLES, thesis_classifier 도출) — trader-side 소비처가 0인 게 갭.

### B. 스코어링 포크 (day/swing profile)
현재 `candidate_ranker.py:229-231`에서 `context_score == intraday_potential_score ==
swing_context_score == scout_score`(동일 복사) = 빈 껍데기 포크. day_profile·swing_profile 가중치로
**실제 분리** 스코어링. 진입-측 확신도×과열도 매트릭스는 entry_matrix_policy.md §D 배선과 연결.
가중치 = research prior → 봇 가동 후 튜닝(원칙 G·9). family={} 옛 규율은 "관찰만 하고 off"가 아니라
"검증 전 *손추측* 가중 금지"였음 — research prior는 손추측 아님(backtest 근거).

### C. sleeve 실행
각 sleeve가 자기 candidate_type별 활성화·진입 geometry(이미 차별화: ORB/VWAP/breakout/pullback,
entry_matrix_policy §F) + 자기 보유기간·청산 정책(DAY=장마감 flat SESSION_FORCED_FLAT / SWING=수일).

### D. (종목×sleeve) 포지션 원장 + KIS reconcile  ★최난관
KIS는 종목당 **단일 합산 포지션**만 보고(sleeve 무인지). 엔진이 체결을 **원래 주문 낸 sleeve로 귀속**
(order_state_machine/order_reconciler가 주문→sleeve 추적 → 체결 라우팅). 부분체결·수동개입이 난점.
nautilus가 production으로 푼 ExecutionEngine reconciliation 패턴 참조(§10). position_ownership을
봇-vs-외부 → +sleeve로 확장.

### E. 승격 (비대칭·승자전용)
- **허용**: 수익 중 포지션의 sleeve_id 재배정(day→swing) — broker 주문 0, 내부 원장 이체 + 관리권을
  swing 규칙으로 이관. `architecture.md` 규칙 7(수익 단타 잔량만 EXTEND/PROMOTE_TO_SWING).
- **금지**: 손실 포지션의 라벨갈이(단타 물림 → 스윙 전환). `architecture.md` 규칙 6. 손실회피 라벨갈이
  = 계좌 1번 킬러. 스타일은 **진입 시점 확정**(사후 전환 금지).

### F. 계획된 분할매수
[[tranche_plan]] (`engine/entry/tranche_plan.py`, 이미 pure 구현): 1·2·3차 가격·수량·단일 stop을
첫 체결 *전* 전량 확정. NON-INCREASING(anti-martingale). 총리스크 1R 사전고정. 낮은 트랜치는 풀백
LIMIT 대기. PLAN_INVALIDATED로 미체결 회수. order-path 배선만 남음(attended).

### G. 관리 = 연속 재평가 + ratchet 기준선
- 관리 결정 = `f(현재상태)` **매 틱 재계산**(LEAN ManageRisk 패턴 — 진입 1회 결정 아님). 한 번 "홀드"가
  latch되면 망함.
- latch되는 건 오직 **ratcheting reference**: raise-only stop·MFE high-water·breakeven arm
  ([[stop_manager]] arm_breakeven_stop·chandelier·롱 stop raise-only — 이미 pure).
- order_loop 4-phase 분해(`3f618b6` 완료)가 이 연속 재평가 manage 루프의 선결(PROTECT phase가 깨끗이 분리됨).

### H. 확인기반 무효화 (4조건 — 위반 시 블로업)
[[invalidation]] (이미 tri-state·종가vs장중·`support_break_buffer_pct=0.5`·지지 zone lo/hi)에
다음을 배선:
1. **확인 = 사전정의 규칙** ("zone_lo 종가이탈 ∧ 하락거래량 > X배", 진입시 약정). 즉석 재량 금지.
2. **넓은 stop = 작은 사이즈** (여유의 대가로 수량↓ → 최악 갭이탈도 ≤1R).
3. **하드 재난 backstop** (확인 stop 아래 갭/하한가/뉴스 절대 stop — 무한손실 차단).
4. **엣지 측정** ([[support_zone_state]] cohort: hold/broken/reclaim) — 확인전략이 손절보다 net 나은지
   봇 가동 후 데이터로 입증·튜닝. "선에서 반등하더라"는 생존편향 → cohort가 정직하게 셈.
거래량 판별 substrate: `volume_surge`·`execution_strength`·`reversal_confirmation`.

---

## 5. 안전 불변식 (글로벌 거버너 — 비타협)

- **계좌단위 GLOBAL** (sleeve별로 쪼개지 않음): kill_switch · gross exposure cap · daily-loss limit ·
  naked guard · **종목별 합산 노출 cap**. 두 sleeve가 각자 "내 한도 안"이어도 계좌 합산이 터지면 안 됨.
- env 방화벽 불변: 단일 프로세스 shadow(실거래 키·모의계좌X·ENABLE_TRADING off) → live(키 교체+플립).
  거래 가능 키 2개 동시 주입 금지(보안 규칙) → 계좌분리 안 하는 또 다른 이유.
- order-path 변경 = `/codex-safety`+`/codex-redteam` 의무(검수 강도 최상). live 자본 게이트.

---

## 6. V3 substrate 매핑

| 요소 | 기존 | 갭 |
|---|---|---|
| 공유펀넬·INTRADAY/SWING 분류 | discovery/·candidate_type_classifier | — |
| 계획 분할 | entry/tranche_plan.py | order-path 배선 |
| 매 틱 무효화 | watch/invalidation.py (tri-state·buffer) | 확인규칙+사이즈↓+backstop 배선 |
| ratchet stop | stop_manager·chandelier·롱 raise-only | manage 루프 연결 |
| 지지 zone·거래량 판별 | support_zone_lo/hi·volume_surge·execution_strength | — |
| 자본배분 토대 | portfolio_allocator(드로다운스로틀·R예산)·liquidity cap | sleeve 위 메타-배분기 |
| 레짐 | market_context(trend/vol/kospi_regime) | 배분 입력 연결 |
| 측정 | trade_journal·trade_journal_cohort·support_zone_state·reject_tracker | sleeve cohort 태그 |
| 포지션 소유 | position_ownership(봇-vs-외부) | +sleeve 확장·KIS reconcile ★ |
| 스코어링 포크 | candidate_ranker(필드만 분리) | day/swing 실제 가중 (동일복사 해소) |
| 진입 매트릭스 | entry_matrix_policy.md(설계 박제) | 확신도×과열도 trader-side 배선 |

---

## 7. 구현 순서 (전부 봇-off 이론-완벽 + 실경로 배선)

> ⚠️ **순서표 stale 주의(2026-07-03 R0 정정)**: 이 표는 2026-06-23 기준. 이후 `flow/13_strategies`가 표
> 밖에서 진행됨 — shadow 실매매 가동(D0 faithful-shadow), tranche 배선(단계 3 일부)은 R-트랙 R3(TradePlan
> 단일화, `docs/phases_detail.md` §R) 계약 위에서 진행. 단계 6의 `/codex-safety`는 폐기(⛔Codex 2026-06-28)
> → 자체 스택 최상 검수로 대체. 이 표와 R-트랙이 교차하면 **R-트랙 우선**.

| 단계 | 내용 | 게이트 |
|---|---|---|
| **0 ✅** | order_loop 4-phase 분해 (`3f618b6`, manage tick 분리 = sleeve 끼우기 선결) | 봇-off 완료 |
| **1** | 이 설계문서 락 (이론 완성·2 결정 확정) | 봇-off, 코드0 ← *현재* |
| **2** | sleeve_id 관통 + 스코어링 포크(동일복사 해소) + 메타-배분기 확장 | 봇-off, 실경로 배선 |
| **3** | (종목×sleeve) 원장+KIS reconcile · tranche 배선 · 확인무효화 · 연속재평가 manage · 승격 | 봇-off 구현, order-path |
| **4** | 봇-on shadow — 새 시스템 실매매 → 실데이터 | 모의계좌X·키만 |
| **5** | 스치값 사후 튜닝 (research prior → 실데이터 보정) | shadow 데이터 |
| **6** | live — /codex-safety 통과 + env 키 교체 + 플립 | 실자본 게이트 |

---

## 8. 잔여 리스크 (정직)

1. **§4-D (sleeve reconciliation)이 최난관·최위험**: KIS 단일합산 ↔ (종목×sleeve) 귀속. 부분체결·수동개입
   엣지케이스. order-path → /codex-safety 필수.
2. **확인기반 stop의 엣지 미입증**: 가설일 뿐 — §4-H 측정(support_zone_state cohort)으로 봇 가동 후 입증·튜닝.
   생존편향 경고 유효("선에서 반등"은 기억 아닌 데이터로).
3. **메타-배분기 자체 과적합**: 잘못 튜닝(최근 P&L 추종)하면 레짐 전환에 몰빵 → 느리고·bounded·드로다운
   비대칭·일 리밸런스로 제어. 배분기도 측정 대상.
4. **진입 매트릭스 디테일**은 entry_matrix_policy.md가 SSOT — 이 문서와 같은 트랙(AB-0009)에서 함께 배선.

---

## 9. measure-first 정정 노트 (옛 철학 폐기)

옛 measure-first = "기능 만들되 결정엔 안 넣고(가중치 0/SHADOW) 관찰만 하다 입증 후 배선"(과적합 방지).
**현 뼈대 통합 트랙은 이를 폐기(현행 = prior-first: 이론 prior→shadow 성과 조정)** — 실제 매매 프로세스 자체를 업그레이드(theory-complete + 실경로 배선).
관찰-전용·off 묵힘 금지. 봇 가동 후 튜닝하는 건 **스치값(수치)뿐**이고, 그것도 0이 아니라 research prior로
시작. 시스템은 켜는 순간 실제 결정을 내린다. (원칙 G의 살아있는 부분 = "검증 전 *손추측* 가중 금지" →
research prior + 봇 가동 후 forward 보정으로 충족.)

---

## 10. 출처 (자료조사 2026-06-23, 맹신 금지·실코드/원칙 대조 후 채택)

- LEAN Algorithm Framework — 공유 universe → 독립 alpha → portfolio construction → risk → execution;
  Risk Management = 매 timeslice 재평가(트레일링 reference). https://www.quantconnect.com/docs/v2/writing-algorithms/algorithm-framework/overview
- nautilus_trader — NETTING `{instrument}-{strategy}` (종목×전략) 포지션 키잉, ExecutionEngine이 venue
  단일합산 ↔ 전략별 가상포지션 reconcile. https://nautilustrader.io/docs/nightly/concepts/execution/
- pod-shop 자본배분 — 분권 pod + 중앙 리스크, 성과로 자본 증감, 드로다운 한도시 즉시 회수, Kelly+risk-parity,
  notional dollar risk, 일/주 리밸런스. https://navnoorbawa.substack.com/p/how-multi-strategy-funds-generated · https://oboe.com/learn/managing-multi-strategy-quantitative-funds-6kpdpu/study-guide
- 배분 방법론 — Equal Risk Contribution / Sharpe 가중 / fractional Kelly. https://quantpedia.com/risk-parity-asset-allocation/
- 충돌 — 브로커 레벨 합산(전략레벨 아님), 같은 티커 다전략 충돌. https://blog.traderspost.io/article/can-you-run-two-different-strategy-subscriptions-on-the-same-broker-in-traderspost
