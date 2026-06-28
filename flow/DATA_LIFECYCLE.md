# flow/DATA_LIFECYCLE — 생성데이터 라이프사이클 SSOT (생성→저장→환류→정리)

> 신설 2026-06-27 (대표님 "생성데이터들 어떻게 정리·처리할지 구체화" 단계).
> **경계**: 환류(생성→측정→파라미터 학습)의 *마스터플랜·순서*는 `flow/00_OVERVIEW.md §1·§3 item 8`이 SSOT.
> 이 문서는 **데이터 운영 관점** = 무엇이 어디에 어떤 스키마/추적메타로 저장되고, 어떻게 retention/정리되며,
> 집계→환류의 마지막 고리를 봇-off에서 어떻게 구체화할지의 SSOT.
> ⚠️ 단계: 설계 SOP **확정 완료(2026-06-27)** — §5 D0~D7 owner 확정·자료조사·적대검수 통과. 다음 = §7 순서 구현(D0 faithful-shadow 청산경로부터·별도 plan 세션·봇-off).

---

## 0. 현 상태 (2026-06-27)

- 뼈대(engine/ 12단계 이관) = flow/12 stage 완전 종료(`522b8db`). 데이터 *물리 배선*은 대부분 살아있음.
- **핵심 진단(§3): 물리 생성→파일은 ✅, "집계→파라미터 환류"의 마지막 고리가 전부 끊김.** + retention 정책 사실상 0.
- **봇 가동 전 위생감사 완료(2026-06-28·D0 완료 후)**: 봇이 실제 쓰는 데이터(Gen2 `trade_events`)는 **올바른 파티션에·격리되어·gitignore되어** 저장 — 엉뚱한 곳/누수/오배치 0(gitignore가 `state/**`·`logs/**`·`dashboard_cache/`·`.run_mode` 전부 커버·추적=.gitkeep 3개뿐). 정리 항목: ①`shared/events/` 고아 **제거 완료** ②Gen1(TradingLoop·4 event_logs) 라이브 死 + dashboard가 Gen1 읽음 = **D6 잔여 슬라이스**(shadow 가동엔 비차단). measurement_* 미러는 의도된 측정 방화벽(중복 아님).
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

### 트레이더 라이브 — PAPER(order_loop·실주문) vs COUNTERFACTUAL(observe shadow·주문0)
> ⚠️ 두 모드는 **상호배타**(런처 MODE 하나)·파티션 **물리 disjoint**(`shared/{state,logs}/<mode>/`). 같은 파일명이
> 모드별 파티션에 따로 — 교차오염 0(V2 死 방화벽). shadow(2026-06-28 D0 완료)는 counterfactual 파티션에 동형 기록.

