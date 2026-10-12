# 전체 시스템 점검 — 실행·모의·안전 (2026-10-12, 2a, 읽기 전용)

> 정민님 지시 "전체 시스템 점검·검수", 리드 46 배분: 실행·모의·안전. 기준 = 오늘 Shadow 설치본 릴리스 `521799c5`(stamp `20261012b`,
> SERVING 16:38:01) + 본선 HEAD(`s2a-stockbot`). 방법: safety-auditor 2회(읽기 전용) + 2a 가 핵심 주장을 코드·상태 파일로 직접 대조(✔).
> 쓰기·기동·정지·env 열람 0. 주문은 오늘 한 건도 생성되지 않았다(`execution.sqlite` orders·intents·would_submits 0, 틱 로그
> `"intents_driven":0,"submissions":0`) — 그래서 아래 '설계대로 배선됨'은 **코드·시험 근거**이고 오늘 실행으로 증명된 것이 아니다.

## 요약

| 영역 | 판정 | 핵심 |
|---|---|---|
| ① 킬·보호 청산·중복 방지·UNKNOWN 복구 | 설계대로 배선(실행 미검증) | 신규 위험 차단 3중(러너·runtime 승인·execd preflight), 보호 매도는 kill·판독 실패에도 통과, 재시작 재전송 0 |
| ① execd RECOVERING | **상시 상태(결함 아님)** ✔ | `EXECUTION_MODE_LOADED` 진술자가 없어 READY 가 될 수 없다. dirty restart 와 무관 |
| ① 첫 부팅 정지 hang | **결함** ✔ | 첫 부팅 execd 에 `--shadow-config` 가 없어 정지 hold 가 풀릴 수 없음 → 240 초 뒤 강제 종료 → dirty restart |
| ② 모의 SUBMIT=1 전 | 코드 3/5 완료, 운영 2개 + 확인 1개 남음 | kill 경로·SUBMIT=0 규칙·게이트 시험은 설치본에 있음. HTS ID·거절 표면화·첫 주문 `[U]` 남음 |
| ③ 비밀·권한 경계 | 유지 + 공백 3 | 모의 호스트 고정·키 이름 허용목록·quote-only 유지. 실계좌 env 통째 로드 2곳, 데스크 경유 kill 해제가 훅을 우회 |

## ① 실행 안전 배선 (설치본 521799c5)

### 1. 킬 — 설계대로 배선
- 발동: `stockctl kill`(`rust/stock-host/src/bin/stockctl.rs:725`) · 데스크 명령(`surface_http/command.rs:113`) → runtime 저장 계층이
  `kill_switch`·`paused` 기록(`service/durable/control.rs:303,316`). 자동 킬라인 없음(사람 명령만, 2026-09-14 결정 그대로).
- 집행 3곳: 러너 `runner.rs:8540`(`view.blocks_new_risk()` → 진입·추가매수만 막음, `manage.rs:8140`) · runtime 승인(BUY 만 거부,
  `execution/runtime.rs:142-152`) · execd preflight check 1(`stock-execution/src/preflight.rs:1467-1487`: 위험 증가는 거부, 보호 SELL/REDUCE 는
  경고와 통과). 판독 실패 = 매수 보류·청산 통과(`execution/kill_source.rs:59-69`, 배선 `local.rs:830-840`).
- 보호 청산 유지: kill 은 걸린 매수만 취소(`manage.rs:3080-3118` `KillRestingBuy`, "Exits are untouched").
- 시험(설치본에 있음 ✔): `golden_preflight.rs:517 kill_engaged_permits_a_protective_sell` · `execd_driver.rs:4613
  a_paper_kill_refuses_a_buy_and_still_sends_the_protective_sell` · `manage.rs:1602 a_kill_asks_working_entries_to_cancel_and_leaves_protection_alone`
  · `a_kill_switch_that_does_not_read_holds_the_buy_and_still_sends_the_exit`.
- 지금 상태: `KR-SHADOW-1` kill 해제·pause 0, `US-SHADOW-1` 행 없음(= Clear).
- 주의: execd health 의 `new_risk_blocked: true` 는 **상수**다(`service.rs:1003`, `broker_write_capable=false` 짝) — kill 표시로 읽지 말 것.

