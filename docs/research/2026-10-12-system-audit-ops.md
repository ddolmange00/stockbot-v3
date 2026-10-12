# 2026-10-12 전체 점검 — 운영 몫(33)

> 정민님 지시 "전체 시스템 점검·검수", 리드 46 배분(21:4x): 운영 = 읽기 전용 감사 + 고칠 안. 이 문서의 어떤 줄도 운영 변경을 하지 않았다(예약 작업·DB·설정·프로세스 무변경). 근거 시각은 KST, 조사 21:45~22:10.
> 판정표 = `docs/research/2026-10-11-shadow-readiness.md` §5.1~5.4.

## 0. 결론

| # | 항목 | 판정 | 무엇을 할지(안) | 누가 결정 |
|---|---|---|---|---|
| 1 | 첫 부팅 정지 걸림(SB-27) | **결함 확인** — 설계상 첫 부팅은 감사 stop 으로 못 내려가고, stockctl 자기 종료 경로가 4분 뒤 execd 를 강제 종료해서 풀렸다(여유 60초) | 즉시 = 배포 스크립트만(①), 다음 = 코드(③ 또는 ④, 안전 검수) | 46 · 정민님(③④) |
| 2 | `STOCK OneOff deploy 20261006 install` | **위험** — 트리거 2026-12-31 23:59 가 살아 있어 연말에 설치 스크립트가 저절로 돈다 | 작업 해제 | 46 |
| 3 | 1회성 작업 잔재 10개(이미 실행된 과거 트리거) | 정리 대상. 그중 `hist us tiingo retry` 는 저장소 `.venv` 파이썬을 부른다(누가 손으로 돌리면 Shadow READY 철회) | 해제(소유 세션 확인 뒤) | 46 |
| 4 | 롤백 (A)·(B) | **정적으로 그대로 돈다** — 매개변수·보관본·백업·보류 파일·deploy-state 키 모두 있음. 주의 1개: 감사 stop 은 execd 보류 때 최대 240초 | 없음(주의만 런북에) | — |
| 5 | Shadow 16:38 이후 | 스택 SERVING·재시작 0·중복 0·대조 차이 0. SLA 예산 초과 축 6개(메모리·host_step·REACTION p99·WAL — 기존에 알려진 축, 오늘 값 §4) | 원인 분해는 OPS-15 항목 | 46 |
| 6 | KRX 애프터마켓(16:00~20:00) 앞에 도는 KR 작업 | 후보 4개 — 그날 투자자별 확정치·업종 수급·관측치를 20:00 전에 읽는다(포함 여부 미확인) | 각 작업 소유자가 원천 확인 → 포함이면 20:30 뒤로 | 46 → 담당 |
| 7 | 판정표 문구 4곳 | 실제와 다르게 적혀 있음(오류 아님) | 문서 수정 | 33(문서) |

## 1. Shadow 시작 로그 ↔ 판정표 대조

근거: `C:\stock\logs\deploy-20261012b.log`(16:19:48~16:40:42), `C:\stock\tmp\deploy-20261012b\first-boot.err.log`, `C:\stock\logs\stack.log`(h 의 offset 0 부터).

### 1-1. 판정표대로였던 것

| 단계 | 판정표 기대 | 실제 |
|---|---|---|
| b·c·g | 감시기·desk_sections 끄기, 단독 둘 정지, DB 예열 | 8 s · 14 s · 3 s, 단독 수집기·broker_view 정지·작업 비활성 |
| o 편집 | 패키지 8줄 · 표 +STRUCTURE.SETUPS / −7 · HIDDEN_GEM.GRADE 주석 | 그대로(−7 = M30·H1·BREAKOUT·BENCHMARK·CALENDAR·THESIS·TRANCHE_DUE) |
| o deploy init | 세트 8, 거부 없음 | 314 s, `Runner::boot` 리허설 8 ACTIVE 통과, WARNING = `[[paper]]` 2줄 + 임시 특수 세션 + KR 라벨 4세션(알려진 것) |
| o 첫 부팅 | 이관 10→21 / 5→8 | +101 s SERVING, 세대 21/8 |
| o 레지스트리 | handover → register → supersede 145 → activate | S04 1.0.0 후보 145(OBSERVING 53 · ARMED 9 · WATCH 83) SUPERSEDED, lot 0, register 8, activate revision 1 → 2 = 8 ACTIVE + ACC RETIRED |
| h | SERVING · 세대 21/8 · 부팅 거부 없음 | 401 s SERVING, `SHADOW_BOOT_REFUSED`·`HOST_COMPOSITION_REFUSED`·`old Python daemon` 0, `SHADOW_BOOK_RECONCILE matched=true`(주문·포지션·차이 0) |
| i~l | 씨앗·데스크·감시기·입력 3작업·로그온 줄 | 50 s · 77 s · 14 s · 5 s · 0 s, 요약 ok=true, 단독 감독 둘 "stockctl is running … waiting"(§3.7) |

