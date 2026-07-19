# STOCKBOT V3 — 구 Phase 상세계약 보존본

> **SUPERSEDED — 현행 계획으로 사용 금지.** 2026-06~07 구 Phase 체계의 결정·작업 근거를 보존한다.
> 현재 제품 전체 순서와 승격 조건은 [`PHASES.md`](../PHASES.md), 현재 Phase 1 실행 큐는
> [`flow_V2/PLAN.md`](../flow_V2/PLAN.md), 계층 세부계약은 `flow_V2/<layer>/plan.md`가 권위다.
>
> 아래의 "살아있는 미완", 즉시 추가, 집계 규칙은 역사적 원문이며 더 이상 적용하지 않는다.
>
> 이 파일 = **구 디테일 항목**(P별 목표/작업/게이트/검증 체크리스트).
> 전체 진행도 한눈에 = [`PHASES.md`](../PHASES.md) / 완료 근거 = [`docs/phases_archive.md`](phases_archive.md) /
> 진행 커서·baseline = `aibrain/state/STATUS.md`.
> SSOT 경계: **완료 근거의 단일 SSOT = archive**. 여기의 `[x]`는 진행도 집계용 마커일 뿐 상세는 archive로 이관.
> "Phase N에서 고려" 발언 → 해당 §P에 즉시 추가. 완료=`[x]` → archive verbatim 이관.
> 마지막 분할: 2026-06-14 (PHASES 3분할, 대표님 지시).

---

## ⚙️ 모든 작업 공통 의무 — 검수·원칙 (2026-07-03 정정: 구 Codex 의무 절 무효)

> 구 "Codex 교차검수 의무"(2026-06-02)는 **폐기·무효**([[feedback-no-codex-20260628]]) — ⛔ `mcp__codex__*` 호출 금지.
- **검수 표준 = 자체 스택 단독**: `/deep-review`(다관점 find→refute) + 자체 narrow-verifier + pytest/ruff/import-smoke + 직접 grep/Read 대조. order-path·risk·kill_switch = 강도 최상. verdict에 `self-reviewed, no cross-model` 정직 표기. 상세 → `.claude/rules/internal_review.md`.
- **원칙 G = prior-first**(2026-07-02 재정의, [[feedback-kill-measure-first-20260702]]): 자료조사→이론값(출처 있는 prior)으로 즉시 채움→shadow 매매로 조정. 측정 선결 게이트 폐기. 실자본 게이트만 잔존.

---

## 🧭 R — 전략 아키텍처 재정립 (2026-07-03 구조설계 확정 — 현 메인 트랙)

> **문제(대표님 2026-07-03)**: "전략이 애매하게 정의되어 있다 — 발주와 연관지어야 하나, 전략 안에서 발주해야 하나, 전략을 없애야 하나." 기존 설계들(flow/13 S00/S0D/S01)은 비판적 참고만.
> **한 줄 답**: 전략을 없애지도, 발주를 전략에 넣지도 않는다. **전략 = 결정 정책(선언 + 순수함수), 발주 = 전략-불문 단일 실행 경로** — 지금 반쪽인 전략 선언을 완결시켜 모든 '결정 축'의 유일한 소유자로 만들고, 발주 엔진은 얇은 실행자로 정리한다.

### R-0. 진단 — 왜 지금 애매한가 (2026-07-03 실측, 전부 file:line 대조)

1. **StrategySpec은 반쪽 선언**: frozen dataclass 순수 파라미터(`engine/strategy/strategy_spec.py:33-71`), 실소비 필드는 manage/grade_risk_mult/stop_source 3개뿐이고 8전략 중 5개(S03s/S04/S06/S07/S08)는 신설 필드 전부 기본값 = 글로벌과 byte-identical. 진입/청산 로직은 전혀 소유하지 않음.
2. **진짜 전략 차별화는 playbook 키 분산 테이블 3개**: `engine/activation/watch/watcher.py:37 _PLAYBOOK_SPEC`(트리거 기하) · `engine/ranking/activation_policy.py:41 by_playbook`(확인 조건) · `engine/ranking/thesis_classifier.py:37 _SCENARIO_GEOMETRY`(스캐너 미러+드리프트가드). 미러 사유 주석("프로세스 경계로 watcher 스펙 직접 못 씀")은 **engine/ 통합 이관 이전의 유물** — 지금은 양쪽 다 engine/ 안이라 단일 소스가 합법(candidate_schema PLAYBOOK_ORDER가 이미 양쪽 import되는 동일 선례).
3. **정체성 키 이중화**: 측정(cohort) 축 = setup_archetype(=playbook; `engine/shared/contracts/trade_journal.py` EntrySnapshot에 strategy_id 필드 부재, live sink는 `trade_journal_sink.py:323-325` feature_snapshot dict에만 기입) vs 관리 정책 축 = strategy_id(`engine/position/position_manager.py:48-56`). **성과를 귀속하는 키와 정책을 조회하는 키가 다르다.**
4. **시나리오 이중 계산**: scenario_entry/stop/target은 스캐너가 산출하나 트레이더 진입 경로 소비 0(표시용; shadow legacy fallback 1곳뿐) — 트레이더는 `Watcher.evaluate`+`RiskSizer.size_long`으로 같은 기하를 독립 재계산.
5. **live-shadow 비대칭(좀비 사고의 잔존 패턴)**: shadow는 strategy_id=None 진입 거부(`shadow_lifecycle.py:641-653`, `f6d94cc`), live order_loop은 허용 + `_params_for` 조용한 글로벌 폴백 — 7/03 0순위 사고(만석 좀비)의 근본 원인 구조가 live에 남아 있음.
6. **범주 오류**: S00(사이징 기반)·S0D(동적 진입·청산 계획)는 전략이 아니라 **공통 능력(capability)**인데 전략 카탈로그 S## 슬롯을 점유 — "전략"이라는 말의 외연을 흐리는 주범.
7. **flow 문서 부패**: 13_strategies가 08(entry_matrix_policy)·09(wiring)·MULTI_SLEEVE(§7 순서표)의 "attended 뒤" 항목을 추월했는데 원문서 미갱신(stale) · 05_boundary_manifest/11/12 = 빈 폴더 · 구조 스톱이 6/19 skeleton(ScenarioObject)과 7/03 S0D에 이중 정의(ATR 역할이 주기준↔보조 floor로 상충).

### R-1. 핵심 결정 (3택 판정 + 기각 사유)

**채택 — 분리 유지 + 선언 완결**: 전략은 주문을 모르고(pure), 발주는 전략을 모른다(typed decision만 소비).
- **기각① 전략 내 발주**(backtrader류 Strategy→buy()): 발주·reconcile·부분체결 로직이 전략 수만큼 복제, kill_switch/세션게이트/15 하드블록의 단일 초크포인트 분산, shadow 미러 표면 N배. 현 shadow가 성립하는 원리 자체(결정=순수함수 공유, 체결만 시뮬)를 파괴.
- **기각② 전략 개념 제거**(발주 엔진=전략): 전략별 정책 차등이 발주 엔진 내 분기 스파게티화 — 이미 `order_loop.py:2646-2664`(eod 인라인 분기)로 새는 중. cohort 귀속·enabled 격리·전략 추가의 단위가 사라짐.

### R-2. 목표 아키텍처 — 3계층 계약 + 불변식 5

```
L1 전략 계층 (WHAT/WHEN/HOW-MUCH) — 선언(StrategySpec 완결) + 순수 결정함수
   선별 엔진셋·트리거 기하·확인·무효화·TradePlan(사다리/구조스톱/목표/동적수정)·관리·사이징·컨텍스트·enabled·측정키
L2 포트폴리오 계층 (WHETHER) — 전략-불문 전역 불변식
   RiskEngine 15 하드블록·Allocator·daily-loss/DD/gross — 어떤 전략도 override 불가
L3 실행 계층 (HOW) — 단일 발주 경로(impure)
   order_loop 4-phase(제출·reconcile·부분체결) / ShadowBook(반사실 체결) — typed decision만 소비
```

불변식(신설 확정): **①전략은 주문을 모른다**(L1 전부 pure·I/O 없음) **②실행은 전략을 모른다**(strategy_id는 opaque 라벨 운반, 정책은 L1 함수 호출로만) **③리스크 한도는 전략 위**(L2 strategy-blind 유지·명문화) **④정체성 키는 strategy_id 하나**(진입→관리→청산→저널→cohort 전 구간; playbook은 스펙 내부 필드로 강등) **⑤같은 기하 계산은 한 곳**(engine/strategy 단일 소스에서 스캐너·워처 양쪽 파생 — 미러+드리프트가드 은퇴).

### R-3. 페이즈 (각 페이즈 = 한 세션 단위·기존 코드 수정 우선·전 커밋 pytest green)

