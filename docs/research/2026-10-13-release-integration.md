# 통합 릴리스 2026-10-13 — 브랜치 지도·병합 순서·예상 충돌 (33)

> 리드 46 지시(10-13 04:xx): 33이 통합 릴리스를 맡는다. 할 일은 통합 브랜치, 충돌 정리, 게이트(빌드·시험 1회), 설치 체크리스트다.
> 실제 병합과 게이트는 각 담당의 '마무리' 신호가 모이면 한 번에 한다. 설치는 오늘 밤 장 마감 뒤가 목표다.
> 이 문서는 지도 단계다. 측정 방법:
> - `git merge-tree --write-tree`로 작업 트리를 건드리지 않고 병합을 시뮬레이션했다(참조 없는 개체만 생김).
> - 스크립트는 scratch `33-release/conflict_map.py`.
> - 머리는 측정 시각(05:0x, 기준 be68f8c0로 다시 돌림) 기준이다. 결과는 같다(af-wp4a 8b6a9add, 같은 4파일). 브랜치는 계속 움직이므로 마무리 신호 뒤 다시 돌린다.

## 1. 대상과 머리

| 담당 | 브랜치 | 머리 | 기준(123f7407+본선) 밖 고유 파일 | 비고 |
|---|---|---|---|---|
| 기준 | `c2-wp3` @ **be68f8c0** | be68f8c0 | — | c2-hot·c2-c3-int·02 confirm·intraday_levels·2a order_price·점수 커널·WP2/WP3·**SB-40 (a)(b)(c)**·V2 공장 기록·discovery.rs 중복 import 고침·**V2 fit 고침 cb01b4f0**(없으면 V2 패키지 전부 FACTORY_RULE_MISMATCH)·**str32-wp5 b1a7cdf3**(c2가 병합: intraday_momentum·S11·점수 생산자 7·rvol_tod). 리드 지정(05:0x). c2가 계속 올리므로 병합 직전에 다시 확인 |
| 33 | `wk/33-kr-regvol` | **c0fd7618** | 29 | 정규장 거래량. 04:3x에 WIP 커밋(미빌드, 09:00 슬롯에서 빌드·시험) |
| 33 | `wk/33-kisq2` | e4a39054 | 5 | SB-42 두 번째 시세 키(WIP, 미빌드) |
| 2a | `wk/2a-sb50` | 97ecb40f | 5 | SB-50 position |
| af | `wk/af-sb31` | d366af18 | 5 | SB-31/32 |
| af | `wk/af-sb43` | 03d5e6d9 | 5 | SB-43b 파이썬 |
| af | `wk/af-wp4a` | 8b6a9add | 28 | level_engine·volume_profile·CONFLUENCE 생산자, volume_profiles (a) |
| ec | `wk/ec-reviewC` | 67b1c6d5 | 10 | C1·C2·C3, 진행 중(다리 철회·X1·X2·X6·X10) |
| 5a | `worktree-agent-a6d30fa7e1375b66a` | eeb14c02 | 12 | G-01 데스크 계획·시나리오(골든 7개는 스크립트로 수정) |
| 5a | `wk/5a-brief` | 8bed7b09 | 158 | UI |

**넣지 않는 것**
- `str32-wp5`: b1a7cdf3까지 기준(be68f8c0)에 들어 있다. 따로 병합하지 않는다.
- `c2-sb40` 1dcaeca9: 옛 WIP다. 같은 내용이 기준에 0bcf7dfd·123f7407로 다시 들어 있다.
- `wk/2a-paper-one-name`: 모의 도구, 별도 빌드(리드).

## 2. 병합 순서와 예상 충돌 (06:1x, 기준 **01457adb**로 다시 돌림)

**기준 갱신 (c2 06:1x)**: `c2-wp3` **01457adb** = 8970b3c7 + 3커밋. 미빌드다.
- 103ab128: US 뷰의 가격 조건과 확인 레인은 SB-47 전까지 trigger_tf(M15)를 읽는다. U5 판 6개의 OHLCV.M1·M5는 optional이다. hot_set은 US 후보를 trigger TF로 잰다. 규칙 `playbook-entry.2026-10-13.2`.
- de35b158: WP6 1부(playbook::pm 규칙 표·raise 커널. manage.rs 연결 전이라 동작 변화 없음).
- 01457adb: 경계 시험 `runner_setups` `a_missing_m1_leaves_only_that_candidate_unjudged`.
  - c2 주의: S03S 1.2.0은 optional `STRUCTURE.CONFLUENCE`를 선언하는데, 시험 ROUTES에 그 경로가 없다. 부트가 이를 거부하면 이 시험이 깨진다. 파일:줄을 c2에 보낸다.
- 다시 돌린 결과는 같다:
  - 기준+본선 깨끗;
  - wp5 26893bc1 충돌 2파일(plan.rs 2곳, runner.rs 1곳);
  - regvol 3파일;
  - 나머지(af 032ab1d0, kisq2, sb31, sb43, sb50, ec, G-01, desk-runner-gate, 5a-brief ecd7fc3d)는 깨끗하다.

(아래 표는 05:2x 판이다. 기준 이름만 01457adb로 읽는다.)

**06:3x 추가**
- **02 `sb16-d3-filter` 82de79e2** (리드 06:3x 포함 결정): 기준 밖 6커밋. SB-16 D3 거르개, 판정 하한 1억, 시총 500억, `KR_UNIVERSE_RULE` 증거, 20세션 평균 대금 하한(정민님 05:0x). 02가 신규 상장 처리(n ≥ 5면 n세션 평균) 한 커밋을 더 올린다.
  - **순서: wp5 다음(0.7).** 기준과 충돌 2파일, wp5와 쌍으로 더 3파일. ec·regvol·5a와는 깨끗하다.
  - `stock-analysis/src/setup_facts.rs` `FEATURE_VERSION`: 기준 1.5.0(문서: "SB-16의 1.4.0은 통합에서 1.5.0이 품는다"), SB-16 1.4.0, wp5 1.6.0. → **1.6.0**(SB-16 하한 변경을 포함). 문서 줄에 1.4.0 내용을 한 줄 남긴다. 02 확인.
  - `composition/universe_gate.rs` 제외 문구: 기준은 '제외마다 자기 하한을 말한다'(시총 → §2 선), SB-16은 20세션 평균 대금 문구다. → 둘 다 산다:
    - MARKET_CAP은 기준의 `floor_said`;
    - LIQUIDITY는 SB-16의 "20세션 평균 대금 n억 < 10억 (first~session)";
    - 02 확인.
  - wp5와: `CANDIDATE_TAGS_RULE` candidate-tags.2026-10-13.1(wp5)과 2026-10-12.1(SB-16 D3 태그). → **2026-10-13.1**, 문서에 D3 거르개 태그 줄도 남긴다. `tests/runner.rs`·`golden_candidate_tags.rs` 단언도 13.1.
  - 리드 주의: `KR_UNIVERSE_RULE` 문자열이 바뀐다. 유니버스 관련 골든과 step o 기본값이 흔들릴 수 있다. 게이트에서 보고, 바뀌면 재생성 대상(시험 이름 한정)이다.
- **ec `wk/ec-reviewC` 7e7b510c** (리드 승인: C1 1fdbe0b2·7a795249, C2 4c63989a, C3 45577f49, 다리 철회 67b1c6d5, X1 7e7b510c): 모든 브랜치와 깨끗하다.
  - 세대 확인: runtime **22**, execution 8, human 3.
  - ec 주의:
    - ① 휠을 다시 빌드한다. `CandidateTerminalReason::ALL`과 ABI JSON을 대조하는 Python 계약 시험이 있다.
    - ② desk vitest. `TERMINAL_REASONS`에 LOT_CLOSED가 들어갔고, UI 시험이 runtime_auto_kr/us.json 골든을 읽는다.
    - ③ stock-host 전체 시험이 컴파일되는지 본다. 공용 struct `InstrumentGates.warn_freeze`, `CancelReason`·`CandidateMove` 변형이 늘었다. 미컴파일.
  - ec는 X2 → X6 → X10 → 불타기 스프레드를 마친 뒤 다시 '마무리'를 보낸다.
- 게이트 첫 실패 후보에 더한다: ec ③(공용 struct 리터럴), sb16의 `KR_UNIVERSE_RULE` 골든.

**06:4x — sb16 머리 9dd3b0ec** (신규 상장: 20세션 중 아는 n ≥ 5이면 n세션 평균, n < 5이면 NOT_READY `TURNOVER_HISTORY_SHORT:n`). 02가 세 정리안에 동의했다.
- 기준(+wp5)과 충돌 파일이 늘었다. 모두 양쪽이 각자 하나씩 더한 것이라 둘 다 살린다.
  - `setup_facts.rs`: 1.6.0.
  - `universe_gate.rs`:
    - MARKET_CAP은 기준 `floor_said`;
    - LIQUIDITY는 9dd3b0ec 문구 `"{n}세션 평균 대금 x억 < 10억 (first~session) · TURNOVER_MEAN_N:{n} — {floor_text}"`;
    - `UniverseGate::judge`는 `Result<usize, …>`(통과 시 n).
  - `runner.rs` `TickReport`: 기준·wp5의 `ranks`·`setups_not_healthy`·`scenario_notes`·`discovery_faults`·`lane_faults` + sb16의 `universe_admitted`. 생성자도 같다.
  - `shadow_config.rs` `RunnerLine` 3곳: `ranks`와 `universe_admitted`를 둘 다 둔다.
  - `runner_observations.rs` `KINDS`: 선언 줄이 충돌로 드러난다(20 vs 17). 합치면 **21**이다(UNIVERSE_ADMITTED + DISCOVERY_FAULT).
  - wp5와: `candidate_tags.rs`·`golden_candidate_tags.rs`·`tests/runner.rs` → 2026-10-13.1.
- ec·5a-brief·regvol과는 깨끗하다.
- 시험(02): runner_inputs.rs의 BIG Ok(20), OFFICIAL은 가용 전 Ok(19)이고 뒤에 Ok(20), 새 시험은 12세션 → Ok(12).

**07:0x — af 머리 ea350ac0** (기준 밖 3커밋): 032ab1d0 + 590c9512(일봉 구멍: 검수 E-X1 + af E2-1) + ea350ac0(RVOL 기준선 분할 역보정: 검수 E-X2).
- 순서는 0.3 그대로다(wp5 앞). 기준+본선 → af → wp5 순에서 wp5는 같은 plan.rs·runner.rs 2파일만 충돌한다. `regular_sessions.rs`는 깨끗하게 합쳐진다.
- sb16·ec·5a·desk-runner-gate와는 깨끗하다. regvol과의 3파일은 이미 아는 충돌이다.
- 게이트에서 볼 시험(af):
  - `--test derive a_missing_day_degrades_its_windows_and_a_long_gap_cuts_the_lane`;
  - `--test lake_daily` 전체;
  - `--test regular_sessions rvol_baseline_rebases_or_refuses_across_a_split_in_its_window`;
  - `--test runner`(ensure_session_inputs);
  - `--test runner_inputs`(catalyst).
- **기록(이번 범위 밖)**: 병합 결과에서 분할 역보정은 `rvol_baseline_on`에만 있다. wp5의 시간대별 기준선 `tod_baseline`(regular_sessions.rs, `RegularDay.profile`)은 지난 20세션 누적 거래량을 보정 없이 읽는다. 그래서 E-X2와 같은 문제가 rvol_tod에 남는다. af·02에 알렸다.


기준 `c2-wp3` **8970b3c7**(c2 05:1x): be68f8c0 + af `wk/af-wp4a` 4ec67ab4. c2가 structure/mod.rs 충돌을 정리했다.
- 따라서 af-wp4a 단계는 빠진다. af-wp4a 머리 = 4ec67ab4, 기준 밖 0커밋.
- c2: fmt만 했고 미빌드다. 통합 빌드가 첫 컴파일이다. 깨지면 파일:줄을 c2에 보낸다.

| 순서 | 병합 | 결과 | 정리 |
|---|---|---|---|
| 0 | 8970b3c7 ← s2a-stockbot | **깨끗함** | 운영 버튼은 본선 판 |
| 0.3 | + af wk/af-wp4a **032ab1d0** (기준 밖 1커밋: catalyst 시험·breadth 재집계) | 깨끗함 | af 05:3x |
| 0.5 | + str32-wp5 **26893bc1** (13eee2b7 + `CANDIDATE_TAGS_RULE` → candidate-tags.2026-10-13.1, 리드 승인. rule .7, A1-1~3, FEATURE_VERSION 1.6.0) | **충돌 2파일** | 아래 §3 (a). 기준 없이 af와 쌍으로 붙이면 structure/mod.rs가 부딪히지만, 기준이 그 정리를 이미 가진 순서(af 다음)에서는 나지 않는다 |
| 1 | + wk/33-kisq2 | 깨끗함 | collector.rs는 기준·wp5·5a-brief와 함께 고쳤다. 쌍 병합도 깨끗하다 |
| 2 | + wk/af-sb31 | 깨끗함 | — |
| 3 | + wk/af-sb43 | 깨끗함 | — |
| 4 | + wk/2a-sb50 | 깨끗함 | — |
| 5 | + wk/33-kr-regvol (c0fd7618) | **충돌 3파일** | 아래 §3 (b). 33이 정리한다 |
| 6 | + wk/ec-reviewC | 깨끗함 | 마무리 해시가 오면 다시 돌린다(세대 22) |
| 7 | + G-01 eeb14c02 | 깨끗함 | — |
| 7.5 | + 02 desk-runner-gate **6c642ff3** (3커밋) | 깨끗함 | 리드 06:0x 포함 결정. 데스크 감사 P0/P1(10-12, da6843db)의 백엔드 짝이다. 5a-brief의 UI 러너 게이트가 이것을 읽는다. 기준·wp5·5a-brief와 쌍 병합도 깨끗하다 |
| 8 | + wk/5a-brief **ecd7fc3d** (26커밋) | 깨끗함 | 5a 05:5x. **러스트 쪽은 한 번도 컴파일되지 않았다**(21파일 +3207/−92: stock-stream live::sweep, surface_http atlas·intraday·materializer·server·hub, desk_projection fx_live, SB-19 처치 durable/runner.rs·service.rs·composition/runner.rs).
|  |  |  | 게이트에서 골든 재생성(시험 이름 한정):
|  |  |  | - `surface_read_models` `read_models_match_their_goldens`: 지수 띠 fx_live
|  |  |  | - `surface_runtime` `golden_runner_models_for_both_markets`: KR 시나리오 1,050/980/1,150 축척
|  |  |  | - ec(c2 8071fa42 `"x": null`, control.kill blank_reason): `surface_analysis` `golden_instrument_models_for_both_markets`(runtime_instrument_kr·symbol_quick_kr), `surface_review` `golden_portfolio_and_review_for_both_markets`(runtime_portfolio_kr·runtime_review_kr), `surface_command` `rows_the_runtime_cannot_read_are_shown_unreadable_never_open`(commands/runtime_auto_kr_unreadable). runtime_position_kr는 위 surface_runtime 재생성에 들어 있다. 예상 diff = *_blank_reason·`"x": null`·세대 21→22. 그 밖이면 멈춘다
|  |  |  | - 재생성 뒤 **새로 더해진 줄만** 대비용 문구(`후보 기록에`·`로트 상태에`·`미진입 기록에`·`테이프 실행 기록에`·`행에 .* 없음`·`를 비워 보냄`·`시나리오에 .* 없음`)로 거른다. 걸린 경로는 ec에게 보낸다. c35d7a680 기준 원래 fixture에 이미 11줄이 걸리고 모두 원인을 적고 있어 대상에서 뺀다(gate.ps1 `generic-blank-reasons.txt`)
|  |  |  | diff를 손으로 보고, 줄바꿈만 바뀐 것은 되돌린다. UI: svelte-check 0/0, vitest 751/752(realism 1건은 그 골든 뒤 통과 예정). vite build·perf-gate는 통합 설치 때 1회 |

