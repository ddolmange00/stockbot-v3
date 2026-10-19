# 판단 층 — 기능 보존 대응표 (판단 층 설계 §11 본문, de, 2026-10-14)

> 기준 = 태그 `pre-restructure-20261014` → 커밋 `96f3731d4`. 이 문서의 줄 번호는 모두 그 트리 기준이다(구현 중에 흘러가므로 지울 때는 함수 이름으로 다시 찾는다).
> 재료 = 읽기 전용 전수 조사(약 350 판단 지점, 영역 A–H, 조사 원본은 scratch `inventory/`; 우선순위는 모듈 문서가 아니라 **코드의 early-return 순서**, 문서와 다르면 `DOC≠CODE`).
> 근거 지시: 정민님 08:0x "기능을 잃지 않게", 리드 제안서 §4-1. 대응 행이 없는 옛 코드는 지우지 않는다.

## 0. 범례

| 처리 | 뜻 |
|---|---|
| `행` | 표의 그 행이 같은 조건에서 같은 결과(다음 상태·주문·보류 코드·기록)를 낸다. |
| `유지:원장` | 기계적 원장·주문 추적·테이프 링크·사이드카 쓰기. 판단이 아니다. 효과기·reducer 쪽에 그대로 둔다. |
| `유지:계산` | 수치·구조 계산(팩토리 커널, 크기 계산, 수준 함수). 표가 이름으로 부르고 본체는 Rust 함수로 남는다. |
| `기록 행` | 결정 없이 기록만 하는 행(지금도 기록만 한다). |
| `범위 밖` | 매매 판단이 아니다(수요 순위 등). 그대로 둔다. 이유를 적는다. |
| `합침(Mn)` | 같은 판단이 여러 벌 있던 것을 행 하나로 합친다. 결과가 달라지는 경우가 있으면 §9 의 I 항목으로 옮긴다. |
| `매개변수(축)` | 차이가 사건·행동 등급·시장·세션·계좌·패키지 축에서 정당하게 나온다. 행은 하나이고 값만 축에서 온다. |
| `의도(In)` | 오늘 결정한 의도된 변경(§9). 재생 비교에서 설명되는 차이다. |
| `결정 필요` | 리드·정민님 판단이 필요하다(§10). 정해질 때까지 지금 동작을 그대로 옮긴다. |

- **표·행** 열의 이름 = `<기계>.<행>`. 기계는 설계 §3 의 것(`candidate`·`scenario`·`entry`·`gate`·`arbitration`·`pm`·`zone.{resist,support,add}`·`invalid`·`exit`·`extended`·`ladder`·`compose`).
- **reducer 와 겹치는 사전 검사**: 지금은 manage 사전 검사가 부드러운 보류를 내고, reducer 는 `Err` 를 낸다. 사전 검사를 그냥 지우면 보이는 결과(보류 코드)가 바뀐다. 그래서 이런 줄은 `행` 이다. `gate` 행이 reducer 건식 실행(dry-run) 결과를 읽고, 효과기가 reducer 의 거절 사유를 **같은 보류 코드**로 옮긴다. `의도적 제거`로 다루지 않는다.
- 지울 범위: 구현 단위가 그 행을 만든 뒤 같은 작업에서 지운다. `유지` 줄은 지우지 않는다.

## A. manage.rs — 관문 표·`bar_step`·`mark_step`·`ext_step`·보호 대체·재발행

### A.1 `Judge::hold` (6667–6701) — 매도·상향 관문
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| A0 | 어휘 타입 762–2022(`HoldReason` 32 · `Cause` · `CancelReason` 16 · `ProtectionLock` · `RefusalAxis` · `ManageOutput` · `CandidateMove` · `Action` · `ManageError`) | 판단 결과의 이름들 | 코드 = 84 레지스트리(§M), `Action` = `gate` 등급(§I), `CandidateMove` = `candidate` 행동(M16), `ManageOutput` = 효과기 출력, `ManageError` = 계약 오류 | 유지:원장 |
| A1.1 | `Judge::hold` #1 | `!session_ok ∨ (≠Raise ∧ !matching_ok)` → `SESSION_CLOSED` | `gate.session` | 행 · 창 = 매개변수(행동 등급: 상향 = 관리 창, 매도 = 매칭 창) |
| A1.2 | #2 | `!actionable(quality)` → `DATA_NOT_ACTIONABLE` | `gate.data` | 행 |
| A1.3 | #3 | `≠Raise ∧ sell_ceiling ≤ 0` → `CORPORATE_ACTION_PENDING` | `gate.ca_pending` | 행 · 합침(M3) |
| A1.4 | #4 | Protective·Raise 는 여기서 통과 | `gate` 행의 적용 등급 열 | 행 |
| A1.5 | #5 | `draining` → `DRAINING`(재량·감축) | `gate.account_block` | 행 |
| A1.6 | #6 | `!truth_fresh` → `TRUTH_NOT_FRESH` | `gate.truth` | 행 |
| A1.7 | #7 | 시장 사건 없음 ∨ 30분 이상 → `STALE_ESCALATION` | `gate.market_stale` | 행 · 매개변수(행동 등급: 매도 30분, 신규 위험 15분 — 매도는 낡은 자료로도 나가야 하고 새 위험은 더 엄격) |
| A1.8 | #8 | 재량: 호가 없음 ∨ 못 씀, 감축: 못 씀 → `QUOTE_UNUSABLE` | `gate.quote` | 행 · 매개변수(행동 등급별 호가 요구 수준) |
| A1.9 | `Judge::new`·`at_price` 6615 | `lower_limit_locked`(KR, 하한가 잠김) | 원자 `lower_limit_locked`(F) | 행 |
| A1.10 | `hold`/`hold_with`/`hold_evidenced` 4718–4768 | 같은 (원인, 이유) 구간당 한 번 기록, `last_hold` | 효과기 | 유지:원장 |
| A1.11 | `escalate` 4772 | 구간당 한 번(ledger_behind·reconcile_stuck·contradicted·ca_refused) | 효과기 | 유지:원장 |

### A.2 `bar_step` (10059–10694) — 봉 하나 (코드 순서 = 우선순위)
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| S0 | 10066–10084 | 봉 저장소 부적합 → `BAR_STORE_UNFIT` 오류. 사실·봉 출처 불일치 → 아무것도 안 함 | 스케줄러(사건 수용) | 유지:원장 |
| S1 | 10086–10094 | Closed·Exiting·qty≤0·첫 체결 이전 봉·이미 본 봉 → 건너뜀, `last_bar_end_ns` 갱신 | 스케줄러 사건 중복 제거 + 기계 상태 `Closed/Exiting` 은 행 없음 | 유지:원장(중복 제거) · 행(상태 조건) |
| S2 | 10098 | `before_rebase` → 건너뜀(LIVE-12) | 원자 `bar_before_rebase`(S) → 모든 lot 기계 공통 첫 행 `*.rebase_skip` | 행 |
| S3 | 10104 | `contradicted` → `LOT_CONTRADICTION` | `gate.contradicted` | 행 · 합침(M1) |
| S4 | 10108 | UnknownRecovery → `UNKNOWN_RECOVERY` | `gate.unknown_recovery` | 행 · 합침(M1) |
| S5 | 10113 | `suspect_unrebased` → `CORPORATE_ACTION_SUSPECTED` | `gate.ca_suspected`(원자 `close_unexplained_by_basis`) | 행 |
| S6 | 10116 | `invalidation` 있으면 `x_close_check` | `exit.x_close_record` | 기록 행 |
| S7 | 10119–10125 | Accumulate → `NO_STOP_ACCUMULATE` | `pm.accumulate_hold`(패키지 축: 격자 = Accumulate) | 행 |
| S8 | 10126 | Swing 인데 손절 없음 → 계약 오류 | 효과기 계약 검사 | 유지:원장 |
| S9 | 10133 | `deadline_passed` → `fallback` | `exit.deadline`(§3-1 순 2) | 행 |
| S10 | 10136–10176 | `note_session`(sessions_seen·ladder_wait_sessions), 실행 가능 봉이면 `high_water` 갱신 | `pm` 메모리 갱신 행 `pm.observe` | 행(메모리 갱신) |
| S11 | 10178 | `exit_forecast` → lean·axes·score | 수준 함수 `exit_forecast`(F 입력) → 원자 `forecast_lean_exit`·`forecast_lean_add`·`forecast_axes_ge` | 유지:계산 + 원자 |
| S12 | 10195–10210 | focus 관측(Close), X 구역 여부, `below_streak` | `pm.observe`(메모리) + 기록 행 `pm.focus_note` | 행 · 기록 행 |
| S13 | 10214 | 피라미드 = KR ∨ 플레이북 사다리 | 매개변수(시장 × 패키지: `pyramid_enabled`) | 매개변수(시장·패키지) |
| S14 | 10219–10226 | `AddContext{rvol, rvol_min, buffer_bps}` | 원자 `rvol_session_ge_min` | 행 |
| S15 | 10232–10260 | PB-MOM 첫 세션 뒤 `mom_day_low` 고정 + `MOM_DAY_LOW`·`MOM_M3_TRAIL` 미판정 표시 | `pm.pb.mom_freeze`(freeze) + skip+note 원인 | 행 |
| S16 | 10261 | `ladder_facts` | 원자 공급(F) | 유지:계산 |
| S17 | 10275–10330 | 존 기계 → TakeProfit 이면 `early_exit(ZoneRejectTakeProfit)` | `zone.resist` r1–r12(부록 A) + `exit` 순 6 | 행 · 의도(I1: ③ 이 앞) |
| S18 | 10333–10361 | `invalid_step` | `invalid.*`(B.3) | 행 |
| S19 | 10363–10374 | `StrategyPolicy::with_facts(...).evaluate` | `pm` 표(`TablePolicy`, D.5) | 행 |
| S20 | 10379–10407 | US ∧ 사다리 없음 ∧ ③ 아님 ∧ close ≥ target → `TARGET_REACHED` | — (배포 판은 전부 사다리 있음) | 의도적 제거(K3 — 리드 10-14 승인: V1–V3 격자 전용, 근거 정민님 10-06 TP·시간 청산·giveback 폐지 + 배포 0) |
| S21 | 10410 | `freeze_breakout` | `pm.pb.breakout_freeze`(B.4) | 행 |
| S22 | 10416–10446 | 격자가 매도 없음 ∧ 실패 돌파 → `FAILED_BREAKOUT`(보호 열) | `exit.failed_breakout`(§3-1 순 5) | 행 · 의도(I2·I3) |
| S23 | 10450–10487 | ① 선제 손절(streak ≥ confirm ∧ RVOL ≥ min ∧ X 구역 ∧ 비플레이북) | `exit.anticipatory`(§3-1 순 9) | 행 |
| S24 | 10488–10515 | 격자 = Pyramid → `pyramid_step`, 구조 불타기면 `ladder_add_pivot_ns` | `compose` 불타기 + `ladder`/`pm` 메모리 | 행 |
| S25 | 10516–10534 | 발화 없음 → `last_hold=None`, 무장 가능 품질이면 `feed_price(HoldPolicy)`(보호 시한 무장) | 효과기 `feed_price` | 유지:원장 |
| S26 | 10535–10545 | 발화 → `action_of` → `Judge::hold` → `EXIT_WORKING` → 보호면 `backoff_holds` | `gate.*`(I 절 한 사슬) | 행 · 합침(M1–M4) |
| S27 | 10548–10557 | 원장 부족: 보호 ledger ≤ 0 · 감축 qty > ledger · 그 밖 lot qty > ledger → `feed_price` 후 대기 | `gate.ledger` | 행 |
| S28 | 10558–10579 | 보류: `EXIT_WORKING ∧ 보호` → `cancel_first`, `hold_with`, 매칭 창이면 시한 무장 | `gate.exit_working`(보호면 효과기 `cancel_first`) | 행 |
| S29 | 10594–10659 | 통과: `feed_price(policy)` → 매도·상향, `pm_reason_*`·`pm_level`·`zone_*` 기록 | 효과기 + `emit(...)` | 유지:원장 |
| S30 | 10664–10692 | 상향 ∧ 플레이북 불타기 트리거 → 다시 평가해 같은 봉 불타기 | `compose`: 상향 뒤 같은 틱 불타기(A2) | 행 |

### A.3 `mark_step` (10963–11122) — 체결가 하나(③ 만)
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| M1 | 10971 | Closed·Exiting·qty≤0 → 건너뜀 | 기계 상태 조건 | 행 |
| M2 | 10983·10987 | contradicted·UnknownRecovery 보류 | `gate.contradicted`·`gate.unknown_recovery` | 행 · 합침(M1) |
| M3 | 10992 | Accumulate → 아무 기록 없이 건너뜀(`bar_step` 은 보류 기록) | `pm.accumulate_hold` | 합침(M5): 한 행이 두 사건 모두에서 보류를 기록한다. 기록만 늘어나고 결정은 같다. |
| M4 | 10999 | 가격 척도 불일치 → 오류 | 효과기 계약 검사 | 유지:원장 |
| M5 | 11008·11012 | `before_rebase`·`suspect_unrebased` | `*.rebase_skip`·`gate.ca_suspected` | 행 |
| M6 | 11017 | focus 관측(Mark) — 기록만 | `pm.focus_note` | 기록 행 |
| M7 | 11023 | `deadline_passed` → `fallback` | `exit.deadline` | 행 |
| M8 | 11026 | mark > stop → 끝 | 원자 `price_le_stop` 거짓 | 행 |
| M9 | 11032 | `!matching_ok` → `SESSION_CLOSED`(시한 무장 안 함) | `gate.session`(보호 등급 = 매칭 창) | 행 |
| M10 | 11036 | `note_session` | `pm.observe` | 행 |
| M11 | 11040–11048 | 실행 불가 → `DATA_NOT_ACTIONABLE` · 매도 일하는 중 → `cancel_first`+`EXIT_WORKING` · `backoff` | 보호 U 행 `exit.stop_breach_unactionable` + `gate.exit_working`·`gate.backoff` | 행 · 합침(M1) |
| M12 | 11052–11075 | 보류·원장 대기 → 시한 무장(아직이면) | 효과기 `arm_deadline` | 행(행동 `arm_deadline`) |
| M13 | 11076–11098 | 격자가 ③ 을 못 냄(1R 없음 등) → 시한 무장만 | `exit.stop_breach` 의 무장 하위 행 | 행 |
| M14 | 11099–11121 | `feed_price(policy)` → 보호 시장가 매도 | `exit.stop_breach`(§3-1 순 3) | 행 |
| M15 | 3674 | `mark_step` 뒤 `ladder_mark_step` | 스케줄러 사건 → `ladder` 기계 | 행 |