### 2. 보호 청산 — 설계대로 배선
- 원인: 손절·악재 공시·사람 `HUMAN_PROTECT/REDUCE`(`manage.rs:960-990,3126`). kill 은 청산을 일으키지 않는다(사람 명령).
- 우회: 추가매수 게이트는 청산을 판정하지 않음(`manage.rs:89-92`) · preflight 의 계좌 진실 저하·대조 대기·시세 낡음은 `ProtectiveOverride`
  (check 2·3·4·8) · drain 중에도 보호 청산은 받음(`service.rs:1545-1550`).
- 정직한 경계(결함 아님): 장 마감·종목 정지/상태 불명은 보호 청산도 거부(물리적으로 못 보냄). IN-0064 `FAILED_TO_EXECUTE_PROTECTION` 기록은
  미구현(런북 2026-10-11 §6 행 19).

### 3. 중복 방지 — 설계대로 배선
- 스키마: `orders.idempotency_key UNIQUE`(`migrations/execution.sql:14`) · `idempotency_keys` PK(`:100`) · `execution_would_submits.intent_id` PK +
  PAPER 아니면 `real_submit_count = 0` CHECK(`execd_execution.sql:9-17`).
- 재시작: SUBMITTED/PENDING_CANCEL → UNKNOWN(`service/durable/chain.rs:1286-1318`), 재구동은 INTENT/PREFLIGHT·취소 재시도뿐(`:1212-1218`).
  PAPER 는 송신 전 PENDING 을 커밋하고 시도가 기록된 intent 는 다시 보내지 않음(`:1858-1868`).
- 정정: `IdempotencyDisposition::for_replay`(`stock-execution/src/idempotency.rs:185-207`)는 stock-host 가 쓰지 않는다(시험 전용) — 실제 게이트는
  위 chain.rs.

### 4. UNKNOWN 복구 — 설계대로 배선(모의 해소 시한 미검증)
- 애매한 전송 → `UNKNOWN_RECOVERY`, 재시도 0(`chain.rs:2209-2232`, `order.rs:39-42,1398-1405`). Shadow 는 다음 관측의 `reconcile_with`, 양쪽
  불명이면 `ManualInterventionRequired`(`reconcile.rs:892-895,924`).
- PAPER 는 브로커 근거와 **유일 일치**일 때만 확정(`kis_venue.rs:141-151`: 일치 창 60 s·시각 오차 2 s·일별 주문 재조회 5 s), 시한 넘으면
  운영자(`kis_venue.rs:721,1272`).
- **모의 핵심 `[U]`**: 확정 근거 중 일별 주문 행(`VTTC0081R`)이 모의에서 체결 뒤에도 비어 있었다는 옛 실측(2026-05-29, `kis_venue.rs:73-76`).
  행이 끝내 안 오면 통보가 끊긴 동안의 체결·잃은 취소 확인은 운영자 몫이 된다. 오늘 프로브는 주문 0 이라 `output1` 빈 것이 정상 — 첫 체결
  뒤 확인(② 5).

### 5. execd RECOVERING · dirty restart · 첫 부팅 정지 hang
- **RECOVERING = 이 릴리스의 상시 상태** ✔: health(21:47) `lifecycle_state RECOVERING`, `missing = [EXECUTION_MODE_LOADED: NO_STATEMENT]`
  하나뿐, CREDENTIAL_HEALTH·BROKER_READ·RECONCILE 은 MET("execd and the venues agree on 0 orders"). 이 조건의 생산자가 없다
  (`stock-host/README.md:731`, `shadow_config.rs:3610`; `lifecycle.rs:1050-1060` 은 부분 진술이면 Recovering). runtime 은 READY·재시작 0.
  → 강제 종료 탓이 아니다. 화면·점검표가 execd READY 를 기대하면 늘 실패한다(첫 1시간 점검 1행은 RECOVERING 을 받아들인다).
- `dirty_restart: true` ✔ = 앞 lease 의 pid 가 0 이 아니었다는 표시(`service/durable.rs:163,297`), 이를 읽어 동작을 바꾸는 코드 없음.
  잔재 없음: intents·orders·미해결 대조 0, `restored: 0`, integrity PASS(21:44), writer lease = 지금 pid(runtime 30296·execd 15952).
