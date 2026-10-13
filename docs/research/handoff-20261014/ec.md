# ec 인계 — 2026-10-14 00:5x

정민님 지시(세션 전부 초기화, 리드 46 전달 00:4x)에 따른 인계. ec = SB-52(모든 null 에 정확한 사유) + §15 데스크 공백 담당.

## 1. 브랜치·머리

- worktree `C:\t\ec-sb52`, 브랜치 `wk/ec-sb52`. 코드 머리 `461a2e040`, 그 위에 이 노트 커밋. push 없음.
- 이번 회차 커밋(preview 미반영 — 33 에게 머리 병합 요청함):
  - `edeae2a26` SB-52 20/n — 분석 모델 13파일, refdata 수급 머리·통계 사유, symbol_quick 사유 사전(P-01 1단계), P-01 측정값
  - `63b5aaa8c` wk/33-goldens `07691ddfe`(n10 Mac 골든) 병합
  - `1e0915387` 20/n 후속 — n10 병합이 남긴 `chart_daily_first_page` 를 20/n 첫 쪽 모양으로, 데스크 `instrument.test.ts` 정규화 비교
  - `461a2e040` SB-52 21/n + §15 — 보유 행 raw `sidecar` 의 빈칸 사유, 픽스처 placeholder sidecar → 실 ManageMemory
- preview 에 이미 들어간 이전 회차: `6f3b5de0a`(news_late E0308 수정)까지.
- 33 에게: preview 에 `wk/ec-sb52` 머리를 병합. 20/n 과 후속(`1e0915387`)은 함께 들어가야 한다(아래 §9 첫 함정).

## 2. SB-52 진행 — 21/n

- 1–19/n preview 반영. 20/n·21/n 은 위.
- 남은 알려진 공백(미착수):
  - refdata 시장판 투자자 그룹 칸(investment_trust · private_fund · other_corporation 순매수, 48칸) 사유 없음
  - us_short_volume 의 `sector_source` · `totals` 사유 없음
- 계약: `surface_http/blank.rs` — 같은 객체의 `<key>_blank_reason` 또는 행 `blank_reason`, 코드 ERROR / STALE / NOT_READY / UNJUDGEABLE / NOT_APPLICABLE, 큰 답은 `reason_dict` + `{"ref":"rN"}`. 데스크는 `normalizeReasons` 가 응답 입구에서 문장으로 바꾼다.
- 시험: 각 모델 `reasoned(...)` (= `blank::reasonless_nulls` 비어 있음).
- 중앙 원장(`C:/Users/ddolm/orca/control/tasks/stockbot-v3.jsonl`) SB-52 줄은 갱신하지 않았다.

## 3. §15 남은 것

| 항목 | 상태 | 커밋 | 남은 것 |
|---|---|---|---|
| ① 점수 카드 | 완료 | evidence.rs `insert_score_card`, 데스크 `scoreCard.ts`·`DecisionPath`, c2 `8cfcac221` score_rule | 실화면 확인 |
| 존 id·손절 상향 사유·revision | 완료 | `c0523cff4`(scenario_now·zone·last_raise), `461a2e040`(골든이 실제 존 기계 경로) | 실화면 확인 |
| ② 뉴스 늦은 기사 v1 | 완료 | `2080dfac8` + `6f3b5de0a` (규칙 news-late.2026-10-13.1) | 표시는 overview_route 에서만 찍힘(골든의 overview::read 에는 없음) |
| ⑩ 데스크 실시간 수요 | 완료 | `5d57fccac`(expose → ui_demand.v2), `c4f3d5e18`(분봉 차트가 bars_rest 를 읽음) | 설치 뒤 실누적 확인 — 데스크에 보인·검색한 종목이 수집기 1분봉으로 쌓이는지 |
| 드로어 크기 P-01 | 측정 끝 | `edeae2a26` 메시지 | 없음 |

P-01 측정(1회, debug 빌드, 시험 픽스처, Effort::Dynamic):

- KR: data 16,305 B(20 KiB 미만 — 단언), 봉투 본문 19,531 B, br 6,795 B, gzip 6,599 B, 생성 41–53 ms + 봉투·압축 9 ms
- US: data 11,750 B, 본문 14,856 B, br 5,508 B, gzip 5,392 B, 생성 143–329 ms + 8 ms
- 20 KiB 미만이라 2단계(전송 크기 목표)와 plan/UI.md §19 수정은 필요 없었다.
- 서버 압축: read_model → `Published::build_kind(.., Effort::Dynamic)` 가 br·gzip 을 미리 만들고, `respond` 가 Accept-Encoding 으로 고른다(Content-Encoding·Vary, surface_http.rs 시험).

