# STOCKBOT V3 — 매매 뼈대 통합 마스터플랜 (flow SSOT)

> **목표**: 이론적으로 최고 수익률을 내는 한국주식 자동매매 시스템.
> **방법**: "안전을 위해 관찰 먼저 하고 그 다음 실거래에 올린다"는 절차주의를 폐기하고,
> **먼저 뼈대를 이론적으로 완벽하게 설계·통합한 뒤, 봇을 돌리며 세부 수치만 사후 튜닝**한다.
> 작성: 2026-06-20 · 대표님 지시(/goal) · Codex(gpt-5.5) 모델-독립 적대검수 반영(사실오류 5건 정정).
> **이 문서가 뼈대 작업의 단일 진실원천(SSOT)**.
> 입력 근거(절차주의 서술은 폐기, file:line 사실만 차용): `docs/trading_flow_audit.md`(19단계 감사)·
> `docs/module_coupling_map.md`(T1–T9 엉킴)·`docs/trading_system_skeleton.md`(stage 명세).

---

## 0. 패러다임 — 직전 철학 폐기

**폐기한다** (지침·코드·문서 전반에서 제거):
- measure-first 게이트 (`family={}` 강제, "측정 통과 전 가중 금지")
- SHADOW 선행 / attended 점화 / order-path 후순위 / "봇 off에서만"
- "위험하니 관찰 모드로 먼저 측정하고 실제 매매에 올린다"는 단계적 절차주의 일체

**이유**: env 게이트가 활성 fail-closed(`kis_order_client.py:104` env≠paper→OrderGateError)라 라이브 주문이 구조적으로 불가 + 실거래 계좌 잔고 0원(대표님 확인 2026-06-20). 지금은 **이론 설계 단계**다.
안전을 쫓는 것은 목표가 아니다. 목표 함수는 **기대수익 최대화** 단 하나다.

**유지한다** (수익 목표와 무관하게 깨면 손해 — "안전 절차주의"가 아니라 §7 골든 불변식):
- 프로세스 경계 (`v3_discord ↔ v3_trader` import 0, 파일 경계 `shared/candidates`)
- env 게이트 **코드** — **활성 fail-closed 가드** (`kis_order_client.py:104` env≠paper→OrderGateError·
  `config.py:8` FAIL-CLOSED on anything but paper). 0원 계좌라 무해한 게 아니라, paper/prod 오거래를
  구조적으로 막는 활성 가드다. 물리 삭제 금지(수익과 무관·재작성 비용만 큼).
- **동작 정확성** — 갈아엎되 깨진 채 두지 않는다. 구조는 테스트로 핀, 세부 수치만 사후 튜닝.

---

## 1. 뼈대 지도 — 다이어그램 → 12 stage

```text
[발굴 A] 01 discovery → 02 signals → 03 market_context → 04 ranking_scenario
                                                                │
                       [경계] 05 boundary_write_manifest (9 WRITE atomic + shared/candidates/*.json, import 0)
                                                                │
[실행 B·C·D] 06 activation_watch → 07 risk_allocation → 08 entry_execution
                              → 09 position_management → 10 exit_attribution
                                                                │
[환류 E] 11 measurement_promotion ──(forward edge)──┘  (10의 trade_journal을 먹고 04 랭킹으로 환류)

[시간축] 12 time_orchestration : 4-job + manifest carry/delta
[전략축] 13 strategies (L1) : StrategySpec 단일 선언(트리거·확인·관리·사이징·TradePlan)이 02·06~10에 축을 얹음
```

> **3계층 아키텍처(2026-07-03 R-트랙 확정 — 상세 = `docs/phases_detail.md` §R)**: **L1 전략**(13 —
> 선언+순수 결정함수: 무엇을·언제·얼마나) / **L2 포트폴리오**(07 risk 하드블록 — 전략-불문·override
> 불가) / **L3 실행**(08·12 order_loop/shadow 단일 발주 경로 — 전략을 모름). 불변식 5: 전략은 주문을
> 모른다·실행은 전략을 모른다·리스크 한도는 전략 위·정체성 키=strategy_id 단일·같은 기하 계산은 한 곳.

