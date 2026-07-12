# STOCKBOT V3 — Phase 진행도 (한눈에)

> 이 파일 = **뼈대 통합 트랙 진행도**(한눈에·캠페인 완주 후 박제). 현행 SSOT = [`flow_V2/`](flow_V2/README.md)(엔진 사전)·[`flow_V2/BACKLOG.md`](flow_V2/BACKLOG.md)(열린 항목). 구 `flow/` 설계 일지는 2026-07-12 삭제(git 이력 보존).
> 진행 커서(이번 턴·baseline) = `aibrain/state/STATUS.md`. 완료 근거·과거 트랙 = [`docs/phases_archive.md`](docs/phases_archive.md).
> 마지막 업데이트: 2026-07-03 (전략 아키텍처 재정립 R-트랙 신설 — 구조설계 확정). 표 = STATUS.md가 명시 assert한 완료만 반영.

## 🎯 목표 (단 하나)

**이론적으로 최고 수익률을 내는 한국주식 자동매매 시스템.**
방법 = 안전·관찰-선행 절차주의 폐기 → **뼈대를 이론-완벽하게 설계·통합 → 갈아엎기 → 봇 돌리며 세부 수치만 사후 튜닝**.
(직전 measure-first 게이트·SHADOW 선행·order-path 후순위·attended 점화 절차주의 폐기. 상세 = 구 `flow/system_flow_map.md §0`·git 이력.)

## 📍 SSOT 인덱스 — 어디를 보나

- **시스템 현행 사전(SSOT)** = `flow_V2/` 계층 README 11종 + `flow_V2/BACKLOG.md` (구 `flow/system_flow_map.md`·stage plan 은 2026-07-12 삭제·git 이력)
- **진행 커서·baseline** = `aibrain/state/STATUS.md` (sync_claude_cursor.py가 CLAUDE §1 미러)
- **완료 근거·과거 P1–P9 트랙** = `docs/phases_archive.md` (보존) · 상세 작업계약 = `docs/phases_detail.md`
- **사실 근거 감사** = `docs/trading_flow_audit.md`(19단계)·`docs/module_coupling_map.md`(T1–T9)

## 🦴 뼈대 통합 진행도 (flow 12단계)

> 각 stage 워크플로우 = 자료조사 → 구현계획 → 갈아엎기 → 검수(자체 스택 단독 — deep-review+narrow-verifier·⛔Codex 영구중단 2026-06-28) → 보완 → 재검수.
> 상태: ⬜대기 · 🔄진행(봇-off ✅·attended 잔여) · ✅완료(봇-off 소진).
> ⚠️ 진척은 **engine/ 12단계 재배치 트랙**(2026-06-21~)으로 진행됨 — 봇-off 재배치+pure substrate는 대거 완료, **live 배선은 전부 attended(봇 가동 게이트)**. 라이브 커서 = STATUS.md.

| stage | engine/ 패키지 | 봇-off(재배치+substrate) | attended 잔여(봇 게이트) | 진행 |
|---|---|---|---|---|
| **01** discovery | discovery | ✅ gates·classify·providers·orchestration | — | ✅ |
| **02** signals | signals | ✅ 8 하위폴더 + lookahead 보완 I | — | ✅ |
| **03** market_context | market_context | ✅ 단일레이어 4축(breadth·trend·vol·kr_flow)·8/8 | — | ✅ |
| **04** ranking_scenario | ranking | ✅ 재배치+`_build_ranked`분해+swing 스코어링 S0~S3b-7 | accumulation flow·S4 forward IC | ✅ |
| **05** boundary | boundary | ✅ candidate_writer(+§5b-C fix) | manifest/PIT 헤더 후속 | ✅ |
| **06** activation | activation | ✅ candidate_loader·activation·watch | — | ✅ |
| **07** risk_allocation | risk | ✅ 재배치(risk·sizing·capital)+Allocator pure | ⬜ would_allocate SHADOW 배선(AB-0008) | 🔄 |
| **08** entry_execution | entry | ✅ 재배치+order_tick 4-phase 분해+order_loop engine 이관(12) | tranche 배선(multi-sleeve Phase 3)·KIS stack 승격(deferred) | ✅ |
| **09** position_management | position | ✅ 재배치+time-stop·breakeven governor pure | live governor 배선(알파-살 B)·연속재평가 | 🔄 |
| **10** exit_attribution | exit_attribution | ✅ 스키마①~④+sink/builder/emit 배선+D0 faithful-shadow(S1~S4)+D2 비용+D4 retention+D7 페어링 | D1 계층 taxonomy(optional)·prior 가중 배선(prior-first) | ✅ |
| **11** measurement | measurement | ✅ 재배치(reject_tracker·cohort)+D3-flat cohort runner(launchd EOD)+factor_snapshot 배선 | prior 조정 루프 배선(prior-first) | ✅ |
| **12** time_orchestration | orchestration | ✅ registry+scan_profile·출력폴더 3종·runtime 12파일·orchestrator·boot(v3_trader/{runtime,loop} 소멸) | KIS read-only stack 승격(discord 라이브피드 묶음 deferred) | ✅ |