- [x] **R0 — 문서 정지작업 ✅ 2026-07-03** (코드 0): flow/13 00_OVERVIEW를 이 계약으로 갱신(S00/S0D→capability 재분류·전략 정의=L1 완결 선언), stale supersede 마킹(08 entry_matrix_policy·09 wiring 추월분·MULTI_SLEEVE §7·6/19 skeleton 구조스톱 절), 빈 폴더 처리(05_boundary_manifest 삭제→05_boundary_write_manifest 단일화·11/12=실SSOT 포인터 1장 or 삭제). 검증: 잔여참조 grep 0.
- [x] **R1 — 정체성 통일 ✅ 2026-07-03** (스펙 `flow/13_strategies/plan/01_r1_identity.md`·v3-safety PROVISIONAL-PASS·S3 2건 즉시 반영·pytest 4755) (저널·측정 — R2보다 선행: 축을 먼저 바로잡아야 shadow 수집 데이터가 재설계 후에도 유효): EntrySnapshot에 strategy_id 1급 필드+live sink 채움(additive·구 레코드 honest-skip 하위호환), cohort 그룹핑에 strategy_id 축 추가(setup_archetype 병행 유지), **live order_loop에 strategy_id=None 진입 거부 미러**(shadow `f6d94cc` 게이트와 동형 — 알려진 S3 divergence 해소). 게이트: order-path 접촉 → safety-auditor+deep-review 최상. 검증: pytest+jsonl 하위호환 테스트.
- [x] **R2 — 선언 완결·분산 테이블 흡수 ✅ 2026-07-03** (스펙 `flow/13_strategies/plan/02_r2_absorption.md`·값 동등 기계증명·v3-safety PROVISIONAL-PASS·S3 2건 즉시 반영·pytest 4759): StrategySpec에 트리거 기하·확인 토큰·무효화 토큰 필드 신설 → `_PLAYBOOK_SPEC`·`by_playbook`·`_SCENARIO_GEOMETRY` 3테이블을 스펙 파생 단일 소스로 교체(값은 기존 그대로 이식=행동 byte-identical, 드리프트가드 테스트→파생 일치 증명으로 전환). 신규 전략 추가 = 레지스트리 1곳+firewall pin 동커밋으로 수렴. 게이트: 파생 테이블==기존 테이블 EQUAL 테스트 선행 후 치환.
- [x] **R3 — TradePlan 단일화 ✅ 2026-07-03** (S1 기하 L1 이동+36케이스 parity·S2 D3 사다리+앞당김[IMPL_SPEC 단계3·분기표 8/8·property 3종]·S3 검수 FAIL→수정 4건→재검 PASS·pytest 4864): v3-safety 적발·반영 = 만석 게이트(S1 실행재현)·**fill-through 의미론**(PLAN_INVALIDATED가 체결 선점=gap-through 손실 삭제 낙관편향 → 체결 선행으로 정정+IMPL_SPEC reap ③ note)·plan force-poll·docstring. 스펙 `flow/13_strategies/plan/03_r3_tradeplan.md`.
  - [x] **R3-f1 — plans↔manage 배선 순서 잔여 ✅ 2026-07-03 (R4-a에서 권장안(a) 집행·배선 테스트 3종)**(재검 잔여 S2·bounded): leg1 체결 후 한 틱 full gap-through(leg2→plan_stop 밴드 0.4ATR 한 폴 관통) 시 `_run_shadow_step`이 manage 먼저 → 포지션 stop-out·plan reap → leg2 fill-through 미도달(leg2 몫 ~12% 손실 과소). 권장안=(a) plans 틱을 manage 앞으로(live 순서: resting limit 체결→스톱) — 단 manage-before-entry 규약과의 상호작용 검토 필수 + 배선 순서 기준 통합 테스트(현 행4 테스트는 consider_plan→manage 순 직접 호출이라 실배선 역순 미커버). R4에서 처리.
- [x] **R4 — 실행 얇게 ✅ 2026-07-03** (R4-a + R4-b·검수 PASS·pytest 4876 — R4-b = MTM 회계 정합[daily/DD/gross/eq_now 시가평가+peak MTM HWM]·low_liquidity 3경로 미러·anticipatory 차이는 점화 체크리스트 문서화): order_loop 인라인 전략 분기(eod 등)를 L1 함수 위임으로 치환 + shadow 충실도 비대칭 5건(daily-loss realized-only·nominal equity·gross cost-basis·anticipatory streak·low_liquidity)과 정합. 게이트: order-path 최상 검수·기본값 byte-identical. **R4-a ✅** = eod_flatten_enabled L1 위임(byte-identical·EOD 26테스트 무수정)+R4-orphan evict 이벤트화(EVICTED_NO_STRATEGY·alpha-excluded — 검수 S2[복원 도중 accrue 소실·부분 persist] 적발→수집-후처리 이연 수정→재현 실증 PASS)+R3-f1 plans-before-manage 재배선(배선 순서 통합 테스트 3종). 스펙+R4-b 확정 계약 = `flow/13_strategies/plan/04_r4_thin_execution.md`.
  - [x] **R4-orphan — evict = 강제 청산 이벤트화 ✅ 2026-07-03 (R4-a에 포함)** (대시보드 빈칸 진단에서 등재): `_restore` evict 경로([shadow_lifecycle.py](../trade/infra/runtime/shadow_lifecycle.py)·`shadow_book_restore_evict_no_strategy`)가 좀비 leg 을 book 에서만 제거하고 **TRADE_CLOSED 를 emit 하지 않아**, trade_events 에 ENTRY 만 남은 orphan 이 `build_closed_trades` 에서 영구 `status=OPEN` 으로 집계된다. 증상=대시보드 "반사실 오픈 포지션" 5행(041830·214450·121440·032580·037710)이 현재가·미실현손익·미실현R·수익률% 전부 `—`(목록=trade_events OPEN, 현재가=shadow_book.json `last_seen_price` 조인인데 evict 로 book 부재 → [shadow_perf_reader.py](../dashboard/shadow_perf_reader.py) `priced=False`). 결정: evict 도 L3 실행 계층의 **강제 청산 한 종류**로 보고 `flatten` 계열처럼 `EXIT_SIGNAL+exit FILL+TRADE_CLOSED`([shadow_lifecycle.py](../trade/infra/runtime/shadow_lifecycle.py) 패턴) 를 typed 사유(예: `EVICTED_NO_STRATEGY`)로 emit → orphan 이 오픈 목록에서 빠지고 감사 추적도 이벤트로 남는다. **주의**: 이 사유는 cohort net-R 통계에서 **alpha-excluded** 로 분류(전략 부재 leg 의 손익이 성과 지표를 오염시키지 않게 — R1 sink governor 매핑과 정합). 게이트: shadow 전용·order_loop 무접촉·evict 로그 1:1 대응 테스트.
    - [x] **R4-orphan-legacy — 표시측 방어 + backfill 생략 결정 ✅ 2026-07-03**: R4-orphan 수정 *이전*(07.03 01:12 옛 코드)에 이미 evict 된 5건은 book 에서 사라져 전방 수정이 소급 못 함(재시작해도 evict 대상 아님·재현 실증). 대시보드가 여전히 5 빈칸 → **읽기측 defense-in-depth**: [shadow_perf_reader.py](../dashboard/shadow_perf_reader.py) `state()` 가 `_live_positions()` 의 book_loaded 를 받아 **book(live)에 없는 open_trade 를 오픈 목록·entries 에서 제외**(book 로드됐을 때만·부재/손상 시 fail-soft 미적용). 모든 orphan 클래스(evict·crash-before-persist) 커버. 테스트 2(orphan 제외/book 부재 fail-soft)·pytest 4878·라이브 `/api/shadow_perf` 실검증(open 8→3). **backfill(5건 소급 TRADE_CLOSED emit) 생략 결정(대표님 승인)**: ①EVICTED_NO_STRATEGY=alpha-excluded → cohort net-R 영향 0 ②evict 시 Position 전체 상태 폐기(ENTRY_SNAPSHOT+FILL 만 잔존) → 충실 재구성 불가(날조 위험·원칙 A) ③evict WARNING 로그로 감사추적 존재. 표시 필터가 목표(깔끔한 대시보드)를 충족하고 미래 orphan 도 항구 차단(R1 None-거부 게이트로 신규 None-좀비 진입 0 + 표시 필터). order_loop·shadow_book·저널 무접촉.
- [x] **R5 — flow 폴더 재편(마감) ✅ 2026-07-03**: flow/00_OVERVIEW 현행화 — 지도에 13 전략축(L1)+3계층 배너·stage 표 13행 추가·검수단 §4.2 자체 스택 현행화(구 Codex 절 정정·deep-review 규모 정책 반영)·§6 규약(13 3단 구조·05 단일화·11/12 포인터·크로스컷 4문서 지위·충돌 시 R-트랙 우선). 검증: 폴더 실체(00~13·05 단일) == 지도 ✓·사문 참조 grep clean ✓. 신규 모듈 module_map 등재(strategy_spec·trade_plan).

