# 검수 C 교차 — 진입·관리·청산 (2026-10-13, 교차 2a 자리)

> 1차 = c2 `docs/research/2026-10-13-review-C.md`(4944c140, 읽은 트리 `C:\t\c2-c3int` @ cc56b002). 이 교차는 **본선 HEAD f021d73f(`s2a-stockbot`)** 를 읽었다. 설치본 521799c5 는 HEAD 의 조상이고, 범위 파일(scan·manage·plan·stock-position·setup_entry·vi)에서 HEAD 와 차이가 없다. cc56b002 는 HEAD 의 조상이 **아니다**(C3 사다리 작업 +900줄). 그래서 아래 줄 번호는 모두 HEAD 기준이고, c2 의 줄 번호는 옮겨 적었다.
> 읽기 전용이다. cargo·시험은 돌리지 않았고 코드는 고치지 않았다. 판정은 코드 읽기로만 했다.

## 결론

- **P0 없음.**
- **새 P1 3건.**
  - **X1**: 올린 손절(본절·트레일)로 끝난 lot 의 후보는 영원히 ACTIVE 로 남는다. ①·③.42·⑤ 청산도 같다. 그러면 같은 종목·같은 쌍이 다시 발굴되지 않는다. 또 그 전략의 패키지 버전 교체(step o 인계·supersede·drain)가 막힌다(ACTIVE 를 닫는 운영 명령은 찾지 못함). **첫 이익 청산 뒤부터 생긴다.**
  - **X2**: 진입 주문이 거절되거나 preflight 거부되면 후보가 곧바로 WATCH 로 돌아가고, 같은 세션 다음 view 에서 다시 발화한다. 진입에는 backoff 도, 세션당 1회 제한도 없다(체크리스트 5).
  - **X3**: T1(S08 F1)은 ORH 가 E × 1.03 위에 있어도 발화한다. 그러면 지정가 E × 1.03 이 시장가 아래에 걸린다. 결국 **실패한 ORB 만 체결**된다. 연구 하네스에는 T1 규칙이 없어 측정된 적이 없다.
- **c2 의 결함은 HEAD 에서 모두 재현된다.** C1·C2·C3·C4·C5·C6 이 같다. c2 가 '미확인'으로 남긴 6건에 모두 답했다(아래 §3). 잔여 미확인은 X5 의 1건이다.
- **c2 C2 의 고칠 위치가 정해진다.** 단일 진입도 grant 때 lot 이 된다(`manage.rs:5323-5336` `PositionState::open_entry`). 따라서 철회는 `on_clock`(`:3031-3055`)에 넣는다.

## 1. 새 결함

