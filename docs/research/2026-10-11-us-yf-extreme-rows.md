# 미장 yfinance 이관 이력의 극단 행·DEGRADED 품질 점검 (2026-10-11, 읽기 전용)

리드 요청(F2 대기열): 5a 측정 — US D1 CURRENT 의 '부서진/극단' 행 18,274 개·61 종목. ① 수정 뷰가 그 위에 원장 계수를 또 곱하는지(이중 조정) ② DEGRADED 가 스캔·러너·차트에서 실제로 걸러지는지 ③ 정정 방향. 실 lake·원장은 바꾸지 않았다. 스크립트·중간 산출물은 작업자 scratch(저장소 밖).

## 1. 대상 (실측)

- 기준: `bars/market=US/tf=D1` 202개월 CURRENT 세대에서 |open/high/low − close| > i32 tick 또는 close > 1e13 tick.
- 결과: **18,274 행 · 61 종목, 전부 `yfinance_adjusted_history` · DEGRADED**. 날짜 2016-09 ~ 2024-12, 수령(`pit_available_at_ns`) 2026-08-24 ~ 09-05.
- 큰 순: NUWE 1,455 행(최대 종가 $1.05e12), XTIA 949($6.5e11), TOPS 255($1.3e11), PPCB 903($1.0e11), JAGX 1,294($1.6e10), XXII 1,857, CETX 1,543, ZNB 1,570, … 1~4 행짜리 20여 종목.
- 거래량 0 비율이 대부분 85~100 %. yfinance 가 누적 병합 계수로 거래량을 나눠 1주 미만이 되면서 0 으로 반올림된 것으로, **실제 무거래가 아니다**.
- 기준(극단치)에 걸린 행만이고, 같은 종목의 덜 극단적인 yf 행도 같은 방식으로 조정돼 있다.

## 2. ① 이중 조정 — 이 행들에는 없다 (실측)

- 오늘 이음매 감사(`2026-10-11-yfinance-seam-audit.md`)의 뷰 기준 이음매 비로 확인했다. 원장 자본 계수를 지금 커널 규칙(이관 봉은 수령일까지 조정됨으로 간주)으로 적용한 마지막 yf 봉 → 첫 KIS 원가 봉 비율이다.
- 61 종목 중 **53 개가 연속**이다(|log 비| ≤ log 1.3). yfinance 가 이미 넣은 누적 병합과 원장 계수가 맞물려, 뷰가 같은 계수를 또 곱하지 않는다. $1e5~$1e12 종가는 수년간 반복된 역분할이 오늘 기준으로 소급 반영된 **정상적인 조정가**다(오류가 아니라 크기의 문제).
- 불연속 8: BDRX 0.41 · ENVB 0.066 · SMX 0.69 · VTAK 0.77 · PPCB 0.28 · ZNB 1.33 · CHAI 0.68 · FXHO 0.75. 이음매 감사 §2 (b)(c)(d) 범주(실측 기준일·yf 미반영 역분할·2024-10 이전 원장 공백)로 이미 분류된 문제다. 러너 유니버스는 0.
- 커널상 남은 위험 하나:
  - `assign_basis_received` 는 레인마다 원천의 **최대** 수령일을 그 원천 전 봉의 `through` 로 쓴다.
  - 09-05 뒤에 일별로 추가된 yf 행이 있는 46 종목(유니버스 4: FSLR·KHC·CBOE 등)은, 09-05 에 받은 옛 봉에도 09-05 ~ 그 수령일 사이 사건이 '반영됨'으로 간주된다.
  - 그 구간 원장 사건을 실측하니 **배당 6 건**(AGM.A·BPOPM·CIG.C·GEF.B·GTN.A·UHAL.B), 분할 0. 총수익 되돌림(F1)이 그 배당을 옛 봉에서 한 번 더 되돌리는 소폭 오차가 생긴다.
  - 고치려면 `through` 를 원천 전체 최댓값이 아니라 **봉이 속한 수령 묶음(파일)의 수령일**로 잡아야 한다(F2 의 실측 기준일과 같은 자리).

## 3. ② DEGRADED 는 이 행들을 거르지 않는다 — 거르는 건 거래량 0 규칙 (코드 추적 + 실측)

- **DEGRADED 는 '나쁜 행' 표지가 아니다.** 모든 `yfinance_adjusted_history` 행(8,294,596)에 붙는다. 거래대금이 없다는 이유다(`scripts/ops/migrate_us_ledgers.py:33-34,226`).
- **실제로 극단 행을 지우는 규칙**은 `stock-lake/src/d1_session.rs` 규칙 6 `mark_no_trade`(거래량 0 세션 제외)다. 모든 Rust D1 판독(`read_committed_bars*`, `read_d1_partition`)이 이 규칙을 거친다.
  - 18,274 중 **16,928(93 %) 제거**.
  - **1,346 행(59 종목)은 거래량이 0 이 아니라 남는다**(JAGX 185 · XTIA 100 · HIND 97 · APVO 64 …).
- **소비자별:**
  - **러너 봉 저장소·파생(ATR·평균 거래량·돌파·존):** DEGRADED 를 받아들이고 값을 계산에 쓴다(`bars.rs:768-774`, `derive.rs` 품질 = 창의 최악 품질). 그러나 운영 `daily_history_from = 2024-09-02` 이후의 극단 행은 20(거래량 0 아님 17, 유니버스 0)이라 **러너·S04 등급 영향은 사실상 없다**.
  - **S04 등급(`derive_grade.rs`)·stock-analysis 스크린:** 품질을 아예 보지 않는다. 창 밖이라 이 행들은 영향 없음.
  - **데스크 차트:** 거래량 0 이 아닌 극단 행을 그리고, 품질 이상 배지만 단다(필터 없음). 값은 뷰 기준 조정가라 수치 자체는 맞다(로그 축이면 정상적으로 보임).