- **결함 — 첫 부팅 정지가 구조적으로 막힌다** ✔:
  - `C:\stock\deploy\stockctl.first-boot.toml` 의 `execd_args` 에 `--shadow-config` 가 없다(본 `stockctl.toml` 에는 있음) → venue 가 없어
    `VenueReadiness` 가 세 조건을 진술하지 않는다.
  - 그런데 정지 hold(`service.rs:2240-2285`)는 execution.sqlite 가 비어 있지 않으면(`durable.rs:803-812`: orders + fills + execution_reconcile —
    지난 Shadow 의 MATCHED 대조 행) `RECONCILE_PENDING_BROKER` 를 세 조건 MET 까지 잡는다. `1d48ba80` 은 venue 가 있는 구성만 고쳤다.
  - 오늘: `first-boot.err.log` 마지막 줄 "STOCK_EXECD next RECONCILE_PENDING_BROKER held: BROKER_RECONCILE_NOT_MET … did not exit within
    120000ms of STOP" → 16:29:14 감독 실패 → 다시 STOP·120 s → 16:31:18 정지(강제 종료는 시각·코드로 추정, 'terminated' 로그 없음).
    deploy 의 stop 시도 2~8 은 runtime 이 먼저 내려가 사람 파이프가 없어 무효였다.
  - 실패 시나리오: 세대 이전이 있는 다음 배포마다 Shadow 이력 state 로 첫 부팅 → 매번 약 240 s hang → 강제 종료 → lease 잔존 → dirty restart.
    첫 부팅엔 venue 가 없어 보낼 것이 없고 pending 0 이라 데이터 위험은 낮지만, 정상 정지 의미가 '지연 뒤 강제 종료'로 바뀐다.
  - 고칠 방향(33 제안 몫): (a) 첫 부팅 구성이 'venue 없음'을 근거로 세 조건을 진술 (b) venue 미구성을 execd 가 알면 hold 에서 브로커 게이트 제외.
- 미확인: execd health 의 clock 이 `UNKNOWN, healthy=false` — execd 경로에서 이를 게이트로 쓰는 곳은 못 찾았다(전수 아님).

## ② 모의 레인 `SUBMIT=1` 전 필수 목록 (확정안)

| # | 항목 | 상태 | 근거 / 남은 일 | 누가 |
|---|---|---|---|---|
| 1 | 체결통보 구독(HTS ID) | **남음** | 진단판 프로브(20:5x): ack `accepted=false`, `OPSP0017` "ERROR : htsid가잘못되었습니다", 19 ms 뒤 close 없이 끊김. HTS ID 값 정정 → 프로브 재실행으로 `notice.ok=true`·ack accepted 확인 | 정민님 |
| 2 | 거절 표면화 코드 | **남음(작성 끝)** | 브랜치 `wk/2a-notice-ws`: `23528c15`(수신 오류 이름·관측 보존) + 미커밋(구독 거절 → `NoticeStatus.refused`, execd `last_error` 가 끊김 뒤에도 거절 유지, venue degraded `NOTICE_SUBSCRIBE_REFUSED(OPSP0017): …`). 검증 = cargo run2(fmt·clippy·test broker-kis + stock-host execd_driver) → 커밋 → 본선 → 다음 설치 | 2a → 리드 |
| 3 | 모의 계좌 kill 경로 | **완료(설치본)** ✔ | LIVE-13 `22b0b92e` + 후속 `1a3a0946`(둘 다 521799c5 조상): `[[paper]]` 계좌를 사람 파이프에(`deploy.rs:1936`), `stockctl kill/release/pause/resume`, execd 계좌별 kill 재검증(`kill_source.rs`, 판독 실패 = 매수 보류·청산 통과). 시험: stockctl·deploy·execd_driver·runner·surface_command. **운영 확인 1회 권고**: venue 를 연 뒤(4) `KR-PAPER-1` kill → 상태 반영 → release(승인 사항, 주문 없는 상태에서) | 리드(승인) |
| 4 | `SUBMIT=0` 보유 규칙 | **완료(설치본)** ✔ | `PAPER_SUBMIT_OFF_WITH_HOLDINGS`(`shadow_config.rs:987,2891`, `kis_venue.rs:2498`): 장부 보유 + SUBMIT=0 = venue 미개설, 브로커만 보유 = degraded. 되돌리기 수단 = kill(보호 청산 유지) | — |
| 5 | 첫 주문 `[U]` 확인 계획 | **남음** | 아래 '첫 주문 계획' | 리드(승인)·2a(판독) |
| 6 | venue 열기(`SUBMIT=0` 재기동) | **남음** | 지금 execd 는 env 파일이 생기기 전(16:3x) 부팅해 `DISABLED PAPER_ENV_MISSING` 그대로(`paper_venue_status.json` 16:37, execd 는 기동 때만 읽음). 재기동 뒤 `ENABLED`·주문 능력 없음·`notices_connected true` 확인 → 그 뒤 `SUBMIT=1` 재기동. 둘 다 정민님 승인 | 정민님·리드 |
| 7 | 주문 기능 '한 번만 보냄' 시험 | **완료** ✔ | 게이트 `scripts/verify_repo.py:529-556`: `cargo test -p stock-broker-kis --features order` · `-p stock-host --features kis-paper-order` · 같은 기능 clippy | — |
| 8 | execd = `kis-paper-order` 빌드 | **확인됨(간접)** | 실행 중 execd 가 `PAPER_ENV_MISSING` 을 냄 = 기능 있는 빌드(없으면 env 를 읽기 전 `PAPER_ORDER_FEATURE_ABSENT`, `local.rs:792-797`). 설치 sha256 = deploy 로그 값. 배포가 직접 검증하지는 않음(③ 4) | — |

