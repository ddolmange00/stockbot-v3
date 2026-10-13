# R3 — 전략 구현 명세 규칙 다이제스트 (최종 매매 파이프라인 명세 입력용)

- 기준: 릴리스 worktree `C:\t\33-int` HEAD `ada257c59` (2026-10-13). 가중치 문헌 = 본선 `C:\Users\ddolm\orca\stockbot-v3\docs\research\2026-10-13-weight-priors-literature.md`.
- 표기: **[U]** = 측정 전 사전등록값(전방 측정 전 근거 없음). **[TODO]** = 명세가 남긴 미구현·미결. **[불일치]** = 문서와 코드가 다름(어느 쪽도 고치지 않음, 그대로 적음). **[미확인]** = 이번 조사 범위에서 확인 못 함.
- 우선순위: 정민님 결정 h(10-13 03:0x: 곱수 감액·AND 사슬 금지) > STR-32 v0 > STR-31 v1.15-b > STRATEGY.md. 같은 항목이 다르면 코드 상태를 함께 적는다.

## 0. 읽은 범위와 안 읽은 범위

- 읽음: `plan/impl/STR-32-playbooks.md`(전문), `plan/impl/STR-31-setups.md`(전문), `plan/STR.md` STR-28·29·31 행, `STRATEGY.md` §3-2b·§3-3·§4·§4-1·§5·§6·§7, `docs/research/2026-10-04-scan-setups/README.md`(전문), `docs/research/2026-10-11-setup-logic-audit/rule-4-definitions.md` §2·§3·§6, 패키지 TOML 9개(S04 1.6.0·S04R 1.1.0·S03S 1.2.0·S06 1.1.0·S09 1.1.0·S10 1.1.0·S11 1.0.0·S07 1.0.0·S08 1.0.0), `strategies/capital/setup_priority.v1.json`, 가중치 문헌 §2–§6, 본선 `docs/research/2026-10-05-owner-decisions.md` 10-13 절들, 코드 머리말·상수: `stock-strategy/src/playbook/{mod,score,pm}.rs`, `lifecycle/factory/v2.rs`, `stock-data/src/structure/{playbook_entry,level_engine}.rs`, `confirm.rs`, `swings.rs::pivot_params`, `screen/setups.rs` 규칙 판 주석, `stock-host/src/composition/plan.rs` 모듈 문서·상수·`grade_order`·`tiered`, `scripts/ops/deploy/deploy-20261006.ps1` 기본 PackageSet.
- 안 읽음: `plan/impl/IMP-30-STRATEGY.md`, `plan/impl/strategy-conformance.md`, `manage.rs` 사다리 단계 본문, `score.rs` 국면 세트 20개 표의 행 단위 값(그룹 단위는 문헌 §4-2로 대신), `screen/patterns/bases_v2` 본문, `derive.rs` 생산자 본문(레벨 엔진 근거 공급 여부), `intraday_momentum.rs` 본문.
- 실재하는 STR 명세 파일은 STR-31·STR-32 둘뿐이다. STR-28 은 독립 문서가 없고 `plan/STR.md` 행 + `STRATEGY.md` §7 이 정본이다.

---

## 1. 셋업 카탈로그 (33쌍 스캔 · 31쌍 발굴)

### 1-0. 공통 규칙

