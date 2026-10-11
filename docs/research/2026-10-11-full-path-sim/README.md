# 전체 경로 시뮬레이션 판정 — 사전등록 후보 × 진입 타이밍 × S04 1.4.0 관리 × 비용 (2026-10-11)

작성: c2(전략 연구 리드), PM stockbot-v3-97 요청(10-11 첫 산출물). **읽기 전용 조사** — 코드 변경·빌드·lake/원장 쓰기 없음.
이 문서는 판정과 최소 구현 명세다. 구현 완료 보고가 아니며 전략 의미(STRATEGY.md)를 바꾸지 않는다.

## 1. 결론

1. **오늘은 없다.** 여러 해 과거에 대해 "사전등록 후보 집합 × 진입 타이밍 × S04 1.4.0 관리(`SWING_PM_V4`: 구조 손절 사다리·구조
   불타기·보유 시간 없음) × 비용 × KR/US"를 Rust 의미론으로 한 번에 돌리는 경로가 없다. 부품은 네 곳에 나뉘어 있다(§2).
2. **최소 구현 = 일봉(정밀도 `BAR_ONLY`) L2 하네스 1개**: `stock-analysis scan-setups`의 후보·타이밍 체결 규칙 +
   `counterfactual::simulate`의 V4 관리 커널(러너와 같은 `StrategyPolicy`·`daily_higher_low`)을 묶고, 빠진 세 가지 —
   ① X 종가 확인 → EXIT_BY_AVG ② KR 구조 불타기 ③ 판정 시점 D1 ATR14 — 를 더한 `stock-research` 하위 명령(§4).
   장중에서만 생기는 규칙(진입 확인 게이트 X-1·X-3, 단계 1 H1 본절, ① 선제손절, ③.42 역신호)은 과거 분봉이 없어 **끔으로 선언**한다.
3. **`stock-research run`(research_run)은 백테스터가 될 수 없다.** 러너·execd를 그대로 도는 유일한 정확 경로지만 5초 스텝이 강제되고
   (`step_ms` > `RECONCILE_INTERVAL_NS` 5 s 는 거절), 재생 피드가 요구하는 장중 lane이 KR M1 2026-08-20~ · US M1 09-04~ ·
   틱·호가 09-28~ 뿐이다. 역할 = 일봉 하네스 근사 오차를 최근 6~8세션에서 재는 **보정·인수 경로**.
4. **결정 필요 — 홀드아웃.** KR 2024-10~ 는 비교하려는 네 가설(현행 S04 발견·C6·전조 규칙·A8)과 V4 관리 선택 모두에 대해 이미
   열렸다(§5). MEA-15 기준으로 이 구간은 VALIDATION(오염)이고, 손대지 않은 구간은 앞으로의 Shadow 뿐이다.
5. **미장은 완전 생존 편향.** lake D1 US 6,261 종목 전부 마지막 봉이 2026 — 상장폐지 종목 0. 3,165 종목은 2016 시작.
   국장은 3,674 종목 중 876 종목이 2026 전에 끝나 상폐 등으로 끝난 종목이 들어 있다(§6).

## 2. 지금 있는 경로 4개

| 경로 | 의미론 | 기간·속도 | 후보 주입 | 진입 | 관리 | 판정 |
|---|---|---|---|---|---|---|
| ① `stock-research run` (`stock_host::research_run`) | 러너 + execd Shadow 그대로 = 정확 | 5초 스텝 강제. 테스트 주석: 거래일 하루 ≈ 디버그 빌드 1시간. 장중 lane 필요(§6) | `JsonlDecisionInputs` 가능 | 러너 | 러너 | 연구 기간 불가. 창 끝 보유 = FAILED `WINDOW_ENDED_HOLDING`(단계 2 미구현 → 긴 창은 일찍 청산된 거래 쪽 편향). D1 백필·호가 등은 pin 아닌 스냅샷 대조만 |
| ② `composition::counterfactual::simulate` (`entry_arms_d1.v1`·`swing_lattice_d1.v1`) | Rust `StrategyPolicy` + V4 사다리 + `manage::daily_higher_low`(러너와 같은 함수), `FeeSchedule` 정수 비용 | 일봉 | **없음** — 러너가 기록한 후보만 | 다음 세션 시가만 | **X 종가 이탈·EXIT_BY_AVG 없음**(`entry_structure_lo: None`) · **불타기 없음**(`add: None`) · 사다리 leg 없음 · 쿠션 ATR = 진입 고정(러너 = 판정 시점) · 120세션 censor | 관리 커널 재사용, 입력·누락 규칙 보강 필요 |
| ③ `stock-analysis scan-setups` (`scan-setups.2026-10-04.2`, 설치본 있음) | Rust, 수정 뷰(`edge`의 `MarketBasis`) | 741세션 53초(10-06 실측) | 셋업 28종(C6·A8 포함) + `baseline` = 러너 두 검출기 그대로(`is_breakout`·`is_rectangle_breakout`) | T1–T6 일봉 규칙 | **고정 2R 목표·X·20세션 종가** — V4 아님, f64 비용 | 후보·타이밍 재사용, 관리 교체. S04 X 가 러너 팩토리(베이스 존 하단)와 다름(A1 X = 30봉 저가) |
| ④ Python 시뮬 (`acc_management_sim` C2 · `exit_rules_sim` L0 · `mover_management_sim`) | V4 근사의 Python 재구현 | 빠름 | 자유 | 다음 시가·고가 돌파·1 ATR 눌림 | C2 ≈ V4 이나 ATR(`acc_management_sim` 단순 평균 vs 러너 Wilder)·H1 단계·과열 게이트·불타기 세부가 다름, 비용 왕복 0.45 % 상수 | 같은 커널 아님(stage1-readiness §4.3 "Python 에 수익률 복제 금지"). 2024-10~ 를 연 주체 |