wp5(13eee2b7)는 kisq2·5a-brief·regvol·ec와 쌍으로 병합해도 모두 깨끗하다(`merge-tree` rc 0). 02 주의: `golden_scan_setups`가 깨지면 정의 변경이다. 판정 봉이 H에 닿으면 셋업 없음, 창 끝 스윙 저점은 버림. 시험 의도를 지키며 fixture를 고친다. `CANDIDATE_TAGS_RULE` 판 올림은 리드 결정 대기다.

**07:1x — 기준 c2-wp3 84edcf22** (01457adb + 진입 문턱 0.35: plan.rs `below_threshold`, score.rs `ScoreCard::enters`·`ENTRY_THRESHOLD_PPM`, `SCORE_RULE` playbook_score.2026-10-13.3).
- 최신 머리로 다시 돌렸다: af ea350ac0, wp5 26893bc1, sb16 9dd3b0ec, ec 7e7b510c, G-01 eeb14c02, desk-runner-gate 6c642ff3, 5a ecd7fc3d, kisq2·sb31·sb43·sb50·regvol.
- 결과는 같다:
  - 기준+본선 깨끗;
  - 충돌은 wp5(plan.rs 2곳, runner.rs 1곳), sb16(5파일), regvol(3파일)뿐이다.
  - c2의 새 함수는 wp5 정리(Stated → (code, 1), `Missing.value`)와 겹치지 않는다(c2: card 필드만 읽음).
- 게이트에서 볼 것: `golden_playbook_score`(SCORE_RULE .3), `tests/plan.rs`.

## 3. 충돌 정리 방법

**(a) str32-wp5 26893bc1 ← 기준** (abbb88f8 때와 같은 두 파일. 02의 정리 지시 05:4x를 아래에 적었다) (02와 c2가 함께 본다. 리드 규칙은 '충돌은 c2-wp3 정본'이다)

두 곳 모두 양쪽이 각자 더한 것이라 기준 판만 고르면 wp5의 새 기능이 빠진다. 그래서 둘 다 살리고, 한 줄만 02가 맞춘다.
- `composition/plan.rs` 788행 근처: 기준은 `resistance_above`·`zones` 필드를 더했다. wp5는 `score_inputs` 타입을 `Result<Statistic, (&'static str, i64)>`로 바꿨다. → 기준의 두 필드 + wp5의 타입.
- `composition/plan.rs` 3561행 근처: 원인 코드 match. 기준에는 `IndicatorStatus::Stated(code) => code` 갈래가 있다. wp5는 `(cause, number)` 튜플로 바꿨다. → wp5 형태에 `Stated(code) => (code, n)`을 더해야 한다. **n이 무엇인지 02 확인 필요**.
- `composition/runner.rs` 6483행 근처: 기준은 `score_geometry::geometry_readings`, wp5는 `score_inputs::market_readings`를 더했다. → 둘 다 extend한다.
- **02 지시대로 맞출 것**
  - 원인 match:
    - `IndicatorStatus::Stated(code) => (code, 1)`. Stated는 f 값이 있는 상태라 card_record가 f_ppm 갈래에서 먼저 처리한다. 이 갈래는 완전성을 위해서만 있다.
    - `Unknown | Known => causes.iter().find(|(id, _)| *id == reading.id).map_or(("UNKNOWN", 1), |(_, cause)| *cause)`, `causes: Vec<(&'static str, (&'static str, i64))>`.
  - c2 `playbook_card`의 `stated` 거르개(3451~3478행 근처)도 score_inputs Err를 `(code, number)`로 옮긴다.
  - **컴파일 함정**: wp5의 `score_inputs::Missing`에 필드가 늘었다(`{ code, value: i64, detail }`). 기준의 c2 코드는 `value` 없이 만든다.
    - 고칠 곳: plan.rs ~3401(zones Err), runner.rs ~6515·~6577(`missing` 클로저)·~6698.
    - `value: 1`을 넣는다. 뜻 있는 수(예: 보유 봉 수)가 있으면 그것을 쓴다.
  - 차트 골든(`stock-host/tests/fixtures/analysis/golden/*.json`): rule_version이 아직 `scan-setups.2026-10-12.5`이고, .6/.7에서 적중 자체가 바뀐다.
    - 통합 빌드에서 해당 시험 이름으로만 `STOCK_HOST_UPDATE_GOLDEN`을 걸어 재생성한다.
    - diff가 규칙 문자열과 A3·H 닿음·창 끝 변화뿐인지 확인한다.

**(b) regvol c0fd7618 ← 기준(+wp5)** — 셋 다 '같은 자리에 새 데이터셋 추가'라 모두 살린다.
- `rust/stock-lake/src/schema.rs`: 표 줄·import·상수·`KNOWN` 항목에 `regular_session_values`·`volume_profiles`·`rank_snap`을 모두 둔다.
  - rank_snap은 `NO_ROW_RULES`에서 `VI_STATE_DATASET` 바로 뒤에 둔다(02·af 합의).
- `rust/stock-lake/tests/golden_manifest.rs`: 이름 목록에 셋 다 둔다.
- `python/stockbot_io/jobs/_open_commit.py`: **손으로**. 두 병합 함수가 diff에서 엇갈린다. regvol은 `REGULAR_SESSION_VALUES`·`row_id`, af는 `_volume_profile`·`coarser`·`profile_id`. 섞인 줄이 없게 각자 온전히 복원한다.

**(c) 글자 충돌 없이 틀리게 합쳐지는 것** (빌드에서 반드시 확인)
- `stock-lake schema.rs` `KNOWN: [...; N]`: 기준(volume_profiles)·wp5(rank_snap)·regvol(regular_session_values)이 **각자 39 → 40**으로 올렸다.
  - git은 같은 줄을 같은 값으로 바꾼 것으로 보고 40으로 합친다.
  - 정답은 **42**다. 컴파일 오류(배열 길이)로 드러난다. 병합 때 바로 42로 고친다.
- `runner_observations.rs` `KINDS`: 병합 결과는 문자열 19개 + `PREVIEW_KIND` = 20이고, 선언 `[&str; 20]`과 맞다(확인). LANE_FAULT·SCENARIO_V2(기준), DISCOVERY_FAULT(wp5).
- `composition/runner.rs`: 기준·wp5·regvol·ec·5a-brief가 고쳤다. `stock-stream collector.rs`: 기준·wp5(hot_placement 6줄)·SB-42·5a-brief가 고쳤다. SB-42의 세션 분할과 hot_placement가 함께 맞는지 빌드와 시험에서 본다.
- `regular_sessions.rs`: wp5 rvol_tod(`REGULAR_SESSION_TOTALS_RULE` v2, `RegularDay.profile`). 검수 E-X2(RVOL 기준선 분할 미보정)와 같은 파일이다. 이번 릴리스는 고치지 않는다(기록만).

## 4. 게이트 (1회, 리드 슬롯)

정민님 지시(04:2x)에 따라 반복하지 않는다. 통합 머리 하나에 한 번만 돈다.

**조건**: 통합 worktree 하나에 자기 target을 둔다. 외부 crate만 씨앗으로 쓴다. JOBS=2. 1회성 예약 작업으로 돌린다.

**순서**
1. fmt;
2. clippy `-D warnings`(작업 공간 전체);
3. `cargo test` crate별로 나눠서(stock-data·domain·lake·analysis·position·strategy·execution·stream·host lib+tests);
4. release 빌드;
5. stockcore 휠;
6. pytest(전체 `tests/unit`, 그 휠로). stock-py가 `CandidateTerminalReason::ALL`을 내보내므로(ec X1), maturin 휠 재빌드와 Python 계약 시험은 꼭 들어간다.

**첫 실패 후보 (리드 06:0x)**
- 5a-brief의 러스트 21파일(+3207/−92)이 한 번도 컴파일되지 않았다. stock-stream live::sweep, surface_http, desk_projection, SB-19 처치가 들어 있다.
- 게이트가 여기서 먼저 깨질 가능성이 가장 크다. 5a가 바로 고치도록 대기한다.
- 그다음 후보:
  - c2 기준(8970b3c7, fmt만);
  - wp5의 `Missing.value` 4곳;
  - `KNOWN` 42.

**실패 규칙**
- 실패는 그 단계 로그로 판단하고 담당에게 돌린다. 고친 뒤에는 실패한 단계부터 다시 돈다.
- G-01 골든 7개가 틀리면 그 7개만 `STOCK_HOST_UPDATE_GOLDEN=1`로 재생성하고 diff를 확인한다(리드).
- 09:00 regvol·SB-42 슬롯 결과로 그 두 브랜치가 미리 통과했는지 본다. 통과했다면 게이트에서 다시 따로 돌리지 않는다.

## 5. 설치 체크리스트 초안 (마무리 뒤 확정)

**0. regvol 백필 완료 확인 — 이것이 설치의 전제다** (리드 46 결정 04:5x)
- 이유: 설치 뒤 KR SETUPS는 2026-09-14(KRX 애프터마켓 개설) 이후 창 안의 **모든 KR 세션**이 `regular_session_values`에 행을 가져야 판정한다. 하나라도 없으면 그 종목은 `REGULAR_VOLUME_UNKNOWN`이 되어 판정을 안 한다(`derive.rs` `kernel_volumes`·`unknown_from`).
  - 백필 없이 설치하면 국장 Shadow 셋업이 전부 멈춘다.
- 순서:
  1. 09:00 슬롯에서 regvol(c0fd7618)·SB-42를 빌드한다.
  2. 백필 스크립트와 dry run을 준비한다. 새 휠로, 커밋 검증기(`stockcore.lake_validate_rows`)까지 거친다.
  3. 20:00 SB-43b lake 작업 뒤 **리드가** 백필을 실행한다. 표본 → 전체. 범위 `--from 2026-09-14`.
  4. 그다음 통합 설치를 한다.
- **확인 기준** (20세션이 아니라 이것이 정확한 조건이다):
  - KR 유니버스에서 '세션 ≥ 09-14이고 D1 봉이 있는데 regular_session_values 행이 없는 (종목, 세션)'이 **0건**이어야 한다.
  - 0건이 아니면 그 종목 목록을 리드가 받아들일지 정한다.
- 행이 안 나오는 경우: 그날 정규장 분봉(`bars/…/tf=M1`)도 장후 분봉(`bars_ext`)도 없을 때다(`volume_basis.rs:702-720` `kr_kernel_day` → None).
  - 실행 로그의 날짜별 `unknown` 수가 곧 그 수다. dry run에서 먼저 본다.
- 정지일처럼 D1 봉이 없는 세션은 검사 대상이 아니다. kernel_volumes는 저장된 봉만 돈다.
- 설치 뒤 매일: 저녁 쓰기(`minute-kr-daily.cmd`, M1 적재 직후)와 아침 쓰기(`kr-morning-chain.cmd` 1b)가 이어 쓴다. 적재 + 15분부터 읽힌다.

**0-1. 첫 부팅 비용**
- rvol_tod 규칙 v2 때문에 regular_sessions 캐시를 다시 계산한다. restore가 13 s에서 **93 s**로 는다.
- 첫 부팅 메모리 정점은 **3.7 GB**다(SB-19 실측).
- 설치 전 물리 여유 ≥ 6.6 GB를 확인한다.

- **DB 세대 변경 있음 — runtime.sqlite 21 → 22** (리드 05:1x)
  - 원인: ec X1(lot이 끝나면 후보를 `LOT_CLOSED`로 닫음)이 올린다. 04:5x 지도 시점의 브랜치에는 없었고, ec 마무리 커밋으로 들어온다. 해시는 ec가 보낸다.
  - execution 8, human 3은 그대로다(마무리 머리에서 다시 확인).
  - **설치 전 라이브 runtime.sqlite 사본을 뜬다.** 되돌리기는 이 사본으로만 된다. 21 바이너리는 22 DB를 열지 못한다.
    - 배포 step d(백업)가 그 사본이다. 롤백(`-Rollback`)은 그 백업을 되돌리고, 모의 보유 검사를 먼저 한다(4a9f8c19).
  - **step o 첫 부팅 경로를 탄다**(세대가 다르면 첫 부팅이 이관한다).
    - 어제(10-12) 정지가 걸렸던 곳이다. execd가 broker 진술을 기다리며 120 s 뒤 FAILED, 240 s 뒤 강제 종료됐다(SB-27).
    - `Stop-FirstBoot`(d5c2d843)가 최대 300 s 기다린 뒤 끝을 기록한다.
    - **확인 항목**: 첫 부팅 이관 21 → 22, Stop-FirstBoot 결과(stockctl 스스로 내려감, 또는 execd 강제 종료 뒤 다음 부팅 `dirty_restart`), 그 뒤 step o가 패키지 세트까지 간다.
  - **설치 뒤 좀비 ACTIVE 후보 수를 읽기 전용으로 센다**. lot이 끝났는데 ACTIVE로 남은 후보다. 0이 아니면 1회성으로 닫는다(리드 승인).
- **lake 새 데이터셋 둘**: `regular_session_values.v1`(regvol), `volume_profiles.v1`(wp4a).
  - regvol의 백필은 설치 뒤 승인을 받고 작은 표본부터 한다.
  - 아침 체인 1b가 그것을 쓴다.
  - 표본이 비어 있는 동안 KR SETUPS는 `REGULAR_VOLUME_UNKNOWN`으로 판정하지 않는다. **설치 전 정민님·리드가 알아야 할 효과**다.
- **패키지**:
  - step o 기본 세트가 S03S 1.1.0을 포함한다(기준).
  - 리드 지시: KR 패키지 새 판은 KR 러너 세트에만 활성화한다.
    - c2 기준의 새 판: S03S 1.2.0, S04 1.6.0, S04R 1.1.0, S06, S09, S10 1.1.0. `S04_SWING_BREAKOUT/1.6.0/strategy.toml:9`도 'KR 러너 세트에만'이라고 적는다.
    - 활성화 작업(step o 핀, `shadow_first_hour` `ExpectActive`, operator toml에 `STRUCTURE.CONFLUENCE`)은 33과 46이 한다(c2).
  - **정리됨 (05:4x)**: 시장별 패키지 세트는 없다(33 조사, c2 확인). 리드 결정으로 c2가 코드로 고친다.
    - US는 SB-47까지 trigger_tf(M15) 가격 조건을 쓰고, M5 확인은 없다. U5 판의 M1·M5는 optional로 바꾼다. hot_set은 US에 M1·M5 레인을 요청하지 않는다.
    - 새 판을 레지스트리에 그대로 활성화해도 US 회귀가 없다. c2-wp3 새 머리는 약 1~1.5시간 뒤에 온다. 그것이 새 기준이다.
    - **활성화 계획(리드 05:4x)**: 새 판 6개(S03S 1.2.0·S04 1.6.0·S04R 1.1.0·S06·S09·S10 1.1.0) + S11을 전 계정에 활성화한다. step o 핀·`shadow_first_hour` `ExpectActive`·operator toml `STRUCTURE.CONFLUENCE`를 그에 맞춘다(33·46).
  - (기록) 33 조사 05:2x: 기준(8970b3c7)의 배포 스크립트와 `package-set.ps1`·`packages.rs`에는 시장별 패키지 세트가 없다.
    - 활성 세트는 레지스트리 하나이고, 러너 하나가 KR·US 두 계좌를 함께 돌린다. 패키지 문법에도 시장 키가 없다(c2).
    - 그래서 지금 새 판을 활성화하면 **US 계좌에도 적용된다**. 확인 범위는 `git grep`(runner set·market_packages·per-market package 등)이고, 찾지 못했다.
    - 길은 셋이다:
      - (a) KR 전용 판을 US에도 적용하는 것을 받아들인다. US M1 WS 20종목 한계(F9)를 감수한다.
      - (b) 시장 범위를 코드로 추가한다(이번 릴리스 범위 밖).
      - (c) US 계좌를 이번 설치 동안 신규 진입 정지로 둔다.
  - S03S lot이 열려 있으면 step o는 쓰기 전에 멈춘다(drain, 계약 v1.15 7).