| 데이터 | 경로(`<mode>`=paper∨counterfactual) | 포맷 | 생성주체 | 비고 |
|---|---|---|---|---|
| **학습루프** | `shared/logs/<mode>/trade_events.jsonl` | JSONL | paper: sink `order_loop.py:3367` / shadow: `shadow_lifecycle.py:98` | TradeEvent 5종·event_id 멱등. consumer=D3(현 production 0) |
| durable 상태 | `shared/state/paper/runtime_state.json` | JSON(atomic) | `position_store.py:227`(order_loop만) | rehydrate·peak_equity. **shadow=in-memory**(durable 페어링 D7) |
| risk/rvol 로그 | `shared/logs/<mode>/{risk_score,rvol_band}.jsonl` | JSONL | order_loop: RiskScore/RvolBand write·observe: rvol_band READ-only(미write→counterfactual 빈→fallback 임계) | paper만 dynamic_threshold 환류 |
| reconcile/alert | `shared/logs/<mode>/{reconciliation,alerts}.jsonl` | JSONL | order_loop·observe | **durable audit sink**(reader 없음=의도) |
| 운영(ROOT·다중프로세스 공유) | `shared/state/{dashboard.json,heartbeat_*,kill_switch.json,trading_arm.json,kis_token.*🔒,observation_history/{date}.json}` | JSON | 각 모듈 | 파티션 아님(cwd무관 단일·외부체커). dashboard.json=observe만 write |
| 대시보드 캐시 | `shared/dashboard_cache/ticker_names.json` | JSON | `dashboard/ticker_names.py:52` ← `app.py:84` | ticker 한글명 캐시·gitignore 전체·정상 |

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
- ~~`shared/events/` 고아 디렉토리~~ **✅ 제거(2026-06-28 위생감사)**: writer/reader 0 재확인(`/api/events` 라우트는 event_logs를 log_dir에서 읽음·이 디렉토리와 무관) → dir+.gitkeep git rm·gitignore 2라인 정리.
- **체결기록 2세대 공존 (핵심 단절·2026-06-28 감사 확정)**: **Gen1**(옛 `orchestrator.py` `TradingLoop`→`EventLogWriter`→4 로그 `entry_decision/position_action/paper_order/missed_winner_log.jsonl`)는 **라이브 死**(`TradingLoop(` 인스턴스화 production 0건·`test_trading_loop.py`만; order_loop은 orchestrator에서 `LoopParams`만 import). **Gen2**(order_loop/observe→`TradeJournalSink`→`trade_events.jsonl`)가 라이브 writer. **dashboard는 Gen1을 읽음**(`state_reader.py`·`shadow_reader.py`가 4 로그·ROOT `shared/logs`에서 — 라이브는 Gen2·파티션 `shared/logs/<mode>/`에 씀) → 라이브 주문/이벤트/섀도우-성과 패널 **영구 빈 소스**. ⇒ 정리=Gen1 retire + dashboard reader를 Gen2(`trade_events`→`build_closed_trades`)·파티션 log_dir축으로 이주(=D6 잔여 슬라이스). ⚠️**shadow 가동엔 무해**: shadow 데이터(trade_events→counterfactual)는 흐름 정상·격리; 대시보드 관측/watchlist 패널(dashboard.json+observation_history·ROOT)은 작동·주문패널만 빔(shadow는 실주문 0).
- **dashboard.json paper 모드 미생산**: `dashboard.json` writer=observe_loop만(`:1427`·ROOT). order_loop(paper)은 미생산 → paper 모드 대시보드 스냅샷 미갱신(owner: order_loop dashboard producer 배선 vs paper 대시보드 비활성 명시).
- `trade_events.jsonl` consumer = production 0(`build_closed_trades`/`build_cohort_stats` 테스트만) = 학습루프 마지막 고리(D3 cohort runner).
- `reconciliation_log`·`alerts.jsonl` = reader 없는 **durable audit sink(의도)** — 고아 아님(카탈로그 명문화).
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

## 5. 결정 항목 (풀 SOP 확정 2026-06-27 — 자료조사+적대검수 통과)

> 항목들은 **서로 얽혀 있음**(archetype=cohort 키·비용=realized_r·retention=보존기간·페어링=swing cohort 선결) → 통합 설계.
> SOP: 자료조사 2건(KR 비용 1차출처·archetype 입도 표본통계) + 적대 검토 1건(pre-mortem·실코드 file:line 대조) →
> CRITICAL 1·MAJOR 3·MEDIUM 4 반영. ⚠️**Codex 쿼터 소진 → 모델-독립 교차 0**(맥락-독립 self-review만; order-path
> 미묘결함 잔여위험 명시·구현 시 Codex 가용하면 가산). 맹신 금지 = 모든 채택 finding 메인이 실코드 직접 재확인함.