## 3. 러너 V4 의미론 중 일봉 과거로 재현 가능한 것

| 단계 | 러너(오늘) | 일봉 하네스 v1 | 차이·근거 |
|---|---|---|---|
| 발견 | `D1_BREAKOUT_DETECTORS_V1` | 같은 함수 | scan-setups `baseline` |
| 시나리오 X/H | `SWING_SCENARIO_FACTORY_V2`: key levels(D1·W1) → `resolve_base_low`(3 ATR 안) → X, H = X − 0.5 ATR | S04 행 = 같은 팩토리(순수 함수) · 다른 셋업 = 셋업 E·X + 같은 쿠션 | 구조 없으면 미생성(`NO_INVALIDATION_STRUCTURE`) |
| 진입 확인 게이트 | tick RVOL ≥ 2.0 · 장중 누적 거래대금 · VI · 점심 억제 · 스프레드 50 bp | **끔** | 틱·호가 이력 없음 |
| 진입 타이밍 | M15 종가 트리거, IMMEDIATE/QUEUE | T2–T6 일봉 규칙(scan-setups 그대로) · **T1(5분 ORH) 불가** | |
| 스타터·사다리 leg | `SWING_INVALIDATION_LADDER_V1` | v1 = 단일 트랜치(1R) · leg = v2 | leg 체결 순서가 장중 |
| STOP_TOO_WIDE | (앵커 − H) > 8 % 거절 | 같음, 거절도 행으로 기록 | 급등주는 거의 전부 거절(STR-29 10-06) |
| H 터치 | 체결 틱 | 시가 ≤ H → 시가 · 저가 ≤ H → H, 같은 봉이면 손절 먼저 | counterfactual 규칙 |
| X 확인 | KR 동시호가 직전 체결가 / US 15:55 ET, X × (1 − 50 bp), 1일 | **일봉 종가** 근사, EXIT_BY_AVG = 그날 종가 체결 | 러너는 동시호가에 매도 = 종가 체결 |
| 단계 1 (H1 본절) | H1 확정 저점 ≥ 본절 | **끔** | 분봉 이력 없음 |
| 단계 1′ (MFE ≥ 1.5R 본절) | high-water | 같음 | |
| 단계 2 (일봉 HL − 0.3 ATR) | 판정 시점 D1 Wilder ATR14 | 같음 | counterfactual 은 진입 ATR → 고침 |
| 구조 불타기 (KR) | LIMIT DAY @ 결정 봉 종가 | 일봉 사실 3개(직전 스윙 고가·종가·EMA20) 그대로, 체결 = 다음 세션 시가(근사) | US 는 러너도 미집행 |
| ③.42 역신호 · ① 선제손절 | 장중 예측·M15 | **끔** | |
| ⑤ block 공시 · A11·A16 | DART 폴·kr_status | v1 끔(DART 원장 연결 = v2) | |
| 비용 | `FeeSchedule` KR-CASH-2026-01 / US-CASH-2026-04(KR 매도세 포함) + MARKET 5 bp | 같음 — 2026 판 고정(과거 실제 세율과 다름) | |
| 가격 | 수정 뷰 | 같은 뷰 — price-policy.2026-10-11.7, US 판정은 `Ledger::verdicts_for_ticker` 로 뷰에 들어감 | KR 단절 = 가격제한폭 규칙(KR break_verdicts 없음) |

## 4. 최소 구현 명세 — 결정할 선택지