**경계(전 페이즈 공통)**: kill_switch·RiskEngine 하드블록 의미 변경 금지(불변식③) · KIS/ENABLE_TRADING 방화벽 무접촉 · shared/candidates 계약 변경은 additive만 · 기존 S00/S0D/S01 구현물은 보존·재정렬 대상(재작성 아님). 각 페이즈 구현 스펙은 착수 시 `flow/13_strategies/plan/`에 작성(이 절 = 작업 계약 SSOT).

---

## 🚀 실행 페이즈 P1–P9 (2026-06-12 재편)

> **사용법**: 새 세션에서 `P3 진행해` → 아래 해당 블록이 그대로 작업 계약(목표/작업/게이트/검증 포함). 한 세션 = 한 페이즈(또는 한 페이즈의 명시 슬라이스).
> **순서 논리**: P1·P2·P3 = 게이트 없음·즉시(병렬 가능, 서로 독립) → P4 = 라이브 게이트 → P5~P8 = P4/데이터 게이트 의존. **P2가 P4보다 앞인 이유 = order_loop launchd가 이미 평일 자동 가동 중**(2026-06-12 plist 실측)이라 과부하 위험이 현재진행형.


### P1 — 운영 생존성: 알림·헬스·가시성 (게이트 없음, 최우선)

> 근거: 2026-06-12 감사 — CRITICAL(kill-switch·daily-loss·naked·equity-stale)이 **대시보드에만** 표시되고 텔레그램 발화는 `notify_load_report` 1곳뿐(`v3_trader/telegram/alerts.py:117`). 화면을 안 보면 사고를 모른다. order_loop이 이미 매일 자동 가동되므로 **점화 전 필수에서 "지금 필수"로 격상**.

- [x] **P1-1 ✅ `7ef91da`** `make_alert_sink` — CRITICAL(kill-switch·daily-loss/drawdown·naked·equity-stale·submit 실패·HALT) → durable alerts.jsonl + **BackgroundNotifier 비차단 텔레그램 fan-out**(데몬 스레드, 보호 SELL 지연 금지=Codex CRITICAL 반영·flush 종료예산·토큰 비로깅). observe/order 양쪽 main 배선. (구 B-2-2/B-2-3 흡수)
- [x] **P1-2 ✅ `7ef91da`** heartbeat — `heartbeat.py`(매 틱 `heartbeat_<loop>.json` atomic, 정상 종료만 stopped=crash는 stale로 경보) + `heartbeat_check.py`(외부 체커, running인데 >180s stale→텔레그램 1회/에피소드). 체커 plist **owner 설치·kickstart 완료**(STATUS 2026-06-12). **텔레그램 ✅ 완전 확인(2026-06-13)**: `trader.paper.env` TELEGRAM_BOT_TOKEN/CHAT_ID 실값(non-placeholder)·`notifier.enabled=True`·**실발화 end-to-end 성공**(`TelegramNotifier.send` 실경로, Telegram API **status 200**). CRITICAL 알림 폰 도달 확정. 구 6/12 "DISABLED" 로그는 stale였음. **닫힌 항목.**
- [x] **P1-3 ✅ `7ef91da`** 전이 푸시 — managed-set/상태 변화시만 notify_transition(calm=조용). 발화 정책 기본=(a)전이; digest/ARMED-임박은 대표님 추후 조정 가능.
- [x] **P1-4 ✅ `5b5f14f`** 대시보드 — ⓐ페이퍼 누적 PnL 곡선(shadow_reader 페어링 시계열 렌더) ⓑ봇 발전 패널(`improvement_reader.py`: promotion 기록=DSR/PBO 통과 증거 표시).
- [x] **P1-5 ✅ `7ef91da`** AC-7 — reloader `load_failed` 플래그 → `_empty_watchlist_note` "고장 의심" 분기 + alert 라우팅(빈-스캔 vs reload-결함 구분).
- [~] B-2-4 = P1-2에 흡수 완료. B-2-5 브리핑 채널 연동 = P8-1 선행 후.
- [x] **P1-6 ✅ 완료(`95a3796`, 2026-06-13)** observe 가용성 — 잔고 read의 일시 네트워크 ConnectError(transport 2-retry 초과→KisApiError)가 read-only observe를 fail-loud 종료시켜 그날 데이터 손실(6/12 2회 실측)하던 갭. **채택=ⓒ-done-right(per-pass transient 내성+에스컬레이션)**: `run_observe_loop`이 observe_once를 (KisApiError·KisAuthError·BalanceParseError) 3종만 잡아 그 패스 skip+재시도(observe는 주문0이라 보호청산 누락 없음=안전), 지속(≥3 연속)만 Telegram 에스컬레이션(AC-7 동형), 프로그래밍 버그는 전파→크래시→heartbeat 경보(코드결함 fail-loud 유지)+ENTRY heartbeat로 first-pass 크래시 사각 폐쇄(Codex LOW). 검증=Codex /codex-safety safety-neutral(order_loop 무변경 확인)·+5 테스트. **잔여 옵션(미채택, 불요)**: ⓐlaunchd KeepAlive·ⓑsupervisor 래퍼=ⓒ로 충분(transient 자가치유+버그는 여전히 표면화).
- 검증 완료: 3,163+ passed·ruff clean·deep-review+Codex(커밋 메시지 참조). **잔여 owner 액션**: heartbeat plist 설치 + 텔레그램 실발화 1회 육안 확인(실 토큰 환경).

### P2 — KIS API 과부하 방지 (게이트 없음, **현재 위험 활성**)

> 근거(2026-06-12 워크플로우 실측): ①order_tick이 **후보 전 심볼을 매 틱 무예산 폴**(`order_loop.py:2201-2210`) × SCAN_TOP_N 60 × with_depth=True 2콜/심볼(`order_loop.py:287`) ≈ **121콜/5s 틱**(이론 ~1,450콜/분) — observe만 AC-4 예산(8콜/틱)을 받았고 order_loop 미적용. ②observe(2s)+order(5s)+intraday 스캔 burst(14:45 ~320콜)가 **단일 paper 앱키 한도 공유**(discord.env=trader.paper.env 동일 키, 워크플로우 지문 실측) — 코드 자체 가정 한도 ~5콜/s(`observe_scheduler.py:150` 주석) 명백 초과 구조. ③클라이언트측 콜/초 리미터 **부재**(grep 0건, `rate_limiter.py` 파일 미존재 — archive:713에 '계획'으로만). ④order_loop launchd **설치·평일 09:00 자동가동 확인**(plutil 실측, --interval 5 --enable-live-indicators) → 위험이 매일 실제 발생 중.