- **운영 스크립트**:
  - `C:\stock\bin\*.cmd`(kr-morning-chain·minute-kr-daily)를 교체한다. 해당 작업이 돌지 않는 시각에만 한다. 실행 중인 .cmd 교체는 금지다.
  - 설치 뒤 `register-ops-tasks.ps1`를 다시 실행한다. 그래야 버튼 고정 사본이 4d67eaf1·4a9f8c19 판(F-2·D1)이 된다.
- **정규장 캐시 다시 계산**: wp5의 rvol_tod가 `REGULAR_SESSION_TOTALS_RULE`을 v2로 올린다. 설치 뒤 첫 러너 부팅이 regular_sessions 캐시를 한 번 새로 만든다.
  - SB-19 실측: 캐시 없는 restore는 93 s, 캐시가 있으면 13 s.
  - 첫 부팅이 그만큼 길어지고 메모리 정점도 높다(첫 부팅 3.7 GB).
  - 설치 전 메모리 여유 ≥ 6.6 GB 조건은 그대로 둔다.
- **SB-40**: 기준에 (a)(b)(c)가 있다. 설치 전 순서 행 1d(bdeadb98)를 따른다.
- **시험 수칙** (검수 F §3):
  - 모의 보유·미체결 0을 확인한 뒤 설치한다. 롤백도 같은 검사를 한다(4a9f8c19).
  - 설치 중에는 커밋하지 않는다(HEAD 고정).
- 확정할 것: 각 브랜치의 마무리 머리, 게이트 결과, 설치 시각(장 마감 뒤), step 목록(-Stamp), 롤백 아카이브.

## 6. 병합 실행 기록과 체크리스트 갱신 (06:xx~07:xx)

**통합 브랜치**: `rel/20261013`, worktree `C:\t\33-int`. 맥북 컴파일 회차마다 머리를 올렸다(rel4 fba9067b → rel5 03619d7a → rel6 2b2b24f0). 지금 들어 있는 것:
- c2: wp3 9be03a92, wp6 7b26eac32.
- 02: str32-wp5 dc513956, tod-split d02846a0.
- af: 91ca2ca7.
- ec: e3e1ac16.
- 2a: sb50b 051c40e6, c2970197, SB-38 본선.
- 5a: brief 3cb21703, G-01, desk-runner-gate.
- 33: regvol, SB-42.
- 보류: 2a f34e72831(SB-48 3(a), 독립 검수 대기).

**병합 직후 단계 (리드 46 지시로 체크리스트에 고정)**
1. 충돌 표지 0을 확인한다.
2. **고정 길이 배열 검사기**(`scratchpad/33-release/array_len_check.py <tree>/rust`)로 `[T; N] = [..]`의 선언 N과 실제 원소 수를 대조한다.
   - 여러 브랜치가 같은 배열을 각자 +1 하면, git은 충돌 없이 틀린 N으로 합친다.
   - 이번에 잡은 것: KNOWN 40→42, CANONICAL_DATASETS 8→9, BINDINGS 44→47, KINDS 21.
3. 같은 부류의 '목록 등록' 확인:
   - rank_snap이 행 규칙도 NO_ROW_RULES 자리도 없어 커밋이 거부될 뻔했다. 데이터셋이 늘면 `NO_ROW_RULES` 또는 `dataset_rules` 중 한쪽에 있어야 한다.
4. 새 필드의 구조체 리터럴: 시험 fixture까지 확인한다. 예: runner_parity의 InstrumentFacts 6필드.
5. `cargo fmt --all -- --check`.

**설치 체크리스트에 추가**
- step o PackageSet = S04 1.6.0 · S04R 1.1.0 · S03S 1.2.0 · S06 1.1.0 · S09 1.1.0 · S10 1.1.0 · S11 1.0.0 · S07/S08 1.0.0, 전 계정(f278ecaf 기본값).
  - shadow_first_hour 기대값도 같은 세트이고, 세대 기대는 매개변수 22/8이다.
- **라이브 `C:\stock\etc\deploy.toml`에 `[collector]` 표를 새로 추가하고 그 안에 `ranks = ["VOLUME","FLUCT","US_UP","US_AMOUNT"]` 줄을 넣는다**.
  - 05:1x 확인 결과 라이브 파일에는 `[collector]` 표가 아예 없다. 그래서 줄 하나가 아니라 표를 추가하는 일이다. 배치는 `[capabilities.*]` 표들 뒤, `[identities]` 앞에 둔다.
  - 이 표·줄이 없으면 S11이 든 세트로 deploy init이 `S11_RANKS_NOT_CONFIGURED`로 거부한다(6099c15e). 리허설 §7 4에서 빼고 한 번 더 돌려 이 거부를 미리 본다.
  - `[capabilities."OHLCV.M1"]`이 있어야 한다(없으면 `COLLECTOR_RANKS_WITHOUT_REST_TAPE`).
- 롤백 런북: SB-50으로 미확인 매수가 있는 lot에는 `unknown_buys` 필드가 붙고, 옛 바이너리는 `deny_unknown_fields`로 거부한다.
  - 평시에는 비어 있어 바이트가 같다.
  - 롤백 전 확인: 열린 lot 중 `unknown_buys`가 있는 것 = 0. 모의 보유 검사(4a9f8c19)와 함께.
  - **2a 2eec53b33 뒤(리드 05:4x, b6 확인)**: 저장된 PositionState에 '동결된 lot의 미확인 매수'가 들어갈 수 있다. 옛 바이너리는 이것을 CorruptState로 거부한다.
    - 그래서 롤백은 **설치 전 runtime.sqlite(+wal) 백업 복원으로만** 한다. 세대 22 규칙과 같은 결론이다.
    - 반대 방향(새 바이너리가 옛 행을 읽기)은 문제없다. 이벤트는 직렬화 전용이고 `unknown_buys`는 serde default다.
- **모의 주문 전송(리드 10:0x 변경)**: 오늘 1종목 시험은 하지 못했다. 리허설이 session revision pin 불일치(도구 빌드 bcd94675, 배포 pin 521799c5)로 exit 2였고 아무것도 보내지 않았다. 정민님 조건 '오늘 1종목 시험 통과'가 채워지지 않았으므로:
  - **오늘 밤 설치는 deploy.toml `[[paper]] submit = false`로 한다.**
  - 설치 직후 같은 rel 커밋에서 `cargo build --release -p stock-host --bin kis-paper-one-name --features kis-paper-order`를 돌린다(설치 release와 같은 target).
    - 산출물은 C:\stock\bin이 아니라 별도 폴더에 두고 sha256을 적는다.
    - 33 확인(10:0x): rel 75fc97d98에는 `kis-paper-one-name` bin이 없다(stock-host src/bin·Cargo.toml에 없음, feature `kis-paper-order`만 있음). b6가 도구 코드를 rel에 보내야 한다.
  - 10-14 10:05에 리드가 리허설과 본 시험을 한다.
    - 통과하면 `submit = true` → 'shadow restart'다. 장중 재기동이므로 §8 메모리 사전 점검 ≥ 6.6 GB를 지킨다. 그다음 paper_venue_status order_capability를 확인한다.
    - 실패하면 꺼 둔 채 보고한다.
  - 설치된 옛 버튼 사본에는 모의 보유 검사가 없으니, 켜기 전에 보유 0을 확인한다.
  - 새 사본은 설치 뒤 `register-ops-tasks.ps1`을 다시 돌려야 들어간다.
- Windows 게이트: 맥북 컴파일이 통과한 머리로 `scratchpad/33-release/gate.ps1`을 돌린다.
  - 07:15~09:00은 멈춘다. 같은 머리에서 통과한 단계는 건너뛴다.
- **SB-48 3(a) 승인(리드 07:xx)**: wk/2a-sb50b 093b6ef53(f34e72831 포함). rel7 결과가 나온 뒤 얹는다. 미리 merge-tree로 확인했고 깨끗하다. tests/support/world.rs의 `drain_execd` 도우미는 다른 브랜치와 겹치지 않는다.
  - 정지 뒤에도 일하는 매도가 브로커에 남을 수 있다. 60 s 넘긴 PENDING_CANCEL은 사람에게 넘긴다. 기록은 `execd_drain_left.json`이다.
- **첫 1시간 점검 15행**(본선 8e8490c09): 지난 drain이 살려 둔 주문 = 다음 부팅이 이어받은 주문인지 본다(`DRAIN_LEFT_ADOPTED:n/m`). 본선을 다시 합칠 때 함께 들어온다. 설치 뒤 첫 1시간 점검에서 이 행을 확인한다.
- **설치 전 DB 백업 필수(리드 05:xx)**: runtime.sqlite와 -wal을 함께 백업한다(배포 step d). 세대 22로 올라간 파일은 옛 바이너리가 거부하므로, 롤백은 이 백업에서만 된다.
- **이관 전 live 무결성 확인(리드 05:xx)**: 러너를 내린 뒤, 세대 이관 전에 live runtime.sqlite에 `PRAGMA quick_check`를 돌린다.
  - ec의 사본(04:48, 러너 가동 중 복사)에서 runtime_valuation 트리 131에 찢긴 페이지가 보였다. 복사 시점 문제일 가능성이 크지만 live 상태로 확인한다.
  - `ok`가 아니면 이관하지 않고 멈춘다.
- B 고침(설치 차단): wk/ec-mig22 388d629f9. 21→22 단계가 `candidate_supersession_names_the_successor_package` 트리거를 먼저 내렸다가 같은 이관에서 되살린다.
  - live 사본 리허설: FK 0, 후보 1,974행 SHA-256 동일, 객체 전부 복귀(ec).

**rel8c 이후 병합(07:xx~)** — 모두 git 병합만 했고, 깨끗하다. 배열 길이 스캐너는 0건이다.
- b8e27ba55: c2 c6c48695b(rel7 D 15건).
- c35d7a680: ec 55432e185(starter_ladder 달력).
- 2e82eda77: 5a-brief 3949d7e6c(UI만 — 보유 표 무효선 X 열, 종료 사유 수 = TERMINAL_REASONS.length).
- 1f9cb47ab: ec G-07 eb0a278fa.
  - position_row에 `held`·`not_held_reason`이 붙고, 골든 6개에 `"x": null`이 함께 들어갔다.
  - 그래서 ec의 x 누락 재생성은 diff가 없어야 맞다.
- 남은 것: 2a의 D 8건과 invalidation_model(SB-50).

**다음 릴리스 묶음(이번에 넣지 않음)**: c2-sb47 68376e9d0(c35d7a680 위로 rebase, lane·lane_cause WS_SLOT_FULL), 33 STARTER_ENTRY(아직 착수 전).

**085acfbe3 c2-decl(46 승인, fast-forward)**: 패키지 6개(S03S 1.2.0, S04 1.6.0, S04R 1.1.0, S06 1.1.0, S09 1.1.0, S10 1.1.0)에 `REGIME.COMPOSITE`·`BREADTH.INTERNALS`를 optional로 선언했다(D1, CONFIRMATORY). 판 번호는 그대로다.
- 이전에는 이 둘을 선언한 패키지가 없어 배포가 묶지 않았다. 그래서 regime_bucket은 늘 미정이었고 breadth 행은 늘 unknown이었다.
- 감액 없음(33 확인): `on_optional_missing = DEGRADE_GRADE`를 읽어 수량이나 등급을 줄이는 코드는 없다. 판정 기록에 한 줄 남을 뿐이다.
- 게이트: 패키지 해시를 고정한 시험(golden_policy_params digest, 레지스트리 고정값, freeze_fingerprint)이 움직일 수 있다. 실패하면 c2에게 보낸다.
- 설치에서 확인:
  - deploy init이 두 capability를 묶는지 본다.
  - 첫 D1 마감 뒤 점수 입력에서 `regime_index_vs_sma200_pct`·`breadth_above_sma50_pct`가 `NO_REGIME_FACT`/`NO_BREADTH_FACT`가 아닌지 본다.
  - 운영 package_record에는 이 판들이 없으므로(c2 읽기 전용 확인 0/7) 고정값 충돌은 없다.

## 7. 설치 전 리허설 (리드 05:1x 결정 — 게이트 통과 뒤, 실제 설치 전 1회. 실행은 리드 승인 뒤 33)
이번 설치에서 처음 겪는 셋을 사본에서 먼저 지나간다. runtime 21→22 이관, `[collector] ranks`와 S11 거부, 국면·폭을 선언한 새 패키지 세트다. 기존 `docs/research/2026-10-11-shadow-readiness/rehearse.ps1`(10-11·10-12에 쓴 것)을 쓴다. 러너 단계(`runner`)는 돌리지 않는다.

**준비(읽기만, 라이브 변경 없음)**
1. **릴리스 바이너리**: 게이트를 통과한 rel 머리(지금 4a3a06c62)를 C:\t\33-int 자기 target에서 `cargo build --release --locked --offline -p stock-host -p stock-stream -p stock-broker-view -p stock-analysis -p stock-migrate --bins`로 빌드한다(배포 step a와 같은 패키지).
   - 무거운 cargo 1개다. 리드 슬롯에서 돌리고, 07:15~09:00은 피한다.
   - `-LiveBin` = `C:\t\33-int\rust\target\release`.
2. **live DB 일관 사본**: 러너를 내리지 않고 SQLite backup API를 쓰는 `state_db.py backup`으로 뜬다(파일 복사 금지 — 찢긴 페이지).
   - 명령: `C:\stock\venv-dev\Scripts\python.exe -X utf8 scripts\ops\deploy\state_db.py backup --state-dir C:\stock\state --out-dir C:\t\33-rel-db --quick-check --db runtime.sqlite=10 --db execution.sqlite=5 --db human.sqlite`
   - 크기: 10-13 05:13 기준 runtime 1.71 GB(+wal 70 MB), execution 2.32 GB. C: 여유는 136 GB다.
   - 사본의 quick_check가 `ok`가 아니면 거기서 멈춘다.

**rehearse.ps1 단계** (`pwsh -File docs\research\2026-10-11-shadow-readiness\rehearse.ps1 -Phase <p> -Root C:\t\33-rel -Evidence C:\t\33-rel-evidence -Repo C:\t\33-int -LiveBin C:\t\33-int\rust\target\release -Backup C:\t\33-rel-db -Commit <rel 머리>`)
3. `prep`: 바이너리·DB 사본·라이브 deploy.toml 사본을 만든다. 경로·pipe namespace(`stockbot-33-rehearsal`)는 사본 쪽으로 바꾸고, `[broker_view]`·`[[paper]]`는 뺀다.
   - 그 다음 사본 `C:\t\33-rel\etc\deploy.toml`에 `[collector]` 표와 `ranks = ["VOLUME","FLUCT","US_UP","US_AMOUNT"]`를 손으로 더한다. 라이브 파일에는 `[collector]` 표가 아예 없다(05:1x 확인).