### 1-2. 드러난 결함·차이

**D1. 첫 부팅이 감사 stop 으로 내려가지 않는다(SB-27).** 상세 §1-3.

**D2. 정지 재시도가 원인을 숨긴다.** `Stop-Stack` 은 runtime 이 이미 내려가 human 파이프가 없어진 뒤에도 15초마다 감사 stop 을 다시 보낸다(attempt 2~8 모두 "human runtime pipe unavailable"). 남은 것이 execd 하나이고 그 보류 사유(`BROKER_RECONCILE_NOT_MET …`)가 `stockctl.json` fault 에 이미 있는데 로그는 그 사유를 다시 찍지 않는다. 마지막 줄 "stack stopped (attempt 8)" 은 사람이 끈 것처럼 읽히지만 실제로는 stockctl 의 자기 종료 경로가 execd 를 강제 종료한 것이다(§1-3). → 안 ① 에서 같이 고친다.

**D3. 리허설이 이 경로를 재현하지 못했다.** 6~7 리허설은 사본에서 `[[paper]]`·broker_view 를 지우고 돌았고 첫 부팅 정지는 문제 없이 지나갔다. 사본의 `execution_reconcile` 행 수와 리허설 정지 방식은 지금 남은 리허설 로그가 없어 **미확인**이다. 다음 리허설 체크리스트에 "첫 부팅 → 감사 stop 이 120초 안에 끝나는지, 끝나지 않으면 보류 사유"를 넣는다.

**D4. 첫 부팅 중 실행 파이프가 반복해서 끊겼다(잡음, 실패 아님).** `first-boot.err.log` 91줄 중 `EXECUTION_PIPE_CLOSED` 68줄(그중 `EXECUTION_PEER_TIMEOUT` 33). execd 의 `host_migrate` 48 s · `host_integrity` 14.5 s · `host_recover` 8.1 s 동안 runtime 이 2초마다 붙었다 시간 초과로 끊었다. h 의 부팅에서도 28줄 + `EXECUTION_FRAME_REFUSED "execution connection isolated"` 1 + `SHADOW_STEP_FAILED EXECUTION_TRANSPORT_FAILED (execd_driver)` 1 — 모두 stack.log 앞부분(27,659줄 중 48~736행, 부팅 구간)이고 그 뒤 재발 없음. 판정표 5.4 행 "fault 없음"과 충돌하지 않지만, 첫 1시간 점검 스크립트가 이 줄 수를 '거부'로 세면 오탐이 된다(2a 스크립트 행 확인 필요).

**D5. 판정표 문구가 실제와 다른 곳(문서 수정 대상).**
- §5.1-3 "로그 줄: `[runner] corporate_action_revision <설치 때 값> -> <지금 값>`" → 실제는 `… (unchanged)`. IDENTITY_CHANGE(설치일 3단계)가 2차 설치(07:5x) 전에 적용돼 설치 때 이미 그 값으로 계산됐다. "설치 뒤 원장이 바뀌었으면 화살표, 아니면 (unchanged)" 로 고친다.
- §5.4 h 직후 행 "runtime/execd … fault 없음" → execd 는 Shadow 에서 `RECOVERING` 이 설계다(남은 조건 `EXECUTION_MODE_LOADED` 생산자 없음, `rust/stock-host/README.md:731`). "execd = RECOVERING · 남은 조건 EXECUTION_MODE_LOADED 하나 · dirty_restart 는 첫 부팅 정지 뒤 true" 를 적는다.
- §5.1-11·§5.4 모의 행 "키 파일이 없으면 `DISABLED`·`PAPER_ENV_MISSING`" → venue 는 `DISABLED PAPER_ENV_MISSING`, 계좌는 `EXCLUDED PAPER_ACCOUNT_NOT_OPENED`(`paper_account_status.json`) 두 코드가 함께 나온다. 둘 다 설계(`shadow_config.rs:3962` 이하).
- 첫 부팅 정지(D1)와 그 시간(최대 240초)을 §5.2 "중단되면" 에 적는다.

