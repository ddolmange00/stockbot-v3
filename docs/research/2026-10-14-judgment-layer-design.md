# 판단 층 설계 — 전이표 · 해석기 · 규칙 행렬 (de, 2026-10-14)

> 근거: 구조 제안서 `docs/research/2026-10-14-architecture-simplification.md` §2-2·§2-4·§4-0(정민님 07:4x·07:5x), 정민님 "뜰채" 원칙(07:3x: 필요한 것만 남기고 중복 구현·덧붙인 분기·죽은 코드는 걸러낸다, 설계 먼저 → 경계 안에 구현, 대체한 옛 코드는 같은 작업에서 삭제). 담당 = de(판단 층). 특징 층 = 8f, 사유 코드 레지스트리·데스크 = 84, 경계 문서·병합 = 리드.
> 상태: **설계 초안(코드 전)**. 8f·84 와 술어 이름·사유 코드를 맞춘 뒤 확정한다. 빌드·시험은 마지막 한 번(§12).

## 0. 한 줄 요약

판단은 **표(데이터)** 이고 실행기는 **하나(해석기)** 다. 표의 행 = `상태 × 사건 × 조건(술어 식) → 다음 상태 + 행동 + 사유 코드`, 조건은 이미 있는 **패키지 가드 언어(Kleene 삼값, 모름 = 원인 붙은 U)** 로 쓰고, 플레이북·시장/세션·계좌·패키지의 차이는 **축의 매개변수**로만 둔다(표를 복제하지 않음). 틱마다 모든 lot·후보를 **규칙 행렬**(술어 비트열 × 행 마스크)로 한 번에 평가하고, 고른 행과 참·거짓·모름 술어 목록이 그대로 설명이 된다. 기계적 원장(체결·주문·예약·킬·보호 시한)은 지금의 `stock-position` reducer 를 그대로 쓰고, 그 위의 재량 판단(관리·청산·진입·시나리오)이 표로 간다.

## 1. 지금 있는 것 — 본으로 삼는 세 가지

| 이미 있는 것 | 어디 | 판단 층에서의 역할 |
|---|---|---|
| 기계적 원장 + 정책 격자(첫 번째로 발화하는 단이 이김) + 불변식 검사 | `stock-position` `reduce_position`(기계 → policy.reduce → 범위 검사 → 불변식 7개), `policies/mod.rs` 격자 ③…⑧ | **유지**. 원장·불변식은 그대로, `PositionPolicy` 구현을 손 격자(`StrategyPolicy`) 대신 **표 정책(`TablePolicy`)** 으로 바꾼다. |
| 타입 있는 가드 언어 + Kleene 삼값 평가 + 모름 이유 목록 | `stock-strategy` `eval`(컴파일된 프로그램, `Verdict::{True,False,Undecidable(reasons)}`, 단락 평가 없음) | **행 조건 언어**로 그대로 쓴다. 새 언어를 만들지 않는다. "NA ≠ PASS" 가 언어 수준에서 이미 보장된다. |
| 진입 FSM 표 | `stock-strategy` `lifecycle/entry.rs` `step_entry`(상태 × 판정 → 행동·다음) + 도메인 enum(`EntryState`·`CandidateState`) | 표 형식의 원형. 이 표를 TOML 로 옮겨 첫 기계로 삼는다. |
| 플레이북별 수치 표 | `stock-strategy` `playbook::pm::params`(`PmParams`), `Invalidation` 표, `playbook_entry::Rule` | **축 매개변수 표**의 원형(플레이북 축). |

## 2. 축 — 분기를 없애는 차원만 (정민님 §2-4)

선택 기준 = 그 축으로 나누면 지금 코드의 `if/match` 분기가 사라지는가. 축 값의 차이는 **매개변수 표**(축 좌표 → 값)로만 표현하고, 표 행은 축을 모른다(행이 축 값을 직접 비교하는 일은 금지 — 그러면 분기가 표 안으로 옮겨 올 뿐이다; 예외는 §2-1).

| 축 | 값 | 매개변수로 들어가는 것 | 없애는 분기(예) |
|---|---|---|---|
| **개체** | lot · 후보 · 진입 요청 | (행렬의 행 차원) | lot/후보별 루프 안 분기 |
| **틱 시각** | 판단 시각 `decision_at_ns` + 지식 시각(as-of, 8f 이중 시간축) | 술어 값은 그 시각에 알 수 있었던 사실만 | `available_at`·`revision` 흩어진 처리 |
| **기계 상태** | 기계별 enum(§3) | — | 사이드카 bool 조합(`watch`·`touched`·`started`·`take_profit`…) |
| **사건** | 봉 마감(TF별)·체결가(mark)·연장 세션 관측·시계·공시·체결/주문 사실·사람 명령·발견 | 사건별로 평가할 행 집합 | `bar_step`/`mark_step`/`ext_step`/`clock_step` 의 중복 게이트 |
| **플레이북/변형** | PB-PULL·BRK·BRK-PB·RET·REV·MOM·EVT (+ 비플레이북 V4) | `PmParams`(본절 R·다리 대기·트레일 TF·전환 MA·불타기 트리거·마감 뒤), 핵심 무효화 표, 진입 규칙(`playbook_entry::Rule`), 추격 상한 기준(BRK-PB = 터치선) | `match variant`/`match playbook` (manage `playbook_stop`, `invalid.rs`, scan `playbook_verdict`) |
| **타이밍** | T1…T6 | 진입 규칙·추격 상한(T4 = 0)·스타터 여부(T2 만) | `Timing::LimitAtLine` 분기(plan `limit_rule`, `starter_band_bp`, scan `chase_bp`) |
| **시장** | KR · US | 보호 매도 주문형(KR 시장가 / US 시장성 지정가 −30 bp)·가격 레인·틱 표·공시 규칙(DART/SEC)·VI 유무 | `match market` (manage 보호 매도, US VI `NotApplicable`, disclosure `applies`) |
| **세션** | KR 정규·KRX 시간외·NXT 프리·NXT 애프터 · US 정규·US 프리·US 애프터 | 창(열림·닫힘 시각, 캘린더)·주문형(NXT 지정가만)·연장 이탈 버퍼(0.3 ATR) | `OrderSession` 별 `match`(ext_step, shadow payload, window) |
| **계좌** | Shadow · KIS 모의 · 실계좌(Live, 게이트 뒤) | 능력: 연장 세션 주문(`extended_orders`), NXT, 대조 출처, 진입 허용 | `is_shadow()`/`extended_orders` 분기(runner·manage·plan) |
| **패키지** | strategy@version | `invalidation_confirm_buffer_bps`·`anticipatory_rvol_min`·쿠션·warmup·사다리 프로필 | 패키지 IR 조회가 판단 함수 곳곳에 흩어짐 |
| **표 판** | 표 해시 | 측정·지문 축(지금의 `PM_RULE`) | 손으로 올리는 규칙 판 번호 |

### 2-1. 축을 행이 읽어도 되는 유일한 경우
- **능력 술어**: `account.can_order(session)`·`session.window_open` 처럼 축 매개변수에서 계산된 **참/거짓 술어**로 들어오면 된다(행은 "창이 열렸나"를 읽지 "NXT 인가"를 읽지 않는다).

### 2-2. 희소 저장
- 매개변수 표는 존재하는 좌표만(플레이북 7 × 시장 2 × 세션 7 × 계좌 3 을 다 펼치지 않는다). 조회 순서 = 가장 구체적인 좌표 → 기본값(패키지 > 플레이북 > 시장 > 전역), 같은 깊이 둘이 겹치면 로드 때 거부.

## 3. 기계(표) 나눔

한 기계 = 한 상태 enum + 그 기계의 사건 집합 + 표 하나. 기계끼리는 **행동으로만** 말한다(다른 기계 상태를 직접 쓰지 않음).

| 기계 | 개체 | 상태 | 사건 | 지금 코드(옮겨 오고 지울 곳) |
|---|---|---|---|---|
| `candidate` | 후보 | Discovered · Observing · ScenarioReady · Closed(이유) | 발견·판정일·만료·무효화·감시 목록 | scan `plan_candidate`(만료·무효화·`watch:DROPPED`), discovery 단계 |
| `scenario` | 후보의 시나리오 | Own(rev) · Support(depth) · BrkPb · Closed — 거절된 채 머무는 상태는 없다(S7-7: 지지 개정 1회 뒤 닫기, 부록 E) | X 이탈(진입 전)·지지 띠 게시·돌파 확인·개정 거절 | discovery `revise_to_support`·next support·breakout→support, S7-7 |
| `entry` | 후보의 진입 | Watch · Armed · Triggered · OrderPending · Active | 가격 레인 봉·확인 봉·보류 판정 | `lifecycle/entry.rs` 표 + scan `setup_slot`/`mom_slot`/`playbook_verdict`(규칙은 플레이북 축 매개변수) |
| `gate` | 요청 하나(관리 P·D·R·S·A, 신규 진입 E) | Requested · HeldTruth · HeldQuote · RefusedToday(거래소가 그 lot 의 진입 주문을 거절한 세션) — 계획 거절은 머물지 않음(기록 + 트리거 해제 → Requested) | 요청 · entry_rejected | 대응표 §I 사슬 하나: manage `Judge::hold`·`add_gate`·`pyramid_gate`·보호 경로, plan 게이트 2–5, runner `hold_for_truth`, `refused_today`(S4f `gate.toml`) |
| `arbitration` | 계좌의 요청 묶음 | (상태 없음 — 순서 행렬) | 계획 틱 | plan `grade_order`·`arbitrate`·스타터 별도 중재(→ 하나로, 한 종목 한 요청) |
| `position` | lot | 기계적 원장 = reducer(유지) | 체결·주문·시계·킬·mark | `stock-position` reducer — **변경 없음** |
| `pm` | lot | Initial · BreakevenArmed · Trailing(TF) · Switched(MA) · MomAfterClose | 봉·mark | `policies/mod.rs` 격자 + manage `playbook_stop`(→ `TablePolicy`) |
| `zone` | lot | Idle · Watching(band) · Touched(band) · Broken(band, retested?) · TakeProfitPending | M15·M5 봉, CONFLUENCE 게시 | manage `zone_decide`/`zone_step`/`ZoneMemory` |
| `invalid` | lot | (플레이북별 조건 집합, 한 번씩) | 봉 | manage `invalid_step` + `composition/invalid.rs` |
| `exit` | lot | Holding · XBroken(결정 보존) · Exiting | 봉·mark·시계·공시 | manage 보호 ③(reducer)·`close_confirm_step`/`x_confirm_step`/`exit_by_avg`·`failed_breakout`·`on_disclosure`·`fallback`/`reissue_step`·게이트 표(:139-157) |
| `extended` | lot × 세션 | Quiet · Breached · Ordered | 연장 세션 관측·창 | manage `ext_step`(⑦, NXT, 모의 폴백) |
| `ladder` | lot | rung 별(Planned·Working·Discarded·Rearmed) | 봉·시계·체결 | manage 다리 배치·`LADDER_UNDER_STOP`·재무장·회수 |

**기계 사이 합성(한 lot 의 한 틱)** — 지금 흩어진 우선순위를 한 규칙으로:
0. **보호 행을 먼저, 기계를 가로질러** 평가한다(`exit` 의 손절선 이탈 ③ · `deadline_passed` 보호 시한 · `extended` 의 창 열린 연장 이탈 · 실패 돌파 · 악재 공시). **보호 행은 하나하나가 독립 하위 기계다**(리드 10-14). 하나의 보호 행이 U 여도 다른 보호 행을 UNJUDGED 로 막지 않는다. `compose` 는 T 인 보호 행들만 §3-1 순서로 고른다. 다른 기계의 `UNJUDGED` 도 보호 행동을 막지 않는다. `deadline_passed` 는 **가장 위의 독립 보호 행**이지 연장 행의 전제가 아니다 — 10-14 Mac n23 결함(시계가 시한 매도를 내고 버려 lot 이 EXITING 인데 주문 0)이 표에서 구조적으로 없어지게.
1. 보호(손절선 이탈 ③·보호 시한·연장 이탈)가 있으면 그것만(다른 기계의 매도·불타기 억제, 상향은 무시).
2. 재량 매도(X 종가 이탈·실패 돌파·강한 존 거부 익절·공시 청산) 중 우선순위가 가장 높은 하나.
3. 손절선 상향 = 모든 기계 제안의 **최댓값**(raise-only 는 reducer 가 지킴), 사유 = 그 값을 낸 행.
4. 불타기 = 틱당 하나(존 요청 > 변형 트리거), 3의 상향 **뒤** 같은 틱에(A2 결정).
5. 기록(record)은 모두 남김.
이 합성 규칙 자체도 `compose` 표 한 장(행동 종류별 결합자: `first`·`max`·`at_most_one`·`all`).

### 3-1. 같은 틱 매도 경합 — `compose` 의 `first` 순서 한 장 (리드 10-14 검토 ③)

지금(96f3731d4)은 순서가 세 곳에 흩어져 있다.
- 틱 안 사건 순서: runner `on_disclosure` :11226 → `on_bar` :11272 → `on_mark` :11310 → `on_extended` :11371 → `on_clock` :11400 → `on_kill` :11416 → `on_drain` :11436 → `on_protect` :11476 → `on_close_unprinted` :11588 → `on_close_confirm` :11610.
- `bar_step` 안의 `return` 순서(manage.rs, 전수 조사 A.2 S9→S17→S19→S20→S22→S23).
- 앞 사건이 매도를 냈을 때 뒤 사건이 하는 일: 보호 사슬(`mark_step`·`ext_step`·`fallback_in`·`reissue_step`·`protect_step`·`disclosure_step`)은 매도가 일하는 중이면 `cancel_first`(호출 manage.rs:10560·:10887·:11043) 후 `EXIT_WORKING` 으로 기다렸다가 다음 판정에 낸다. `cancel_first`(manage.rs:6834)는 같은 계좌·같은 종목의 모든 lot 에서 **일하는 감축 지정가**(`registered == Reduce` ∧ 지정가 있음 — ④⑤ 익절 지정가 등)만 취소 요청한다. 일하는 전량 청산 주문(시장가 `Exit`)은 건드리지 않는다. 그래서 시장가 전량 청산이 일하는 중이면 보호는 그 주문이 lot 을 닫을 때까지 기다린다. `early_exit`(실패 돌파 포함)는 `cancel_first` 없이 `EXIT_WORKING` 보류만 한다.

