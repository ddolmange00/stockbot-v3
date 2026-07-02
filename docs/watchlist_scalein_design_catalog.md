# 성장·주목 종목 워치리스트 + 스윙 분할진입 — 설계 카탈로그

> **목적**: 대표님이 읽고 "무엇을 어떤 순서로 구현할지" 결정하기 위한 단일 자료.
> **작성 기준**: 8개 카테고리(시나리오 ~120건)를 V3 실코드와 대조한 feasibility 판정 + 안전 stress-test + risk-of-ruin 평가.
> **검증 원칙(원칙 A)**: 본 문서의 load-bearing 사실(하드캡 값·차단 게이트·파서 부재 등)은 작성 직전 실코드 grep/Read로 1차 출처 확인함. 추정값 없음.
> **측정-우선(원칙 G)**: 모든 신규 신호·승격·트랜치 가중은 reject_tracker forward verdict로 **측정한 뒤** 본채택한다. 측정 전 임의 가중 금지.

---

## ★ 0. 센터피스 — 지속 워치리스트 추적 시스템 (멀티데이 thesis)

이 문서의 중심이자 **V3 최대 구조적 갭**이다. 오너 전략의 핵심:

> "가격 저렴 + 뉴스 양호 + 재무 탄탄한데 차트만 약한 소형 성장주 수십 종목을, 며칠~몇 주 동안
> watching 상태로 추적하다가 차트·거래량이 무르익으면 진입한다."

### 0.1 지금 V3가 할 수 있는 것 (실코드 확인)

| 기존 인프라 | 위치 | 무엇을 함 |
|---|---|---|
| CandidateReloader | `observe_loop.py:387-446` | shared/candidates/ mtime 변화 감지 → 라이브 재로드, 캐시로 restart 후 stale-boot 복귀 방지 |
| 만료 후보 차단 (C1) | `order_loop.py:2261` + `is_expired` | expires_at < now → 신규진입 skip (보유 관리는 독립 유지) |
| ActivationEngine 3-state | `activation_engine.py:56-91` | CONTEXT_ONLY → ACTIVATION_PENDING → ACTIVATED, REQUIRED_ALL 게이트 |
| position_store (durable) | `position_store.py:111-193` | Position + OpenBuyIntent + daily P&L 영속 |
| reject_tracker forward verdict | `reject_tracker/` | reject-decision 단위 over-filter 측정 (look-ahead safe) |

### 0.2 무엇이 없는가 (= 신설 대상)

V3의 후보는 **일일 무상태 파일**이다. `scan_orchestrator`가 매 스캔마다 어제 파일을 덮어쓰고,
`ActivationState`는 **per-tick 재평가**(영속 없음, `activation_engine.py:56-91`)이며,
`position_store`는 **Position + OpenBuyIntent + daily P&L만** 저장한다 — `thesis` / `days_tracked` /
`first_seen` / 트랜치 계획 필드가 **전무**(grep 0건 확인).

즉 "어제 watching이던 종목"은 오늘 스캔에 없으면 carryover 없이 사라진다. 멀티데이 thesis 영속이
V3 전 아키텍처(무상태 후보 파일 + per-tick activation + Position-only durable store)에 **역행**한다.

### 0.3 기존 위에 신설할 것 (요약)

| 신설 모듈 | 토대로 삼는 기존 | 핵심 |
|---|---|---|
| **durable watchlist store** | position_store 패턴 | thesis 영속(first_seen·days_tracked·재스코어), 프로세스 경계(shared 파일 only) 준수 |
| **watching→ready→retired 상태머신** | ActivationEngine 3-state | per-tick 평가 위에 cross-day 영속 레이어 |
| **cross-day 재로드 파이프라인** | CandidateReloader | 어제 PENDING thesis를 오늘 스캔과 병합 (over-filter 측정으로 감시) |
| **thesis-cohort forward 측정** | reject_tracker / tag_verdict | "첫 watching일 기준 N일 후 edge" 측정 (decision-level → thesis-lifetime-level 확장) |

> **불변식**: thesis 폐기 ≠ 강제매도. 워치리스트에서 빠진 종목은 **신규진입만 멈추고**(fail-safe PAUSE),
> 보유 포지션은 스톱·청산룰로 **정상 관리**된다. 이건 이미 코드가 보장(`order_loop.py:2080`, managed 독립).