**D6. 남은 파일.** 요약의 "renamed aside in f: `C:\stock\bin\stock-launch.exe.replaced-20261012b-075259`" — 그 프로세스가 끝났으면 지울 대상(설치 소유자).

**D7. 데이터 경고 1건(2a 소관).** desk_sections 첫 실행(16:38)에 "kis index change implausible: 종합 -3.65% (cross=FAIL)" — 15:30 직후 지수 값 문제(2a 의 지수 확정 시각 수정, `C:\t\2a-idxfix`)와 같은 계열로 보인다. 확인은 2a.

**D8. S04 1.5.1 이 선언하고 아무도 만들지 않는 capability `SECTOR_RS.MAP`.** deploy init 이 보고만 한다("declared, produced by nothing"). 패키지에서 선택 항목인지(필수면 NOT_READY 로 막힌다) 확인 필요 — 오늘 부팅과 틱 기록에 그 사유의 거부는 없었다. 담당 = 패키지 소유자.

### 1-3. D1 상세와 고칠 안 — SB-27

**사실(코드·운영 DB 읽기 전용).**
- execd 의 정지 단계 `RECONCILE_PENDING_BROKER`·`PERSIST_STATE`·`RELEASE_LEASE` 는 execd 도메인이 비어 있지 않으면 `CREDENTIAL_HEALTH`·`BROKER_READ`·`RECONCILE` 증거가 모두 있어야 넘어간다(`rust/stock-host/src/service.rs:2256-2283` `shutdown_hold_for`). 도메인 = `orders + fills + execution_reconcile`(`service/durable.rs:807`).
- 운영 `execution.sqlite`(mode=ro, 16:30): orders 0 · fills 0 · `execution_reconcile` 7,039 행(전부 resolved — 지난 Shadow 의 대조 이력).
- Shadow 에서는 그 셋을 `shadow_config` 의 VenueReadiness 가 venue 장부로 진술한다. 첫 부팅 설정(`stockctl.first-boot.toml`)은 venue·수집기·broker_view·`--shadow-config` 없이 띄우므로 진술자가 없다 → execd 는 DRAINING 에서 끝나지 못한다.
- 시간선: 16:27:13 감사 STOP → runtime·surface 종료, execd 보류 → 16:29:14 stockctl `phase FAILED`("did not exit within 120000ms of STOP") → stockctl 이 떠나며 자식 정리 경로(`supervisor.rs:1271-1322` `shutdown`)가 STOP 을 다시 보내고 120초 기다린 뒤 execd 를 `TerminateProcess`(16:31:14 `first-boot.err.log` 마지막 쓰기) → 16:31:18 `Stop-Stack` 이 "stack stopped" 를 봤다. 즉 **최대 240초 뒤 저절로 풀리고, `Stop-Stack 300` 과의 여유는 60초**였다.
- 결과: execd 의 lease 가 죽은 pid 로 남아 h 에서 `dirty_restart=true`(거부 아님 — `claim_locked` 는 살아 있는 lease 만 거부, TTL 30 s). 주문 0 · 미해결 대조 0 이라 복구할 것 없음. h 의 SERVING·대조 일치로 확인.
- 다시 날 때: 다음 세대 변경 설치(첫 부팅이 도는 o). o 를 다시 돌릴 때는 세대가 같으면 첫 부팅을 건너뛴다(`deploy-20261006.ps1:1855-1867`).

**안(위험·변경 범위 순).**

