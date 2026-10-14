> 리드 6e 가 Sonnet 서브에이전트로 6e-lead.md(10-15 01:5x 판)에서 모은 빌드 목록. 6e-lead.md 가 원본이고, 이 파일은 빌드 직전 한 번 더 대조한다.

# 마지막 빌드·설치 통합 체크리스트 (6e-lead.md 에서 기계적으로 추출)

출처: `docs/research/handoff-20261014/6e-lead.md` (139줄 전체). 표기: `[줄 N]` = 원문 줄 번호. 태그 de/84/8f/lead 와 커밋 해시는 원문이 준 것만 붙였다. 명령·시험 이름·경로는 원문 그대로 옮겼고, 원문에 없는 것은 추가하지 않았다.

기준 맥락: 중간 빌드 없음, 마지막 한 번 [줄 6]. 통합 머리는 시점마다 달랐다(5ffceaf70 → 3951dc398 → 9ae7dba49 → 0712aa013 → 8ae1385bf 등, 원문 기준 마지막으로 적힌 병합 머리는 줄 38의 8ae1385bf). 빌드 트리는 `C:\t\33-int`(detached), 병합 트리는 `C:\t\6e-int`(브랜치 wk/33-tonight-base). 회차 사이에만 `git checkout --detach <통합 머리>` 로 옮기고, 회차에서 재생성한 골든은 33-int 에서 detached 커밋으로 만든 뒤 6e-int 에서 merge [줄 58].

---

## 1. 빌드 전 (잠금·포맷·레지스트리 선행 조건)

### 1-1. 포맷
- [ ] `cargo fmt --all` 을 통합 트리에서 한 번, 마지막 병합 직후·빌드 전, 리드 한 커밋 [줄 98, lead].
  - 줄 98 시점 미정렬 5곳(84 훑기 394 파일): composition/score_inputs.rs(6) · tests/paper_execution.rs(1) · tests/shadow_replay.rs(1) · stock-strategy lifecycle/mod.rs(2) · policy_params.rs(1). 작업 중인 파일이라 그때는 고치지 않음(공백 충돌 방지).
  - 줄 25 시점(10-14 23:5x) cargo fmt 실패 6곳: local.rs:1171 · supervisor.rs:1556 · deploy.rs:3245 · tests/deploy.rs:2772 · toss_venue.rs:2073 · observability.rs:1416 — 빌드 전 `cargo fmt --all` [줄 25, lead].
  - 충돌 메모: 두 목록은 다른 시점의 서로 다른 파일 집합이라 대체 관계가 아니라 누적으로 취급(어차피 `--all` 한 번이 둘 다 덮음). 취소선 처리된 composition/discovery.rs:1199 는 de efccbe3ba 에서 정렬됨 → 제외 [줄 97].

### 1-2. 컴파일 오류 선행 수정
- [ ] observability.rs Snapshot `live_execution_connected: None` 빌드 오류(후속 G) [줄 23] — 줄 25 에서 "후속 작업 A–H 완료(wk/6e-livex a337637fd..38d133b42)" 로 기록됨. 최종 머리에 포함됐는지만 확인.
- [ ] 정적 컴파일 점검: 확실한 오류 9개는 고침(G = ec8a6a9f7). 빌드 직전 `C:\Users\ddolm\.claude\jobs\3b6636ec\tmp\mr` 스크립트(원본 C:\tmp\researcher-mergereview)의 rev 를 최종 머리로 바꿔 재실행 + 배열 길이 수 확인 [줄 26, lead].
- [ ] 줄 63 맥 n15(767c6d127) 플랫폼 무관 빨강 4 — 최종 머리에서 해소 여부 확인 필요(원문은 해소 기록 없음): golden_level_engine_real(af, Windows 실 lake 필요) · no_vague_blank(report/engine.rs "미상" → 8f) · runner truth hold :2617(de) · runner_setups an_x_broken :2705(de, 진단 블록 전달).

### 1-3. Cargo.lock·외부 의존성 (오프라인)
- [ ] 새 외부 의존성(리드 승인, 전권 위임 범위) [줄 111]:
  - quick-xml 0.41.0 (84 desk_collect RSS/Atom)
  - encoding_rs =0.8.35 (8f DART EUC-KR, 의존 cfg-if 만)
  - zip =6.0.0 (8f RPT-G7-L2 DART document.xml, default-features=false, features=["deflate-flate2-zlib-rs"]) — 새 패키지 zip·arbitrary·derive_arbitrary·crc32fast, 모두 로컬 cargo 캐시에서 오프라인 해석 확인(10-14, 컴파일 없음).
  - 병합 때 `cargo metadata --offline` 로 lock 갱신. 그 밖의 새 패키지가 끼면 거부.
- [ ] Cargo.lock(stock-filings) 은 02:5x 통합에 이미 들어감 [줄 62] — 최종 lock 에서 위 의존성과 일치하는지만 확인.

### 1-4. stock-lake 데이터셋 목록 길이 (KNOWN / NO_ROW_RULES)
- [ ] 현재 값 KNOWN 59 / NO_ROW_RULES 46 (10-15 segments.v1 병합 뒤 0b5143fd8 — 리드가 마지막 병합마다 다시 셈) [줄 22, 76]. 다음 병합 때 두 숫자를 다시 센다: `tmp\count_lake2.py <rev>` 방식 = 주석·문자열 빼고 최상위 항목 수 [줄 22].
- [ ] stock-lake golden_manifest(데이터셋 목록·배열 길이 59/46) 와 대조 [줄 76, 8f RPT-N6].
- [ ] 병합 뒤 배열 길이 수 확인 [줄 26].
- 충돌 메모: 줄 22 의 "57/45 → 58/46" 은 시점 차이. 최신 = 59/46.

### 1-5. 사유 코드 레지스트리(84) — 빌드 전에 있어야 하는 코드
- [ ] (de 3a255c673, 줄 46) 호스트가 gate 표(gate.2026-10-14.4, g4l)를 레지스트리에 맞춰 읽으므로 빌드 전에 레지스트리에 있어야 함:
  - LIVE_OUTBOX_FULL (gate 가족)
  - LIVE_DISABLE
  - LIVE_ENABLE 거부 6개: LIVE_ACCOUNT_UNDECLARED · LIVE_STATUS_ABSENT / LIVE_STATUS_UNREADABLE / LIVE_STATUS_STALE · LIVE_VENUE_UNDECLARED / LIVE_VENUE_DISABLED
  - livex 수정의 새 venue-open 코드
