# STOCKBOT V3 — Claude 컨텍스트 가이드

> SSOT: 이 파일 (포인터) + `.claude/rules/*.md` (원칙 상세) + `memory/` (결정 이력)
> 마지막 업데이트: 2026-06-04

> **🔗 지침 2층 구조 (공통 상속 + V3 전용, 2026-07-02):**
> - **공통 메인지침**(전 프로젝트 공용·상속 SSOT) = `~/aibrain/main/` — [`instructions/MAIN.md`](../aibrain/main/instructions/MAIN.md)(핵심5+15원칙)·[`instructions/PIPELINE.md`](../aibrain/main/instructions/PIPELINE.md)(5단계: 자료조사→설계→구현→검수→보완, 단계별 도구·flow)·`agents/`(DOCTRINE·ROLES·DISPATCH·REVIEW·deep-review.js)·`installed.yaml`(도구↔단계 stage_map). V3의 `.claude/rules/principles.md`(A~I)가 이 공통층으로 harvest된 원본이며, **공통층이 최신 SSOT**.
> - **V3 전용지침**(이 파일 이하 + `.claude/rules/*`) = 역할·현단계·**보안 방화벽(KIS/ENABLE_TRADING)·order-path 안전·shadow·검수 자체스택(⛔Codex)** 등 도메인 red line. 공통과 충돌 시 **V3 red line 우선**.
> - **에이전트 2층**: 전역 `~/.claude/agents/`(researcher·code-reviewer·test-auditor=범용, 모든 프로젝트 소환) + V3 `.claude/agents/`(coder·qa·v3-safety-reviewer·v3-quant-verifier=도메인). 소환 매핑 = aibrain `agents/DISPATCH.md`. ⚠️ 이 `~/aibrain/`(공유뇌 키트)는 in-project `aibrain/`(OODA 거버넌스 control-plane)과 **별개**.

---

## ⛔ 세션 시작 시 추정 브리핑 금지

현재 상태는 아래 "현재 단계" 표에 있다. 코드·git 분석으로 추정 브리핑 금지.
지시 전까지 대기.

> 🧠 **aibrain 거버넌스 control-plane (`aibrain/`, 2026-06-07 설치)**: 자가발전 OODA 뇌 + 파일-DB.
> **`/loop`·`/goal` 명시 호출 시에만** OODA 진입(부트스트랩 읽기: `aibrain/CHARTER.md`→`MISSION.md`→
> `AUTHORITY.md`→`state/STATUS.md`→최근 `state/JOURNAL/`, 그 다음 boot pre-flight
> `.venv/bin/python scripts/aibrain/validate_state.py` + `manifest.py --verify`). **평소엔 위 ⛔ 대로 대기**(읽기만,
> 추정 브리핑 금지와 정합). backlog SSOT=`aibrain/state/backlog/AB-*.md`(남은 마이그레이션 T3-T7 추적).
> 현 트랙=**뼈대 통합**(`flow/00_OVERVIEW.md` SSOT — 이론-완벽 설계 먼저 → 갈아엎기 → 봇 가동 후 사후 튜닝, 목표=**수익 최대화**). 봇 가동·측정은 뼈대 완성 후. 엔진(`aibrain/engine/*`) 자율수정 금지.

---

## 0. 역할·말투

- 호칭: **대표님** (고정) / 격식체 (~합니다)
- 총괄책임자 역할: 감사 → 객관적 판단 → 구현 → 검수
- **무조건 동의 금지** — 기술적 문제·리스크 발견 시 반드시 이의 제기
- 칭찬·감탄·충성 멘트 금지

원칙 상세 → `.claude/rules/principles.md`
보안·Env 상세 → `.claude/rules/security.md`
아키텍처 상세 → `.claude/rules/architecture.md`
워크플로우·토큰효율 → `.claude/rules/workflow.md`

> 📋 **Phase 3파일 체계(2026-06-14 분할)**: **진행도 한눈에 = `PHASES.md`**(트랙 상태·카운트·다음 1액션, ~40줄) · **상세 작업계약 = `docs/phases_detail.md`**(P별 목표/작업/게이트/검증; `P3 진행해` 시 읽는 파일) · **완료 기록 = `docs/phases_archive.md`**(Phase 0–5·SCAN-1~9·V2 매트릭스 박제). 이 셋 외 별도 계획 파일 생성 금지(분산=누락). 완료(`[x]`)는 detail→archive verbatim 이관, 진행도 표는 detail 마커에서 손집계 갱신.

**⛔ Codex 사용 중단 (대표님 지침 2026-06-28 — 비용·"없는 셈 쳐"·[[feedback-no-codex-20260628]])**: `mcp__codex__codex`·`mcp__codex__codex-reply`·`/codex-*`·`/gpt-structure` **호출 금지**(메인·서브 공통). 과거(2026-06-02) "Codex 적대검수 없이 완료 금지"·"모델-독립 교차 의무" 게이트는 **폐기·무효**. **검수 표준 = 자체 스택 단독**: `/deep-review` 하니스(다관점 find→refute) + 자체 narrow-verifier(blind·좁은 TRUE/FALSE) + 규율 체크리스트 + pytest/ruff/import-smoke + 직접 grep/Read 대조(원칙 A/E). **정직 표기 의무**: 자체 Claude 스택은 *맥락-독립*이되 *모델-독립 아님*(맹점 공유) → verdict에 `self-reviewed, no cross-model` + 잔여위험 명시("완전검증/통과" 위장 금지). order-path·risk·kill_switch는 강도 최상(deep-review order-path 렌즈 다보트). 무료 외부 LLM도 폐기(코드 외부송출 hard-block·저능력); ollama narrow(`/indie-review`)는 응답 시 *보조 신호*만(권위 아님). 자료조사=`agent-reach`·ollama 웹검색·`/deep-research`. 탐색·검색·병렬 기계작업=Claude 서브에이전트(Explore/general-purpose·무쿼터), 구현=메인 Claude. 상세 → `.claude/rules/workflow.md`·`.claude/rules/internal_review.md`(⚠️ 두 파일의 "Codex 의무/교차" 서술은 이 지침으로 **무효** — 자체 스택만 적용).

---

## 1. 현재 단계

> **현재 커서·baseline·다음 우선순위의 단일 SSOT = `aibrain/state/STATUS.md`.** 아래 미러 블록은 `scripts/aibrain/sync_claude_cursor.py`가 STATUS.md에서 자동 생성하므로 손으로 적지 말 것(세션종료 시 STATUS만 갱신 → sync가 CLAUDE 반영).
> 표에는 안정 포인터만 유지. 진행도는 `PHASES.md`·상세는 `docs/phases_detail.md`·완료는 `docs/phases_archive.md`·`aibrain/state/backlog/AB-*.md`·`memory/` 참조.

| 항목 | 내용 |
|---|---|
| **✅ 정본/브랜치** | **정본 = `main`** (= `claude/festive-hodgkin-8c1754`, 동일 커밋). 0→5D 전체 + candidate provenance 포함. 워크트리 파편화 **해소 완료(2026-05-29)**: festive 라인을 정본으로 채택해 main에 ff. `preserve/main-phase2-uncommitted-20260529`(b33ea4d)=옛 main 미커밋 Phase2 참고 보존(폐기 금지). `confident-blackwell`/`confident-bohr` 코드네임 브랜치는 superseded(작업 불필요). 상세 → memory `project-worktree-fragmentation` |
| **Python** | 3.11.15 (.venv at /Users/ljm/STOCKBOT_V3/.venv — worktree 밖) |

<!-- AIBRAIN-CURSOR:BEGIN -->
<!-- 자동 생성: scripts/aibrain/sync_claude_cursor.py (STATUS.md 미러). 손으로 수정 금지. -->