| 안 | 내용 | 안전선 | 비용 |
|---|---|---|---|
| ① 스크립트(권장, 즉시) | `Invoke-FirstBoot` 의 정지를 "감사 STOP 1회 → stockctl 이 스스로 내려가기를 기다림(`2 × stop_timeout_ms + 60 s`)"으로 바꾼다. 15초 재전송을 하지 않고, 남은 서비스의 `shutdown_hold`(health 문서)를 로그에 찍고, 강제 종료로 끝났으면 "execd terminated by stockctl after the broker-reconcile hold — the next boot reports dirty_restart" 를 남긴다. `Stop-Stack 300` 의 60초 여유도 없어진다 | 변경 없음(코드·가드 무변경) | `deploy-20261006.ps1` 수십 줄 + WhatIf·가짜 stockctl 로 확인 |
| ② 첫 부팅 설정에 진술자 주기 | 첫 부팅에 broker_view 와 venue 를 붙여 증거가 나오게 | **넓어짐** — 첫 부팅이 브로커에 붙는다(설계 의도 "nothing discovers, decides or trades" 와 어긋남) | 비권장 |
| ③ 보류 면제(코드) | execd 가 venue 없이 뜬 프로세스이고(`--shadow-config` 없음 = 주문 능력 없음) `pending` 이 비었고 미해결 대조가 0 이면 브로커 증거 없이 정지 단계를 넘긴다. 스냅샷에 그 사실을 남긴다(이름 제안: `BROKER_RECONCILE_SKIPPED_NO_VENUE` — 아직 없는 코드). 다음 정식 부팅은 어차피 대조부터 한다 | **안전 검수 필요** — 정지 보류는 "장부가 브로커와 맞는 상태로 lease 를 놓는다"는 계약이다. 이 프로세스가 주문을 낼 수 없었다는 사실이 그 계약을 대신하는지 판단이 필요 | `service.rs` + 시험(`tests/service.rs` 1091 옆) |
| ④ "상태" 정의 좁히기(코드) | `empty_domain` 이 resolved `execution_reconcile` 이력을 세지 않게(열린 주문·미정산 체결·미해결 대조만) | **안전 검수 필요** — 모든 정지(Shadow 포함)에 효과가 있다 | `durable.rs:807` + 시험 |

권고: ① 을 다음 설치 전에 넣고(스크립트만, 46 승인), ③ 은 safety-auditor 검수 뒤 정민님 결정. ④ 는 범위가 넓어 ③ 이 거절될 때만.

**처리(10-12 22시대).** 리드 46 이 ① 을 승인했다 → `deploy-20261006.ps1` `Stop-FirstBoot`(감사 STOP 1회 → stockctl 이 스스로 내려가기를 `2 × stop_timeout_ms + 60 s` 기다림, stockctl 단계·fault 와 execd `shutdown_hold` 를 바뀔 때마다 기록, `stop_timeout_ms` 를 넘겨 끝났으면 "stockctl's own exit path … execd terminated … dirty_restart" 를 기록). 확인 = Windows PowerShell 5.1·pwsh 구문 0 오류, 함수만 뽑아 가짜 stockctl·프로세스로 2사례(보류 뒤 강제 종료 = 참·STOP 1회·사유 기록 / 처음부터 없음 = 참·STOP 0회). 판정표 §5.2 "중단되면" 에 적었다. ③ 은 이 절의 설계 메모로만 둔다(안전 검수 + 정민님).

## 2. 예약 작업 전체(\STOCK\ 112개 + 루트 `\STOCK Rust runner`)

목록 원본 = `scratchpad\33-audit\tasks.csv`(21:46 조회: 이름·상태·트리거·마지막 실행·결과·동작). 상태: Ready 92 · Disabled 16 · Running 4(단독 수집기·broker_view 감독 — 정상, `company_analysis US` 21:40, c2 의 1회성 슬롯). 러너 작업 `\STOCK Rust runner` = Ready, 마지막 16:31:20 rc 0, RunLevel Highest.

### 2-1. 꺼진 것(16)
- LLM 개발 중 끄기(정민님 10-05, 메모리 `llm-off-during-work`): Brief 9 · Sem 4 · `outlook_summaries`. 복원은 정민님이 개발 종료를 말할 때.
- `Ollaya serve`(로그온, 10-04 이후 꺼짐) · `STOCK Deploy tiered tape`(1회성, 09-28 트리거, Store pwsh 경로 — 실행된 적 없음, 정리 대상).

