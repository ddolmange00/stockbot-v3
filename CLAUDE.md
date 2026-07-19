# STOCKBOT V3 — Claude 컨텍스트 가이드

> SSOT: 이 파일 (포인터) + `.claude/rules/*.md` (원칙 상세) + `memory/` (결정 이력)
> 마지막 업데이트: 2026-06-04

> **🔗 지침 2층 구조 (공통 상속 + V3 전용, 2026-07-02):**
> - **공통 메인지침**(전 프로젝트 공용·상속 SSOT) = `~/aibrain/main/` — [`instructions/PRINCIPLES.md`](../aibrain/main/instructions/PRINCIPLES.md)(핵심5+15원칙+엔지니어링 A~I+목표계약+품질 하네스)·[`instructions/PIPELINE.md`](../aibrain/main/instructions/PIPELINE.md)(5단계: 자료조사→설계→구현→검수→보완, 단계별 도구·flow)·`agents/AGENTS.md`(규율·원형·소환·검수 통합·deep-review.js)·`installed.yaml`(도구↔단계 stage_map). V3의 `.claude/rules/principles.md`(A~I)가 이 공통층으로 harvest된 원본이며, **공통층이 최신 SSOT**.
> - **V3 전용지침**(이 파일 이하 + `.claude/rules/*`) = 역할·현단계·**보안 방화벽(KIS/ENABLE_TRADING)·order-path 안전·shadow·검수 자체스택(⛔Codex)** 등 도메인 red line. 공통과 충돌 시 **V3 red line 우선**.
> - **에이전트 2층**: 전역 `~/.claude/agents/`(researcher·code-reviewer·test-auditor=범용, 모든 프로젝트 소환) + V3 `.claude/agents/`(coder·qa·safety-auditor·quant-reviewer=도메인). 소환 매핑 = aibrain `agents/AGENTS.md`. ⚠️ 이 `~/aibrain/`(공유뇌 키트)는 in-project `aibrain/`(OODA 거버넌스 control-plane)과 **별개**.

---

## ⛔ 세션 시작 시 추정 브리핑 금지

현재 상태는 아래 "현재 단계" 표에 있다. 코드·git 분석으로 추정 브리핑 금지.
지시 전까지 대기.

> 🧠 **aibrain 거버넌스 control-plane (`aibrain/`, 2026-06-07 설치)**: 자가발전 OODA 뇌 + 파일-DB.
> **`/loop`·`/goal` 명시 호출 시에만** OODA 진입(부트스트랩 읽기: `aibrain/CHARTER.md`→`MISSION.md`→
> `AUTHORITY.md`→`state/STATUS.md`→최근 `state/JOURNAL/`, 그 다음 boot pre-flight
> `.venv/bin/python scripts/aibrain/validate_state.py` + `manifest.py --verify`). **평소엔 위 ⛔ 대로 대기**(읽기만,
> 추정 브리핑 금지와 정합). backlog SSOT=`aibrain/state/backlog/AB-*.md`(남은 마이그레이션 T3-T7 추적).
> 현 트랙=**알파 확장 + 미장(us_flow) 구축**(뼈대 캠페인 완주 — 현행 SSOT=`flow_V2/` 엔진 사전+BACKLOG·미장=`us_flow/`. 구 `flow/`=2026-07-12 삭제·git 이력, 목표=**수익 최대화**). 엔진(`aibrain/engine/*`) 자율수정 금지.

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

