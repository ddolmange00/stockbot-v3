# 재생 비교 설계 — 태그 `96f3731d4` vs 새 구조, 같은 실거래일 행 단위 (2026-10-14)

> 조사 = 읽기 전용(빌드·실행 없음). 기준: 판단 층 설계 §12-1 "재생 비교 기준"·§5-1(wk/de-codemap), `plan/impl/STAGE-BOUNDARIES.md` §7(본선 트리 — 이 worktree 에는 없다).
> 줄 번호는 읽은 시점의 이 worktree 기준이다. `manage.rs`·`manage/judge/*` 는 동시에 편집 중이라 몇 줄씩 움직인다(조사 중 실제로 움직였다).
> 확인 방법: 코드·DDL 읽기, `git diff 96f3731d4 HEAD`, 백업 `pre-deploy-20261012b/runtime.sqlite` 를 `immutable=1` 로 한 번 질의. **live `C:\stock\state\*.sqlite` 는 열지 않았다**(그 내용은 STAGE-BOUNDARIES §6·STATUS 기록을 인용).

## 0. 결론

1. 재생 하네스는 이미 있다: `rust/stock-host/tests/shadow_replay.rs`(`#[ignore]`). 태그에 들어 있고 HEAD 와 바이트가 같다. 배포 `shadow_config` 그대로 runner + execd Shadow venue 를 한 프로세스, 각본 시계로 lake(읽기 전용) 위에서 돌린다. 브로커·파이프·수집기는 없다.
2. 결정 행 대부분은 두 빌드에 공통인 append-only 표(세대 25, 태그·HEAD DDL 동일)에 이미 남는다. 그래서 **추출·비교는 저장소 밖 결과물(state 디렉터리)만 읽는 Python 도구 하나**로 하고, 두 팔에 같은 코드를 쓴다.
3. 결과물에 남지 않는 것은 둘이다. ① 손절선·보호 시한(`protection_due_ns`)·사다리의 **틱별 이력**(`position_state` 는 최신 행만 둔다). ② **이어받은 상태에서 시작하기**(하네스가 빈 state 만 받는다, `shadow_replay.rs:220`). 둘 다 하네스에 몇십 줄을 더해 해결한다(설정 사본은 하네스 밖 `prepare` 가 만든다). 이 하네스 파일 하나를 새 빌드에 커밋하고, 태그 worktree 에는 **같은 바이트를 커밋 없이 덮어** 빌드한다. 태그 커밋과 제품 코드는 그대로다.
4. 실행은 두 판이다. **P**(10-12 아침 백업 → 10-12·10-13 KR. 10-13 은 VI 포함 완전, 10-12 는 VI 없음. 진입→관리→청산 전 구간) 와 **L**(live 정지 시점 사본 → 다음 KR 일, V4 열린 lot 4개와 사이드카 변환). 새 빌드는 한 번 더 돌려 결정성을 본다.
5. 막는 것
   - 팔마다 설정 사본이 필요하다. 이유: `session_revision` 고정값(`boot.rs:198`), `setup_priority` 의 `pm` 키(`20f3c507a` 는 태그에 있고 배포본에는 없다).
   - 메모리: SB-19 실측으로 부팅 정점이 3.7–4.3 GB 다. 이 기계는 평소 여유가 2–3 GB 라 단독 창(여유 ≥ 6 GB)에서만 돌릴 수 있다.
   - (L 만) 바탕의 킬 상태를 확인하지 않았다. 걸려 있으면 L 은 보호 경로와 변환만 시험한다.

## 1. 있는 것

