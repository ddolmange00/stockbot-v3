# strategy 계층 — 엔진·전략 카탈로그 (작동원리 한눈에 보기)

> **이 파일 = "각 엔진이 어떤 원리로 작동하나"의 단일 SSOT.** 아키텍처·역할은 [DESIGN.md](../../trade/strategy/DESIGN.md),
> 여기는 **개별 엔진/전략의 원리**. 코드에 흩어진 docstring을 한 장으로 통합했다(원리 원문 = 각 행의 `file:line`).
> 갱신 규칙: 엔진/전략을 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).

## 0. 전체 파이프라인 (후보가 전략을 얻기까지)

```
관측 후보 ──▶ [탐지 엔진 58종] ──▶ engine_votes(태그)
              (§2·패턴/신호 감지)         │
                                         ▼
                            [스캔 전략 = 검색식 15종] ─── 1차 라벨(§1)
                            (태그 AND-조합으로 "왜 뽑혔나")
                                         │
                                         ▼
                       [스캔→진입 매트릭스] ─── scan → {진입 라벨·아키타입·손절소스}(§4)
                                         │
                                         ▼
                            [진입 전략 = playbook 11종] ─── 2차 라벨(§3)
                            (어떻게 들어가나: 돌파/눌림/리클레임 + 손절·익절·트레일)
                                         │
                                         ▼
                               시나리오(1·2차 진입/손절/타깃) ──▶ entry/ 시나리오 큐
```

- **1차 라벨(스캔 전략)** = "이 후보가 **왜** 뽑혔나"(검색식/엔진 조합 provenance).
- **2차 라벨(진입 전략)** = "장중에 **어떻게** 들어가나"(지지 대기·돌파 대기·리클레임·즉시 등).
- 두 라벨은 대시보드·discord 표시 계약. **표시는 전부, 진입은 게이트**(시나리오 산출 ≠ 매수 신호).
- **★시나리오 완전성 감사(2026-07-14)** = [../FLOW_MAP.md](../FLOW_MAP.md) §2–3 — playbook 11=PARTIAL · SCREENER 15=TRADE-INERT(단독 큐 불가) · 갭 G1–G10. 작업 순서 = [../PLAN.md](../PLAN.md) Phase S.
- **★스캔→시나리오 템플릿 설계(2026-07-15)** = [plan_scenario_templates.md](plan_scenario_templates.md) — 팩트(검색식15·playbook11·엔진58) · 장중 신호 경로 · 가족 템플릿 12 · ST1~ST6 슬라이스.
- **★무효화·진입 구간·대기/강매수 설계(2026-07-15)** = [plan_entry_band_invalidation.md](plan_entry_band_invalidation.md) — 시나리오 우선 vs 전역 stop-width 충돌 해소 · EntryBand · WAIT_BETTER · 1R · 유지/삭제/추가 · 외부 prior · EB-0…6.

---

## 1. 스캔 전략 (검색식 15종) — [screeners.py](../../trade/strategy/ranking/screeners.py)

> 검색식 = 탐지 엔진 태그를 **AND-조합**해 이름 붙인 cohort. 전부 **측정축(family={}·trade-inert)** — 랭킹/진입에
> 직접 가중하지 않고 forward edge를 측정한 뒤 승격한다(원칙 G measure-then-weight). 판정 = 순수 함수(부수효과 0).