- [✗] **P2-1 [불가·조사완료 2026-06-12 → P2-2로 흡수]** order_loop 후보 스냅샷 depth 정책 — **단순 "후보 depth 제거"는 진입 경로를 통째로 죽임**(실코드 확정): ⓐ`spread_ok`가 bid/ask 없으면 `ConditionOutcome.NA`(conditions.py:172-173), ActivationEngine이 NA를 not-PASS로 처리(activation_engine.py:17,76-81) → spread_ok는 universal baseline 필수라 **모든 후보 활성화 차단** ⓑ`_spread_pct`(order_loop.py:1216)가 bid/ask 없으면 `_MISSING_SPREAD_PCT`→**RiskEngine hard-block**. 2-pass(제출 직전 depth 재취득)도 활성화 NA가 would_trigger 前이라 복잡·이득 작음. → **콜 절감은 P2-2가 정답**(폴 후보 수 축소, 각 폴은 full depth 유지=spread 안전 무손상).
- [x] **P2-2 ✅ 완료 2026-06-12 (격리 worktree `p2-2-poll-budget` branch `c229284` → main merge `c386510`)** order_loop 후보 폴 예산 — `ObserveScheduler`(순수, AC-4 동형) 주입. order_tick이 candidate만 `select_due(held=())` 예산화, **mandatory_watch(managed/held/open_buys)는 예산 밖 무조건 폴**(보호 폴 무손상). 필수 5건 전부 충족: ①mandatory union(예산밖) ②never-polled NEW 버킷 분리+reserve로 HOT-포화 첫폴 starve 차단 ③만료 prefilter(dedup-winner first-row) ④스냅샷단위 `ORDER_CANDIDATE_SNAPSHOTS_PER_TICK`=12≈24콜 ⑤fetch실패 `record(fetch_ok=False)` backoff. `scheduler=None`=기존 uniform(back-compat). **검증=Codex /codex-safety(모델-독립 gold, 3라운드)+deep-review 23-agent(맥락-독립) 이중 적대감사 → 실결함 다수 독립 적발·근본수정**: select_due budget초과(2-reserve 음수 hot_take→Python 음수슬라이스 over-select, 2-pass remaining 할당)·max_runtime `tick_mono` 오판정(fresh mono 복원)·expired symbol-level over-block(first-row)·`SchedulerParams.__post_init__` 검증부재(fail-closed)·select_due dedup. **Codex 최종=order-path CRITICAL/MAJOR 0**. 3137 passed·ruff clean·+16 테스트·merge-tree 충돌0(TP1 `d07c4b0`와 disjoint). 잔여=NIT/by-design(budget=1 HOT-starvation=의도된 anti-starvation·managed force-poll / unpolled 관측축소=P2-7). 상세=memory `project-p2-2-poll-budget-20260612`.
- [x] **P2-3 ✅ `ed6d2e2`** 공유 토큰 디스크캐시 — `token_cache_path()` 헬퍼(`kis_token.<env>.<fingerprint>.json`, atomic 0600, **fingerprint-keyed**=cross-credential thrash 차단), live_boot·kis_quote_feed 배선. auth 견고성(손상→miss·persist 실패→in-memory 토큰).
- [x] **P2-4 ✅ `ed6d2e2`** transport 리미터 — `KisRateLimiter`: reactive 쿨다운(EGW00201→프로세스 전역 브레이크, **상시 ON**) + proactive 캡(env `KIS_CALLS_PER_SEC`, **기본 OFF**·0.5/s 미만 disable=보호read freeze 방어). ⚠️대표님 보고: 기본 ~4 캡은 121콜/틱서 틱 마비 → 콜 절감(P2-2) 후 켜기. EGW00133은 토큰발급 코드라 data-path set서 제거(`4f06db1`).
- [x] **P2-5 ✅ 완료(`f8833a2`, 재설계 반영)** — R1 status **종일 캐시는 안전상 기각 유지**(거래정지=장중 가변, stale 캐시가 정지종목 통과=CRITICAL급 — docstring 명문화). 채택분 구현: **soft-신호 provider(fundamentals/credit/status) quote client/limiter 공유** — 빌더 3종에 client 주입 파라미터(OBI/거래원 동형), execute_live_scan은 INTRADAY=auth-probed 분봉 client 재사용·daily=1회 soft 조립, 측정 스캔 동형. P2-4 "프로세스당 1 스로틀" 단편화 해소. standalone soft-None 하위호환. 신규 테스트 2.
- [x] **P2-6 ✅ 완료(`d4c4b6a`, quote-split Option A — 대표님 승인 구현)** — `KIS_QUOTE_*` 네임스페이스의 **계좌 없는 2번째 앱키**(보통 남는 실계좌 prod 키)로 observe/order의 **시세 폴**(스냅샷·KOSPI 지수·indicator 일봉)을 분리, 잔고/주문/reconcile은 주(paper) 키 불변. `from_trader_quote_settings`(opt-in·절반설정 fail-closed·계좌변수 주입 부팅거부=구조 방화벽)+`build_quote_stack`(자체 토큰캐시·자체 limiter `KIS_QUOTE_CALLS_PER_SEC`)+`AuthFailSoftQuoteClient`(Codex CRITICAL 수정: 장중 quote 인증사망→KisApiError 강등→스냅샷 None+stale-protection=안전 강등, crash-storm 차단)+main 폴백(probe 실패=단일키+CRITICAL alert). security.md 명시 예외·env example. **검증=Codex /codex-safety 2라운드(잔존 CRITICAL/MAJOR 0)+테스트 22**. **owner 액션: 실거래 앱키를 trader.paper.env에 KIS_QUOTE_* 4키로 주입**(example 참조)·미주입=현행 단일키 그대로. 잔여(정직): observe+order가 같은 quote 키=limiter 프로세스-로컬→env 분할치(예 각 8/s)로 운영, cross-process budget=선재 한계.
- [x] **P2-7 ✅ 완료 2026-06-12 (격리 worktree `p2-7-call-counter` `c273caf` → main merge `e18a035`)** 콜 카운터 — `KisRateLimiter.calls_in_window()` primitive(`ed6d2e2`)를 관측 표면 배선: OrderTickReport/ObserveReport에 `kis_calls_in_window`(직전 60s, `runtime.rate_limiter` null-safe 소싱·redacted 노출) + SystemStatus `kis_calls_per_min`(defaulted, to_dict/from_dict) + 대시보드 상태바 'KIS콜/분(관찰)'. **per-process 정직**(observe/order 별도 limiter→각자 자기콜만, appkey 총합 아님=P2-6). 검증=Codex /codex-review(CRITICAL/MAJOR 0, MINOR[라벨 오해]→'(관찰)' 명시). 3141 passed·+3 테스트.
- 검증: pytest + 장중 1세션 launchd 로그에서 EGW00201 발생 0 확인 + 틱 소요시간 비교(전/후).

### P3 — 하드코딩 청산·env 배선 (게이트 없음, 원칙 D)

> 근거(2026-06-12 하드코딩 28건 전수감사): env 실배선 6개뿐(MAX_POSITIONS·MAX_GROSS_EXPOSURE_PCT·SCAN_TOP_N·INTRADAY_FETCH_TOP_N·RS_RATING_TOP_N·OBSERVE_CALLS_PER_TICK·REGIME_SOFT_PAPER). **docstring이 env 노출을 주장하나 미구현인 dataclass 6종** = 문서-코드 거짓말(원칙 A급).
> ⚠️ **env 배선 ≠ 값 변경.** 기본값은 전부 유지 — 값 튜닝은 측정/대표님 결정(원칙 G). 이 페이즈는 "조정 가능하게 만들기+문서 정직화"만.

- [x] **P3-1 ✅ `b7e4205`** dataclass 6종 env 배선(Manage/Sizing/Decider/StaleProtection/Activation/RiskParams 전체) + `__post_init__` 범위검증(잘못된 env=boot fail-loud) + **alert 미러 desync 해소**(루프 alert가 `rt.risk_engine.params`를 LIVE로 읽음=차단↔경보 단일소스, order_loop.py:192 주석·:2585 실배선 검수 확인).
- [x] **P3-2 ✅ `b7e4205`** `ACTIVATION_KOSPI_TREND_MIN_20D_RETURN_PCT` env — observe(:392)·order(:3462) 동일 헬퍼로 배선(검수 확인). 기본 1.0% 불변(값 변경은 측정/대표님 결정).
- [x] **P3-3 ✅ `b7e4205`** `SCOUT_RVOL_MIN`/`SCOUT_SCORE_MIN` env(scan_runner:983-984, production·on-demand 공유).
- [x] **P3-4 ✅ `b7e4205`** universe 하한 4종 env(`_load_universe_params`) + 측정 300억 단일소스 수렴.
- [x] **P3-5 ✅ `b7e4205`+P2-6 보강** env example 전수 문서화(RiskEngine/sizing/TP/stale/activation 임계 + KIS_QUOTE_*·KIS_CALLS_PER_SEC + A1 세율 0.20 정정[0.18 stale 잔재]).
- 검증 완료: test_p3_env_wiring 203줄 라운드트립 + 기본값 불변(동작 회귀 0) + 3,164 passed·ruff clean. ⚠️owner 확인 권장: 실 env 파일의 `PAPER_TAX_RATE_PCT`가 0.18이면 0.20으로(2026 법정세율, cost_model과 정합).

### P4 — 라이브 점화 + 주문 회수 L3 (= STAGE 1, 구 §게이트 0) [게이트: attended + 장중 probe (하락장 무관)]

> ⚠️ **"상승장" 게이트 오류 정정(2026-06-12)**: paper 점화는 **상승장을 요구하지 않는다**. `REGIME_SOFT_PAPER=true`(paper 전용, plist env에 이미 설정)가 하락장에서 `kospi_trend_ok`를 non-blocking으로 만들어 진입이 발화되고 `soft_unmet`에 "하락장 미충족"으로만 기록된다(observe_loop.py:369·791, order_loop도 적용). 이게 P5 "하락장=기회"의 작동 메커니즘. 따라서 점화 게이트 = **장중(라이브 시세) + attended + kill-switch + 점화 preflight 완료**뿐 — regime은 무관.
> 선행 권고 충족(2026-06-12): P1(CRITICAL 푸시·heartbeat)·P2(폴 예산+quote-split) 완료 — 점화 전 잔여 owner 액션 = 텔레그램 실발화 1회 확인(자격 실값 주입은 ✅ 2026-06-13 확인·enabled=True)·KIS_QUOTE_* 키 주입(선택).

> **잔여 = 월요일(6/15) 통합 attended 세션 1개로 수렴(2026-06-13)**: B-1-3 양성경로 + L3 probe 2종 + B-1-1 + B-3-2를 한 세션에 — 플랜/절차 = `docs/shakeout_runbook.md` §월요일 통합 세션. 비-게이트 항목(preflight ⓐⓑⓒ·B-1-4·B-1-6①②·B-3-3·boot-storm auth)은 전부 완료.

