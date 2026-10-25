# 운영 버튼(커맨더센터) — 관리자 권한 묶음을 고정 스크립트 + Highest 예약 작업으로

정민님 지시(2026-10-12 22:3x·22:4x), 리드 46 설계. 커맨더센터(2a)는 아래 작업을 `schtasks /run /tn` 으로 깨우기만 하고 인자를 넘기지 않는다. 상태·로그는 읽기만 한다. 킬은 이 묶음이 아니라 데스크 명령 경로다(2a).

## 등록(정민님, 관리자 PowerShell 에서 한 번)

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\opsbuttons\register-ops-tasks.ps1
```

- `C:\stock\bin\ops` 를 만들고 쓰기를 Administrators·SYSTEM 만 허용한다. 현재 사용자는 읽기·실행만 한다. `C:\stock\bin` 은 로그인한 사용자 누구나 고칠 수 있어 Highest 작업이 그 안의 스크립트를 돌리면 권한 상승 통로가 되기 때문이다.
- 그 안에 고정 사본을 둔다:
  - 버튼 스크립트들;
  - 배포 폴더 사본(`deploy-20261006.ps1`·`package-set.ps1`·`state_db.py`·`corporate_action_revision.py`, 그리고 **설치된** `stack-watchdog.ps1` — 배포 step k 가 설치본과 같은지 비교한다);
  - 2a 의 `shadow_first_hour.ps1`;
  - `manifest.json`: 각 파일의 sha256 과 저장소 커밋.
- 스크립트가 바뀌면 이 등록을 다시 돌린다.

### 관리자 권한으로 실행·읽는 것과 남는 위험(리드 46 요청, 10-12 22:5x)

버튼이 부르는 배포 단계 b,c,g,h,j,k,m,n,l(`deploy-20261006.ps1` 사본, `-Repo C:\Users\ddolm\orca\stockbot-v3`)와 버튼 자신이 관리자 권한으로 실행하거나 읽는 것:

| 무엇 | 단계 | 어디 | 사용자 쓰기 | 처리 |
|---|---|---|---|---|
| 배포 스크립트·`package-set.ps1`·`state_db.py`·감시기 스크립트 | 전부 | 사본 `C:\stock\bin\ops\deploy\` | 아니오 | **사본으로 옮김** |
| `register-collector-standalone.ps1`(단독 수집기·broker_view 정지와 재등록·기동) | c, 실행 끝 | 사본(배포 `-StandaloneScript`, 이번에 추가) | 아니오 | **사본으로 옮김** |
| `C:\stock\bin\stockctl.exe`(health·감사 stop) | 버튼·b·c·h·k·l | `C:\stock\bin` | 예 | 남음. 설치된 제품 실행 파일이다. 사본을 두면 설치본과 어긋나고, 러너 작업(Highest)도 같은 파일을 쓴다 |
| `C:\stock\venv-desk\Scripts\python.exe` 와 그 표준 라이브러리·site-packages(사본 `state_db.py` 실행, 모의 보유 읽기) | g, shadow stop | `C:\stock\venv-desk`, 기반 파이썬 `%LOCALAPPDATA%\Programs\Python\Python312` | 예 | 남음. stockcore 휠이 든 그 환경이 필요하다. 사본 파이썬을 따로 만드는 것은 설치 변경이다 |
| `git.exe -C <저장소> show <릴리스>:rust/stock-domain/src/sqlite.rs`(릴리스 세대 읽기) | h | git 은 `C:\Program Files`(보호됨). 읽는 대상은 저장소 `.git`(설정 포함) | 저장소는 예 | 남음. 세대는 릴리스 커밋에서 읽어야 한다. 저장소 `.git/config` 의 실행형 설정(예: `core.fsmonitor`)이 git 명령에 따라 실행될 수 있다(`show` 가 그것을 부르는지는 **미확인**) |
| `C:\stock\bin\desk-serve.cmd` → `C:\stock\bin\desk\stock-surface.exe` | j, desk start/restart | `C:\stock\bin` | 예 | 남음. **버튼이 띄운 데스크는 관리자 권한으로 계속 돈다**(10-12 정민님 관리자 창 실행과 같다). 비승격 작업으로 띄우는 것은 다음 릴리스 후보 |
| `schtasks /run "STOCK Rust runner"` | h | 러너 작업(원래 Highest) | — | 변화 없음 |
| 읽기: `C:\stock\deploy\*`·`C:\stock\etc\deploy.toml`·`C:\stock\tmp\deploy-<스탬프>\deploy-state.json`·`C:\stock\state\*`·`C:\stock\logs\stack.log` | 전부 | `C:\stock` | 예 | 읽기만 한다. 이 단계들에서 deploy init 은 돌지 않는다 |

요약: 스크립트 층은 관리자 전용 사본으로 막았다. 실행 파일 층(`stockctl.exe`·데스크·파이썬 환경)과 저장소 git 설정은 오늘 러너 기동과 같은 조건으로 남는다.

## 작업 · 상태 파일 · 단계 이름(2a 화면 문구용)

모든 작업은 트리거가 없다(요청 때만 실행). 현재 사용자 Interactive · Highest · 한 번에 하나다.

상태 파일은 `C:\stock\state\ops\<action>.json`(`stock_ops_status.v1`, UTF-8 BOM 없음)이다. 같은 폴더의 임시 파일을 rename 해서 바꾼다. 시작하면 단계 전체를 `pending` 으로 먼저 쓴다. 로그는 `C:\stock\logs\ops\<action>-<run_id>.log`, `run_id` 형식은 `yyyyMMddTHHmmss`(초까지)다.

| 작업 이름(정확히) | action | 스크립트 | 단계(순서대로) |
|---|---|---|---|
| `\STOCK\STOCK Ops shadow start` | `shadow-start` | `ops-shadow-up.ps1 -Mode start` | precheck · runner-start · desk-start · watchdog-on · inputs-and-logon · settle |
| `\STOCK\STOCK Ops shadow restart` | `shadow-restart` | `ops-shadow-up.ps1 -Mode restart` | precheck · watchdog-off · runner-stop · runner-start · desk-start · watchdog-on · inputs-and-logon · settle |
| `\STOCK\STOCK Ops shadow stop` | `shadow-stop` | `ops-shadow-stop.ps1` | precheck · watchdog-off · runner-stop · inputs-off · logon-hold · watchdog-on · takeover |
| `\STOCK\STOCK Ops desk start` | `desk-start` | `ops-desk.ps1 -Mode start` | precheck · desk-start · watchdog-on |
| `\STOCK\STOCK Ops desk restart` | `desk-restart` | `ops-desk.ps1 -Mode restart` | precheck · watchdog-off · desk-stop · desk-start · watchdog-on |
| `\STOCK\STOCK Ops desk stop` | `desk-stop` | `ops-desk.ps1 -Mode stop` | precheck · watchdog-off · desk-stop |
| `\STOCK\STOCK Ops first hour` | `first-hour` | `ops-first-hour.ps1` | first-hour |

- **잠금.** shadow-* 와 desk-* 는 잠금 하나(`C:\stock\state\ops\stack.lock`)를 함께 쓴다. first-hour 는 따로 쓴다. 잠금은 열린 파일 핸들이라 프로세스가 죽으면 풀린다.
  - 잠금이 잡혀 있으면 새 실행은 상태 파일을 건드리지 않는다. 자기 로그에 "not started: …" 를 남기고, 사유를 `C:\stock\state\ops\<action>.refused.json`(`stock_ops_refused.v1`: action·task·run_id·refused_at·reason·log)에 쓴 뒤 exit 1 로 끝난다.
  - 상태 파일은 지금 돌고 있는 실행의 것이다.
  - 사유에는 잡고 있는 실행 이름이 나온다(`<잠금>.holder` 메모: action·run_id·pid·시각).
- **종료 코드.** exit 0 = OK, 1 = FAILED. FAILED 면 `reason` 에 사유 전문이 들어가고, 실패한 단계의 `detail` 에도 들어간다.

## 각 버튼이 하는 일과 서로의 영향

- **shadow-stop**(판정표 §5.3 (A)). 러너 스택만 내린다. 데이터·릴리스·데스크는 그대로다.
  - precheck: 설치 릴리스, 서빙 중, 보류본 파일을 확인한다.
  - **모의 계좌 보유·미체결 주문이 있으면 거부한다.**
    - 보는 것: `C:\stock\deploy\shadow_config.json` 의 `paper` 가 선언한 계좌와 `paper_account_status.json` 의 계좌(둘의 합). 각 계좌의 `runtime.sqlite` 행을 mode=ro 로 읽는다. 보유 = `open_positions` 의 `qty_raw <> 0`(닫힌 lot 은 0주 행으로 남는다). 미체결 = `open_orders` 의 FILLED·CANCELLED·REJECTED 가 아닌 행(UNKNOWN_RECOVERY 포함). `PAPER_ACCOUNT_HOLDINGS_PRESENT` 도 본다.
    - **읽지 못하면 거부한다(fail-closed, 검수 F-2 2026-10-13).** 거부하는 경우: 설정 파일을 읽지 못함, 상태 파일이 깨짐, 계좌가 선언됐는데 상태 파일이 없음, DB 를 읽지 못함.
    - 거부 사유: "kill first". 강제 옵션은 없다.
  - 순서: 감시기 끔 → 감사 stop(최대 `2 × stop_timeout_ms + 60 s`) → 러너 입력 3작업 끔 → 로그온 러너 줄 보류 → 감시기 켬.
    - 감시기는 STOPPED 러너를 건드리지 않고 데스크는 지킨다.
  - **takeover:** 단독 수집기 감독(`stock-standalone.exe`) 밑에서 `stock-stream.exe`·`stock-broker-view.exe` 가 다시 도는지 최대 180 s 기다린다(분봉 누적이 이어짐). 안 뜨면 FAILED 이고, 사유에 수동 명령이 있다.
- **shadow-start / restart.**
  - precheck(아무것도 바꾸기 전):
    - 설치 릴리스: `host_deployment.json` 의 번들을 가진 배포 스탬프에서 스탬프·커밋을 찾는다. 손으로 치지 않는다.
    - 상태: start 는 러너가 꺼져 있어야 하고, restart 는 SERVING 이어야 한다.
    - restart 만: 모의 계좌 보유·미체결이 있으면 shadow-stop 과 같은 검사로 거부한다("kill first"). 재기동 동안(감사 정지 + 부팅, 수 분) 보호 청산이 멈추기 때문이다(검수 F-2).
    - 저장소 파이썬 0.
    - 메모리(리드 46 2026-10-13): 부팅에 `-BootPeakMB`(측정 부팅 피크, 지금은 5,600 = 준비표 5.1-9, 릴리스 리허설 측정치로 바꾼다) + `-HeadroomMB`(1,000)가 필요하다.
      - start: 지금 물리 여유 ≥ 그 합.
      - restart: **정지 전에 한 번만** 판정한다. 지금 여유 + 정지가 돌려줄 양 ≥ 그 합. 돌려줄 양은 그 순간 stockctl·runtime·execd·stockctl 이 띄운 프로세스·step c 가 내리는 데스크 serve 의 작업 집합 합이다(`Get-StackReleaseMB`, 고정값 없음). 각 값을 로그에 남긴다.
      - 거부 사유는 숫자로 쓴다("memory: free now X MB + the stop gives back Y MB = Z MB / needed N MB …").
      - 정지 뒤에는 다시 재서 **기록만** 한다. 모자라면 `ALARM` 줄을 남기고 부팅은 진행한다. 정지 뒤 판정은 하지 않는다(멈춘 러너가 부팅하지 않으면 보호 청산과 함께 내려간 채 남는다).
  - 배포 스크립트 사본의 b,c,g,h → j → k → m,n,l 을 설치 스탬프·커밋으로 부른다. 그 릴리스의 deploy 로그·상태에 이어 쓴다. 이미 된 m·n 은 아무것도 안 한다.
  - settle: execd 테이프 적체가 풀릴 때까지 최대 600 s 기다린다(`SHADOW_EXECD_STATE` levels.tape_backlog=false). 모의 venue·계좌는 읽어서 보고만 한다.
  - **데스크 영향:** 러너 부팅(step h)은 데스크 serve 가 떠 있으면 거부한다(09-29 부하로 execd lease 건강 실패). 그래서 부팅 동안 데스크를 내리고 j 에서 되살린다. 데스크 보류 중이면 j·k 를 건너뛴다.
  - **수집기 영향:** step c 가 단독 수집기·broker_view 를 멈추고, h 에서 stockctl 이 자기 자식으로 띄운다. 실행이 끝나면 단독 감독을 다시 등록·기동하고, 감독은 stockctl 이 있는 동안 양보한다.
- **desk-start / restart / stop.** `stock-surface serve`(127.0.0.1:9120)만 다룬다. 러너·수집기·데이터 작업은 건드리지 않는다. 레거시 데스크는 지금 떠 있는 것이 없다(22:4x 조회).
  - **감시기 문제:** 지금 감시기는 9120 이 안 보이면 2분 안에 데스크를 되살리고, 보류를 모른다.
  - 그래서 desk-stop 은 감시기를 끄고 `C:\stock\state\ops\desk-hold.json` 를 남긴다. **보류 동안은 러너의 비정상 종료도 감시기가 되살리지 않는다.**
  - desk-start·restart 는 보류를 지우고 감시기를 켠다.
  - 다음 릴리스: 감시기가 이 보류 파일을 읽어 데스크만 건너뛰게 한다. 그러면 러너 감시는 계속된다(원장 SB-39, 33).
    - **반영(저장소, 10-12 23:0x):** `scripts/ops/deploy/stack-watchdog.ps1` 이 보류 파일이 있으면 9120 을 되살리지 않는다. 그 사실은 한 시간에 한 번 로그에 남긴다.
    - 버튼은 설치된 감시기가 보류를 아는지 본다(`Test-WatchdogKnowsHold` — 설치본에 `desk-hold.json` 이 있는지). 알면 desk stop 은 감시기를 끄지 않고, shadow start/restart 는 보류 중에도 k(감시기 켬)를 돈다. 모르면(지금 설치본) 예전처럼 감시기를 끈다.
    - 보류 파일에 `watchdog_disabled` 를 남겨, desk start 가 보류 때문에 꺼진 감시기만 다시 켠다.
    - 효력: 다음 설치(새 감시기)가 들어가고 이 등록을 다시 돌린 뒤부터다. 22:59 등록본(84bb79a1)은 예전 동작이다.
- **first-hour.** 설치 스탬프로 2a 의 첫 1시간 점검을 돌리고 표를 로그에 남긴다. 불합격·미확인 행이 있으면 FAILED(exit 1)이고, 사유는 "the table is in the log" 다.

## 걸리는 시간(실측 근거)

- **감사 stop:** 보통 수십 초. execd 가 브로커 대조에 걸리면 최대 240 s(첫 부팅 10-12, SB-27).
- **러너 부팅:**
  - 캐시 없음 401 s(10-12 16:31~16:38).
  - 캐시 있는 재기동 183 s(리허설 10-12).
- **데스크:** 75 s(step j).
- **합계:** restart 는 약 5~10분, start 는 약 4~8분.

## 2단계(설계만, 등록 안 함) — 모의 주문 전송 켜기·끄기

- **바꾸는 것:** `KIS_PAPER_SUBMIT` 0↔1. 그 뒤 shadow restart(execd 가 다시 읽음, 런북 S5·S6).
- **문제:** 그 스위치가 `env\kis-paper.env` 에 있다. 이 묶음의 규칙(env 를 읽지 않음)과 보안 훅(세션은 `env\*.env` 를 열지 않음)에 걸린다.
- **결정(리드 46, 10-12 22:5x):** (가)로 간다. 원장 SB-38, 2a 담당, 다음 릴리스.
- **안:**
  - (가) 스위치를 env 밖으로 옮긴다. `deploy.toml [[paper]] submit = false|true` 같은 비밀 아닌 설정을 execd 가 env 의 키와 함께 읽게 바꾼다(코드 변경). 버튼은 그 한 줄만 고치고 restart 를 부른다. **권장.**
  - (나) 그 한 줄만 바꾸는 고정 스크립트를 둔다. 다른 줄은 읽어도 쓰거나 출력하지 않는 형태다. 그래도 키 파일을 여는 것이라 규칙 예외가 된다.
- 작업 이름(예정): `\STOCK\STOCK Ops paper submit on` · `\STOCK\STOCK Ops paper submit off`. 화면 자리는 꺼진 채로 둔다.

## 손으로 할 때(같은 순서, 관리자 PowerShell)

```powershell
# shadow restart
schtasks /change /tn "\STOCK\STOCK Stack watchdog" /disable
C:\stock\bin\stockctl.exe stop C:/stock/state --namespace stockbot-shadow --runtime-sid S-1-5-21-1367474777-677569335-3138092759-1001 --account KR-SHADOW-1 --config C:/stock/deploy/stockctl.toml
#   (러너·execd 가 사라질 때까지. "human IPC timeout" 이면 15초 뒤 다시)
powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\deploy\deploy-20261006.ps1 -Step b,c,g,h,j,k,m,n,l -StopDesk -ShadowStart -Stamp 20261012b -Commit 521799c555ee2051b65611896b8fbcc099edea3a
```

- `runtime_sid` 는 `C:\stock\etc\deploy.toml [identities]` 값이다(비밀 아님).
- 확인할 것:
  - 요약 `ok = true`;
  - `C:\stock\state\paper-execd\paper_venue_status.json` 의 계좌마다(국장·미장) state·order_capability·degraded(로그 줄 `PAPER_VENUE_STATUS` 는 상태가 바뀔 때만 찍힌다);
  - `C:\stock\state\paper_account_status.json` 의 KR-PAPER-1;
  - `SHADOW_EXECD_STATE` 적체가 풀렸는지.
- 중단되면 스크립트가 "Resume with -Step <next>" 를 찍는다. 러너가 SERVING 뒤면 그 다음 단계부터 이어 간다. stop 이 300 s 안에 안 끝나면 아무것도 띄우지 말고 리드 판단을 기다린다.

## 시험(2026-10-12 22:4x~22:5x, 비승격, 호스트 무변경)

- **WhatIf(버리는 스탬프 `zzops`, 실호스트 위):**
  - shadow restart OK(8단계 done);
  - shadow stop OK(7단계);
  - desk restart OK·desk stop OK.
  - 만든 `C:\stock\logs\deploy-zzops.log`·`C:\stock\tmp\deploy-zzops` 는 지웠다.
- **거부:**
  - 서빙 중 shadow start → FAILED "start needs the runner down";
  - 여유 기준 미달 restart → precheck FAILED(아무것도 안 바꿈);
  - 데스크 떠 있을 때 desk start → FAILED;
  - 잠금이 잡혀 있으면 → exit 1, "not started".
- **모의 보유 거부(가짜 runtime.sqlite):**
  - 보유 1·미체결 1 → 거부 사유;
  - `PAPER_ACCOUNT_HOLDINGS_PRESENT` → 거부;
  - 계좌 선언 없음 → 통과.
- **정지 루프(가짜 stockctl + 대역 프로세스):** stop 1회 전송, 6초 뒤 내려감 확인.
- **first-hour(실제 스탬프 20261012b, 읽기 전용):** 표가 로그에 남고, 불합격 1 행(1 스택 상태 — 그 순간 runtime DEGRADED)으로 FAILED·사유 기록. 배관 정상.
- **아직 못 한 것:**
  - **비승격 프로세스(커맨더센터 서버)가 Highest 작업을 `schtasks /run` 으로 깨울 수 있는지.** Highest 작업 등록에 관리자가 필요해서 등록 뒤에만 확인할 수 있다. 등록 뒤 2a 가 first hour 로 한 번 시험한다.
  - 실제(비 WhatIf) 재기동·멈춤·데스크 조작 — 운영 변경이라 정민님 실행 때 처음 돈다.