| 검색식 | 원리 (무엇을 잡나) | 핵심 조건 (AND) | 진입 매핑 |
|---|---|---|---|
| **SWING_QUALITY** | 우량주 눌림 재진입 — 추세 정배열 종목이 거래량 마르며 지지로 되돌아온 자리 | 정배열 ∧ 지지 confluence ∧ 거래량 dry-up 풀백 ∧ 펀더 우량 ∧ 반전 확정(falling-knife 아님) ∧ RS 리더 | 지지 대기(SUPPORT_WAIT) |
| **SEPA_STAGE2** | Minervini Stage-2 성숙주 — 완전한 상승추세 구조 + 최상위 상대강도 | Trend Template 7기준 PASS ∧ RS 리더(main RS≥80) | 돌파 대기(BREAKOUT_WAIT) |
| **MEGA_MULTIDAY** | "며칠에 걸쳐 크게 갈" 강세주 — 성숙 추세 + 베이스 돌파 + 상방 여력 | Template PASS ∧ (VCP∨52주신고가) ∧ (거래량 dry-up∨대금급증) ∧ RS리더 ∧ 천장 비혼잡 ∧ 상방 여유(상한가까지 FAR/MID) | 돌파 대기 |
| **MEGA_MULTIDAY_NEAR** | MEGA 상방게이트 완화 변종 — 상한가 임박(NEAR)도 포함(러너 가능성) | MEGA와 동일 + 상방게이트에 NEAR 추가(MEGA ⊂ 이 변종) | 돌파 대기 |
| **MEGA_MULTIDAY_TEMPLATE_NEAR** | MEGA 추세게이트 완화 변종 — Template 7기준 근접(NEAR)도 포함 | MEGA와 동일 + 추세게이트에 TEMPLATE_NEAR 추가(MEGA ⊂ 이 변종) | 돌파 대기 |
| **PULLBACK_MOMENTUM_LEADER** | 급등일-되돌림 눌림 **대장주**(donsan) — 크게 튄 뒤 되돌린 주도주 | 급등-되돌림 tier(MPL_T1/T2/T3) ∧ 대장주(RS리더 ∨ 테마 대장주) | 지지 대기 |
| **THEME_LEADER** | 뉴스 테마 클러스터의 **대장주** — 같은 재료로 묶인 종목 중 선두 | 테마 멤버 ∧ 테마 리더(클러스터 내 거래대금 rank≤2 ∨ RS리더) ∧ 거래대금 floor ∧ NOT 상한가임박(과열 분리) | 돌파 대기 |
| **DAY_SCALP_VOLATILITY** | 단타 변동성주 — 그날 크게 움직인 유동성 있는 변동성주 | rvol≥2 ∧ 거래대금≥floor(단타 바닥) ∧ ATR14/종가≥3% ∧ 강한 마감(CLOSE_STRONG) | **즉시(IMMEDIATE)** |
| **LIMIT_UP_IMMINENT** | 상한가 임박(일봉 proxy) — 대금 급증 + 상한가 근접 소·중형주 | 대금급증 ∧ 강마감 ∧ 천장 비혼잡 ∧ 상한가 근접(NEAR∨MID) ∧ 시총≤상한(초대형 제외) | 돌파 대기 |
| **CLOSE_BET_WHIPLASH** | 종가배팅 — 갭다운 약세 오픈을 종가에 되돌린 회복주(익일 시가 청산) | 시가<전일저 ∧ 종가>(고+저)/2 ∧ 양봉 ∧ 거래대금≥floor | 즉시(IMMEDIATE) |
| **SUPPLY_LEADER** (배치2) | 수급 주도주 — 외인/기관 매집이 진행 중인 리더(KR 수급 선행 구조) | 외인/기관 연속 순매수 streak ∧ (RS리더 ∨ 수급 가속) | 지지 대기 |
| **SHORT_SQUEEZE_SETUP** (배치2) | 숏스퀴즈 셋업 — 숏커버 연료에 강세 점화가 붙은 비대칭 상방 | 숏커버 후보(공매도/대차 감소) ∧ (강마감 ∨ 대금급증) | 돌파 대기 |
| **EARNINGS_SURPRISE_DRIFT** (배치2) | PEAD — 어닝 서프라이즈 후 수 주 상방 드리프트(고전 알파) | SUE 프리미엄 ∧ (정배열 ∨ RS리더 — 방향 확인) | 지지 대기 |
| **52W_HIGH_LEADER** (배치2) | 52주 신고가 리더 — 오버행 없는 가격 진공 지속(MEGA와 분리 측정) | 52주 신고가 돌파 ∧ RS리더 ∧ 천장 비혼잡 | 돌파 대기 |
| **SECTOR_ROTATION_LEADER** (배치2) | 로테이션 이중확인 — 주도 섹터 x 그 안의 주도 종목 교집합 | 섹터 주도(SECTOR_LEADING) ∧ 종목 RS리더 | 돌파 대기 |