| 무엇 | 근거 | 쓰임 |
|---|---|---|
| 하네스 | `shadow_replay.rs:1-42` 문서 · `:233-251` 빈 state 에 DDL·패키지 등록/활성 · `:254-302` runtime·execd `HostService`, `Runner::boot`, `ShadowExecd::new` · `:314-385` 틱 루프(runner tick → pump → venue roll/tick → pump) · `:367-383` 선택 JSONL 보고 · `:407-480` 끝 집계 SQL | 그대로 확장 |
| 태그 포함 | `git cat-file -e 96f3731d4:rust/stock-host/tests/shadow_replay.rs` 성공, tag→HEAD diff 0. `shadow_config.rs`·`service.rs`·`packages.rs`·`local.rs`·`deploy.rs`·`boot.rs`·`stockctl.rs` 도 diff 0. `runner.rs` 만 +29/−3(`hold_record` 인자, `ManageOutput::Recorded` `runner.rs:9203`·`:12383` — 하네스가 부르지 않는 곳) | 같은 하네스가 두 팔에서 컴파일될 근거(빌드는 안 해 봄) |
| 입력 PIT | 꼬리 = 행 자신의 수신 시계 `ingested_at_ns` ≤ 각본 시각일 때 방출(`lake_tail.rs:37-40`). 재생은 최종 세대를 수신 순서로 읽는다. live 의 '늦게 커밋된 행' 순서만 다르다(`:51`). 호가 = `pit_available_at_ns <= at_ns`(`quotes.rs:9`). VI·순위·업종지수·체결흐름도 같은 리더(`quotes.rs:70-74`). 공시 = `acc_inputs` 스냅샷 `ADMISSION_DELAY_NS`, "replay … reproduces exactly"(`disclosure.rs:18-19`) | 같은 lake = 같은 입력 |
| 시계·네트워크 | `composition/` 안에 `SystemTime`·`Instant`·`reqwest` 0건(grep). `TickBudget` 는 입력 개수다(`runner.rs:871`). 시계 동기는 판정을 직접 넣는다("No address is ever dialled", `tests/support/world.rs:70-91`). `ShadowExecd::new` 는 `paper` 가 있는 설정을 거부한다(`shadow_config.rs:3073-3076`) | 재생 중 네트워크 0 |
| 테이프 비교 | `DecisionTape::compare`(`stock-runtime/src/tape.rs:1867`): 위치·정렬 키 기준 5축 | 정렬 키가 바뀌는 태그↔새 비교에는 못 쓴다. 새×새 결정성 보조로만 |
| 러너 저널 | `runner_journal` STEP = 틱별 적용 입력 + 발견 출력(`runner.rs:1801-1820`, `Journaled` `:1865`). 재시작 재생은 결정을 읽지 않는다(`ReplayRecord` `:1832-1860`). `RunCarry.generations` = 일부 원천(꼬리·일봉·이력)의 세대(`:1925`) | 재결정 입력으로는 못 쓴다. 세대 대조 보조 |
| 기타 | `tests/support/world.rs` `ScriptAdapter`(`:279-326`, 픽스처 세계 — lake 아님) · `rehearse.ps1`(전체 스택 리허설. 백업 사본 `:283-291`, 패키지 활성/퇴역 `:466-481`, live 경로 거부 `:415`) · `scripts/ops/deploy/state_db.py backup`(backup API 읽기 전용 사본) · `migrate_rehearsal.py`(백업 → sha 검증 사본) · `pb_mom_replay.py`(Python 대리 순위 재생, 러너 아님) | 사본·경로 가드 재사용 |

## 2. 결정이 남는 곳 (두 팔 공통 DDL, 세대 25)

| 갈래 | 분류 | 출처 | 시각·개체 | 비교 열 |
|---|---|---|---|---|
| 주문(진입·추가·스타터·다리) | 결정 | `execution_intents.request_json`(`execution_chain.sql:4`) = `IntentHandoff{plan,order,mode}`(`execution.rs:80-111,168-172`, `OrderIntent` `stock-execution/src/order.rs:527-545`) | id 의 `@ns`(`buy:<cand>@ns` `plan.rs:1461`, `starter:` `plan.rs:4604`) · `plan.intents[].lot_id` | `side` `kind` `tif` `qty` `limit_price` `session` `plan.purpose`(`ADD/REDUCE/PROTECTIVE_EXIT/EXIT`, `stock-position/src/intent.rs:41-50`) |
| 주문(청산·감축) | 결정 | 같음 | id `pm:<lot>:<CAUSE>:<ns>`(`manage.rs:6914-6921`) | 같음. `CAUSE` 는 기록 열 |
| 손절선 | 결정 | 관측기: `position_state.state_json` `$.stop`(`stock-position/src/state.rs:2227`). 보조: `ENTRY_PM_INTENT` 숫자 `stop`(`manage.rs:7068`) | 스텝 시각 · lot | `stop` |
| 보호 시한 | 결정 | 관측기: `$.protection_due_ns`(`state.rs:2242`) | 스텝 · lot | 무장/해제, 시한 |
| 사다리 | 결정 | 관측기: `$.ladder` | 스텝 · lot | 다리 목록(가격·수량·종류·상태) |
| 취소 | 결정 | `execution_events`(`execution_chain.sql:14`) · 테이프 `exec:<id>:cancel-requested`(`manage.rs:8347`) | `occurred_at_ns` | 대상 주문 → 개체 |
| 후보·시나리오·진입 단계 | 결정 | `decision_tape_link` `CANDIDATE_TRANSITION`/`SCENARIO_REVISION`(`lifecycle.sql:448`; id `entry-arm:` `scan.rs:3912`, `scenario-weakened:` `scan.rs:2112`) · `candidate_record.terminal_reason` · `candidate_scenario_history` | id `@ns` · candidate | 행동·상태 |
| 체결·Shadow 결과 | 결과 | `execution.sqlite` `fills`(`execution.sql:53`), `execution_shadow_results`(`execd_execution.sql:36`) | 사건 시각 | 방향·수량·가격·arm |
| 보류 | 기록 | `manage_hold_record`(`manage_hold_record.sql:19`; 새 빌드는 `Recorded` 코드도 여기에 씀 `runner.rs:9203`) | `decided_at_ns`·`ordinal` · lot | `cause` `reason` |
| 미진입 | 기록 | `no_trade_record`/`no_trade_reason`(`lifecycle.sql:291,325`) | `candidate_id`·`decided_at_ns` | `reasons[]` `missing_condition` `capital_denial` |
| 건너뜀 | 기록 | 관측기: `TickReport.skipped`(code·detail — 지금 하네스가 쓰는 필드 `shadow_replay.rs:374`) | 스텝 · candidate | `code` |
| 중재 | 기록 | `capital_allocation.record_json`(`lifecycle.sql:672`) | `decided_at_ns` | 요청별 배정·거절(A7 근거) |