- [ ] **B-1-1** inquire-daily paper 응답 필드 라이브 잔여 probe (원칙 A) → 월요일 세션
- [ ] **B-1-3** 통제 셰이크아웃 **양성경로** — attended·소액·`--enable-live-indicators`·`--max-ticks`로 **주문→체결→C3 합성스톱→build 실증**. 하락장도 가능(REGIME_SOFT_PAPER → kospi_trend_ok non-blocking). runbook=`docs/shakeout_runbook.md`. (음성경로 PASS 2026-06-09) → 월요일 세션. ⚠️수동 점화 전 launchd order 잡(09:00 자동기동)과 동시 가동 금지(runbook §플랜)
- [x] **B-1-4** launchd plist(order_loop) — ✅ **설치·평일 09:00 자동가동 확인(2026-06-12 plutil 실측**, --interval 5·--enable-live-indicators·--max-runtime-sec 23400·RunAtLoad false). **무인 BUY 가드 ✅ 완료(2026-06-13, 만료형 trading-arm opt-in 기본 OFF)**: `v3_trader/risk/trading_arm.py`(read_trading_arm=FAIL-CLOSED·write·arm_for_minutes, kill-switch 패턴 역게이트) + `REQUIRE_TRADING_ARM` env + `--arm-minutes N`(부팅 1회 무장, MAX_ARM_MINUTES=720 클램프). 켜면 신규 진입이 신선한 arm 요구 → attended 세션 1회 무장→만료→다음날 무인 실행(플래그 미전달)은 매수 0(ENABLE_TRADING 방치해도 구조적 차단). order_tick `skip_submit |= trading_disarmed`(평가는 하되 제출 0, 청산/kill/관리 무관)·OrderTickReport.trading_disarmed·매 틱 재read(만료 즉시 disarm). **검증=Codex /codex-safety 4라운드 + deep-review 30-agent**: 실결함 적발·근본수정 — fail-closed 크래시 갭 3종(비-UTF-8 UnicodeDecodeError·3.11 int-digit ValueError·astimezone OverflowError→broad except로 매 틱 보호경로 크래시 차단)·**MAJOR `--arm-minutes` 상한 없음**(fat-finger 다일 arm=방어 자체 footgun→720 클램프)·arm write 실패 graceful(disarmed 진행)·relative cwd 경고. 3196 passed·+34 테스트. **⚠️ owner 액션(미적용=방어 OFF)**: ①`env/trader.paper.env`에 `REQUIRE_TRADING_ARM=true` 추가(example 참조) ②attended 점화 시 `--arm-minutes 480` 사용 ③**현재 deployed env에 `ENABLE_TRADING=true` 적발(Codex)** — 의도 아니면 false로. kill_switch.py 동일 except 갭=별도 task 등록(선재).
- [ ] **L3 probe 2종**(장중): ①KIS 지정가 세션수명(마감 자동소멸 vs carryover) ②paper 미체결주문 가시성 → 실측 후:
- [ ] **L3 본구현**: `_reap_stale_limits` reaper(논제 무효화·timeout 시 resting LIMIT cancel)·CRITICAL-2 부분체결 cancel 레이스·CRITICAL-3 reconcile confirm_cancel·reap cooldown. **kill-switch 완전성의 잔여 구멍**(현재 kill 후에도 resting LIMIT 체결 가능, `order_loop.py:2511-2533` 경보만) + **P6 분할진입의 선결**.
- [x] **점화 preflight**(RG-M2 잔여 ⓐⓑⓒ 완료): **ⓒ ✅ 완료(2026-06-12)** = equity-stale(라이브 소싱 실패 + 양수 fallback) 시 신규 진입 **EQUITY_SOURCE_STALE 하드블록**(이전 alert-only 갭 해소, 보유 관리/청산 불변·daily-loss/drawdown 동일 정책). 같은 조건이 HWM 전진/DD도 inert화(Codex MAJOR: stale 양수가 durable peak 오염→복구 후 거짓 DD 차단 지속 차단). OrderTickReport에 노출. 검증=Codex /codex-safety GO + deep-review 27-agent(전건 MINOR/NIT). 3171 passed. **ⓐ ✅·ⓑ ✅ 완료(2026-06-13, alert-only 부팅 통지·트레이딩 동작 무변경)**: ⓐ=`--account-equity` help 명확화 + 양수 inject 시 부팅 1회 경고(테스트용·live 성공 시 덮어쓰임·실패 시 ⓒ가 PAUSE → 라이브 점화엔 0 권장, launchd plist는 이미 미전달=0). ⓑ=부팅 시 legacy(pre-RG-M2) open-BUY 인텐트(commit_price=None) 1회 표면화(gross notional이 stop FLOOR로 under-count→그 종목분 cap 헐거움). 정상 재시작은 안 지움=fill 재입양/수동 reconcile로만 해소(Codex LOW 문구 정정). 검증=Codex /codex-safety GO·+2 테스트·3173 passed. **잔여 residual(정직)**: resting-LIMIT(L1/L2)이 stale 直前 이미 제출됐으면 체결→build는 stale 게이트가 안 막음(kill-switch resting-BUY와 동류 선재 잔여, L3가 공통 fix·C8 alert가 수동 cancel 경로).
- [~] **B-1-5** sidecar 영속 = prod 단계 연기(P9). **B-1-6 ✅ 완료(2026-06-13)**: **① 거래일 캘린더 근본수정(`4e8f858`)** = KIS 휴장일 API(CTCA0903R) 기반 `common/kis/holiday_calendar.py`(KrTradingCalendar, 모든 답 bool|None=모름이면 기존 동작 fallback·날조 금지). probe 실측(`scripts/probe_kis_holiday.py`): prod quote 키(P2-6)에서만 작동(paper=EGW02006)·개장 권위 필드=**opnd_yn**(tr_day_yn은 주말에도 Y=실측 함정). 배선=⑴KospiRegimeFeed stale 판정 거래일-인지(놓친 개장일>1=stale — dead-feed가 11일 침묵 통과하던 갭 폐쇄, 캘린더 None=11일 근사 fallback) ⑵order_loop 휴장일 session_open 차단(진입만·캘린더-확정 False만·**배치=보호청산 섹션 F 뒤**=Codex HIGH 수정·OrderTickReport.holiday_closed 관측). 검증=Codex /codex-safety 2라운드 GO(HIGH/MEDIUM/LOW×2 전건 수정)·+20 테스트·3242 passed. **② rvol_confirm 정책 = SCAN-7이 이미 해소 확정**(activation_policy.py가 archetype별 baseline 집행: momentum/ORB/breakout=rvol_confirm 요구·mean-reversion=의도적 제외[Codex 설계검수] — 06-03 우려였던 "패턴 미검출 후보 무게이트 진입"이 정확히 이 정책이 닫은 갭, 실코드 증거로 종결).
- [ ] **B-3-2** 라이브 루프 → dashboard_state 실데이터 검증(점화 중 관찰) → 월요일 세션. **B-3-3 ✅ 완료(2026-06-13)**: 운영 주기(cadence) 맵 = `docs/shakeout_runbook.md` §7(observe 2s 적응형/order 5s 예산폴/스캔 5종 launchd/토큰 single-flight/캘린더 1회 — 전부 실측 기준).
- 검증: `/codex-safety` + `/codex-redteam` 필수(라이브 점화 전), attended + kill-switch 대기.

### P5 — 레짐 3-state + 하락장 우량주 트랙 (대표님 비전 핵심: "하락장=기회")

> 대표님 지침(2026-06-12): 좋은 주식 선별 → 하락장에 지지선 근처 매수 시나리오 → 며칠~몇 주 스윙. 전날 하락이 다음날 하락을 보장하지 않는다 → 이진 게이트(현 price>MA20 ∧ 20d>1%)를 3-state+히스테리시스로.
> **현황(2026-06-12 실측)**: 부품 대부분 존재 — S1 추세 3-state(`trend_state.py`)·S3 지지 confluence(`level_confluence.py`)·S4 반전확정(`reversal_confirmation.py`)·S7a VALUE_PULLBACK cohort(`quality_reversal_cohort.py`)·W-시리즈 thesis·L1/L2 resting-LIMIT 전부 구현(trade-inert). **활성화만 측정 게이트.** ✅ **regime 전역 게이트 3겹 전부 해소(P5-2, `b1bbb73`)**: activation_policy.universal + `_regime_engine` vote-only + SWING_TREND corroborator — kospi_trend_ok가 진입 차단 경로에서 완전 제거(이제 P5-1 코호트 측정축으로만 흐름). 안전·쓰레기 hard block은 불변.

