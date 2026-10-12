# 검수 B 교차 — 시나리오·사이징 (2026-10-13, 교차 읽기)

> 1차 = `docs/research/2026-10-13-review-B.md`(c2, 4944c140). 이 문서는 그 결함을 반복하지 않고, 확인·반박·보강과 새 결함만 적는다. **읽기 전용**: cargo·시험 실행 없음, 코드·env 미열람·미수정, 커밋 없음.
> **읽은 트리 두 개.** (1) **HEAD** = `s2a-stockbot` @ f021d73f — 현재 저장소 작업 트리. (2) **c3int** = `c2-c3-int` @ b2c4ff89(c2가 읽은 cc56b002 + shadow_first_hour 2커밋) — C3 사다리 프로필 코드는 **이 브랜치에만** 있고 HEAD에는 없다. `git show`로만 읽었다. 각 결함에 어느 트리인지 적는다. 줄 번호는 그 트리 기준이다.
> 이번에 줄 단위로 읽은 것: `composition/setup_priority.rs` 전체(1차 미독), `strategies/capital/setup_priority.v1.json`(두 트리), `plan.rs` 게이트 0–6·`context_axes`·`size`·`size_setup_ladder`(HEAD)와 `size_profile_ladder`(c3int), `swing_ladder::plan_profile_ladder`(c3int), `stock_data::quant::risk_sizer::final_size_multiplier`, `discovery.rs` Family 생산부, `manage.rs` 다리 송신·현금 부족·불타기 크기(c3int), `stock-position/src/state.rs` 사다리 수량 불변식(c3int), STR-31 §4–§5·§7(두 트리), STRATEGY §4-1·§5-3·§6·§10.

## 결론

P0는 찾지 못했다. 돈·주문 무결성 쪽 불변식은 읽은 범위에서 지켜진다. `DECLARED_RISING`(수량이 아래로 커지는 사다리)은 쓰기 경로에서도 `LadderOrigin::Profile`일 때만 붙는다(c3int `manage.rs:5352`, `state.rs:1613`). 다리 2·3은 새 진입 현금에서 미리 빼지 않고, 보낼 때 현금만큼만 낸다. 이는 정민님 v1.15-b 결정과 일치한다(c3int `manage.rs:8369-8383`).

새 P1은 두 건이고, 둘 다 정민님 결정이 필요하다. 1차 S2의 P1은 유지하되 범위를 줄인다(X5).
- **(X6) C3 프로필 로트의 불타기는 종목 금액 상한 20 %에 묶인다.** 프로필의 30 % 상한이 이를 대체한다는 계약과 어긋난다. 세 다리가 다 체결되면(최대 30 %) 이 로트는 불타기를 영영 못 한다.
- **(X10) 갭으로 다리 가격을 뚫으면 그 다리는 X 위에서도 영구 폐기된다.** 1:2:2 사다리에서 돈의 80 %가 다리 2·3에 있으므로, 정민님이 "물량 두 배로" 사겠다던 자리를 놓친다.

1차 S2(감액 곱수 겹침)는 **배포된 셋업 패키지에서는 c2의 예시보다 작게** 작동한다(X5).
- regime 곱수: Family가 Breakout 종류 패키지에만 만들어져 셋업 후보에는 없다. 그래서 regime은 항상 1.0이고 `regime_mult_not_ready`만 찍힌다.
- RR 곱수: 셋업 팩토리가 목표가를 만들지 않으므로 항상 1.0이다.
- 실제로 남는 감액은 overheat(RSI 70→85에서 1.0→0.6)와 macro 0.5다. 최악은 1R의 0.30배다. 근거 없는 겹감액이라는 S2의 결론(결정 h)은 이 두 축에 그대로 남는다.

`setup_priority.rs`의 파싱·고정은 계약대로다. 다만 남은 문제가 있다.
- 순위 유일성을 패키지 안에서만 검사하면서 플래너는 패키지를 가로질러 정렬한다(X3).
- C3 행의 변형 키 문구가 계약 머리말(C30)과 본문·표(C8) 사이에 어긋난다. 머리말대로 "고치면" C3가 우선순위 1위에서 맨 뒤로 밀린다(X1).

