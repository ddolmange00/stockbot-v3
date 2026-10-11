# F1 사전등록 — D3 거르개 전방 검증 설계 (2026-10-12)

상태: **초안 v1(DRAFT) 2026-10-12 03:57 KST** — 02 작성, 리드 97 지시(10-12 정민님 결정 뒤: "D3 거르개 전방 검증 사전등록 — Shadow 에서
표시만, 붕괴율·첫 도달 비교, 입력, 표본 시점, 코드 범위. 실행은 하지 않는다"). **이 문서는 설계다 — 코드 변경·실행은 리드 승인 뒤.**

## 0. 무엇을 검증하나

S1(`../2026-10-12-selection-audit/RESULTS.md` §3 a)이 결과를 본 뒤 만든 가설:

> **D3 거르개 적중** = (T 종가 / 직전 756 완료 세션 최고 종가 − 1 ≤ −0.543) **또는** (T 이전에 공개된 최신 연간 영업이익 ≤ 0)

S1 에서 적중 D3 사건의 붕괴율이 비적중보다 높았다(2019-07~ 결론 난 사건: 37.9 % vs 31.3 %, 차이 +0.066 / VAL 2024-10~: 38.7 % vs 28.8 %,
+0.099). 결과를 보고 고른 경계라 증거가 아니다. **오늘(2026-10-12) 뒤에 생기는 데이터로만** 같은 방향인지 잰다. 거르개는 매매에 쓰지 않는다
(적중 표시만). 게이트로 쓸지는 이 검증의 결과를 보고 정민님이 정한다.

경계는 고정한다: −0.543 = S1 코호트 Z DEV F06 1분위 경계(−0.5426), 영업이익 ≤ 0 = S1 F18 = 0. 이 문서 뒤에 바꾸지 않는다.

## 1. 지금 러너로는 표시할 수 없다 — 입력 사실 (조사 2026-10-12, 파일:줄)

| 필요한 것 | 지금 상태 |
|---|---|
| 756 세션 최고 종가 | 러너가 들고 있는 D1 은 종목당 **최대 445봉**(KR, `derive_grade.rs:184-199` `daily_depth`, `FACTOR_HISTORY_DAYS_KR` 620일), 백필 시작 2024-09-02(`deploy-20261006.ps1:172`). 756봉 없음 |
| 최신 연간 영업이익 | 러너가 읽는 재무는 `scrin_fund` 2개 태그·`scrin_select` 3필드(`runner_inputs.rs:135-183`)뿐. `cash_quality`(현금흐름 > 0 ∧ 영업이익 > 0)는 생산자가 쓰지만(`screen_inputs.rs:1061`) 러너가 안 남기고, 0 이 어느 다리 실패인지 모른다. `acc_inputs.v1` 의 `operating_income_ttm` 은 TTM(연간 아님)이고 꺼진 ACC 패키지만 읽는다 |
| 연간 재무 원천 | 분석 lake `fundamental_periods`(`operating_profit`·`available_date`, `analysis_schema.rs:176-305`) — `stock-analysis` 가 읽고 쓰며 stock-host 는 안 읽는다. 점시점 연간 선택 규칙은 이미 있다(`selection.rs:363-407` `select_annual`: `available_date ≤ S` ∧ `ingested_at_ns ≤ cutoff`, 연결 우선) |
| 후보의 E·X·결정 시각 | `candidate_record`(세대 9): `structural_scope` = `D1_SETUP_D3_DOWNTREND_SUPPORT_LADDER_T4`, `created_at_ns`, 시나리오 좌표 `entry`(E, 틱 내림)·`structure_floor`(X). 시나리오가 붙기 전에 닫힌 후보(예 `STOP_TOO_WIDE`)는 E·X 없음 → lake `scan_setup` 특징(entry·invalidation·hard stop, `setup_facts.rs`)에서 복원 |

그래서 **러너 안에서 계산하지 않고, 이미 lake 전체 이력을 읽는 생산자(`stock-analysis screen-inputs`, KR 아침 체인 08:15)가 계산해
특징으로 내고, 러너는 그 특징을 후보 태그로 옮기기만** 하는 설계를 제안한다.

## 2. 코드 변경 범위 (제안 — 승인 전 미착수)

| # | 어디 | 무엇 | 매매 영향 |
|---|---|---|---|
| C1 | `rust/stock-analysis/src/screen_inputs.rs` `scrin_select`(KR) | 필드 3개 추가: `dd756`(T 종가 / 756 완료 세션 최고 종가 − 1, 이력 < 756 = MISSING) · `op_profit_pos`(`select_annual` 의 최신 연간 `operating_profit > 0` → 1/0, 없으면 MISSING) · `d3f_hit`(`dd756 ≤ −0.543` ∨ `op_profit_pos = 0` → 1, 둘 다 판정 가능하고 둘 다 아니면 0, 그 밖 MISSING — **판정 불가 ≠ 0**) | 없음(관측 특징) |
| C2 | `rust/stock-host/src/composition/runner_inputs.rs` `SELECT_FIELDS` | `d3f_hit`·`dd756`·`op_profit_pos` 를 남긴다(입장 규칙 그대로: `available_at` + 15분) | 없음 |
| C3 | `rust/stock-strategy/src/candidate_tags.rs` | 태그 가족 `D3_FILTER`: `D3_FILTER_JUDGED`(판정 가능) + `D3_FILTER_HIT`. D3 후보에만 붙인다. `CANDIDATE_TAGS_RULE` 올림, `tests/golden_candidate_tags.rs` 핀 갱신 | 없음 — `the_candidate_tags_change_no_decision`(`tests/runner.rs:2014`)이 증명 |
| C4 | `scripts/research/f1_forward.py`(새, 오프라인) | §3 의 측정. S1 의 결과 함수(`s1_selection.py` 커밋 `cca7761e` 의 `collapse_vec`·`first_passage_vec`)를 가져다 쓴다 | 없음 |
| C5 | 골든 | C1 의 세 필드를 S1 `events_KR.parquet` 표본(무작위 500행, F06·F18)과 대조 — 정의가 같은지(재무는 S1 이 `ingested_at` 컷을 안 썼으니 차이 건수 보고) | — |

C1 은 `stock-analysis` 휠·바이너리 재빌드(cargo 1회), C2·C3 은 stock-host 재빌드 + 다음 설치에 들어간다. 무거운 cargo 는 리드 슬롯에서.

## 3. 측정

### 3-1. 두 모집단

| 이름 | 행 | 역할 |
|---|---|---|
| **U (주)** | 2026-10-13 이후 매 KR 세션, lake `scan_setup` 의 `d3_downtrend_support_ladder_t4` 발화 중 READY ∧ `proximity_ok` 인 행(S1 카탈로그 행과 같은 정의 — 쿨다운 20세션도 같게) × 같은 날 `scrin_select__d3f_hit` | 판정 — 전 종목이라 표본이 크다 |
| **R (보조)** | 같은 기간 러너 `candidate_record` 의 D3 후보 × `candidate_tag` `D3_FILTER_*` | 표시 정합(러너 태그 = U 의 같은 종목·날 값)과 러너 후보에서의 크기 보고 |

### 3-2. 결과 (S1 과 같은 정의, 같은 코드)

- **K20 붕괴**(주): T+1~T+5 저가 ≤ E 첫 봉 τ 부터 40세션, 저가 ≤ E × 0.80 이 종가 ≥ E × 1.10 보다 먼저 = 붕괴(같은 봉 둘 다 = 붕괴, lane
  종료 = 붕괴, 미결 = 대기).
- **B10 첫 도달**(보조): T+1 시가 × 1.10 먼저 vs ÷ 1.10 먼저, 20세션.
- 가격 = 측정 시점의 조정 뷰(S1 과 같은 호출). 한 사건은 τ + 40 세션이 지나야 결론 난다 — 집계는 결론 난 사건만, 미결 건수를 같이 적는다.

### 3-3. 판정 (거르개가 같은 방향인가)

`Δ = 붕괴율(적중) − 붕괴율(비적중)`, 판정 가능(`d3f_hit` ∈ {0,1}) 사건만, 결정월 클러스터 t(S1 과 같은 영향함수 SE).

| 검토 시점(새 데이터 기준) | 통과 | 실패(중단 권고) |
|---|---|---|
| 12개월 | Δ > 0 ∧ t ≥ 3.0 | — (보고만) |
| 24개월 | Δ > 0 ∧ t ≥ 2.4 | Δ ≤ 0 |
| 36개월 | Δ > 0 ∧ t ≥ 2.0 | 그 밖 전부 |

문턱은 세 번 보는 것을 감안해 앞을 엄하게 둔 것이다(O'Brien–Fleming 모양, 정확한 알파 소비 계산은 하지 않음 — 기록). B10 우위(적중 − 비적중의
D)는 보고만. 국면(E2 라벨)별 Δ 도 보고만.

### 3-4. 표본이 충분해지는 시점 (S1 데이터로 잰 사전 추정)

- 전 종목 D3(U)의 결론 난 사건 ≈ 세션당 8.5건(S1 VAL 2024-10~, KR 보통주 전체), 적중 비율 ≈ 0.56~0.59.
- 그러나 D3 사건은 시장이 함께 빠지는 시기에 몰린다 — S1 2019-07~ 의 결정월 클러스터 SE 는 독립 가정의 2.9배(설계 효과 8.5). 독립 표본은
  사실상 '월 수'다.
- S1 2019-07~(87개월)에서 Δ +0.066 의 클러스터 SE 0.0246. 같은 Δ 를 t 2.0 으로 보려면 ≈ 48개월, Δ 가 VAL 값(+0.099)이면 ≈ 21개월.
  → **12개월 검토는 거의 판정이 안 나고, 24개월이 첫 현실적 판정 시점**이다. 러너 후보(R)만으로는 더 오래 걸린다.
- 이 기간을 줄이는 방법은 표본을 늘리는 것뿐이다(US 를 같은 정의로 더하기 — US 재무·상폐 이력이 갖춰진 뒤 별도 사전등록).

## 4. 하지 않는 것

거르개를 게이트로 쓰기(정민님 결정 사항) · 경계 재조정 · S1 산출 수정 · 러너 매매 경로 변경 · 실행(리드 승인 전).

## 5. 정민님께 미리 드릴 말

- 이 거르개는 S1 에서 효과가 있어 보였지만, 새 데이터로 확인하려면 **2년 안팎**이 걸린다(사건이 시장 하락기에 몰려서 독립 표본이 적다).
- 그 사이 쓸지 말지는 증거가 아니라 판단의 문제다. 쓰지 않으면 Shadow 에는 표시만 쌓이고, 쓰면 걸린 D3 후보는 매매하지 않는다(비적중 쪽 붕괴율
  S1 기준 약 30 %, 적중 쪽 약 38 %).

## 6. 변경 기록

- v1 2026-10-12 — 초안.
