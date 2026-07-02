# STOCKBOT V3 — Phase 진행도 (한눈에)

> 이 파일 = **뼈대 통합 트랙 진행도**(한눈에). 뼈대 SSOT = [`flow/00_OVERVIEW.md`](flow/00_OVERVIEW.md).
> 진행 커서(이번 턴·baseline) = `aibrain/state/STATUS.md`. 완료 근거·과거 트랙 = [`docs/phases_archive.md`](docs/phases_archive.md).
> 마지막 업데이트: 2026-07-02 (AI-OS 전면감사 중 동기화 — 10·11·12 완료 반영·Codex 문구 제거). 표 = STATUS.md가 명시 assert한 완료만 반영.

## 🎯 목표 (단 하나)

**이론적으로 최고 수익률을 내는 한국주식 자동매매 시스템.**
방법 = 안전·관찰-선행 절차주의 폐기 → **뼈대를 이론-완벽하게 설계·통합 → 갈아엎기 → 봇 돌리며 세부 수치만 사후 튜닝**.
(직전 measure-first 게이트·SHADOW 선행·order-path 후순위·attended 점화 절차주의 폐기. 상세 = `flow/00_OVERVIEW.md §0`.)

## 📍 SSOT 인덱스 — 어디를 보나

- **뼈대 마스터플랜(SSOT)** = `flow/00_OVERVIEW.md` (뼈대 지도·진단·통합 순서·워크플로우·골든 불변식)
- **stage별 자료조사** = `flow/NN_stage/research/` · **구현계획** = `flow/NN_stage/plan/`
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

**현 트랙(대표님 2026-06-30 결정)**: **국장 알파-살 붙이기** — A graded conviction 진입+사이징 딥리서치부터(memory `project-kr-alpha-flesh-track-20260630`). 뼈대 12단계 봇-off 재배치는 소진(잔여=attended/봇게이트). shadow 가동 = 살 완성 후 확인 단계.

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