### 2-2. 오늘 결과가 0 이 아닌 것
| 작업 | 결과 | 판정 |
|---|---|---|
| `STOCK Ingest M1 KR`(20:05) | 4 | 부분 성공: 598,112행 커밋, `incomplete 5`(210120·418620·473050·005030 …), 애프터 141,961행. 설계된 종료 코드(`EXIT_PARTIAL`). 20:05~20:28 |
| `STOCK Data company_analysis KR`(16:10) | 267014(작업 시간 한도 50분에 종료) | `data-job-exits.log` 에는 17:02:51 `exit=0` 줄이 있다. 스케줄러가 `stock-launch` 만 끊고 자식이 끝까지 돈 것으로 보인다(**추정** — `stock-launch` 의 종료 전파는 확인하지 않았다). 그렇다면 결과 코드가 실제와 다르다. 걸린 시간: 06:40 회 46분 · 12:10 회 38분 · 16:10 회 52분(Shadow 배포·SB-11 cargo 와 겹침). 한도 50분이 평소에도 빠듯하다 → 한도 70분 또는 `--limit` 조정(소유 세션) |
| 단독 감독 둘(15분마다) | 2147946720 | "이미 실행 중"(IgnoreNew) 의 정상 결과 |
| `kr_status_hot` | 267011(아직 실행 안 됨) | m 에서 16:40 켜짐, 첫 실행 10-13 09:00 — 정상 |

`data-job-exits.log` 의 오늘(00:00~21:50) 2,474줄은 전부 `exit=0` 이다.

### 2-3. 같은 분에 시작하는 작업(트리거 기준, 반복 작업 제외)
07:00(us_rank + D1 US) · 07:15(macro AM + D1 US atlas) · 07:30(market_context KR daily + reference_etfs US) · **07:40(corporate_actions commit US + kr_status + short_volume US + symbol_dictionary, 4개)** · 07:45(us_shint + us_market_daily) · 07:50(ecos + us_cboe) · 08:00(D1 US retry + US universe monthly) · 08:15(**KR 아침 체인** + kr_listing_history) · 08:30(analysis universe US + 단독 둘) · 08:40(edge stats US + open_gap capture) · 09:40 · 11:30 · 12:10 · 16:10 · 18:40 · 19:00 · 19:30(ACC KR + ACC US) · 19:40 · 20:50 · 21:40.
- 메모리 측면: edge stats US(08:40, 최대 2.1 GB, af 10-12 실측)는 아침 체인(08:15~08:19)과 analysis universe US(08:30, 약 2분) 직후라 겹칠 수 있다. 08:40 → 08:50 이동 검토(af).
- KIS REST 예산 측면은 브리핑 메모 §10(1분 스윕 예산·조용한 창)이 이미 다룬다 — 같은 분 시작 목록을 그 표와 대조하는 것은 브리핑 담당(5a).

### 2-4. KRX 애프터마켓(2026-09-14~, 16:00~20:00) 앞에 그날 KR 값을 읽는 작업
| 작업 | 시각 | 읽는 것 | 판정 |
|---|---|---|---|
| `STOCK Ref investor_flow KR close` | 18:10 | 투자자 유형별 순매수(시장·종목) | **후보** — 그날 확정치에 애프터마켓 체결이 들어가는지 미확인 |
| `STOCK Data investor_flows KR` | 18:40 | `ingest_investor_flows.py` "기준일 = 마감 + 150분(18:00, KRX 투자자별 확정치 게시 뒤)" | **후보** — 18:00 '확정' 가정이 09-14 이후에도 맞는지 미확인 |
| `STOCK Data sector_flow KR` | 19:40(+22:10 재시도) | 위 `investor_flows` 단면의 업종 합 | 위를 따른다(22:10 재시도가 있어 옮기기 쉬움) |
| `STOCK Data market_context KR kis_obs` | 19:20 | KIS 시세 TR 관측(시장 맥락) | **후보** — 어떤 TR 인지 미확인 |
| 나머지(16:10 kis_vi · 16:50 completeness · 18:30 sector_etf · 18:40 ecos · 19:00 open_gap label/tag_edge · 19:05 edge stats KR · 19:10 Own · 19:30 ACC · 19:40 dart · 19:50 ksd_slb) | — | VI(정규장)·보고서·ETF 구성·거시·공식 종가·D1(그날 D1 은 다음 날 아침 적재)·지분·공시·대차 | 애프터마켓과 무관하거나 그날 D1 을 읽지 않음 |