### D0 (신규·선결·owner 확정 2026-06-27) — faithful-shadow 청산 라이프사이클
**적대검수 CRITICAL 적출**: `TradeJournalSink`는 `order_loop.py:3367` 단 한 곳에서만 생성(=paper 전용). `observe_loop`
(=런처 기본 `MODE=shadow`)에는 trade journal sink **부재**(검증: grep — dashboard/finding/alert sink뿐). ⇒ **shadow는
trade_events·청산을 생성하지 않음** → D1/D2/D3를 sink에 배선해도 shadow에선 cohort 데이터 0. paper(order_loop)는 가짜
호가창 체결이라 대표님 거부.
**owner 결정 = faithful-shadow 청산경로 구축**: `observe_loop`에 반사실 관리·청산 라이프사이클 + `TradeJournalSink` 배선
→ 가짜 호가창 없이 실시세에서 would_trigger~would_manage~would_exit 전체를 반사실 기록 → cohort 데이터 생성. ATTENDED_PROGRAM
step4(governor SHADOW) 영역. **D1~D3의 선결**(이게 없으면 D1~D3은 죽은 배선). 상세 설계 plan = 별도 세션(flow/10 또는
ATTENDED_PROGRAM 연계). 반사실 fill 가격 = 트리거 시점 **실관측 가격**(시뮬 broker 아님).

### D1 setup_archetype taxonomy — primary_playbook 저장·계층 shrinkage
- **저장(최고 입도) = `setup_archetype` ← `candidate.allowed_playbooks[0]`**(9-value primary_playbook). 진입 시점 watcher가
  이미 앎(`watcher.py:166`). EntrySnapshot.setup_archetype 필드 이미 존재(`trade_journal.py:214`).
- **가중 키 = 계층적 shrinkage `global → style(DAY/SWING/EVENT) → playbook(9)`**. ⚠️**적대검수 MAJOR 반영**: rollup 부모를
  watcher의 3-archetype(BREAKOUT/RECLAIM/PULLBACK = `_PLAYBOOK_SPEC` watcher.py:37-46, **9→3 total map 검증완료**)으로
  쓰지 **않는다** — 그건 *트리거 역학*이라 SWING_BREAKOUT과 INTRADAY_ORB(무관 엣지·다른 보유기간)를 한 풀로 끌어당겨
  alpha 오염. style 부모(playbook 이름 prefix INTRADAY_/SWING_/EVENT_)가 정직. `build_cohort_stats`는 현재 flat 1단
  shrinkage만(`trade_journal_cohort.py:127`) → **계층 shrinkage = 신규 구현**(D3에서).
- **sleeve 차원 = Phase 3(봇-게이트) 후 추가**: 포지션 레벨 `sleeve_id`는 multi-sleeve Phase 3(order-path) 산물·현재 부재.
  목표 키는 `(sleeve × style × playbook)`이나 봇-off 현 단계는 `style × playbook`까지. sleeve 합류는 Phase 3.
- **plumbing = primary_playbook을 candidate→진입결정→sink로 관통**. ⚠️**적대검수 MAJOR 반영**: `EntryDecision`은
  candidate/playbook 미보유(`entry_decision_schema.py` — action/qty/price/risk만)이고 `decide()` 시그니처에도 candidate
  없음(`entry_decider.py:78`). order-path 계약 변경 회피 위해 **sidecar/position 메타 side-channel**로 운반(sink는 이미
  `sidecar.decision`만 읽음 `trade_journal_sink.py:196`). faithful-shadow(D0)는 observe 반사실이 candidate를 직접 보유 →
  sink가 candidate.allowed_playbooks[0]을 native stamp. **trade-inert**(paper_broker는 decision.entry_price/limit만 읽음 →
  새 메타 무시·byte-identity 보존 검증).