## 4. 분석 탭·§16 화면(5a 계약) — 미착수

- '분석' 하위 탭(정민님 지시, 순서 = §15 다음)
  - 계약: `git show 847a7dd60:plan/impl/COMPANY-REPORT.md` §1(배치)·§6(읽기 모델)
  - GET `/api/v1/instrument/report?market=&symbol=[&report_id=]` → `ui.company_report.v1`
  - POST `{market, symbol}`(Origin, X-Desk-Token, json) → 202 CREATED · 200 MERGED
  - 화면 요구:
    - 고정 10구획(cover earnings statements business valuation shareholder dilution market calendar risks)
    - 문장마다 근거 칩(번들 항목: 숫자·출처·as-of)
    - check ≠ PASS 면 '검증 실패' + 코드 말
    - 머리 'LLM 의견 · 봇 판단 아님'·생성 시각·as-of·모델·'갱신 가능'
    - 생성 요청 버튼(진행·원인 REPORT_*)
  - 백엔드 아직 없음(R1) — 5a 골든 대기
- §16 측정 화면
  - 계약: 5a `wk/5a-measure` @ `9ebb5dcd8`, `runtime/measure.rs` 모듈 문서
  - GET `/api/v1/runtime/measure?market=KR|US[&account=]` → `ui.runtime_measure.v1`
  - 구획: weekly(밴드 10–30 %) · winners · r_stats(axes playbook·grade·regime·zone) · recalibration(LOCKED, min_n 100) · capacity · capture(CAPTURE_NOT_PRODUCED) · limits
  - 데스크는 서버 값만 표시한다.

## 5. 기준값 확인 — 33 `07691ddfe`

- ec 몫 검토 끝(OK, 33 이 preview 에 병합)
  - 85파일에서 제거된 키 경로 0
  - −613줄 = 정렬된 `*_blank_reason` 형제가 뒤에 붙어 쉼표와 함께 다시 쓰인 줄
  - null 이 된 값 1건(`chart_unaffected_split_lane` setups) = 02 `92307786e`(260봉 보류 폐지)·SB-70 `0d9463533` 의도
- 이 병합이 `chart_daily_first_page` 를 어긋나게 해서 `1e0915387` 로 고쳤다(§9).

## 6. 시나리오 사이드카 디코드 오류 — 해결 `461a2e040`

- 원인: `tests/surface_runtime.rs`({"stage":0/1,…})·`tests/surface_review.rs`({"stage":0})의 placeholder sidecar 는 ManageMemory 가 아니었다. §15(`c0523cff4`) 뒤 골든이 scenario_revision_now·zone 자리에 정직한 디코드 ERROR 를 실었다(b6 발견).
- 수정:
  - `tests/support/world.rs` `manage_sidecar` — 소유자 타입 직렬화로 만든 실 기록
  - KR 로트 = 존 기계가 res-kr-1 띠를 지켜봄, X 960 / H 950
  - US 로트 = TP1_LOCKED, 존 기록 없음
  - 날짜·세션 수는 note_session 과 일치
- 실 기록이 드러낸 운영 공백도 막았다. `position_row` 가 raw `sidecar` 를 그대로 싣고(데스크 드로어 ValueView), 그 null 들(atr_at_entry · backoff · last_session · …)에 사유가 없었다. 이제 `published_sidecar` 가 사유를 옆에 붙인다(중첩 포함, 값 불변).
- 사유 문장은 `truth::memory_blank` 하나에서 나온다. 논지 블록과 공유하고 문장은 그대로다.
- 디코드 실패 경로는 surface_runtime 의 position_row 단위 시험(`{}` → ERROR)이 계속 덮는다.

## 7. 남은 빨강 — ec 것 아님(보고만, 33 에게 전달)

- `surface_runtime_truth` `entry_partial_fill_protective_exit_and_restart_read_back_from_the_ledgers`:327
  - 기대: risk_budget.blank_reason = null
  - 실제: b6 `182391dd0` 의 "러너가 평가액 기준 자본을 게시하지 않음 — 원장 원가 기준…"
  - b6 판단: 단언 또는 픽스처
- 데스크 `ledger.test.ts` P2
  - 기대: '기록 안 됨'
  - 실제: 골든은 SB-62 `e95c4a8e1` 부터 '기록되지 않은 것이지 …'(`6f3b5de0a` 골든에도 있음)