4. `init -Edit set`: `-PackageSet`은 rel 기본값 9개(S04 1.6.0 · S04R 1.1.0 · S03S 1.2.0 · S06 1.1.0 · S07/S08 1.0.0 · S09 1.1.0 · S10 1.1.0 · S11_INTRADAY_MOMENTUM 1.0.0)를 그대로 넘긴다. `-Retire` = ACC_HIDDEN_GEM.
   - rel package-set.ps1에 REGIME.COMPOSITE·BREADTH.INTERNALS 표 템플릿이 있다(05:1x 확인).
   - 볼 것: `rehearsal: Runner::boot passed with <9개> active`, 두 capability가 bound로 나오는지, S11 거부가 없는지.
   - ranks 줄을 빼고 한 번 더 돌려 `S11_RANKS_NOT_CONFIGURED`로 거부되는지도 본다. 이것으로 운영 줄이 빠졌을 때 설치가 거부된다는 것을 확인한다.
5. `firstboot`: 사본 상태에서 첫 부팅 설정으로 스택을 띄운다. 21→22 이관이 여기서 일어난다.
   - 볼 것: 앞뒤 `Generations`(runtime 22, execution 8), SERVING 도달, 정지가 300 s 안에 끝나는지(d5c2d843 경계).
   - 사본 스택은 다른 설치 디렉터리라 라이브 러너의 권한 재고에 잡히지 않는다(cutover.rs `role_of`: 같은 설치 디렉터리의 이미지만 센다). pipe namespace도 다르다.
6. `packages`: step o의 등록 순서(package-set.ps1 `Invoke-PackageSetRegistry`)로 9개를 ACTIVE로, ACC는 RETIRED로 바꾸는지 본다. 열린 lot이 있으면 쓰기 전에 멈추는지도 본다. `packages.json`을 남긴다.
7. `status` → `cleanup`. 증거는 `C:\t\33-rel-evidence`에 남기고 `C:\t\33-rel`을 지운다. `C:\t\33-rel-db`와 릴리스 target은 따로 지운다(파일 단위).

**멈춤 조건**
- 여유 메모리가 3 GB 미만이면 시작하지 않는다(스크립트가 0.9 GB에서 사본 스택을 끈다).
- 배포 스크립트가 도는 중이면 시작하지 않는다(Guard-Start).
- 라이브 Shadow·데스크는 건드리지 않는다.

**§7 승인(리드 05:2x)**: (a) 릴리스 빌드와 (b) live DB backup-API 사본을 승인받았다. 조건은 다음과 같다.
- 시각: Windows 게이트 통과 뒤에 한다. 07:20~09:00은 피한다. 장중에는 여유 메모리 3 GB 이상을 지키고, 그 아래로 내려가면 멈춘다.
- (b): 사본은 backup API로만 뜬다. 먼저 디스크 여유를 확인한다(사본 약 4 GB). quick_check 결과(ok 여부)는 리드에게 보낸다.
- 끝나면 지운다: `C:\t\33-rel-db`, `C:\t\33-rel`(사본 스택). 확보한 용량을 보고한다.
- (a)의 release 산출물은 설치에 다시 쓸 수 있으면 남겨도 된다. 남기면 경로와 이미지별 sha256을 여기에 적는다. 아니면 release target도 지운다.
- 머리: rel10 79b8bfe68은 맥북에서 실행 중이다. rel11 후보 27270deef(c2 818a45f5b, rs_benchmark 각인)는 그 위에 쌓아 두었다.

**rel10·rel11 (05:xx)**
- rel10 79b8bfe68(맥북 실행 중) = 88876cba5 + c2-decl 085acfbe3 + ec 617155a7d(E0618) + 2a 5e2d72d67(SB-50 9건, reducer·manage, coverage 문서, drain 진단) + c2 RS 생산자 c64883ff7(score-geometry.2026-10-13.3).
  - 시험 이름이 하나 바뀌었다: `an_x_break_confirmed_under_unknown_truth_is_sent_once_it_resolves` → `an_x_break_confirmed_under_an_unknown_leg_is_sent_at_once`.
- rel11 593c731f6 = rel10 + 27270deef(c2 818a45f5b, rs_benchmark 각인 SB-56) + 2a 0b418d06f(SB-47 세션별 coverage, TR 생존은 그 세션 프레임만).
  - 0b418d06f 조건(리드): 맥북 stock-stream lib 시험과 Windows 게이트 clippy -D warnings가 통과해야 한다. 실패하면 이 병합만 뺀다(부모 27270deef).
  - 오늘 밤 coverage는 기록 전용이다. 러너가 읽는 것은 다음 릴리스다.
- 다음 릴리스 묶음에 추가: af wk/af-tiers **084d0ed92**(06:2x, d29bccf4 위: TIERS_NOT_READY 상수만)(STRUCTURE.TIERS 생산자, CONFLUENCE zone hold). 합칠 때 DERIVED_CAPABILITIES 배열 길이와 package-set.ps1 템플릿을 확인한다.
- 다음 릴리스 묶음에 추가: af wk/af-sb54 21030aa7(88876cba5 기준). 새 canonical 데이터셋 `sec_fetch_receipts.v1`이다.
  - 배열: stock-lake KNOWN 43→44, stock-py CANONICAL_DATASETS 9→10. 같은 배열을 바꾸는 다른 브랜치와 합칠 때 배열 길이 스캐너와 `dataset_rules`/NO_ROW_RULES 등록을 확인한다.
  - pytest(test_stockbot_io_adverse_disclosure_poll.py, test_canonical_partition_every_dataset.py)는 그 브랜치 휠로만 녹색이다. 설치된 옛 휠로 돌리면 US 커밋 경로가 exit 3이 되는데, 정상이다.
- 다음 릴리스 묶음에 추가: c2 c2-sb56 cb0e683a6(27270deef 기준)이다. 보드별 벤치마크(KOSDAQ)를 다룬다.
  - 컴파일 위험: `ReferenceFact.board`, `Derivations.board_benchmarks` 필드 추가, deploy `universe()` 인자 `Option<&str>`→`&[&str]`, `daily_universe` 인자 추가, evidence CATEGORIES 2→3.
  - 33 확인(05:3x): 27270deef 뒤 rel에 들어온 커밋(2a SB-47·runner 시험)은 ReferenceFact/Derivations 리터럴이나 위 호출을 새로 만들지 않았다. 913dc8a80과 merge-tree도 깨끗하다.
- 다음 릴리스 묶음에 추가: c2-sb54 **fea468774**(06:1x에 dcb965e0c에서 바꿈. 영수증 since_date ≤ 구간 첫날 조건이 더해졌다. af f8a77857e와 merge-tree 깨끗함). 순서는 27270deef → af 21030aa70 → c2 1ff984446 → dcb965e0c다.
  - af-sb54를 안에 담고 있다. 그래서 이 머리 하나를 합치면 af-sb54도 같이 들어온다.
  - 바뀐 곳: US no_news_window가 SEC 8-K와 af의 fetch 영수증을 읽는다. composition disclosure.rs·runner.rs·runner_inputs.rs이고, `news_window`에 receipts 인자가 늘었다(호출처 1곳).
  - 시험: `a_us_window_without_8ks_is_read_only_under_a_covering_receipt`.
- rel 머리 76b60a918(05:4x)은 5a3fecf2a(c2-label)에 아래 두 병합을 더한 것이다.
  - c16c3ba05: 2a 2eec53b33(리드 안전 검수의 SB-50 고침, 오늘 밤 필수). `ReconciledOrder::restated`가 추가됐고, 구조체 리터럴 검사에서 빠진 리터럴은 0건이다(선언 1곳).
  - 76b60a918: af 5cb716aa4(E4-1 뒤 KRX 목이 두 보드를 다 돌려주게 고침, 시험만).
  - af의 day_states 결함(한쪽 보드만 빈 날을 present로 세어 다시 받지 않음)은 af가 같은 브랜치에 따로 고친다. 이번 릴리스에는 넣지 않는다.
- 다음 묶음에 추가: af wk/af-sb54 **8ca77aaea**(06:2x, f8a77857e 위: US --us-since-days 기본 3→100 = 러너 POLL_HISTORY_DAYS, SEC 호출 수 그대로)(21030aa70 위, Python만). 영수증은 그 read의 모든 공시가 실제로 들어간 단일 종목에만 만든다. 종류주가 둘인 filer에서 거짓 '무공시 1'이 나오는 것을 막는다.
  - c2-sb54 dcb965e0c와 함께 넣는다. 33 확인(06:0x): 두 머리의 merge-tree는 깨끗하다. dcb965e0c는 Rust만, f8a77857e는 poll_adverse_disclosures.py와 그 시험만 바꾼다.
- 2a는 오늘 밤 더 넣을 것이 없다(b6 06:0x, rel11 2422fd115에 149311cf4·2eec53b33·cdacea4c0 셋 다 들어 있음).
  - **알려진 위험(오늘 밤 미해결)**: SB-50-CXL. leg2 취소 창이 남아 있고, 원장에 올라 있다. 10-14 아침 보고에 알려진 위험으로 적는다.
- 다음 묶음에 추가: c2-tiers **5faeff8b6**(06:3x, 점수 규칙 .7, 46 A–D 승인)이다. rel 2422fd115 위에 af-tiers d29bccf4·084d0ed92를 병합한 머리라서, af-tiers 대신 이 머리 하나를 합친다.
  - CATEGORIES 3→4(tiers), 패키지 5개 TIERS optional.
  - 패키지 toml에 timeframe이 있으면 warmup_bars도 있어야 한다(rel10 교훈, expand.rs:18-25). 합칠 때 레지스트리 규칙과 대조한다.
  - 모의 병합(33, rel 2422fd115 위 순서대로 merge-tree):
    - 5faeff8b6 → fea468774 → 8ca77aaea: 깨끗하다.
    - c2-sb47 68376e9d0: rel 하나와도 runner.rs가 충돌한다(rel에 RS·rs_benchmark가 들어온 뒤라서).
    - c2-sb56 cb0e683a6: rel과 evidence.rs가, c2-tiers 뒤에서는 glossary.ts도 충돌한다.
    - 두 브랜치는 c2에게 5faeff8b6 위로 rebase해 달라고 요청했다. CATEGORIES 네 범주를 모두 남겨야 한다.
- 다음 묶음에 추가: af wk/af-e41fix **957c5dde5**(5cb716aa4 위). day_states가 coverage 표지 없는 원천 날을 '없는 날'로 보게 고쳐서, ingest_daily가 그날을 다시 받는다.
  - 바뀐 것: Rust `scan::day_states`에 `collected` 인자가 늘었다. 호출 3곳(merge_io.rs, golden_day_states.rs 두 곳)을 모두 고친 것을 33이 확인했다. rel 2422fd115와 merge-tree는 깨끗하다.
  - af 실측(실 lake 읽기): 해당하는 종목·날이 0일이라 설치해도 다시 받는 날은 없다.
  - 새 pytest는 묶음 휠로만 녹색이다.
- **다음 묶음 확정 순서(06:4x, c2 rebase 뒤)**: rel 2422fd115 → c2-tiers **0e1151bc2**(5faeff8b6 + zone_hold_at_e_basis 각인, CATEGORIES 5) → c2-sb54 fea468774 → af-sb54 8ca77aaea → af-e41fix 957c5dde5 → c2-sb47 **99dfb9cba** → c2-sb56 **e65c68897**.
  - 33 모의 병합 결과:
    - 순서대로 merge-tree를 돌렸고 6개 모두 깨끗했다.
    - 합친 트리(probe d465c2eaa)에서 배열 길이 651개는 0 불일치였다.
    - 구조체 리터럴 검사는 9건을 보고했는데, 모두 알려진 enum 변형 오탐이다.
  - 컴파일은 아직 없다.
- 다음 묶음(리드 07:1x 결정, 맥북 golden_a3_real 1 passed): 02 wk/02-a3parity **2b6c10f4c**(18816e2df 기준)다. 새 파일 둘(`stock-data/tests/golden_a3_real.rs`, 픽스처 `a3_real_parity.json` 1.3 MB, 103 사례)뿐이라 충돌이 없다.
  - test_pykrx_containment는 stockbot·scripts·tests만 훑으므로 rust/ 픽스처는 그 대상 밖이다(33 확인).
  - 리드의 맥북 결과를 보고 통합 여부(오늘 밤 또는 다음 묶음)를 정한다.

**Windows 게이트 실행 방식(07:1x)**: 07:12에 09:00 대기 백그라운드 셸이 메모리 위급으로 정리되었고, 그때 게이트는 아직 시작 전이었다. 정민님이 주무시는 동안 **리드 판단으로 1회성 예약 작업을 1번 썼다**.
- 작업: `\33-gate-20261013`, 09:00:30 1회, Limited, Interactive.
- 실행: Windows PowerShell 5.1 래퍼 `scratchpad\33-release\gate-task.ps1`(ASCII)가 실제 pwsh 7.6.6 경로로 gate.ps1을 실행한다.
- 시작 조건: cargo 0, 여유 3 GB 이상.
- 끝나면 status.txt에 `TASK EXIT`를 쓰고 스스로 해제한다.
- 머리: 687ad254f(rel11 2422fd115 + b6 2c7fcdc44 drain 시험 고침).
## 8. 설치 재기동 메모리 사전 점검 (리드 08:3x)
조건: 새 러너 부팅 직전(step h, Shadow 첫 부팅 포함) 여유 물리 메모리가 **6.6 GB 이상**이어야 한다. SB-40 재기동이 07:40~08:30에 다섯 번 시도했지만, 여유가 3.7~4.5 GB여서 모두 사전 점검에서 거부됐다. 아무것도 건드리지 않았다. 1a 부팅 시간 측정은 오늘 밤 설치 재기동에서 한다.

**08:32 실측(읽기만, 총 31.3 GB, 여유 0.5 GB)**
| 무리 | 작업 메모리 | 비고 |
|---|---|---|
| claude.exe 29개 | 6.1 GB(private 13.2 GB) | 작업자 세션들 |
| stock-runtime | 2.8 GB | 라이브 러너. 설치 정지 때 풀린다 |
| stock-analysis(US run --months 26) | 1.1~2.0 GB | 08:31 시작한 데이터 작업(python 부모). 일시적이다 |
| stock-surface(데스크 serve, cmd 부모) | 1.5 GB | 스택 쪽 surface는 18 MB |
| orca.exe 8개 | 1.4 GB | |
| stock-stream | 0.5 GB | 라이브 수집. 러너 정지 때 같이 내려간다 |
| chrome 0.6 · MsMpEng 0.6 · node 0.3 · crypto-runtime 0.2(crypto 세션 것이라 건드리지 않는다) | | |

