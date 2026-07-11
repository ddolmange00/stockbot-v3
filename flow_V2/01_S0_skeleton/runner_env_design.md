# S0 — 단일 러너 + env/boot guard 재설계

> 작성 2026-07-11 · S0 뼈대 확정 단계 산출물(설계 전용·코드 이동 0).
> 상위 SSOT = [00_MASTER_PLAN.md](../00_MASTER_PLAN.md)(§2-C 프로세스·키 지도 / §3 안전 불변식 / §5 로드맵).
> ✅ owner 승인(2026-07-11): "스캐너 프로세스에 계좌키 금지" 프로세스-분리 방화벽 **폐지**. shadow 모드 전제 +
> shadow→live 전환 단순성 우선. 실거래 안전은 trade 프로세스 **내부 게이트**(§3 불변식 1~3)가 전담.
> 모든 주장에 근거 `file:line`. **env 비밀값·키 값은 절대 미기재(키 이름만).**

---

## 0. 현행 진입점·데몬 지형 (직접 확인)

| 현행 요소 | 성격 | 근거 |
|---|---|---|
| `v3_discord.main` | discord 봇 상주 프로세스(DiscordEnvGuard 후 부팅) | v3_discord/main.py:22,36,39,81 |
| `engine.orchestration.runtime.observe_loop` | **shadow** 데몬(실시세 would_trigger 기록·주문 없음)·`--interval` 폴 루프 | observe_loop.py:1631,1795,1956 · restart_bot.sh:45,51 |
| `engine.orchestration.runtime.order_loop` | **paper**(=현행 live 후보) 데몬·`run_supervised_order_loop`가 supervise() 래핑 | order_loop.py:5443,5869,6079 |
| `engine.orchestration.runtime.main` | 후보 intake **one-shot**(shared/candidates 로드+감사로그+알림)·데몬 아님 | main.py:96,141 |
| `engine.orchestration.runtime.supervisor.supervise()` | 크래시-재시작·backoff·서킷브레이커(프로세스/함수 단위) | supervisor.py:63,82,95 |
| `observe_scheduler.py` | observe 루프 **내부** 적응 폴 tier/cadence 분류(별도 프로세스 아님) | observe_scheduler.py:28,114,130 |
| `heartbeat.py` / `heartbeat_check.py` | 생존 핑 | runtime/ 목록 |
| `v3_discord.scan_runner` | 스캔 **별도 프로세스**(premarket/intraday/measurement)·shared/candidates 기록 | restart_bot.sh:243,246,249 |
| `restart_bot.sh scheduler_loop` | bash 백그라운드·SCAN_SLOTS 5슬롯 KST 스케줄로 scan_runner **서브프로세스** spawn | restart_bot.sh:71-77,307-325 |

**현행 프로세스 수(shadow 기본)**: discord_bot + observe_loop + scheduler(bash) = 상주 3, 스캔은 scheduler가 slot마다 scan_runner one-shot spawn. launchd 9개(§5)가 재부팅·EOD·측정을 별도 관장.

