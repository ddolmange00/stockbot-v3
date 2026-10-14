# 특징 층 → 판단 층 술어 표 (8f, 2026-10-14)

> `plan/impl/STAGE-BOUNDARIES.md` §3 의 열(이름·값 타입·TF·창·warmup·지식 시각·U 의미·제공)을 채운다. 대상 = de 판단 층 설계(c526f9b5a) §6-1·6-2·6-5·6-6 의 술어 중 8f 표시분 + 경계에 걸친 것.
> 근거 = 태그 `pre-restructure-20261014`(96f3731d4)를 병합한 작업 트리(C:\t\5a-brief, 25434017a)의 현재 구현을 줄 단위로 대조(경로 약어는 맨 끝). 특징 층 전체 설계(엔진·레지스트리·축 표·병합 대응표·측정)는 이 표를 그대로 품고 뒤에 온다.

## 0. 규칙

**제공 종류**
- `F` = 특징 텐서 열(종목 단위). 수치는 `Option<Fixed>`(종목 가격 척도 / 비율 척도), 불은 Kleene 열.
- `F·닻` = 개체(lot·후보)가 준 **닻 값**으로 창을 정하는 특징(예 `*_since_fill`). 닻은 판단 층 상태지만 특징 층은 그 값만 받는다 — host 가 개체마다 `SubjectAnchors`(아래)를 넘긴다. 두 층은 서로 import 하지 않는다.
- `F·커널` = stock-data 커널의 판정을 그대로 불 열로(예 `confirm::failed_breakout`). 정의식 없이 열 직접 공급(de 의 상태 열과 같은 방식), 인자는 `SubjectAnchors`·매개변수. 비교가 아니라 순서 패턴이라 가드 언어로 쓸 수 없는 것만 이 종류다.
- `S` = 판단 층 상태·메모리(de) · `P` = 축 매개변수(패키지·플레이북·시장·세션·계좌) · `L` = 수준 함수(이름 붙은 Rust 함수, 판단 층).
- 정의식은 가드 언어(비교는 거기 한 곳, `Fixed::normalize_to` 로 척도 맞춤). 열 폭 평가는 de 의 Lane(T/F 비트열 · `Vec<Option<Fixed>>` · U 원인 희소 맵) 하나만 쓴다.

**이름 = 발행 키**: 특징 이름이 이미 발행된 키와 같은 값이면 그 키를 쓴다(`tick_rvol` = SESSION.ACTIVITY, `atr_14` = FEATURE.atr_14, `res1_*` = CONFLUENCE) — 특징 층 설계 §4 id 규칙.

**`SubjectAnchors`(host → 특징 층, 개체마다)**: `first_fill_ns` · `entry_date` · `stop` · `avg_price` · `entry_e` · `x` · `h` · `ready_ns` · `pivot` · `breakout_bar{low, end_ns}` · `broken_band{lo, hi, at_ns}` · `last_judged_m15_end_ns` · `scenario_atr`(시나리오 쿠션에서 고정된 ATR = cushion × 10⁶ ÷ hard_stop_cushion_atr_ppm, plan.rs:4443) · `cushion`(진입 X − H, raw 가격 거리 — zone.cushion, 없으면 entry_structure_lo − initial_stop, M:6123; scenario_atr 와 다른 값) · `entry_bar_low`(PB-MOM, 첫 체결 M1 봉 저점 — **고정된 값**, 고정 전에는 None 이고 지금 값은 특징 열 `fill_bar_low`) · `gap_mid`(PB-EVT, (전일 종가 + 갭 시가)/2 — 고정된 값, 지금 값은 `gap_midpoint`) · `rule`(셋업 규칙) · `confirm_tf` · `trigger_tf` · `decision_price{price, quality, observed_ns}`(결정 사건의 가격 — 체결 사건 = 그 체결가, 봉 사건 = 그 봉 종가와 worse_of(능력 품질, 봉 품질), 연장 사건 = 연장 저가. 같은 as-of 에 사건마다 달라 Sources 가 아니라 개체마다, de 10-14). 모두 판단 층이 이미 가진 값의 복사본이다(새 상태 없음).

**`Subject.params`(host → 특징 층, 개체마다)**: 커널 열이 읽는 패키지 매개변수(축 값), 키 = `stock_features::params::*` 상수 — 지금 `INVALIDATION_BUFFER_BPS`(PB-RET P3 의 b; 정책이 없는 패키지는 host 가 0, 태그의 unwrap_or(0)). 판단 층 매개변수 열과 같은 해석기에서 같은 값(출처 하나).

**`Sources`(host → 특징 층, 공급마다; BarStore 이관 뒤에는 특징 층 자신)**: (시장, 종목, TF)별 완료 봉 `(Bar, end_ns)`(readable_bars — lot 척도·available ≤ now) · 종목별 `SessionActivity{quality, turnover, volume, tick_rvol, observed_ns}`(이번 세션 사실, worse_of 품질) · 종목별 마지막 시장 사건 ns. 공급은 레인을 as-of 까지만 읽는다(끝 > as-of 인 봉 제외).

**지식 시각(사건 시각 × 지식 시각)**
- 완료 봉: 봉 끝 ≤ now ∧ `available_at` ≤ now ∧ 품질 Healthy/Degraded ∧ lot 가격 척도(지금 `readable_bars` M:6284 그대로). D1 = 그 세션의 완료 봉(국장 08:15 아침 체인 커밋 전에는 직전 세션까지).
- 사실(STRUCTURE.*·SESSION.ACTIVITY·FEATURE.*): 그 사실의 `available_at` ≤ now ∧ `occurred` ≤ now, 정정은 최고 revision.
- 체결(mark·연장 세션 분): 받은 시각 ≤ now. 호가·시장 사건·VI·지정 상태: 그 행의 관측 시각, 나이 한도는 열마다(아래).
- 모든 열은 (as_of = 지식 시각, revision)을 달고 나온다 → 원자 행렬 해시에 들어간다.