### A.4 보호 시한·대체·재발행·물러남
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| P1 | `fallback_in` 7446–7499 | contradicted → !matching → UnknownRecovery → 매도 일하는 중(cancel_first) → backoff → ledger ≤ 0(시한 유지) → `Clock` 사건 → 보호 매도(`PROTECTION_DEADLINE`/`AFTER_H_BREACH`) | `exit.deadline` + `gate` 보호 사슬 | 행 · 합침(M1: contradicted/unknown 순서) |
| P2 | `clock_step` 7502 | 시한 전 ∧ reissue 있음 → `reissue_step`, 아니면 `fallback` | `exit.reissue`·`exit.deadline` | 행 |
| P3 | `reissue_step` 7522–7597 | 끝난 lot → reissue 버림 · contradicted · !matching · Unknown · 일하는 중 · backoff · ledger → 거절된 매도의 원인으로 `ExitRequested{Protective}` | `exit.reissue` | 행 · 합침(M1) |
| P4 | `backoff_holds` 7268 | 날짜 바뀜 ∨ 거절 축이 풀림 ∨ 잠금 풀림 → 물러남 해제, 아니면 `until_ns` 까지 보류 | `gate.backoff`(원자 `backoff_active`, 해제 판정 = 수준 함수 `IssueContext::releases`) | 행 · 유지:계산(해제 판정) |
| P5 | `back_off` 7286–7390 | 보호 매도 거절 횟수·대기(1 s 배증, 상한 60 s)·잠금 시 `FAILED_TO_EXECUTE_PROTECTION`·위반 축 `PROTECTIVE_SELL_GATE_BREACH`·stale → reissue·2회 이상 `REISSUE_BACKOFF` | 효과기 보호 사슬 상태(거절 사실 → 메모리) | 유지:원장 + 기록 행(두 코드) |
| P6 | `ledger_check` 7236 | held > ledger → `LEDGER_BEHIND` 한 번 | `gate.ledger` + escalate | 행 |
| P7 | 상수 661… | `PM_PROTECTION_MS=1000`·`REISSUE_BACKOFF_BASE_MS`·`CAP_MS` | 매개변수(전역) | 매개변수 |

### A.5 `ext_step` (10724–10960) — 연장 세션 이탈(⑦)
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| E1 | 10732 | 끝난 lot | 기계 상태 조건 | 행 |
| E2 | 10742·10746 | contradicted·Unknown | `gate.*` | 행 · 합침(M1) |
| E3 | 10751–10758 | Swing 만, `ext_low` 있음 | 원자 `ext_low_present`(F, skip) | 행 |
| E4 | 10763 | 척도 불일치 오류 | 효과기 | 유지:원장 |
| E5 | 10770 | `atr_at_entry` 없음 → `EXT_ATR_UNKNOWN` | `extended.atr_unknown`(hold U 행) | 행 |
| E6 | 10788–10792 | `ext_low < stop − ⌈0.3·ATR⌉` 아니면 끝 | 원자 `ext_low_lt_stop_less_buffer` | 행 |
| E7 | 10795 | `before_rebase(ext_low_ns)` | `*.rebase_skip` | 행 |
| E8 | 10801 | 세션 종류 없음 → `NXT_NOT_SUPPORTED` | `extended.session_unknown` | 행 |
| E9 | 10838–10859 | 창 = 계좌 연장 주문 ∧ 같은 세션 ∧ 지금 창 안 | `gate.session`(연장 사건 = 그 세션 창 ∧ `account_orders_session`) | 매개변수(사건·계좌) |
| E10 | 10865 | 시한 지남: 창 닫힘 → `EXT_SESSION_ORDER_UNSUPPORTED` 보류, 열림 → 연장 세션 보호 매도 | `exit.deadline`(세션 매개변수) | 행 |
| E11 | 10884–10891 | 창 닫힘 → 보류 · 일하는 중 → cancel_first · backoff, 보류마다 시한 무장 | `gate.session`·`gate.exit_working`·`gate.backoff` + `arm_deadline` | 행 · 매개변수(M2: 연장 사건은 창 확인이 먼저, 봉 품질·정규 매칭 창 없음) |
| E12 | 10897 | 원장 ≤ 0 → 무장 | `gate.ledger` | 행 |
| E13 | 10916–10936 | 격자가 ③ 을 못 냄 → 무장만 | `extended.breach` 무장 하위 행 | 행 |
| E14 | 10937–10959 | 연장 세션 보호 매도 `AFTER_H_BREACH` | `extended.breach`(§3-1 순 4) | 행 |

### A.6 호출 배정(`ManageRuntime::on_*`)
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| D1 | `on_bar` 3588 · `on_extended` 3638 · `on_mark` 3674 · `on_clock` 3712 · `on_kill(_scoped)` 3782/3799 · `on_drain` 3864 · `on_protect` 3918 · `on_disclosure` 3958 · `on_close_confirm` 4021 · `on_close_unprinted` 4093 · `on_main_trigger(_of)` 4235/4255 · `on_candidate_closed` 4308 | 사건 종류 → 단계 함수, lot 은 position-id 순 | 스케줄러(사건 → 기계 → `compose` → 효과기). 사건 순서는 §3-1 표가 정한다. | 유지:원장(배정) · 행(순서는 `compose`) |
| D2 | `on_execution` 3563 | 체결 사실 → reducer | reducer | 유지:원장 |

**A 집계**(이 절 표 줄을 센 값, K3 반영): 81줄 — 주 처리 행 59 · 유지:원장 13 · 유지:계산 2 · 기록 행 2 · 매개변수 3 · 합침 1 · 의도적 제거 1(S20, K3). 겸한 표시: 합침 10 · 매개변수 7 · 의도 2(I1·I2; I3 은 C). 미대응 0.

## B. 플레이북 PM·존·핵심 무효화·실패 돌파·PB-MOM 하루 저점

### B.1 `playbook_stop` (5039–5175)
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| B1.1 | #1 | 플레이북 lot 아님 → 없음 | 플레이북 축 = 없음(V4) → `pm.v4.*` 행 | 매개변수(플레이북) |
| B1.2 | #2 | `playbook_risk` 없음(H 없음·척도·H ≥ 평단) → 상향·불타기 없음 | 원자 `pb_risk_defined`(S) | 행 |
| B1.3 | #3 | 트레일 TF: 마감 뒤 규칙 ∧ 첫날 지남 → M15, 아니면 `params.trail_tf` | 매개변수(플레이북: `trail_tf`·`after_close`) + 원자 `first_session_over` | 매개변수 |
| B1.4 | #4 | 트레일 TF 확정 프랙털 저점(체결 뒤) | 수준 함수 `trail_swing_low` | 유지:계산 |
| B1.5 | #5 | 전환 MA = 마지막 D1 EMA(n) | 수준 함수 `d1_ema(n)` | 유지:계산 |
| B1.6 | #6 | `pm::raise(params, facts)` → (본절·구조 본절, 가격), 사유 `pm::record_code` | `pm.pb.breakeven`·`pm.pb.switch_ma`·`pm.pb.swing_low` 행(본절 R·다리 대기·전환 조건 = 매개변수, 제안 = max 는 `compose`) | 행 |
| B1.7 | #7 | PB-MOM 첫 세션 뒤 `mom_day_low` > 제안 → 제안 = `mom_day_low`, `PM_MOM_DAY_LOW` | `pm.pb.mom_day_low` | 행 |
| B1.8 | #8 | 불타기 트리거(`PullbackHighBreak`·`NewHighOnVolume`·`BreakoutPullbackReclaim`) | `pm.pb.add_*` 3행(원자 `pullback_high_broken`·`new_high_close`·`brk_pb_reclaim` ∧ `rvol_session_ge_min`) | 행 |
| B1.9 | `lot_playbook` 5180 | support_playbook → 범위 쌍 → Mom | 축 좌표 해석(플레이북 축은 진입 때 고정) | 유지:계산 |
| B1.10 | pm.rs `params`·`raise`·`Invalidation`·상수·코드 | 선언 표 | 매개변수 표(플레이북 축)·술어 정의 | 매개변수 · `PM_RULE` 는 표 해시가 대신(설계 §10) |

### B.2 존 기계 (5305–6048)
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| B2.1 | `zone_res1` 5635 · `zone_fact` 5619 | 띠 유효 조건 | 원자 `band_present` | 행 |
| B2.2 | `zone_decide` 1a | 감시 ∧ 새 M15 ∧ 종가 > hi ∧ rvol → Breakout | `zone.resist` r1 | 행 |
| B2.3 | 1b | 터치됨 ∧ 종가 < lo·(1 − b) → Reject | r2–r5 | 행 |
| B2.4 | 2 | 넘은 띠 ∧ 재시험 전 ∧ M5 되찾기 → Retest(새 M15 와 무관, A6) | `zone.support` s1 | 행 |
| B2.5 | 3 | 감시 중 → 없음 | r12 | 행 |
| B2.6 | 4 | 띠 없음·넘은 띠와 같음 → 없음 | 원자 `band_present`·`band_is_support` | 행 |
| B2.7 | 5 | close ≥ lo − 0.3 ATR → Watch | r7·r8 | 행 |
| B2.8 | `zone_touched` 5837 | 터치 판정 | 원자 `touched_now` | 행 |
| B2.9 | `zone_started` 5850 · `ladder_legs_done` 5555 | 시작 = 다리 다 ∨ 넘음 | 원자 `machine_started` · `legs_done`(합침 M6) | 행 |
| B2.10 | `zone_step` Watch | `watch=band`, `touched`, `ZONE_WATCH` 기록 | r7·r8 | 행 |
| B2.11 | Breakout | X' = max(X, ⌊lo(1−b)⌋), H' = X' − 쿠션, rev+1, 다리 회수, 존 불타기 대기, 개정 링크 | r1 + `compose` 개정 유도(scenario 하나만 쓰기, 합침 M7) | 행 · 합침(M7) |
| B2.12 | Reject ∧ 시작 전 | `ZONE_REJECT_BEFORE_START` | r2 | 행 |
| B2.13 | Reject ∧ 시작됨 | 강함 → take_profit = close > avg, 약함 → M15 스윙 저점 상향 `PM_ZONE_REJECT` | r3·r4·r5 | 행 |
| B2.14 | Retest | `retested`, 존 불타기 대기 `ZONE_RETEST` | s1 | 행 |
| B2.15 | 후처리 (a) | take_profit: 일하는 중 → 지움, close > avg → 익절, 아니면 지움 | r9·r10·r11 | 행 · r11 은 새 기록 코드 `ZONE_TP_GIVEN_UP`(추가) |
| B2.16 | 후처리 (b) | pending_add: adds 그대로 ∧ 넘음 ∧ close > lo → 트리거, 아니면 지움 | `zone.add` a1·a2 | 행 |
| B2.17 | 후처리 (c) | 상향이 PM 제안보다 높으면 대체 | `compose` 상향 = max | 행 |
| B2.18 | 5812–5819 | `ZONE_RETEST:M1_LANE_EMPTY` 미판정 표시 | s1 의 skip+note 원인 | 행 |
| B2.19 | 초기화 | X·H 없으면 보류 | 원자 `zone_init_ready`(S) | 행 |

### B.3 핵심 무효화 `invalid_step` (6073–6206) + `invalid.rs`
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| B3.1 | 6073 앞부분 | PB-BRK + 돌파 확정 봉 → PB-BRK-PB 로 판정 | 플레이북 축 좌표 해석 | 유지:계산 |
| B3.2 | 고정 | `entry_bar_low`(MOM)·`gap_mid`(EVT) 첫 가용 시 고정 | `invalid.freeze_*`(freeze) | 행 |
| B3.3 | `judge` I:76 | `Invalidation::of(playbook)` 순서, 이미 잡은 코드 건너뜀(lot 당 한 번) | `invalid` 표 행 순서 = 플레이북 축의 조건 목록(`invalid_<c>_applies`), 잡은 코드 집합 = 기계가 기록한 코드의 메모리(`record` 가 남김, `invalid_<c>_taken` 이 읽음); 문 = `invalid_ready`(bar_step 의 session_ok·actionable·first_fill) | 행 |
| B3.4 | I:117 | `PM_INVALID_BRK_B2` Raise(pivot − ⌈0.5 ATR⌉ − 쿠션) | `invalid.brk_b2` | 행 |
| B3.5 | I:150 | `PM_INVALID_BRKPB_P2`·`PM_INVALID_RET_P2` Wait(눌림 거래량 > 1.5) | `invalid.p2` | 행 |
| B3.6 | I:163 | `PM_INVALID_RET_P3` Wait(M15 두 종가 < level(1−b) ∧ 마지막 > X) | `invalid.ret_p3` | 행 |
| B3.7 | I:194 | `PM_INVALID_PULL_L1` Wait(D1 저점 낮아짐 ∧ D1 < SMA50) | `invalid.pull_l1` | 행 |
| B3.8 | I:229 | `PM_INVALID_PULL_L2` Record(다리 열림 ∧ 고점−종가 > 3 ATR) | `invalid.pull_l2` — 다리 열림은 판단 층 상태 `legs_open`, 깊이는 커널 열 | 기록 행 |
| B3.9 | I:251 | `PM_INVALID_REV_R2` Raise to X(3봉 안 level 위 종가 없음) | `invalid.rev_r2` | 행 |
| B3.10 | I:274 | `PM_INVALID_MOM_M2` Raise to entry_bar_low(M15 < VWAP ∧ RVOL < 1) | `invalid.mom_m2` | 행 |
| B3.11 | I:292 | `PM_INVALID_EVT_E2` Wait(D1 < 갭 중간) | `invalid.evt_e2` | 행 |
| B3.12 | Wait 동작 | `withdraw_zone_legs`, 표시 세부 `… \| SCENARIO_NEXT_SUPPORT` | 행동 `withdraw_legs(cause)`; 세부의 지지 개정 원인은 효과기 세부(개정은 없음 — 지금 그대로) | 행 |
| B3.13 | 끝 | 잡은 표시의 `raise_to` 를 제안으로(더 높을 때) | 처음 잡는 행이 `freeze(<수준>)` 로 수준을 고정(`brk_b2_raise`·`rev_r2_raise`; MOM 은 고정된 `entry_bar_low`), 뒤 봉마다 `<c>_kept` 행이 고정값으로 `raise_stop` → `compose` 상향 = max, 같으면 앞 행(변형 제안이 남음 = 지금의 '엄격히 더 높을 때만') | 행 |
| B3.14 | 대체 관계 | 플레이북 lot 은 ① 과 ③.42 를 쓰지 않음 | 플레이북 축: `exit.anticipatory`·`pm.reverse_signal` 은 플레이북 = 없음에서만(매개변수 `uses_core_invalidation`) | 매개변수(플레이북) |