| # | 파일:줄 (HEAD) | 실제 입력 → 틀린 결과 | P | 고침 제안 | 시험 이름 |
|---|---|---|---|---|---|
| **X1** | `manage.rs:6293-6358` `settle`(lot 종료는 `ManageOutput::Closed` 만 냄) → `runner.rs:6233`(`report.closed` 에 넣고 소비자 없음). 후보를 닫는 길은 `CandidateMove::Invalidated` 두 곳뿐: `hard_stop_invalidates` `:4612-4632`(손절 == **최초** 손절 ∧ cause ProtectiveStop/ProtectionDeadline) · X 확인 `:10388-10393`. scan 은 ACTIVE 를 스텝하지도 만료시키지도 않는다(`scan.rs:1241-1246`, 모듈 문서 `:270-271`). discovery 는 OBSERVING 만 본다(`discovery.rs:799-802`) | **예**: KR S03S C3(T4) 진입 → 이틀 뒤 단계 1′ 본절 상향 → 닷새째 본절 터치로 전량 청산. 후보는 `ACTIVE` 그대로 남는다. 열흘 뒤 같은 종목에 C3 가 다시 READY 가 돼도 `discovery.rs:715-723`(`record.is_open()`)이 신호를 막는다. 사다리가 장려하는 '추세 종목 재진입'이 그 쌍으로는 영원히 불가능해진다. **운영 영향**: `packages.rs:1555-1563` `membership` 은 `OPEN_CANDIDATES`(`:177-178`, `state <> 'CLOSED'`)가 0 이 아니면 버전 교체를 거부한다(`OpenOwners`). `supersede` 는 ACTIVE 를 in-flight 로 센다(`:1655-1683`). NO_NEW drain(`:56-59`)은 TTL 로 후보가 끝나기를 기다리는데, ACTIVE 는 TTL 대상이 아니다. 그래서 **첫 이익 청산 뒤에는 S03S 1.0.0→1.1.0·STR-32 새 버전 활성화가 막힌다.** 확인한 범위(`bin/stockctl.rs`, `human*`)에는 ACTIVE 후보를 닫는 운영 명령이 없고, `supersede` 는 ACTIVE 를 거부한다. 수동 경로가 생기기 전까지는 풀 수 없다 같은 일이 ① 선제손절, ③.42, ⑤ 공시 청산(cause ≠ ProtectiveStop), 사람의 보호 명령, 불타기 뒤 올라간 손절 청산에서도 생긴다. 고정하는 시험은 없다(`rust/stock-host/tests` 에서 확인). 즉 선언된 동작이 아니라 누락이다 | P1 | `settle` 에서 lot 이 `Closed` ∧ `moves_candidate` ∧ 그 lot 이 후보의 진입 lot ∧ 후보가 아직 열려 있으면 후보를 닫는 `CandidateMove` 를 낸다. 종료 사유는 리드가 정한다. 지금 6종(`stock-domain candidate.rs:196-209`) 중 이익 청산에 맞는 것이 없으니, 새 사유(예 `POSITION_CLOSED`)를 추가하려면 계약을 먼저 바꾼다. 이미 생긴 좀비 후보를 닫을 1회성 운영 경로도 필요하다(`close_candidate` 재사용). | `candidate_closes_when_lot_exits_on_raised_stop` · `pair_resignals_after_trailing_exit` · `handover_not_blocked_after_breakeven_exit` |
| **X2** | 거부 → 해제: `manage.rs:5901-5919`(매수 `Rejected`/`PreflightDenied` → `CancelAck` → lot Closed) → `settle :6325-6330`(`Released{ENTRY_UNFILLED}`) → `runner.rs:6182-6185` → `stock-strategy lifecycle/candidate.rs:1166-1184`(`ORDER_PENDING → WATCH`, backoff·세션 표지 없음) → scan 모듈 문서 `:271-274`("guards still hold → arms and triggers again"). 매도 거부에는 `back_off`(`manage.rs:6146-6148`)가 있지만 매수 진입에는 없다. plan 게이트 0–7(`plan.rs:47-74`)에도 '이 후보가 이 세션에 이미 주문을 냈다'는 검사가 없다. 시험 `tests/manage.rs` `an_entry_that_ends_unfilled_releases_its_candidate`(PreflightDenied → Released)가 이 해제를 고정한다 | **예**: T4 후보가 10:15 M15 종가로 발화해 E 에 DAY 지정가를 냈다. execd preflight 가 거부한다(host 게이트와 다른 조건 — 호가 허용 폭, 브로커 가용현금, 가격 밴드 등). lot 은 닫히고 후보는 WATCH 로 간다. 다음 view 에서도 마지막 완료 M15 종가는 그대로라 T4 가 다시 참이다 → 새 `entry_decision_id` 로 재발화 → 새 intent → 다시 거부. 이것이 view 마다 반복된다. 모의·실계좌에서는 같은 신호로 브로커 주문이 거듭 나간다. 거부가 일시적이면 결국 한 건이 접수된다(이후 `INSTRUMENT_WORKING`). STR-31 §4 T4 행은 "unfilled → WATCH → fires again **next session**"이다 | P1 (체크리스트 5) · 반복 빈도는 view 주기에 달림, **미확인** | 거부·preflight 거부로 끝난 진입은 해제할 때 '재발화 금지 시각'을 함께 둔다. 최소한 다음 트리거 TF 완료봉까지, 계약 문언대로라면 다음 세션까지다(`why_not` 외 별도 표지). 또는 plan 게이트에 '같은 후보·같은 세션 진입 주문 N회' 거부를 둔다. 세션 종료로 미체결된 경우는 지금처럼 다음 세션에 재발화한다. | `rejected_entry_does_not_refire_same_session` · `preflight_denied_entry_waits_next_trigger_bar` |
| **X3** | `stock-data structure/setup_entry.rs:223-265`(T1 발화 = 창 안 고가 ≥ max(E, ORH)) · `plan.rs:149`(지정가 = ⌊E × (1 + chase)⌋, chase 300 bp) · STR-31 §4 T1 행 | **예**: F1 이벤트 다음 날 갭 상승으로 시가 10,600(E = 10,000, 상한 10,300), ORH 10,800. 09:12 M1 고가 10,810 → 발화 → DAY 지정가 10,300. 이 주문은 현재가보다 5 % 아래에 걸린다. ORB 가 이어지면 체결이 없다. **ORB 가 실패해 10,300 까지 밀린 날에만 체결된다**(논지와 정반대의 선택). 연구 `research_l2.rs` Trigger(`:135-160`, `find_fill :1020-1213`)에는 OpenRange/T1 규칙이 없다. 그래서 측정되지 않은 경로다 | P1 (S08 F1 한 쌍, 빈도 **미확인**) | ORH > 상한이면 발화하지 않는다(WATCH 유지, why_not `CHASE_CAP_EXCEEDED`). 또는 지정가 기준을 max(E, ORH) 로 바꾼다. 어느 쪽이든 계약(STR-31 §4 T1) 변경이라 리드가 정한다. | `t1_orh_above_chase_cap_does_not_rest_below_market` |
| X4 | `plan.rs:2563-2572`(US REGULAR 09:30-16:00 전체에서 신규 위험 허용) · `manage.rs:3031-3055`(철회는 불타기만) | c2 C2 의 US 판이다. 15:45 ET M15 종가로 발화한 DAY 지정가가 15:5x 에 나가 미체결로 남으면 거래소 종가 경매(closing cross)에 참여한다. US X 판정은 15:55 ET 에 하는데, 진입은 그 뒤에도 나갈 수 있다 | P2 | C2 고침에 US 를 포함한다. US 의 '종료 N분 전 신규 진입 금지·걸린 진입 철회'를 정한다. | `us_resting_entry_withdrawn_before_close` |
| X5 | `manage.rs:445`(문서 "the latest judgement of the day counts") vs `:10332`(`x_exit` 가 정해지면 재시도만) · `:10367-10385`(`confirm_bars = 1` — 이 키를 선언한 패키지 12개(전체 16개 중 X 모델 판) 모두 `invalidation_confirm_bars = 1`) | c2 미확인 'KR 종가 창 판정'을 닫는다. 예상체결가는 시세 프레임(H0STASP0)에만 있고 체결(PRINTS)로 투영되지 않는다(`stock-provider/README.md:204-208`, `kis/fields.rs:135-140`). 그러면 15:20~15:30 창 안 PRINTS 는 마지막 연속매매 체결 하나다. 즉 '창 안 첫 이탈' = '마지막 체결가' 이고, 계약(STRATEGY:277)과 결과가 같다. 다만 문서와 코드가 다르고, 창 안에 다른 체결이 들어오면 첫 이탈이 굳는 구조는 남는다 | P2 (문서·견고성) | 문서를 '창 안 첫 이탈 판정이 굳는다(창 안 체결 = 연속매매 마지막 체결)'로 고친다. 또는 판정 시각을 15:20 첫 틱 1회로 고정한다(US 와 같은 모양). | `kr_close_window_first_broken_print_then_recovering_print` (c2 이름 그대로) |
| X6 | `manage.rs:4141-4166`(`ladder_facts` 의 `LadderAddFacts` 는 `higher` 만 있으면 만들어짐) + c2 C6(`:4067` `is_none_or`) | c2 C6 를 더 좁힌다. 진입 뒤 첫 확정 저점이 진입 전 저점보다 **낮아도**(LL) 'HL'로 잡힌다. 그러면 단계 2 손절 상향뿐 아니라 §7-1b ② '새 HL 확정'도 만족한 것으로 처리된다. 불타기를 지키는 것은 ③(직전 스윙 고점 위 종가)뿐이다 | P2 | C6 고침(진입 전 마지막 확정 저점부터 비교)으로 함께 닫힌다. | `pyramid_not_armed_by_post_entry_lower_low` |