**U 원인 = 84 레지스트리 §2-6 가족 × `inputs.toml` 이름** — `INPUT_MISSING|NOT_PRODUCED|UNREADABLE|STALE|PARTIAL|CONFLICT|UNSUPPORTED{input}` + 특징 가족 `FEATURE_WARMUP{feature, have, need}` · `FEATURE_UNDEFINED{feature, why}`(분모 0·비유한) · `FEATURE_NOT_BUILT{feature}`(가족 미구현, 임시). 문자열은 레지스트리의 한 텍스트 형식 `stock_reasons::ReasonRef`(`CODE{name=value,…}`, 판단 층은 `ReasonRef::parse_text` 로 되읽음, 84 6123ec30f) — `INPUT_STALE` 은 `as_of`(늦어진 값의 시각) 필수. 지금 코드에 있는 철자는 별칭으로 남는다(예 `EXT_NO_PRINTS_YET` → `INPUT_MISSING{input=bars_ext}`, 태그의 `<판정>:M1_LANE_EMPTY`(A11 `note_unjudged` M:6308 — ZONE_RETEST·BREAKOUT_BAR·MOM_DAY_LOW·MOM_M3_TRAIL) → `INPUT_MISSING{input=lake_m1}`).

**warmup** — D1·W1 레인을 읽는 술어·특징의 warmup 은 판(패키지) 축 매개변수다(A12: 1.1.1 계열 D1 60, W1 12; W1 저장 하한 20). 특징 고유의 최소 봉은 레지스트리가 계산식에서 유도한다(예 SMA50 기울기 = `SLOPE_SESSIONS` 20 + 50 = 70 봉, score_geometry). 둘 중 큰 값이 그 열의 warmup.

**U 의미** = de §6 정의 그대로(hold / skip / skip+note). 아래 표의 U 의미는 **지금 코드가 고른 쪽**이다(기능 보존). '조용히' = 지금 원인 기록 없이 거짓 처리 — 새 구조에서 skip+note 로 원인을 남긴다(동작은 같음, 기록만 생김).

## 1. 가격·구조 (de §6-1)