| stage | 포함 단계(19) | 입력 → 출력 계약 | 현 상태 | 통합 타깃 |
|---|---|---|---|---|
| **01 discovery** | 1 universe·2 gate·3 scout·4 classify | 시총DF → `ClassifiedCandidate[]` | CLEAN | 유지 (NXT venue 축은 자료조사) |
| **02 signals** | 5 route·specialist 40+·6 enrich | → `SpecialistVote[]`+enrich | CLEAN | EngineSpec에 TF/lookback/hold_horizon 메타 |
| **03 market_context** | 7 regime·breadth·sector·매물대·상한가 | → `MarketContext` | **MISSING (5곳 분산 + 테마 dangling)** | **단일 레이어로 추출** + 테마heat 소비자 배선 |
| **04 ranking_scenario** | 8 aggregate·rank·9 scenario·10 thesis | → `RankedCandidate[]`+scenario | rank TANGLED | `_build_ranked` 분해·scenario enum |
| **05 boundary_write_manifest** | **9 WRITE**(atomic·quarantine)·manifest·carry-seed | → `candidates/*.json` | WRITE CLEAN / manifest PARTIAL | manifest/PIT 헤더·carry-seed |
| **06 activation_watch** | 11 load·12 activation·13 watch·14 inval | → `WatchResult`+`InvalidationReport` | 모듈 CLEAN / 위치 TANGLED | reloader 이관·세션인지·retest 4상태 |
| **07 risk_allocation** | 15 risk·sizing·Allocator·capital | → `RiskResult`+`SizingResult` | per-order risk/gross CLEAN / **cross-candidate Allocator MISSING** | **Allocator 신설**·`ord_psbl_cash` cap |
| **08 entry_execution** | 16 decide·17 submit·OSM·reaper·tranche | → `EntrySubmissionRow` | PARTIAL | **order_tick 분해**·L3 reaper·tranche |
| **09 position_management** | 18 manage·stop·TP·time-stop | → `ManageResult` | core CLEAN / live TANGLED | time-stop·post-entry 청산·**MFE/MAE 추적** |
| **10 exit_attribution** | 19 exit·trade_journal·attribution | → `TradeJournal` | EXIT PARTIAL / **ATTR MISSING** | **종단 고리 연결 (수익 학습)** |
| **11 measurement_promotion** | verdict·cohort·edge·승격 | → `PromotionRecord` | verdict 배선 / cohort·improvement runner 미배선 | cohort production runner 배선 |
| **12 time_orchestration** | 4-job·manifest·carry/delta·flock | → job 산출물 | 현재 4-job 가동 / carry-seed·delta MISSING | carry-seed·PRE_OPEN delta·멱등 |
| **13 strategies (L1)** | StrategySpec 레지스트리·파생 테이블·TradePlan·전략별 관리/사이징 | → 결정 정책(순수) | R0~R4 ✅(2026-07-03) | 전략 카탈로그 S01~S08 채우기(prior-first) |

> **4-job 명칭(현재 vs 목표)**: 현재 운영 = 08:30 PREMARKET full scan · 장중 INTRADAY scan · 09:00 order loop ·
> 16:00 verdict + 16:10 measurement. 목표(감사문서 spine) = `EOD_PRECOMPUTE → PRE_OPEN_DELTA → INTRADAY → CLOSE_REVIEW`
> + carry 단방향 불변식. PRE_OPEN_DELTA·carry-seed는 아직 미구현(12 통합 타깃).

---

## 2. 진단 — 뼈대가 어디서 끊기고 엉켰나 (실측)