### B.4 실패 돌파 (6321–6444)
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| B4.1 | `freeze_breakout` 6321 · `breakout_bar` 6351 | 첫 판정 때 돌파 봉 고정: AfterConfirmed · Found{low,end} · NotHeld(+`BREAKOUT_BAR` 미판정) | `pm.pb.breakout_freeze` | 행 |
| B4.2 | `failed_breakout` 6373 | Found ∧ `confirm::failed_breakout(M15) == Confirmed` | 원자 `breakout_failed`(설계 §6-1, F, 커널 `stock_data::confirm` 재사용) | 행 |

### B.5·B.6 PB-MOM 하루 저점·미판정 표시
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| B5.1 | `mom_day_low` 5201 · `session_structure_low` 5230 · `roll_minutes` 6458 | 첫날 M1 → M3 → 확정 프랙털 저점 또는 최저가 | 수준 함수 `mom_day_low` | 유지:계산 |
| B6.1 | `note_unjudged` 6308 | `<판정>:M1_LANE_EMPTY` 첫 시각 기록, 레인 오면 지움 | skip+note 원인 희소 맵 → 사이드카 `unjudged` | 행(원인 맵) |

**B 집계**(센 값): 47줄 — 행 37 · 매개변수 4 · 유지:계산 5 · 기록 행 1. 겸한 표시: 합침 1. 새 기록 코드 1(`ZONE_TP_GIVEN_UP`). 미대응 0.

## C. 조기 청산·종가 판정(X)·불타기 관문·다리·본진입·피라미드·회수·킬·사람·공시

### C.1 `early_exit` (13363–13447)
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| C1.1 | #1 | 보유 중: `Judge::hold` 또는 `EXIT_WORKING` 보류, 매칭 창이면 시한 무장 | `gate` 사슬(재량 등급) | 행 |
| C1.2 | #2 | 원장 부족 → 무장 후 대기 | `gate.ledger` | 행 |
| C1.3 | #3 | 미보유 ∧ 매칭 창 아님 → `SESSION_CLOSED` | `gate.session` | 행 |
| C1.4 | #4 | `ExitRequested{reason}` → 시장가 전량(미보유 lot 은 매수 회수만) | 효과기 | 유지:원장 |
| C1.5 | 보호 열 실패 돌파 | `backoff` 없음, 일하는 중이면 보류만 | `gate` 보호 사슬 | 의도(I3) |

### C.2 ③ 종가 확인(비 X lot, KR) `close_confirm_step` 13582
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| C2.1 | `in_close_confirm_span` 13518 | KR 동시호가 매칭 창 ∨ 종가 VI 2분, US 마감 5분 전 | 원자 `in_close_judgement_span`(시장·세션 매개변수) | 행 · 매개변수(시장) |
| C2.2 | `on_close_confirm` | 체결가 알려짐 ∧ 오늘 → 아니면 US `on_close_unprinted` | `exit.x_not_ready`(US) | 행 |
| C2.3 | `closing_lots` | 열림 ∧ Exiting 아님 ∧ X 있음 | 기계 상태 조건 | 행 |
| C2.4 | `closing_judgement` 13560 | 창 안, 또는 X 모형이 VI 창 ∧ VI 활성 | 원자 | 행 |
| C2.5 | 옛 판정 | `decide_support_lost(X, print, 0.5 %)`(f64) → `CLOSE_CONFIRM_BREAK` | — (V1·V2 전용, V3 부터 X 모형 C.3 이 대신) | 의도적 제거(K3 — 리드 10-14 승인: V1–V3 격자 전용, 근거 정민님 10-06 TP·시간 청산·giveback 폐지 + 배포 0). K2 도 함께 사라짐 |

### C.3 X 모형 종가 판정 `x_confirm_step` 13753 · `x_not_ready` 13843 · `retry_x_exit` 13890
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| C3.1 | #1 | 이미 결정(`x_exit`) → `retry_x_exit` | `exit` 상태 XBroken 행 `exit.x_retry` | 행 |
| C3.2 | #2 | US 하루 한 번 | 원자 `x_judged_today` | 행 · 매개변수(시장: KR 창 안 매 틱, US 한 번) |
| C3.3 | #3 | US 체결가 실행 불가 → `X_CONFIRM_NOT_READY`(DATA_NOT_ACTIONABLE 상세) | `exit.x_not_ready` | 행 |
| C3.4 | #4 | KR 체결가 실행 불가 → `DATA_NOT_ACTIONABLE` | hold U 행 | 행 |
| C3.5 | #5 | `x_broken`·`closes_before` 갱신 | `exit` 메모리 `XConfirm` | 행(메모리) |
| C3.6 | #6 | 안 깨짐 ∨ 확인 봉 부족 → 끝 | 원자 `x_confirmed` | 행 |
| C3.7 | #7 | `exit_by_avg` → `EXIT_BY_AVG_STOP_LOSS`/`_TAKE_PROFIT`, `x_exit` 고정, 후보 무효화 | `exit.x_close_confirm` → XBroken(결정 보존) | 행 |
| C3.8 | `retry_x_exit` | 끝난 lot·Unknown·contradicted · 미발주 Main/Ladder 버림 · 미보유 ∧ 회수할 것 없음 → 끝 · `early_exit` | `exit.x_retry` + `ladder.discard_on_exit` | 행 |
| C3.9 | `x_close_check` 13671 | D1 실제 종가 vs 판정가 `x_close_gap_bp` | `exit.x_close_record` | 기록 행 |

### C.4 `add_gate` (11177) — 불타기·다리·본진입 관문
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| C4.1 | #1 | `x_exit` → `SCENARIO_INVALIDATED` | `gate.exit_decided` | 행 |
| C4.2 | #2 | 미확인 매수 → `UNKNOWN_BUY` | `gate.unknown_buy` | 행 |
| C4.3 | #3 | 세션·매칭 → `SESSION_CLOSED` | `gate.session` | 행 · 합침(M4: #12 와 한 행) |
| C4.4 | #4 | draining | `gate.account_block` | 행 |
| C4.5 | #5 | `new_risk_block`(문자열) | `gate.account_block`(원인 = 타입) | 행 · 합침(M8) |
| C4.6 | #6 | lot 킬 → `NEW_RISK_BLOCKED` | `gate.lot_kill` | 행 |
| C4.7 | #7 | `add_blocks`(A11·A16·경고 동결) | `gate.disclosure`·`gate.designation` | 행 · 합침(M9) |
| C4.8 | #8 | truth | `gate.truth` | 행 |
| C4.9 | #9 | 시장 사건 15분 | `gate.market_stale` | 매개변수(행동 등급) |
| C4.10 | #10 | 호가 못 씀(없음은 통과) | `gate.quote` | 매개변수(행동 등급) |
| C4.11 | #11 | VI 활성·재개 60 s·모름 → `VI_ACTIVE`/`VI_UNKNOWN` | `gate.vi` | 행 |
| C4.12 | #12 | 정규 ∧ 60 s 뒤도 정규 → 아니면 `SESSION_CLOSED`+`LAST_MINUTE` | `gate.session`(불타기 창 = 정규 − 60 s) | 합침(M4) |

### C.5 `emit_add` (11256–11603) — 관문이 방출기 안에 있음 → 판단으로 옮김
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| C5.1 | #1 | 현금·수수료표 모름 → `CASH_SHORT` | `gate.cash` | 행 |
| C5.2 | #2 | reducer 건식 실행: `NoAddQuantity` → 예산 없음(다리 버림·본진입 `MAIN_NO_BUDGET`), 그 밖 오류 → `ADD_REFUSED` | `gate.reducer_dry_run`(효과기가 reducer 거절 → 같은 코드) | 행 |
| C5.3 | #3 | 지정가 척도 → `ADD_REFUSED` | `gate.reducer_dry_run` | 행 |
| C5.4 | #4 | 금액 > 가용: 프로필 다리는 살 수 있는 만큼 다시 요청 + `ladder_leg_cash_short`, 아니면 `CASH_SHORT` | `gate.cash`(프로필 다리 = 매개변수 `cash_short_partial`) | 행 · 매개변수(패키지) |
| C5.5 | #5 | 발송·링크·`cash_spent` | 효과기 | 유지:원장 |

### C.6 다리 `ladder_mark_step` 12391 · `ladder_step` 11711 · `rearm_legs` 11978
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| C6.1 | `ladder_mark_step` 순서 | rebase → x_exit 재시도 → CA 의심 → 손실 불타기 회수(`ADD_OUT_OF_PROFIT`) → 프로필 진입 보류 회수(`ENTRY_HOLD_WITHDRAWN`) → `ladder_step` | `ladder` 표 행 순서 | 행 |
| C6.2 | `ladder_step` #2 | 시작 lot 무효화 청산 재시도(`THESIS_INVALIDATED`) | `exit.starter_invalidated`(§3-1 순 10) | 행 |
| C6.3 | #3 | contradicted·비활성·qty 0·진입 일하는 중·실행 불가 → 조용히 끝, 가격 ≤ 손절 → 끝 | 기계 상태 조건 + 원자 | 행 · 합침(M1: 조용한 끝 대신 `gate.contradicted` 보류 기록 — 기록만 늘어남) |
| C6.4 | #4 | X 모형 만료(TTL 거래일 또는 horizon) → 계획 다리 버림 `LADDER_DISCARD`, 아니면 재무장 | 만료 = 의도적 제거(§J, 리드 10-14 확정 · 정민님 10-06) · 재무장 = `ladder.l7`(사건 `mark_rearm`) | 행 · 의도적 제거 |
| C6.5 | #5 | 다리 트리거 ≤ 손절 → `LADDER_UNDER_STOP` | `ladder.under_stop` | 행 |
| C6.6 | #6 | 바닥 = max(X, stop): 첫 계획 다리 가격 ≤ level 이고 > 바닥 → 무장, 아니면 버림, 위면 100 bp 안 → 무장 | `ladder.arm`·`ladder.discard_gap` (`LEG_ARMING_BAND_BP` = `T4_BAND_BP` 합침 M10) | 행 |
| C6.7 | #7 | `add_gate` → `emit_add` | `gate` → 효과기 | 행 |
| C6.8 | `rearm_legs` | 재무장 금지 조건 7개 + rung 조건 → `RungRearmed` `LADDER_REARM`, 부분 다리 기록 | `ladder.rearm`(금지 = 원자 합) | 행 |

### C.7 본진입·시나리오 끝(시작 lot)
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| C7.1 | `main_step` 12100 | contradicted → Unknown → 비활성 `EXIT_WORKING` → `add_gate`, 보류 → `TriggerReleased`, 예산 없음 → `MAIN_NO_BUDGET` | `ladder.main`(+ `gate`) · 후보 이동 = `candidate` 행동 | 행 |
| C7.2 | 본진입 뒤 | X 모형은 다리 유지, 아니면 다리 취소(`MAIN_WITHDRAWS_LEGS`)·버림 | `ladder.after_main`(매개변수 X 모형) | 행 |
| C7.3 | `candidate_closed_step` 12241 | X 모형 재무장 끔, 계획 Main/Ladder 버림, 무효화 ∧ x_exit 없음 → `exit_wanted` + 청산 재시도 | `ladder.rearm.c1` · `ladder.l14` · `exit.x6c`(→ StarterExitWanted)·`exit.x6`·`exit.x6r` | 행 |

### C.8 피라미드 ⑥.5 `pyramid_step` 12471 · `pyramid_gate` 12658 · `pyramid_size` 12727
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| C8.1 | #1·#2 | 세션 → 자료 | `gate.session`·`gate.data` | 행 |
| C8.2 | #3 | `feed_price(HoldPolicy)`, 비활성이면 끝 | 효과기 | 유지:원장 |
| C8.3 | #4 | 일하는 매도 → `EXIT_WORKING` · `add_gate` · 호가판 없음(`unquoted_adds` 아니면) · 호가 못 씀 · `ADD_LIVE` · 척도 | `gate.exit_working`·`gate.*`·`gate.quote`(불타기 = 호가판 필요, Replay 예외 = 계좌 매개변수)·`gate.add_live`(reducer 와 같은 코드) | 행 |
| C8.4 | #5 | ADV 1 % 자르기 → `LIQUIDITY` · 자본 기준 모름·종목 상한 → `NOTIONAL_CAP` · 예상 손절 < 새 평단 | `gate.size_add`(크기 = 유지:계산 `pyramid_size`, 실패 = 행) | 행 · 합침(M11: ADV·종목 상한 계산 한 벌) |
| C8.5 | #6 | 현금 부족 → `CASH_SHORT` | `gate.cash` | 행 |
| C8.6 | #7 | 계획 회수 → `PLAN_WITHDRAWING` | `ladder.withdraw_for_pyramid` | 행 |
| C8.7 | #8 | 증거 기록(스프레드는 기록만, 결정 h) | `emit(...)` | 기록 행 |
| C8.8 | #9 | `emit_add(Pyramid)` | 효과기 | 유지:원장 |

