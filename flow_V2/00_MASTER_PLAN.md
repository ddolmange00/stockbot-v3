# V3 재설계 마스터플랜 — trade/ 단일 파이프라인 + 운영표면 분리

> 작성 2026-07-11 (Fable lead · 조사 opus researcher 3트랙 · 전부 file:line 확정 사실 기반).
> 캠페인 규율 = [README.md](README.md). 이 문서 = 재설계 전체의 설계 SSOT.

---

## §0. 목표 (owner 요구 → 검증 가능한 목표 결과)

| owner 요구 원문 | 목표 결과 (끝났을 때 사실로 확인 가능한 상태) |
|---|---|
| "워치리스트도 기록이 안 되고" | 워치리스트가 스캔 종류(durable/on-demand) 무관 항상 영속 기록되고, 대시보드·discord가 그 파일을 직접 읽어 표시 |
| "워치리스트 종목은 후보와 같이 매일 감시 대상에 표시" | 워치리스트 종목이 매일 universe에 강제 seed되어 스크리닝 탈락과 무관하게 후보군에 합류·감시·시나리오 산출·표시 |
| "등록/제거 기준도 안 정해짐" | 등록(질 게이트 자동 + owner 수동)·제거(invalidation·stale·수동) 기준이 코드+문서 SSOT로 존재하고 실행됨 |
| "스캔 제대로 못하고 전략 억지로 끼워넣어 어긋남" | 후보 유형·질 판정 → 전략 부착 → 시나리오 산출이 단일 결정핵으로 통일. 상위 랭킹 후보는 반드시 전략·시나리오 보유 |
| "대시보드 빈칸 많음" | 상위 후보 시나리오 보장(상류 해소) + 대시보드가 durable 소스를 직독(봇 off에도 표시) + honest-blank(데이터 미생산)와 broken-blank(배선 끊김) 구분 표시 |
| "종목명 다음에 어떤 스캔 전략인지, 그리고 유력한 진입 전략이 뭔지 명시" (2026-07-11 #2) | 모든 후보가 2단 라벨 보유·표시: ①스캔 전략(1차 — 어떤 검색식이 뽑았나) ②유력 진입 전략(2차 — 지지선 터치/추세선(빗각)/돌파 트리거/리테스트 대기 등 현재 대기 상태) |
| "돌파 대기·반등 유력 후보를 4시간봉 지지선 대기로 보내면 안 됨" (2026-07-11 #2) | 진입 전략·레벨 타임프레임(일봉/4h/1h)·대기 방식이 스캔 전략에 조건부인 **스캔→진입 정합 매트릭스**로 결정(일률 적용 금지 — trade/strategy/DESIGN.md D3) |
| "trade 폴더 내에서 바로 스캔→트레이드 한 번에" | 스캔→랭킹→워치→시나리오→진입→관리→학습이 trade/ 한 트리·한 프로세스에서 직결(candidate 파일 프로세스 경계 폐기) |
| "discord/telegram/dashboard 따로 분리 운영" | 운영표면 3폴더가 코어 import 0·KIS 키 0으로 분리, trade가 export한 스냅샷/이벤트만 소비 |

**완료 조건(캠페인 전체)**: 위 7행 전부 + `pytest tests/ -q` 전체 PASS + `ruff` 0 + 구 구조(v3_discord/·v3_trader/·out_*·engine/ 잔재·shared/candidates 경계) 잔존 0 + shadow 재가동 후 신 구조에서 스캔→시나리오→진입 사이클 실관측 1회 이상.

---

## §1. 현행 진단 (조사 3트랙 확정 사실)

### 1-A. 이원화의 실체 — 껍데기만 남았다
로직은 이미 `engine/` 단일 패키지에 통합돼 있다. 스캔 = `engine/discovery/`(scan_orchestrator.py:234-321),
트레이드 = `engine/orchestration/runtime/`(order_loop·observe_loop·main·supervisor) + `engine/{entry,activation,position,risk}/`.
**`v3_trader/main.py`는 존재하지 않는다**(트레이더 진입점은 `engine/orchestration/runtime/main.py`로 이동 완료,
docstring은 stale). `v3_trader/` = KIS shim 껍데기(kis_auth.py:1 "Re-export shim"), `v3_discord/` = 진입점 2파일 껍데기.

이원화가 실제로 남은 곳은 **3곳뿐**:
1. **env boot guard** — `engine/shared/utils/env_loader.py:205,219`(DiscordEnvGuard: KIS_ACCOUNT_NO hard-block)·`:233,237`(TraderEnvGuard)
2. **진입점 이원** — `v3_discord/main.py`·`scan_runner.py` vs `engine/orchestration/runtime/*` (env 파일도 이원: `env/discord.env` vs `env/trader.paper.env`)
3. **candidate 파일 경계** — producer `engine/boundary/candidate_writer.py:61` → `shared/candidates/*.json` → consumer `engine/activation/candidate_loader/loader.py:52`(C1~C10 게이트: stale/만료/재로드 제약의 원천)

### 1-B. 통점 근본원인 (코드 확정)
| 통점 | 근본원인 | 증거 |
|---|---|---|
| (a) 워치리스트 기록 안 됨 | **부분 반증** — thesis_store는 341건 영속 실재(`shared/watchlist_thesis/thesis_by_symbol.json` 2.5MB). 진짜 결함 = ①대시보드가 이 파일을 안 읽음(dashboard/* thesis grep 0건) ②on-demand `/scan`은 미기록(`scan_runner.py:916` capture_rejects 경로만 주입) | thesis_store.py:233·scan_orchestrator.py:558 |
| (b) 매일 감시 합류 안 됨 | **역방향 배선 부재** — candidate→thesis 단방향 stamp만(candidate_writer.py:100-117). thesis→universe seed 경로 grep 0건. 스크리닝 탈락 시 재감시 불가, stale 5일 후 RETIRED | thesis_tracker.py:92 |
| (c) 등록/제거 기준 부재 | 자동 파생 기준만 존재(등장=WATCHING·3일=READY·5일 stale=RETIRED, thesis_tracker.py:173-201). **큐레이션 기준·수동 add/remove 액션 전무**(grep 0건). Discord `/watchlist`는 read-only | ops.py:83-88 |
| (d) 전략 억지 끼워넣기 | **playbook이 엔진별 하드코딩 태그**(chart_patterns.py:61,100 등) + 대부분 엔진 vote-only `[]`(specialist_runner.py:120-210) → 상위 랭킹 후보와 전략 부착 후보가 어긋남. 스크리너 cohort(SWING_QUALITY 등)는 trade-inert 측정축이라 전략 생산과 이원화 | candidate_ranker.py:221 |
| (e) 대시보드 빈칸 | ①시나리오 all-None 조건 다수(trade_plan.py:236,242,270,275 — playbook·레벨 종속, (d)가 상류) ②watchlist 패널 소스 = loop `state.json` 스냅샷(observe_loop.py:1519) → **봇 off·EOD·후보 0이면 전 패널 빈칸**, durable store 341건은 미소싱 | state_reader.py:29-40 |

### 1-C. 크립토 참조 아키텍처 (이식 근거)
- **단일 프로세스**: `bot.py` 하나가 scan-loop·position-monitor·ws·dashboard-export·telegram 데몬 스레드 오케스트레이션(bot.py:585-694). 파일이 프로세스 경계가 아니라 crash-recovery 내부 상태.
- **스캔→트레이드 직결 = 시나리오 큐**: 스캔이 enqueue(scan.py:782-795, 즉시진입 아님·끝물 FOMO 차단) → 워처가 zone 도달 감시 → fire → **evaluate_order 단일 리스크 게이트** → broker(유일 발주 지점). `scenario_queue.json` fcntl lock + atomic write + WATCH→APPROACH→ENTER 상태기계 + TTL·쿨다운.
- **대시보드 완전 디커플**: 코어는 10초마다 JSON 스냅샷 export만(crypto_dashboard_state.py:3042), 웹앱은 별개로 그 파일만 읽음. import 결합 0.
- **crash-only 영속 4계층**: `data/{state,ledger,learning,observe}` JSON/JSONL, 경로 SSOT = config/settings.py.
- **불변식 I1~I8 + 도리 B(전면 교체)**: whitepaper/00_overview.md:79-96.
- ⚠️ 크립토 자신의 `trade/` 목표 트리는 코드 이주 0건(README 골격만) — **라이브 구조(bot.py+engine/)를 1차 근거로, trade/ 폴더 배열은 방향성 참조로만** 쓴다.

---

## §2. 목표 아키텍처

### 2-A. 폴더 트리 (폴더 = 매매 흐름 순서)
```
STOCKBOT_V3/
  trade/                    ★ 단일 매매 파이프라인 — 프로세스 1개
    shared/     계약·quant·utils·indicators + KIS read 1차요소(config·auth·transport·read client·rate_limiter)
                (← engine/shared — observe·execute 공용 커널·상호 의존 0. S0 U7 판정으로 §초안 "kis 전체→execute" 수정)
    observe/    유니버스·데이터 수집·시세 피드·시장맥락 (← engine/discovery 34 + market_context 10 + shared/market_data + 시세 read 피드 4종)
    levels/     가격 좌표 SSOT (← engine/strategy/level_map — 소비처 로컬 재계산 금지)
    strategy/   신호·랭킹·워치리스트·전략 부착 결정핵 (← engine/signals 82 + ranking 11 + 신설 watchlist SSOT)
    entry/      시나리오 큐·진입 결정 (← engine/entry + activation — candidate 파일경계 대체. 주문머신은 execute 귀속=U1)
    risk/       risk_engine·kill_switch·사이징 (← engine/risk 10 — byte-identical 이주만)
    execute/    브로커 어댑터 = 주문 측 단일 스택 (← kis_order_client + engine/entry/execution 주문머신 8종[U1] +
                v3_trader/execution shim 청산. shadow 체결 모델 포함 — 발주 유일 지점)
    manage/     포지션 관리 (← engine/position 12)
    learn/      측정·귀인·환류 (← engine/measurement 29 + exit_attribution 6)
    infra/      러너·supervisor·영속·notify sink·표면 export (← engine/orchestration/runtime 15)
  surface/discord/          운영표면: 봇 명령·브리핑 (← v3_discord/main.py + out_discord/ — KIS 키 0)
  surface/telegram/         운영표면: 알림 표면 (← out_telegram/ — 코어엔 sink 인터페이스만)
                            ※ top-level discord/·telegram/은 설치 라이브러리(discord.py 등) 섀도잉으로
                            기술적 불가(S6-B2 실증) → surface/ 하위로 확정. dashboard/는 섀도 무해라 유지
  dashboard/                운영표면: 웹앱 (trade가 export한 JSON만 읽음 — 재소싱)
  data/                     영속 4계층: state/ ledger/ learning/ observe/ (crash-only, ← shared/ 재편)
  flow_V2/                  이 캠페인 SSOT · flow/ = 구 설계 아카이브(보존) · us_flow/ = 무접촉
```

### 2-B. 데이터 흐름 (파일 경계 → in-process 직결)
```
[구] scan 프로세스 → shared/candidates/*.json → trader 프로세스 (stale/만료/재로드 게이트 C1~C10)
[신] trade 프로세스 내부:
     observe(스캔) → strategy(랭킹·워치리스트·전략부착) → entry(시나리오 큐 enqueue)
       → 워처(zone 도달 감시) → risk(evaluate 단일 게이트) → execute(발주 유일 지점) → manage → learn
     시나리오 큐·워치리스트·북 = data/state 크래시 복구용 내부 영속(프로세스 경계 아님)
     candidate 계약의 정신("매수 신호 아님·계획서")은 시나리오 큐 불변식(zone 도달 전 발주 금지)으로 승계
```

### 2-C. 프로세스·키 지도 (방화벽 재정의 — ✅owner 승인 2026-07-11: "스캐너 프로세스에 계좌키 금지는 없애도 됨. 어차피 shadow 모드고, 실거래 전환 시 일만 복잡해짐")
| 프로세스 | 보유 키 | 근거 |
|---|---|---|
| **trade 러너** (스캔 포함 1개) | trader paper 키+계좌(ENABLE_TRADING 게이트) + `KIS_QUOTE_*` 시세 전용 2nd 앱키(계좌 필드 자체가 없는 KisQuoteOnlyConfig — P2-6 승인 기제 재사용, rate-limit 분산) | security.md P2-6 |
| **discord 봇** | **KIS 키 0** (현행: prod 앱키 보유 → 재설계 후 무키. export 소비만) | 키 노출 표면 축소 |
| **dashboard** | KIS 키 0 (현행도 read-only — export 재소싱만) | — |
| **telegram** | KIS 키 0 (코어 내 sink가 push, 표면 코드는 telegram/) | alerts.py 안전계약 승계 |

**방화벽 재정의 논리**: 구 방화벽 = "스캐너 *프로세스*에 계좌키 금지"(프로세스 분리가 전제). 스캔이 trade
프로세스 안으로 들어오면 이 문장은 성립 불가 → 신 방화벽 = **"주문능력은 trade 프로세스 1곳에만 존재하고,
그 안에서 ①ENABLE_TRADING+CONFIRM_LIVE 이중 게이트 ②kill_switch ③risk evaluate 단일 초크포인트 ④발주
유일 지점(execute)으로 4중 방어. 운영표면은 전부 무키."** 실거래 차단 불변식(§3)은 문자 그대로 유지된다.
순효과: 키를 가진 프로세스 수 2→1, prod 앱키가 discord에 상주하던 노출 제거.

---

## §3. 안전 불변식 (교체의 제약 — 교체 대상 아님)

1. **실거래 차단**: `ENABLE_TRADING=true` + `CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND` 없이 주문 코드 진입 불가. `KisOrderClient` 생성자 구조 게이트(OrderGateError) byte-identical 이주.
2. **kill_switch 우회 금지** + read fail-SAFE(memory `project-killswitch-failsafe-read-20260613`) 보존.
3. **주문 단일경로**: 발주 지점은 execute/ 1곳, 모든 진입·증액은 risk evaluate 통과 후에만.
4. SL no-retreat(올리기만)·anti-martingale(충동 물타기 금지·계획 사다리는 허용)·1R 불변.
5. **lookahead 금지**·look-ahead-safe 시그널 계약 보존.
6. regime = 소프트 prior(방향 hard-veto 금지 — feedback-soft-gate-philosophy).
7. 비밀값 로깅·출력 금지, env 0600, atomic write.
8. 거래 모드 = **shadow | live 딱 2개**(feedback-two-trading-modes — paper 명명 금지).

---

## §4. 핵심 재설계 결정 (D1~D5)

- **D1. 단일 프로세스 + 방화벽 재정의** (§2-C) — ✅**owner 승인(2026-07-11)**: 프로세스-분리 방화벽(스캐너
  계좌키 금지) 폐지. shadow→live 전환 단순성 우선. 실거래 안전 = §3 불변식 1~3(trade 프로세스 내 4중 방어)이 전담.
- **D2. 워치리스트 = 1급 큐레이션 SSOT**: 현 thesis_store(자동 파생 측정 저널)와 역할 분리 — 신설 워치리스트는
  ①등록: 질 게이트 자동(grade·screener quality cohort 통과) + owner 수동(discord 명령) ②제거: thesis invalidation·
  stale·수동 ③universe 강제 seed(매일 감시 합류) ④`data/state/watchlist.json` 영속 ⑤대시보드·discord 직독 소스.
  thesis_store는 측정 저널로 존치(learn/ 귀속).
- **D3. 전략 결정핵 통일**: 후보 유형·질 판정 → 전략(playbook) 부착 → 시나리오 산출을 strategy/ 안의 단일
  SSOT로. 엔진별 하드코딩 `allowed_playbooks` 태그 폐기 → **스캔→진입 정합 매트릭스**(스캔 전략 → {허용
  진입 전략, 레벨 타임프레임, 대기 방식, 무효화 조건} — 원칙 H 분기표)로 대체. 모든 후보는 **2단 라벨**
  (①스캔 전략 ②유력 진입 전략)을 갖고 표시 계약에 포함(owner 2026-07-11 #2). 상위 N 후보는 시나리오(1·2차
  진입/손절/타깃) 보장 — "표시는 전부, 진입은 게이트"(739d304 구조 시나리오 노선 승계). trade-inert 스크리너
  cohort는 측정축으로 존치하되 전략 부착 입력(1차 라벨)으로 승격 배선. 상세 = trade/strategy/DESIGN.md D3.
- **D4. 운영표면 완전 디커플**: trade/infra가 주기 JSON 스냅샷 + 이벤트 export → discord/telegram/dashboard는
  그 파일만 소비(코어 import 0). 크립토 dashboard export 패턴(crypto_dashboard_state.py) 이식. 텔레그램 push는
  코어 내 sink(기존 BackgroundNotifier 4주입점 안전계약 승계), 표면 코드는 telegram/.
- **D5. 영속 4계층**: `data/{state,ledger,learning,observe}` crash-only(정상/크래시 재기동 동일 복구 경로),
  경로 SSOT 모듈 1개. 기존 `shared/` 산재(candidates·state·logs·watchlist_thesis·measurement_*) 재편 흡수.

---

## §5. 단계 로드맵 (S0~S7 — 각 단계 = 3파일 규율 + 검수 + 커밋)

> **★이주 철학(owner 2026-07-11 #2 — 표의 "이주"는 전부 이 의미로 읽는다)**: 파일을 전부 옮기는 것이 목표가
> 아니다. 각 단계에서 **신 구조에 맞는 파일을 새로 만들면서 변형·보완·업그레이드해 깔끔하게 최적화**한다
> ("무작정 다 옮기는 거면 굳이 폴더 새로 안 만들었다"). 구 코드는 로직 참조 원료이고, migration_map은 재배치
> 명령서가 아니라 **로직 유실 방지 인벤토리**(무엇이 존재하고 어디로 승계되는지 커버리지 추적)다. 각 단계 =
> 자료조사(구 로직+개선 여지) → 재설계 → 신 파일 구현 → 검수. 예외: §3 안전 불변식 구현체(kill_switch·주문
> 게이트·실거래 차단)만 거동 보존 우선(개선하려면 order-path 최상검수+Grok 게이트 통과).

| 단계 | 내용 | 핵심 산출 | 검증 게이트 | 해소 통점 |
|---|---|---|---|---|
| **S0 뼈대 확정** | trade/ 트리 신설(DESIGN.md 골격) + **이주 지도**(engine/ 309파일 → 새 위치 전수 매핑표) + env/키 지도 + 러너 설계 | 코드 이동 0, 설계만 | ★owner: D1 방화벽 재정의 승인 | — |
| **S1 커널·관측 이주** | trade/shared + observe + levels (byte-identical 우선·import 재배선) | 스캔이 trade/ 경로로 실행 | pytest 순수 로직 ~206 보존 확인 | — |
| **S2 워치리스트 SSOT** | D2 전체(등록/제거 기준·seed 역배선·영속·직독 소스) | watchlist.json + universe seed | 워치 종목이 스크리닝 탈락에도 후보군 합류 실증 | a·b·c |
| **S3 전략 결정핵** | D3 전체(부착 테이블·시나리오 보장·이원화 해소) | strategy/ 결정핵 | 상위 N 후보 시나리오 non-None 실증 + quant-reviewer | d + e상류 |
| **S4 진입·집행 직결** | candidate 파일경계 폐기 → 시나리오 큐 in-process·risk/execute 이주·KIS shim 청산·러너 단일화 | trade 단일 프로세스 가동 | **order-path 최상검수 + Grok 교차** + 경계 테스트 재작성 | — |
| **S5 관리·학습 이주** | manage + learn + shadow book·측정 경로 재배선 | 환류 폐회로 보존 | shadow parity·측정 무결 | — |
| **S6 운영표면 분리** | D4 전체(export 디커플·dashboard 재소싱·honest/broken-blank 구분·discord 무키화) | 3표면 무키·직독 | 봇 off 상태에서 대시보드 워치리스트 표시 실증 | e완결 |
| **S7 청산·검증** | 구 구조 제거(v3_*·out_*·engine/ 잔재·shared/candidates — 도리 B 잔존 0)·전체 재기준선·shadow 재가동 | 신 구조 단독 | pytest 전체+ruff+import-smoke+장중 실관측 | 전체 |

**순서 근거**: S2·S3(owner 통점)를 대형 order-path 수술(S4) **앞에** 배치 — 가치가 빠른 것 먼저, 위험이 큰 것은
설계가 굳은 뒤. S1~S3 동안 현행 진입점은 그대로 살아 있으므로(이주는 import 재배선) 봇 관측 공백 최소화.
각 단계 완결 시 즉시 전면 교체·커밋(관측-병행 이행 금지).

**테스트 지형**: 순수 로직 ~206파일 보존(경로만 갱신), 경계 결합 ~92파일(test_order_loop*·test_candidate_loader·
test_env_loader·test_kis_* 등)은 S4·S7에서 신 구조 시맨틱으로 재작성.

---

## §6. 작업 방식

- **Fable(lead)**: 설계·스테이지 계약·검수 findings ground-truth·병합 직렬화. **opus coder ×N**: 슬라이스 구현
  (워크트리 격리·파일 소유 분할). **opus researcher**: 스테이지별 research.md.
- **검수**: safety-auditor(order-path)·quant-reviewer(scanner-side) 선행 → 수정분 한정 재검. 대형 신규(S3·S4)는 deep-review
  하니스. **S4 order-path·라이브 재점화는 Grok(`grok-4.5`) 교차 의무**(internal_review.md §8). 그 외
  `self-reviewed, no cross-model` 정직 표기.
- **완료 게이트**: 검증 명령 실행+출력 인용 없는 완료 선언 = 미완료. 보고 = `[원인][수정][영향][검증][잔여위험]`.

## §7. 잔여 위험 등록부 (등록 시점: 2026-07-11 — 각 위험 = 해소 메커니즘 + 귀속 단계)

| # | 위험 | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| R1 | ~~방화벽 재정의가 owner 의도와 다를 가능성~~ | ✅해소(2026-07-11) — owner D1 승인(프로세스-분리 방화벽 폐지·live 전환 단순화 우선) | S0 |
| R2 | 경계 테스트 ~92 재작성 중 회귀 은폐 | 단계별 재기준선 + 실패집합 ⊆ 비교(신규회귀 0 증명) | S4·S7 |
| R3 | 이주 기간 shadow 관측 공백 | S1~S3은 현행 진입점 유지(import 재배선), S4 컷오버는 단일 세션 완결 후 즉시 재가동 | S4 |
| R4 | candidate 계약(매수신호 아님) 소실 | 시나리오 큐 불변식(zone 도달 전 발주 금지·risk 게이트 선행)으로 승계 명문화 | S4 |
| R5 | 크립토 trade/ 트리 = 미검증 골격(코드 이주 0) | 크립토 라이브 구조(bot.py+engine/)를 1차 근거로, 폴더 배열만 참조 | S0 |
| R6 | thesis_store(측정)와 신 워치리스트(큐레이션) 역할 혼선 | D2에서 역할 분리 명문(측정 저널 vs 감시 SSOT) + 이원화 방지 리뷰 렌즈 | S2 |
| R7 | 대시보드/discord export 스키마가 또 loop-종속 빈칸 재생산 | export 소스를 durable 영속(4계층)으로 강제 + honest/broken-blank 구분 계약 | S6 |