### 첫 주문 `[U]` 확인 계획 (항목 5)
- 조건: 1~2·6 이 닫히고 venue `ENABLED`·`notices_connected true`·현금 HEALTHY·잔고 보유 0 → 계좌 `OPEN`(개설 기록) 확인 뒤.
- 첫 주문은 러너가 낸다(수동 주문 없음 — 대회 계좌 수동 매매 금지). 첫 체결 1건에서 볼 것(`kis_venue.rs:49-60`):
  1. 체결통보 `SELN_BYOV_CLS` 매수/매도 값 · `RFUS_YN` 거부 코드 · `ACPT_YN` 취소 확인 · 취소 확인 `ODER_QTY` 가 취소 수량인지.
  2. 통보 `ODER_NO` 와 주문 답 `ODNO` 의 0 채움, `ODNO` 일별 재시작 여부, `KRX_FWDG_ORD_ORGNO` 계좌별 고정 여부(`execution_broker_submits.broker_org_no`).
  3. **일별 주문 행(`VTTC0081R`)이 체결 뒤 오는가** — 안 오면 통보 단절 중 체결·잃은 취소가 운영자 몫(① 4). 첫 체결 뒤 5 s·30 s·장 마감 뒤 조회로 확인.
  4. LIVE-1 잔여: KIS 가 본문(`TTTC0012U` 계열 모의 `VTTC0012U`, `EXCG_ID_DVSN_CD`·`SLL_TYPE`)을 받는지, 시장가 가격 0.
  5. 모의 KRX 시간만(예약 15:40~07:30, NXT 없음) — 러너가 정규장 밖에 모의 주문을 내는지(런북 §9 ⑥ `[U]`).
- 판독: 2a 가 `execution.sqlite`(mode=ro)·stack 로그·`paper_venue_status.json` 을 읽어 표로 리드에게. 이상(대조 불일치·거부 코드 미해석) =
  그 종목 신규 위험 보류(기존 경로), 크면 kill(보호 청산 유지) — `SUBMIT=0` 은 보유 0 일 때만.
- 수상 조건(체결 기준 5영업일·5종목·체결 5회·매매금액 5억)은 첫날 욕심내지 않는다(런북 결정).

### 런북 2026-10-11 §6 시험 공백 중 남은 것 (SUBMIT=1 필수 아님 — 리드 판단)
P2: 드라이버 단 애매·늦은 응답(늦은 Rejected·이름 정해진 뒤 늦은 답 비교 없음 `kis_venue.rs` match_unknown), 부분체결 뒤 취소·취소 거절,
RateLimited·재전송 창 만료, AUTH 래치 동안 보호 청산도 막힘(토큰 거부 중엔 물리적으로 못 보냄) · P3: 고아 `ORPHAN_BROKER_STATE`/
`MISSING_BROKER_STATE` 이름 미구현, 정정(revise)·`replace_chain_id` 미구현, IN-0064.

## ③ 비밀·권한 경계 (HEAD = 521799c5 와 해당 경로 차이 없음)