| 술어 | 정의 (F·S·P·L) | 값 타입 | TF·창 | warmup | 지식 시각 | U 의미 · 원인 | 제공 | 지금 위치 |
|---|---|---|---|---|---|---|---|---|
| `price_le_stop` | `mark <= stop` | `mark` Fixed(가격) · `stop` S | 체결 | — | 받은 시각 | U 없음(보호). 실행 불가는 `mark_actionable`(F 불) = F 인 별도 보호 행 → `arm_deadline`(de §6) | F + S | M:11026 · protective.rs:24 · reducer.rs:742 |
| `mark_actionable` | 열 직접(가격 품질 실행 가능 ∧ 같은 척도 ∧ 세션 일치) | Bool | 체결 | — | 받은 시각 | U 없음(F 가 곧 '모름') | F | M:10999–11040 |
| `mark_raw` (특징) | 열 직접: 품질과 상관없는 마지막 체결가(받은 시각 ≤ now) — `price_le_stop_raw := mark_raw <= stop` 으로 '실행 불가 체결가에서 이탈'을 보고 보호 시한을 무장(지금 `mark_step`) | Fixed(가격) | 체결 | — | 받은 시각 | U = 체결 자체가 없음 `INPUT_MISSING{prints}` | F | M:10819–10833 |
| `close_window_print_actionable` | 열 직접: 종가 창 체결이 있고 실행 가능 품질 | Bool | KR 종가 동시호가(+VI 2분) · US 15:55 ET 이후 | — | 받은 시각 | U 없음(F 가 곧 '없음·실행 불가') | F | M:13546·13581 |
| `m15_close_gt_band_hi` | `m15_close > band_hi` | Fixed · `band_hi` S(감시 띠) | M15 최신 완료 봉 | 1 봉 | 완료 봉 | hold · `INPUT_MISSING{lake_m15}` (지금 조용히 무사건) | F + S | M:5692 |
| `m15_close_lt_band_lo_less_buffer` | `m15_close < band_lo_less_buffer` · L `band_lo_less_buffer = ⌈band_lo·(10⁴−buffer_bps)/10⁴⌉`(엄격 `<` 와 함께 지금의 정확식 `close·10⁴ < lo·(10⁴−b)` 과 같음) | Fixed | M15 | 1 | 완료 봉 | hold · 위와 같음 | F + L | M:5704 (INV:166 은 내림 — §5 V1) |
| `m15_high_ge_band_lo` | `m15_high_since_judged >= band_lo` | Fixed | M15, 닻 `last_judged_m15_end_ns` 이후 봉들의 최고가 | 1 | 완료 봉 | hold | F·닻 + S | M:5837 |
| `touched_now` | `trigger_close >= band_lo OR m15_high_ge_band_lo` | Fixed | 트리거 TF 최신 완료 봉 | 1 | 완료 봉 | hold | F + S | M:5838 |
| `approach` | `trigger_close >= band_lo_less_approach` · L = `band_lo − ⌊atr_14·approach_ppm/10⁶⌋`(approach 300000) | Fixed | 트리거 TF · D1 ATR14 | ATR 15 봉 | 완료 봉 | hold · `FEATURE_WARMUP{atr_14}` | F + L | M:5691·5661·5230 |
| `band_present` | `res1_ready AND res1_occurred_ns > first_fill_ns` | Bool · Fixed(ns) | STRUCTURE.CONFLUENCE res1 | — | 사실 available_at | skip(없으면 존 기계 쉼) | F + S | M:5635–5664 |
| `band_strength_ge_tp_min` | `band_strength >= tp_min_strength`(4.159 = 6 ln 2, P) | Fixed(scale 3) · `band_strength` S(감시 띠 복사) | — | — | 띠를 잡을 때의 사실 | skip(없으면 약한 띠) | S + P (원천 `res1_strength` F) | M:5939 |
| `m5_reclaim_band` | 열 직접 = `confirm::reclaim`(M5, 넘은 띠 `broken_band`, approach, buffer) 이 **최신 봉에서** Confirmed | Bool | M5 = M1 롤업(V7: 세션 개장 기준 `minute_buckets`, 받은 데까지) | 닻 이후 2 봉 | 완료 봉 | skip+note · `ZONE_RETEST:M1_LANE_EMPTY`(A11) = `INPUT_MISSING{bars_m1}` | F·커널 | M:6238–6256 · CF:96 |
| `close_window_print_lt_x_less_buffer` (de `d1_close_lt_x_less_buffer`) | `close_window_print < x_less_buffer` · L = `⌈x·(10⁴−b)/10⁴⌉` | Fixed | KR 종가 동시호가 창(+VI 2분) · US 15:55 ET 이후 체결 | — | 받은 시각 | hold · `INPUT_MISSING{close_window_print}`(US) / 실행 불가 → hold(지금 `DATA_NOT_ACTIONABLE`·`X_CONFIRM_NOT_READY`) | F + L | M:13659·13546 |
| `x_confirmed` | (de S) 위 원자가 `confirm_bars` 날 연속 | — | — | — | — | — | S | M:13753 |
| `breakout_failed` | 열 직접 = `confirm::failed_breakout(M15, breakout_bar, pivot, b)` == Confirmed | Bool | M15, 닻 `breakout_bar.end_ns` 이후 | — | 완료 봉 | skip+note(보호 — `protective_skip_basis` = 사건 부재면 발화 안 함, 원인 기록) · 돌파 봉 고정의 M1 없음 `BREAKOUT_BAR:M1_LANE_EMPTY`(A11) / M15 없음 `INPUT_MISSING{lake_m15}` | F·커널 | CF:144–165 · M:6373 |
| `pullback_high_broken` | 열 직접(8f 커널, de 0368092e2) = 태그 `pullback_high_break`: 첫 체결 이후 trail 봉이 둘 이상이면 마지막 종가 > `pullback_high` ∧ 그 전 종가 ≤, 하나면 그 종가 > `pullback_high`, 없으면 거짓 — 한 봉 경우를 정의식(`trail_prev_close`)으로 쓸 수 없어 커널로(그 열은 삭제) | Bool | `pullback_high` = 닻(첫 체결) 이전에 끝난 D1 최근 10 봉의 최고 HIGH(적으면 있는 만큼) · trail = PM 변형 TF | D1 1 · trail 1 | 완료 봉 | skip · `pullback_high` 없음 = `FEATURE_WARMUP` | F·커널 | M:5267–5286 · SG:54 |
| `new_high_close` | `trail_close > trail_high_before_last` — `trail_high_before_last` = 첫 체결 이후 마지막 봉 이전 봉들의 최고 **HIGH**(태그 `new_high_close`) | Fixed | trail TF = PM 변형(`pm::params` of `anchors.playbook`): PB-MOM 체결 당일 M3(M1 롤업), 이후 M15 · 나머지 M15 · 닻 = 첫 체결 | trail 2 봉(이른 봉 없음 = `FEATURE_WARMUP{have=1,need=2}`) | 완료 봉 | skip+note · M1 레인 없음 `INPUT_MISSING{bars_m1}` | F·닻 | M:5290–5300 |
| `brk_pb_reclaim` | 열 직접 = BRK-PB 되찾기(관리 쪽): 첫 체결 이후 저가가 `pivot + ⌊atr_14·0.5⌋` 에 닿은 첫 M5 봉부터 `confirm::reclaim`(바닥 `pivot − 같은 값`, X 버퍼), 최신 봉에서 확정 | Bool | M5 = M1 롤업(V7: 세션 개장 기준 `minute_buckets`, 받은 데까지) · D1 ATR14(`atr_14` = 태그 `daily_atr`) | ATR 15 · 2 봉 | 완료 봉 | skip · `anchors.pivot` 없음 = U | F·커널 | M:5147–5167·6154 (진입 쪽 PE:227 은 정의가 다름 — §5 V3) |
| `ext_low_lt_stop_less_buffer` (개체 = (lot, 연장 세션) — D7: KRX 시간외·NXT 애프터가 16:00 부터 겹쳐 세션마다 따로 판정) | `ext_low_session < ext_breach_line` · L = `stop − ⌈atr_at_entry·300000/10⁶⌉` | Fixed | 연장 세션(NXT·US 프리/애프터) 거래량>0 분봉의 누적 최저가 | — | 받은 시각 | skip+note(보호 — `protective_skip_basis` 같음, 없으면 이탈 아님) · 원인 `INPUT_MISSING{ext_minute}` / `INPUT_NOT_PRODUCED{nxt_minute}` | F + L | M:10787 · ET:372 |
| `ext_low_present` | 열 직접(`ext_low_session` 있음) | Bool | 위와 같음 | — | — | skip | F | ET:372–393 |
| `rvol_session_ge_min` | `tick_rvol >= rvol_min`(1.5, P) | Fixed(scale 4) | SESSION.ACTIVITY `tick_rvol`(= 누적 거래량 / 20세션 평균 / 경과 비율) — **지금 세션 ∧ 품질 실행 가능 ∧ available ≤ now** 인 사실만 | 기준 20 세션 | 사실 available_at | hold (de 부록 A) · 기준 미완 `FEATURE_WARMUP{rvol_baseline}` | F + P | M:10219·9629 / S:3375 (§5 V4) |
| `close_gt_avg` | `trigger_close > avg_price` | Fixed | 트리거 TF | 1 | 완료 봉 | hold | F + S | M:5946·5907 |
| ~~`mfe_r_ge`~~ | 삭제(de 0368092e2): 판단 표가 읽지 않음. `high_water` 는 lot memory(판단 층 상태)라 특징 열 `high_since_fill` 은 메아리 — 카탈로그에서 뺌(`atr_14_at_entry` 도 같음) | — | — | — | — | — | — | PM:453 |
| `session_structure_low_m3` (수준 특징, A10) | 첫 세션(닻 = 첫 체결의 날)의 M1 → M3 롤업 최신 확정 프랙털 저점(k = `pivot_bars`), 없으면 그 세션 M3 최저 | Fixed | M3(M1 롤업), 첫 세션 | M3 1 봉 | 완료 봉 · 첫 세션이 끝난 뒤 | skip+note · `MOM_DAY_LOW:M1_LANE_EMPTY`(A11) | F·닻 — 고정 `freeze(mom_day_low)` 은 판단 층 | M:5201·5230 |