- **발굴(01–04)**: 건강. 엉킴 2 —
  - `_build_ranked`(`candidate_ranker.py:76`)가 랭킹 외 다수 책임 흡입: aggregate 호출·vote/key_level/playbook/
    activation/risk 병합·level merge·playbook sort·support confluence·resistance confluence·value cohort·activation merge.
  - **시장맥락이 단일 레이어 없이 5곳 분산**: specialist(regime/매물대/상한가)·enrich(sector)·scan-level(breadth)·
    ranker 내부(level confluence)·trader-side(regime 실평가). + `theme_cluster`는 production consumer 0(dangling).
- **실행(06–10)**: `order_tick`(`order_loop.py:2291`, ~733줄)에 11·13–18·reconcile·naked·MTM·gross·청산 압착(T7).
  진입평가 *순수 로직*은 모듈로 CLEAN한데 **조립자만 비대** → 동작 정확성 유지하며 분해 가능.
- **종단 단절(10)**: 19 EXIT→ATTRIBUTION 물리적 끊김. 라이브 exit row(`order_loop.py:765`)에 exit_reason·비용·세금·
  slippage·MFE/MAE 없음. `trade_journal`·`shared/events/` 부재 → **수익 학습 루프 없음** (최우선 공백).
- **MISSING 레이어**: 03 시장맥락 단일레이어 / 07 cross-candidate Allocator·`ord_psbl_cash` cap / 09 time-stop·MFE/MAE
  (`ManageContext`=`last_price`/`data_ok`만 `position/models.py:127`) / 12 carry-seed·manifest/PIT.
- **참조 잡음**: `CandidateReloader`가 observe 모듈(`observe_loop.py:1098`)에 정의되어 order가 cross-import
  (`order_loop.py:151`) = v3_trader **내부** 위치 결합(프로세스 경계 위반 아님) / `do_not_chase_above` 생산O 소비X
  (watcher는 % cap만 `watcher.py:64`) / dangling cohort runner(데이터 대기, 삭제 금지).

---

## 3. 통합 순서 — 흩어진 거 모으기 (다이어그램대로 연결)

각 항목은 §4 워크플로우(자료조사→구현계획→갈아엎기→검수→보완→검수)를 그대로 탄다.
**수익 학습 루프(10)는 의존성 때문에 2단계로 쪼갠다** — sink/스키마는 먼저(저렴·무위험), 완성은 08/09 후.

> **진척 (2026-06-21 자율루프 38커밋, 봇 off·전부 Codex 모델-독립 + Workflow 다관점 이중 검수·baseline 회귀 0)**:
> scanner-side·pure substrate는 거의 완성. order-path 배선·08 분해·forward 환류는 SHADOW 데이터/attended/봇 가동 게이트.

1. **마스터플랜 사실 정정** — ✅ 완료(이 문서).
2. **03 market_context 레이어 추출** — ✅ **완료**. 1단계(`6ca95fb` scan-level provenance)+2단계 sub-state 4축
   (trend `b26b596`/vol `68a93af`/배선 `8acd928`/kr_flow `1932639`·ranking-inert·index/flow None=stage-1 byte-identity).
   index/flow provider 라이브 fetch·sector/theme/microstructure = 후속.
3. **04 `_build_ranked` 분해** — ✅ **완료**(`73cd8a3` _merge_specialist_votes·_tag_confluence_cohorts·byte-identity Codex 실증).
4. **05 boundary 명확화** — ⏳ **부분**: PIT 헤더 asof_session(=trading_date)·code_sha(=git_sha)는 이미 충족
   (candidate_writer 주입·reject_tracker cohort 측정 중). 9 WRITE 독립 stage·cutoff_ts/manifest는 잔여(후속).
