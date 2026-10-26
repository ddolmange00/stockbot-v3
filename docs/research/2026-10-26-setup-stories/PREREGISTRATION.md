# S2 사전등록 — 셋업 스토리 조건 측정 (2026-10-26)

상태: **v1.0 2026-10-26 12:05 KST** — 조건부 결과를 하나도 보기 전에 쓴다. 실행 뒤에는 고치지 않는다(바꿀 것은 §9 변경 기록에 결과 전 시각으로만).

## 0. 왜 하는가 — 정민님 원문(10-26, KST)

- 10:4x "주식은 며칠 들고가니까 모멘텀 축적되었다가 상승신호오는거나 좋은데 유의미한 눌림목 지지라인 근처 대기 그런것들 파악해보자"
- 11:4x "최근 강세를 띠는 섹터에 가중치, 그리고 모멘텀 많이 축적되어서 상승 돌파힘 보이는거에 가중치, 그리고 세력이 들어온 흔적,
  그리고 주요 이평선이나 지지선 매물대 vpvr fvg 갭 매꿈 완료, 피보나치 되돌림 구간 진입 같이 모아가는 눌림 매수자리 … 하락장에서 좋지
  다 떨어지니까 좋은 종목 싸게사기 … 셋업 정의도 막 선 정확히 내리는게 아니라 범위로 … 하루 매매 가능한 종목은 몇십종목 뿐이니까
  후보를 최대한 진짜 확실한 애들로"

질문: 셋업(트리거)에 **상태 조건(스토리)** 을 붙이면 같은 날·같은 변동성의 무작위 종목보다 며칠~몇 주 뒤 더 잘 가는 종목을 고르는가.
이 문서는 S1(`docs/research/2026-10-12-selection-audit/`)의 산출 위에서 바로 잴 수 있는 것만 잰다(1단계). 재료가 없는 축은 §8 2단계.

## 1. 입력 (모두 읽기 전용)

| 항목 | 값 |
|---|---|
| 사건 | `data/research/s1-selection/events_KR.parquet` — S1 build 2026-10-12(`run.json`: 1,981,938행, prereg v1.1 e80aabc3, script cca7761e). `kind` = PAIR · R0 · R0V 각 660,646행, 카탈로그 33쌍 |
| 대조 | 같은 파일 R0V — 쌍 행마다 같은 결정일·같은 ATR% 10분위 모집단 비복원 추출(S1 §2) |
| 특징 | 같은 파일 F01~F23(결정일 T 종가까지, S1 `lane_features`) |
| 수급 | `data/lake/canonical/investor_flows/market=KR`(KIS, 2010-01~, 종목·세션별). 열: `foreign_net_value` + `institution_net_value`. (instrument_id, session_date) 중복은 최대 revision |
| 지수 | KOSPI 일봉(`stockcore.bars_view_panel`, S1 과 같은 조정 뷰) — 시장 낙폭 상태 KDD |

구간: DEV = 2011-01-03~2024-09-30 · VAL = 2024-10-01~(S1 과 같이 오염 구간 — 방향 일치만). **DEV 도 완전한 표본 밖이 아니다**: S1-C 가
같은 특징의 실패 분포를 이미 봤다. 진짜 표본 밖 = Shadow.

## 2. 결과 · 판정 (S1 과 같음)

- 주 결과 **B10**: T+1 시가 P0 기준 로그 대칭 ±10 %(×1.10 / ÷1.10) 첫 도달, 20세션, 스트레스(ENDED = DOWN). 행 점수 UP +1 · DOWN −1 · NONE 0.
- 보고: **B20**(±20 %, 60세션 — 며칠~몇 주 보유) · B10_tclose(T 종가 기준).
- edge = 결정일마다 (조건 행 평균 − 대조 행 평균), 결정월 클러스터 t(S1 `paired_edge` 그대로 재사용).
- **SELECTS** = DEV edge > 0 ∧ t ≥ 3.2 ∧ DEV 조건 행 n ≥ 100 ∧ 연도 양수 비율 ≥ 0.6 ∧ VAL 같은 부호. **ADVERSE** = DEV edge ≤ 0 ∧ t ≤ −3.2. 나머지 UNDECIDED.

비교 세 가지(각 시험마다 모두 보고, 판정은 ①):

1. **셋업∧조건 vs 무작위** — PAIR∧조건 vs 같은 쌍 R0V(조건 없음). "이 스토리 규칙이 고르는가".
2. **셋업∧조건 vs 셋업 단독** — 같은 쌍 PAIR 전체 대비 증분(같은 결정일 짝).
3. **셋업∧조건 vs 무작위∧조건** — 같은 쌍 R0V∧조건 대비. "트리거가 상태 위에 더하는가"(조건만으로 충분한지).

## 3. 파생 특징 (정의 고정)

| 이름 | 정의 |
|---|---|
| CTR(수축) | `F14 / (F13 / √252)` — ATR14% ÷ 60세션 일간 변동성. 작을수록 최근 수축 |
| SM20(세력 흔적) | Σ_{T−19..T}(foreign_net + institution_net) ÷ (20 × turn20), turn20 = exp(F22). 수급 행 15개 미만 = 결측 |
| KDD(시장 낙폭) | KOSPI 종가 ÷ 직전 252세션 최고 종가 − 1 |

**범위(구간) 정의**: 연속 특징의 "상위/하위 3분위"는 DEV R0V 행 전체(쌍 무관)의 33.3·66.7 백분위 경계로 **결과를 보기 전에 한 번** 정하고
`report/s2_cuts.json` 에 남긴다. 선 하나가 아니라 구간이다(정민님 "범위로").

## 4. 1군 — 축적 → 상승 돌파