관측(H 종합용, 결함 아님): 표의 MEASURED 17행은 `value_ppm`(E1′ 수축 평균 net R)이 **전부 음수**다(−0.016 ~ −0.282 R). 순위 1위 C3도 DEV −0.080 R, VAL −0.208 R이다. 결정 c에 따라 순위는 S1 선정력 등급으로 매기므로 코드 결함은 아니다. 또 정민님 원칙(10-12)에 따라 일봉 하네스의 R은 전략 성과가 아니고 선정력만 본다. 다만 "자본 우선순위 1위 쌍의 관리 포함 기대값이 측정상 음수"라는 사실은 H 종합에서 그대로 드러나야 한다.

## 결함

| # | 트리 | 파일:줄 | 실제 입력 → 틀린 결과 | P | 고침 제안 | 시험 이름 |
|---|---|---|---|---|---|---|
| X1 | c3int | `plan/impl/STR-31-setups.md:8`(v1.15-b ③ "cap_variant는 C30") vs `:142`(§5 v1.15 "C8, planner_row는 패키지 상한을 읽는다") · `setup_priority.v1.json:18`(노트 "C8 유지") · `plan.rs:1447`(`x_model_of(ir).cap_ppm` = 패키지 8 %) | 계약 머리말과 본문이 서로 다르다. 머리말 ③대로 C3 행을 `C30`으로 바꾼다고 하자. `PriorityRow::matches`는 패키지 상한(80 000 ppm)과 비교하므로 행이 맞지 않는다. 결과는 `priority_row_missing`이고, `capital_order`가 C3를 클래스 1(목록 순, 순위 있는 30행 뒤)로 보내며 상한은 기본값 2가 된다. 지금 표(C8)로는 rank 1이 맞게 읽힌다. **문서상의 함정**이다. | P2 | v1.15-b ③을 "C8(패키지 상한, §5 v1.15)"로 고친다. 머리말·본문·표 노트가 한 값을 말하게 한다. | `deployed_table_rows_all_match_their_package`(배포 세트의 31행 모두 `rank_of`가 Some — C3 = 1) |
| X2 | c3int | `setup_priority.v1.json:36-` C3 행(`pm` = V5 지문, `status` MEASURED, `ladder_dependent` false, `measurement.management_package` = `S04_SWING_BREAKOUT@1.4.0`) | 실제 측정은 V4 관리·단일 진입·8 % 상한이다. 그런데 표는 그 측정을 V5 지문(1:2:2 사다리·L 4 %·30 % 상한) 아래에 MEASURED로 붙인다. `matches()`가 막으려던 "다른 전략을 잰 행"이 키 재표기로 통과한다. 데스크·결정 링크의 `capital_value_ppm`·`measurement_insufficient` 부재는 측정되지 않은 구조를 측정된 것처럼 보이게 한다. 순위는 S1 등급이라 **순서에는 영향이 없다**. 계약 §5 v1.15가 허용한 처리다. | P2 | C3 행을 `ladder_dependent: true` + `LADDER_UNMEASURABLE_V1`로 바꾼다(rank는 S1로 유지). 또는 측정 블록에 `measured_pm`을 두고 `pm`과 다르면 `measurement_insufficient`를 찍는다. | `measured_row_pm_equals_its_management_package_pm` |
| X3 | 두 트리 | `setup_priority.rs:8-9`(문서: "unique across the table") vs `:306,318-323`(검사: `(package, rank)`만) · `plan.rs:1510-1516`(HEAD `capital_order` = `(0, rank)`, 패키지 무관) · STR-31 §5 "unique within a package" | 두 패키지 행이 둘 다 rank 1이어도 표가 통과한다. 그러면 같은 틱의 두 요청은 순위가 아니라 진입 키 순으로 갈린다. 조용한 순서 뒤바뀜이다. 지금 표는 1–31이 전역 유일이라 **현재는 발생하지 않는다**. | P2 | `from_value`에서 rank 전역 유일을 검사한다. STR-31 §5 문구를 "table-wide"로 맞춘다. | `rank_duplicated_across_packages_is_refused` |
| X4 | c3int | `plan.rs:3263-3264`(`final_mult_ppm` = 1.0, `axes: context.numbers`) · `:983-996`(HEAD `context_axes`의 `macro_mult`) | 프로필 요청은 L에 곱수·다이얼을 곱하지 않는다(계약). 그런데 `CAPITAL_DECISION` 링크에는 적용된 경로와 **같은 라벨**로 `macro_mult = 500000`, `overheat_mult` 등이 숫자로 찍힌다. 매크로 창 안의 C3 진입을 읽는 사람은 "0.5 다이얼 적용"으로 오독한다. 같은 함수에서 할당 기록의 `loss_at_invalidation`은 다리 1의 손실 `qty×(E−H)`뿐이고 L이 아니다(`plan.rs:3266` 부근 `loss`). 계획 손실은 `planned_risk`에만 있다. | P2 | 프로필 경로는 축을 `evidence` 쪽으로 옮기고 `ladder_profile_axes_unapplied = 1`을 찍는다. 할당 요청 손실은 `planned_risk`로 바꿀지 결정한다(heat 표시가 이 값을 읽는지 확인 필요). | `profile_link_states_axes_not_applied` |
| X5 | 두 트리 | `discovery.rs:1105-1119`(HEAD: Family는 `DiscoveryKind::Breakout` 패키지에만 만든다 — "setup packages carry no eligible Family") → `plan.rs:897-903`(archetype None) → `risk_sizer.rs:1546`(None → regime 1.0) · `plan.rs:969-973`(`regime_mult_not_ready` 찍힘) · `factory.rs:15,1213`(셋업 팩토리 target NONE) → `plan.rs:2773-2775`(rr 1.0) | **1차 S2 보강·일부 반박.** 배포 세트는 전부 셋업 패키지다(c3int `scripts/ops/deploy/deploy-20261006.ps1:217-219` 8종 모두 `policy_ref = D1_SETUPS_*`. Breakout 종류 `D1_BREAKOUT_DETECTORS_V1`은 S04 1.0.0–1.4.0뿐이고 배포되지 않는다). 그래서 c2의 예시 "regime 0.6 × RR 0.5"는 실제로 생기지 않는다. 실제 겹침은 RSI 85일 때 overheat 0.6, 지표 창일 때 macro 0.5이고, 최악은 0.6 × 0.5 = **1R의 0.30배**다(vol은 상향만이라 제외). 함께 생기는 문제: (a) 모든 셋업 진입이 `regime_mult_not_ready = 1`을 영구히 단다. "준비 안 됨"이 아니라 "해당 없음"이므로 관측이 오염된다. (b) Breakout 패키지가 돌아오면 regime 축은 Family의 archetype을 읽는다. 반면 추격 상한은 셋업 규칙의 archetype을 읽는다(`plan.rs:1346-1351`). 한 진입 안에서 두 archetype이 섞이는 잠재 불일치다. | P1(S2 유지, 범위 축소) · (a)(b) P2 | S2 제안(측정 전 overheat·macro는 표지만)은 정민님 결정 h 대상으로 유지한다. (a)는 셋업 초안이면 `regime_mult_not_applicable`로 구분한다. (b)는 셋업 초안의 regime archetype을 규칙의 `entry_archetype`으로 통일한다. | `setup_entry_regime_axis_is_not_applicable_not_unready` · `setup_regime_axis_reads_rule_archetype` |
| X6 | c3int | `manage.rs:9649-9692`(`pyramid_size`: `account.per_instrument_cap_ppm`에서 보유분을 뺀 만큼) · `runner.rs:8593`(그 값 = `read.policy.limits.per_instrument_ppm()` = `NOTIONAL_CAP_PPM` 20 %, 로트·패키지 무관) · 계약 `STR-31:104`("notional_cap_pct 30 … replaces NOTIONAL_CAP_PPM 20 % for the pair")·`:117`(V4 불타기 유지) | NAV 2,000만, C3 세 다리 체결로 원가 600만(30 %)인 경우: 상승 → 손절선 ≥ 평단 → HL·재돌파 → 불타기를 제안해도 `(400만 − 600만).max(0)/p = 0`이 되어 `NOTIONAL_CAP`으로 영구 보류된다. 다리 1·2만 체결된 경우(360만, 18 %): 다리 3을 회수한 뒤 불타기 여유가 40만(2 %)뿐이다. 계약상 직전 다리의 0.5배는 120만이다. 정민님 "좋은 종목 크게 먹는다"(§2-1)와 비교하면, C3에서 가장 잘 가는 종목일수록 키우지 못한다. 계약은 불타기 상한을 명시하지 않는다(**의도 미확인**). `exposure_by_instrument`가 원가인지 평가액인지도 미확인. | P1 | 정민님 결정: 프로필 로트의 불타기 상한 = 프로필 `notional_cap_pct`(30 %)인가, 20 %인가, "C3는 불타기 없음"인가. 결정 뒤 `AccountGates`에 로트별 상한을 싣는다. | `profile_lot_pyramid_uses_profile_notional_cap` |
| X7 | c3int | `plan.rs:3174`(`atr = (X − H) × 10⁶ / cushion_ppm`) · `factory.rs`(H = X − ⌈0.5 ATR⌉ 가격 격자 올림, 그 뒤 H를 틱 내림) · `swing_ladder.rs:996`(gap = 0.5 × atr) | 역산 ATR은 X−H가 올림·내림으로 커진 만큼 실제 ATR보다 크다(최대 약 2틱 분). 그래서 다리 간격 하한이 실제보다 넓고, 경계에 걸린 다리가 하나 더 빠질 수 있다. 예: KR 1만 원대(틱 10원), ATR 300 → 역산 최대 320, 간격 하한 150 → 160. | P2 | 팩토리의 ATR을 시나리오 사실에 실어 그대로 읽는다(발견 때 고정 원칙 유지). | `profile_leg_gap_uses_scenario_atr_not_cushion` |
| X8 | c3int | 계약 `STR-31` §7 v1.15 시험 목록 vs `rust/stock-host/tests/runner_setups.rs`(c3_ 시험은 `c3_ladder_1_2_2_fixed_at_discovery`·`c3_hold_on_pressure_then_release`·`c3_stop_width_30_closes_at_scenario` 셋뿐) | 계약이 이름으로 묶은 e2e 6개가 c3int 어디에도 없다(`git grep` 전체 rust/): `c3_leg_lives_20_sessions_while_x_holds`, `c3_partial_leg_rearms_remainder_only`(이름도 규칙 5 "부분 체결 = 끝"과 반대), `c3_leg_under_raised_stop_written_off`, `c3_no_leg_in_opening_auction_under_x`, `c3_open_lot_legs_reduce_new_entry_cash`(v1.15-b로 철회된 규칙), `c3_us_keeps_single_entry`. 규칙 5(20거래일 수명·부분 체결 종료)·규칙 6·US 단일 진입이 e2e로 고정되지 않았다(단위 시험은 일부 있을 수 있음, 미확인). | P2 | 목록을 현행 규칙에 맞게 고친다(이름 정정·철회분 삭제). 남은 4개를 작성한다. 리드가 설치 전 결정. | (목록 자체) |
| X9 | c3int | `manage.rs:8705-8857`(`ladder_step`) · 계약 규칙 6("그 세션 첫 정규 체결가가 `X × (1 + buffer)` 위일 때만 다리 송신") | 규칙 6의 "첫 정규 체결 > X·(1+50bp)" 검사가 코드에 **명시적으로 없다**. 효과는 대부분 다른 장치로 충족된다. 다리는 모두 X 위에 있고, 가격이 다리의 1 % 밴드 안에 들어와야 무장하며, OpenAuction은 관리 창 밖이다. 그래도 "X 이탈 확인 중인 날의 반등 틱에 다리가 나가는" 경계는 막히지 않는다(X 이탈 확정 전, `x_exit` 없음). | P2(미확인) | 규칙 6을 명시 검사로 넣거나, 현 장치로 충분하다고 계약을 고친다. | `c3_no_leg_in_opening_auction_under_x` |
| X10 | c3int(영역 C 교차) | `manage.rs:8811-8825`(다음 PLANNED 다리 가격 이하로 거래되면 `LadderDiscard`) · STRATEGY §4-1 "갭 관통 leg 폐기 규칙은 유지" | C3 E 10,000, X 8,500 → 다리 1 10,000(1), 다리 2 9,250(2), 다리 3 8,870(2, 틱 내림). 1차 체결 다음 날 9,100으로 갭 하락 출발(X 위): 다리 2는 그 틱에 **폐기**되고 다시 무장하지 않는다(재무장은 "아무것도 못 산 DAY 주문"만, 미확인 읽기). 돈의 40 %가 정민님이 "물량 두 배"라 한 자리에서 빠진다. "체결을 발명하지 않는다"는 원래 시뮬레이션 정직성 규칙이다. 모의·실주문에서는 9,250 지정가가 9,100에 바로(더 좋은 값에) 체결된다. | P1(의도 확인) | 정민님 결정: 프로필 다리는 X 위 갭 관통이면 폐기 대신 그 세션에 그 가격 지정가로 낸다(Shadow 체결 모델은 시가 체결로 정직하게 기록). 아니면 현행 유지를 명시한다. | `profile_leg_gapped_through_above_x_is_sent_not_discarded` |