비교에서 빼는 것: 정렬 키(`engine_delivery_seq`·`priority_class`·`source_seq`·`stable_id`), `semantic_fingerprint`, `decision_tape_seal` 해시, `sidecar_json` 바이트, id 문자열, 자유 문장(`detail_json.text`), `fee_budget`·`reservation_price`(기록만 함).

## 3. 녹화된 하루에 lake 밖에서 필요한 것

- **브로커**: 필요 없다. Shadow venue 가 lake 의 호가·체결로 모의 체결한다(`shadow_config.rs:128-138`). KIS 모의(`KR-PAPER-1`, 배포 설정에 있음)는 브로커 진실이 live `execution.sqlite` 에만 있어 재생할 수 없다. 그래서 `paper` 를 빼고, 모의 결정은 비교 범위 밖이다.
- **하루 시작 시점의 러너 상태**(후보·시나리오·열린 lot·사이드카·자본): lake 에 없다. 확인된 출처는 둘이다.
  - `C:\stock\backup\pre-deploy-20261012b`(10-12 07:52)
    - runtime `user_version` 10, execution 5. 마지막 저널 10-04 22:17 KST.
    - `open_positions`·`position_state` 0, 후보 OBSERVING 53 · SCENARIO_READY 92 · CLOSED 138, 테이프 링크 1,099(읽기 전용 질의).
    - 10-12 live 가 이어받은 상태다. 같은 날 07:53 설치 단계에서 패키지가 등록·활성됐다.
  - live `C:\stock\state` — Shadow 가 10-13 22:31 에 멈춘 뒤 쓰기가 없다(mtime). STAGE-BOUNDARIES §6 기준 세대 21, KR-SHADOW-1 V4 lot 4 개.
- **배포 릴리스 ≠ 태그**: 배포 = `521799c5`(`C:\stock\deploy\host_deployment.json` → `release-bundle-521799c5.json`). 태그보다 1,107 커밋 앞이다. 그래서 live 10-12/13 결정은 태그 기준선이 아니다. 재생이 live 와 얼마나 비슷한지 보는 참고로만 쓴다.
- **팔마다 다른 설정 세 곳**
  - (a) `boot.json` 의 `runtime.session_revision`: `Cargo.lock` 해시가 들어가 태그↔HEAD 가 다르고, 고정값이 다르면 거부한다(`boot.rs:25-33,198`).
  - (b) `runner.derivations.setup_priority`: 표는 배포 때 설정에 박히고 러너는 저장소 파일을 읽지 않는다. 패키지의 PM 축과 키가 다르면 "read as no row"(`setup_priority.rs:25-34`).
  - (c) `paper` 제거.
  - 나머지(종목 5,403·꼬리 4개·계좌·venue·lake 루트·`regime_basis`)는 두 팔에 같은 바이트를 쓴다.
  - 배포 `shadow_config.json` 은 10-12 16:20 에 다시 만들어졌다(mtime). P 는 창 전체에 이 문서를 쓴다 — 10-12 오전의 live 와 다른 알려진 차이다.