- [x] **P5-1 라벨 코어 ✅ 완료(2026-06-13, measure-first·trade-inert)** RG-M3 → **KOSPI 3-state(BULL/SIDEWAYS/BEAR) + dwell 히스테리시스**. 순수 분류기(`kospi_regime.py`: `KospiRegimeState`·`KospiRegimeStateParams`[검증]·`classify_kospi_state`·`_raw_state`·`_most_recent_dwell_run`) — 밴드(BULL=price>ma20∧20d>1.0[=kospi_trend_min 정합], BEAR=price<ma20 strict∧<-1.0, price==ma20 포함 dead-zone=SIDEWAYS) + dwell 히스테리시스(고정 lookback 내 최근 dwell-run = 확정 state). **look-ahead-safe**(각 일자 raw=closes[:end] 인과·feed b.date<td로 오늘partial/미래봉 제외)·**순수·honest-None**(run 없으면=진동 indeterminate). feed가 동일 close 윈도우서 classify→`KospiRegime.state` 부착(state window=ma_window 강제·classify 예외 가드). 리포트 노출(ObserveReport·OrderTickReport `kospi_regime_state`). **행동 무변경 계약**: kospi_trend_ok 이진 게이트·family_scores·activation 무접촉(signals_assembler state 미전달, 관측만). 검증=**Codex /codex-quant 3R + deep-review 29-agent**: 실결함 다수 적발·근본수정 — ①전방 fold-from-seed가 진동 시 oldest-day seed 영속→payload 길이 의존(production params 재현)→**고정 lookback 내 최근 run 후방탐색으로 교체=결정론** ②대칭 dead-zone(price==ma20) ③params 검증 ④state/numbers window 분기 강제 ⑤b.date<td 미래봉 제외 ⑥classify 예외 가드. +40 테스트. **잔여(후속, 게이트 동일)**: **P5-1b** scanner-side provenance 스탬프(forward-edge 측정축 — KOSPI index scanner fetch=새 경로) · conditions.py(state별 임계)·specialist_runner·activation_policy(archetype→허용 state)·observe REGIME_SOFT 동기 = 전부 행동변경 — **prior-first로 진행 가능**(이론 prior→shadow 조정, 2026-07-02).
- [x] **P5-2 ✅ 완료(2026-06-13, `b1bbb73`)** regime 전역 게이트 **3겹** 전부 해소(대표님 지침: 추세는 차단이 아니라 소프트 가중치/느낌). ①`activation_policy.universal` `(spread_ok,kospi_trend_ok)`→`(spread_ok,)` ②`_regime_engine` vote-only 전환(`KOSPI_REGIME_SOFT_WEIGHT`·`activation_conditions=[]`, pocket_pivot `3948723` 동형) ③**Codex /codex-safety 적발 숨은 3번째 겹**=`DEFAULT_CORROBORATION_MAP["SWING_TREND"]` `kospi_trend_ok`→`level_respect`(SOFT_ZONE RVOL corroborator가 down-market서 borderline 볼륨을 FAIL시키던 잔여 regime 게이트). 결과: `kospi_trend_ok`가 진입 차단 경로에서 **완전 제거**(activation_required에도·corroborator에도 없음) → 진입 타이밍은 lagging MA20이 아니라 stock-level setup-trigger(level_respect=지지선 도달)가 구동. 검증=**Codex /codex-safety**(안전 경계 무변경 확인: RiskEngine hard 체인·setup-trigger·watcher trigger·stop 사이징 그대로, 변경은 전략 공격성뿐=down-market 후보가 setup+안전 통과 시 활성화)+3281 passed·ruff clean. regime은 이제 P5-1 코호트(측정축)로만 흐름→가중은 prior-first(이론 prior→shadow 조정, 2026-07-02 — 무근거 magic number 금지는 유지).
- [ ] **P5-3** VALUE_PULLBACK **S7b 진입 토큰화** — S1(추세)×S3(지지영역)×S4(반전확정)×S7a(우량 cohort) 교차를 이론 prior로 토큰화해 BEAR에서도 후보 생존+진입 허용(shadow 성과로 조정, prior-first). 리스크 불변식: 지지선 직하 타이트SL·보수 사이징·물타기 금지(분할진입은 P6 EntryPlan으로만). 며칠~몇주 보유는 ManageParams 스윙 프로파일(P3-1 env 배선 활용)+time-stop 검토.
- [ ] **P5-4** RG-M1 consumer — tag_verdict regime stratify(provenance.market_regime만 읽기, verdict 시점 재계산 금지=시점 혼입 차단). 데이터 누적 후.
- [ ] **P5-5** 대형주 단타 측정축 — classifier는 **이미 시총 무관**(candidate_type_classifier.py:16-49, RVOL≥2.0→INTRADAY_MOMENTUM — 대형주 단타 구조적 차단 없음 실측). 남은 것 = 대형주×INTRADAY 조합 forward edge 측정 cohort 축만 추가(file-level metadata, RG-M1 동형).
- [ ] **P5-6** 하락장 **보유** 대응(보수-방향 한정) — BEAR 전환 시 트레일 타이트닝(trail_r 축소)·신규진입 PAUSE 등 "안전 방향만" 검토. 진입 게이트는 막으면서 보유 노출은 무대응인 현 비대칭 해소. 보수-방향 단방향은 대표님 결정으로 즉시 진행 가능(prior-first).
- RG-G 후보 — **prior-first로 해금(2026-07-02)**: 이론 prior 근거를 갖춰 shadow에서 켜고 cohort/DSR·PBO로 조정(라이브 자본 반영만 shadow 성과 후): **RG-G1** kospi 게이트 opt-out/exposure-router · **RG-G2** QUALITY_DEFENSIVE archetype · **RG-G3** mean-reversion regime 제한 · **RG-G4** sector/factor 집중 cap(현 MAX_POSITIONS 개수 cap만 — 같은 섹터 5종목 가능, KR 테마 동조성 위험) · **RG-G5** volatility targeting live sizing(Kelly full 금지·0.25 cap).
- 검증: scanner-side=deep-review 자급, activation/order-path 접촉=`/codex-safety`. family 비움·trade-inert 불변식 테스트.

### P5-Z — 지지/저항 "선 → 구간(zone)" (대표님 지시 2026-06-13) [설계 SSOT=`docs/support_zone_design.md`]

> 단일 지지선 = `lo==hi`인 degenerate zone. `level_confluence.py`가 이미 ATR-cluster zone(lo/hi/count)을 만들지만
> trade-inert였음 → 진입 기하 좌표로 승격(target=zone_hi·stop=zone_lo−버퍼·sizing=실 entry-stop 거리). measure-first:
> 선=폭0 zone의 환원이라 family/랭킹 무접촉. 조사=Codex GPT Pro 심층 + 워크플로(14에이전트) 적대검증 4렌즈가 설계결함
> 다수 적발→실코드 재현 검증 후 수정(특히 `lo<=support<=hi` 자가-DoS·±30% category error 드롭).

- [x] **W ✅ 완료(`a167cbf`, 스캐너·trade-inert)** `KeyLevels +support_zone_lo/hi/count`(additive·zone부재 byte-동일·_opt_zone)
  + `candidate_ranker` nearest_support_zone stamp(flat) + writer 매핑. +12 테스트(self-DoS 회귀 핀 포함). 3293 passed.
- [x] **L1 ✅ 완료(`03194b1`, order-path)** `WatchResult +support_floor` · `watcher._support_zone_override`(ref_source=='support'
  ∧ zone_lo<=trigger<=zone_hi=thesis-safe 게이트) · `_pullback` zone-aware(anchor=zone_hi·support_floor=zone_lo·단일선 폴백·band
  메커니즘 불변=proximity lockstep) · `order_loop` support_floor 스레딩. Codex /codex-safety CRITICAL/MAJOR 0.
- [x] **L2 ✅ 완료(`03194b1`, order-path, THE critical)** `risk_sizer +support_floor` · stop=min(atr_stop, zone_lo−zone_stop_buffer_atr*atr)
  lowering-only · **per_share_risk=entry−stop 재계산**(이전 stop_distance 고정=zone 깊은 stop이 qty 미축소→예산초과 실버그 수정) ·
  post-min 가드 · `zone_stop_buffer_atr=0.5`(env). support_floor=None=byte-동일. Codex /codex-safety GO. +9 테스트·3302 passed.
- [x] **L3 ✅ 완료(`bd06b84`, order-path activation)** `signals_assembler` support_zone_lo/hi emit · `LevelRespect` support
  hold-test가 zone이 .support 앵커를 포함할 때(watcher 진입 게이트와 **동일** 조건 zone_lo<=support<=zone_hi) 기준을 zone
  하단으로 → 활성화 floor가 진입(zone_hi)·stop(zone_lo)과 같은 지지 영역. Codex /codex-safety safety-neutral·적발 MINOR
  비정합(활성화 zone vs 진입 단일선)을 watcher 게이트 미러로 해소. +5 테스트·3307 passed.