트리거(7): A1_52W_HIGH:T2 · A2_BOX_BREAKOUT:T2 · A3_DOUBLE_BOTTOM:T2 · A6_DONCHIAN_20:T2 · A7_DONCHIAN_55:T2 · A8_STAGE2_WEEKLY:T3 · A9_CONVERGING_LINES:T2

조건(10):

| id | 이름 | 정의 |
|---|---|---|
| c1 | TREND | F01 > 0 ∧ F02 > 0 ∧ F03 > 0 |
| c2 | NEAR | F05 상위 3분위(52주 고가에 가장 가까움) |
| c3 | TIGHT | CTR 하위 3분위 |
| c4 | SURGE | F11 상위 3분위(20/120 거래대금) |
| c5 | RS | F08 ≥ 0.80(모집단 126세션 수익률 백분위) |
| c6 | SM | SM20 상위 3분위 |
| c7 | ACC3 | NEAR ∧ TIGHT ∧ SURGE(10-06 ACC 생존 조합) |
| c8 | LEADER | TREND ∧ RS ∧ NEAR |
| c9 | LEADER_SM | LEADER ∧ SM |
| c10 | ACC3_TREND | ACC3 ∧ TREND |

## 5. 2군 — 눌림 지지 대기

트리거(9): C3_SMA50_FIRST_TOUCH:T4 · B2_FLIP_RETEST:T4 · C2_EMA10_PULLBACK:T4 · C2_EMA21_PULLBACK:T4 · C4_SUPPORT_ZONE:T4 · D2_CONFLUENCE_ZONE:T4 · B1_PIVOT_RETEST:T4 · C6_SURGE_PULLBACK:T4 · F2_POST_GAP_PULLBACK:T4

조건(7):

| id | 이름 | 정의 |
|---|---|---|
| p1 | UP | F01 > 0 ∧ F03 > 0 |
| p2 | UP_Q | UP ∧ F18 = 1 ∧ F19 = 1(영업이익·영업현금흐름 > 0) |
| p3 | UP_DIP | UP ∧ F10 < 0(20세션 수익률 음 — 상승 추세 안의 조정) |
| p4 | UP_COOL | UP ∧ F01 상위 3분위 아님(과열 아님) |
| p5 | UP_SM | UP ∧ SM 상위 3분위 |
| p6 | UP_RS | UP ∧ F08 ≥ 0.70 |
| p7 | DOWNTREND | F01 < 0 (대조 — 추세 밖 눌림) |

## 6. 3군 — 상태만(트리거 없음): "좋은 종목 싸게" · 세력 매집

행 = R0V 행 전체를 (instrument, decided) 로 중복 제거한 무작위 모집단 표본. 조건 행 vs 같은 결정일 전체 표본. 판정 B10, B20 도 같은 기준으로 판정.

| id | 이름 | 정의 |
|---|---|---|
| s1 | CHEAP_Q | F18 = 1 ∧ F19 = 1 ∧ F05 ≤ −0.30 ∧ F21 상위 3분위 |
| s2 | CHEAP_Q_KDD | CHEAP_Q ∧ KDD ≤ −0.10 |
| s3 | CHEAP_Q_BEAR | CHEAP_Q ∧ F17 = bear |
| s4 | SM_ONLY | SM 상위 3분위 |
| s5 | SM_QUIET | SM 상위 3분위 ∧ F10 ≤ 0(가격은 안 오르는데 사들임) |
| s6 | LEADER_ONLY | LEADER |
| s7 | ACC3_ONLY | ACC3 |

## 7. 시험 수 · 보고

판정 시험 = 1군 70 + 2군 63 + 3군 7 × 2결과 = **147**. t ≥ 3.2(양측 p ≈ 0.0014) → 귀무 기대 거짓 양성 ≈ 0.2건.
국면(F17 bull/sideways/bear)·KDD(≤ −0.10 / 그 외) 분할은 **기술 통계로만** 보고한다(판정 아님). F17 은 KOSPI 420 달력일 추세 상태라
몇 주 조정은 bull/sideways 로 찍힌다 — "하락장" 해석은 KDD 와 함께 본다.
산출: `data/research/s2-conditions/report/`(`s2_tests.json`·`s2_cuts.json`·`s2_regime.json`), 스크립트 `scripts/research/s2_conditions.py`.

## 8. 1단계에서 재지 못하는 것 → 2단계(패널 재구축)

| 축 | 왜 지금 못 재나 | 2단계 |
|---|---|---|
| 섹터 강세 | S1 사건표에 섹터 열 없음, KR 업종 이력 원천 미확인(조사 중) | 섹터 일간 상대강도 열 |
| 매물대(VPVR POC·HVN) · 미체결 갭 메움 · FVG · 피보나치 0.618(C7) · 근거 겹침 수 | S1 33쌍에 없음(C7 은 S1 뒤 추가). `edge_events`(FVG_FILL·ZONE_RETEST 등)는 사건 자체 목표가 기준이라 변동성 짝 대조와 섞을 수 없음 | `level_engine` 밴드 근거를 (종목, 날짜) 열로 → 같은 대조 |
| US | US 사건표 없음, 일간 수급 원천 없음(13F 는 분기) | 같은 패널을 US 로 |

## 9. 변경 기록

- v1.0 2026-10-26 12:05 KST — 최초.
- v1.0a 2026-10-26 12:20 KST — 첫 실행(11:50) 뒤, 결과 파일을 열기 전: 수급 저장 값이 이미 원 단위인데 스크립트가 ×10⁶ 을 곱했다(`source_value_unit` = 원천 단위). SM20 은 3분위로만 쓰여 판정 행은 같고, 경계 기록 단위만 고쳐 재실행. 정의 변경 없음.