**⛔ Codex 사용 중단 (대표님 지침 2026-06-28 — 비용·"없는 셈 쳐"·[[feedback-no-codex-20260628]])**: `mcp__codex__codex`·`mcp__codex__codex-reply`·`/codex-*`·`/gpt-structure` **호출 금지**(메인·서브 공통). 과거(2026-06-02) "Codex 적대검수 없이 완료 금지"·"모델-독립 교차 의무" 게이트는 **폐기·무효**. **검수 표준 = 자체 스택 단독**: `/deep-review` 하니스(다관점 find→refute) + 자체 narrow-verifier(blind·좁은 TRUE/FALSE) + 규율 체크리스트 + pytest/ruff/import-smoke + 직접 grep/Read 대조(원칙 A/E). **정직 표기 의무**: 자체 Claude 스택은 *맥락-독립*이되 *모델-독립 아님*(맹점 공유) → verdict에 `self-reviewed, no cross-model` + 잔여위험 명시("완전검증/통과" 위장 금지). order-path·risk·kill_switch는 강도 최상(deep-review order-path 렌즈 다보트). **✅ 예외 — Grok 모델-독립 교차(대표님 승인 2026-07-09)**: Codex 폐기로 비었던 모델-독립 교차를 **Grok CLI(`grok-4.5`·`invoke-grok` 스킬)가 메운다** — 단 **고위험만 예약 소환**(order-path·risk·kill_switch·라이브 점화 직전; 일상 검수는 자체 스택 단독·쿼터 절약). Grok 실소환한 검수만 `self-reviewed + cross-model (grok-4.5)`로 표기, 미소환은 위 `no cross-model` 유지(소환 안 하고 cross-model 표기 = 거짓 통과·금지). Grok≠Codex 부활(⛔Codex 규율 불변). 상세 = `.claude/rules/internal_review.md §8`. 무료 외부 LLM도 폐기(코드 외부송출 hard-block·저능력); ollama narrow(`/indie-review`)는 응답 시 *보조 신호*만(권위 아님). 자료조사=`agent-reach`·ollama 웹검색·`/deep-research`. 탐색·검색·병렬 기계작업=Claude 서브에이전트(Explore/general-purpose·무쿼터), 구현=메인 Claude. 상세 → `.claude/rules/workflow.md`·`.claude/rules/internal_review.md`(⚠️ 두 파일의 "Codex 의무/교차" 서술은 이 지침으로 **무효** — 자체 스택만 적용).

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