## 2. c2 결함 재확인 (HEAD)

| c2 # | HEAD 근거 | 판정 |
|---|---|---|
| C1 | `stock-strategy/src/disclosure.rs:176-184` 가 여전히 7종(`capital_reduction`·`rights_issue` 포함)이다. 모듈 문서 `:45-51` 도 옛 해석이다 | **재현** |
| C2 | `on_clock` `manage.rs:3031-3055` 는 `has_working_add`(`:9607-9613`, `RungKind::Pyramid` 만)만 거른다. `add_window_open` `:9553-9556`. 단일 진입은 grant 때 lot(`:5323-5336`)이다 → **고칠 위치 = on_clock**(c2 미확인 닫음). 사다리 다리(`leg_ttl_sessions`)는 철회 뒤 다음 세션에 재무장해야 한다 | **재현** |
| C3 | 같은 곳. VI 보류는 발화 때 plan 게이트에서만 한다(`plan.rs:62-63` 문서). 걸린 진입 주문에는 VI 철회가 없다 | **재현** |
| C4 | `plan.rs` 에는 상한 공식(`:149`)만 있다. 상한가 5 %·점심 억제·상방 VI 최근 관측 강등이 없다. `kr_within_limit` 는 `manage.rs:7153`(자본 조정)에만 쓰인다 | **재현** |
| C5 | `pyramid_gate` `manage.rs:9290-9360` 와 `propose_structural_add` `stock-position/src/policies/ladder.rs:177-224` 에 상한가 5 % 거리·warn 공시·약화 검사가 없다. `add_gate` 문서 `:8118-8125` 의 A11 은 block 만 본다 | **재현** (add_gate 본문은 끝까지 읽지 않음) |
| C6 | `manage.rs:4056-4073`, `:4067` `last_low.is_none_or(..)` | **재현**, X6 으로 범위 넓힘 |