5. **10 trade_journal 스키마 + event sink** — ✅ **substrate ①②③④ 완료**(①`49cdaa4` 스키마+look-ahead 구조분리·
   ②③`9fd5a75` efficiency+6-way IS·④`59076c7` cohort expectancy/SQN) + 🔵 **⑤ sink+builder plan 완료**(`e123717`,
   flow/10/plan/01: emit 지점·reason→ExitReason 매핑·trade_id 페어링·builder·payload 계약으로 dangling 해소). 라이브
   sink ⑤ 실행=attended·order-path(가산 emit·byte-identity)·봇 가동 후. 19 청산→attribution→04 환류 연결 spec 완비.
6. **08 order_tick phase 분해** — 🔵 **분해 plan 완료**(`27f7ee8`, flow/08/plan/00: 4-phase 맵[SYNC/PROTECT/
   ASSESS/ENTRY]·shared-state 의존 그래프·byte-identity 점진추출 전략·CX-2 보존). 실행=⏳ attended·order-path·
   governor 배선 後 우선순위. 선결 `capital_accounting` 추출 완료(`cc3e64c`).
7. **09 Position metadata + exit/stop governors** — ✅ **순수 decider 2종 완료**: ①**time-stop**(`912d921`
   time_stop.py: dead-money 조건부 vertical barrier·INITIAL_RISK·MFE 게이트 winner 보호; Codex MAJOR[StrEnum
   footgun]+deep-review[winner-flush 모순→단일 stall]) ②**MFE-armed breakeven**(`b6052dd` stop_manager.
   arm_breakeven_stop: pre-TP1 giveback 보호=+0.9R→-1R 무방비 갭 차단·raise-only·entry/R/config 전부 fail-loud;
   Codex CLEAN+deep-review 2MINOR[geometry 가드]). 둘 다 order_loop 무접촉·봇 off. ⏳ 잔여=metadata 생산
   (Position.opened_at→bars_held·inclusive high-water→mfe_r)·position_manager 분기(arm_r<tp1_r·TIGHTEN_SL·신규-
   포지션 rollout)=order-path·attended·SHADOW 후.
8. **10 full attribution → 11 promotion → 04 랭킹 환류** — ⏳ 08·09 후·forward 데이터 게이트.
9. **07 Allocator·12 carry-seed** — ✅ **Allocator pure substrate 완결**(자료조사 `bc48b0a`·portfolio_allocator
   `a8ef013`·liquidity `cc0982c`·통합 `18c5e61`·capital_accounting gross SSOT `cc3e64c`·전부 SHADOW·order_loop
   무접촉/byte-identity). would_allocate 배선=attended/SHADOW·12 carry-seed=잔여(order-path).

> 직전 철학은 수익 환류를 "데이터 누적 후"로 미뤘으나, 이 루프가 뼈대의 핵심이라 스키마/sink는 앞으로 당기되
> 완성은 선결(08/09)을 지킨다(Codex CRITICAL-2 반영).

---

## 4. 단계 워크플로우 (각 stage마다 반복)

```
자료조사(§4.1 무기고 총동원·풍부하고 방대하게)  →  flow/NN/research/
  → 구현계획(이론 최적 설계)                  →  flow/NN/plan/
  → 갈아엎기 구현                            →  소스
  → 검수(§4.2 검수단 총동원·꼼꼼하게)
  → 보완(검수 반영)
  → 재검수
```

### 4.1 자료조사 무기고 (한 stage당 총동원 · 출처 인용 → `flow/NN/research/`)

실측 확인된 설치 도구를 **전부** 쓴다. 한두 개로 끝내지 말 것 (대표님 지시: 가능한 모든 방법 동원).

- **`twitter` CLI** (`~/.local/bin/twitter`) — X/트위터 실시간 시장 센티먼트·트레이더 실전 기법·종목 토픽.
  `twitter -c search "<query>"` (`-c`=compact·LLM-friendly), 그리고 `feed`·`list`·`article`.