- **더 큰 발견 — 품질 전파가 발견 신호를 끈다(정적 분석, 가동 확인 필요):**
  - 레인(마지막 절단 뒤)에 DEGRADED 봉이 하나라도 있으면 그 종목의 ATR·BREAKOUT·ZONES 사실 품질이 DEGRADED 가 된다.
  - discovery 는 HEALTHY 사실만 받는다(`discovery.rs:427-434` `healthy_fact`). 전략 평가도 HEALTHY 만 Known 이다(`eval/value.rs:63-65`).
  - **러너 창(2024-09-02~) 안에 yf 행이 있는 US 종목 = 561, 그중 러너 유니버스 132**(SHOP·QXO·SNDK·OUST·AMTM·SEI·CURB·EXE·PENG …, 이음매가 2024-09-02 뒤 — 거래소 이전·신규 KIS 코드 등).
  - 이 종목들은 거래대금이 없다는 이유만으로 돌파·존 신호가 HEALTHY 가 못 돼 **발견되지 않을 수 있다**. 가격·거래량 사실의 품질은 거래대금 부재와 무관하다.

## 4. ③ 정정 방향 — 제안

| 안 | 내용 | 효과 | 결정 |
|---|---|---|---|
| A (권고·우선) | 품질 의미 분리: **거래대금 부재만을 이유로 한 이관 DEGRADED** 는 거래대금을 읽지 않는 사실(ATR·평균 거래량·돌파·존·S04 등급)의 품질을 낮추지 않는다. lake 재작성 없이 판독 규칙으로 한다. 이관 원천이 선언한 사유(`yfinance_adjusted_history` = 거래대금 없음)를 원천 목록 상수로 두고, 그 원천 봉은 가격·거래량 창에서 HEALTHY 로 센다. 거래대금 기반 사실(세션 활동 turnover floor 등)에서는 DEGRADED 유지 | 유니버스 132 종목의 발견 신호 복구(가동 확인 필요) | 리드(러너 입력 의미 변경 → 골든 먼저) |
| B | `through` 를 봉의 수령 묶음(파일) 수령일로(§2 위험) — F2 실측 기준일 데이터셋과 함께 | 늦은 일별 추가 46 종목의 배당 되돌림 오차 제거 | F2 와 묶음 |
| C | 61 종목(+불연속 8)의 원가 이력 재수집(Tiingo raw close + splitFactor, F3 키 실행과 같이) → yf 조정 이력 대체 | 거래량 0 인공물·극단 크기 해소, 원장 공백(d) 동시 해소 | 키 실행 승인(리드) |
| D | 극단 행 판독 제외 | 정보만 잃음 — 값은 정상 조정가이고 러너 창 밖 | **권고 안 함** |

- 분리 표기 vs 판독 제외: **판독 제외는 권고하지 않는다.** 극단 가격은 오류가 아니라 누적 병합의 정상적인 소급 조정이다. 이미 거래량 0 규칙이 93 % 를 지웠고, 남은 1,346 행은 러너 창 밖이다.
- 다만 거래량 0 이 '무거래'로 해석돼 그 세션 가격까지 지워지는 것은 정직하지 않다(실제는 '거래량 미상'). 그래서 C(원가 재수집)가 근본 해법이다.

## 4-1. A 적용 결과 (2026-10-11, 리드 승인 — 결함 수정)

- 규칙: `stock_data::volume_basis::TURNOVER_ABSENT_DAILY` = (`yfinance_adjusted_history`, `TURNOVER_ABSENT`, 모든 revision) · (`tiingo_eod`, `TURNOVER_ABSENT`, revision 0 만 — 이후 revision 은 `restate_tiingo_float32 --round-row` 반올림 정정일 수 있다). `daily_price_quality`: 그 원천의 `DEGRADED` 이고 거래대금이 실제로 없는 행 = 가격·거래량에 대해 `HEALTHY`. 거래대금은 그대로 없음이다(거래대금 기반 사실은 계속 모름). 적용 지점은 `lake_daily::daily_fact_labelled` 한 곳이다.
- 실측(`stock-host/tests/lake_daily_measure.rs` `measure_daily_lane_quality`: 배포 `shadow_config.json` + 러너 자체 `LakeDailyBackfill`, US `daily_history` 2024-09-02 ~ 2026-10-09, 실 lake 판독):

| | 변경 전 | 변경 후 |
|---|---:|---:|
| 대상(러너 창 안에 yf 행 · 배포 US 유니버스) | 132 | 132 |
| 레인 품질 HEALTHY | 9 | **130** |
| 레인 품질 DEGRADED | 123 | 2 |
| 레인 안 DEGRADED 봉 합계 | 26,593 | 545 |
| 봉 값 다이제스트(가격·스케일·거래량·거래대금) 동일 | — | 132 / 132 |
| ATR(14) 동일 | — | 132 / 132 |