- **세대 올리기**: 사본은 각 팔이 열 때 올라간다.
  - `HostService` open 이 lease 를 잡기 전에 `DurableExecution::migrate` → `sqlite::migrate_file` 를 돈다(`service.rs:553-562`, `service/durable.rs:259-283`). 알려진 옛 세대만 올리고, lease 의 역할이 다른 파일은 거부한다(`:272`).
  - 팔마다 목표가 다르다(태그 → 25, 새 → 26 + 퇴역 + 사이드카 변환). 그래서 사본은 팔끼리 공유하지 않는다.
- **킬 상태**: P 바탕은 `kill_switch` KR-SHADOW-1 `engaged=0`(읽기 전용 확인). L 바탕은 확인하지 않았다. 정지 때 킬이 걸렸다면 L 은 두 팔 모두 보호 경로만 남는다(재량 청산·불타기·진입 없음). `prepare` 가 `kill_switch`·`kill_scopes` 를 읽어 `run_meta.json` 에 적는다.
- `execution_reconcile`(`execution.sql:79`)은 Shadow 에서 venue 쪽 대조다. 결과 분류로만 둔다.
- **최신 세대를 읽는 입력**: `daily_values`·`symbol_master`·분석/특징 lake·D1 재작성. 재생이 live 와 달라질 수는 있지만, 두 팔이 같은 lake 를 읽으면 두 팔 사이에서는 같다. 그래서 '같은 lake' 를 전제 조건으로 검사한다(§5-1).
- **데이터 범위(현재 목록)**

| KR 날짜 | S1 | REST M1 | 호가 | VI | 연장 M1 |
|---|---|---|---|---|---|
| 10-12 | 있음 | 있음 | 있음 | 없음 | 있음 |
| 10-13 | 있음 | 있음 | 있음 | 있음 | 있음 |
| 10-14 | 있음 | 없음 | 있음 | 없음 | 없음 |

  10-14 결손의 원인은 확인하지 않았다(러너 정지로 수요 기반 수집이 멈췄을 가능성).

## 4. 선택한 방식

**실행 판**(둘 다 KR 중심, 계좌 두 개 그대로)

| 판 | 바탕 상태 | 창(KST) | 무엇을 덮나 |
|---|---|---|---|
| **P** | `pre-deploy-20261012b` 사본 + 그 배포의 패키지 등록·활성 | 10-12 08:00 → 10-13 20:10. 첫 실행으로 속도를 재고, 느리면 세션별로 나눠 상태를 이어받는다(밤 US 구간 생략은 두 팔 동일) | 발견→진입→관리→청산. 10-13 은 VI 포함 완전한 날. 재생이 연 lot 은 live 와 같다는 보장이 없다 |
| **L** | live 정지 시점 사본(`state_db.py backup`, backup API 읽기 전용, SB-19 방식 — 리드 승인 필요). 새 팔은 설치와 같은 상태 단계(21→26 세대 올리기, 사이드카 1회 변환)를 그 빌드의 명령으로 | 다음 KR 일(지금은 10-14 07:30 → 20:10. S1·호가만 있음) | V4 lot 4개의 pm·exit·ladder·gate 와 사이드카 변환(설계 §12 5) |
| A(선택) | 빈 state, 태그의 **수정하지 않은** 하네스 + `prepare` 가 만든 설정 쌍 | KR 10-13 | 태그 코드 0 줄 경로의 정상 확인(관측기 열 없음, 이어받은 lot 없음) |

**하네스**: `shadow_replay.rs` 하나를 확장한다. 운영 깔때기 보고 기능은 그대로 두고 아래만 더한다.

- `SHADOW_REPLAY_BASE` = 준비된 state 디렉터리. 있으면 `:220-251`(빈 state·DDL·등록)을 건너뛰고 그 위에서 연다. live 부팅 순서를 따른다: `initialize_accounts`(live 는 매 부팅 호출 `local.rs:751` — 멱등 근거) → `Runner::boot` → `place_instruments`(`local.rs:760-775`). `SHADOW_REPLAY_ACTIVATE=1`(P 판)이면 다음을 한다. gen-10 바탕의 등록부는 10-12 배포보다 앞서 있으므로 활성만으로는 부족하다.
  - `SHADOW_REPLAY_OPERATOR` 의 `paths.packages` 를 `packages::register` 한다. 이미 등록된 원천은 건너뛴다.
  - 그다음 `packages::list` 의 현재 revision 으로 `activate` 한다(`rehearse.ps1:475-478` 과 같은 일).