---

## ⚠️ 1. risk-of-ruin 경고 — 마틴게일 더블다운 + 단일종목 50% 집중

> **결론(정량): 오너 "초안"의 `1x → 2x → 4x`(누적 7x, 한 종목 시드 50%) = 교과서적 마틴게일.
> 채택 금지를 권고한다.**

### 1.1 왜 위험한가

```
패배 경로:  100원 1주 (stop 90)
            ↓ 95원 2주
            ↓ 92원 4주   →  VWAP ≈ 94원, 총 7주, 총 risk = 28원 (= 단일진입 1R의 2.8배)
```

- **마틴게일은 좌측꼬리에서 베팅이 손실과 함께 커진다.** value trap 한 종목 -50%만으로 **자본 -25%**,
  상폐(-100%)면 **자본 -50%를 단일 사건으로** 잃는다.
- **오너 표적이 value trap 표면과 겹친다**: "저가 + 양호한 뉴스 + 약한 차트"는 분식·구조적 쇠퇴·상폐
  종목의 표면 프로파일과 동일 → **좌측꼬리 확률이 평균 종목보다 높다.**
- **누적 드로다운 circuit-breaker가 코드에 없다.** `daily_loss_limit(-2%)`은 매 거래일 리셋되는 세션
  게이트라(`order_loop.py:1915-1917`) 신규진입만 막고, `-2%/일 × 10일 = -18%`가 무차단으로 쌓인다.

### 1.2 지금 코드가 안전한 유일한 이유

**위험한 부분이 전부 미구현(GAP)이기 때문이다.** 마틴게일을 실행할 경로 자체가 없다:

| 구조적 차단막 | 위치 | 효과 |
|---|---|---|
| `DUPLICATE_POSITION` 하드블록 | `risk_engine.py:168-173` | 같은 심볼 재진입(2차/3차) 구조적 불가 |
| scale-in `deliberately absent` | `position_manager.py:21`, `models.py:24-27` | 손실 중 물타기 코드 없음 |
| EntryAction enum에 ADD/SCALE_IN 없음 | `entry_decision_schema.py:44-51` | 추가진입 액션 미정의 |
| `max_position_pct = 20%` | `risk_sizer.py:55,137-148` | 단일 명목 캡 (50% 집중은 sizer가 잘라냄) |
| `liquidation_buffer = 3%` | `risk_engine.py:228-244` | 노출 > 97% 차단 |
| long-only (마진·공매도 부재) | architecture | 음수자본(파산) 구조 불가 |

> **핵심 진실**: 그 부분을 **켜는 순간 모든 플로어가 무력화**된다. 현재 시스템의 risk-of-ruin은
> **LOW~MODERATE**이고, 오너 "초안"(증가형 트랜치 + 50% 집중)은 **HIGH**다.

### 1.3 안티마틴게일 대안 (권장)