**여유를 만드는 순서**(설치 step c 전후, 각 단계 뒤 여유를 기록한다)
1. 설치 시작 전에 일시 작업이 없는지 확인한다. 돌고 있는 cargo/rustc, `stock-analysis.exe run`, 데이터 작업 python이 0개여야 한다. 돌고 있으면 끝날 때까지 기다린다. 남의 작업은 죽이지 않는다.
2. 작업자 Claude 세션 정리: 리드가 설치 시각을 공지하고, 각 세션이 스스로 끝내게 한다. 33·46·운영에 필요한 세션만 남긴다. 다른 세션의 프로세스를 이쪽에서 끄지 않는다. 이 단계로 3~5 GB가 확보될 것으로 본다. 미측정이고 세션 수에 따라 다르다.
3. 데스크 serve(stock-surface, 1.5 GB)는 `-StopDesk`(step c)로 내린다. 순서는 데스크를 내리고, 러너를 정지한 다음, 러너가 SERVING이 된 뒤 데스크를 올린다(메모 reboot-runner-boot).
4. 러너 정지(step c)로 runtime·stream·execd 약 3.4 GB가 풀린다. 이 숫자는 부팅할 때 다시 쓰는 양이라서, 정지 후 여유에서 6.6 GB를 따로 확인한다.
5. step h 직전에 여유를 측정한다. 6.6 GB 미만이면 부팅하지 않고 멈춘다. 그다음 2를 더 정리하거나 리드가 판단한다.
- 리허설(§7)의 firstboot도 사본 스택을 띄운다. 라이브 러너가 돌고 있는 동안이면 §7의 3 GB 하한으로는 부족할 수 있다. firstboot 직전에도 여유를 기록한다.
- 다음 묶음에 추가: af deb2d9c22(084d0ed92 위, level_engine.rs sort_by_key 두 줄 — rel의 clippy 고침과 같은 문안). c2-tiers 0e1151bc2 뒤에 합친다(merge-tree 깨끗).
- **게이트 경과(09:0x~09:2x)**:
  - 09:00 회차는 clippy가 level_engine 2건에서 실패했다. 09:05 build-tests(JOBS=2)에서 여유가 0.40 GB까지 내려가 정지선에 걸렸다.
  - a1259044a(기계적 lint 7건) 회차는 clippy --keep-going이 6건으로 실패했다. 09:24 build-tests(JOBS=1)에서 여유가 0.46 GB까지 내려가 또 정지선에 걸렸다. stock-host 시험 rustc 하나가 4.2 GB 이상을 썼다.
  - 6건은 wk/33-lint2 75fc97d98로 고쳤다(plumbing으로 만들어 작업 트리를 건드리지 않았다). 맥북 clippy(stock-host·stock-py 제외 전체 --all-targets)는 0건이었다.
  - rel은 75fc97d98로 fast-forward했다.
  - 3차: `\33-gate-20261013c`, **10:35**(10:05~10:30 모의 1종목 시험 뒤). DEBUG=0 둘, INCREMENTAL=0, JOBS=1, 정지선 0.5 GB(리드 승인). 작업자 세션 종료와 데스크 내림은 하지 않는다(리드).
- **게이트 전에 얹음(리드 09:5x 변경)**:
  - 02 aa920228e(rankfields, fast-forward).
  - b6 wk/2a-d5 8f3bcd8d4(merge → 5a35b4f86):
    - D-5 kr_limit_prices KRX 규칙(실측 20개 일치)
    - kis-paper-one-name 도구(feature kis-paper-order 전용, required-features)
    - pin 불일치 메시지가 양쪽 값을 말함
    - SB-58(MAX_QTY = 1, exit 4 재확인)
  - 게이트 추가 단계:
    - `cargo test -p stock-host --features kis-paper-order --lib paper_one_name`
    - `--test paper_one_name_boundary`
    - `cargo test -p stock-data --lib order_price`
  - 맥북 세 줄이 실패하면 이 병합을 `git revert -m 1`로 뺀다.
  - pin 불일치(b6): 코드 결함이 아니다. 도구(bcd94675)를 배포 릴리스(521799c5)와 다른 커밋에서 빌드했기 때문이다. 설치 직후 같은 rel 커밋에서 빌드하면 맞는다.
- 02 wk/02-krcode 9e22310d1(리드 승인, merge → **2b05005a8 = 10:35 게이트 머리**)이다. 영숫자 KRX 단축코드(0047N0형)를 분석 요청과 진입 리뷰 시장 규칙에서 KR로 받는다. 영숫자 87종목의 분석 요청이 거부되고 KR 보유가 US로 오분류되던 결함이다.- **게이트 3차(2b05005a8) 뒤 얹을 것**:
  - wk/33-lint3 e652a6517: clippy 3차 10건, 기계적이다.
  - 02 930cd7baf: surface_analysis_request 시험 2건. 영숫자 코드를 받게 된 뒤에도 "잘못된 코드" 사례가 남도록 사례를 `KR:0059a0`과 `00593`으로 바꿨다.
  - b6 7b5905cd1(wk/2a-drainreseat): paper_execution drain 시험만 고쳤다. 재부팅이 PAPER의 ACK를 UNKNOWN_RECOVERY로 돌리는 것은 설계다(chain.rs recover_paper, 33 확인). 시험이 대조(match_unknown → resolve_broker_unknown) 뒤에 ACK와 재전송 0을 단언하게 바꿨다.
  - b6 6ed5d3c48(7b5905cd1 위, 리드 11:5x 승인): kis-paper-one-name 보고서에 daily_orders_after(체결 뒤 VTTC0081R 행 수, 보낸 주문 행 유무)를 남긴다. feature 전용이고 결과·종료 코드는 그대로다. 10-14 10:05 시험 판정에 필요하다.
  - 순서: e652a6517 → 930cd7baf → 6ed5d3c48. merge-tree로 차례로 합쳐 봤고 깨끗하다.
  - **재확인 회차(설치 판정)**: `\33-recheck-20261013`, recheck.ps1.
    - golden-command 재생성
    - `clippy --workspace --all-targets --keep-going -- -D warnings`
    - `cargo test -p stock-host --no-fail-fast`
    - `clippy -p stock-host --all-targets --features kis-paper-order`. 도구 코드는 feature에서만 컴파일되어 워크스페이스 clippy가 보지 못한다(33 발견).
    - `--features kis-paper-order --lib paper_one_name`
    - `--test paper_one_name_boundary`
  - 참고(02): KR 소문자 코드를 GET은 대문자로 바꿔 받고 POST는 거부한다. 데스크는 GET 답의 symbol로 요청하므로 실제 문제는 없다.
- **재확인 이후 순서(리드 12:1x)**:
  1. 재확인(`\33-recheck-20261013`, 51fa2396f)이 끝나면 crypto-8c가 슬롯을 먼저 쓴다(약 25분).
  2. 그 뒤 짧은 회차 `\33-recheck2-20261013`(recheck2.ps1)을 돌린다.
     - 얹을 것: 02 9d0f4a35b(glossary와 desk_pattern.rs CALENDAR_UNKNOWN 원인을 세 경우로 나눔)와 5a의 x_blank_reason 고침(실화면 보유 행 결함, 오늘 설치 필수), 기대값 두 개.
     - 돌릴 것: `cargo test -p stock-host --lib desk_pattern`, `clippy -p stock-host --all-targets -- -D warnings`, svelte-check, vitest 전체.
  3. Rust 서버 문구에 남은 '모름'(18개 파일)은 다음 릴리스 SB-62(02)에서 정리하고, Rust 쪽 금지어 검사 시험도 함께 만든다.
- **재확인 결과(12:42, 51fa2396f)**: 6단계 중 clippy 2단계만 실패했다(stock-host 시험 lint 8건). 통과: golden-command(내용 변경 없음), stock-host 시험 전체(게이트 실패 3건 포함), paper_one_name lib, boundary. 대비 문구 0.
- **짧은 회차 머리 becc65616**: 51fa2396f → lint4 0d795bf51(ff, 시험 lint 8건과 lint3 별칭 위치) → 02 9d0f4a35b → 5a d38ee582b.
  - 5a d38ee582b의 glossary 충돌은 02 문구로 풀었다.
  - 정정: view.test x_blank_reason은 실화면 결함이 아니었다. parseEnvelope가 normalizeReasons로 먼저 문장으로 바꾼다. 내가 parsePositionRow만 보고 판단한 것이 틀렸다.
  - crypto-8c가 12:43부터 슬롯을 쓰고(약 25분), 그 뒤 recheck2를 돈다.

## 9. 설치 실행 순서 (20:00 뒤, 리드 46 실행, 관리자 PowerShell) — 초안
머리는 짧은 회차를 통과한 rel 머리(설치 후보로 고정, 그 뒤 rel에는 docs 말고 커밋하지 않는다)다. 저장소는 `-Repo C:\t\33-int`(작업 트리 깨끗)를 쓴다. 이 머리가 정한 세대: runtime 22, execution 8.

**0. 사전(19:30~)**
- §7 DB 사본 리허설 통과(quick_check ok, deploy init ranks 있음/없음, 21→22, packages)를 확인한다.
- **20:00 데이터 작업(af 확인 13:0x)**: 모두 lake와 `--state-dir`(잠금·로그)만 쓴다. runtime.sqlite는 열지 않는다. 러너가 돌든 멈췄든 상관없다.
  - 이번 러너는 volume_profiles를 읽지 않는다(derive.rs:2403 VP_NOT_READY_CAUSE). D1은 쓰지 않으므로 W1·SB-40 부팅 순서도 바뀌지 않는다.
  - 다만 부팅 중에 M1 세대가 바뀌면 첫 부팅 캐시가 섞이므로, **lake 쓰기가 모두 끝난 것을 확인한 뒤 러너를 세운다.**
  - 실행 위치: 두 스크립트 모두 **rel 트리(C:\t\33-int)의 scripts\ops에서** 돌린다.
    - `PYTHONPATH = <scratchpad>\33-release\gate\wheel-unpacked-2b05005a8;C:\t\33-int\python;C:\t\33-int`, python은 `C:\stock\venv-dev\Scripts\python.exe -X utf8`(-I는 PYTHONPATH를 무시하므로 쓰지 않는다).
    - 설치된 휠에는 volume_profile_session이 없고, 두 스크립트는 C:\stock\src에 없다.
    - 2b05005a8 이후 rel의 Rust 변경은 stock-host와 골든뿐이라 lake 행 규칙은 같다.
  - 순서:
    1. SB-43b `move_closing_auction.py`: 먼저 `--dry-run --scratch-root <scratch>`, 그다음 실제로 돌린다. 문서상 `repair_minute_basis.py`가 먼저인데, 이미 적용됐는지 리드가 확인한다.
    2. 매물대 크레온: 15:30 뒤 표본 → 전체. 이미 끝났으면 건너뛴다.
    3. 매물대 lake_m1 KR·US(af 확정본, KR 시작일 09-02는 리드 결정; 겹침 08-20~09-01은 KRX와 맞는 크레온 M5를 그대로 둔다):
       - `P = C:\stock\venv-dev\Scripts\python.exe -X utf8 C:\t\33-int\scripts\ops\build_session_profiles.py --lake-root C:\Users\ddolm\orca\stockbot-v3\data\lake\canonical --state-dir C:\Users\ddolm\orca\stockbot-v3\data\state`(PYTHONPATH는 위와 같다)
       - `P --market KR --from 2026-09-02 --to <SB-43b 정정 뒤 마지막 날>`
       - `P --market US --from 2026-09-04 --to <마지막 날>`
       - **알려진 결함: KR 분봉 단일가 귀속(SB-43c) — KIS 백필 15:30·09:00 봉의 단일가 거래량 부족(겹침 구간 기준 쌍의 약 3.8 %), 정정 뒤 build_session_profiles.py 재실행으로 revision 1 로 다시 씀.**
    4. lake 쓰기 끝을 확인한다.
    5. 설치(아래 1~).
  - af의 재비교(읽기 전용, 약 1 GB)는 설치와 첫 1시간 점검이 끝난 뒤에 한다. 휠 폴더는 그 뒤 af가 알리면 지운다.
- 모의 보유 0, 일하는 주문 0: `Get-PaperHoldingReason`(ops-common).

**1. 러너 정지**: `ops-shadow-stop`(모의 보유 검사 포함). 정지 뒤 live runtime.sqlite에 `PRAGMA quick_check`를 돌린다. `ok`가 아니면 멈춘다.

**2. 메모리 확보(§8)**: 일시 작업 0을 확인하고(cargo, stock-analysis run, 데이터 python), 작업자 세션은 스스로 정리하게 한다. 이후 단계마다 여유를 적는다.

**3. 빌드 → 설치**(deploy-20261006.ps1, `-Repo C:\t\33-int -Commit <머리> -Stamp 20261013a -StopDesk -ShadowStart`)
- `-Step a`: release 빌드(JOBS=2)와 휠, desk dist. 러너가 내려간 뒤 돌린다(메모리).
- `-Step b,c,d,e`:
  - d = 설치 전 백업(backup API + quick_check, runtime.sqlite·execution.sqlite·human.sqlite). **롤백은 이 백업 복원으로만 한다**: 세대 22, SB-50 unknown_buys, 2eec53b33의 동결 lot 미확인 매수 모두 옛 바이너리가 거부한다.
- **deploy.toml 손 편집(f 전)**:
  - `[collector]` 표를 새로 넣는다. `ranks = ["VOLUME","FLUCT","US_UP","US_AMOUNT"]`, 위치는 `[capabilities.*]` 뒤 `[identities]` 앞이다.
  - `[[paper]]`에는 `submit` 키가 없다(= false, shadow_config.rs:848 default). 그대로 둔다.
- `-Step f,g`: f = 설치와 deploy init. S11_RANKS_NOT_CONFIGURED가 없어야 한다.
- `-Step o`: 패키지 세트 9개 ACTIVE, ACC RETIRED. REGIME.COMPOSITE·BREADTH.INTERNALS 표는 템플릿으로 생긴다. 첫 부팅이 21→22 이관을 한다(정지 경계 d5c2d843).
- **메모리 사전 점검: 여유 ≥ 6.6 GB.** 못 미치면 h를 하지 않고 멈춘다.
- `-Step h,i,j,k,m,n,l`: h = 러너 기동, SERVING, user_version 22/8. j = 데스크.

**4. 첫 1시간 점검**: `scripts/ops/shadow_first_hour.ps1`(`$ExpectRuntimeGen = 22`, `$ExpectExecGen = 8`).
- 15행 `DRAIN_LEFT_ADOPTED`.
- 패키지 9개 ACTIVE.
- 생성된 shadow config의 paper submit이 false다.
- 첫 D1 마감 뒤 regime_bucket이 비어 있지 않다(점수 링크에 `score_regime_<bucket>` 있음), `breadth_above_sma50_pct`가 `NO_BREADTH_FACT`가 아니다.
- register-ops-tasks 다시 돌리기(모의 보유 검사가 든 새 버튼 사본).

**5. 도구 빌드(설치 직후, 같은 커밋)**: `cargo build --release -p stock-host --bin kis-paper-one-name --features kis-paper-order`(C:\t\33-int, 같은 target).
- 산출물은 C:\stock\bin이 아니라 별도 폴더에 두고 sha256을 여기에 적는다.
- 같은 커밋에서 빌드하므로 session revision pin이 맞는다(b6).

**6. 10-14 10:05**: 리드가 모의 1종목 리허설과 본 시험을 한다. 통과하면 `[[paper]] submit = true` → shadow restart(§8 ≥ 6.6 GB) → order_capability 확인. 실패하면 꺼 둔 채 보고한다.
- 알려진 위험: SB-50-CXL(leg2 취소 창), 다음 릴리스.

**설치 후보 고정(13:15): rel/20261013 = `becc65616`** — 이 뒤로 rel에는 docs 말고 커밋하지 않는다(설치 중 HEAD 고정).
- 근거가 된 회차(모두 Windows, 이 머리 또는 lint·시험 고침만 다른 직전 머리):
  - 3차 게이트(2b05005a8): build-tests, 골든 재생성, per-crate 17개, feature 시험 3개, 휠, pytest, svelte-check 통과.
  - 재확인(51fa2396f): golden-command, stock-host 시험 전체(drain 인수 시험과 surface_analysis_request 포함), paper_one_name lib·boundary 통과.
  - recheck2(becc65616): desk_pattern lib, clippy stock-host 기본과 feature kis-paper-order(둘 다 --all-targets --keep-going -D warnings), svelte-check, vitest 전체 통과.