| # | 계약 | 판정 | 근거 |
|---|---|---|---|
| 1 | SurfaceEnvGuard(표면 무키·무주문) | 유지, **문서 낡음** | 정의 `stockbot/shared/utils/env_loader.py:239-265`(KIS_* 전체·ENABLE_TRADING 거부). 호출 프로세스 없음 — Discord 표면(`320db1cb`)·Python 데스크(`db8a9920`) 삭제. Rust 데스크(`stock-surface`)는 자격증명 로더 호출 0, 127.0.0.1 바인딩, POST 3종(명령·분석·요약), 명령 = 브레이크 5 + 해제 2 만(`command.rs:20-33`), `order` 기능 없음. → AGENTS §4 'SurfaceEnvGuard 보존' 문장은 대상 프로세스가 사라졌다(리드 문서 정리) |
| 2 | TraderEnvGuard·URL 정합·`ENABLE_TRADING`/`CONFIRM_LIVE_TRADING` | 유지(구 경로 퇴역으로 닫힘) | `env_loader.py:268-300` 첫 줄 `require_legacy_authority` — `data/state/rust-authority.v1` 마커가 있어 늘 거부. 구 주문 모듈 삭제 + RETIRED_MODULES 가드. 실제 차단 = Rust: `stock-broker-kis` 에 실서버 호스트 자체가 없음 |
| 3a | `KisQuoteOnlyConfig` 계좌 필드 없음 | 유지 | `stockbot/shared/kis/config.py:196-218`, KIS_QUOTE_ 계좌·거래 이름 5종 거부 `:314-323` |
| 3b | 모의 경로 = 모의 호스트만 | 유지 | `stock-broker-kis/src/host.rs:79-115`(scheme·host·port 정확 비교, 그 밖 `HostNotPaper`), 모든 요청 `check_url`(`net/mod.rs:263,326,370,406`, `net/order.rs:78`), 리다이렉트 안 따름(`net/mod.rs:188`) |
| 3c | execd 모의 키 = 허용목록 | 유지 | 선언된 모의 env 파일 하나, `KIS_PAPER_` 7종만, 다른 KIS_*·라이브 표지·중복·`KIS_PAPER_ENV≠paper` 거부(`stock-broker-kis/src/config.rs:44-73,177-201`) |
| 3d | 데이터 작업 거래 이름 제거 | **공백 1** ✔ | `producer_settings`(`_common.py:84-111`)·`load_names` 허용목록은 지킴. **`_worker_slots.py:41,52-56` `_surface_settings()` 가 `env/trade.env` 를 통째 `load_env`** — 예약 작업 `STOCK Data owner_requests` 실행마다 실계좌 키·계좌번호가 그 프로세스 메모리에 올라온다(쓰는 값은 불리언 2개 `:153,:200`). 주문 코드는 없어 피해 경로 = 메모리 덤프·추후 오용. 수정: `producer_settings` 로 교체 |
| 3e | 수집기·데스크 = 시세 전용 | 유지, **잔여 1** ✔ | `StreamCredentials` 계좌 필드 없음, 로그 `namespace=KIS_QUOTE_*`. 다만 `stock-stream` 이 `EnvFile` 전체를 `run()` 끝까지 보유(`bin/stock-stream.rs:968`) — 실계좌 이름·값이 수집기 수명 내내 힙에 있음. 수정: 자격증명 추출 뒤 `drop(env_file)` |
| 4 | 주문 능력 = execd 만 | 유지, **검증 공백** | `kis-paper-order` 는 execd 빌드에만(`rust/stock-host/Cargo.toml:20`, 배포 `deploy-20261006.ps1:1244-1258`). 실행 증거로 기능 빌드 확인(② 8). 배포 WARNING(`deploy.rs:2491-2496`)은 무조건 안내문 — 잘못 빌드되면 venue 가 꺼지는 쪽(안전 측). 개선: 설치 뒤 `paper_venue_status.json` 사유 코드가 `PAPER_ORDER_FEATURE_ABSENT` 가 아님을 확인하는 단계 |
| 5 | 저장소 훅 | 있음, **공백 2** | `guard_bash_secrets`·`guard_repo_venv`·`guard_kill_release`·`guard_protected_paths`·`guard_live_trading_code`(전부 fail-open) |