## 2. 데이터·시장 상태 (de §6-2) — 상태는 Code 값 열, 불 술어는 판단 층이 한 번 정의 (de S4f 제안 합의, 2026-10-14)

같은 사실에 쓰임마다 U 의 뜻이 다르다(VI: 관문은 모름 = 보류, 회수 시계는 Active 만 회수, 피라미드 회수는 모름도 회수). 그래서 특징 층은 상태를 **닫힌 코드 집합의 Code 열**로 내고, `truth_fresh := truth_state == 'MATCHED'` 같은 불 술어는 판단 층 술어 목록에 한 번만 둔다(이름 `truth_fresh`·`vi_active`·`vi_recent` 는 그대로). 코드 집합은 stock-reasons 에 값 영역으로 등록한다. 코드를 만드는 문턱(`quote_max_age` 30 s, `vi_resume_ns` 60 s)은 쓰임마다 같은 값 하나라 **열 키의 매개변수**로 레지스트리에 적는다 — 다른 문턱이 필요한 쓰임이 생기면 다른 열 키다. 값 없음(행을 못 읽음) = U.

| 술어 | 정의 | 값 타입 | 원천·창 | 지식 시각 | U 의미 · 원인 | 지금 위치 |
|---|---|---|---|---|---|---|
| `truth_state` | 값 열: `MATCHED`(대조 일치 ∧ observed ≤ now ≤ valid_until) · `LAPSED` · `MISSING` · `DIVERGED` · `RECOVERING` · `UNREADABLE` | Code | 브로커 대조 행(계좌×종목) | observed_at | 행을 못 읽음 = 값 없음 → 판단 층 `truth_fresh` U = hold. 진입 거절 코드 `TRUTH_*` 그대로 | durable/runner.rs:160 · P:2888 |
| `quote_state` | 값 열: `USABLE` · `ABSENT` · `AHEAD`(미래 시각) · `STALE`(나이 > `quote_max_age` 30 s — 열 키 매개변수) · `UNHEALTHY` — 순서 미래 → 나이 → 품질(plan quote_state = runner QuoteState 와 같은 입력) | Code | live.quote | 관측 시각 | 값 없음 = U. 진입 거절 코드 `QUOTE_*` 그대로 | R:3143 · P:2738 |
| `market_event_age_ns` (값 열; 판단 층 `market_fresh := market_event_age_ns < market_stale_ns`) | 열 직접: now − 마지막 중대 시장 사건(ns). 문턱 `market_stale_ns` 은 요청 등급별 매개변수 열(D·R 30분 · A·E 15분) — 쓰임마다 다른 문턱은 열이 아니라 정의식(§0 4번, 뼈대 f16a1e775) | Fixed(ns) | `execution_market_event_ns` | 사건 시각 | 없음/미래 = U(hold) `INPUT_STALE{market_event}` | R:7227 · P:2704 · M:6689 · PF:879–881 |
| `vi_state` | 값 열: `ACTIVE` · `RESUMING`(CLEAR 시작 뒤 < `vi_resume_ns` 60 s — 열 키 매개변수) · `CLEAR`(VI 없는 시장 포함) · `NO_SOURCE` · `NO_OBSERVATION` · `STALE` · `UNREADABLE` · `LAKE_UNREADABLE`(`vi_hold` 의 `ViUnknown` 그대로) | Code | lake `vi_state` | 행 관측 시각 | 판단 층이 쓰임마다: `vi_active := 'ACTIVE'`, `vi_recent := 'RESUMING'`, 모름 코드의 뜻은 쓰는 행이 정함 | VI:72·160·177–223 |
| ~~`halted`~~ · ~~`lower_limit_locked`~~ | 특징 열 아님(de 2026-10-14): 주문을 낼 때의 발행 조건(`IssueContext` halted · IN-0064 `ProtectionLock`)과 backoff 해제 축 — effector(host)에 남김, 행이 읽는 결정 원자가 아님 | — | — | — | — | — | M:6648·6615 |
| ~~`upper_limit_known`~~ | 특징 열 아님(de): 진입 가격·제한폭 계산 안쪽(`NO_FIXED_LIMIT` 거절) — effector sizing 쪽. 행이 읽게 되면 그때 요청 | — | — | — | — | — | P:4534·840 |
| `designation_state` | 값 열: 커널 판정(`kr_status::Designation`)의 종류 `BLOCKED` · `CLEAR` · `UNKNOWN` | Code | lake `kr_status` 결정일(KR) | 관측 시각 | 판단 층 `designation_blocked := 'BLOCKED'`, `designation_unknown := 'UNKNOWN'` (Replay 관측 없음 통과 = 계좌 축) | KS:41–200 · P:3001 · R:2701 |
| ~~`designation_detail`~~ | 만들지 않음(de): 태그에 구현이 없고 설명 전용 | — | — | — | — | KS:78–100 |

## 3. 진입 (de §6-5) — 개체 = 후보, 닻 = 시나리오 좌표(E·X·H·ready)

진입 커널은 이미 한 곳(PE·SE)이다. 그대로 **F·커널 열**로 공급하고, 규칙 선택(PullLimit·PullReclaim·Brk·Ret·Evt·T1–T6)은 열 키의 매개변수(플레이북 축)다. 지금 슬롯 값이 없으면 MISSING → `DATA_NOT_READY` "undecidable inputs" — 새 구조에서는 그 슬롯 이름이 U 원인 입력 이름이 된다.