- 워크스페이스 clippy 나머지 crate는 재확인에서 --keep-going으로 깨끗했다. stock-host만 lint4로 고쳤다.
- 다음: 15:30 뒤 §7 DB 사본 리허설, 20:00 뒤 §9.

### §9 실행 확정본 (14:4x, 정민님 "설치까지 알아서 진행해", 리드 46 실행) — 위 초안의 3~4를 이것으로 바꾼다
**머리: rel/20261013 = `ada257c59`** (becc65616 + package-set.ps1 OHLCV.M5 템플릿. 리드 승인으로 rel을 한 번 다시 열었다.)

**승격 경로 조사 결과(33)**: 정민님 없이 새 릴리스를 설치하는 승격 경로는 없다.
- Highest 운영 작업(STOCK Ops shadow start/restart/stop, desk, first hour)은 **설치된** 릴리스를 다시 띄우는 용도다. host_deployment.json의 stamp와 commit으로 관리자 전용 C:\stock\bin\ops의 고정 사본만 돌리고, deploy 단계도 b,c,g,h,j,k,m,n,l뿐이다. a·d·e·f·o(빌드·백업·설치·패키지)는 하지 않는다.
- 이 작업들을 다른 스크립트·커밋으로 돌리게 바꾸는 것은 "Highest 작업은 아무 사용자나 고칠 수 있는 스크립트를 돌리지 않는다"는 설계를 거스른다. 그래서 하지 않는다.
- 결론: **정민님께 관리자 PowerShell 명령 한 줄만 부탁한다.** 그 밖은 리드가 한다.

**리드가 먼저 하는 것(비승격)**
1. 20:00 데이터 작업(§9 0의 순서): SB-43b → 크레온 → lake_m1 KR·US → lake 쓰기 끝 확인.
2. 모의 보유 0 확인.
3. 러너 정지: `schtasks /run /tn "\STOCK\STOCK Ops shadow stop"`(설계된 버튼, 모의 보유 검사 포함). 정지 확인 뒤 live runtime.sqlite에 `PRAGMA quick_check`를 돌린다(ok가 아니면 멈춘다).
4. 메모리 확보(§8).
5. `C:\stock\etc\deploy.toml`에 `[collector]` 표와 `ranks = ["VOLUME","FLUCT","US_UP","US_AMOUNT"]`를 손으로 넣는다(capabilities 표 뒤, `[identities]` 앞). 라이브 OHLCV.M1 표가 있어서 COLLECTOR_RANKS_WITHOUT_REST_TAPE에는 걸리지 않는다. `[[paper]]`의 submit은 없음(= false)으로 그대로 둔다.

**정민님 관리자 PowerShell 한 줄**(a~o → 여유 6.6 GB가 될 때까지 최대 20분 대기 → h~l → 운영 버튼 재등록):
```
$d='C:\t\33-int\scripts\ops\deploy\deploy-20261006.ps1'; $a=@('-Repo','C:\t\33-int','-Commit','ada257c59','-Stamp','20261013a','-StopDesk','-ShadowStart'); powershell -NoProfile -ExecutionPolicy Bypass -File $d @a -Step a,b,c,d,e,f,g,o; if ($LASTEXITCODE -eq 0) { $i=0; while ($i -lt 40 -and [int]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory/1KB) -lt 6600) { Start-Sleep 30; $i++ }; if ([int]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory/1KB) -ge 6600) { powershell -NoProfile -ExecutionPolicy Bypass -File $d @a -Step h,i,j,k,m,n,l; if ($LASTEXITCODE -eq 0) { powershell -NoProfile -ExecutionPolicy Bypass -File C:\t\33-int\scripts\ops\opsbuttons\register-ops-tasks.ps1 -Repo C:\t\33-int } } else { 'STOP: free memory under 6.6 GB for 20 min - h not run, call the lead' } }
```
- step a: 15:30 리허설이 같은 target에서 같은 명령으로 release를 빌드해 두므로 거의 바로 끝난다.
- d: 설치 전 백업이다(러너 정지 뒤라 state_db.py backup 그대로). 롤백은 이 백업 복원으로만 한다.
- o: 첫 부팅(21→22)과 9개 세트를 하고, OHLCV.M5·REGIME·BREADTH·CONFLUENCE 표가 템플릿으로 생긴다. 첫 부팅 정지 걸림이 다시 나면 Stop-FirstBoot(d5c2d843)가 경계를 잡는다.
- 실패하면 deploy 로그의 'Resume with -Step …'를 리드가 읽고, 같은 한 줄의 남은 단계만 정민님께 다시 부탁한다.

**설치 뒤(리드)**: 첫 1시간 점검(위 4, `schtasks /run /tn "\STOCK\STOCK Ops first hour"`도 설계된 버튼), 그다음 af 재비교.

**설치 전 마지막 묶음(리드 15:0x 결정)**
- **18:30 마감**: c2-preinstall(1–11, 30 % cap; 0a848c287 1R = 평균가 − 초기 손절, 4ff2f4a6d PM_RULE .2 = 패키지 지문 변경 …), af-preinstall(매물대 리더·원인 문구·띠 폭), 02-preinstall(US 회전율 n ≥ 5). 18:30까지 온 것만 넣고, 나머지는 다음 릴리스다.
- **18:30–19:30**: rel을 다시 열어 병합하고 Windows 재확인 1회(recheck3)를 돈다. 대상은 stock-strategy 시험·골든(지문), stock-host 전체, clippy 기본·feature, vitest다(디버그·증분 끔, JOBS=1). 지문이나 골든이 바뀌면 시험 이름 한정으로 재생성하고 diff를 요약해 리드에게 보낸다.
- **19:30–19:50**: 새 머리로 리허설 init·firstboot·packages를 다시 돈다(release는 바뀐 crate만 다시 빌드). §9의 정민님 한 줄을 새 해시로 고친다.
- crypto 슬롯은 16:30–18:30이다. 15:30 리허설은 ada257c59로 그대로 간다(M5·이관·첫 부팅 검증).
- 18:30 묶음 접수: 02 feceaf29a(wk/02-preinstall, US 유니버스 게이트를 KR처럼 n ≥ 5 평균, n < 5면 NOT_READY TURNOVER_HISTORY_SHORT:n; universe_admitted에 TURNOVER_MEAN_N:n). c2 4ff2f4a6d와 merge-tree 깨끗하다. 다음 릴리스 메모: SB-62b b693351d8을 합칠 때 tests/us_universe.rs HALTED 블록이 충돌하면 feceaf29a 쪽을 남긴다.