- [ ] (84 등록, 줄 25) PAPER_IDENTITY_MISMATCH · EXECD_STATE_NOT_MOVED
- [ ] (84 등록, 줄 35) EXECD_INVENTORY_HANDOFF_* (줄 36 에 EXECD_INVENTORY_HANDOFF_STALE 가 구체 이름으로 나옴)
- [ ] (줄 51, livex 재검수 수정 코드; 레지스트리 등록 여부는 원문에 명시 없음 — 줄 52 "남은 것: … 사유 코드 등록(84)") LIVE_INPUT_WRITABLE · LIVE_IDENTITY_MISMATCH · BACKUP_STOP_VANISHED · LIVE_TOKEN_CACHE_SPLIT · LIVE_TOKEN_CACHE_EXPOSED · BACKUP_STOP_FOREIGN · PROTECTIVE_SELL_WITHHELD · LIVE_CREDENTIAL_CHANGED · MAX_ORDER_AMOUNT_EXCEEDED · LIVE_RECONCILE_OPEN
- [ ] (줄 38) BINDING_LOST (LOW-2) · `account_fingerprint` (ACCOUNT_MISMATCH, 줄 32)
- [ ] (줄 49) CA_LEDGER_UNREADABLE (lake canonical 읽기 없을 때)
- [ ] (줄 37) DESK_BUSY(503, Retry-After 5) — 조건부: RUNTIME_READ_RETRY(503) 는 "맞으면" 추가하는 후속이라 선행 조건 아님.
- 공통: 줄 52 의 "사유 코드 등록(84)" 미완료 표지를 최종 머리에서 확인.

### 1-6. 설정·표 파일 동기 (Rust 시험 입력)
- [ ] setup_priority: 새 빌드는 `strategies/capital/setup_priority.v2.json`(표에서 pm_axis 로 생성). 배포 설정 생성기·package-set·step o 기본값·l2_candidates 키를 함께 v2 [줄 114, de].
- [ ] 패키지 판 전환(de 07:0x): S04 1.6.2 · S04R 1.1.1 · S03S 1.2.1 · S07/S08/S10 1.1.1 · S06/S09 1.2.0 (A1 과 같은 판) [줄 86].
- [ ] STRUCTURE.SETUPS_M15 가 operator.example 에 없어 장중 셋업이 꺼짐(설치 설정) [줄 81, lead 몫].
- [ ] 비교기 라벨 id = STAGE-BOUNDARIES §7 첫 열 [줄 17] — 재생 비교 쪽 선행.

---

## 2. Cargo 시험 (crate 별)

공통: cargo 는 빌드 트리 한 곳에서만, 무거운 cargo 는 1개씩 (원문엔 메모리 규칙이 직접 없고 줄 57 "각 세션은 cargo 를 돌리지 않고 리드에게" 와 줄 18 "cargo 0" 조건만 있음).

### stock-reasons
- [ ] `STOCK_REASONS_UPDATE=1 cargo test -p stock-reasons` → 생성물 갱신(아래 §4) → 같은 시험으로 대조 [줄 93, 84 필요].

### stock-host
- [ ] stack_health_cases (84 c4c134c09) [줄 92]
- [ ] surface_command commands 골든 전부 (84 1953c54f6·b6b7ee8aa) [줄 92]
- [ ] 개요·뉴스 골든 (84 9f983ed5c) / symbol_plan_none·사유 있는 symbol_plan 골든 (84 e2e5b7c4e) / discover·candidate_row·candidates·screener·runtime_candidate·briefing 골든 (84 ③ e99086187·527f6b384) / 데스크 chart 골든 5 / atlas US 등 [줄 92] — 재생성 대상, 세부 §4
- [ ] `tests/shadow_replay.rs` (재생 비교 하네스) [줄 14, 18]; 태그 쪽 빌드 `cargo test --release -p stock-host --test shadow_replay --no-run` [줄 18]
- [ ] sections::business · sources::business · bundle every_source · tests/report_worker (8f RPT-N8) [줄 75]
- [ ] sections::risks::tests (8f RPT-N6) [줄 76]
- [ ] stock-host ± `toss-live-order` feature [줄 54, 빌드]
- [ ] Windows 전용(맥에서는 안 돎, Windows 에서 통과 확인): cutover · process_service · surface_command · broker-view [줄 63]
- [ ] Windows 전용 시험 2개(icacls env, stock-ipc 파이프 상대) — 리허설 확인 겸 [줄 48]
- [ ] tests/paper_execution.rs · tests/deploy.rs 는 fmt 대상 [줄 25, 98]

### stock-broker-toss (8f 아님, 리드 서브에이전트 wk/6e-toss, a404792c2)
- [ ] 3구성: 기본 · `net` · `order-submit` [줄 54]
- [ ] broker-view `--all-targets` [줄 54]

### stock-lake
- [ ] golden_manifest (데이터셋 목록·배열 길이 59/46) [줄 76]
- [ ] golden_segments · golden_canonical · golden_manifest [줄 75]

### stock-domain
- [ ] golden_segments · golden_arrow_lake · golden_contract [줄 75]

### stock-analysis
- [ ] ownership [줄 74]
- [ ] tests/deep.rs [줄 73]
- [ ] relations_kr · segments_kr/us/lake · relations_lake · customers_us · dart_grid · risk_factors · provider_cache [줄 75]
- [ ] risk_factors::tests · report_layout(골든 + 예시 문서 2) [줄 76]
- [ ] valuation fixture: `rust/stock-analysis/tests/fixtures/valuation_input_cases.json` 등을 `SB6_NATIVE_VALUATION_FIXTURE_DIR` 로 pipeline 시험 돌려 다시 뽑기 (8f) [줄 92]
- [ ] level_engine_real_golden (띠 서로소 수정 f5128e8a4) [줄 92]
- [ ] golden_level_engine_real (af, Windows 실 lake 필요) — 맥 빨강, Windows 실 lake 필요 [줄 63; 줄 137 "af D 골든(실 lake)"]
- [ ] report-bundle 실 lake 1회 (5a) [줄 137]
- [ ] no_vague_blank (report/engine.rs "미상", 8f) [줄 63]

### stock-filings
- [ ] plan/listing · statements kr 소각 시험 [줄 74]
- [ ] dart_business · sec_tenk [줄 75]
- [ ] dart_risk · sec_tenk · sec_form4 단위 [줄 76]

### 그 밖
- [ ] runner: truth hold :2617 (de) · runner_setups an_x_broken :2705 (de) [줄 63]
- [ ] runner_setups a_missing_m1 은 이 노트에 없음(제외).
- [ ] 줄 54 빌드 3구성 위 참조.

---

## 3. Clippy 대상
- [ ] 전체 `clippy -D` (경고 일괄 정리 검증; Windows 일) [줄 137]. 24건 일괄 정리는 02:5x 통합에 들어감 [줄 62].
- [ ] stock-data / stock-stream / stock-domain 린트 수정은 이미 통합됨 [줄 62].
- [ ] RPT-N8 의 "clippy 3 crate" — 어느 3개인지 원문에 이름 없음 [줄 75] (분류 불확실에 기재).

---

## 4. 골든 재생성 (무엇을, 어떻게)

방법 일반: 회차에서 재생성한 골든은 33-int 에서 detached 커밋 → 6e-int 에서 merge [줄 58]. env 이름이 노트에 직접 적힌 것은 아래 2개뿐.
- [ ] `STOCK_REASONS_UPDATE=1 cargo test -p stock-reasons` → `ui/desk/src/lib/generated/reasons.v1.json` · 대응표 갱신(84 새 reasons 시험이 필요) → 같은 시험으로 대조 → vitest(registry.setup.ts) [줄 93].
- [ ] `STOCK_HOST_UPDATE_GOLDEN`: 이 노트에는 이름이 나오지 않음(테스트 이름으로 한정하는 규칙도 이 파일에는 없음). 필요 시 별도 메모리 문서 참조.
- [ ] `SB6_NATIVE_VALUATION_FIXTURE_DIR`: 8f 밸류 fixture(`rust/stock-analysis/tests/fixtures/valuation_input_cases.json` 등)를 이 변수로 pipeline 시험을 돌려 다시 뽑기 [줄 92].