### C.9 시계 회수 `resting_withdrawals` 12968
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| C9.1 | 진입 | 창 닫힘 `ENTRY_WINDOW_CLOSED` · VI 활성 `ENTRY_VI_HALT` · 10 s 미체결 `ENTRY_UNFILLED_CANCELLED` | `ladder.withdraw.entry` | 행 |
| C9.2 | 경고 동결 | 모든 rung `DISCLOSURE_WARN_FREEZE` | `ladder.withdraw.warn_freeze` | 행 |
| C9.3 | 피라미드 | 창 닫힘 `ADD_WINDOW_CLOSED` · VI 보류(활성·재개·모름) `ADD_VI_HALT` | `ladder.withdraw.pyramid` | 행 |
| C9.4 | 다리 | 창 닫힘 `LEG_WINDOW_CLOSED`(VI 중엔 회수 안 함 — 받아들인 위험) | `ladder.withdraw.leg` | 행 |

### C.10 킬·사람·공시
| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| C10.1 | `kill_step` 13086 | X 모형 재무장 끔, reducer `Kill` → 매수 회수(`KILL_RESTING_BUY`/`KILL_SCOPE_RESTING_BUY`), 청산 그대로; 장부 모순 lot 은 일하는 매수마다 취소 요청 | reducer `Kill`(유지) + `ladder.rearm.k1` + 장부 모순 lot 의 취소 = 효과기(S6 지울 때 옮김) | 유지:원장 · 행 |
| C10.2 | `on_kill_scoped` | 계좌 킬 ∨ `STRATEGY:`·`INSTRUMENT:` 범위 | 원자 `kill_scoped`(계좌 축) | 행 |
| C10.3 | `on_drain` 3864 | 일하는 매수 회수 `DRAIN_RESTING_BUY` | `ladder.withdraw.drain` | 행 |
| C10.4 | `protect_step` 13144 | contradicted → !matching → Unknown → Exiting 이면 일하는 청산에 묶음 → 일하는 중 cancel_first → backoff → 원장 → 전량 보호 / 부분 감축 `HUMAN_PROTECT`/`HUMAN_REDUCE` | `exit.human`(§3-1 —) + `gate` 보호 사슬(자료 관문 없음 = 매개변수: 사람 명령) | 행 · 합침(M1) · 매개변수(M2) |
| C10.5 | `disclosure_step` 13273 | protect 와 같은 사슬 → `ExitRequested{Protective}` `ADVERSE_DISCLOSURE` | `exit.disclosure`(§3-1 순 1) | 행 · 합침(M1) |

**C 집계**(센 값, K3 반영): 64줄 — 행 52 · 유지:원장 5 · 기록 행 2 · 매개변수 2 · 합침 1 · 의도 1(I3) · 의도적 제거 1(C2.5, K3). 겸한 표시: 합침 8 · 매개변수 6. 미대응 0.

## D. stock-position reducer 와 §7-1 격자

### D.1 reducer (유지 — 기계적 원장)
| # | 지금 | 동작 | 처리 |
|---|---|---|---|
| D1.1 | `reduce_position` reducer.rs:86–131 | 형식 검사 → 순서 관문 → `apply_mechanical` → `policy.reduce` → 범위 검사 → 매수 회수·시한 정리 → 불변식 7개 | 유지:원장 (`PositionPolicy` 구현만 `StrategyPolicy` → `TablePolicy`) |
| D1.2 | `apply_mechanical` 20 사건 처리기(D.6: Clock·MarketData·Kill·StopUpdate·AddRequested·PyramidRequested·RungDiscarded·RungRearmed·ExitRequested·SleeveChange …) | 기계 관문(`refuse_if_*`)·원장 | 유지:원장. 그 거절은 효과기가 `gate` 의 같은 보류 코드로 옮긴다(§0). |
| D1.3 | 불변식(STOP_RAISE_ONLY 등 10) | 결과 재검사 | 유지:원장(설계 §9-3 의 표 성질 검사와 이중 방어) |
| D1.4 | golden 시험(golden_reducer 88 · golden_policies 35 · golden_manage_host_prereq 46 · golden_arbitration 44 · golden_state_wire 31 · golden_capital_saga 25 · golden_forecast_pyramid 13 · golden_starter_ladder 11 · golden_corporate_action 7 · golden_focus 7 · golden_invalidation_rearm 4) + parity fixture 2 | 계약 | 유지:원장 — 시험 그대로. `golden_policies`·`golden_forecast_pyramid` 의 격자 사례는 `TablePolicy` 위에서 같은 기대값으로 돈다(기대값 낮추기 금지). |

### D.2 격자 `StrategyPolicy::walk` (policies/mod.rs:766–978) → `pm` 표
| # | 지금 | 조건 → 결과 | 표·행 | 처리 |
|---|---|---|---|---|
| D2.0 | `inputs` 677–764 | 상태·qty·손절·위험 > 0·실행 가능 품질 → 아니면 조용히 | 원자 `pm_inputs_ready`(U = hold) | 행 |
| D2.1 | ③ protective.rs:23 | mark ≤ stop → 보호 매도 | `exit.stop_breach` | 행 |
| D2.2 | (V4) | 사다리면 `walk_ladder` 로 | 패키지 축(격자 = V4) → `pm.v4.*` | 매개변수(패키지) |
| D2.3 | ③.4 giveback.rs:53 | MFE ≥ 1R ∧ 40 % 반납 → 청산 | `pm.giveback` | 의도적 제거(K3 — 리드 10-14 승인: V1–V3 격자 전용, 근거 정민님 10-06 TP·시간 청산·giveback 폐지 + 배포 0) |
| D2.4 | ③.42 giveback.rs:114 | lean Exit ∧ mark < X ∧ MFE < 0.5R ∧ axes ≥ 2 | `pm.v4.reverse_signal`(D2.14 와 같은 술어 — `walk` 쪽 사본은 K3 로 사라짐) | 행 |
| D2.5 | ③.43 trail.rs:136 | TP1 전 ∧ MFE ≥ 0.5R ∧ mark ≥ 스윙 저점 → 상향 | `pm.structure_trail` | 의도적 제거(K3 — 리드 10-14 승인: V1–V3 격자 전용, 근거 정민님 10-06 TP·시간 청산·giveback 폐지 + 배포 0) |
| D2.6 | ③.5 breakeven.rs:116 | TP1 전 ∧ 스윙 저점 없음 ∧ MFE ≥ 0.75R → 상향 | `pm.breakeven_arm` | 의도적 제거(K3 — 리드 10-14 승인: V1–V3 격자 전용, 근거 정민님 10-06 TP·시간 청산·giveback 폐지 + 배포 0) |
| D2.7 | ④ | InitialRisk ∧ mark ≥ tp1 ∧ 나눌 수량 ≥ 1 → 40 % 감축 + 본절 | `pm.tp1` | 의도적 제거(K3 — 리드 10-14 승인: V1–V3 격자 전용, 근거 정민님 10-06 TP·시간 청산·giveback 폐지 + 배포 0) |
| D2.8 | ⑤ | Tp1Locked ∧ mark ≥ 2R → 50 % 감축 + 트레일 | `pm.tp2` | 의도적 제거(K3 — 리드 10-14 승인: V1–V3 격자 전용, 근거 정민님 10-06 TP·시간 청산·giveback 폐지 + 배포 0) |
| D2.9 | ⑥ | Runner ∧ 트레일 > stop ∧ 미루기 아님 | `pm.runner_trail` | 의도적 제거(K3 — 리드 10-14 승인: V1–V3 격자 전용, 근거 정민님 10-06 TP·시간 청산·giveback 폐지 + 배포 0) |
| D2.10 | ⑥.5 pyramid.rs `propose_pyramid` | 관문 1–7 → Pyramid 제안(V1–V3 `walk` 전용) | — (V4 불타기는 D2.14 `pm.v4.add_*`. `PyramidRefusal` 은 공용이라 그 행들의 거절 사유를 **기록** — 지금은 버려짐, 기록 추가) | 의도적 제거(K3 — 리드 10-14 승인: V1–V3 격자 전용, 근거 정민님 10-06 TP·시간 청산·giveback 폐지 + 배포 0) · 기록 추가(V4 행) |
| D2.11 | ⑥.6 | NOT_READY, 발화 안 함 | `scenario` 기계의 보유 중 개정 행(D3: 개정 → 새 E·새 다리, 설계 §10) | 의도적 제거 — 죽은 상수·단만 지운다. 그 목적은 `scenario` 행이 맡으므로 기능 손실이 아니다(리드 10-14 확정) |
| D2.12 | ⑦ | Accumulate 아님 ∧ 보유 60 거래일 → 청산 | `pm.holding_limit` | 의도적 제거(K3 — 리드 10-14 승인: V1–V3 격자 전용, 근거 정민님 10-06 TP·시간 청산·giveback 폐지 + 배포 0) |
| D2.13 | ⑧ | InitialRisk ∧ 5봉 ∧ MFE < 0.5R → 청산 | `pm.time_stop` | 의도적 제거(K3 — 리드 10-14 승인: V1–V3 격자 전용, 근거 정민님 10-06 TP·시간 청산·giveback 폐지 + 배포 0) |
| D2.14 | `walk_ladder` 1007 | ③.42(플레이북 사실 없을 때) → 상향 후보(플레이북 제안 또는 `ladder::raise_candidate` 단계 2/1/1′) → 불타기(플레이북 / 구조) | `pm.v4.reverse_signal`·`pm.v4.raise`·`pm.v4.add_playbook`·`pm.v4.add_structural` | 행 — **열린 Shadow lot 4개가 이 판** |
| D2.15 | `LATTICE_ORDER` manage 729 = 패키지 `ExitPriority` | 순서 검사 | 표 행 순서 = 패키지 `ExitPriority`(로드 때 대조) | 행 |
| D2.16 | `PyramidRefusal` 11 코드 | 버려짐 | 기록 코드로(84 등록) | 기록 추가 |

**D 집계**(센 값, K3 반영): 21줄 — 행 5 · 유지:원장 4 · 매개변수 1 · 기록 추가 1 · 의도적 제거 10(K3 V1–V3 격자 단 9 + ⑥.6). 겸한 표시: 기록 추가 2. 미대응 0.

## E. scan.rs + lifecycle 진입 표

| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| E1 | `classify` 1818 #1 | now < floor → 건너뜀 | 스케줄러(사건 중복·시각 하한) | 유지:원장 |
| E2 | #2 | Discovered → Observe(패키지가 돌면) | `candidate.observe` | 행 |
| E3 | #3·#5 | Observing·Closed·OrderPending·Active → 건너뜀 | 기계 상태 조건 | 행 |
| E4 | #4·#6 | 엔트리 없음·같은 시각 다른 읽기 → 오류 | 효과기 계약 | 유지:원장 |
| E5 | #7 · `on_timer` 1359 | 만료 → `EXPIRED` + `HORIZON_EXPIRED` 닫기 | `candidate.expire`(사건 = 봉 또는 시계) | 행 |
| E6 | #8·#9 | Triggered·비구동 → 건너뜀, 아니면 판정 | 기계 상태 조건 | 행 |
| E7 | `plan_decision` #1 | 필수 능력 막힘 → `DATA_NOT_READY` | `entry.blocked`(U = hold, 원인 = 능력·품질) | 행 |
| E8 | #2 | `assemble` → `step_entry` | `entry` 표(지금 K/entry.rs:136 표 그대로 이식) | 행 |
| E9 | #3 | Arm/Trigger 전 패밀리 거절 → `FAMILY_MISMATCH`/`DATA_NOT_READY family=UNRESOLVED` | `entry.family_gate` | 행 |
| E10 | #4 | Arm → 링크 후 ARMED 에서 같은 입력으로 한 번 더 | `entry` 표의 같은 틱 연쇄(Arm 행 뒤 재평가 = 해석기 규칙 '한 사건에 한 번 더') | 행 |
| E11 | #5 | Wait(DataNotReady) → `DATA_NOT_READY` | `entry.undecidable` | 행 |
| E12 | #6 | Wait(NotTriggered/Disarmed) → `ENTRY_NOT_TRIGGERED`, 표지 `ENTRY_HELD`·`ENTRY_CHASE_EXCEEDED`, 감시 접두 | `entry.not_triggered` + `record`(표지는 원자 설명에서) | 행 · 합침(M12: 표지 문자열 → 상태·원자) |
| E13 | #7 | Trigger → 진입 초안 + 링크 3개 + 기록 | `entry.trigger` → 효과기 | 행 |
| E14 | #8 | Invalidate → `THESIS_INVALIDATED` 닫기 | `entry.invalidate` → `candidate.close` | 행 |
| E15 | #9 · `weakened_link` 2045 | X 모형 대기 중 처음 깨짐 → `Weakened` 링크(상태 변화 없음) | `scenario.weaken_record` | 기록 행 |
| E16 | `marked_wait` | 표지가 바뀔 때만 행 | 효과기 중복 제거 | 유지:원장 |
| E17 | 표 K/entry.rs:136–165 | 상태 × 판정 → 행동·다음 | `entry` 표 | 행(원형) |
| E18 | 후속 고리 `mark_ordered`·`release_trigger`·`mark_active`·`release_order`·`close_candidate` | 등록부 이동 | `candidate` 행동(효과기가 등록부에) | 행 |
| E19 | `on_signal`·`on_scenario_facts`·`on_scenario_revision` | 발견·시나리오 붙임·개정 전달 | `candidate.discover`·`scenario.attach`·`scenario.revise` | 행 |
| E20 | 입력 칸 `assemble` 2580 · `scenario_slot` 2712 · `setup_slot` 2818 · `mom_slot` 2997 · `playbook_verdict` 3152 · `hold_verdict` 3329 | 진입 가드 입력: `level_respect`·`resistance_break`·`trigger_level_break_intraday`·`setup_arm/fire`(T1–T6)·플레이북 규칙(P:137)·추격 관문·`setup_x_broken`·`setup_hold` | 원자 공급(술어 목록 §6-5, 8f 와 이름 확정) · 플레이북 규칙 = 매개변수(플레이북·타이밍) | 행(원자) · 매개변수 |
| E21 | 추격 관문 P:299 | 시장성 규칙 발화 보류 close > 앵커(1 + cap) | 원자 `chase_ok`(앵커 = 매개변수) | 행 · 합침(M13: 계획 쪽 지정가와 한 정의) |
| E22 | `Judgement::judge` 2387 · `age_of` 2492 | 준비·나이(세션 시간) → 품질 | 원자 품질 계산(F) | 유지:계산 |
| E23 | 패키지 단위(653–661·723·665·1763–1815·1226–1241) | 구동 여부·가드 적재·신원·패키지 고장 격리·마지막 뷰 | 스케줄러·로더 | 유지:원장 |