- **`yt-dlp`** (`~/.local/bin/yt-dlp`) — 유튜브 트레이딩 강의·전략·차트분석 영상.
  탐색 `yt-dlp "ytsearchN:<query>" --skip-download --print "%(title)s | %(id)s"` → 자막 추출(`--write-auto-subs --sub-lang ko,en`)해 내용 분석.
- **웹검색**: `mcp__ollama__ollama_web_search`(무료·무제한) + `WebSearch`(내장), 본문은 `ollama_web_fetch`/`WebFetch`.
- **`deep-research` 스킬** — fan-out 다중소스 + 적대 검증 + 인용 리포트.
- ~~GPT Pro(`mcp__codex__codex`)~~ — ⛔ 폐기([[feedback-no-codex-20260628]]). 심층 정리는 deep-research·agent-reach로.
- **`mcp__Massive_Market_Data`** — 시세·지표·시장 데이터 실측.
- 학술/논문은 web_search→fetch로 1차출처 확보. 모든 산출물에 **출처 URL/핸들 인용**(원칙 A).

### 4.2 검수단 (각 구현 후 꼼꼼하게 — 자체 스택 단독, 2026-07-03 현행화)

> ⛔ 구 Codex/gemini/gpt-structure 검수는 폐기([[feedback-no-codex-20260628]]). 현행 = 자체 스택 단독,
> 모든 verdict에 `self-reviewed, no cross-model` 정직 표기. 의미 있는 코드 작업은 검수 통과 전 "완료" 선언 금지.

- **기본 순서([[feedback-deep-review-scale-20260703]])**: `v3-safety-reviewer`(order-path)·`v3-quant-verifier`(신호·측정) 1기 선행(세션 모델 하한) → 수정 → **수정분 diff 한정 좁은 재검**(같은 검수자 이어쓰기).
- **`deep-review` 하니스**(find→refute→completeness) = 풀규모 수십~백여 에이전트라 **기본값 아님** — 라이브 점화 직전·대형 신규 서브시스템만, files/focus 좁혀 호출 + 예상 규모 사전 고지.
- **자체 narrow-verifier** — blind·좁은 TRUE/FALSE 불변식 교차(보조).
- 규율: 모든 finding은 실코드 grep/Read로 직접 대조 후 채택/기각(맹신 금지·원칙 A/E), 각 1줄 근거. 검수에서 나온 **보완 아이디어**도 같은 기준으로 채택.

---

## 5. 사후 튜닝 원칙 (뼈대 ≠ 세부 수치)

- **뼈대(구조·계약·연결)** = 지금 이론으로 확정. 테스트로 핀.
- **세부 수치(임계값·버퍼·N틱·사이징 %)** = 봇 가동 후 성과·차단신호 분석으로 사후 조정.
  - → 따라서 모든 수치는 env/config로 노출(**하드코딩 금지**).
  - → 차단/거절 사유는 반드시 기록(왜 차단됐는지 → 임계값 조정 근거). 이게 10 attribution·11 measurement의 입력.
- "이 임계 낮추면 좋겠다 / 여기까진 올려야겠다"를 데이터로 판단 가능하게 substrate를 깐다.

---

## 6. flow 디렉토리 규약 (2026-07-03 R5 현행화)

- `flow/00_OVERVIEW.md` = **SSOT**(이 문서). 뼈대 지도·진단·순서·워크플로우.
- 각 stage **3파일 체계**(2026-07-04, 크립토 flow 차용): **`structure.md`**(최종형태 권위 — 역할·입출력
  계약·결정기준·현구현 파일매핑·불변식·연결·latent coupling) + **`plan/`**(구현현황·Stage 누적·감사이력) +
  **`research/`**(자료조사 근거·문헌·수치·prior 검증도). structure.md = 한번 정의된 권위, 변경 이력은 plan에만
  누적(산재 방지). 관통 최종형태는 아래 §8(최상단 SSOT), 엔진 세부는 각 `NN_stage/structure.md`(중복 금지·포인터).