안: 후보 셋은 소유 세션이 원천 문서·실측(같은 종목의 18:10 값과 20:30 값 비교 1회)으로 확인하고, 애프터가 들어가면 20:30 뒤로 옮긴다. `STOCK Ingest M1 KR`(20:05)과 KR 아침 체인(08:15)은 이미 20:00 뒤다.

### 2-5. 1회성 작업 잔재(규칙: 끝나면 해제)
| 작업 | 트리거 | 마지막 결과 | 비고 |
|---|---|---|---|
| **`STOCK OneOff deploy 20261006 install`** | **2026-12-31 23:59(미래)** | 10-08 rc 0 | **연말에 설치 스크립트가 저절로 돈다 — 우선 해제.** '먼 미래 트리거 + 직접 실행' 관례로 둔 것으로 보이지만 2.5달 뒤라 충분히 멀지 않고, 실행 뒤 해제를 놓쳤다 |
| `STOCK OneOff ksd refetch` | 2031-10-04(먼 미래, '직접 실행' 관례) | 10-04 rc 0 | 해제 |
| `STOCK OneOff hist us tiingo retry` | 10-06(지남) | rc 0 | **저장소 `.venv` 파이썬을 부른다** — 누가 손으로 돌리면 컷오버 가드가 구 데몬으로 세어 Shadow READY 철회. 해제 |
| `4f dart dividend backfill` · `4f US M1 revise` · `fear-greed history` · `KRX board backfill` · `minute US 2473 backfill` · `us identity events` · `US universe refresh 20261006` · `STOCK Deploy tiered tape`(꺼짐) | 모두 지난 트리거 | rc 0·4·1 | 해제 |

**처리(10-12 22시대, 리드 46).** 위 10개를 Disable 했다(삭제 아님, 되돌릴 수 있음). `deploy 20261006 install` 은 다음 설치가 다시 쓰지 않는다 — 동작에 옛 설치 값(`-Commit e7990174 -Stamp 20261008c`)이 박혀 있고, 그 뒤 설치는 스탬프마다 새 1회성 래퍼(`\STOCK\STOCK OneOff deploy 20261011c`·`…20261012b`, 끝난 뒤 해제)를 썼다. 켜서 돌리면 옛 커밋을 다시 설치하므로 **삭제 권고**(리드 결정). 런북 규칙은 지금 관례 그대로: 설치마다 새 래퍼, 끝나면 해제.

정기 작업 중 저장소 밖 파이썬을 쓰는 것(`us_identity lists` = venv-dev, `us_task_clock` = venv-desk)은 문제 없다.

## 3. 롤백 경로 정적 점검(설치본 521799c5 기준, 실행 안 함)

**(A) Shadow 멈춤.**
- `\STOCK\STOCK Stack watchdog` 있음. `stockctl stop … --namespace stockbot-shadow --runtime-sid S-1-5-21-…-1001 --account KR-SHADOW-1 --config C:/stock/deploy/stockctl.toml` 의 값이 `stockctl.toml`(`--pipe stockbot-shadow`·`--human-sid …-1001`·`--human-account KR-SHADOW-1`)과 같다. 오늘 16:27 의 감사 STOP 도 같은 행위자·대상으로 적용됐다(`human.sqlite` 의 STOP = APPLIED).
- runner_inputs 3작업 이름이 그대로 있다. 보류본 `C:\stock\tmp\deploy-20261012b\stack-boot.cmd.held` 있음.
- **주의(D1 과 같은 장치):** Shadow 에서는 venue 가 브로커 증거를 진술하므로 정지가 바로 된다. 그런데 브로커 연결·자격이 끊긴 상태에서 멈추면 execd 가 같은 보류에 걸려 최대 240초 뒤 stockctl 이 강제 종료한다. (A) 문구에 "execd 보류면 4분까지 기다린다 — 그 뒤 dirty_restart" 를 적는다.