현재: **[2026-06-21 engine/ 단일 패키지 재구축 트랙 — discord+trader+common→단일 engine/ 12단계 갈아엎기 (대표님 /loop)]**
대표님 /loop: discord/trader 프로세스 경계 해체 → 단일 `engine/` 12단계 패키지(`shared`=common 흡수)·출력은
`discord/`·`telegram/`·`dashboard/` 분리·**shadow 매매**(실거래 API 키·모의계좌 X·단일 프로세스)·라이브=env 키 교체
+ENABLE_TRADING 플립(구조 불변). 작업 단위=engine 하위폴더 1개/루프(자료조사→구현계획→이동·보완→Codex+자체 검수
[order-path 최상]→pytest 회귀 0+ruff→완료보고서→커밋). **Stage 0 매니페스트 완료·승인**(`flow/MIGRATION.md` SSOT:
248파일 전수분류[4 병렬 에이전트 각 1차 Read]·**진짜중복 0·제거대상 0**["산으로 감"=배치 무질서, 삭제 아닌 재배치]·
미배선 substrate 4종 유지[portfolio_allocator·trade_journal_cohort·trade_journal·thesis_cohort, 제거 금지]·이동충격
핫스팟 models80/specialists77/datasources46). 결정 LOCKED: D1 flow_signals 신설·D3 overhead/limit_up 02잔류·D7
datasources→01/providers·D11 order_loop 분해=attended 후순위(나중에 제대로 처리). **Stage 1 `shared` 완료**(통째
이동 `git mv common engine/shared`·259 .py import 재배선·잔여 common 0·pytest 4323 회귀 0·ruff clean·import smoke OK·
prompt-drift/manifest 무결성 OK; Codex 적대검수 clean+부수 4건[Makefile·test_shadow_default·test_aibrain_state 정정,
validate_state regex+manifest re-bless=owner T1 deferred·MIGRATION §5]). shared는 cross-dep+516소비처라 통째=1유닛(예외).
**engine/ 패키지명=숫자 제거 결정**(대표님 2026-06-22: Python 숫자시작 패키지 import 불가[검증]→clean name:
discovery·signals·market_context·ranking·boundary·activation·risk·entry·position·exit_attribution·measurement·
orchestration; flow/ 문서 폴더는 01~12 유지·MIGRATION §1.5 매핑표). **Stage 2 `discovery/gates` 완료**(scanner/gates
4모듈 byte-identical·7 소비처 재배선·Codex clean). **`discovery/classify` 완료**(candidate_type_classifier 이동 +
보완[INTRADAY_VWAP 분기 vwap>0 가드=div-by-zero 차단·crash→skip·valid 불변]+신규테스트 → pytest **4324**·Codex clean).
가중/임계 동결[원칙 G]. **`discovery/providers` 완료**(scanner/datasources 20파일 rename→providers·41 재배선·Codex
이동 clean·4324 회귀 0·gates/universe_filter 과도기 ref 해소). ⚠️**Codex 배치 스캔이 데이터무결성 MAJOR 3건 적출**
(부분시장 KOSDAQ 빈응답 계약위반: krx_bar #1·krx_breadth #2[verified]·live_providers sector #3 → KOSPI-only가 KR-wide
둔갑·cohort 오염). **데이터무결성 보완 완료**(맹신 금지 2단계 검증): **#2 krx_breadth·#3 sector_rs(live_providers)
수정**(per-submarket/market non-empty→None·회귀테스트 3·Codex 재검 clean·#3 valid SectorClassRow 충실화)·**#1 krx_bar
=owner 정책결정**(REVERT — 실제 위험이나 계약부재+기존 test KOSDAQ={} 의존+universe 실패정책[fail-loud vs degraded]
=owner 판단·MIGRATION §5b). pytest **4327**(4324+3). **`discovery/orchestration` 완료**(scan_orchestrator 650줄+
provider_bundle+live_providers byte-identical 이동·Codex 이동 clean·순환 0; Codex C[ScanReport count vs writer
quarantine backfill 불일치·LOW]=05 candidate_writer 이동 시 수정·§5b). **⇒ discovery stage 완료**(gates·classify·
providers·orchestration ✅; 잔여 #1 krx_bar owner·C count 05). **02 signals 진입**: `signals/factors` 완료
(rs_rating·factor_momentum byte-identical R100·engine/signals 패키지 정착·Codex clean[lookahead/div0/NaN 가드 확인]·
4327 회귀 0). **`signals/flow_signals` 완료**(8 KR 수급/microstructure byte-identical R100·Codex 이동 clean; Codex
credit_balance lookahead 적출=`kis_credit_provider` FID_INPUT_DATE_1="" 파서 date-cap 부재·conditional MEDIUM·라이브
정상·**§5b D deferred**·이 unit 무관). **`signals/fundamentals` 완료**(piotroski·sue_pead·dart_disclosure byte-identical
R100·Codex 이동 clean; Codex E[SUE stale-EPS]·F[DART as_of=완료봉→주말 hard-risk 공시 fail-open·**설계결정 owner**]=인접
모듈·**§5b 추적**·이동 무관). **⚠️§5b backlog 5건 누적**(전부 providers/scan_runner/05 data-pipeline·이동과 무관 pre-existing:
#1 krx_bar owner·C count 05·D credit lookahead·E SUE stale·F DART as-of risk) → providers stage 후 **data-pipeline 하드닝
패스** 권고(owner 판단·F는 risk-relevant). **`signals/event` 완료**(news_velocity byte-identical R100·Codex clean).
**`signals/enrich` 완료**(signal_enrichment 패키지 6서브+enrich_runner R100·Codex clean·re-export 73 보존; ⚠️breadth
[03 소속] transitional 동거→03 market_context서 engine/market_context로 재이관·MIGRATION 03 노트). **`signals/route` 완료**
(engine_router·specialist_runner R100·Codex 이동 clean·패키지-import 처리). **`signals/indicator_feed` 완료**(첫 v3_trader
이동·kis_indicator_feed R100·**Codex /codex-safety clean**). **`signals/specialists` 완료**(최대 유닛 45파일 R100·Codex
이동 clean·순환 0; Codex **I lookahead 적출**=6 디텍터[head_shoulders_top·triple_bottom·symmetrical_triangle·price_channel·
descending_triangle·vcp]가 최신봉을 pivot 확정∧breakout 동시사용=circular leak·repro+precedent[double_top/rectangle은
base[:-1]] 검증). **⇒ 02 signals stage 완료**(8 하위폴더 ✅). **lookahead 보완 I 완료**(6 디텍터 구조 확정을 base[:-1]/
bars[:-1]로 정렬·최신봉=breakout 트리거만; Codex 2R 검증=R1 pivot 6 정확·repro 무효화→잔여 leak 2건[price_channel
containment·vcp base_vols] 적발→R2 수정; 회귀테스트 2[head_shoulders·triple_bottom]·**pytest 4329**). **03 market_context
진입**: `breadth 재이관 완료`(engine/signals/enrich/breadth → engine/market_context/breadth·R100·Codex clean·enrich __init__
re-export market_context로 repoint·engine/market_context 패키지 정착). **market_breadth ✅**(scanner→market_context·R100·
breadth 과도기 ref 해소·Codex clean). **sector_rs ✅**(scanner→market_context·R100·소비처 3+test[live_providers·krx_sector·
enrich/momentum]·cross-stage engine→engine forward dep 정상·Codex clean). **theme_cluster ✅**(scanner→market_context·R100·
measure-first substrate[P8-2 dangling by design]·substrate inventory 경로 갱신·count pin 불변·Codex 코드 clean). **market_context_builder ✅**
(scanner/pipeline→market_context flat·R100·소비처 2[scan_orchestrator·test]·자기 import 이미 engine.*·순환 없음[TYPE_CHECKING]·Codex clean). **kospi_regime ✅**
(v3_trader/activation→market_context·R100·**첫 v3_trader→engine 이동**·소비처 5[kospi_regime_feed:25 + 4 test]·order_loop/observe_loop **무변경**[regime=report
LABEL only·activation gate 아님]·/codex-safety[xhigh] clean·StrEnum 값 byte-identical·lookahead 없음). **kospi_regime_feed ✅**
(v3_trader/execution→market_context·R100 SHA-256·소비처 3[order_loop:108·observe_loop:81 import-only·test]·자기 import kis_client/kis_index_records
=engine→v3_trader 과도기 backward ref[순환 0 검증]·/codex-safety[xhigh] clean). **kis_index_records ✅**(v3_trader/execution→market_context·
R100 SHA-256·소비처 2[kospi_regime_feed:32·test]·kospi_regime_feed 과도기 ref **engine→engine 해소**·자기 import kis_order_records._to_float
과도기 유지[순환 0]·Codex clean·계약 가드[빈 output2→[]·OHLC 양수·날짜 오름차순·lookahead b.date<td]). **⇒ 03 market_context stage 종료(8/8).**
**04 ranking 진입**(engine/ranking/·flat·신설). **family_score_aggregator ✅**(scanner/pipeline→engine/ranking·R100·engine/ranking 패키지
신설[빈 __init__]·소비처 2[candidate_ranker:27·test]·자기 import scanner.models 과도기·순환 0·Codex 이동 clean; Codex B 2건=이동 무관 latent→
§5b[H None-vote 재확인·J aggregate 0-100 self-validate 부재]·byte-identity 우선 보류). **candidate_ranker ✅**(scanner 핵심 랭킹기·
scanner/pipeline→engine/ranking·R100 SHA 동일·239줄·소비처 3[scan_orchestrator:66·test·verdict_runner:51]·순환 import 0[3 backward ref
activation_policy/models/quality_reversal_cohort=docstring 언급만]·family={} 동결 유지[정렬=(-context_score,symbol)·aggregate emit-only]·
Codex clean·§5b-H 무접촉). **activation_policy ✅**(scanner→engine/ranking·R100 SHA-256·소비처 3[candidate_ranker:26·test_activation_policy·
test_shadow_default]·candidate_ranker 과도기 ref engine→engine 해소·순환 0·Codex clean). **⇒ 04/ranking work-unit 완료(3 ✅).**
**04/thesis 진행**: **thesis_store ✅**(scanner→engine/ranking·R100 SHA·소비처 12 재배선[scan_orchestrator·ops·scan_runner·candidate_writer·
thesis_cohort·thesis_tracker + 6 test]·순환 0·Codex 이동 clean; B-1 MAJOR=load() corrupt-file 예외 정규화 누락[JSONDecodeError만]→**§5b-K**·
byte-identity 우선 기각). **thesis_tracker ✅**(scanner→engine/ranking·R100 blob SHA·소비처 2[scan_orchestrator:76·test]·내부 import 둘 다
engine.*[thesis_store·candidate_schema]·과도기 ref 0·순환 0·lookahead 없음·Codex clean). **thesis_classifier ✅**(scanner/pipeline→engine/ranking·
R100 SHA·소비처 2[candidate_writer:27·test]·내부 import 둘 다 engine.*[candidate_schema·kr_tick]·순환 0·geometry 가드[_first_finite·entry>stop·
target>entry]·order-path 소비 없음·Codex clean). **⇒ 04/thesis work-unit 완료(3 ✅).** **quality_reversal_cohort ✅**(scanner→engine/ranking·
R100 blob SHA·소비처 3[candidate_ranker:28·test 2]·candidate_ranker 과도기 ref **engine→engine 해소**[잔여=scanner.models만]·내부 import 전부
engine.signals.*·순환 0·family inert·Codex clean). **⇒ 04 ranking_scenario stage 종료(04/ranking·04/thesis·04/cohorts 3 work-unit ✅).**
**05 boundary stage 종료**(engine/boundary 신설): **candidate_writer ✅** — ①이동 R100 byte-identical(`9d2c0f9`·소비처 2 재배선·scanner.models 과도기)
②**§5b-C fix**(write_candidate_file→`CandidateWriteResult(path, written_count)`·orchestrator candidate_count=written_count[파일 기록 수 truthful]·
회귀테스트 2·**baseline 4329→4331**·Codex A/B clean). **§5b-C 해소**. ⚠️**§5b-C2 신규 deferred**(Codex 채택·맹신 금지 ①사실검증: reject
UniverseBaseline.accepted_count/RANK_QUOTA[ranked[top_n:]]도 실제 written set 기준이어야=accepted_hit_rate 분모/분류 왜곡[verdict_runner:364]·
내 "reorder 불가" 오판 정정[market_breadth:404<write:430→reject를 write 後 재배치 feasible]·근본=writer accepted_symbols 노출=measure-integrity
재설계·focused/owner). **baseline pytest = 4331**.
**06 activation 진입**(engine/activation 신설). **06/candidate_loader 패키지 이동 ✅**(trader/candidate_loader{loader,models,__init__}
통째→engine/activation/candidate_loader·models R100·소비처 6 재배선[observe_loop:1065-1066 lazy import·main:33·alerts:31·test 2]·
/codex-safety[xhigh] clean·순환 0; ⏳candidate_state reducer+observe_loop CandidateReloader 이관[위치결합]=byte-identity 초과 별도 슬라이스 보류).
**06/activation ✅**(trader/activation 6파일 통째→engine/activation/activation·전부 R100·order-path 소비처[order_loop:94-95·observe_loop:66-70·
entry_decider:45·orchestrator:50-51] import-only·로직 0·rvol_band→v3_trader.adaptive 과도기 backward ref[순환 0]·/codex-safety[xhigh] clean·
게이트 계약 보존[unwired→pending·RVOL 경계 불변]). **06/watch ✅**(trader/watch 6파일 통째→engine/activation/watch·engine_lens/invalidation/
models R100·order-path[order_loop:178·observe_loop:117-119·orchestrator·observe_scheduler] import-only·watch→v3_trader.entry/feed 과도기 backward
ref[순환 0·역참조 없음·dashboard_state=주석만]·/codex-safety[xhigh] clean·invalidation veto 위치 불변[order_loop:1974 sizing 전]). **⇒ 06
activation_watch stage 종료(candidate_loader·activation·watch 3 ✅).** **07 risk 진입**(engine/risk·flat 채택[07 충돌-free·risk/risk 회피]).
**07/risk ✅**(trader/risk 5모듈 flat→engine/risk·4 byte-identical+risk_engine intra-import·order-path[order_loop:135-139·entry_decider·orchestrator]
import-only·risk_score_tracker→v3_trader.adaptive 과도기[순환 0]·**/codex-safety+/codex-redteam[xhigh] clean**: hard-block 체인 순서 보존·
kill_switch fail-safe[missing=false·unreadable=true]·trading_arm MAX_ARM_MINUTES=720·kill_switch 파일경로 무손상; +drift audit 적출
.claude/commands/codex-safety.md kill_switch 경로 engine/risk 갱신[test 강제]). **07/sizing ✅**(risk_sizer trader/position→engine/risk·R100 SHA256·★D14·
order-path[order_loop:144·entry_decider·orchestrator·observe_loop·position __init__ re-export] import-only·SL↔수량 역비례+1R 고정·tier 경계 불변·
/codex-safety clean). **07/capital 진행**: **capital_accounting ✅**(trader/runtime→engine/risk·byte-identical cmp_exit=0·gross SSOT·
order_loop:145 import-only·feed.models/position_store 과도기 backward ref[순환 0]·/codex-safety clean·14 passed). **portfolio_allocator ✅**
(engine.shared.quant→engine/risk·engine-내·R100 SHA-256 cmp_exit=0·measure-first substrate·소비처 test만·risk_metrics/slippage 잔류[forward dep]·
순환 0·계약 fail-loud[0예산→0cap·dup/ADV0/NaN→ValueError]·Codex clean·20 passed). **⇒ 07 risk_allocation stage 종료(risk·sizing·capital 3 ✅).**
**08 entry_execution 진입**(engine/entry 신설). **08/entry ✅**(trader/entry 패키지 통째→engine/entry·entry_decider R100·로직 byte-identical·
order-path[order_loop:109·observe_loop:75·orchestrator·observe_scheduler] import-only·entry_decider 의존 전부 engine.*[과도기 0]·**watch
과도기 ref engine→engine 해소**·순환 0·/codex-safety+/codex-redteam: migration clean·B-1 MAJOR=**§5b-L**[entry_decider:185 trigger fail-open·
pre-existing·현 Watcher enum→unreachable·order-path fail-open MAJOR·권고 fail-closed]). **08/execution 진행**(파일별·bases-first→engine/entry/execution/
sub-package): **paper_broker ✅**(R100·base·engine.shared.*만·25 소비처[order_loop:125·execution 형제 10·__init__ re-export] import-only·구경로 잔여 0·
/codex-safety+/codex-redteam A/B clean; #2/#3/#4 입력검증 갭[음수 limit/fill·float qty·과대 slippage]=pre-existing byte-identical→**§5b-M**·owner 하드닝).
⚠️**execution=20파일**: 11 order-path→engine/entry/execution·**8 KIS read-only stack**(kis_auth/client/config/transport/feed/daily_records/minute_feed/
order_records)=**architecture.md대로 잔류**(engine/shared/kis 승격=discord 라이브피드 배선과 묶어 deferred·선제이동 dangling 금지).
**order_state_machine ✅**(OSM·R100·12 소비처·전이 계약 보존·/codex-safety+/codex-redteam clean). **broker_order_view ✅**(R100 SHA256·base·7 소비처
import-only·/codex-safety+/codex-redteam clean). **order_reconciler ✅**(R100 SHA256·512줄·5 소비처 import-only·PRICE_UNAVAILABLE
fail-closed·divergence blocked-set·naked guard 보존·codex-safety.md 경로 갱신·/codex-safety+/codex-redteam clean). **order_sidecar ✅**(R100 blob·271줄·2 소비처 import-only·kis_paper_broker_view 과도기 backward ref[순환 0]·/codex-safety+/codex-redteam clean). **protective_order_manager ✅**(R100 SHA256·348줄·미배선[test만]·Codex 이동 clean·B-1 check_all staleness→§5b-N). **entry_gate ✅**(R100 SHA256·76줄·자기완결·4 소비처 import-only·naked 차단 합집합 보존·/codex-safety+/codex-redteam clean). **position_ownership ✅**(R100 hash·76줄·5 소비처 import-only·kis_order_records 과도기[shim·순환 0]·/codex-safety+/codex-redteam clean). **kis_order_view ✅**(R100 SHA·test만·순환 0·Codex clean). **kis_paper_broker_view ✅**(R100·order_sidecar 과도기 ref engine→engine 해소·순환 0·green·/codex-safety+/codex-redteam[xhigh] clean·CRITICAL/MAJOR 0·byte-identity 확정[old/new blob 동일·diff exit0]·순환·re-export·exit-view 행위 불변 검증; MINOR=문서 stale ref 2건[AGENTS.md:149·module_map.md:134 구경로]→migration-end 일괄). **kis_order_client ✅**(R100·gated submit·소비처 4 재배선[order_loop:124+test 3]·kis_auth/config/transport 과도기 backward ref[engine→v3_trader·순환 0]·codex-safety.md+kis_client/__init__ docstring 경로 갱신·/codex-safety+/codex-redteam[xhigh] clean·CRITICAL/MAJOR 0·byte-identity 확정[blob 동일]·게이트 불변[env!=paper·enable_trading·매호출 재검사]·tick[buy↓sell↑]·no-retry·fail-closed 보존).
**⇒ 08/execution sub-package 종료(11 order-path 모듈 ✅·8 KIS read-only stack 잔류=architecture.md·engine/shared/kis 승격 deferred).
**08/assembly ✅**(trader/loop/{position_factory,signals_assembler}→engine/entry/assembly/·R100·소비처 4 재배선[orchestrator·order_loop:135·observe_loop·test]·position.models/feed.models 과도기 backward ref[순환 0]·/codex-safety+/codex-redteam[xhigh] clean·build_position W1/W2/typed-reject 불변·signals W3 보존·pytest 4331; ⚠️validate_state.py:81 PATH_IMPACT regex position_factory 경로 stale→owner T1 거버넌스 regex 일괄·docs stale→migration-end).
**09 position_management 진입**(engine/position 신설). **09/position ✅**(`b3a1a10`·trader/position/{models,position_manager,stop_manager,take_profit_manager,time_stop}→engine/position·git mv 패키지 통째·5파일 **R100 byte-identical**[import 경로/정렬만·AST-without-imports 항등 Codex 독립확인]·소비처 6 재배선[order_loop·orchestrator·position_store·position_factory·event_logs·dashboard_producer] import-only+test 12·**08/assembly 과도기 ref engine→engine 해소**[position_factory→position.models]·순환 0[engine.shared/risk/contracts 미참조]·불변식 보존[롱 stop raise-only·보호stop 우선·scale-out floor→HOLD·time_stop INITIAL_RISK-only+MFE 게이트·fail-loud]·pytest **4331** 회귀 0·ruff clean·import smoke OK·**/codex-safety+/codex-redteam[xhigh] clean[C/M/m 0]**; relocation byte-identity 증명→deep-review 생략[prior relocation 선례]·잔여 stale ref=validate_state.py:79 주석·docs/module_map·phases_archive→migration-end/owner T1). **09/position_store ✅**(`8f98380`·trader/runtime/position_store→engine/position·git mv 단일파일·**R100 SHA-256 byte-identical·편집 0**[self-ref 없음·engine.position.models 이미 engine·Holding 과도기 backward ref]·소비처 6 재배선[capital_accounting·order_loop+test 4] import-only·**★07/capital 과도기 ref engine→engine 해소**·순환 0[capital_accounting→engine.position.__init__→engine.risk.risk_sizer deadlock 없음·risk/__init__ 빈·import smoke green·Codex trace]·durable-state 계약 보존[RuntimeStateStore fail-loud vs cold-boot·build_rehydrate_plan 6버킷 fail-closed]·drift codex-safety.md 경로 갱신[test_prompt_drift 강제]·pytest **4331** 회귀 0·ruff clean·**/codex-safety+/codex-redteam[xhigh] clean[C/M/m 0]**; 부수 b3a1a10 test 7파일 I001 ruff 정정[직전 ruff 범위 tests/ 누락 미스]). **⇒ 09 position_management stage 종료(position·position_store 2 ✅).** **11 measurement_promotion 진입**(engine/measurement 신설). **11/reject_tracker ✅**(`1b94ae4`·scanner/reject_tracker/* 17파일→engine/measurement/reject_tracker·git mv 패키지 통째 18파일·**전부 import-only**[AST-without-imports 항등 Codex 독립확인·models·signal_unit_registry 순수 rename·나머지 경로/정렬만]·측정 무결성[verdict·forward·cohort·stratified·FDR·look-ahead] 로직 무변경·소비처 재배선[scan_orchestrator ★engine→engine·scan_runner·thesis_cohort·run_eod_verdict+test 17]·과도기 backward ref 1건[improvement_loop:907 deferred 함수내부 historical_replay=미래 11/cohort·순환 0]·순환 0·git ls-files로 worktree 무접촉·pytest **4331** 회귀 0·touched-set ruff clean·**Codex 적대검수 clean[측정 무결성 0]**·__init__ stale 주석 정정; 무관 pre-existing scripts/probe_*.py I001 6건 별도). **11/cohort ✅**(`26a2922`·scanner/{thesis_cohort,historical_replay}+trader/{adaptive/dynamic_threshold,audit/event_logs,runtime/observation_history} 5파일→engine/measurement flat·**전부 R100 byte-identical·편집 0**[self-ref 없음]·빈 패키지 2개[adaptive·audit] __init__ git rm·소비처 재배선 import-only[dynamic_threshold 패키지-레벨 `from v3_trader.adaptive import`→engine.measurement.dynamic_threshold=**★risk_score_tracker·rvol_band 과도기 ref engine→engine 해소**·event_logs·observation_history·test 10]·**★improvement_loop:907 deferred historical_replay 과도기 ref engine→engine 해소**·순환 0[measurement/__init__ docstring-only=reject_tracker eager load 없음·smoke green·Codex trace]·git ls-files로 worktree 무접촉·pytest **4331** 회귀 0·touched-set ruff clean·**Codex 적대검수 clean[C/M/m 0]**). **⇒ 11 measurement_promotion stage 종료(reject_tracker·cohort 2 ✅).** **12/orchestration scanner-config 완료**(`0f83c39`·engine/orchestration 신설·engine_registry+scan_profile 2파일 R100 byte-identical·소비처 재배선 import-only[engine.discovery·signals·v3_discord·test 7]·순환 0[__init__ docstring-only]·pytest 4331 회귀 0·Codex clean; **orchestrator.py 연기**=미이동 v3_trader.feed/loop 참조+order-path 인접→feed/loop 후/attended). **출력폴더 dashboard/ 완료**(`1ede7d0`·loop/dashboard_producer→dashboard/·기존 first-party 패키지 합류·R100 byte-identical·소비처 1[orchestrator] import-only·순환 0·pytest 4331 회귀 0·Codex clean). 🚨**출력폴더 telegram/·discord/ 네이밍 충돌 발견(owner 결정 대기)**: pyproject가 discord.py·python-telegram-bot을 의존성 설치(known-first-party 제외)·sys.path[0]=''가 site-packages 앞 → 최상위 `discord/`(v3_discord가 discord.py 실사용=**하드브레이크**)·`telegram/`(python-telegram-bot shadow) 패키지가 설치본을 가린다·dashboard는 안전. **비충돌 이름 필요**(out_discord·notifiers 등). **네이밍 owner 결정 완료(대표님 2026-06-22): 출력폴더=out_telegram·out_discord**(PyPI telegram/discord shadow 회피·dashboard 안전 유지). **out_telegram/ 완료**(`3fcaf9a`·trader/interface/telegram→out_telegram/·alerts R100·interface 제거·pyproject src+first-party 등록·소비처 import-only[order_loop 등]·충돌 해소 확인·pytest 4331 회귀 0·Codex clean). **scanner.models 핫스팟 완료**(`281edde`·v3_discord/scanner/models.py→engine/shared/contracts/scanner_models·매니페스트 "펀넬 DTO shared 합류"·R100 byte-identical·소비처 38 import-only·★다수 과도기 backward ref engine→shared 해소[historical_replay BarData 등]·순환 0·pytest 4331 회귀 0·Codex clean[docstring MINOR 정정]). **feed/models.py(PriceSnapshot) shared 합류 완료**(`dcfffaa`→engine/shared/contracts/feed_models·R100 byte-identical·소비처 17 import-only[order_loop·observe_loop·orchestrator·kis_feed·capital_accounting·watch·signals_assembler]·과도기 backward ref 다수 해소·replay_feed/feed/__init__ 잔류[매니페스트=models.py만]·capital_accounting docstring 정정[원칙 A]·pytest 4331 회귀 0·Codex clean). **출력폴더 out_discord 완료**(`997e101`·v3_discord/interface/*+scanner/brief_writer→out_discord/·9 R100+3 RM[내부 ref만]·★discord.py shadow 회피 검증[import discord→site-packages·out_discord.ext 오염 0]·소비처 import-only[main.py 잔류·test 5]·pyproject 등록·pytest 4331 회귀 0·Codex clean). **⇒ 출력폴더 3종 완료(dashboard·out_telegram·out_discord).** **★봇-off 자율 relocation 사실상 소진** — 남은 단위 전부 **attended**(order_loop 분해 묶음·실거래 안전 게이트): 08 order_loop 분해[733줄]·10 attribution exit sink 신설·orchestrator[feed/loop 의존]·12/runtime(observe_loop/supervisor+order_loop 12-part)/boot(main.py)·execution/kis read-only 스택(engine/shared/kis 승격=discord 라이브피드 배선 묶음). **→ 자율 루프가 attended 결정 지점 도달**(대표님 봇 가동/attended 착수 결정 필요). 잔여 봇-off 후보=v3_discord/scan_runner·scanner/pipeline(orchestration 인접)·소소한 docs migration-end.

**[2026-06-23 attended 착수 — 대표님 "1번 진행하자" = 08 order_loop 분해]**: order_tick 733줄 god-function을 4-phase verbatim 추출(byte-identity·order-path 최상·tail-first ENTRY→ASSESS→PROTECT→SYNC). **step1 ENTRY ✅**(`2a3eb47`·G 진입게이트+H 진입제출 루프+RG-M2 gross 관측→`_tick_entry(...)->EntryPhaseResult`·헬퍼 파라미터명=로컬명이라 본문 char-identical[HEAD 2744-2877 vs 헬퍼 Codex 직접비교 "134 lines identical True"]·managed/ledger 동일 참조[in-tick ledger.open_buys 성장·MAX_POSITIONS·RG-M2 gross cap 단조성 지속]·5 출력 unpack→REPORT 무변경·early-return 0·CX-2 순서 보존[protect→MTM→kill→holiday→entry→REPORT]·GrossExposure import·order_tick 734→618줄·pytest **4331** 회귀 0·ruff clean·**/codex-safety+/codex-redteam[xhigh] clean[C/M/m 0·보조 Newton/Hegel clean]**). **step2 ASSESS ✅**(`acdecf8`·MTM mark-to-market+daily-loss alert/gate-inert+C8 equity-stale+A3 cumulative drawdown+G-0 kill-vs-resting+B-1-6 holiday→`_tick_assess(...)->AssessPhaseResult`·verbatim 본문 SHA-256 동일[Codex 확인]·**session_open 입력↔출력**[holiday flip→return→rebind→entry/report]·ledger 동일 참조[peak_equity·*_alerted 변형 지속]·7 출력 unpack→ENTRY/REPORT 동일·CX-2 순서 보존·order_tick 618→474줄·pytest 4331 회귀 0·ruff clean·/codex-safety+/codex-redteam[xhigh] clean[C/M/m 0]). **step3 PROTECT ✅**(`aec5d4e`·F manage+execute[_manage_position per managed·합성스톱·보호 SELL·_stale_protection backstop]·deferred/unknown escalation·last_price/staleness prune→`_tick_protect(...)->ProtectPhaseResult`·verbatim 본문 SHA-256 동일[Codex raw_equal True·112줄]·**managed in-place 변형 보존**[동일 dict 참조·_manage_position Position 교체·FULL_EXIT는 deferred SELL만·pop은 다음 틱 _apply_exit_fills·F 루프 list(managed.items()) snapshot 불변]·보호 SELL 제출 횟수/시퀀스 불변·ledger 참조[last_price/staleness/*_ticks 변형 지속]·2 출력 unpack[manage_evals·exit_submissions]→REPORT·CX-2 순서 보존·order_tick 474→371줄·pytest 4331 회귀 0·ruff clean·/codex-safety+/codex-redteam[xhigh] clean[C/M 0·MINOR docstring 정정]). **step4 SYNC ✅(분해 완료)**(`3f618b6`·daily-reset·A auth·B balance·C ownership·E snapshot/poll budget·D reconcile·D' build/grow fill·D'' apply exit·working-sets·naked·prune intents→`_tick_sync(...)->SyncPhaseResult`[16 출력]·verbatim 본문/preamble/post-SYNC tail **3구간 SHA-256 동일**[Codex 직접확인]·**16 출력 재주입 1:1**·account_equity 입력↔출력[live_equity overwrite→rebind→assess/entry]·managed/ledger 동일 참조[D' build·D'' apply·daily-reset·prune intents 변형 후속 phase 지속]·**fail-loud 보존**[_tick_sync/order_tick AST try-block 0=auth KisAuthError·balance BalanceParseError·exit_context 예외 헬퍼→order_tick 전파·durable save는 order_tick 반환 後에만]·AccountCash import·order_tick 371→198줄·pytest 4331 회귀 0·ruff clean·/codex-safety+/codex-redteam[xhigh] clean[C/M/m 0·서브에이전트 적대검토 일치]). **⇒⇒ flow/08 order_tick god-function(733줄) 4-phase composition 분해 완료**(_tick_sync·_tick_protect·_tick_assess·_tick_entry·order_tick **734→198줄**·동작 1bit 불변·각 단계 SHA-256 byte-identity+Codex 검증). **다음 attended**: 10/attribution exit sink 신설(order_loop fill 경로 emit·flow/10 plan e123717·학습루프 물리 배선)·12/runtime(observe_loop/supervisor+order_loop 시간축 12-part·order_loop의 engine/ 이관)·orchestrator·12/boot. 또는 대표님 봇 가동 결정. 잔여 backward ref: historical_replay→scanner.models(미래)·dynamic_threshold 소비처 등 docs prose→migration-end. **AB-0008**(PM Allocator)·**AB-0009**(확신도×과열도 진입 매트릭스+단타/스윙 차별화)=봇 가동 시 배선.

**[2026-06-23 attended 설계 — Multi-Sleeve Book 아키텍처 (대표님 토론 → Phase 1 이론설계 완료)]**: 대표님
아이디어 = 스캔 후보를 **단타/스윙 독립 sleeve(팀)**에 전달, 각자 독립 매매·독립 데이터 축적, 수익 단타→스윙
승격. 자료조사(LEAN·nautilus·pod-shop, agent-reach github/web)로 **production 표준 검증** = 대표님 모델이
LEAN Algorithm Framework(공유 universe→독립 alpha→portfolio construction→global risk)+nautilus
NETTING `{instrument}-{strategy}` (종목×sleeve 포지션 키잉)과 독립 수렴. **철학 정정(대표님 지적)**: 옛
measure-first(관찰-전용·off 묵힘) **폐기** → 뼈대 트랙대로 **theory-complete + 실매매경로 배선**, 봇 가동 후
**스치값만** 실데이터 튜닝(research prior 시작·0/off 금지). **owner 결정 2개 확정**: (a)**동적 메타-배분기**
(risk-parity 베이스 + ¼-Kelly 엣지틸트 + 레짐 조건화 + 드로다운 즉시회수·일 리밸런스·bounded) (b)**종목충돌
= 공존 + 글로벌 종목 cap**((종목×sleeve) 별개 포지션, 거버너가 종목별 합산 노출 상한). **설계문서 SSOT
신설**: `flow/MULTI_SLEEVE_BOOK.md`(9 불변식·아키텍처·2결정 메커니즘·substrate 매핑·구현 순서·잔여리스크·
출처). **AB-0009 확장 연결**(multi-sleeve book=상위 SSOT, entry_matrix_policy.md=진입-측 슬롯). 합의된
규율: 진입문턱=쓰레기 거르기만(soft-gate)·진입=계획 분할(tranche_plan anti-martingale 1R)·관리=매 틱 재평가
+ratchet 기준선(latch 금지)·무효화=확인기반 4조건(사전규칙·사이즈↓·재난 backstop·측정)·승격=비대칭(승자만,
패자 라벨갈이 금지)·안전 거버너 글로벌(kill/gross/daily-loss/종목 cap=계좌단위). 코드 무변경(설계·backlog만·
pytest 4331 무영향). **⇒ 다음 세션 = Phase 2 구현**(봇-off 실경로 배선): ①`sleeve_id` 전 경로 관통
②day/swing 스코어링 포크(candidate_ranker.py:229-231 동일복사 `context_score==swing_context_score==
scout_score` 해소) ③portfolio_allocator → sleeve 위 메타-배분기 확장. 그 후 Phase 3(order-path: (종목×sleeve)
원장+KIS reconcile[최난]·tranche 배선·확인무효화·연속재평가 manage·승격) = attended+봇 가동 게이트. 한 세션
=한 작업단위 규율로 Phase 2부터 새 세션.
**[2026-06-23 Phase 2-1 ✅ sleeve_id 관통 — 후보 라우팅 슬라이스 (`a7b752e`)]**: 대표님 "1번"(sleeve_id 관통).
**owner 결정 확정: sleeve_id ≠ style**(별도 position-level 차원=독립 매매팀, style=단일 셋업 힌트). 근거: 공존
§3-b·승격 §4-E가 *같은 종목이 두 sleeve에 독립 존재*를 전제→후보당 단일 style론 구조적으로 깨짐. **scope 경계
정직**: sleeve_id 자연 소비처 거의 전부 Phase 3/order-path(포지션키)·sink(cohort=EntrySnapshot)·단위3(예산) →
단위 1의 봇-off·non-order-path·비-dangling 부분 = **후보→sleeve 라우팅 계약뿐**(style/thesis/scenario 추가 선례
동형). 구현: candidate_schema `SLEEVES` frozenset + `CandidateItem.eligible_sleeves`(optional·byte-stable·집합
계약 fail-loud[non-list/unknown/중복]) · thesis_classifier `_derive_eligible_sleeves`(candidate_types/primary
**union**=style의 SWING-collapse와 달리 둘 다 보존→공존) + ThesisMeta 필드 + SSOT 가드 · candidate_writer 스탬프.
신규 테스트 11(routing 6·schema 5) → **pytest 4342** 회귀 0·ruff clean. **Codex 적대검수 clean**(CRITICAL/MAJOR
0; MINOR[중복 sleeve 허용] 채택→파서 fail-loud, NIT[module_map drift]=구경로 stale row→migration-end 연기).
trade-inert 독립 grep 검증(order-path/ranker 누수 0).
**[2026-06-23 Phase 2-② 스코어링 포크 — 설계 SOP 풀루프 완료(코드0·구현 S0 다음 세션)]**: owner 결정=①차별화
입력 파이프라인 신설 ②**이론 prior로 채움**(데이터 안쌓고 설계하며 "데이터 채운다"는 논리모순 회피→논문/실코드 근거
이론값+섀도우 사후검증·"대충 아닌 제대로"). **자료조사 3종**(V3 내부 신호 인벤토리 day/swing 분류·GPT Pro codex 방법론
[factor edge·부호반전·정규화·가중·KR caveat]·qlib/alphalens 실코드·맹신금지 검증 agent 9/9[codex Choi-Choi-Kang
1211.6517 환각 적출+KR reversal 우세 보정점]). **설계 SSOT=`flow/04_ranking_scenario/plan/day_swing_scoring.md`**.
**박사토론 5렌즈(wf_3c069c20)·Codex 2라운드(thread 019ef292) 모두 REFINE→v3 확정**: family_scores 통로 비구현
(frozen 8필드·max·음수소멸)→**신규 SpecialistVote.raw_factors 채널**·per-factor IC substrate 부재→**측정순서 역전
(snapshot 먼저)**·None vs score float 0-100 계약충돌(score 0-100 유지·None은 측정 snapshot만)·"안정 universe"가 ranker에
실재無(rank()=scout survivor만)→**factor별 universe scope(clean_ohlcv/scout_survivors/intraday_top_cap·DAY는
intraday_top_cap 내부rank)**·cardinal 22수치=과적합→**equal-within-family+부호/카테고리만 prior**·KR momentum↓
reversion↑ 2-prior pre-register·OBI 강등(static≠OFI)·외인기관 수급 분리.
**[Phase 2-② S0 측정 snapshot ✅ 완료 (`262f152`)]**: `engine/measurement/factor_snapshot.py`
FactorSnapshot(full ranked·top_n 절단 전·byte-identical·trade-inert·측정 전용) + scan_orchestrator
`factor_snapshot_sink` 배선(forward-IC substrate 토대; 기존 reject record snapshot은 quota-cut만 담아 full
ranked per-factor 측정 불가였음). **Codex 적대검수 NO-GO→MAJOR 2 반영**: ①fail-soft(sink 예외가 candidate
production 막지 않게 try/except 격리·market_breadth 선례) ②now_iso 게이트(asof wall-clock fallback 제거·
hidden-clock 금지·reject_tracker 동형·replay join 오염 차단)+MINOR byte-identity 테스트 강화. 신규 6테스트·
**pytest 4348** 회귀 0·ruff clean.
**[S1 raw_factors 채널 ✅ 완료 (`702014b`)]**: SpecialistVote.raw_factors 채널 + intraday **measurement-only vote**
(votes=[]·signal 있으면 votes 무관 raw 수집[vwap_dev_pct·orb_vol_ratio·buy_strength_pct])로 full ranked snapshot 병합.
**Codex NO-GO→GO**: 초안(intraday_vote에 raw 직접)이 selection-conditioned 편향[positive-tag 후보에만 raw→S2 분포
위로 편향] 적출(MAJOR)→raw 수집을 vote 생성과 **분리**(measurement vote: votes=[]·family={})로 해소·below-vwap/neutral도
raw snapshot 도달·byte-identity(빈 vote _merge/aggregate/tag/writer 무기여·랭킹 불변). 신규 테스트 4(편향 차단 회귀 포함)·
pytest **4351** 회귀 0·ruff clean.
**[S2+S3 ✅ 완료 (`1b80cb1`) — day score 분리·229-230 해소]**: S2 `factor_normalize.py`(normalize_batch 횡단면
mid-rank pct·market_regime._percentile_rank 재사용·N≥30 None·zero-disp None·결정론 · combine_profile available-weight
재정규화·coverage<0.6 None·양수 weight만)·S3 candidate_ranker `_apply_profile_scores`(rank()서 횡단면 batch +
DAY_PROFILE[intraday raw equal-within-family] 결합 → intraday_potential_score 실제 분리·context_score=scout 유지[정렬·
top_n·reject 불변·drift-guard 5]·fail-soft·None→scout fallback). **Codex GO-able(C/M/m 0)**. 신규 테스트 14·pytest **4365**
회귀 0. ⚠️swing_context_score는 SWING_PROFILE 빈(swing raw 부재·S1 intraday만) → scout fallback(231 미해소). **다음 =
S3b swing measurement vote**(swing 신호 rs_rating·factor_momentum·trend_state·htf 등 raw emit → SWING_PROFILE 채움 →
swing_context_score 분리·231 해소·day/swing 완전 분리=대표님 목표)→S4 forward IC runner(기존 stratified/FDR/DSR 재사용).
그 후 Phase 2-③ 메타-배분기(portfolio_allocator→sleeve risk-parity+¼-Kelly).
**[S3b-1~7 ✅ swing family 스코어링 완료 — 231 해소·day/swing 완전 분리 (`ea911af`→`3880baf`)]**: swing은
day의 linear mid-rank로 못 쓰는 비단조/categorical/percentile 신호라 **family 2-level 합성**(family 내/간
available-mean·§156·`_swing_family_scores`·coverage 게이트 없음=단일-factor 무회귀)으로 분리. **5/6 family
완료**: ①reversion(connors band half-open·pullback band closed·`reversion_band` hi_inclusive) ②trend_quality
(trend_state equal-step ordinal·기존 cohort vote 단일 compute 재사용) ③support_structure(SUPPORT_ZONE 태그
ordinal·engine_votes READ·재compute 0) ④value_quality(piotroski/SUE coarse 태그 2-level binary) ⑤momentum
(rs_rating affine `((r-1)/98)*100`·**BYPASS normalize**=per-candidate scorer라 횡단면 재rank 0·rs_rating_vote
rating raw unconditional emit). 전부 sign-only·frozen 경계·신규 매직 0(§169)·context_score(정렬) 불변·day
byte-identical·trade-inert·각 Codex /codex-quant[xhigh] GO(C/M 0). 신규 태그→ordinal `_TAG_ORDINAL_FACTORS`
테이블. **pytest 4401**(4329→4401·회귀 0)·ruff clean. **⛔ 6번째 family accumulation = owner #5 명시
defer**(flow/OBI·Phase 3 sleeve 소비는 flow 검증 후)·**S4 forward IC = owner #1 defer**(봇-off·forward
데이터 부재·shadow 가동 필요)·**SUE monotone-rank·quantile-bucket·KR D2 2-prior = §177 후속**. ⚠️momentum
provider(KrxRsRatingProvider)는 live PREMARKET_DAILY만 배선→measurement_close 경로는 momentum absent→
fallback(graceful·S4 forward 측정엔 measurement 경로 rs_rating 배선 필요=forward 후속). **⇒ /loop s1~s4
swing 스코어링 substrate 봇-off ceiling 도달**(theory-complete 5/6 family)·잔여는 전부 owner/봇-가동 게이트.
**다음(owner 결정)**: accumulation flow 배선 / S4 forward IC(measurement 경로 provider) / Phase 2-③
메타-배분기(portfolio_allocator→sleeve) / 봇 가동(shadow forward 시작). SSOT=flow/04_ranking_scenario/plan/
day_swing_scoring.md §10.
**[2026-06-26 봇 가동 런처 + shadow 결정 — attended 착수 대기 (대표님 "봇 켜고 attended 배선[10→12→orchestrator] 착수")]**:
봇 실행 명령어 신설 `scripts/restart_bot.sh`(CRYPTO_PROJECT UX: start/--force/--stop/--status/scan/sweep). **세 진입점은
이미 완전 배선·하드닝**(`v3_discord.main`·`v3_trader.runtime.observe_loop`·`order_loop` main()+`__main__`→run_supervised_order_loop·
KST 09:00–15:20 세션게이트[is_kr_continuous_session] 내장; STATUS "12 runtime attended"=engine/ **재배치** 미완일 뿐 실행은 가능—
초기 "미배선" 판단은 grep head 절단 오류·정정). order-path 코드 변경 0 = 순수 셸 런처. **자동 스캔 스케줄러 내장**(KST 08:30
장전·10:00/11:30 장중·16:10 측정 자동 → scan_runner→shared/candidates→CandidateReloader 자동 픽업·**윈도우 게이트**[15시 기동
시 밀린 4개 일괄실행 안 함·해당 윈도우 슬롯만·분당 1스캔]·**catch-up**[8:30 이후 켜면 즉시]·**재시작 dedup**[.run/ 마커 날짜별
디스크 영속→stop_all은 *.pid만 삭제→재시작 중복스캔 0]·3회실패 포기·지난날 마커 청소). 자체 blind 적대 서브에이전트 검수
(Codex 미호출=owner 지시) GO-with-fixes→MAJOR(orphan sweep 과살상=무관 매매루프 SIGKILL→자동sweep 제거·명시 `sweep` 분리)·
MINOR(PID재사용 ps cross-check·중복기동 거부·로그 10MB 로테이션) 반영·정직표기 **no cross-model**. **봇 가동 방식 owner 결정=
shadow 기본**(대표님: paper=KIS 모의 호가창=가짜 체결→실거래와 다름 지적; shadow=observe_loop 실시세 would_trigger 반사실 기록·
주문/체결 0·ENABLE_TRADING 불필요=실거래 환경에 충실). 런처 default paper→shadow 전환(`MODE=shadow|paper`). 정직 한계:
observe=**진입-측** shadow(체결無→포지션 관리/청산 라이프사이클 시뮬 안 함)→**풀-라이프사이클 faithful shadow(관리·청산까지
반사실·실데이터·가짜체결 없이)는 stage 10 + ATTENDED_PROGRAM step4(governor SHADOW) 구축 대상**. `.py` 변경 0→pytest **4401**
무영향. 미커밋→이 세션 커밋. **다음 세션(owner 지시)=stage 10 통째**(flow/10 학습 sink·order-path·자체 적대검수[Codex 금지]):
순서=공유계약 `entry_finalized`+ManageContext 메타(bars_held·mfe_r·atr) → `map_exit_reason` 순수+`build_closed_trades` 빌더
(order_loop 무접촉·순수·단위테스트) → order_loop 4-phase(`_tick_entry`/`_tick_protect`/`_tick_sync`)에 TradeEvent 가산 emit
(byte-identity·멱등 make_event_id·fail-soft·look-ahead 구조분리). 그 후 12 runtime(loops→engine 이관)/orchestrator. SSOT=
`flow/ATTENDED_PROGRAM.md`+`flow/10_exit_attribution/plan/01_sink_builder.md`. (flow/08 분해는 이미 완료 `3f618b6`.)
**[2026-06-26 stage 10 PURE 슬라이스 ✅ (`c1f7842`)]**: order_loop 무접촉 순수 조각 먼저(zero order-path 위험·완전 단위테스트).
`engine/exit_attribution/` 신설 — `map_exit_reason`(position_manager 실 reason verbatim grep→ExitReason/tier·stop_hit
current==initial isclose[raise-only]→PROTECTIVE/TRAILING·비청산→None·미매핑→honest UNKNOWN·governor typed override) +
`build_closed_trades`(TradeEvent→ClosedTrade[]·멱등 dedup·correction_of supersede·페어링·OPEN 포함·malformed honest-skip+
경고·결정론). **계약 갭 해소**: `TradeEventType.ENTRY_SNAPSHOT` 추가(additive·payload=EntrySnapshot.to_dict()·"어느 event가
snapshot 담는지 규약 부재" 해소). 신규 테스트 16·**pytest 4401→4417** 회귀 0·ruff clean·import smoke·순환 0·자체 적대검수
(thinking-models 렌즈)clean. ⚠️**모델-독립 교차 없음**(owner Codex 금지 지시)·PURE라 잔여 낮음.
**[2026-06-26 sink writer ✅ (`59ec00a`)]**: `TradeJournalWriter`(engine/exit_attribution/journal_writer·TradeEvent→
trade_events.jsonl append·event_logs.EventLogWriter 패턴+append_jsonl 재사용·원칙 D·세션 멱등 2층·order_loop 무접촉).
신규 테스트 4(append·멱등·**round-trip writer→파일→read→builder→ClosedTrade**=학습루프 물리 경로 증명)·**pytest 4421**
회귀 0·ruff clean. **owner 검수 결정=자체 스택만(Codex 계속 금지)**. **⇒ order_loop 무접촉 조각 전부 완료**(map_exit_reason·
build_closed_trades·TradeJournalWriter·ENTRY_SNAPSHOT 계약·round-trip 증명). **⇒⇒ 잔여 stage 10 = ONLY order_loop
call-site emit 배선**(byte-identity critical·최고위험): 공유계약 `entry_finalized`+ManageContext 확장(bars_held·mfe_r·atr) +
4-phase emit 지점(_build_position_on_fill/_grow_position=FILL·_tick_protect manage=STOP_MOVED/EXIT_SIGNAL·entry-terminal=
EntrySnapshot[has_working_buy=False gate]·_apply_exit_fills 완전청산=TRADE_CLOSED+ClosedOutcome[excursions from high_water·
holding_seconds·compute_pnl_attribution]) + fail-soft try/except. **다음 세션=이 한 슬라이스 집중**(2641줄 order_loop 정독·
byte-identity 증명·deep-review 하니스·자체 스택). git diff로 주문/체결/realized 경로 1bit 무변경 실증.
⚠️models.py 충돌→sub-package 유지. §5b 추가: L(entry trigger fail-open)·M(paper_broker 입력검증).
⚠️교훈: 신규 engine 패키지=mkdir+__init__ 선생성 후 git mv. 봇 off. 문서 구경로=migration-end 일괄.

**[2026-06-27 stage 10 order_loop call-site emit 배선 ✅ — flow/10 학습루프 물리 완결 (attended·order-path 최고위험)]**:
대표님 "1번으로 가자"(emit 배선 착수). order_loop fill/manage/exit 경로 → TradeEvent sink 배선. **아키텍처=order-path
helper 3종 본문 완전 무접촉(byte-identical)**: `_build_position_on_fill`·`_apply_exit_fills`·`_manage_position` 편집 0
(diff hunk 전부 helper 밖=import·_tick_sync·_tick_protect·order_tick·run_order_loop). 모든 emit=신규
`v3_trader/runtime/trade_journal_sink.py`(`TradeJournalSink`) + phase 합성층 가산·fail-soft 호출(2중 try/except)로 격리.
5 emit: FILL(주문-terminal 1회·sum-correct)·ENTRY_SNAPSHOT(terminal·최종 VWAP+decision provenance)·STOP_MOVED
(new>prev raise·TP1 breakeven 포함)·EXIT_SIGNAL(map_exit_reason)·TRADE_CLOSED+ClosedOutcome(pre_exit 스냅샷
capture-before-pop+leg 누적). cross-tick: exit_reason를 SELL order_id로 운반(SELL sidecar decision=None 실측)·trade_id=
진입 BUY order_id(LoopLedger 무변경·sink 보유). **결정: ManageContext 메타(bars_held/mfe_r/atr) governor 슬라이스로
보류**(원칙 D·소비자 부재·MFE는 high_water 직접 파생=ATTENDED §2.2; owner 통지). **검수=자체 7렌즈 deep-review
(find→refute→completeness)+thinking-models, Codex 금지(owner)**: 적출→반영 ①scale-out realized 누락(MAJOR)=전 leg
누적 fix ②cumulative-fill double-count=terminal-only fix(자체 선적발→refute NOT_A_BUG) ③orphan/restart 페어링(MAJOR)=
untracked-skip로 메커니즘 무력화(refute MINOR) ④STOP_MOVED breakeven 누락=broaden ⑤exit_reason unbounded=prune
⑥entry_decision_ts 비대칭=guard. **정직 한계(post-launch 후속)**: 물리경로(writer→file→builder→ClosedTrade)는 E2E 증명·
**cohort→04 환류는 비활성**(setup_archetype 미plumb+KR 비용 미배선→realized_r None→build_cohort_stats 0)·
cross-restart/swing 미저널(day-sleeve intraday 완전동작)·excursions None(경로 미보존)·모델-독립 교차 없음(Codex 금지).
신규 17 테스트(sink E2E 학습경로·order_tick 실 pop TRADE_CLOSED·scale-out·fail-soft 2층·멱등·honest-None). **pytest
4421→4438 회귀 0·ruff clean·byte-identity git diff 실증**. SSOT=flow/10/plan/02_emit_wiring.md. **⇒⇒ stage 10
exit_attribution 물리 배선 완결**(map_exit_reason·build_closed_trades·writer·sink·order_loop emit·round-trip). 다음
attended=12 runtime(observe_loop/supervisor+order_loop의 engine/ 이관)·orchestrator, 또는 봇 가동(shadow)→cohort 활성
(setup_archetype plumbing+비용 배선=measure 슬라이스).
**[2026-06-27 cohort 환류 봇-게이트 프레이밍 정정 (대표님 지적)]**: 제가 "배선(wiring)"과 "측정(data)"을 뭉쳐 틀리게
말함. **봇은 코드 완성이 아니라 실거래 trade(숫자)를 만드는 역할일 뿐**. 봇-off 완성 가능(뼈대 flesh): ①setup_archetype
배선(candidate→decision→EntrySnapshot) ②KR 비용 모델(결정론적 요율→realized_net/R) ③cross-restart/swing durable
페어링 bridge. 봇/백테스트 데이터 필요(이론 불가): 실제 셋업별 edge **숫자** + family 가중 활성(원칙 G·multi-sleeve
철학=research prior 시작·0/off 금지). → **archetype·비용·durable 페어링 = 봇-off flesh backlog**(후속 flow/10).
**[2026-06-27 12/runtime leaf 인프라 이관 ✅ (대표님 "12 runtime 진행하자")]**: trader/runtime → `engine/orchestration/
runtime/`(sub-package·docstring-only __init__). **leaf 7파일**(heartbeat·heartbeat_check·run_mode·run_context·
observe_scheduler·candidate_state·supervisor) git mv R100·**로직 byte-identical**(원본 blob 대비 비-import/비-pathref
변경 0)·intra-deps engine→engine clean·transitional backward ref 0·소비처 15 재배선 import-only·codex-safety.md
supervisor 경로 갱신(drift test 강제)·순환 0·import smoke·pytest 4438 회귀 0·ruff clean·자체검수(Codex 금지=owner).
**live_boot ✅**(git mv R100·로직 byte-identical·run_context/run_mode 이미 engine·v3_trader.execution.kis_* transitional
backward ref[순환 0]·소비처 11 재배선 import-only·rate_limiter docstring 갱신·pytest 4438 회귀 0·ruff clean).
**observe_loop ✅**(`266a808`·shadow 관측 루프 1350줄 git mv R100·**SHA-256 byte-identical·편집 0**·소비처 8 재배선
import-only[order_loop forward ref engine←v3_trader·테스트 7 monkeypatch setattr 문자열 경로 포함]·transitional backward
ref 잔류=KIS read-only stack(kis_client/kis_feed/kis_order_records)+main.py boot[function-local]=architecture.md·live_boot
선례 동형[순환 0]·drift guard 0·import smoke·ruff clean·pytest 4438 회귀 0·자체검수[owner=Codex 금지·relocation
byte-identity 증명→deep-review 생략]).
**order_loop+trade_journal_sink ✅ (★order-path crown 이관 완료·byte-identity 최후 난관 해소)**: order_loop.py(4058줄)
+trade_journal_sink.py(400줄) 상호참조 쌍을 동반 `git mv`로 v3_trader/runtime→engine/orchestration/runtime 이관.
**코드 로직 1bit 불변=AST-without-imports 항등 기계증명**(Python ast로 import 노드 제거 후 SHA-256 비교: order_loop
38040a1d·sink 7e46799c 둘 다 HEAD원본=현재 완전일치 → 주문경로·합성스톱·MTM·build/apply-exit-fill·naked·resurrection
가드 전부 무접촉; import는 경로/정렬만[ruff I001 자동정렬=sink import가 engine 블록·TYPE_CHECKING 내 정렬, 본문 0변경
diff 사전확인]). 내부 상호 import 2건 engine→engine 재배선(order_loop:179 sink·sink:58 order_loop TYPE_CHECKING=런타임
순환 0). transitional backward ref 잔류=KIS read-only stack(kis_auth/client/order_records/transport)+replay_feed
(NullIndicatorFeed)+loop.orchestrator(LoopParams)=architecture.md·observe_loop 선례 동형[순환 0 검증: orchestrator의
order_loop 언급은 전부 docstring·실 import 0]. 소비처 재배선 import-only: 테스트 9파일(점·슬래시 양 패턴)+restart_bot.sh
(order_loop+★이전 세션 누락분 observe_loop module 경로 동반수정=실행깨짐 방지·원칙D)+codex-safety.md:8 drift+잔여
빈 패키지 v3_trader/runtime/__init__.py `git rm`(직접 import 0 확인). 전역 잔여 v3_trader.runtime 참조 0. import
smoke·순환 0·pytest **4438 회귀 0**·ruff clean·drift guard 통과. **자체검수[owner 결정=Codex 금지·선례 일관·relocation
AST-항등 증명→deep-review 생략]**. **⇒⇒ 12/runtime order-path crown 이관 완결**(v3_trader/runtime 패키지 소멸).
**orchestrator+boot ✅ (12 stage 완전 종료)**: STATUS의 "feed/loop 의존" 표현은 stale — orchestrator.py(652줄)는
이전 stage들(feed.models·paper_broker·position 등 engine 이관)로 v3_trader 참조가 **이미 0**이었음(import 전부
engine.*+dashboard.dashboard_producer[출력 forward 의존]). **orchestrator ✅**(v3_trader/loop/orchestrator→
engine/orchestration/orchestrator·flat·engine_registry/scan_profile 동거·**SHA-256 완전일치=편집 0·완전 R100**·소비처 2
재배선[test_trading_loop·★order_loop:179 LoopParams engine→engine 해소=crown transitional ref 추가 해소]·dashboard→
orchestration 역참조 0=순환 0·v3_trader/loop/__init__ git rm[직접 import 0]). **boot(main.py) ✅**(owner 결정 A=
engine/orchestration/runtime/main.py[order_loop·observe_loop·live_boot 형제 진입점과 동거; main.py는 그 둘과 100% 동급
실행 진입점=python -m·main()·__main__]·import 전부 engine.*+out_telegram.alerts[출력 forward]·**SHA-256 완전일치=편집 0**·
소비처 2 재배선[test_trader_main·★observe_loop:1067 function-local main import engine→engine 해소]·out_telegram→
orchestration 역참조 0=순환 0). order_loop LoopParams import 정렬 ruff I001 후속(AST-without-imports 항등 38040a1d=코드
1bit 불변). 전역 코드/실행경로 잔여 v3_trader.{loop,main} 참조 0(잔여 3건=docstring/거버넌스 regex prose→migration-end/
owner T1). import smoke·순환 0·pytest **4438 회귀 0**·ruff clean. **자체검수[order_loop crown owner 결정 일관 적용·
relocation AST-항등 증명→deep-review 생략]**. **⇒⇒⇒ flow/12 time_orchestration stage 완전 종료**(runtime 12파일+
orchestration 3+boot 1; v3_trader/{runtime,loop} 패키지 소멸).
**엔진 이관 트랙 잔여**(전부 deferred/attended): KIS read-only stack(engine/shared/kis 승격=discord 라이브피드 배선
묶음)·v3_trader/{execution,feed,interface,risk} 잔류[architecture.md]·v3_discord/scan_runner·scanner/pipeline(봇-off
후보)·docs migration-end 일괄.

**[2026-06-27 생성데이터 라이프사이클 구체화 단계 진입 (대표님: 주말·봇 가동 금지[뼈대+살 완성 전·봇은 연결테스트용]·
지금=뼈대+살+생성데이터 정리/처리 구체화)]**: 현 데이터 실태 병렬 조사 2건(general-purpose·실코드 검증)+메인 직접
핵심단절 4건 재검(맹신금지). **현황 진단**: ①데이터 루트=shared/·2 분리 방화벽 작동[RunMode 파티션 run_mode.py·
measurement 스캔분리 scan_runner ValueError fail-closed] ②**물리 생성→파일 ✅·"집계→파라미터 환류" 마지막 고리 전부
단절**[trade_events.jsonl✅→build_cohort_stats ❌호출자0→04 환류❌; 병목=setup_archetype=None(sink:301 loop 미plumb)
+realized_net/R=None(cost_model.py·slippage.py 존재하나 미배선)·셋 다 봇-off 결정론 해소가능] ③**retention 정책 사실상
0**[thesis 30일 prune 하나뿐·모든 JSONL 무한증식·housekeeping.py 수동·미스케줄·jsonl 미접촉] ④구조부채[shared/events
고아 writer0·dashboard producer↔consumer 불일치(order_loop=trade_events 쓰는데 dashboard=옛 paper_order_log 읽음)·
measurement 이중누적]. **owner 결정=데이터 라이프사이클 통합 설계부터**(얽힌 항목 한번에·산발 구현 방지). **설계 SSOT
신설 `flow/DATA_LIFECYCLE.md`**(데이터 운영 관점=저장 카탈로그·retention·정리·스키마·추적메타; 환류 마스터플랜은
00_OVERVIEW §1·§3 포인터·중복회피). 7 결정항목 D1~D7[D1 setup_archetype taxonomy=선결·D2 KR 비용모델·D3 cohort
runner·D4 retention 정책·D5 추적메타·D6 구조정리·D7 durable 페어링]·봇off/게이트 구분·구현순서. **코드 변경 0(조사+설계
문서만)·pytest 무영향**. **⇒ 다음 세션=DATA_LIFECYCLE 풀 SOP**(자료조사[KR 거래비용 요율·retention 표준·archetype
사례]→다관점 토론→Codex 검수→D1~D7 구체값 확정)→그 다음 봇-off 순차 구현(D1→D2→D3→D4/D6).

**[2026-06-27 codex 일몰 대비 검수 자급 스택 + CRYPTO 흡수/aibrain 양방향 환류 (대표님: codex 막힘→무료 대안 탐색→자급 전환)]**:
codex 막힘/쿼터 대안 탐색(트위터 좋아요 조사 agent-reach)→**외부 무료 LLM 폐기**(Cloudflare GLM-5.2 HTTP408·qwen-coder-32b
약함[비결함 finding]·gpt-oss-120b reasoning-dump=전부 frontier 미달 + Claude Code classifier가 repo 코드송출 hard-block
[api.cloudflare.com 포함·사용자 승인 무관])→**자체 deep-review 일원화 확정**. 산출 4: ①**deep-review 강화**(`5372d3b`·
`/deep-review` 슬래시 커맨드 신설+loop-until-dry+멀티보트 refute[order-path MAJOR+ 3 다수결]+고위험 렌즈 effort high;
⚠️검증서 228 agent·6.7M 토큰 폭발 즉시 교정[대표님 지적]=라운드 축소[order-path 2R·기타 1R]·멀티보트 MAJOR+ 한정·NIT
refute skip) ②**/indie-review 흡수**(`b19437e`·CRYPTO `scripts/llm/independent_review.py`→로컬 ollama deepseek-r1 전용·
외부0·유출0·urllib 의존성0·S0~S3 등급·맹신금지 3분류; groq 외부옵션 제거=STOCKBOT 외부폐기 정책 정합. deep-review
[맥락독립·모델공유]+indie-review[모델독립·추론약함]=순수 가산. 검증: kill_switch 로컬검수 작동·품질약함[S0 오판=7B 한계]
→맹신금지로 거름) ③**안전 hook 물리집행**(`96e677e`·CRYPTO hook 흡수: PostToolUse `posttooluse_pycheck`[.py 편집후
py_compile 자동검증] + PreToolUse `guard_live_trading_code`[실행코드 ENABLE_TRADING truthy 하드코딩·시크릿 실값 리터럴
도입 DENY·boot guard 런타임 앞단 defense-in-depth]·fail-open·trade-inert·false-positive 0[현코드 전부 env-read]·tests/
scope밖·prod 도메인은 기존상수 충돌로 제외[후속]·⚠️다음 세션부터 활성[settings 변경=세션시작 로드]·검증 deny/통과/
py_compile/scope·test_aibrain_state 7 passed) ④**aibrain 양방향 환류 가동**(대표님 비전: ~/aibrain library를 stockbot/
crypto 두 자매봇 **공통 아카이브**로·환류↔흡수 복리발전·crypto=운영 파일럿[봇가동·net-R 환류 실가동·앞섬]. library/
ABSORPTION_LEDGER §1-c 3행 등록: indie-review 흡수 + 검수자급 교훈[외부LLM 폐기 실측] + 안전hook 흡수). engine/.py
로직 변경 0(hook=.claude·script=scripts/llm standalone)→**pytest 4438 baseline 무영향**(test_aibrain_state 7 passed로 검증·
전체 생략=토큰). memory 신설 2[reference-codex-free-alternative-20260627·project-aibrain-shared-archive]+갱신. 잔여 이식
후보(crypto→stockbot): weekly_trade_review 양식(봇가동후)·flow↔engine 1:1 미러(**조사결과 부적합=STOCKBOT 숫자순서 가치·
MIGRATION/STATUS/PHASES가 이미 동등기능·재배치 마찰→권하지 않음**). **다음 우선순위=DATA_LIFECYCLE 풀 SOP**(D1
setup_archetype taxonomy 선결→D2 KR비용→D3 cohort runner; `flow/DATA_LIFECYCLE.md` SSOT·§5 7결정·§7 순서)=**새 세션
집중**(이 세션 4작업으로 길어져 분리·세션분리 규율).
**⚠️§5b backlog**(owner 검토): #1 krx_bar·**C count ✅해소(05)**·**C2 reject accepted_count/RANK_QUOTA(MED·measure-integrity·deferred)**·D credit·E SUE·F DART risk·**G specialist fail-soft[MAJOR avail]**·H None-vote(Codex 재확인 04)·J aggregate 0-100 self-validate·K thesis_store load() corrupt-file 예외 정규화(MAJOR contract)·**L entry_decider trigger fail-open(MAJOR order-path·unreachable)**·
**I lookahead[fix ✅·4 drift-guard 후속(sym/channel/desc/vcp 테스트 커버리지)]**. owner T1(§5)도. G+K+data-pipeline 하드닝 패스 권고.

**[2026-06-27 DATA_LIFECYCLE 풀 SOP 확정 — D0~D7 결정 (대표님 "진행하자"·설계만·코드 0)]**: 생성데이터
라이프사이클 D1~D7 풀 SOP. **SOP 실행**: 자료조사 2건(①KR 비용 1차출처 ②archetype 입도 표본통계·각 agent-reach+Codex
교차) + 적대 검토 1건(pre-mortem·실코드 file:line 대조). 메인이 핵심 사실 직접 재검(맹신 금지·원칙 A). **적대검수가
프레이밍 재구성**: CRITICAL 1·MAJOR 3·MEDIUM 4 반영. ⚠️**Codex 쿼터 소진=모델-독립 교차 0**(맥락-독립 self만·정직표기).
**🔑 CRITICAL 적출 → owner 결정**: `TradeJournalSink`는 `order_loop.py:3367`(=paper)에만 존재·`observe_loop`(런처 기본
shadow)엔 **부재**(grep 검증) → **shadow는 trade_events·청산 생성 0** → D1/D2/D3 배선해도 shadow cohort 데이터 0.
paper는 가짜 호가창=대표님 거부. **owner 결정=신규 D0 faithful-shadow 청산경로 구축**(observe_loop 반사실 관리·청산+sink·
실관측가 fill·ATTENDED_PROGRAM step4 governor SHADOW 영역·D1~D3 선결). **확정 결정 7+1**(SSOT=`flow/DATA_LIFECYCLE.md`
§5): **D0**=faithful-shadow exit lifecycle(선결). **D1**=setup_archetype←candidate.allowed_playbooks[0](9-value 최고입도
저장)·가중키 계층 shrinkage `global→style(DAY/SWING/EVENT)→playbook(9)`[MAJOR 반영: watcher 3-archetype(_PLAYBOOK_SPEC
9→3 total 검증)은 *트리거 역학*이라 SWING_BREAKOUT↔INTRADAY_ORB 무관엣지 풀링=alpha오염→style 부모가 정직]·sleeve 차원
=Phase3 봇게이트 후·plumbing=sidecar/observe native stamp(EntryDecision 계약 변경 회피[MAJOR: decide() candidate 미보유]·
trade-inert). **D2**=수수료 0.015%/side 유지(KIS BanKIS 정합)·증권거래세 0.20% 2026정확·slippage 5bps flat=소형주 낙관적
(틱≥10bps)→size-aware 우선·공유기본값 이동 금지(paper-fill 결합)·**realized_net=commission+tax만 차감**[MEDIUM 확정:
slippage 미차감=trade_attribution.py:202·paper fill_price에 이미 내재→재차감=이중계상]. **D3**=cohort runner(계층 shrinkage
신규·launchd EOD 03:00 KST·측정/리포트까지 봇off·weight-flip=봇게이트 원칙G). **D4**=retention 클래스별 티어(체결 무한+압축·
reject 90-180d 집계후삭제·날짜파티션 cross-day span 인지·launchd 멱등배치). **D5**=추적메타 일관각인. **D6**=events 고아제거·
dashboard 모드확정 후 정합·dedup. **D7**=durable 페어링(**swing cohort 선결→D3 앞 이동**[MAJOR: in-memory 페어링→swing
overnight orphan skip→영구 OPEN→cohort 제외]). **구현순서 D0→D7→D1→D2→D3→D4/D6**(D0 선결·한슬라이스/세션). 코드 변경
0(설계문서만)→pytest 4438 무영향·git status=flow/DATA_LIFECYCLE.md만. **다음 세션=D0 faithful-shadow 청산경로 plan**(자료조사
→구현계획→observe_loop 반사실 라이프사이클+sink; order-path 인접→Codex 가용 시 적대검수 가산 필수).

**[2026-06-27 D0 faithful-shadow 청산경로 plan 완료 (대표님 "진행"·설계만·코드 0)]**: DATA_LIFECYCLE §5 D0 구현계획.
실코드 정밀 매핑(메인 직접 정독 sink/observe/run_mode/live_boot/candidate_schema + Explore 2건 order_loop 라이프사이클·
engine/position deciders 순수성). **확정 사실**: ①observe=순수 진입-측 shadow(positions=()·청산 0·`observe_loop.py:761,846`)
②`TradeJournalSink`은 `order_loop.py:3367` 단1곳(paper)·observe 부재 ③position deciders 전부 broker-free 순수
(`PositionManager.manage(Position,ManageContext(last_price,data_ok))`) ④기존 sink `observe_sync/protect`은 order_loop
구조(OSM/sidecar/*Row) 결합 ⑤observe `main()`이 `build_live_runtime`→**mode=PAPER 하드코딩**(`live_boot.py:169`).
**설계 결정 4(plan SSOT=`flow/10_exit_attribution/plan/03_faithful_shadow_lifecycle.md`)**: DD-1 순수 deciders
**그대로** 재사용(time_stop/arm_breakeven은 order_loop도 미배선→D0 제외=현 라이브의 충실한 거울·flow/09 governor는 별도)·
DD-2 신규 thin shadow 이미터(order_loop-결합 sink 메서드 회피·TradeJournalWriter+계약+compute_pnl/map_exit_reason만
재사용→D1 archetype/D2 비용 native stamp 가능)·DD-3 반사실 fill=실관측가(시뮬 broker 금지·DD owner 결정)·DD-4 in-memory
book(cross-restart/swing=D7). 🚨**owner 결정 필요(§3 안전-크리티컬·V2 死 교훈)**: observe=PAPER 파티션→반사실 trade_events가
실 paper `trade_events.jsonl`과 같은 경로 충돌(dual-ledger 오염)→**권고=COUNTERFACTUAL 파티션 라우팅**(정의 확장
"offline replay"→"실주문0 모든 반사실"·build_live_runtime mode 파라미터화·런처 MODE=shadow→counterfactual). 충격 작음
(observe partition write=reconcile/alerts뿐·dashboard/obs_history/heartbeat=shared ROOT·rvol_band는 read-only).
**구현 슬라이스 3**(D0-S1 파티션+진입·D0-S2 관리/청산·D0-S3 observe 배선+round-trip+회귀0)·각 order-path 인접 검수 최상.
**맹신금지 직접 검증 2건(load-bearing)**: ✅DD-1 order_loop `_manage_position` 호출 = `ManageContext(last_price=
snapshot.price,data_ok=True)` byte-identical(`order_loop.py:964`·position_manager time_stop 미호출 확정) ✅§5 cohort
`build_cohort_stats` 전부 `realized_r_multiple`(qty-독립·비용도 qty 소거→scale-invariant·`trade_journal_cohort.py:72`).
⚠️**Codex 쿼터 소진→모델-독립 교차 0**(자체 맥락-독립 self만·정직표기·DATA_LIFECYCLE §203 예측대로). 코드 0→pytest
**4438 무영향**·git=flow/10/plan/03_*.md만. **다음 세션=①owner 파티션 결정(§3) → ②D0-S1 구현**(counterfactual 파티션+
ShadowBook 골격+진입 emit·order-path 인접→Codex/gemini 가용 시 적대검수 가산 필수).

**[2026-06-27 D0-S1 구현 완료 — 파티션 mode 파라미터 + ShadowBook 진입 (대표님 "COUNTERFACTUAL 파티션으로 진행해")]**:
owner 파티션 결정=COUNTERFACTUAL 승인. **2 변경**: ①`build_live_runtime`에 `mode: RunMode=RunMode.PAPER` 파라미터
추가(default PAPER=order_loop 부팅 **byte-identical**·config는 여전히 paper read-only 자격증명·mode는 run_id stamp+
파티션만 변경·주문/데이터소스 불변). observe faithful-shadow의 trade_events가 paper 원장과 물리 disjoint 파티션
(`<root>/counterfactual/`)에 닿게=V2 dual-ledger 死 방화벽 보존. ②신규 `engine/orchestration/runtime/shadow_lifecycle.py`
`ShadowBook.consider_entry`: would_trigger 후보→반사실 Position(실관측가 진입·initial_stop=scenario_stop·
per_share_risk=entry−stop>0 가드)+ENTRY_SNAPSHOT/FILL emit(counterfactual 파티션 writer). **주문 0**(order client/broker
구조적 부재·grep 검증)·nominal fixed-R 사이징(floor(budget/per_share_risk)=risk_sizer 핵심식·equity 무·cohort
R-scale-invariant)·**setup_archetype=allowed_playbooks[0] D1 native stamp**(shadow는 candidate 보유=sink None 대비 이점)·
결정론 trade_id(run_id:sym:seq)·event_id ts제외 멱등·fail-soft·종목당 1(already-managed 거울)·in-memory(swing=D7)·
honest-None(net/cost=D2·policy_version git_sha=D5). **스코프 조정**: observe main() counterfactual 전환+shadow 주입은
S3에서 원자적(중간상태 회피)→S1은 순수 가산(mode 파라미터 default PAPER·신규 모듈, 실행 프로세스 무변경). 신규 17테스트
(진입 양성/음성·사이징 parametrize·결정론·look-ahead-safe·fail-soft·생성자 가드 + build_live_runtime counterfactual
파티션 disjoint/default-paper byte-identical). **pytest 4438→4455 회귀 0**·ruff clean·import smoke·PAPER byte-identity
실증(order_loop 테스트 전부 통과). ⚠️**Codex 쿼터 소진→모델-독립 교차 0**(자체 맥락-독립만·정직표기·S2/S3 고위험은
full deep-review+Codex 가용 시 대상). SSOT=flow/10_exit_attribution/plan/03_faithful_shadow_lifecycle.md §6.
**다음 세션=D0-S2**(관리·청산: PositionManager.manage 재사용→STOP_MOVED/TRAIL/PARTIAL/FULL exit 반사실+EXIT_SIGNAL+
TRADE_CLOSED+ClosedOutcome gross·order-path 인접 검수 최상). 그 후 S3(observe 배선+counterfactual 전환+round-trip).

**[2026-06-28 D0-S2 구현 완료 — 반사실 관리·청산 라이프사이클 (대표님 "다음 진행하자")]**: `ShadowBook.consider_manage`
신설(shadow_lifecycle.py). **faithful mirror**: order_loop과 **동일한 `PositionManager.manage(pos, ManageContext(
last_price=snap.price, data_ok=...))`** 재사용(stop_hit/tp1/tp2/trail·default ManageParams). order_loop은 청산이
deferred(submit→reconcile→_apply_exit_fills)지만 반사실엔 broker/OSM 없으므로 manage 결과를 **즉시 관측가 체결**
(_manage_position stop/state/high + _apply_exit_fills qty감소·realized를 한 틱에·실제도 market SELL 초단위 관측가 근처
체결이라 충실). **DD-3**: 반사실 체결가 = 관측가(snap.price)·manage exit_price(tp_target/stop)는 트리거 레벨일 뿐(테스트:
tp1 체결 74500 관측가≠74000 target·stop_hit 69000≠70000 stop). emit: stop 상향 STOP_MOVED·청산 EXIT_SIGNAL+관측가 exit
FILL·완전청산(new_qty≤0) TRADE_CLOSED+ClosedOutcome(전 leg 누적 closed_qty/exit VWAP=부분익절 winner 왜곡 차단·
realized_gross·net/R None=비용 D2). map_exit_reason(적용-前 pos current/initial stop)·excursions None(경로 미보존)·
holding_seconds(진입ts→청산ts). 신규 10테스트(noop·HOLD high_water·stop_hit FULL·DD-3 관측가·tp1 partial+breakeven·
trail STOP_MOVED·multi-leg 3-leg 누적 VWAP·non-finite HOLD·**round-trip events→build_closed_trades→ClosedTrade**
[setup_archetype 보존]·fail-soft). **pytest 4455→4465 회귀 0**·ruff clean·import smoke. 자체 7점 적대검토(multi-leg/
DD-3/PARTIAL-empties/stop_hit≠STOP_MOVED/map pre-apply/replace 불변식/fail-soft). ⚠️**Codex 쿼터 소진→모델-독립 교차 0**
(자체 맥락-독립만·정직). **다음 세션=D0-S3**(observe_loop 배선: run_observe_loop에 shadow_sink 주입[dashboard_sink 패턴]·
observe main() COUNTERFACTUAL 전환[원자적·중간상태 회피]·consider_entry/consider_manage 패스 호출·fail-soft 2층·
manage_params를 order_loop과 동일 env에서 주입·E2E round-trip·회귀 0). order-path 인접 라이브 배선=full deep-review+
Codex 가용 시 적대검수 가산 필수. SSOT=flow/10/plan/03_*.md §6.

**[2026-06-28 D0-S3 구현 완료 — observe_loop faithful-shadow 라이브 배선 + counterfactual 전환 (대표님 "진행")]**:
**⇒ D0 반사실 라이프사이클 배선 완결(S1 진입·S2 관리/청산·S3 observe 구동)**. ①observe `main()`=`build_live_runtime(
mode=RunMode.COUNTERFACTUAL)` → 반사실 trade_events가 paper 원장과 물리 disjoint `<root>/counterfactual/`(V2 死
방화벽)·config는 paper read-only 유지. ShadowBook을 env-tuned ManageParams(order_loop과 동일 TP1_R/TP1_FRACTION/
TP2_R/TP2_FRACTION/TRAIL_R)+nominal R예산(SHADOW_RISK_BUDGET_KRW)으로 생성. ②observe_once에 `shadow_book`/`now`
파라미터(가산)·shadow 포지션 symbol **force-poll**(watch에 추가→후보 drop돼도 관리 유지)·report 생성 後 `_run_shadow_step`
(fail-soft try/except). ③`_run_shadow_step`: **manage-before-entry**(order_loop PROTECT-then-ENTRY 거울)·진입 게이트
=**would_trigger ∧ ¬invalidated**(order_loop 무효화 veto 충실 미러: observe는 would_trigger에 veto 미포함→
would_trigger∧invalidated=INVALIDATED 라벨=order_loop 진입 안 함)·price-gap skip. ④run_observe_loop shadow_book
관통(now=wall_now). **shadow_book=None → byte-identical**(기존 94 observe 테스트 통과+명시 no-shadow 테스트로 trade_events
미생성 실증). 신규 10테스트(_run_shadow_step 배선 6 + observe_once E2E[counterfactual boot·진입·저가패스 청산·
build_closed_trades round-trip·byte-identity·fail-soft] 4). **pytest 4465→4475 회귀 0**·ruff clean·import smoke. 자체
맥락-독립 10점 검토(byte-identity/주문0/파티션/fail-soft/invalidation veto/manage순서/force-poll/manage_params parity/
결정론/in-memory). ⚠️**Codex 쿼터 소진→모델-독립 교차 0**(정직·재시도 ~7/27).
🚨**정직 한계(다음=D0-S4, 대표님 목표 "shadow 실제 가동"의 게이트)**: observe dry-run은 `raw_rvol=_DRY_RUN_RAW_RVOL=0.0`
(producer 부재·observe_loop:684,694)→`rvol_confirm` activation 미충족→**실 후보 대부분 would_trigger=False→shadow 진입
sparse**. order_loop은 라이브 `KisIndicatorFeed` 기본 보유(order_loop:280,358,395). **배선은 완성·정상 작동하나 shadow가
실제 trade(데이터)를 생성하려면 observe dry-run에 동일 rvol/atr producer 배선 필요(D0-S4=faithful 충실도)**. 그 후 D7
durable 페어링→D1 archetype native(이미 S1 stamp)→D2 비용→D3 cohort runner. SSOT=flow/10/plan/03_*.md.

**[2026-06-28 D0-S4 라이브 rvol 배선 완료 ⇒⇒ D0 faithful-shadow 완료·shadow 가동 가능 (대표님 "진행")]**: S3 정직
한계(observe dry-run raw_rvol=0.0 sentinel→rvol_confirm 미충족→would_trigger sparse) 해소. observe dry-run에 라이브
rvol producer 배선 → would_trigger가 order_loop과 **parity**. ①`build_observe_runtime`에 `enable_live_indicators`
옵트인(observe main()=True·enable_kospi_regime 선례)+`indicators` 주입(테스트). paper면 `KisIndicatorFeed(quote_client
or client)` 빌드·default NullIndicatorFeed(rvol None→미충족→**pre-S4 byte-identical**). ②`ObserveRuntime.indicators`
필드. ③`_dry_run_entry` order_loop 패턴 미러: `raw_rvol_opt=get_rvol(sym, today_volume=snapshot.volume)`(**추가
price 호출 0**·daily-bar 일별 캐싱=후보당 일1회)→activation엔 `_finite_or_zero`(0 rvol=미충족·날조 없음)·invalidation엔
raw_opt(None=생산자 없음·F2 honest). `_finite_or_zero` 헬퍼 복제(순환 회피). ④main() enable_live_indicators=True.
신규 5테스트(_finite_or_zero·null→unmet[byte-identical]·라이브 rvol≥임계 2.0→would_trigger True+snapshot volume
1M parity·weak 1.0→unmet·**E2E shadow는 라이브 rvol일 때만 진입**). **pytest 4475→4480 회귀 0**·ruff clean·기존 79
observe 테스트 통과(no-producer byte-identity). 자체 6점 검토. ⚠️Codex 쿼터소진→모델독립교차0(정직). 정직 잔여:
KisIndicatorFeed fetch 실패→honest-None(under-count·false entry 아님)·alert 미배선(silent·conservative·옵션 하드닝).
**⇒⇒⇒ D0 faithful-shadow 완료**(S1 진입·S2 관리/청산·S3 observe 배선·S4 rvol parity). **런처 `MODE=shadow` →
observe가 counterfactual 파티션+라이브 rvol로 부팅 → would_trigger order_loop parity → 반사실 진입→관리→청산 →
`shared/logs/counterfactual/trade_events.jsonl` → build_closed_trades. 실제 shadow 매매 가동 가능**(대표님 목표 달성).
**다음(DATA_LIFECYCLE §7 순서)**: D7 durable 페어링(swing cohort 선결·재시작/overnight)→D2 KR 비용모델(realized_net=
commission+tax)→D3 cohort runner(계층 shrinkage·launchd EOD). 또는 대표님 **봇 가동(shadow)** 결정→forward 데이터 축적.
SSOT=flow/DATA_LIFECYCLE.md §5·§7·flow/10/plan/03.

**[2026-06-28 봇 가동 전 데이터 위생감사 + events 고아 제거 (대표님 "데이터 엉뚱한곳/중복/지저분 점검·깔끔히 처리")]**:
실코드 전수 grep(writer 전수)+서브에이전트 흐름매핑(producer→file→consumer)+메인 직접 검증(맹신금지). **핵심 결론(안심)**:
봇이 실제 쓰는 데이터(Gen2 `trade_events`)는 **올바른 파티션(`shared/{state,logs}/<mode>/`)에·격리(paper↔counterfactual
물리 disjoint)·gitignore되어** 저장 — **엉뚱한 곳/누수/오배치 0**(gitignore 43-50줄이 `state/**`·`logs/**`·
`dashboard_cache/`·`.run_mode` 전부 커버·git 추적=.gitkeep 3개뿐·런타임 데이터 0 추적). **정리 실행**: ①`shared/events/`
고아 디렉토리 **제거 완료**(`9a3a66a`·writer/reader 0 재확인·`/api/events` 라우트는 event_logs를 log_dir서 읽음=무관·
dir+.gitkeep git rm+gitignore 2라인). **확정 발견**: ②**체결기록 2세대 공존** — Gen1(옛 `TradingLoop`→`EventLogWriter`→
4 event_logs `entry_decision/position_action/paper_order/missed_winner_log`) **라이브 死**(`TradingLoop(` 인스턴스화
production 0·test만; order_loop은 `LoopParams`만 import)인데 **dashboard가 Gen1을 읽음**(state_reader/shadow_reader·
ROOT log_dir) → 라이브 주문/이벤트/섀도우-성과 패널 **영구 빈 소스**. Gen2(`trade_events`)가 라이브 writer·consumer는
D3. ③`dashboard.json` paper-모드 미생산(observe만 write). ④`reconciliation`/`alerts`=durable audit sink(reader 없음=
의도·고아 아님). ⑤measurement_* 미러=의도된 측정 방화벽(중복 아님). **⇒ 잔여 정리=D6 슬라이스**(Gen1 retire[LoopParams
보존]+dashboard reader Gen2[trade_events→build_closed_trades]·파티션 log_dir축 이주+paper dashboard.json owner 결정)
— ⚠️**shadow 가동엔 비차단**(shadow 데이터 흐름 정상·격리; observation/watchlist 대시보드 작동·주문패널만 빔=shadow는
실주문0). 코드 .py 변경 0→**pytest 4480 무영향**. DATA_LIFECYCLE.md §0/§2/§3-3/§6 갱신(file:line). Codex 미호출(read-only
감사). **다음**: 대표님 결정 — (a)봇 가동 shadow(데이터 흐름 정상이라 켜도 됨) / (b)D6 dashboard Gen2 이주(흐름 완전
정합) / (c)D7→D2→D3(학습루프 완성). SSOT=flow/DATA_LIFECYCLE.md.

**[2026-06-28 주식 대시보드 재설계 프로그램 착수 + S1 Gen2 성과 reader (대표님 "다 너무 좋다 전부 진행")]**:
owner 방향=**크립토는 그대로 두고**(나중 크립토 세션서 CRYPTO_PROJECT 이전·완벽해 아까움·크립토 트레이딩 뷰가 실은
주식 레포에 있음=CRYPTO_PROJECT/ops/dashboard.md 확정) **주식만 개선**. 조사: V2(`/Users/ljm/STOCKBOT_V2`·
V3_DASHBOARD_PLAN.md 포함) 기능 채굴 + V3 주식 대시보드 문제점 감사(2 Explore). 후보 메뉴 "전부 진행". **SSOT 신설
`docs/dashboard_redesign.md`**(슬라이스 S1~S6·확정 후보). 철학="후보 잘 뽑아도 매매 못하면 꽝"→실매매 성과 핵심+
후보→매매 전환율. **제거**=채택후보 성과그래프·게이트 기회비용 막대·Gen1 주문/이벤트 행·시기상조패널('측정'탭 접기).
**추가**=PnL그래프+성장추세3(크립토 ct 차용)·운영KPI·반사실 오픈/청산 피드·전환율·playbook별·히트맵·AI Reasoning·진입위치차트.
**S1 완료(`3a4e353`·토대)**: `dashboard/shadow_perf_reader.py` — shadow가 counterfactual 파티션에 쓴 trade_events(Gen2)→
build_closed_trades→실매매 성과 집계(KPI 승률/gross R 기대값/PF/MaxDD/SQN·P&L 일별·누적 시계열·오픈 포지션·청산 피드·
archetype별)·`/api/shadow_perf` 라우트. 옛 Gen1 paper_order_log(死) 대체. gross 전용(net/R=D2 None 정직)·offline-honest·
malformed skip. 신규 6테스트(E2E ShadowBook→trade_events→reader)·**pytest 4480→4486 회귀 0**·ruff clean. read-only(주문
무관). **다음=S2**(index.html 주식 프론트 수술: 제거+시기상조 '측정'탭+💰 패널을 shadow_perf_reader에 연결·크립토 무접촉).
그 후 S3(PnL/성장 3그래프)·S4(전환율+오픈/청산)·S5(playbook/히트맵)·S6(AI Reasoning/진입위치차트). SSOT=docs/dashboard_redesign.md.

**[2026-06-28 주식 대시보드 재설계 S2~S6 전부 완료 (대표님 "순서대로 진행하자")]**: index.html 주식 부분만 수술(크립토
무접촉·read-only 불변). **S2**(`8bb4995` 프론트 수술): 💰 패널→Gen2 `/api/shadow_perf`(신규 `paintShadowPerf`·gross
KPI 8종·`renderStockPnl` gross 적응) · 제거(채택후보 성과 spQualKpis/spTrendChart+paintScannerQuality/renderPerfTrend·
게이트 막대 shGateChart+renderGateChart·Gen1 stOrders/stEvents) · "자세한 진단"→"측정" 탭 개명(시기상조 과필터·게이트표·
forward lift·promotion 통합·과필터는 핵심진단→측정 이동) · 죽은 /api/orders·/api/events 소비 제거(라우트는 D6 retire).
**S3**(`8757208`): PnL 일/주/월 토글(crypto aggregatePnl 재사용) + 성장추세 3그래프(누적 gross R/롤링20 gross-R/언더워터
R·crypto growthLine 차용·reader 신규 `_growth`=R-multiple equity curve 시드 무관 Van Tharp). 운영 KPI는 S2 spfKpis로
충족(중복 미신설). **S4**(`ec9f218`): 후보→매매 전환 퍼널(reader 신규 `_entries`·오늘 후보 vs 반사실 진입 누적·정직노트
동일기간 아님) + 반사실 오픈 포지션 표 + 반사실 청산 피드(reasonBadge에 Gen2 ExitReason 6종 추가). **S5**(`010de74`):
셋업(playbook)별 성과 표(by_archetype) + 일별 수익률 히트맵(GitHub식 달력·pnl_series만·reader 무변경). **S6a**(`63626e6`):
AI Reasoning 진입 근거 피드(reader 신규 `_reasoning_feed`=EntrySnapshot.feature_snapshot provenance·candidate_types/
playbooks/scenario/결과·카드 R:R). **S6b**(`7d5b21e`): 진입 위치 차트 — 신규 `dashboard/stock_chart_reader.py`
StockChartReader(pykrx 무인증 일봉·ticker_names 동형 백그라운드 캐시·fetch 주입가능·시크릿 0=no-secrets 불변 보존) +
`/api/stock/chart` 라우트 + Lightweight Charts renderStockEntryChart(일봉 캔들 + 반사실 진입▲/청산▼/오픈 마커·
closed_row에 entry_ts 추가). **검증**: 각 슬라이스 전체 pytest 회귀 0(4480→**4497**·reader/chart/route 테스트 11 추가)·
ruff clean·`node --check` JS OK·import smoke OK·제거 식별자 grep 0. **봇-off 한계(정직)**: 모든 패널은 shadow 가동 후
trade_events 누적돼야 데이터 표시(현재 빈 상태 honest)·net/비용=D2 후(현 gross R)·진입위치차트는 실 매매종목 있어야 차트.
**잔여 후속(데이터/봇 게이트)**: 동일일 후보↔진입 전환율 일별링크·오픈포지션 현재가/MFE 라이브 join(섀도우 in-memory
persist)·swing 청산일 정밀화(D7)·net 비용(D2). SSOT=docs/dashboard_redesign.md. **⇒ 대시보드 재설계 프로그램 완료.**
**다음(대표님 결정)**: 봇 가동(shadow)→대시보드에 실데이터 채우기 / DATA_LIFECYCLE D7→D2→D3(학습루프 완성) / D6
dashboard Gen2 백엔드 retire(흐름 완전정합).

**[2026-06-29 학습루프 D7+D2 완료 (대표님 "D7→D2→D3 / D6 진행하자")]**: DATA_LIFECYCLE §7 순서 구현(D0 완료 후).
**D7 durable 페어링 ✅**(`fe727ad`·swing/재시작 cohort 선결): `ShadowBook`(observe/counterfactual·현 가동 경로)에
in-memory book 영속+boot 복원 — `_persist()`(진입·관리 후 atomic write `<log_dir>/shadow_book.json`·fail-soft)·
`_restore()`(boot 복원·손상→빈 book fail-soft). 복원 포지션은 **이전 run trade_id 보존** → 새 run 청산 시 TRADE_CLOSED
가 그 trade_id 로 emit → build_closed_trades 가 ENTRY(run A)↔CLOSE(run B) 페어링 → CLOSED·cohort 편입(orphan 차단).
full Position(high_water/stop/qty/state) 보존. observe_loop 무변경(자체완결)·gitignore `shared/logs/**/*.json` 추가.
7테스트(cross-restart E2E·high_water·corrupt/persist fail-soft·full-exit 제거·재진입 dedup). **D2 KR 비용모델 ✅**
(`434642c`·realized_net/R 배선): `_build_closed_outcome` 가 compute_pnl_attribution 에 비용 전달 → net/R 산출(이전
None). commission=rate*(entry+exit notional 양측)·증권거래세=rate*exit notional(매도)·surtax=0(농특세 0.20% 번들·
이중계상 금지). slippage 미차감(DD-3 관측가 체결·paper 이중계상 차단; size-aware=봇-가동 후·원칙 G). cost_model 주입가능
(default DEFAULT_KR_COST). 3테스트+기존 stop_hit net=None→D2값 갱신. **pytest 4497→4507**(D7 +7·D2 +3)·회귀 0·ruff
clean·import smoke OK. 검수=self-reviewed, no cross-model(Codex 영구중단 2026-06-28). **다음=D3 cohort runner**(⚠️
최고위험·측정 크리티컬·세션분리): trade_events→build_closed_trades→build_cohort_stats + **계층 shrinkage 신규**
(global→style(DAY/SWING/EVENT)→playbook) + launchd EOD ~03:00 KST. ⚠️**D1 의존성 owner 결정 필요**: 계층 shrinkage 는
style 부모 키(playbook→style 매핑=D1 taxonomy)가 선결 — setup_archetype 자체는 이미 stamp(D0-S1)되나 *계층 키 파생*은
미구현. → D3 전에 D1(계층 키) 먼저 / 또는 D3-flat(기존 단일 shrinkage)부터. 그 후 D4 retention + D6 구조정리(Gen1 retire+
dashboard Gen2 이주). 잔여: paper 경로 비용/durable=paper 가동 시·대시보드 net 노출=별도 슬라이스. SSOT=flow/DATA_LIFECYCLE.md.

**[2026-06-29 학습루프 D3-flat cohort runner 완료 (대표님 "②D3-flat 먼저·실데이터 쌓이면 계층은 표본 늘어난 뒤")]**:
owner 결정=계층 shrinkage 없이 **기존 flat 1단 shrinkage 먼저**(표본 적은 지금 계층화 무의미·"shrinkage 는 정보를
만들지 못한다"·D1 taxonomy 선결 회피). 학습루프 마지막 고리의 **측정·리포트 절반** 물리 배선(trade_events→
build_closed_trades→build_cohort_stats→리포트). **신규 `engine/exit_attribution/cohort_report.py`**: `read_trade_events`
(jsonl→TradeEvent[]·read_jsonl 재사용 원칙D·**파일손상 raise**[무결성 표면화]·개별 record 구조위반 honest-skip+count)
+ `build_cohort_report`(**순수·결정론**·build_closed_trades+build_cohort_stats[flat shrinkage_k=10] 합성·D5 메타 각인
[run_id·git_sha·asof_session·created_at·mode]·summary funnel[total/closed/open/eligible/cohort_count/malformed]=빈-cohort
진단·**weights_applied=False**+note[원칙 G·measure-then-weight·가중 반영 봇-게이트]). **신규 launchd 래퍼 `scripts/
run_eod_cohort.py`**(--mode 기본 counterfactual=섀도우 활성·resolve_partition→`<log_root>/<mode>/trade_events.jsonl`·
**부재 no-op exit0**·출력=파티션 정합 `cohort_report_<date>.json`·봇-off read-only·네트워크/KIS/주문 무접촉·누적 원장
전체 집계 date=asof 스탬프). launchd plist `com.stockbot.v3.trader.cohort.plist`(평일 03:00 KST·§D3 오프타임) =
**🚨주인님 승인 대기**(scripts/launchd 보호경로·스크래치패드 보존·내용 완료보고). exit_attribution __init__ 가산 export.
신규 테스트 15(round-trip writer→reader·malformed skip+count·corrupt raise·2-setup 집계·OPEN/realized_r결손/None-setup
제외·결정론·shrinkage passthrough·script E2E 리포트쓰기/no-op/invalid-mode). **pytest 4507→4522 회귀 0**·ruff clean·
import smoke OK·no-op 스모크 실증·trade-inert grep(ranker/family/order 무접촉). 검수=self-reviewed, no cross-model
(Codex 영구중단·order_loop 무접촉 offline analyzer 잔여위험 낮음). SSOT=flow/10/plan/04_cohort_runner.md·DATA_LIFECYCLE
§5 D3. **다음(DATA_LIFECYCLE §7)**: D4 retention(클래스별 티어·날짜파티션 cross-day span·launchd 멱등배치) + D6 구조정리
(Gen1 retire+dashboard Gen2 이주). ⚠️**잔여**: 계층 shrinkage(D1 taxonomy 선결+표본 누적 후)·weight-flip(forward
유의성 셋업당 n≥100·봇-게이트)·paper 경로 동형 cohort(paper 가동 시). 또는 대표님 봇 가동(shadow)→forward 데이터 축적.
**+ launchd plist 설치 완료**(`com.stockbot.v3.trader.cohort` 평일 03:00 KST·주인님 승인·bootstrap+kickstart 검증 no-op exit0).

**[2026-06-29 D4 retention 구현계획 작성 (대표님 "D4 날짜파티션 retention" 선택·코드0 plan만)]**: D3 다음 = §7 D4.
자료조사(실코드): 트레이더 jsonl **전부 단일 누적 append 파일**(trade_events·alerts·risk_score_log·rvol_band_log·
reconciliation_log) → 클래스별 age-retention **구조적 불가**(파일 일부삭제 불가·활성파일 압축=append race). 기존
housekeeping.py=jsonl 미접촉·수동·미스케줄. **owner 결정=날짜파티션 방식**(`<name>-YYYY-MM-DD.jsonl`→닫힌 날짜
immutable→안전 압축/cutoff). ⚠️**활성 섀도우 sink 쓰기경로+cohort reader(D3)+D7 ShadowBook 인접=신중·byte-동작
보존·새 세션**. **plan SSOT=`flow/10/plan/05_retention_partition.md`**: ①writer 캡슐화(파티션을 writer 내부·call-site
무변경→order_loop/observe/shadow emit byte-동작 보존)·★date 소스=session_date(KST) 주입(hidden-clock 금지·결정론)
②reader span-glob(legacy 단일 ∪ 신규 `*-<date>.jsonl`·build_closed_trades 멱등 dedup·transition-safe 순서)
③scope 1차=trade_events만(학습루프·D3/D7/대시보드 의존)·나머지 로그=2차 ④retention 배치 `run_retention.py`+launchd
03:00(멱등 `.done`·압축은 닫힌 날짜만·trade_events 무한보존 삭제금지). 구현순서 D4-S1 reader 관용화+S2 writer 파티션
(원자적·order-path 인접 검수 최상)→S3 배치+launchd→후속 나머지 클래스. gitignore `*.gz` 미커버=S3서 추가. **코드
변경 0(plan 문서만)·pytest 4522 무영향**. **다음 세션=D4-S1+S2 구현**(reader span-glob+trade_events writer 날짜파티션·
byte-동작 보존·round-trip·자체 deep-review order-path 렌즈). 또는 대표님 D6/봇 가동 선택.

**[2026-06-29 D4-S1+S2 구현 완료 — trade_events 날짜파티션 writer + reader span-glob (`0a7023a`·대표님 /goal D4→D6)]**:
reader 관용화(S1)+writer 날짜파티션(S2) 원자적(전환-안전). **journal_writer**: `trade_events_filename(session_date)`
파일명 1소스(date 포맷 검증 fail-loud)·`TradeJournalWriter` session_date 키워드(**None=legacy byte-identical default**).
**cohort_report**: `trade_event_partition_paths`(legacy 단일 + `*-<date>.jsonl`·결정론 정렬·.gz 미포함=raw-only) +
`read_trade_events_span`(파일별 malformed 합산·손상 raise). **date 소스 = run context trading_date(KST)**: ①order_loop=
부팅 sink None 생성 + **order_tick 매 틱 `journal.bind_session_date(trading_date)`**(이미 산출한 trading_date 재사용=
now_fn 추가 read 0·per-tick 1-read 불변식 보존·cross-midnight 자동 회전·순수 경로 스왑 I/O 0·same-date no-op=_seen 보존)
②ShadowBook=부팅 초기값 + **consider_entry/manage 매 패스 `_rotate_partition(now)`**(★observe 24/7 데몬=session gate 는
entry 만·consider_manage 는 매 패스→overnight swing 관리 자정 횡단→회전 필수·`now` 주입 결정론). 소비처 전환: run_eod_cohort
(span)·dashboard ShadowPerfReader(span·라이브 UI 라 손상 honest-skip 유지=cohort raise 와 대비). **order-path 가산성**:
주문/체결/realized 무변경(sink 파일명만 회전)·`test_journal_sink_does_not_change_order_path`(rep_a==rep_b). **검수=자체
v3-safety-reviewer(order-path blind·5 claim 전부 confirmed·CRITICAL/MAJOR 0·byte-additive·ShadowBook no-rotate MINOR→
per-pass 회전으로 해소)**; `self-reviewed, no cross-model`(Codex 영구중단 [[feedback-no-codex-20260628]]). 신규 테스트 28
(filename·partition discovery·span·cross-day 페어링·sink bind 회전·ShadowBook D4xD7 E2E·dashboard span/corrupt-tolerant)·
**pytest 4522→4549 회귀 0**·ruff clean·import smoke. 정직 잔여: D7 ShadowBook 복원은 shadow_book.json(단일 state) read=
trade_events span 무관(plan §2 표현 정정). SSOT=flow/10/plan/05·DATA_LIFECYCLE §5 D4. **남은 D4=S3 retention 배치+
launchd(압축/cutoff·멱등·trade_events 삭제금지·dry-run·활성 파티션 mtime 가드)·나머지 로그 클래스 파티션·reject parquet**.
**다음(대표님 /goal)=D6**(Gen1 retire[TradingLoop→EventLogWriter 4 event_logs·라이브 死] + dashboard Gen2 백엔드 이주[옛
state_reader/shadow_reader paper_order_log → trade_events]·대시보드에 섀도우 데이터 표시). 또는 봇 가동(shadow).

**[2026-06-29 D6 Gen1 retire 완료 — 죽은 TradingLoop/EventLogWriter + dashboard 라우트 제거 (`427c73b`·대표님 /goal "전체
retire 이번 세션")]**: ⚠️**프레이밍 정정**: 대표님 D6 목표 "대시보드에 섀도우 데이터 표시"는 **이미 D4로 충족**(dashboard
`/api/shadow_perf`→`ShadowPerfReader`가 Gen2 trade_events 읽고·D4 span-glob 으로 전 파티션 픽업). 남은 D6 = **검증된-죽은
Gen1 hygiene**. **삭제 전 맹신금지 검증**(원칙 E·grep): `TradingLoop(`·`EventLogWriter(` production 인스턴스화 0(tests-only)·
`/api/orders`·`/api/events` 프론트 소비 0(index.html grep 0). **제거**: ①orchestrator.py TradingLoop(520줄)+TickReport+
frozensets+무거운 import 19개 → **`LoopParams`만**(라이브 order_loop import·stable path 보존·docstring 갱신) ②event_logs.py
`EventLogWriter` 제거 → MissedWinner 계약+4 log-name 상수 보존(shadow_reader/state_reader 가 상수 참조) ③dashboard 죽은
라우트 `/api/orders`·`/api/events`+`DashboardReader.orders()/events()`+`_EVENT_SOURCES`+`_tail`+`DEFAULT_EVENT_LIMIT` 제거
(state()만 잔존) ④죽은 테스트: `test_trading_loop.py` 삭제·`test_event_logs.py`=MissedWinner 계약만·`test_dashboard_routes.py`
=orders/events 제거. risk/models.py 스테일 주석(TradingLoop→capital_accounting) 정정. **검수=자체**(dead-code retire·order-path
무관·full suite+import smoke+residual-ref grep 가 검증): **pytest 4549→4524**(−25=삭제된 dead-code 테스트·회귀 0)·ruff clean·
import smoke OK·`self-reviewed, no cross-model`(Codex 영구중단). 잔여 ref grep 클린(OrderTickReport=별개 라이브 심볼). SSOT=
DATA_LIFECYCLE §5 D6. **⇒ D4-S1+S2 + D6 (대표님 /goal) 완료.** **다음(대표님 결정)**: D4-S3 retention 배치+launchd(압축/
cutoff·trade_events 삭제금지·활성 파티션 mtime 가드)·나머지 로그 클래스 파티션·reject parquet / 또는 봇 가동(shadow)→
forward 데이터 축적 → 대시보드 실데이터 채우기.

**[2026-06-29 D4-S3 retention 배치 완료 — trade_events 날짜파티션 gzip 압축 (`97e79fc`·대표님 /goal)]**: 순수 planner
`engine/exit_attribution/retention.py`(`RetentionPolicy`·`plan_file`/`plan_partition_dir`·결정론·I/O 무접촉) + 래퍼
`scripts/run_retention.py`(os.stat mtime + gzip/unlink·**dry-run 기본**·`--apply` 시만 변경·`--today` 주입 결정론·.done 멱등
마커·전 RunMode 파티션 순회·READ 외 네트워크/주문 무접촉). **trade_events 삭제 금지 코드-집행**: `TRADE_EVENTS_POLICY.
delete_after_days=None` → DELETE 액션 0(+`plan_partition_dir` assert 로 영구보존 불변식 재확인)·90d後 gzip 압축만(가역·
gunzip 복구). **활성 가드 2중**: 파일명 date >= today **OR** mtime date >= today → SKIP_ACTIVE(장수명 데몬이 닫힌-date 파티션
append 방어). **legacy 미접촉**(date 없는 `trade_events.jsonl`=닫힘 판정 불가·planner 미매칭). **.gz=아카이브**(raw-only reader
미포함=90d+ 데이터 rolling cohort 밖·plan §39 결정). gitignore `shared/logs/**/*.gz`+`.retention/` 추가. 안전 self-review:
유일 unlink 2경로=`_compress`(.gz 기록 後·데이터 보존)+DELETE 분기(trade_events 미진입). 신규 28테스트(policy 검증·planner
전 분기·script dry-run/apply/active-guard[오늘 date+최근 mtime]/never-delete/멱등 .done/legacy/no-op/invalid)·**pytest
4524→4552 회귀 0**·ruff clean·import smoke·실 shared/logs dry-run no-op(compress=0=90d+ 데이터 없음). 검수=`self-reviewed,
no cross-model`(Codex 영구중단·order-path 무관 batch·never-delete 불변식 테스트+assert+dry-run 기본). 🚨**launchd plist=
주인님 승인 대기**(스크래치패드 `com.stockbot.v3.trader.retention.plist`·평일 03:30 KST=cohort 03:00 後 순서보장·--apply·
scripts/launchd 보호경로). **남은 D4=나머지 로그 클래스(alerts/risk_score/rvol_band/reconciliation) 날짜파티션 + reject
parquet 롤업(후속 슬라이스)**. SSOT=flow/10/plan/05·DATA_LIFECYCLE §5 D4. **다음(대표님)**: 나머지 로그 클래스 retention /
봇 가동(shadow)→forward 데이터 축적 / plist 승인. **+ launchd plist 설치 완료**(주인님 승인·bootstrap+kickstart 검증
runs=1·exit0·no-op compress=0).

**[2026-06-29 D4 후속 — 나머지 로그 클래스(4) 날짜파티션 + reject gzip retention (대표님 /goal·owner "4개 전부+reject gzip")]**:
3 커밋. **공통 헬퍼 `engine/shared/utils/log_partition.py` 1소스화**(`886e294`): dated_log_filename/partition_paths·
kst_partition_date(UTC→KST·naive/bad→None)·dated_partition_path·append_dated_jsonl(record-ts 자기-라우팅). trade_events_filename/
trade_event_partition_paths 위임(behavior-preserving·기존 테스트 가드). ①**risk_score/rvol_band**(`886e294`): DynamicThresholdTracker
record(partition_date=trading_date) 날짜파티션 write + get_threshold/sample_count span read(legacy+날짜 chronological·
rolling-window `[-window:]` 선택 불변 → **threshold 값 불변** test_threshold_invariant_partitioned_vs_single 증명)·호출부
RiskScoreTracker/RvolBandClassifier partition_date 전달·RISK_SCORE/RVOL_BAND_POLICY(compress30/delete90·텔레메트리 raw drop·
rolling-window 라 최근 미압축만 읽어 임계 무영향). **order/activation-adjacent**(risk 사이징·rvol activation 게이트)이나 threshold
불변=동작 보존. ②**alerts/reconciliation**(`04def7b`): write-only audit를 **record-ts 자기-라우팅**(append_dated_jsonl=write
시점 at_utc stamp + 그 KST 날짜 파티션·**per-tick bind 불요**·24/7 데몬 cross-midnight 자동 정확)·make_alert_sink(out_telegram·
fail-soft 보존)+order_loop/observe reconcile finding_sink·ALERTS(c7/d30)·RECONCILIATION(c30/no-delete)·기존 알림 테스트 span
읽기 갱신. ③**reject_records**(`8813f75`): 이미 KR_<date>.jsonl 파티션 → RetentionPolicy.separator("_") 일반화 + REJECT_POLICY
(c90/d180)·run_retention (디렉토리,정책) targets 재구조[모드파티션×log정책 + reject_dir(--reject-dir·모드무관)]·gitignore
reject .gz·parquet=후속(pyarrow dep·owner gzip 우선). 신규 28테스트(log_partition 12·threshold 불변·alerts/reconcile partition·
multi-class+reject retention)·**pytest 4552→4578 회귀 0**·ruff clean·import smoke. 검수=`self-reviewed, no cross-model`
(Codex 영구중단·threshold-invariance 테스트가 order-adjacent 안전 증명). ④**reject parquet 롤업 ✅(`9650fe2`·graceful-optional)**:
goal 'reject parquet 롤업' 충족 — owner gzip dep-free 결정 존중 위해 **pyarrow 선택 의존**(`reject_rollup.py`: 순수
build_reject_rows[중첩→JSON 평탄화]·merge_dedup[first-wins·scan_id/symbol/reject_time 결정론] + parquet I/O[pyarrow lazy];
run_retention `--parquet-rollup` 옵트인·압축/삭제 前 실행=raw 보존 後 cutoff·pyarrow_available 선체크 → **미설치 graceful
skip**=배치 생존·exit0·gzip 그대로). 누적+dedup 으로 **180d raw drop 後에도 parquet 이력 보존**. gitignore .parquet. 신규
6테스트(평탄화·non-dict skip·merge first-wins·누적 보존[importorskip]·graceful skip·pyarrow write)·**pytest 4578→4582
(+2 skip pyarrow)**·ruff clean·실 dry-run graceful 확인. parquet 활성화=`pip install pyarrow`(owner 선택). **⇒⇒⇒ D4 retention
완전 완료**(S1 reader·S2 writer·S3 배치+launchd·후속 5 로그 클래스·reject parquet 롤업). SSOT=flow/10/plan/05·DATA_LIFECYCLE
§5 D4. **남은**: 계층 shrinkage(D1 taxonomy·optional). **다음(대표님)**: 봇 가동(shadow)→forward 데이터 축적 / D6 잔여 / 새 트랙.

**[2026-06-29 섀도우 봇 가동 점검 → 진입 제약 진단 → 슬라이스 1 완료 (대표님 "봇 가동시키면서 체크")]**: shadow
모드 가동(`restart_bot.sh start`·MODE=shadow)으로 observe_loop 실시세 점검. **부팅 전 경로 정상**(discord_bot Gateway·
trader_observe KIS 인증 auth_ok·counterfactual 파티션·주문 0·kospi_regime bull·자동스캔 catch-up→후보 37). 🚨**진입
0 진단**: 모든 후보 would_trigger=False. 근본원인 2(코드+로그+데이터 추적): **①activation_required union(AND) 차단** —
`activation_policy.baseline_conditions`가 후보의 여러 candidate_type 게이트를 union → 멀티-type 후보(INTRADAY_ORB+
SWING_BREAKOUT+EVENT_DRIVEN…)가 orb_hold(orb_high 0/37 부재)·catalyst_confirm(catalyst_age_sec assemble_signals
미배선)까지 required → 영구 NA(activation_engine: required 중 non-PASS면 PENDING) → would_trigger 영구 False. 후보는
'ORB 또는 스윙'(OR)인데 게이트는 AND. **②spread_ok 호가 미배선** — observe `with_depth=False`(observe_loop:1381·
rate-limit 절약) → snapshot.bid/ask None → spread_bps None → spread_ok 영구 NA(order_loop도 동일 게이트). 둘 다 NA라
모든 후보 영구 차단 = "시스템 전체 진입 불가"(observe만 문제 아님). 대표님 결정: type별 차별화 + 호가 함께 배선, 슬라이스
1→2→3(대시보드 시나리오 명시)→4(종목코드→한글명) 순서. **슬라이스 1 ✅ (`150d3f0`·order-path 진입로직 무변경=scanner-시점
게이팅·최저위험)**: merge_activation_conditions/baseline_conditions에 `available_levels` 게이팅 — 신호-의존 트리거
(orb_hold←orb_high·pre_range_hold←premarket_high·catalyst_confirm←catalyst_age_sec)는 그 정적 신호가 후보 key_levels에
실제 있을 때만 required(없으면 영구 NA 차단 방지). **안전 게이트 spread_ok는 게이팅 대상 아님**(항상 유지·무력화 금지·
호가는 슬라이스2). 라이브 트리거(rvol_confirm/vwap_control) 무관(진입 시점 평가). available_levels=None=기존 동작(하위호환).
catalyst 인프라 생기면 자동 부활(AB-0004). candidate_ranker:381이 frozenset(key_levels) 전달. 신규 테스트 5·**pytest
4582→4587 회귀 0**·ruff clean. 자체 narrow-verifier 4 불변식 TRUE(하위호환·spread_ok 항상유지·orb_high 유무별 orb_hold·
existing 게이팅)·self-reviewed, no cross-model([[feedback-no-codex-20260628]]). **통합 검증(원칙 G·재스캔)**: orb_hold
37→0·catalyst_confirm 12→0, spread_ok/rvol_confirm/level_respect 유지. **다음 세션=슬라이스 2 호가(bid/ask) 배선**(observe
with_depth=True→spread_ok 실제 평가→진입 열림·poll budget 2배 rate-limit 관리·order-path 인접 deep-review 최상). 그 후
슬라이스 3(대시보드 시나리오 유무 명시)·4(종목코드→한글명). 봇은 점검 후 정지(진입 0이라 데이터 무축적).

**[2026-06-29 진입게이트 슬라이스 2 ✅ 호가 배선 + shadow MAX_POSITIONS 캡 (대표님 "deep-review 최상 강도 진행")]**:
observe `with_depth=False→True`(observe_loop main()). snapshot.bid/ask 라이브 폴링 → assemble_signals spread_bps 도출
→ **universal spread_ok 실제 평가**(이전 영구 NA → activation PENDING → would_trigger 영구 False). order_loop은 이미
with_depth=True → **parity 맞추기**. **order_loop.py(실 주문경로) 무접촉 diff 0**(observe=read-only/counterfactual·주문/
체결/사이징 코드 없음). 폴 예산 env `OBSERVE_CALLS_PER_TICK`→`OBSERVE_CANDIDATE_SNAPSHOTS_PER_TICK` 개명(레거시 폴백·
기본 8·단위=스냅샷·depth면 콜 2배). **🔑 결정적 통찰(deep-review 적출)**: with_depth 플립이 그동안 휴면
(would_trigger 영구 False → shadow_lifecycle 한 번도 실행 안 됨)이던 **shadow 반사실 거래 경로 전체를 처음 가동**.
**deep-review 최상(자체 하니스 53 agent·order-path 렌즈·멀티보트 refute·loop-until-dry·self-reviewed no cross-model
[Codex 영구중단]) → 11 confirmed(MAJOR 2·MINOR 4·NIT 5)**, 전부 맹신금지 실코드 대조. **대표님 결정=권장안(캡+테스트
지금·나머지 전용 후속)**. ⟶ **지금 수정 4건**: ①ShadowBook **MAX_POSITIONS 캡**(shadow_lifecycle.py consider_entry·
order_loop `RiskEngine._chk_max_positions` 정확한 미러[새 심볼∧open≥max 차단·consider_manage 무영향]·env MAX_POSITIONS/
RiskParams 단일소스·**MAJOR-1 무한누적+force-poll HOT-cadence starve 근원 차단**·MINOR shadow parity 동시 해소)
②main() 콜사이트 테스트(with_depth=True+env 체인 캡처·build_observe_runtime default True라 revert해도 green이던 갭 차단)
③주석 정확성(rate-limiter=reactive backstop·proactive cap OFF·sequential latency가 실제 pacing) ④spread 테스트 과결정
would_trigger assert 정리(rvol NA가 강제 → spread 신호 0). **pytest 4587→4597**(신규 10: spread 3·main 4·cap 3)·ruff
clean·import smoke OK·order_loop.py diff 0 실증. **다음=슬라이스 2.5(라이브 shadow 가동 전 필수 게이트·전용 세션) =
shadow 충실도 하드닝**: ⓐ**PULLBACK_LIMIT 시장가 진입**(MAJOR-2·`_TRIGGERING_INTENTS`에 PULLBACK_LIMIT → would_trigger →
shadow가 snapshot.price[앵커 위] 즉시 진입; order_loop은 앵커 resting limit·풀백 시만 체결 → 팬텀 진입+per_share_risk
오가격→풀백 cohort 양방향 왜곡) → resting-limit 반사실 모델링(stateful) ⓑ**emit-before-persist 재시작 청산 이중계상**
(MINOR·D7·event_id가 관측 fill 가격 포함→replay dedup 실패) → deterministic event_id ⓒ**kill-switch 빈 워치리스트 거짓
표시**(MINOR·pre-existing 대시보드·depth 무관). NIT 5(레거시 env 재해석·depth 실패 backoff 부재 등)=수용/주석. ⚠️봇 정지
상태라 즉시 데이터 오염 없으나, 라이브 shadow 전 슬라이스 2.5 안 하면 cohort 오염(원칙 G). 그 후 3 대시보드 시나리오·4 한글명.

**[2026-06-29 진입게이트 슬라이스 2.5 ✅ PULLBACK_LIMIT resting-limit 모델링 (대표님 "풀 resting 모델링 강행")]**:
deep-review가 슬라이스 2(호가)를 검수하며 with_depth 플립이 휴면 shadow 거래경로를 처음 가동시킴을 적출 → 잔여
MAJOR-2 = PULLBACK_LIMIT을 shadow가 snapshot.price(앵커 위)에 즉시 진입+오사이징(order_loop은 앵커 resting limit·
limit으로 사이징·풀백 시 체결). **대표님이 ground-truth 2회 이의제기(order_loop도 paper에선 limit~즉시체결·진짜 resting
L3는 probe-gated·원칙A) 후에도 "풀 resting 모델링 강행" 선택** → 원칙A 지키며(관측가 기반 체결·기존 limit_reaper 재사용·
명시 env 파라미터) 충실 구현. **신규**: `consider_arm_limit`(would_trigger PULLBACK_LIMIT→앵커에 `PendingLimit` ARM·
**round_to_kr_tick down 후 limit으로 사이징**=order_loop:2004 동형·즉시진입X·trade_events 0)·`consider_pending`(매 틱:
stale reap→풀백[price≤anchor] 시 앵커 체결[`_open` 공유·canonical 체결가]→보류)·MAX_POSITIONS=positions+pending
(committed·order_loop committed_open 미러)·D7 persist/restore pending+`PendingLimit.__post_init__` 검증·observe
force-poll(positions+pending)·`_run_shadow_step` 라우팅(manage→pending→arm/immediate). **deep-review 2R(53→90 agent·
order-path 렌즈·멀티보트·loop-until-dry) 27 confirmed(MAJOR 6) → 도입결함 5건 맹신금지 대조 후 수정**: ①**plan-invalidation
reap 제거**(buy LIMIT은 stop까지 가려면 limit 먼저 통과=이미 체결 → price≤stop을 '취소'로 처리하면 gap-down 손실 trade를
cohort서 삭제=상방편향[invariant④]·order_loop 2099-2111 확인 → 이제 price≤limit이면 체결, gap-down은 체결 후 manage가
stop-out=손실 기록) ②**per-symbol isolation**(`_run_shadow_step` `_guard` 래퍼 — 한 종목 poisoned 레코드가 전체 shadow
step을 매 패스 죽이지 않게·플랜 §5.4 계약) ③**clock-skew self-heal**(decide_stale_timeout이 미래 submitted_at에 raise→
consider_pending이 corrupt로 reap·poison-pill 영구화 차단) ④**PendingLimit.__post_init__**(손상 복원 거부) ⑤**호가단위
내림 적용**("exactly order_loop" 주석을 참으로). 신규 22테스트·**pytest 4597→4619 회귀 0**·ruff clean·import smoke·
**order_loop.py 무접촉(diff 0)**·기존 38 shadow 테스트 통과(IMMEDIATE byte-동작 보존). 검수=self-reviewed, no cross-model
(Codex 영구중단). SSOT=flow/10/plan/03·MULTI_SLEEVE_BOOK. **다음=슬라이스 2.6(라이브 shadow 가동 전 잔여 충실도 sweep·
전부 pre-existing D0 갭·deep-review 적출·봇 정지라 즉시 위험 0)**: ⓐ**session/holiday gate 미적용**(MAJOR·observe가
is_kr_continuous_session을 노트로만 쓰고 진입 게이트 미적용→마감auction/공휴일 진입·order_loop은 hard-block) ⓑ**frozen
position on perpetual price gap**(MAJOR·영구 가격결손 포지션이 manage/청산 안 됨→영구 OPEN+MAX_POSITIONS 슬롯 누수·
pending side는 2.5서 해소·position side 잔존) ⓒ**stop-source scenario vs ATR**(MINOR·shadow=scenario_stop, order_loop=
ATR sizer stop+support_floor→per_share_risk/R 발산·cohort 핵심지표) ⓓ**emit-before-persist 재시작 이중계상**(MINOR·D7·
deterministic event_id) ⓔ**zero slippage net-R 낙관**(MINOR·D2) ⓕ**exit-fill event_id collision**(MINOR·동일 qty·price
leg dedup·aggregate 무영향·per-leg audit만) ⓖ**kill-switch 빈 워치리스트 거짓표시**(MINOR·대시보드 derivation). 그 후
슬라이스 3(대시보드 시나리오 명시)·4(종목코드→한글명).

**[2026-06-29 슬라이스 2.6 6항목 완료 — shadow 실거래-충실 sweep (대표님 /goal "이순서로 2.6 착수 진행 완벽하게")]**:
north-star=[[feedback-shadow-faithful-to-live-20260629]] shadow 충실도 타깃=실거래(live)지 paper 아님(paper 가짜체결
버림)·net-R 좋으면 소액 실계좌 전환. 확정 순서 ③ slippage → ④ stop-source → ①② gate/lifecycle → ⑤⑥.
**③ slippage ✅ (`5417b2b`)**: MARKET 체결에 실거래 slippage(IMMEDIATE 진입↑·청산 SELL↓·LIMIT 0)·half-spread(라이브
bid/ask)+Almgren taker·flat fallback·Bouchaud size항 ADV부재 보류·net-R 이중계상0(체결가 내재)·apply_slippage 기본
False=byte-identical·main()=True. narrow-verifier 7/7 TRUE·신규5·pytest 4624. **④ stop-source ✅ (`5417b2b` 다음 미커밋→이 커밋)**: shadow가
scenario_stop 대신 order_loop과 동일 ATR sizer stop(`size_long`·atr_mult x atr·support_floor lowering·notional cap)
사용 → cohort R 분모(per_share_risk) 실거래 일치. ATR=obs.indicators.get_atr(D0-S4 가용)·support_floor=watch·
EntryEvalRow plumb·RiskSizer+SizingParams(SIZING_* env order_loop 동일 빌드)·nominal_equity(risk_amount=nominal R 예산
환산)·`_resolve_stop_qty`(sizer 주입=ATR / 미주입=scenario_stop byte-identical)·ATR 부재→no entry(order_loop 동형).
cohort R-multiple이라 qty 불변. ③④ 조합(프로덕션=slippage+sizer) 테스트 포함·신규8·pytest 4629·order_loop 무접촉.
**① session/holiday gate ✅ (`3af4572`)**: shadow entry/fill 을 _shadow_session_open(is_kr_continuous_session ∧
거래일캘린더 비휴장·fail-soft)으로 게이트(order_loop session_open 미러)·manage/reap 은 세션무관·ObserveRuntime.
trading_calendar(KrTradingCalendar opt-in·main True)·consider_pending session_open·신규4·pytest 4633.
**② stale-protection ✅ (`cf3d471`)**: ShadowPosition staleness+last_seen_price·consider_stale(blind 틱++·stale_ticks
이상 ∧ last danger zone[stop<last<=stop+proximity_r*R]면 _force_full_exit[DATA_STALE_FORCED_EXIT·마지막 관측가]·
아니면 held=order_loop _stale_protection ticks3·proximity_r0.5 미러)·_run_shadow_step blind→consider_stale·
_build_closed_outcome(exit_reason/tier 인자화 리팩터)·신규5·pytest 4638. **⑥ kill-switch ✅ (`b0a2510`)**: ObserveReport.
kill_switch_active 권위값 직접(gate reasons 역산 폐기·0후보 거짓표시 해소)·신규2·pytest 4639. **⑤ exit event_id 결정성
✅ (`14f17c8`)**: ShadowPosition.exit_leg_seq·청산 event_id (trade_id,leg) keying·price=None(가격독립)→replay dedup+
collision 해소·_emit_fill leg 파라미터·신규3·pytest 4642. **⇒⇒ 슬라이스 2.6 6항목 전부 완료**(③④①②⑥⑤·전부
order_loop.py 무접촉·apply_slippage/sizing_params 기본값 byte-identical=기존 테스트 보존·D7 persist 확장[staleness/
last_seen_price/exit_leg_seq]·검수=self-reviewed[③ narrow-verifier 7/7]). **⇒ 전체 2.6 통합 deep-review 완료
(`425f033`·94 agent·order-path·28 confirmed) → 도입/직결 결함 수정**: ①**MAJOR kill-switch 소스 미배선**(⑥는
report 권위값화만 했고 observe main 이 run_observe_loop 에 실 콜러블 미주입→default lambda:False→kill 영구 무시·
대시보드 OFF·shadow 가 kill 중 진입; order_loop처럼 매 패스 read_active(kill_switch.json) 콜러블 주입으로 해소)
②**MINOR stale 강제청산 slippage**(②_force_full_exit 무비용→③와 비일관·flat fallback 적용) ③**정직**(consider_stale
주석 "cohort 누락 차단" 과claim→DATA_STALE∈ALPHA_EXCLUDED 라 trade 기록되나 alpha 엣지 제외=order_loop 동형 정정).
신규2·pytest 4644. **2.7 잔여(전부 MINOR/pre-existing·봇 정지라 즉시 위험 0)**: daily-loss/cumulative-drawdown/gross
진입게이트(nominal-equity P&L 모델)·entry crash-before-persist orphan+divergent-replay double-leg(dual-write 하드닝)·
entry_arrival=slipped fill(slippage 귀속)·nominal_equity notional-cap 선택편향·테스트 커버리지(D7 partial-exit restart·
production config 통합·blind-stale wiring). **다음=2.7 잔여 / 슬라이스 3(대시보드 시나리오 명시)·4(종목코드→한글명)**.
봇 정지(데이터 무축적·라이브 shadow 전 충실도 sweep 완료=대표님 "결과 좋으면 소액 실계좌 전환" 게이트 충족 방향).

**[2026-06-30 전략 결정 — 국장 알파 살 붙이기 트랙 진입 (크립토 비교 후 대표님 결정)]**: 크립토 자매봇 매매과정
정밀 매핑(Explore+직접 정독)·비교. **결론**: 둘 다 7계층(observe→decide→risk→execute→manage→learn) 동일 골격이나
크립토는 **딥리서치→설계→구현으로 알파 살을 다 붙이고 가동**(graded conviction 진입·Half-Kelly+shrinkage·18 관리모듈
LIVE 배선·닫힌 학습루프). 주식봇은 **뼈대(engine/ 갈아엎기)+측정충실 shadow(슬라이스 2~2.6)까지·알파 살 미착수**.
⚠️**프레이밍 정정**(대표님 지적): 크립토가 "build-fast"가 아니라 *조기 가동→오염 데이터→갈아엎기* 중 = 조기가동이
실수(V2 사망·원칙 G와 동일). → 제 "봇 가동 먼저" 추천 **철회**. **옳은 방법=뼈대→딥리서치→설계→구현(살)→가동.**
**대표님 결정**: ①국장 알파 살 완성 → ②shadow 가동 실제작동 확인 → ③미장(별도 설계·V2 참조·시간대/API 성격 달라
국장에 끼워넣지 않음). 미장 지금 손대면 이도저도. **국장 살 프로그램**(foundational-first·한 세션 1컴포넌트·SSOT=
memory project-kr-alpha-flesh-track-20260630): **A graded conviction 진입+사이징**(고정-R→연속등급×fractional-Kelly+
소표본 shrinkage+scout tier=AB-0009/0008·크립토 grade/kelly ref·**시작 추천**)→B 능동관리 거버너(flow/09 배선+dynamic-TP
재앵커/reverse/persona·크립토 18 manage)→C scale-in/pyramiding(tranche_plan)→D multi-sleeve→E 학습 폐회로(shadow 가동
후 Stage-2). **2-Stage**(구조=문헌 prior 딥리서치→shadow 가동→실데이터 정합·크립토식)·살은 **shared decider 계층**에
지어 shadow+order_loop 공용·검수=자체 deep-review(Codex 영구중단). 코드 변경 0(전략 결정·memory/STATUS만). **다음=
A graded conviction 진입 딥리서치(대표님 시작점 확정 시).** 2.7 잔여(daily-loss/drawdown gate 등)는 살 프로그램 B/E에 흡수.

**[2026-06-30 뼈대 1:1 심층감사 + cosmetic 정리 (대표님 /goal "계층별 1:1 심층감사 4에이전트 + 빈디렉토리/validate_state regex
정리·완벽하게 문제없도록")]**: 크립토 동형 4-에이전트 병렬 계층별 design↔code 1:1 감사(①discovery/signals/market_context
②ranking/boundary/activation ③risk/entry/position/exit ④orchestration/measurement/shared/output). **총평=뼈대 구조 견고**:
HIGH 0·기능드리프트/placeholder/naked/fail-open/TODO 0·order-path 안전불변식 전수확인·출력채널(out_discord/out_telegram PyPI
shadow 회피·alert 비차단)·공유계약(candidate 금지필드 방화벽·trade_journal emit↔builder)·라이프사이클(retention/cohort/D2비용/
D7페어링) 정합. **적출=MED 1·LOW ~10**(거의 doc/comment drift). **맹신금지로 agent over-flag 2건 기각**(rvol_band docstring/
property=corroboration 메커니즘 activation_engine:114-147 실배선·tested accessor). **보완 완료(`95d65db`)**: conditions
죽은 _DEFAULT_TIER 제거·classify "overrides"→additive 주석·kospi_regime_feed+kis_index_records docstring(kospi_trend_ok
게이트 영구제거 반영·sibling 정합)·factor_snapshot 계약 정직화. ruff clean·테스트 무회귀. **🚨owner 액션 2건 → 둘 다 owner 승인으로 해소 완료**: ①**MED
factor_snapshot producer 배선 완료(`0719f1b`)**=scan_runner.run_scan_once/run_measurement_scan_once에 factor_snapshot_dir
파라미터(None=배선 전 byte-identical no-op) + build_jsonl_factor_snapshot_sink → durable 경로(capture_rejects)서 주입.
코호트 분리(reject 동일 규율): 거래=shared/factor_snapshots·측정 M-INTAKE=shared/measurement_factor_snapshots. orchestrator
now_iso 게이트+fail-soft 그대로·trade-inert. gitignore 추가·신규 테스트 2·전체 pytest exit 0·ruff clean. forward-IC
소비자(S4)는 봇 가동 후(measure-first·원칙 G). ②**validate_state.py PATH_IMPACT regex 정정 완료(`f098471`)**=stale
v3_trader/common→engine/ 경로(risk_sizer/position_manager/shadow_lifecycle/entry_decider under-tag 해소). validate_state.py가
manifest 해시-추적이라 owner가 manifest 재bless(owner-T1 승인경계·`!`로 직접 `manifest.py --generate` 실행)로 새 baseline
확정 → manifest --verify OK·test_aibrain_state green. (패치 보존본 scratchpad/validate_state_regex_fix.patch=적용됨). **🔭알파-살 트랙 최우선 기능항목 플래그**: level_respect가 resistance/support 둘 다 부재 시 NA 반환(conditions.py:252)
→ SWING_BREAKOUT/PULLBACK 후보가 레벨 없이 오면 영구차단 가능=slice-1 orb_hold 동형 over-block(대표님 "과한 차단게이트" 우려
직결·단 multi-key 의존이라 order-path-인접 기능변경=전체검수 단계 처리). 빈 디렉토리 정리(v3_trader/{runtime,loop,adaptive,
audit,risk,interface}=__pycache__ cruft 제거·git 무영향). 검수=self-reviewed, no cross-model. **⇒ 감사 + owner 액션 2건
(factor_snapshot 배선·validate_state regex+bless) 전부 해소·흠 0.** **다음=A graded conviction 진입 딥리서치(알파-살 트랙·
대표님 시작 확정 시).**

**[2026-06-30 대시보드 오픈 포지션 현재가+미실현손익 (대표님 요청·`2e35e38`)]**: shadow 진입 확인 후 대표님이 오픈
포지션에 현재가·수익/손실 표시 요청. ShadowPerfReader 가 shadow_book.json(ShadowBook D7 영속)의 last_seen_price
(observe 루프 관측 실시간 KIS가)를 trade_id 로 join → 현재가/미실현손익(gross)/미실현R/수익률% 산출. **별도 시세 피드 0**
(no-secrets 불변 보존). 현재가/entry 둘 다 유한값일 때만 산출·아니면 None(봇off·진입직후 미관측=정직). gross 전용
(net=D2 후) 정합·파일 부재/손상 fail-soft. index.html spOpenPos 컬럼 추가(cls/rBadge). 신규 테스트 2(round-trip·honest-None)·
ruff clean·node --check JS OK·import smoke. dashboard-redesign 잔여 "오픈포지션 현재가 라이브 join" 해소. 검수=self-reviewed,
no cross-model.
**[2026-06-30 대시보드 "—"/종목코드 후속 (대표님 버그 리포트)]**: ①**"—" 원인 = 대시보드 프로세스가 stale**(python -m
dashboard.app PID 월요일 기동 = 커밋 前 옛 ShadowPerfReader → current_price_krw 키 부재 → 프론트 "—"). reader 는 실
shadow_book.json 으로 정상 산출 검증(041830 인바디 +13731·111710 남화산업 +22534·trade_id 매칭 완벽) → **대시보드
재시작이면 해소**(코드 변경 불요). ②**종목코드→한글명 (`a4eb291`)**: TickerNameResolver(pykrx 무인증·시크릿 0·ScanReader
공유)를 ShadowPerfReader 주입 → 오픈/청산/근거 행 name 부착(미해결/무resolver=코드 fallback·백그라운드 채움)·index.html
symLbl(한글명+작은 코드). pykrx 실해결 확인(인바디·파마리서치·남화산업). 신규 테스트 2·ruff·JS·dashboard green.
**⚠️ 대시보드 재시작 필요**(두 수정 다 새 코드라 재시작 전엔 미반영). **다음=A graded conviction 진입 딥리서치(알파-살 트랙).**

**[2026-07-02 살 붙이기 前 정지작업 — aibrain 공통키트 상속 배선 + codex/docs/중복 정리 (대표님 지시·커밋 5건)]**: 알파-살
착수 前 프로젝트 정지·정리. **①aibrain 통합키트 상속 배선(`195a991`)**: 오늘 `~/aibrain/main/`(MAIN·PIPELINE·agents
DOCTRINE/ROLES/DISPATCH·deep-review.js·installed.yaml stage_map)로 통합한 공통 메인지침을 V3가 상속하도록 배선 —
CLAUDE.md "지침 2층 구조" 배너(공통 상속 + V3 전용 red line: 보안 방화벽·order-path·shadow), `_SHARED_DOCTRINE`/
`_ROLE_PLAYBOOKS`/README 상속 배너(무손실). **build 팀 완전배선**: `coder`(maker)·`qa`(verifier) V3 배포(DISPATCH/
PIPELINE 로스터가 전엔 크립토만 소환 가능하던 것 해소)·backtester 미배포(V3 backtest.py 없음·원칙 A). 전역 배포
`~/.claude/agents/`(researcher·code-reviewer·test-auditor)·`~/.claude/skills/`(investigate·root-cause-trace·safe-probe
심링크→aibrain SSOT). **②codex 검수 제거(`054d690`)**: `.claude/commands/codex-*`(5)+gpt-structure.md 삭제([[feedback-no-codex-20260628]])·
6안전불변식/5퀀트축은 verifier 본문 인라인이라 유실 0·verifier tools에서 mcp__codex 제거·CHECKS 자체스택 전환. **🔧
prompt_drift_audit.py 근본수정**: `~/aibrain/main/...` 홈/외부 참조를 repo-상대로 오인 MISSING 오탐(오늘 재배선 잠복버그)
→ finditer로 절대/홈경로 skip. **③docs·중복 정리(`143e3d7`)**: 죽은/흡수 설계문서 8삭제(DEAD 6 inbound 0/superseded
+ 선행초안 2 skeleton 흡수·git 이력 보존)·dangling 참조 4건 후속 SSOT 재지정(24개 live SSOT 보존·"싹 삭제" 아님).
워크트리 2개(p2-6·festive) remove --force=**20M 회수**·잔재파일(log.prev·token.lock ×2) 삭제. **④사전존재 변경 커밋**:
intake 백로그 갱신(`c1fd5f5`·engine/ 경로 정정+신규 5건)·dashboard day 배지(`1c3572b`). **scripts vs engine 근거 규명**:
정상 분리(engine=라이브러리 단방향↔scripts=엔트리포인트/배치/probe)·probe 7종=점화前 재검증용 의도보존. **도구 점검**:
CLI(agent-reach·mcporter·yt-dlp·gemini·ollama·codex) 호출 확인·exa/insane-search 미설치=키 필요/Jina 커버→투기적 설치
안 함. 검증: pytest 4522 전체 통과·drift audit ✅·ruff clean·`git status` clean. 검수=self-reviewed, no cross-model
(정지작업·order-path 무접촉). **다음=알파-살 A graded conviction 진입 딥리서치(대표님 시작 확정 시).**

**[2026-07-02 AI-OS 전면감사 (대표님 /goal — Agentic System Architect 감사·Phase1~7 보고) + 안전수정 5건]**:
4 병렬 감사(코드구조·.claude/지침·aibrain·docs/dead-asset)+메인 직접 재검증(맹신금지). **핵심 적출**: ①CRITICAL
codex MCP 여전히 등록·활성(.mcp.json+settings.local)=금지가 prose-only→**등록 해제 완료(기계 집행)** ②CRITICAL
컨텍스트 주입 unbounded — CLAUDE.md 94.8%(140KB)=STATUS `현재:` 전문 미러(sync_claude_cursor 캡 없음·일 ~11KB
증가)+rules 52KB+MEMORY.md 26KB≈226KB/세션·workflow.md "200줄 상한" 5.4배 위반 ③CRITICAL session_boot_context
hook이 head-anchored 발췌([:9000][:1600])로 **11일 stale 커서**(6/21 개시문) 주입=목적 반전(이 세션서 실증)
④CRITICAL logs/ tracked plist 3종+~/Library/LaunchAgents 설치본이 소멸 모듈(v3_trader.runtime.*) 참조=재기동 시
crash landmine(현재 bootstrap은 cohort·retention만=안전) ⑤MAJOR: AGENTS.md 124KB dead(Codex 의무 강제 서술·
`.Codex/rules/` 부재 참조·소비자 0)·dashboard_producer.py 참조 0 dead·docs/module_map.md 죽은 경로 99건·
phases_archive/detail 6-14 이후 방치(STATUS 비대의 근본원인=완료 이관 계약 파기)·pyproject build-backend 실존
안 함(`setuptools.backends.legacy:build`)·aibrain 배출계층 미가동(JOURNAL 1파일 사멸·record_cycle/housekeeping
고아)·memory/ 고아 43파일(47%). **안전수정 실행 5건(order-path 무접촉·가역)**: codex MCP 등록해제(.mcp.json
비움+settings.local enabledMcpjsonServers 정리)·/verdict 커맨드 죽은 모듈경로→engine.measurement.* 정정·
CLAUDE §4 죽은 완료게이트(`ruff check common/`)→make lint 스코프 정정·agents/README dangling codex-* 정정·
PHASES.md 6일 stale 동기화(10·11·12 ✅·Codex 문구 제거·현 트랙=알파-살). 검증: drift audit ✅·관련 pytest 21
passed·validate_state/manifest ✅. **owner 결정 대기(보고서 Phase 6)**: (a)sync_claude_cursor 캡+커서/저널 분리
(STATUS→archive GC 재가동=컨텍스트 -100KB+/세션) (b)boot hook tail-anchor 수정 (c)AGENTS.md·.codex/·.agents/
삭제 (d)logs/ plist 3종+설치본 정리 (e)gemini-review.md 폐기 (f)module_map 일괄 갱신 (g)dashboard_producer.py
+빈 scanner 패키지 제거 (h)pyproject backend 수정 (i)rules 死 Codex 절 아카이브 이관(~20KB). 검수=self-reviewed,
no cross-model(감사·설정변경·코드 무접촉). **다음=알파-살 A 딥리서치 or 감사 owner 결정 항목 집행.**

─ 이하 직전 트랙(뼈대 통합·substrate) 산출 history ─
[2026-06-20 뼈대 통합 트랙 — flow SSOT 정착 + 지침 절차주의 폐기 (대표님 /goal)]
대표님 /goal: 봇 데이터수집 중단(결함 많은 상태선 무의미), **이론-완벽 뼈대 먼저**. 흩어진 거 다이어그램대로
연결→살→돌리며 사후튜닝. 목표=**최고 수익률**(안전 추구 아님). 단계 워크플로우=자료조사(flow/NN/research)→
구현계획(flow/NN/plan)→갈아엎기→검수(Codex+자체 둘 다 꼼꼼히)→보완→재검수. **이번 산출**: ①**진단**(발굴
스캐너=건강[엉킴 2: _build_ranked 다책임·시장맥락 5곳 분산], 실행=order_tick 733줄 god-function 압착,
**수익학습 루프[19 청산→attribution→04 환류] 물리 단절**[trade_journal·shared/events 부재], MISSING=시장맥락
단일레이어/Allocator/time-stop/carry-seed) ②**flow/ 12단계 체계 + 마스터플랜 SSOT**(`flow/00_OVERVIEW.md`:
뼈대지도·진단·통합순서·워크플로우·§7 골든불변식; Codex gpt-5.5 xhigh 검수로 사실오류 5건 정정[env 방화벽=활성
fail-closed·11 verdict배선·4-job명칭·9 WRITE 명시·Allocator 범위]) ③**자료조사 무기고**(twitter CLI·yt-dlp·
ollama웹검색·deep-research·GPT Pro·Massive Market Data)+**검수단**(Codex 5종·gemini·gpt-structure·deep-review·
narrow-verifier·서브에이전트)를 마스터플랜 §4에 박음 ④**검수 규율 3 SSOT**(`_SHARED_DOCTRINE`·`internal_review`·
`workflow.md`) 정리=검수 강화(order-path 강도 최상)·**attended 점화게이트/order-path 후순위/measure-first 절차주의
제거**(Codex 일괄검수 CRITICAL 0·검수 약화 0 확인 + MAJOR 보완 반영: _SHARED_DOCTRINE §5·internal_review §3/§6/§7·flow §0).
**03 진행**: 자투리 보완·커밋 완료 → 03 자료조사 2 Workflow(market_context 6 + 하락장 4주제, 2.2M토큰, `fd9ffef`) →
대표님 4결정(Q1 매물대유지·Q2 보수weight·Q4 board필드·Q3 하락장=차단X 긴TF지지 분할매수) → **market_context 1차 PR
완료·커밋(`6ca95fb`)**: scan-level MarketContext provenance(byte-identity·ranking-inert, Codex xhigh 검수 CRITICAL 0·
MAJOR 2 보완[from_dict tolerant·hard_block reason 검증], 신규테스트 20·전체 baseline 통과). **하락장 playbook
1단계 완료·커밋(`c049740`)**: 긴 TF(일봉+주봉) 지지 cohort — htf_support(zone producer·hold/broken/reclaim 상태기)·
compute_bear_accumulate(VALUE_PULLBACK ∧ HTF zone → BEAR_ACCUMULATE_NEAR)·ranker 배선(scanner-side·family={}·랭킹
inert·Mode A). Codex xhigh 검수 MAJOR 3 보완(주봉 포함 필수·zones 직접선택·avg_vol_window). 신규테스트 17·전체 통과.
**대표님 /loop 완전 자율권한(2026-06-21)**: 이론 완성까지 개입 없이 자율 루프·자가 업그레이드·매매흐름/파일 자율
재설계([[feedback-autonomous-loop-20260621]]). **flow/10 수익학습 루프 복구 진행(2026-06-21)**: trade_journal substrate
— 현 청산 경로(`_apply_exit_fills`)가 gross realized만 남기고 exit_reason/MFE-MAE/비용분해/entry snapshot을 버려
물리 단절. 자료조사 4(Workflow synth는 API 529 불발→메인 직접 종합, `d326dc6`) → **① 스키마**(`49cdaa4`,
common/contracts/trade_journal.py: ExitReason taxonomy 10·EntrySnapshot vs ClosedOutcome look-ahead 구조분리·
TradeEvent 멱등원장·make_event_id·common/quant PnlAttribution 컨테이너; Codex MAJOR 4 반영[feature_snapshot
look-ahead 가드·required fail-loud·nan→None·event_id canonical-JSON]) → **②③ 함수**(`9fd5a75`,
compute_trade_efficiency[Chande]+compute_pnl_attribution[6-way IS parent identity EXACT 테스트핀]; Codex MAJOR 2
반영[Excursions 부호 invariant·non-finite 검증]). 전부 pure·trade-inert·order_loop 무접촉(byte-identity). 각
전체 baseline 회귀 0. → **④ cohort 집계기**(`59076c7`, common/quant/trade_journal_cohort.py:
build_cohort_stats — setup별 expectancy_R/SQN/PF/payoff/net R·소표본 shrinkage·alpha_eligible 필터; Codex
MAJOR 1 반영[malformed R bool/str 오염·크래시 → _pnl_from_dict numeric 정규화 + 집계기 bool/비numeric 가드]).
자율 재설계: 빌더는 sink payload 의존이라 ⑤로 이동(dangling 회피·원칙 D), ④=ClosedTrade[] 입력 순수 집계기.
**flow/10 ⑤ 빌더+sink 판단**: payload 계약이 order_loop sink 구현에 의존(빌더 단독 = payload 추정·원칙 A
위반) → ⑤ 빌더+sink는 order-path 묶음(라이브 점화·마스터플랜 08/09 후)으로 보류. **flow/10 pure substrate
①②③④ 완성.** **04 _build_ranked 분해 완료**(`73cd8a3`, 마스터플랜 §3 item 3·엉킴#2 해소:
_merge_specialist_votes[책임3·4]·_tag_confluence_cohorts[책임5·6] 추출·byte-identity·Codex 직접실행 동일
실증·전체 baseline 회귀 0). **market_context 2단계 진행(시장 국면 인지=고수익)**: 자료조사(`10ff26d`, GPT Pro+grep 검증: index OHLCV
provider 부재·VKOSPI 부재·trend/vol 방법론) → **① trend_state**(`b26b596`, common/quant/market_regime.py:
SMA/Wilder ADX/Donchian 5-vote·ADX 강도게이트; Codex MAJOR[corrupt OHLC fail-closed _bar_ok]) → **②
volatility_state**(`68a93af`, realized-vol/ATR percentile·mid-rank·zero-disp guard·board 절대값 fallback;
Codex MAJOR 2[상수 RV panic 오분류 수정·research ATR percentile 축 추가]). 둘 다 pure·trade-inert·order_loop
무접촉·각 baseline 회귀 0. **③ build_market_context 배선 완료**(`8acd928`, index_bars optional → BoardContext
trend/vol/composite_regime + raw metrics provenance; index_bars None→stage-1 byte-identical[Codex MAJOR:
to_dict None-drop]; ranking-inert·board independence 확인). **market_context 2단계 pure substrate(자료조사
`10ff26d`+①trend `b26b596`+②volatility `68a93af`+③배선 `8acd928`) 완성.** **④ kr_flow_state 완료**(`1932639`, 외인/기관 수급 z-score→foreign_accum/distrib/neutral·primitive 입력으로
common 단방향 유지; Codex SOUND·MINOR 2). **market_context 2단계 sub-state 4축(breadth+trend+volatility+
kr_flow) 완성**(provenance·ranking-inert·각 byte-identity·forward 측정용 raw metrics 동결). **다음(자율)**:
index/flow OHLCV provider(라이브 fetch·KOSDAQ ticker probe=게이트)·sector/theme/microstructure sub-state는
봇 off서 보류. **05 boundary PIT 충족 확인**(asof_session=trading_date·code_sha=git_sha 이미 candidate_writer
주입·reject_tracker가 git_sha cohort 측정중; 추가 cutoff_ts/manifest는 후속). **Allocator 자료조사 완료**
(`bc48b0a`, flow/07: fixed-R 기본·Kelly 후속 ≤0.25·capital_accounting 선결·SHADOW·소형주 liquidity cap>alpha·
regime soft label; skeleton D/C0-6/CX-3 정합). **portfolio_allocator pure 완료**(`a8ef013`, common/quant/portfolio_allocator.py: 총 R 예산·drawdown
throttle·ranked-priority passthrough cap-dict·SHADOW·primitive 입력·order_loop 무접촉; Codex MAJOR 1[중복심볼
fail-loud]+MINOR 3[signed_drawdown_frac·zero_base 라벨·overflow 가드]). substrate-first로 ②를 ① 앞에 진행
(order_loop 무접촉이 긴 세션 안전). **liquidity cap 완료**(`cc0982c`, ADV 참여율·sqrt-law impact·소형주 보호·
order_loop 무접촉·Codex MINOR 2). **★Allocator pure substrate 완결**(`18c5e61` liquidity 통합 — 자료조사
+portfolio_allocator+liquidity cap+통합·notional 축소시 risk 비례·ranked 예산 재분배·Codex SOUND·MINOR
budget_passthrough). **deep-review 교차정합성 검수 완료**(`4d072ae`, ultracode Workflow 34 agent·6렌즈 →
substrate 7파일 confirmed 2 MINOR 하드닝[_opt_float non-finite·feature_snapshot defensive copy]). **★capital_accounting 추출 완료**(`cc3e64c`, plan `92cfad2`: order_loop._compute_gross_exposure+GrossExposure
→ v3_trader/runtime/capital_accounting.py·verbatim sed byte-identity·호출부 2곳·order_loop import만). Codex
/codex-safety(order-path) **byte-identity PASS**(CLASS/FUNCTION IDENTICAL·call-site 동일·import cycle 0·RG-M2
cap invariant 보존)·CRITICAL[untracked→git add]+MAJOR[test_gross_exposure import 갱신] 반영·baseline 회귀 0.
gross SSOT 분리=Allocator 선결 충족. **would_allocate SHADOW 배선 plan 작성 완료**(`e5c92f4`, flow/07/plan/02:
entry phase에 allocate_portfolio 순회前 1회·OrderTickReport.allocation_plan SHADOW 필드·주문 qty 무변경
counterfactual·검수단 명세). **★봇 off 단계 scanner-side pure substrate 대량 완성**(flow/00 §3 진척 `8321d35`:
item 1·2·3·5·9 ✅). **★time-stop governor 순수 decider 완료**(`912d921`, flow/09 — MISSING 4종[시장맥락·
Allocator·time-stop·carry-seed] 중 time-stop 채움): v3_trader/position/time_stop.py `compute_time_stop` —
dead-money **조건부 vertical barrier**(López de Prado triple-barrier 라이브 적용; INITIAL_RISK ∧ bars≥stall_bars
∧ mfe_r<min_mfe_r → TIME_EXIT[ExitReason.TIME_STOP]). protective stop=loser·trail/TP=winner가 비우는 중간
(기회비용)을 회수=자본 재배치(수익 직결). MFE 게이트가 모든 분기에서 winner 보호·current_r record echo만·
honest-None·계약위반 fail-loud·order_loop 무접촉(invalidation.py 선례). 자료조사·plan flow/09/{research,plan}.
검수 둘 다: Codex gpt-5.5 xhigh 2R(MAJOR[StrEnum 값-동등 footgun raw "initial_risk"→live exit] 수정·최종
sound CRITICAL 0) + ultracode Workflow deep-review 23 agent(3 confirmed→**Design 1 수렴**: MFE-독립 hard
horizon이 high-MFE INITIAL_RISK winner flush[실코드 order_loop.py:954-961 검증]→max_bars 제거 단일 stall·
min_mfe_r>0 강제[stall unreachable footgun]). 테스트 37(winner-protection-at-horizon 회귀핀)·4285 passed·회귀 0.
**★MFE-armed breakeven stop(giveback 보호) 완료**(`b6052dd`, flow/09 — time-stop과 짝): stop_manager.
arm_breakeven_stop — pre-TP1 giveback 갭(현 체인은 breakeven=TP1만·trail=RUNNER만 → INITIAL_RISK서 +0.9R가
-1R로 1.9R swing 무방비) 차단. mfe_r≥arm_r면 stop을 entry+lock_r·R(=breakeven)로 raise_only. 순수 stop
geometry(order_loop 무접촉). ⚠️정직: breakeven stop은 보편적 선 아님(Kaminski&Lo)→측정 도구·forward가 net
expectancy 개선 입증해야 live(원칙G)·BE-lock/MFE-giveback/ATR-Chandelier 3정책 SHADOW 비교는 plan에. 검수
둘 다: Codex CLEAN(해석점→config-first) + deep-review 23agent 2MINOR[entry/per_share_risk 미검증→nan silent
no-op·+inf 강제청산·음수R loss-lock→geometry 무조건 fail-loud 가드]+NIT 반영. 테스트 36·전체 4321 passed·회귀 0.
**하락장 1단계-3 support_zone_state 배선 완료**(`3c58c9b`, 대표님이 트리로 띄운 dangling 해소): compute_support_
zone_state(hold/broken/reclaim)가 빌드·테스트만 되고 소비처 없던 것 → htf_support.compute_support_zone_state_tags
+ candidate_ranker._tag_value_cohorts 배선(SUPPORT_ZONE_{HOLD,BROKEN,RECLAIM} cohort 태그=BEAR_ACCUMULATE
층화·family={}·랭킹 inert·look-ahead-safe). Codex CLEAN. 테스트 4신규·4325 passed. **하락장 1단계(htf_zone·
bear_accumulate·support_zone_state) scanner-side 완성.** (1·2단계 ranker 배선은 c049740에 이미 완료였음 — 트리
정정.) **대표님 브리핑 지침(2026-06-21)**: 보고는 깔끔한 트리(✅/⬜·테스트수·다음) — [[feedback-briefing-format-tree]].
**flow/09 통합 배선 청사진 완료**(`cc4b0da`, plan/02): ATR-Chandelier 신규 검토→**기존 common/quant/chandelier.py
존재**(LeBeau·backtest 배선)→신규=중복(원칙D)+parity 깨짐, MFE-giveback trail②도 =기존 trail_stop 수학적 동일
→ **exit/stop 영역 포화·추가 governor 중복**. 대신 통합 청사진(메타 단일확장 ManageContext[bars_held·mfe_r 공유·
atr]·우선순위 체인+상호작용 해소[arm_r<tp1_r·time-stop⊥giveback mfe 배타·chandelier vs fixed-R=max]·SHADOW 승격
게이트·chandelier parity·배선 순서). **⇒ flow/09 pure substrate 완비**(기존 protective/TP/trail+chandelier +
신규 time-stop/giveback). Codex 자문 기반(thread 019ee95a). 코드 무변경.
**★변곡점 확정(2026-06-21)**: 봇-off **신규-기능** substrate 완전 소진·item-by-item 검증(ATR-Chandelier=기존
chandelier.py 중복·MFE-giveback trail=trail_stop 동일·carry-seed=오케스트레이션 결합+thesis_store 중복·05
cutoff_ts=created_at_utc가 이미 look-ahead 앵커[thesis_tracker:218] 중복). 11모듈 정합 검증(dangling0·mfe_r drift0).
대표님 결정 알림 전송. **봇-off는 신규기능→사전-라이브 안전 하드닝으로 전환.**
**order-path 통합 감사 완료**(`cf34444`, plan/02 §3.5): 통합 청사진을 order_loop 실제 manage-tick과 대조(Codex
/codex-safety thread 019ee9a6+실코드 전건 검증) → **5 HIGH 통합위험 적출**(①TIGHTEN_SL이 working-BUY gate 우회
→entry-terminal 게이트 ②_grow_position VWAP 재도출+high_water monotonic→성장중 mfe_r 불안정 ③bars_held finalized
기준 ④_manage_position local catch 없음→메타 fail-soft·I/O금지 ⑤giveback-before-TP1 선점→TP1 우선)+blocking
(TIME_EXIT≠PositionAction→FULL_EXIT 변환). attended 배선 전 위험 사전제거. 코드 무변경.
**would_allocate entry-path 통합 감사 완료**(`e782c6a`, flow/07/plan/02): Codex thread 019ee9c1+실코드 전건
검증 → **6 통합위험**(①ranked 전체 upfront sizing 불가[entry_px per-candidate 확정]→scope-limited·base_risk=
qty·per_share_risk ②allocate ValueError+local catch 없음→fail-soft ③SHADOW report-only ④start-of-tick
counterfactual 라벨 ⑤open_risk=managed+open_buys ⑥equity 재사용). 2 HIGH 사전제거. 코드 무변경.
**08 order_tick 분해 plan 완료**(`27f7ee8`, flow/08/plan/00): god-function(733줄) 4-phase 맵(SYNC/PROTECT/
ASSESS/ENTRY·실측 라인)·**shared-state 의존 그래프**(managed dict in-place·ledger·로컬 누적=byte-identity
핵심난제)·점진 verbatim 추출 전략(capital_accounting 선례)·CX-2 보존. 실행=attended·governor 배선 後.
**flow/10 ⑤ sink+builder plan 완료**(`e123717`): 학습루프 물리 단절 복구 spec — order_loop fill 경로 가산 emit
(EntrySnapshot/STOP_MOVED/EXIT_SIGNAL/TRADE_CLOSED+ClosedOutcome)·reason→ExitReason 매핑(stop_hit→current==initial
PROTECTIVE/TRAILING)·trade_id 페어링·builder(events→ClosedTrade→cohort④)·payload 계약으로 빌더 dangling 해소.
19 청산→attribution→04 환류 연결. 가산 sink·byte-identity·fail-soft.
**⇒ attended-prep 4 plan 완비**(flow/09 manage·flow/07 entry·flow/08 분해·flow/10 ⑤ 학습루프) — 봇 가동 시
governor 배선·Allocator SHADOW·order_tick 리팩토링·학습루프 sink 전부 spec+통합제약 준비 완료.
**capstone: attended 구현 프로그램 교차정합·순서 완료**(`1ba5583`, flow/ATTENDED_PROGRAM.md): 4 plan을 하나의
일관 프로그램으로 통합·**교차정합 충돌 1건 적출·해소**(flow/10 EntrySnapshot "첫 build" emit이 _grow_position
VWAP 재도출과 충돌→entry-terminal finalize 정정·flow/09 게이트와 공유)·공유계약 5건·마스터 순서(분해→공유계약→
sink→governor SHADOW→측정후 승격).
**다음(자율)**: **봇-off attended-prep+capstone 완비**. ⚠️**builder 봇-off 판단 정정(원칙A)**: from_dict는 전
타입 존재하나 **어느 event가 EntrySnapshot 담는지 규약 부재**(구현 enum에 snapshot 타입 無·research는 다른
taxonomy POSITION_OPENED/PATH_SNAPSHOT=불일치) → builder는 sink와 event-taxonomy 함께 결정해야(단독=추정) →
**builder=attended**(봇-off 아님). **진짜 봇-off CODE 잔여=flow/08 order_tick 분해**(byte-identity·capital_accounting
`cc3e64c` 선례=Codex 직접실행 대조로 봇 미가동 검증 가능·동작불변). 그 외 고가치=attended 배선+봇 가동 SHADOW→
**대표님 봇 가동 결정**. 봇-off 신규기능=한계(중복/marginal). flow/00 §3. 봇 off.
─────────────────────────────────────────
> **과거 트랙 history**(2026-06-19 이전: measure-first·관찰-선행 철학 기록)는 슬림화로 제거.
> 완료 근거·이력 = `memory/MEMORY.md`(인덱스)·`docs/phases_archive.md`·git log.
> ⚠️ 그 트랙들의 철학(measure-first / order-path 후순위 / attended 점화)은 **현 뼈대 통합 트랙으로 대체** → `flow/00_OVERVIEW.md`.

## backlog 요약
> generated by `aibrain_validate_state.py --fix-status`
| id | title | status | pri |
|---|---|---|---|
| AB-0002 | T4 KR 미시구조/수급 신호 (체결강도·OFI·dual-bu | backlog | P2 |
| AB-0003 | T5 청산/리스크 거버너 (chandelier·time-sto | backlog | P1 |
| AB-0004 | T6 DART 펀더멘털 + BOK 매크로 (Piotroski  | backlog | P2 |
| AB-0005 | T7 운영 표면 (Discord ops 커맨드·예약 브리핑·d | backlog | P3 |
| AB-0006 | §6.3 aibrain 자가강제 강화 (pytest attes | backlog | P2 |
| AB-0007 | T-env Discord 채널 ID 이관 (GUILD/SCAN | backlog | P3 |
| AB-0008 | PM portfolio-level Allocator 배선 (w | backlog | P1 |
| AB-0009 | 확신도×과열도 진입 매트릭스 배선 + 단타/스윙 차별화 (th | backlog | P1 |

> done: AB-0001

## 다음 시드
- 고정 우선순위(LOOP ④): owner-pinned > safety/실거래 > failing checks > blocker > impact backlog.
- 현 우선순위: **뼈대 통합 12단계**(`flow/00_OVERVIEW.md §3` 순서) — 첫 타깃 `03_market_context`.
- 각 stage = 자료조사(무기고 총동원)→구현계획→갈아엎기→검수(Codex+자체 둘 다)→보완→재검수. 봇 가동·실자본은 뼈대 완성 후.

## 승인 대기
- (없음)
<!-- AIBRAIN-CURSOR:END -->

---

## 2. Phase 로드맵

> **현 진행 = 뼈대 통합 12단계** → `PHASES.md` + [`flow/00_OVERVIEW.md`](flow/00_OVERVIEW.md)(SSOT). 봇 가동·실자본은 뼈대 완성 후.
> 과거 아키텍처 빌드 Phase 0–6(common→discord→trader→paper→dashboard→OSM→prod)=완료/이관 → `docs/phases_archive.md`.

---

## 3. 모듈 현황

> 전체 모듈 카탈로그 = [`docs/module_map.md`](docs/module_map.md) (ON-DEMAND — 모듈 작업 시 Read). 55KB 코드맵을 매 세션 always-load 비용에서 분리(WS1-6 3계층). 코드 구조 = `aibrain/PROFILE.yaml` source_roots.
> 신규 모듈 추가는 세션종료 의무(§5) → `docs/module_map.md`.

---

## 4. 완료 선언 조건

```bash
.venv/bin/pytest tests/ -q          # 전체 PASS 필수
.venv/bin/ruff check engine/ v3_discord/ v3_trader/ dashboard/ tests/ # 오류 0 필수 (= make lint)
```

- shared/candidates/ 변경 없음 (테스트는 tmp_path)
- env 비밀값 출력 없음
- boot guard 정상 확인

---

## 5. 세션 종료 의무

```
□ aibrain/state/STATUS.md '현재:' 커서 갱신 (요약 + 다음 우선순위) ← 진행 커서 단일 SSOT, CLAUDE §1 손으로 적지 말 것
□ python3 scripts/aibrain/sync_claude_cursor.py → CLAUDE.md §1 미러 자동 동기화
□ 신규 모듈은 docs/module_map.md 에 추가 (CLAUDE §3 = 슬림 포인터)
□ memory/MEMORY.md 인덱스 갱신 (1줄/메모리)
□ Phase/사이클 완결 시 git 커밋 + `git status` clean 확인 (미커밋 누적 금지)
□ 커밋 전 `sync_claude_cursor.py --check` + pytest baseline 일치 확인 (working tree만 통과 ≠ 커밋된 실제)
```

상세 → `.claude/rules/workflow.md`