- **13_strategies = 전략 계층(L1)**: 전략별 `S##_*/research→plan→result.md` 3단 + R-트랙 페이즈 스펙은
  `13_strategies/plan/0N_r*.md`. 신규 전략 추가 = strategy_spec 레지스트리 1곳 + firewall pin 동커밋.
- **폴더 실체(2026-07-03 R0 정리)**: 05 = `05_boundary_write_manifest` 단일(구 `05_boundary_manifest`
  빈 폴더 삭제) · `11_measurement_promotion`/`12_time_orchestration` = 실SSOT 포인터 README만(설계는
  DATA_LIFECYCLE·10/plan·skeleton §1·코드가 보유).
- **크로스컷 문서 지위**: `MIGRATION.md`(코드 이관 SSOT·12/12 종료) · `DATA_LIFECYCLE.md`(D0~D7 환류
  SSOT — 11의 실질 대체) · `MULTI_SLEEVE_BOOK.md`(sleeve 설계 — §7 순서표는 R-트랙 우선) ·
  `ATTENDED_PROGRAM.md`(라이브 배선 capstone). 교차 충돌 시 우선순위 = 최신 R-트랙(`docs/phases_detail.md`
  §R) > 크로스컷 > stage plan(작성일 오래된 것).
- 기존 `docs/*`(skeleton·flow_audit·coupling)는 **사실 근거(file:line)로만 참조**, 절차주의 서술은 폐기 대상.

---

## 7. 골든 불변식 (갈아엎기가 깨뜨리면 안 되는 것 — "안전 절차주의"와 구분)

이것들은 안전을 위한 보수주의가 아니라, **깨지면 수익·동작이 즉시 망가지는 구조 계약**이다. 분해/재설계 시 테스트로 핀한다.

1. **프로세스 경계** — `v3_trader → v3_discord` import 0 (`tests/unit/test_process_boundary.py:49`). candidate 파일은 buy signal이 아니며 `_FORBIDDEN_FIELDS`(action/buy/sell) 유지(`candidate_schema.py:146`).
2. **protect ⊥ entry 순서** — 합성스톱 무장(protect)이 진입 게이트보다 먼저, calendar network read는 protect 뒤·entry 직전(`order_loop.py:2819`). order_tick 분해 시 순서 핀 필수(CX-2).
3. **exit은 kill/session 게이트에 막히지 않는다** — 보유 포지션 청산은 차단 무관(`order_loop.py:2328`). 이건 자본 보존=수익 직결.
4. **market_context vote byte-identity** — 시장맥락 stage 이동 시 vote 바이트 동일(측정 누적 호환, overhead/limit_up writer 직결).
5. **manifest/PIT 없이 time orchestration "닫힘" 선언 금지** — asof_session·cutoff_ts·code_sha 없으면 look-ahead 가드 불가(carry/delta 불변식).

---

## 8. 매매 로직 통합 최종형태 (진입→관리→청산 관통 — 2026-07-04 자료조사 6종 종합)

> **전체 관통 그림 = 최상단 SSOT.** 각 엔진 세부는 해당 `structure.md`; 여기는 **흐름·계약·불변식·포인터만**(세부 중복 금지).
> 근거 = `flow/{08,09,10,13}/research/` (크립토 `zone_scenario`·Kaminski-Lo 2014·López de Prado triple-barrier·
> Turtle/Van Tharp anti-martingale·KR 비용구조). prior 검증도(채택/미검증)는 각 research에 표기 — 미검증은 shadow 보정.