**E 집계**(센 값): 23줄 — 행 17 · 유지:원장 4 · 유지:계산 1 · 기록 행 1. 겸한 표시: 합침 2 · 매개변수 1. 미대응 0.

## F. discovery.rs — 후보 생성·시나리오·개정

| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| F1 | 패키지 자격 F.1 | 구동 ∧ 규칙 ∧ 팩토리 짝 → 아니면 `FACTORY_RULE_MISMATCH` | 로더(표 적재 때 거부) | 유지:원장 |
| F2 | 신호 F.2(돌파·일봉 셋업·M15 셋업·모멘텀) | 살아 있는 감지 → 후보, 기록된 건너뜀 | `candidate.discover`(원자 `detection_live`·`candidate_open_for_identity` …) | 행 |
| F3 | `scenarios` 1160 #1 | M15 셋업: 일봉이 같은 쌍 → `SUPERSEDED_BY_D1`, 세션 끝 → `INTRADAY_SETUP_EXPIRED` | `scenario.intraday_end` | 행 |
| F4 | #2 | ScenarioReady → 개정 판정(F5) | `scenario` 표 | 행 |
| F5 | #3–#5 | Observing 만 → 종류별 구성 | `scenario.compose_*` 배정 | 행 |
| F6 | `compose` 돌파 F.4a | Unknown 대기 · 감지 끝 `DETECTION_ENDED` · 늦은 감지 `DETECTION_SUPERSEDED` · 입력 없음 대기 · 달력 모름 `CALENDAR_UNKNOWN` · 커널 거절 → `STRUCTURE_LOST(code)` · 만료 · 붙임 | `scenario.compose_breakout` 행(대기·닫기·붙임) + 팩토리 커널 | 행 · 유지:계산(커널) |
| F7 | `compose_setup` F.4b | 판정 없음 대기 · 쌍 없음 `SETUP_NOT_LIVE` · 늦은 감지 · 입력 대기 · V2 단계(AfterBreakout) · V1 기록(결정 h) | `scenario.compose_setup` | 행 · 유지:계산 |
| F8 | `compose_momentum` F.4c | 날짜 넘김 `MOM_SESSION_ENDED` · M1 레인 없음 · 첫 트리거 · 무효화 구조 · ATR 출처(M3/D1 폴백) | `scenario.compose_momentum` | 행 · 유지:계산 |
| F9 | `revise_setup` 1584 | BRK → BRK-PB(첫 개정·지지 아님·돌파 뒤 처음 참) | `scenario.brk_to_brkpb` | 행 · S7-7 행 2개(설계 §10)와 같은 기계 |
| F10 | `revise_to_support` 1678 | X 종가 이탈 → 다음 지지 개정(띠 없으면 개정 없음) | `scenario.next_support` | 행 |
| F11 | 커널 `revise_scenario`·`on_candidate_revised` | `NOT_REVISABLE`·`SCENARIO_REVISION_EXHAUSTED` | 유지(등록부 불변식) | 유지:원장 |
| F12 | 존 기계의 개정(매니지 `ZoneMemory.rev`) | 세 번째 쓰는 자 | `compose` 유도 → `scenario` 하나 | 합침(M7) |
| F13 | 닫기 표 F.6 | 이유·코드 | `scenario.close_*` 행 | 행 |
| F14 | 팩토리 상수·거절 F.7 | 22 코드 | 유지:계산 | 유지:계산 |
| F15 | 패밀리 F.8 | `classify_family_v0` | `candidate.family`(원자) | 행 |
| F16 | 수요 힌트 F.9 | atr·셋업 선·감시 거리 | hot_set 입력 | 범위 밖(수요 = 수집 순위, 매매 판단 아님) |

**F 집계**(센 값): 16줄 — 행 11 · 유지:원장 2 · 유지:계산 1 · 합침 1 · 범위 밖 1. 겸한 표시: 유지:계산 4. 미대응 0.

## G. plan.rs — 진입 관문·스타터·중재·지정가

| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| G1 | 0 계약 `batch_checks` 2786 · `prepare` 2343 | 묶음 계약 → `PlanError` | 효과기 계약 | 유지:원장 |
| G2 | `standing` 2614 | `STALE_DRAFT`·`ALREADY_ORDERED`·`EXPIRED_DRAFT` 건너뜀 | `gate.standing`(행 없음 = 건너뜀) | 행 |
| G3 | 1 registered | 이미 등록 → `MarkOrdered` 만 | `gate.registered` | 행 |
| G4 | 2 Account `block` 808 · `scope_block` 797 | 킬·일시정지·시계·draining·범위 킬 → `SAFETY_DENY` | `gate.account_block`·`gate.scoped_kill` | 행 · 합침(M8) |
| G5 | 3a 사용성 2489 | 자본 정책 지원 여부 | `gate.capital_policy` | 행 |
| G6 | 3b 사실 2560–2604 | 사실 없음·시장 불일치·척도·ADV 음수 → `DATA_NOT_READY` | `gate.facts` | 행 |
| G7 | 3c `instrument_gate` 2915 ①세션 | 정규 ∧ 60 s 앞 → `SESSION_CLOSING` | `gate.session`(진입 = 정규 − 60 s) | 행 · 합침(M4) |
| G8 | ② truth | `TRUTH_*` | `gate.truth` → Held(truth) 30 s(`gate` 상태) | 행 · 합침(M14: 문자열 규약 제거) |
| G9 | ③④⑤ | `INSTRUMENT_HELD`·`_WORKING`·`_TAKEN` | `gate.instrument_*` · `arbitration` 한 종목 한 요청(A7) | 행 |
| G10 | ⑥ | 위험 기반인데 손절 없음 | `gate.no_stop` | 행 |
| G11 | ⑦⑧ A11·A16 | `DISCLOSURE_*`·`DESIGNATION_*`(Replay 미관측 통과) | `gate.disclosure`·`gate.designation` | 행 · 합침(M9) |
| G12 | ⑨ 사건 나이 15분 | `DATA_NOT_READY` | `gate.market_stale` | 매개변수(행동 등급) |
| G13 | ⑩ 호가 상태 | `QUOTE_STALE/AHEAD/UNHEALTHY/ABSENT`(Replay `spread_unobserved`) | `gate.quote` → Held(quote) 30 s | 행 · 합침(M14) |
| G14 | ⑪ VI | `VI_ACTIVE`/`VI_RESUME_HOLD`(SAFETY) · `VI_UNKNOWN`(DATA) | `gate.vi` | 행 |
| G15 | 4 Size `size` 3076 · `below_threshold` 3104 · `size_tiered` 3153 | 등급 D·점수 칸 없음 거절, 추격 지정가 불가·지정가 ≤ 손절·폭 초과 거절, 위험 예산 1R < 1주, 등급 단계 A×1.25·B×1·C×0.75(D×0.5 는 진입 없음 → 기록용) | `gate.size`(계산 = 유지:계산, 등급 단계 = 매개변수 표) | 행 — 등급 단계는 승인된 상대 분배(K1 해소) |
| G16 | 5 Liquidity | ADV 1 %·종목 상한(스프레드·RR 은 기록만) | `gate.size` | 행 · 합침(M11) |
| G17 | 4T TargetWeight `size_tranche_one` 4328 | … 항상 `ACCUMULATE_UNMANAGED` | `gate.capital_policy`(ACC 관리 없음) | 행 |
| G18 | 6a 출구 예산 | `OUTBOX_BACKPRESSURE` | `arbitration.outbox` | 행 |
| G19 | 6b 중재 A:937 | 현금·대기 노출·종목 집중·섹터 집중 → `CAPITAL_DENY` | `arbitration` 표(요청 행렬 순서) | 행 |
| G20 | 7 `entry_plan` 6028 | 주문 계획 | 효과기 | 유지:원장 |
| G21 | `grade_order` 1829 · 재번호 2102–2105 | (등급, −점수, 점수 없음, 진입 키) | `arbitration` 순서 행 | 행 · 설계 §10 A7(한 중재) |
| G22 | 지정가 규칙 1568 · `chase_anchor` 4445 · `chase_archetype` 552/593 | 셋업/아키타입/패밀리 추격 상한, BRK-PB 앵커 E + ATR/2 | 수준 함수 `chase_limit(anchor, cap)`, 앵커·상한 = 매개변수(플레이북·타이밍·패밀리) | 유지:계산 · 매개변수 |
| G23 | `plan_starters` 4849 단계 1–7 | `STARTER_STALE`·`INELIGIBLE`·`REFUSED` | `gate`(스타터 = 요청 종류) + `arbitration` 하나(A7) | 행 · 합침(M15: 스타터 따로 중재 → 한 중재) |
| G24 | `prepare_starter` | 스타터 정책·`takes_starter` | 매개변수(패키지·타이밍) | 매개변수 |
| G25 | 상수 G.5 | 위험 예산·폭·ADV·스프레드·상한·창·배수(기록만)·등급 | 매개변수 표 | 매개변수 |

**G 집계**(센 값): 25줄 — 행 19 · 매개변수 3 · 유지:원장 2 · 유지:계산 1. 겸한 표시: 합침 7 · 매개변수 4 · 결정 필요 1(K1). 미대응 0.

## H. runner.rs·hot_set.rs

| # | 지금 | 동작 | 표·행 | 처리 |
|---|---|---|---|---|
| H1 | `tick` 5977–6352 단계 순서 | 입력 → 계좌 → 회사행동 → 관리(신규 위험 전) → 발견 → 스캔 → 스타터 → 진입 → 커밋 → 미리보기 | 스케줄러(얇게) | 유지:원장 |
| H2 | `exits_first` ~6036 | 커밋 거절 뒤 다음 틱은 청산·취소만 | 원자 `exits_first`(계좌 축) → `gate.account_block` | 행 |
| H3 | `manage_step` 11159 배정 | 공시 → 봉 → 체결가 → 연장 → 종가 판정 → 계좌별 시계·킬·drain → 사람 | §3-1 표 + 스케줄러 | 행 |
| H4 | `absorb` 9138 | `ManageOutput` → 스캔·등록부·보고 번역 | 효과기(후보 이동은 `candidate` 행동으로 직접) | 합침(M16: `CandidateMove` 번역 층 제거) |
| H5 | `refused_today` 9784 | 오늘 거절된 후보는 다음 세션 전 재진입 없음 `ENTRY_REFUSED_THIS_SESSION` | `gate` 상태 Refused(오늘) | 행 |
| H6 | 계좌별 초안 거르기 9843–9879 | 시장·본진입·truth 보류·`NOT_TRADABLE` | `gate`(계좌 축) | 행 |
| H7 | `paper_cash` 3268 | 모의 신규 위험 준비 코드들 | 원자 `paper_new_risk_ready`(계좌 축) | 행 |
| H8 | `hold_for_truth` 4405 | 계획 거절 **문자열 접두**로 30 s 보류 | `gate` Held(truth/quote) | 합침(M14) · 설계 §10 A8 |
| H9 | 감시 표지 10014–10052 | `SCORE_BELOW_THRESHOLD`·`SCORE_COVERAGE_LOW` 접두 → `WATCH_BELOW_THRESHOLD` | `candidate` 상태 Watching(점수 미달) | 합침(M12) |
| H10 | `mark_ordered`/`open_entry` 10032–10120 | 허가 → 주문 표시·lot 열기, 실패 → 해제 `PLAN_WITHOUT_DRAFT` | 효과기 | 유지:원장 |
| H11 | `release_unplanned` 4542 | 재시작 때 미등록 Triggered → WATCH `TRIGGER_UNPLANNED_AT_RESTART` | `candidate.restart_release` | 행 |
| H12 | `starter_lots` 10589 | 후보 닫힘 → `on_candidate_closed` · 트리거 → 본진입 · Shadow 미처리 → `MAIN_ENTRY_REFUSED` | `ladder.main`·`ladder.scenario_closed` | 행 |
| H13 | `plan_account_starters` 10827 | 스타터 거르기 + 띠 사전 거르기 | 원자 `in_starter_band`(한 정의) | 행 · 합침(M17: 띠 판정 세 벌) |
| H14 | `gate_kr/us_discoveries` 9457/9537 | 유니버스 관문 | `candidate.universe_gate`(시장 매개변수) | 행 |
| H15 | `judge_watch`/`watch_claims` 7316/7259 | HOT 감시 목록 | 수집 수요 | 범위 밖(수집 순위) |
| H16 | `gates()` 11754 | `ManageGates` 조립: A11·A16 복사·경고 동결·모의·CA·`new_risk_block` 우선순위·`order_capable`·`extended_orders`·`unquoted_adds`·`sell_ceilings` | 원자 공급(계좌·종목 축) | 행 · 합침(M8·M9) |
| H17 | hot_set `demand_with` 377 | 수요 이유 순위 | 수집 순위 | 범위 밖(매매 판단 아님 — 무엇을 받아 볼지의 순위, 표의 원자가 아님. `starter_in_band` 만 M17 로 공유) |