### D2 KR 비용모델 — 요율 확정·realized_net 배선 (slippage 이중계상 차단) ✅ 완료(2026-06-29)
> ✅ **shadow 경로 구현 완료**: `ShadowBook._build_closed_outcome` 가 `compute_pnl_attribution` 에 비용 전달 →
> realized_net/realized_r 산출(이전 None). commission=`commission_rate_pct/100 * (entry_notional+exit_notional)`
> (양측)·증권거래세=`tax_rate_pct/100 * exit_notional`(매도)·surtax=0.0(농특세는 0.20%에 번들·이중계상 금지·
> all-cost-non-None 게이트 충족). **slippage 미차감**(DD-3 관측가 체결=slippage 가격 미반영·paper 이중계상 차단;
> size-aware slippage 는 봇-가동 후 실체결 로그로·원칙 G = 정직 잔여). cost_model 주입가능(default DEFAULT_KR_COST=
> 검증된 2026 요율)·observe 무변경(default). 신규 테스트 3(net/R 정확값·win net<gross·0요율 주입 net==gross) +
> 기존 stop_hit 테스트 net=None→D2값 갱신·pytest **4504→4507**·회귀 0·ruff clean. 자체검수(self-reviewed, no
> cross-model·Codex 중단). ⚠️**잔여**: ①paper 경로(order_loop sink)는 `PaperFill.commission_krw/tax_krw` 이미
> 보유→ExitFillRow 운반+parity 배선 = paper 가동 시(deferred·미가동). ②대시보드 net 노출(reader net_available=
> False·`_closed_row` net_pnl_krw=None 하드코딩)=별도 대시보드 슬라이스(데이터는 이제 trade_events 에 존재).
- **수수료 `commission_rate_pct=0.015%`/side 유지**(KIS BanKIS 온라인 실측 0.0140527%/side와 정합·미세 보수적·유관기관
  floor 0.0036%/side는 KIS 수수료에 이미 번들 → 별도 가산 금지=이중계상).
- **증권거래세 `tax_rate_pct=0.20%`(매도) 유지** — 2026-01-01 시행 정확(KOSPI 0.05%+농특세0.15%, KOSDAQ 0.20%; 양시장
  총 0.20%). 코드 주석 이미 검증완료 표기.
- **slippage `5bps` flat = 소/중형주 낙관적**(EXTURE 틱: 5,000–20,000원 1틱=10원≈10bps이라 5bps=반틱). ⚠️**적대검수
  MEDIUM 반영**: 공유 기본값 `DEFAULT_KR_COST.slippage_bps`를 올리면 **paper fill 가격(주문동작)+verdict 동시 변경**
  (`paper_broker.py:72`가 이 기본값 사용) → 측정 목적이면 **공유 기본값 옮기지 말고 측정 경로에 별도 cost model 주입**.
  방향 = size/유동성-aware(`slippage.py`) 우선·flat은 fallback(소형주 캘리브레이션은 봇-가동 후 실체결 로그로·원칙 G).
- **realized_net 배선 = commission+tax **만** 차감**. ⚠️**적대검수 MEDIUM 확정**: `realized_net = gross − commission − stt −
  surtax`(`trade_attribution.py:202`), **slippage 미차감**(mode-b 로깅 전용). paper_broker가 slippage를 fill_price에 이미
  주입(`paper_broker.py:179,193`) → realized_gross가 이미 slippage-net. **slippage.py 출력을 realized_net에서 재차감 금지**
  (paper 이중계상). slippage 별도 모델은 **shadow 반사실 체결**(실체결 없어 가격에 미반영)에서만 적용. 배선 지점 =
  `trade_journal_sink.py:349` compute_pnl_attribution에 commission/tax 전달(현재 미전달→realized_net None). 가능하면
  `PaperFill.commission_krw/tax_krw`(`paper_broker.py:101-102`)를 ExitFillRow에 실어 읽고 parity assert(env override 드리프트
  차단), 불가 시 cost_model 재계산.