- **설정 쌍은 하네스 밖 `prepare` 가 만든다.** 그래야 수정하지 않은 태그 하네스(A)도 쓸 수 있다.
  - 배포 `boot.json`·`shadow_config.json` 에서 §3 (a)–(c) 세 곳만 바꾸고 boot sha 를 고쳐 쓴다.
  - (a) 는 그 팔 커밋의 다섯 파일(`git show <commit>:<path>`)을 CRLF→LF 로 읽어 sha256 한다(`content_revision`, `boot.rs:25-52`). 틀리면 부팅이 `boot.rs:198` 문구로 거부하므로 조용히 어긋날 수 없다.
  - (b) 는 그 팔 트리의 `strategies/capital/setup_priority.v1.json` 이다.
  - 바꾼 곳마다 전후 digest 를 `run_meta.json` 에 남긴다.
- `SHADOW_REPLAY_OBSERVE=<file>`. 매 스텝 두 번째 pump 뒤에 다음을 남긴다.
  - 읽기 전용 연결로 `SELECT position_id,row_version,updated_at_ns,state_json FROM position_state`(쓰기 지점 `service/durable/tick.rs:1534,1551`). (`qty`,`stop`,`protection_due_ns`,`phase`,`ladder`) 중 하나라도 바뀐 행만 남긴다(`mark`·`clock_ns` 만 바뀐 것은 버림).
  - `TickReport.skipped` 의 code·detail.
  - 저장은 곁 SQLite 파일 하나(`observer.sqlite`, 1분마다 커밋)다. 긴 실행이 중간에 죽어도 그때까지의 행이 남는다. Parquet 은 `extract` 가 만든다.
- `#[path] support/world.rs` 대신 `clock_policy`·`synchronized` 두 함수(`world.rs:72-91`)를 파일 안에 둔다. 하네스가 라이브러리 공개 API 에만 의존하게 하기 위해서다.
- **태그 팔**: `git worktree add --detach C:\t\replay-tag 96f3731d4` 에 이 파일을 덮어쓰고(커밋 안 함) `cargo test --release -p stock-host --test shadow_replay --no-run` 한다. 컴파일이 안 되면 하네스를 고치고, 태그는 고치지 않는다. 그래도 안 되면 태그 팔은 A 판(빈 state, 원래 하네스, `prepare` 설정 쌍)만 가능하다. P·L 은 이어받기 자체가 덮어쓴 하네스라 태그 쪽에서 돌릴 수 없다.

**추출·비교**: `scripts/research/replay_compare.py`(venv-dev, `sqlite3` + `pyarrow`). 같은 코드로 두 팔의 state 와 observer 를 읽는다.

## 5. 결정 행 스키마 (`decisions.parquet`, 팔·판마다 한 파일)

| 열 | 형 | 뜻 |
|---|---|---|
| `arm` · `run` | str | `tag`/`new`/`new2` · `P`/`L`/`A` |
| `market` · `account_id` · `session_date` | str | 시장 · 계좌 · 시장 현지 거래일 |
| `t_ns` | i64 | 결정 시각 = id 의 `@ns`, `decided_at_ns`, 관측기는 스텝 `now` |
| `entity_kind` · `entity_id` | str | `CANDIDATE`/`LOT`/`INSTRUMENT` · 저장된 id |
| `entity_key` | str | 비교 키: candidate = `candidate_id`. 이어받은 lot = `lot_id`. 재생 중 연 lot = `<candidate_id>#<n>`(그 후보의 n 번째 lot) — 진입 시각이 달라도 같은 lot 으로 맞춘다 |
| `instrument_id` | str | |
| `family` | str | `ORDER` `STOP` `DEADLINE` `LADDER` `CANCEL` `CANDIDATE` `SCENARIO` `ENTRY_STEP` `FILL` `HOLD` `NO_TRADE` `SKIP` `ARBITRATION` |
| `class` | str | `DECISION` / `RECORD` / `OUTCOME` |
| `action` | str | `BUY` `SELL` `RAISE` `ARM` `DISARM` `REVISE` `WITHDRAW` `OPEN` `CLOSE` … |
| `purpose` `side` `order_kind` `tif` `session` | str | 주문 열 |
| `qty_raw`/`qty_scale` · `limit_raw`/`price_scale` · `stop_raw` · `due_ns` | i64/i32 | 가격은 시장 척도로 정확히 올린다. 더 고운 값은 내리지 않고 거부한다 |
| `rungs` | str | 사다리 정준 JSON(키 정렬) |
| `code` · `code_detail` | str | 기록 열: 청산 `CAUSE`, 보류 `reason`(+`cause`), 미진입 `reasons` 결합, `missing_condition`, 건너뜀 code, 새 빌드 보류 detail 의 `gate.<row>`(`effect.rs:292`) |
| `text` · `src` · `raw_id` | str | 비교 안 함: 자유 문장 · 표+PK · intent/link id |