- 경고 `surface_http/runtime/measure.rs:477` field `lot` never read(5a §16) — clippy `-D warnings` 실패 요인.
- 02 열린 질문 — desk_sections Rust 수집기 컷오버
  - 읽기 쪽 계약 답 보냄
  - 남은 것: `system` 구획은 자기 시각이 없어 heartbeat 로 날짜가 찍힌다. job_facts payload 에 시각을 넣고 Rust projection `system_section` 이 옮겨야 한다. expected.json·parity 변경이므로 46 계약 승인이 필요하다.

## 8. 다음 순서

1. 33: preview 에 `wk/ec-sb52` 머리 병합 → Windows 회차.
2. b6 · 5a · SB-62 담당: §7 빨강.
3. SB-52 남은 공백 2묶음 → cargo 슬롯 1회(refdata·us_short_volume, 관련 골든 재생성).
4. §16 측정 화면 → '분석' 탭(5a 골든 도착 뒤).
5. 설치 뒤: ⑩ 실누적, §15 실화면(점수 카드·존·상향 사유·늦은 기사).
6. 중앙 원장 SB-52 갱신.

## 9. 주의할 함정

- **골든을 다른 기반에서 재생성한 두 가지를 병합하면** 깨끗한 텍스트 병합이 어느 쪽도 만들지 않은 골든을 낸다(`chart_daily_first_page`: n10 은 `before_blank_reason` 을 싣고, 20/n 의 first_page_shape 는 그것을 지운다). 골든 병합 뒤에는 그 골든 시험을 다시 돌린다.
- 재생성
  - `STOCK_HOST_UPDATE_GOLDEN=1` + 시험 이름 `--exact`
  - 재생성 시험은 골든을 쓴 뒤에 `reasoned()` 를 단언한다. 실패한 재생성도 파일을 고친다.
  - 줄바꿈만 바뀐 골든(LF↔CRLF, `git diff --stat` 빈 것)은 `git checkout --` 로 되돌린다.
- **placeholder 픽스처는 SB-52 공백을 숨긴다**(sidecar 사례). 픽스처는 소유자 타입 직렬화로 만든다.
- 문자열 줄 잇기 — SB-62 가 `\` 대신 `\n` + 들여쓰기를 써서(STATS_RULE_TEXT) 규칙 문장 중간에 줄바꿈이 게시됐다(20/n 에서 고침). 컴파일·rustfmt 는 못 잡고 골든만 잡는다.
- 데스크 vitest 가 Rust 골든을 직접 읽는다(fixtures/index.ts, view/runtime/instrument/ledger 시험 등 31파일). 골든을 재생성한 뒤에는 그 파일들을 돌린다.
- `rustfmt --check` 는 시험 파일의 `#[path]` 자식(world.rs)까지 본다. 쓰기 모드는 다른 작업자가 고치는 자식이 없는 파일에만 쓴다.
- CRLF 파일 패치는 바이트 단위·개수 단언 치환으로 한다(줄바꿈 혼용 시 조용히 안 맞음).
- cargo 환경
  - `CARGO_TARGET_DIR=C:/t/ec-sb52/rust/target CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0`
  - 슬롯은 33 이 정하고 한 번에 하나다.
  - 33 회차는 cargo=0·여유 ≥3 GB 를 기다린다.
- 모듈 `Result<T>` 별칭(stock-analysis, stock-host service/runner, local.rs, composition)이 있다. 다른 오류형은 `std::result::Result<T, E>`.

## 10. 재료

- worktree `C:\t\ec-sb52` + target 14.36 GB(debug, 이 worktree 전용) — 남은 SB-52 슬롯에 다시 쓰려고 남겼다. 끝내면 junction `ui/desk/node_modules` 해제 → target 삭제 → `git worktree remove` 순서.
- backup 브랜치: 조상인 2개(`pre-ff-718af`·`pre-merge-b2907`)는 지웠다. `backup/ec-sb52-14n`(1커밋)·`backup/ec-sb52-pre-rebase-47f7f4120`(2커밋)은 wk/ec-sb52 에 없는 커밋이 있어 남겼다 — rebase 전 사본, 확인 뒤 삭제.
- scratch: 세션 scratchpad `ec\`(패치 스크립트·슬롯 로그·QUEUE.md) — 세션과 함께 버려도 된다. 계약 요약은 이 노트에 옮겼다.