현재: **[2026-07-19 — ★★O-트랙 /loop 완주: 전면 최적화 감사 13항목 중 즉시 실행분 전부 + KR-EC (커밋 9a04772·11721/0·봇 PID 37144)]**
**감사(owner "싹 찾아봐" — researcher x4 병렬 + lead 전건 대조)**: SSOT = flow_V2/PLAN §6-2 O-1~O-13 + §8 시퀀스. 총평 = 뼈대·집행·측정 데스크급 / 얇음 3 = 매크로(부재)·자가발전 폐회로(반자동)·live 한도(고정%) / 승인 4건(C1b·C3·C4·validate_state) 전부 구현 완료 확인(문서가 낡음 → O-13). 데스크 12단계 매핑·사장 자산 판정(prior-first 스테이징 = 삭제 금지) 포함.
**O-1(d5ad42d ✅)**: R3 이 품은 live 편측 상수 파리티 드리프트(S2) — resolve_observe_dir SSOT 신설·writer/shadow/live 3소비처 단일 해석·main 명시 주입·같은 클래스 잔존 4곳 일괄 봉합·빈문자 split-brain 해소. safety-auditor 6초점 apply now(S0/S1/S2=0·interp 등치 = partition 추적+probe 실증).
**O-2(4974855 ✅)**: write_json/append_jsonl NaN·Inf → null 재귀 정규화 + allow_nan=False 백스톱(대시보드 JSON.parse 전파괴 latent 봉합·유한 payload byte-identical 잠금).
**모델 승격(fd556c6 ✅·owner 승인+정리 지시)**: 해석 브리핑 qwen2.5:7b→14b(실측 단독 47s·동시상주 = 스왑 7분 실측 → 단독 상주 전제·타임아웃 420→900s) + ollama 미사용 4종 삭제(qwen2.5-coder/llama3:8b/deepseek-coder/deepseek-r1-24k·참조 0 전수·~18GB) — 보존 = 7b(폴백)·deepseek-r1(indie)·llama3.1(advisor)·qwen2.5:3b(CRYPTO 라이브 fallback 삭제 금지). 봇 재기동(러너 84899·discord 84881) = O-1·O-2·14b 프로덕션 반영.
**owner 답변 4건 반영(건의사항 ✅)**: FRED 키 존재(기능 검증 = 월요일 자연 fetch) · KR 실적 캘린더 = 스크래핑 채택 → plan_desk_report §3-1 KR-EC 슬라이스(KIND→DART IR→패턴 역산→법정기한 4층) · R1 방향 유지 · 모델 승격 실행.
**O-3(67a1df7 ✅ 실렌더 검증)**: effective_demote_axes 조건 SSOT + export 투영 + "유효 레짐" 행 — 번들 재기동 후 실화면 확정: 코스피 "횡보·bull 강등 ← 변동성"(composite bull_panic 과 봇 실사고 불일치 봉합·거울 red line). **O-4(147dcff ✅)**: event_logs 모듈 전체 死 확정(MissedWinner 포함·reject_tracker 가 대체) → 모듈+테스트 삭제·shadow_reader ledger 체인 절제(봉투 v2·−910줄)·중복 대시보드 데몬 정리. **O-5(f04dcff ✅)**: kis_minute_feed·kis_us_screener 테스트째 삭제+pyc 화석+flow/ 제거(−605줄). **O-6(399f6a7 ✅·legacy 키 제외)**: parse_iso_or_none SSOT(3중 흡수+naive 비교 latent 봉합)·KST 리터럴 9곳 스윕·except-pass 좁힘. **O-13(f6d8bda ✅)**: AB-0008/0009 done(JOURNAL RECORD·거버넌스 게이트 정식 통과)·STATUS 승인란·module_map 死 행 4·미러 일치. **14b 실가동 확인**: 재기동 후 해석 리포트가 qwen2.5:14b 라벨로 실생성(품질 뚜렷 향상 — 대시보드 실화면 확증).
**O-8(3703da3 ✅)**: 경계 가드 4불변식 확장(+dashboard·telegram 런타임·TYPE_CHECKING 제외 자기검증). **O-7(84e469d·0631811 ✅ 1~2단계)**: SAME-env 공유 로더 — 5그룹(sizing/ladder/anticipatory/news/retest 20키) + ManageParams 28키 = load_manage_params(RISK_CUT_* 는 live 영속 미배선이라 의도 제외·shadow 만 replace 오버레이·§3-J). **파리티 래칫 테스트**(test_env_parity — 멀티라인 regex·잔존 25키 동결·식 동일성 불변식·STALE 동결 쌍) = 새 이중 파싱/값 드리프트 즉시 red. safety-auditor 2회 apply now(S0/S1/S2=0·28/28 등가 = 정적+런타임 probe 이중 증명). 3단계(RiskParams 미러 등 25키) = 저우선 잔여(식 동일성이 이미 차단 중).
**O-9(2903e54 ✅ 자가발전 폐회로 절반 해소)**: 분석층 6모듈 test-only → EOD 일일 자동화 — tag_verdict `--edge-out`(tag/flow/sector/breadth cohort+가설 그리드 일괄·섹션 fail-soft) + run_eod_verdict 룩백 30파일 배선(KR_tag_verdict = 대시보드 자동 공급·KR_edge = 환류 입력). 실데이터 관통(07-17: pairs 528·tag_edges 87행·flow 'provider unwired' 정직 경고 = O-11 확증). **O-10 설계 확정(PLAN §6-2 행 = SSOT)**: 주 1회 /loop 이 edge 스위트 소비 → shadow prior 자율 조정·정책급 owner 게이트·첫 실행 = 다음 주 월요일 EOD 후.
**KR-EC(9a04772 ✅ 실배치 확증)**: 국장 실적 캘린더 — DART 패턴 역산 L3(연차/분기 버킷 중앙값·기한 클램프·estimated 정직 라벨) + 법정기한 L4·러너 일 배치(후보 60·same-day 0콜·fail-soft)·export kr_earnings(미러 가드 실적발)·대시보드 추정 칩·load_kr_earnings_soon = 불타기 보류 OR 합류(양 루프·pattern 만). **재기동 후 첫 실배치 = 58행 전부 pattern(n=2~12)·8월 중순 = 2Q 시즌 정합.** 잔여 = L1 KIND probe(.do 404 — 구조 탐색)·L2 본문 파싱(§3-1).
**O-트랙 종결(즉시 실행분 전부 소진)**: 잔여 = 전부 게이트 항목 — O-7 3단계(저우선·식 동일성이 차단 중)·O-10 첫 실행(내주 월 EOD·산출 축적)·O-11 수급 provider(평일)·O-12 매크로(owner 게이트)·O-6 legacy 키(owner env 확인)·thesis_cohort 소슬라이스·KR-EC L1/L2. 재기동(PID 37144) = O-7/O-8/O-9/KR-EC 프로덕션 반영.
**다음**: 월요일 = 주말 전체 첫 실장중 관측(14b 지연/메모리·FRED econ 실적재·유효 레짐/posture 실렌더·kr_earnings 첫 장중·F-P probe·FHPUP) + O-10 첫 환류(월 EOD 후) + owner 확인 2건(legacy 예산 키·주/시세 앱키 분리). · KR-EC 슬라이스(plan_desk_report §3-1) · O-6 잔여 = legacy 예산 키(owner env 확인) · O-7/O-8 번들 재기동(다음 재기동 시 자동 — 현 가동 러너 PID 39218 = O-13 번들[O-1~O-6·O-13] 반영, O-7/O-8 커밋분만 미반영·순수 리팩터라 급하지 않음) · 월요일 = 14b 지연/메모리·FRED econ 실적재·유효 레짐+posture 첫 실장중 관측.
─────────────────────────────────────────
현재: **[2026-07-19 — ★/loop 자율 트랙 완주: R2~R5(갭 로드맵 전체) + 묶음 safety-audit 봉합 (커밋 6b5ee6d·11741/0·봇 PID 38974)]**
**R2~R5(owner /loop "간격 최소" 지시·전부 ✅)**: R2(7db21fe) = chase 밴드 ATR 정규화 — eff_cap = base% x clamp(atr_pct/3.0, 0.5, 2.0)·atr 부재 = byte-identical·강등 7축 독립(유일한 위험 증가 슬라이스 = bounded 2x·shadow 관측 귀속) · R3(f56f30a) = kr_flow_state(수급 최대 괴리 해소) → effective_manage_regime 3축(bull ∧ foreign_distrib → sideways·demote-only) + live 파리티 봉합(interpretation_path 자가 유도) · R4(f09c5dc) = 레짐 감쇠 비-BREAKOUT 확대(bear 0.8/sideways 0.9·상향 경로 0·미상 1.0) · R5(d4fd6e0) = FRED 경제 캘린더(releases/dates·이름 화이트리스트) + load_us_event_soon → 이벤트일 불타기 보류 OR 합류(결정론·demote-only).
**묶음 safety-audit(self-reviewed, no cross-model)**: S0/S1 = 0 · 권고 4건 전부 봉합(6b5ee6d) — S2 load_board_flow_state except 확대(중첩 wrong-type fail-open·probe 실측) · S3 conviction 검증 튜플 dedupe·atr_at_scan stale 주석 정정(R2로 trade-affecting)·snapshot 경로 상수 폴백 경계 문서화. 재기동 완료 = R2~R5+봉합 프로덕션 반영(PID 38974·시나리오 46·주말 fail-soft 정상).
**잔여(귀속·plan_desk_report §6)**: live 한도 등급화(R1 에피소드 분포 축적 후)·E1 인과 서사·E2 deny 투영·FRED 첫 라이브 응답 이름 세트 보정·7B 해석 품질 관측→모델 승격·건의사항.md owner 응답 대기(FRED_API_KEY·14b 승인·KIND). ⚠️ working tree 에 별도 세션 O-트랙 감사 산출(flow_V2/PLAN §6-2·BACKLOG) 미커밋 잔존 — 그 세션 소관(한 번에 한 writer·본 세션 커밋은 전부 명시 pathspec).
**다음**: 월요일 = 주말 전체(D-1~D-3·R1~R5 포함) 첫 실장중 관측 + LLM 채널 적중률 + F-P probe · O-트랙(O-1 파리티 fix 최우선)은 해당 세션에서.
─────────────────────────────────────────
현재: **[2026-07-19 — ★/loop 자율 트랙: D-1~D-3(LLM Advisor 소비 3채널)+R1(shadow 한도 측정 전환) 완주 (커밋 ac5642d·11730/0)]**
**D-1~D-3(owner /loop 승인·전부 ✅·묶음 safety-audit S0/S1 0)**: D-1 = 해석 severity[0,1]→catalyst OR=max 합류(prior 5 열위·천장/min_axes 불변) · D-2 = add_caution→불타기 veto-only(청산/스탑 무접촉) · D-3 = 섹터 방향 힌트(명단 멤버십 강제 = 환각 차단)→개장 첫 30분 약세섹터 chase 강등 7축(격상 불가). 전 채널 = 파일 부재/Ollama 미가동 시 byte-identical·양 루프 파리티·env 3종. 감사 latent(제목 접두 오매칭) = 유일-매칭 봉합(41a66d4).
**R1(철학: 일손실 한도 = 봇에겐 이상감지 서킷브레이커)**: ShadowBook capital_halt_mode="record" 기본 — daily/DD breach = 차단 대신 would-have-halted 에피소드 D7 영속(관측 무절단·분포 = live 한도 캘리브레이션 원천). gross/heat/max_positions 구조 제약 유지·1R 무접촉. env SHADOW_CAPITAL_HALT_MODE=enforce 복귀 노브. +D-3 게이트 회귀 10건(스텁 kwarg) 적발·수리.
**잔여(귀속)**: R2(chase ATR 정규화)→R3(kr_flow 수급 배선)→R4→R5 순차(plan_desk_report §4) · live 한도 등급화 = shadow 분포 축적 후 · FRED 캘린더·E1 인과 서사 = 데스크 트랙 잔여.
**다음**: R2 착수(/loop) · 월요일 = 주말 전체 첫 실장중 관측 + LLM 채널 shadow 적중률.
─────────────────────────────────────────
현재: **[2026-07-19 — ★데스크 리포트 트랙: 해석 브리핑(로컬 LLM)+실적 캘린더+갭 분석 SSOT (커밋 tree·11710/0·봇 PID 3063)]**
**해석 브리핑(✅ 가동)**: interpretation_brief.py — 입력 = surface_snapshot 자신(봇 사실만·거울 정합)·Ollama 스키마 검증+환각 뉴스 차단·fingerprint 캐시·러너 데몬. "데스크 해석 리포트" 패널 + 미장 뉴스별 왜/국장 함의 조인(정직 라벨: 모델명·Advisor·집행 게이트 아님). 실생성 관통(3b 2m14s·기본 7b/420s). 품질 = 평일 관측 후 모델 승격 판단.
**실적 캘린더(✅)**: Finnhub /calendar/earnings freeTier(조사 확정) — 향후 14일·amc/bmo·일 1콜·프로덕션 40건. **FRED releases/dates = 기존 "경제지표 무료 부재" 판정 정정**(다음 슬라이스). DART = 예정일 API 부재(사후만·법정기한 역산이 정직 대안).
**SSOT = flow_V2/plan_desk_report.md**: §2 해석의 봇 소비 설계 D-1(뉴스 severity→catalyst 보조·cap 열위 prior 5)·D-2(ADD veto)·D-3(아침 섹터 프라이밍) = **owner 승인 대기** · §4 증권사 갭 분석(researcher 전수: 정적 급소 7 — 리스크 한도 고정%·chase 고정 밴드·레짐 배수 BREAKOUT만·**kr_flow_state 수급 미소비**(최대 괴리)·이벤트일 시간표 등 + R1~R5 로드맵 = owner 우선순위 대기) · §5 인과 서사 E1(WatchResult reason 스레딩)·E2(deny 원장 투영).
**다음**: 월요일 첫 실장중 관측(주말 전체) · D-1~D-3/R1~R5 owner 지정 · FRED 캘린더 슬라이스 · E1 인과 서사.
─────────────────────────────────────────
현재: **[2026-07-19 — ★레짐 trend x vol 결합(manage 실반영)+미장 해석축+★거울 원칙(신뢰-임계 red line) (커밋 6c73df4·11706/0·봇 PID 44274)]**
**① manage 레짐 결합(owner 승인)**: `effective_manage_regime` — bull ∧ elevated/panic → sideways(+여유 중립화·demote-only)·bear 유지·vol None fail-open. 피드가 같은 완료봉으로 vol 분류(KOSDAQ board 프로파일). live/shadow 동일 규칙·**cohort 스탬프 순수 trend 유지**(감사 확증). safety-auditor 5초점 apply-safe·latent L1(_REGIME_SIDEWAYS) = 상수 제거+demote-only 계약 docstring lock. **이제 패닉 급락장에서 bull +0.4 여유가 0(중립)으로** — 실전 첫 관측 = 월요일.
**② 미장 해석축(owner "누가 저렇게 간단하게")**: SPDR 섹터 ETF 11종 크로스섹션 → "에너지 주도·커뮤니케이션 최약" 서사+칩(가격 퍼포먼스 = 정직 프록시·수급 달러플로 무료 부재) · 뉴스 클릭 이동+summary 접이 · NAVER digest 원문 url 관통(다음 스캔부터). 프로덕션 실확인(섹터 11종 실데이터).
**③ ★거울 원칙(owner 신뢰-임계 red line — memory feedback-dashboard-mirror-only-20260719)**: 대시보드 = 봇 실사고의 실시간 검증 창(결함 발견 장치) — **봇이 사고하지 않는 방식을 화면이 보여주는 순간 신뢰 끝**. 새 화면 요소 = 소비 계보 질문 강제(실소비 없으면 배선/브리핑 라벨/제거). 자가 감사 적발 1건(행동 컬럼 posture 어미 = 봇 미소비) 즉시 제거 + 오늘의 판 소비 경계 정직 표기.
**잔여(귀속)**: 해석 리포트(뉴스가 왜/실적·경제 캘린더 — Ollama Advisor 아키텍처 제안 owner 판단 대기)·P3 배수 trend x vol 적용 여부(별도 정책)·경제지표 캘린더 무료 소스 조사·flip/prior shadow 보정.
**다음**: 월요일 = 주말 전체(A~D·posture·레짐 결합·미장 해석) 첫 실장중 관측 + F-P probe·FHPUP02140000·F-5.
─────────────────────────────────────────
현재: **[2026-07-19 — ★미장 브리핑 배선+운영 페이지+봇 재기동: A~D·posture 전부 프로덕션 관통 (커밋 adf507a·11703/0)]**
**미장 브리핑(owner "미장 소식 안 들어옴" 해소)**: `us_market_brief.py`(Finnhub **첫 소비처** — KST 일 캐시·같은 날 fetch 0·키부재/전량실패 = 구 캐시 유지) → runner export 데몬 refresh → surface "us_market" 섹션 → 대시보드 "전일 미국장" 카드. **프로덕션 실확인**: FINNHUB 키 trade.env 존재 → 재기동 즉시 실데이터 적재(SPY -0.99%·DIA -0.77%·QQQ -1.50% + 실뉴스 헤드라인). SurfaceReader offline 미러 drift 가드가 누락 적발 → 등재.
**운영/개발 페이지(/dev·owner "PID·실시간 터미널 로그")**: `dev_reader.py`(.run PID 생사 = os.kill+ps 모듈 토큰 stale-PID 방어[restart_bot 미러]·로그 테일 = 화이트리스트·역방향 seek·시크릿 표시층 마스킹) + 터미널 스타일 페이지(데몬 테이블·로그 뷰어 자동새로고침 2s·자동스크롤·WARN/ERROR 색상). read-only·프로세스 제어 0(start/stop = 스크립트 소관 안전 경계).
**봇 재기동(--force)**: trade_runner PID 98609·discord_bot 98591 가동 — **A~D 슬라이스+posture+미장 브리핑 전부 프로덕션 반영**. 러너 건강(auth_ok·시나리오 46·observe_pass)·주말 sector lookup fail-soft 정상. /dev 실렌더·콘솔 0 스크린샷 검증.
**다음**: 월요일 개장 = sector_bias·chase 강등·velocity catalyst·posture 브리핑·사고과정 trace 첫 실장중 관측 + F-P probe·FHPUP02140000·F-5 집행 재정의 · manage 레짐 trend x vol 결합(owner 판단 대기).
─────────────────────────────────────────
현재: **[2026-07-19 — ★다층 국면(posture) 브리핑: "강세" 오독 근본 차단 + 시나리오 행동지침 (커밋 46a1ff4·tree clean·11697/0)]**
**owner 지적**: trend "bull" 단독 노출 = 급락장(-25%)에서 "강세 추격" 오독 + 미장 소식 미표시. 조사 = ①미장 = Finnhub 클라이언트만 있고 소비처 0(배선 대기·별도 슬라이스 제안) ②코스피 = 장기 앵커 기준 bull(MA200 +22%·vote 3/5 경계)이나 실데이터 고점比 -24.8%·20일 -19.8%·RV20 98분위 패닉 = 트레이더의 "강세" 아님. **manage/conviction 레짐 축이 추세만 소비(vol 미포함) = panic 국면에도 bull +room** 갭 발견(owner 판단 대기).
**구현**: `compute_market_posture`(장기 trend x 단기[20일·고점比60·MA20/50] 분기표 9셀·문헌 앵커) → BoardContext 계약(from_dict 왕복) → builder → export "short" 블록 → 오늘의 판 "국면" 행+데스크 서사("장기추세 생존·단기 급락 → 추격 금지·지지 분할매수 대기") + 시나리오 "행동" 컬럼(entry_strategy 결정론 번역 — "돌파 ₩X 확인 대기(급락 국면 = 발화 확인 필수)"/"지지 ₩X 분할매수 대기·2차 ₩Y"/"보유 관리 중"). 날조 0 = 봇 산출 라벨·좌표의 번역만.
**검증**: 실코스피 캐시 = trend bull + posture correction_in_uptrend(owner 직관 그대로)·분기표 6+builder 2+export 1 테스트·11697/0·ruff clean·브라우저 DOM 실구동(서사·행동 렌더 확인·콘솔 0). 실표시 = 다음 스캔부터(구 스냅샷 = 정직 폴백).
**잔여(귀속)**: ①미장 브리핑 배선(Finnhub+FHKST03030100 — owner 지시 시 슬라이스) ②manage 레짐 축 trend x vol 결합 승격(위험 감소 방향·owner 판단) ③posture 임계 = 문헌 prior → shadow 관측.
─────────────────────────────────────────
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