정렬 = (`market`,`account_id`,`t_ns`,`entity_key`,`family`,`action`,`src`). pyarrow 를 고정 설정(zstd, 통계 있음, 타임스탬프 메타 없음)으로 쓴다. 그래서 같은 입력이면 같은 바이트가 나온다.

### 5-1. 비교·라벨 규칙 (`compare`)

0. **전제**(하나라도 다르면 비교 거부)
   - 같은 창·스텝, 같은 바탕 사본 sha, 같은 배포 설정 원본 sha, 같은 패키지 멤버.
   - 설정 차이는 §3 (a)–(c) 뿐이다. `setup_priority` 는 `pm` 열만 다르다.
   - **lake 지문**(설정이 가리키는 루트의 모든 `CURRENT` 파일 경로+내용 해시)이 태그 실행 전과 마지막 새 실행 뒤에 같다. 보조로 두 팔의 `RunCarry.generations` 도 같아야 한다.
1. **결정 행 맞추기**: (`entity_key`,`family`,`action`, 그 세션 안 n 번째) 로 짝짓는다. `t_ns` 는 비교 열이다.
   - 상태: `SAME` · `CHANGED(열)` · `TIME_SHIFT(Δt)` · `ONLY_TAG` · `ONLY_NEW`.
   - 엄격 보기(같은 `t_ns` 까지 일치)를 함께 낸다.
2. **기록 행**: (`entity_key`,`family`,`t_ns`,`ordinal`) 로 짝짓고 `code`·`code_detail` 을 비교한다.
   - 같은 개체에 그 시각까지 결정 차이가 없으면 `RECORD_ONLY` 다.
   - 결정 열(주문·손절·불타기·청산·보호 시한)과 기록 열(사유 코드·그 시각)을 이 단위로 따로 라벨한다 — J-S6-1..7 이 이 칸이다.
3. **결과 행**(체결): 결정 차이 없이 다르면 `OUTCOME_ONLY` 다. venue 는 바뀌지 않으므로 라벨 대상이 없고 곧 `UNEXPLAINED` 다.
4. **뿌리와 파생**
   - 개체마다 가장 이른 결정 차이가 뿌리이고, 같은 개체의 뒤 차이는 `CONSEQUENT(root)` 다.
   - 같은 계좌의 다른 개체에서 뿌리(주문·체결 차이) 뒤에 나온 차이는 기록 코드가 자본·중재 계열(`CAPITAL_DENY` `COMPETING_OPPORTUNITY` `CASH_SHORT` `INSTRUMENT_TAKEN` …)일 때만 `CONSEQUENT_CAPITAL(root)` 다. 나머지는 각자 뿌리다.
5. **라벨**: 뿌리와 `RECORD_ONLY` 만 라벨한다. 규칙 표는 `scripts/research/replay_compare.intended.toml` 이다.
   - 한 항목 = §7 id · 분류(`decision`/`record`) · 일치 조건. 조건은 `family`·`action`·태그 쪽/새 쪽 코드 패턴·같은 틱 여부·다중도(A7: 태그는 한 틱 한 종목에 요청 ≥2, 새 쪽은 1 + `INSTRUMENT_TAKEN`) 의 조합만 쓴다.
   - 비교기는 실행 때 `STAGE-BOUNDARIES.md` §7 표 첫 열을 읽고, 표에 없는 id 를 쓰는 규칙을 거부한다.
   - 값 합침(V1…V25)은 자동 증명이 안 된다. 행 키 + id + 근거 한 줄을 적은 `…manual.toml` 로만 붙인다.
   - 라벨 없는 뿌리·`RECORD_ONLY` = `UNEXPLAINED` 다. 출력 `diff.parquet` 이 있고, 하나라도 있으면 종료 코드 1 이다.