새 구조는 이 전부를 아래 표 한 장으로 바꾼다. 한 lot 의 한 틱에 매도는 **하나**다(위가 이김). 진 매도는 `record(<코드>_SUPERSEDED)` 로만 남는다.

| 순 | 매도 | 기계·행 | 성격(지금 `Action`·우선 등급) | 지금 위치·순서 근거 | 바뀌는 점 |
|---|---|---|---|---|---|
| 1 | 악재 공시 청산 ⑤(`ADVERSE_DISCLOSURE`) | `exit.disclosure` | 보호(`ExitRequested{Protective}`, Safety) | `on_disclosure` 틱 맨 처음 :11226, `disclosure_step` 13273 | 없음 |
| 2 | 보호 시한 경과 대체 매도(`PROTECTION_DEADLINE`) | `exit.deadline` | 보호 | `bar_step` 첫 판정 :10133 · `ext_step` :10865 · `mark_step` :11023 · `clock_step` 7502 | 없음 |
| 3 | ③ 손절선 이탈(봉 종가·체결가) | `exit.stop_breach` | 보호 | `bar_step` 격자 `Rule::ProtectiveStop`(S19) · `mark_step` :11029 | **I1** — 아래 |
| 4 | 연장 세션 이탈(그 세션 창 열림, `AFTER_H_BREACH`) | `extended.breach` | 보호 | `on_extended`(`on_mark` 뒤) | 없음 |
| 5 | 실패 돌파(PB-BRK, `FAILED_BREAKOUT`) | `exit.failed_breakout` | 보호 열(`early_exit`, `Judge::hold(Protective)`) | `bar_step` :10437 — 격자가 매도를 내지 **않을** 때만 | **I2·I3** — 아래 |
| 6 | 강한 존 거부 익절(`PM_TP_ZONE_REJECT`) | `zone.reject.take_profit` | 재량 | `bar_step` :10313(S17, 격자 평가보다 먼저) | I1 의 상대편 |
| 7 | 미장 목표가 도달(비플레이북 US, `TARGET_REACHED`) | `exit.us_target` | 재량 | `bar_step` :10398(S20) — ③ 이 아닐 때 격자보다 먼저 | 없음. 6 과는 대상이 겹치지 않는다(존 = 플레이북 lot, 목표가 = 비플레이북). |
| 8 | 격자 재량 청산(⑥ 익절·③.42 역신호 …) | `pm.*` | 재량·감축 | `bar_step` 격자 `fired` 적용(S26–S29) | I2 의 상대편 |
| 9 | ① 선제 손절(비플레이북, `ANTICIPATORY_STOP`) | `exit.anticipatory` | 재량 | `bar_step` :10478(S23) — 격자가 매도를 내지 않을 때만 | 없음 |
| 10 | 시작 lot 무효화 청산(`THESIS_INVALIDATED`) | `exit.starter_invalidated` | 재량 | `ladder_mark_step` → `retry_invalidation_exit`(`mark_step` 뒤) | 없음 |
| 11 | 종가 확인 이탈 — 비 X lot ③ 종가(`CLOSE_CONFIRM_BREAK`) · X 모형(`EXIT_BY_AVG_*`) | `exit.close_confirm` · `exit.x_close_confirm` | 재량 | `on_close_confirm` 틱 맨 끝 :11610 | 없음 |
| — | 사람 보호 명령(`HUMAN_PROTECT`·`HUMAN_REDUCE`) | `exit.human` | 보호(Human, Safety) | `on_protect` :11476 — 일하는 청산이 있으면 그 청산에 명령을 묶는다(`protect_step` 13144) | 없음(순위 대신 지금처럼 묶기) |

의도된 변경(재생 비교의 설명 목록, §11-9):
- **I1 — ③ 손절 > 강한 존 거부 익절(같은 봉).** 지금은 `bar_step` 에서 존 익절(`ExitRequested{TakeProfit}` → 시장가 전량)이 먼저 나간다. 같은 틱 `mark_step` 이 이탈을 보면 `EXIT_WORKING` 으로 기다린다(`cancel_first` 는 시장가 `Exit` 를 취소하지 않는다). 그래서 lot 은 **익절 주문으로** 닫힌다. 새 구조는 같은 전량 매도를 **보호 사유·보호 관문으로** 낸다. 차이: 사유 코드(`PM_TP_ZONE_REJECT` → 보호)와 관문 등급(보호는 draining·truth·낡음·호가에 막히지 않음). 수량·방향은 같고, 주문형은 시장별 보호 주문형(KR 시장가, US 시장성 지정가 −30 bp)이다. (리드 10-14 동의)
- **I2 — 실패 돌파 > 격자 ⑥ 익절·부분 익절(같은 봉).** 지금은 격자가 매도를 내면 실패 돌파를 보지 않는다(S22 조건). 그래서 같은 봉의 ⑥ 부분 익절이 실패 돌파를 미룬다(그 감축 지정가가 다음 봉에도 일하면 `early_exit` 가 계속 `EXIT_WORKING` 보류 — I3 이 함께 고친다). (리드 10-14 동의: "돌파 논리가 깨졌으면 부분 익절이 한 봉 미루면 안 된다")
- **I3 — 실패 돌파도 보호 사슬 하나를 쓴다(리드 10-14 동의).** 지금 실패 돌파는 `early_exit` 를 타서 매도가 일하는 중이면 `EXIT_WORKING` 보류만 하고, `cancel_first` 도 `backoff_holds` 도 없다(전수 조사 C.1). 다른 보호 매도는 모두 `cancel_first` 후 기다렸다 낸다. 새 구조는 보호 행이 효과기의 보호 사슬 하나를 쓴다. 그래서 실패 돌파도 일하는 감축 지정가(④⑤ 익절 지정가)를 취소 요청하고, 취소가 끝나면 나간다. 보호 매도가 거절되면 재발행 대기(`REISSUE_BACKOFF`)도 같이 적용된다.
- 정정(10-14): 21035c1a0 에서 공시 ⑤ 를 재량으로 분류해 "보호보다 뒤"라고 했던 것은 틀렸다. `disclosure_step` 는 이미 보호 사슬이고 틱 맨 앞이다. 그래서 바뀌는 점이 없다.

- 이번 틱에 보호(1–5)가 나왔는데 매도가 일하는 중이면 효과기가 `cancel_first` 를 건다(감축 지정가만 취소 요청). 그리고 `EXIT_WORKING` 으로 기다렸다가 취소가 끝난 다음 판정에 보호 매도를 낸다. 일하는 것이 시장가 전량 청산이면 그 주문이 lot 을 닫는다. 이것은 지금 보호 사슬 그대로이고, I3 으로 실패 돌파도 포함된다.
- 매도가 하나라도 이기면 같은 틱 불타기·다리 추가는 버린다(§3 합성 1). 지금도 `bar_step` 은 매도 경로에서 `return` 하므로 상향·불타기를 내지 않는다(같음).

## 4. 표 형식 (TOML, 패키지와 같은 방식으로 컴파일)

```toml
[table]
machine = "zone"
version = "zone.2026-10-14.1"        # 표 해시는 내용에서 계산, version 은 사람이 읽는 이름
params  = ["approach_atr", "buffer_bps", "tp_min_strength", "rvol_min"]   # 쓰는 매개변수 선언(점 없는 이름 — 범위는 §2-2 조회 사슬이 정한다)
events  = ["bar.M15", "bar.M5", "fact.CONFLUENCE"]

[[row]]                              # 행 순서 = 우선순위(위가 먼저)
id     = "zone.breakout"
state  = ["Watching", "Touched"]
event  = "bar.M15"
when   = "m15_close_gt_band_hi AND rvol_session_ge_min"
next   = "Broken"                    # 이 전이 자체가 결과 — compose 가 여기서 revise.strengthen 을 유도(§4 필드 규칙)
do     = ["raise_stop(h_prime)", "withdraw_legs", "ask_add(PM_ADD_ZONE_BREAKOUT)"]
code   = "PM_ZONE_BREAKOUT"
# unknown 은 쓰지 않는다 — 두 원자 모두 U 의미 hold(§6) → 이 행은 hold 로 유도됨

[[row]]
id     = "zone.reject.take_profit"
state  = ["Touched"]
event  = "bar.M15"
when   = "m15_close_lt_band_lo_less_buffer AND machine_started AND band_strength_ge_tp_min AND close_gt_avg"
next   = "TakeProfitPending"
do     = ["sell.discretionary(TAKE_PROFIT)"]   # revise.weaken 은 compose 가 이 전이에서 유도
code   = "PM_TP_ZONE_REJECT"
```

필드 규칙:
- `state`: 그 기계 enum 값(여러 개 허용). `event`: 사건 종류(TF 포함).
- `when`: 가드 언어 식의 **불 부분집합** — 원자 = 술어 이름(§6)만, 연결 = `NOT`·`AND`·`OR`·괄호, 리터럴은 기본 행의 `TRUE` 하나. 비교(`>`…)·수치 리터럴은 행에 쓰지 않는다: 비교는 **술어 정의**(술어 목록, §5-0)에 한 번만 있고, 수치는 매개변수 표(§2)에만 있다 — 그래야 같은 비교가 행마다 다시 쓰이지 않고, 문턱을 바꿔도 행이 바뀌지 않는다. 컴파일 때 모르는 이름·불 아닌 원자·비교는 로드 거부(§5-0).
- `next`: 다음 상태(없으면 그대로).
- `do`: 행동 어휘(§7)만. 수준값(`h_prime`·`m15_swing_low_since_fill`…)은 **이름 붙은 수준 함수**(§7-2)만 — 행 안에 계산식 금지.
- `code`: 사유 코드(84 레지스트리에 있어야 로드됨).
- `unknown`: 행의 원자들 각각의 'U 의미'(§6 의 열)에서 **유도**한다 — 손으로 고르지 않음. 유도 결과가 `hold` 면 그 행이 U 일 때 결정 중단(`UNJUDGED:<행>` + 원인 원자들), `skip` 이면 이 행은 U 를 F 로 보고 다음 행으로(그 원자가 'F-정의'일 때만, 로드 때 검사).
- 표마다 **마지막 행 = 기본 행**(`when = "TRUE"`, 상태 유지, 기록 없음). 기본 행은 **위의 모든 행이 F(또는 skip 의 U)일 때만** 닿는다 — `hold` 인 U 가 하나라도 위에 있으면 결과는 `UNJUDGED` 이고 기본 행이 아니다. 그래서 전체성은 "모든 (상태, 사건)이 T 행 하나 **또는** UNJUDGED 로 끝난다"이다(§9-1).
- `revise.*`(시나리오 개정)는 `zone`·`invalid` 의 행이 직접 내지 않는다 — 그 행은 결과(`zone.broken`·`zone.rejected_acted`)만 내고, `compose` 가 그 결과에서 개정 행동을 유도해 `scenario` 기계 하나만 시나리오를 쓴다(쓰는 자 하나). `invalid` 의 대기형 철회는 지금(태그) 개정을 하지 않는다 — 기록 세부에 지지 개정 원인 `SCENARIO_NEXT_SUPPORT`(pm::NEXT_SUPPORT_LINK)만 남기며, 이것은 효과기의 세부다(S4d).
- 수치 기록은 `emit(<숫자 이름>)`(예: 발화의 `close_location_ppm`, 존의 `zone_lo` …) — `record(code)` 는 코드 전용. `record` 는 그 개체의 기계 메모리에 코드와 첫 시각을 남기고(`*_taken` 류 상태 술어가 읽음), 그 밖의 행선지(테이프 링크·no-trade·사이드카)는 **84 레지스트리의 코드 kind** 가 정한다(리드 10-14). 새로 테이프에 쓰게 되는 기록은 재생 비교의 '기록만 늘어남' 범주다(STAGE-BOUNDARIES §7).

## 5. 해석기 API (새 crate `stock-judge` — 리드 승인 10-14: 의존은 한 방향 stock-host → stock-judge, judge 는 stock-domain·stock-strategy(가드 언어)·stock-position 만, host·stream 금지)

### 5-0. 컴파일 — 가드 언어 하나를 그대로 (태그 96f3731d4 `stock-strategy::eval` 실측)

지금 모양:
- `Program::compile(expression, &EvalContext)` = 파싱(`parser::parse`, 닫힌 문법) → 이름 결합(`bind::bind_names` — 이름마다 `registry::inputs::bind_entry` 로 **패키지가 선언한 능력**에 결합, 아니면 `UNDECLARED_INPUT`) → 타입 추론(`bind::infer`). 렉서·파서·결합·평가 모듈은 모두 `pub(super)` — 밖에서 문법만 빌려 쓸 수 없다.
- 식별자 = `[A-Za-z_][A-Za-z0-9_]*` — 숫자 앞이 아닌 `.` 은 `UNEXPECTED_CHARACTER`. 그래서 `when` 에 `pkg.rvol_min` 같은 점 이름은 못 쓴다(§4 예시를 점 없는 이름으로 고침; 매개변수의 범위는 이름이 아니라 §2-2 조회 사슬이 정한다).
- `Program::evaluate(&EvalInput)` = 개체 하나, 이름 슬롯 `BTreeMap<String, InputSlot>` → `Verdict`(U 면 입력별 `UndecidableReason{input, quality_or_missing}`, 이름순). 단락 평가 없음, 비교는 `Fixed::normalize_to` 로 척도 맞춤.

바꾸는 것(stock-strategy 두 군데 — 새 언어도, 두 번째 평가기도 만들지 않으려고):
1. **결합 이음새**: `Program::compile_with(expression, &impl Binder)` 공개. 지금 `compile(expression, ctx)` 는 `compile_with(expression, &CapabilityBinder(ctx))` 한 줄이 된다(거부 종류·순서 그대로 — 지금 eval 시험이 그대로 통과해야 함). 판단 층은 `CatalogBinder`(술어·특징·매개변수·상태 값 이름표)를 준다. `bindings()` 의 원소 타입은 결합기가 정한다(패키지 = `CapabilityId`, 표 = `AtomKey`).
2. **평가기 하나, 폭 둘**: `evaluate.rs` 의 나무 걷기·Kleene 접기(`connect`)·비교를 `Lane` 특성 위로 일반화 — **스칼라 폭**(지금 `Truth` + 이유 맵, 패키지 가드가 쓰는 그대로)과 **열 폭**(개체 수 길이의 T/F 비트열, 수치 열 `Vec<Option<Fixed>>`, U 칸 원인의 희소 맵). Kleene 진리표·비교는 한 곳에만 있고, 지금의 진리표 시험을 두 폭에 같이 건다(같은 식·같은 값 → 두 폭이 같은 답 — 계약 시험).