**신뢰도·출처**: SEPA/MEGA = Minervini(문헌 강)·SWING_QUALITY = 다신호 합성·MPL = donsan 블로그 3-tier·
THEME/DAY_SCALP/LIMIT_UP = A1~A3 alpha_loop(Grok 실무컷 prior)·CLOSE_BET = systrader79 단일 블로그 + JFE 2019
overnight 문헌·배치2 5종(2026-07-12) = 기존 emit 태그 AND-조합(수급/공매도/SUE/신고가/섹터 — per-tag 측정
기배선·PEAD = Bernard-Thomas 계열 문헌). **prior는 shadow forward로 조정**(값 자체 미검증 다수 — 정직 표기).
⚠️ 수급/섹터/스퀴즈 cohort = 시장 공통 flow 날 다종목 동시 매칭(THEME 동형) → forward 해석은 CMH day-층화.

---

## 2. 탐지 엔진 (58종) — [engine_registry.py](../../trade/strategy/engine_registry.py)

> 엔진 = 후보에 **태그(vote)를 찍는 감지기**. 역할(role)로 구분: **INFRA** 1 · **COHORT_AXIS**(분류축) 4 ·
> **CONTEXT**(맥락·레벨 생산·vote-only) 29 · **ENTRY_SETUP**(진입권한 playbook 부여) 24 = 58. 검색식(§1)이
> 이 태그들을 조합한다. (실행 cadence 분류: ALWAYS 3·DAILY 42·ENRICH 12 — provider 가용 시에만 도는 ENRICH.)

### 2-1. 인프라·분류축 (INFRA / COHORT_AXIS)
| 엔진 | 원리 |
|---|---|
| liquidity_engine | 유동성 측정(시총·거래대금 hard gate 보조)·spread_ok 활성화 조건 |
| regime_engine | KOSPI 시장 레짐 soft 마커(진입 hard gate 아님·측정 cohort 축) |
| trend_state_engine | 종목 추세 3-state(UPTREND/DOWNTREND/SIDEWAYS) 분류 |
| trend_template_engine | Minervini Trend Template(가격/MA/52주 7기준) 성숙도 PASS/NEAR/FAIL |
| reversal_confirmation_engine | falling-knife 반전 확정(반등봉·항복거래량) |