| 원칙 | 내용 |
|---|---|
| **1차를 가장 크게** | 계획 총리스크의 ~60%를 1차에. 추가 트랜치는 **수익 중에만**(불타기, architecture #5). |
| **총리스크 사전 고정** | 진입 전 전체 종목 총리스크를 고정. 각 트랜치는 그 예산 안에서 분할(후속이 더 작아짐, per-tranche equal-R). |
| **하드 플로어 유지** | 합성스톱 raise-only 그대로. 갭/유동성 위험에 대해 **notional 20% 캡을 절대 풀지 말 것**. |
| **집중 상향은 측정 후에만** | 20% → 25~30%는 forward verdict가 DSR>0.95로 edge 유의 판정한 뒤에만. **50%는 불가**(원칙 G). |

### 1.4 실거래 전 측정 신뢰 보강 (필수)

1. **증권거래세율 PLACEHOLDER → 실값 확정** (`cost_model`).
2. **size-aware slippage를 측정 기본값으로 승격** — 현재 고정 5bps라 소형주 유동성·갭 비용을 **0으로 측정**(거짓 안전신호, 원칙 G 위반 소지).
3. **누적 자본 드로다운 circuit-breaker 추가** — 세션 리셋 daily 게이트와 별개로 `-X% 누적 시 신규진입 전면 정지`.

---

## 2. 카테고리별 feasibility 요약

> 범례: ✅ 기존 인프라로 가능 · 🔧 신규 모듈 필요 · ⚠️ 안전규칙 정면충돌 · ❌ 불가
> (전 카테고리 ❌ = 0건. 즉 "절대 불가"는 없으나, ⚠️는 안전레이어 재설계 없이는 켜면 안 됨.)

| 카테고리 | ✅ | 🔧 | ⚠️ | ❌ | 한 줄 진단 |
|---|---:|---:|---:|---:|---|
| **★ 지속 워치리스트 추적 (센터피스)** | 4 | 11 | 3 | 0 | thesis 영속 레이어 전무 = 최대 갭. 토대=WL-01 상태머신 |
| 성장·주목 종목 발굴 | 10 | 5 | 3 | 0 | 단일진입 경로는 대부분 완성. 멀티트랜치/집중만 ⚠️ |
| 분할 진입 (scale-in) | 4 | 7 | 4 | 0 | 멀티트랜치 진입 경로 자체가 없음 |
| 스톱·플로어·갭 리스크 | 12 | 1 | 3 | 0 | 단일종목 갭/스톱 방어는 견고. 더블다운만 ⚠️ |
| 자본 배분 (단일 동적 풀) | 0 | 11 | 5 | 0 | 현금 회계가 tot_evlu_amt만 봄 (ord_psbl_cash 파서 0) |
| 레짐·지지대·타이밍 | 11 | 1 | 2 | 0 | 게이트는 코드로 구현됨. resting-limit 미배선 |
| 확신 재평가·능동 관리 | 9 | 7 | 2 | 0 | 관리경로 입력 채널(C1b/C1c) 부재 |
| 포지션 생애주기·측정 | 8 | 5 | 3 | 0 | 측정 substrate는 깊음. Position 단일트랜치 제약이 루트 블로커 |
| **합계** | **58** | **48** | **25** | **0** | |

### 2.1 ★ 지속 워치리스트 추적 — top 우선순위

1. **WL-01** durable thesis store + watching→ready→retired 상태머신 — WL-02/10/14/16/18 전부의 토대(L). reject_tracker로 thesis-cohort forward 측정(prior-first 조정 입력).
2. **WL-03/04/17** 계획 트랜치 추가진입 경로 — EntryAction enum 확장 + DUPLICATE_POSITION 화이트리스트 + 총리스크 cross-tranche 집계. '계획 분할 vs 물타기' 경계를 raise-only·thesis-active·수익구간 가드로 정직 분리.
3. **WL-05/06/07** per-name 리스크 상한 + 단일 동적 풀 회계 + risk-of-ruin/CVaR 검증.

| ✅ 즉시 가능 | 🔧 신규 | ⚠️ 안전충돌 |
|---|---|---|
| WL-11 라이브 재로드 · WL-12 만료/STALE · WL-13 과확장 캡 · WL-15 스프레드/유동성 | WL-01/02/06/07/08/09/10/14/16/18 + WL-03 | WL-04 평단하락 트랜치 · WL-05 더블다운+50% · WL-17 중복차단 우회 |

### 2.2 성장·주목 종목 발굴 — top 우선순위

1. **GROWTH-18** resting-limit 실행 배선 — EntryDecider는 `ENTER_LIMIT_PULLBACK`을 내지만 라이브 order_tick은 **MARKET BUY만** 제출(S5). 최저충돌·최고레버리지 빌드.
2. **GROWTH-09 (C1b/C1c)** safe-direction 양방향 제어 — discord→trader 이벤트 emit + 소비를 **entry-veto / pause / stop-tighten 만**(강제매도·SL완화 절대 금지). /codex-safety 필수.
3. **GROWTH-14/06** 동적 풀 차감 + 포트폴리오 gross-exposure 캡.

| ✅ 즉시 가능 | 🔧 신규 | ⚠️ 안전충돌 |
|---|---|---|
| GROWTH-01/02/08/10/11/12/13/15/16 (단일진입·value-trap 차단·부분체결 보호·daily-loss) | GROWTH-03/07/09/14/17/18 | GROWTH-04 2차 트랜치 · GROWTH-05 손실 더블다운 · GROWTH-06 50% 집중 |

### 2.3 분할 진입 (scale-in) — top 우선순위

1. **SI-01** 멀티-트랜치 상태기계 + combined 래더 리스크 예산 회계 — 1차 진입 前 전체 트랜치 가격·총수량·단일 combined 스톱·총 KRW 리스크 예산 고정, `sum(qty_i × (entry_i − fixed_stop)) ≤ 예산`. SI-02~13의 공통 전제.
2. `_chk_duplicate`/`skip_submit`를 '계획된 동일-ladder 추가'에만 한정 우회하는 화이트리스트 게이트.
3. **SI-03** 안티마틴게일 강제 + 노출-기반 single-name cap.

| ✅ 즉시 가능 | 🔧 신규 | ⚠️ 안전충돌 |
|---|---|---|
| SI-05 advisor 경계 유지 · SI-10 단일주문 부분체결 · SI-12 스톱우선 청산 · SI-14 stale HOLD | SI-01/04/07/09/11/13/15 | SI-02 래더예산 · SI-03 다운마틴게일 · SI-06 re-buy · SI-08 평단게임 |

### 2.4 스톱·플로어·갭 리스크 — top 우선순위

1. **SFG-05/04** 종목당 **누적** 노출 캡(시드 대비, 전 트랜치 합산) — 현재 `max_position_pct`/`liquidation_buffer`/`_chk_duplicate`는 **단일 진입 명목** 기준이라 트랜치 누적 50% + 하한가/상폐 risk-of-ruin을 못 막음. 가장 위험.
2. **SFG-08** priced manage-tick 스파이크 sanity 필터 — `_manage_position`이 `data_ok=True` 하드코딩이라 데이터오류 단일 저가 스파이크가 거짓 stop FULL_EXIT 유발 가능.
3. **SFG-06** 동적 풀 '가용 현금 분모' 명시화.

| ✅ 즉시 가능 | 🔧 신규 | ⚠️ 안전충돌 |
|---|---|---|
| SFG-01/02/03/06/09/10/11/12/13/14/15/16 (합성스톱·갭 첫틱 청산·stale 보호·boot 재무장·trail) | SFG-08 스파이크 필터 | SFG-04 freeze 트랜치 · SFG-05 누적집중 · SFG-07 능동 scale-out·re-buy |

### 2.5 자본 배분 (단일 동적 풀) — top 우선순위

> **근본 결함은 단 하나**: sizing·daily-loss 게이트·풀 게이팅이 전부 `account_equity = tot_evlu_amt`
> (총평가금액, MTM 변동)만 본다.
> ⚠️ **엔드포인트 정정(A4 probe 확정)**: `ord_psbl_cash`(주문가능현금=broker-authoritative orderable)는
> **inquire-balance에 없다 — 별도 `inquire-psbl-order` 호출**(라이브 probe 확정). inquire-balance output2가
> 주는 건 `dnca_tot_amt`(예수금 gross)·`nxdy_excc_amt`/`prvs_rcdl_excc_amt`(결제투영). **A4 완료**:
> `parse_account_cash`(common/kis/order_records.py)가 dnca_tot_amt+결제투영을 파싱→`get_balance_and_equity`
> 3-tuple로 소싱→OrderTickReport 관측(결정 미사용=foundation). 남은 일=**소비**(아래 1) + ord_psbl_cash 정밀화.

1. **available_cash 분모 전환** + `size_long`에 cash 소비(A4 `parse_account_cash` 산출을 소비) — **단일 슬라이스로 POOL-01/06/07/09/10/12 동시 해결**. 안전충돌 0. 라이브 KIS 거절 소음을 근원 차단. ⚠️정밀 buying-power는 `ord_psbl_cash`(inquire-psbl-order, probe-gated)가 authoritative — dnca_tot_amt는 gross deposit이라 미정산 T+2/예약 미반영.
2. **`committed_cash` 풀 누산기** (틱 시작 available_cash에서 working/UNKNOWN BUY 약정 단조차감) — POOL-02/08/13 cash double-spend 차단.
3. **`ord_psbl_qty` 파싱 + 합성스톱 SELL을 `min(qty_open, sellable)`로 클램프** (POOL-11) — 라이브 점화 전 **안전 크리티컬**(보호청산 부분거절 → naked 무방비 방지).
4. **daily-loss 게이트 분모를 durable day-start equity로 고정** (POOL-06/14) — 스윙 평가익이 단타 손실 가리는 대표성 결함 해소.

| ✅ 즉시 가능 | 🔧 신규 (현금 회계) | ⚠️ 안전충돌 (averaging/집중) |
|---|---|---|
| (없음) | POOL-01/02/06/07/08/09/10/11/12/13/14 | POOL-03 reserve · POOL-04 총리스크폭발 · POOL-05 averaging freeze · POOL-15 50% 집중 · POOL-16 day↔swing |

> ⚠️ **라이브 필드명 probe 선결**(원칙 A): paper inquire-balance 응답에서 `ord_psbl_cash`/`dnca_tot_amt`/
> `ord_psbl_qty` 거동을 **실측**해야 한다. `tot_evlu_amt`만 fixture로 확정된 상태 = 모든 현금 회계 슬라이스의 선결 조건.

### 2.6 레짐·지지대·타이밍 — top 우선순위

1. **SUP-01** PULLBACK_LIMIT 라이브 resting-limit 주문경로 배선 — 지지선 되돌림 1차 진입이 현재 **관측만** 되고 주문이 안 나감(`order_loop.py:1709` no_submit). 오너 "적당히 좋은 자리 1차"의 핵심.
2. **TIM-01/REG-01 의존**: order_loop main을 KisIndicatorFeed default로 승격 (현재 NullIndicatorFeed → raw_rvol/atr=0 → structural 0 orders). 셰이크아웃 attended + probe 게이트.
3. **REG-02** 레짐-NA aggregate alert 추가 (expired_skipped 패턴 복제) — '조용한 전면 동결'을 코드결함과 구분.

| ✅ 즉시 가능 | 🔧 신규 | ⚠️ 안전충돌 |
|---|---|---|
| REG-01/02/03/04 · SUP-02/03 · TIM-01/02/03/04/05 (레짐 게이트·세션·spread·만료) | SUP-01 resting-limit | SUP-04 더블다운 · TIM-06 scale-out·re-buy |

### 2.7 확신 재평가·능동 관리 — top 우선순위

1. **C1b/C1c 양방향 신호 채널** (discord→trader, shared 파일 경계·**안전방향만** 게이팅) — CRM-01/03/17의 공통 선행조건. /codex-safety 필수.
2. **ManageContext 입력 확장** (악재 메타데이터·레짐·거래량·거래상태)을 **매도전용 트림/청산 분기로만** 신설 — 매수/SL완화/물타기는 코드 하드게이트로 영구차단.
3. reject_tracker/tag_verdict로 레짐트림·거래량트림·목표상향의 forward edge를 **먼저 측정 후** 가중(원칙 G).

| ✅ 즉시 가능 | 🔧 신규 | ⚠️ 안전충돌 |
|---|---|---|
| CRM-02/07/09/10/12/13/14/15/16 (TP/trail 래더·데이터갭 백스톱·C1 만료·C3 부분체결) | CRM-01/03/06/08/11/17/18 | CRM-04 저가 재매수 · CRM-05 더블다운 |

> **핵심 갭**: `PositionManager.manage`는 `ManageContext`(last_price + data_ok)만 보고 뉴스/공시/레짐/
> 거래량/거래상태를 일절 받지 못한다(`position_manager.py:47-126`, `models.py:117-122`).

### 2.8 포지션 생애주기·측정 — top 우선순위

1. **PLM-06/PLM-07 측정 무결성 선결**: 라이브 realized P&L이 **GROSS**(`order_loop.py:1439`, 비용 미차감)이고 account_equity가 보유 notional 미차감 GROSS `tot_evlu_amt`라, net 측정·집계 노출 검사 없이는 멀티트랜치 edge 판정과 over-leverage 방어가 둘 다 오염.
2. **PLM-01 데이터모델 선결**: Position이 단일트랜치 immutable 모델(`per_share_risk == entry − initial_stop` 강제, `models.py:101-108`)이라 멀티트랜치 전략 전체의 **루트 블로커**. TranchePlan 모델 + ActivationState/WatchQueue durable persist부터.
3. **PLM-12 측정 배선**: multi-horizon/multi-day/DSR/PBO substrate가 이미 `backtest_overfitting_runner` + `improvement_loop`(CLI)에 존재 — **신규 수학 불요**, accumulated 태그 cohort을 정기 투입하면 스윙 다일 보유 edge 측정 가능.

| ✅ 즉시 가능 | 🔧 신규 | ⚠️ 안전충돌 |
|---|---|---|
| PLM-04/08/09/10/12/14/15/16 (부분체결 빌드·stale HOLD·rehydrate·갭 스톱·만료·resurrection 차단·working-BUY exit) | PLM-01/05/06/07/11 | PLM-02 별도주문 2차 · PLM-03 50%+물타기 · PLM-13 불타기 미구현 |

---

## 3. 전체 권장 빌드 순서

> 설계 철학: **(A) 측정 무결성 먼저 → (B) 안전충돌 해소 선행 → (C) 워치리스트 상태머신 → (D) 트랜치 → (E) 능동관리.**
> 모든 신호 가중은 측정 후(원칙 G). 모든 order-path 변경은 /codex-safety 동반.

### Phase A — 측정·현금 회계 무결성 (안전충돌 0, 라이브 점화 전 필수)

| # | 작업 | 해결 시나리오 | 효과 |
|---|---|---|---|
| A1 | `ord_psbl_cash`/`dnca_tot_amt` 파서 + `size_long` available_cash 분모 전환 | POOL-01/06/07/09/10/12 | 단일 슬라이스 다수 해결. KIS 거절 소음 근원 차단 |
| A2 | `ord_psbl_qty` 파싱 + 합성스톱 SELL `min(qty_open, sellable)` 클램프 | POOL-11 | **안전 크리티컬**: 보호청산 부분거절 → naked 방지 |
| A3 | `committed_cash` 풀 누산기 (cash double-spend 차단) | POOL-02/08/13 | 다중 진입 합산 약정 초과 거절 차단 |
| A4 | daily-loss 게이트 분모 → durable day-start equity 고정 | POOL-06/14 | 스윙 평가익이 단타 손실 가리는 결함 해소 |
| A5 | 라이브 realized P&L net-of-cost 집계 + 단일풀 매수여력 명시화 | PLM-06/07 | net edge 판정·over-leverage 방어 토대 |
| A6 | size-aware slippage 측정 기본값 승격 + 증권거래세율 실값 확정 | §1.4 | 소형주·갭 비용 0 측정 낙관 제거 |
| A7 | 누적 자본 드로다운 circuit-breaker (세션 리셋 daily와 별개) | §1.1 | 느린 출혈 무차단 갭 해소 |

> ⚠️ **A1/A2 선결 = 라이브 필드명 probe**(원칙 A). paper 응답에서 cash/qty 필드 거동 실측 후 구현.

### Phase B — 라이브 점화·실행경로 배선 (안전방향, 전략 기능 결손 메움)

| # | 작업 | 해결 시나리오 |
|---|---|---|
| B1 | order_loop main → KisIndicatorFeed default 승격 (셰이크아웃 attended + probe) | TIM-01, REG-01 |
| B2 | SFG-08 priced manage-tick 스파이크/비정상 가격점프 sanity 필터 | SFG-08 |
| B3 | PULLBACK_LIMIT 라이브 resting-limit 주문경로 (OSM 기반 제출+추적+만료) | SUP-01, GROWTH-18 |
| B4 | REG-02 레짐-NA aggregate alert (expired_skipped 패턴 복제) | REG-02 |

### Phase C — 워치리스트 상태머신 (★ 센터피스, 측정 substrate 동반)

| # | 작업 | 해결 시나리오 |
|---|---|---|
| C1 | **durable thesis store** (first_seen·days_tracked·재스코어, shared 파일 경계 준수) | WL-01, PLM-01 |
| C2 | watching→ready→retired 상태머신 (ActivationState durable persist) | WL-02/10/14, GROWTH-01 |
| C3 | cross-day 재로드 파이프라인 (어제 PENDING ↔ 오늘 스캔 병합) | WL-13/18 |
| C4 | **thesis-cohort forward 측정** + 워치리스트 over-filter 측정 | WL-16, PLM-12 |
| C5 | C1b/C1c safe-direction 양방향 채널 (entry-veto/pause/stop-tighten **만**) | GROWTH-09, CRM-01/03 |

> ⚠️ C5: 신규 강제매도 권한이 라이브 주문경로에 열리므로 '안전방향만' 불변식을 **코드 하드게이트**로
> 강제하고 /codex-safety 필수. discord가 매수/SL완화/물타기를 절대 트리거하지 못하게.

### Phase D — 계획된 분할진입 (⚠️ 안전충돌 해소 후에만, /codex-safety 의무)

> **선결 게이트(전부 충족 전 착수 금지)**: ① C4 thesis forward 측정 누적 → ② risk-of-ruin/CVaR
> 시뮬 통과(현재 common/quant에 CVaR/max_drawdown 있으나 risk_of_ruin 함수 신규 필요) →
> ③ /codex-safety 적대 감사.

| # | 작업 | 안전 불변식 |
|---|---|---|
| D1 | 멀티-트랜치 상태기계 + combined 래더 리스크 예산 회계 (SI-01) | `sum(qty_i × (entry_i − fixed_stop)) ≤ 예산` 고정 |
| D2 | `_chk_duplicate`/`skip_submit` 화이트리스트 우회 ('계획 ladder 추가'만) | 계획외 재진입은 확실히 차단 |
| D3 | 안티마틴게일 사이저 + per-name 누적 노출 캡 (MAX_POSITIONS와 별개) | 1차 최대, 추가는 수익 중에만(불타기) |
| D4 | 트랜치 예약 자본회계 (`available = equity − managed_notional − reserved_tranches`) | liquidation_buffer는 사후 backstop으로 이중화 |
| D5 | 멀티-트랜치 durable 영속/복원 (PENDING 트랜치 큐 atomic 취소/복원) | C1a 패턴: 복원 못하면 트랜치 진입 PAUSE |

> **D 전체 금지사항**: 증가형 트랜치(`x→2x→4x`) · 50% 단일종목 집중 · 손실 중 평단하락 매수 ·
> 총투입금(notional) 기준 사이징. 허용은 **안티마틴게일 + 고정 총리스크 + 하드 플로어**만.

### Phase E — 능동관리 (측정 통과 신호만 가중, 매도전용 우선)

| # | 작업 | 해결 시나리오 |
|---|---|---|
| E1 | ManageContext 입력 확장 (레짐·거래량·거래상태) → 매도전용 트림 분기 | CRM-03, SI-06/07(scale-out leg) |
| E2 | 보유분 거래상태 모니터 (temp_stop_yn/mang_issu_cls_code 폴링) + 재개 즉시청산 | CRM-08, WL-15(VI) |
| E3 | 호재 기반 목표상향/EOD 청산/day→swing 전환 (수익 잔량만, 손실 하드차단) | CRM-06/17/18 |
| E4 | scale-out 후 re-buy (thesis-active ∧ 수익구간 가드, D2 우회 위) | WL-08, SI-08, CRM-04 |

> E의 모든 트리거(레짐·거래량 약화·호재)는 reject_tracker/tag_verdict **forward edge 측정 후** 가중.
> 측정 전 임의 트림룰 = 과적합·whipsaw (원칙 G/⑤ 위반).

---

## 4. ⚠️ 안전충돌 통합 리스트 (25건)

> 전부 ❌(불가)가 아니라 **안전레이어 재설계 없이 켜면 안전규칙 위반**인 항목. 공통 근원 3가지로 수렴.

### 4.1 근원 ① — 증가형 더블다운 (마틴게일) vs 물타기 금지

`#4 손실 중 물타기 금지` · `#5 불타기는 수익 중만` · `max_position_pct 20%` 와 정면충돌.

| 시나리오 | 충돌 지점 |
|---|---|
| WL-05 · GROWTH-04/05 · SI-02/03 · SFG-04 · POOL-04/05 · CRM-05 · PLM-02/03/13 · SUP-04 · TIM-06 | `1x→2x→4x` 증가형 트랜치 = 평단 끌어올려 단일급락 손실 확대. 고정 총리스크 가정 구조적 파괴(총 risk 2.8배). 측정 전 가중 금지(원칙 G). |

**해소 조건**: 안티마틴게일(1차 최대·추가 수익중만) + 고정 총리스크 예산 + 하드 플로어 + risk-of-ruin 검증 + /codex-safety.

### 4.2 근원 ② — 단일종목 50% 집중

`max_position_pct 20%` · `liquidation_buffer 97%` 와 정면충돌. gap-down·하한가·거래정지 1건이 계좌 전체 훼손.

| 시나리오 | 충돌 지점 |
|---|---|
| WL-05 · GROWTH-06 · SI-03 · SFG-05 · POOL-15 · CRM-05 | 50% 집중이면 한 종목 상폐(-100%)가 자본 -50% 단일 사건. 종목당 **누적** 노출 캡이 코드 어디에도 없음(HardBlockCode/PortfolioState 모두 부재). |

**해소 조건**: per-name 누적 노출 캡 신설 + DSR>0.95 측정 후에만 점진 상향(25~30%). **50%는 불가**(원칙 G).

### 4.3 근원 ③ — 동일심볼 재진입 (계획 트랜치 vs 반응적 물타기 구분 불가)

`DUPLICATE_POSITION` 하드블록(`risk_engine.py:168-173`, immutable enum) + `skip_submit`(`order_loop.py:2268`)이
'계획된 2차/3차'와 '계획외 물타기'를 **코드상 구분 못 함** — 둘 다 보유종목 추가매수.

| 시나리오 | 충돌 지점 |
|---|---|
| WL-04/17 · GROWTH-07(re-buy) · SI-06/08 · SFG-07 · POOL-03/16 · CRM-04 · SUP-04 · TIM-06 | 단순 차단 완화 = 물타기 방벽 함께 붕괴. 화이트리스트형 게이트가 '계획 ladder만 통과, 계획외 확실히 차단'을 보장해야 안전. |

**해소 조건**: ladder-bound · 총리스크 재검증 · 회당 수량상한 · raise-only · thesis-active ∧ 수익구간 가드를 동반한 화이트리스트 우회만.

---

## 5. 안전 불변식 (해소해도 절대 안 깨는 것)

> 분할진입·능동관리를 구현하더라도 아래는 코드 하드게이트로 영구 유지한다.

| # | 불변식 | 코드 근거 |
|---|---|---|
| 1 | 롱 SL은 **올릴 수만** 있음 (손실회피 SL확대 금지) | `stop_manager.py:14-16`, `models.py:109` (PositionError) |
| 2 | 손실 중 물타기 절대 금지 | architecture #4 |
| 3 | 불타기는 **수익 중** 포지션에서만 | architecture #5 |
| 4 | EXIT는 무게이트 (kill/session/daily-loss와 무관, 항상 허용) | `entry_gate.py:65-67`, `order_loop.py:798` |
| 5 | long-only (마진·공매도 부재 → 음수자본 불가) | architecture |
| 6 | 합성스톱은 **청산 트리거**지 가격 플로어 아님 (갭 관통 손실은 구조적 수용, 날조 금지) | `position_manager.py:75-81`, `_apply_exit_fills` 실체결가 booking |
| 7 | LLM(Ollama)은 해석만, 최종 청산결정권 금지 | architecture |
| 8 | 프로세스 경계: discord ↔ trader 직접 import 금지, shared 파일만 | architecture |
| 9 | 측정 전 신호 가중 금지 (forward verdict 후 본채택) | 원칙 G, family_scores 비움 패턴 |

---

## 6. 한눈 정리

- **센터피스(워치리스트 상태머신)는 신규 durable 레이어**다 — 기존 CandidateReloader/reject_tracker 위에 thesis 영속·cross-day carryover·thesis-cohort 측정을 얹는다. V3 전 아키텍처가 무상태라 가장 큰 작업(L).
- **현재 코드가 안전한 이유 = 위험한 부분이 미구현이기 때문**이다. 증가형 더블다운·50% 집중·동일심볼 재진입은 전부 GAP으로 막혀 있고, 켜는 순간 모든 플로어가 무력화된다.
- **분할진입은 "안티마틴게일 + 고정 총리스크 + 하드 플로어"로만** 안전. "반응적 물타기"는 같은 '분할'이란 단어를 쓸 뿐 정반대의 ruin 구조다.
- **빌드 순서 = 측정/현금 회계 무결성(A) → 라이브 배선(B) → 워치리스트 상태머신(C) → 계획 트랜치(D, ⚠️ 해소 후) → 능동관리(E).** 모든 신호 가중은 측정 후, 모든 order-path 변경은 /codex-safety.
- **❌(절대 불가)는 없다**(0건). 모든 ⚠️는 안전레이어 재설계 + 측정 substrate + /codex-safety로 닫을 수 있다 — 단 닫기 전엔 켜면 안 된다.