- 남은 DEGRADED 2(BNY 71 봉 · SOBO 474 봉, 저장소 501 봉 깊이 안)는 `kis_us_daily_history`(stock-migrate 이관 차트 시계열)이다. 그 `DEGRADED` 는 `gap_count != 0`/미상이라 다른 사유로 그대로 둔다.
- 값은 하나도 바뀌지 않았다(다이제스트 동일). 바뀌는 것은 ATR·평균 거래량·돌파·존 사실의 품질(→ HEALTHY)뿐이다. 그래서 discovery(`healthy_fact`)와 전략 평가(HEALTHY = Known)가 이 종목들을 판단에 넣는다.

## 4-2. B 설계·영향 (읽기 전용 실측, 2026-10-11)

- **지금 규칙**(`stock_data::adjust::view::assign_basis_received`): 레인마다 이관 원천의 `through` = 그 원천 **모든 봉**의 max(봉 날짜, 수령일). 원천 하나에 한 값이다. 근거 주석은 '정지 종목의 이력을 재상장일에 받으면 마지막 봉보다 늦은 수령일까지 조정돼 있다'(214680, 2026-10-03)이다.
- **실측 — 수령 묶음이 여럿인 yf 레인이 대부분이다**:
  - yf 행이 있는 5,418 종목 중 **4,988** 이 수령일 둘 이상이다.
  - 4,863 은 2026-08-24 와 2026-09-05 두 묶음이다. 08-24 묶음 = 최근 구간(봉 2024-08-22 ~ 2026-08-21), 09-05 묶음 = 옛 이력(2016 ~ 2024 파일).
  - 나머지 125 는 08-24 뒤 일별 추가(최대 10-02)다.
  - 지금 규칙은 08-24 에 받은 최근 구간 봉도 '09-05 까지 조정됨'으로 본다.
- **그 사이 원장 사건**(각 종목의 첫 ~ 마지막 yf 수령일 사이 ex): 분할 계열 **0** · 배당 **329 건 / 328 종목(유니버스 228)**. yf 는 총수익 가격이라 F1 되돌림이 그 배당을 08-24 묶음 봉에서도 되돌린다. 실제로는 그 봉에 없던 배당이다.
  - 영향 행 19,143 개, 그중 러너 창(2024-09-02 ~) 안 8,993 개(러너 창 안 yf 행 = 이음매가 늦은 종목).
  - 크기 = 배당 / 직전 종가: **중앙 0.51 % · p90 1.21 % · 최대 3.03 %**(ICL 09-02). 배당 전 최근 yf 봉이 그만큼 낮게(되돌림 과다) 놓인다. 단절 수준 아래라 절단·검증 대기로는 보이지 않는 계통 오차다.
- **B 변경안**: `through` 를 원천 전체가 아니라 **봉마다** = max(그 봉의 날짜, 그 봉의 수령일). 수령 묶음(파일)마다 한 값이 되는 셈이다(한 파일의 행은 수령일이 같다). 정지·재상장 사례(214680)는 그 파일의 모든 행이 재상장일에 수령돼 지금과 같은 값이다. 바뀌는 것은 수령일이 다른 묶음이 한 레인에 섞인 경우뿐이다.
  - 변경 지점: `assign_basis_received` 한 함수(stock-data).
  - 시험: 기존 214680 사례 그대로 + 두 묶음 사이 배당(앞 묶음 봉은 되돌리지 않고 뒤 묶음 봉만) + 두 묶음 사이 분할(앞 묶음 봉에 곱함).
  - 러너 입력 의미 변경 → 골든 먼저. 실측표 = 영향 행의 뷰 종가 전·후(배당 크기만큼 이동) · 이음매 연속성(이음매 감사 비율) 전·후.
- **B 가 풀지 않는 것**: yfinance 실제 조정 기준일이 수령일보다 이른 문제(이음매 감사 §2 (b), 07-20 무렵부터 섞임)는 F2 본래의 '실측 기준일' 몫이다. B 는 수령일 가정 안에서 묶음을 섞지 않는 수정이다.

## 4-3. B 적용 결과 (2026-10-11, 커밋 7cf08f40 — `price-policy.2026-10-11.8`)

| 측정 | 값 |
|---|---|
| 방법 | `measure_view_closes`(52d9208b) — 배포 설정·lake 를 러너처럼 읽는다(PriceBasisBook + 러너 일봉 백필, 2024-09-02~2026-10-09). 다중 수령 yfinance 328 레인을 변경 전·후 빌드에서 각각 돌려 비교 |
| 비교한 봉 | 163,000 |
| view 종가가 바뀐 봉 | **5,220 봉 · 13 레인** (GEF.B 484 · UHAL.B 482 · BF.A 479 · CIG.C 478 · KHC 476 · BF.B 475 · CBOE 475 · ITIC 473 · PBR.A 469 · GTN.A 406 …) — 러너 창 안에서도 yfinance 행으로 읽히는 레인 |
| 방향·크기 | 전부 하락: 중앙 0.81 % · p90 1.51 % · 최대 1.61 %. 앞 묶음이 가진 적 없는 배당의 되돌림이 빠진 만큼 내려간다 |
| factor_revision | 328 레인 모두 바뀜(정책 문자열을 포함하므로) |
| 전체 이력 기준(§4-2 실측) | 19,143 행 · 328 종목, 예전 되돌림 오차 중앙 0.51 % · 최대 3.03 % — 러너 창 밖 행은 차트·연구에 영향 |

- **골든:**
  - 새 골든 `golden_adjust_receipt_batches` 3개(봉별 수령 기준 · 수령 사이 분할 · 수령 사이 배당). mutation 확인: 옛 원천별 규칙이면 셋 다 실패한다.
  - stock-host 분석 골든 5개는 정책 문자열과 그 해시(factor_revision)만 바뀌었다.