재생성 대상 목록 (줄 92):
- [ ] 84 stack_health_cases — c4c134c09: 실거래 execd 단독 미가동 → 200 + live_execd, 다른 행 장애 → 503
- [ ] 84 개요·뉴스 골든 — 9f983ed5c (공시 kernel 칸)
- [ ] 84 symbol_plan_none · 사유 있는 symbol_plan 골든 — e2e5b7c4e (코드 머리 빠짐)
- [ ] 84 surface_command commands 골든 전부 — 1953c54f6 · b6b7ee8aa (order_accounts 칸) + 데스크 vitest(orderTicket · live · commands)
- [ ] 84·8f 1단 없는 심층 — 1867c91fc · 24b515e63: instrument_overview · financials · symbol_quick kr/us (valuation null + VALUATION_STAGE1_MISSING) + 그 골든을 읽는 데스크 TS 시험
- [ ] 84 ③ — e99086187 · 527f6b384: discover · candidate_row · candidates · screener · runtime_candidate · briefing 골든 + ui 픽스처 `runtime_candidate_kr.json` (옛 KR 스캔 구획·candidate_detail 삭제)
- [ ] 84 데스크 chart 골든 5 (overlay 규칙 판 · period_returns)
- [ ] atlas US (market_map_us · sector_tree · field_us_semis 등) · 미장 분석 overview (G10)
- [ ] 8f 밸류 fixture (위 SB6_NATIVE_VALUATION_FIXTURE_DIR)
- [ ] 레벨 엔진 level_engine_real_golden (띠 서로소 수정 f5128e8a4)
- [ ] 줄 60-63: 02:5x 시점 "기준값(키 단위로 *_blank_reason 추가만 확인)" human_command · semantic · sector_flow — 이미 통합 완료, 재생성 아님.
- [ ] 줄 75 stock-lake/domain golden_* 도 계약 항목 48 arrow.segments 변경과 함께 확인(휠 재빌드와 연동, §5).

---

## 5. Python · stockcore 휠 · pytest

- [ ] stockcore 휠을 통합 머리에서 Windows 회차로 빌드 (15:40 뒤) [줄 84]. 최종 휠로 pytest 실패 재확인:
  - pytest 34 실패 중 33 = venv-dev 휠(10-12) 원인 → 최종 휠로 재확인 [줄 112, 84]
  - pytest 7 실패 = venv-dev 휠(10-12) 에 features_snapshot_commit 없음 → 최종 휠로 재확인 [줄 113, 84]
- [ ] 휠 재빌드 필요: 계약 항목 48 `arrow.segments` [줄 75, 8f]; `test_stockcore_conformance::test_c` [줄 75]
- [ ] `test_stockbot_io_symbol_features` (stockcore `features_snapshot_commit` 휠 필요) [줄 72, 8f RPT-N3/N7]
- [ ] `test_reference_data_jobs` [줄 73, 8f]
- [ ] `test_analysis_requests_answer` (stockcore `analysis_merged` / `stage1_key` 휠) [줄 74, 8f]
- [ ] pytest `business_reports` · `ownership` [줄 75, 8f]
- [ ] `us_core_screen_parity` 시험 [줄 113, 84 ddfbad7af]
- [ ] 재생 비교 스크립트(`scripts/research/replay_compare.py`) = py_compile 만 (빌드 없음) [줄 14]
- [ ] 기억 규칙: Python 은 저장소 밖 venv-dev (AGENTS.md); 이 노트에는 별도 지시 없음.

---

## 6. 데스크 (vitest · svelte-check · perf-gate · 실화면)