### 훅 공백 (에이전트 경계)
1. **킬 해제가 훅을 우회할 수 있다** ✔: `desk-serve.cmd` 가 `--stockctl-config` 를 넘겨 `POST /api/v1/commands` 의 `KILL_RELEASE`·
   `RESUME_NEW_RISK` 가 열려 있다. 방어 = 같은 출처 Origin·GET 으로 받는 `X-Desk-Token`·JSON 본문·접속 프로세스 SID = 운영자 SID
   (`command.rs:570-601`). 에이전트 셸은 운영자 계정으로 돌므로 GET → Origin 지정 POST 로 네 조건을 다 통과한다. `guard_kill_release` 는
   `stockctl release|resume` 문자열만 본다. `stock-human` 에 직접 제출도 같다. AGENTS §2(킬 해제 = 명시 승인)를 훅이 강제하지 못한다.
   수정안: 훅이 `/api/v1/commands` 로의 POST(curl·Invoke-WebRequest·Invoke-RestMethod)와 `stock-human` 직접 실행을 차단 — 사람의
   브라우저 경로는 영향 없음.
2. `guard_bash_secrets` 의 비밀 변수 목록에 `KIS_PAPER_*`·`KIS_QUOTE_*`·`TOSS_*` 가 없다(env 파일 경로 차단은 그대로라 변수명 출력 쪽 좁은 공백).
3. Read·Grep·PowerShell 도구로 env 파일을 여는 것을 막는 프로젝트 훅·deny 규칙이 없다(전역 훅 여부 미확인).

## 결함·권고 (우선순위)

| 순위 | 항목 | 영역 | 다음 |
|---|---|---|---|
| P1 | 모의 HTS ID 정정 + 프로브 재확인 | ② 1 | 정민님 |
| P1 | 거절 표면화 코드 검증·통합 | ② 2 | 2a run2 → 리드 cherry-pick |
| P1 | 데스크 경유 kill 해제 훅 우회 | ③ 훅 1 | 리드 결정(훅은 `.claude/hooks` — 지침·훅 변경은 정민님 승인 사항) |
| P1 | venue 열기(SUBMIT=0 재기동) → 첫 주문 `[U]` | ② 5·6 | 정민님 승인 |
| P2 | 첫 부팅 정지 hang(240 s → 강제 종료 → dirty restart) | ① 5 | 33 제안 |
| P2 | `_worker_slots._surface_settings` 실계좌 env 통째 로드 | ③ 3d | 작은 수정(Python) |
| P2 | 수집기 `EnvFile` 수명 | ③ 3e | 작은 수정(Rust, 다음 릴리스) |
| P3 | execd `EXECUTION_MODE_LOADED` 생산자 없음(상시 RECOVERING) | ① 5 | 설계 결정(READY 의미) |
| P3 | 배포의 execd 기능 빌드 사후 확인 | ③ 4 | 배포 스크립트 한 단계 |
| P3 | AGENTS §4 SurfaceEnvGuard 문장 정리 | ③ 1 | 리드 문서 |
| P3 | execd health `new_risk_blocked` 상수 표기 | ① 1 | 표시 정정 |

## 확인 범위
- 코드: `git show 521799c5:<path>` 기준(① 감사), HEAD 와 ③ 경로 차이 0 확인. 상태: `C:\stock\state\health\*.json`, `execution.sqlite`·
  `runtime.sqlite`(mode=ro), `paper_venue_status.json`·`paper_account_status.json`, `C:\stock\logs\{deploy-20261012b,stack,collector-standalone}.log`,
  `C:\stock\tmp\deploy-20261012b\first-boot.err.log`, `C:\stock\deploy\stockctl{,.first-boot}.toml`(비밀 필드 제외).
- 2a 직접 대조(✔): execd health RECOVERING·missing 1개·dirty_restart · first-boot toml 의 `--shadow-config` 부재 · kill 시험 3개 이름·위치 ·
  LIVE-13 두 커밋이 521799c5 조상 · `PAPER_SUBMIT_OFF_WITH_HOLDINGS` 위치 · 게이트 order 시험 줄 · `_worker_slots.py:41,52-56` ·
  `stock-stream.rs:968` · `desk-serve.cmd` 의 `--stockctl-config` · `command.rs` 명령 목록·SID 검사 · paper venue/account 상태 파일.
- 미확인: 오늘 주문 경로 실행(주문 0) · 모의 UNKNOWN 시한 실값(venue DISABLED) · 강제 종료의 직접 로그 · 전역 훅의 env 읽기 차단 ·
  실행 중 프로세스 인자(승격 프로세스라 명령줄 비어 보임 — 설정 파일로 대신).