- **도중에 잡은 결함:** 영수일이 없는 `assign_basis` 가 봉별 규칙을 그대로 타면, 각 봉을 제 날짜까지만 조정된 것으로 보아 이력이 이미 담은 사건을 다시 곱한다. 기존 골든 `basis_follows_the_migration_lineage` 가 잡았고, `assign_basis` 는 원천의 마지막 봉 기준을 그대로 유지한다.
- **후속:** US edge 통계는 .7 뷰로 계산된 것이라 다시 돌려야 한다(리드).

## 4-4. C0 실행 — 설치일(2026-10-12) 단계 (af, 2026-10-11 밤)

C0 커밋 1e454250 뒤 실행 계획이다. 형식은 33 의 설치일 순서(`2026-10-11-shadow-readiness.md` §3.2~3.6)를 따른다. 키가 필요한 명령은 97 의 1회성 작업으로 돈다. 세션은 `env\*.env` 를 열지 않는다.

- **입력:** `2026-10-11-us-yf-extreme-rows/c0_symbols.txt`(60 = §1 측정의 61 − ABTC, 리드 97 결정 10-11 밤 — 아래 제약 1). 이번 달 원장 DONE 16(ALLR·BDRX·CETX·DCOY·DUO·EJH·ELAB·ENVB·FRGT·GDHG·KXIN·ONCO·PAVS·SMX·VTAK·XHG)은 다시 부르지 않는다.
- **한도(Tiingo 무료):** 원장 44 + 원가 60 = 104 호출, 쉼 75초에 약 2.1시간. 일 1,000 중 104. 월 고유 500 중 이번 달 259(10-04 218 · 10-10 43) + 신규 44 = 303(원가 단계는 같은 종목이라 늘지 않음). Tiingo 를 쓰는 다른 예약 작업은 없다(10-11 밤 `\STOCK\` 목록).

### 확인된 제약 2가지 (코드 대조)

1. **ABTC 는 원가 단계에서 뺀다(배포 유니버스).**
   - `--replace-migrated` 는 깨진 행만이 아니라 lake 첫 원가 봉 앞의 이관 세션을 모두 원가로 바꾼다.
   - 61 중 이관 행이 러너 창(2024-09-02~) 안에 있는 종목은 15개다: ABTC·AVX·CHAI·DCOY·EMPD·FXHO·GMEX·HIND·KUST·PPCB·QCLS·SUNE·SVRN·YHC·ZNB. 그중 배포 유니버스는 ABTC 하나다.
   - 그래서 ABTC 를 넣으면 러너 창 안 봉의 기준(수정주가 → 원가 + 원장)과 품질이 바뀐다. 매매 입력이 바뀌는 일이라 이번 실행에서 뺀다.
   - 리드 97 결정(10-11 밤): ABTC 는 이번 C0 의 두 단계에서 모두 뺀다. 원장 단계도 빼는 이유: 러너 유니버스 종목의 원장에 Tiingo 행이 처음 들어가면, 다른 원천과 비율이 다를 때 사건이 미해결로 바뀔 수 있다.
   - 품질 규칙(제약 2)을 고친 뒤 ABTC 를 다시 넣는다.
   - 러너 데이터 준비도 문서(`2026-10-11-runner-data-readiness.md`)의 'ABTC 는 2019 행뿐이라 영향 없음'은 깨진 행만 본 판단이었다. 거기도 고쳤다.
2. **C0 로 쓴 tiingo 행은 가격·거래량 사실에서 DEGRADED 로 읽힌다.**
   - `stock_data::volume_basis::TURNOVER_ABSENT_DAILY` 는 `tiingo_eod` 의 '거래대금만 없음' 표지를 revision 0 에만 인정한다. 그 뒤 revision 은 `restate_tiingo_float32 --round-row` 반올림 정정일 수 있기 때문이다.
   - C0 행은 이관 행(revision 0) 위의 revision 1 이다. 그래서 대체한 yfinance 행(모든 revision 이 HEALTHY)보다 품질이 낮게 읽힌다.
   - 이 판정은 읽을 때 계산된다. 규칙만 고치면 lake 를 다시 쓰지 않아도 된다(설계 = 아래 '설계 후속').
   - 영향 범위(정정 10-11 밤): 이 규칙을 쓰는 곳은 러너 경로 `lake_daily::daily_fact_labelled` 하나다(§4-1).
     - 데스크·스캔(`stock_lake::d1_session`, `stock-analysis` `scan_setups`)은 행 품질을 읽지 않는다.
     - 그래서 러너 밖 14개는 값만 바뀌고(수정주가 → 원가 + 원장) 품질 영향은 없다. 영향은 러너 유니버스 종목뿐이고, 지금은 ABTC 하나다(이번 C0 에서 뺌).

### 설계 후속: C0 행의 품질 판독 (리드 97 2026-10-11 '구별 근거를 설계에 먼저')

- **구별 근거 = 같은 봉의 바로 앞 revision 의 원천.**
  - bars 행에는 `supersedes`·정정 사유 칸이 없다(`stock_stream::pipeline::BarRow` — 원천·revision·품질·수령 시각뿐).
  - 그러나 커밋된 세대는 한 봉의 모든 revision 을 지우지 않고 담고, 같은 봉은 같은 달 파티션에 있다. 러너는 그 세대의 행을 모두 돌며 변환한다(`lake_daily.rs` 1045행 루프·1611행 변환).
  - C0 정정 = `tiingo_eod` r(>0) 바로 앞 revision 이 이관 원천(`bars_ingest::merge::MIGRATED_SOURCES`)인 행.
  - 반올림 정정 = `tiingo_eod` r(>0) 바로 앞 revision 이 `tiingo_eod` 인 행(`restate_tiingo_float32 --round-row`).
- **바꿀 곳(2곳):**
  - `volume_basis::daily_price_quality` 에 `superseded_source: Option<&str>` 를 더한다. `tiingo_eod` 는 revision 0 이거나, 바로 앞이 `MIGRATED_SOURCES` 일 때 '거래대금만 없음' 으로 본다.
  - `lake_daily` 의 두 변환 루프가 파티션마다 (종목, ts) → revision → 원천 색인을 한 번 만들어 넘긴다(행 수에 선형).
- **골든 먼저(매매 입력 의미 변경):** 바꾸기 전 코드로 셋을 기록한다 — 이관 r0 + tiingo r1(C0), tiingo r0 + tiingo r1(반올림), tiingo r0 만. 바꾼 뒤에는 첫째만 `HEALTHY` 로 바뀌어야 한다.
- **효과:** 이미 쓴 C0 행에도 소급된다(lake 재작성 없음). 그 뒤 ABTC 를 원장·원가 단계에 다시 넣는다.
- **때:** Shadow 시작 뒤(리드 97). 다음 cargo 슬롯·게이트.

### C0-1 원장 보강(키, 44 호출, 약 55분)

- **순서:** 새 휠이 필요 없어 설치 전(10-11 밤)에도 돌릴 수 있다.
  - 근거: 이 경로(`backfill_corporate_actions`·`ingest_kr_events`·`commit_corporate_actions`·`providers/us/tiingo_actions`·`stock-py`)는 설치본 휠의 커밋 fd444624 뒤로 바뀌지 않았다.
  - fd444624 뒤 Rust 행 규칙 변경은 `break_verdicts.rs`(IDENTITY_CHANGE)뿐이다. venv-desk 휠(fd444624)에 이 경로가 부르는 stockcore 함수가 모두 있다.
  - 설치 뒤에 하면 IDENTITY_CHANGE(3)와 lake 쓰기를 겹치지 않는다. 05:00 전에 끝나야 한다(설치 05:10).
- **명령(1회성 작업, 기존 `STOCK OneOff ksd refetch` 와 같은 런처):**

  ```
  C:\stock\bin\stock-launch.exe C:\stock\bin\data-job.cmd corporate_actions --phase backfill --source tiingo_actions --from 2010-01-04 --symbols-file docs\research\2026-10-11-us-yf-extreme-rows\c0_symbols.txt
  ```

  - `data-job.cmd` 는 저장소로 `cd` 하므로 상대 경로가 맞다.
  - 래퍼는 `env\trade.env` 에서 `TIINGO_API_KEY` 하나만 읽고, 원장 `data\state\ca_backfill\tiingo_actions.json` 을 쓴다.
- **dry-run 을 두지 않는 이유:** 이 작업의 dry-run 도 실제로 호출하고 원장에 센다(job 머리말). 같은 경로가 10-04(218)·10-10(43)에 돌았다.
- **합격:**
  - exit 0, 출력 `남은 단위 0`.
  - 원장에서 c0_symbols 60 단위가 모두 `DONE`.
  - 404 는 그 단위 `FAILED`(exit 2) → 한 번 더 실행. 그래도 실패면 그 종목은 Tiingo 원장이 없다고 기록한다.

### C0-2 원장 커밋(키 불필요)

- **왜 직접 돌리나:** 매일 작업 `STOCK Data corporate_actions commit US` 는 화~토 07:40 이라 월요일에는 돌지 않는다.
- **명령:**

  ```
  C:\stock\bin\data-job.cmd corporate_actions --phase commit --market US --dry-run
  C:\stock\bin\data-job.cmd corporate_actions --phase commit --market US
  ```

- **합격:**
  - 두 번 모두 exit 0.
  - dry-run 의 추가 행에 c0 종목의 `tiingo_actions` 행이 있다.
- **원장 라벨:** 원장이 바뀌므로 `[runner] corporate_action_revision` 이 바뀐다.
  - Shadow 시험 기록에 넣으려면 9(Shadow 시작) 전에 끝낸다. step o 가 deploy init 직전에 다시 계산한다(7932c75d).
  - 라벨은 bars 를 세지 않으므로 C0-3·4 는 9 와 무관하다.

### C0-3 원가 표본 3종목(키, 3 호출) → C0-4 나머지 57

- **순서:**
  - C0-2 뒤에 한다. 원장이 분할을 먼저 설명해야 원가 봉이 들어왔을 때 뷰에 설명 안 된 이음매가 생기지 않는다.
  - 설치(1) 뒤에 한다. C0 병합 예외가 새 휠에 있다. 옛 휠이면 `커밋 거부`(exit 3)로 아무것도 쓰지 않는다(실패 닫힘).
- **dry-run 대신 표본 커밋인 이유:** `backfill_us_history.py --dry-run` 은 호출은 하지만 병합·커밋(`commit_partition`)을 거치지 않는다. 그래서 C0 경로를 시험하지 못한다(메모리 'dry run must run the commit's validator').
- **명령(1회성 작업):**

  ```
  cmd /c cd /d C:\Users\ddolm\orca\stockbot-v3 && set "PYTHONPATH=C:\Users\ddolm\orca\stockbot-v3\python;C:\Users\ddolm\orca\stockbot-v3" && set "PYTHONUTF8=1" && C:\stock\venv-dev\Scripts\python.exe scripts\ops\backfill_us_history.py --lake-root data\lake\canonical --state-dir data\state --env-file env\trade.env --from 2010-01-04 --parity-period 2026-09 --replace-migrated --symbols ACON,NUWE,XTIA > data\state\logs\c0_raw_sample.log 2>&1
  ```

  - 표본 = 짧은 종목 ACON + 역분할이 많은 NUWE·XTIA.
  - 인터프리터는 저장소 밖 venv-dev 다. 설치 step f 가 새 stockcore 휠을 venv-desk·venv-dev 에 넣는다.
  - 옛 1회성 작업 `STOCK OneOff hist us tiingo retry` 는 저장소 `.venv` 를 부르므로 쓰지 않는다.
- **표본 합격:**
  - exit 0.
  - 종목마다 `씀 <첫날>~<끝날> N행(lake 첫 원가 봉 앞)` 이거나, `nothing-before`, 또는 파리티 거부(KIS 2026-09~ 원가 대조 공유 10세션 이상·0.5 % 안 99 % 이상 — 못 미치면 쓰지 않는다).
  - 파티션마다 `committed=True exit=0`, `커밋 거부` 없음.
- **C0-4:** 같은 명령에서 `--symbols` 를 60종목(ABTC 제외)으로 하고 로그를 `c0_raw.log` 로 한다. 진행 기록(`progress-2010-01-04-replace-migrated.json`)이 표본 3을 건너뛴다.

  ```
  ACON,AKAN,ALLR,APVO,AVX,BDRX,CELZ,CETX,CHAI,CNSP,DCOY,DUO,EDBL,EJH,ELAB,EMPD,ENVB,FRGT,FXHO,GDHG,GMEX,GNPX,GRI,GWAV,HIND,HOLO,HSDT,HUBC,JAGX,JZXN,KUST,KXIN,LGHL,MLGO,NUWE,ONCO,PALI,PAVS,PPCB,PSHG,QCLS,QNRX,REVB,RNAZ,SINT,SMX,SUNE,SVRN,TGL,TNXP,TOPS,TRNR,VTAK,WNW,WOK,XHG,XTIA,XXII,YHC,ZNB
  ```

  - exit 0 = 모두 결론. 4 = 남은 종목 → 다시 실행. 2 = provider 실패 → 나중에 다시. 1 = `ingest_daily.US` 잠금(미장 일봉 적재와 겹침) → 다시.
- **뒤:**
  - edge stats US 재실행(33 표 5)은 C0-4 뒤에 하면 한 번으로 끝난다(60 종목의 과거가 바뀐다).
  - af 는 §1 측정을 다시 세어(읽기 전용) 남은 극단·DEGRADED 행을 보고한다.

### C0 결과 — 실행·검증·재측정 (2026-10-12, af, 읽기 전용 측정)

- **실행.**
  - C0-3 표본: 10-12 02:34:50~02:39:52, 1회성 작업 `STOCK OneOff C0-3 raw sample 20261012`(97), exit 0, 호출 3. ACON ok:506 · NUWE ok:3072 · XTIA ok:115, 151 파티션 3,693행.
  - C0-4 나머지: 02:51:43~04:06:50, `STOCK OneOff C0-4 raw rest 20261012`(97), exit 0, 호출 57. ok 54 · `nothing-before` 2(DUO · EMPD) · `unverified` 1(VTAK — Tiingo 5행 2026-10-05~09, KIS 대조 세션 0). 201 파티션, 로그 rows 77,650.
  - 출처:
    - `data\state\logs\backfill_us_history\US-2026-10-12.log`(종목 줄 · 파티션 줄 · `done exit=` 줄) · `data\state\logs\c0_raw_sample.log` · `c0_raw.log`.
    - 진행 기록 `data\state\backfill_us_history\progress-2010-01-04-replace-migrated.json`: 60 = ok 57 · nothing-before 2 · unverified 1.
    - 파티션 매니페스트 `data\lake\jobs\us-history-<달>-*.json`: `skipped` = 종목별 메모. 로그에 안 찍히는 nothing-before 도 여기 있다.
- **lake 검증.** 커밋한 파티션마다 직전 세대와 새 세대를 비교했다(`bars/market=US/tf=D1/period=*/gen-*/part-0000.parquet`).
  - 대상 밖 행(다른 종목, C0-4 에서는 표본 3 포함)은 바뀌지 않았다. C0-4 에서 11,222,551행이 Arrow 정렬 비교로 같다.
  - 추가 행은 모두 대상 종목의 `tiingo_eod` 이고, 이관 행은 바이트 그대로 남는다.
    - C0-3 3,693행: yf r0 위 r1 2,548 · NUWE 2012-02~2016-08 새 세션 r0 1,145.
    - C0-4 77,456행: 이관 위 r1 62,472(`yfinance_adjusted_history` 61,458 · `kis_us_daily_history` 1,014) · 새 세션 r0 14,984.
  - 추가 원가 행 중 §1 극단 기준에 걸린 것은 0.
  - C0-4 로그 rows 와 추가 행의 차 194 는 병합 규칙 2(값이 같으면 원천과 무관하게 재관측, `bars_ingest/merge.rs` 머리말 2)다.
    - BDRX 2015-12~2016-09 에 이미 있던 `tiingo_eod` 188행.
    - yf·KIS 행과 값이 같은 6행(PALI · PSHG · CELZ · FXHO).
- **§1 재측정.** C0 전 극단 행 18,274(§1 측정 산출물)마다, 그 봉의 지금 CURRENT 최신 revision 을 봤다.

| | 행 | 종목 | 거래량>0(읽힘) |
|---|---:|---:|---:|
| C0 전 극단 행 | 18,274 | 61 | 1,346 |
| 원가(`tiingo_eod`)로 대체 | 16,505 (90.3 %) | | |
| 남음 — Tiingo 이력이 늦게 시작(티커 변경 · SPAC 합병 전 이력) | 1,444 | 11 | 224 |
| 남음 — Tiingo 행 없음·거부(MISSING 표지) | 322 | 20 | 27 |
| 남음 — ABTC(제외 결정) | 3 | 1 | 3 |
| 남음 계 | 1,769 | | 254 |

  - '읽힘'은 판독 규칙 6(거래량 0 세션 제외)만 반영한 상한이다. 같은 세션 다른 라벨의 원가 봉 옆 이관 봉을 버리는 규칙 3 은 반영하지 않았다.
  - 이력이 늦게 시작한 11종목(Tiingo 첫날 · 남은 행):
    - XTIA 2024-03-12 · 949 / DCOY 2026-01-07 · 178 / EMPD 2025-07-31 · 167 / KUST 2026-01-07 · 76 / HUBC 2023-02-28 · 40 / VTAK 2026-10-05 · 17.
    - LGHL 2020-06-16 · 9 / FXHO 2026-07-01 · 4 / XHG 2024-05-29 · 2 / GMEX 2026-03-11 · 1 / DUO 2024-09-27 · 1.
  - 행 없음·거부 20종목: GWAV 53 · PPCB 52 · NUWE 30 · ZNB 30 · CETX 29 · XXII 23 · EDBL 19 · JAGX 18 · HSDT 16 · EJH 16 · SMX 12 · BDRX 8 · TRNR 6 · TOPS 3 · SINT 2 · ENVB · FRGT · PAVS · GRI · HUBC 각 1.
    - 행별 거부 사유는 남지 않는다(로그는 종목별 개수만 적는다).
    - 1달러 미만 가격의 소수 5자리 이상(`tiingo_daily` 머리말, 리드 결정 2026-10-06)이 유력하지만 행별로는 확인하지 않았다.
    - 모두 그 세션에 `bar-status:D1:<날>:MISSING:<종목>` 표지가 있는 세션이다. Tiingo 값이 yf 와 같아 yf 가 최신으로 남은 재관측 6세션(병합 규칙 2 — CELZ 2023-12-20 · 2024-04-11 · 2024-06-13, PSHG 2024-03-26, PALI 2024-06-13, FXHO 2026-07-01)은 극단 행이 아니라 이 322 에 없다(대조함).
  - DEGRADED:
    - `tiingo_eod` 행도 거래대금이 없어 `DEGRADED` 로 쓴다(매니페스트 `degraded_rows` = `rows`). 표지는 설계대로 그대로다.
    - 러너 판독 품질(제약 2)은 C0 r1 행을 DEGRADED 로 읽는다. 그러나 60종목 중 배포 유니버스 종목이 없어 러너 영향은 0 이다.
    - 새 세션 r0(1,145 + 14,984)은 같은 규칙에서 가격·거래량 HEALTHY 로 읽힐 것이다(코드 읽기로 한 추정, 측정 안 함 — 러너 유니버스 밖이라 오늘은 무관).
- **소비자 뷰.** 데스크 `/api/v1/instrument/chart`(BACK_ADJUSTED, 재색인 뒤 `COMPLETE`)에서, 창 안 break mark 를 같은 날 yf r0 시계열 비율과 대조했다(±3 %).
  - 표본 3(ACON · NUWE · XTIA):
    - cuts 0. 창 안 표지는 모두 yf r0 에도 같은 비율로 있던 하루 변동이다(ACON 2024-02-26 ×0.3941 / yf ×0.3945, NUWE 2017-11-15 ×4.3767 양쪽 등).
    - XTIA yf → Tiingo 이음매(2024-03-11 → 03-12) ×0.898.
    - 원장 역분할이 원가 분할을 설명한다(NUWE 8건 중 6건이 C0-1·2 의 `tiingo_actions`).
  - C0-4 53종목: 창 안 표지 398 = 원래 있던 것 231 · yf 가 끼인 자리 125 · 새것 42.
  - **끼인 yf 봉의 스파이크 166 · 7종목:**
    - 기준: yf 가 읽히는 세션에서 들어오는 비와 나가는 비가 모두 1.5배를 넘고, 왕복은 1.25배 안. 그러니 166 은 하한이다.
    - PPCB 118(×2 ↔ ×0.5) · PSHG 19(×0.1 ↔ ×10) · ENVB 17(×15 ↔ ×0.065) · SVRN 7(×10 ↔ ×0.1) · BDRX 2(×3.8 ↔ ×0.25) · SMX 2(×0.007 ↔ ×128) · HIND 1(×3.5 ↔ ×0.35).
    - 이 7종목에서 yf 가 원가 사이에 끼여 읽히는 세션은 552 다(PPCB 366 · HIND 55 · PSHG 47 · BDRX 31 · SVRN 30 · ENVB 21 · SMX 2). 이것이 상한이다. 어긋남이 그 구간 전체인지는 종목마다 다르다(HIND 는 55 중 1 만 기준에 걸린다).
    - 기제: Tiingo 가 행을 주지 않은(거부한) 세션에는 yf r0 가 남아 원가 봉 사이에서 읽힌다. 이 종목들은 그 구간 yf 의 조정 기준이 원장과 어긋난다(§2 불연속 종목 + PSHG · SVRN 의 옛 구간). 그래서 그 봉마다 갔다 돌아온다.
    - C0 전에는 일관되게 어긋난 yf 시계열에 이음매가 하나였다.
  - **원장 누락 분할 후보 4** — 원가 시계열의 끊김이 같은 날 yf 에는 없다:
    - HOLO 2024-02-02 ×9.51(yf ×0.95) · HSDT 2018-02-20 ×5.73(yf ×1.09) · HIND 2021-06-17 ×1.93(yf ×0.93) · ZNB 2022-02-23 ×0.44(yf ×1.00).
    - 비율만 다른 5 는 양쪽 다 큰 변동이고 차이가 8~25 % 다: PPCB 2018-12-18 · 2020-07-27, SMX 2023-04-10 · 06-23, SUNE 2024-05-20.
  - yf 가 없던 앞 구간(2011~2020)에 새로 생긴 표지 33: PPCB 18 · CELZ 5 · TNXP 2 · TOPS 2 · XXII 2 · ZNB 2 · CHAI 1 · HSDT 1.
    - CELZ 2016-04-28 ×45.5 · ZNB 2013-08-05 ×17.5 · PPCB 2015-03-18 ×5.3 처럼 큰 비율은 원장의 옛 분할 누락이 의심된다.
    - 나머지는 팩트체크 대기다(설계대로 자르지 않고 이어 그린다). 표본의 NUWE 2012-07-09 ×1.93 도 여기에 든다.
  - 데스크 수정 뷰의 거래량은 원가 거래량을 이후 역분할 누적 계수로 나눈 뒤 정수로 반올림한다.
    - 그래서 다중 역분할 종목은 0 으로 보인다(ACON: 계수 144,720 → 창 안 539봉 중 216).
    - 저장 행은 실거래량이다(ACON 2023-05-30 40,952,377주 → 뷰 283 = yf 값).
- **edge stats US 재실행(33 표 5, 10-12 04:27~04:29).**
  - `edge_stats` · `edge_events` CURRENT 7 → 8. manifest `price-basis:price-policy.2026-10-11.9:BACK_ADJUSTED:799:8edf8c6c87297a82`(전 `.2026-10-10.6`).
  - 스파이크·누락 후보 날짜의 사건(세대 8, 괄호 = C0 전 세대 7): 사건일 80(28) · 결과일 83(21) · |MFE|·|MAE| > 20 ATR 21(11). 전체 3,731,850 사건의 약 0.004 % 다.
  - 첫 시도(04:20)는 crypto 빌드와 겹쳐 여유 0.29 GB 에서 멈췄다(쓴 것 없음). stock-analysis 최대 작업 집합은 2.1 GB 다.
- **한계(측정 사실):**
  1. Tiingo 는 지금 티커의 이력만 준다. 그래서 티커 변경 · SPAC 합병 전 이력 11종목 1,444행(XTIA 949 등)은 yf 수정주가 극단 행이 남는다. 옛 티커(예: XTIA ← INPX)로 받으려면 같은 회사인지 확인하고 월 고유 종목 한도를 써야 한다(미실행).
  2. Tiingo 가 주지 않은 세션의 yf 봉이 원가 사이에 끼여 읽힌다.
     - 쓴 창 안에서 yf 가 최신으로 남은 세션은 C0-3 169(거래량>0 66) · C0-4 3,273(2,170)이다. C0-4 쪽에는 값이 같은 재관측 6 이 들어 있고, 이 6 은 문제가 없다.
     - yf 조정 기준이 원장과 맞는 종목은 이어진다. 맞지 않는 7종목은 552 세션에 걸리고, 기준에 걸린 스파이크가 166 이다.
  3. 원가 시계열이 원장에 없는 분할을 드러낸 곳이 있다(위 후보 4, 앞 구간의 큰 비율).
  4. 데스크 수정 뷰의 거래량 반올림(위).
- **후속(리드 97, 10-12):**
  - 리더 규칙 — C0 창 안에서 같은 세션 원가 봉이 없는 이관 봉은 버린다 — 을 Shadow 뒤 SB-9(`superseded_source`)와 묶는다(골든 먼저).
    - 이 규칙은 기준이 맞아 이어지는 종목의 끼인 yf 봉(읽히는 2,236 중 552 를 뺀 약 1,684)도 버린다. 그 세션은 비게 된다. 이 선택은 설계 때 정한다.
  - 원장 누락 분할은 F2 잔여로 넘긴다. 둘 다 중앙 원장 SB-18 이다.
  - 이 종목들은 러너 유니버스 밖이라 Shadow 를 막지 않는다.
- 측정 스크립트는 작업자 scratch(저장소 밖)에 있다: 세대 비교 · 재측정 · 데스크 뷰 대조 · edge_events 집계.

## 5. 미확인

- §3 '발견 신호 꺼짐'은 코드 경로 추적 결과다. 가동 중 러너에서 해당 132 종목의 BREAKOUT/ZONES 품질이 실제로 DEGRADED 인지는 확인하지 않았다(러너 상태 판독 또는 다음 가동 로그로 확인).
- yfinance 누적 조정 계수의 1차 출처 대조(예: NUWE 2016 실제가 × 역분할 곱)는 하지 않았다.