- 발굴 = 러너 사실 `STRUCTURE.SETUPS`, **완료 D1 봉마다 하루 한 번**(STR-32 F1: 장중 발굴 경로는 PB-MOM 뿐). 레인 ≥ 260봉에서 게시, 최대 310봉 창. 창이 한 구간이 아니면 `setups_judged=false` + `PRICE_BREAK_OR_GAP_IN_WINDOW`(v1.11). KR 커널 거래량 = 정규장(경매 포함) 거래량(`regular_session_values.v1`, v1.16), 모르면 `REGULAR_VOLUME_UNKNOWN` 으로 미판정.
- 규칙 판: `SETUP_RULE = scan-setups.2026-10-13.7`. `.4`(원전 기준 재정의) → `.5`(존 쌍 X 폭 상한 대체) → `.6`(A3 네 베이스를 ATR 지그재그 `bases_v2` 로: 추세 템플릿, 2–6회 수축 감소, 거래량 고갈, 피벗 = 마지막 수축 고가, 쌍바닥 = 상승추세 안 O'Neil 베이스) → `.7`(판정 봉 저가가 H 에 닿으면 어느 쌍도 셋업 아님 · E1 스프링 저점 = 침투부터 판정 봉까지 최저 · 스윙 저점은 전 시계열 지그재그 피벗만).
- 구조는 판정 봉 t 앞(t−1)까지로 정한다. t 는 발화(종가 > E)·근접·판정 시점 무효(종가 < X × (1 − 0.5 %))에만 쓴다.
- 후보 모양 = READY ∧ E 의 0.5 ATR 안 ∧ 관측 전용 아님. 근접 상한 = 그 쌍 패키지의 추격 상한(T1·T2·T5: `(E − c) ≤ 0.5 ATR ∧ c ≤ E(1+상한)`, T3: 여기에 `c ≥ X`, T4: `c ≥ E − 0.25 ATR ∧ c − E ≤ 0.5 ATR`, T6: 항상).
- 시나리오 수명: 미체결 TTL 5거래일(이동 평균형 쌍은 매일 재감지, 살아 있는 시나리오는 E/X 동결). 체결 뒤 시간 규칙 없음.
- "베이스 하단 규칙"(A1·A3 플랫·A4): E 아래 지지존 가운데 구성 피벗이 베이스 창 안에 있는 첫 존의 하단, 없으면 창 최저.
- "존 X 규칙 .5"(B2·C4·D2·D3): 진입 존 아래 다음 유효 지지존 하단. 단 그 X 위 계획 손절 `E − (X − 0.5 ATR)` 이 E 의 8 % 를 넘으면 진입 존 자신의 하단. 그것도 넘으면 팩토리가 `STOP_TOO_WIDE`.

### 1-1. 타이밍 T1–T6 (STR-31 §4 커널 — 발굴 쪽 기록·PB-EVT(S07·S08) 진입에 그대로. V2 판 패키지는 §2 트리거 표가 발화를 대체: T4 주문 형태(E DAY 지정가·재무장)는 같지만 발화는 `PullLimit`(종가 ≤ E + 1 ATR ∧ > X(1−b))이지 E×1.01 이 아니다. C3 보류 해제 뒤 'E×1.01 재확인'이 V2 에서도 남는지 [미확인])

| T | 이름 | 발화 | 주문 |
|---|---|---|---|
| T1 | 개장 범위 | 준비 뒤 정규 세션 [개장+5분, +30분) 창(KR 09:05–09:30, US 09:35–10:00 ET), 완료 M1 고가 ≥ max(E, 첫 5분 고가). T1 ⇒ 트리거 TF M1 | DAY LIMIT ⌊E(1+chase)⌋ |
| T2 | 장중 진입선 돌파 | arm 종가 ≥ E×1.001, fire 종가 ≥ E (STR-31 원판은 S04 에 tick RVOL ≥ 2.0·대금 하한 AND — 결정 h 로 기록만) | 같음, 스타터 허용 |
| T3 | 종가 확인 | 최신 완료 D1 종가 ≥ E ∧ ≥ X(1−b), 준비 뒤 매 세션 | 다음 세션 같은 주문, `t3_next_session` |
| T4 | 진입선 지정가 | 트리거 TF 종가 ≤ E×1.01 ∧ > X(1−b) | DAY LIMIT = E(위로 안 감), 미체결 → WATCH → 다음 세션 재발화 |
| T5 | 신호봉 고가 | 준비 뒤 트리거 TF 고가 ≥ E | DAY LIMIT ⌊E(1+chase)⌋ |
| T6 | 종가·다음 시가 | 준비 뒤 첫 정규 세션 한 번만 | 같음 |

공통 무효: `setup_x_broken` = 완료 D1 종가 < X(1 − 50 bp) 또는 준비 뒤 트리거 TF 저가 ≤ H → `THESIS_INVALIDATED`.

### 1-2. 쌍 표

플레이북 열 = 코드 `stock_strategy::playbook::of_pair`(`PLAYBOOK_RULE playbook.2026-10-13.1`). KR/US 열: 특기 없으면 양 시장. US 는 SB-47 전까지 가격 조건을 M15 하나로 판정(§2-0).

| 쌍 | T | 뜻·성립(`.4`–`.7`) | E | X(셋업) | 플레이북 | 패키지@판 | KR/US |
|---|---|---|---|---|---|---|---|
| A1 52W_HIGH | T2 | 종가 ≥ 52주 고가×0.99, 30봉 베이스 CV ≤ 6 %, 거래량비 ≥ 2.0 | 52주 고가 | 베이스 하단 규칙(t−30..t−1) | BRK | S04@1.6.0 | 양 |
| A2 BOX_BREAKOUT | T2 | 80봉 창 상·하단 접촉 ≥ 2, 폭 4–35 %, MA50 위, 교대 접촉, 상태 BrokeOut·AboveBox·NearTop | 위 레일 구성 고점 최댓값 | 아래 레일 구성 저점 최솟값 | BRK | S04@1.6.0 | 양 |
| A3 CUP_HANDLE | T2 | [미확인 — `.6` bases_v2 본문 미열람; 아래는 `.4` 문구] 컵 ≥ 35봉, 깊이 12–33 %, 핸들 ≥ 5봉 | 피벗(핸들 고점) | 핸들 저점 | BRK | S04@1.6.0 | 양 |
| A3 VCP | T2 | [미확인 — bases_v2 본문 미열람] `.6` 주석: 추세 템플릿, 수축 2–6회 깊이 감소, 마지막 수축 거래량 고갈, 피벗 = 마지막 수축 고가 | 피벗 | 마지막 수축 저점 | BRK | S04@1.6.0 | 양 |
| A3 DOUBLE_BOTTOM | T2 | [미확인 — bases_v2 본문 미열람; `.4` 문구] W 성립(두 바닥 차 ≤ 4 %, 중간 반등 8–50 %, 직전 하락 ≥ 8 %), W 깊이 ≤ 30 %, `.6` 주석: 상승추세 O'Neil 베이스 | W 중간 고점 | 낮은 바닥 | BRK | S04@1.6.0 | 양 — `.4` 산술상 셋업 X 로는 8 % 상한에서 거의 항상 STOP_TOO_WIDE(결정 97). V2 띠 규칙이 X 를 상한 안 띠로 끌어올릴 수 있어 이 결론이 지금도 맞는지 [미확인] |
| A3 FLAT_BASE | T2 | [미확인 — bases_v2 본문 미열람; `.4` 문구] 베이스 t−25..t−1 깊이 ≤ 15 %, 고점 ≥ 직전 60봉 최저×1.30 | 베이스 고점 | 베이스 하단 규칙 | BRK | S04@1.6.0 | 양 |
| A4 TIGHT_AFTER_MOVE | T2 | 1–3개월 +30 %, 조정 10봉 조여짐·저점 상승, 종가 > EMA20 | 조정 고점 | 베이스 하단 규칙 | BRK(코드 배정) | **발굴 미배포**(결정 c, S1 ADVERSE). 스캔·데스크에는 남음 | — |
| A5 HIGH_TIGHT_FLAG | T2 | 42봉 안 +90 %, 깃발(꼭대기 다음봉..t−1, ≥ 3봉) 깊이 ≤ 25 % | 깃대 꼭대기(t−42..t−1 최고) | 깃발 저점 | BRK | S04@1.6.0 | 양 |
| A5 HIGH_TIGHT_FLAG | T3 | 같음, 종가 확인 | 같음 | 같음 | BRK | S04@1.6.0 | 양 |
| A6 DONCHIAN_20 | T2 | 종가 > 직전 20봉 최고, 신선도(어제 채널 안), 터틀 S1 건너뛰기(직전 신선 돌파가 이겼으면 제외) | 20봉 최고 | 10봉 최저(청산 채널, 2N 기각 D-3) | BRK | S04@1.6.0 | 양 (자본 순위 31, 꼴찌) |
| A7 DONCHIAN_55 | T2 | 종가 > 직전 55봉 최고, 건너뛰기 없음 | 55봉 최고 | 20봉 최저 | BRK | S04@1.6.0 | 양 |
| A8 STAGE2_WEEKLY | T3 | 완료 주봉만(≥ 34주), 종가 > MA30 ∧ MA30 > 4주 전, 종가(w) > 베이스 고가(w−26..w−2) ∧ 전주 ≤, 돌파 주 거래량 ≥ 4주 평균×2(원문 미재열람) | 베이스 고가 | MA30(w) | BRK | S04@1.6.0 | 양 |
| A9 CONVERGING_LINES | T2 | 두 선 피벗 합 ≥ 5(3+2), 수렴, 잔차 0.5 ATR, 관통 ≤ 1, 상승 쐐기 제외 | 위 선의 t+1 값 [U-설계] | 아래 선의 판정 봉 값 | BRK | S04@1.6.0 | 양 |
| B1 PIVOT_RETEST | T4 | 창 t−10..t−1 첫 신선 55봉 돌파 k, 종가 E±3 % 복귀, 3봉 평균 거래량 < 돌파일 | max(k−55..k−1) | k 전 20봉 최저 | RET | S04R@1.1.0 | 양 |
| B2 FLIP_RETEST | T4 | FLIPPED(저항→지지) 존 상단 접촉 | 전환 존 상단 | 존 X 규칙 .5 | RET | S04R@1.1.0 | 양 |
| C1 HOLY_GRAIL | T5 | 되돌림 시작봉 p(t−10..t−1 최고가봉)에서 ADX14 > 30 ∧ 상승, 저가 ≤ EMA20, 종가 ≥ EMA20 − 0.25 ATR, uptrend | 고가(t) | 저가(t) | PULL | S06@1.1.0 | 양 |
| C2 EMA10_PULLBACK | T4 | 트렌드 템플릿 PASS(7기준), 접근 단계: 저가 > EMA10 ∧ 종가 − EMA10 ≤ 1 ATR(D-1 A) | EMA10(t) | E 아래 마지막 확정 스윙 저점(60봉) | PULL | S03S@1.2.0 | 양 |
| C2 EMA21_PULLBACK | T4 | 같음(EMA10 이 먼저 맞으면 EMA21 안 봄) | EMA21(t) | 같음 | PULL | S03S@1.2.0 | 양 |
| C3 SMA50_FIRST_TOUCH | T4 | uptrend, 60봉 안 55봉 신고, 최근 20봉 저가 모두 SMA50 위, 접근: 저가 > SMA50 ∧ 종가 − SMA50 ≤ 1 ATR | SMA50(t) | 120봉 안 확정 스윙 저점 | PULL | S03S@1.2.0 | **KR = 사다리 프로필(1:2:2, L 4 %, 폭 30 %)**, US = 단일 진입 8 % |
| C4 SUPPORT_ZONE | T4 | 템플릿 PASS, 종가 ∈ [ACTIVE 지지존 하단, 상단 + 0.5 ATR] | 존 상단 | 존 X 규칙 .5 | PULL | S03S@1.2.0 | 양 (균등 3분할 사다리) |
| C5 H2_PULLBACK | T5 | 템플릿 PASS, p = t−20..t−1 최고가봉, (p, t−1] 상승 시도 묶음 정확히 1 ∧ 고가(t) ≤ 고가(t−1) | 고가(t) | 저가(t) | PULL | S03S@1.2.0 | 양 |
| C6 SURGE_PULLBACK | T4 | 20봉 안 +15 % ∧ 거래량 5배 ∧ 대금 ≥ KR 100억, 눌림 단계 8–15/15–30/33–55 % | 첫 지지존 상단 | 존 하단과 직전 확정 스윙 저점(60봉) 중 깊은 쪽 | PULL | S06@1.1.0 | **KR 만**(D-5: US 하한 근거 없음) |
| D1 BOX_BOTTOM | T4 | 박스 구조 성립 ∧ InBox ∧ 종가 − 하단평균 ≤ 0.5 ATR ∧ 축소(3봉 진폭·거래량 < 앞 20봉) [U-설계] | 하단 레일 평균 | 하단 구성 저점 최솟값 | PULL | S03S@1.2.0 | 양 (S1 ADVERSE, 순위 30, Shadow 확인용 존치) |
| D2 CONFLUENCE_ZONE | T4 | uptrend ∧ 존 원천 계열 ≥ 2(같은 존에 붙은 key level, 전일 고저 제외) | 존 상단 | 존 X 규칙 .5 | PULL | S03S@1.2.0 | 양 (균등 사다리) |
| D3 DOWNTREND_SUPPORT_LADDER | T4 | SMA50 < SMA200 ∧ 종가 < SMA200, Active ∧ touches ≥ 2 최근접 지지존, 종가 ∈ [lo, hi + 0.5 ATR] | 존 상단 | 존 X 규칙 .5 | PULL | S09@1.1.0 | 양 (균등 사다리) |
| E1 SPRING | T3 | 레인지 하단 = t−5 기준 Active ∧ touches ≥ 2 지지존, i−1 종가 ≥ 하단 ∧ 저가(i) < 하단 ∧ i..i+2 안 회복, 거래량 조건 없음 | 존 하단(회복선) | 스프링 저점(`.7`: 침투~판정 봉 최저) | REV | S10@1.1.0 | 양 |
| E2 FAILED_BREAKDOWN | T3 | 20봉 저점 이탈 뒤 2봉 안 회복, 이탈한 저점이 4봉 이상 앞 | 이탈된 지지 | 이탈 봉 저가 | REV(코드 배정) | **발굴 미배포**(결정 c) | — |
| E3 CRR_RECLAIM | T3 | 구 CRR: 하락추세(t−1 판정) ∧ 리클레임 확인 ∧ 보조 3 중 2 | 리클레임 레벨 | 10봉 최저 | PULL | S09@1.1.0 | 양 |
| E3 CRR_RECLAIM | T6 | 같음 | 같음 | 같음 | PULL | S09@1.1.0 | 양 |
| E4 RSI2_OVERSOLD | T6 | 종가 > SMA200 ∧ RSI(2) < 10 | 종가 | 마지막 확정 스윙 저점(60봉), 없으면 미발생 | PULL | S09@1.1.0 | 양 |
| F1 EPISODIC_PIVOT | T1 | 갭 ≥ +10 % ∧ 거래량 ≥ 20봉 평균×3 ∧ 63봉 전 대비 ≤ +30 % [U-설계] | 갭일 고가(2일차 ORH 대용) | 갭일 저가 | EVT | S08@1.0.0 | 양 |
| F2 POST_GAP_PULLBACK | T4 | F1 뒤 20봉 안, 그 선(EMA10 또는 EMA20) 자신의 첫 터치(접근 단계, 원전 없음) | 해당 EMA | 갭일 저가 | EVT | S08@1.0.0 | 양 |
| F3 GAPDOWN_RECLAIM | T6 | 시가 갭 ≤ −3 %, 시가 < 전일 저가 ∧ 종가 ≥ 전일 저가, 양봉, 회복 ≥ 60 %, 거래량 ≥ 2배, 종가 > MA200 | 갭 리클레임 레벨 | 2봉 최저(= 당일 저가) | EVT | S07@1.0.0 | 양 |

- 공통 필터 "트렌드 템플릿"은 C2·C4·C5 만 PASS 를 요구(`.4` 결정 97), D2 는 `uptrend`(SMA50 > SMA200 ∧ 종가 > SMA200). A10(52주 근접 상위 30 %)은 표지일 뿐 쌍이 아니다.
- [불일치] STR-32 §2 표는 PB-PULL 에 D3·E3·E4 를, PB-REV 에 "E1 스프링(S10), D3" 를 적었고 A4·E2 행이 없다. 코드는 D3·E3·E4 → PULL, A4 → BRK, E2 → REV. 정민님 10-13 04:1x 적용 1항: **코드가 기준, §2 표를 코드에 맞춰 고친다**(문서 미수정 상태).
- [불일치] F2(T4)는 EVT 지만 휴식 지정가다(`Rule::Evt(T4)` 는 marketable 아님).
- 같은 종목 여러 쌍 = 쌍마다 후보. 한 종목 한 포지션(`INSTRUMENT_HELD/WORKING/TAKEN` 으로 이름 붙여 거절).

---

## 2. 플레이북

### 2-0. 공통

- **결정 h(10-13 03:0x)**: 진입은 플레이북마다 **정의 조건 하나 + 확인 하나**. 나머지 조건은 결정 행에 기록만. 남는 거르개 = 실행 가능성(추격 상한·가격제한·호가단위)과 안전(킬·VI·공시 block·지정 종목·세션·broker truth·데이터 NOT_READY).
- 가격 레인: `entry.price_tf = M1`(가격 조건), `entry.confirm_tf = M5`(M1 롤업, 확인 커널), `entry.trigger_tf = M15`(관리 격자·`setup_x_broken`·① 선제손절). 컴파일: price_tf ≤ trigger_tf, confirm_tf 는 price_tf 의 배수 ∧ ≤ trigger_tf. M1·M5 는 OPTIONAL — 없으면 그 후보만 `MISSING`(미판정), 패키지는 안 막음.
- **US**: `US_PRICE_LANE_IS_TRIGGER_TF = true`(리드 46 결정 ③) — SB-47(US M1) 전까지 US 는 M15 하나로 판정, **M5 확인 없음**(정의 조건 하나). 패키지 머리말의 "국장 전용"은 M1/M5 레인 얘기다. 패키지는 모든 계좌에 배포.
- 시나리오 공장: `SETUP_SCENARIO_FACTORY_V2` (PB-EVT 만 V1). 공장 단계 = V1(§3 아래) + 플레이북별 X 덮어쓰기(아래 표) + stale·도달 불가는 **기록만**(`stale_breakout`, `entry_unreachable`).
- 마케터블 규칙(PullLimit·Ret·Evt T4 제외)은 최신 가격 종가 > E(1 + chase_bp) 이면 발화하지 않고 `chase_exceeded` = 1 기록.
- 모르는 것은 거짓이 아니다: 바 부족·확인 커널 Unknown → `Ok(None)` → 슬롯 `MISSING`.
- 판정 지연 목표(STR-32 §5): REST M1 = M1 종가 + 60 s 이하, WS = 체결 기준 5 s 이하, 트리거→주문 30 s(그대로). 지연 필드 `fact_at_ns·decided_at_ns·order_at_ns` 는 결정 링크 numbers 에만. [미확인] 실측 여부.
- 주문 형태(WP8): 모두 `OrderKind::Limit`, ⌊…⌋ = 호가단위 내림, 매수 상한 = 전일 종가 기준 가격제한(KR ±30 %) 클램프, 사이징은 최악 지정가로. 시장성 지정가 미체결 잔량은 N초 뒤 취소(N = 10 s [U]), KIS IOC 코드는 [TODO 모의 첫 주문 확인]. 재시험 지정가 = DAY + X 이탈 시 취소. rung 당 주문 하나. UNKNOWN 이면 재시험·불타기 보류(재전송 0). 킬 = 걸린 매수 취소(`CANCEL_ALL_RESTING_BUYS`).

### 2-1. 공장 V2 의 X·H (코드 `lifecycle/factory/v2.rs`)

| 변형 | E | X | 비고 |
|---|---|---|---|
| PULL·BRK | 셋업 E | **띠 규칙**(SB-44, 정민님 10-13 03:2x): `STRUCTURE.CONFLUENCE` 지지 띠 중 BROKEN 아님 ∧ 셋업 X < lo, hi < E 인 것 가운데, `lo × (1 − b)` 로 만든 H 가 폭 상한 안인 **가장 깊은** 띠 → X = lo(1 − b) 틱 내림. 없으면 셋업 X(`XSource::Setup`) | 띠 규칙은 X 를 셋업 X 보다 **위로**(좁게) 당긴다 |
| BRK-PB | 돌파 띠 상단 | `(E − 0.5 ATR)(1 − b)` | `BRK_PB_BAND_ATR_PPM = 0.5` |
| RET | 레벨 E | `E × (1 − b)` (= 레벨 아래 M15 종가) | B1·B2 의 깊은 셋업 X 를 덮어씀 → H = E(1−0.5 %) − 0.5 ATR |
| REV | 회복선 | 셋업 X(스프링·이탈 저점) | STR-32 표는 "− 버퍼" |
| MOM | ORB 고가 또는 VWAP 되찾기 종가 | 최근 확정 M3 스윙 저점, 없으면 VWAP × (1 − 30 bp) [U] | H 쿠션 = M3 ATR14(15개 미만이면 D1 ATR — `MOM_ATR_D1_FALLBACK`), 만료 = 세션 마감 |

- 공통: H = X − ⌈0.5 ATR⌉(틱 내림), `(E − H) > 상한 × E` → `STOP_TOO_WIDE`(상한 유지: 정민님 10-13 03:1x·03:2x). b = 패키지 `invalidation_confirm_buffer_bps` = 50.
- 사다리 다리(PULL, T4 만, `pick_legs`): X 와 E 사이, E 에서 ≥ 0.5 D1-ATR 아래인 쓸 수 있는 띠 중 3차 = 가장 강한 띠(동점은 깊은 쪽), 2차 = 3차 위·E 아래 각각 ≥ 0.5 ATR 떨어진 가장 강한 띠. 다리 가격 = 띠 상단 틱 내림. 사실 없음 = `NoConfluenceFact`, 띠 없음 = `NoBandInRange` → 셋업 기하(`ladder_levels_fallback`). 발견 때 동결.
- [불일치] STR-32 §2 PB-PULL 의 1차 = "셋업 E 와 겹치는 첫 지지 구간", 3차 = "무효선 위 가장 강한 구간". 코드 1차 = 셋업 E 그대로, 2·3차만 띠.

### 2-2. 플레이북별 규칙 (코드 `playbook_entry.rs` 규칙 `playbook-entry.2026-10-13.2`, `confirm.rs` `confirm.2026-10-13.2`)

확인 커널 정의:
- `reclaim`: t ≥ 1 에서 `low[t] > low[t−1]` ∧ `close[t] > high[t−1]` → Confirmed. 그 전에 `close < band_low(1 − b)` → Invalidated.
- `retest_hold`: 어떤 봉이 `pivot(1 + 50 bp)` 이하를 거래(`RETEST_TOUCH_BP = 50` [U]) ∧ 봉 t 가 피벗 위·시가 위 종가 → Confirmed. `close < pivot(1 − b)` → Invalidated.
- `failed_breakout`: `close[t] < pivot(1 − b)` ∧ 돌파 봉 저가 하회 → 실패.
- `volume_climax`: 그 봉 거래량이 세션 상위 `rank` 안(분위가 아니라 순위). 기록용.

#### PB-BRK (VCP 포함) — 쌍 A1·A2·A3×4·A5 T2/T3·A6·A7·A8·A9 (A4 는 코드상 BRK, 미배포)
- 무장: 코드 = 최신 M1 종가 ≥ E − 0.5 ATR. STR-32 원문의 "피벗 위 1.0 ATR 안 강한 저항 구간 없음"은 [불일치] 코드에 없음(결정 h 로 기록 대상이었는지도 [미확인]).
- 정의 조건: **M1 종가 > 피벗(E)**. 기록만: `close_location_ppm`(돌파 봉 종가 위치), 시각 RVOL ≥ 1.5 [U], 상단 1/3, 스프레드, 호가 확인(`kr_book_levels`).
- 확인: 없음(정의 하나).
- 지정가: ⌊E(1 + chase)⌋, chase = 패키지 상한 300 bp. [불일치] STR-32 "chase ≤ 3 % [U], 피벗 + 5 % 넘으면 추격 안 함" — 코드 거르개는 300 bp(`chase_exceeded`). `score.rs` 의 `ENTRY_PIVOT_DISTANCE_PCT` 주석은 "chase cap 5 %" 그대로, 앵커는 3→0.
- 스타터: T2 쌍만(`takes_starter`), 계획 1R 의 1/3(STRATEGY §5-2).
- X·H: §2-1 띠 규칙(셋업 X = VCP 마지막 수축 저점·베이스 저점 등).
- 실패 돌파: STR-32 = M15 종가 < 피벗 − 버퍼 **그리고** 돌파 봉 저가 이탈 → 손절. 커널 `confirm::failed_breakout` 있음, **stock-host 소비처 grep 0건 → 러너 배선 미확인**. [TODO]
- BRK → BRK-PB 전환: 준비 뒤 완료 D1 종가 > E 가 생기면(`breakout_confirmed`) 그 후보는 PB-BRK-PB 로 판정(돌파 당일 M1 발화를 놓쳤으면 추격하지 않음).
- 관리: PM-BRK(§2-3).

#### PB-BRK-PB — PB-BRK 쌍, D1 종가로 돌파 확정 뒤
- 무장: 코드 = 준비 뒤 D1 종가 > E 확정 ∧ 최신 가격 종가 ≤ E + 0.5 ATR. STR-32 원문의 "돌파일 거래량 ≥ 1.4 × 50일 평균 [U]", "1–10세션 안", "가벼운 거래량(< 50일 평균) 되돌림"은 코드에서 거르지 않음(결정 h: 거래량 기록만). 세션 창은 TTL 5거래일이 대신한다고 추정 — 돌파 확정이 만료를 새로 잡는지 [미확인].
- 정의 + 확인: 돌파 세션 뒤 M5 봉이 E + 0.5 ATR 이하 터치 → 터치부터 `reclaim`(band floor X).
- 지정가: STR-32 = 확인 종가 ⌊×(1 + 50 bp)⌋. 코드 = 마케터블, 패키지 chase(300 bp) 상한. [불일치·미확인] 50 bp 상한이 어디서 적용되는지 확인 못 함.
- X = (E − 0.5 ATR)(1 − b). STR-32: D1 종가가 피벗 − 버퍼 아래로 베이스 복귀 시 시나리오 무효.
- 관리: PM-BRK.

#### PB-PULL (스윙 눌림, 사다리) — C1·C2×2·C3·C4·C5·C6·D1·D2·D3·E3 T3/T6·E4
- 규칙 둘:
  - `PullLimit`(T4: C2×2·C3·C4·C6·D1·D2·D3): 무장 = 발화 = 최신 가격 종가 ≤ E + 1 ATR ∧ > X(1 − b). 주문 = E 휴식 지정가(터치가 곧 체결). 
  - `PullReclaim`(T3·T5·T6: E3·E4·C1·C5): 무장 = 종가 ≤ E + 1 ATR. 확인 = 준비 뒤 M5 봉 저가 ≤ E 터치 → `reclaim`. 기록 `reclaim_invalidated`.
- 하방 압력 보류(C3 v1.15-b — **C3 KR 프로필에서만 켬**, 다른 T4 쌍은 관측 전용): M15 완료봉에서 3연속 하락 종가 ∧ 종가 ≤ E + `hold_zone_atr`(1.0 [U]) × ATR ∧ > X ∧ 세션 RVOL ≥ 1.5 → 1차 보류. 해제봉 = `close > 직전 high` 또는 저가 갱신 없는 양봉. 걸려 있던 미체결 1차는 압력봉에 회수(`ENTRY_HOLD_WITHDRAWN`), 해제 뒤 E×1.01 재확인으로 재송신. RVOL 미판정 = 보류 안 함 + `setup_hold_unjudged`. 2·3차는 보류 안 함 [U].
- 사다리 (코드 현재):
  - **C3(KR) 프로필**: 금액 1:2:2(아래 다리가 큼, `DECLARED_RISING`), 다리 가격 = 띠 다리 또는 기하 `E · ⌊(E+X)/2⌋ · ⌊X + (E−X)/4⌋`, 위 다리와 0.5 ATR 미만이면 깊은 것부터 뺌, 세 다리 체결 뒤 H 에서 계획 손실 L = NAV 4 %(등급 단계 적용 §5), 폭 상한 30 % [U → M1, 바깥 50 %], 종목 금액 상한 30 %, 다리 수명 = 1차 체결 뒤 20거래일(X 유지 동안), 부분 체결 다리 = 끝(`ladder_leg_partial`, 다중 주문 rung 은 v2 [TODO]), 2·3차 몫은 새 진입 현금에서 미리 빼지 않음, 현금 부족 시 살 수 있는 만큼만(`ladder_leg_cash_short`), 같은 틱이면 열린 로트 다리가 새 진입보다 먼저.
  - **C4·D2·D3 균등 사다리**: 같은 가격식(또는 띠 다리), **수량 같음**, Σ qᵢ(pᵢ − H) ≤ 1R(등급 단계 적용).
  - **그 밖의 PULL 쌍(C1·C2·C5·C6·D1·E3·E4, C3 US)**: 단일 진입.
  - [불일치·중요] STR-32 §2 는 PB-PULL 전체를 "금액 1:2:2, 세 다리 체결 뒤 NAV 4 %, C3 프로필을 PB-PULL 사다리 쌍의 틀로 쓴다 — 쌍별 프로필은 패키지가 선언"이라 적었다. 배포 패키지에서 `ladder_profile_pairs` 를 선언한 것은 **S03S 1.2.0 의 C3 KR 하나뿐**이다. 사다리 없는 쌍에 대한 STR-32 문구("1차 구간에서 M5 반전 확인 뒤 진입")와 달리 T4 단일 진입 쌍은 E 휴식 지정가다.
  - [불일치] S03S 1.2.0 머리말(1.1.0 설명)은 "부분 체결 다리는 남은 수량만 재무장" — 계약 v1.15 규칙 5 는 "부분 체결 다리는 끝". 계약이 정본.
  - 다리 운용(STRATEGY §4-1): 다리는 계획가 위 1 %(`LEG_ARMING_BAND_BP`) 장중 체결가에서만 DAY 지정가로 송신, 시가 단일가에 걸지 않음, X 아래 체결 없음, 정규장 끝 1분 전(KR 15:19) 걸린 다리 회수(`LEG_WINDOW_CLOSED`, 다음 세션 재무장), VI 단일가 중 다리는 회수 안 함(알려진 위험). 갭이 다리 가격을 뚫어도 X 위면 계획가 지정가로 더 싸게 체결, X 아래면 폐기(정민님 X10 03:3x — STRATEGY 는 "[코드 manage ladder_step]" 라고 적음, 본문 [미확인]). 킬 = 다리 취소, 킬 해제 뒤 자동 재무장 없음. 손절선이 다리 위로 오르면 그 다리 상각(`LADDER_UNDER_STOP`).
- X·H: §2-1 띠 규칙. 관리: PM-PULL.

#### PB-RET (재시험) — B1·B2
- 무장: 최신 가격 종가 ≤ E + 1 ATR. 확인: `retest_hold`(M5, 터치 E + 50 bp 이내 → 피벗 위·시가 위 종가). [불일치] STR-32 = "PB-PULL 과 같은 확인 커널(되찾기)", 코드 = retest_hold.
- 주문: 레벨 E 휴식 지정가(마케터블 아님). X = E(1 − b). 관리 PM-BRK. 점수 = BRK-PB 표(§4).

#### PB-REV (반전) — E1(배포), E2(코드 배정, 미배포)
- 무장: 종가 ≤ E + 1 ATR. 정의 + 확인 = `PullReclaim` 과 같음(M5 터치 → reclaim). 거래량 절정 = **기록만**(`volume_climax` = 1, 터치 봉이 세션 최대 거래량일 때). X = 스프링 저점(셋업). 주문 = 마케터블(chase 150 bp). 관리 PM-PULL.
- STR-32 §0-3 3 "이탈 = 그 종목 신규 롱 중지 + 스프링 감시 전환"은 시나리오 나무 [TODO 미구현].

#### PB-EVT (이벤트) — F1 T1 · F2 T4 · F3 T6
- 공장 V1, 진입 = STR-31 타이밍 커널 그대로(T1 ORH M1, T4 E 휴식, T6 첫 세션 한 번). S07·S08 은 1.0.0 그대로(새 판 없음, `price_tf` 없음). 점수 표 없음 → 등급 B 고정. 
- [불일치] `pm.rs` 는 PB-EVT 를 PM-BRK 로 적지만, PM 변형은 "V2 를 핀한 패키지의 lot" 에만 적용된다고 같은 문서가 말한다. S07·S08 은 V1 이므로 실제 관리는 SWING_PM_V4(§7 구조 사다리)일 것 [미확인].
- 문헌 2단계 표(`event_unexplained_volume`·`gap_hold`·`entry_gap_pct`)는 [TODO 생산자 없음].

#### PB-MOM (장중 모멘텀, 신규) — S11_INTRADAY_MOMENTUM@1.0.0
- 발굴 `INTRADAY_MOMENTUM_V1`: 수집기가 매분 읽는 KRX 순위(거래량 FHPST01710000 · 등락률 FHPST01700000, KOSPI 0001·KOSDAQ 1001)에 오른 종목 + 러너 §2 유니버스 하한(시총 500억·대금 10억 20세션 평균 — 05:0x 결정, 코드 반영 [미확인]). 등락률·시각 RVOL·섹터는 기록만. 종목·세션당 후보 하나, horizon INTRADAY, OBSERVING → HOT(M1 수신). 배포는 모든 계좌지만 원천이 KRX 순위라 사실상 KR 만으로 추정 [미확인 US].
  - [불일치] STR-32 §3 승격 규칙 "하한 + 등락률 ≥ [U] + 세션 RVOL ≥ [U] + 섹터 초과수익" 과 §6-2 사전등록 후보(등락률 5 %·RVOL 2)는 S11 에서 거르지 않는다(결정 h).
- 트리거(하나): 발굴 뒤 완료 M1 에서 **ORB 돌파**(첫 5분 범위 고가를 종가가 아래→위로, E = 범위 고가) 또는 **VWAP 되찾기**(VWAP 아래 종가 → 위 종가 + 직전 저점 지킴, E = 그 종가). 세션 M1 이 개장 첫 봉부터 있어야 판정(없으면 `MOM_M1_NOT_FROM_OPEN`). 코드 `Rule::Mom`: 앵커 봉 시작 이후 완료 M1 종가 ≥ E. STR-32 표의 "섹터 대장 상대강도", "VI 해제 뒤 첫 고가 돌파"는 트리거로 들어가지 않음 [불일치/TODO].
- 주문: 시장성 지정가 ⌊가격 × 1.03⌋(chase 3 %), 스타터 없음. 세션 끝까지 미체결 = `HORIZON_EXPIRED MOM_SESSION_ENDED`.
- X·H: §2-1 MOM 행, 폭 상한 8 %(정민님 03:1x 상한 유지).
- 관리: PM-MOM(§2-3). 마감 청산 없음 → 마감 뒤 그날 구조 저점 H + M15 트레일 스윙 관리. S11 TOML 의 position_policy 는 SWING_PM_V4 값(① M1 × 45)이고 머리말은 "PM-MOM 은 WP6 이 바꾼다"라고 적었으나, `manage.rs::playbook_stop` 이 장중 모멘텀 규칙 lot 을 PB-MOM 으로 보고 pm 변형 손절 올리기를 부른다(코드 흔적 확인, 실가동 [미확인]).
- 측정 상태(§6-2): 48변형 모두 DEV·VAL 순 음수. 문헌도 KR 장중 추격은 음(§4 참조). 자본 행 없음 → 자본 순서상 셋업 쌍 뒤.

### 2-3. 관리 변형 (코드 `playbook/pm.rs`, `PM_RULE playbook-pm.2026-10-13.1`, 모두 [U])

| 변형 | 플레이북 | 본절 | 트레일 | 전환 | 불타기(1회) |
|---|---|---|---|---|---|
| PM-PULL | PULL, REV | MFE ≥ 1R **모든 계획 다리 체결 뒤** → 평단 + 왕복비용(30 bp) | 최신 확정 M15 스윙 저점 | 본절 무장 뒤 D1 EMA21 | 눌림 고점 돌파 종가 ∧ 세션 RVOL ≥ 패키지 최소 |
| PM-BRK | BRK, BRK-PB, RET, (EVT) | MFE ≥ 1R → 평단 + 비용 | 확정 M15 스윙 저점 | MFE ≥ 3R → **D1 EMA10** | PB-BRK-PB 되찾기 성공 |
| PM-MOM | MOM | 없음 | 확정 M3 스윙 저점(M1 롤업) | — | 세션 신고가 + RVOL. 마감 뒤 M15 트레일 |

- 공통: 손절선 올리기만, 계획 밖 추가 금지, 보유 시간 청산·고정 익절 없음. 적용 대상 = V2 공장을 핀한 패키지(S04 1.6.0·S04R 1.1.0·S03S 1.2.0·S06 1.1.0·S09 1.1.0·S10 1.1.0·S11).
- [불일치] STR-32 PM-BRK = "+3R 부터 D1 EMA10/21", 코드 = EMA10 만.
- [미확인/TODO] 불타기 트리거(`AddTrigger`)는 stock-host grep 0건 — 러너 배선 확인 못 함. 각 TOML 의 V4 구조 불타기 키(≤ 3회, 직전 다리 × 0.5, 과열 EMA20 + 3 ATR 이하, 손절선 ≥ 평단 ∧ 새 HL ∧ 직전 스윙 고점 돌파 종가)는 그대로 있다. 두 불타기 규칙의 우선관계는 문서에 없다.
- 그 밖 V4/STR-28 규칙(모든 lot, STRATEGY §7): 청산 3종(손절선 터치 · X 종가 확인 이탈 → EXIT_BY_AVG · block 공시), 손절선 사다리 0 H → 1 장중 H1 확정 저점 본절 [U] → 1′ MFE 1.5R 폴백 본절 → 2 일봉 HL − 0.3 ATR → 3 과열 조임 [U, 기본 끔·미구현]. 확정 저점 = 좌우 2봉 완료봉. ① 선제손절 = X 집중관찰 구간(±0.3 ATR) 안에서만, M15 종가 3개 ∧ RVOL ≥ 1.5(S08·S11 = M1 × 45). 첫 불타기 전 미체결 다리 전량 회수. 정민님 X6(03:3x): C3 사다리 lot 도 프로필 상한 30 % 까지 불타기 허용.

---

## 3. 레벨 엔진 §1-1 (`STRUCTURE.CONFLUENCE`, 코드 `level_engine.rs` `level-engine.v0`)

- 원칙: 고정 N봉 창은 레벨 근거가 아니다. 모든 지지·저항은 근거 목록이 남는 구간(band).
- 근거(TF 별):

| # | 근거 | 산출 | TF |
|---|---|---|---|
| E1/E6 | 피벗 존(박스·터치·상태·역할 전환 포함) + 창립 피벗 반응 | `zone_evidence`, ATR 지그재그 | W1·D1·H1·M15(HOT) |
| E2 | 매물대 POC·VAH·VAL(70 %)·HVN·LVN | `profile_evidence`. 원천: M1(없으면 M5), KR 장기 = 크레온 5분 보관본(2021-07~2026-09-02, 원주가 복원·생존편향 표지). 창 = 마지막 주요 스윙 이후 앵커 / 셋업 베이스 / 최근 60세션. D1 만 있으면 대리 분포 `VP_FROM_D1` | 창별 |
| E3 | 앵커 VWAP(주요 스윙 고저·갭일·공시/실적일) | `anchored_vwap` | D1 앵커, M1 산출 |
| E4 | 전일·전주·전월 고저종, 미체결 갭 가장자리, 52주 고가, 상장 이후 고가 | `period_evidence` | D1·W1·MN |
| E5 | EMA10·21, SMA50·150·200(D1), SMA10·30(W1), 기울기 | `ma_evidence` | D1·W1 |

  - [미확인] E2 매물대가 러너 생산자(derive.rs)에 실제로 공급되는지(stock-host 에 `profile_evidence` 호출 grep 0건). STR-32 는 "level_map 의 vp 필드 생산자 없음 — 새로 만든다", 역사 백필은 리드 1회성 작업 [TODO].
- 지그재그 하한 표(`pivot_params`, 모두 [U]): ATR14, 반전 = max(k=2.0 × ATR, 하한%) — M3 0.3 % · M15 0.6 % · H1 1.5 % · D1 4 % · W1 6 %, 최소 다리 3봉(W1 2봉). 하한은 D1 4 % × √(봉 길이/세션) 근사.
- 묶기: 근거를 하단 순 정렬, 첫 구성원의 hi 기준 허용폭 안이면 합침(전이 표류 없음). 띠 = 구성원 상자의 합집합.
  - 모드 `SINGLE` = max(0.5 × D1-ATR, 3틱) — **러너 사용 중**(`derive.rs:2044 BandWidth::SINGLE`).
  - 모드 `PER_TF` = min(0.5 × 자기 TF ATR, 1.0 × D1-ATR), ≥ 3틱 — STR-32 §6-1 이 "이 규칙으로 바꾼다" 고 했으나 [불일치] 정의만 있고 미사용. §6-2 측정: 묶음 폭 0.25–1.0 ATR 에 결과 둔감.
- 강도(표시·정렬 전용, 거래 점수·게이트·수량 입력 아님, 모두 [U]):
  - `strength = Σ kind_weight × tf_weight × touch_mult × reaction_mult × recency`
  - kind: 존·POC 1.0 · 52주고/역대고 0.8 · VAH·VAL·HVN·앵커VWAP·전기간 고/저 0.6 · 갭 가장자리·이평 0.5 · 전기간 종가 0.4 · LVN 0.3
  - TF: W1 4 · D1 3 · H1 2 · M15 1 · M3 0.5
  - touch: 1 + 0.25 × min(터치 − 1, 4) · reaction: 1 + 0.25 × min(반응 ATR, 4)
  - recency: 0.5^(나이/반감기), 반감기 W1 52 · D1 120 · H1 140 · M15 130 · M3 650 봉
- 상태: 존 구성원 중 FLIPPED → Flipped, ACTIVE → Tested(n, 최대 터치), 터치 없음 → Untested, 전부 BROKEN → Broken. 존 구성원 없는 띠(이평·매물대만)는 Untested(v0 는 존으로만 깨짐 판정).
- 공장이 읽는 사실 필드: `sup<k>_lo/hi/strength/evidence_n/state/tfs`(k = 1 이 기준가 바로 아래).
- 장중 레벨(STR-32 §1-1: 세션 VWAP·σ 밴드, 발달 중 매물대, 시초 범위 5/15/30분, 전일 고저종, US 프리마켓 고저, M15 지그재그·BOS/CHoCH)은 WP3b 대상 — [미확인] 러너 띠 투입 여부.
- 검증 요구: 커널마다 합성 골든 + 플레이북당 실차트 사례 20건 이상 + `appending_bars_never_changes_a_past_verdict`. 구간이 실제로 버티는지(같은 날·같은 변동성 무작위 가격대 대비, 장중 접촉만·갭 별도·가격제한 고착 제외) 측정 연구 1건 [TODO, af 4a 뒤].
- **구간 대 압력(zone hold score)**: STR-32 §0-3 2 — 구간 강도 − 접근 압력(상위 TF 추세 강도 + 접근 거래량 + 모멘텀 + 시장·섹터 방향), 높으면 반등, 낮으면 돌파·이탈을 주 시나리오로. **코드 없음, 다음 릴리스 [TODO]**. 지금 있는 "압력"은 C3 프로필의 T4 진입 보류(§2-2 PB-PULL) 하나다 — 둘을 섞지 말 것.
- **구조 3계층 `STRUCTURE.TIERS`**(단기 M15·중기 H1·장기 D1/W1, 정렬 코드 ALIGNED_UP·PULLBACK_IN_UPTREND·COUNTER_TREND·RANGE)와 **시나리오 나무**(주·보조 시나리오 동결, 하락추세 지지 접근은 M5 확인 + 압력 해소 뒤만): 코드 grep 0건, [TODO 다음 릴리스].
- L0 태그(`l0_context`, W1·D1 구조·국면·섹터 순위·폭): 게이트 아님, 기록만(WP7) — [미확인] 구현 상태.

---

## 4. 점수·등급 (코드 `playbook/score.rs`, `SCORE_RULE playbook_score.2026-10-13.6`)

### 4-0. 산술·경계

- `score = ⌊Σ w·f / Σ w⌋`(아는 행만), `coverage = Σ w(아는) / Σ w(전체)`. 모르는 행 = 분모에서 뺌(0 도 정상도 아님). 비유한(NaN·±∞) = `NonFinite` 로 모름.
- 등급: A ≥ 0.75 · B ≥ 0.55 · C ≥ 0.35 · D < 0.35 [U].
- **coverage < 0.5 → 등급 B 고정 + `coverage_low`**(리드 10-13 04:0x: 생산자 대부분 없음, C 상한이면 전 진입이 0.75× 숨은 감액). 아는 행 0 = coverage 0 → B.
- **진입 문턱 0.35**(정민님 05:3x 확정): `ENTRY_THRESHOLD_PPM = GRADE_C_MIN_PPM`. **D 는 진입하지 않고** `SCORE_BELOW_THRESHOLD`/`score_below_threshold` 로 '진입했다면' 기록. 유일한 점수 거르개(AND 사슬 아님).
  - [불일치] STR-32 §0-2 본문 "트리거가 난 진입은 등급과 무관하게 들어간다, 가장 낮은 등급도 0 이 아니다 (D = 기준 × 0.5)" 는 §0-3 5 와 05:3x 결정에 의해 대체됨. 코드 D 단계 0.5 는 기록용.
- 위험 단계: A 1.25 · B 1.00 · C 0.75 · D 0.50 × 기준 [U]. 기준 = 비사다리 `risk_bp`(50 bp) → 정수 내림으로 A **62** · B 50 · C **37** bp, 사다리 프로필 = L 400 bp → A 500 · B 400 · C 300 bp(정확). 훅 = `ScoreCard::apply_tier` 하나(`plan.rs::tiered`, ⌊⌋ 내림).
- PB-RET = PB-BRK-PB 표로 채점(카드 이름은 PB-RET). PB-EVT = 표 없음 → B.
- 국면 세트: `REGIME.COMPOSITE` 의 `regime_bucket`(변동성 상승·공황 = HIGH_VOL, 그 밖 = 추세)로 UPTREND·RANGE·DOWNTREND·HIGH_VOL 세트 선택, 국면 모르면 기준표 + 사유. 세트 안에서는 **`regime_index_vs_sma200_pct` 를 어느 표에도 두지 않음**(국면 이중 계산 = 숨은 감액 방지). 5 플레이북 × (기준 1 + 4) = 25표, 각 합 10⁶. 그룹 ≤ 0.25. 무생산자 신규 행 합 ≤ 0.10/표.
- 'HIGH_VOL' 은 시장(지수) 변동성 분위로 정의해야 함(종목 변동성 아님) — 경계 [U], 분류기는 af·02 몫.
- 재보정: Shadow 전방 n ≥ 100 마다, 탐색 횟수 기록, 한 번 이동 상한(문헌 제안) 강 ±0.02 · 중 ±0.04 · 약 ±0.08 [U]. 표·앵커·경계·단계 변경 = 새 SCORE_RULE + 새 패키지 판(§11 trial).

### 4-1. 기준표 (행 단위, 코드값; `Lin a→b` = f 0 at a, 1 at b; `Band` = 0 at z, 1 at [f1, f2], floor 0.3 at fa)

**PB-BRK(VCP)** 15행
| 그룹 | 행 | w | 정규화 |
|---|---|---|---|
| rvol_tod 0.150 | rvol_tod | .150 | Band 1.0 / 1.5–5.0 / 10.0 → 0.3 |
| base_quality 0.120 | base_contractions .030 Lin 1→4 · base_last_contraction_pct .060 Lin 15→3 · base_volume_dryup_ratio .030 Lin 1.0→0.4 | | |
| relative_strength 0.220 | rs_3m_vs_market_pp .077 Lin 0→20 · rs_3m_vs_sector_pp .055 Lin 0→10 · high52w_nearness .088 Lin 0.70→1.00 | | |
| trend_quality 0.070 | trend_sma50_slope_pct .042 Lin 0→5 · trend_w1_hh_hl .028 0/1 | | |
| breadth 0.080 | breadth_above_sma50_pct Lin 30→70 | | |
| close_location 0.040 | breakout_close_location Lin 0.5→1.0 | | |
| pivot_distance 0.120 | entry_pivot_distance_pct Lin 3.0→0.0 | | |
| sector_heat 0.200 | sector_rs_strength .100 Lin −1→1 · sector_return_today_pct .050 Lin 0→5 · sector_hot_count .050 Lin 0→3 | | |

**PB-BRK-PB (= PB-RET)** 13행: breakout_volume_multiple .150 Lin 1.4→2.0 · pullback_volume_ratio .080 Lin 1.0→0.4 · pullback_depth_atr .120 Lin 2.5→0.5 · pullback_holds_breakout_low .080 0/1 · rs_market .082 · rs_sector .068 · sma50_slope .060 · trend_d1_hh_hl .040 · m5_reclaim_strength_atr .070 Lin 0→1 · breadth .050 · sector_rs .100 · sector_return_today .050 · sector_hot_count .050.

**PB-PULL** 15행: zone_evidence_count .100 Lin 1→4 · zone_timeframe_count .100 Lin 1→3 · trend_d1_hh_hl .066 · trend_w1_hh_hl .066 · sma50_slope .088 · pullback_volume_ratio .070 · no_news_window .040 0/1 · rs_market .045 · rs_sector .045 · high52w_nearness .060 · next_resistance_r .060 Lin 1→3 · breadth .060 · sector_rs .100 · return_today .050 · hot_count .050.

**PB-REV** 12행: capitulation_volume_multiple .250 Lin 1.5→4.0 · m5_reclaim_strength_atr .120 · zone_evidence .080 · zone_tf .080 · no_news_window .100 · breadth .080 · rs_market .030 · rs_sector .030 · trend_w1_hh_hl .080 · sector_rs .052 · return_today .061 · hot_count .037.

**PB-MOM** 11행: catalyst_today .250 0/1(상한) · rvol_tod .120 Band(BRK 와 같음) · intraday_rank .030 Lin 30→1 · intraday_change_pct .030 Band 3 / 8–15 / 30 → 0.3 · sector_leader_rank .120 Lin 5→1 · vwap_position_sigma .150 Lin 0→1 · high52w_nearness .050 · rs_market .050 · return_today .080 · hot_count .050 · sector_rs .070.

- 지표 정의(코드 주석): rvol_tod = 그 분까지 누적 거래량 ÷ 과거 세션 같은 오프셋 평균 · rs_3m = 63세션 수익률 − 시장/섹터 지수(%p) · high52w_nearness = 최신 완료 D1 종가 ÷ 직전 252 완료 세션 최고가(판정일 제외) · pullback_holds_breakout_low = 되돌림 최저 ≥ 돌파일 저가 · no_news_window = 되돌림 구간에 승인된 공시·뉴스 사실 0건이면 1(부호 판단 없음, LLM 무권한) · sector_* = 02 `score_inputs.rs`(아틀라스 섹터 시총가중) · catalyst_today = 오늘 날짜 승인 공시·뉴스 사실.
- [불일치] STR-32 §0-2 원 가중표(BRK rvol 0.25·base 0.20·RS 0.20·국면 0.15·종가위치 0.10·피벗거리 0.10 등)는 rule `.6` 문헌 사전값으로 **대체**됨(리드 46 채택, 정민님 05:3x "가중치 근거 = 문헌 + Shadow"). STR-32 §0-3 4 의 예시 "돌파 거래량 상승추세 0.25·박스 0.35" 는 문헌 근거 없음으로 **채택 안 됨**.

### 4-2. 국면 세트 (그룹 합, 문헌 §4-2 = 코드 행 분할은 §4-1 비율)

| 플레이북 | 근거 있는 조정(그 밖 소수점은 비례 배분) |
|---|---|
| BRK | 상승: RS .250·추세 .090·폭 .040 / 박스: RS .190·추세 .050·피벗거리 .150·베이스 .140 / 하락: RS .180·추세 .050·피벗거리 .150·폭 .040 / 고변동: RS .180·피벗거리 .150·폭 .060 |
| BRK-PB(=RET) | 상승: RS .180·추세 .120·폭 .020 / 박스·하락·고변동: 되돌림 깊이 .230·RS .120(하락은 추세 .080·폭 .020) |
| PULL | 상승: 추세 .250·폭 .030 / 박스: 구간 .240·추세 .180 / 하락: 구간 .220·추세 .190·폭 .030(high52w .060 고정, RS 나머지 반씩) / 고변동: 구간 .220·추세 .200. no_news .040 고정 |
| REV | 상승·박스: 투매 .220·구간 .190 / 하락·고변동: RS .030·폭 .050. 투매 .25 상한, no_news .100 고정 |
| MOM | 상승: 섹터 .230·순위 .050·VWAP .130 / 박스: 순위 .040·VWAP .170 / 하락: rvol .090·순위 .040·RS .130 / 고변동: VWAP .180·rvol .090. 촉매 .250 고정 |

### 4-3. 문헌이 지적한 점(가중 이외) — 결정 대기 항목

- 생산자: "점수 지표 26개" 대부분 생산자 없음(정민님 04:1x, 담당 배정) → 지금은 많은 진입이 coverage < 0.5 → B. 행별 known 비율을 활성화 전에 재야 함 [TODO].
- PB-MOM 자체: KR 장중 급등 추격의 양의 기대값 근거를 문헌에서 찾지 못함(상한가 다음 날 시가→종가 −3.21 %, 5 % 갭 −1.87 %, 자체 48/48 음). 촉매를 정의 조건으로 올릴지 = **정민님 결정 대기**.
- KR 52주 신고가 돌파 직후 추격은 약함(근접은 양) → BRK 보다 BRK-PB 가 근거와 맞음.
- 2단계 상향 예정: no_news_window PULL 0.08, REV 0.15(하락·고변동) — 생산자 뒤 [TODO].
- high52w 앵커 0.70→1.00 은 절대 앵커 근거 없음 [U]; Shadow 에서 0.90–1.00 과 ≥ 1.00 구간 분리 집계 권고.

---

## 5. 사이징·자본

| 항목 | 규칙 | 상태 |
|---|---|---|
| 수량 | `qty = ⌊capital_base × risk_bp ÷ (10⁴ × (limit − stop))⌋`. limit = ⌊E(1 + chase)⌋(최악 체결가로 1R 초과 금지) | 코드 |
| 위험 예산 | `NAV_RISK_0P5PCT_V1` = 50 bp × 등급 단계, bp 정수 내림 → A 62 · B 50 · C 37 bp(D 미진입) | 코드 |
| 곱수 | `final_mult = clamp(rr × grade × vol × regime × overheat, 0.25, 2.0)`, macro dial 0.5, RR < 1.5, 스프레드 > 50 bp → **모두 CAPITAL_DECISION 에 기록만**(`SIZE_MULT_RECORDED_ONLY`) | 결정 h, 코드 |
| 사다리 프로필(C3 KR) | 계획 손실 L = NAV 4 % × 등급 단계(A 5 · B 4 · C 3 %), Σ qᵢ(pᵢ − H) ≤ L, 금액 1:2:2, 각 다리 ≤ ADV 1 %, q₁ = 0 → `CAPITAL_DENY NO_SHARES`. 4 % 는 계획값: H 아래 갭이면 초과, 1차만 체결 뒤 H 면 ≈ 1.3 %. 30 % 금액 상한 때문에 손절폭 < ≈ 22.5 % 면 L 을 다 못 씀 | 코드 |
| 균등 사다리(C4·D2·D3) | 수량 같음, Σ ≤ 1R(×단계) | 코드 |
| STR-32 의 "PB-PULL 전체 사다리 4 %" | 프로필 선언 쌍만 해당 → 지금 C3 KR 하나 | [불일치] |
| **종목당 금액 상한** | 정민님 10-13 15:0x **"전 종목 30 %"**. 코드 `NOTIONAL_CAP_PPM = 200_000`(20 %, 릴리스·본선 모두), 프로필 lot 30 %. 1259a1cf6 은 문서만 | [불일치·대기: c2-preinstall] |
| 손절폭 상한 | (E − H) > 8 % × E → `STOP_TOO_WIDE`(공장·plan gate 4 같은 식). 프로필 쌍 = 프로필 값(C3 KR 30 % [U → M1], 바깥 50 %). 상한 유지 + X 정의 고침(정민님 03:1x, SB-44 = V2 띠 규칙) | 코드. §6-2: 막힘의 77 % 가 STOP_TOO_WIDE, 가장 좁은 쌍 손절폭 중앙 18.5 % |
| 최소 손절폭 | 없음(D-4, 비용 대비 하한은 E1′ 뒤 판단) | [TODO] |
| ADV | 주문 ≤ ADV 1 %(20세션 공식 거래대금), 결손 = 미적용 + 표지 | 코드 |
| 현금 | 가용 = 현금 − hard_reserved. 사다리 2·3차 = `CONDITIONAL_CLAIM`(현금 안 묶음) | 코드 |
| heat 6 %·A8 일손실·상관 클러스터 25 % | 표시만 | 코드(STRATEGY §8) |
| 쌍별 동시 보유 상한 2 | **폐지**(정민님 03:1x) → `setup_cap_reached` 기록만 | 코드 |
| 자본 순서(같은 틱) | `grade_order`: 셋업 쌍 초안 먼저 → 등급 A→D → 점수 내림 → `capital_order`: 우선순위 표 rank → 표 없는 쌍 카탈로그 순 → 그 밖(S11 MOM 등). 틱이 다르면 먼저 트리거된 것이 이김. 같은 틱이면 열린 lot 의 다리가 새 진입보다 먼저 | 코드 |
| 우선순위 표 | `setup_priority.v1.json` 59행 = 구판 31행(MEASURED·LADDER_UNMEASURABLE_V1·MEASUREMENT_INSUFFICIENT) + 새 판(S04 1.6.0·S04R 1.1.0·S03S 1.2.0·S06 1.1.0·S09 1.1.0·S10 1.1.0) 28행(같은 S1 등급 순위; 상태 = LADDER_UNMEASURABLE_V1 13 · MEASUREMENT_INSUFFICIENT 15, 새 판 MEASURED 0). 순위 = S1 선정 등급 먼저: C3 1 → B2 2(잠정) → 무판정 27쌍(E1′ 수축 순 R) → D1 30 → A6 31. `cap_variant` C8, `max_concurrent` 2(기록용). `deploy init` 이 핀 | 코드 |
| 유니버스 하한 | KR 시총 500억 · 대금 10억(정민님 05:0x: **20세션 평균**, PIT, 모자라면 `TURNOVER_HISTORY_SHORT:n`). MOM 도 같은 게이트 | 결정. 코드 반영 [미확인] |
| 용량 지표 | 주문이 ADV 상한·호가 깊이에 걸린 비율을 측정 지표로(정민님 15:2x — 시드 커지면 재설계 시점) | [TODO] |

---

## 6. 패키지 파라미터

### 6-1. 배포 세트 (`deploy-20261006.ps1` 기본 `-PackageSet`, 모든 계좌)

S04_SWING_BREAKOUT@1.6.0 · S04_SWING_RETEST@1.1.0 · S03S_SWING_PULLBACK_BUY@1.2.0 · S06_SWING_TREND_FOLLOW@1.1.0 · S07_EVENT_GAP_FILL@1.0.0 · S08_EVENT_CONTINUATION@1.0.0 · S09_VALUE_PULLBACK_BUY@1.1.0 · S10_WYCKOFF_SPRING@1.1.0 · S11_INTRADAY_MOMENTUM@1.0.0. 구판은 등록부에 남음(재생·열린 lot 관리), 전환 = `stockctl packages handover`(lot 열려 있으면 drain).

### 6-2. 공통 값 (S04·S04R·S03S·S06·S09·S10·S07·S08 같음; 모두 [U] 사전등록)

- capital: `RISK_BASED`, `NAV_RISK_0P5PCT_V1`, `SWING_INVALIDATION_LADDER_V1`, `INVALIDATION_HARD_STOP_V1`(1R = 계획 평단 − H).
- scenario: horizon DAYS, target NONE, expiry `queue_ttl_5_trading_days`, 무효화 3종(X 종가 이탈·H 장중 터치·block 공시).
- position(SWING_PM_V4, S03S 는 V5 = V4 + 프로필): `hard_stop_cushion_atr` 0.5 · `invalidation_confirm_tf` D1 × 1봉 · buffer 50 bp · `stop_width_cap_pct` 8.0 · pyramid 최대 3 · 비율 0.5 · 과열 3.0 ATR · `focus_band_atr` 0.3 · ① 관측 M15 × 3봉 · RVOL 1.5 · `ladder_pivot_bars` 2 · `ladder_cushion_atr` 0.3 · `ladder_intraday_tf` H1 · 폴백 본절 MFE 1.5R · 본절 비용 30 bp(US 왕복 ≈ 0.6 % 인데 30 bp — 시장별 키 없음, STRATEGY §7-1 이 적은 알려진 과소값) · reverse_signal MFE 0.5R·2축.
- exit `STRUCTURE_LADDER_V1` 순서: EXITED → DATA_BAD_HOLD → STOP_HIT → REVERSE_SIGNAL → STRUCT_TRAIL → BREAKEVEN_ARM → PYRAMID → RESCENARIO.
- data 필수: OHLCV.D1(warmup 260, 정규장 390분 × 1.5 신선도) · OHLCV.W1(20) · OHLCV.M15(1) · STRUCTURE.SETUPS. unknown 정책: 필수 결손 = HOLD_NEW_ENTRY, 선택 결손 = DEGRADE_GRADE.
- V2 판(6개) 추가 OPTIONAL: OHLCV.M1(신선도 90 s) · OHLCV.M5(450 s) · STRUCTURE.CONFLUENCE(결손 = 셋업 기하, 진입 안 막음) · REGIME.COMPOSITE(CONFIRMATORY, 결손 = 기준표) · BREADTH.INTERNALS(결손 = 그 행만 모름). 시나리오 팩토리 V2, `price_tf` M1 · `confirm_tf` M5 · `trigger_tf` M15.
- discovery: STRUCTURAL, primary D1, context W1. `kill` = CANCEL_ALL_RESTING_BUYS. 부분체결 어휘 미정(각 TOML "미확인").

### 6-3. 패키지별 차이

| 패키지@판 | 발견 규칙 | 쌍(타이밍) | trigger/price/confirm | chase | 주문 | 공장·PM | 그 밖 |
|---|---|---|---|---|---|---|---|
| S04@1.6.0 | D1_SETUPS_BREAKOUT_V2 | A1·A2·A3×4·A5·A6·A7·A9(T2), A5·A8(T3) — 12쌍 | M15/M1/M5 | 3.0 % | MARKET_AFTER_CONFIRM, RESTING_LIMIT(스타터·leg) | V2·V4 | 필수 STRUCTURE.ZONES, 선택 SESSION.ACTIVITY·SECTOR_RS.MAP·HIDDEN_GEM.GRADE(스타터 소스 축). guard = `setup_arm` / `setup_fire`(RVOL·대금 AND 제거) |
| S04R@1.1.0 | D1_SETUPS_RETEST_V1 | B1·B2(T4) | M15/M1/M5 | (선언 없음, 코드 원형 Pullback 100 bp) | RESTING_LIMIT | V2·V4 | |
| S03S@1.2.0 | D1_SETUPS_PULLBACK_V1 | C2×2·C3·C4·D1·D2(T4), C5(T5) | M15/M1/M5 | 1.0 % | RESTING_LIMIT, MARKET_AFTER_CONFIRM | V2·**V5** | 선택 SESSION.ACTIVITY(보류용). guard `setup_fire AND NOT setup_hold`. 프로필: pairs C3:T4 · markets KR · weights [1,2,2] · loss 4.0 % · stop cap 30.0 % · notional 30.0 % · min_leg_gap 0.5 ATR · leg_ttl 20 세션 · entry_hold ON · hold_zone 1.0 ATR |
| S06@1.1.0 | D1_SETUPS_TREND_V1 | C6(T4), C1(T5) | M15/M1/M5 | 1.0 % | RESTING_LIMIT, MARKET_AFTER_CONFIRM | V2·V4 | C6 US 미발생 |
| S09@1.1.0 | D1_SETUPS_VALUE_V1 | E3(T3·T6), E4(T6), D3(T4) | M15/M1/M5 | 1.0 % | MARKET_AFTER_CONFIRM, RESTING_LIMIT | V2·V4 | |
| S10@1.1.0 | D1_SETUPS_SPRING_V2 | E1(T3) | M15/M1/M5 | 1.5 % | MARKET_AFTER_CONFIRM | V2·V4 | |
| S07@1.0.0 | D1_SETUPS_GAP_FILL_V1 | F3(T6) | M15 | 1.5 % | MARKET_AFTER_CONFIRM | **V1**·V4 | 새 판 없음 |
| S08@1.0.0 | D1_SETUPS_EVENT_V1 | F1(T1), F2(T4) | **M1**(+M15 필수) | 3.0 % | MARKET_AFTER_CONFIRM, RESTING_LIMIT | **V1**·V4 | ① M1 × 45봉 |
| S11@1.0.0 | INTRADAY_MOMENTUM_V1 | 쌍 없음(ORB_HIGH·VWAP_RECLAIM) | M1(필수), context D1(warmup 20) | 3.0 % | MARKET_AFTER_CONFIRM | V2 MOM·V4 값(① M1 × 45) | horizon INTRADAY, guard `mom_arm`/`mom_fire`/`mom_x_broken`, 스타터 없음, 자본 행 없음, stop cap 8 % |

- 추격 상한 실제 집행 = 발견 규칙의 `entry_archetype`(돌파 300 · 리클레임 150 · 눌림 100 bp). TOML `chase_cap_pct` 는 같은 수의 문서 표기.
- 패키지 값 변경 = 새 판(§11 trial). 프로필 lot(`DECLARED_RISING`·`short_legs`) 열린 채로 v1.15 이전 바이너리로 되돌리기 불가.

---

## 7. [U]·[TODO] 모음 (파이프라인 명세가 채워야 할 빈칸)

**[U] 사전등록값(측정 전)**: 등급 경계 0.75/0.55/0.35 · 단계 1.25/1.0/0.75/0.5 · 모든 점수 가중·앵커·Band · 국면 세트·HIGH_VOL 정의 · 재보정 이동폭 · 레벨 엔진 kind/TF/touch/reaction/반감기·지그재그 하한 · 띠 폭 0.5 ATR·3틱 · 쿠션 0.5 ATR · 확인 버퍼 50 bp · 손절폭 8 %·C3 30 % · 프로필 1:2:2·4 %·hold_zone 1 ATR · 보류 RVOL 1.5 · `RETEST_TOUCH_BP` 50 · MOM VWAP 버퍼 30 bp·ORB 5분 · 시장성 지정가 잔량 취소 10 s · PM 본절 1R·전환 3R·EMA10/21 · V4 사다리(H1 본절·1.5R·HL − 0.3 ATR·과열 3 ATR·불타기 ×0.5·3회) · 집중관찰 0.3 ATR · 셋업 원문 미재열람 수치(컵 핸들 5봉, A8 2배, A9 쐐기 기준, F1 +30 %, D1 축소 정의, 존 X 대체의 다음 지지존 없음 처리) · 2·3차 다리 보류 안 함.

**[TODO] 명세 미구현·미결**:
1. STRUCTURE.TIERS·구간 대 압력·시나리오 나무(§0-3 1–3) — 다음 릴리스.
2. 실패 돌파 손절(`failed_breakout`)·PM 불타기 트리거(`AddTrigger`) 러너 배선 — grep 0건, 확인 필요.
3. E2 매물대 러너 공급·역사 백필, 장중 레벨(세션 VWAP σ·발달 매물대·시초 범위·BOS/CHoCH)의 띠 투입.
4. 띠 폭 PER_TF 전환(§6-1) vs SINGLE 사용 중.
5. 호가·체결 사실(`BOOK.IMBALANCE`·`ASK_AT_LEVEL`·`EXEC.STRENGTH`·`AGGRESSOR`, `kr_book_levels`) — 기록 먼저, US 1단계 호가라 KR 만, 수집기 재설치 필요.
6. 종목 상한 30 % 코드 반영(c2-preinstall), 유니버스 대금 20세션 평균 반영 확인.
7. STR-32 §2 표를 코드 of_pair 에 맞춰 수정(04:1x).
8. PB-MOM: 촉매 정의 조건화(정민님 결정), 섹터 대장·VI 해제 트리거 미반영, 순위 승격 문턱 미반영.
9. PB-EVT 2단계 점수표(생산자 없음), S07·S08 V2 판 없음.
10. 사다리 대안 무장(scout → confirmation → conviction)과 sweep-reclaim(M1) 확인 — Shadow 반사실 비교 후 결정.
11. 다중 주문 rung(부분 체결 다리 재무장, v2) · counterfactual 4번째 arm(보류 측정은 오프라인 테이프).
12. 최소 손절폭(D-4) · US C6 하한(D-5) · US 사다리 프로필(KR 실측 뒤) · US 본절 비용 시장별 키.
13. 돌파 검출기 vrat·ZONES·avg_volume_20 의 정규장 거래량 전환(v1.16 "아직 안 옮김").
14. 판정 지연 3시각 실측, KIS IOC 코드 확인(WP8), US M1(SB-47)·두 번째 시세 키 WS(SB-42).
15. 레벨 대 무작위 대조 연구(우리 KR·US 데이터), 실차트 골든 플레이북당 20건.

**측정 상태(STR-32 §6-2, 사례 연구 03ff1c78)**: KR M1 34세션, 국면 하나 — 어떤 수치도 이 자료로 바꾸지 않음. PB-MOM 48/48 음, PB-BRK 엄격형 판단 불가, PB-BRK-PB 2.0× 약한 양(t ≈ 1.1), PB-PULL 사다리 DEV +2.7~3.5 % → VAL −1.2~−4.2 %. 모든 플레이북 = Shadow 전방(사전등록, 자본 가중 0 에서 시작). 결과 신뢰 기준 = Shadow 실측(정민님 05:3x).