| 술어 | 정의 | 값 타입 | TF·창 | warmup | 지식 시각 | U 의미 · 원인 | 제공 | 지금 위치 |
|---|---|---|---|---|---|---|---|---|
| `setup_arm` · `setup_fire` | 열 직접 = `PE::decide`(V2 판) / `SE::arm_fire`(나머지)의 arm·fire, 개체당 커널 한 번(메모). 규칙 = support 의 플레이북, 없으면 쌍의 것(PB-BRK + `after_breakout_now` → BrkPb). 추격 상한(`chase_bp`, T4 표는 0)을 넘은 fire 는 커널이 거름 — 기록 `entry_chase_exceeded` | Bool | 가격 = `SetupContext.price_tf`(bind_entry: `entry.price_tf`, 없으면 trigger_tf) · 확인 = `confirm_tf`(기본 M5, max(개장, ready) 이후 — 되찾기·재시험 규칙만 읽음) · D1 · 세션(`set_sessions`) | `params` `warmup_<tf>`(판 축) | 완료 봉 | hold · `INPUT_MISSING{bars_<tf>}` / `FEATURE_WARMUP{feature=<열>}` / `INPUT_MISSING{sessions}` / 커널 거부 `FEATURE_UNDEFINED` | F·커널 | S:2818–2987 · PE:137–281 · SE:170–208 |
| `entry_chase_exceeded` | 열 직접: 진입 판정(모멘텀 앵커면 PB-MOM, 아니면 셋업 커널)의 기록에 `chase_exceeded` — 타이밍 커널은 기록 없음(거짓) | Bool | 위와 같음 | — | 완료 봉 | 위와 같음 | F·커널 | PE:299–328 |
| `setup_hold_pressure` (판단 층 `setup_hold := entry_hold_acts AND setup_hold_pressure AND tick_rvol >= anticipatory_rvol_min`, `SETUP_PRESS` 기록 = 압력 ∧ RVOL — de 2026-10-14) | 열 직접 = `SE::hold_pressure`(T4) — 실효 timing 이 LimitAtLine 이면 hold 가 작동하든 안 하든 계산(태그 `hold_verdict` 와 같음; 작동 여부 `entry_hold_acts` 는 host 술어, 012ae2762 다음 커밋에서 `params` `entry_hold` 삭제), 다른 timing = 거짓, 래더 문법 아님(`zone_ppm` 없음) = `INPUT_MISSING{package}`, 띠 = (X−H)·`zone_ppm`/`cushion_ppm`, 하락 종가 `falling_closes`. RVOL 하한 비교는 정의식 | Bool | 트리거 TF(`anchors.trigger_tf`, max(개장, ready) 이후) · SESSION.ACTIVITY | `confirm_bars`(3) | 완료 봉 | skip(RVOL 없음 → 거짓 + `unjudged`, 지금과 같음) | F·커널 + P | S:2949·3292–3357 · SE:355 |
| `setup_x_broken` | 열 직접 = `SE::x_broken`: ready 이후 D1 종가·10⁴ < X·(10⁴−b) ∨ 트리거 TF 저가 ≤ H | Bool | D1 + ready 이후 트리거 레인(M1 이면 M15 + 그 뒤 M1) | — | 완료 봉 | hold · 레인이 ready 를 못 덮음 `INPUT_PARTIAL{bars_d1}` | F·커널 | SE:213–235 · S:3423 |
| `mom_fire` | 열 직접 = `PE` MOM: 닻(관측 − 가격 TF 폭) 이후 봉 종가 ≥ E, detected = ready, 추격 상한 = 규칙 원형 | Bool | `price_tf` | 1 | 완료 봉 | hold | F·커널 | S:2997–3120 · PE:271 |
| `setup_pair_live` | 열 직접(`read_setups_of`): scope 의 셋업 사실(D1 = STRUCTURE.SETUPS, M15 = STRUCTURE.SETUPS_M15)이 HEALTHY·available·judged 이고 후보 자신의 쌍(`pair`, 쌍 자신의 timing)을 이름 — 33 쌍 전부 아니면 전무(한 쌍이라도 모양이 틀리면 `INPUT_UNREADABLE{structure_setups}`), 판정 안 된 창 = U | Bool | 사실 | — | available_at | hold | F | D:889–960 |
| `trigger_close` | 열 직접: 트리거 TF 최신 완료 봉의 종가, 그 봉의 끝이 사건 봉(`anchors.event_bar_end_ns`)일 때만(아니면 U `not_the_event_bar`) — 스캔 `own_bar` | Fixed | 트리거 TF | 1 | 완료 봉 | hold | F·닻 | S:2646 |
| `chase_ok` | `trigger_close <= chase_line` · L `chase_line = ⌊chase_anchor·(10⁴+chase_bp)/10⁴⌋`, L `chase_anchor` = E, PB-BRK-PB 는 `E + ⌊scenario_atr/2⌋`(D8 — 계획 `chase_anchor` P:4445 와 커널 `chase_gate` 가 같은 앵커)(chase_bp = P 규칙 원형 300/150/100, T4 0) — 시장성 규칙만 | Fixed | 트리거 TF | 1 | 완료 봉 | hold | F + L + P | PE:299–328 (`chase_limit` OP:114 와 같은 앵커·상한 — de M13) |
| `in_starter_band` | 열 직접 = `SL::decide_starter_band`(다가오는 쪽 = 축 매개변수 `approach`: 아래에서면 price < 앵커, 위에서면 price ≥ 앵커 · \|p−앵커\|·10⁴ ≤ band·앵커 — D9), 거짓 이유(`NON_POSITIVE_LEVELS`·`ALREADY_CROSSED_ANCHOR`·`THESIS_INVALIDATED_BELOW_ANCHOR`·`OUTSIDE_PROXIMITY_BAND`)는 기록 | Bool | PRINTS 종가 | — | 받은 시각 | skip(종가 없음 → 스타터 아님, D9) | F·커널 + P(`starter_band_bp`) | SL:430–456 · R:10924 · P:4935 (de M17) |
| `score_ge_threshold` | `score_ppm >= score_min_ppm`(350000, P) | Fixed(ppm) | 점수 = 알려진 행만의 가중 평균(`stock_strategy::playbook::score`) | 행별 | 입력 열들의 최소 as_of | 점수 없음(PB-EVT 표 없음)은 원자 아님 — 행이 `score_known` 으로 가른다 | F | SC:92·101·1442 · P:3104 |
| `score_known` (새 이름) | 열 직접 = `ScoreCard::scored()`(알려진 행 있음 ⇔ `score_coverage_ppm > 0`) | Bool | 위와 같음 | — | 위와 같음 | 표 없음 = U `no_score_table` · 점수 입력 없음 = `INPUT_MISSING{score}` | F | P:3126 (`CAPITAL_DENY SCORE_COVERAGE_LOW`) |
| `score_table` · `score_enters` | `score_table` = 후보 플레이북(support, 없으면 쌍 — PB-BRK + `after_breakout_now` → BrkPb, F-8 전체 D1)에 점수 표가 있음(PB-EVT 없음 = 거짓) · `score_enters` = `ScoreCard::enters()`(등급 D 위) | Bool | 점수 입력 = `Subject.score`(국면 버킷·읽기·상태 행 — 층의 `stock_features::score_supply` 가 Sources 로 모음(FEAT-SCORE-READINGS ①–③, 10-15), 전환 때 host `card_of` 가 그것으로 채움) | — | — | 위와 같음 | F | P:3801–4010 · SC:1498 |
| `coverage_low` | `score_coverage_ppm < coverage_min_ppm`(500000, P) — **기록만**(결정 h) | Fixed | 위와 같음 | — | — | U 없음 | F + P | SC:1544 |