> done: AB-0001, AB-0008, AB-0009

## 다음 시드
- 고정 우선순위(LOOP ④): owner-pinned > safety/실거래 > failing checks > blocker > impact backlog.
- 현 우선순위: `flow_V2/BACKLOG.md`(국장 열린 항목 — B2·B3집행·C1c·C1-3축 + 평일 실관측) + **`us_flow/` 미장 구축**(U0 probe → 뼈대). 구 flow/ 로드맵 §12 = 2026-07-12 삭제(git 이력·R1~R3 잔여는 BACKLOG 로 승계된 항목만 유효).
- 각 작업 = 자료조사→구현계획→구현→검수(자체 스택 단독·`self-reviewed, no cross-model`·⛔Codex)→보완→재검수. prior-first: 이론값으로 채워 shadow 가동·조정([[feedback-kill-measure-first-20260702]]). 실자본만 shadow 성과 후.

## 승인됨 (owner 2026-07-12) — **전부 구현 완료 확인(2026-07-19 전면 감사 O-13)**
- ✅ C1b intent 게이트 = `demote_immediate_for_conviction`(watcher) 양 루프 소비 · ✅ validate_state 경로 현행화(구경로 잔존 0) · ✅ C3 Allocator = `allocator_cap_for_entry` 프로덕션 4곳 실호출 · ✅ C4 3-leg(leg3 rearm 포함·잔여 = 라이브 점화 게이트뿐). 상세 = flow_V2/PLAN §6-2 감사 판정표·AB-0008/0009 종결 재동기화.