### D3 cohort 집계 runner — D3-flat ✅ 완료(2026-06-29)
> ✅ **D3-flat 구현 완료**(owner 결정: 계층 shrinkage 없이 기존 flat 1단 shrinkage 먼저·실데이터 누적 후 계층화).
> 신규 `engine/exit_attribution/cohort_report.py`: `read_trade_events`(jsonl→TradeEvent[]·read_jsonl 재사용·파일손상
> raise·record 구조위반 honest-skip+count) + `build_cohort_report`(순수·결정론·build_closed_trades+build_cohort_stats
> 합성·D5 메타 각인·summary funnel total/closed/open/eligible/malformed·`weights_applied=False`+note). 신규 launchd
> 래퍼 `scripts/run_eod_cohort.py`(--mode 기본 counterfactual=섀도우·trade_events 부재 no-op exit0·출력=파티션 정합
> `<log_root>/<mode>/cohort_report_<date>.json`·봇-off read-only). launchd plist `com.stockbot.v3.trader.cohort.plist`
> (평일 03:00 KST) = **주인님 승인 대기**(scripts/launchd 보호경로·스크래치패드 보존). 신규 테스트 15·pytest
> **4507→4522**·회귀 0·ruff clean·import smoke·자체검수(self-reviewed, no cross-model·Codex 중단·order_loop 무접촉
> trade-inert). SSOT=flow/10/plan/04_cohort_runner.md. ⚠️**잔여**: 계층 shrinkage(global→style→playbook)=D1 taxonomy
> 선결+표본 누적 후 신규 구현·weight-flip=forward 유의성(셋업당 n≥100)·봇-게이트·paper 경로 동형=paper 가동 시.
- `trade_events.jsonl → build_closed_trades → build_cohort_stats(현 flat shrinkage) → 리포트`. (계층 shrinkage 신규는
  D1 선결·표본 후.)
- 스케줄 = launchd `StartCalendarInterval` EOD ~03:00 KST(장마감 15:30 후·프리스캔 08:30 전 오프타임·D4 retention 배치와
  동일 슬롯). 출력 = RunMode 파티션 정합(`<root>/<mode>/`).
- **weight-flip 자체는 봇-게이트**(원칙 G): forward 유의성(셋업당 n≥100·practitioner 100-trade rule) 전엔 가중 반영 금지.
  runner는 **측정·리포트까지가 봇-off 범위**, 가중 활성은 데이터 누적 후.

### D4 retention/라이프사이클 — 데이터 클래스별 티어 (봇 가동 전 필수)
단일 글로벌 TTL 금지 → 클래스별 티어. ⚠️**적대검수 MEDIUM**: 날짜파티션 파일명은 **trade 수명(cross-day span) 인지** 필요
(swing ENTRY day-1·CLOSE day-3이 다른 파티션 → builder가 파티션 span read·event_id dedup 보존; D7과 결합).
> **D4-S1+S2 ✅ (2026-06-29·`trade_events`만 1차)**: reader span-glob(`trade_event_partition_paths`+`read_trade_events_span`)
> + writer 날짜파티션(`trade_events_filename`·None=legacy byte-identical). order_loop=order_tick 매 틱 trading_date bind
> (now_fn 추가 read 0)·ShadowBook=consider_entry/manage 매 패스 회전(observe 24/7 데몬 overnight). 소비처 전환:
> run_eod_cohort·dashboard ShadowPerfReader. 검수=v3-safety-reviewer(order-path·5 claim confirmed·byte-additive·
> self-reviewed no cross-model). pytest 4549·plan=`flow/10/plan/05`.
> **D4-S3 retention 배치 ✅ (2026-06-29)**: 순수 planner `engine/exit_attribution/retention.py` + 래퍼 `scripts/run_retention.py`
> (**dry-run 기본**·`--apply` 시만 변경). trade_events 90d後 gzip 압축만(가역)·**삭제 금지 코드-집행**(delete_after_days=None
> →DELETE 0+assert)·**활성 가드 2중**(파일명 date 또는 mtime date >= today→SKIP)·legacy 미접촉·.done 멱등. .gz=아카이브
> (raw-only reader 미포함). gitignore `*.gz`+`.retention/`. 28테스트·pytest 4552. launchd plist=**주인님 승인 대기**
> (`com.stockbot.v3.trader.retention`·평일 03:30 KST=cohort 後).
> **D4 후속(나머지 로그 클래스 + reject) ✅ (2026-06-29·owner "4개 전부 + reject gzip")**: 공통 `log_partition.py` 헬퍼
> 1소스화. risk_score/rvol_band=DynamicThresholdTracker 날짜파티션 write+span read(rolling-window threshold 불변)·
> compress30/delete90. alerts/reconciliation=record-ts 자기-라우팅(append_dated_jsonl·cross-midnight·per-tick bind
> 불요)·alerts c7/d30·reconciliation c30/no-delete. reject_records=RetentionPolicy.separator("_") 일반화 + REJECT_POLICY
> (c90/d180·이미 KR_<date> 파티션). **reject parquet 롤업 ✅(graceful-optional)**: `reject_rollup.py`(누적+dedup·
> 180d raw drop 後 이력 보존) + run_retention `--parquet-rollup`(pyarrow_available 선체크→미설치 graceful skip·gzip
> 그대로·owner gzip dep-free 존중·활성화=`pip install pyarrow`). 34테스트·pytest 4582. **⇒ D4 retention 완전 완료**
> (S1~S3 + 후속 5 클래스 + reject parquet). 남은=계층 shrinkage(D1 taxonomy·optional).