- [x] **Slice-0 ✅ 대부분 완료(un-blocked)** KR 호가단위 정렬. **권위 표 검증**(2023-01-25 개편 공지 2 출처 수렴→`common/utils/kr_tick.py`,
  `bacdb7b`) + **order-path 통합**(`18721b8`: `_submit` round_to_kr_tick[매수 down·매도 up]·order_loop PULLBACK_LIMIT sizing-前 정렬=
  Codex MAJOR naked 윈도우 해소·OSM/commit/wire 단일소스) + **probe 스크립트**(`scripts/probe_kis_tick.py`=호가 사다리 간격 실측 대조,
  owner 장중 실행). 잔여: ⓐ**owner: 장중 `probe_kis_tick` 실행해 표 최종확정**(원칙 A·라이브 점화 전) ⓑ±30% 일일제한 fail-loud(reference
  가격 plumbing, 후속). +23 테스트.
- [ ] **M (데이터 누적 후)** zone-vs-line·zone_width/ATR·confluence_count forward edge DSR/PBO. ⚠️현 tag_verdict(prior-close→high)는
  entry-price 독립→zone ENTRY 경제성(fill/MAE/R)은 per-trade 추적 신설 필요. confluence_count→bounce는 현 substrate로 측정 가능.
- 대표님 결정(설계 doc §결정): limit=zone_hi(채택)·측정 전 섀도우 출하(STOP=순수 리스크 기하·ENTRY=대표님 의도 정합·RANKING alpha 미추가).

### P6 — 계획 분할진입 EntryPlan (1·2·3차) [선결: **P4의 L3**]

> 대표님 비전: 최초 진입 전부터 계획된 1·2·3차 분할(지지선 사다리). 감정적 물타기 금지.
> 현황: **코드 0건**(grep EntryPlan/tranche 0)·설계 카탈로그만(docs/watchlist_scalein_design_catalog.md, 안전충돌 25건 분석). 루트 블로커=Position 단일트랜치 immutable(models.py:101-108)+DUPLICATE_POSITION(risk_engine.py:168-173)+EntryAction enum. **L3가 선결인 이유**: 1차 체결 후 계획 무효화 시 미체결 2·3차 resting LIMIT을 전량 cancel해야 함 — 회수 능력 없이 켜면 죽은 계획의 LIMIT이 시장에 잔존(최악 조합).

- [~] **P6-1/2/3 substrate ✅ (`c0d6570`, pure·trade-inert)** `v3_trader/entry/tranche_plan.py`+`limit_reaper.py`: `TranchePlan`(plan_id+tranche_id 키=symbol-collapse 차단)·anti-martingale 구조보장(가격 strict 내림차순 ∧ 수량 non-increasing, __post_init__ 거부+planner 미생성)·총리스크 1R 고정(단일 plan_stop, base scalar로 risk+notional cap 동시 바인딩)·`plan_reap_targets`(L3 reaper 순수판정 소비, PLAN_INVALIDATED>STALE_TIMEOUT precedence). Codex /codex-safety+quant CRITICAL/HIGH 0. **잔여=order-path 배선**(실제 트랜치 제출·durable 영속·실제 cancel 실행)·측정·DASH-3 1·2·3차 라인. L3 본구현(실제 KIS cancel cadence)은 probe 게이트.
- [ ] **P6-4** DUPLICATE_POSITION plan_id 예외 — 같은 plan 소속 트랜치만 허용(계획/반응 구분, 카탈로그 근원③ 해소). 부수: **계획된 재진입**(스톱-털림 후 재돌파 plan)도 같은 메커니즘으로 — 현 "당일 재진입 구조적 불가"의 기회비용 해소(2026-06-12 감사 C-2). (order-path 배선=게이트)
- [ ] **P6-5** `_grow_position`(같은 주문 부분체결)과 트랜치 체결(다른 주문) 책임 분리 — 합성스톱/qty 회계 침범 금지. (order-path 배선=게이트)
- 게이트: paper에서 측정 먼저(분할 vs 단일 진입 forward 비교) → 대표님 결정 → 라이브. `/codex-safety`+deep-review order-path 비타협. DASH-3(예상 1·2·3차 라인 표시)는 이 페이즈에서 해금. substrate(모델/검증/판정)는 완료, **order-path 배선·측정·라이브가 전부 게이트**(probe BLOCKED L3 + attended).

### P7 — 측정→가중 첫 사이클 (= STAGE 2, "랭킹이 처음으로 알파 기반"이 되는 변곡점)

> **시간 게이트**(노력 아님): launchd 일일 누적(verdict·tag_verdict·observation_history·thesis)이 분모. **P1-5(AC-7)가 데이터 무결성 전제.** 외부 비판 수용(2026-06-12): "돈 버는 태그를 찾아 랭킹에 반영"이 V3의 진짜 시작 — 가중은 prior-first(이론 prior 즉시 배선, DSR/PBO는 조정·검증 백엔드).

- [ ] **P7-1** 첫 promotion 판정 — 누적 데이터로 improvement_loop(수정 DSR·size-aware 비용·≥2 disjoint cohort) 첫 실행 → prior 가중 조정(calibration) 입력으로 사용(prior-first, 2026-07-02 — 신호 추가 동결 폐기).
- [ ] **P7-2** 가중을 **진입 슬롯 경합**에도 반영 — 현재 같은 틱 다수 READY 시 scout_score 순(rank 순회, order_loop.py:2567)이 잔여 슬롯 선점. 측정된 기대값 순으로 교체(2026-06-12 감사: "무엇을 먼저 사는가"의 현 답=RVOL+레벨뿐).
- [ ] **P7-3** 섹터 RS **로테이션**(자금이동 선행) — 현 sector_rs는 당일 스냅샷 rank만. RS 시계열 영속→일자간 delta/전환점 신호(LEADING 진입/이탈) 추가, soft 태그→측정→가중(대표님 "섹터 자금 이동 파악해 미리 움직이기"의 측정-우선 구현).
- [ ] **P7-4** M1 라이브 runner(thesis cohort forward)·cohort DSR/purged-PBO·F2 held-out — 데이터 누적 후 배선(기존 인수인계 항목).
- [ ] **P7-5** C1b/C1c 양방향 제어(안전 방향만: 진입 veto·일시정지·스톱 강화 / 강제매매·SL완화 구조 차단) + A-2-8 family calibration.
- 검증: `/codex-quant` 필수(look-ahead·deflation·표본하한) + 측정 리포트 박제.

### P8 — 표면·전략 확장 (항목별 독립, 게이트 상이)