6. **옛 키 → 새 키 대응**(§12-1 "정렬 키 재번호"): 비교 키가 id·정렬 키를 쓰지 않으므로 대응표는 추적 링크용 데이터(`intended.toml` `[[id_map]]`)일 뿐이다.
   - 지금 청산 intent id 는 두 빌드 모두 `pm:<lot>:<CAUSE>:<ns>` 다.
   - reducer 사건 정렬 id `"<CAUSE>:<lot>:<ns>"` 는 옛 `manage.rs:13306` 과 새 `effect.rs:396` 이 같다.

### 5-2. 결정성 (새 × 새2)

- (a) `decisions.parquet` 바이트가 같고, `observer.sqlite` 의 행 digest 가 같다.
- (b) `digests.json` 이 같다. 결정 표(`decision_tape_link`(정렬 키·지문 포함) · `decision_tape_seal` · `execution_intents` · `execution_events` · `manage_hold_record` · `no_trade_*` · `candidate_record` · `candidate_scenario_history` · `position_state`(사이드카 포함) · `capital_allocation` · `counterfactual_arm` · 새 `judge_view` · `orders` · `fills` · `execution_shadow_results`)마다 PK 순 정준 SHA 를 낸다.
- sqlite 파일 바이트 동일은 약속하지 않는다. 제외 표: lease·heartbeat·관측 표본·IPC 체크포인트. 무결성 표본에는 벽시계 `elapsed_ns` 가 들어간다(`service/durable.rs:208`).
- 다르면 태그 × 태그2 로 옛 결함인지 가른다. 의심 지점은 `composition/` 의 `HashMap`/`HashSet` 8 파일(`derive_basis`·`derive_reference`·`lake_daily`·`liquidity_floor`·`regular_sessions/cache`·`runner_inputs`·`scan`·`runner` — 순회하면 프로세스마다 순서가 다름, 순회 여부는 미확인)이다. `stock-features` 의 `HashMap` 은 조회 전용이고 출력 순서는 요청 이름순이다(`supply.rs:69-97`).

## 6. 추가할 파일 (태그 커밋은 변경 0)

| 파일 | 내용 |
|---|---|
| `rust/stock-host/tests/shadow_replay.rs`(수정) | `SHADOW_REPLAY_BASE`·`SHADOW_REPLAY_ACTIVATE`·`SHADOW_REPLAY_OBSERVE` + 관측기. 태그 worktree 에는 같은 바이트를 커밋 없이 둔다 |
| `scripts/research/replay_compare.py` | `fingerprint`(lake `CURRENT` 지문) · `prepare`(팔별 설정 쌍 §4 · `kill_switch`/`kill_scopes` 기록 · 사본: P = `migrate_rehearsal.py` 식 sha 검증 복사, L = `state_db.py backup`; live·백업 원본 경로에는 쓰기 거부 — `rehearse.ps1:415` 가드 방식) · `extract` · `compare` · `determinism` |
| `scripts/research/replay_compare.intended.toml` | §7 + J-S6-1..7 + 관문 합침 M1–M19 + '기록만 늘어남' 코드 목록 + `[[id_map]]` |
| `scripts/research/replay_compare.manual.toml` | 사람이 붙인 라벨(V 항목 등), 행마다 근거 한 줄 |
| `scripts/research/run_replay_compare.ps1` | 1회성 예약 작업 래퍼(PS 5.1, `Process.Start`, 여유 메모리 감시·정지선) |

## 7. 실행 (마지막 빌드·게이트 뒤)