**(B) 전체 롤백.** `deploy-20261006.ps1 -Rollback -Stamp 20261012b -RollbackArchive C:\stock\bin\archive-20261012b -RollbackNoStart`
- 매개변수 `-Rollback`·`-RollbackArchive`·`-RollbackNoStart` 있음(142~163행). `Invoke-Rollback`(2170~2271행)이 읽는 파일 모두 있음: `archive-20261012b\archive_manifest.json`(바이너리 14 + 데스크 사본·스크립트·설정 12 + 데스크 dist, `task-desk_sections.xml/.state`), `pre-deploy-20261012b\backup_manifest.json`(runtime 1.65 GB · execution 2.21 GB · human · live_view v1/v2), `deploy-state.json` 의 `shadow_tasks_enabled`(3작업)·`stack_boot_held`·`runner_started=true`.
- 순서 = 감시기·desk_sections 끔 → 데스크 정지 → `Stop-Stack 300` → DB 복원(현재 파일은 `post-deploy-<시각>` 로 보존) → 세대 = 백업 세대 확인 → 보관본 파일 복원 → `start_timeout_ms` 조정 → 예열 → desk_sections 보관 상태로 → m 3작업 끔 → n 러너 줄 다시 보류 → `-RollbackNoStart` 면 러너 안 띄움 → 데스크 → 감시기.
- 디스크 여유 152 GB(복원 사본 약 4 GB).
- 판정: 그대로 돈다. 주의 2개 — ① `Stop-Stack 300` 은 (A) 와 같은 execd 보류 때 240초에 풀린다(여유 60초, §1-3 안 ① 이 들어가면 해소) ② 판정표 §5.3 의 "셋업 사다리 로트가 처음 열리기 전까지만 안전"(옛 바이너리가 `setup:true` 사이드카를 못 읽음) — 지금 열린 lot 0 이므로 아직 안전.

## 4. 16:38 이후 health · sla · stack.log 요약(21:49 기준)

**health(`stockctl health`, 21:49:03).** stockctl SERVING(pid 30776) · runtime READY·연결·재시작 0 · execd RECOVERING·연결·재시작 0·`dirty_restart=true`·남은 조건 `EXECUTION_MODE_LOADED`(설계) · surface STARTING · stream STREAMING · broker_view SYNCED · ok=true.

**sla.json(`sla_report.v4`, 표본 313 ≈ 16:38 이후 분 단위).**

| 축 | 지표 | 판정 | 관측 | 예산 |
|---|---|---|---|---|
| MEMORY | RSS · private commit 최고 | FAIL | 2.99 GB · 3.15 GB | 512 MiB |
| MEMORY | (참고, `sla.memory`) RSS p95 · 기울기 / private p95 · 기울기 | — | 2.10 GB · −262 MiB/h(부팅 뒤 내려가는 중) / 3.15 GB(= 최고) · +12 MiB/h | 기울기 예산 없음 |
| HOST | host_step p95 · p99(판정 = 최근 구간) | FAIL | 249.6 ms · 276.6 ms | 10 · 25 ms |
| REACTION | p95 · p99 | WARN · FAIL | 0.70 s · 2.95 s | 1 · 2 s |
| DURABILITY | WAL | FAIL | 88.0 MB | 64 MiB |
| DURABILITY | 중복 주문·재시작·고아·대조 차이·PM/실행 마감 놓침 | PASS | 0 | 0 |
| POSITION | intent p95/p99 | NOT_MEASURED | 관측 없음(진입 0) | — |
| THROUGHPUT | universe scan | NOT_MEASURED | 생산자 없음 | — |

단계(`stages`, 창 전체 병합, 관측 약 111,650회): `loop.host_step` p95 167.8 · p99 184.5 ms, `loop.host_observe` p95 234.9 ms(1,243회), `loop.runner_tick` p95 16.8 ms, `loop.display` p99 142.6 ms, `tick.commit` p95 4.1 ms. 같은 host_step 이 판정(249.6 ms)과 단계(167.8 ms)에서 다른 것은 창이 달라서다 — 판정은 최근 구간, 단계는 16:38 이후 전체 병합.
- 메모리 초과는 OPS-15 §5 의 알려진 축이다(부팅 때 4 GB 대, 리허설 실측). 지금은 RSS 가 내려가는 중이고 private commit 은 최고값에 머물러 있다.
- `loop.host_observe`(15초마다 도는 컷오버 인벤토리·건강 수집)는 그 자체로 느리다(p95 235 ms). 그것이 `loop.host_step` 의 p95 를 설명하는지는 이 수치로 말할 수 없다(관측 수 1,243 대 111,650) — 분해는 OPS-15 원인 측정 항목.