표가 쓰는 두 층:
- **술어 정의**(술어 목록 한 항목 = 이름 · 정의식 · U 의미 · 원인 코드 · 소유(8f/de) · TF·warmup) — 정의식은 가드 언어 전체(비교 포함)이고, 이름은 특징(수치)·매개변수(수치, §2-2 조회)·상태 값에 결합한다. 예 `m15_close_gt_band_hi := m15_close > band_hi` · `rvol_session_ge_min := rvol_session >= rvol_min` · `band_strength_ge_tp_min := band_strength >= tp_min_strength`. 원자 행렬의 한 열 = 술어 하나를 열 폭으로 평가한 결과. 비교는 이 한 곳에만 있다.
  - 상태 술어(§6-3, de 소유) 중 정의식으로 쓰기 어색한 것(`legs_done`·`deadline_armed`…)은 기계 메모리에서 직접 채우는 열 — 이름·U 의미·원인 코드는 같은 목록에 등록(목록 밖 열은 없다).
- **행 조건**(`when`) — 불 부분집합: `CatalogBinder` 가 행 문맥에서는 **술어 이름만** 결합하고(특징·매개변수 이름은 `UNDECLARED_INPUT`), 컴파일된 프로그램에 비교·리터럴(`TRUE` 제외)이 있으면 `ROW_NOT_BOOLEAN`. 그래서 행 평가는 비트 연산뿐이다.

로드 거부(한 표라도 거부면 그 표 판 전체를 거부 — 부분 로드 없음, 이전 판으로 돌지도 않음: 배포 게이트가 막는다):

| 코드 | 언제 |
|---|---|
| `UNSUPPORTED` · `TYPE_MISMATCH` | 가드 언어 그대로 |
| `UNDECLARED_INPUT` | 행 이름이 술어 목록에 없음 / 정의식 이름이 특징·매개변수·상태 목록에 없음 |
| `ROW_NOT_BOOLEAN` | 행에 비교·리터럴 |
| `NAME_COLLISION` | 한 이름이 두 목록(술어·특징·매개변수·상태)에 — 이름공간은 하나 |
| `PARAM_UNDECLARED` · `PARAM_AMBIGUOUS` | 정의식의 매개변수가 표 `params` 에 없음 · §2-2 같은 깊이 겹침 |
| `CODE_UNREGISTERED` | §8 |
| `PROPERTY_<n>` | §9 성질 위반 |

```rust
/// 컴파일된 표 하나 (로드 때 한 번).
pub struct Table<M: Machine> { rows: Vec<Row<M>>, hash: TableHash, params: ParamSchema }

pub trait Machine {
    type State: Copy + Ord;          // 기계 enum
    type Memory;                     // 상태에 딸린 값(띠·결정 보존 값 등) — 사이드카에 직렬화
    const ID: &'static str;
}

/// 한 개체의 한 틱 입력: 상태, 사건, 축 좌표, 술어 열(행렬의 한 행).
pub struct Subject<'a, M: Machine> {
    pub id: &'a str,
    pub state: M::State,
    pub memory: &'a M::Memory,
    pub event: EventKind,
    pub axes: AxisPoint,             // playbook·timing·market·session·account·package
}

/// 결정 하나 — 설명 포함.
pub struct Decision<M: Machine> {
    pub row: RowId,                  // 고른 행(기본 행 포함)
    pub next: M::State,
    pub actions: Vec<Action>,
    pub code: ReasonCode,
    pub truth: Explanation,          // 아래
    pub table: TableHash,
}

/// 설명 — 데스크·측정이 "왜 이 행·왜 이 문턱"을 그대로 읽는다.
pub struct Explanation {
    /// 고른 행(UNJUDGED 면 막은 hold 행)의 원자별 T/F/U, U 면 원인 코드.
    pub atoms: Vec<(AtomKey, Kleene, Option<CauseCode>)>,
    /// 그 원자들의 정의식이 읽은 매개변수: 이름 · 값 · **값을 준 좌표**
    /// (예 rvol_min = 1.5 ← (package S04@1.2.0) / buffer_bps = 30 ← (market KR)) — 리드 10-14 ①.
    pub params: Vec<(ParamName, Fixed, Coordinate)>,
}

/// 규칙 행렬: 같은 기계의 개체 묶음을 한 번에.
pub fn decide_batch<M: Machine>(
    table: &Table<M>,
    subjects: &[Subject<'_, M>],
    atoms: &AtomMatrix,              // [개체 × 원자] Kleene 비트열(T, F) — §5-1
) -> Vec<Decision<M>>;
```

### 5-1. 규칙 행렬(평가)
- **원자 행렬** `A[개체, 원자] ∈ {T, F, U}` 를 두 비트열(T 집합, F 집합; U = 둘 다 아님)로 보관, 원자마다 개체 수 길이의 비트열. **열 키 = (술어, 매개변수 참조)** — 원자 이름은 개체와 무관하고 값만 개체별(매개변수가 패키지·플레이북·시장 축이라, `rvol_session_ge_min`(정의 `rvol_session >= rvol_min`) 은 패키지마다 다른 문턱이어도 한 열; 두 패키지가 한 열을 우연히 공유해 문턱이 섞이는 일 없게 매개변수 참조가 키에 들어간다).
- 각 행의 `when` 은 원자 위의 식 → **열 단위로** Kleene 연산: `AND: T = Ta & Tb, F = Fa | Fb` · `OR: T = Ta | Tb, F = Fa & Fb` · `NOT: T ↔ F`. 한 행 = 개체 수만큼의 결과를 한 번에(종목 수천 × 행 수십 → 비트 연산 수백).
- 개체마다 **위에서부터 첫 T 행**을 고른다. 그보다 위 행이 U 이고 그 행이 `unknown = hold` 면 그 개체는 `UNJUDGED`(원인 = U 원자 목록) — 아래 행으로 새지 않는다(지금 흩어진 "조용히 미발화" 결함 계열 차단). 보호 행은 표 맨 위라 다른 행의 U 에 막히지 않는다.
- 원자 값 출처: (a) 특징 층(8f)이 개체×특징을 텐서로 공급 — 시장 특징 술어, (b) 판단 층이 기계 상태·메모리에서 계산 — 내부 상태 술어, (c) 매개변수와의 비교는 원자 계산 때(개체별 축 좌표로 매개변수 조회).
- 결정성: 같은 입력(원자 행렬·상태·표 해시) = 같은 행.
- **기록(리드 10-14 ②)**: 개체마다 남기는 것은 `Explanation` 하나(고른 행 — UNJUDGED 면 막은 hold 행 — 의 원자·원인·매개변수 출처)뿐이다. 전체 원자 행렬은 **해시만**(열 순서 = `AtomKey` 순, 개체 순서 = id 순, 칸 = T/F/U + U 원인 코드). 재생은 같은 lake 에서 행렬을 다시 계산해 해시를 대조하고, 어긋나면 그 틱의 행렬 전체를 그때만 덤프한다(진단용, scratch). 결정 지문 = 표 해시 + 매개변수 표 해시 + 행렬 해시.

### 5-2. reducer 와의 결합
- `pm`·`zone`·`invalid`·`exit`·`extended` 기계의 결정 → `compose`(§3) → 행동 목록 → **효과기(effector) 하나**가 reducer 사건(`StopUpdateRequested`·`PyramidRequested`·`ExitRequested`·`AddRequested`·`RungDiscarded`…)·테이프 링크·사이드카·no-trade 행으로 바꾼다. 지금 manage 의 `emit_raise`/`emit_exit`/`emit_add`/`zone_record`/`hold_with` 등 흩어진 방출이 효과기 하나로 모인다.
- **`TablePolicy` 는 두지 않는다**(10-14 정정). 판단 층이 매도·상향·불타기를 정하고, 효과기가 이미 있는 명시 사건으로 보낸다: 상향 = `StopUpdateRequested`(raise-only 는 reducer 가 검사), 매도 = `ExitRequested{reason}`(보호 = Protective), 불타기 = `PyramidRequested`, 다리 = `AddRequested`, D3 = `LadderRevised`(새 사건, 부록 D). reducer 는 기계 부분만 남는다(체결·주문·시계·킬·mark 의 보호 시한 무장·불변식). 그래서 `StrategyPolicy` 는 지운다. `PositionPolicy` 구현은 `HoldPolicy` 하나가 남으므로 `reduce_position` 의 policy 인자를 없애는 정리를 같은 작업에서 한다(호출 3곳; b6 소유). 정정: 지금 ③ 보호 매도는 reducer 기계 부분이 아니라 격자(`StrategyPolicy` ③ `protective.rs:23`)가 낸다. 기계 부분은 이탈 때 보호 시한만 무장한다(`MarketData` reducer.rs:726). 그래서 ③ 은 판단 층 `exit.stop_breach`(부록 C x3) 행으로 옮겨 가고, 시한 무장은 reducer 에 남는다. `golden_policies`·`golden_forecast_pyramid` 의 격자 사례(V4·불타기)는 `pm` 표 시험으로 같은 기대값을 옮긴다(K3 로 사라진 V1–V3 단의 사례는 제외 — 기능 제거와 함께).

## 6. 술어 목록(초안 — 8f 와 이름 확정)

표기: `이름 — 정의 · 입력(TF·창) · 출처(F=특징 층 8f / S=판단 층 상태) · 모름의 원인`.

**U 의미(원자마다 하나, 행의 `unknown` 은 이것에서 유도)** — 지금 코드가 이미 고른 쪽을 그대로 옮긴다(reducer 선례: HEALTHY 만 판단, 아니면 조용히 + 보호는 시한 무장):
- `hold` — 모르면 그 기계의 판단을 멈추고 `UNJUDGED`(원인 원자)를 남긴다. 예: `setup_fire`·`setup_arm`(지금 `Wait(DataNotReady)`), `truth_fresh`·`quote_fresh`(지금 보류), `m15_close_*`(존 판정).
- `skip` — 정의상 F(없으면 그 일은 일어나지 않은 것). 예: `in_starter_band` 에 종가 없음 → 스타터 아님(D9), `ext_low_lt_stop_less_buffer` 에 그 세션 체결 없음 → 이탈 아님(NXT_NOT_COLLECTED·EXT_NO_PRINTS_YET 은 기록하지 않음), `band_strength_ge` 에 강도 없음 → 약한 띠, `band_present` 에 CONFLUENCE 없음 → 존 기계 쉼(PM 트레일은 다른 기계라 막히지 않음).
- `skip+note` — F 로 보되 원인을 사이드카에 남김(A11 `unjudged` 맵). 예: `m5_reclaim_band`(M1 레인 없음 → `ZONE_RETEST:M1_LANE_EMPTY`), `mom_day_low` 수준값 없음, 돌파 봉 미보유.
- 보호 원자(`price_le_stop`)는 U 가 없다: 데이터가 판단 불가면 별도 보호 행(`price_le_stop_raw ∧ ¬mark_actionable` → `arm_deadline` + `hold(DATA_NOT_ACTIONABLE)`)이 받는다 — 지금 `mark_step` 그대로.

### 6-1. 가격·구조(F)
- `price_le_stop` — mark ≤ 현재 손절선 · mark·stop · F+S · 시세 품질
- `m15_close_gt_band_hi` / `m15_close_lt_band_lo_less_buffer` — 최신 확정 M15 종가 vs 띠(버퍼 = 매개변수 `buffer_bps`, 패키지 축) · M15 · F · M15 레인 없음
- `m15_high_ge_band_lo` — 감시 뒤 터치 · M15 고가(또는 mark) · F
- `m5_reclaim_band` — 넘은 띠의 M5 되찾기(confirm::reclaim) · M5(M1 롤업) · F · `M1_LANE_EMPTY`
- `close_window_print_lt_x_less_buffer` — X 종가 확인 이탈: D1 봉이 아니라 **종가 판정 창의 체결가**(KR 동시호가 창 최신 체결 / US 마감 5분 전) · 체결 · F (8f 이름, 10-14)
- `breakout_failed` — 실패 돌파: 돌파 봉 저가 밑에서 거래된 뒤 M15 종가 < pivot × (1 − b)(커널 `stock_data::confirm::failed_breakout` == Confirmed) · M15 · F(돌파 봉 저가·끝 시각은 S 의 고정값 `breakout_bar`)
- `pullback_high_broken` · `new_high_close` · `brk_pb_reclaim` — 변형 불타기 트리거 · F
- `ext_low_lt_stop_less_buffer` — 연장 세션 누적 저가 < stop − 0.3 ATR · 세션 분봉 · F
- `rvol_session_ge_min` — 세션 RVOL ≥ pkg 최소 · SESSION.ACTIVITY · F
- `band_strength_ge(x)` · `band_present` — CONFLUENCE res1 · F
- `close_gt_avg` — 종가 > 평단 · F+S
- `mfe_r_ge(x)` — 체결 뒤 최고가(hw) 기준 MFE(R) · F·닻 — PM 본절·전환 · `mark_r_ge(x)` — **mark 기준** R(불타기 `at_or_above`·giveback) · F·닻 (8f 10-14: 뜻이 달라 두 술어)

### 6-2. 데이터·시장 상태(F)
- `truth_fresh` · `quote_fresh` · `quote_healthy` · `market_fresh(15m)` · `vi_active` · `vi_recent(60s)` · `halted` · `lower_limit_locked` · `upper_limit_known` · `designation_hard_gate`

### 6-3. 내부 상태(S)
- `legs_done` · `machine_started` · `band_touched` · `band_broken` · `retested` · `deadline_armed` · `deadline_passed` · `sell_working` · `exit_working` · `unknown_buy` · `kill_engaged` · `draining` · `x_exit_decided` · `take_profit_pending` · `adds_taken_lt_max` · `first_session_over` · `refused_today` · `started` · `held_for(truth|quote)` · `hold_age_lt(30s)` · `supersede_by_trigger`(같은 종목 트리거 있음)

### 6-4. 능력(축 매개변수에서 — §2-1)
- `account_orders_session` · `window_open` · `session_is_extended` · `market_has_vi` · `nxt_limit_only`

### 6-5. 진입(F+S, 플레이북 축 매개변수로 규칙 선택)
- `setup_arm` · `setup_fire` · `setup_hold` · `setup_x_broken` · `mom_fire` · `chase_ok`(앵커 = E 또는 BRK-PB 터치선 — 축 매개변수) · `in_starter_band` · `score_ge_threshold` · `coverage_low`