| 데이터 | 클래스 | raw 보존 | 집계후 raw 삭제 | 메커니즘 |
|---|---|---|---|---|
| `trade_events.jsonl`(체결/매매) | 감사-필수 | **무한**(볼륨 극소)·90d後 압축 | **금지**(raw 영구·cohort는 가산만) | 일별 파티션 → 90d後 zstd |
| `reconciliation.jsonl` | 운영감사 | 1–2년 | 아니오 | 일별 → 30–90d後 압축 |
| `alerts.jsonl` | 디버그/텔레메트리 | 14–30일 | 아니오 | 일별 → cutoff後 삭제 |
| `risk_score`·`rvol_band.jsonl` | 텔레메트리 | 30–90일 | 선택(일요약 롤업後 raw drop) | 일별 → 요약 |
| `reject_records.jsonl`(측정) | 리서치/측정 | 90–180일 | **예**(기존 edge/cohort 스택으로 롤업) | 일별 → parquet 롤업 → 180d後 drop |
| thesis(현행) | 측정 | 30d prune ✓ | — | 유지 |

- **메커니즘**: 앱-레벨 날짜파티션 파일명(`trade_events-YYYY-MM-DD.jsonl`) 우선(copytruncate race 원천 제거·전날=즉시
  immutable). 압축=닫힌 파티션만(active 미접촉)·zstd. 스케줄=launchd 03:00 KST 멱등 배치(날짜별 `.done` 마커·restart_bot.sh
  catch-up 철학 정합)·3단계(전날 압축→측정 집계→cutoff raw 삭제).
- 규제 앵커: 자본시장법 주문기록 10년은 *인가 금융투자업자* 대상 → 개인 봇 비적용·벤치마크 규범. 체결기록 무한보존(압축)이
  싸게 규제정신 충족.

### D5 추적메타 표준
모든 artifact에 `run_id·git_sha·asof_session·created_at` 일관 각인(V2 추적불가 방지). 누락 jsonl 보강. ⚠️안전: EntrySnapshot.
feature_snapshot에 메타 추가는 look-ahead fail-loud 가드(`trade_journal.py:184-230` exit_/realized_/mfe prefix) 비저촉. sink
`policy_version`(git_sha) 현재 None(`:304`) → 봇-off 배선.