**E–H 를 표로 쓴 자리(S4g–S4k)**: E(스캔·진입) → `entry.toml`(E7–E14, E17) · `candidate.toml`(E2·E5·E18) · `scenario.toml` s7(E15). F(발견) → `candidate.toml`(F2·F3·F5–F8, 구성 결과 `compose_outcome`) · `scenario.toml`(F9·F10·F12). G(계획) → `gate.toml`(G2·G3 = 0행 건너뜀 · G4–G17 · G23 스타터) · `arbitration.toml`(G9 INSTRUMENT_TAKEN · G18·G19·G21). H → `gate.toml`(H5 RefusedToday · H8 Held · H9 점수 거절 행이 `WATCH_BELOW_THRESHOLD` 로 해제) · `candidate.toml`(H11 · H14). 행 단위 대조는 S6 에서 지울 때 한 줄씩 한다.

**H 집계**(센 값): 17줄 — 행 10 · 합침 3 · 유지:원장 2 · 범위 밖 2. 겸한 표시: 합침 5. 미대응 0.

**전체 집계**(A–H 표 줄을 스크립트로 센 값; 한 줄이 조사 표의 여러 줄을 묶기도 한다 — 예 A.6 D1 = `on_*` 13개): 294줄 — 주 처리 행 210 · 유지:원장 32 · 유지:계산 10 · 매개변수 13 · 의도적 제거 12(K3 11 + ⑥.6) · 기록 행 6 · 합침 6 · 범위 밖 3 · 의도 1 · 기록 추가 1. 겸한 표시까지: 합침 35(M1–M19, M19 는 행 단위 대조 대기) · 매개변수 23 · 의도 3 + I4(§J). **조사한 범위 안에서 미대응 0** — 조사하지 않은 파일은 §N(일부는 10-14 에 읽어 행으로 옮김).

## I. 관문 사슬 하나 — 합침과 매개변수 (리드 10-14: "하나로 합친다, 사건 성격에서 나온 차이만 매개변수")

지금은 같은 관문 집합을 여러 순서로 확인하는 곳이 일곱 군데다: `Judge::hold` · `mark_step` · `ext_step` · `fallback_in` · `reissue_step` · `protect_step` · `disclosure_step` · `early_exit`(+ `add_gate` · plan `instrument_gate` · `pyramid_gate`). 새 구조는 **한 순서**로 확인한다. 각 행은 적용 등급만 다르다. 등급 = P 보호 매도 · D 재량 매도 · R 감축 · S 상향 · A 불타기·다리·본진입 · E 신규 진입.

| 순 | 행 | 적용 | 코드 | 매개변수(축) |
|---|---|---|---|---|
| 1 | `gate.contradicted` | P D R S A | LOT_CONTRADICTION | — |
| 2 | `gate.unknown_recovery` | P D R S A | UNKNOWN_RECOVERY | — |
| 3 | `gate.exit_decided` | A | SCENARIO_INVALIDATED | — |
| 4 | `gate.unknown_buy` | A | UNKNOWN_BUY | — |
| 5 | `gate.session` | 전부 | SESSION_CLOSED · SESSION_CLOSING(E) · EXT_SESSION_ORDER_UNSUPPORTED(연장) | 창: P D R = 매칭 창, S = 관리 창, A·E = 정규 − 60 s, 연장 사건 = 그 세션 창 ∧ 계좌 연장 주문 |
| 6 | `gate.data` | D R S A(피라미드) | DATA_NOT_ACTIONABLE | P 는 가격 이탈 행의 U 행이 받는다(시한 무장) |
| 7 | `gate.ca_pending` | P D R | CORPORATE_ACTION_PENDING | — (I4) |
| 8 | `gate.account_block` | A E(D R 은 draining 만) | DRAINING · NEW_RISK_BLOCKED · SAFETY_DENY | 원인 = 타입(킬·일시정지·시계·draining·exits_first·모의) |
| 9 | `gate.lot_kill` · `gate.scoped_kill` | A E | NEW_RISK_BLOCKED · KILL_SCOPE_ENGAGED | — |
| 10 | `gate.capital_policy` · `gate.facts` | E | SAFETY_DENY · DATA_NOT_READY | — |
| 11 | `gate.truth` | D R A E | TRUTH_NOT_FRESH · TRUTH_* | E 는 Held(truth) 30 s(TRUTH_DIVERGED 제외) |
| 12 | `gate.instrument_held/working/taken` · `gate.no_stop` | E | INSTRUMENT_* | — |
| 13 | `gate.disclosure` · `gate.designation` | A E | DISCLOSURE_* · DESIGNATION_* · DISCLOSURE_WARN_FREEZE | Replay 미관측 통과 = 계좌(모드) 축 |
| 14 | `gate.market_stale` | D R A E | STALE_ESCALATION · DATA_NOT_READY | 문턱: D R = 30분, A E = 15분 |
| 15 | `gate.quote` | D R A E | QUOTE_UNUSABLE · QUOTE_* | 요구: D = 있음 ∧ 씀, R = 씀, A = 씀(없음 통과; 피라미드 = 호가판 필요, Replay 예외), E = 있음 ∧ 신선 ∧ 건강 ∧ 미래 아님(Held(quote) 30 s, AHEAD 제외) |
| 16 | `gate.vi` | A E | VI_ACTIVE · VI_UNKNOWN · VI_RESUME_HOLD | — |
| 17 | `gate.exit_working` | P D R A(피라미드) | EXIT_WORKING | P: `cancel_first`(같은 계좌·종목 모든 lot 의 일하는 **감축 지정가**만 취소 요청, manage.rs:6834) 후 대기 — 시장가 전량 청산이 일하면 그 주문이 lot 을 닫는다. 사람 명령은 일하는 청산에 묶음. |
| 18 | `gate.backoff` | P | REISSUE_BACKOFF | — |
| 19 | `gate.cash` · `gate.reducer_dry_run` · `gate.add_live` · `gate.size*` | A E | CASH_SHORT · ADD_REFUSED · ADD_LIVE · LIQUIDITY · NOTIONAL_CAP · CAPITAL_DENY … | — |
| 20 | `gate.ledger` | P D R | LEDGER_BEHIND(escalate) | P: ledger ≤ 0 이면 시한 유지·대기 |

모든 관문은 AND 다. 그래서 순서를 하나로 바꿔도 **보류냐 통과냐는 같다.** 달라지는 것은 둘 이상이 동시에 막을 때 남는 코드뿐이다(기록). 부수 효과가 걸린 자리는 세 곳이다(시한 무장 · `cancel_first` · 30 s Held). 그 셋은 아래처럼 지금 동작을 지키도록 순서를 골랐다. 지키지 못하는 하나는 I4 로 따로 둔다.

| Mn | 합침(우연히 갈라진 것) / 매개변수(사건 성격) | 지금 | 새 | 결과 차이 |
|---|---|---|---|---|
| M1 | 합침: contradicted·unknown_recovery 위치 | 보호 사슬 넷 = contradicted → matching → unknown; `mark_step` = 맨 위; `ladder_step` = 조용히 끝 | 1·2 맨 위, 모든 등급 | 둘 다 막힐 때 남는 코드만 다름. `ladder_step` 은 보류 기록이 생김(기록 추가) |
| M2 | 매개변수: 연장 사건은 창·주문형 확인이 먼저, 봉 품질·정규 매칭 창이 없음. 사람 명령·공시는 자료 관문 없음 | `ext_step` 자체 순서 · `protect_step`/`disclosure_step` 자료 관문 없음 | 5 의 창 = 사건 축, 6 의 적용 등급에서 P 제외 | 없음 |
| M3 | 합침: CA 대기 위치 | `Judge::hold` 3번째(EXIT_WORKING 전) · 체결가·대체·연장·사람·공시 경로 = 발송 때 `emit_exit`(manage.rs:7091–7105) — `cancel_first`·대기 뒤 | 7(일하는 매도 확인 전) | **I4** |
| M4 | 합침: 세션 창 행 하나 | `add_gate` #3 + #12 두 번, plan `SESSION_CLOSING`, manage `SESSION_CLOSED`, 회수 `*_WINDOW_CLOSED` | 5 한 행, 창 = 등급 매개변수 | 코드 철자는 84 레지스트리에서 정리(지금 코드 유지) |
| M5 | 합침: Accumulate 보류 | `bar_step` 기록, `mark_step` 무기록 | 한 행이 둘 다 기록 | 기록 추가 |
| M6 | 합침: "다리 남음" 술어 셋(`legs_waiting` {Planned,Working} · `ladder_legs_done` 부정 {Planned,Working,CancelPending} · `invalid.legs_open` {…,CancelPending}) | 세 집합 | 원자 둘로 정리: `legs_live`(Planned·Working·CancelPending), `legs_waiting`(Planned·Working). 쓰는 곳은 지금 집합 그대로 | 없음(집합 보존) |
| M7 | 합침: 시나리오 개정 쓰는 자 셋(discovery 커널 · 존 `ZoneMemory.rev` · 개정 링크 사슬) | 셋 | `scenario` 기계 하나, 존 전이에서 `compose` 가 유도 | 개정 번호 체계 하나(재생 비교에서 옛 `zone:<scenario>@rev` 링크 키 → 새 키 대응표로 뺌) |
| M8 | 합침: 신규 위험 차단 | 러너 `new_risk_block` 문자열 · plan `PlanAccount::block` · `add_gate` #4–6 · `exits_first` · 모의 | `gate.account_block` 원인 타입 하나 | 없음 |
| M9 | 합침: A11·A16 | plan `instrument_gate` ⑦⑧ + 러너 `gates()` `add_blocks` 복사 | `gate.disclosure`·`gate.designation` | 없음 |
| M10 | 합침: 100 bp 띠 | `LEG_ARMING_BAND_BP`(manage 690) = `T4_BAND_BP`(setup_entry) | 매개변수 하나 | 없음 |
| M11 | 합침: ADV 1 %·종목 상한 30 % 계산 세 벌 | plan ×2 · `pyramid_size` · 중재 `INSTRUMENT_CONCENTRATION` | 크기 함수 한 벌(유지:계산), 중재 행은 그대로 | 없음 |
| M12 | 합침: 표지 문자열의 상태(`WATCH_BELOW_THRESHOLD:` 접두·`ENTRY_HELD`·`ENTRY_CHASE_EXCEEDED`) | `starts_with` 로 판정 | `candidate`/`entry` 상태와 원자 설명 | 없음(표지 코드는 기록으로 그대로 남김) |
| M13 | 합침: 추격 상한 두 길(스캔 발화 보류·계획 지정가) | 둘 | 원자 `chase_ok` 와 수준 함수 `chase_limit` 이 같은 앵커·상한 매개변수를 읽음 | 없음 |
| M14 | 합침: truth·quote 보류 문자열 규약 | plan 이 쓰고 runner 가 접두로 읽음 | `gate` Held 상태(타입) | 없음 · 설계 §10 A8 |
| M15 | 합침: 스타터 별도 중재 | `plan_starters` 따로 | `arbitration` 하나(A7) | 설계 §10 A7 의 결정 차이 |
| M16 | 합침: `CandidateMove` 번역 층 | manage enum → runner `absorb` switch | `candidate` 행동 직접 | 없음 |
| M17 | 합침: 스타터 띠 판정 세 벌 | runner·plan·hot_set | 원자 `in_starter_band` 하나(hot_set 도 같은 함수 사용) | 없음 |
| M18 | 합침: 데스크의 별도 스타터 판정 | `symbol_plan.rs:3466` `decide_starter`(등급·출처·과열 관문 — 런타임은 결정 h 로 기록만) | 데스크는 `JudgeView` 의 스타터 판정을 그림(84). `decide_starter` 의 관문 부분 제거 | 데스크 표시가 봇 판정과 같아짐(지금은 다를 수 있음) |
| M19 | 합침: 크기 함수 여섯의 거절 분기 | `size_*` 마다 같은 종류의 거절을 각자 반복(§N) | `gate.size` 거절 행 한 묶음, 변형 = 매개변수 | 함수별 순서 대조 뒤 확정(구현 단위) — 동시에 두 거절이 걸릴 때 남는 코드만 다를 수 있음 |