1. 전제: 최종 빌드 게이트 통과, cargo 0, 여유 ≥ 6 GB, 데이터 작업이 재생 날짜 파티션을 다시 쓰지 않는 창.
2. 태그 실험 바이너리를 한 번 만든다. worktree 를 만들고 하네스를 덮은 뒤 `--no-run` 한다. 자기 `CARGO_TARGET_DIR` 를 쓰고, 씨앗은 외부 crate 만 넣는다. 새 빌드 실험 바이너리는 최종 트리에서 같은 명령으로 만든다.
3. `prepare`: 바탕 사본(P·L), 팔마다 state 사본, 새 팔 L 은 설치 상태 단계를 거친다. 이어서 `fingerprint` 를 뜬다.
4. 팔 실행은 tag → new → new2 순서로, 겹치지 않게 1회성 작업으로 돌린다.
   - env: `SHADOW_REPLAY_CONFIG=<prepare 가 만든 그 팔의 shadow_config.json>` · `SHADOW_REPLAY_OPERATOR=C:\stock\etc\deploy.toml` · `SHADOW_REPLAY_BASE` · `SHADOW_REPLAY_ACTIVATE`(P) · `SHADOW_REPLAY_FROM/UNTIL` · `SHADOW_REPLAY_STEP_MS=1000` · `SHADOW_REPLAY_OBSERVE`.
   - 명령: `<exe> --ignored --nocapture --test-threads 1`.
   - 첫 팔은 30 분 시험 구간으로 스텝 p50·정점 메모리를 잰다. 하네스가 이미 출력한다(`shadow_replay.rs:387-403`).
5. 팔마다 `extract` 를 돌린 뒤 state 사본을 지운다. 결과는 `data/research/replay-compare/<run>/<arm>/`(Parquet·`run_meta.json`·`digests.json`)에 남긴다.
6. 마지막 실행 뒤 `fingerprint` 를 다시 떠서 대조한다 → `compare --tag … --new …`(종료 0 = `UNEXPLAINED` 0) · `determinism --a new --b new2`(종료 0 = 바이트 동일).
7. 정리: worktree·target·사본을 지우고, 확보한 용량을 보고한다. 디스크 여유는 지금 85 GB, 사본 한 벌 3.9–4.6 GB 다.

## 8. 위험

- **메모리**: SB-19 정점은 새 상태 3.7 GB, 운영 사본 재기동 4.3 GB 였다(`2026-10-12-sb19-boot-memory.md` §2). 그 뒤 저널 첫 페이지 처치가 들어갔지만(`ReplayRecord` `IgnoredAny`, `runner.rs:1832-1860`) 다시 재지 않았다. 팔을 동시에 돌리는 것은 금지다. 추출은 행 단위 스트리밍이며 `runner_journal` 본문은 읽지 않는다.
- **시간**: 재생 벽시계 시간은 측정된 적이 없다. P 는 1 s 스텝으로 13만 스텝이다.
- **스텝 양자화**: live 는 50 ms 틱(`local.rs:27`), 재생은 1 s 다. 두 팔이 같은 격자라 비교는 공정하다. 다만 30 s HeldQuote·보류 시각은 live 와 다르게 양자화된다.
- **lake 변동**: `CURRENT` 만 남는 lake 라 두 실행 사이에 재작성되면 입력이 달라진다 → §5-1 의 0 이 거부한다.
- **네트워크**: 0 이어야 한다. 실행 중 `Get-NetTCPConnection -OwningProcess` 로 표본을 떠서 확인한다.
- **live 사본**(L): 읽기 전용 backup API 를 쓰고, 사본 경로만 허용한다. SB-19 조건과 같이 리드 승인 사항이다.

## 9. 열린 질문

1. 새 빌드의 `setup_priority` 행 매칭 축 — PM_RULE 이 표 해시 묶음으로 바뀌면(§12-1 B) 새 표 파일이 필요하다. 새 빌드가 요구하는 `shadow_config` 새 키도 있는지 확인해야 한다(`deny_unknown_fields`).
2. 사이드카 1회 변환(`from_manage_memory`)의 설치 진입점(stockctl 하위 명령인지 부팅인지). L 판은 같은 진입점을 불러야 한다.
3. 배포 패키지 집합(`521799c5` 판)이 태그·새 빌드에서 컴파일되는지 — 첫 부팅이 알려 준다.
4. US 사다리(프로필 시장 목록)가 태그에 들어 있는지 — §7 의 기존 미결.
5. J-S6-1..7 행이 §7 에 들어오면 `intended.toml` 에 옮긴다.
6. Shadow 정지 중에는 REST M1·VI·연장 테이프가 없다. 그래서 L 판의 연장 세션(NXT ⑦) 청산과 REST M1 레인은 완전한 날이 생기기 전까지 시험되지 않는다.
7. P 바탕 세대(runtime 10 / execution 5) → 25·26 사슬은 open 의 `host_migrate` 가 돈다(§3). 이 파일로 돌려 본 적은 없다(`migrate_rehearsal.py` 로 먼저 확인할 수 있다).
8. L 바탕의 킬 상태(§3) — 걸려 있으면 L 은 보호 경로와 변환만 시험한다.