| # | 항목 | 제안 | 대안·비고 |
|---|---|---|---|
| 1 | 입력 | 사전등록 후보 파일(Parquet: 종목·결정 세션·소스 태그·셋업·타이밍·E·X), 해시를 manifest 에. baseline·C6·A8 행 = scan-setups 출력 | **전조 규칙은 X 앵커가 정의돼 있지 않다**(STR-29: 대표님 결정) — 만들지 않고 결정 대기로 둔다 |
| 2 | 체결 | scan-setups 타이밍 규칙을 정수 틱·`FeeSchedule`·슬리피지로(simulate 와 같은 방식) | T1 제외 |
| 3 | 관리 | simulate 위에 X 확인(패키지 `invalidation_confirm_bars`·`buffer_bps`) → EXIT_BY_AVG **그날 종가** · H 손절 우선 그대로 · KR 구조 불타기(`LadderAddFacts` 일봉) · 판정 시점 ATR | 끔: H1 단계·leg·장중 게이트·③.42·①. 규칙마다 id/판(`*_d1.v1`) |
| 4 | 파라미터 | 러너와 같은 경로(컴파일된 IR → `swing_params`)로 `StrategyParams` 생성 | TOML 손 파싱 금지 |
| 5 | 제외·표지 | `docs/research/2026-10-11-us-lane-identity/lanes.csv` 레인 제외 · 뷰 단절 · US 생존 편향 태그 · 창 끝 = censor(강제 청산 아님) | |
| 6 | 출력 | 거래 행 Parquet + manifest(입력 sha256, 읽은 lake partition 세대, 패키지 해시, 빌드 해시, 규칙 id) | trial_registry 연결 = 다음 단계(MEA-15: 등록 안 된 실행은 없는 것 — 운영 DB 아닌 격리 등록부) |
| 7 | 자리 | `stock-host` 라이브러리 모듈 + `stock-research l2-daily` 하위 명령 — simulate·`daily_higher_low`(pub(crate))·팩토리·비용을 그대로 씀 | `stock-analysis` 에 두면 stock-position 의존 추가 + simulate 이전(가동 코드 리팩터). stock-host 는 가장 큰 crate → 빌드 슬롯 비용 큼 |
| 8 | 인수 | 손 계산 KR fixture 1건(HL 상향 · 평단 위/아래 X 이탈 · 불타기 1회) + 추가 규칙을 끈 입력에서 simulate 와 bit 일치 | 이후 research_run 최근 6~8세션과 근사 오차 대조 |

## 5. 홀드아웃 — KR 2024-10~ 는 이미 열렸다

| 연구 | 연 구간 | 그 결과로 정한 것 |
|---|---|---|
| `2026-10-06-acc-factor-search` | 봉인 2024-10~2026-03 | §3-2a 선정 축 ⓐ·ⓑ, 관리 C2(= V4 의 근거, README "사후 비교") |
| `2026-10-06-mover-precursors` | 홀드아웃 2024-10~2026-09(트랙 A · 수급 · 방향) | 대표 전조 규칙. README: "이번 홀드아웃을 다시 쓰면 오염" |
| `2026-10-06-mover-baseline` | 2023-08-16~2026-09-02, 나눔 없음 | C6·A8·러너 baseline 재현율·정밀도 |
| `mover_management_sim` · `exit_rules_sim` | 봉인 | 6집합 × 60안·익절 규칙(KR·US) |

제안(MEA-15 그대로): 2011-01~2024-09 = DEV, 2024-10~ = VALIDATION(오염 — 결과는 보고하되 OOS 라 부르지 않음),
FINAL_UNTOUCHED = 앞으로의 Shadow. 같은 구간을 다시 OOS 로 부르지 않는다.

## 6. 데이터 범위(읽기 전용 실측, 2026-10-11)

| 데이터 | KR | US |
|---|---|---|
| D1 | 2010-01~2026-10, 3,674 종목(876 종목이 2026 전 종료 — 상폐 등 포함) | 2010-01~2026-10, 6,261 종목(전부 2026 까지 = **상폐 0**), 3,165 종목 2016 시작 |
| M1 | 2026-08-20~10-08(33 partition), 연장 세션 `bars_ext` 08-20~ | 2026-09-04~10-09(25), `bars_ext` 09-08~ |
| S1 · 호가 | 2026-09-28~10-08(6) | 2026-09-28~10-09(8) |
| break_verdicts | 없음 | 있음(gen-3) |

- 연구용 `stockcore`(.venv)는 `C:/stock/wheels/5826d528` 휠이고 5826d528 은 c580cafd(price-policy.2026-10-11.7)를 포함한다 — 빌드
  SHA 계보로 추론했고 바이너리에서 직접 읽지 않았다. 설치 `C:/stock/bin/stock-analysis.exe`(10-11 08:53, 릴리스 5ac7ef4f)도 같다.
- 확인 범위: lake 파티션 목록·D1 CURRENT 세대의 종목별 첫/마지막 봉, 코드 읽기. 하네스 실행·빌드는 하지 않았다.

## 7. 하네스 v2 — 사다리 leg 일봉 근사 (설계, 결과 전 2026-10-11)