**표로 쓴 것(S4f, `strategies/judge/gate.toml`)**:
- 개체 = 요청 하나. 등급 술어(`class_protective`·`_discretionary`·`_reduce`·`_raise`·`_add`·`_pyramid`·`_entry`·`_starter`)가 행의 적용을 정한다. 관리 요청은 `hold(지금 HoldReason)`로 멈추고, 진입 요청은 `record(지금 조건 코드)`로 거절된다. 진입 거절은 효과기가 트리거를 해제하고, 스타터 거절은 `STARTER_REFUSED(<코드>)`로 쓴다(`plan_starters` 그대로). 정의되지 않은 원자로 멈춘 행(truth 미독·시장 사건 없음)도 같은 방식으로 멈추고 원인을 남긴다.
- 상태: Requested · HeldTruth · HeldQuote(트리거를 `TRUTH_HOLD_NS` 동안 붙잡음 — truth LAPSED·MISSING·RECOVERING, quote ABSENT·STALE·UNHEALTHY; 스타터는 붙잡지 않음) · RefusedToday. **확인한 사실**: 지금 `entry_refusals` 는 계획 거절이 아니라 **거래소가 그 lot 자신의 진입 주문을 거절**했을 때(`CandidateMove::EntryRefused`, manage.rs:8832)만 기록된다. 그래서 계획 거절은 머무는 상태가 아니다.
- truth·quote·VI 는 8f 의 상태 코드 값(`truth_state`·`quote_state`·`vi_state`)으로 받는다. 불 술어(`truth_fresh`·`quote_usable`·`vi_active`·`vi_recent`·`vi_clear`…)는 술어 목록에 한 번만 정의한다. 그래서 같은 사실에 쓰임마다 다른 U 의미(관문의 보류 / 회수 시계의 '모름 = 아님')를 줄 수 있고, 지금 코드(TRUTH_LAPSED 등)도 그대로 남는다. `market_fresh` 는 8f 의 열 그대로다(문턱 = 등급 좌표, D R 30분 · A E 15분).
- 여기 없는 것: 다리·본진입의 reducer 건식 실행과 그 뒤의 현금(`emit_add` — 효과기가 reducer 거절을 같은 코드로: `NoAddQuantity` = 다리 버림 / 본진입 `MAIN_NO_BUDGET` 해제, 그 밖 = `ADD_REFUSED`, 현금 = `CASH_SHORT`·프로필 다리 부분 재요청). `INSTRUMENT_TAKEN`(한 틱 한 종목 = `arbitration`, A7). 요청 증거 표지(`spread_unobserved`·`vi_unobserved`·`designation_unobserved`·`rr_below_floor`·`spread_above_cap` = 효과기가 요청 링크에). 피라미드가 g19w 에 닿거나 통과하면 `ladder` 의 `pyramid_armed` 가 계획을 먼저 회수한다.
- 원장(20): 보호 매도는 원장까지 잘려 나간다. 원장 0 이면 조용히 대기하고(기록 없음, 시한 유지), `LEDGER_BEHIND` 는 한 번만 escalate 된다(지금 `ledger_check`).
- 진입 크기 거절은 M19 대로 가족 행 넷(`SAFETY_DENY`·`CAPITAL_DENY`·`LIQUIDITY_DENY`·`DATA_NOT_READY`)이고, 조건 문자열(STOP_TOO_WIDE 등)은 세부다. 코드별 행은 S6 에서 함수별 순서를 대조한 뒤 나눈다.
- 84 등록 필요(owner gate): 새 코드 `SESSION_NOT_REGULAR`·`SESSION_UNKNOWN`·`NO_PRICE_STOP`(SAFETY_DENY 가족)·`FACTS_MISSING`·`ADV_NEGATIVE`(DATA_NOT_READY 가족). `same_as` 연결: `PROTECT_CANCEL_FIRST`(ladder)·`EXT_SESSION_ORDER_UNSUPPORTED`(extended)·`SAFETY_DENY`·`CAPITAL_DENY`·`LIQUIDITY_DENY`·`DATA_NOT_READY`(no_trade). 한 코드를 관리 보류와 진입 거절에 함께 쓰는 것(DRAINING·NEW_RISK_BLOCKED·TRUTH_NOT_FRESH·STALE_ESCALATION / DISCLOSURE_*·DESIGNATION_*·PAPER_NOT_TRADABLE)은 행의 동사가 행선지를 정한다(hold = 보류 기록, record 진입 = no-trade 행).

## J. 의도된 변경 (재생 비교의 설명 목록)
| In | 무엇 | 근거 | 재생에서 보이는 차이 |
|---|---|---|---|
| I1 | ③ 손절 > 강한 존 거부 익절(같은 봉) | 보호 우선(설계 §3-1, 리드 10-14 동의). 지금은 존 익절 시장가 전량 매도가 먼저 나가고 ③ 은 `EXIT_WORKING` 으로 기다린다(`cancel_first` 는 시장가 `Exit` 를 취소하지 않음) → lot 은 익절 주문으로 닫힘. | 같은 전량 매도가 보호 사유·보호 관문으로 나감(사유 코드 차이, 익절이 재량 관문에 막혔을 틱의 차이) |
| I2 | 실패 돌파 > 격자 ⑥ 익절·부분 익절 | 보호 우선(리드 10-14 동의) | 같은 봉 부분 익절 대신 실패 돌파 전량 보호 매도 |
| I3 | 실패 돌파가 보호 사슬 하나를 씀(`cancel_first` + `REISSUE_BACKOFF`) | 리드 10-14 동의 | 일하는 감축 지정가(④⑤ 익절)가 있을 때 계속 보류하는 대신 취소 요청 → 취소 뒤 보호 매도. 보호 매도 거절 뒤 물러남. |
| I4 | CA 대기(`sell_ceiling ≤ 0`)를 일하는 매도 확인 **앞**으로(모든 보호 경로) — **리드 10-14 동의**. 계약 시험 불변식: "보호 결정이 난 lot 은 다음 틱까지 반드시 (보호 매도 일함) 또는 (CA 대기 + 원인 기록)" | M3. 지금 체결가·대체·연장·사람·공시 경로는 매도가 일하면 먼저 `cancel_first` 로 감축 지정가를 취소 요청하고 기다린다. 취소가 끝난 다음 판정에서 `emit_exit` 가 CA 로 보류하므로 **감축 지정가는 사라지고 보호 매도도 없다.** `Judge::hold` 경로(봉 ③·실패 돌파)는 이미 CA 를 먼저 본다. | 모서리 사례(일하는 감축 지정가 ∧ 천장 0 ∧ 보호 발화)에서 감축 지정가를 취소하지 않고 CA 보류 |
| K2 | 옛 ③ 종가 확인의 f64 0.5 % → 정수 50 bp | 리드 10-14 승인 | 정확히 경계인 체결가에서만 판정이 다를 수 있음 |
| (추가) | 기록 추가: `ZONE_TP_GIVEN_UP`, 피라미드 거절 사유(11 코드), Accumulate·`ladder_step` 보류 기록 | 결정 불변, 설명만 늘어남 | 기록만 |
| (의도적 제거) | `ladder_step` 의 X 모형 다리 만료(TTL·Horizon) | 리드 10-14 확정, 근거 정민님 10-06 "보유 시간 폐기·구조로 관리". 태그에서도 실행 불가(11726–11733 이 qty ≤ 0 이면 돌아가고 11760–11765 의 만료는 ¬holding 을 요구). 보유 전 시간 경계 = `candidate` HorizonExpired, 보유 중 다리 = 구조로만. S6 에서 분기와 모듈 문서 458 문장 삭제 | 없음(태그도 실행하지 않음) |

### J-S6. S6 host 재배선에서 생긴 태그 대비 차이 (de, 10-14 — 정본 목록은 STAGE-BOUNDARIES §7)
결정 열(주문 방향·수량·지정가·세션, 손절선, 불타기, 청산, 시한 무장, lot 상태)과 기록 열(보류·거절 코드·시점)을 나눠 대조한다. 아래는 별도 표시가 없으면 기록 열 차이다.

| id | 바뀜 | 근거 |
|---|---|---|
| J-S6-1 | 묶인 lot(contradicted·UNKNOWN_RECOVERY)의 체결가 사건 기록. 보유·비청산 lot 은 (LATTICE, 사유)를 구간당 1회 기록하고 판단하지 않는다(태그와 같음). EXIT_BY_AVG 재시도가 같은 사유를 EXIT_BY_AVG 원인으로 한 번 더 남기던 기록은 사라진다. | 합침 M1(A.3 M2) |
| J-S6-2 (결정 열: lot 상태) | 손절 이탈 + LIVE-12 잠정 자본행위로 매도 상한 0. 이제 reducer 사건 전에 gate g7 이 CORPORATE_ACTION_PENDING 으로 보류한다 → lot 은 OPEN 에 시한만 무장된 채 남는다. 태그는 EXITING 인데 매도가 없는 상태였다. | 합침 M3(A1.3), 태그 결함 |
| J-S6-3 | 1R 없는 lot 의 봉 위 손절 이탈. 이제 매도 진행 중·물러남 관문을 먼저 지난다(체결가 경로 순서). 시한 무장은 같다. | 사건별 순서 하나로(gate g20i 마지막) |
| J-S6-4 | LEDGER_BEHIND 확대를 다른 관문 보류 중에도 기록한다(구간당 1회). | gate g20x 독립 행 |
| J-S6-5 | 재량 매도에서 broker truth·시장 사건 나이를 읽지 못하면 UNJUDGED 보류(원인 명시). 태그는 TRUTH_NOT_FRESH·STALE_ESCALATION 이었다. 매도하지 않는 결정은 같다. | 모름 ≠ 정상(AGENTS §3) |
| J-S6-6 | 같은 체결가에서 x6·x8 매도를 사다리 철회보다 먼저 판단한다. 매도가 진행 중 매수를 회수하는 결과는 같다. | 기계별 판단 → compose |
| J-S6-7 | 조건이 바뀐 재발행 물러남을 lot 의 첫 보호 요청에서 해제한다. 해제 조건은 같다. | backoff_holds 를 관문 입력으로 |
| I5 (결정 열, 보호 쪽으로만) | 손절 이탈의 1R 대기(g20i)에서 기하를 모르면(가격 없음·넘침) 보호 매도가 통과하고 UNKNOWN_PASSED 를 남긴다. 기하를 알고 양의 R 이 없으면 태그처럼 보류한다. | 성질 12(리드 10-14, AGENTS §2) |

### J-S6 실현 메모 (표 초안 결함 = 태그대로 되돌림, 재생 차이 없음)
- **exit x3/x3a/x3u → x3 하나 + gate g6p·g20i**: 원가격 ≤ 손절 ∧ 보유 ∧ 비청산 ∧ 비ACCUMULATE ∧ 시세 의심 아님(`price_suspected`). 보류(자료 불량)와 1R 대기는 매칭 창 뒤의 관문 행이다(mark_step 순서). x2 도 의심 체결가에서는 판단하지 않는다.
- **옛 기반 체결가·봉(A.2 S2·A.3 M5 `*.rebase_skip`)**: 스케줄러가 건너뛴다. 행이 아니다. x6 의 `mark_before_rebase` 원자는 지웠다.
- **ACCUMULATE(A.2 S7·A.3 M3)**: 봉 스케줄러가 NO_STOP_ACCUMULATE 를 기록한다. pm.a1 행은 지웠다. 체결가에서는 x3 의 `NOT accumulate_lot` 로 거른다.
- **관측 갱신(A.2 S10·S12·S15·S21)**: `pm.observe`·`pm.focus_note`·`pm.pb.mom_freeze`·`pm.pb.breakout_freeze` 를 행으로 만들지 않고 host observe 단계(유지:계산)로 둔다. 순서가 결정에 영향을 준다(high_water 와 streak 는 행렬 전, 돌파 봉 고정은 x4 전).
- **x4·x5 의 봉 조건**: 태그 bar_step S22·S23 의 `judge.session_ok && actionable(quality)` 를 원자 `bar_judgeable` 로 되살렸다(그 밖의 봉에서는 발화 없음 → S25 공급, 태그와 같음). 가격 공급 조건은 태그 그대로다(무장 불가 품질·매칭 밖 이탈은 공급하지 않음 — STAGE-BOUNDARIES §3).
- **pm.b4**: `pb_risk_defined` 를 붙였다(playbook_stop 은 위험이 미정이면 아무것도 제안하지 않음).
- **designation_unknown / designation_unobserved**: 8f 코드 5개(UNKNOWN·NO_SOURCE·NO_OBSERVATION)에 맞추고, g13d·g13ed 에 재생 면제를 넣었다(plan.rs gate 3 · runner 불타기 차단).
- **보유 lot 은 행렬 하나에 개체 하나**: position-id 순으로 처리한다. gate 는 앞선 lot 의 효과(진행 중 매도·틱 현금)를 본다(Work 그대로). 64-폭 열은 스캔에서 쓴다.
- **존·무효화 올림**: 옛 `PlaybookStop` 의 '더 높으면' 접착이 bar_step 과 함께 사라졌다. 존·무효화 절에서 행으로 되살린다. 그 절의 효과기 규칙(리드 F-3): 올림 수준이 U 인 행은 record·freeze 도 하지 않는다.