### D6 구조 정리
- ✅ **`shared/events/` 고아 제거 완료(2026-06-28)** — dir+.gitkeep git rm·gitignore 2라인 정리(writer/reader 0 재확인).
- ✅ **Gen1 retire 완료(2026-06-29·대표님 /goal "전체 retire")**: ①옛 `TradingLoop`(orchestrator.py 129-652·라이브 死=production 인스턴스화 0 검증)+`TickReport`+frozensets 제거 → orchestrator.py=`LoopParams`만(라이브 order_loop import·stable path 보존). ②`EventLogWriter`(event_logs.py) 제거 → MissedWinner 계약+4 log-name 상수 보존(shadow_reader/state_reader 가 상수 참조). ③dashboard 죽은 라우트 `/api/orders`·`/api/events`+`DashboardReader.orders()/events()`+`_EVENT_SOURCES`+`_tail`+`DEFAULT_EVENT_LIMIT` 제거(프론트 미소비 검증·state()만 잔존). ④죽은 테스트 정리: `test_trading_loop.py` 삭제·`test_event_logs.py`=MissedWinner 계약만·`test_dashboard_routes.py`=orders/events 테스트 제거. risk/models.py 스테일 주석(TradingLoop→capital_accounting) 정정. **검수**: 삭제 전 production 인스턴스화 0·프론트 소비 0 grep 검증(맹신금지)·full suite 4524 passed(−25=삭제된 dead-code 테스트)·ruff clean·import smoke·self-reviewed no cross-model. **대시보드 섀도우 데이터 표시는 이미 Gen2(`ShadowPerfReader`·D4 span-glob)로 작동**. ⚠️**잔여**: ②의 dashboard log_dir 축을 파티션(`<mode>/`)으로 옮기는 건 ShadowPerfReader 가 이미 `<log_dir>/<mode>` 파티션 인지(D4)라 충족; `dashboard.json` paper-모드 미생산은 observe(counterfactual)만 write=설계대로(shadow 기본)·owner 결정 불요.
- measurement reject 이중누적 dedup 강제(`scan_runner.py:388` scan_id 사후의존→사전 강제).

### D7 cross-restart/swing durable 페어링 — **swing cohort 선결**(D3 앞으로 이동) ✅ 완료(2026-06-29)
> ✅ **shadow 경로 구현 완료**: `ShadowBook`(observe/counterfactual·현 가동 경로)에 in-memory book 영속+boot 복원
> 추가 — `_persist()`(진입·관리 후 atomic write `<log_dir>/shadow_book.json`·fail-soft)·`_restore()`(boot 복원·
> 손상→빈 book fail-soft). 복원 포지션은 **이전 run 의 trade_id 보존** → 새 run 청산 시 TRADE_CLOSED 가 그 trade_id
> 로 emit → `build_closed_trades` 가 ENTRY(run A)↔CLOSE(run B) 페어링 → **CLOSED·cohort 편입**(swing/재시작 orphan
> 차단). full Position(high_water/stop/qty/state) 보존(trail/breakeven 충실). observe_loop **무변경**(ShadowBook 자체완결).
> gitignore `shared/logs/**/*.json` 추가(런타임 book 미추적). 신규 테스트 7(cross-restart E2E·high_water 보존·corrupt
> fail-soft·persist 실패 fail-soft·full-exit 제거·재진입 dedup)·pytest **4497→4504**·회귀 0·ruff clean. 자체검수
> (self-reviewed, no cross-model·Codex 중단). ⚠️**잔여**: paper sink(`trade_journal_sink.py` order_loop)는 동형
> 페어링 갭 존재하나 **paper 미가동 경로**(owner shadow 기본·가짜체결 거부)→deferred(가동 시 position_store rehydrate
> 와 묶어 배선). state enum(TP1_LOCKED/RUNNER) 복원은 StrEnum round-trip(저위험·미전용테스트).
⚠️**적대검수 MAJOR 반영**: sink 페어링 in-memory(`trade_journal_sink.py:80`). 재시작/overnight 진입의 청산은 trade_id
없어 orphan skip → TRADE_CLOSED 미생성 → status=OPEN → `alpha_eligible`은 CLOSED 요구(`trade_journal.py:341`) → **모든
swing trade 영구 OPEN·cohort 제외**. multi-sleeve(day+swing) 측정 전제와 모순 → **D7은 마무리 청소가 아니라 swing 측정의
선결**. 최소판 = sink symbol→trade_id 맵을 파티션에 영속+boot 복원(또는 builder가 file에서 직접 재구성·ENTRY_SNAPSHOT은
이미 진입 즉시 durable).