## 1차 결함 대조

| 1차 | 판정 | 근거 |
|---|---|---|
| B1 stale 기준이 last | **확인** | HEAD `stock-data/src/structure/breakout.rs:1016`: `(last − entry)·10⁴ > 1000·last` → last 대비 10 %. |
| B2 부팅 직후 전날 가격 | 재독 안 함 | — |
| B3 KR 상한가 미절단 | **확인** | HEAD `plan.rs:3199-3204` `chase_limit`는 틱 내림만 하고 가격제한을 보지 않는다. |
| B4 CALENDAR_UNKNOWN이 후보를 닫음 | **확인** | HEAD `discovery.rs:119`(문서 표), `:903` `structure_lost(CALENDAR_UNKNOWN)`. |
| S1 1R에 비용 없음 | **확인 + 보강** | 프로필 L 4 %도 같다. 30 % 원가 × KR 왕복 0.23–0.33 %(§10) ≈ NAV 0.07–0.1 %이므로, H 청산 실손은 계획 L보다 약 2–2.5 % 크다. 8 % 상한 단일 진입(폭 2–4 %)이 상대 오차가 훨씬 크다는 c2 판단 그대로다. |
| S2 곱수 겹침 | **보강·범위 축소** | X5. |
| 표 "RR 하한 … 출하 패키지는 RR ×0.5 곱수로만" | **반박(부분)** | 셋업 팩토리는 target NONE(`factory.rs:15,1213`)이므로 셋업 진입의 rr_mult는 항상 1.0이다. ×0.5가 걸리는 출하 패키지는 없다. |
| 표 11 "상한은 맞음" | **보강** | 진입 사이징은 맞다(일반 20 %, 프로필 30 % — c3int `plan.rs:3110-` `notional_cap_ppm`). 불타기는 프로필도 20 %(X6). |
| 표 12 "다리 2/3 미예약 맞음" | **확인** | HEAD·c3int 모두 다리는 `CONDITIONAL_CLAIM`이고 송신 때 현금만 본다(`emit_add`). c3int 프로필은 부족분만큼만 송신 + `ladder_leg_cash_short`(`manage.rs:8369-8449`). 할당 요청은 다리 1의 노출만 담는다(`plan.rs` `request`). 따라서 20 % 할당 상한이 다리 2·3을 막지 않는다. 다리 송신 경로에는 종목 상한 검사가 없고, 상한은 계획 때 30 %로 이미 걸렸다. |
| 미확인 "setup_priority 순위" | **해소** | 같은 틱 안에서는 (rank, 진입 키) 순으로 판정·할당하고(`plan.rs:1727-1731`), 쌍 상한(`over_cap` `:1948-1970`)은 계정의 열린 로트·작업 중 진입·같은 배치의 앞선 승인을 센다. 틱을 넘으면 먼저 발화한 쪽이 이긴다(계약대로). 같은 날 같은 종목의 여러 쌍은 `INSTRUMENT_TAKEN`/`INSTRUMENT_WORKING`/`INSTRUMENT_HELD`로 하나만 남는다(`plan.rs:2580-2599`). 순위가 높은 쌍이 먼저 판정되므로 결정 c의 순서와 맞는다. |