## 3. c2 '미확인' 처리

| c2 미확인 | 답 | 근거 |
|---|---|---|
| C2 철회 위치 | 단일 진입도 lot → `on_clock` 에 넣는다 | `manage.rs:5323-5336` |
| KR 종가 창 판정 | 예상체결가는 PRINTS 에 없다 → 결과는 계약과 같고, 문서·견고성 문제만 남는다(X5) | `stock-provider/README.md:204-208`, `kis/fields.rs:135-140` |
| 올린 손절로 청산된 lot 의 후보 | **ACTIVE 로 영원히 남는다** → X1 | 위 X1 |
| TRIGGERED 후보를 scan 이 스텝하는지 | 스텝하지 않는다. TTL 만 적용된다 | `scan.rs:53-56`(모듈 문서 4·5단계) |
| 단계 1 장중 TF | H1. 출하 패키지 전부 `ladder_intraday_tf = "H1"` 이다(S04 1.4.0/1.5.0/1.5.1, S04R, S03S, S06, S07, S08, S09, S10). §7-1 단계 1 과 같다 | `strategies/packages/*/strategy.toml` |
| T1 주문 수명 | DAY 지정가라 창(09:30)이 지나도 장 마감까지 산다. 계약(STR-31 §4 T1 "DAY LIMIT")대로다. 다만 가격 문제는 X3 | `plan.rs:88-103`, `:149` |

## 4. 체크리스트 대조 (교차, c2 판정에 더함)