점수 입력 특징(score_inputs·score_geometry 의 열들)은 특징 층 레지스트리의 일반 열이 된다 — 술어가 아니라 `score_ppm` 의 입력이라 이 표에는 넣지 않는다(특징 층 설계 §레지스트리).

## 4. 새로 나온 것 (de §6-6)

| 술어 | 정의 | 제공 | 메모 |
|---|---|---|---|
| `close_unexplained_by_basis` | `holding_qty_mismatch OR print_outside_daily_limit OR print_split_shape` | S(`holding_qty_mismatch`) + host observe 단계의 LIVE-12 3b 의심(`print_outside_daily_limit` KR · `print_split_shape` US) — 결과만 `price_suspected` 원자(de): 특징 열 아님 | 첫 체결이 이번 세션이면 판단 안 함(S). US 보유 대기 30 s 는 S. M:9603–9720 · PLM:135(f64 — §5 V6) |
| `forecast_lean_exit` · `forecast_lean_add` · `forecast_axes_ge` | 판단 층 수준 함수 `exit_forecast`(stock-position FC:418) 의 결과 | host `exit_forecast` 의 입력(`forecast_inputs.rs`: 당일 봉 위치·RSI14·RVOL·VWAP·국면·섹터) — 표는 결과 lean 만 읽음(de). 예측 입력의 층 이관은 이번 범위 밖이라 특징 열을 만들지 않음 | 상태 입력(avg·risk·hw·X·below_streak)이 섞여 F 가 아니다. 축이 없으면 세지 않음(지금과 같음) → U 없음 |
| `detection_live` | 열 직접: 발견 사실 HEALTHY ∧ `breakout_detected` ∧ level > 0 ∧ 알려진 탐지기 ∧ 0 < detected_at ≤ occurred | F | U = 사실 읽기 실패 → hold(`BREAKOUT_UNREADABLE`·`SETUPS_UNREADABLE` 별칭). D:760–968 |
| `candidate_open_for_identity` | 후보 원장의 최신 epoch 상태 | **S(de 로 옮김 제안)** | 후보 기록(런타임 상태)을 읽는다 — 특징이 아님. D:1069–1096 |
| `adverse_disclosure` | 열 직접 = `disclosure::exit_trigger_polled`(진입일 이후 ∪ 진입 뒤 폴링, 청산 범주 6 — 합병 원인 3분할 반영) | F·커널 + S(`entry_date`) | U = 공시 원천 모름(`ExitTrigger::Unknown`) — 발화 안 함 → skip+note(보호 — `protective_skip_basis` 같음) `INPUT_MISSING{disclosures}`. 원천 = `set_disclosures`(KR 스냅샷·폴, US SEC 영수증 범위 — US 도 날짜 피드를 읽어 덮인 창은 F). 발화한 공시 (source, Hit) = 설명. SD:391–447·792 · HD:364 |
| `disclosure_freeze` | 열 직접 = `disclosure::freeze_trigger_polled`(감자·유증 → 새 다리 동결, lot 유지) | F·커널 + S(`entry_date`) | 위와 같음. HD:338 |
| `disclosure_gate` | 값 열 `CLEAR`·`BLOCKED`·`UNKNOWN` = `disclosure::entry_gate_polled`(A11, 90일 창) — 판단 층 `disclosure_blocked := 'BLOCKED'`, `disclosure_unknown := 'UNKNOWN'`(DATA_NOT_READY, 왜 = 설명) | F | 결정일 = as_of 현지 날짜 + 직전 세션(`set_sessions`). HD:237 |
| `breakout_detector` | 값 열 `MOMENTUM_52W`·`RECTANGLE` — live 탐지(`detection_live`)의 탐지기 | F | live 아님 = U. D:760 |

## 5. 값이 다른 중복 — 정본과 차이 (조용히 덮지 않음, 기능 보존 대응표의 V '값 합침' 항목 — de 대응표의 K 결정과 구별)