## 체크리스트 대조 (§2, 이 영역 항목)

| 항목 | 판정 | 근거 |
|---|---|---|
| 3 추격 상한 | 맞음 | 셋업 초안의 상한은 규칙 archetype(돌파 300·회복 150·눌림 100 bp), T4는 E 그대로(`plan.rs:1346-1351`, `chase_limit` 틱 내림). 폭 검사의 기준은 E, 1R 분모는 limit − H라 추격분만큼 수량이 준다(문서 `plan.rs:244-246`과 일치). 갭 날 limit가 시장가 아래에 걸린 채 하루 현금을 잡는 경우는 B1(10 % stale)이 일부만 막는다(빈도 미확인). |
| 6 손절 폭 vs ATR | 맞음(1차·SB-44) | H = X − ⌈0.5 ATR⌉. 프로필 폭 상한 30 %는 팩토리(`stop_width_cap_ppm_for`)와 플래너 게이트 4가 같은 값이다. 프로필 다리 간격 하한 0.5 ATR(X7 오차). |
| 9 호가 단위·가격제한 | 호가 맞음 / 가격제한 B3 | 프로필 다리 가격은 `setup_ladder_prices` 틱 격자에서 X 위로 엄격 하강한다. |
| 10 유동성·부분체결 | 대체로 맞음 | 주문마다 ADV 1 %(프로필은 다리마다, `swing_ladder.rs:1044-1050`) → 포지션 최대 3 % ADV로 STRATEGY §2 "ADV×1 %×5" 안이다. **호가 잔량은 사이징에 쓰지 않는다**(스프레드 50 bp만). 부분체결: 단일 진입은 체결분으로 로트를 열고, 프로필 다리는 부분 체결 = 끝(v1, 계약 규칙 5). 다리 1이 부분체결로 작업 중인 동안 다리 2·3은 무장하지 않는다(`manage.rs:8726` `entry_is_live`). |
| 11 4 % 사다리·30 % 상한·비용 | 사이징 맞음 / 비용 S1 / 불타기 X6 | L = base × 4 %, 축·다이얼 미적용, A = min(위험 단위, 30 % 상한/Σw), 다리별 ADV 절단(`swing_ladder.rs:1031-1050`). 바닥 내림 뒤 Σ ≤ L이 아니면 거절하는 방어(`:1072`)가 있다. |
| 12 현금 예약·다리 2/3 미예약 | 맞음 | 위 "표 12". |
| 13 감액 곱수 겹침 | P1 유지(X5) | 실효 = overheat × macro, 최악 0.30. 측정 근거 없음(regime_basis 표의 vol 목표만 측정값). |

## 미확인
- X6의 `exposure_by_instrument`가 원가 기준인지 평가액 기준인지. 평가액이면 상승할수록 불타기 여유가 더 줄어든다.
- X10의 `rearm_legs`가 `LadderDiscard`된 다리를 되살리지 않는다는 점은 `ladder_step` 주석과 흐름으로 읽었다. `rearm_legs`(`manage.rs:8946-`) 본문은 끝까지 읽지 않았다.
- X8의 빠진 규칙들이 `stock-position` 단위 시험(`golden_reducer.rs` 등)에서 일부 고정됐는지.
- 프로필 다리가 KR 종가 단일가(15:20–15:30)에 송신·체결될 수 있는지. `add_gate`는 `matching_ok`(종가 단일가 완료 전 true)만 보고, 불타기 add만 단일가 전에 취소된다(`manage.rs:3090`). 다리는 가격 틱으로 무장하므로 단일가 중 새 무장은 드물 것으로 보인다. 진입 쪽은 c2 C2/C3.
- KR `vol_mult`: `regime_basis.v1.json`의 KOSPI 목표 14.0이 측정값인지(노트는 "KOSPI, not measured yet"라 하고 값은 14.0) — 문서 내부 불일치로 보이며 따로 확인해야 한다.