### 6-6. 기능 보존 대응표에서 새로 나온 술어(8f·de 이름 확정 대상)
표기는 위와 같다. 대응표(§11) 의 행이 이 이름을 쓴다.
- 상태(de): `candidate_open_for_identity`(후보 원장 읽기 — 8f 10-14 로 de 쪽) · `score_known`(점수 칸에 아는 행 있음, P:3105 거절 — 8f 이름; `coverage_low` 는 기록만) · `bar_before_rebase`(봉이 lot 의 최신 자본 행동 이전, LIVE-12) · `pm_inputs_ready`(격자 입력: 상태·qty·손절·위험 > 0·실행 가능 품질 — hold) · `pb_risk_defined`(H 있음 ∧ 같은 척도 ∧ H < 평단) · `zone_init_ready`(X·H 있음) · `x_judged_today` · `x_confirmed`(X 이탈 종가 연속 ≥ confirm_bars) · `backoff_active` · `legs_live`(Planned·Working·CancelPending) · `legs_waiting`(Planned·Working) — M6 · `adds_taken_since_pending` · `close_gt_support_band_lo`
- 특징(8f): `close_unexplained_by_basis`(LIVE-12 3b, 체결가가 lot 기준으로 설명 안 됨) · `forecast_lean_exit`·`forecast_lean_add`·`forecast_axes_ge`(청산 예보, skip) · `ext_low_present`(skip) · `detection_live`(발견) · `adverse_disclosure`(악재 공시 — disclosure.rs 를 읽은 뒤 정의, 대응표 §N)
- 능력·계좌 축: `in_close_judgement_span`(KR 동시호가 매칭 창 ∨ 종가 VI 2분, US 마감 5분 전) · `kill_scoped`(계좌 킬 ∨ `STRATEGY:`·`INSTRUMENT:` 범위) · `exits_first`(앞 커밋 거절 → 청산·취소만) · `paper_new_risk_ready`

## 7. 행동 어휘

### 7-1. 동사(효과기가 아는 것만)
`raise_stop(level)` · `sell.protective(session)` · `sell.discretionary(reason)` · `ask_add(trigger)` · `withdraw_legs(cause)` · `discard_rung(cause)` · `rearm_rung` · `arm_deadline` · `hold(reason)` · `record(code)` · `revise.strengthen|weaken|support(depth)|close(reason)` · `release_trigger(marker)` · `refuse(gate, reason)` · `grant|deny(capital)` · `freeze(name)`(값 고정: 돌파 봉·PB-MOM 하루 저점·결정 보존 X 이탈) · `escalate(code)`

### 7-2. 수준 함수(이름 붙은 Rust 함수, 표는 이름만)
`h_prime(band)` = max(X, ⌊band_lo × (1−b)⌋) − 쿠션 · `m15_swing_low_since_fill` · `m3_swing_low_since_fill` · `breakeven(avg, cost_bps)` · `d1_ema(n)` · `mom_day_low` · `band_lo_less_buffer` · `brk_pb_touch_line` = E + ⌊ATR/2⌋ · `chase_limit(anchor, cap)` · `marketable_sell_limit(market, session)`(US −30 bp, NXT −30 bp).

## 8. 사유 코드(84 레지스트리와)
- 이름 규칙 = `<기계>_<사건>[_<세부>]`(지금 쓰는 PM_ZONE_*, PM_TP_ZONE_REJECT 등은 그대로 유지 — 테이프·측정 호환). 표 로드 때 모든 `code`·`hold` 이유·`record` 코드가 레지스트리에 있어야 함(없으면 로드 거부). 84 레지스트리 필드: 코드 · 한국어 설명 · 심각도 · 소유 기계/단계 · 측정 묶음.
- `UNJUDGED:<row>` 는 레지스트리의 한 코드 + 원인 술어 목록(데스크는 원인 술어를 그대로 보여 줌).

## 9. 표 성질 시험(로드·빌드 때 기계적으로)
1. 전체성: 기계의 모든 (상태, 사건)이 T 인 행 하나 **또는** `UNJUDGED` 로 끝난다(모든 원자 조합에 대해 — 원자가 수십 개라 조합 전수 대신 행 조건의 SAT 검사로: 어떤 (상태, 사건)에서도 '어느 행도 T 가 아니고 hold U 도 없음'이 기본 행 외에는 불가능함을 확인).
2. 보호 우위: 어떤 상태든 `price_le_stop ∧ ¬exit_working` 이면 보호 매도 행이 이긴다(킬·VI·가격띠·UNKNOWN 이 막지 않음 — 지금 게이트 표 :139-157 계약).
3. raise-only: `raise_stop` 수준 함수는 현재 손절 이하를 내지 않거나, 내면 효과기가 버린다(reducer 불변식과 이중).
4. 결정성: 같은 원자 행렬 → 같은 행(무작위·시각 의존 원자 없음).
5. `skip` 유도는 그 원자가 목록에서 'F-정의'(없음 = 그 일이 일어나지 않음, §6 U 의미)로 등록된 경우에만 된다.
   - **보호 행(리드 10-14 결정)**: 보호 청산 트리거 원자(`breakout_failed`·`adverse_disclosure`·`ext_low_lt_stop_less_buffer`)가 U 이면 그 행은 **skip+note** 다. 발화하지 않고 원인을 기록한다(지금 코드가 '원천 모름 = 발화 안 함'인 것과 같다).
   - 이 원자들은 목록 항목에 근거 칸(`protective_skip_basis`)이 있어야 한다. 예: `adverse_disclosure` — STRATEGY §7-1 ⑤ "assessment 없음 = 절대 발동 안 함" · `breakout_failed` — 돌파 봉 미보유면 판정 없음(`BREAKOUT_BAR` 미판정 표시) · `ext_low_lt_stop_less_buffer` — 그 세션 체결 없음 = 이탈 없음. 근거 칸 없는 skip 원자가 보호 행에 있으면 로드 거부한다.
   - ③ 손절선 이탈의 U(체결가 실행 불가)는 skip 이 아니다. 별도 보호 행(`price_le_stop_raw ∧ ¬mark_actionable` → `arm_deadline`)이 받고, reducer 의 보호 시한(이탈 때 무장 → 시계 대체 매도)이 안전선으로 남는다.
6. 모든 이름(술어·매개변수·수준 함수·코드) 이 레지스트리에 존재.
7. 축 매개변수 완전성: 배포 세트의 모든 (패키지 × 플레이북 × 시장 × 세션 × 계좌) 좌표에 필요한 매개변수가 해석된다.
8. 행 도달성: 위 행이 항상 가리는 행(도달 불가) 경고.
9. **보호 행 독립**(리드 10-14): 어떤 보호 행의 U 도 다른 보호 행의 결정에 영향을 주지 않는다. 보호 행 쌍마다, 한쪽 원자를 T/F/U 로 바꿔도 다른 쪽의 결과(T/F, 고른 행동)가 변하지 않음을 기계적으로 확인한다.

## 10. 결정 → 행 대응(오늘 결정한 동작이 어디로 가나)

| 결정 | 기계·행 |
|---|---|
| D1 터치 뒤 거부 | `zone`: Watching —터치→ Touched 행, 거부 행은 `state = Touched` 만 |
| D2 시작 조건(다리 다 참 ∨ 돌파) | `machine_started` 원자, 시작 전 거부 = `record(ZONE_REJECT_BEFORE_START)` 행 |
| A3 강한 거부 익절 재시도 | `zone`: TakeProfitPending 상태 + 매 틱 `close_gt_avg` 행(아니면 Idle 로) |
| A2 같은 봉 상향 + 불타기 | `compose`: 상향(max) 뒤 불타기(at_most_one) 같은 틱 |
| A5 존 사건 기록·개정 사슬 | 모든 존 행이 `record`, 돌파/작동 거부 = `revise.strengthen/weaken`(효과기가 SCENARIO_REVISION 링크) |
| A6 감시 중에도 재시험 | `zone`: Broken(¬retested) 행이 Watching 과 독립(별도 하위 기계 `zone.support`) |
| D3·D4·D6·D8·D9·A10·A11 | D3 개정 뒤 새 E·다리 = `revise.support` + `ladder` 행 / D4 불타기 기준선 = 수준 함수 매개변수(플레이북 축) / D6 모의 시간외 = `extended`: `account_orders_session` 거짓 → 개장 첫 가격 재판정 행 / D8 = `chase_ok` 앵커 매개변수 / D9 = `in_starter_band` / A10 = `freeze(mom_day_low)` + `pm` MomAfterClose 행 / A11 = `UNJUDGED` 원인 `M1_LANE_EMPTY` |
| A7 한 중재·한 종목 한 요청 | `arbitration`: 요청 행렬 순서 = (등급, 점수, 진입 키), `supersede_by_trigger` 원자로 스타터 제외 |
| A8 호가 보류 | `gate`: Held(quote) 상태, `hold_age_lt(30s)` 행 |
| A9 커널 기록 | `entry` 행의 `record` 가 원자 설명(`truth`) 그대로 — 별도 코드 불필요 |
| S7-7 BRK→BRK_PB 거절 → 지지 개정 1회 → 닫기 | `scenario`: Refused 상태 행 2개 |
| NXT ⑦ | `extended` 기계 × 세션 축(NXT 창·지정가만은 매개변수) |
| US 사다리 | 패키지 축 매개변수(사다리 프로필 시장 목록) — 표 변경 없음 |
| PM_RULE .5 | 표 해시가 대신함(손 번호 폐지) |

## 11. 기능 보존 대응표 (정민님 08:0x "기능을 잃지 않게", 리드 제안서 §4-1)

기준 = 태그 `pre-restructure-20261014` = `96f3731d4`(통합 머리). 지금 있는 **모든** 손 전이 함수·분기를 한 줄씩:

| 지금 위치(file:fn — 분기) | 동작(조건 → 결과 · 코드) | 표·행 id | 처리 | 삭제 줄(구현 때) |
|---|---|---|---|---|

- 처리 = `행` (표의 그 행이 같은 동작을 낸다) · `유지`(기계적 원장·효과기·경계 — 판단이 아님, 이유 적음) · `의도적 제거`(근거 = 오늘 결정 번호, 별도 절에 모음).
- **대응 행이 없는 옛 코드는 지우지 않는다.** 구현 때 한 줄씩 행이 생긴 것부터 지우고, 남는 줄은 대응표에 '미대응'으로 남아 다음 단위가 된다.
- 계약·불변식 시험(reducer golden, 보호 우위, 중복 방지, 부분체결, UNKNOWN 복구, 회계)은 그대로 새 구조에 건다. 구현 세부 시험(사이드카 필드명·내부 함수)만 새 형식으로 고쳐 쓴다 — 기대값 낮추기 금지.
- 채우는 재료 = 전수 조사 `judgment-inventory.md`(태그 트리 읽기 전용). 아래에 영역별로 채운다.
- **옛 사이드카 필드 → 새 상태** 표도 여기에(리드 10-14): `ManageMemory` 의 모든 필드(예 `zone.{rev,cushion,watch,broken,retested,pending_add,touched,take_profit,noted,revision_link}` → `zone` 상태·메모리, `invalid.held` → `invalid` 조건 집합, `breakout` → 고정값 `breakout_bar`, `x_exit` → `exit` XBroken, `mom_day_low`·`unjudged` → 고정값·원인 맵, `stage`·`ladder_add_pivot_ns`·`high_water`·`below_streak` → `pm`(V4) 메모리 …)를 한 줄씩, 변환 함수 이름과 함께. 변환은 결정적이고 되돌릴 수 있어야 한다(옛 바이트 보관).

**본문 = `docs/research/2026-10-14-judgment-preservation-map.md`**(이 절의 표가 길어 별도 문서로 뺐다. 규칙은 이 절이 소유한다). 요약:
- 영역 A–H 294줄(스크립트로 센 값, K3 반영): 주 처리 `행` 210 · 유지:원장 32 · 유지:계산 10 · 매개변수 13 · 의도적 제거 12(K3 V1–V3 격자 단 11 + ⑥.6) · 기록 행 6 · 합침 6 · 범위 밖 3 · 의도 1 · 기록 추가 1.
- 조사한 범위 안에서 미대응 0. 조사하지 않은 파일(disclosure.rs·swing_ladder.rs·confirm·execution preflight·원장 함수·크기 함수)은 대응표 §N 에 미대응 후보로 적었다. 그 단위를 구현하기 전에 읽고 줄을 더한다.
- 관문 사슬 하나(대응표 §I): 같은 관문 집합의 일곱 순서를 한 순서 20행으로 합친다. 적용 등급(P·D·R·S·A·E)만 다르다. 합침 M1–M17 과 매개변수(사건·행동 등급)의 이유를 줄마다 적었다. 모든 관문이 AND 이므로 보류/통과는 같고, 동시에 막힐 때 남는 코드만 다르다.
- 의도된 변경(대응표 §J): I1 ③ > 존 익절 · I2 실패 돌파 > ⑥ 익절 · I3 실패 돌파 보호 사슬 하나(셋 다 리드 10-14 동의) · **I4 CA 대기를 일하는 매도 확인 앞으로(리드 확인 요청)**. 의도적 제거는 하나다: ⑥.6 재시나리오 단(절대 발화하지 않는 NOT_READY 상수뿐, 리드 확인).
- 결정(대응표 §K, 리드 10-14):
  - K1 해소: 등급 단계는 승인된 상대 분배다(§19 ④ 10-13 17:0x). 그대로 옮긴다.
  - K2 승인: 정수 50 bp.
  - **K3 승인(리드 10-14)**: S04_SWING_BREAKOUT 1.0.0–1.3.0 퇴역(새 실행 적재 거부만), V1–V3 격자 전용 단은 의도적 제거. 옛 기록 읽기 경로는 패키지 적재를 요구하지 않는다(문자열만 읽음). live 활성 판(revision 2)에도 퇴역 판이 없다. 대응표 §K 에 구현 규칙(퇴역 목록 = 코드 상수, `PACKAGE_RETIRED` 거절, 디렉터리 유지)을 적었다.
  - I4 동의 + 계약 시험 불변식(보호 결정 lot = 다음 틱까지 보호 매도 일함 ∨ CA 대기 + 원인).
  - ⑥.6 은 지운다 → `scenario` 보유 중 개정 행(D3).
  - `judge_view` = runtime.sqlite 세대 26 의 표(세대 올리기 함정 그대로).
- 사이드카 변환(대응표 §L): (1) 기계 메모리 → 판단 층, (2) 효과기·보호 사슬 상태, (3) 원장 그대로. 변환 = `stock_judge::migrate::from_manage_memory`/`to_manage_memory`, 옛 바이트 보관. 열린 Shadow lot 4개는 V4 판이라 실제로 거치는 변환은 `pm`(V4)·`exit`·`ladder`.