## 승인 대기
- (없음 — 2026-07-12 4건 전부 owner 승인)
<!-- AIBRAIN-CURSOR:END -->

---

## 2. Phase 로드맵

> **뼈대 통합 = 완주(박제 `PHASES.md`)**. 현 진행 = 알파 확장([`flow_V2/BACKLOG.md`](flow_V2/BACKLOG.md)) + 미장 구축([`us_flow/`](us_flow/plan.md)). 실자본은 shadow 성과 후.
> 과거 아키텍처 빌드 Phase 0–6(common→discord→trader→paper→dashboard→OSM→prod)=완료/이관 → `docs/phases_archive.md`.

---

## 3. 모듈 현황

> 전체 모듈 카탈로그 = [`docs/module_map.md`](docs/module_map.md) (ON-DEMAND — 모듈 작업 시 Read). 55KB 코드맵을 매 세션 always-load 비용에서 분리(WS1-6 3계층). 코드 구조 = `aibrain/PROFILE.yaml` source_roots.
> 신규 모듈 추가는 세션종료 의무(§5) → `docs/module_map.md`.

---

## 4. 완료 선언 조건

```bash
.venv/bin/pytest tests/ -q          # 전체 PASS 필수
.venv/bin/ruff check trade/ us_trade/ surface/ dashboard/ tests/ scripts/ # 오류 0 필수 (= make lint)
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
