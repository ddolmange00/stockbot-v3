# flow/DATA_LIFECYCLE — 생성데이터 라이프사이클 SSOT (생성→저장→환류→정리)

> 신설 2026-06-27 (대표님 "생성데이터들 어떻게 정리·처리할지 구체화" 단계).
> **경계**: 환류(생성→측정→파라미터 학습)의 *마스터플랜·순서*는 `flow/00_OVERVIEW.md §1·§3 item 8`이 SSOT.
> 이 문서는 **데이터 운영 관점** = 무엇이 어디에 어떤 스키마/추적메타로 저장되고, 어떻게 retention/정리되며,
> 집계→환류의 마지막 고리를 봇-off에서 어떻게 구체화할지의 SSOT.
> ⚠️ 현 단계 = **설계/구체화** (구현 아님). §5 결정 항목 owner 확정 후 §7 순서로 봇-off 구현.

---

## 0. 현 상태 (2026-06-27)

- 뼈대(engine/ 12단계 이관) = flow/12 stage 완전 종료(`522b8db`). 데이터 *물리 배선*은 대부분 살아있음.
- **핵심 진단(§3): 물리 생성→파일은 ✅, "집계→파라미터 환류"의 마지막 고리가 전부 끊김.** + retention 정책 사실상 0.
- 봇 가동 금지(뼈대+살 완성 전). 봇은 연결 테스트용. 따라서 이 단계 = 봇-off에서 가능한 데이터 처리/정리 구체화.

---

## 1. 데이터 루트 = `shared/` + 2개 분리 방화벽 (실코드 검증 완료)

| 방화벽 | 위치 | 규칙 |
|---|---|---|
| **① RunMode 파티션** | `engine/orchestration/runtime/run_mode.py` | paper vs counterfactual을 물리 디스크 서브트리 `<root>/<mode>/`로 격리. `.run_mode` sentinel + fail-closed boot guard (V2 "단일원장+플래그" 오염 사고 대응). 현 라이브=PAPER 단일(`live_boot.py:169`). |
| **② measurement 스캔 분리** | `v3_discord/scan_runner.py:333,376-406` | 측정-전용 소형주 스캔 → `shared/measurement_*` (env 라우팅). production `shared/candidates`로 누수 시 **ValueError fail-closed**. |

> **파티션 예외(의도)**: 다중프로세스 공유 데이터(`dashboard.json`·`heartbeat_*`·`kis_token.*`·`kill_switch.json`·`observation_history/`)는 파티션이 아닌 shared ROOT. 단일-writer(`runtime_state.json`·이벤트 로그)만 파티션 안.

---

## 2. 생성 카탈로그 (실코드 검증·file:line)

### 스캐너-측 production (v3_discord)
| 데이터 | 경로 | 포맷 | 생성주체 | 추적메타 | retention |
|---|---|---|---|---|---|
| 후보 | `shared/candidates/{MKT}_{mode}_{date}.json` | JSON(덮어씀) | `engine/boundary/candidate_writer.py:149` | ✅ Provenance(run_id·git_sha·host·regime) `:113` + created_at·expires_at | ❌ NEVER_TOUCH |
| reject 측정 | `shared/reject_records/{MKT}_{date}.jsonl` | JSONL(append) | `scan_runner.py:143` | ✅ scan_id·git_sha·selection_policy | ❌ |
| thesis | `shared/watchlist_thesis/thesis_by_symbol.json` | JSON(upsert) | `engine/ranking/thesis_store.py:241` | run_id/record | ✅ thesis_tracker 30일 prune |
| verdict 측정 | `shared/verdict_reports/KR_*.json` | JSON | `verdict_runner.py:573`·`tag_verdict.py:413` | ✅ git_sha | ⚙️ housekeeping gzip(`--regenerable`) |

### 트레이더 라이브(PAPER)
| 데이터 | 경로 | 포맷 | 생성주체 | 비고 |
|---|---|---|---|---|
| **학습루프** | `shared/logs/paper/trade_events.jsonl` | JSONL | `journal_writer.py:42` ← sink `order_loop.py:3367` | TradeEvent 5종(ENTRY_SNAPSHOT/FILL/STOP_MOVED/EXIT_SIGNAL/TRADE_CLOSED)·event_id 멱등 |
| durable 상태 | `shared/state/paper/runtime_state.json` | JSON(atomic) | `position_store.py:227` | version=3·rehydrate·peak_equity·daily_realized |
| risk/rvol 로그 | `shared/logs/paper/{risk_score,rvol_band}.jsonl` | JSONL | RiskScoreTracker·RvolBand | → dynamic_threshold 재계산(살아있는 환류) |
| reconcile/alert | `shared/logs/paper/{reconciliation,alerts}.jsonl` | JSONL | order_loop·observe_loop | 감사/dashboard |
| 운영 | `shared/state/{dashboard.json,heartbeat_*,kill_switch.json,kis_token.*🔒,observation_history/{date}.json}` | JSON | 각 모듈 | 다중프로세스 공유(ROOT) |

---

## 3. 진단 (실코드 검증 완료 — 맹신 금지 대조됨)