### 2-2. 맥락·측정축 (CONTEXT — vote-only, 진입권한 없음)
| 엔진 | 원리 |
|---|---|
| close_strength_engine | 종가 강도(종가가 레인지 상단+확장 = 익일 follow-through 경향) |
| overhead_supply_engine | 매물대(현재가 위 거래량 천장) HEAVY/LIGHT/CLEAR |
| limit_up_engine | 상한가 거리(±30% 천장까지 남은 상방) NEAR/MID/FAR |
| descending_triangle / double_top / head_shoulders_top | **하락형(bearish risk)** — 롱 회피·측정 전용 |
| price_channel_engine | 가격 채널(상승/하락/수평 평행 추세선) 맥락 |
| gap_up_continuation_engine | 갭업 후 고가 유지(종가 진입 성격 — playbook 변질 회피로 vote-only) |
| pocket_pivot_engine | 포켓 피벗(O'Neil 매집 재개 — clean 진입레벨 부재로 vote-only) |
| tail_reversion_engine | 패닉 급락 반전(De Bondt-Thaler — falling-knife 리스크로 vote-only) |
| connors_rsi_engine | Connors RSI(2) 단기 과매도/과매수 |
| crr_engine | CRR(투매소진+볼륨확장 리클레임) 하락추세 저점매수 — 랭커 cross-vote가 VALUE_PULLBACK_BUY 부여 |
| anchored_vwap_engine | 이벤트 앵커 VWAP 동적 지지/저항 |
| mtf_confluence_engine | 다중 시간프레임(일봉∧주봉) 추세 합치 — 다른 setup 강화 필터 |

### 2-3. 멀티TF 레벨 맵 (CONTEXT — S/R 좌표 생산, playbook 없음)
| 엔진 | 원리 |
|---|---|
| weekly_levels_engine (L-1) | 주봉 스윙 지지/저항 |
| ma_levels_engine (L-2) | 이동평균 {5,20,60,120,224} 동적 지지/저항(근접 게이트 \|price−MA\|≤2ATR) |
| fibonacci_levels_engine (L-3) | 피보나치 되돌림 38.2/50/61.8·확장 127.2/161.8 |
| trendline_levels_engine (L-8) | **빗각(대각) 추세선** 지지/저항(동측 피벗쌍·≥3터치·무관통·as-of 투영) — B1 신설 |

### 2-4. 진입권한 setup (ENTRY_SETUP — playbook 부여)
| 엔진 | 원리 | 부여 playbook |
|---|---|---|
| vcp_engine | VCP(변동성 수축) 베이스 → pivot 돌파 | SWING_BREAKOUT |
| cup_handle_engine | 컵앤핸들(O'Neil) → pivot 돌파 | SWING_BREAKOUT |
| rectangle_breakout / ascending_triangle / bull_flag / falling_wedge / symmetrical_triangle / bull_pennant | 각 차트 패턴 수렴 후 상단 돌파 | SWING_BREAKOUT |
| double_bottom / inverse_head_shoulders / triple_bottom / rounding_bottom / island_bottom | 바닥 반전 패턴 + neckline/rim 돌파 | SWING_BREAKOUT |
| momentum_breakout_engine | 52주 신고가 돌파(모멘텀) | SWING_BREAKOUT |
| bb_squeeze / ttm_squeeze | Bollinger/TTM 스퀴즈 발화(변동성 확장) | SWING_BREAKOUT |
| volume_money_surge_engine | 거래대금 폭증+양봉(Llorente 지속형) | SWING_TREND_FOLLOW |
| oversold_reversal_engine | 상승추세 내 과매도 반전(mean reversion) | SWING_PULLBACK_BUY |
| volume_dryup_engine | 거래량 고갈 풀백 재진입(VCP 마지막 수축) | SWING_PULLBACK_BUY |
| pullback_52w_engine | 52주高 풀백 진입(mean-reversion) | SWING_PULLBACK_BUY |
| momentum_pullback_engine | 급등일(대금급증+15% 장대양봉)-되돌림 3-tier 눌림(donsan). T1/T2=얕은 눌림 진입권한·T3=CRR 반전확인 게이트 경유 | SWING_PULLBACK_BUY |
| gapdown_reclaim_engine | 갭다운 후 장중 회복(gap fill) | EVENT_GAP_FILL |
| intraday_signals | 분봉 **ORB / VWAP 리클레임 / 모멘텀 추격 / 눌림 리테스트** 4종 | INTRADAY_ORB·VWAP_RECLAIM·MOMENTUM_CHASE·PULLBACK_RETEST |

### 2-5. ENRICH 소프트 신호 (provider-gated CONTEXT)
| 엔진 | 원리 |
|---|---|
| supply_short | 외인/기관 동반매수 streak + 공매도 잔고 급감/급증 |
| news_velocity | 뉴스 발행 속도 surge(이벤트 관심도) |
| order_book_imbalance | 호가 임밸런스(OFI/OBI) |
| broker_flow / foreign_member | 외국계 거래원·회원사 순매수 우위 |
| sector_rs / rs_rating | 섹터·종목 상대강도(cross-sectional) |
| factor_momentum | 잔차 팩터 모멘텀(시장·섹터 제거) |
| fundamentals | Piotroski F-score / SUE 어닝 서프라이즈 |
| dart_disclosure | DART 공시 리스크(상폐/횡령 BLOCK·증자 WARN) |
| credit_balance | 신용잔고 급감(반대매매 압력 해소) |

---

## 3. 진입 전략 (playbook 11종) — [strategy_spec.py](../../trade/strategy/strategy_spec.py)

> 진입 전략 = "어떻게 들어가고 관리하나". 각 playbook은 **아키타입**(돌파/눌림/리클레임)·**thesis**(논지)·
> **트리거**(진입 레벨)·**손절 소스**·**관리 파라미터**(익절 R·비율·트레일)를 갖는다. 단타(intraday)는 15:19 EOD 청산.
> 관리 파라미터는 대부분 **미검증 prior**(문헌 근거 있으나 KR 실측 전) — shadow cohort net-R로 조정(원칙 G).

| playbook | 아키타입 | 원리 (논지) | 트리거 → 손절 | 관리(TP1/TP2/trail) |
|---|---|---|---|---|
| **S01 ORB** | 돌파 | 시가 레인지 돌파 모멘텀(단타) | orb_high → orb_low | (기본) |
| **S02 VWAP 리클레임** | 리클레임 | 과매도 되돌림 후 VWAP 회복 유지(단타) | VWAP → vwap−0.4ATR | 1R 50%·2R 50% (절반 익절+트레일) |
| **S03d 눌림(단타)** | 눌림 | 지지로 되돌림 리테스트(단타) | support → 지지존 하단 | (기본) |
| **S03s 눌림(스윙)** | 눌림 | 지지 되돌림 재진입(고승률·저RR 평균회귀) | support → 지지존 하단 | 1R 60%·1.5R·trail(빠른 다량 익절) |
| **S09 CRR 저점매수** | 눌림 | 하락추세 climax 후 리클레임(반전) | support → 리클레임 저점 하단 | 1R 60%·1.5R·time-stop 4봉(짧은 반등 지평) |
| **S10 Wyckoff Spring** (배치2) | 눌림(반전) | 레인지 지지 고거래량 거짓 이탈(shakeout) 후 신속 리클레임 — 트랩된 매도의 되감김 | support(리클레임 지지) → 지지존 하단(spring 저점 provenance 동반) | S09 프로파일 승계(1R 60%·1.5R·time-stop 4봉 — shadow 보정) |
| **S04 스윙 돌파** | 돌파 | 베이스 돌파 후 우측꼬리 보존(러너) | resistance/prior_high → 돌파레벨 하단 | 1R 25%·3R 33%·trail 2R(꼬리 보존) |
| **S05 모멘텀 추격** | 돌파 | 전고 돌파 모멘텀 추격(단타) | prior_high → prior_high−0.4ATR | 1.5R 50%·2R·trail 1R |
| **S06 추세추종** | 눌림 | 대금 폭증 지속형 러너(추세추종) | support(폭증봉 저가) | 1R 25%·2.5R 40%·trail 1.5R(러너 보존) |
| **S07 갭필** | 눌림 | 갭 채움 지속(chase) | premarket_low/support → 갭 하단 | 1R 50%·2R·trail 1R |
| **S08 이벤트 지속** | 돌파 | 신선 catalyst + 돌파 지속(어닝/수주) | resistance/prior_high → 돌파레벨 하단 | (유형별 shadow cohort 측정 후 확정) |

**불변식**: SL은 올리기만(진입 후 손실 회피용 확대 금지)·1R 리스크 예산 고정·anti-martingale(계획된 사다리만).

---

## 4. 진입 대기 라벨 (2차 라벨 7종) + 스캔→진입 매트릭스

### 4-1. 진입 대기 라벨 — [labels.py:26](labels.py:26)
장중 진입의 **현재 대기 상태**를 표시. watcher가 이 라벨+시나리오 좌표로 시장가/지정가/대기를 가른다(C1a).

| 라벨 | 대기 방식 | 아키타입 |
|---|---|---|
| SUPPORT_WAIT | 지지선/지지 존 터치 대기 | 눌림 |
| TRENDLINE_WAIT | 빗각(추세선) 터치 대기 (B1 신설) | 눌림 |
| BREAKOUT_WAIT | 돌파 트리거 대기 | 돌파 |
| RETEST_WAIT | 돌파 후 되돌림 리테스트 대기 | 눌림(리테스트=레벨 복귀 지정가·C1a 정정) |
| VWAP_RECLAIM_WAIT | VWAP 회복 대기 | 리클레임 |
| REVERSAL_CONFIRM_WAIT | 반등 확인 대기(CRR·reversal 게이트) | 눌림 |
| IMMEDIATE | 즉시 진입(대기 없음 — 단타/종가배팅) | 돌파/리클레임 |

### 4-2. 스캔→진입 매트릭스 — [matrix.py:131](matrix.py:131)
스캔 전략(1차)이 **조건부로** 진입 방식을 결정한다(일률 적용 금지 — owner D3). 검색식 cohort → 진입 라벨 매핑:

| 스캔 전략 | → 진입 라벨 | 아키타입·손절 |
|---|---|---|
| SWING_QUALITY·PULLBACK_MOMENTUM_LEADER | SUPPORT_WAIT | 눌림·support |
| SEPA_STAGE2·MEGA(3변종)·THEME_LEADER·LIMIT_UP_IMMINENT | BREAKOUT_WAIT | 돌파·resistance |
| DAY_SCALP_VOLATILITY | IMMEDIATE | 돌파·resistance |
| CLOSE_BET_WHIPLASH | IMMEDIATE | 리클레임·support |
| playbook 직접(S01~S08) | 각 strategy_spec의 아키타입에서 파생(§3) | — |

- **정합 게이트(C1a·Grok 교차)**: 라벨 아키타입 ≡ playbook 아키타입일 때만 시나리오-우선 해석. 불일치는 폴백
  (시나리오 좌표는 playbook 기하로 산출되므로 라벨을 억지로 씌우면 오해석 — 예: 돌파 라벨을 눌림 좌표에 씌워 시장가 격상).
- **C1b intent 게이트**: conviction 등급(A/B/C)이 진입 intent를 강등만(A=무변경·B=IMMEDIATE→QUEUE·C=사이징 0.5×+IMMEDIATE만 금지).

---

## 부록 — 코드 SSOT 지도
| 층 | 파일 | 역할 |
|---|---|---|
| 스캔 전략(검색식) | [ranking/screeners.py](../../trade/strategy/ranking/screeners.py) | 검색식 정의·판정 함수 |
| 탐지 엔진 | [engine_registry.py](../../trade/strategy/engine_registry.py) | 57 엔진 카탈로그(역할·패턴·부여 playbook) |
| 진입 전략(playbook) | [strategy_spec.py](../../trade/strategy/strategy_spec.py) | 아키타입·thesis·트리거·손절·관리 |
| 진입 라벨·매트릭스 | [labels.py](../../trade/strategy/labels.py) · [matrix.py](../../trade/strategy/matrix.py) | 2차 라벨 도메인·스캔→진입 매핑 SSOT |
| 시나리오 산출 | [trade_plan.py](../../trade/strategy/trade_plan.py) | 1·2차 사다리 진입/손절/타깃 |
| 진입 트리거 해석 | [../entry/watch/watcher.py](../../trade/entry/watch/watcher.py) | 라벨+좌표 → 시장가/지정가/대기(C1a·C1b) |