### 8.1 관통 흐름
```
지지/저항 zone 테제 (KeyLevels.support_zone — 기존 substrate)
  → [진입·08] enter1(첫 접촉·단기) + enter2(깊은 지지·장기) 2-leg  (build_tranche_plan 재사용)
             · anti-martingale: 2차 수량 ≤ 1차 · 총 1R 고정 (Turtle·Van Tharp)
             · blended-RR 게이트: enter2 포함 평단 RR ≥ 1.5~2, enter2 없으면 setup 무효화
             · KR 하드: 목표가/손절 tick 정렬 + 상한가(±30%) 클램프
  → [목표·10] Triple-Barrier (López de Prado): TP + SL + Time-stop(vertical) 동시
             · TP = 구조저항 바로 아래 / measured move 1.0× / R:R 배수
             · SL = 구조하단 − 0.3~0.5×ATR (스윙 2.5~3×ATR)
             · σ 배수 스케일(고정% 아님 — KR 변동성 편차 큼)
  → [청산·10] setup_archetype별 분기 (조기익절 EV함정 회피의 핵심):
             · 추세 셋업   → 트레일링(Chandelier ATR22×3) · runner 유지 (큰 승자 안 자름)
             · 평균회귀 셋업 → 고정 TP + 조기익절 허용
             · "못 갈 것 같다" 감지 = momentum fade(상승일 거래량↓·RSI 60→50·가격/RSI 다이버전스) + MFE giveback
  → [관리·09] leg별 청산 차등: enter1(단기분) 빠른 목표/fade 익절 · enter2(장기분) 구조목표 보유·트레일링
             · SL 올리기만(내리기 금지) · 2차 앞당김(D3) · 오버나이트 갭 이중로직(장중 스톱↔익일 시가 재평가)
```

### 8.2 이 흐름 전용 불변식 (§7 골든에 종속)
- **I1 (조기익절 EV함정)**: 조기·부분 익절은 순수 EV를 낮춘다(Kaminski-Lo 2014 + 산술 `½·1R+½·2R=1.5R<2R`).
  → 추세엔 runner 유지, 조기익절은 **평균회귀·late-reversal·fade 확인** 시에만. "언제 조기익절 *안* 하는가"가 핵심.
- **I2 (계획된 사다리만)**: 2차 진입 = 진입 전 설계된 leg(2차≤1차·총1R). 손실 중 즉흥 물타기 = 금지(anti-martingale).
- **I3 (재분류 금지)**: leg/style은 진입 시점 확정, 손실을 이유로 단타↔스윙 재분류 금지.
- **I4 (KR 주문 정합)**: 목표가·손절 = tick 정렬 + 상한가 클램프(주문거부·체결불가·호가소멸 방지). 왕복 break-even ≈ 0.24%(매도세 0.20% 포함).
- **I5 (prior 검증도)**: 미검증 prior(MFE percentile TP·giveback 배수·leg 비율·time-stop bars)는 shadow로 보정, **live load-bearing 금지**(원칙 G).

### 8.3 엔진 포인터 (세부 SSOT)
| 관심사 | 세부 문서 | 핵심 |
|---|---|---|
| 진입 | `08_entry_execution/structure.md` | zone 2-leg·blended-RR·anti-martingale·KR tick/클램프 |
| 관리 | `09_position_management/structure.md` | 동적수정·트레일링·SL 상향·2차 앞당김·leg별 차등 |
| 청산 | `10_exit_attribution/structure.md` | Triple-Barrier·setup별 분기·MFE giveback·momentum fade·KR 갭 |
| 전략 | `13_strategies/structure.md` | setup_archetype·style·플레이북·leg 청산 정책 소유 |

### 8.4 F2 연결 (현재 미해결 — 이 설계가 푸는 것)
`style=SWING` 후보가 `allowed_playbooks[0]`(임의 정렬)로 단타 strategy_id를 받아 EOD 강제청산되는 결함(실측
006040·241710). 이 통합형태에서 해소 = **청산정책을 playbook[0]가 아니라 setup_archetype/style/leg에서** 결정
(§8.1 청산 분기). 구현 Stage = 각 엔진 `plan/`에 누적(Stage1 style 청산배선 → 2 zone좌표 → 3 blended-RR → 4 동적청산).