### 3-1. 집계→환류 마지막 고리 단절 (수익 학습 병목)
```
trade_events.jsonl ✅ → build_closed_trades ✅ → build_cohort_stats ❌(production 소비자 0) → 04 환류 ❌
                                                  └ 입력자격 0: setup_archetype=None + realized_r(net)=None
```
- **setup_archetype 항상 None** — `trade_journal_sink.py:301`(loop 레벨 미plumb).
- **realized_net/R None** — `trade_journal_sink.py:347`(비용 미보유). `engine/shared/quant/cost_model.py`·`slippage.py` **존재하나 order-path/sink 미배선**.
- **cohort runner 부재** — `build_cohort_stats` 호출처 전부 테스트(production 0).
- ⇒ 세 단절 모두 봇-off·결정론(이론 비용)으로 해소 가능. (단 04 weight-flip 자체는 forward 유의성=봇-가동 게이트.)

### 3-2. retention 정책 사실상 0 (봇 장기가동 최대 위험)
- 자동 prune = thesis 30일 **하나뿐**. 모든 JSONL(trade_events·reconciliation·alerts·risk_score·rvol_band·reject)=**무한 증식**.
- `scripts/aibrain/housekeeping.py` = 수동·gzip(삭제 아님)·**미스케줄**·JSONL 미접촉("rotation은 소비처 분석 후 별도" `:145`). 어떤 launchd/cron에도 미배선.

### 3-3. 구조 부채 (정리 대상)
- `shared/events/` **고아 디렉토리**(writer 0·구 설계 잔재).
- **dashboard producer↔consumer 불일치**: 라이브 order_loop은 `trade_events.jsonl` 쓰는데, dashboard `state_reader.py:37,62`는 옛 `paper_order_log/entry_decision_log/position_action_log/missed_winner_log.jsonl`(TradingLoop 전용·라이브 entrypoint 아님)을 읽음 → paper-fill 패널 빈 소스.
- measurement reject jsonl 같은 날 재실행 시 이중누적(`scan_runner.py:388` 실측 사고·dedup은 사후 scan_id 의존).

---

## 4. 봇-off 가능 vs 봇-가동 게이트
| 봇-off 구체화 가능(지금) | 봇-가동 게이트(forward 데이터·원칙 G) |
|---|---|
| setup_archetype 관통 | forward IC 측정(S4 runner) |
| KR 결정론적 비용모델 배선 | family / day·swing **차등 가중** 활성 |
| cohort 집계 runner | (측정 유의성 통과 후에만 weight-flip) |
| retention/라이프사이클 정책 | |
| 구조 정리(고아·불일치) | |

---

## 5. 구체화할 결정 항목 (owner 확정 필요 — 다음 세션 풀 SOP)

> 이 항목들은 **서로 얽혀 있음**(archetype=cohort 키∧sleeve 차원·비용=realized_r·retention=측정데이터 보존기간) → 통합 설계로 한 번에.

- **D1 setup_archetype taxonomy**: 어떻게 정의/도출? (candidate_type/playbook 도출 vs scenario 별도 정의). cohort 집계 키이자 multi-sleeve 차원과 정합 필요. **1차 병목·선결.**
- **D2 KR 비용모델**: 거래세(STT)·수수료·슬리피지 결정론 요율. `cost_model.py`/`slippage.py` 실측 요율 확정 + ClosedOutcome→realized_net/R 배선 지점. (자료조사: KRX/KIS 요율.)
- **D3 cohort 집계 runner**: trade_events.jsonl→build_closed_trades→build_cohort_stats→리포트. 스케줄(launchd EOD?)·트리거·출력 경로·RunMode 파티션 정합.
- **D4 retention/라이프사이클 정책**: JSONL 로테이션(보존기간·날짜 디렉토리·집계후 압축/삭제)·측정데이터 보존기간·housekeeping 스케줄링. **봇 가동 전 필수.**
- **D5 추적메타 표준**: 모든 artifact에 run_id·git_sha·asof_session·created_at 일관 각인(V2 추적불가 방지). 현 누락분(일부 jsonl) 보강.
- **D6 구조 정리**: shared/events 고아 제거·dashboard producer-consumer 정합(trade_events 소스로 통일 or 배선)·measurement 이중누적 dedup 강제.
- **D7 cross-restart/swing durable 페어링**: in-memory 페어링→durable bridge(swing=overnight 필수·multi-sleeve Phase 3 결합).

---

## 6. 자료조사 범위 (다음 세션 — 무기고 동원)
- KR 거래비용 실측 요율(거래세·증권거래세·수수료 체계·슬리피지 모델) — GPT Pro 심층조사.
- 시계열 이벤트 데이터 retention/aggregation 표준(jsonl 로테이션·집계·cold storage) — 산업 사례.
- cohort/archetype taxonomy 사례(셋업별 expectancy 분류) — qlib/실코드 + 퀀트 문헌.

## 7. 구현 순서 (설계 확정 후 — 봇-off, 한 슬라이스/세션)
1. D1 setup_archetype 관통 (cohort 1차 차단 해소)
2. D2 KR 비용모델 배선 (realized_r 활성·cohort 2차 차단 해소)
3. D3 cohort 집계 runner (round-trip 데이터로 검증)
4. D4 retention 정책 + D6 구조 정리 (운영 안전)
5. (봇 가동 shadow → forward 데이터 축적 → S4 forward IC → 차등 가중: 봇-가동 게이트)

---

## 8. 출처
- 현황 조사 2건(2026-06-27·general-purpose 병렬·실코드 검증): 인벤토리 + 환류 단절점. 핵심 단절 4건 메인 직접 재검(setup_archetype·cohort runner·cost_model·events 고아).
- 환류 마스터플랜 = `flow/00_OVERVIEW.md §1·§3`. multi-sleeve 데이터 = `flow/MULTI_SLEEVE_BOOK.md`. day/swing = `flow/04_ranking_scenario/plan/day_swing_scoring.md`.