## K. 결정 필요
| Kn | 무엇 | 지금 | 결론 |
|---|---|---|---|
| K1 | plan.rs 등급 단계 A×1.25 · B×1.0 · C×0.75 · D×0.5 가 위험 예산에 곱해짐(`tiered` 4075) | 적용 중 | **해소(리드 10-14): 그대로.** 결정 h(10-13 03:0x)의 '감액 곱수'(겹겹 감액)와 다르다. 정민님이 §19 ④(10-13 17:0x, owner-decisions; 표 = `plan/impl/TRADING-PIPELINE.md` §19 ④ 433행)에서 "좋은 종목에 더 싣는 상대 분배가 맞음"이라 답한 승인된 상대 분배다. D×0.5 는 진입이 없으므로 '진입했다면' 기록용만. 판단 층은 등급 단계를 매개변수 표로 옮긴다. |
| K2 | ③ 종가 확인(비 X lot) `decide_support_lost` 가 f64 와 리터럴 0.5 % | 적용 중 | **해소(리드 10-14 승인)**: 정수 50 bp 매개변수. 정확히 경계인 값만 다를 수 있다 → 재생 설명 목록(§J)에 넣음. (K3 이 V1–V3 퇴역으로 정해지면 이 행 자체가 사라진다.) |
| K3(승인) | V1–V3 격자 전용 단: ③.4 giveback · ③.43 구조 트레일 · ③.5 본절 무장 · ④ TP1 · ⑤ TP2 · ⑥ 러너 트레일 · ⑦ 보유 한도 · ⑧ 시간 손절 · ⑥.5 `propose_pyramid` · 옛 ③ 종가 확인 `CLOSE_CONFIRM_BREAK`(V1·V2) · US `TARGET_REACHED`(사다리 없는 판) · `LadderStage` 전진 | `policy_ref` 실측: V1–V3 = S04_SWING_BREAKOUT 1.0.0–1.3.0 뿐(저장소 패키지 35판 중 4판). live `C:\stock\etc\deploy.toml`(읽기 전용, 판 이름만) 배포 8판 = 전부 `SWING_PM_V4`. 정민님 10-06 "TP1/TP2·시간 청산·giveback 폐지"(TRADING-PIPELINE §19 ① 근거 칸) | **승인(리드 10-14)**: 퇴역 = 새 실행 적재 거부만. 조건 확인(10-14, 읽기 전용 조사 + live 읽기): **옛 기록을 읽는 경로는 패키지 적재를 요구하지 않는다** — 데스크 이력(`runtime/read.rs`·`review.rs`·`measure.rs`·attribution·`analysis/bot.rs`·`chart/setups.rs`·`setup_screen.rs`)·연구·시험 내보내기·no-trade 라벨은 행의 문자열(strategy_id·version·package_id)만 읽는다. 패키지를 적재하는 곳은 (1) 활성 판 복원(`store.rs` `restore_members` 702–748 — 부팅·데스크 `scenario.rs:215`): 활성 판의 **모든** 구성원을 `load_spkg` 로 다시 컴파일한다(RETIRED 표시와 무관) → 퇴역 판은 활성 판에 **없어야** 한다. live runtime.sqlite 의 활성 판 = revision 2(9 구성원, S04_SWING_BREAKOUT 1.5.1) — 퇴역 판 없음. (2) `stockctl packages rollback --to-revision N`: 퇴역 판이 든 옛 판(live revision 1)으로는 되돌릴 수 없게 된다(운영자 몫, 기록 읽기 아님). (3) 반사실 라벨러(`runner.rs:5519`·`counterfactual.rs:1489`): 활성 구성원만 읽으므로 그 판 후보는 지금도 `PACKAGE_NOT_LOADED` — 퇴역으로 달라지지 않음(그 후보들이 200일 동안 500행 묶음에 다시 들어가는 기존 비효율은 별도 항목). (4) `symbol_plan.rs:pinned_package` 5321–5362: 비활성 판에 고정된 **열린** 후보만 — 없음(283 전부 CLOSED). 구현 규칙: 퇴역 목록은 코드 상수(`stock_strategy` 등록부, 예 `RETIRED_PACKAGE_VERSIONS`)로 두고 패키지 디렉터리는 그대로 둔다(릴리스 묶음 해시 `package_set_hash` 불변). 등록부는 퇴역 판의 활성화·되돌리기를 `PACKAGE_RETIRED` 로 거절한다(검증 실패 대신 이유를 밝힘). 전 판 컴파일 시험은 퇴역 목록을 명시해 뺀다. 옛 toml 을 `include_str!` 하는 시험(`symbol_plan/tests.rs:19-23`·`scenario.rs:2496`)은 배포 판으로 바꿔 같은 계약을 시험한다. 표시 상수 `symbol_plan.rs:209 LADDER_PACKAGE_VERSION = "1.1.0"` 은 84 확인. 운영 파일 `deploy/operator.example.toml:26`(S04 1.0.0)은 예시 갱신. live 는 runtime 세대 21 이므로 설치 때 21 → 26 사슬 이전이고 리허설은 그 사슬 전체를 덮는다. 조사 원본: scratch `inventory/retire-readers.md`. live 확인(리드): 그 판의 열린 포지션 0, 후보 283 전부 CLOSED, 기록 candidate_record 283 · no_trade 1,268 · decision_tape_link 1,099 · trial_registry 6. 원래 제안: S04_SWING_BREAKOUT 1.0.0–1.3.0 을 퇴역 판으로 표시하고(등록부가 적재 거부, 전 판 컴파일 시험은 퇴역 목록을 명시해 뺀다), 위 단들은 의도적 제거(근거 10-06 + 배포 0). 표로 옮기는 비용은 작지만 '배포되지 않는 폐지 규칙'을 새 구조에 다시 싣는 것은 뜰채에 어긋난다. 재생 비교에 쓸 날의 배포가 V4 판뿐이면(지금 deploy.toml 기준 그렇다 — 그 날의 배포는 재생 준비 때 확인) 비교에 영향 없음. 남기라면 `pm.v1_3.*` 행으로 그대로 옮긴다. |

## L. 옛 사이드카 필드 → 새 상태 (`ManageMemory` manage.rs:2627 외)

변환 함수 = `stock_judge::migrate::from_manage_memory(&ManageMemory) -> LotJudgeState`, 역변환 = `to_manage_memory`. 설치 단계에서 결정적으로 한 번 돌린다. **옛 바이트는 새 상태 옆에 그대로 보관**한다(필드마다 되돌림을 따로 적지 않는다). 리허설은 live 사본(position_state 8행)에서 왕복 일치와 재생 결정 동등을 확인한다.

열린 Shadow lot 4개는 비플레이북 V4 판이다. 그래서 그 lot 들에는 `zone`·`invalid`·`breakout`·`mom_day_low`·`support_playbook` 이 없고(None), 리허설이 실제로 거치는 변환은 첫 묶음(`pm` V4)과 `exit`·`ladder` 다.

**(1) 기계 메모리 → 판단 층**
| 옛 필드 | 새 자리 | 변환 |
|---|---|---|
| `stage`(LadderStage) | 없음 — K3 로 TP 격자가 사라져 V4·V5 lot 은 이 값을 움직이지 않는다 | 변환은 `stage == InitialRisk` 를 확인하고 버린다. 다른 값이면 변환 거부(설치 중단) — 열린 lot 4개는 V4 라 InitialRisk 여야 한다(리허설에서 확인) |
| `high_water` · `below_streak` · `risk_anchor` · `entry_structure_lo`(X) · `atr_at_entry` · `target_at_entry` · `entry_date` · `first_fill_ns` · `sessions_seen` · `last_session` · `ladder_wait_sessions` · `ladder_add_pivot_ns` · `last_bar_end_ns` | `pm` 메모리(V4 격자·플레이북 공통) | 그대로 |
| `support_playbook` | 축 좌표(플레이북, 진입 때 고정) | 그대로 |
| `focus`(FocusMark 목록) | `pm` 기록 메모리(기록 전용 커널) | 그대로 |
| `zone`(ZoneMemory) | `zone.resist` 상태: take_profit → TakeProfitPending · watch ∧ touched → Touched(watch) · watch → Watching(watch) · 그 밖 Idle. `zone.support`: broken → Broken(broken, retested). `zone.add`: pending_add → Pending(code, adds_at_pending). 메모리 = rev·cushion·last_m15_end_ns·last·m5_close_over_hi·noted·revision_link | 규칙대로(전사, 정보 손실 없음) |
| `invalid`(InvalidMemory: level·entry_bar_low·gap_mid·held) | `invalid` 메모리(고정값) + 상태 = 잡은 코드 집합 | 그대로 |
| `breakout`(BreakoutMark) | 고정값 `breakout_bar` | 그대로 |
| `mom_day_low` | 고정값 | 그대로 |
| `unjudged` | skip+note 원인 맵 | 그대로 |
| `x_confirm` · `x_not_ready` · `x_exit` | `exit` 상태: x_exit 있음 → XBroken(cause), 아니면 Holding. 메모리 = XConfirm·x_not_ready | 규칙대로 |
| `ladder.exit_wanted` | `exit` 상태 StarterExitWanted | 규칙대로 |
| `ladder.{setup, horizon_ns, rearm_off, profile_leg_ttl_sessions}` | `ladder` 상태·메모리(rearm_off → Off(Kill/ScenarioClosed)) | 규칙대로 |

**(2) 효과기·보호 사슬 상태(판단 층 밖, 이름만 옮김)**
| 옛 필드 | 새 자리 |
|---|---|
| `backoff` · `reissue` · `last_hold` · `breach_facts` | 효과기 보호 사슬 상태 |
| `ladder.{main_intent, main_filled, main_settled, leg_sent_on, leg_ended_at, short_legs}` · `trigger_entries` | 효과기 주문 추적 |

**(3) 원장·주문 추적 — 그대로 유지(변환 없음)**
`market` · `book` · `candidate_id` · `entry`(EntryRecord) · `buys` · `exits`(ExitTicket·OrderTrack) · `deferred` · `protect_commands` · `ca_refused` · `ca_suspect_since` · `contradicted` · `closed` · `ledger_behind` · `reconcile_stuck` · `last_mutation_link` · `ManagedLot.applied_cursor` · `PositionState` 전부(reducer 소유).

## M. 84 에 보낼 코드 목록
- 판단 층이 내는 코드는 위 표의 `코드` 열과 전수 조사 부록 1(290 개 고유 문자열, `raw-codes.tsv`)의 합이다. 철자는 테이프·측정 호환을 위해 **지금 그대로** 등록한다.
- 같은 개념의 여러 철자는 레지스트리의 '가족' 필드로 묶는다. 철자는 바꾸지 않는다. 가족: 세션 창 · truth · 시장 낡음 · VI · 취소 사유 vs ReapTrigger · `THESIS_INVALIDATED` 4곳 · `PROTECTIVE` 4곳 · `LADDER_*`.
- 새 코드: `UNJUDGED:<row>` · `<코드>_SUPERSEDED`(§3-1) · `ZONE_TP_GIVEN_UP` · 피라미드 거절 11 · 표 로드 거부 코드(설계 §5-0).

## N. 조사하지 않은 곳 — 미대응 후보(그 단위를 구현하기 전에 읽고 이 표에 줄을 더한다)
| 곳 | 왜 판단일 수 있나 | 처리 계획 |
|---|---|---|
| `composition/disclosure.rs` — **읽음(10-14)** | 입력 찾기만(규칙 본체 = 커널 `stock_strategy::disclosure`) | 행으로 옮김: `entry_gate` 222 → 원자 `disclosure_gate`(Clear/Blocked/Unknown = F/T/U, U = 진입 거절 `DATA_NOT_READY`) → `gate.disclosure` · `ExitMemo::exit_trigger` 308 → 원자 `adverse_disclosure`(U = 발동 안 함, STRATEGY §7-1 ⑤ "assessment 없음 = 절대 발동 안 함" — 설계 §9-5 의 근거 있는 보호 skip) → `exit.disclosure` · `freeze_trigger` 338 → 원자 `disclosure_freeze`(감자·유증, U = 동결 안 함) → `gate.disclosure`(A) + `ladder.withdraw.warn_freeze` · `ExitMemo` 캐시 = 유지:원장(파생 캐시, 재시작 상태 아님) · `catalyst`·`news_window`·`day_covered`·`material_8k`·`event_anchor_instants` = 8f 특징(점수·팩토리 입력, 유지:계산) · 커널 `entry_gate_polled`·`exit_trigger_polled`·`freeze_trigger_polled`·`classify`·`SEC_8K_ITEMS` = 유지:계산 |
| `stock_strategy::swing_ladder` — **읽음(10-14, 결정 함수만)** | 스타터 띠·사다리 배치 | `decide_starter_band` 430 → 원자 `in_starter_band`(M17; 거절 이유 `NON_POSITIVE_LEVELS`·`ALREADY_CROSSED_ANCHOR`·`THESIS_INVALIDATED_BELOW_ANCHOR`·`OUTSIDE_PROXIMITY_BAND` = 원인 코드) · `plan_starter_ladder`·`plan_invalidation_ladder`·`plan_setup_ladder(_on)`·`plan_profile_ladder(_on)`·`main_leg_qty`·`split_quantities`·`place_ladder` = 유지:계산, 그 `LadderRefusal`(`LADDER_GEOMETRY`·`LADDER_NO_SHARES`·`NO_LADDER_STRUCTURE`·`LADDER_LEGS_UNPLACEABLE`·`LADDER_TICK`) → `gate.size` 거절 행(NoShares = CAPITAL_DENY, 나머지 SAFETY_DENY — 지금 plan 그대로) · **`decide_starter` 406(등급·출처·과열 관문)은 런타임이 쓰지 않는다(결정 h). 호출자는 데스크 `surface_http/symbol_plan.rs:3466` 하나뿐 → 데스크가 봇과 다른 스타터 판정을 그린다(AGENTS §3 위반). 합침 M18: 데스크는 `JudgeView` 의 스타터 판정을 읽고(84), `decide_starter` 의 등급·출처·과열 관문은 의도적 제거(근거 결정 h — 기록만)** |
| `stock_data::confirm`(`reclaim`·`retest_hold`·`failed_breakout`) | 확인 커널 | 유지:계산(8f 특징 층이 부르는 커널) — 술어 정의가 이름으로 부름. 본체는 바꾸지 않으므로 줄 단위 대응 불필요 |
| `stock-execution` preflight | 관문의 세 번째 사본(세션·낡음·호가·킬 …) | **합치지 않는다** — 브로커 직전의 독립 안전망(이중 방어, b6 주문·안전 소유)으로 유지. 판단 층 `gate` 와 코드 철자만 84 레지스트리에서 맞춤 |
| manage 원장 함수(`translate`·`reconcile`·`settle`·`fill_links`·`apply_fill`·`fact_step`·`restore_lot`·`reconciled_truth`·`on_corporate_actions` 본체·`exit_cancelled`) | 원장·대조 — 판단 아님으로 분류했으나 줄 단위로 안 읽음 | 효과기로 옮길 때 읽고, 판단 분기가 보이면 이 표에 줄 추가 |
| plan 크기 함수 — **거절 분기 위치만 읽음(10-14)**: `size_tiered` 3153 · `size_setup_ladder` 3350 · `size_profile_ladder` 3546 · `size_tranche_one` 4328 · `size_starter` 5356 · `size_starter_tiered` 5423 · `size_starter_x` 5706(+ `x_width_refusal` 5682 · `below_threshold` 3104 · `tiered` 4075) · 점수 카드 내부 | 여섯 함수가 같은 종류의 거절을 각자 반복한다: 추격 지정가 불가 · 지정가 ≤ 손절 · 폭(`STOP_TOO_WIDE`/X 폭) → SAFETY_DENY, 1R < 1주 · 종목 상한 → CAPITAL_DENY, ADV → LIQUIDITY_DENY, 사다리 거절(NoShares → CAPITAL, 그 밖 → SAFETY). 함수마다 개수가 조금씩 다르다(예 `size_starter_x` 는 SAFETY 5개) | 합침 M19 예정: `gate.size` 거절 행 한 묶음 + 크기 변형(단일·셋업 사다리·프로필 사다리·스타터·스타터 X·ACC 분할) = 매개변수(자본 정책 × 사다리 종류). 수량 계산 본체는 변형별 유지:계산. **함수별 거절 순서의 줄 단위 대조는 `gate.size` 구현 단위에서 한다(아직 안 함)** |
| runner `sizing_context`·`score_readings`·`rs_readings`·`preview_one`·`derive*` | 원자 공급·미리보기 | 8f 특징 층·84 데스크와 경계 정할 때 |
| stock-position `state.rs`·`capital.rs`·`fill.rs`·`safety.rs`·체결/대조 처리기 1813–2754·`arbitration.rs` 거절 순서 밖 | 원장 | 유지:원장(변경 없음) |
