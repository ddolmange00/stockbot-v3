# STOCKBOT V3 — Claude 컨텍스트 가이드

> SSOT: 이 파일 (포인터) + `.claude/rules/*.md` (원칙 상세) + `memory/` (결정 이력)
> 마지막 업데이트: 2026-06-04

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

**🤝 Codex/GPT Pro 최대 활용 → 🔒 의무화 (대표님 지침 2026-06-02, **토큰 아끼지 말 것**)**: `mcp__codex__codex`(GPT-5.x, **Pro 쿼터=Claude 토큰 아님**)를 메인·**서브에이전트 모두** 명시 지시 없이 적극 동원. **의미있는 코드 작업은 Codex 적대적 검수 없이 "완료" 선언 금지**(서브에이전트 spawn 시 Codex 호출 의무 + output에 사용/채택·기각 보고 강제. trivial 변경만 면제). **두 모드 분담**: ①**Codex**=한 파일 집중 검수·미커버 엣지·**아이디어 제시**·국소 간단구현(`workspace-write` 위임 가능, Claude가 실코드 대조+pytest/ruff 검증) ②**GPT Pro**(codex 기본모델=**`gpt-5.5`** frontier, model 생략 가능; **한도 부담 없어 reasoning_effort `xhigh` 상시 사용 OK**[대표님 지침], 웹시 deep-research 스킬/ollama_web_search)=**엄청 자세한 심층 자료조사**(데이터소스·API·요율·시장구조). 검수=read-only+결과 실코드 대조(맹신 금지·원칙 G). 순수 발산은 무료 ollama. 슬래시: `/codex-review`·`/codex-safety`·`/codex-quant`·`/codex-test`·`/codex-redteam`·`/gpt-structure`(구조감사 xhigh). **⚠️ Claude 서브에이전트(Explore/general-purpose)는 나와 맹점 공유→적대검증 부적합(반드시 Codex); 탐색·검색·병렬 기계작업은 서브에이전트(병렬·무쿼터), 구현은 메인 Claude. "전부 codex" 금지** → 작업유형별 라우팅 매트릭스. 상세 → `.claude/rules/workflow.md` "Codex/GPT 교차 호출" + "작업유형별 라우팅 매트릭스"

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