**stack.log(16:31 offset 0 ~ 21:49, 27,659줄).**
- 비 JSON: INFO 24,884 · WARN 1,570 · ERROR 0.
  - WARN 1,563 = `stock_stream::collector` "HOT demand without a feed … reason=ENTRY_NEAR_CANDIDATE status=REJECTED"(HOT 40칸 한도 초과로 거절된 진입 근접 종목 — 종목·시각마다 반복). 7 = "a book arrived for a second that already closed; not written".
- JSON 사건: `SHADOW_SLOW_STEP` 422(display 271 · transport 114 · runner_tick 35 · host_observe 1 · host_step 1) · `CANDIDATE_TAGS_RECORDED` 312 · Toss 동기화 209(전부 SUCCEEDED) · `HOST_INTEGRITY_CHECK` 125 · `SHADOW_RUNNER_TICK` 29 · `EXECUTION_PIPE_CLOSED` 28(부팅 구간) · `SHADOW_EXECD_TICK` 14 · `HOST_OPEN_STAGE` 14 · `SHADOW_BOOT_STAGE` 12 · 그 밖 1~4건씩(`SHADOW_DAILY_FEED` 4 · `RUNNER_FACTS_PUBLISHED` 4 · `NAV_POINT_RECORDED` 2 · `INTRADAY_SEED` 2 …).
- 실패 표지: `SHADOW_STEP_FAILED EXECUTION_TRANSPORT_FAILED`(execd_driver) 1 · `EXECUTION_FRAME_REFUSED` 1 — 둘 다 부팅 구간(D4). `SHADOW_BOOT_REFUSED`·`HOST_COMPOSITION_REFUSED`·패닉 0.
- 읽을 거리: HOT 거절 1,563줄은 "진입 근접 후보가 40칸을 넘는다"는 뜻이라 내일 장중 후보의 실시간 시세가 일부 빠진다(데이터 판정 `live_tape_only` 와 연결). 칸 수·우선순위는 수집기 설계(브리핑 메모 §10, 1분 스윕)가 다룬다 — 장중 실측으로 확인할 항목.

### 4-1. OPS-15 측정 항목에 붙일 관측(22:3x~22:5x, 리드 46 지시)

- **runtime 의 짧은 DEGRADED.** fault 없이 `missing = CALENDAR_LOADED, COMMON_TRUTH_HEALTH` 로 잠깐 DEGRADED 가 된다.
  - 관측 1: 22:50:36, 첫 1시간 점검 1행 불합격.
  - 관측 2: 22:51 쯤 30초 동안 1초 간격 표본 94개 중 3개.
  - 두 조건은 Shadow 러너가 매 틱 진술한다. 그래서 진술 신선도와 틱 지연(그 시각 `HOST_STEP_P99` 437 ms, `loop.runner_tick` p99 113 ms)의 관계로 보인다(**추정**).
  - 측정할 것: DEGRADED 전이 시각을 틱 기록·`host_step` 과 대조한다. 상태 문서에는 전이 이력이 없어 표본으로만 보인다.
- **execd fault "old Python daemon count must be zero" 1회(22:33:36).** 배포 WhatIf 가 venv-desk 파이썬(`state_db.py`)을 돌리던 때다.
  - 가설: 짧게 사는 파이썬이 인벤토리의 열거와 이미지 읽기 사이에 끝나면 '이미지 못 읽음 = 구 데몬'으로 세어진다.
  - 그 가설로 짧은 venv-dev 파이썬 94개를 30초 동안 띄웠는데 fault 는 다시 나지 않았다 → **기각**. 원인은 미확인이다.
  - 측정할 것: execd 인벤토리가 센 프로세스 목록을 fault 와 함께 남기는지 확인한다(지금 문서에는 개수 문구뿐이다).

## 5. 확인하지 못한 것
- 리허설 사본의 `execution_reconcile` 행 수와 리허설 정지 방식(로그 없음, D3).
- 애프터마켓 후보 4작업의 원천에 16:00~20:00 체결이 들어가는지(§2-4).
- `SECTOR_RS.MAP` 이 S04 1.5.1 에서 선택 항목인지(D8).
- host_step 큰 값의 원인 분해(§4, 추정만).