- [ ] vitest: orderTicket · live · commands (84 surface_command 골든과 함께) [줄 92]
- [ ] vitest: 골든을 읽는 데스크 TS 시험 (1단 없는 심층 골든) [줄 92]
- [ ] vitest: `registry.setup.ts` (reasons.v1.json 재생성 뒤) [줄 93]
- [ ] svelte-check 오류 1: `CommandPalette.svelte:140` (ec 5d57fccac) → 84 [줄 64]. 최종 머리에서 해소 여부 확인.
- [ ] `svelte-check --fail-on-warnings` 경고 정리 한 바퀴 가능성 (84) [줄 96]
- [ ] perf-gate: 이 노트에는 언급 없음. (분류 불확실에 기재)
- [ ] 데스크 실화면 확인 (설치 뒤; 노트에 적힌 것):
  - 자동매매 분석 페이지 (84 4d36c5c1f, §9-6) 설치 확인: 데스크 계정이 `state\live-execd\` 읽기 가능 · 브로커 뷰와 실거래 execd 의 계좌 지문 일치(다르면 ACCOUNT_MISMATCH) [줄 32]
  - 데스크 멈춤 수정 (84 d1bd8d08c) 설치 뒤 SLOW 로그 확인: 시작 직후 runtime 경로 30 s+ 정체 → `data/state/logs/desk/serve-<KST>.log` [줄 37]
  - 데스크 계정은 `state\paper-execd` 읽기 필요 [줄 40]
  - 설치 후 02 system 구획·desk_collect 등 화면 실확인은 노트에 별도 항목 없음.

---

## 7. 빌드 후 측정 (누가 측정하는가)

- [ ] (af/8f, 최종 휠) 인벤토리 #8 analysis_scores (84 b1a3d6186·30e3b95d3·704260eb0·1637b45eb) 옛/새 — 변경 회차 배치 최고 메모리 KR·US, 벽시계, 요청 하나의 최고 메모리 (현재 deep 문서 비압축 0.43 GB KR / 1.13 GB US, scores 76 / 239 MB) [줄 73]
- [ ] (8f G15) `/api/v1/instrument/report-data?section=valuation` 지연·RSS (상주 캐시 없음, 무거우면 그때 결정) [줄 117]
- [ ] (84 A 집계 바인딩 + C 구획별 elapsed_ms 뒤) data_completeness KR 실행 시간 (10-14 기준 529 s) — 설치 첫 16:50 실행으로 확인 [줄 117]
- [ ] (설치·리허설) desk_sections 파이썬 정점 전/후 · Rust desk-collect RSS·시간 · standalone RSS · 미빌드 Rust 약 5,600 줄 첫 컴파일 [줄 102]
- [ ] (84 core_screen US → Rust, ddfbad7af) 약 5,600 종목 속도·메모리 [줄 113]
- [ ] (84 6f537b59c·c74393e7a) bars_rest_coverage — 리허설 실측 한 줄: live 레인 lake 쓰기량 · coverage 파티션 크기 (KR 하루) [줄 110]
- [ ] (84) universe-stage.ps1 — 리허설 정점 실측해 `-NeedMB` 기본 6,600 고치기 [줄 89]
- [ ] (lead) 신용잔고(stock-stream --credit-daily) 예약 작업 없음 + 호출량 실측(키 실행) [줄 81]
- [ ] (8f) KOSDAQ vol target 측정 — 적재 뒤 (vol_target_kosdaq/kospi.json) [줄 84]
- [ ] (재생 비교) 첫 팔 30분 시험 구간에서 볼 것: 남겨 둔 KR-PAPER-1 decision_run 행이 부팅을 막는지, 정지 시점 IPC outbox 미확인 프레임 유무 [줄 18]
- [ ] 데스크 서버 정점·SLOW 로그 [줄 37]

---

## 8. 호스트 리허설 확인

### 8-1. 재생 비교(S7) — 리드 트랙 [줄 14-19, 설계 eeaf3fc9b / 병합 fd0b5230a]
- [ ] 실행 조건: 최종 게이트 통과 뒤, cargo 0, 여유 ≥ 6 GB, 한 팔씩, 첫 팔 30분 시험 구간. 결정성 = 새×새2 Parquet 바이트 + 표 digest 동일.
- [ ] P 판: `scripts\research\run_replay_compare.ps1 -Run P -From 2026-10-12T08:00:00+09:00 -Until 2026-10-13T20:10:00+09:00 -OutRoot <dir> -WorkRoot C:\stock\tmp\replay-compare -TagTree C:\t\replay-tag -NewTree <최종 트리> -TagExe <태그 shadow_replay exe> -NewExe <새 exe> -NewStockctl <새 stockctl> -Base C:\stock\backup\pre-deploy-20261012b -RehearsalTargetDir <dir> -Retire S04_SWING_BREAKOUT -Arms tag -PilotMinutes 30` (시험 뒤 -Arms·-PilotMinutes 빼고 전체)
- [ ] L 판: `-Run L -From 2026-10-14T07:30:00+09:00 -Until 2026-10-14T20:10:00+09:00 -LiveState C:\stock\state -LiveCopyApproved` (-Base 없음, 스택 정지 상태)
- [ ] 태그 exe: `git worktree add --detach C:\t\replay-tag 96f3731d4` + 최종 shadow_replay.rs 덮기(커밋 없음) + 자기 target 으로 `cargo test --release -p stock-host --test shadow_replay --no-run`
- [ ] 종료 0 = 설명 안 된 차이 0 ∧ new = new2. 결정성은 arm 열 뺀 행 대조(설계 §5-2(a) 정정).
- [ ] 미결: migrate-memory `--at-ns` (de 승인; prepare 가 --help 로 감지, 없으면 사본 시각 되돌림) · intended.toml 철자(첫 대조에서 확인).
- [ ] KR-PAPER-1: prepare 가 두 팔 사본에서 그 계좌 행을 DDL 기준으로 삭제 (ef87c1d24·f9bc2a98c, 표별 수 run_meta.json).
- [ ] L 사본: 만료 = 그 팔 extract 직후 삭제(설계 §7-5); 결과물만 `data/research/replay-compare/<run>/<arm>/`.
- [ ] 결정성 정적 검수(HashMap 순회 → 출력) 리드가 돌리는 중 [줄 19].
- [ ] de 요청(10-14): 하네스 호출 표면(Runner::boot · HostService open · ShadowExecd::new · initialize_accounts · place_instruments · 틱/pump) S6 동안 고정; Q1 setup_priority 매칭 축·shadow_config 새 키; Q2 사이드카 변환 설치 진입점(없으면 stockctl 하위 명령 하나).

### 8-2. 격리 execd 부팅 체크리스트 (원문 그대로)
**(줄 35, 369afa519 계열)** 리허설 필수(호스트에서 한 번도 안 돌림): 두 격리 execd 의 task run → 인계 → 파이프 입양 → venue 열기 끝까지, 격리 계정의 state 파일 읽기, stockctl 승격 여부.

**(줄 36, 4차 검수 제시 리허설 확인 목록)** 인계 파일·폴더 icacls · mtime 이 max_age/4 마다 전진 · `tasklist /v` 로 두 execd 사용자 · 두 작업 XML SDDL · stockctl 강제 종료 → ~75 s 안 EXECD_INVENTORY_HANDOFF_STALE, 보호 매도·자동 BUY 여전히 진행 · 입양 execd 살아 있을 때 stockctl 재시작(IgnoreNew·파이프 재연결) · `schtasks /End` 실제 종료 · 모의 계정으로 WAL runtime.sqlite 읽기(KILL_UNREADABLE 없음) · step o 인계 파일 없음·env/토큰 접근 없음(Process Monitor) · 모의 execd 는 토스 env·토큰 캐시를, 실거래 execd 는 KIS env 를 안 엶 · host_fingerprint 일치 · 손편집 두 경우(사본에서).

**(줄 49, 격리 계정 실행 경로 b3ebd4b07)** 비관리자 runtime 계정의 /Run·/End 가능 여부, 비밀번호 저장 작업 활성/비활성, XML SecurityDescriptor·SID UserId 수용, 두 파이프 상대 계정 검사, 실거래 계정의 WAL SQLite `-shm` 읽기, stderr 로그, step h 경고만.

**(줄 48)** 격리 계정 execd ↔ 런타임 파이프 상대 계정 검사 실동작, Windows 전용 시험 2개(icacls env · stock-ipc 파이프 상대).

**(줄 50, 안전 재검수 추가)** `icacls` 로 `C:\stock` 아래 `Authenticated Users`/`Users`/`Everyone` 쓰기 ACE 0 · Test-LiveTask SDDL 통과 · ACL 조인 뒤에도 실거래 계정이 WAL runtime.sqlite 를 읽음 · 지금 하는 일(수집기·데스크·러너 작업)이 ACL 조인 뒤에도 그대로 씀.

**(줄 54, 토스 crate a404792c2)** ① 두 실제 프로세스(브로커 뷰·실거래 execd, 다른 Windows 계정)가 같은 폴더에서 잠금·rename 동작 ② 격리 계정에 그 폴더 읽기·쓰기·생성 권한 ③ 이 client id 로 토큰을 따로 발급하는 것이 없음(옛 파이썬 폴러·수동 broker-view --once 다른 --repo-root 금지) ④ token-revoked 회복 실측.

**(줄 39)** 비관리 계정은 `System32\Tasks` 를 나열 못 해 콜드부트 인벤토리 미완 → 두 격리 execd 가 파이프 열기 전 종료했던 문제의 수정(인계)이 호스트에서 실제로 뜨는지 확인. 4차 검수 범위에 '격리 계정 실제 부팅 끝까지' 명시.

### 8-3. 설치 시 확인(원문 그대로) 및 운영 첫 실행 확인
- [ ] 자동매매 분석 페이지 설치 확인 (줄 32): 데스크 계정이 `state\live-execd\` 읽기 가능 · 브로커 뷰와 실거래 execd 의 계좌 지문 일치(다르면 ACCOUNT_MISMATCH).
- [ ] (8f) 첫 실제 API 호출 때: ① 스트림 유휴 180 s — 긴 thinking 중 ping 이 그보다 잦은지(중간 '응답 스트림 시간 초과'면 이 값이 원인, 그냥 재시도하지 말 것) ② 대체 모델이 응답한 첫 호출의 message_delta.usage 원문 1건(키 없음) 보관 — usage.iterations 의 model 필드로 시도별 과금 귀속 확인 [줄 68].
- [ ] 모의(KR 전용): 연장 세션 주문은 KIS 모의가 받지 않음 → de 가 AccountGates.extended_orders(모의=거짓) 구현 중. US 모의 매도 TR 출처 충돌(VTTT1001U vs 샘플 VTTT1006U) — US 모의를 켤 때 첫 응답으로 확인 [줄 69].
- [ ] KR 추정치·의견 (8f RPT-N3/N7, 885833648·316f65ca5): 설치 뒤 첫 kr_est(20:10) 매니페스트 skipped 에 "o4_r..._dt 표기 … 모름" 줄 0 · o4_r03/04_dt_e 행 생김 확인(줄이 나오면 그 원문이 표기 형식 → 정규식 한 줄). 의견 TR(663300C0)은 kis-consensus 첫 실행이 곧 캡처 [줄 72].
- [ ] 촉매 영수증 (8f): 새 휠 전에는 catalyst_today 가 전부 DISCLOSURE_DAY_UNREAD — 휠·설치 뒤 dart_list_receipts.v1 이 써져야 채워짐 [줄 87].
- [ ] kr_earnings_calendar.v2: 설치 → KIS 마스터 → 유니버스(RPT-FYE 결산월) 뒤에야 값이 참 — 그 전엔 COLLECT_FISCAL_MONTH_MISSING [줄 100].
- [ ] IR 공시 생산자 첫 실가동 확인 = unread(DEGRADED) 원인 분포 [줄 109].
- [ ] 줄 47 안전 검수 1차 / 줄 50 재검수 / 줄 30 3차 / 줄 36 4차: 미확인 항목 (ON 뒤 실측): 토스 목록 일관성 · WATCHING 조건주문의 매도가능 수량 점유 · 정정 422 뒤 상태(스펙 없음) [줄 30].
- [ ] 마지막 빌드 전 safety-auditor 검수(주문 권한·킬·멱등·UNKNOWN·보호 매도 불간섭) 필수 [줄 45]; 3차(9ae7dba49) 결과 HIGH-1 매도 때 줄인 백업 손절 미복귀는 "실거래 켜기 전 필수" [줄 30] → wk/6e-livefix 병합(8ae1385bf)으로 수정됨 [줄 38]; 4차(0712aa013) 결과 HIGH-1 사람 주문 truth 보류(de) · MED-1 (de) · L7 시장가 상한 > 상한가 (de) · L3 모의 env ACL 실행 시 검사 · L4 두 신원 고정 교차 · L5 격리 모의 실행 파이프 상대 SID · L6 인계 못 쓸 때 재시작 예산 소모 (리드 coder wk/6e-livex) [줄 36] — 최종 머리에 반영됐는지 원문 확인 불가. U8·U9 는 5차 검수(de 몫) [줄 35].
- [ ] 4차 검수(나중): de H2 U5–U9 + 모의 execd run-as [줄 28].

### 8-4. 데이터 정합 확인(리허설)
- [ ] 래퍼 `minute-kr-daily.cmd` · `minute-us.cmd` 가 C:\stock\bin 에 배포·예약되는지 (af 매물대 생산자; 저장소에 작업 정의 없음) [줄 77].
- [ ] KOSDAQ 지수 D1 레인 존재 확인 (ingest_daily.py 605-625, 8f) [줄 81].
- [ ] 부팅 일봉 순서·predict_boot_order 는 이 노트에 없음.

---

## 9. 설치 시 정민님(owner) 단계 — 명령 원문 유지

### 9-1. 설치 전 상태
- [ ] 설치 순서 추가: `-Step p -WhatIf` 먼저(전체 읽기 검증, 변경 없음) → 결과 확인 → `-Step p` [줄 51].
- [ ] 설치 = `-WhatIf` → `-StopDesk` (state\paper-execd 로 체크포인트 뒤 이동), stockctl.toml `execd_state_dir` [줄 25].
- [ ] 설치 도중 커밋 금지·.cmd 교체 규칙은 이 노트에 직접 없음(줄 37 "설치 때 데스크 정지 상태에서만 복사"만).

### 9-2. 사이드카 변환·세대 (de, 줄 114, 줄 7)
- [ ] 순서: 러너 정지 → 세대 올림(21→26) → `stockctl lots migrate-memory --runtime C:\stock\state\runtime.sqlite` (한 트랜잭션, 왕복 불일치면 전체 거부, legacy 보관, lot 별 JSON 보고 보관) → 첫 부팅. 새 빌드 부팅은 옛 모양 사이드카를 거부(조용한 변환 없음). 리허설·재생 L 이 같은 명령.
- [ ] 열린 Shadow lot 4 → 설치 때 사이드카 1회 변환 [줄 7].
- [ ] 충돌 메모: 줄 24 는 "메모리(gen 26 같은 단계, `lots migrate-memory --at-ns` 생기면 알림)", 줄 52 는 "runtime gen 26→27 — de 의 26 자리 표지". 세대 번호가 줄마다 21→26, 26→27 로 다름. 후속(줄 52)이 최신이므로 `runtime gen 26→27` 이 집행 쪽 변경이고 21→26 은 de 쪽 사이드카 단계 — 둘이 합쳐서 어느 최종 번호인지 원문으로는 확정 불가 (§분류 불확실).

### 9-3. 실거래·모의 격리 계정 (정민님, 관리자)
- [ ] **모의 run-as 설치 단계 (줄 40)**:
  ① `New-LocalUser stock-paper …`(관리자 아님) SID 확인
  ② secpol 일괄 작업 로그온
  ③ `C:\stock\etc\deploy.toml` 190행 W32Time 자리표시 → `execd_sid = "<stock-paper SID>"`, `execd_has_broker_credentials = true`, `isolated_service_identity = true`, `paper_identity_exemption` 줄 삭제, `[[paper]] env_file = 'C:/stock/secrets/kis-paper/kis-paper.env'`
  ④ env 사본 + `icacls … /setowner *S-1-5-32-544` · `/inheritance:r /grant:r *S-1-5-18:F *S-1-5-32-544:F *<SID>:R`
  ⑤ `-WhatIf`
  ⑥ step f 뒤 `-RegisterPaperTask` 또는 `schtasks /Create /F /TN "\STOCK\STOCK Paper execd" /XML C:\stock\deploy\paper_execd_task.xml /RU <PC>\stock-paper /RP *`
  데스크 계정은 `state\paper-execd` 읽기 필요.
- [ ] **실거래 execd 설치 단계 (줄 49)**: ① 비관리자 로컬 계정 만들기(일괄 작업으로 로그온 권한) ② 관리자 창에서 `schtasks /Create /F /TN "\STOCK\STOCK Live execd" /XML "C:\stock\deploy\live_execd_task.xml" /RU <계정> /RP *` (비밀번호는 schtasks 입력창에 직접 — 스크립트는 받지 않음) 또는 `-Step p -RegisterLiveTask` ③ 토스 env icacls ④ 토큰 캐시 폴더 쓰기 권한 ⑤ runtime 상태 폴더 읽기 권한 ⑥ lake `canonical` 루트 읽기 권한(실거래 계좌 공유 행위 정산 — 없으면 CA_LEDGER_UNREADABLE, 불타기 막힘).
- [ ] 토스 env icacls (줄 48): `icacls <env> /inheritance:r /grant:r *<live_sid>:R SYSTEM:F Administrators:F`. 실거래·브로커 뷰가 같은 env 면 token_cache_dir = `<repo>/data/state/toss_token`. 격리 계정은 비관리자.
- [ ] 설치 때 정민님 몫 (줄 53): `[[live]]` 계좌 선언(시드·주문당 명목 상한·일 신규 위험 상한) · 실거래 execd 격리 Windows 계정(safety.rs 계약 유지) · ON.
- [ ] **결정 필요 (줄 25, 52)**: `[[live]]` 설치 = isolated_service_identity 강제. 지금 모든 설치에 10-05 모의 예외(paper identity exemption)가 있어 `[[live]]` 를 넣으면 거부됨 → 그 줄을 지우고 `isolated_service_identity = true` 로 하면 모의 execd 도 격리 계정으로 옮겨짐. run-as 가 없으면 모의 venue = PAPER_IDENTITY_MISMATCH 로 꺼짐(대회 영향) — run-as 를 짓거나 모의 꺼진 채 실거래. (줄 28: 모의 execd run-as 는 리드 coder 가 짓는 중 → 줄 40 에 설치 단계가 적힘 = 이후 갱신.) 줄 28 "격리 끈 지금 설치는 오늘과 똑같이(결정점 하나 + 고정 시험)", deploy.toml execd_sid 자리표시(W32Time SID) → 설치 때 선언, 모의 env 위치 설정화. owner-decisions 6(수동 lot 불타기 유지)·7(실거래 켜도 모의 유지) 기록.
- [ ] 남음 (줄 25): 답을 잃은 SELL(토스 id 없음)은 백업 수량에서 안 뺌 · 저장소 env·data\state·lake 에 CodexSandboxUsers 수정 상속.
- [ ] 설치 순서·정지: 백업 손절 360일, 30일 남으면 갱신 [줄 51]; 작업 주체 목록 \STOCK\ 117개 + Rust runner = ddolm(…-1001), Live execd = 격리 SID, 서비스 없음 [줄 51].
- [ ] stock-human 이 human.sqlite 를 먼저 열어 gen 4 로 [줄 52]; `live_venue_status.json` 상태 파일, supervisor `[live_execd]` [줄 52].

### 9-4. 설치 때 예약·스크립트 교체
- [ ] report-worker 예약 작업/래퍼는 desk serve 와 같은 `--runtime-state <dir>` · `--shadow-config <file>` 를 넘긴다(없으면 chart 입력 = DESK_PATTERN_NOT_CONFIGURED) [줄 67].
- [ ] desk-serve.cmd (84 57dff2fce, stderr → `C:\stock\logs\desk-serve.err.log`) — **설치 때 데스크 정지 상태에서만 복사**(실행 중 .cmd 교체 금지) [줄 37]. 데스크 감시 = 리드 87c4892de(살아 있는데 3회 연속 실패·10분 이상 → 재시작, 시간당 3회).
- [ ] 84 설치 항목: `git show wk/02-final:docs/research/handoff-20261014/02.md` §6 — 스크립트 6개 교체(그 작업이 돌지 않는 시각에) · universe-stage.ps1(아침 체인 8단계, 메모리 부족이면 7 로 건너뜀) · tape_keys 기본 2 · held lane · US M1 레인 · bars_nxt · collector_standalone 교체 [줄 89].
- [ ] desk_sections → Rust (84 커밋 3b5b93701·6776c845b·adafd52f7(stock-standalone.exe)·63997f0dd·31640db38+cce503406 — **마지막 둘은 함께** 병합, cce503406 만 들이면 지운 모듈을 import) [줄 99]:
  ① 새 작업 `\STOCK\STOCK Data desk_collect` 매 1분 IgnoreNew: `C:\stock\bin\stock-surface.exe desk-collect --observe-dir <repo>\data\observe --state-dir <repo>\data\state --config-dir <repo>\config --producer-env-file <repo>/env/trade.env --env-file <repo>/env/trade.env --token-cache-dir <repo>/data/state --analysis-root <repo>\data\lake\analysis` — 84 kr_earnings 통합(66b9ac8c4·11e66a765) 뒤 `--runtime-state`·`--shadow-config` 는 삭제됨(넘기면 오류), desk_collect 는 runtime.sqlite 를 읽지 않음; 인자는 저장소 desk-collect.cmd·deploy 스크립트에 반영됨. producer env = trade.env(리드 결정), 허용 이름 4개(NAVER 둘·FINNHUB·FRED — DART 빠짐). `STOCK Sem calendar` 작업(저장소 밖 손 등록)은 LLM 작업 복귀 때 `--runtime-state C:\stock\state --shadow-config C:\stock\deploy\shadow_config.json` 를 넘겨야 KR 실적 행이 나옴.
  ② 파이썬 `\STOCK\STOCK Data desk_sections` 2분 → 15분.
  ③ deploy-20261006.ps1 b(정지)·i(등록)·rollback 에 desk_collect 추가(`$Exes` 에는 이미 stock-standalone).
  ④ 설치 뒤 standalone 작업 2개 재시작(새 .cmd 가 stock-standalone.exe 호출).
  - ⚠ 지금 운영 desk_sections 작업에 `--env-file` 없음(리드 실측 11:4x: C:\stock\bin\stock-launch.exe) → deploy-20261006.ps1:340 에 이미 반영(84 794d32dfc: `--env-file $Repo\env\trade.env` + runtime·shadow 쌍) — 설치로 해소 [줄 101].
- [ ] 관심 집합 하나 (84 04fb24d98) [줄 112]: `STOCK Sem calendar`·`STOCK Data open_data us_av_est` 에 `--runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json` 추가, 수동 run_weekly_review.py 도 같은 쌍(--observe-dir 삭제), `STOCK Ingest M1 KR/US` 에 `--hot-demand C:\stock\state\hot_demand.v1.json`(선택). desk_sections·company_analysis KR/US·Brief 9개는 이미 쌍을 넘김.
- [ ] core_screen US → Rust (84 ddfbad7af): `core_screen.py --market US` 가 `--compute-bin`(기본 C:\stock\bin\stock-analysis.exe) → 같은 릴리스로 exe 와 src 동시 배포. 종료 코드 입력 없음 2·쓰기 실패 3 (옛 EXIT_SOURCE → EXIT_WRITE) [줄 113].
- [ ] owner_requests → Rust (84 c456e4d8e·ee05e3159): 설치 단계 i 에서 파이썬 작업 끄기와 Rust 작업 켜기를 **같은 단계에서** (파이썬은 notify_attempts 를 무시해 Rust 가 실패한 알림을 5분 뒤 다시 보냄). `scripts/ops/bin/owner-requests.cmd` 는 `--notify-env-file env\trade.env` 고정(원문에는 탭 문자가 끼어 `env	rade.env` 로 깨져 있음; 의도는 `env\trade.env`로 보임) — 파이썬은 .env 의 DAILY_DIGEST_ENV_FILE(없음 → env/trade.env, "" → 끔, 그 밖 → 그 경로)을 따랐으니, 정민님이 그 키를 설정해 두셨는지 확인 후 .cmd 경로 조정(리드·세션은 .env 를 읽지 않음) [줄 105].
- [ ] 지분 예약 2개 (8f RPT-N5 ownership.v1, 9c9ae9d24..95aa8d11e) [줄 74]: KR 매일 18:20 KST `<desk venv python> scripts\ops\data_jobs\ownership.py --market KR --env-file <DART_API_KEY env> --runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json`, US 매일 07:30 KST 같은 명령 `--market US` + SEC_USER_AGENT env. 각 실행 = `stock-surface interest-symbols`(84 91bb84f38, 같은 빌드) → `data/state/ownership/scope_<M>.txt`(0 아닌 종료면 수집 안 함) → 수집기 → `ownership --mode commit`. 새 KR 종목 첫 회 ≈ DART 10호출(공유 20k/일). 요청 DONE 뒤 analysis_requests 가 `ownership.py --symbol`(KR 50·US 300 호출 상한, 실패 무해).
- [ ] 사업부문·거래처 (8f RPT-N8, a72ed1053..2716a170c + US 0b189254b..0bb7a934e) [줄 75]: KR 전 종목 사업보고서(약 2,660사, 첫 회 5일 — 실행당 600 호출·600 MB) = 예약 business_reports KR 19:00 KST(DART 키) · US 전 종목 10-K(5,904 CIK, 첫 회 4–5일 — 실행당 4,000 호출·3,000 MB, 내려받기 11–15 GB, 저장은 잘린 부분만) = `business_reports.py --market US` **08:30 KST**(ownership US 07:30 뒤).
- [ ] 위험 요인 (8f RPT-N6 risk_factors.v1, 3f9fbc1eb·1b24b6141·5baaa28d0·c322df16d) [줄 76]: 수집은 지분 작업의 한 단계(KR dart-risk·US sec-10k, 새 예약 없음). 리포트 레이아웃 report-layout.2026-10-15.1.
- [ ] mover_capture 예약 (8f 제안) [줄 78]: KR 19:10 · US 08:10 KST, `scripts/ops/data_jobs/mover_capture.py`(최근 정산 3세션 --mode commit).
- [ ] KR 업종지수 일봉 예약: `scripts/ops/bin/kr-sector-indexes.cmd` 평일 18:30 뒤 + 1회 `--history-sessions 300` (이미 체크리스트 §10 에 있음 — 확인) [줄 79].
- [ ] 컨센서스 예약 작업 2개 (8f ab081f20a·8a51a2baf) [줄 104]: ① 매일 18:10 KST `stock-filings kis-consensus --data-root <data> --env-file <시세 키 env> --token-cache-dir <수집기 토큰 캐시>` → `stock-analysis consensus --market KR --mode commit` (≈2.6k 콜 8/s ≈ 6분, 18:30 KR 일봉 적재 전 끝; 겹치면 20:30) ② 매일 16:10 KST `stock-filings finnhub-earnings --data-root <data> --env-file <finnhub env> --max-calls ⌈N/7⌉` (dry-run 으로 N 확인) → `stock-analysis consensus --market US --mode commit` (429 면 정지 — 같은 Finnhub 키 쓰는 작업과 겹치지 않게). 받기가 exit 2 로 멈춰도 생산 단계는 실행.
- [ ] dart-statements 받기 (8f 46a220b1b) [줄 108]: 새 예약 작업 매일 19:30 `stock-filings dart-statements --max-calls 5000` (ir-notices·폴링 몫 남김, 과거분 ≈ 열흘), **첫 실행 전 `--dry-run` 으로 계획 호출 수 확인**. 240 s 타임아웃·재시도 2·020/800 이면 정지·DAILY_LIMIT 20,000.
- [ ] IR 공시 생산자 (8f RPT-G7-L2 afafb9cb7·d0b488698·5c76325b4) [줄 109]: 새 예약 작업 매일 08:00·19:00 KST `stock-filings ir-notices --data-root <repo>\data --env-file <repo>\env\trade.env --days 7 --max-calls 200` (exit 0 완료·2 일부 원천 실패·3 lake 거부). 설치 전 남은 것: EUC-KR 디코드(encoding_rs =0.8.35 승인) · 실물 document.xml fixture(리드 1회성 키 작업으로 4건 받기).
- [ ] 공시 요지 정지 표지 (8f G11; 지금 설치본 데스크는 표지를 안 읽으므로 새 빌드 설치 때 실행): `scripts\ops\llm_jobs.ps1 -Mark -Since 2026-10-05T02:10:04Z -Why '개발 기간 정지(정민님 2026-10-05)' -RepoRoot <데스크 --repo-root>`. 개발 종료 때 `-Resume` 하나로 LLM 작업 14개와 표지 함께 복귀 [줄 118].
- [ ] 첫 `kis-consensus` 실행이 의견 TR 663300C0 캡처 [줄 72].

### 9-5. 설치 데이터 순서·데이터 작업 (키 실행)
- [ ] 설치 데이터 순서(합본, 10-14) [줄 115]: KIS 마스터 갱신(두 시장) → 유니버스 작업 → sec-facts(무키 ≈10분) · dart-statements 첫 묶음(키, 1회성) → `stock-analysis statements --market KR|US` → 1단 재계산 → (KOSDAQ 지수·af 단계·SEC 영수증 91일 백필은 앞 목록대로). dart-statements 나머지(2019 까지 ≈38k 호출)는 일 한도 안 커서 예약 작업으로 며칠(8f RPT-N1 1e3a03985).
- [ ] RPT-FYE (8f 7d1d32dce·935129bef·283bb5435, done) [줄 116]: KIS 마스터 갱신(코스피·코스닥 **둘 다** 받아져야 채택 — 한쪽 실패면 다음 전부 성공 때까지 KR 결산월 빈칸 + 원인) → 유니버스 작업 → 1단 재계산(analysis_universe.v4). KR kis_value_master 참조 행은 첫 유니버스 실행에서 한 번 개정. US 결산월 = SEC 연간 종료월 최빈값(lake 5,153/5,379).
- [ ] US 재무 (8f fb5aebcce) [줄 107]: env 파일에 `SEC_USER_AGENT`(연락처 포함) 있는지 이름으로만 확인 → `stock-filings sec-facts --data-root <data> --env-file <env> --dry-run` → 실행(처음 ≈5.4k 요청, 10–15분, SEC 합계 초당 10 이하·403/429 정지) → `stock-analysis statements --market US --mode commit` → 1단 재계산. 매일 예약 = KST 오전(SEC 일별 form index 뒤). NVDA·MSFT 실응답 fixture 는 그때 1회성으로 받아 8f 에 (live lake 에 sec_fetch_receipts 데이터셋 없음 — 새 휠 설치 전).
- [ ] US 8-K(D5) 운영 선행 (8f) [줄 71]: SEC 수신 영수증이 3일치뿐 → US 신규 진입·불타기가 A11 DATA_NOT_READY 로 막힘. ① 1회 백필 `poll_adverse_disclosures --market US --universe <US 유니버스> --us-since <설치일−91일>` (SEC 호출 ≈ 종목 수, 하루 20,000 한도 안) ② 일일 universe 실행에 `--us-since-days 91`.
- [ ] ⚠ KOSDAQ 지수 1회성 작업 (lead, 키 실행; 오늘 저녁 18:30 KST 뒤) [줄 84]: 운영 lake KR D1 전 기간에 KOSDAQ 지수 행 0 → KOSDAQ 종목 국면·RS·사이징 축 not ready. `python -m stockbot_io.jobs.ingest_benchmarks --market KR --board KOSDAQ --history-sessions 1000 --to <마감일> --lake-root data/lake/canonical --token-cache-dir data/state` (KIS 업종 1001, 시세 키). 그 뒤 af 데이터 단계(job-af-1014.ps1) — 8f 가 묶은 스크립트: `C:\Users\ddolm\AppData\Local\Temp\claude\C--Users-ddolm-orca-stockbot-v3\f8213422-ed53-446d-92ab-13eca92c7b43\scratchpad\af-data\job-af-1014.ps1 -Wheel <휠 폴더> -Src <같은 커밋 체크아웃>` (리드 06:2x 검토 승인). 15:40 뒤 Windows 회차로 통합 머리 휠 빌드 → `C:\t\6e-data` worktree(같은 커밋) → 18:35 시작 1회성 작업 등록(끝나면 해제). 결과 vol_target_kosdaq/kospi.json → 8f 에 알림. 적재 뒤 8f 가 KOSDAQ vol target 측정. (줄 136: "15:40 뒤 af 데이터 작업(job-af-1014.ps1, 8f 준비, 리드가 검토 후 등록)" 동일 건.)
- [ ] 데이터 항목 (줄 94): US 재무 재적재(G9 v3 영수증) + 같은 때 1단 재계산(G4 새 PER 을 lake 에) · KOSDAQ 지수 1,000세션 · af 데이터 단계(job-af-1014.ps1) · SEC 영수증 91일 백필.

### 9-6. 그 밖 설치 때
- [ ] 패키지 판 전환은 step o 에서(열린 후보·lot 이 있으면 옛 판 NO_NEW 로 넘김, packages handover) [줄 86].
- [ ] 주총/기타: 해당 없음.
- [ ] 정민님 보고 항목: §14 경고 일손실 −3 %·낙폭 −10 % [U] 표시만 [줄 82]; Windows 업데이트 일시 중지(1–2주) 권고 — 답 대기 [줄 123]; D5 US 8-K 항목 보유 청산 · D7 KR NXT 연장 세션 이탈 — 정민님께 올림(줄 133, 뒤에 줄 82 에서 D5 미장 8-K 는 결정 항목).
- [ ] 운영 사건 (참고): 10-15 01:2x 데스크 재시작은 완료, Stack watchdog 손으로 다시 켬(Ready) [줄 34].
- [ ] 슬롯 제한: Windows 09:00–11:30 crypto-9c 슬롯(국장 장중이라 정지선 1.5 GB), 02:2x~04:25 crypto-9c 에 빌려줌 [줄 136-137]. 이후 필요한 Windows 일: 전체 clippy -D, af D 골든(실 lake), 5a report-bundle 실 lake 1회, Windows 전용 시험 재확인, 최종 게이트 [줄 137]. 맥 레인은 `~/orca/mac-slots/mac-run.sh` (번들 = 맥에 있는 커밋..wk/33-tonight-base) [줄 58].

---

## 분류가 불확실했던 줄

1. 줄 7: "stock-strategy eval Lane 일반화도 de", "보호 관문 사슬 5벌 → 하나" 등 설계 설명 — 빌드 항목 아님, 제외. 열린 Shadow lot 4 변환만 §9-2 에 반영.
2. 줄 23-24: 3차 안전 검수 범위(커밋 해시 목록 b963b8770·9a1b168af·a20d8cac3·0828d92b3·3a255c673·f2f55d9ab·9d8aec6d6·3e7c61f93·de33a38b7·854ebe372·471418fb5)는 검수 입력이지 빌드 항목이 아님 — 본 문서에 개별 수록하지 않음. 줄 28 에서 "3차 = H2 전체 포함" 은 "9ae7dba49 고정, H2 U5–U9 는 4차로" 로 정정되어 후자를 채택.
3. 줄 20-21: 줄 18 은 migrate-memory `--at-ns` 를 de 승인 대기로, 줄 24·35 도 같은 미결. 최신 상태 불명 — §8-1 에 미결로 둠.
4. 세대 번호: 줄 114 "세대 올림(21→26)", 줄 52 "runtime gen 26→27 — de 의 26 자리 표지", 줄 24 "gen 26 같은 단계". 최종 설치 세대 번호는 원문만으로 확정 불가 (§9-2 충돌 메모).
5. 줄 63: 맥 n15 빨강 4 중 일부는 이후 고쳐졌을 수 있으나 원문에 해소 기록이 없어 §1-2 에 "확인" 항목으로만 둠.
6. 줄 75 "clippy 3 crate": 어느 3개인지 불명 — §3 에 이름 없이 기재.
7. perf-gate: 줄 전체에 해당 문자열 없음 (§6 에서 "언급 없음" 표기). `STOCK_HOST_UPDATE_GOLDEN` 도 이 파일에 없음 (§4 에 "없음" 표기). 사용자가 예로 든 두 항목이 노트에 없다는 확인 결과.
8. 줄 105 / 106: 원문에 탭 문자가 박혀 경로가 `env	rade.env`, `C:	\krrel` 로 깨져 있음 — 의도는 `env\trade.env`, `C:\krrel` 로 보이나 원문 그대로 인용 + 주석만 달았음.
9. 줄 12–19 vs 줄 137: 줄 137 의 "02:2x~04:25 crypto-9c 에 빌려줌" 은 과거 슬롯 정보, 현재 가용 여부는 불명. 슬롯 항목은 참고로만 §9-6 에 둠.
10. 줄 32/36/49/50: 리허설 확인 목록은 §8-2 에 줄별 그대로 보존(중복 항목 합치지 않음 — 서로 다른 검수 회차에서 나온 것이라 합치면 누락 위험). 일부 항목(예: 파이프 상대 계정 검사)은 줄 48·49 에 중복 등장.
11. 줄 25 `[[live]]` "결정 필요" 는 줄 28·40 에서 모의 run-as 설치 단계가 생기면서 일부 해소(결정 → 설치 단계)된 것으로 읽었음. 최종 결정(run-as 설치 vs 모의 끔)은 정민님 몫으로 §9-3 에 둠.
12. 줄 37: 데스크 `RUNTIME_READ_RETRY` 503 은 "맞으면" 조건부 후속이라 §1-5 에서 선행 조건에서 제외.
