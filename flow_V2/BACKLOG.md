# flow_V2 — 열린 백로그 (포인터)

> **2026-07-14 통합:** 열린 작업의 **순서·게이트·완료정의 SSOT = [`PLAN.md`](PLAN.md).**  
> 흐름·시나리오 완전성 = [`FLOW_MAP.md`](FLOW_MAP.md).  
> **시스템 점검 기준표(8+안전)** = [`SYSTEM_CHECKLIST.md`](SYSTEM_CHECKLIST.md).  
> 이 파일은 구 알파루프 잔여를 PLAN §7에 흡수한 뒤 **빠른 링크만** 유지한다.  
> 완료된 슬라이스 이력 = 계층 README + git log.

## 진행 상태 (2026-07-15 loop 세션8 반영)

| ID | 내용 | 상태 |
|---|---|---|
| **S1** | 시나리오/실행 스탑 구조 정합 (G1·G7) + F2② 표시 파리티 | ✅ (`a8230a3`·safety No-S0) |
| **E2** | `do_not_chase_above` watcher 소비 (G8) | ✅ (기존 `8f0f788`) |
| **S4** | 시나리오 skip 사유 관측 | ✅ (기존) |
| **S5** | 라벨/기하 분열 해소 | ✅ (기존) |
| **M-harness** | real-path vs enter-at-open expectancy comparator | ✅ 도구 (`174e698`) — lift +0.37R=**universe-bad 반증**(단 confound 지배·quant 정직화). 표본 유의성=평일 |
| **C1c** | RETEST 2-phase (돌파 관측→리테스트 래치) | ✅ **매매 루프 기본 ON**(1a·1b-i·1b-ii observe+order 파리티·opt-out only). 잔여=표본 관측(C1c-2) → [design_C1 §C1c](entry/design_C1.md) |
| **P-RS** | 보유 중 재시나리오(재진입 0) 이중축 | ✅ P-RS-1~3: 당일/일봉 축 · ORB/분봉 · **패턴→strategy 재매핑** · **pre-entry 큐 재작성/ABORT**. SSOT [`manage/plan_rescenario_pattern.md`](manage/plan_rescenario_pattern.md) |
| **ST** | 스캔전략→ScenarioTemplate(1·2·3/SL/TP 차등) | ✅ ST1~6 코드 배선 완료 · 설계 [`strategy/plan_scenario_templates.md`](strategy/plan_scenario_templates.md) · **다음=커밋·평일 shadow 관측** |
| **EB** | 시나리오 우선 진입: 무효화·EntryBand·WAIT/FORCE·stop-width 하드 제거 | ✅ EB-0…7 완료 · WAIT **기본 ON**(별도 env 없음) · 설계 [`strategy/plan_entry_band_invalidation.md`](strategy/plan_entry_band_invalidation.md) |
| **S3·E1** | premarket_low(평일 게이트)·YES/NO 표(entry_decider 분기표 consolidated=soft) | 게이트/soft |

## 평일 게이트 잔여 (PLAN §7)

| # | 항목 | Phase |
|---|---|---|
| B2 | LIMIT_UP·DAY_SCALP 장중 완성 | A |
| B3-집행 | 종가배팅 집행 배선 | E |
| C1c-2 | RETEST 발화 표본·edge 관측(배선 완료) | 평일 가동 |

> (C1-3축 = S5 로 해소·2026-07-14. C1c 진행은 위 진행표.)

## 관리·점화 (선결 조건 있음)

| 항목 | 조건 | 상세 |
|---|---|---|
| I6 / M3–M4 manage 동적 | 🟡 **P-DYN-1·M-U6/7·#6·#16/17·#20+caller ✅** · 잔여 #8/점화 | [manage/plan.md](manage/plan.md) · PLAN §5 |
| 라이브 점화 | safety + Grok 실소환 | PLAN §6 |

## 최적화 감사 O-트랙 (2026-07-19) — ✅ **즉시 실행분 완주**

전면 감사 findings O-1~O-13 중 **O-1~O-9·O-13 + KR-EC = 전부 ✅**(같은 날 /loop 완주 — 커밋 해시
포함 판정 = [PLAN §6-2](PLAN.md) 표·최종 `9a04772`·11721/0·봇 반영). 잔여 = 게이트 항목만:
O-10(내주 월 EOD)·O-11(평일)·O-12(owner)·O-7 3단계(저우선)·O-6 legacy 키(owner env 확인).
**월요일 할 일 = [PLAN §6-3 체크리스트](PLAN.md)가 SSOT.** 여기 중복 서술 금지.

## 잔여 위험

전수 목록·해소 메커니즘 = **[PLAN.md §7-2](PLAN.md)**. 여기 중복 서술 금지(드리프트 방지).