대상 = STR-31 §4 사다리 쌍 C4·D2·D3(T4). 계획은 러너 함수를 그대로 부르고(`stock_strategy::swing_ladder::plan_setup_ladder`, WP-B),
leg 의 무장·체결만 일봉으로 근사한다. 러너 규칙 = `composition/manage.rs` 의 leg 처리(`:8420-8515`, 무장 폭 `LEG_ARMING_BAND_BP` = 100bp
`:634`, 재무장 `rearm_legs` `:8533`).

| 항목 | 러너 | v2 일봉 근사 |
|---|---|---|
| 계획 | E · ⌊(E + X)/2⌋ · ⌊X + (E − X)/4⌋(틱 아래, 각각 X 위), 같은 주식 수 q, Σq(pᵢ − H) ≤ 1R, 발견 때 고정 | 같은 함수. B = (E − H) × 1,000주(v1 의 1R 과 같은 돈), 명목·주문 상한 없음 |
| 첫 트랜치 | T4 = E 지정가 DAY, 위로 안 감, 미체결이면 다음 세션 다시 | v1 `LIMIT_AT_LINE` 그대로(저가 < E 면 min(시가, E)) |
| leg 무장 | 첫 트랜치 체결 뒤, 가격이 leg 위 100bp 안에 오면 그 값에 LIMIT DAY(위 leg 부터 하나씩) | 그 세션 저가 ≤ p × 1.01 |
| 갭 관통 | 처음 볼 때 가격 ≤ leg 면 버림 — 체결을 지어내지 않음 | 첫 트랜치 체결 순간 가격(시가 체결이면 시가, 장중 체결이면 E) 또는 다음 세션 시가 ≤ p 면 버림 |
| 체결 | 지정가 관통 | 저가 < p 이면 p. 한 세션 안에서는 위 leg → 아래 leg 순(내려가는 경로라 순서가 정해진다) |
| 미체결 DAY | 다음 거래일 같은 값·같은 수량으로 재무장(X 유지 ∧ Horizon 안) | p < 저가 ≤ p × 1.01 = 무장했으나 미체결 → 다음 세션 다시 |
| Horizon | 진입 때 고정된 시나리오 만기(5번째 거래일) 뒤 계획 leg 버림 | 같은 날짜 |
| X 확인 이탈 | EXIT_BY_AVG, 미체결 leg 회수 | v1 의 X 확인 그대로 + 남은 leg 버림 |
| H | 장중 H 터치 = 보호 청산 | 같은 날 저가 ≤ H 면 leg(모두 H 위)가 먼저 체결된 뒤 손절 — 내려가는 경로의 순서 |
| 불타기 | 손절선 ≥ 평단일 때만, arm 이면 남은 leg 회수 | v1 그대로 + arm 때 leg 버림 |
| R | 손익 ÷ 계획 1R | 손익 ÷ B |

**S04 1.5.0 의 T2 쌍(스타터)**: 러너는 스타터가 없으면 단일 진입이다(`composition/plan.rs:184-185` — single entry: legs 없음, 1R =
limit − H). v1 이 바로 그 갈래를 잰다. 스타터 갈래(후보 등급 A ∧ 소스 HIDDEN_GEM·SWING_QUALITY·SEPA·MEGA, `decide_starter`)는 과거의
등급·소스 이력이 없어 일봉 과거로 다시 만들 수 없다 — Shadow 전방 측정(`SHADOW_FORWARD` 행)의 몫이다. 그래서 v2 가 새로 재는 것은
C4·D2·D3 이고, S04 T2 쌍의 상태(`LADDER_UNMEASURABLE_V1` 유지 vs 단일 진입 갈래 = MEASURED)는 리드가 정한다.

**T1(F1) 체결 창 (PM 97 2026-10-12, F1-ORH 결과 뒤)**: 러너의 T1 은 신호 다음 세션부터 **09:05~09:30 창에서만** 발화한다(계약 §4 T1).
일봉 하네스(v1 `LINE_CROSS`)는 하루 어느 때든 E 를 넘으면 체결해, F1 사건 454 중 러너 81 % 대 49 % 로 체결 표본을 1.65 배로 부풀렸다
(`docs/research/2026-10-12-f1-orh-5m/RESULTS.md` Q1 — 거래당 값은 같다). v2 의 사전등록은 **T1 쌍의 체결을 러너 발화 창으로 거른다**:
KR 은 5분봉 보관본(2021-07 ~)의 그 세션 슬롯 1~5 로 판정하고(참조 구현 = `scripts/research/f1_orh.py` 갈래 A), 보관본 밖의 날은 T1 행을
`T1_WINDOW_UNMEASURABLE` 로 둔다(일봉으로 지어내지 않음). 하네스 v2 는 정민님 10-12 방향에 따라 미뤄져 있다(PM 97).