- [x] **P8-1 LLM 브리핑(A-3) ✅ (`f3a9ab6`+`e326bb3` 하드닝, scanner-side·trade-inert)** `common/contracts/candidate_brief.py`(CandidateBrief/BriefFile, 주문 enum 0·forbidden 트레이드 필드 거부=candidate.v1 정합·schema_version fail-loud)+`v3_discord/scanner/brief_writer.py`(결정론 7섹션)+`v3_discord/llm/ollama_advisor.py`(fail-soft·LLM=설명만·주문권 0 구조보장·llama3 기본 D-4)+`brief_formatter.py`(Discord embed+텍스트). Codex 검증 주문경로/import/LLM영향 위반 0. **advisor 배선 완료(`4bc4353`)**: 모델 llama3→llama3.1:8b(설치 태그·항상 None이던 근본수정)·OllamaAdvisorParams.from_settings(OLLAMA_*)·/brief OLLAMA_ENABLED 토글(기본 off=결정론 동작불변·on=fail-soft). **잔여=예약 브리핑(A-4-5)·스캔시점 BriefFile 생산(A-3-2)**.
- [~] **P8-2 테마/이벤트 발굴 substrate ✅ (`974fa3f`, scanner-side·measure-first)** `v3_discord/scanner/theme_cluster.py`: tokenize_title+detect_theme_clusters(같은 스캔 ≥min_symbols 공유 키워드=cross-symbol 테마, 순수·family 0·feed-agnostic). Codex measure-first/look-ahead/dead-code 통과. **잔여=title 피드 배선**(NewsArticleRow는 pub_date만)+file-level cohort 측정(day-cluster 보정, 데이터 누적 후 P7 동형, promotion=prior 조정 증거로 사용·prior-first).
- [ ] **P8-3 인버스 ETF(RG-X1)** — KODEX 인버스 등 long 매수로 하락장 노출. ⚠️ daily-reset·콘탱고·괴리·비용 = **별도 ETF universe+측정 트랙**(candidate_schema 토큰 미등재). +EV 실증 전 진입 금지.
- [~] **P8-4 Discord 운영 커맨드(A-4) ✅ 핵심 5 (`e326bb3`, read-only·display·주문 0)** `v3_discord/bot/commands/ops.py`: `/watchlist`·`/journal`(thesis read-only)·`/health`(dashboard.json)·`/pnl`(paper log tolerant 집계)·`/brief`(P8-1 소비). shared 파일 직접 읽기(v3_trader·dashboard import 0=단방향 경계, process_boundary 가드 통과). **잔여=A-4-3 `/chart` PNG**(matplotlib)·**A-4-4 `/news`·`/disclosure`**[LOW]·A-4-5 예약 브리핑·A-4-6 `/mtf`·`/compare`. trade-control은 프로세스 경계상 제외.
- [x] **P8-7 엔진 on/off 토글 + 차트패턴 라이브러리(대표님 /loop 비전) ✅** ①토글 인프라(`5e1c162`·`d5159c6`): `engine_registry.py`=엔진 메타 SSOT·EngineToggleConfig(env SCAN_DISABLED_ENGINES)·route registry 파생. 토글=vote 생성 on/off만(family={}·원칙G). `/engines` 커맨드(역할·on/off 가시화=비전②). ②**차트패턴 16종**(`f3acfdf` 컵앤핸들 + `2b15d7a`·`47b9a13`·`a49052d` 3배치 + `74f2f6b` look-ahead 정합): `_swings.py` SSOT 위 박스/삼각형3/플래그/페넌트/쐐기/더블바텀·탑/트리플바텀/역H&S·H&S/라운딩/아일랜드/채널. GPT Pro 전수조사·Workflow 병렬·각 Codex 검수·look-ahead-safe·measure-first. 엔진 32→**48개**. **잔여**: 가중 배선(prior-first)·장중 ORB 진입 배선(order-path)·후순위 패턴(다이아몬드/브로드닝)·facts 누수 정밀화(MINOR).
- [~] **P8-5 스캔 잔여** — **A-2-6 confluence meta ✅ 완료(`e4dadb3`, scanner-side·measure-first·trade-inert)**: 돌파 저항 confluence 측정축(`level_confluence.nearest_resistance_zone`=zone 전체 price 이상 + `KeyLevels.resistance_zone_lo/hi/count` + ranker `RESISTANCE_CONFLUENCE_n` 태그 + writer 전파). 차트패턴 16종이 'resistance'로 정규화한 돌파 기준 밀집도="벽 두께". Codex /codex-review 2R: straddle zone 양쪽 분류 MAJOR 적발→판정을 zone 전체 기준(support hi<=price·resistance lo>=price)으로 수정, straddle 양쪽 제외. +19 테스트·3792 passed. **잔여**: SCAN-2 NXT slice B(ⓐafter-hours 신호 ⓑ파일명 profile-키 ⓒNXT_AFTER runnable ⓓNXT_PRE probe ⓔ/scan 라우팅) · DART 펀더멘털 어댑터(from-scratch) · BOK 매크로(post-shakeout) · VKOSPI 소스(4소스 전멸=확보 후, PANIC state 전제) · A-2-5 ORB/VWAP specialist(분봉).
- [~] **P8-6 DASH-3 백엔드 ✅ 완료(`c2d2069`)** 예상 손절/익절/R:R — **ATR 사이징 대신 스캐너 레벨 기준 채택**(라이브 ATR fetch 0=KIS rate-limit 무부담, 우려했던 매 패스 비용 회피·'있는것만 표시' 정합). `_setup_risk_reward`(순수): entry=목표진입가·sl=지지 하단(zone_lo 우선)·tp1=범위 상단(resistance)·rr=셋업 risk:reward, 레벨 부재/무의미는 honest blank. 봇 trailing 청산이라 '구조 기준' 참조(고정 TP 아님). WatchlistView.sl/tp1/rr populate → `/api/watchlist` JSON에 흐름. +4 테스트. **stWatch SL/TP/RR 컬럼 ✅ 완료(`index.html`, 2026-06-14)**: 예상손절(neg/red)·예상익절(pos/green)·R:R 3컬럼 목표진입 뒤 추가(JSON 계약 sl/tp1/rr 이미 존재=표시만). 라이브 preview 검증(임시 state 9378): 005930 70,000/80,000/4.00·미triggering 후보 honest "—"·색상클래스·console error 0. **잔여**: 1·2·3차 라인은 P6 후.

### P9 — 실계좌 연결 조회 only (구 Phase 6, = STAGE 3) [게이트: P4 + 2주 안정]

**목표:** 실계좌 잔고·포지션 조회. ENABLE_TRADING=false 유지. 소액 실거래는 완전 검증 후 검토(D-2).
- [ ] Prod boot guard 강화: prod+false→조회만 / prod+true+CONFIRM 없음→부팅 실패 / prod env에서 v3_discord import 차단
- [ ] `quotation_client.py` 잔고·포지션·주문 조회(read-only) + Dashboard 연동 + Telegram 계좌 요약
- [ ] sidecar 영속(B-1-5)·working-order inquiry(paper 구조적 맹점 해소)·리스크 거버너 order-path 배선(AB-0003)
- [ ] tests/unit/test_prod_boot_guard.py + 실계좌 조회 smoke(CI 제외)
- 서브에이전트: Security Threat Model + Risk/Safety Reviewer 필수. ⚠️ prod env 절대 커밋 금지 · 소액 실거래는 2주 안정 운영 후 · D-2 대표님 결정.

---

## 공통 / 대표님 결정 필요

- [ ] CandidateBrief seam 위치 → `common/contracts/` 확정 권고(P8-1)
- [ ] EntryReadiness → 신규 enum ❌, 기존 `ActivationState+EntryAction+Archetype` derived view(중복 금지)
- [ ] replay/백테스트 인프라 → (a)신규 (b)V2 흡수 (c)외부도구 (AB-0001 historical replay feed로 일부 해소, 잔여 검토)
- [ ] OpenAlice 통합 보고서 합본 여부 / CRYPTO IMP-228/229/289 흡수(R-multiple·position_reconstructor·EXTEND_ON_PROOF)
- [ ] P2-6 observe↔order 통합 여부 / P1-3 알림 발화 정책 / P3-4 universe 가격 상한 50만 조정 여부

---

## 아이디어 큐 (미확정 — Phase 미정)

> 구현 확정 전 대기. 논의 후 해당 P로 이동.

| 아이디어 | 근거 | 후보 P |
|---|---|---|
| missed_winner 피드백 루프 — activation_rate 자동 조정 | 지나친 hard block의 alpha 차단 가능성 | P7+ |
| 옵션 플로우 데이터 소스 | 대형주 방향성 선행 | P8+ |
| 외인·기관 쌍끌이 필터 (V2 kr_institutional_flow) | V2 win rate 75% 신호 | P7 측정 트랙 |
| Kelly 동적 fraction (full 금지·0.25 cap) | 연속 손실 시 축소 | RG-G5 통합 |
| OllamaAdvisor 뉴스 해석 — scout 상위만 | 전 종목 LLM 금지 확정 | P8-1 |
| RVOL 정규화 계수 실데이터 보정 / per-symbol RVOL 히스토리 | rvol_band 계수 1.0 identity | P7 (로그 누적 후) |
| 동적 atr_mult (adverse-excursion percentile) | closed-trade 0건 → defer 확정 | RG-G5 |
| PaperBroker 호가단위 tick 반올림 / Watcher limit_price 동일 | 권위 테이블 확보 후 | P4~P6 |
| PaperBroker 적응형 슬리피지 | paper 체결 로그 분포로 보정 | P7 후 |
| time-stop (TP1 미도달 자본 회전) | 측정 없이도 자본회전율 확정 비용 — P5-3 스윙 프로파일과 동시 검토 | P5/P7 |
| Watcher pullback band(1%)·reclaim cap(1.5%) paper 검증 | V2 직접 근거 없음 | P7 (체결 분포) |

---

## 결정 대기 (D-항목)

| # | 내용 | 관련 P |
|---|---|---|
| D-2 | 실거래 전환 시점·초기 포지션 한도 | P9 |
| D-4 | Ollama 모델 확정 (llama3 기본값) | P8-1 |
| D-5′ | 위탁수수료율(브로커별) 권위값 — 거래세 0.20%는 확정 | P9 |
| D-7 | RG-M2 gross cap 숫자 확정 | paper 분포 누적 후 |

---

> 📦 **완료 작업 압축 인덱스** = [`phases_archive.md`](phases_archive.md)
> (Phase 0–5 · SCAN-1~9 · 게이트 0/트랙 A·B 완료분 · DASH-1/2/2b/4/1b · AC-1~6 · RG-M2 · V2 포팅 매트릭스).
> 2026-06-12 재편에서 P 구조로 흡수된 구 절: §게이트 0→P4 · §대시보드 관찰 가시성(잔여 DASH-3)→P8-6 · §적응형 관찰(잔여 AC-7)→P1-5 · §Regime 로드맵→P5/P7 · §트랙 A→P8 · §트랙 B→P1/P4 · §Phase 6→P9.