| id | 무엇 | 지금 갈래 | 정본 제안 | 차이 |
|---|---|---|---|---|
| V1 | X·띠 버퍼선 `·(10⁴−b)` | 정확 i128 비교(M:5704·13452, SE:213) vs 내림 후 비교(INV:166 `ret_p3`, M:5882 `x_band`) | 수준 함수 하나: 엄격 `<` 와 짝이면 올림(정확식과 같음), `max(X, …)` 처럼 수준값이면 내림 — 쓰임마다 방향을 이름에 박음 | INV:166 경계에서 1 raw 단위 |
| V2 | "0.5·ATR" | 관리 = 가장 가까운 반올림 ATR 의 내림(M:5154) · 진입 = 쿠션 역산 ATR 의 ⌊/2⌋(PE:239) · 팩토리 올림(V2F:443) · INV 올림(INV:100) | ATR 원천은 둘로 이름을 나눔: `atr_14`(F, 살아 있는 값) / `scenario_atr`(S, 시나리오 쿠션에 고정). 반올림은 쓰임마다 방향을 수준 함수 이름에 | 원천이 다른 것은 뜻이 다름(합치지 않음), 같은 원천 안의 내림/올림 차이는 경계 1 raw |
| V3 | BRK-PB 되찾기 | 관리(pivot±⌊ATR/2⌋, 최신 M5) vs 진입(E 위 D1 종가 뒤, 띠 = E+⌊atr/2⌋, 바닥 = X, 아무 봉) | 두 술어로 이름을 나눔: `brk_pb_reclaim`(관리, F·커널) / 진입 쪽은 `setup_fire`(Rule::BrkPb) 안 | 뜻이 다름 — 합치지 않음 |
| V4 | 세션 RVOL | 관리 = 지금 세션·품질·available 거름, f64 비교 · 스캔 = 거름 없음, 정수 비교 | 관리 쪽 거름 + 정수(가드 언어 `normalize_to`) | 스캔이 장 초반 직전 세션 값을 읽던 경우만 달라짐 |
| V5 | MFE R | PM = 체결 뒤 최고가(hw) 기준 ⌊⌋ ≥ · 불타기 = mark 기준 at_or_above · giveback = mark 기준 strictly_above · FC = f64 | hw 는 판단 층 상태(lot memory `high_water`), mark 는 특징 `mark` — 특징 `high_since_fill` 은 삭제(메아리) | 뜻이 다름(합치지 않음) |
| V6 | KR 가격 제한폭 | 정수(OP:75, 판단·발주) vs f64 + 여유(PLM:135, CA 의심) | 정수 하나(OP) — CA 의심도 같은 `lower_limit`·`upper_limit` 열 | PLM 여유만큼 의심 경계가 좁아짐(재생에서 확인) |
| V7 | M3·M5 롤업 | UTC 분 격자·빠진 분 버킷 버림(M:6458 `roll_minutes`) vs 세션 개장 기준·끝난 버킷은 있는 분으로(IM:313 `m3_bars`) | **정함(리드 6e 2026-10-14, A, 0a73bed2a)**: `stock_data::resample::minute_buckets` 하나(m3_bars 위임). 빠진 분 둘로 가름 — (가) 레인이 받은 범위 안(`set_m1_received_through` = 수집기 `bars_rest_coverage`)의 빠진 분 = 거래 없음 → 버킷은 있는 분으로, (나) 받은 데를 넘어 끝난 버킷 = `INPUT_STALE{m1_lane}`(가짜 저점 없음), 수신 시각이 없으면(coverage 전 날·재생) 태그 규칙 — 빠진 분 있는 버킷 버림(U 아님). 정규 M1 레인은 정규장 분만(REGULAR_ONLY, 연장 분봉은 따로 저장) | 정규장 개장(KR 09:00 · US 09:30)은 3·5분 배수라 격자 같음 — 재생 차이의 실질은 빠진 분 버킷 유지 + 받지 못한 버킷의 U |
| V8 | 스윙 저점 | 프랙탈 k=2(M:4960·5062, MS:371; H1 은 `end > fill`, M15·M3 은 `start ≥ fill`) vs ATR 지그재그(IM:410, MOM X) | 두 특징으로 이름을 나눔(`swing_low_fractal`, `swing_low_zigzag`); 프랙탈의 닻 비교는 하나(`start ≥ fill`)로 — H1 은 차이 기록 | H1 닻 경계 봉 하나 |
| V9 | VWAP | HLC/3 가중(IM:196·IL:125·daily.rs:744 f64, level_engine.rs:770 i128) vs 거래대금/거래량(M:6132·9708 f64) | 두 특징: `vwap_hlc3_session`(정수 반올림 하나 — level_engine 식) / `vwap_turnover_session` | HLC/3 의 f64 세 곳 → 정수 하나: 마지막 자리 차이 |
| V10 | 세션 창 | 하드코딩 분(ET:276–322, 조기 폐장 무시) · 달력 기반 다수 · SESSION.ACTIVITY 현재 세션 판정 두 벌(S:2559·M:9779) | 달력 세션 API 하나 + 현재 세션 판정 하나(M:9779 식) | 조기 폐장일에만 연장 세션 경계가 달라짐 |
| V11 | SMA·EMA·ATR 커널 | SMA 5 벌(IND:360·pyf.rs:111·setups.rs:695·regime.rs:643·SG:180), EMA 2(IND:428·setups.rs:703), ATR 커널 4(IND:139·pyf.rs:138·setups.rs:719·IM:385 래퍼) + 가격 변환 9 곳 | 커널 하나씩(IND), 가격 변환은 특징 열 하나(`atr_14` 등)에서 한 번 | pyf 의 Python 식 합(`py_sum`)은 스크린 골든·Python 일치 시험이 핀 — 그 시험 유지가 조건(합칠 때 그 시험으로 같음 확인) |

## 6. 정한 것 (de 19631e6c6·628f2563e, 리드 2026-10-14)

1. **보호 청산 원자의 U**(리드 결정): `breakout_failed`·`adverse_disclosure`·`ext_low_lt_stop_less_buffer` 는 U 면 발화 안 함 + 원인 기록(skip+note). 술어 목록 항목에 `protective_skip_basis` 칸. 보호 행끼리는 독립 하위 기계로 평가해 하나의 U 가 다른 보호 행을 막지 않는다(de 표 성질 9). ③ 손절의 U 는 skip 이 아니다 — `price_le_stop_raw ∧ ¬mark_actionable` → 시한 무장(reducer 가 따로 보장).
2. `candidate_open_for_identity` = de(S) — 옮김.
3. 이름: `close_window_print_lt_x_less_buffer`(de 의 `d1_close_…` 대신) · `mark_actionable`(보호 행·다리 행) · `score_known`(+ `coverage_low` 기록만) · `mark_r_ge`(hw 기준 `mfe_r_ge` 와 따로) — de 반영. A10 의 PB-MOM 하루 구조 저점 = `session_structure_low_m3`(F·닻, 위 표), 고정은 판단 층.
4. 원자 열 = 술어 이름 하나(de 정리 2026-10-14): 매개변수는 개체마다 해석된 값의 Number 열로 들어가고(쓰임별 문턱 = 개체마다 다른 값 — `market_fresh` 15분 신규 위험 / 30분 재량 청산), 값을 준 좌표는 개체별 설명(`Explanation.params`)에만. 정의식 평가는 판단 층 `AtomMatrix::build` 한 곳 — 특징 층은 값 열·F·커널 Bool 열·U 원인 맵만 낸다.
5. 값 합침 V1–V11 중 재생에서 보일 차이(V1·V4·V6·V7·V9·V10·V11)는 리드 STAGE-BOUNDARIES §7 의 '값 합침' 범주로.