### §9 일정 변경 (리드 15:1x, 정민님 "오늘밤 굳이 미장 안 들어가도 되니까 코드부터 확실히 해, 새벽에 하면 된다")
- 18:30 마감은 없앤다. **새 코드 마감은 23:00**이다.
  - 넣을 것: c2-preinstall 전부, af-preinstall(A, B, #4 띠 폭과 골든 diff 검토), 02(feceaf29a, SB-68 생산자 v2, SB-62 d654c5422, SB-62b b693351d8), b6 SB-50-CXL 04c769787(D-5-BAND는 따로 온다), ec SB-52 나머지.
  - SB-47 러너 묶음은 범위 결정 대기다: 99dfb9cba는 runner.rs에서 충돌하고 c2-tiers를 품고 있다.
- Shadow는 오늘 밤 미장에 돌리지 않는다. 20:00 데이터 작업이 끝나고 모의 보유 0을 확인하면 리드가 'STOCK Ops shadow stop' 버튼으로 내린다. 그러면 메모리가 풀려 게이트를 JOBS=2로 돌린다.
- 밤 일정:
  1. 23:00 병합. 미리 본 merge-tree에서 b693351d8의 tests/us_universe.rs 충돌은 feceaf29a 쪽으로 푼다.
  2. 23:30 전체 게이트 1회(러너 정지 상태).
  3. 실패 고침 → 재확인.
  4. 04:00 전후 새 머리로 리허설 init·firstboot·packages.
  5. 정민님 기상 시각에 관리자 한 줄(새 머리 해시로).
  6. 08:00 전 SERVING.
- 15:30 리허설은 ada257c59로 그대로 돈다(M5·이관·첫 부팅 검증). crypto 16:30–18:30도 그대로다.
- 결정(리드 15:2x):
  - SB-47 러너 묶음은 c2 1·2부만 tiers 없이 c2-preinstall 위로 다시 올린다. c2-tiers(점수 규칙 .7)는 다음 릴리스다.
  - STARTER_ENTRY는 02가 맡는다(33은 통합에 집중).
  - SB-47 조건: c2 1·2부와 02 STARTER_ENTRY가 23:00까지 둘 다 오면 넣는다. 하나라도 빠지면 SB-47 러너 쪽 전체를 다음으로 넘기고 US는 M15 규칙을 유지한다.
  - af #4 띠 폭과 tiers 골든은 겹치므로 한 번에 하나씩 검토한다.

### §9 일정 확정 (리드 15:3x; 정민님: 관리자 한 줄은 10-14 07:00, 순서 = 최종 매매 파이프라인 문서 → 코드 하나하나 대조 → 승인 → 코드 검수 → 빌드 → 설치)
- 20:00 데이터 작업(§9 0) → 모의 보유 0 확인 → 'STOCK Ops shadow stop'으로 Shadow 정지(오늘 밤 미장은 쉰다).
- **22:00 중간 병합과 컴파일 확인**: Shadow 정지 뒤 Windows가 비면, 지금까지 온 것(c2-preinstall, 02 feceaf29a·SB-62 d654c5422·SB-62b b693351d8, b6 SB-50-CXL 04c769787)을 rel에 병합하고 빌드와 clippy를 한 번 돈다. 01:00 뒤 일을 가볍게 하려는 것이다.
- **01:00 코드 마감**(문서 대조에서 나온 고침 포함) → 병합.
- 01:30–04:00 전체 게이트(러너 정지, JOBS=2, 디버그·증분 끔) → 고침 → 재확인.
- 05:00 새 머리 리허설 init·firstboot·packages(release 빌드는 바뀐 crate만).
- **07:00 정민님 관리자 한 줄**(§9 확정본의 명령, 해시를 새 머리로 고친다).
- 08:00 전 SERVING, 08:15 아침 체인 전에 끝낸다.

### §9 설치 저장소 = 본선 (리드 15:4x 승인) — 위 확정본의 `-Repo C:\t\33-int`를 이것으로 바꾼다
- 이유: 라이브 deploy.toml의 `repo = 'C:/Users/ddolm/orca/stockbot-v3'`(legacy_root, desk --repo-root)다. deploy init은 `paths.setup_priority`·`paths.regime_basis`가 없으면 이 repo의 strategies/capital/setup_priority.v1.json과 regime_basis를 읽는다. 작업 트리에서 설치하면 패키지(rel, PM_RULE .2)와 우선순위 표(본선, pm .1)가 갈라져 priority_row_missing이 난다. 또 운영이 지울 작업 트리를 가리키게 된다.
- **05:00 리허설 직전**: 게이트를 통과한 최종 rel 머리를 본선 s2a-stockbot에 merge한다(push 없음).
  - 본선의 다른 세션 미커밋 변경(env/kis-paper.env.example, plan/OPS.md, scripts/mem_watch.ps1, US, docs/research/2026-10-08-stage1-readiness.md, ui/node_modules/)은 건드리지 않는다. 병합이 그 파일과 겹치면 멈추고 리드에게 알린다.
  - 15:4x 미리보기: 겹침 0, merge-tree 깨끗하다. 본선에만 있는 비문서 변경은 scripts/research/a3v2_measure.py뿐이다(설치 대상 아님).
- **병합 직후**: 모든 stockbot 세션에 '본선 HEAD 고정 — 설치 끝(SERVING과 첫 1시간 점검)까지 docs 포함 어떤 커밋도 금지'를 알린다(메모 install-head-freeze). 해제는 33이 알린다.
- **05:00 리허설**: 같은 본선 머리와 `-Repo C:\Users\ddolm\orca\stockbot-v3`로 돈다(setup_priority·regime_basis 경로를 실제와 같게 검증).
- **07:00 정민님 한 줄**: 위 확정본의 명령에서 `-Repo`를 `C:\Users\ddolm\orca\stockbot-v3`로, `-Commit`을 <본선 병합 머리>로, register-ops-tasks의 `-Repo`도 본선으로 바꾼다. 해시는 05:00 병합 뒤 여기에 적는다.

### §9 모의 주문 전송 (리드 15:5x 결정, 위 '10-14 10:05' 줄을 이것으로 바꾼다)
- 정민님 조건 두 가지('오늘 1종목 시험 통과', '통합 설치 통과') 중 첫째는 14:22 직접 왕복으로 충족됐다(005930 매수 233,500 → 매도 233,000, 보유 0, 정민님 지시, Shadow 밖).
- **설치는 submit 없이 한다(= false).** 07:00 정민님 한 줄도 그대로다.
- 첫 1시간 점검에서 paper venue `order_capability` OK와 `notices_connected` true를 확인한다. 그다음 리드가 `C:\stock\etc\deploy.toml` `[[paper]]`에 `submit = true`를 넣고 'STOCK Ops shadow restart' 버튼(설계된 Highest 작업: 모의 보유 검사와 MinFreeMB 사전 점검 포함)으로 재기동한다. **09:00 전에 끝낸다.**
- 재기동 사전 점검(≥ 6.6 GB)에 걸리면 08:50까지 기다린다. 그래도 안 되면 정민님께 보고하고 장중 재기동은 하지 않는다(전송 꺼진 채로 둔다).
- 10-14 10:05 kis-paper-one-name 시험은 필수가 아니다. 장 첫 주문이 나가면 리드가 그 체결과 VTTC0081R 행을 확인한다. 도구는 리허설에서 빌드해 둔다(C:\t\33-rel-paper-bin, 필요할 때).
- c2-preinstall 머리 973b810e1(16:0x: 실패한 돌파, breakout_volume_multiple, US_8K_NOT_WIRED, 등급 순서, D행 증거). **롤백 런북 추가**: 55704f7f2가 ManageMemory.breakout_pivot을 sidecar에 더한다(없으면 직렬화하지 않음). 이 값이 든 PB-BRK lot의 sidecar는 옛 바이너리가 deny_unknown_fields로 거부한다. 롤백은 원래도 설치 전 백업 복원으로만 하지만, 롤백 전에 열린 PB-BRK lot이 0인지 확인한다.
- **오늘 밤 묶음 미리보기 wk/33-tonight-base = 65517db50**(16:3x, 빌드 전): ada257c59 위에 c2-preinstall 7e48a8d9f와 SB-47 1·2부 9552fd64a(tiers 없음), 02 7d42243a9(feceaf29a, SB-68, SB-62, SB-62b)와 STARTER_ENTRY 7fc51d7bb, b6 SB-50-CXL 04c769787과 D-5-BAND 69ee1728b, af b89e5a5c3(A–D), ec SB-52 b714cc336.
  - merge-tree는 모두 깨끗하다. 합친 트리의 구조체 리터럴 누락 0, 배열 길이 0 불일치다.
  - **SB-47 조건이 채워졌다**(c2 1·2부와 02 STARTER_ENTRY). US_PRICE_LANE_IS_TRIGGER_TF가 없어진다. 그래서 첫 1시간 점검에 'US lane_cause·WS_SLOT_FULL·hot_placement 표시'를 더한다.
  - 22:00 중간 병합은 이 순서대로 rel에 merge하고 빌드와 clippy를 돈다(Shadow 정지 뒤). af D 골든도 그때 만든다.

## 10. 일정 취소와 범위 확대 (리드 16:0x, 정민님 지시)
정민님: "오늘 밤 넣을 코드가 아니라 목표 최종 형태에 다른 코드작업 다 끝나고 빌드하고 하라고, 왜 자꾸 미루고 배포부터 하려 하냐".
- 15:30 리허설은 16:01에 멈췄다. 33의 프로세스 트리(pwsh, cargo 2, rustc 1)를 끄고 작업을 해제했다. 사본 폴더는 만들어지기 전이었다. 07:00 설치와 22:00 중간 병합은 **취소**한다.
- 설치는 목표 최종 형태의 코드가 모두 끝나고 전체 빌드와 게이트가 통과한 뒤에 한다. Shadow는 지금 버전으로 계속 둔다.
- '다음 릴리스'로 미뤘던 원장 항목은 **전부 이번 범위**다. 33의 몫은 SB-63(deploy 시험이 실제 9개 세트로 init)과 통합이다. 작업자 브랜치를 미리보기 wk/33-tonight-base로 계속 모은다. Windows cargo 슬롯은 한 번에 하나, 0.5 GB 정지선으로 33이 순서대로 배정한다.
- §9의 07:00 절차(본선 병합, HEAD 고정, 한 줄 명령)는 설치 시점에 그대로 다시 쓴다(해시만 새로).
- **저녁 슬롯 규칙(리드 16:3x)**:
  - 저녁에도 cargo를 연다. 무거운 작업은 전체 대기열에서 1개만 돈다.
  - 시작 조건은 여유 ≥ 3 GB, 래퍼마다 0.5 GB 정지선, JOBS=1, debuginfo와 incremental은 끈다.
  - 22:30 뒤 US 장중에도 시작할 때마다 여유를 실측하고, 모자라면 기다린다(우회 금지).
  - Shadow는 그대로 돈다.
  - 20:00 af 데이터 작업(SB-43b, 매물대)은 같은 대기열의 슬롯 하나다. 그동안 cargo는 쓰지 않는다(빌드가 없을 때 2.5 GB 이상 규칙).
  - 대기열: crypto(~18:25) → b6 D-5-BAND·MANAGE check → b6 SB-48-D6 시험(골든 재생성) → c2 A/B → 33 SB-63 → af D 골든. af 데이터 작업은 af가 정한 시각에 끼운다.
  - 빌드는 최종 형태 코드가 다 들어온 뒤 한 번에 한다. 그 전에는 대상별 check와 test만 돈다.
- **통합 미리보기 wk/33-tonight-base = e599a566a**: c2-work 3bfa448ab(c2-preinstall, SB-47, tiers, derive.rs 해법), 02, b6(SB-50-CXL, D-5-BAND, -MANAGE), af(A–D), ec SB-52 8/n. 모두 깨끗하다. 구조체 리터럴 누락 0, 배열 길이 0 불일치다.
- **미리보기 갱신(16:4x~17:0x) = 7d95d649d**:
  - e599a566a 위에 ec SB-52 9/n 286bd51e3(빨리감기), c2-sb54 병합 08a774b0b(US 8-K·sec_fetch_receipts.v1), SB-56 e65c68897 cherry-pick 036062ed9, c2-work ca95e1380 병합 9eddc081f(Part A 시나리오 개정 API + C2-1~3), c2-work 2149a9b00 병합 7d95d649d(C2-4 점수 규칙 .8).
  - 머지마다 merge-tree 깨끗, 배열 0 불일치, 구조체 새 누락 0. 아직 빌드 안 함.
  - 46 대조 요청 확인: wk/af-tiers·c2-sb47은 재배치된 같은 커밋으로 이미 들어 있다(range-diff). af-sb54 브랜치는 없고 영수증 커밋은 c2-sb54 안에 있다. wk/af-sb43은 조상이다.
- **릴리스 노트 주의**: Part A 뒤의 저널 줄(InjectedWire.revisions)은 옛 바이너리가 거부한다(deny_unknown_fields). 개정이 실제로 있는 틱에만 생긴다. 롤백 판단에 넣는다.
- **SB-63 = wk/33-sb63 2dee06e83 (미빌드)**: `the_release_package_set_deploys_and_step_o_binds_what_deploy_init_binds`.
  - 세트는 strategies/packages의 각 전략 최신 판(ACC 은퇴)이고, 판이 오르면 시험이 따라간다.
  - deploy init 자신의 남는-표 거부로 결합 목록을 정하고, init(리허설 포함)과 패키지 전부 활성을 확인한다.
  - package-set.ps1(PS 5.1)의 결합 목록이 init과 같은 순서인지, 손으로 쓰는 8표 밖은 템플릿이 있는지 본다.
  - ps1 절반은 손으로 돌려 통과했다(15개 결합, 7개 템플릿).
- **최종 빌드 뒤 리허설 추가 항목(리드 16:5x)**: c2 점수 규칙 .8(2149a9b00) 영향을 DB 사본 재생으로 센다. 등급별 CAPITAL 링크 수, coverage_low, SCORE_COVERAGE_LOW 거부 수, 이전 빌드 대비 진입 수 변화. 결과는 46에게 보낸다.
- **대기열 갱신**: b6 check(16:44~, 자기 target, 19:15 강제) → c2 Part A(+C2-1~4) → 33 SB-63 → af D 골든 → 20:00~21:00 af 데이터 작업(cargo 0, 46 조건 4개) → 이후 46 추가 배정분은 끝나는 순서대로. crypto는 hold 파일로 우리 대기열이 빌 때까지 멈춘다.
- **미리보기 갱신(17:0x~17:4x) = 46c271695**:
  - a44429b59(ec 10/n) 뒤에 33 Eq 수정 636c8054b가 들어갔다. b6 check가 잡은 E0277이다(InstrumentFacts가 rule .7의 zones를 가짐, Zone은 f64라 Eq 불가). InstrumentFacts와 PlanMarket은 PartialEq만 둔다.
  - 이어서 ec a98941db1(paper.rs at_ns를 tests로 옮김, clippy), b6 ed336794d 병합 b551d7540, 02 46c271695(빨리감기, 10커밋)가 들어갔다.
  - b6 ed336794d 병합 b551d7540은 VI vi_state.v2, SB-66 18:30 확정(SB-56 보드 루프 포함), runner Result, SB-56 Python 시험 2개 수정이다.
  - 02 46c271695는 SB-60, HOT 근접 A 1~4, SB-59, KR ETF·ETN 제외(deploy, 경고만), SB-69다.
  - 머지마다 배열 0, 구조체 새 누락 0이다. 빌드는 아직 안 했다.
- **b6 슬롯 결과(16:44~17:13, Eq 패치 얹음)**: stock-execution·lake·stream --tests, stock-host lib(kis-paper-order), 바뀐 시험 12개, stock-host --tests --features kis-paper-order 전체가 통과했다.
- **runtime 세대 배정**: 23 = 02 SB-55(runner_structure_confluence)다. 다음 요청자는 24다. 모든 ref의 최근 5일 커밋을 git log -G로 봤고 23 이상은 없다.
- **게이트에 꼭 넣을 대상(작업자 요청)**:
  - 02: stock-stream 전체(tape, placement, collector, hot_demand, golden_vi, golden_tape), stock-host(hot_set, lane_cause, latency, runner_observations KINDS 23, tests/runner, shadow_config, us_universe, deploy class_verdict, ranks, desk_pattern), stock-data setups(scan_misses).
  - ec: 골든 재생성 7개(시험 이름) = surface_discover, surface_briefing, surface_market_context, surface_semantic, surface_runtime, surface_review, surface_holding_events.
  - pytest는 미리보기 자신의 휠로 돈다. venv-dev 휠은 sec_fetch_receipts를 몰라 adverse_disclosure_poll 3개가 실패한다(02 확인).
- **17:28 메모리 위급(여유 0.7 GB)**: chrome 5.6 GB와 blender 2.1 GB가 원인이었고, 둘 다 우리 것은 아니다. 33은 손대지 않고 46에게 보고했다. 17:31 회복은 둘이 스스로 종료된 결과다. 이때 c2의 콜드 빌드 build-script가 시작 단계에서 멈췄고, c2는 씨앗 target으로 재시작했다.
- **미리보기 갱신(17:5x~18:1x) = f11279333**:
  - 합친 것:
    - ec SB-52 11/n 515314e45, 12/n f567e8793(귀속 커널 +1,100줄): 빨리감기로 넣었다.
    - af wk/af-intraday f368a4e32: 병합 b53d81901. 공유 struct를 바꿨다(Derivation, Instrument.conf_gen, Confluence, EvidenceKind, VpSource::M15).
    - c2-work 87dd0dd20: 병합 531294674. Part B 구간 상태기계, PB-EVT S07/S08 1.1.0, 구간 익절이다.
    - ec 13/n 72eef1583: 병합 e2daaa3c5.
    - 5a wk/5a-us-context f5119f32e: 병합 f11279333. 섹터 맥락, ReferenceFact.sector_code, regime_basis 1.4.0이다.
  - 머지마다 배열 0, 구조체 새 누락 0이다. 빌드는 아직 안 했다.
  - b6 2ee3855eb(WP8, FAILED_TO_EXECUTE_PROTECTION, SB-65 a)는 c2 Part B와 manage.rs에서 충돌한다. b6가 f11279333 위로 재배치하는 중이다.
- **c2 슬롯 중간 결과**:
  - 씨앗 target에서 `cargo check -p stock-strategy -p stock-host --all-targets`가 오류 0, 경고 0이다.
  - 재배치 전에 난 오류 20개는 b6 price_band의 옛 base 때문이었다.
  - 처음 쓴 콜드 target은 17:19 메모리 위급 때 build-script가 시작 단계에서 멈췄다.
- **설치 직후 KR 업종지수 백필(리드 18:1x, 5a 섹터 맥락)**:
  - 순서: 설치 → 같은 창에서 백필 → 18:30 예약 작업 등록.
    - 백필: `data_jobs/kr_sector_indexes.py --history-sessions 300`, 래퍼 `scripts/ops/bin/kr-sector-indexes.cmd`
  - **백필을 설치 전에 돌리면 안 된다.** 옛 stock-analysis.exe가 KRIDX 46개를 종목으로 넣는다.
  - 설치부터 백필이 끝날 때까지 KR 섹터 두 행은 `SECTOR_BASIS_SHORT:0`이다. 이것이 정상이다.
  - 리허설에서도 같은 순서로 확인한다.
- **미리보기 갱신(18:2x~18:3x) = 713093547**:
  - f213e97cd: ec 14/n, 빨리감기다.
  - d43abc04b: b6 084106e96 병합이다. WP8, FAILED_TO_EXECUTE_PROTECTION, SB-65 a가 들어 있다. manage.rs는 c2의 zone 기억과 b6의 trigger_entries를 둘 다 둔다. 매도는 lot당 하나만 산다(EXIT_WORKING). 보호 결정은 걸린 익절을 먼저 취소한다(PROTECT_CANCEL_FIRST). b6 설명이다.
  - 4aa39857a: 5a 80ccb96dd 병합이다. 섹터 lane을 lake 세대와 판단 가능 시점마다 캐시한다.
  - b1f0926b9와 713093547: 02 ef3125d4a와 c8157ba84 병합이다.
    - SB-70 FEATURE_VERSION 1.7.0, SB-55 **runtime 세대 23**, 순위 30위 너머 읽기, ui_demand.v2, C1-5, KR 클래스 5종이 들어 있다.
    - 순위 호출이 늘어난다(KR 4→28/분, US 6→18/분).
    - 데스크가 KR daily_values 약 71.5만 행을 메모리에 든다. 이 크기는 아직 재지 않았다(설치 뒤 데스크 메모리를 실측한다).
  - 머지마다 배열 0, 구조체 새 누락 0이다. 빌드는 아직 안 했다.
- **설치 체크리스트 추가(리드 18:3x, 02 몫)**:
  1. **KR 아침 체인 08:40 재시도 트리거 추가**:
     - 손으로 등록된 작업이라 저장소에 정의가 없다.
     - 09:20 트리거를 복사해 08:40 트리거를 하나 더 만든다.
     - 백업 XML은 `C:\stock\etc\task-backup-20261006-krchain`이다.
     - 체인 스크립트는 바꾸지 않는다(kr-morning-chain.cmd는 주석만 바뀐다).
     - C1-5의 regular_session_values 자체 유예 120 s가 함께 들어간다.
  2. **KR 클래스 표지 반영 순서**:
     - 설치 → symbol_dictionary 작업(kr_etp_master.json 갱신) → `stock-migrate symbols bootstrap`(승인 파일, 손으로) → 다음 deploy init.
     - 그 전까지 MEMBER_CLASS 표지는 옛 마스터 기준이다.
  3. 02 US 신규 상장 일 단위 판본: us-daily-final.cmd 마지막 단계와 새 exe는 같은 설치로 들어가야 한다.
- **runtime 세대 22→23은 표 추가뿐이다(02 SB-55)**: 설치 단계 d의 마이그레이션 리허설은 live 사본과 체인 경로 둘 다에서 23을 확인한다.
- **미리보기 = 298892c6d (18:3x)**: ec 9b3950424 병합 870f6a834(SB-52 15/n 종목 차트 +1,238줄, §15 (1) 섹터 맥락 표지), 02 147a3dc19 병합(SB-70 daily_values 메모리 하네스, ignored). 구조체 검사의 `chart.rs:549 Packed`는 알려진 오탐(전 548)이다.
- **runtime 세대 배정 갱신**: 23 = 02 SB-55(미리보기에 있음), **24 = b6 범위 킬 kill_scopes**(표 추가, 23 위에). 리허설은 live 사본을 체인 경로로 24까지 올린다. frozen DDL과 golden_migrate 경로 목록도 함께 바뀐다.
- **설치 뒤 예상 상태(b6 D-6 2fdb080c0)**: execd가 READY에 닿는다. READY 뒤 장부 불일치나 UNKNOWN이 있으면 `stockctl health`가 **DEGRADED**(이유 명시)다. 녹색이 아닌 것이 정상이다. 첫 1시간 점검은 그 이유가 장부 불일치·UNKNOWN 중 하나인지 확인한다.
- **33 슬롯에 넣은 측정**: 02 SB-70 데스크 daily_values 책 메모리(KR·US held·peak MiB, live lake 읽기 전용). 결과로 02가 설치 전 열 축소·기간 적재를 정한다.
- **18:38 메모리 0.53~0.6 GB**: c2 시험 rustc(2.66 GB)가 원인이다. c2 가드(0.5 GB) 안이다. 다시 할 때는 --test 1~2개씩 돌리라고 권했다.
- **미리보기 = 739b9ca7b (19:5x)**: 02 2c5e920c5(RawBar Eq 수정) 병합 48e28ce41, 02 f885c9442(러너 GradeBook daily_values 창 = 오늘 전 114세션, DAILY_VALUES_BEFORE_WINDOW) 병합 535d5d899, 5a d7bf2e998(US kis-rest 분봉 turnover 허용 1달러, 5a 조사: 없으면 US M15 약 80 %가 DEGRADED) 병합 739b9ca7b.
  - 33 슬롯 19:29~19:37: workspace check가 02 SB-70의 RawBar `f64: Eq`(E0277) 하나로 stock-analysis와 그 의존(stock-host 전부)을 막았다. 02가 고쳤다. 21:00 뒤 첫 회차는 check → (통과 시) SB-63 → deploy → 02 골든 4개(diff 보관) → liquidity_floor → daily_values_memory(데스크 KR + 러너 창)다.
  - SB-70 측정(옛 머리): KR held 153.6 MiB, peak 210.6 MiB / US 1.0 MiB.
- **설치 체크리스트 추가(리드 19:5x, 02 C1-4 B)**:
  - 매일 아침 러너 재시작(KR 07:40 SB-40 슬롯, US 체인 재시작 슬롯) **직전에 deploy 재해석 단계**를 넣는다.
  - 멱등이고 diff 로그를 남긴다.
  - 재시작이 거절되면 `UNIVERSE_REFRESH_DEFERRED` 표지가 남아야 한다.
  - 예약 작업 연결은 설치 때 46이 한다.
- **재시작 메모리 사전 점검 6.6 GB 재측정(리드 19:5x)**:
  - 오늘 07:40 재시작이 다섯 번 거절됐다(여유 3.7~4.5 GB).
  - 근거는 `scripts/ops/opsbuttons/ops-shadow-up.ps1`의 `-MinFreeMB 6600`이다. 주석은 "a runner boot took the host down by up to 5.6 GB; readiness table 5.1-9"이고, 여기에 1 GB 여유를 더한 값이다.
  - **restart 모드도 이 점검을 옛 러너가 SERVING인 채로 한다.**
    - 정지 때 풀리는 옛 스택(runtime·stream·execd, §8 실측 약 3.4 GB)과 데스크 serve(-StopDesk, 1.5 GB)가 여유에 들어가지 않는다.
    - 그래서 재시작은 사실상 부팅 피크 + 옛 스택만큼을 요구한다.
  - 리허설에서 잴 것:
    1. 사본 firstboot의 부팅 피크다. 여유 최저점과 runtime·stream·execd 작업 메모리 최댓값을 함께 잰다.
    2. 정지 때 풀리는 양이다. 라이브 정지는 설치 때만 하므로 설치 step c 전후 여유 차이로 잰다.
  - 고칠 방향(근거 확보 뒤): restart 점검 = (측정 부팅 피크 + 여유분) − (정지로 풀리는 옛 스택 + 내리는 데스크)다. 또는 정지 뒤 부팅 직전에 한 번 더 재는 2단 점검이다. start 모드(러너가 내려가 있음)는 부팅 피크 + 여유분 그대로다.
  - 이 스크립트는 운영 버튼이 돌리는 파일이다. 고치는 것은 저장소 판이고 릴리스로 들어간다. 설치된 C:\stock\ops 판은 손으로 고치지 않는다.
- **아침 universe 갱신 = 스테이징 → (점검 통과 시) 정지 → 승격 → 기동(리드 20:1x, 위 'deploy 재해석 → 재시작' 줄을 이것으로 바꾼다)**:
  1. 아침 체인이 설치 릴리스의 `C:\stock\bin\stockctl.exe deploy init --stage`를 설치 operator 파일로 돌린다. 02 2ea142ba2이고 미리보기에 있다.
     - 결과물은 `<output_dir>\staged\`(staged.tmp → rename)에 쓴다.
     - stage_manifest.json은 deploy_stage.v1이다. 담는 것: files, base, removes, release_identity, shadow_config_sha256, boot_sha256.
     - 검증은 staged 바이트로 로더와 리허설을 다 돌린다. 하나라도 실패하면 stage가 없다.
     - live에는 universe_diff.json 하나만 쓴다. 그래서 live 세트에 남은 러너는 `UNIVERSE_REFRESH_PENDING`을 말한다.
  2. 07:40 `STOCK Ops shadow restart` 사전 점검(위 메모리 식)에서 거절되면 정지도 승격도 없다. 러너는 PENDING을 계속 말한다.
  3. 통과하면 감사 정지 뒤 `promote` 단계가 `stockctl deploy promote <output_dir> --run-id <run_id>`를 부른다. 33 5ea2746e9가 ops-shadow-up.ps1에서 이 명령을 부른다.
     - NO_STAGE, STAGE_MISMATCH, BASE_MISMATCH는 아무것도 바꾸지 않는다.
     - PROMOTE_FAILED면 백업에서 통째로 되돌린다. 어느 경우든 기동은 진행한다.
     - 성공하면 staged가 `promoted-<run_id>`로 바뀐다.
  4. 표지 이름은 **UNIVERSE_REFRESH_PENDING**(02 코드)이다. 위 C1-4 B 줄의 `UNIVERSE_REFRESH_DEFERRED`는 이것으로 읽는다.
  5. **주의(02)**: deploy는 operator `paths.packages`의 패키지를 컴파일한다. 저장소 checkout을 가리키면 릴리스 뒤의 미설치 소스가 섞인다. 설치 때 paths.packages를 설치 사본으로 고정한다. 아니면 manifest의 release_identity와 실제 컴파일 내용이 어긋난다.
  6. 33의 PowerShell 승격 구현(7ebf6c29c)은 02의 Rust 명령으로 대체해 지웠다. 구현이 둘이 되지 않게 하려는 것이다.
- **부팅 단계별 메모리 계측(33 470828896, 미빌드)**: SHADOW_BOOT_STAGE와 HOST_OPEN_STAGE 줄에 rss_bytes, rss_delta_bytes, peak_rss_bytes, private_commit_bytes가 붙는다. 리허설 firstboot에서 delta 순으로 가장 큰 두 단계를 뽑는다. 줄이는 항목은 원장에 열고 담당은 46이 정한다.
- **미리보기 = 917ebd58f (20:2x)**: 470828896 계측, 5a f65a0145e(필드별 품질), 02 cd197070e(C1-4 B), 33 7ebf6c29c → 5ea2746e9(승격은 stockctl 호출), ec c0523cff4(18/n, 19/n, §15), 02 2ea142ba2(--stage, promote), 5a 5f69259e9(US 섹터 폴, 규칙 .4). 배열은 671개에서 0 불일치, 구조체 새 누락은 0이다.
- **밤샘 대기열(리드 22:2x)**:
  1. 33 첫 회차: workspace check → SB-63 → deploy → 02 골든 → liquidity_floor → daily_values 메모리.
     - 1회성 작업 `33-46ok-slot-sb63-20261013`이고, 컷오프는 08:30이다.
     - 22:14에 시작했다. 여유가 1.2~1.45 GB라 3 GB가 될 때까지 대기 중이다.
  2. **crypto-8c 한 칸**: 1~2 h, -j1, 3 GB에서 시작하고 0.5 GB에서 멈춘다. 시작 신호는 33이 보낸다. 08:30 뒤에는 주지 않는다.
  3. 작업자 회차는 ec → c2 → 5a(휠 + pytest) → b6 → af → 02 순서다.
  - af 데이터 작업 결과(22:15): 크레온 매물대 KR은 63개 파티션으로 끝났다. 2026-08만 gen 2이고, --no-gc라 지운 세대는 없다. SB-43b, lake_m1 KR·US, 10-13 KR 재수집은 아직 안 돌았다. 순서는 46이 정한다.
- **runtime 세대 25 = c2 SB-74 A 영속 결함 수정(리드 22:2x)**: candidate_record 불변 트리거가 시나리오 개정 UPDATE를 거부한다. 25는 b6의 24 위에 미리보기 머리에서 만든다.
  - 리허설은 live 사본과 체인 경로 둘 다 **25까지** 올린다(23 SB-55 → 24 kill_scopes → 25).
  - **릴리스 노트 롤백 주의**: 세대 25(그리고 24·23)로 올린 runtime.sqlite는 옛 바이너리가 열지 않는다. 롤백은 설치 단계 d의 백업 DB로 되돌리는 것이다. Part A의 InjectedWire.revisions 저널 줄도 옛 바이너리가 거부한다(위 주의).
- **33 밤샘 1회차 (22:20~22:26, 985cd86f2)**: workspace check 실패. 02 C1-1의 `stock-analysis/src/scan_setups.rs:182`가 모듈 Result 별칭(인자 1개)에 인자 2개를 넣었다(E0107). 여기서 lib 5건, lib test 17건이 이어 터졌다. stock-host와 그 의존(SB-63, deploy, 골든, liquidity_floor)은 검사되지 않았다. 02가 고친다.
  - SB-70 메모리 실측(live lake 읽기 전용):
    - KR 2023~26(옛): held 153.6 MiB, peak 210.6 MiB
    - **데스크 2026만**: held 39.2 MiB, peak 96.2 MiB
    - **러너 창(04-17~, KR+US)**: held 24.1 MiB, peak 80.1 MiB
  - crypto-8c 한 칸 GO 22:27. 최대 2 h, 00:30을 넘기면 반환한다. 다음은 33 재회차(02 수정 포함)와 작업자 회차다.
- **미리보기 = b2907c0ea**:
  - 들어간 것: c2 e55cff98e(SB-64 book/flow 판독), 02 dc230940e(RANK_OUTSIDE_UNIVERSE, B v1 SETUPS_M15), 5a d3f2a7133(§16 측정 A, c2 스탬프로 정리).
  - 33 package-set.ps1 수정: SETUPS_M15는 operator가 적었을 때 bound다(deploy plan과 같은 규칙). 이 수정이 없으면 step o가 손으로 적은 표를 매 설치마다 지운다.
- **설치 체크리스트 추가**:
  - **STRUCTURE.SETUPS_M15 표(02 B v1)**: live `C:\stock\etc\deploy.toml`에 `[capabilities."STRUCTURE.SETUPS_M15"]`를 손으로 적는다. 모양은 SESSION.ACTIVITY와 같다(provider KIS_WS, freshness 60분). 없으면 장중 셋업이 꺼지고 deploy init이 경고한다. step o는 적힌 표를 유지한다(b2907c0ea).
  - **LLM 키(리드 22:3x)**: 설치 직전에 리드가 정민님께 묻는다. env 폴더의 LLM 키 파일(ANTHROPIC_API_KEY)을 직접 넣으셨는지 확인한다. 없어도 설치는 진행하고, 종목분석 분석 탭은 `REPORT_ENGINE_NOT_CONFIGURED`로 표시한다. 우리 쪽은 env 폴더를 읽지도 쓰지도 않는다(보안 훅).
- **맥 사전 확인(정민님 오늘 밤 예외: "필요하면 맥북 연결해서 써라" 낮, "걍 해, 맥북도 켜놨다" 22:3x — 46 전달, owner-decisions 기록은 46)**:
  - n1(56240cedb) check: stock-host lib 6건(b6 2, 02 2, af 1) → 각자 고침.
  - n2(65a37c9d4) stock-host 제외 test: 279 ok, 8 실패.
    - 맥 전용 1: broker-view 0600.
    - af 3: manifest v3, quotes L1, D 골든 미생성.
    - c2 2: pm_axes 실불일치, 8→9.
    - 5a 1: facts 품질.
    - 02 1: class REIT.
  - n3(8d74af65f) check: observability.rs Snapshot driver_stall 누락 1(33이 고침).
  - n4(aaeb27589) **workspace check 첫 통과(exit 0)**. 전체 test는 진행 중이다.
  - 33 실수: 22:4x SB-63 리베이스에서 upstream을 브랜치 자신의 끝으로 줘서 SB-63 커밋 2개가 브랜치에서 빠졌다. 23:1x에 되살렸다(4ade33e3d·40d97c06f). 22:20 Windows 검사는 SB-63이 있던 985cd86f2에서 돌아 유효하다.
- **설치 체크리스트 추가(리드 23:1x, af 12ab561af)**: `scripts/ops/bin/minute-kr-recheck.cmd`(`--recheck-incomplete`, 결손 장부의 종목·날만)를 KR 세션일 09:35 예약 작업으로 등록한다. 등록은 46이 한다. 가벼워서 장중에 돌아도 된다. 측정치: 크레온 로더 피크 1,373 → 444 MB(af). bars_snapshot_commit 피크는 Windows 회차 휠로 af가 잰다.
- **미리보기 = be115b5b7(23:2x)**: 33 driver_stall 리터럴 수정 + 02 91c863f46·cd0b686a9(+B v1 2·3부) + c2 dd36968f3·019b13105(pm_axes 채움) + 5a 516331443 + af b150e86b8 + c2-rev 6b9ea534b(지지 개정). 대기: 02 b445d5267(재배치), b6 07285e283(⑦, 재배치), c2 문서 aaf78ff69·45c99b698.
- **설치 체크리스트 추가(리드 00:0x, 5a 8534b4b6e)**:
  - 설치 뒤 설치본에서 `market_context.py --phase ecos --history-sessions 725`를 1회 돈다. 일일 작업과 같은 방식이고 env도 일일 작업과 같은 파일이다. 46이 1회성 작업으로 돌린다.
  - 새로 들어오는 것은 국고채 10년(`kr_rate_ktb_10y`) 이력뿐이다. 기존 3년물 등은 재관측이라 버려진다.
  - available_at은 실행 시각이다(PIT).
- **밤 맥 사전 확인 경과(23:3x~00:0x)**:
  - n5·n6·n7·n9: stock-host 컴파일 오류로 무산됐다. 33이 통합 수정한 것:
    - ea6460483: kr_flow E0382, ⑦ MarketId 키
    - d7c104204: ⑦ calendar 차용
    - 66a23e0dd: truth hold 차용
    - 8141d92f6: support 중복 3줄. 원인은 c2의 삽입 스크립트였다(c2 정정).
  - 작성자들이 고친 것: c2 3cdcc3fc7(E0596), ec 6f3b5de0a(news_late E0308).
  - n8: lib 컴파일 첫 통과.
  - **n10(66829a857): 골든 재생성 20단계 전부 통과.** 결과는 `wk/33-goldens` 07691ddfe(85파일)다. 02 OK, ec·b6 검토 중이다.
  - n11: 골든 반영 상태에서 전체 test를 돌리는 중이다.
- **미리보기 = cdfb26617**: b6 182391dd0(capital_base)·5e2ef19cd(D-6 첫 1시간)·7f7036f6a, 02 4ee272ef0, ec c4f3d5e18·6f3b5de0a, 5a d643f3024, c2 19efc0c4b·3cdcc3fc7, 33 통합 수정 4건. crypto는 23:36에 반납했고, ec Windows 슬롯이 23:42부터 돈다.
- **설치 체크리스트 추가(02 SB-64 신용잔고, 예약은 46)**:
  - 명령: `stock-stream --credit-daily --env-file <시세 키> --shadow-config C:\stock\deploy\shadow_config.json --lake-root <canonical lake> --token-cache-dir <돌고 있는 수집기의 캐시 디렉터리> [--rest-rate 8]`
  - `--token-cache-dir`가 없으면 거부한다. 앱 키당 토큰은 하나다.
  - 하루 1회, KR 장 마감 뒤에 돈다. 18:40 Python 작업(약 14/s)과 겹치지 않게 한다. 8/s로 2,854호출이면 약 6분이다.
  - 호출량은 아직 재지 않았다. 키 1회성 실행(--dry-run, 몇 종목 표본)으로 먼저 잰다.
- **미리보기 = d61c65d72**: 5a d216ae612(ECOS 10년물, Python), af 3e3441ada(메모리 #1·#2), 02 b89f16848(credit_balance.v1, KNOWN 47 / NO_ROW_RULES 36). 배열 688 불일치 0.