**핵심 현행 사실 2개(재설계 난점)**:
1. **shadow와 live가 서로 다른 루프 모듈**이다 — shadow=observe_loop, paper(live)=order_loop. MODE 스위치가 *프로세스 선택*이지 *모드 플래그*가 아니다(restart_bot.sh:49-58). 신 러너는 이를 한 루프의 모드 게이트로 통합해야 한다(미해결 Q1).
2. **스캔이 파일 경계 프로세스**다 — scan_runner → shared/candidates/*.json → loop reloader 픽업(restart_bot.sh:279). 이 파일 경계 폐기가 S4 과제. S0 러너 설계는 "스캔 스레드가 in-process로 들어온다"는 **목표 배치**를 정의하되, 실 배선은 S1(관측 이주)·S4(진입 직결)에서 완성.

---

## 1. 단일 러너 설계 (trade 프로세스 1개)

### 1-A. 데몬 구성표 (crypto bot.py:585-694 스레드 오케스트레이션 패턴 이식)

신 러너 = **trade 프로세스 1개**가 데몬 스레드를 오케스트레이션. 프로세스 경계가 아니라 crash-recovery 내부 상태(00_MASTER_PLAN.md:47).

| 스레드 | 역할 | 현행 무엇을 승계 | 주기/게이트 |
|---|---|---|---|
| `trade-tick` | 진입 평가·관리·집행 메인 틱(shadow\|live 모드 게이트) | observe_loop(shadow) + order_loop(live) **통합** | `--interval`(shadow 2s·live 5s 현행값 승계, restart_bot.sh:38-39) · 내부 KST 09:00–15:20 세션 게이트(restart_bot.sh:10) |
| `scan` | 유니버스 스캔→랭킹→워치→시나리오 enqueue(in-process) | scan_runner + scheduler SCAN_SLOTS를 **in-process 루프로 흡수** | SCAN_SLOTS 승계: premarket 0830–1520·orb0906 0906–1000·intraday1 1000–1130·intraday2 1130–1520(restart_bot.sh:71-77). "지난 슬롯 backlog 일괄실행 금지·오늘 done 마커 영속" catch-up 의미론 보존(restart_bot.sh:268-274,291) |
| `eod-measurement` | EOD 측정 스캔(매매 무관) | scheduler measurement 슬롯 1610–2359(restart_bot.sh:76) + launchd measurement/cohort/retention | 장 마감 후 1회·멱등 마커 |
| `heartbeat` | 생존 핑(telegram) | heartbeat.py | 주기 ping(crypto _heartbeat_loop:601 동형) |
| `dashboard-export` | durable 스냅샷 JSON export(코어→표면 디커플) | 신설(현행은 loop state.json 직접 소싱) | 10초 주기(crypto crypto_dashboard_state.py:3042 이식) |
| `telegram-sink` | 알림 push(코어 내 sink 인터페이스) | BackgroundNotifier 4주입점 안전계약 승계(memory project-p1-survivability) | 이벤트 구동 |

### 1-B. supervisor/워치독 승계 — 2계층

- **스레드 계층(신설·crypto 이식)**: `ThreadSupervisor`(bot_app/loops.py:815 `register(name, factory, thread)`·죽은 daemon 스레드 factory로 재기동) 패턴 도입. scan/monitor 스레드가 죽어도 자동 회복. 현행 V3는 이 계층이 없다(프로세스 단위 supervise만).
- **함수/프로세스 계층(승계)**: 현행 `supervise()`(supervisor.py:63 backoff·서킷브레이커·max_restarts)를 trade-tick 래핑에 **byte-identical 승계**(order_loop.py:5869 run_supervised_order_loop 구조). SIGINT=operator stop 전파(supervisor.py:82), Exception=크래시 재시작(:83).
- **프로세스 계층(외곽)**: launchd `com.stockbot.v3.boot`(RunAtLoad·재부팅 시동, restart_bot.sh:19) 승계. 하드 데스 시 KeepAlive 재기동은 미해결 Q5.

### 1-C. crypto bot.py 대비 V3 차이 (명시)

| 축 | crypto | V3 신 러너 | 함의 |
|---|---|---|---|
| 세션 | 24/7 연속 | KST 09:00–15:20 세션 게이트(장외 관리만·진입 0) | scan/tick 스레드가 세션 밖에서 self-gate(별도 cron 불필요·restart_bot.sh:11) |
| 스캔 진입 | scan-loop 스레드 상시 | SCAN_SLOTS 이산 슬롯(premarket/orb/intraday×2) | scan 스레드가 슬롯 스케줄 내장(연속 폴 아님) |
| 시세 키 | 단일 거래소 키 | KIS 주 키 + `KIS_QUOTE_*` 2nd 키(rate-limit 분산·§2) | scan 시세 수요를 2nd 키로 격리 가능 |
| shadow/live | 단일 코드·config 플래그 | 현행 observe_loop XOR order_loop **2모듈**(통합 필요·Q1) | 신 러너는 mode를 틱 내부 게이트로 |
| 발주 지점 | evaluate_order 단일 | risk evaluate → execute/ 단일(§3 불변식 3) | 통합 후에도 초크포인트 1곳 유지 |

---

## 2. env 통합 설계 (이원 env → trade 단일 env)

### 2-A. 현행 env 파일 (이름만·내용 미열람)

`env/` 목록: `discord.env`·`discord.env.example`·`naver.env`·`scanner.prod.env.example`·`trader.paper.env`·`trader.paper.env.example`·`trader.prod.env.example`.

- discord 프로세스 = `env/discord.env`(시세 전용·계좌 없음, restart_bot.sh:33) — DiscordEnvGuard가 KIS_ACCOUNT_NO/ENABLE_TRADING 차단(env_loader.py:220,227).
- trader 프로세스 = `env/trader.paper.env`(주 paper 키+계좌, restart_bot.sh:34) — TraderEnvGuard 검사(main.py:131).

### 2-B. 통합안 — `env/trade.env` 단일

방화벽 폐지로 **주문능력 프로세스가 1개**가 되므로 trade env 하나로 통합. 보유 키(이름만):

| 키 그룹 | 키 이름 | 역할 | 근거 |
|---|---|---|---|
| KIS 주 키 | `KIS_APP_KEY`·`KIS_APP_SECRET`·`KIS_ACCOUNT_NO`·`KIS_ENV`·`KIS_BASE_URL` | 주문·잔고·시세(계좌 포함) | env_loader.py:238,244 · main.py:131 |
| 거래 게이트 | `ENABLE_TRADING`·`CONFIRM_LIVE_TRADING` | shadow→live 개방 이중 플래그 | env_loader.py:227,251-254 |
| KIS 2nd 시세 키 | `KIS_QUOTE_APP_KEY`·`KIS_QUOTE_APP_SECRET`·`KIS_QUOTE_ENV`·`KIS_QUOTE_CALLS_PER_SEC` | 계좌 없는 시세 전용(P2-6)·rate-limit 분산 | config.py:149,259,290 · live_boot.py:156 |
| rate-limit | `KIS_CALLS_PER_SEC`(주)·`KIS_QUOTE_CALLS_PER_SEC`(2nd) | per-app-key 사전 캡(opt-in) | rate_limiter.py:30,62 · live_boot.py:112,156 |
| 분석 키 | `DART_*`·`BOK_*`·Naver(`naver.env` 병합 또는 참조) | 펀더멘털·뉴스(KIS-scope 아님) | env_loader.py:214-215 |
| 표면/운영 | `TELEGRAM_*`·`DISCORD_TOKEN`(→ discord.env로 분리 잔존)·`LOG_*`·`SHARED_*_DIR` | 알림·로깅·영속 경로 | main.py:157,159 |

### 2-C. shadow→live 전환 = env 2줄 flip (설계 목표)

현행 전환은 ①MODE=paper ②TRADER_ENV 교체 ③ENABLE_TRADING flip 다단계(restart_bot.sh:205,364). owner 지적("전환 시 일만 복잡")을 해소:

```
# shadow (기본)              # live 전환 = 아래 2줄만 변경
ENABLE_TRADING=false     →   ENABLE_TRADING=true
CONFIRM_LIVE_TRADING=     →   CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND
```

- MODE 프로세스 스위치 폐기(shadow/live가 한 루프 내부 게이트·Q1) → env 파일 교체 불필요.
- KIS_ENV=prod 라이브는 여기에 `KIS_ENV=prod` + prod URL/키까지 동반(TraderEnvGuard가 prod+ENABLE_TRADING 시 CONFIRM 강제·env_loader.py:251-258). paper 모의계좌에서 shadow만 도는 초기 단계는 KIS_ENV=paper 고정·2줄 flip으로 shadow↔(paper) 계좌 제출을 여는 구조는 feedback-two-trading-modes(paper 명명 폐기)와 충돌 → **live=prod 실계좌만 진짜 발주**로 정렬(Q2).

### 2-D. rate-limit 관점 — 스캔 시세를 2nd 키로 충당 가능한가

- KIS throttle은 **per-app-key per-second**(EGW00201 "초당 거래건수 초과", transport.py:28-45). 주 키와 `KIS_QUOTE_*` 2nd 키는 **독립 예산**(live_boot.py:112 "throttle is per-app-key"). 2nd 키는 자체 rate limiter(`KIS_QUOTE_CALLS_PER_SEC`, live_boot.py:156) + fingerprint-keyed 토큰 캐시(live_boot.py 주석·별도 캐시)로 주 키와 무간섭.
- **설계 결론**: scan 스레드의 시세 폴을 `KIS_QUOTE_*` 2nd 키에 라우팅하면 주문/관리 틱(주 키)과 rate 예산 분리 → 스캔 부하가 order 틱 throttle을 잠식하지 않음. 현행 observe_loop도 이미 quote_client(2nd 키·account-less)로 시세 격리(observe_loop.py:282-286).
- ⚠️ **미검증**: 초당 허용 콜 수 절대값(계좌 등급별)·스캔 유니버스 크기×폴 빈도가 2nd 키 예산 내인지는 실측 필요(Q3). 사전 캡 기본값은 opt-in None(rate_limiter.py:26)이라 미설정 시 REACTIVE(EGW00201 backoff)만 작동.

---

## 3. boot guard 재설계 (폐기·승계·신설)

| guard | 현행 | 재설계 | 근거 |
|---|---|---|---|
| **DiscordEnvGuard** | KIS_ACCOUNT_NO + ENABLE_TRADING 차단(scanner 무주문) | **폐기**(S4) — 프로세스-분리 방화벽 소멸. discord는 무키 표면이 되어 KIS env 자체가 없음 | env_loader.py:205-230 · 00_MASTER_PLAN.md:120 |
| **TraderEnvGuard** | KIS_ENV∈{paper,prod}·KIS_ENV↔URL 정합·prod+ENABLE_TRADING→CONFIRM 필수 | **승계**(trade 러너 부팅 최상단·byte-identical). 실거래 개방 유일 게이트 | env_loader.py:233-263 |
| **운영표면 무키 가드(신설)** | 없음(discord가 prod 앱키 보유) | **신설** — discord/dashboard/telegram 부팅 시 `KIS_*` env **일체 부재 강제**(있으면 BootGuardError). 무키 원칙 집행 | 00_MASTER_PLAN.md:93,100 |
| **kill_switch fail-SAFE** | read 실패 시 fail-SAFE(좁은 catch·bool-strict) | **불변 승계**(교체 대상 아님) | memory project-killswitch-failsafe-read · 00_MASTER_PLAN.md:108 |

**신설 무키 가드 논리(DiscordEnvGuard의 역상)**: 구 가드는 "계좌키 있으면 차단"(quote 키는 허용). 신 가드는 표면이 **어떤 KIS 키도 없어야** 통과 — 표면은 export 파일만 소비(00_MASTER_PLAN.md:18)하므로 KIS 키 존재 자체가 배선 오류. `_DISCORD_FORBIDDEN_KIS_KEYS`(env_loader.py:183, 현재 {KIS_ACCOUNT_NO})를 `KIS_APP_KEY`·`KIS_APP_SECRET`·`KIS_ACCOUNT_NO`·`KIS_QUOTE_*` 전체로 확장한 별도 상수로 신설 가드 구성(구 상수 재사용 아님·의미 상이).

**주문능력 4중 방어 재확인(§3 불변식 1~3 정합)**: ①TraderEnvGuard prod+ENABLE_TRADING→CONFIRM ②`KisOrderClient` 생성자 구조 게이트(OrderGateError) ③kill_switch ④risk evaluate → execute/ 단일 발주. 표면 무키 = 5번째 표면 방어.

---

## 4. 운영표면 프로세스 (무키·export 소비)

| 표면 | 프로세스 | 소비 소스 | 키 |
|---|---|---|---|
| discord 봇 | 별도 상주 프로세스(`env/discord.env` — DISCORD_TOKEN만·KIS 0) | trade가 export한 durable 스냅샷 JSON | 무키(신설 가드) |
| dashboard | 별도 웹앱 프로세스 | 동일 export JSON 재소싱(코어 import 0) | 무키 |
| telegram | **표면 코드는 telegram/**, 실제 push는 **trade in-process** telegram-sink(1-A) | 코어 이벤트 | 무키(코어가 push) |

- 크립토 완전 디커플(dashboard export 10초 스냅샷·crypto_dashboard_state.py:3042 → 웹앱은 파일만 read·import 결합 0, 00_MASTER_PLAN.md:49) 이식.
- telegram은 crypto와 동형 — sink가 코어 스레드로 push(1-A telegram-sink), 표면 폴더 telegram/은 인터페이스/포맷만. BackgroundNotifier 비차단 안전계약(보호 SELL 앞 블록 금지) 승계(memory project-p1-survivability).
- discord 봇은 현행처럼 명령·브리핑 상주(v3_discord/main.py:81)하되, KIS 시세 조회 배선을 export 소비로 교체 → 무키화.

---

## 5. launchd / restart_bot.sh 개편안 (before/after)

### 5-A. 데몬·launchd 수

| 항목 | before | after |
|---|---|---|
| 상주 프로세스 | discord_bot + (observe XOR order) + scheduler(bash) = **3** + 표면 | **trade 러너 1** + discord 봇 1 + dashboard 웹앱 1 = **3**(단 KIS 키 프로세스는 1) |
| KIS 키 보유 프로세스 | 2(discord=prod 앱키, trader=paper 키) | **1**(trade만) |
| scan 프로세스 | scheduler bash → scan_runner 서브프로세스 spawn(슬롯당) | **trade 러너 in-process `scan` 스레드**(서브프로세스 소멸) |
| launchd plist | **9**: boot·digest·discord.bot·discord.scan(0830)·discord.scan.intraday·discord.scan.measurement·discord.verdict·trader.cohort·trader.retention | **축소** — scan×3·verdict·cohort·retention·digest → trade 러너 `scan`/`eod-measurement` 스레드로 흡수. 잔존: `boot`(RunAtLoad 시동) + (선택) 표면 KeepAlive |

### 5-B. restart_bot.sh 개편

- `DAEMONS` 배열(restart_bot.sh:48-58)의 MODE 분기(observe XOR order) **폐기** → trade 러너 단일 spawn + discord/dashboard 표면 spawn.
- `SCAN_SLOTS`(restart_bot.sh:71-77)·`scheduler_loop`(:307) **폐기** → 러너 in-process `scan` 스레드가 슬롯 스케줄 내장(catch-up·backlog 금지·done 마커 영속 의미론은 스레드 내부로 이관·restart_bot.sh:268-274,291).
- `run_scan`(:237, scan_runner 서브프로세스) **폐기** → 러너 API 또는 one-shot 서브커맨드가 in-process 스캔 1회 트리거.
- 중복기동 방어(pgrep·PID 파일·restart_bot.sh:131)·로그 로테이션(:137)·SIGINT→SIGKILL(:149)·sweep(:167)은 프로세스 수가 줄어도 **승계**.

---

## 6. 미해결 질문 (임의 확정 금지)

- **Q1. shadow/live 루프 통합 방식**: 현행 shadow=observe_loop, live=order_loop **2모듈**(restart_bot.sh:49-58). 신 러너 trade-tick이 (a)order_loop 구조에 shadow 게이트(execute 호출 억제)를 흡수해 단일화할지, (b)observe_loop 관측 로직을 order_loop에 병합할지 — S4/S5 대형 order-path 수술. S0 러너 설계는 "단일 tick·mode 게이트" 목표만 확정, 실 통합은 order-path 최상검수 대상.
- **Q2. live의 의미(paper 계좌 제출 폐기와 정합)**: feedback-two-trading-modes는 paper(KIS 모의 제출) 폐기. 그러면 live=prod 실계좌 발주만 남고, shadow는 KIS_ENV=paper에서도 무주문 관측. shadow→live 2줄 flip이 (paper 계좌 제출을 건너뛰고) 곧장 prod 실계좌를 여는지, 아니면 중간 검증 계좌 단계가 필요한지 — owner 정책 확정 필요.
- **Q3. 스캔 시세 rate-budget 실측**: 2nd 키 독립 예산은 확정(live_boot.py:112)이나, 스캔 유니버스 크기×폴 빈도가 2nd 키 초당 캡 내인지·주 키 order 틱과 합산 시 KIS 계좌 등급 총 한도 초과 여부는 미실측(rate_limiter 기본 캡 None·REACTIVE only, rate_limiter.py:26). S1 관측 이주 후 실측.
- **Q4. discord 시세 조회 대체**: discord 봇이 무키화되면 현행 라이브 KIS 시세 조회 기능(명령 응답)이 export 스냅샷으로만 답 가능. 실시간 조회 명령이 export 신선도(10초)로 충분한지·아니면 trade 러너에 조회 API를 두고 표면이 그걸 호출할지 — S6 표면 분리 시 owner 결정.
- **Q5. 하드 데스 재기동(launchd KeepAlive)**: 현행 supervise() 서킷브레이커는 프로세스 생존 시에만 작동(supervisor.py:98 breaker trip 후 정지). 프로세스 자체 하드 데스 후 재기동을 launchd KeepAlive로 걸지(현행 boot는 RunAtLoad 1회·KeepAlive 없음, restart_bot.sh:19) — 운영 정책.
- **Q6. env 분석 키 배치**: `naver.env`(별도 파일)·`DART_*`·`BOK_*`를 trade.env로 병합할지 참조 유지할지. 표면(discord 브리핑)이 분석 키를 쓰면 무키 원칙과 충돌 — 분석 키는 KIS-scope 아님(env_loader.py:214)이라 무키 가드 대상 아니나, 표면이 DART/Naver를 직접 호출하면 표면-코어 디커플(export만 소비)과 어긋남. owner/설계 확정.

---

## 설계 요지 (5줄)

1. trade 프로세스 1개가 `trade-tick`(shadow\|live 모드 게이트)·`scan`(SCAN_SLOTS in-process)·`eod-measurement`·`heartbeat`·`dashboard-export`·`telegram-sink` 데몬 스레드를 오케스트레이션(crypto bot.py:585-694 패턴)하고, 스레드 계층 ThreadSupervisor + 함수 계층 supervise() 승계로 2계층 감독한다.
2. env 이원(discord.env·trader.paper.env) → `env/trade.env` 단일 통합, 주 KIS 키(계좌)+`KIS_QUOTE_*` 2nd 시세 키(rate-limit 독립 예산·live_boot.py:112)를 한 프로세스에 주입한다.
3. shadow→live 전환 = `ENABLE_TRADING`+`CONFIRM_LIVE_TRADING` **2줄 flip**(현행 MODE 프로세스 스위치·env 교체 다단계 폐기).
4. boot guard: DiscordEnvGuard 폐기(S4)·TraderEnvGuard 승계·운영표면 "KIS_* 일체 부재" 무키 가드 신설·kill_switch fail-SAFE 불변. 주문능력은 trade 1곳 4중 방어.
5. discord/dashboard/telegram은 export JSON만 소비하는 무키 표면, launchd 9→축소(scan×3·verdict·cohort·retention·digest → in-process 스레드 흡수, boot 시동만 잔존).

## 미해결 질문 목록

- Q1 shadow/live 2루프 모듈 통합 방식(S4/S5 order-path)
- Q2 live 의미 = prod 실계좌 발주만인지(paper 제출 폐기 정합·owner 정책)
- Q3 스캔 시세 2nd 키 rate-budget 실측(S1 후)
- Q4 무키 discord의 실시간 시세 조회 대체(export 신선도 vs 조회 API)
- Q5 하드 데스 재기동 launchd KeepAlive 운영 정책
- Q6 분석 키(naver/DART/BOK) trade.env 병합 vs 표면 직접 호출 디커플 충돌