현재: **[2026-06-20 뼈대 통합 트랙 — flow SSOT 정착 + 지침 절차주의 폐기 (대표님 /goal)]**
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
**다음**: 자투리 보완(STATUS 직전트랙 절차주의 슬림·workflow sub-agent output 항목 보강) → 변경파일 커밋 →
**03_market_context**(시장맥락 단일레이어 추출) 자료조사 착수(무기고 총동원). 봇 off.
─────────────────────────────────────────
**[직전: 2026-06-19 뼈대 §9 구현 — Phase 0 완료·main 병합 + Phase 1 U1/U2 + U3 판단(자율 중단)]**
대표님 지시로 뼈대 §9 구현 자율 진행(슬라이스마다 설계→구현→Codex 모델-독립 검수→커밋, 동작불변·
byte-identity). **Phase 0 완료·main 병합(`3ba7c64`, 4103 passed)**: U0 inventory guard·S-B1
runtime_candidate_state reducer(order-inert)·S-E1 PromotionGate 바 SSOT 잠금(+S8 갭 주장 정정=게이트
이미 완비[CPCV/triple-barrier/effective-trials 전부 구현]·Codex 재교정)·S-E2a substrate 삭제금지
가드·S-E2b 진입권한 방화벽(CX-5). 전부 저위험 가드/order-inert, 각 Codex 검수. **Phase 1 진행(브랜치
`refactor/skeleton-phase1`, 4112 passed, ⚠️미병합)**: U1 ScannerProviderBundle(`3aa77af`,
execute_live_scan provider 2중복 해소)·U2 ENRICH_RUNNERS 테이블(`5449adf`, 12 enrich 분기→테이블+
run_enrichers in-place extend·U0 가드 동반 갱신). 둘 다 run_scan 본문 무접촉·동작불변, golden/구조
테스트 + Codex xhigh 6포인트 CONFIRMED. **U3+ 객관판단(자율 중단)**: U3(live assembly 테이블)=auth
probe fail-fast·shared_quote/intraday.client 공유·capability 누적이 **의도된 올바른 coupling**이라
테이블화=과설계·위험→**강행 안 함**(인라인이 각 게이트·공유 근거 명확 주석). U4(4-state config 모델=
미소비 dangling)·U5(candidate 스키마 필드=계약 변경)·U6(트레이더 경계)·doc-lie(env/ protected 편집)=
설계 결정/owner 판단 필요. **→ Phase 1 깨끗한 동작불변 win(U1·U2) 완료, 나머지는 owner 검토 대기로 멈춤.**
다음=owner가 refactor/skeleton-phase1 검토→병합, U3+ 진행 여부 결정. 봇 off 유지.
─────────────────────────────────────────
**[직전: 2026-06-19 리팩토링·뼈대 재설계 트랙 — 딥리서치 기반 통합 뼈대 설계 정착]**
**대표님 지시: 새 기능 그만, 얽힌 파일·뼈대 정리·최적화·참조관계 분리(코드 추가보다 복잡).** 세션 착수 시
직전 세션이 측정·코호트·verdict substrate 전체(~15k줄)를 삭제한 botched working tree(130 미커밋) 발견 →
대표님 확정(측정모듈 삭제는 의도 아님·원래 의도=기록된 쓰레기 데이터 정리) → **복구**: 전체를
`wip/botched-refactor-20260617`(e8258a1) 무손실 보존 → main baseline(8cc4256) 복귀 → **4052 passed**·ruff
clean·측정 14모듈 복원(상세 memory [[project-refactor-recovery-20260617]]). **딥리서치 기반 뼈대 설계
프로그램 완료**(커밋 bebcd58→39f3c0a): ①**결합 지도**(`docs/module_coupling_map.md`, 4-에이전트 실측·엉킴
T1-T9: run_scan 32kw/19provider·order_tick 733줄 god-function) ②**외부 딥리서치 6클러스터**
(`docs/design_research_findings.md`, 출처 인용: KR/NXT 세션[NXT 08:00-20:00·기준가 KRX]·역할분담[분담 수렴]·
차트패턴 TF/lookback·매물대 방법론·워치리스트/시나리오·퀀트 아키텍처) ③**대표님 4결정**(NXT 시세 read-only
측정만·DAY/SWING 2종·4-job EOD분담·Allocator 별도층) ④**통합 뼈대 SSOT**(`docs/trading_system_skeleton.md`:
6섹션+충돌해소 C0+구현 슬라이스 Phase 0-3, 다관점 브레인스토밍 wf_f422f549[4제안→2비평→종합] + Codex GPT-5.5
xhigh 적대검수 CX-1~6 반영[thesis_state 네임스페이스·order_tick blocking-read 순서·capital_accounting 선결·
manifest 게이트·measure-first 권한필드 방화벽·OSM], 코드사실 전건 grep 검증·원칙 A). **다음**: 뼈대 §9 구현 —
**Phase 0**(U0 inventory guard·S-B1 runtime_candidate_state reducer·S-E1 PromotionGate·S-E2 measure-first
방화벽 테스트, 전부 저위험·동작불변·데이터 무관)부터. order-path(order_tick 분해 CX-2=최고위험)는 SHADOW
데이터 누적+attended+모델독립 교차 후순위. 봇 off 유지(데이터 미생산). ⚠️wip 브랜치 맹목 머지 금지.
─────────────────────────────────────────
**[직전: 2026-06-15 섀도우 기본거래 전환 + 첫 attended paper 점화 + 매매 시나리오 레이어]**
**① 첫 attended paper 양성경로 점화 성공(`launchctl kickstart`, PID 10527)**: 구 launchd order(PID 45589·
구코드·--enable-live-indicators·매매0)를 SIGTERM 정지 후 plist에서 폐기 플래그 제거→신 코드 reload+kickstart.
검증: auth_ok·session_open·**라이브 rvol 실값**(0.4~1.18, 이전 0)·**regime=bull 라벨only(게이트 아님)**·무효화 veto
측정·crash0·방화벽3중 무접촉. 0주문=**정직한 0**(셋업 트리거 미도달, regime 차단 아님 — 이제 어떤 후보든
rvol_confirm+level_respect+트리거 충족 시 레짐무관 발화). 데이터=매 틱 entry_evals/invalidation/regime 라벨 누적.
**다음**: launchd 09:00 자동기동(plist 수정완료)으로 일별 누적·tick 느림(~7분, P2-2 폴예산 튜닝 별개)·양성 주문 관측.
**② 매매 시나리오 레이어 완료(`ef1b8d6`, Action 슬라이스)**: 대표님 "대시보드는 실제 매매 과정을 보여줘야·진입
전 시나리오를 스캐너가 산출·대시보드는 읽기만". 빈칸 근본=대시보드가 SL/TP/R:R 즉석계산(_setup_risk_reward·풀백
지정가 종속). **S1** CandidateItem scenario_entry/stop/target/rr/basis(평면·optional·trade-inert)+SCENARIO_BASES.
**S2** thesis_classifier.derive_scenario — 진입 geometry를 **watcher _PLAYBOOK_SPEC와 동일축**(돌파/VWAP리클레임/
풀백)에서 도출='계획 진입가==트레이더가 노릴 진입가'·stop=지지하단-0.5×bar.atr_14·target=최근접 저항·상한가 클램프·
honest-None·드리프트 가드(scanner==watcher). **S3** observe _setup_risk_reward 삭제→scenario read-only 투영(빈칸 해소).
4박사(`wf_54db9f23`)→Codex /codex-quant(apply-with-fixes·MAJOR-1 paired+zone override·MAJOR-2 최근접 target·MINOR
2건 전건수정). 4052 passed. **⚠️오늘 후보파일(08:51)은 시나리오 레이어 前 작성→대시보드 빈칸은 다음 스캔부터 채워짐**
(capture_price/DASH-2b 동형). 상세 memory [[project-shadow-default-trading-20260615]]·[[project-trade-scenario-layer-20260615]].
─────────────────────────────────────────
**[직전: 섀도우 기본거래 전환 코드 — kospi_trend_ok 게이트 영구 제거]**
**대표님 격노 지적이 정곡**: 장중 2회 켰는데 매매 0건 → 측정-우선이 정작 측정할 매매를 구조적으로 막는 자기모순.
진짜 원인=기본값이 전부 OFF로 박힘(NullIndicatorFeed 기본·--enable-live-indicators opt-in·REGIME_SOFT_PAPER off).
**집행(`f986348`, 4033 passed·ruff clean)**: 갈아엎을 11파일 외부백업(`/Users/ljm/STOCKBOT_V3_backups/shadow-default-*`)
후 ①**반전#1 라이브 지표 paper 기본 ON**(build_order_runtime이 indicators/factory 없고 runtime.config.env=="paper"면
KisIndicatorFeed 기본생성 — MAIN config.env 기준=quote-split prod 누설 차단·Codex MINOR; NullIndicatorFeed는 이제
`--no-live-indicators` opt-out). 0거래 진짜원인(rvol/atr=0→activation 미발화→would_trigger 영구False) 제거=섀도우가
실매매로 forward 표본 생성. ②**반전#2 kospi_trend_ok/market_regime_ok 게이트 영구 제거**(KospiTrendOk/MarketRegimeOk
조건·params·REGIME_SOFT_PAPER 토글·resolve_regime_soft_conditions·soft_conditions 머신·kospi_regime_signals 주입 전부
삭제; candidate_schema는 legacy 토큰 reject→**strip**[count 로그]·진짜 미등록은 fail-loud; KospiRegime/Feed는 BULL/
SIDEWAYS/BEAR 코호트 LABEL로 보존=measure-first 축, 게이트 아님). **불가침**=KisOrderClient(env!='paper'→OrderGateError)·
config(prod→KisConfigError)·TraderEnvGuard 3중 무접촉·합성스톱/kill/reconcile/veto(S2-d)/naked/EXIT 라이브 유지(regime 미참조).
**방법=대표님 SOP 풀루프**: 4박사 설계토론(`wf_37bc2c2c`)→합성→Codex /codex-safety xhigh(CRITICAL/MAJOR 0·방화벽 라인단위
실증·apply-with-fixes)→MINOR 2+발전아이디어 반영(live_feed_built가 Null factory엔 regime feed 미생성·stale 주석 정정·
드리프트 가드 소스전체). 신규 `test_shadow_default.py` 드리프트 가드("다시 박히면 안 됨" CI 강제: regime 조건 재등록 금지·
REGIME_SOFT_PAPER/--enable-live-indicators 부활 금지·방화벽 핀). **━━ 다음 ━━**: ①**첫 attended paper 양성경로 점화**
(env=paper+ENABLE_TRADING, 라이브 지표 기본 ON·소액·kill-switch·/codex-safety 입회 — would_trigger 첫 LIVE 전이) ②검증 후
launchd 무인 일일 paper 스케줄(매 장중 자동→regime 전반 거래데이터 매일 축적=섀도우 데이터가 진짜로 쌓이기 시작)
③누적 후 thesis/regime cohort forward edge 측정→가중(원칙 G). 라이브 자본은 섀도우 몇 달 후.
─────────────────────────────────────────
**[직전 트랙: 매매 논리 레이어 — Candidate→Thesis→Projection]**
대표님 신규 지시: 후보를 Candidate→Thesis→Projection→Watch Zone→Trigger→Invalidation→Action **매매 논리**로 올려라.
**정책 전환=섀도우-측정-우선**(빈 family={} 대신 사전 historical backtest 기반 초기 가중치 prior→섀도우 forward 보정;
구현은 제대로·Codex 검수 슬라이스마다, **만든 건 켜서 섀도우 작동**[off/env-disable로 박아두기 금지], order-path 안전
코드는 라이브 동일 유지, 라이브 자본은 섀도우 몇 달 후). 상세=memory [[feedback-shadow-first-weighting-20260614]]·
[[project-trading-logic-layer-20260614]].
**gap-map(6-reader Workflow)**: ~65% 이미 존재(watch_zone=support_zone·trigger=activation_required·chase cap=watcher·
thesis W1/W2/M1·market map 7/11·측정 인프라). 진짜 갭=invalidation(계약+watcher 둘 다)·expected_path·do_not_chase 계약·
thesis→트레이더 전달·진입타이밍 R측정(Zone Learning)·market map 4(매물대/상한가/VI/테마heat)·Action 명시.
**슬라이스 1 완료(3928 passed·ruff clean)**: ①1a 계약 8필드(`c030635`, thesis_type·style·invalidation[]·expected_path·
do_not_chase_above·thesis_text/state/days_tracked, 어휘 화이트리스트·trade-inert·하위호환) ②1b-1 thesis_classifier
(`52311b0`, candidate_types/playbooks/votes/levels→ThesisMeta 결정론 도출·랭킹 무영향·honest-None, writer 배선)
③1b-2 thesis 전달(`342aabf`, prior thesis_store state/days/text를 후보에 stamp; 기존 "thesis 후보계약 격리" 불변식→
**"trade-inert 메타 전달" 재정의**[랭킹/engine_votes 무영향은 더 엄격]; fail-soft broad·Codex /codex-review 1-5 TRUE).
**슬라이스 2(무효화) 설계+S2-a/b/c/d 완료(3976 passed·ruff clean·전부 커밋)**: 설계 Workflow 재가동(`wf_254bfdfd`, 5-관점
퀀트/주식/아키텍처/안전/데이터 각자 Codex 교차)→합성→대표님 **4결정 확정**: ①평가위치=order_loop 틱 별도 순수함수
(watcher stateful 아님·5/5 만장일치) ②regime_flip_bearish=**어휘 제외**(소프트게이트 b1bbb73 보존) ③*_break_close=종가
부재→**장중 근사 _intraday**(semantics 정직표기) ④데이터 결손=**tri-state honest-skip**(SKIPPED 절대 발동 X) ⑤범위=**진입
게이트만**(보유청산 무접촉·EXIT 불변 보존). 구현 4슬라이스(S2-d ↓ 별단락): **S2-b(`3f2ecb2`)** 순수 평가기 `v3_trader/watch/invalidation.py`
(tri-state·footgun raw None→SKIP·Codex /codex-review 2R 5건 채택) · **S2-a(`7d8336c`)** 어휘 _intraday 정직화+regime 스탬프
제거(classifier+frozenset·SSOT 가드 유지·하위호환) · **S2-c(`c1446ee`)** order_loop+observe **OBSERVE_ONLY 배선**(평가기 매 틱
기록만·would_trigger/submit/EXIT 무변경·raw_rvol_opt F2 raw 캡처·fail-soft·shadow==live 단일소스 evaluate_candidate_invalidation
·**/codex-safety CRITICAL0** 6검증+OBSERVE_ONLY 드리프트 가드). **섀도우 측정 ON**(order_loop 틱·observe 매 패스 invalidated/
fired/skipped 기록=launchd 일별 누적, env off 아님=섀도우-first 정합).
**S2-d(`4923bac`) 무효화 진입 veto 섀도우 실작동(대표님 "코드만 짜놓기 금지·섀도우면 켜서 작동"·OBSERVE_ONLY 갈아엎기)**:
제출게이트 분리 veto(would_trigger 순수 유지=counterfactual 측정 표본·`if inval.invalidated: return EntrySubmissionRow(no_submit,
reason=invalidated_veto:<token>)`, sizing 前=entry-only)·observe INVALIDATED 라벨(vetoed vs watching)·fail-open 전건·1틱 즉시·
세부수치 measure-first 보수 유지. **5 박사 토론(`wf_a47baf9e` 경제/주식/퀀트/안전/아키텍처)→Codex 3R 검수/아이디어/재구현
루프→최고등급**(MAJOR-1 veto 분리·MAJOR-2 _close 유지[제거 시 파싱 reject·zone 무대응]·풀백 self-invalidation 실재無[진입존
[support,×1.01] vs veto<×0.995 비중첩, Codex 입증]·behavioral sizer-미호출 증명). /codex-safety CRITICAL/MAJOR 0(veto entry-only·
EXIT 무접촉·AST 가드 청산 4함수 inval 미참조). **무효화 레이어 섀도우 실작동 ON**(현 structural-0→양성경로[live indicator] 점화 시 실발동).
**━━ 다음 인수인계 ━━**: ①**양성경로 점화**(live KisIndicatorFeed→would_trigger 가능→veto 실발동, 상승장+attended) end-to-end
라이브 검증 ②**veto 효과 측정**(invalidation_verdict consumer·thesis_cohort 패턴·day-stratified·ENTRY_INVALIDATED 정책장부, 데이터
누적 후) ③세부수치 튜닝(false-veto율→buffer/N틱, 원칙 G) ④Market Map(매물대/상한가/VI/테마heat)·Zone Learning·가중치(backtest
prior). baseline **3976 passed**·git clean(of mine; ⚠️dashboard/index.html=동시세션 `6f19109` 커밋·내 무접촉·명시 pathspec).
**[Market Map 매물대 슬라이스 완료(`d01364c`, 2026-06-15 — Projection 레이어 착수)]**: 무효화 다음 갭 = Market Map(7/11→
매물대 추가). 후보 "현재가 위 어디에 거래량 매물이 쌓여 상승이 막히나"를 완료 일봉 **daily-OHLCV imputed VAP**로 추정 →
OVERHEAD_SUPPLY_HEAVY/LIGHT/CLEAR. resistance_zone(구조 레벨·volume 무관)·supply_flow(수급)와 별개 거래량 질량 측정축.
신규 `specialists/overhead_supply.py`(uniform 분배·ATR bin·overhead prominence-peak+half 병합·strength∈(0,1]·HEAVY=strength≥
0.15∧dist≤1ATR∧zone≥3세션·honest-None·look-ahead-safe) + `overhead_supply_engine`(DAILY_STRUCTURE·CONTEXT·family={}·
key_levels supply_zone_lo/hi/strength) + KeyLevels 3필드(_opt_supply_zone strength 별도검증)·writer 전파·engine_registry
(48→49)·signal_unit_registry(import 상수·PER_STOCK 58→61 → **tag_edge_report day-stratified 자동측정**·measure-first 원칙 G).
**방법=대표님 SOP 풀루프**([[feedback-full-process-sop-20260615]]): 5 박사 토론(`wf_888942c4`)→Codex 4R 검수/아이디어/재구현
→최고등급(engine 패턴·OVERHEAD_* 네임스페이스·MAJOR false-CLEAR[overhead 좌측비교]·MEDIUM 단일 spike[overlap>0 세션]·MINOR
param). **4013 passed**·ruff clean.
**[Market Map 상한가 거리 슬라이스 완료(`8327935`, 2026-06-15 — 하드 천장)]**: 매물대(소프트 천장) 다음. 후보가 오늘
상한가(prior_close×1.30 호가내림)에 얼마나 가까운가 = 남은 상방. 신규 `specialists/limit_up.py`(base=series[-2].close·
price=series[-1].close 분리[같으면 30% 퇴화]·round_to_kr_tick SSOT·dist=(limit_up-price)/price·NEAR≤5%/MID/FAR>15%·
비표준 게이트[최근 N봉 close-to-close>±30.5%→None: ETF/ETN/신규상장]·dist<0 backstop·ATR 불필요·honest-None·look-ahead-safe)
+ `limit_up_engine`(DAILY_STRUCTURE·CONTEXT·family={}). KeyLevels **limit_up_price 단일 가격만**(거리는 stamp 안 함 —
상한가 마감 dist==0이 ranker value≤0 드롭에 걸림=Codex MAJOR). engine 49→50·signal_unit PER_STOCK 61→64 → tag_edge_report
자동측정. regime-dependent 2가설(momentum/exhaustion)→family={} 측정. **방법=SOP 풀루프**: 4 박사(`wf_3ef77445`)→Codex 3R
검수/아이디어/재구현(MAJOR dist==0 드롭·NON_STANDARD 명명·게이트 recent window)→최고등급. **4040 passed**·ruff clean.
**다음 Market Map**: VI(vi_cls_code 코드표 probe)·테마heat(theme_cluster 확장) 각 독립 슬라이스 + 분봉 VAP·장중 상한가
(KIS 현재가)=데이터-게이트. do_not_chase cap(limit_up_price 소비)=별 슬라이스. 매물대·상한가 효과 측정은 forward 데이터 누적 후.
─────────────────────────────────────────
**[직전 완료 트랙: measure-first edge 측정 6슬라이스 — 상세 박제 ↓]** 원래 커서: **[2026-06-14 measure-first 트랙 착수 — 대표님 "Sector Strength가 돈 버는가 증명"]**
대표님이 IN-0005 measure-first 정제(Conviction AUC 0.49 교훈="그럴듯한 점수≠돈 버는 점수", 구현순서
Macro→Sector→Theme→Flow→**Measure→Cohort→Edge**→EV→EQS, 1순위 Sector RS, EV는 마지막)로 **"점수 만들기"가
아니라 "edge 증명"을 먼저** 지시 → 자율 착수(scanner-side·trade-inert·family={}·order-path 무관). **6 슬라이스 완료**:
①`stratified_test.py`(`b53b38f`)=day-clustering-correct exact 2x2(같은 forward_date 종목=regime 공유→pooled
binomial=거짓 edge; hypergeometric+convolution=exact conditional CMH+MH OR). ②`sector_cohort.py`(`87214da`)=
SECTOR_LEADING edge(priority①). ③flow_cohort+generic 추출(`4b9ea54`)=priority③ 수급(sector 코어를
`tag_day_stratified.compute_tag_stratified`로 추출→sector/flow thin wrapper, sector 17 tests byte-동등). ④**다중-태그
FDR edge table(`b03e1f1`)**=대표님 "edge table"(어느 신호가 실제 돈 버는지). `signal_unit_registry`(PER_STOCK 31태그
SSOT, 실 TAG_* import·breadth/regime은 DAY_LEVEL 구조적 제외)+`tag_edge_report.measure_tag_edges`(태그별 stratified
p→BHY q across family→significant). tag_verdict binomial lift의 day-clustering-correct+FDR 상위판. **Codex /codex-quant
2R 핵심수정 C**: edge를 pooled rate diff로 하면 dropped strata+Simpson's paradox로 significant p와 sign 역전(반례
OR 2.25지만 naive RD=-0.47)→**edge=MH stratum-weighted risk difference**(rd_num≡Σ(aᵢ-E[aᵢ])=exact test centered
statistic→sign GUARANTEED 일치). fdr_level∈(0,0.5)=significant⟹edge>0 보장(#4 footgun 차단). pooled rate=DESCRIPTIVE only.
+21 tests. ⑤**차트패턴+detector 태그 registry 등록(`d2ad9dd`)**=대표님 "차트패턴 16종"=detector *_DETECTED 27종
(chart_pattern 16·breakout_volume 10·reversion 1)을 signal_unit_registry에 추가→edge table 어휘 31→58. 어댑터
importable 상수 부재(inline f-string)→리터럴이되 **drift-guarded**(test가 어댑터 소스 AST+regex 재파싱해 등록셋
EQUAL=원칙 A는 import 아닌 가드로 충족). 비-_DETECTED specialist(ANCHORED_VWAP/CONNORS_RSI/MTF/trend/reversal)=
heterogeneous→deferred. +2 tests. ⑥**breadth between-day edge(`cc16733`, priority ② — 우선순위 리스트 완성)**=
breadth는 DAY_LEVEL(시장당 1값)이라 within-day 2x2 불가→**between-day**. RG-M1 consumer(provenance.market_regime의
scan-time breadth health READ→day별 hit-rate와 Spearman+**day-level permutation p**[breadth 라벨 날들 셔플·n<=8
exact·이상 seeded MC]). **핵심 방법 반전**: within-day stratified는 day-clustering을 confound로 제거, breadth는
day-clustering이 SIGNAL이라 day ON 클러스터(관측단위=DAY·per-candidate 측정=anti-conservative 역). Codex
/codex-quant(A/B/C/E TRUE·D dedup 수정=(date,symbol) 중복 hit-rate 부풀림 차단). regime=exposure-timing 신호. +13 tests.
**3906 passed**·ruff clean. (⚠️동시세션 dashboard/index.html 미접촉=명시 pathspec)
**★measure-first substrate + 대표님 우선순위 리스트(①Sector ②Breadth ③수급 ④거래대금[VOLUME_MONEY_SURGE_DETECTED로
부분 커버]) 완성**: stratified core + sector/flow/generic + 다중-태그 FDR edge table(58태그) + breadth between-day.
**잔여=전부 데이터-게이트 or owner-attended**: ①forward runner 배선(provenance breadth·tag_verdict pairs 소싱→
edge table/breadth report 산출, 데이터 충분 후) ②promotion(DSR/PBO/≥2 cohort, 데이터 후) ③비-_DETECTED specialist
태그 등록(heterogeneous, 저가치) ④theme(theme_cluster) edge·EV/EQS=**owner-attended**(원칙 G·큰 결정 레이어).
**→ loop은 데이터 누적 대기/owner 지시로 수렴.** **큰 결정 레이어(EV/EQS·strength 가중 승격)는 여전히 대표님 attended**(원칙 G: forward edge[DSR/PBO/≥2
disjoint cohort] 통과 후). → 잔여는 데이터-게이트(runner/promotion) + owner-attended(theme/EV/breadth 설계)로 수렴.
─────────────────────────────────────────
**V2 완전성 감사(`docs/v2_migration/07_completeness_audit.md`) → V2 아직 삭제 불가 확정.**
이번 턴 이식분(DART·Piotroski/SUE·RS·OFI/OBI·DSR/PBO·env 루트수정·종합 적대검증 6건, 커밋
`d5690bb`~`6410696`)은 라이브 probe+Codex 검수 완료. **그러나 5-auditor 전수감사가 T1-T7 계획이
놓친 미이식 알고리즘 다수 적발**(synthesis 재검증+Codex 반증: OFI/OBI·CSCV-PBO는 이식됨=오탐 정정).
**자율 이식 완료(`13b8a77`·`adf59fe`)**: ①측정 primitive 4종(walk-forward/**purged-CPCV** LdP Ch.7=V2
불완전 purge 개선·rank-IC/ICIR·per-trade MFE/MAE·depth-slippage, DSR/PBO 동류 순수, runner consumer 배선)
②스캐너 신호 3종(Connors RSI2 합성·Anchored VWAP V2 byte-faithful·MTF 주봉, daily specialist family={}).
**AB-0001 완료(`eb772a9`)**: look-ahead-gated historical replay feed→측정엔진 즉시 가동(자가발전 substrate
완성). **데이터-probe 게이트 부분통과(`ee8d3f5`·`934331a`)**: 6 TR probe 실측→신용잔고(credit_balance)·
외국계 거래원(broker_flow) 2종 가용→이식. frgnmem/VI는 TR작동·장중데이터 대기(다음 장중 probe), 대량체결
needs-params, 시간외 V2자체 500/404 dead. **리스크/청산 측정-이식 완료(`cb3c1a5`)**: chandelier(look-ahead-safe 청산 sim, Codex causality 실버그
수정)·CVaR/VaR·maxDD/throttle를 순수+backtest consumer로 이식(ExitRule opt-in으로 청산룰 DSR/PBO 비교,
라이브 order-path 무관). **스캐너 신호 4종 추가 이식(`b76fa77`)**: Residual/Dynamic Momentum(factor)·Volume Dry-Up·Market
Breadth(scan-level context)=감사 "medium" tier 과소포팅 보완. **V2 섀도우 대시보드 이식(`951c7e7`,
동시 트랙 보존)**=감사가 누락한 web/ 디렉토리 커버(net-of-cost P&L·look-ahead 게이트).
→ **모든 PURE V2 알고리즘 이식 완료**(신호+측정+리스크수학). **자가발전 클로즈드 루프 완성(`7f95149`)**:
improvement_loop(hypothesis→run_overfitting_analysis→**≥2 disjoint-cohort probation**→promotion record=
calibration 입력, family auto-flip 안 함). measure-then-weight ⑤ 루프 닫힘 — 신호 누적→DSR/PBO/purged-CPCV
측정→out-of-sample probation→promotion 증거. **V3-excellence 측정 정교화**: ⑴F2 이중선택편향 제거(`9b67de4`,
held-out propose/measure split+selection_mode 영속) ⑵**multi-horizon edge 측정**(`c6f54c7`, {1,3,5,10}일
지평별 edge→신호별 최적 보유기간="고수익", **N·H deflation**=교차지평 full 차감·거짓유의 불가·default 불변). **잔여=라이브 통합만, 전부 월요일 게이트**: ①리스크룰
order-path 배선(post-shakeout AB-0003) ②frgnmem/VI 장중 데이터(월 개장) ③T5 attended 셰이크아웃(월)
④BOK(post-shakeout). reentry/correlation=라이브 consumer SKIP. ⛔ NR7·OBV·hmm/gmm·fama_macbeth·US 기각.

**트레이더 검수 트랙(별도, 2026-06-08)**: 5-auditor Workflow+Codex /codex-safety로 "점화前 critical" 7건
→실제 2건 규명. **C8(`2df1eb6`)**=live equity 소싱실패 시 양수 stale fallback CRITICAL alert. **C1-minimal
완료(`14d335d`)**=만료(expires_at) 후보 진입차단(부팅 1회 고정로드 후보가 stale 스캔으로 진입 구동하던
갭 D1-#2 차단, 보유포지션 관리/청산 무영향): CandidateItem.expires_at 필드 + 로더 per-item 부착(observe_loop)
+ order_tick effective_now 만료skip. **Codex가 라이브 다운 실버그 적발**: naive ISO expires_at이 aware 시계와
비교→TypeError→order_tick이 보호SELL 패스 직후 죽어 추적스톱 정지 가능(기존 loader.py:142도 C1 이전부터
무방비)→`is_expired` fail-safe 강화(naive→UTC 해석·참조시계 coerce·except(ValueError,TypeError)→True=만료=
진입만 차단)로 둘 다 해소. pytest exit0(회귀0)·ruff clean·Codex 재검증 "결함 없음". 신규 테스트 12건.
**C3 S6b 완료(2026-06-09, 커밋 직후)**=부분 진입체결 빌드+성장+합성스톱(order-path 신규기능): `_build_position_on_fill`이
cum>0이면 즉시 빌드(합성스톱 같은 틱 무장, 이전엔 FILLED만→무보호창=critical)+`_grow_position`(같은 주문 추가체결을
qty_open=cum·VWAP entry 재산출, VWAP≤stop이면 freeze fallback=qty만 성장·entry 동결, current_stop 절대 안 낮춤,
INITIAL_RISK 동안만)+**모든 exit를 working-BUY 게이팅**(SELL과 growing BUY 동시생존 paper-view 폭발·pop-중-성장·
resurrection 동시차단, deferred-exit cadence)+managed-초과수량 naked 탐지(재시작 잔여체결)+resurrection-safe ledger
(entry_order_symbol/applied_cum, terminal에서만 consume). **Codex /codex-safety 2 CRITICAL+3 MAJOR 전부 해소/분류**:
UNKNOWN BUY가 exit 영구defer·UNKNOWN BUY 보유주식 naked미표면·managed초과분 UNKNOWN가림·stale defer미표면 4건 수정,
재시작mid-partial·VWAP double-average=기존 paper한계로 분류(C3회귀 아님·fail-loud·prod order-inquiry가 fix, Codex동의).
2554 passed·ruff clean·+9 테스트. 정직한 한계 코드 명시(paper working-order 조회無→재시작중 broker BUY잔여 게이트맹점=
fail-loud, partial-cancel terminal 관측불가→완전체결까지 청산defer; attended 셰이크아웃선 도달불가, prod서 닫힘).
**C1a 완료(2026-06-09)**=정방향 풀 재로드(trader-side, discord 무의존): 트레이더가 부팅 1회 후보 고정→종일 stale
문제 해소. `CandidateReloader`(observe_loop, mtime 시그니처 변화 시 _load_candidates 재실행+최신 리스트 캐시·
`current()` 항상 현재집합 반환) + run_order_loop이 매 틱 reloader로 후보 소싱(boot snapshot 미고정). 관리포지션
독립(후보서 빠져도 유지)·진입게이트 불변(중복/MAX_POSITIONS/expiry-block)·[] 반환=진입 PAUSE(fail-safe). Codex
/codex-safety MAJOR 1건 수정(restart 후 stale boot 후보 복귀=reloader 리스트 캐시로 해소). 2557 passed·+3 테스트.
**C1 잔여(다음)**: C1b 역방향 이벤트 emit(trader→shared/events JSONL, EXPIRED_SCAN+forward edge 측정)·C1c discord
소비(reader→Discord+메트릭). ⚠️대표님 결정=**양방향 제어** 채택 → C1b/C1c는 discord→trader 신호를 "안전방향만"
게이팅(진입 veto·신규진입 일시정지·스톱 강화 허용 / 강제매수·매도·하드SL완화·물타기 구조적 차단) + /codex-safety 필수.
역방향 flow·이벤트 모니터링·디스코드.

**T5 attended 셰이크아웃 음성경로 PASS(2026-06-09 화, owner attended)**: 첫 order-capable 점화. 하락장
(KOSPI 7484<MA20 7938·20d −0.08%→kospi_trend_ok 종일 FAIL)이라 진입 0건 예측→실현(라이브 probe로 확정,
NA 아닌 진짜 FAIL). 검증: ENABLE_TRADING=true boot 게이트 정확개방→런후 false 롤백·라이브 KisIndicatorFeed
wiring 무크래시·regime 게이트가 전 후보 정확차단·naked 매틱 []·KIS transient 4건(ConnectTimeout/Error)
fail-soft 흡수·supervisor 20틱 clean stop·durable runtime_state positions{}/open_buys{}·alert 0·reconcile 0·
git clean. **미검증=양성경로(주문제출→체결→C3 합성스톱무장→position build)=상승장 재실행 대기.** 점화前 의무
`/codex-safety` 최종 홀리스틱 감사: Codex 6 latent findings(전부 0진입서 미실현→오늘 점화 CRITICAL 0). 실코드
대조 후 분류 — 채택(양성경로 점화前 숙제): #5 in-run managed deficit(order_loop.py:849 SELL=position.qty_open,
held<qty_open시 과다SELL→reject)·#3 crash-recovery intent.qty 미캡(:342 qty=holding.qty)·#4 reloader current()
defense-in-depth try/except→[](실 fail-soft는 _classify가 집행=대부분무효 MINOR)·#6 mtime-only sig→size/hash.
기각: #1/#2 crash-window 이중제출=알려진 paper한계(prod working-order inquiry가 fix, runbook §6). → **양성경로
점화 전 #5·#3·#4·#6 수정.** **대표님 신규 전략 아이디어(설계대기)**: VALUE_PULLBACK 아키타입 — 우량주
(Piotroski/DART/SUE)+주요지지선(level_respect/pullback/oversold[Connors RSI2/tail_reversion]) 셋업의
activation_required에서 kospi_trend_ok 제거→하락장이 sit-out 아닌 주력 사냥터. 부품 다 있음(스캐너가 후보별
activation_required 스탬프=candidate.v1). 리스크=falling knife/value trap→지지선 바로아래 타이트SL·보수사이징·
물타기금지. **family 비우고 forward 측정후 가중=원칙G**(측정전 켜기 금지). C1b/C1c 양방향 "하락 regime"
입력과 연결. 트레이더=음성경로 1회 점화 완료(NullIndicatorFeed→라이브 indicator 켜고 0주문 구조 실증).

**A단계 측정·회계 기반 다지기(2026-06-09, 신규 매매시스템 토대)**: 대표님 신규 설계=**워치리스트 추적 시스템**
(성장가능성/주목 종목을 며칠에 걸쳐 추적, 대형주 아님)+**계획적 분할진입**(1·2·3차, anti-martingale만)+**단일
유동 자본풀**(스윙 보유가 단타 매수력 차감·근접도 기반 예약)+**active 관리**(스윙저점 추적스톱·scale-out)+
**scan 품질 사후검증**(핫종목 누락 원인). multi-agent 시나리오 카탈로그=`docs/watchlist_scalein_design_catalog.md`
(workflow 산출·미검수 WIP, 0 infeasible·25 safety-conflict→3 root=martingale/concentration/duplicate-block).
설계 전 **측정·현금회계 무결성** 먼저: **A1 완료(`6f7c321`)**=증권거래세 0.18→0.20 1차출처 검증(2026 실세율,
WebSearch로 0.15 기억 반증). **A2 코어 완료+Codex(`32d8eb2`·`cab2640`)**=size-aware 측정비용 single-source:
`VerdictParams.round_trip_for(turnover)`→DEFAULT_KR_COST 경유 `backtest.size_aware_round_trip_pct`(Bouchaud
sqrt-impact+Almgren taker+half-spread), `is_missed(cost_pct=)` 오버라이드+검증(flat=보수 fallback만). Codex
/codex-quant 반영(cost_pct 유한·≥0 검증·fallback 정직화 docstring). **A2 배선 완료(`b7d0bb7`, Codex CRITICAL
해소)**: size-aware 비용을 생산 verdict 경로에 연결 — flat 일괄사용 제거. scan-time turnover_krw를 RejectRecord에
영속(look-ahead-safe·to_dict/from_dict 하위호환·무효→None), RejectVerdict.cost_pct 각인(judge가 round_trip_for로
1회 산출→_classify[MISSED]·did_hit[baseline hit] 동일값=단일소스 원칙D), 3경로(scan emit·universe baseline·
tag) `resolve_turnover_krw`로 공식 거래대금(rrow.turnover_krw) 우선→close*volume→None(flat) 통일(reject vs
universe 비교 basis 일관), report `cost_flat_fallback_count` 표면화. Codex /codex-quant 2 MAJOR 채택(둘 다 실코드
검증·기각0): ①OhlcvSnapshotRow.turnover_krw 실재(krx_ohlcv:52/parser)→"미캡처" 주석은 grep 추정오류 정정(원칙A)
→공식 거래대금 통일 ②tag_verdict load에 scan_kst_date==trading_date gate 누락(look-ahead)→backtest_overfitting_runner
동형 가드 추가. 2573 passed·ruff clean·+5 테스트(thin/liquid verdict flip·turnover roundtrip·fallback·resolve
우선순위·tag gate). **tier spread는 후속**(size-aware impact 항이 thin 페널티 본체·V2는 호가 실측이라 "7/20/50
tier"=Codex 오인용 정정·adv20도 후속). **A3 완료(`0c9ad83`, Codex /codex-safety 통과)**: 누적 drawdown
circuit-breaker 라이브 order-path 배선 — daily-loss(당일·매일리셋) 보완하는 campaign 자본보존. peak
account_equity HWM 대비 하락폭 한계(기본 8%) 도달 시 신규 진입 HARD BLOCK(청산/킬 강제 안 함·기존 포지션
관리 무영향). `RuntimeState.peak_equity_krw` durable(save/load·finite>=0·구파일 graceful 0)→restart가
drawdown 0으로 리셋하는 안전구멍 차단(daily-loss MAJOR-2 동형). order_tick HWM=max·DD compute·breach
CRITICAL alert(transition-dedup)·PortfolioState thread·OrderTickReport 관측노출. Codex /codex-safety CRITICAL
0: MINOR-2 채택(비유한 inf equity HWM 오염방지 math.isfinite). MAJOR 2건=문서화 잔여(기존 패턴 동형·새 구멍
아님: stale-positive=C8 alert 표면화·in-tick save 윈도우=daily-P&L 동형 self-heal). 2585 passed·+12 테스트.
**A4 완료(`8669622`, Codex /codex-safety 통과)**: 현금회계 파서 — inquire-balance output2 현금/예수금 소싱+관측.
`AccountCash`+`parse_account_cash`(dnca_tot_amt 예수금 gross·nxdy/prvs 결제투영, tolerant·현금0 valid·
필드명 실 fixture 검증)→`get_balance_and_equity` 3-tuple(같은 호출 1회)→OrderTickReport 관측(결정 미사용=
foundation). ⚠️ord_psbl_cash(주문가능현금 authoritative)는 inquire-balance 부재=별도 inquire-psbl-order
(probe 확정)→orderable 라벨 안 붙임(원칙A). Codex CRITICAL/MAJOR 0, MINOR 2 채택=문서정정(order_loop
docstring stale·카탈로그 엔드포인트 오기). 2591 passed·+6 테스트.
**→ A단계(측정·현금회계 무결성 기반) 전체 완료**: A1 세율·A2 size-aware 비용·A3 drawdown breaker·A4 현금파서.
**신규 매매시스템 본설계 착수(2026-06-09, 대표님 선택=워치리스트+지지선 1차진입 묶음)**: 카탈로그 검수 →
**설계 워크플로우(`wl-restlimit-design`, 8에이전트 grounded 탐색→합성→Codex /codex-safety+/codex-quant 2회
적대검증)** → 정정 설계 SSOT=`docs/watchlist_restlimit_design.md`. **검증이 실결함 다수 적발(매우 가치)**: 원칙G
위반(thesis가 랭킹영향=측정전가중→순수 관찰/측정 레이어로 정정)·안전 CRITICAL 3(stop을 snapshot.price 사이징→limit
체결가 아래면 build 거절 naked / 부분체결 resting-LIMIT working-BUY로 합성스톱 매틱defer / cancel-부분체결
레이스+paper 미reconcile)·동시성 레이스(same-day 다중스캔 lost-update)·원칙A 자기오기(store 경로/필드). **핵심
사실**: resting-limit=순수 배선갭(submit_buy LIMIT 지원·build-on-fill order-type-agnostic 다 존재). **슬라이스**:
W1→W2→W3→M1(scanner-side trade-inert) → L1·L2(order-path, CRITICAL수정+/codex-safety+redteam) → L3(2 라이브
probe[KIS 지정가 세션수명·paper 미체결주문 가시성] BLOCKED). **W1 완료(`7c3d334`)**=durable thesis store
(ThesisRecord/WatchlistStore, position_store 3-layer 동형, days_tracked=len(set) idempotent, first_seen_at_utc
look-ahead 앵커, scanner-private·trade-inert·원칙G, 16 테스트). 2607 passed. W1 독립검증=deepseek-r1
narrow 3불변식 추론확인+16테스트+자체재검(아래 티어드).
**자체 감사/검수/리서치 티어드 시스템 구축(`6dca19b`, 대표님 지시=Codex 쿼터 자급화)**: 정직선언(원칙0/A)—
Claude 내부에이전트는 Codex 대체불가(맹점공유)·로컬7B 저능력 → '대체' 아닌 '티어드 자급'. **dogfood 실측**:
qwen2.5-coder:7b 자유형검수=전부 오탐(거짓CRITICAL·idempotency 정반대오독), deepseek-r1:7b 좁은 TRUE/FALSE=
추론정확·라벨뒤집힘. **정책 SSOT=`.claude/rules/internal_review.md`**: 4티어(규율·ollama narrow[deepseek
좁은질문만]·Claude서브 병렬·Codex 고위험예약), 철칙=맹신금지(라벨X 추론O)·ollama narrow-only·**order-path는
Codex 비타협**(쿼터소진→PROVISIONAL+점화차단·거짓통과 금지). reviewer 서브에이전트 2종 티어드 백엔드 갱신.
**효과: scanner-side(W2/W3/M1)는 이제 쿼터 무관 자급, order-path(L1-L3)만 Codex 예약(6/11 리셋, 어차피
attended+probe 게이트).** ★**후속 정정(아래 서브에이전트 정밀화 참조): order-path도 Codex-optional**(자체
deep-review+ollama narrow+attended가 기본, Codex는 순수 가산 — 영구 차단 아님).
**W2 완료(`7a083d1`)**=watching→ready→retired 상태머신(`thesis_tracker.py`, scanner-side·trade-inert·pure,
설계 §2.2). `update_thesis_tracking(prior + 오늘 ranked candidates → 갱신 thesis map)`: cross-day carryover·
dedup-by-trading_date(seen set 파생 idempotent)·score_history upsert by (date,scan_mode)+cap30 trim·
`build_thesis_text` 결정론 템플릿(archetype/support/maturation/days, honest-None). 전이 precedence=block-risk
(DISCLOSURE_BLOCK_RISK) > sticky-READY > promote(days≥3 ∧ 성숙태그) > WATCHING; RETIRED revival·staleness·
RETIRED-경유-후-prune(retention==stale에도 robust=이미 RETIRED인 것만 prune). 성숙태그 어휘=specialists/
adapters.py 실 vote 문자열(*_DETECTED·VCP_NEAR_PIVOT·CONNORS_RSI_*OVERSOLD·ANCHORED_VWAP_*·MTF_ALIGNED)
verbatim 확정(원칙A; 설계 doc "DISCLOSURE_BLOCK/halt risk_flags" 오기 정정=실제 engine_votes 태그 + halt는
R1 HARD필터 upstream). thesis_store `_MAX_SCORE_HISTORY`→공개 `MAX_SCORE_HISTORY`(단일소스). **자급검증
(쿼터0)**=규율+ollama narrow 2(idempotency·block precedence 추론확인)+4렌즈 적대 워크플로우(look-ahead/원칙G/
idempotency/correctness). 실결함 실코드 재검후 채택: ⓐMAJOR retention==stale→RETIRED 건너뛰고 prune(밴드
공집합)→robust 루프 ⓑMINOR `:g` 100만원↑ 과학표기/정밀손실→`:.0f` ⓒNIT 빈 maturation set 거부·revival
앵커 테스트. intraday 4스캔 collapse=다일깊이 우선 의도(동작유지·docstring정정·기각근거 1줄). +27 테스트.
**W3 완료(`54c9f3e`)**=thesis 상태머신을 scan_orchestrator에 배선. `run_scan(thesis_store=WatchlistStore|None)`
opt-in seam + `_update_thesis_tracking`: write_candidate_file **반환 후** 쓰여진 후보파일 re-read→parse→
`update_thesis_tracking`→store.save(thesis=파일 SSOT의 파생·created_at_utc 권위 앵커·crash-window self-heal).
전 블록 try/except fail-soft(market_breadth 동형). scan_runner는 production(capture_rejects) 경로만
`WatchlistStore(SHARED_THESIS_DIR 기본 shared/watchlist_thesis)` 구성·패스(on-demand /scan=thesis-inert).
**원칙G=구조적 보장**(후보파일이 thesis 전에 쓰임·thesis는 read-only·write-back edge 0; same-symbol arm 포함
byte-동일 테스트). **trader↛thesis 경계**=정적 AST import 가드(`test_process_boundary.py`, no-op 가드 포함);
독립확인 트레이더는 shared/candidates만 glob(observe_loop.py:428)·thesis 0참조. `.gitignore`에 watchlist_thesis
추가(라이브 데이터 커밋 사고 방지). **검수=/gpt-structure 대체 자체 3렌즈 워크플로우(Codex 쿼터0)+ollama narrow**:
boundary/fail-soft/원칙G 전부 SOUND. MINOR(gitignore) 수정·NIT 2테스트 추가. **다음 세션이 잊지 말 것**:
thesis 실패는 per-scan log.warning만(systemic 에스컬레이션 없음)→**M1 때 "N스캔후 store 빈채로면 health 신호"
추가 검토**(소비자=M1이라 지금 연기). thesis dir==candidates dir 오설정은 이미 SCHEMA_INVALID fail-safe(부트가드 skip).
**자체 검수 하니스 강화(`caacd21`, 대표님 지시=Codex 약하면 self-review를 정밀·다관점으로)**: 단발 3~4렌즈가
약했음 → 재사용 저장 워크플로우 `.claude/workflows/deep-review.js`(6규율: 다양한 실패모델 페르소나·반증강제[구체
재현 없으면 UNPROVEN+MINOR 상한]·find→refute 2단·completeness critic·cold 적대 프레이밍[저자 결론 미주입]·메인이
전부 ground-truth). 정책 SSOT=`internal_review.md §7`. **정직한계**: 맥락 독립이나 모델 독립은 아님(같은 Claude=상관
맹점)→scanner-side 자급, order-path는 비상관 2차모델(Codex/ollama narrow) 권장. 호출=`Workflow({scriptPath, args})`,
`name` 레지스트리 미등록이라 scriptPath로. args는 JSON 문자열로 와도 정규화(footgun 수정됨).
**W2/W3 강화감사 반영(`c31b7cc`)**: deep-review를 W2/W3에 실제 적용(30 에이전트, 23 raw→16 confirmed[7 반증 폐기],
전부 MINOR/NIT=trade-inert라 CRITICAL/MAJOR 0). **가벼운 리뷰가 NIT 기각/누락한 실결함 적발→수정**: ①RETIRED→READY
1-day 점프(block-risk 롤오프 후) → RETIRED는 WATCHING으로만 부활(재성숙 cool-down, 임팩트종목 READY코호트 오염차단)
②score_history observed_at_utc sort-on-insert(backfill 시 최신 drop·"most recent" 계약위반 → 항상 시간순·최신 cap)
③build_thesis_text math.isfinite(nan/inf support 날조 차단). +10 테스트(W3 end-to-end READY/RETIRED·save/parse
fail-soft·same-day idempotency·원칙G no-state-field·path-read 경계가드). 각 실코드 재검+ollama narrow 교차.
**서브에이전트 정밀화·체계화(대표님 지시=Codex 과의존 회피, 자체 spawn 지침 정교화; A=lean 노선 채택)**: 크립토
세션의 shared-doctrine 접근을 V3에 적응(맹목 이식 아님 — V3는 한국어·routing matrix·tiered·deep-review 보유,
README "과설계 회피·신규 에이전트 남발 금지" 존중→**새 코드화 에이전트 0**). 산출: ①**`.claude/agents/_SHARED_DOCTRINE.md`**
=모든 서브에이전트 공유 규율(사실·역할경계·맹신금지·**Codex-optional 독립성 §4**·출력계약·드리프트·안티패턴), 임시
spawn에 한 줄 임베드 ②**`.claude/agents/_ROLE_PLAYBOOKS.md`**=자체 spawn 역할 방법론(explore/test-gap/parallel-impl/
adversarial-review) — Codex 없이도 정밀 ③2 에이전트 enrich(anti-patterns+반환전 자가점검+doctrine 참조) ④**Codex-optional
정책 전환**(internal_review §2-3-6·doctrine §4·workflow.md·safety-reviewer 동기화): order-path도 "가용한 가장 센
독립검증"=기본 자체스택(deep-review+ollama narrow+규율+read-only 구조강제+**attended 점화**)+Codex는 가산, **영구
차단 아님·잔여위험 정직 명시** ⑤**`scripts/aibrain/prompt_drift_audit.py`+테스트**(prompt 파일의 참조 파일경로 stale
방지 CI게이트, 확장자 토큰만=false-positive 0; +3 테스트 비공허성·broken-ref catch). deep-review 호출은 `name`
레지스트리 미등록→**scriptPath**로 정정. 2659 passed.
**M1 선결 완료(`370f896`)**: ScorePoint `scan_profile` 필드 + upsert 키 `(trading_date, scan_profile or scan_mode)`
→ NXT_AFTER↔CLOSE_REVIEW 같은날 "CLOSE" 키 충돌 차단(같은 profile은 여전히 collapse, "" 레거시는 scan_mode 폴백).
deep-review 적발 🔴 해소. +3 테스트.
**M1 측정 core 완료(`497378a`, `v3_discord/scanner/thesis_cohort.py`, pure·trade-inert·measure-first)**: 멀티데이
thesis가 forward edge 예측하는지 측정(원칙G·family 비움). `thesis_forward_outcome`(last_seen 앵커 N일 forward·
net-of-cost via VerdictParams.is_missed)·`compute_thesis_velocity`(per-day rank monotone-improve fraction)·
`compute_maturation_lift`(상태/velocity 버킷 lift+binomial+BHY q+caveats·excluded_n). reject_tracker(compute_eod·
VerdictParams)+common/quant(binomial_sf_ge·bhy_qvalues) 재사용. **검증=deep-review 29에이전트(scanner-side
Codex-free)가 실 MAJOR look-ahead 적발**: first_seen-anchor 모드서 velocity/state가 forward 윈도우 안 관측 사용
(rising 버킷 순환부풀림)→**anchor를 last_seen 고정**(피처는 last_seen서 확정→forward는 strictly after, 구조적
누수차단). MINOR(velocity 정렬방어·lift excluded_n 표면화)+커버(max_drawdown·size-aware cost) 채택. 16 테스트.
**★측정 anchor 결정**: forward 앵커=last_seen(스냅샷, 설계 "first_seen 앵커"=cohort 그룹핑 별개축). 설계 §4 기록.
**━━ 다음 세션 인수인계 ━━**: M1 measure-first substrate 완성(measure-then-weight 루프 닫힘). **잔여 M1=데이터
누적 후 연기**(원칙 D): 라이브 forward-bar runner(dual gate created<09:00 KST ∧ scan-date==anchor + _forward_session_complete
≥15:30 fetch)·cohort DSR/purged-PBO·≥2 disjoint cohort probation·F2 held-out — small-T no-op라 `run_overfitting_analysis`/
`improvement_loop` 재사용해 thesis 며칠 쌓인 후 배선.
**L1·L2 완료(`c4a48f3`, order-path)**: 워치리스트 풀백 resting-LIMIT 진입. `_submit_market_buy`→`_submit_entry_buy`
일반화(단일 submit 경로, order_type을 decision.action서 파생, Fix-D 순서 공통). `_evaluate_and_submit_entry`가
PULLBACK_LIMIT을 entry_price=watch.limit_price(체결될 풀백가)로 공유 sizing/risk/decide 통과 → submit만 fork.
**CRITICAL-1(naked 방지)**: limit_price 기준 사이징 → stop<limit_price; decider 기존 가드(stop>=entry→REJECT)가
곧 하드블록(제출된 ENTER_LIMIT_PULLBACK은 항상 stop<limit, 구조적·테스트 실증). MAJOR-7 시장가 회귀핀+order_type
가드. **검증=deep-review order-path 23에이전트=CRITICAL 0·MAJOR 0**(refuter들이 correct-by-construction 확인),
MINOR 2+NIT 채택(LIMIT submit-failure·e2e fill→build·문서정확). +5 테스트. ⚠️**모델-독립 교차 부재**(ollama
타임아웃·Codex 차단 6/11) 잔여위험 명시·**라이브 점화 안 함**.
**━━ 다음 세션 인수인계 ━━**: 워치리스트 W1·W2·W3·M1core·L1·L2 완료. **남은 건 전부 게이트**: ①**L3**(reaper
`_reap_stale_limits`·CRITICAL-2 부분체결 cancel·CRITICAL-3 reconcile confirm_cancel·reap cooldown)=**2 라이브
probe BLOCKED**(KIS 지정가 세션수명·paper 미체결주문 가시성) ②**L1·L2 라이브 점화**=attended+소액+kill-switch+
셰이크아웃(Codex 6/11 리셋 후 gold 교차 권장) ③**M1 라이브 runner+DSR/PBO**=thesis 데이터 누적 후 ④int() tick-snap
(설계 MINOR-8). **actionable(non-gated) 후보**: 다음 장중 probe(L3 unblock)·VALUE_PULLBACK 아키타입 설계
([[project-trader-audit-20260608]])·C1b/C1c 양방향 제어. baseline=**2682 passed**, git clean.
**전체 감사+Stage0 ①②③ 완료(2026-06-10, /goal)**: 5축 전수감사(memory `project-full-audit-20260610`,
MAJOR 7 전건 실코드 확정) → 3슬라이스 수정 커밋. **①`7be431f`(order-path)**=점화前 숙제 #5 과다SELL
캡(_submit_market_sell 단일강제+deficit_no_shares)·#3 recover qty=min(holding,intent)·#4 reloader
try/except→[]·#6 sig+st_size + **M3**(두 피드 실패 fetch 일일캐시 제거→cooldown 재시도+escalation
alert+배선) + **deep-review 58agent confirmed MAJOR 2 수정**(ⓐdeficit-캡 FULL_EXIT 체결 phantom
잔여→position_qty_at_submit=min(qty_open,attributable)로 정직 pop ⓑM3 재시도 KIS timeout 틱 ~46s
스톨→지수백오프 600s cap+feed-wide 20s 실패게이트). **②`bb9db62`(M1 key_levels)**=flat 병합을
결정론-보수(min/max harder-entry)로 + **playbook_levels**(thesis 짝, 스키마 optional·subset-of-allowed
검증·하위호환) + watcher가 primary playbook 짝 레벨 우선(ref_source='paired.*') → L1·L2 진입가
무결성+레벨-thesis 측정축. **③`0016442`(측정 M5/M6/M7)**=DSR/PBO 기간을 **세션 단위**로 통일
(같은날 행=동시포지션, n_obs=세션·n_trials=len(configs))·진입 basis **entry-date 시가**(체결가능,
갭 미가산; prior_close 진단 opt-in)·per-signal **size-aware 비용 rebase**(SignalPath.turnover_krw
신설·미상=보수 thin floor+fallback_count 표면화). 멀티호라이즌 동형. **검증 정직표기**: SliceA=
deep-review 58agent(2 MAJOR 적발·수정·재현 pytest), SliceB/C=deep-review가 서브에이전트 세션한도
(9am KST 리셋)로 **불발→PROVISIONAL**(수학 자명 불변식 2건은 테스트 고정+ollama narrow 큐잉) —
**리셋 후 deep-review 재실행 권장**. Codex 6/11 리셋 후 gold 교차 권장(특히 ①). baseline=
**2722 passed**(커밋상태 2714, 차이=동시세션 미커밋 테스트)·ruff clean. ⚠️**동시 writer 실관측**:
A6a tiered-spread(models.py)+universe_reconciliation_design.md가 타 세션 미커밋으로 working tree에
공존 — 명시 pathspec 커밋으로 무접촉 보존(pitfall 준수). 대표님 결정(섀도우-퍼스트)=Stage3 게이트를
시점→**성과 기준**으로: paper 섀도우 성과 통과→소액 실계좌(체결 캘리브레이션 목적)→증액.

**음성경로 지지선 관찰 검증 + pocket_pivot vote-only(2026-06-11 장중, `3948723`)**: observe_loop read-only
2 pass로 '우량주 스캔→watcher 지지선 관찰' 음성경로 실증(주문0·auth OK·10후보 라이브 시세·crash0·KOSPI 하락장
price 7730<MA20 7963·20d −1.17%→kospi_trend_ok FAIL=음성경로). 관찰 메커니즘은 정상이나 **갭 적발**: watcher가
SWING_TREND_FOLLOW를 support-PULLBACK으로만 해석(_PLAYBOOK_SPEC) vs pocket_pivot은 레벨 날조 금지로 support를
비움 → pocket-only 후보(002220·319660)는 trigger=None→영구 _WATCH_NONE(dangling 진입 계약, 지지선 관찰·진입
구조적 불가). **A안**=pocket_pivot을 gap_up_continuation 선례 동형 vote-only 전환(POCKET_PIVOT_DETECTED 측정
태그 유지·measure-then-weight 무손상, 진입 주장[playbook/activation/level]만 제거). Codex 2회 교차(설계+구현
diff·블로킹0)·비판적 수용(anchored_vwap도 자체 playbook無→357880류는 cross-thesis contamination 제거=손실 아님).
support 동반 producer(volume_money_surge)만 SWING_TREND_FOLLOW 진입 후보로 남음. 다음 PREMARKET 스캔부터 반영·
**2839 passed**·ruff clean. 잔여=order_loop 음성경로 점화(watch/queue 지지선 추적·attended+Codex gold 교차) 대기.

**스캔 품질·regime 안정수익 전수 조사 + RG-M1 producer(2026-06-11, Codex 2-관점 토론)**: 스캔 실측=top_n=10
하드코딩(candidate_writer)·랭킹 scout_score(RVOL+레벨)만·우량주/단타/스윙은 태그만 랭킹 무영향(family 비움,
measure-first 정직 상태). Codex 전략조사(regime=exposure router)↔measure-first 적대비평 토론 수렴=**측정 먼저,
행동변경은 측정 통과 후**(regime router/whitelist/인버스ETF는 80+ knob 과적합→DSR/PBO/≥2 cohort 게이트 뒤).
PHASES `🌐 Regime 안정수익` 섹션 신설(RG-M1~M3·G1~G5·X1, `d757dd1`). **RG-M1 producer 완료(`2117154`)**=scan
시점 regime(breadth_health)을 candidate provenance.market_regime에 **file-level cohort axis** 각인(per-candidate
engine_votes 아님=비평가 권고 준수). Codex 검수 CRITICAL/MAJOR 0(measure-first 정합·look-ahead 없음·하위호환·
dangling 허용=git_sha 동류), 가드 5건·**2844 passed**. **잔여**: RG-M1 consumer(tag_verdict regime stratify —
⚠️Codex 잔여위험: provenance.market_regime만 읽고 verdict 시점 재계산 금지=시점 혼입 차단, 데이터 누적 후 M1
동형)·RG-M2 gross exposure hard cap(**구현 청사진 PHASES 확정**=A3 drawdown breaker 동형 2단계[단계A
_compute_gross_exposure 관측·단계B RiskEngine _chk_gross_exposure hard-block]. ⚠️발견=OpenBuyIntent에 order
price 없음[order_id/symbol/qty/stop_loss만]→working BUY notional=snapshot 근사/stop_loss 보수 fallback 설계 필요.
order-path=Codex /codex-safety 비타협→깨끗한 세션 구현 권장). **order_loop 음성경로 점화**=6/9 동일
조건 PASS + 변경분(C1a/C3/A3/A4)이 양성경로 로직이라 음성경로(진입0)서 안 탐 → 지금 재점화 가치 낮음(Codex
safety CRITICAL 0 확인)→양성경로(상승장 진입→체결→C3 합성스톱→build)와 함께로 보류.

**RG-M2 gross exposure hard cap 단계 A+B 완료(2026-06-11, order-path)**: `MAX_GROSS_EXPOSURE_PCT`(env 기본
100%=무레버리지) → `RiskEngine._chk_gross_exposure`(체인 max_positions 옆) → (committed_gross+proposed)/equity
>cap → `GROSS_EXPOSURE_EXCEEDED` HARD BLOCK. 단계 A=`OrderTickReport.gross_exposure_krw/pct/priced_fully` 관측.
risk_sizer 종목당 20%만이 못 막는 5×20%=100% 누적 과노출을 RiskEngine 레벨서 집행(measure-first·regime 무관).
**검증=Codex /codex-safety 4라운드 + deep-review 34-agent 병렬, 둘 다 GO 수렴 — 실결함 다수 적발·수정(매우 가치)**:
①**CRITICAL** managed만 합산→naked/boot-blocked **보유분(balance 실재)** 0원→타종목 cap 우회 → **holdings−external
(bot-owned held) 기반 재설계**(naked 자동 포함). ②**MAJOR** held fallback이 broker current_price(prpr) 건너뜀→
appreciated 과소 → snapshot→last_price→current_price→avg 체인. ③**MAJOR** resting-LIMIT 스캔서 빠지면 snapshot
無→stop floor 과소 → `OpenBuyIntent.commit_price`(limit/entry) durable 추가=결정론 notional + watch list에 open_buys
포함. ④**MAJOR fail-OPEN** cap=nan/inf면 `>nan`=항상False→침묵 무력화 → `RiskParams.__post_init__` finite>0 검증
(boot fail-closed)+비유한 equity 가드(gross+liquidation). 심볼별 MAX dedup(부분체결 중복 금지). same-tick BUY마다
gross GROW(MAX_POSITIONS HIGH-2 동형). 변경=models/risk_engine/order_loop/position_store + 신규 19 테스트.
**2871 passed**·ruff clean. **잔여·점화 preflight**: ⓐstale 양수 equity 분모=선재 systemic(C8 alert)→preflight=live
equity 소싱·`--account-equity 0`. ⓑlegacy open-buy(commit_price=None, 배포前 state)=stop floor 잔존(watch-list로
대부분 닫힘)→preflight=open_buys 전부 commit_price 또는 cold boot. ⓒpaper orchestrator gross 미집행(MINOR)→후속.
데이터=paper 양성경로 분포 누적 후 대표님 cap 숫자. **다음 우선순위**: RG-M1 consumer(tag_verdict regime stratify,
데이터 누적 후)·order_loop 양성경로 점화(상승장, attended+Codex gold 교차)·paper orchestrator gross 배선(ⓒ).

**대시보드 관찰 가시성 DASH-1 완료(2026-06-11, 대표님 지시)**: 대시보드 '트레이딩 루프 실시간'이 빈칸인 근본=
observe_loop이 후보별 판단(activation/watcher/gate)을 log로만 내고, 대시보드가 읽는 dashboard.json은 휴면 paper
orchestrator만 씀. DASH-1=`build_observe_dashboard_state`(observe_loop.py, ObserveReport→DashboardState 투영)+
`run_observe_loop(dashboard_sink=)`+main()이 매 패스 루트 shared/state/dashboard.json 영속 → 패널이 후보별
state·score·판단(READY_ENTER/WATCH/OBSERVING/BLOCKED)·spread·못 산 이유(unmet/gate)로 살아남(loop_running=True
unblank). 읽기전용·주문0·order-path 무관·8 테스트(`7ba6dad`). **DASH-2 완료**: WatchlistView에 현재가
(current_price)·지지(key_levels.support)·목표진입가(limit) + 템플릿 stWatch 컬럼(현재가/지지/목표진입/미충족) +
라벨 정정. 라이브 검증(임시 state port 9123): 005930 현재가55,700/지지55,000/목표55,000(WATCH:pullback). +2 테스트·
**2885 passed**. **DASH-4 완료(못-산-이유 일별 영속=데이터 축적)**: 4a `observation_history.py`(update_observation_day
순수 누적[passes·reason_counts·ever_ready latch·price range]+ObservationHistoryStore 일별 atomic, WatchlistView
재사용)+observe sink가 매 패스 observation_history/<date>.json load→update→save. 4b `dashboard/observation_reader.py`
(tolerant·미진입 사유 요약·not-ready 우선정렬)+`/api/observation_history`+템플릿 '📊 관찰이력—왜 그날 못 샀나' 패널.
라이브 검증(임시 state 9124): 005930 kospi_trend_ok 4관측 55,000~55,800·000660 준비도달·247540 symbol_blocked. **RG-M1
데이터 누적 substrate 가동 시작**. 10 테스트·**2895 passed**. **DASH-2b 완료(포착시점 가격/거래량)**: CandidateItem
`capture_price`/`capture_volume`(optional·사실값·trade-inert) + 스캐너 candidate_writer가 bar.close/volume 스탬프 +
WatchlistView/observe 빌더/템플릿 stWatch 컬럼(포착가·포착거래량). 하위호환·+7 테스트·**2902 passed**(다음 스캔부터
스탬프 시작). **잔여 DASH**: DASH-3(예상 손절익절)=**ATR 사이징 선행 필요**(observe에 KisIndicatorFeed 배선+dry-run
sizer — bot 자체가 ATR 없이 못 사이징=라이브 진입 structural-0과 동일 의존, "dashboard 마무리"보다 Stage-1 인프라).
"있는것만 표시"라 honest blank 유지 권장(매 패스 ATR fetch 비용도 큼). order_loop 동형배선=양성경로 점화 시.
**우선순위 판단(유지)**: RG-M1 consumer·양성경로 점화 둘 다 게이트(자율불가). 대시보드는 honestly-computable 전부
마무리(현재가·포착가/거래량·지지·목표진입·판단·못-산-이유·관찰이력) — DASH-3만 ATR 인프라 대기.
**DASH-OPS(observe launchd) plist 작성 완료·설치 대기**: observe 읽기전용·주문0이라 스케줄 안전하나 scripts/launchd/
쓰기 + secret env 로드가 둘 다 보안 가드(owner deliberate 운영행위) → 자율 설치/실행 불가(가드 정당). plist
staging=`logs/com.stockbot.v3.trader.observe.plist`(평일 09:00 기동·120s×180패스). **대표님 설치**: cp →
~/Library/LaunchAgents/ → launchctl bootstrap → (테스트) kickstart. 설치 시 다음 평일 09:00부터 일별 자동누적 시작.
오늘 2026-06-11 목 18:09 KST=장 마감 후. 대시보드 관찰 가시성 트랙(DASH-1/2/2b/4/1b) 완료·launchd 설치됨(09:13
kickstart로 파이프라인 실인프라 검증=auth OK·dashboard.json/observation_history 영속, 마감후라 후보 만료=빈 watchlist).

**적응형 관찰 cadence 착수(2026-06-11, 대표님 spec=타입×근접도 차등·설계 워크플로우 9-agent 적대검증)**: 후보를
균일관찰 X — 단타 타이트/스윙 널널, 지지선·트리거 근접=초단위(놓침 방지)/거리 멂=널널, 근접도 변하면 tier 재평가.
**워크플로우가 실결함 4건 적발·수정**(특히 풀백 하락접근 prox=0→COLD 묶임=분할매수 자리 놓침→등급화 FIX). **AC-1
후보확장(`scan_runner` SCAN_TOP_N 60·INTRADAY_FETCH_TOP_N 20 분리) + AC-2/3 핵심 스케줄러(`observe_scheduler.py`
순수·18테스트: compute_proximity[watcher 무변경·하락접근 FIX·crash-proof]·classify_tier[activated, ARMED 아님 FIX]·
candidate_family·cadence표·ObserveScheduler[next_check_at·예산·HOT우선·non-HOT예약 공정성·backoff]) 완료**.
**2924 passed**·ruff clean. **잔여(다음·신중)**: AC-4 observe 루프 배선(균일→적응형, due∪held만 폴·depth OFF·
proximity/tier record·show-all 캐시[폴 안 된 후보도 last+tier 표시=flicker 방지가 핵심 난점])·AC-5 대시보드 tier 컬럼.
PHASES §🎯 적응형 관찰. **다음 actionable**: AC-4 배선(관찰 루프 rework)·launchd 데이터 누적 지켜보기·게이트 해제 시
RG-M1/양성경로.

**AC-4 observe 루프 적응형 배선 + AC-5 대시보드 tier 완료(2026-06-12)**: `run_observe_loop`에 scheduler/mono_fn/
max_runtime_sec → scheduler 주입 시 `select_due(held=())`로 예산-bound CANDIDATE 폴(held는 observe_once force-poll,
예산 무소비)·`_ShowAllCache`로 dashboard 전 후보 표시(cached+fresh flicker 방지·tier+last-seen-age)·observation_history
는 fresh ONLY(stale 중복집계 차단). observe_once `poll_symbols`/`scheduler`/`now_mono`(None=하위호환)·held∪폴만 스냅샷·
fetch실패 backoff. `_dry_run_entry` compute_proximity+classify_tier→record+EntryEvalRow.proximity/tier. main()
with_depth=False(1콜/스냅샷)+ObserveScheduler(env OBSERVE_CALLS_PER_TICK=8)·`--interval`=base tick(2s)·plist staging
갱신(`--interval 2 --max-runtime-sec 23400`, ⚠️owner bootout→bootstrap 재설치 필요). AC-5=stWatch tier(🔴집중/🟡접근/
🟢대기)+갱신전(age) 컬럼·`WatchlistView.tier`(optional 라운드트립)·라이브 preview 검증(배지·age 버킷 정확 렌더).
**검수=Codex /codex-safety(CRITICAL 0·order-path 구조적 부재 확인)+deep-review 19-agent**: 실결함 적발·수정 — MAJOR
(held가 candidate 예산 잠식→held=() 분리)·MINOR(merged가 fresh None으로 cached good 스냅샷 덮어씀→non-None만 overlay)·
candidate_symbols 매 패스 재계산(dropped 후보 linger 차단)·from_dict tier d.get 가드. **2937 passed**·ruff clean.
**━━ 다음 세션 인수인계 ━━**: 적응형 관찰 AC-1~AC-5 완료. **잔여 actionable**: ①**AC-6(deep-review 적발, 별도 슬라이스)**=
observe 후보 라이브 reload+만료 처리 — observe main()이 후보 부팅 1회 고정(CandidateReloader 미사용)·expires_at 런타임
미판독 → 09:00 launchd run이 장전/첫스캔 후보 6.5h 고정관찰(intraday 4회 재스캔 무시·만료후보 계속 집계=RG-M1 substrate
오염). pre-existing·읽기전용 무자본위험이나 AC-4 목적 무력화. 수정=candidates_provider seam+CandidateReloader 주입+만료
per-pass 필터(plumbing은 candidate_symbols 매 패스 재계산으로 준비됨). order_loop C1/C1a 동형="observe C1a", 설계질문
포함이라 별도 슬라이스+검수 동반. ②**plist 재설치**(owner, --interval 2 의미변경) ③launchd 데이터 누적 지켜보기.
**게이트(자율불가, 변동없음)**: RG-M1 consumer(데이터 누적 후)·양성경로 점화(상승장+attended)·DASH-3/라이브진입(ATR 피드)·
L3(장중 probe 2종).

**AC-6 observe 라이브 reload + 만료 필터 완료(2026-06-12, deep-review frozen-snapshot MAJOR 해소)**: `run_observe_loop`에
`candidate_reloader`(매 패스 `reloader.current()` 라이브 갱신=intraday 재스캔 반영)+`now_fn`(wall-clock 만료 drop).
active set이 폴/스케줄/cache/dashboard/observation_history 전부 구동(ObservePassView.candidates). main() `_load_candidates`
1회고정→`CandidateReloader`. order_loop C1/C1a byte-동형(reloader 무가드=fail-soft current() 의존). **검수=Codex(CRITICAL 0·
order-path 부재)+deep-review 13-agent("구현 정확·7 불변식 검증")**: 실결함 0·문서 정직화·테스트(만료 mid-session 전이·
fresh⊆candidates) 추가. **2940 passed**·ruff clean. **인수인계**: ①**AC-7(최고 잔여위험)**=빈-reload health 신호 — reloader가
fail-soft `[]`(read-error/부팅레이스/malformed) 반환 시 observe 6.5h 0건 누적인데 노트는 "정상 가동 중" 오표시(빈-스캔 vs
결함 구분불가) → reloader "직전 실패" 플래그+연속 빈 N회 시 health 분기(W3 동형, 설계질문 포함 별도 슬라이스) ②plist 재설치
(owner) ③launchd 누적 지켜보기. **적응형 관찰 AC-1~AC-6 완료**, AC-7만 follow-up.

**P6 분할진입 + P8-1/2/4 신규 트랙 substrate 완료(2026-06-13, /goal 큰 신규 트랙)**: 4 sprint, Codex 적대검증
각 sprint(CRITICAL/HIGH 0). 게이트 현실=P4 L3 probe 2종 장중 BLOCKED+order-path attended → 자율 범위=
trade-inert substrate + scanner-side/read-only로 축소(Codex 검증 적정 확인). **Sprint1+2 `c0d6570`(P6, pure·trade-inert)**:
`v3_trader/entry/tranche_plan.py`(TranchePlan plan_id+tranche_id 키=symbol-collapse 차단·anti-martingale 구조보장
[가격 strict 내림차순∧수량 non-increasing, __post_init__ 거부+planner 미생성]·총리스크 1R 고정[단일 plan_stop·base
scalar로 risk+notional cap 동시 바인딩]·plan_reap_targets)+`limit_reaper.py`(L3 reap 순수판정 STALE_TIMEOUT/
PLAN_INVALIDATED, aware 입력계약·음수 elapsed fail-loud·NaN price no-reap). Codex MEDIUM 2+보강1 수정(enum
isinstance·clock-skew·strict-int). **Sprint3 `f3a9ab6`(P8-1, scanner-side)**: CandidateBrief 7섹션 계약
(주문 enum 0·forbidden 필드 거부·schema_version fail-loud)+brief_writer(결정론)+OllamaAdvisor(fail-soft·LLM=설명만·
주문권 0)+포맷터. **Sprint4 `e326bb3`(P8-4)**: /watchlist·/journal·/health·/pnl·/brief read-only 커맨드(shared 파일
직접·v3_trader/dashboard import 0=단방향 경계 process_boundary 가드)+P8-1 Codex 하드닝 3건. **Sprint5 `974fa3f`(P8-2)**:
theme_cluster cross-symbol 테마 발굴 substrate(순수·family 0·measure-first). **3487 passed**(3357→+130, 회귀0)·ruff
clean·index.html(동시세션 P8-6) 무접촉 보존. **잔여=전부 게이트**: P6 order-path 배선·L3 실제 cancel(probe BLOCKED+
attended)·P8-1 생산자 배선·P8-2 title 피드+cohort 측정(데이터 누적)·P8-4 /chart·/news·/disclosure(후속). 다음 우선순위
변동없음: RG-M1 consumer·양성경로 점화·L3 probe(월요일 attended).

**엔진 토글 + 차트패턴 + LLM 최적화 3-사이클 완료(2026-06-13, /loop 큰 자율 트랙)**: 전체 매매 알고리즘
9파트 정밀 감사(미흡·갭 색출) 후 3 사이클 자율 구현. baseline 3357→**3529 passed**(+172, 회귀 0). **사이클1
=엔진 on/off 토글 인프라**(대표님 #1 비전): `engine_registry.py`(EngineSpec 메타 SSOT 32엔진=specialist 20+
enrich 12·category·role[ENTRY_SETUP/CONTEXT/COHORT_AXIS/INFRA=언제 어떻게 참고]·pattern·EngineToggleConfig
env SCAN_DISABLED_ENGINES)·route registry 파생(동작 불변)·specialist+enrich(ORB/VWAP=intraday_signals)
양경로 토글. 토글=vote 생성 on/off만(family={}·랭킹/가중 무변경·원칙G). Codex 검증 specialist 경로 전건
통과 (`5e1c162`·`d5159c6`). **사이클2=컵앤핸들(O'Neil) 신규 엔진**(대표님 명시 차트패턴): `specialists/
cup_handle.py`(둥근 U자 컵+얕은 핸들+pivot 돌파·VCP 동형 look-ahead-safe·레지스트리 위 엔진 추가 시연)·
Codex 2 MAJOR 수정(min_handle_bars 실적용·핸들깊이 pivot기준)+`/engines` 디스코드 커맨드(비전② 엔진 역할·
on/off 가시화) (`f3acfdf`·`e01ff37`). **사이클3=LLM 배선+classifier config화**: OllamaAdvisor 모델 정정
(llama3→llama3.1:8b 설치태그·항상 None이던 근본수정)+from_settings env+/brief OLLAMA_ENABLED 토글(기본
off=동작불변·fail-soft·주문권0)·candidate_type 임계 7개 ClassifierParams+SCAN_CLASSIFY_* env(진입 게이트
결정 매직넘버 config화·원칙G 동작불변) (`4bc4353`·`a921440`). **감사 잔여 미착수(다음)**: 장중 ORB 진입
배선(orb_high producer·order-path attended)·포지션 관리 보완(time-stop·소형 TP1 구멍·order-path)·M1 thesis
runner·cross-process rate 예산·regime soft-weight producer. ruff clean·각 커밋 명시 pathspec.

**차트패턴 라이브러리 16종 구축(2026-06-14, /loop 차트모양 트랙)**: 대표님 "수십 가지 차트모양 조사해서
적용"(컵앤핸들은 시연일 뿐). GPT Pro 전수조사(Bulkowski/Edwards-Magee·검출 알고리즘·우선순위 TOP15) →
공유 SSOT `specialists/_swings.py`(causal ATR zigzag, VCP에서 추출·중복0) 위에 Workflow 병렬 3배치 구현
+ 각 detector 구현 에이전트가 Codex /codex-quant xhigh 적대검수·수정. **batch1(`2b15d7a`)**: 박스돌파·
상승삼각형·불플래그·하락쐐기·더블바텀. **batch2(`47b9a13`)**: 대칭삼각형·불페넌트·역헤드앤숄더·트리플바텀·
라운딩바텀. **batch3(`a49052d`)**: 아일랜드바텀(bullish) + risk 3종(하락삼각형·더블탑·헤드앤숄더 = CONTEXT
롱회피/측정전용 playbook없음 `_context_vote`) + 채널. 전부 _swings 기반·look-ahead-safe·honest-None·params
config·family={} measure-first. adapter `_breakout_vote`(bullish)/`_context_vote`(bearish/channel)·
engine_registry+_ENGINES 등록(엔진 32→**48개**·드리프트 가드). **look-ahead 일관성 수정(`74f2f6b`)**: Codex가
4종(double_bottom·falling_wedge·inverse_hs·ascending) circular 누수(마지막봉이 swing 확정+breakout 동시
trigger) 확정→detect_swings(base[:-1])로 차단(double_top/rectangle 선례·정당검출 무손상). **3771 passed**·
ruff clean. /engines 커맨드가 48엔진 역할·on/off 자동 노출. **잔여**: 측정 통과 후 가중(원칙G·forward verdict)·
batch별 facts(base_low/high) 누수 정밀화(reporting-only MINOR)·후속 패턴(다이아몬드·브로드닝 후순위).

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
.venv/bin/ruff check common/ tests/ # 오류 0 필수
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