## 12. 이행(중간 빌드 없음, 마지막 한 번)
1. 경계 고정(이 문서 + 8f 특징·술어 레지스트리 + 84 사유 코드 레지스트리 + 리드 단계 경계 타입).
2. `stock-judge` crate: 표 컴파일러(가드 언어 재사용)·원자 행렬·`decide_batch`·성질 시험(§9).
3. 표 작성: `entry`(지금 표 그대로 이식) → `zone` → `pm` → `invalid` → `exit` → `extended` → `ladder` → `gate` → `arbitration` → `scenario` → `candidate`.
4. 효과기 하나 + `TablePolicy`; manage/plan/scan/runner 의 해당 손 전이 삭제(§11), runner 는 스케줄러(사건 → 기계 → 효과기)로 얇게.
5. 사이드카: 기계별 상태·메모리 + 고정값 맵으로 단순화(지금의 `ZoneMemory`·`InvalidMemory`·`BreakoutMark`·`mom_day_low`·`unjudged`·`x_exit` 등을 대체). **열린 lot 이 있다**(리드 10-14 확인, live runtime.sqlite 읽기 전용: KR-SHADOW-1 open_positions 4 · position_state 8 — 예 000815 S04_SWING_RETEST@1.0.0 B2, 030000·011780·103140 S09@1.0.0 D3, 005830 S06@1.0.0 C1, 090430 S03S D2; 모의 보유 없음) → 설치 단계의 **결정적 1회 변환**(옛 사이드카 → 기계 상태)과, 리허설에서 live 사본으로 변환 검증(옛 lot 이 새 표에서 같은 관리 결정을 받는지 재생 비교에 포함). 이 lot 들은 **비플레이북(V4/V5 격자)** 판이라 `pm` 기계에 '플레이북 = 없음(V4 격자)' 축 값의 행들이 필요하다(①선제 손절·③.42 역신호·③.43 구조 트레일·③.5 본절·⑥.5 구조 불타기·사다리 2단계 — 지금 `StrategyPolicy` 격자 그대로).
6. 마지막: 빌드 → 게이트 → 재생 시험 → 설치.

### 12-1. S6 host 계약 — 표 머리말에 흩어진 것을 한 곳에 (S6 착수 전, 10-14)

**A. 사건 순서(host 가 지킨다).** 판단기에는 '같은 사건에 한 번 더' 규칙이 없다. 같은 입력을 두 번 판단해야 하는 곳은 host 가 명시된 순서로 두 번 부른다.