**현 트랙(대표님 2026-07-03 확정)**: **전략 아키텍처 재정립 R0~R5**(아래 절) — 알파-살(S01~S08 전략 채우기)은 이 구조 위에서 재개. 뼈대 12단계 봇-off 재배치는 소진(잔여=attended/봇게이트).

## 🧭 전략 아키텍처 재정립 (R-트랙, 2026-07-03 구조설계 확정)

> **문제**: "전략"이 반쪽 선언(StrategySpec overlay)인 채 트리거 기하·확인·무효화는 playbook 분산 테이블 3개에, 측정 축(setup_archetype)과 정책 축(strategy_id)은 서로 다른 키에 — 발주와의 소유관계 미정의.
> **결정**: 전략을 없애지도, 발주를 전략에 넣지도 않는다. **L1 전략(선언+순수 결정함수 — 무엇을·언제·얼마나) / L2 포트폴리오(전략-불문 하드블록 — 해도 되나) / L3 실행(단일 발주 경로 — 어떻게)** 3계층. 전략은 주문을 모르고, 실행은 전략을 모르고, 리스크 한도는 전략 위에 있고, 정체성 키는 strategy_id 하나, 같은 기하 계산은 한 곳.
> **상세 작업계약 = `docs/phases_detail.md` §R** (진단 7건 file:line·기각 사유·페이즈별 게이트/검증).

| 페이즈 | 내용 | 진행 |
|---|---|---|
| R0 | 문서 정지작업 — flow/13 계약 갱신·S00/S0D capability 재분류·stale supersede·빈 폴더(05b/11/12) 처리 | ✅ 2026-07-03 |
| R1 | 정체성 통일 — strategy_id 저널 1급화·cohort 축·live도 None 진입 거부(shadow 미러) | ✅ 2026-07-03 |
| R2 | 선언 완결 — playbook 분산 테이블 3개(_PLAYBOOK_SPEC·by_playbook·_SCENARIO_GEOMETRY)를 StrategySpec 파생 단일 소스로 흡수(byte-identical 이식) | ✅ 2026-07-03 |
| R3 | TradePlan 단일화 — build_trade_plan 순수함수(사다리·구조스톱·목표·동적수정), 스캐너 scenario_* 이중 계산 해소, D3 사다리 이 계약 위에서 | ✅ 2026-07-03 (잔여 R3-f1→R4) |
| R4 | 실행 얇게 — order_loop 인라인 전략 분기 제거→L1 위임 + shadow 충실도 비대칭 5건 정합 | ✅ 2026-07-03 |
| R5 | flow 폴더 재편 마감 — 01~12 stage 계약 / 13 전략 계층 / 크로스컷 지위 명시 | ✅ 2026-07-03 |

## 🧹 지침/문서 정리 (뼈대 트랙 부속)

- ✅ 검수 규율 3 SSOT(`_SHARED_DOCTRINE`·`internal_review`·`workflow`) — 검수 강화 / 점화 게이트 제거.
- ✅ `STATUS.md` + `CLAUDE §1` — 뼈대 통합 트랙으로.
- ✅ `~/aibrain` 스킬 차용(2026-06-26) — thinking-models·brainstorming(V3-적응) 설치 + 원칙 B/D/I 흡수 업그레이드 + 에이전트 지침(`_SHARED_DOCTRINE §7`) 배선. 글로벌 스킬 25종.
- ✅ measure-first 흔적 전면 제거(2026-07-02 대표님 지시) — 원칙 G = prior-first 재정의(이론값 채움→shadow 조정)·weights_applied/measured 게이트 필드 삭제·코드/문서 정책 서술 일괄 정리·전략 enabled=true 기본.

## 🪜 뼈대 완성 후 = 살 붙이기 (defer)

뼈대 12단계 통합이 끝난 뒤 진행. 과거 **P1–P9 작업분**(운영생존성·rate-limit·레짐·zone·분할진입·표면확장 등)은
해당 flow stage에 흡수되거나 "살" 단계로 이관 — 상세·완료분은 `docs/phases_detail.md`·`docs/phases_archive.md`에 보존.

## 🗺️ 큰 비전 (Stage 0–5, 대표님 확정)

국장 완성 → 미장 통합("이식" 아닌 파라미터화) → 세계최고(교차시장 포트폴리오·24h·자가보정).
**shadow 가동 = 남은 attended 배선·forward 측정의 게이트**(2026-06-26 owner 결정 — 런처 준비됨, observe_loop 실시세 반사실). **실자본 투입은 shadow forward 성과 검증 후**(별개·후순위).