---

## 6. 자료조사 결과 (2026-06-27 확정)
- **KR 비용(1차출처)**: 수수료 0.015%/side 유지(KIS BanKIS 0.0140527 정합)·증권거래세 0.20% 2026 정확·slippage 5bps flat은
  소/중형주 낙관적(틱≥10bps) → size-aware 우선. 유관기관 floor는 KIS 수수료에 번들(이중계상 주의).
- **retention 표준**: 단일 TTL 금지·클래스별 티어(hot→warm→cold)·체결기록은 무한+압축·앱레벨 날짜파티션>logrotate·launchd
  오프타임 일배치. (Loki/Vector/Influx 수렴·자본시장법 벤치마크.)
- **archetype 입도(표본통계)**: net-R SE≈stdev/√n(n=25 ±0.59R·100 ±0.29R) → 버킷 3→9는 증거도달 3배 느림·셋업당 n<30
  의사결정 금지·100+ 신뢰(practitioner 100-trade rule). 저장은 전 차원·가중은 shrunk 부모 fallback. shrinkage는 정보를
  만들지 못함(입도 보수성이 1차 방어). 단계적: 부모 풀링 → 지속 증거 시에만 자식 분할.
- 출처: edgeflo 100-trade rule·Stan/brms partial-pooling·자본시장법§60·EXTURE 틱표·KIS 공식 수수료 스케줄.

## 7. 구현 순서 (설계 확정·한 슬라이스/세션 — D0→D7→D1→D2→D3→D4/D6)
1. **D0 faithful-shadow 청산 라이프사이클**(선결·별도 plan 세션 — observe_loop 반사실 관리·청산+sink). 이게 없으면 이하 전부 죽은 배선.
2. ~~**D7 durable 페어링**(swing cohort 구조적 선결 — sink 페어링 맵 영속+boot 복원)~~ ✅ 완료(shadow 경로·2026-06-29).
3. **D1 setup_archetype 관통**(candidate→sidecar/observe native stamp·계층 키 저장).
4. ~~**D2 KR 비용모델 배선**(realized_net=commission+tax only·slippage 이중계상 차단)~~ ✅ 완료(shadow 경로·2026-06-29).
5. ~~**D3 cohort runner**(계층 shrinkage 신규+launchd EOD·측정/리포트까지 봇-off·weight-flip은 봇-게이트)~~ ✅ **D3-flat 완료**(2026-06-29·flat shrinkage·계층은 표본 후). launchd plist=주인님 승인 대기.
6. **D4 retention + D6 구조 정리**(운영 안전·날짜파티션 cross-day span 인지).
7. (봇 가동 shadow → forward 데이터 → S4 forward IC → 차등 가중: 봇-가동 게이트·원칙 G).

> ⚠️ 적대검수 미반영 잔여: **모델-독립 교차 0**(Codex 쿼터 소진). D0/D1 order-path 인접 슬라이스 구현 시 Codex/gemini 가용하면 적대검수 가산 필수(internal_review.md 최상 강도).

---

## 8. 출처
- 현황 조사 2건(2026-06-27·general-purpose 병렬·실코드 검증): 인벤토리 + 환류 단절점. 핵심 단절 4건 메인 직접 재검(setup_archetype·cohort runner·cost_model·events 고아).
- 풀 SOP(2026-06-27): 자료조사 2건(KR 비용·archetype 입도) + 적대 검토 1건(pre-mortem·CRITICAL 1·MAJOR 3·MEDIUM 4·실코드 file:line) → D0~D7 확정. Codex 쿼터 소진=모델-독립 교차 미확보(정직 표기).
- 환류 마스터플랜 = `flow/00_OVERVIEW.md §1·§3`. multi-sleeve 데이터 = `flow/MULTI_SLEEVE_BOOK.md`. day/swing = `flow/04_ranking_scenario/plan/day_swing_scoring.md`.
