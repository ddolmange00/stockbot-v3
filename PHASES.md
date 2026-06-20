# STOCKBOT V3 — Phase 진행도 (한눈에)

> 이 파일 = **뼈대 통합 트랙 진행도**(한눈에). 뼈대 SSOT = [`flow/00_OVERVIEW.md`](flow/00_OVERVIEW.md).
> 진행 커서(이번 턴·baseline) = `aibrain/state/STATUS.md`. 완료 근거·과거 트랙 = [`docs/phases_archive.md`](docs/phases_archive.md).
> 마지막 업데이트: 2026-06-20 (대표님 /goal — 뼈대 통합 트랙 전환).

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

> 각 stage 워크플로우 = 자료조사 → 구현계획 → 갈아엎기 → 검수(Codex+자체 둘 다) → 보완 → 재검수.
> 상태: ⬜대기 · 🔄진행 · ✅완료.

| stage | 단계(19) | 현 코드 상태 | 통합 작업 | 진행 |
|---|---|---|---|---|
| **01** discovery | universe·gate·scout·classify | CLEAN | NXT venue 축(자료조사) | ⬜ |
| **02** signals | route·specialist 40+·enrich | CLEAN | EngineSpec TF/lookback/hold_horizon 메타 | ⬜ |
| **03** market_context | regime·breadth·sector·매물대·상한가 | **MISSING (5곳 분산 + 테마 dangling)** | **단일 레이어 추출** | 🔄 자료조사 |
| **04** ranking_scenario | aggregate·rank·scenario·thesis | rank TANGLED | `_build_ranked` 분해·scenario enum | ⬜ |
| **05** boundary_write_manifest | 9 WRITE·manifest·carry-seed | WRITE CLEAN / manifest PARTIAL | manifest/PIT 헤더 | ⬜ |
| **06** activation_watch | load·activation·watch·inval | 모듈 CLEAN / 위치 TANGLED | reloader 이관·세션인지·retest 4상태 | ⬜ |
| **07** risk_allocation | risk·sizing·Allocator·capital | per-order CLEAN / **Allocator MISSING** | **Allocator 신설**·ord_psbl_cash | ⬜ |
| **08** entry_execution | decide·submit·OSM·reaper·tranche | PARTIAL | **order_tick 분해**·L3 reaper | ⬜ |
| **09** position_management | manage·stop·TP·time-stop | core CLEAN / live TANGLED | time-stop·post-entry 청산·MFE/MAE | ⬜ |
| **10** exit_attribution | exit·trade_journal·attribution | **ATTR MISSING** | **수익학습 루프 연결** | ⬜ |
| **11** measurement_promotion | verdict·cohort·승격 | verdict 배선 / cohort runner 미배선 | cohort production runner | ⬜ |
| **12** time_orchestration | 4-job·manifest·carry/delta | carry MISSING | carry-seed·PRE_OPEN delta·멱등 | ⬜ |

**통합 순서** (마스터플랜 §3): `03 → 04 → 10(sink/스키마) → 08 → 09 → 10(완성) → 07·12 → 참조정리`.
**첫 타깃 = `03_market_context`** (시장맥락 단일 레이어 추출, vote byte-identity 핀).

## 🧹 지침/문서 정리 (뼈대 트랙 부속)

- ✅ 검수 규율 3 SSOT(`_SHARED_DOCTRINE`·`internal_review`·`workflow`) — 검수 강화 / 점화 게이트 제거.
- ✅ `STATUS.md` + `CLAUDE §1` — 뼈대 통합 트랙으로.
- 🔄 `CLAUDE §0/§2` 측정게이트 멘트 · `principles.md` 원칙 G(measure-first) 재해석 → 정리 후 Codex 일괄검수.

## 🪜 뼈대 완성 후 = 살 붙이기 (defer)

뼈대 12단계 통합이 끝난 뒤 진행. 과거 **P1–P9 작업분**(운영생존성·rate-limit·레짐·zone·분할진입·표면확장 등)은
해당 flow stage에 흡수되거나 "살" 단계로 이관 — 상세·완료분은 `docs/phases_detail.md`·`docs/phases_archive.md`에 보존.

## 🗺️ 큰 비전 (Stage 0–5, 대표님 확정)

국장 완성 → 미장 통합("이식" 아닌 파라미터화) → 세계최고(교차시장 포트폴리오·24h·자가보정).
**봇 가동·실자본 투입은 뼈대 완성 후** (지금은 이론 설계 단계, 데이터수집 무의미).