## 7. 구현 (stock-features, wk/5a-report, 2026-10-14)

- 진입·점수·설명 4ae84623e · 공시 88fc42cc8 · `setup_pair_live`·`SetupContext` 7101778ae · 보유 플레이북 값 5a23263ca. 재생 비교 라벨(태그와 다른 곳)은 각 커밋 메시지.
- 개체 입력: `Subject.setup`(`SetupContext { pair, scope, support, has_support, setup_v2, anchor_observed_ns, price_tf }`, 실효 timing·쌍 플레이북은 메서드), `Subject.score`(`ScoreInputs`), 앵커 `event_bar_end_ns`·`playbook`, `params` 키(소문자 snake: `cushion_ppm`·`zone_ppm`·`falling_closes`·`chase_bp`·`pivot_bars`·`warmup_<tf>`).
- 원천: `set_sessions`(정규장, 직전 세션 포함·가장 이른 ready 이전부터), `set_disclosures`, `set_m1_received_through(market, instrument, session_date, through_ns)`(V7 수신 시각, **세션별** — 6bdfde7bb, de 5f61b39da: 수집기 테이프는 거래 없는 분을 행으로 안 써서 레인만으론 '거래 없음'과 '못 받음'을 못 가름: 수집기(84)가 `bars_rest_coverage`(종목·through_end_ns, 같은 커밋)를 쓰고 러너 꼬리가 as-of 로 날짜별로 읽음. 세션 날짜 = 그 세션 분봉의 시장 현지 날짜. 진술 없는 세션(그 전 날·그 재생)은 태그 roll_minutes 규칙. 첫 체결 뒤 세션은 엄격 STALE, 첫 체결 전에 끝난 세션은 받은 범위까지만 피벗 문맥 — 리드 6e 승인), `set_fact(.., "STRUCTURE.CONFLUENCE", ..)`(zone 띠 — BREAKOUT 과 같은 길), `subset(market, instrument)`(계좌 원천에서 한 종목 몫, de 러너).
- 설명: `FeatureLayer::supply(..).explanation(i)` = 진입 기록·점수 카드·공시 (source, Hit)·지정 차단 · **invalid 조건이 참일 때의 읽음**(`invalid`: 열 이름 → 태그 `InvalidMark.detail` 과 같은 문구·같은 수, 판단 층 입력에서 온 수(B2 floor·R2 spring low·M2 entry bar low)는 닻이 있을 때만).
- zone(de zone 단위 답, 리드 승인): `res1_ready`·`res1_occurred_ns`·띠 가장자리 열 `res1_lo`·`res1_hi`(lot 가격 척도)·`res1_strength`(척도 3)·`res1_id`(Code — de 가 parse 를 버리고 이 열을 읽음, parse 하나)·`m15_high_since_judged`·`m5_reclaim_band`(M1 레인 비어 있음 = `INPUT_MISSING{bars_m1}`) — `families/zone.rs`. 태그는 척도가 다른 띠를 조용히 버렸고 여기서는 `FEATURE_UNDEFINED{why=price_scale}`. `session_structure_low_m3`(A10) — `held.rs`.
- 3순위(`halted`·`lower_limit`·`upper_limit_known`·`print_outside_daily_limit`·`print_split_shape`·`day_range_pos`·`rsi14_d1`·`regime_score`·`sector_score`·`designation_detail`)는 특징 열이 아님(de 2026-10-14 — effector·observe·예측 입력으로 host 에 남음) → 카탈로그에서 삭제.
- 카탈로그의 모든 열에 커널이 있음(`every_catalogued_column_is_built`) — `FEATURE_NOT_BUILT` 는 열을 커널보다 먼저 카탈로그에 넣는 동안만.
- 남은 것: host 읽기 전환(de B 뒤 따로 된 단위) — BarStore·정규 거래량 레인(1-b, 층 쪽 끝 10-15)과 점수 읽기(FEAT-SCORE-READINGS, 층 쪽 끝 10-15: `score_inputs`·`score_geometry`·`kr_flow`·`sector_context`·`regime_window`·`disclosure_readings`·`score_supply`, 원천 = Sources 새 setter — de 합의). 전환 때 host 의 같은 계산(score_inputs.rs·score_geometry.rs·kr_flow 읽음·derive_sector.rs·sector_index 읽음·disclosure catalyst/news_window·runner `score_readings`/`view_readings`/`rvol_tod`/`rs_readings`/`sector_heat`·plan `score_supply`)은 지운다.

## 8. 특징 층 crate 위치 (STAGE-BOUNDARIES §1)

새 crate **`stock-features`** → stock-domain · stock-data(커널) · stock-strategy(Lane) · stock-reasons. stock-data 안에는 둘 수 없다(stock-strategy 가 stock-data 에 의존 → Lane 을 쓰면 순환). stock-analysis 는 lake·symbol·리포트를 끌어와 러너 경로에 무겁다. 커널 수식(지표·구조·확인)은 stock-data 에 남고, 특징 층은 레지스트리·텐서 엔진·`SubjectAnchors` 질의·술어 열 공급만 소유한다.

---
경로 약어: M = stock-host/src/composition/manage.rs · R = …/runner.rs · P = …/plan.rs · S = …/scan.rs · D = …/discovery.rs · INV = …/invalid.rs · ET = …/extended_tape.rs · VI = …/vi.rs · SG = …/score_geometry.rs · CFX = …/counterfactual.rs · HD = …/disclosure.rs · SD = stock-strategy/src/disclosure.rs · SL = …/swing_ladder.rs · PM = …/playbook/pm.rs · SC = …/playbook/score.rs · V2F = …/lifecycle/factory/v2.rs · CF = stock-data/src/confirm.rs · SE = …/structure/setup_entry.rs · PE = …/structure/playbook_entry.rs · MS = …/structure/market_structure.rs · IM = …/intraday_momentum.rs · IL = …/intraday_levels.rs · IND = …/indicators.rs · OP = …/order_price.rs · PLM = …/price_limit.rs · KS = …/kr_status.rs · FC = stock-position/src/policies/forecast.rs · PF = stock-execution/src/preflight.rs.