| 항목 | 판정 | 근거 |
|---|---|---|
| 1 시각 | 개장 직후: M15 패키지는 그 세션 첫 M15 완료봉 전에 판단하지 않는다(트리거 레인은 개장을 넘어 나이를 이월하지 않음 → DATA_NOT_READY). 그래서 가장 이른 판단이 KR 09:15 / US 09:45 다. T1 은 설계상 09:05~09:30 이다. 마감 쪽은 C2(KR)·X4(US) | `scan.rs:80-90` |
| 2 VI·상한가 | c2 C3·C4 재현. 하한가 고착 진입 게이트 없음은 c2 판정 그대로 | — |
| 4 재진입 | 같은 쌍은 같은 세션에 다시 들어가지 않는다(새 탐지는 D1 완료 뒤에만 생김, `discovery.rs:715-723`). 다른 쌍·패키지로의 재진입 공백은 c2 판정 그대로다. **반대 방향 결함 X1**: 이익 청산 뒤에는 그 쌍으로 영원히 다시 못 들어간다 | — |
| 5 중복 주문 | 재부팅(`runner.rs:3534-3546` TRIGGERED 해제)·같은 intent 재등록(gate 1) 은 막힌다. **거부 뒤 재발화 루프 X2** | — |
| 7 손절 없는 포지션 | 단일 진입 lot 은 grant 때 `initial_stop: Some(stop)`(`manage.rs:5329`) 를 가진다. 보호 경로 보류는 데이터 불가·매도 진행 중·backoff·장 종료뿐이다(`mark_step :7982-7998`). 보유 시 브로커 측 보호 없음은 영역 F(F-1) | — |
| 8 손절 확대·물타기 | 불타기의 '손절 ≥ 평단'은 `inputs.entry = state.avg_price()`(`stock-position/src/policies/mod.rs:752`)이다. 추가 뒤 R 기준점이 평단 이상이면 최초 손절로 돌아간다(`:722-731`). 문제 없음 | — |
| 14 구조 관리 | V4 는 ③ 직후 `walk_ladder` 로 돌아간다(`policies/mod.rs:777-780`). giveback·TP1/TP2·보유 상한·time-stop(`:782-975`)은 V4 에서 읽히지 않는다. `walk_ladder :1007-1081` = ③.42 → 상향 → 구조 불타기. 맞음 | — |
| 15 무효선 | 진입 전 `setup_x_broken` 은 완료 D1 종가와 완료 트리거봉 저가 ≤ H 만 본다(`setup_entry.rs:198-220`). 보유 중 KR 판정은 X5 | — |
| 16 킬 | `on_kill` 은 "Exits are untouched"(`manage.rs:3080-3084`). `add_gate` 는 신규 위험만 막는다(`:8118-8125`). 보호 매도 보류 사유에 kill 이 없다(`:7923-7998`). execd preflight 쪽은 영역 D | — |

## 5. 남은 미확인

- **X2 반복 빈도**: view 가 체결마다 오는지, 트리거 TF 봉마다 오는지에 달려 있다. 재발화가 같은 결정 표지로 막히는 경로가 있는지(`scan.rs` 3단계는 '같은 시각'만 막음)는 시험으로 확인해야 한다.
- **X2 모의 계좌**: 모의 lot 은 후보를 움직이지 않는다(`moves_candidate`). 모의 거부가 모의 쪽에서 같은 후보로 다시 계획되는지는 읽지 않았다.
- **X1 종료 사유**: 6종 고정 enum 이라 계약 결정이 필요하다. 지금 열려 있는 좀비 후보가 운영 DB 에 몇 건인지는 보지 않았다(읽기 전용, 운영 DB 미접근).
- **X1 운영 경로**: `bin/stockctl.rs`·`human*` 밖(예: surface_http 명령)에 ACTIVE 후보를 닫는 경로가 있는지는 찾지 않았다.
- **X3 빈도**: F1 다음 날 ORH > E × 1.03 이 얼마나 자주 생기는지 재보지 않았다.
- **X5 잔여**: 러너 PRINTS 원천이 KIS WS 체결뿐인지(폴링 보충 여부). 15:30 종가 체결 틱이 VI 아닌 lot 의 판정 창 안에 들어오는지(`in_close_vi_span :10109-10119` 는 시장 단위, lot 단위 `closing_judgement` 가 거른다고 문서에 적혀 있음).
- **C5** 는 `add_gate` 본문을 끝까지 읽지 않았다.
- **이 교차에서 읽지 않은 것**: `stock-position/src/reducer.rs`·`safety.rs` 본문(c2 판정을 그대로 둠), `setup_priority.rs`, US 장부 전용 경로.

## 6. 오늘 모의 한 종목 시험(2a)에 걸리는 점

- **X2** 는 KR-PAPER-1 에서 바로 밟을 수 있다. KIS 가 진입을 거부하면(호가단위·주문가능금액·VI 중 단일가 등) 다음 view 마다 다시 보낼 수 있다. 시험 주문은 거부될 수 없는 조건(호가단위 맞춘 가격, 넉넉한 현금, VI 아닌 종목)으로 고르거나, 거부 뒤 재전송 여부를 일부러 관찰한다. 단 모의 lot 은 후보를 움직이지 않으므로(§5) 모의 쪽 재계획 여부가 먼저 확인할 점이다.
- c2 가 적은 C2·C3(15:15 이후 진입·VI 종목) 회피도 그대로 적용된다.