| # | 계약 | 표·근거 |
|---|---|---|
| 1 | 체결가 하나 = `ladder` 를 `mark_rearm` 으로 판단 → 그 효과 적용 → `mark` 로 판단 | ladder.toml 머리말(`rearm_legs` 가 `ladder_step` 안에서 손절 아래·관통 규칙보다 먼저) |
| 2 | `entry` 판단이 Arm(WATCH → ARMED)으로 끝나면 같은 입력으로 ARMED 에서 한 번 더 | entry.toml(`plan_decision` #4) |
| 3 | 피라미드 요청이 `gate` 의 g19w 에서 멈추거나 통과하면 `ladder` 를 `pyramid_armed` 로 판단(계획 회수 먼저) | gate.toml·ladder.toml(`withdraw_plan`) |
| 4 | `scenario` 는 그 틱 `compose` 의 개정(`zone_strengthen`·`zone_weaken`)을 사건으로 받고, 그 틱 compose 와 함께 정산한다(매도가 있으면 `ladder.revise` 를 뺀다) | scenario.toml |
| 5 | 스캔: `candidate`(만료 e1) 먼저 → 닫히지 않았으면 `entry` | candidate.toml(`classify`) |
| 6 | 발견: `candidate` i1/i2(M15 끝) → `scenario`(ScenarioReady 개정) → `candidate` c*(Observing 구성) | candidate.toml·scenario.toml(`scenarios` 순서) |
| 7 | 관리 틱: lot 의 기계들(`pm`·`zone.*`·`invalid`·`exit`·`extended`·`ladder`) → `compose` → 고른 매도·상향·불타기마다 `gate`(등급 P·D·R·S·A) → 효과기 | §3, gate.toml |
| 8 | 진입: `entry` Trigger → `gate`(E) → 크기 계산 → `arbitration`(계좌 한 번, 트리거·스타터 한 묶음) → 효과기(주문·lot 열기) | gate.toml·arbitration.toml |
| 9 | 주 트리거: `ladder` l12 → `gate`(A) → 효과기 → 나갔으면 `ladder` 를 `main_sent` 로 | ladder.toml |
| 10 | 효과기: 거절된 트리거 = no-trade 행 + 트리거 해제(그 행 코드, 행이 스스로 해제를 이름하면 그것 — 점수 거절의 `WATCH_BELOW_THRESHOLD`), 스타터 = `STARTER_REFUSED(<코드>)` 건너뜀 | gate.toml 머리말 |
| 11 | 효과기: 보류된 요청이 읽은 가격의 reducer 공급(보호 시한 무장) = 매칭 창 안 ∧ (실행 가능 품질 ∨ arms) | gate.toml 머리말(지금 `feed_price` 조건) |
| 12 | 거래소가 lot 자신의 진입 주문을 거절 → 그 후보의 `gate` 를 `entry_rejected` 로 | gate.toml(RefusedToday) |
| 13 | 러너 재시작 → `candidate` 를 `restart` 로 | candidate.toml r1 |
| 14 | 행동 없는 사슬 행(gate g0a–g0c 건너뜀·g0r 등록 의도·g20p/d/r 원장 대기, ladder l0–l5)은 결정 행 id 가 곧 결과다(효과기가 id 로 처리) | gate.toml·ladder.toml |

**B. 표 묶음 적재(부팅 때 한 번, 실패 = host 부팅 거부).** 카탈로그 + 표 15개 + `compose.toml` + 84 레지스트리(`stock_reasons::Registry` 가 `CodeCatalogue`) → 표마다 `Table::load` → `ComposeOrder::check_rows`(표 쪽: 매도·상향·불타기 행은 순서에 있다) + 순서 쪽(순서에 적힌 행은 적재된 표의 행이다) + `check_sets`(set 대상 기계·상태가 적재됐다). 표 해시 묶음(`TableHash` 의 정렬된 목록) = 결정 지문의 판단 층 몫(지금의 `PM_RULE` 대신).

**C. 사이드카 모양(`position_state.sidecar_json`).** 새 `ManageMemory` = `judge: JudgeMemory`(S5 `stock_judge::migrate`, 기계별 상태·인자·값·고정값·기록 코드) + 대응표 §L (2)·(3) 필드 그대로 + `legacy: Option<Value>`(설치 변환 때의 옛 문서, 되돌림용 — 만료 없음, 옛 바이트 보관). 효과기가 `freeze`·`record`·상태 이동을 reducer 사건과 같은 커밋에서 `judge` 에 쓴다. 설치 단계는 `from_manage_memory` 로 한 번 바꾸고, 리허설은 live 사본에서 왕복 일치(`to_manage_memory`)와 재생 결정 동등을 본다(10-14 live 점검: position_state 8행 전부 변환 가능).

**D. 입력 층(host 모듈 하나).** 기계 묶음마다 `MatrixInput` 을 만드는 함수: (lot·rung·계좌·달력·요청) → 판단 층 상태 열 + `FeatureLayer::subject_columns`(카탈로그 정의식이 읽는 값·8f 공급 술어만 요청) + 매개변수 열(축 좌표). de 공급 술어(정의식 없는 owner de)는 각각 Rust 식 **하나**에 대응하고, 단위 시험이 카탈로그의 그 목록 전부가 빌더에 있는지 확인한다. 수준 함수는 이름 하나에 `match` 한 갈래(`compose` 의 `RaiseContext::level`). 이 층과 적재기가 먼저 서고, 그다음에 manage·scan·discovery·plan 을 대응표 절 단위로 바꾼다(열린 lot 4개가 지나는 pm·exit·ladder·gate 먼저 → 진입·후보·시나리오·중재 → 존·무효화). `StrategyPolicy` 와 `reduce_position` 의 policy 인자는 마지막 격자 호출이 사라지는 커밋에서 지운다.

**재생 비교 기준(바이트 동일은 불가능 — 미리 밝힘)**: 새 구조는 테이프 링크의 정렬 키(효과기 하나가 커서를 다른 순서로 소비)·결정 지문(사실 목록·표 해시)·사이드카 바이트를 바꾼다. 그래서 태그 `96f3731d4` 와 새 구조를 같은 실거래일로 재생해 비교하는 단위는 **행 단위 결정**이다: 같은 입력 시각에 같은 개체에 대해 같은 주문(방향·수량·지정가·세션)·같은 손절선·같은 불타기·같은 청산·같은 보류/거절 이유. 차이는 전부 오늘 결정(D1–D10·A1–A11·S7-7·NXT·US 사다리·한 종목 한 요청)으로 설명돼야 하고, 설명되지 않는 차이 = 회귀. 정렬 키 재번호는 문서화된 대응(옛 키 → 새 키)으로 비교에서 뺀다. 새 구조끼리의 재실행은 바이트 동일(결정성).

## 13. 8f·84·리드와 맞출 것
- 8f: 술어(§6-1·6-2·6-5) 이름·정의·TF·warmup·모름 원인 코드, 수준 함수(§7-2) 중 특징 층에 둘 것(스윙 저점·EMA·ATR·띠)과 판단 층에 둘 것(h_prime 등 상태 의존)의 경계, 원자 행렬 공급 형식(개체 × 특징 열, as-of).
- 84: 사유 코드 레지스트리 형식(§8), `UNJUDGED` 표기, 데스크가 표·현재 상태·설명(원자 T/F/U)을 그리는 계약.
- 리드: 단계 경계 타입(후보→시나리오→진입→포지션→청산), crate 배치(`stock-judge`), 설치 시점 열린 lot·사이드카 변환 여부.

## 14. 데스크 표시 계약 (84 데스크 명세 #gaps G1·G13 의 판단 층 몫, 리드 10-14)

### 14-1. G1 — 문장 조립 금지, `{code, args, detail}` 필드
- 판단 층이 내는 모든 설명(결정·보류·거절·NOT_READY·UNJUDGED·기록)은 **문장이 아니라 필드**다: `code`(84 레지스트리 키 = (소유 기계, 코드)), `args`(타입 있는 값 지도: 원자 T/F/U, 매개변수 값·출처 좌표, 수준값, 능력 id, 패키지 id), `detail`(로그용 자유 문장 — 데스크는 쓰지 않는다).
- 원천은 `Decision{row, code, truth}` 그대로다. `args` = `Explanation.atoms` + `Explanation.params` + 행의 `emit(...)` 값. 사람이 읽는 문장은 84 레지스트리의 코드별 템플릿이 `code + args` 로 데스크에서 만든다. 판단 층은 한국어·영어 문장을 만들지 않는다.
- 84 가 짚은 조립 문장(요약·전망·관측에 박힌 "scenario factory … has no producer"·"STRUCTURE.ZONES"·"S04")은 코드 + 인자로 바뀐다. 예: `code = SCENARIO_FACTORY_NO_PRODUCER`(옛 `FactoryRefusal::UnsupportedScenarioFactory` 가족), `args = {capability: "STRUCTURE.ZONES", package: "S04_…@1.0.0"}`. 그 문장을 지금 어느 함수가 조립하는지는 84 명세의 위치를 따른다(de 는 아직 확인하지 않았다).
- 지금 판단 경로 안의 조립 문장도 같은 규칙으로 바뀐다:
  - runner 의 truth·quote 보류가 읽는 계획 거절 **문자열 접두**(`TRUTH_LAPSED:`…, 대응표 M14).
  - 감시 표지 접두(`WATCH_BELOW_THRESHOLD:`, M12).
  - `X_CONFIRM_NOT_READY …` 상세 문장.
  - 데스크 zone 블록의 빈 칸 이유 문장(`surface_http/runtime.rs:1110–1120`, 예 "돌파 때 읽을 M5 봉이 없어 기록하지 않음").
- 84 레지스트리 형식 초안(키 = (소유 기계, 코드), 옛 코드 별칭 열, 조립 코드 가족)에 맞춘다. 판단 층 쪽 입력 = 대응표 §M 목록.

### 14-2. G13 — 판단 표시 계약: 읽기 전용 모델 `JudgeView`
데스크가 "봇이 무엇을 기다리는지"를 **판단 층이 낸 사실 그대로** 그리게 한다. UI 가 새 판정을 만들지 않는다(AGENTS §3).

```rust
/// 개체 하나(lot·후보·진입 요청)의 판단 표시 — 커밋마다 효과기가 쓴다(판단과 같은 원자성).
pub struct JudgeView {
    pub entity: EntityId,
    pub machines: Vec<MachineView>,   // 그 개체에 걸린 기계마다 하나
    pub table_set: TableHash,         // 표 판(묶음 해시)
    pub at_ns: i64,                   // 판단 시각
}
pub struct MachineView {
    pub machine: &'static str,        // "zone.resist" …
    pub state: StateView,             // 상태 이름 + 타입 있는 인자(띠·코드·rev)
    pub memory: Vec<(Name, Value)>,   // 표시 허용 메모리(고정값·카운터)
    pub last: Option<LastDecision>,   // 마지막으로 고른 행(기본 행 제외)
    pub waiting_for: Vec<Waiting>,    // 아래
}
pub struct LastDecision { pub row: RowId, pub code: CodeKey, pub truth: Explanation, pub at_ns: i64 }
/// 지금 상태에서 '기본 행이 아닌' 각 행이 T 가 되려면 무엇이 필요한가:
/// 그 행 조건에서 지금 막고 있는 원자(양의 문자 = F 또는 U, 부정 문자 = T 또는 U)와 그 원인.
pub struct Waiting { pub row: RowId, pub code: CodeKey, pub blocking: Vec<(AtomKey, Kleene, Option<CauseCode>)> }
```

- `waiting_for` 는 새 판정이 아니다. 표와 이번 틱의 원자 행렬에서 기계적으로 나온다. 같은 표·같은 행렬이면 같은 목록이다. 행 조건이 OR 이면 갈래마다 하나씩 낸다(각 갈래의 막힌 원자).
- 저장 = **runtime.sqlite 세대 26 의 `judge_view` 표**(live 는 세대 21 — 설치는 21 → 26 사슬, 22–25 는 이미 빌드에 있음)(리드 10-14 승인; 개체 × 기계 행, 커밋 때 원자적으로 교체). 데스크는 읽기 전용이다. 세대 올리기 함정은 그대로 지킨다: 트리거 재파싱(RENAME 전 관련 트리거 DROP) · 옛 단계 DDL frozen · golden_migrate 경로 목록 · live 사본과 체인 경로 리허설 둘 다.

**세대 26 DDL 초안**(설계만, migrations 에 넣지 않음 — 구현 단위에서 `stock-domain/migrations/` 관례대로: 머리 주석, 길이·코드 GLOB CHECK. 지금 runtime.sqlite 는 세대 25):

```sql
-- Runtime generation 26: the judgment layer's display (design §14-2, lead 10-14).
-- One row per (entity, machine): the machine's state now, its last chosen row and what
-- each other row of the state waits for. Replaced in the commit that decided it (not
-- append-only — the history is the tape and the no-trade / hold records); an entity's
-- rows are deleted in the commit that makes it terminal.
CREATE TABLE IF NOT EXISTS judge_view (
  entity_kind   TEXT    NOT NULL CHECK (entity_kind IN ('LOT', 'CANDIDATE', 'ENTRY_REQUEST')),
  entity_id     TEXT    NOT NULL CHECK (length(entity_id) BETWEEN 1 AND 512),
  account_id    TEXT    NOT NULL CHECK (length(account_id) BETWEEN 1 AND 128),
  instrument_id TEXT    NOT NULL CHECK (length(instrument_id) BETWEEN 1 AND 128),
  machine       TEXT    NOT NULL CHECK (length(machine) BETWEEN 1 AND 64
                                        AND machine NOT GLOB '*[^a-z0-9_.]*'),
  state         TEXT    NOT NULL CHECK (length(state) BETWEEN 1 AND 64),
  state_args_json TEXT  NOT NULL CHECK (json_valid(state_args_json) AND json_type(state_args_json) = 'object'),
  memory_json   TEXT    NOT NULL CHECK (json_valid(memory_json) AND json_type(memory_json) = 'object'),
  -- The last row chosen other than the default row; all five NULL until there is one.
  last_row      TEXT    CHECK (last_row IS NULL OR length(last_row) BETWEEN 1 AND 128),
  last_owner    TEXT,   -- registry key (owner, code)
  last_code     TEXT    CHECK (last_code IS NULL OR last_code NOT GLOB '*[^A-Za-z0-9_:<>]*'),
  last_truth_json TEXT  CHECK (last_truth_json IS NULL OR json_valid(last_truth_json)),
  last_at_ns    INTEGER CHECK (last_at_ns IS NULL OR last_at_ns >= 0),
  -- [{row, owner, code, blocking: [{atom, truth: 'T'|'F'|'U', cause?}]}]
  waiting_json  TEXT    NOT NULL CHECK (json_valid(waiting_json) AND json_type(waiting_json) = 'array'),
  table_hash    TEXT    NOT NULL CHECK (length(table_hash) = 64 AND table_hash NOT GLOB '*[^0-9a-f]*'),
  decided_at_ns INTEGER NOT NULL CHECK (decided_at_ns >= 0),
  PRIMARY KEY (entity_kind, entity_id, machine),
  CHECK ((last_row IS NULL) = (last_owner IS NULL) AND (last_row IS NULL) = (last_code IS NULL)
     AND (last_row IS NULL) = (last_truth_json IS NULL) AND (last_row IS NULL) = (last_at_ns IS NULL))
) STRICT;
```
- 새 표 하나만 더하므로 RENAME·CHECK 넓히기가 없다 — 트리거 재파싱 함정에는 걸리지 않는다. 그래도 세대 올리기 절차는 그대로 지킨다: 세대 25 DDL 은 바뀌지 않으므로 frozen 사본은 필요 없음 · `golden_migrate` 경로 목록 25 → 26 · live 사본과 체인 경로 리허설 둘 다. `STRICT`·`json_valid` 는 기존 이전(candidate_tags·counterfactual·execution_chain·execd_execution 등)과 같은 관례다.
- 이 행 모양은 84 데스크 파서의 입력이다(열 이름을 84 에 보냄).

**데스크 zone 블록 이전**(사이드카 형식이 바뀌므로 같은 작업에서 옮김; 옛 생산자 `surface_http/runtime.rs:1009–1120` `memory.zone()` → `ZoneView` 를 지운다; 소비자 `ui/desk/src/lib/pages/auto/view.ts`·`RuntimeDrawer.svelte`·`lib/data/runtime.ts`, 골든 `runtime_position_kr.json`·`runtime_auto_kr.json` 은 84 와 함께 옮김):

| 옛 `zone{…}` 필드 | `JudgeView` 자리 |
|---|---|
| `scenario_revision_now`·`rev` | `scenario` 기계 상태의 rev(쓰는 자 하나, M7) |
| `x`·`h` | `pm` 메모리 `entry_structure_lo`·현재 손절(H = X − cushion) |
| `support` | `zone.support` 상태 Broken(band) |
| `watch`·`touched` | `zone.resist` 상태 Watching(band) / Touched(band) |
| `take_profit` | `zone.resist` 상태 TakeProfitPending |
| `retested` | `zone.support` 상태 Broken(retested) |
| `pending_add` | `zone.add` 상태 Pending(code) |
| `last`·`m5_close_over_hi` | `zone` 메모리 |
| `noted` | `zone.resist.last` 의 code(`ZONE_REJECT_BEFORE_START` 기록 행) |
| `revision_link` | `scenario` 메모리 |
| 빈 칸 이유 문장(`blank::not_applicable(...)`) | `waiting_for` 의 막힌 원자 + 원인 코드(G1) |

## 부록 A. 존 기계 — 지금 동작 전부를 행으로 (형식 검증용 예시, 기준 96f3731d4)

하위 기계는 셋이고 서로 독립이다: `zone.resist`(저항 쪽) · `zone.support`(넘은 띠 쪽) · `zone.add`(존이 요청한 불타기). A6 "감시 중에도 재시험"은 이 독립에서 구조로 나온다.
- 메모리 = rev · cushion · last_m15_end · last band · m5_close_over_hi · revision_link · noted(→ 기록 코드로).
- 행 조건은 §5-0 대로 **술어 이름만** 쓴다. 비교는 술어 정의에 있다(아래 표). 매개변수는 점 없는 이름이다(`approach_atr`·`buffer_bps`·`rvol_min`·`tp_min_strength`).

| 술어 | 정의(술어 목록에 한 번) | U 의미 | 소유 |
|---|---|---|---|
| `m15_fresh` | 최신 확정 M15 끝 > last_m15_end | hold | de(S) |
| `m15_close_gt_band_hi` | `m15_close > band_hi` | hold | 8f |
| `m15_close_lt_band_lo_less_buffer` | `m15_close < band_lo_less_buffer`(= ⌊band_lo × (1 − buffer_bps/1e4)⌋, 수준 함수) | hold | 8f |
| `rvol_session_ge_min` | `rvol_session >= rvol_min` | hold | 8f |
| `band_present` | CONFLUENCE res1 이 판단 가능(실행 가능 품질 ∧ 체결 뒤 ∧ available_at ≤ now ∧ ¬intraday_only ∧ 가격 척도 일치) | skip | 8f |
| `band_is_support` | res1 이 넘은 띠와 같음(id 둘 다 있으면 id, 아니면 양 끝) | skip | de(S) |
| `band_strength_ge_tp_min` | `band_strength >= tp_min_strength`(4.159 = 6 ln 2) | skip(없으면 약한 띠) | 8f |
| `approach` | `close >= band_lo_less_approach`(= band_lo − ⌊approach_atr × ATR_D1⌋) | hold | 8f |
| `touched_now` | close ≥ band_lo ∨ 판정 안 된 M15 고가 ≥ band_lo | hold | 8f |
| `close_gt_avg` | `close > avg_price` | hold | de(S) |
| `machine_started` | legs_done ∨ support ≠ None | — (U 없음) | de(S) |
| `sell_working` | 일하는 매도 주문 있음 | — | de(S) |
| `m5_reclaim_band` | 넘은 띠의 M5 되찾기(hi + 0.3 ATR 닿은 뒤 `confirm::reclaim` 이 lo 위 확정) | skip+note(`ZONE_RETEST:M1_LANE_EMPTY`) | 8f |
| `adds_taken_since_pending` | adds_taken ≠ adds_at_pending | — | de(S) |
| `close_gt_support_band_lo` | `close > support_band_lo` | hold | de(S) |

skip·skip+note 는 **원자 열에서** U 를 F 로 바꾸고 원인만 희소 맵에 남긴다. 그래서 `NOT band_strength_ge_tp_min` 은 강도가 없을 때 T(약한 띠)다. 지금 `strength_milli` 가 None 이면 strong = false 인 것과 같다.

**zone.resist** (사건 = 매 판정; `m15_*` 행은 `m15_fresh` 일 때만)

| # | 상태 | 조건 | 다음 | 행동 | 코드 |
|---|---|---|---|---|---|
| r1 | Watching·Touched | `m15_fresh AND m15_close_gt_band_hi AND rvol_session_ge_min` | Idle (support ← Broken(band)) | raise_stop(h_prime) · set_x(x_prime) · withdraw_legs(LEGS_WITHDRAWN_ON_ZONE_BREAKOUT) · zone.add ← Pending(BREAKOUT) · emit(zone_*) · ⇒ revise.strengthen(compose 유도) | PM_ZONE_BREAKOUT / ZONE_BREAKOUT |
| r2 | Touched | `m15_fresh AND m15_close_lt_band_lo_less_buffer AND NOT machine_started` | Idle | record | ZONE_REJECT_BEFORE_START |
| r3 | Touched | `m15_fresh AND m15_close_lt_band_lo_less_buffer AND machine_started AND band_strength_ge_tp_min AND close_gt_avg` | TakeProfitPending | sell.discretionary(TAKE_PROFIT) · emit · ⇒ revise.weaken | PM_TP_ZONE_REJECT |
| r4 | Touched | `m15_fresh AND m15_close_lt_band_lo_less_buffer AND machine_started AND band_strength_ge_tp_min AND NOT close_gt_avg` | Idle | record · ⇒ revise.weaken | ZONE_REJECT |
| r5 | Touched | `m15_fresh AND m15_close_lt_band_lo_less_buffer AND machine_started AND NOT band_strength_ge_tp_min` | Idle | raise_stop(m15_swing_low_since_fill) · emit(zone_reject_raise_subsumed …) · ⇒ revise.weaken | PM_ZONE_REJECT |
| r6 | Watching | `touched_now` | Touched | — | (기록 없음) |
| r7 | Idle | `band_present AND NOT band_is_support AND approach AND touched_now` | Touched(band) | record | ZONE_WATCH |
| r8 | Idle | `band_present AND NOT band_is_support AND approach` | Watching(band) | record | ZONE_WATCH |
| r9 | TakeProfitPending | `sell_working` | Idle | — | — |
| r10 | TakeProfitPending | `close_gt_avg` | TakeProfitPending | sell.discretionary(TAKE_PROFIT)(게이트 보류면 다음 판정에 다시) | PM_TP_ZONE_REJECT |
| r11 | TakeProfitPending | `TRUE` | Idle | record(포기) | ZONE_TP_GIVEN_UP — **새 기록 코드**(지금은 take_profit 을 조용히 지움, B.2; 84 등록 목록에 포함) |
| r12 | * | `TRUE` | 그대로 | — | — |

`m15_close_*` 가 U 면 존 판정 불가(UNJUDGED)다. 다른 기계는 계속 돈다.

**zone.support**

| # | 상태 | 조건 | 다음 | 행동 | 코드 |
|---|---|---|---|---|---|
| s1 | Broken(¬retested) | `m5_reclaim_band` | Broken(retested) | zone.add ← Pending(RETEST) · record | ZONE_RETEST |
| s2 | * | `TRUE` | 그대로 | — | — |

**zone.add**

| # | 상태 | 조건 | 다음 | 행동 | 코드 |
|---|---|---|---|---|---|
| a1 | Pending(code) | `adds_taken_since_pending OR NOT close_gt_support_band_lo` | None | — | — |
| a2 | Pending(code) | `TRUE` | Pending(code) | ask_add(code) (compose: 상향 뒤 같은 틱) | PM_ADD_ZONE_<code> |
| a3 | None | `TRUE` | None | — | — |

손으로 짠 지금 코드의 분기는 `zone_decide` 3갈래, `zone_step` match 5팔, take_profit/pending_add 후처리 2블록, 터치 계산 2곳이다. 이것이 표 17행이 되고, 분기는 해석기 하나가 맡는다.
- D1(터치 뒤 거부) = r2–r5 의 상태가 `Touched` 뿐인 것.
- D2(시작 조건) = `machine_started` 원자.
- A3 = TakeProfitPending 상태.
- A6 = support 하위 기계의 독립.

## 부록 B. pm 기계 — V4 격자(비플레이북)와 플레이북 변형 (기준 96f3731d4, K3 반영)

술어 이름은 8f 확정 전 임시다(§6·§6-6). 사건 = 트리거 TF 봉 마감(`bar_step`). 보호 행(§3-1 1–5)이 고르지 않았을 때만 돈다.
- 공통 전제 행 `pm.inputs`: `pm_inputs_ready`(상태·qty·손절·위험 > 0·실행 가능 품질). U = hold(UNJUDGED), F = 조용히 끝(지금 `inputs` 가 None).
- 축: 플레이북 = 없음(V4, 열린 Shadow lot 4개 — 판 1.0.0 은 `SETUP_SCENARIO_FACTORY_V1` 이라 `playbook_pm` 거짓) / PULL·BRK·MOM(플레이북 PM — V2 팩토리 판과 EVT 1.1.x).

**pm.v4**(플레이북 = 없음; `walk_ladder` policies/mod.rs:1007, `ladder.rs`)

| # | 조건 | 행동 | 코드 |
|---|---|---|---|
| v1 | `forecast_lean_exit AND close_lt_x AND mfe_lt_reverse_min AND forecast_axes_ge_reverse_min` | sell.discretionary(Exit) | REVERSE_SIGNAL |
| v2 | `daily_higher_low_known AND hl_less_cushion_lt_mark` | raise_stop(`hl_less_cushion` = HL − ⌈cushion_atr × ATR_D1⌉) | STRUCTURE_BREAKEVEN |
| v3 | `breakeven_lt_mark AND (intraday_low_ge_breakeven_without_hl OR mfe_ge_fallback_r)` | raise_stop(`breakeven` = 평단 + ⌈평단 × cost⌉) | BREAKEVEN_ARM |
| v4 | `pyramid_enabled AND sleeve_swing AND adds_lt_max AND stop_ge_avg AND d1_close_gt_prior_swing_high AND mark_gt_prior_swing_high AND overheat_known AND NOT d1_close_gt_overheat_line AND add_qty_ge_1 AND projected_stop_lt_mark` | ask_add(STRUCTURAL) | PYRAMID |

**pm.pb**(플레이북 PULL·BRK·MOM; `playbook_stop` manage.rs:5039, `pm::raise` pm.rs:445 — 본절 R·다리 대기·트레일 TF·전환 MA·불타기 트리거·마감 뒤 = 플레이북 축 매개변수 `PmParams`)

| # | 조건 | 행동 | 코드 |
|---|---|---|---|
| b1 | `pb_risk_defined AND pb_breakeven_armed AND breakeven_lt_mark` | raise_stop(breakeven) | PM_BREAKEVEN_1R / PM_BREAKEVEN |
| b2 | `pb_risk_defined AND pb_switched AND switch_ma_known AND switch_ma_lt_mark` | raise_stop(`d1_ema(switch_ma)`) | PM_EMA10 / PM_EMA21 |
| b3 | `pb_risk_defined AND NOT pb_switched AND legs_done AND trail_swing_low_known AND trail_swing_low_lt_mark` | raise_stop(`trail_swing_low(trail_tf)`) | PM_SWING_LOW_M3 / PM_SWING_LOW_M15 |
| b4 | `mom_after_first_session AND mom_day_low_known AND mom_day_low_lt_mark` | raise_stop(`mom_day_low`) | PM_MOM_DAY_LOW |
| b5 | `pb_add_trigger_<변형> AND rvol_session_ge_min AND adds_lt_pb_max AND stop_ge_avg AND add_qty_ge_1 AND projected_stop_lt_mark` | ask_add(PM_ADD_*) | PM_ADD_PULLBACK_HIGH_BREAK / _BREAKOUT_PULLBACK_RECLAIM / _NEW_HIGH_ON_VOLUME |

- `pb_breakeven_armed` = MFE ≥ breakeven_r ∧ (¬after_all_legs ∨ legs_done). `pb_switched` = 전환 MA 있음 ∧ (switch_r 있으면 MFE ≥ switch_r, 없으면 본절 무장). 지금 `pm::raise` 의 정의 그대로다.
- `zone`·`invalid` 의 상향 제안도 같은 `compose` 최댓값에 들어간다(지금 '플레이북 제안' 하나로 합쳐져 격자에 전달되는 것과 같다).

**compose 규칙 — 지금 동작을 지키려고 필요한 세 가지**
1. **상향 = 최댓값, 같으면 위의 행.** 지금 `raise_candidate` 는 본절이 구조 후보보다 **클 때만**(`>`) 본절을 고른다. 그래서 같은 값이면 v2(구조)가 이긴다 → 같으면 표의 위 행. 상향은 `수준 < mark` 인 것만 후보가 되고, 정렬(`align_stop`) 뒤 현재 손절보다 클 때만 나간다(효과기 raise-only).
2. **상향이 나간 틱의 불타기(A2 범위).** 지금 비플레이북 V4 는 상향이 나가면 그 봉에 불타기를 보지 않는다(`walk_ladder` 가 상향에서 return). 플레이북 lot 만 상향 뒤 다시 평가해 같은 봉에 불타기를 낸다(`bar_step` S30). → `compose` 매개변수 `add_after_raise`(플레이북 축): V4 = 거짓, 플레이북 = 참. 이 매개변수가 없으면 열린 V4 lot 의 불타기 시점이 바뀐다.
3. **불타기 행의 손절 원자는 상향 뒤 값으로 평가한다(2단계 compose).** S30 은 상향을 적용한 상태에서 다시 평가한다. 그래서 `stop_ge_avg` 가 본절 상향 뒤 참이 되어 같은 봉에 불타기가 나갈 수 있다. → `compose` 는 3(상향 max)을 정한 뒤, 손절을 읽는 불타기 원자(`stop_ge_avg`·`projected_stop_lt_mark` 의 손절 입력)를 stop' = max(stop, 고른 상향)으로 다시 계산한다. 그 원자들은 판단 층 상태 술어(S)라서 다시 계산하는 비용이 작다.
- **불타기 거절 기록**(지금 `PyramidRefusal` 은 버려짐, 대응표 D2.10): v4·b5 행이 F 일 때 그 조건에서 처음 F 인 원자를 거절 코드로 기록한다. 원자 → 코드: `adds_lt_max` → max_adds_reached · `stop_ge_avg` → stop_below_average · `*_gt_prior_swing_high` → no_new_high · `overheat_known` → overheat_unknown · `d1_close_gt_overheat_line` → overheated · `add_qty_ge_1` → pyramid_add_qty_below_one · `projected_stop_lt_mark` → stop_not_below_price. 행 정의에 `refusal_codes` 지도를 둔다. 순서는 지금 함수의 확인 순서와 같다.

## 부록 C. exit·extended 기계 (§3-1 순서표의 행들)

| # | 기계·상태 | 사건 | 조건 | 다음 | 행동 | 코드 |
|---|---|---|---|---|---|---|
| x1 | exit Holding | 공시 | `adverse_disclosure`(U = 발동 안 함, 근거 STRATEGY §7-1 ⑤) | Exiting | sell.protective | ADVERSE_DISCLOSURE |
| x2 | exit Holding | 봉·체결가·시계·연장 | `deadline_passed` | Exiting | sell.protective(사건의 세션) | PROTECTION_DEADLINE · 연장 사건이면 AFTER_H_BREACH |
| x3 | exit Holding | 봉·체결가 | `price_le_stop AND mark_actionable AND pm_inputs_ready` | Exiting | sell.protective | PROTECTIVE_STOP |
| x3a | exit Holding | 〃 | `price_le_stop AND mark_actionable AND NOT pm_inputs_ready` | 그대로 | arm_deadline | (기록 없음 — 지금 M13) |
| x3u | exit Holding | 〃 | `price_le_stop_raw AND NOT mark_actionable` | 그대로 | arm_deadline · hold(DATA_NOT_ACTIONABLE) | DATA_NOT_ACTIONABLE |
| e1 | extended Quiet | 연장 관측 | `NOT atr_at_entry_known` | 그대로 | hold | EXT_ATR_UNKNOWN |
| e2 | extended Quiet | 〃 | `ext_low_lt_stop_less_buffer AND NOT ext_session_known` | 그대로 | hold | NXT_NOT_SUPPORTED |
| e3 | extended Quiet | 〃 | `ext_low_lt_stop_less_buffer` | Breached | sell.protective(그 세션) — 창이 닫혔거나 계좌가 연장 주문 불가면 `gate.session` 이 보류하고 시한을 무장 | AFTER_H_BREACH |
| x4 | exit Holding | 봉 | `failed_breakout_applies AND breakout_failed` | Exiting | sell.protective | FAILED_BREAKOUT |
| x5 | exit Holding | 봉 | `NOT uses_core_invalidation AND x_focus AND x_known AND below_streak_ge_confirm AND rvol_session_ge_anticipatory_min` | Exiting | sell.discretionary(THESIS_INVALIDATED) | ANTICIPATORY_STOP |
| x6 | exit StarterExitWanted | 체결가 | `TRUE` | 그대로 | sell.discretionary(THESIS_INVALIDATED)(관문 보류면 다음 체결가에 다시) | THESIS_INVALIDATED |
| x7 | exit Holding | 종가 판정 창 | `in_close_judgement_span AND x_print_actionable AND x_confirmed` | XBroken(by_avg) | sell.discretionary(by_avg) · candidate.invalidate · ladder.discard_unsent | EXIT_BY_AVG_STOP_LOSS / _TAKE_PROFIT |
| x7u | exit Holding | 〃(US) | `in_close_judgement_span AND NOT x_print_actionable AND NOT x_judged_today` | 그대로 | hold | X_CONFIRM_NOT_READY |
| x8 | exit XBroken | 체결가 | `TRUE` | 그대로 | sell.discretionary(by_avg) 재시도 | (같은 코드) |
| x9 | exit * | 사람 명령 | `human_protect_full` / `human_protect_partial` | Exiting / 그대로 | sell.protective / reduce(MARKET) — 일하는 청산이 있으면 명령을 거기 묶음 | HUMAN_PROTECT / HUMAN_REDUCE |
| x10 | exit Holding | 봉(D1 확정) | `x_judged_print_known AND d1_close_of_judged_day_actionable AND NOT x_actual_close_recorded` | 그대로 | record · emit(x_judged_print, x_actual_close, x_close_gap_bp) | INVALIDATION_JUDGEMENT |

- 순서와 경합은 §3-1 표가 정한다. 같은 lot·같은 틱에 매도는 하나이고, 진 매도는 `<코드>_SUPERSEDED` 로 기록한다. 보호 행은 다른 기계의 UNJUDGED 에 막히지 않는다.
- I4 불변식(계약 시험): 보호 결정이 난 lot 은 다음 틱까지 반드시 (보호 매도 일함) 또는 (CA 대기 + 원인 기록)이다.
- K3 로 사라진 행: US `TARGET_REACHED`, 옛 ③ `CLOSE_CONFIRM_BREAK`.

**D4 (부록 B 보충)**: 불타기 기준선은 수준 함수 매개변수(플레이북 축)다 — PB-RET = 지지 수준, PB-EVT = 갭 상단/ORH, 지지 개정 lot = 개정된 X′. 태그 96f3731d4 에는 없다(결정됨·미구현 → 재생 설명 목록).

**D6 (부록 C 보충)** — 결정: "개장 첫 정규 가격에서 재판정(그 가격 ≤ 손절선이면 청산, 아니면 보호 기한 해제·연장 이탈은 기록). Shadow 와 다른 동작임을 문서에 한 줄."

| # | 기계·상태 | 사건 | 조건 | 다음 | 행동 | 코드 |
|---|---|---|---|---|---|---|
| e4 | extended Quiet | 연장 관측 | `ext_low_lt_stop_less_buffer AND NOT account_orders_session` | BreachedUnorderable | hold · record(**시한 무장 안 함**) | EXT_SESSION_ORDER_UNSUPPORTED |
| e5 | extended BreachedUnorderable | 첫 정규 체결가 | `price_le_stop` | Quiet | (exit x3 이 보호 매도) | — |
| e6 | extended BreachedUnorderable | 첫 정규 체결가 | `NOT price_le_stop` | Quiet | record(연장 이탈 회복) | EXT_BREACH_RECOVERED_AT_OPEN(새) |

- e4 는 e3 보다 위다. Shadow 는 연장 주문이 가능한 계좌라 e3, 모의(KIS)는 연장 주문 불가라 e4 가 된다. 이 차이는 계좌 축 원자 `account_orders_session` 하나에서 나온다.
- 지금(태그)은 연장 주문이 불가하면 보호 시한을 무장한다. 그래서 개장 때 시가가 손절 위로 회복해도 대체 매도가 나간다. D6 은 결정됐으나 미구현 → 재생 설명 목록.

## 부록 D. ladder 기계 (다리·본진입·불타기 대기·회수)

개체 = lot 의 rung(사다리 다리·본진입·피라미드). rung 상태(Planned·Working·CancelPending·Filled·Reaped·Discarded)는 reducer 원장이다(유지). 표는 rung 에 무엇을 할지만 정한다.

| # | 사건 | 조건 | 행동 | 코드 |
|---|---|---|---|---|
| l1 | 체결가 | `ca_suspect_active` | — (이 체결가에서 다리 판단 없음) | — |
| l2 | 체결가 | `pyramid_add_working AND price_le_avg` | cancel(rung) | ADD_OUT_OF_PROFIT |
| l3 | 체결가 | `profile_lot AND qty_zero AND entry_working AND entry_hold_pressed` | cancel(entry) | ENTRY_HOLD_WITHDRAWN |
| l4 | 체결가 | `NOT lot_live OR entry_is_live OR NOT mark_actionable` | — | — |
| l5 | 체결가 | `price_le_stop` | — (보호는 exit 기계) | — |
| l6 | 체결가 | `x_model AND NOT holding AND legs_expired` | discard_rung(계획 다리 전부) | LADDER_DISCARD |
| l7 | 체결가 | `x_model AND rearm_allowed AND rung_rearmable` | rearm_rung | LADDER_REARM |
| l8 | 체결가 | `leg_trigger_le_stop`(rung 별) | discard_rung | LADDER_UNDER_STOP |
| l9 | 체결가 | `first_planned_leg AND price_le_leg_level AND price_gt_leg_floor` | ask_add(leg, 시장성) | LADDER_LEG |
| l10 | 체결가 | `first_planned_leg AND price_le_leg_level AND NOT price_gt_leg_floor` | discard_rung | LADDER_DISCARD |
| l11 | 체결가 | `first_planned_leg AND NOT price_le_leg_level AND within_arming_band` | ask_add(leg) | LADDER_LEG |
| l12 | 주 트리거 | `starter_lot AND main_planned` | ask_add(main). 보류면 candidate.release_trigger(보류 코드), 예산 없음이면 discard + release(MAIN_NO_BUDGET) | MAIN_ENTRY |
| l13 | 본진입 뒤 | `NOT x_model` | cancel(다리, MAIN_WITHDRAWS_LEGS) · discard(계획 다리) | MAIN_WITHDRAWS_LEGS |
| l14 | 후보 닫힘 | `TRUE` | discard(계획 Main·Ladder) · x 모형이면 재무장 끔(ScenarioClosed) · 무효화 ∧ x_exit 없음이면 exit ← StarterExitWanted | — |
| l15 | 킬 | `kill_engaged` | x 모형이면 재무장 끔(Kill). 매수 회수는 reducer `Kill` | KILL_RESTING_BUY / KILL_SCOPE_RESTING_BUY |
| l16 | drain | `draining` | cancel(일하는 매수) | DRAIN_RESTING_BUY |
| w1 | 시계 | `warn_freeze` | cancel(일하는 rung 전부) | DISCLOSURE_WARN_FREEZE |
| w2 | 시계 | 피라미드 일함 ∧ (`NOT add_window_open` / `vi_held`) | cancel | ADD_WINDOW_CLOSED / ADD_VI_HALT |
| w3 | 시계 | 본진입 일함 ∧ (`NOT add_window_open` / `vi_active` / `entry_unfilled_10s`) | cancel | ENTRY_WINDOW_CLOSED / ENTRY_VI_HALT / ENTRY_UNFILLED_CANCELLED |
| w4 | 시계 | 다리 일함 ∧ `NOT add_window_open` | cancel | LEG_WINDOW_CLOSED |

- `ask_add` 는 `gate`(A 등급) → reducer 건식 실행 → 효과기 순서다(대응표 §I). 지금 `ladder_step` 의 "첫 계획 다리 하나만, 그다음 break" 규칙은 l9–l11 이 `first_planned_leg` 원자로 지킨다.
- `rearm_allowed` = ¬(x_exit ∨ kill ∨ x_confirm.broken ∨ warn_freeze ∨ unknown_buy ∨ rearm_off). `rung_rearmable` = Ladder ∧ Reaped ∧ 체결 0 ∧ trigger > stop ∧ (취소 끝 ∧ 취소 사유 없음 ∧ 보낸 날 세션 끝 이후 ∨ 취소 사유 LegWindowClosed) ∧ 보낸 날 < 오늘. 지금 `rearm_legs` 11978 그대로다.
- **표로 쓴 것(S4e, `strategies/judge/ladder.toml`·`ladder_rearm.toml`)**:
  - 개체 = rung(다리·본진입·피라미드) 또는 lot 자신의 진입 주문. 상태 = reducer 원장의 rung 상태(Planned·Working·CancelPending·Filled·Reaped·Discarded)이고, 행은 행동만 낸다(다음 상태를 적지 않음 — reducer 가 옮김). judge_view 는 lot 당 `ladder` 행 하나이고 rung 별 상태·마지막 행은 `state_args_json` 에 모은다(리드 10-14 (b), 세대 26 DDL 그대로).
  - 체결가 하나 = 사건 둘: `mark_rearm`(재무장·부분 다리 기록) → 효과 적용 → `mark`(손실 불타기 회수·진입 보류 회수·손절 아래·관통·무장). host 는 이 순서로 두 번 판단한다. 지금 `rearm_legs` 가 `ladder_step` 안에서 손절 아래·관통 규칙보다 먼저 돌아, 같은 체결가에서 재무장한 다리를 계획 다리로 판단하는 순서를 그대로 옮긴 것이다(판단기에 '다시 판단' 규칙을 두지 않음).
  - 재무장 끔(RearmOff) = lot 의 작은 기계 `ladder.rearm`(On · OffKill · OffScenarioClosed, 사건 kill·candidate_closed, 먼저 온 이유 유지).
  - l6(X 모형 만료)는 **의도적 제거**(리드 10-14 확정, 근거 정민님 10-06 "보유 시간 폐기·구조로 관리"): 태그에서도 실행될 수 없다(`ladder_step` 이 qty ≤ 0 이면 먼저 돌아가고, 만료는 ¬holding 을 요구 — manage.rs 11726–11733·11760–11765). 보유 전 후보의 시간 경계는 `candidate` 의 HorizonExpired, 보유 중 다리는 구조(LADDER_UNDER_STOP·시나리오 무효·개정)로만 버린다. S6 에서 만료 분기와 모듈 문서 manage.rs:458 의 "Horizon 이 지나면 계획 다리 버림" 문장을 함께 지운다.
  - 다른 사건: `main_trigger`(l12) · `main_sent`(l13w/l13p, 본진입이 나간 뒤) · `pyramid_armed`(p1–p3, 피라미드가 관문을 통과한 뒤 계획 회수 — 대응표 C8.6, 계획이 아직 살아 있으면 `PLAN_WITHDRAWING` 은 관문의 보류) · `candidate_closed`(l14) · `drain`(l16) · `clock`(w1–w4).
  - 킬의 회수는 reducer `Kill`(유지)과, 장부 모순 lot 이면 효과기의 일하는 매수 취소(지금 `kill_step` 13118)다. 취소는 처음 요청한 이유를 유지한다(`want_cancel`).
  - C7.3 의 청산 쪽은 `exit` 표에 둔다: x6c(candidate_closed, 무효화 → StarterExitWanted + 재량 매도) · x6(체결가마다 다시, `ladder_mark_step` 의 이른 반환이 조건) · x6r(매도가 길을 가지면 Holding 으로). x5·x7* 은 StarterExitWanted 에서도 읽는다(`bar_step`·`x_confirm_step` 은 exit_wanted 를 보지 않음). x8 은 Exiting·종결이면 아무것도 하지 않는다(`retry_x_exit`).

### D3 — 보유 중 개정의 새 E·새 다리 (결정됨·미구현, **reducer 확장이 필요**)
- 결정: "명세 §7-3 대로 — 보유 중 개정은 새 E·새 다리를 다시 깐다(30 % 상한·위험 예산 안에서)."
- 걸림: 지금 reducer 불변식은 사다리를 진입 때 고정한다(`PLANNED_LADDER_ONLY`; PlannedLadder 수량 비증가 · rung 당 주문 하나 · 가격 엄격 하강). 보유 중에 새 다리를 까는 길이 원장에 없다. 그래서 표 행만으로는 D3 를 낼 수 없다.
- 제안(stock-position, b6 소유 — 기계적 원장의 확장): 새 사건 `LadderRevised{scenario_revision_link, rungs}`.
  - 받는 조건: 남은 계획 Ladder rung 은 같은 사건 안에서 모두 버린다(Discarded) · 새 rung 가격은 새 E 아래로 엄격 하강 · H′ ≥ 지금 손절(raise-only) · Σq·(p − H′) ≤ 남은 위험 예산(`RISK_BUDGET_FIXED` — 처음 1R 기준) · 종목 명목 30 % 상한 · 개정 링크 필수(테이프 사슬).
  - 불변식 `PLANNED_LADDER_ONLY` 를 "사다리는 진입 때 계획 또는 `LadderRevised` 로만 바뀐다"로 다시 정의한다. 완화가 아니라 출처를 하나 더 정하는 것이다 — 수량·가격·예산 검사는 그대로다.
  - 표 쪽: `scenario` 의 보유 중 개정 행(존 r1 돌파 → 지지 띠)이 `ladder.revise(new_e, legs)` 행동을 내고, 효과기가 `LadderRevised` 로 보낸다. 새 E·다리 가격은 수준 함수(지지 띠 기준, 플레이북 축 매개변수)다.
- **리드 확인 요청**: D3 를 위해 reducer 에 이 사건을 더하는 것(골든 시험 `golden_starter_ladder`·`golden_reducer` 에 계약 사례 추가). 대안은 '불타기만'(D3 결정 전의 B안)이다.

## 부록 E. scenario·candidate 기계

**scenario**(상태 Own(rev) · BrkPb · Support(depth) · Closed; 쓰는 자 하나 — 존 전이의 개정도 여기서 받는다, M7)

| # | 상태 | 사건 | 조건 | 다음 | 행동 | 코드 |
|---|---|---|---|---|---|---|
| s1 | Own(rev 1) | D1 봉(진입 전, WATCH/ARMED, V2, 일봉 범위) | `NOT has_support AND after_breakout_now AND NOT after_breakout_at_ready AND brkpb_factory_ok` | BrkPb | revise(AfterBreakout, X = structure_floor) | BRK_TO_BRK_PB |
| s2 | Own(rev 1) | 〃 | `NOT has_support AND after_breakout_now AND NOT after_breakout_at_ready AND NOT brkpb_factory_ok` | (같은 사건으로 s3 를 한 번 더) | record(거절 사유) | SCENARIO_REVISION_REFUSED(기록) |
| s3 | Own·BrkPb·Support | D1 봉(진입 전) | `structure_floor_known AND x_close_broken_since_ready AND next_support_found` | Support(depth+1) | revise(next_support_v2) | SCENARIO_NEXT_SUPPORT |
| s4 | (s2 다음, 같은 사건) | 〃 | `NOT next_support_found` | Closed | candidate.close(STRUCTURE_LOST) | SCENARIO_REVISION_REFUSED:<사유> (S7-7) |
| s5 | * (lot 보유) | zone 전이 r1(돌파) | `TRUE` | Support(띠) | revise.strengthen · (D3) ladder.revise | (개정 링크) |
| s6 | * (lot 보유) | zone 전이 r3–r5(작동 거부) | `TRUE` | 그대로(rev + 1) | revise.weaken | (개정 링크) |
| s7 | * | 진입 전 대기 중 X 처음 깨짐(X 모형) | `x_model AND trigger_lane_broken_now AND NOT broken_before` | 그대로 | record | SCENARIO_WEAKENED |

- S7-7 결정: "BRK→BRK_PB 개정이 StopTooWide 등으로 거절되면 지지 개정으로 한 번 더 시도하고, 그것도 안 되면 후보를 원인과 함께 닫아라(SCENARIO_REVISION_REFUSED:<사유>) — 거절된 채 열어 두지 마라." 지금(태그)은 거절이면 fault 만 남기고 옛 시나리오로 열어 둔다 → 결정됨·미구현, 재생 설명 목록.
- **표로 쓴 것**:
  - S4h `scenario.toml`: 개정은 새 동사 `revise(kind)` 로 쓴다. 로더가 scenario 밖의 표에서는 거부한다(쓰는 자 하나). 행은 s1 BRK→BRK-PB · s2s/s2c(S7-7: 거절 → 같은 사건에서 지지 개정 한 번, 없으면 Closed `STRUCTURE_LOST`) · s3/s3r 다음 지지(X 종가 이탈 뒤) · s5 존 강화(D3 `ladder.revise(revised_legs)`) · s6 존 약화 · s7 진입 전 약화 기록. 존 개정은 `compose` 가 유도한 사건(`zone_strengthen`·`zone_weaken`)으로 받고, 그 틱의 compose 와 함께 정산한다(매도가 있으면 ladder.revise 를 뺀다).
  - S4i `candidate.toml`: 커널 결과 → 다음 상태(신호 기록 · 관찰 · M15 끝 · 구성 결과 `compose_outcome` · 만료 · 재시작 해제). 다른 기계의 이동 요청은 그 기계의 `candidate.*` 행동이다.
- s2 → s3/s4 는 해석기의 '같은 사건에 한 번 더' 규칙이다(`entry` 의 Arm → 같은 입력으로 Trigger 와 같은 규칙).

**candidate**(Discovered · Observing · ScenarioReady · Closed(이유)): 발견 신호(대응표 F2) · 시나리오 구성(F6–F8: 대기 / 붙임 / 닫기 — 커널 거절 코드 그대로) · 만료(E5) · 무효화(E14) · 재시작 해제(H11) · 감시 표지(M12: 상태 Watching(점수 미달)). 행은 대응표 E·F 의 줄을 그대로 옮긴다. 조건이 커널 판정의 결과값이라, 표에서는 '커널 결과 → 다음 상태' 행이 된다.

## 부록 F. arbitration 기계 (A7 — 한 중재, 한 종목 한 요청)

- 한 계좌·한 틱의 **트리거 요청과 스타터 요청을 한 순서로 한 번** 중재한다. 순서 = (등급 A < B < C < D, −점수, 점수 없음, 진입 키). 근거: 정민님 10-13 03:2x "현금이 모자라면 등급 순, 같은 등급 안에서는 점수 순".
- 한 종목 한 요청: 같은 틱에 트리거가 계획된 종목의 스타터는 뺀다 — 원자 `supersede_by_trigger` → record `STARTER_SUPERSEDED_BY_TRIGGER`(새 코드).
- 키: 어느 쪽이 혼자라도 새로 매길 일이 있거나(셋업 초안, 등급이 키 순서를 바꾼 초안) 양쪽이 다 요청하면 그 순서로 새로 매긴다. 아니면 진입 키를 쓴다.
- 중재는 한 번이고, 출구 예산(frame budget)까지만 받는다. 넘으면 트리거 = `OUTBOX_BACKPRESSURE` 거절, 스타터 = 건너뜀. 거절의 경쟁자(`COMPETING_OPPORTUNITY`)는 양쪽 전체에서 읽는다.
- 허가 순서·거절 행: `INSUFFICIENT_CASH` → `PENDING_EXPOSURE_LIMIT` → `INSTRUMENT_CONCENTRATION` → `SECTOR_CONCENTRATION`(지금 `arbitrate` A:937 그대로, 전부 아니면 없음).
- 태그(96f3731d4)는 스타터를 따로 중재한다 → A7 은 결정됨·미구현, 재생 설명 목록. 설계 원형 = scratch `a7-wip/together.rs`(코드는 되돌렸고, 표의 순서 규칙으로 옮긴다).
- **표로 쓴 것(S4j `arbitration.toml`)**: 순서(등급 → 점수 → 진입 키, 만나면 새 키)와 할당(stock-position `arbitrate`, 원자적)은 커널 계산이다. 행은 요청마다 그 결과를 옮긴다: 스타터 대체(a0) · 한 종목 한 요청 `INSTRUMENT_TAKEN`(관문에서 옮김, a1) · 출구 예산(a2s/a2) · 거절 넷(a3–a6) + 혼자면 허가였을 때 `COMPETING_OPPORTUNITY`(a7c).

## 부록 G. entry 기계

- 태그의 커널 표(`stock-strategy/src/lifecycle/entry.rs:136–165`, 상태 × 판정 → 행동·다음)를 그대로 옮긴다. 판정(Invalidated · Undecidable · Inert · Armed · Triggered)은 패키지 가드 셋(`can_arm`·`can_trigger`·`invalidate`)의 Kleene 평가 결과다(가드 언어 그대로).
- 표 앞 행: `entry.blocked`(필수 능력 막힘 → DATA_NOT_READY, U = hold) · `entry.family_gate`(Arm/Trigger 직전만, FAMILY_MISMATCH / DATA_NOT_READY family=UNRESOLVED).
- Arm 다음 같은 입력으로 한 번 더 평가한다(`entry` 의 같은 사건 연쇄 — 지금 `plan_decision` #4).
- 기록: `ENTRY_HELD`(setup_fire ∧ setup_hold) · `ENTRY_CHASE_EXCEEDED`(추격 상한). 플레이북 수치(close_location_ppm 등)는 행의 `emit`·원자 설명에서 나온다(A9 = 원자 설명 그대로).
- **표로 쓴 것(S4g `entry.toml`)**: 커널 표를 칸마다 그대로 옮겼다. 시험이 WATCH·ARMED × 판정 27가지 = 54칸을 커널 표와 대조한다. `classify` 의 WATCH × (F, T, U) = 판단 불가는 `entry_can_arm AND (entry_can_trigger OR NOT entry_can_trigger)` 로 지킨다. 무장 뒤 같은 입력으로 한 번 더 판단하는 것은 host 가 한다. 패밀리 관문은 무장·발화 직전에만 둔다.
