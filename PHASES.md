# STOCKBOT V3 — Phase 진행도 (한눈에)

> 이 파일 = **전체 진행도 한눈에**(트랙 상태·카운트·다음 1액션). 상세 작업계약은 [`docs/phases_detail.md`](docs/phases_detail.md).
> 완료 기록·근거 = [`docs/phases_archive.md`](docs/phases_archive.md). 진행 커서(이번 턴·baseline) = `aibrain/state/STATUS.md`.
> 카운트 `완료/부분/대기` = `[x]`/`[~]`/`[ ]` 마커 수. **상태 ✅=완료·🔄=진행·⬜=대기, [~](부분=게이트 대기)는 완료에 합산 안 함**(진척 과대표시 차단).
> 마지막 업데이트: 2026-06-14 (PHASES 3분할 — 진행도/상세/완료, 대표님 지시)

## 📍 SSOT 인덱스 — 어디를 보나
- **전체 진행도(여기)** = `PHASES.md` (트랙별 상태·카운트·다음 1액션)
- **상세 작업계약** = `docs/phases_detail.md` (P별 목표/작업/게이트/검증 — `P3 진행해` 시 읽는 파일)
- **완료 기록·근거** = `docs/phases_archive.md` (완료 단일 SSOT)
- **진행 커서·baseline** = `aibrain/state/STATUS.md` (sync_claude_cursor.py가 CLAUDE §1 미러)
- **리팩토링 진행** = `docs/refactor_plan.md` (god-file 분할·폴더 재배치·외부폴더·aibrain intake 슬라이스)
- **🦴 통합 뼈대 설계(신규 2026-06-19, 매매시스템 SSOT)** = [`docs/trading_system_skeleton.md`](docs/trading_system_skeleton.md) (4-job 시간대·Candidate/Trade lifecycle·Allocator·측정승격·모듈통합 U0-U7/T1-T9, §9 구현 슬라이스 Phase 0-3). 근거 = [`docs/design_research_findings.md`](docs/design_research_findings.md)(외부 딥리서치)·[`docs/module_coupling_map.md`](docs/module_coupling_map.md)(결합 실측). 대표님 4결정(NXT read-only·DAY/SWING·4-job·Allocator)·Codex CX-1~6 반영. **다음 1액션 = Phase 0**(U0 inventory guard·S-B1 runtime_candidate_state reducer·S-E1/2 측정승격 방화벽, 저위험·동작불변).

## 🗺️ 발전 로드맵 STAGE 0–5 (대표님 확정 2026-06-10, "국장 완성 → 미장 통합 → 세계최고")

| Stage | 목표 | 상태 |
|---|---|---|
| **0** | 결함 청산 | ✅ **완료(2026-06-10)** — 상세 archive |
| **1** | 국장 라이브 검증 (양성경로·L3) | 🔜 = **P4** (선행: P2 과부하 방지) |
| **2** | 측정→가중 첫 사이클 (랭킹이 처음으로 측정된 알파 기반) | ⏳ = **P7** |
| **3** | 국장 prod 전환 (소액 실계좌·working-order inquiry) | ⏳ = **P9** |
| **4** | 미장 통합 ("이식" 아닌 "파라미터화") | ⏳ (US 아키타입 13건 archive 보존) |
| **5** | 세계최고 (교차시장 포트폴리오·24h·자가보정) | ⏳ |

> ⚠️ 섀도우 트레이딩(paper 양성경로)은 Stage 1의 **시작점**. 섀도우 성과→소액 실계좌가 Stage 2→3 경계(게이트=시점 아닌 성과).

## 🚀 실행 페이즈 진행도 P1–P9 (2026-06-12 재편)
| P | 이름 | 상태 | 완료/부분/대기 | 게이트/선결 | STAGE |
|---|---|---|---|---|---|
| **P1** | 운영 생존성: CRITICAL 알림·헬스·PnL | 🔄 | 6/1/0 | 없음 — **최우선** | 1 지원 |
| **P2** | KIS 과부하 방지 (rate-limit) | ✅ | 6/0/0 | 없음 (위험 활성) | 1 선행 |
| **P3** | 하드코딩 청산·env 배선 | ✅ | 5/0/0 | 없음 | 0 잔여 |
| **P4** | 라이브 점화 + 주문 회수 L3 | 🔄 | 2/1/5 | attended·장중 probe 2종 | **1** |
| **P5** | 레짐 3-state + 하락장 우량주(VALUE_PULLBACK) | 🔄 | 2/0/4 | 일부 즉시 / 활성화=측정 | 1~2 |
| **P5-Z** | 지지/저항 선→구간(zone) | 🔄 | 5/0/1 | 측정 | 1 |
| **P6** | 계획 분할진입 EntryPlan (1·2·3차) | 🔄 | 0/1/2 | **P4의 L3 선결** | 2~3 |
| **P7** | 측정→가중 첫 사이클 | ⬜ | 0/0/5 | 데이터 누적(시간) | **2** |
| **P8** | 표면·전략 확장 (LLM·테마·NXT·Discord) | 🔄 | 2/4/1 | 항목별 상이 | 2~4 |
| **P9** | 실계좌 연결 조회 only | ⬜ | 0/0/9 | P4 + 2주 안정 | **3** |

> 각 P의 목표/작업/게이트/검증 상세 = [`docs/phases_detail.md`](docs/phases_detail.md) 해당 §P. `[~]`/`[ ]` 항목이 실작업.

## ▶ 지금 actionable (비게이트)
- **아키텍처 리팩토링**(대표님 /loop, 진행 중) = `docs/refactor_plan.md` 슬라이스(god-file 분할·외부 interface 폴더·aibrain intake·PHASES 3분할[본 작업]).
- **P1**(운영 생존성 잔여 1 부분) / **P5·P5-Z**(레짐·zone, 활성화=측정 게이트) = 상세는 detail.
- 게이트 항목(P4 점화·P6 L3선결·P7 데이터누적·P9 안정)은 해제 전 대기.

## 진입 규칙
- 상세 항목 추가·완료는 `docs/phases_detail.md`에서. 완료(`[x]`)는 → `docs/phases_archive.md` verbatim 이관(완료 SSOT).
- 진행도 표는 detail의 마커 수에서 갱신(손집계). 진행 커서는 STATUS.md(sync 자동) — 분담: PHASES=구조적 트랙 상태, STATUS=이번 턴/baseline.
