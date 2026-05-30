# STOCKBOT V3 — Claude 컨텍스트 가이드

> SSOT: 이 파일 (포인터) + `.claude/rules/*.md` (원칙 상세) + `memory/` (결정 이력)
> 마지막 업데이트: 2026-05-29

---

## ⛔ 세션 시작 시 추정 브리핑 금지

현재 상태는 아래 "현재 단계" 표에 있다. 코드·git 분석으로 추정 브리핑 금지.
지시 전까지 대기.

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

---

## 1. 현재 단계

| 항목 | 내용 |
|---|---|
| **✅ 정본/브랜치** | **정본 = `main`** (= `claude/festive-hodgkin-8c1754`, 동일 커밋). 0→5D 전체 + candidate provenance 포함. 워크트리 파편화 **해소 완료(2026-05-29)**: festive 라인을 정본으로 채택해 main에 ff. `preserve/main-phase2-uncommitted-20260529`(b33ea4d)=옛 main 미커밋 Phase2 참고 보존(폐기 금지). `confident-blackwell`/`confident-bohr` 코드네임 브랜치는 superseded(작업 불필요). 상세 → memory `project-worktree-fragmentation` |
| **Phase** | Phase 5 진행중. 5A-1✅→5A-2✅→5B✅→5C-1✅→5C-2✅→**5D-1✅ 완료**(KIS 읽기 전용 기반, 주문 제출 0건: run_mode 오염 방화벽[paper/counterfactual disjoint 파티션·sentinel fail-closed boot guard·mode-stamped run_id] + kis_config[paper-only fail-closed, repr 비밀차단] + kis_auth[token cache/refresh, 비밀 미누출] + kis_client[rt_cd 정규화·rate-limit/token retry·잔고] + kis_feed[DataFeedProtocol, 필드명 라이브 실측]. Risk Reviewer CRITICAL 0/MAJOR 1[fix-now 반영]/MINOR 3 defer). **5D-2a✅**(게이트된 주문 클라이언트: kis_transport[read/order 공유 요청코어 추출] + kis_order_view[순수 status 파생·BrokerOrderView] + kis_order_client[submit/cancel/replace, env==paper AND enable_trading 이중게이트, prod 이중차단, ODNO 부재 fail-closed]. Risk Reviewer CRITICAL 0/MAJOR 2 반영[replace MARKET 거부·submit예외 reconcile 계약]/MINOR 3 defer. 라이브 미배선). 단일 라이브 모드=KIS 모의투자 실주문, PaperBroker는 오프라인 반사실로 재배치(V2 동시 2모드 오염 사망 방지). 모의투자 계좌 리셋 확인. read-path 라이브 실측 확정. **5D-2b 진행중**: b2 추적레이어 완료(run_context provenance·orphan 분류·paper broker-view 추론·entry/exit 게이트, 전부 순수·무주문) + **b3-① 부팅번들✅**(mode-stamped run_id·파티션 secure·무네트워크) + **b3-② read-only observe loop✅**(observe_loop: live_boot 번들→KisReadOnlyClient+KisDataFeed+잔고폴+reconciler+gate 조립. auth 실전 probe fail-fast→balance poll fail-loud→ownership 격리→paper broker-view reconcile_all sweep→snapshot[held+candidate]→entry_gate 관측→**entry dry-run**[라이브 시세서 activation+watcher 무주문 평가: watcher가 실 key-level 크로스에 발화하는지 검증=V2 vwap 필드명류 사고 사전탐지, raw_rvol=0 정직(미생산)→activated False, would_trigger=활성∧발화∧게이트허용이되 주문주장 아님]. **주문 0건=구조적**[주문 클라이언트 미import]. run_observe_loop 드라이버[max_passes·sleep 주입] + main 엔트리포인트[TraderEnvGuard→build_live_runtime→reconciliation_log sink]. b2 순수모듈 end-to-end 검증. ✅**실 KIS 모의계좌 라이브 1회 실행 성공(2026-05-29 국장마감후)**: auth 토큰 실발급·빙그레 1주 실조회·external 격리·가격 스냅샷 라이브 수신·reconcile clean·주문0·비밀 미출력. read-path 라이브 확정[env/trader.paper.env=V2 KIS_MOCK_* paper만, 0600 gitignore]). 빙그레(005180) 1주 보유=manual_probe(현재 external 격리). **b3-③ 설계 완료(2026-05-29 max-강도 10에이전트 워크플로우+적대적 비평+코드검증): as-is 구현 불가 2 CRITICAL** — ①KIS 브로커 상주 스톱 없음(5중 검증)→보호=합성 소프트웨어 스톱 ②완전청산 미가격화→SELL 체결가 출처 정의 필수. 대표님 결정: **합성스톱 수용+supervisor 인프라 먼저**. 상세→memory `project-b3-3-design-blockers`+PHASES 5D-2b-3. **b3-③ S0 인프라 완결✅**: position_store(durable RuntimeStateStore[positions+declared_external, atomic, corrupt→fail-loud≠cold boot] + build_rehydrate_plan[re_adopt/clamp/surplus/drop/quarantine/halt_unattributable, 보유 절대 조용히 무시 안 함]) + supervisor(crash-restart+지수백오프+crash-loop 서킷브레이커[W초내 K회→halt+critical alert, 무한재시작 금지], clean return=의도적 stop 무재시작, KeyboardInterrupt 전파) + kill_switch.read_active(매틱 파일 재독→external flip 관측, corrupt=fail-safe active). launchd plist=order_loop 엔트리포인트 부재로 b3-④ 연기(dangling config 금지, 원칙 D). **b3-③ 주문경로 S1~S4a 완결✅(2026-05-30, 875 passed, 전부 무주문)**: S1 SELL/exit broker-view(잔고감소 추론+체결가 output2/snapshot 소싱→CRITICAL #2 broker-view층 해소) + S2 order_sidecar(qty_at_submit+decision+양방향 ODNO 맵, 영속 S7연기) + S3 is_kr_continuous_session(09:00–15:20 KST 진입게이트, 청산 time-gate 금지) + S4a order_loop 런타임조립+boot-rehydrate-or-HALT(ENABLE_TRADING 구조적 강제·6버킷·미귀속 HALT). **S4b✅(891 passed: order_tick A–I + run_order_loop, 무주문 STUB). S5✅(2026-05-30, 902 passed): 진입 submission 배선** — order_tick H STUB→실경로: `_evaluate_and_submit_entry`(라이브 IndicatorFeed rvol/atr→activation→watcher→sizing→risk→decide, **orchestrator 패턴 동일 재사용·추정0**)→ENTER_NOW/SMALL시 `_submit_market_buy`(OSM register/submit/ack+sidecar register_intent/attach_ack[ODNO 양방향맵]); **MAJOR-2: KisApiError→OSM mark_unknown(BLOCKING)**(still-flat 가정 금지, reconcile이 fate 소유); `_build_position_on_fill`(deferred: reconcile record_fill로 FILLED→`_synthesize_fill` PaperFill 어댑터→build_position[W1 R재계산·W2 stop≥fill reject]→managed in-place); PARTIAL 미구성(full fill만)·**라이브 0주문 구조적**(NullIndicatorFeed→rvol/atr 0→미활성·미사이저블). 대표님 결정: account_equity **주입형**(output2 파싱 indicator 슬라이스 defer)·**PaperFill 합성 어댑터**. **2 실버그 수정(테스트 발견)**: deferred-fill 데드락(체결대기 BUY holding external 오분류)→`bot_owned=managed∪OSM order symbols`·중복주문(PARTIAL 매틱 재주문)→working-order 가드. 🛑**indicator 순서 재배치: KisIndicatorFeed는 S6 뒤로**(진입+청산+보호 완비 후 실주문). **S6✅ 완료(2026-05-30, 926 passed): 청산+합성보호** — order_tick F dry-run→실집행. **deferred-SELL**(`_manage_position` FULL_EXIT→`_submit_market_sell` 시장가 SELL 제출, Position 미변경)+`_apply_exit_fills`(D'': reconcile 잔고감소→완전체결 realize+pop·부분 qty_open 축소·remainder 관리)+**resurrection 가드**(`LoopLedger.built_order_ids`: exit pop 후 stale FILLED BUY 재빌드 차단)+**naked 감지**(봇보유·미관리·미working·non-external→CRITICAL alert dedup+차단, **auto-flatten 없음**)+**MTM**(realized+unrealized→daily_pnl_pct→진입 RiskEngine+일일손실 alert, **킬 auto-trip 없음**). **EXIT 무게이트**(kill/session 무관 합성스톱 자유발화)·**working-SELL 가드**(이중청산)·**MAJOR-2**(submit_sell raise→UNKNOWN BLOCKING, flat/held 가정 금지)·exit_context 체결가=snapshot(None→PRICE_UNAVAILABLE diverge halt=**CRITICAL #2 최종검증**). 대표님 보수적 3결정: PARTIAL 익절→S6b·naked 감지전용·MTM 차단전용. **S6+ 합성스톱 데이터갭 백스톱(창의제안 채택)**: `_stale_protection`이 관리포지션 `ticks`연속 unpriced+마지막가격 스톱근접(danger)시 선제청산(피드死 중 급락 미발화 대응, 보수게이트+enabled 플래그). 라이브 0주문 구조적. →다음=S7(boot-reconcile+main)→S6b(PARTIAL 집행)→S8 Risk Reviewer 필수(전체경로)→KisIndicatorFeed→b3-④. Phase 4 ✅ 마감 |
| **Python** | 3.11.15 (.venv at /Users/ljm/STOCKBOT_V3/.venv — worktree 밖) |
| **테스트** | 926 passed, 0 failed, ruff clean (b3-③ S0 인프라: position_store 14[durable 영속·cold boot vs corrupt fail-loud·rehydrate 6버킷] + supervisor 7[clean return 무재시작·crash 재시작·서킷브레이커 halt·KeyboardInterrupt 전파·지수백오프 cap·window 밖 crash 무트립] + kill_switch read_active 4[external flip 매틱재독·corrupt fail-safe active]) (+candidate provenance 14: test_provenance + writer round-trip). 5D-2b-2: run_context 10 + position_ownership 7. 5D-2b-3: kis_paper_broker_view **31**[S1 SELL exit-view +15: 잔고감소 추론·보유증가 raise·과청산 무클램프·체결가 output2/snapshot 소싱·가격부재 PRICE_UNAVAILABLE diverge·classify 통합] + order_sidecar **25**[S2: BUY/SELL decision 불변식·양방향 ODNO 맵·broker_ids un-ack raise·exit_context→ExitContext·snapshot] + time_utils session **14**[S3: 09:00 inclusive·15:20 exclusive·주말·동시호가 제외·UTC변환·naive raise] + order_loop **62**[S4a 11; S4b 16; **S5 11(test_order_loop_entry)**: NullIndicator 무주문·stub IndicatorFeed→ENTER submit·submit거부 UNKNOWN·중복차단·미사이저블·deferred-fill build·PARTIAL 미구성·W2 reject·synthesize; **S6 18(test_order_loop_exit)**: FULL_EXIT deferred SELL·완전/부분 체결적용(realize+pop/qty축소)·working-SELL 가드·EXIT무게이트(kill+주말)·submit실패 UNKNOWN+MAJOR-2·PRICE_UNAVAILABLE diverge·resurrection 가드·naked+dedup+external제외·TRAIL/HOLD 인플레이스·MTM unrealized/breach/equity0 fallback·PARTIAL 미집행·redaction; **S6+ staleness 백스톱 6**: near-stop blind 발화·far 무청산·single-gap 무청산·disabled alert-only·last_price부재 무청산·reset·working-SELL 가드]. 5D-2b-4: entry_gate 11. **b2 추적레이어 완료.** b3-①: live_boot 6(mode-stamped run_id 생산·파티션 secure·provenance account 해시·non-paper 거부·redacted 비밀없음). b3-②: observe_loop 17(실 빙그레 잔고 fixture로 end-to-end: external 격리·무주문 reconcile clean·held+candidate snapshot·gate allow/external/kill/protective·auth fail-fast·balance fail-loud·주문경로 부재 구조검증·redacted 비밀없음·loop bounded/kill 재독 + **entry dry-run 4**: 라이브 시세서 activation+watcher 무주문 평가[watcher IMMEDIATE 발화·rvol 미생산→activated False·snapshot 부재 skip·redacted 포함]). b3-③ S5: order_loop 진입 submission(`_evaluate_and_submit_entry`+`_submit_market_buy`+`_build_position_on_fill`, 라이브 0건 구조적·테스트 stub feed로 submit 경로 검증) 완료, 다음 S6 청산+합성보호. ✅ **logging.py JsonFormatter 버그 해결**(extra-key 누출=표준 LogRecord 인스턴스 속성 정확 제외[makeLogRecord 도출], non-serializable=json default=str). ⚠️주의 유지: log extra에 'message' 예약키 금지(LogRecord 덮어쓰기 KeyError, logging 자체 제약) |
| **다음 우선순위** | b3-③ 주문경로 슬라이스(PHASES 5D-2b-3 SSOT, **S0+S1+S2+S3+S4a+S4b+S5+S6 완결됨**): (1) **S7** boot-reconcile+main(sidecar 영속, run_order_loop supervise 하위 엔트리포인트) (2) **S6b** PARTIAL_EXIT 익절 집행(TP1/TP2 deferred 부분체결+stop/state 전이+병합 재보호)+게이트된 auto-flatten/킬스위치 auto-trip 검토 → **S8 Risk Reviewer 필수**(전체 주문경로 검수) → **🛑KisIndicatorFeed+account_equity output2 소싱(S6 뒤로 재배치 완료: indicator=무보호 진입 위험)** → **b3-④** 통제 셰이크아웃(소액·짧은윈도우·attended·launchd) |

---

## 2. Phase 로드맵

| Phase | 내용 | 상태 |
|---|---|---|
| 0 | common/contracts · utils · env · tests | ✅ |
| 1 | v3_discord boot guard · scanner funnel · candidate_writer | 🔜 |
| 2 | v3_trader candidate loader · schema 검증 · Telegram 알림 | ⏳ |
| 3 | paper loop (ActivationEngine → EntryDecider → RiskEngine → PaperBroker → PositionManager) | ⏳ |
| 4 | Read-only dashboard | ✅ |
| 5 | OrderStateMachine · ProtectiveOrderManager · Reconciler · KillSwitch · KIS paper broker | ⏳ |
| 6 | 실계좌 조회 only · prod boot guard 검증 | ⏳ |

---

## 3. 모듈 현황

| 파일 | 역할 | 추가일 |
|---|---|---|
| common/contracts/candidate_schema.py | candidate.v1 계약, 금지 필드 차단 | 2026-05-29 |
| common/utils/atomic_json.py | write_json(atomic) / append_jsonl / read_jsonl | 2026-05-29 |
| common/utils/env_loader.py | load_env / Settings / DiscordEnvGuard / TraderEnvGuard | 2026-05-29 |
| common/utils/logging.py | JSON structured logging / get_logger. JsonFormatter: 표준 LogRecord 인스턴스 속성(process/thread/funcName/pathname 등)을 makeLogRecord 도출 집합으로 정확 제외(누출 버그 수정), caller extra만 출력, json default=str(non-serializable 크래시 방지) | 2026-05-29 |
| common/utils/time_utils.py | utc_now / trading_date_str / is_expired | 2026-05-29 |
| v3_discord/main.py | Discord bot 진입점, DiscordEnvGuard, asyncio 부팅 | 2026-05-29 |
| v3_discord/scanner/models.py | 파이프라인 내부 데이터모델 (BarData, ScoutResult 등) | 2026-05-29 |
| v3_discord/scanner/universe_filter.py | KR universe 필터 (시총·거래대금·가격) | 2026-05-29 |
| v3_discord/scanner/data_quality_gate.py | STALE/CORRUPT 감지, DataQuality 반환 | 2026-05-29 |
| v3_discord/scanner/cheap_scout_runner.py | RVOL+레벨근접도 경량 스캔 | 2026-05-29 |
| v3_discord/scanner/candidate_type_classifier.py | INTRADAY/SWING/EVENT 분류 | 2026-05-29 |
| v3_discord/scanner/engine_router.py | candidate_type → 전문 엔진 라우팅 | 2026-05-29 |
| v3_discord/scanner/specialist_runner.py | 전문 엔진 실행기 (Phase 1: liquidity/regime 구현, 나머지 stub) | 2026-05-29 |
| v3_discord/scanner/family_score_aggregator.py | family별 max 점수 집계 (평균 금지), risk 역전 | 2026-05-29 |
| v3_discord/scanner/candidate_ranker.py | context_score 가중합 계산 + 정렬 | 2026-05-29 |
| v3_discord/scanner/candidate_writer.py | CandidateFile → shared/candidates/ atomic write | 2026-05-29 |
| v3_discord/formatters/discord_scan_formatter.py | CandidateFile → Discord embed dict | 2026-05-29 |
| v3_discord/bot/commands/scan.py | /scan 슬래시 커맨드 (ScanCommands Cog) | 2026-05-29 |
| v3_trader/risk/models.py | HardBlockCode(10종) / SoftPenaltyCode(7종) / PortfolioState / RiskContext / RiskResult | 2026-05-29 |
| v3_trader/risk/risk_engine.py | RiskEngine.evaluate() — hard block 체인 + soft penalty 수집, RiskParams | 2026-05-29 |
| v3_trader/risk/kill_switch.py | KillSwitch — 파일 기반 persistent gate, fail-safe active on corrupt state. +`read_active(path)`(5D-2b-3 S0d): 매 호출 파일 재독→external flip 관측(KillSwitch는 생성시 1회 캐시·미재독이라 long-lived 루프가 외부 트립 놓침=b3 비평 MAJOR), 루프가 매틱 호출. fail-safe active 재사용 | 2026-05-29 |
| v3_trader/risk/risk_score_tracker.py | RiskScoreTracker — DynamicThresholdTracker(BELOW)에 위임 (ENTER_NOW vs ENTER_SMALL) | 2026-05-29 |
| v3_trader/adaptive/dynamic_threshold.py | 제네릭 rolling-percentile 트래커 — floor/ceiling clamp, direction-aware meets() | 2026-05-29 |
| v3_trader/activation/rvol_band.py | RVOL 멀티밴드 분류기 (CONFIRMED/SOFT_ZONE/WEAK) + candidate_type 정규화 | 2026-05-29 |
| v3_trader/activation/models.py | ActivationState / ConditionOutcome / ActivationContext / ActivationResult / ActivationCondition Protocol | 2026-05-29 |
| v3_trader/activation/activation_engine.py | ActivationEngine — required 조건 평가 + SOFT_ZONE corroboration + 상태 전환 | 2026-05-29 |
| v3_trader/activation/defaults.py | DEFAULT_CORROBORATION_MAP — candidate_type별 SOFT_ZONE 보강 조건 (V2 근거) | 2026-05-29 |
| v3_trader/activation/conditions.py | 8개 비-RVOL 조건 + ActivationParams(V2 임계값, tier 테이블). NA(신호부재/비유한) vs FAIL 구분. build_default_conditions() | 2026-05-29 |
| v3_trader/position/risk_sizer.py | RiskSizer — tier ATR 초기 SL + 리스크예산 고정 사이징 (SL 넓으면 수량↓). NaN/atr_mult≤0 가드. Risk Reviewer APPLY-WITH-CHANGES 반영 | 2026-05-29 |
| common/contracts/entry_decision_schema.py | entry_decision.v1 계약 — EntryAction 7종 + 액션별 필드 불변식, run_id provenance | 2026-05-29 |
| v3_trader/entry/entry_decider.py | EntryDecider — (Activation+Trigger+Risk+Sizing) → EntryDecision 순수 매퍼, TriggerIntent 4종, ENTER_NOW/SMALL 동적 분기, rr_unchecked 다운사이즈 + stop<entry 가드. Risk Reviewer APPLY-WITH-CHANGES 반영 | 2026-05-29 |
| v3_trader/execution/paper_broker.py | PaperBroker — 결정론적 체결 시뮬(슬리피지 bps + KR 비용: 수수료율 양방향 / 증권거래세 매도 only). fill_entry(BUY)/fill_exit(SELL), LIMIT 무슬리피지, PaperFill provenance. env USD 아티팩트→KR % 모델 정정 | 2026-05-29 |
| v3_trader/execution/order_state_machine.py | OrderStateMachine — 순수 in-memory 주문 생명주기 SM(외부의존0). 13상태(CREATED~FAILED_SAFE_MODE)+14이벤트, legality 테이블 기반. reject(불법 브로커 메시지, ok=False·무raise) vs raise(배선버그: unknown/중복 id·overfill·미인자). terminal 봉인, FILLED=cum==order_qty only, overfill fail-closed raise, VWAP 누산, RESOLVE는 _RESOLVABLE_TARGETS로 제한, UNKNOWN/FAILED_SAFE_MODE=BLOCKING(symbols_blocking_new_orders). per-symbol lock 직렬화, sink는 lock 해제 후 호출. all_orders() 읽기 스냅샷(reconciler용). MAJOR-1: 부분체결-during-pending-cancel/replace는 pending 유지(후속 confirm legal 보존). Risk Reviewer 검증완료 | 2026-05-29 |
| v3_trader/execution/broker_order_view.py | BrokerOrderStatus(LIVE/PARTIALLY_FILLED/FILLED/CANCELLED/REJECTED/EXPIRED/UNKNOWN) + BrokerOrderView(order_id/symbol/side/status/filled_qty/avg_fill_price) — Phase 5C↔5D reconciliation seam. 5D KIS 어댑터가 raw KIS 응답→정규화 생산, reconciler 소비. __post_init__ 가드(filled_qty≥0, FILLED은 qty≥1, price 유한·>0). 외부의존0 | 2026-05-29 |
| v3_trader/execution/order_reconciler.py | Reconciler — broker=최종근거·local OSM=운영캐시. 순수 `classify(local,broker)→ReconcileFinding`(IN_SYNC/CAUGHT_UP/DIVERGED + MismatchCause 13종) + 적용기. broker 합법 선행→catch-up(record_fill/confirm_cancel/reject/expire), 모순→halt. 팬텀가드: Cb>Q(QTY_OVER_ORDER)·Cb<Cl(LOCAL_AHEAD) un-fill 금지. 체결가 None→PRICE_UNAVAILABLE diverge(무날조). legality mirror OSM 일치(drift시 ok=False→fail-closed mark_unknown). **terminal 모순은 OSM 봉인이라 강제 불가→자체 blocked-set**, symbols_blocked()=OSM BLOCKING ∪ reconciler diverged(루프 게이트 필수). cause 분류 finding_sink(reconciliation_log)+OSM detail 영속(V2 추적불가 대응). reconcile_all=전체 sweep+orphan. Risk Reviewer CRITICAL/MAJOR 0 | 2026-05-29 |
| v3_trader/execution/protective_order_manager.py | ProtectiveOrderManager — 보유 롱 재고가 항상 라이브 보호 stop 커버되는지 감시(naked inventory 탐지). 순수 `classify_protection(intent,orders)→ProtectionFinding`(NO_INVENTORY/PROTECTED/PROTECTION_PENDING/PARTIALLY_PROTECTED/UNPROTECTED + cause + remedy NONE/BLOCK/EMERGENCY_EXIT) + 상태형 매니저(blocked-set, finding_sink 전건/alert_sink critical만). 보호주문은 루프 명시 등록 order_id로만 식별(OSM에 stop/TP 구분·stop_price 없음→generic SELL 추정 금지). 커버=SELL RESTING(ACK/PARTIAL잔량/REPLACED/PENDING_REPLACE) `open_qty`만, PENDING_SUBMIT=pending. naked=open−resting−pending>0→EMERGENCY_EXIT(naked주)+critical+block. fail-safe: bad id(미등록/타심볼/BUY) 커버0+표면화 무raise, open_qty<0만 raise. 실행 안 함—remedy만(감지/집행 분리). 루프 게이트=reconciler ∪ this. Risk Reviewer CRITICAL 0/MAJOR 2 defer | 2026-05-29 |
| v3_trader/position/models.py | Position/ManageContext/ManageResult/ManageParams + PositionState(INITIAL_RISK/TP1_LOCKED/RUNNER/EXITED)/PositionAction. finite 가드, raise-only 불변식 검증. DANGER 비영속(per-tick) | 2026-05-29 |
| v3_trader/position/stop_manager.py | raise_only(불변식 단일 위치) / breakeven_stop / trail_stop — 롱 SL 올리기만 | 2026-05-29 |
| v3_trader/position/take_profit_manager.py | tp_target(entry+kR) / scale_out_qty(floor·cap, sub-1 금지) | 2026-05-29 |
| v3_trader/position/position_manager.py | PositionManager — (Position+tick)→ManageResult 순수 decider. 보호SL 우선 → TP1(+1R, BE) → TP2(+2R, trail) → RUNNER trail. 비신뢰 tick HOLD(상태유지). Risk Reviewer APPLY-WITH-CHANGES 반영 | 2026-05-29 |
| v3_trader/candidate_loader/models.py | LoadReport(accepted/rejected/skipped) + RejectReason 7종 / SkipReason 2종. 거부도 surface (Telegram "제외 이유") | 2026-05-29 |
| v3_trader/candidate_loader/loader.py | load_report — shared/candidates/ 단일 스캔, C1~C10 분기. market 필터 = seam ① 소비(타시장 SKIP). 읽기전용·결정론. sample_·만료·stale·corrupt·타날짜 거름 | 2026-05-29 |
| v3_trader/telegram/alerts.py | TelegramNotifier(httpx) + format_load_report. 자격증명 미설정/placeholder→graceful disable, 전송실패 비전파(루프 보호). 토큰 누출 차단: httpx 로거 음소거(URL에 토큰) | 2026-05-29 |
| v3_trader/main.py | 인테이크 부팅 슬라이스: TraderEnvGuard→run_once(load_report→import_log→Telegram). market 필터=seam ① 소비, today=시장-로컬 날짜(KR=KST, premarket 거부 버그 수정). 실매매 루프는 feed 부재로 미배선 | 2026-05-29 |
| common/utils/time_utils.py | (추가) MARKET_TIMEZONES + market_trading_date(market) — 거래일은 거래소 로컬 달력(KR=KST). UTC 날짜 사용 시 KR premarket 동일자 파일 오거부. **+`is_kr_continuous_session(dt=None)`(S3): KRX 연속경쟁매매(Mon–Fri 09:00–15:20 KST) 판정, 09:00 inclusive·15:20 exclusive(마감동시호가 제외), 진입만 게이트(청산 time-gate 금지), naive→raise, 공휴일 미처리(broker거부+DATA_STALE 의존)** | 2026-05-30 |
| v3_trader/feed/models.py | PriceSnapshot(price/bid/ask/vwap/day_high/low/volume) + DataFeedProtocol(seam③). Phase 5 KIS/Polygon 어댑터가 구현. get_snapshot→None 허용(transient gap=무트리거) | 2026-05-29 |
| v3_trader/watch/models.py | Archetype(BREAKOUT/RECLAIM/PULLBACK) + WatchResult(intent/limit_price/archetype/trigger_ref/ref_source provenance) | 2026-05-29 |
| v3_trader/watch/watcher.py | Watcher — 순수 (candidate primary playbook + key_levels + snapshot)→TriggerIntent. V2 ±3%밴드/0.5%버퍼 근거. MOMENTUM_CHASE prior_high only(resistance fallback 없음). RECLAIM 전용 tighter cap(1.5%). 미해결 ref→WATCH(fabricate 금지). WatcherParams | 2026-05-29 |
| v3_trader/watch/watch_queue.py | WatchQueue — 살아있는(비차단) pullback 큐. QUEUE/PULLBACK_LIMIT upsert, IMMEDIATE→PROMOTED·제거, WATCH→DROPPED·제거. limit_price None이면 raise(EntryDecider 계약). QueueTransition 5종 | 2026-05-29 |
| v3_trader/audit/event_logs.py | EventLogWriter(shared/logs JSONL 4종) + MissedWinner 계약(missed_winner.v1). entry_decision/position_action/paper_order는 기존 to_dict 패스스루(이벤트 스트림, dedup 안 함). missed_winner만 candidate_type/horizon 포함 + writer 측 first-wins dedup(symbol,date,reason). EXPIRED baseline=trigger level. Quant MAJOR 3건 반영 | 2026-05-29 |
| common/contracts/dashboard_state.py | dashboard_state.v1 계약 — Phase 4↔5 seam. SystemStatus/PositionView/WatchlistView/DashboardState. 루프(Phase 5)가 생산, 대시보드 소비. empty()=offline 정직 렌더. 비밀 없음(표시용). enum→str.value(v3_trader enum 미import). _finite_or_none(NaN/inf→None) | 2026-05-29 |
| dashboard/state_reader.py | DashboardReader — shared/state/dashboard.json + shared/logs/*.jsonl 읽기, 절대 크래시 안 함(corrupt/구schema→empty()). 로그명 상수는 v3_trader.audit.event_logs서 import(단방향 소비). events()=4 로그 newest-first 병합 | 2026-05-29 |
| dashboard/app.py | FastAPI read-only — 7 GET routes(/, /api/status·watchlist·positions·orders·alerts·events). write route 0개→POST 405. derive_alerts(KILL_SWITCH/DATA_STALE/BROKER_DISCONNECTED만; DAILY_LOSS_LIMIT_NEAR는 RiskParams 필요→Phase 5). CORS localhost only. DEFAULT_PORT 9101(env override). main()은 .env 부재에도 기본값 부팅 | 2026-05-29 |
| dashboard/templates/index.html | 단일 페이지 read-only 뷰(7 섹션). 인라인 CSS(static/ 없음). 30s auto-refresh, 6 GET fetch만. form·submit·POST 0개(매수/매도 컨트롤 금지) | 2026-05-29 |
| v3_trader/loop/signals_assembler.py | assemble_signals(candidate+snapshot)→ActivationContext.signals(W3). 12키 중 7키만 정직 소싱(price/vwap-live-only/spread_bps-derived/support/resistance/orb_high/premarket_high). ma20/fear_index/catalyst_age_sec/sector_score/drift_pct는 라이브 생산자 부재→omit=조건 NA(날조 금지). 크로스북/비유한 omit | 2026-05-29 |
| v3_trader/loop/position_factory.py | build_position(fill,decision)→PositionBuildResult 순수 함수(W1/W2). W1: per_share_risk=fill_price−stop 재계산(pre-fill R 복사 금지). W2: stop≥fill→STOP_AT_OR_ABOVE_FILL reject(미관리 재고 방지). R-1: PositionError→CONSTRUCTION_ERROR no-raise. reject 5종. Risk Reviewer APPLY-AS-IS | 2026-05-29 |
| v3_trader/feed/replay_feed.py | ReplayFeed(결정론 price+indicator 피드, 단일 커서 advance()) + NullIndicatorFeed(rvol/atr 항상 None=정직 no-entry 기본). DataFeedProtocol+IndicatorFeed 구현. 짧은 스크립트→None=transient gap 계약. I/O 0 | 2026-05-29 |
| v3_trader/loop/dashboard_producer.py | 순수 매핑(Phase4↔5 seam): Position/WatchRow→dashboard_state.v1. r_now/mfe_r/mae_r는 position.per_share_risk(체결시 고정 R) 기반 정직 배수, 소스 부재→None('—'). data_quality 소문자화, broker_connection="connected"(in-process paper). 부작용 0 | 2026-05-29 |
| v3_trader/loop/orchestrator.py | TradingLoop — 유일한 가변 거래상태 보유. tick()=manage 먼저→kill_switch/data STALE·CORRUPT면 진입 차단(관리는 계속)→미보유 candidate 진입시도. 진입경로: snapshot→rvol/atr(_finite_or_zero, 생산자부재→0→사이징 qty0→정직 no-entry)→activation→watcher/queue→sizer→RiskEngine(sizable일때만)→decider→fill→build_position. reject 분기: GO-FLAT(W2/CONSTRUCTION/NONFINITE→즉시 fill_exit 매도, try/except로 매도실패시 CRITICAL UNMANAGED alert·비크래시) vs wiring-bug(매도 금지 alert만). cost-basis 기반 realized P&L→daily_pnl_pct. write_dashboard atomic. Risk Reviewer 검증완료 | 2026-05-29 |
| v3_trader/runtime/run_mode.py | RunMode 오염 방화벽(5D 키스톤, V2 동시 2모드 ledger 오염 사망 방지). RunMode(paper/counterfactual), mode-stamped run_id make/parse(fail-closed 무default), mode별 disjoint 파티션 resolver(`<root>/<mode>/`), `ModePartitionGuard.secure`(.run_mode sentinel: cross-mode/corrupt/missing-field/unmarked-nonempty/path-is-file→raise, unmarked-empty→adopt) + `assert_run_id_mode`(cross-mode 쓰기 차단). symlink redirect 거부(dir·sentinel is_symlink→raise, 구조적 강제). 순수(stdlib+atomic_json, 무네트워크·무hidden-clock, now_iso 주입) | 2026-05-29 |
| v3_trader/execution/kis_config.py | KIS paper-only config + TR_ID 표. from_settings: KIS_ENV≠paper·non-paper URL·자격증명 부재→KisConfigError(fail-closed, prod TR_ID 미정의=Phase 6). `@dataclass(frozen,repr=False)`+redacted `__repr__`(MAJOR-1 비밀노출 구조적 차단). redacted()=account_no_tail/app_key_len만. PAPER_TR_IDS(price FHKST01010100·orderbook ...0200·balance VTTC8434R·order_buy/sell/rvsecncl=미사용). 외부의존0(Settings만) | 2026-05-29 |
| v3_trader/execution/kis_auth.py | KisTokenManager — KIS OAuth 토큰 획득/캐시/refresh(margin 600s)/cooldown. httpx·httpcore 로거 WARNING 음소거(비밀누출 차단). 토큰 캐시=appkey:secret fingerprint 바인딩(cross-credential 재사용 차단)+atomic 0600. force refresh는 cooldown 우회(서버 token-expired 대응, 데드락 방지). 비밀·토큰은 어떤 raise/log에도 미포함(msg_cd/status만). now_fn·httpx.Client 주입(결정론 테스트) | 2026-05-29 |
| v3_trader/runtime/live_boot.py | 라이브 트레이딩 런타임 부팅(5D-2b-3 b3-①, 무주문·무네트워크). `build_live_runtime(settings,now_iso,nonce,http)→LiveRuntime`(config·mode-stamped run_id·secured partition·run_context·token_manager). 부팅 순서: kis_auth import 선행(로거 음소거)→from_settings(paper-only)→make_run_id→**파티션 secure(모든 쓰기 전 fail-closed)**→provenance. now_iso/nonce/http 주입(결정론·MockTransport). redacted() 비밀없는 부팅요약 | 2026-05-29 |
| v3_trader/runtime/observe_loop.py | 라이브 read-only observe loop(5D-2b-3 b3-②, **주문 0건=구조적**). 주문 클라이언트 미import→submit 경로 부재. `observe_once(runtime,obs)`: ①auth probe(token, fail-fast)→②balance poll(BalanceParseError fail-loud)→③classify_holdings(bot 미보유→external 격리)→④build_paper_broker_views+reconcile_all sweep(무주문→benign)→⑤snapshot(held+candidate)→⑥evaluate_gate(ENTRY 관측)→⑦entry dry-run(activation+watcher 무주문 평가, EntryEvalRow: activated/unmet/trigger_intent/would_trigger, raw_rvol=0 정직, RvolBandClassifier는 classify 읽기만=무쓰기). `build_observe_runtime`(LiveRuntime→KisReadOnlyClient+KisDataFeed+OSM+Reconciler+ActivationEngine+Watcher, 토큰매니저/http 공유) + `run_observe_loop`(max_passes·interval·sleep 주입, kill/blocked/owned 콜백 매패스 재독) + `main`(TraderEnvGuard→build_live_runtime→reconciliation_log sink→candidate 로드). ObserveReport.redacted() 비밀없음 | 2026-05-29 |
| v3_trader/runtime/position_store.py | durable 런타임 상태 스토어 + boot-rehydrate(5D-2b-3 S0a, supervisor 토대, 무주문). 합성 소프트웨어 스톱은 루프死시 소멸→**재시작 시 보호 재무장**이 최우선 안전속성. `RuntimeStateStore`(positions+declared_external를 mode 파티션 atomic 영속/로드, **absent=cold boot empty vs corrupt/wrong-version=fail-loud raise** 구분으로 보유 조용한 포기 방지, 역직렬화=Position() 재검증). `build_rehydrate_plan(state,holdings)→RehydratePlan` 순수: 보유 심볼은 절대 조용히 무시 안 됨 — re_adopt(잔고==관리)/clamp_and_block(잔고<관리)/surplus_block(잔고>관리)/drop(잔고0)/quarantine_external(operator 선언)/**halt_unattributable(미귀속 보유→triage)**. 외부의존0 | 2026-05-29 |
| v3_trader/runtime/supervisor.py | crash-restart supervisor(5D-2b-3 S0c, 합성스톱 토대). `supervise(target)`: 루프 비의존 in-process 래퍼 — Exception=crash→지수백오프 재시작, **crash-loop 서킷브레이커**(window_sec 내 max_restarts 초과→halt+critical alert+return, 무한재시작 금지=토큰소진·주문난사 방지), clean return=의도적 stop(무재시작), KeyboardInterrupt/SystemExit 전파(operator stop). now_fn/sleep_fn/alert 주입(결정론). launchd OS층은 b3-④(엔트리 생긴 뒤) | 2026-05-29 |
| v3_trader/runtime/run_context.py | RunContext(5D-2b-2 provenance) — run_id(mode-stamped)+mode+broker+account_hash+market+source(RunSource enum: orchestrator/manual_probe/exit_manager/reconciler/counterfactual). build_run_context: mode는 run_id서 도출(stamp 불일치 불가), account_no는 즉시 sha256[:12] 해시(raw 미저장·미로깅), unknown broker(kis_prod=Phase6)/market 거부. 모든 영속 기록에 to_dict 각인(V2 추적불가 대응 2차 방어). 외부의존0 | 2026-05-29 |
| v3_trader/execution/entry_gate.py | 신규진입 게이트(5D-2b-4) — **진입차단 ∧ 청산허용 분리 불변식**. `evaluate_gate(action,symbol,kill_switch_active,blocked_symbols,external_symbols)`: ENTRY는 kill/blocked-union(OSM∪reconciler∪protective)/external 중 하나라도면 차단, **EXIT는 무조건 allowed**(킬스위치가 청산 막으면 더 위험—코드+테스트로 강제). union_blocked_symbols 헬퍼(단일 소스 게이팅 사고 방지). 순수·무상태(루프가 스냅샷 주입) | 2026-05-29 |
| v3_trader/execution/kis_paper_broker_view.py | paper 잔고→주문별 BrokerOrderView 추론(5D-2b-3). paper엔 주문별 broker 상태 없음(daily-ccld row 부재)→잔고(position-level)로 추론. `build_paper_entry_view`(BUY): attributable=holding−external(무클램프·무날조)→LIVE/PARTIAL/FILLED. **`build_paper_exit_view`(SELL, S1): 체결수량=잔고 감소분(reduction=qty_at_submit−(holding−external)), <0(보유증가)→raise·==0 LIVE·0<r<Q PARTIAL·r≥Q FILLED 무클램프. CRITICAL #2 해결: SELL 체결가는 소멸한 잔고행(=매입가)이 아니라 호출자가 output2/snapshot/exit-trigger서 소싱해 `ExitContext.fill_price` 주입, 가격부재→None→classify PRICE_UNAVAILABLE diverge(halt, 무날조).** 안전추론은 전부 classify()에 위임(over-attribution/reduction→QTY_OVER·unpriced→PRICE_UNAVAILABLE). `build_paper_broker_views`: BUY=holding, SELL=`exit_context`(컨텍스트 없는 working SELL→fail-loud raise). paper 한계: 주문별 MISSING 탐지 불가(working 조회 미제공)→미체결=LIVE 가정, prod서 복원 | 2026-05-30 |
| v3_trader/runtime/order_loop.py | 주문가능 라이브 루프 — 조립+boot+진입(S5)+**청산·합성보호(S6)**. `OrderRuntime`(frozen, observe+order_client+sidecar+position_store+position_manager+indicators/sizer/risk/decider). **ENABLE_TRADING 강제=구조적**(KisOrderClient 생성자 게이트). `boot_rehydrate_or_halt`→6버킷(미귀속→OrderLoopHalt). `LoopLedger`(cross-tick 가변: built/exited order_ids·realized_pnl·naked/daily-loss alert dedup, run_order_loop 소유·threading). `order_tick`: A auth→B balance→C ownership(**bot_owned=managed∪OSM order symbols**)→E snapshot(reconcile 前=exit-view 체결가 소싱용)→**D reconcile**(working SELL의 exit_context=sidecar.qty_at_submit+**snapshot 체결가**[output2 defer], None→PRICE_UNAVAILABLE diverge halt)→**D' build-on-BUY-fill**(`_build_position_on_fill`+**resurrection 가드**[built_order_ids: exit pop 후 stale FILLED BUY 재빌드 차단])→**D'' apply-SELL-fill**(`_apply_exit_fills`: 완전체결→realize+pop·부분→qty_open 축소·remainder 관리유지, exited_order_ids 1회)→**naked**(`_detect_naked`: 봇보유·미관리·미working·non-external→CRITICAL alert[dedup]+차단, **auto-flatten 없음**)→**F manage+execute**(priced→`_manage_position`[FULL_EXIT→`_submit_market_sell` deferred·working-SELL 가드·**MAJOR-2** flat/held 가정 금지·PARTIAL 표면화만 S6b·TRAIL/HOLD stop 인플레이스]; **unpriced→`_stale_protection` 데이터갭 백스톱**[합성스톱 #1 실패모드=피드死 중 급락 미발화 대응: `ticks`연속 unpriced **AND** 마지막 가격이 스톱 위 `proximity_r`*R 이내(danger)면 선제청산+CRITICAL alert, 보수게이트=enabled/stale<ticks/last_price부재/danger밖/working-SELL시 alert-only; `LoopLedger.staleness/last_price` priced마다 reset; `StaleProtectionParams`], **EXIT 무게이트**)→**MTM**(`_compute_mtm`: realized+unrealized→daily_pnl_pct[equity>0, 0이면 주입fallback]→진입 RiskEngine+일일손실 alert, **킬 auto-trip 없음**)→G entry gate→H entry submission(S5)→I report. 라이브 0주문 구조적(NullIndicatorFeed). `run_order_loop`(ledger 소유·매틱 read_active+now_fn·supervise clean-return). 대표님 보수적 결정: PARTIAL/auto-flatten/auto-trip 보류 | 2026-05-30 |
| v3_trader/execution/order_sidecar.py | 주문별 sidecar 레지스트리(5D-2b-3 S2). OSM가 안 가진 out-of-band 사실을 단일 sidecar로. `OrderSidecar`(frozen): qty_at_submit(SELL 청산 baseline·BUY 기존보유)/decision(BUY=EntryDecision 필수·SELL=None 불변식)/ack후 ODNO/org_no/ord_time. `OrderSidecarRegistry`(in-memory·lock): register_intent(중복 raise)→attach_ack(**양방향 order_id↔ODNO 맵**, blank/collision raise)·broker_ids(cancel/replace (ODNO,org_no), un-ack raise)·exit_context(→S1 ExitContext, non-SELL raise)·by_broker_order_no(orphan 역조회). **3소비자: cancel/replace·SELL attribution·build-position-on-fill.** 영속=S7 연기(소비자 부재 dangling 금지, 원칙 D; to_dict 제공). EntryDecision live 객체 보관 | 2026-05-30 |
| v3_trader/execution/position_ownership.py | 외부/orphan 포지션 분류(5D-2b-2, 순수). `classify_holdings(holdings, bot_owned_symbols)→OwnershipReport`(BOT_OWNED vs EXTERNAL). 미귀속=EXTERNAL fail-safe(봇이 안 연 포지션은 자동관리·자동청산 금지=naked 오탐/멋대로 매도 방지). external_symbols=게이트 격리셋. 빙그레=첫 external. 외부의존0(Holding만) | 2026-05-29 |
| v3_trader/execution/kis_transport.py | KisTransport — read/order 공유 인증 요청 코어(5D-2a 추출). request(GET params/POST json_body): rt_cd=="0"만 성공, EGW00201/00133 rate-limit·EGW00121/00123 token-expiry→백오프 retry(bounded, sleep 주입). **retry_on_transport_error**: 읽기 True(idempotent), **주문 False**(transport error는 체결여부 모호→재시도 시 이중주문 위험→즉시 raise·reconcile). method-agnostic(게이팅은 상위) | 2026-05-29 |
| v3_trader/execution/kis_client.py | KisReadOnlyClient — 인증 read-only REST(주문 메서드 0, 구조적). KisTransport 합성. query()=GET 위임. get_balance()=비영 holdings 파싱(pdno/hldg_qty/pchs_avg_pric/prpr, 페이지네이션 미추적). Holding dataclass. config property. KisApiError 재export(back-compat) | 2026-05-29 |
| v3_trader/execution/kis_feed.py | KisDataFeed — DataFeedProtocol(seam③) KIS 구현. inquire-price→PriceSnapshot(stck_prpr/wghn_avrg_stck_prc=VWAP/stck_hgpr/stck_lwpr/acml_vol), with_depth시 orderbook→bidp1/askp1. **필드명 라이브 실측(추정 0, 원칙 A)**. price 부재/비유한/≤0→None(transient gap, 무트리거), depth 실패→price 유지 bid/ask None(spread NA, 무날조). KisApiError→None(루프 보호) | 2026-05-29 |
| v3_trader/execution/kis_order_view.py | 순수 KIS 주문레코드→BrokerOrderView 정규화(5D-2a). `derive_broker_status`(KIS 단일 status 필드 없음→order/filled/remaining 수량+terminal flag 파생: 완전체결>rejected>cancelled>expired>partial>live, 음수/overfill raise) + `build_broker_view`(seam 불변식 강제, avg_fill_price passthrough 무날조). raw dict 필드추출은 5D-2b 라이브확정 | 2026-05-29 |
| v3_trader/execution/kis_order_records.py | KIS raw 응답 파서(5D-2b-1, 필드명 라이브 실측). Holding/parse_balance_holdings(pdno/hldg_qty/pchs_avg_pric/prpr, 실 빙그레 체결로 검증; **매입가 파싱불가→BalanceParseError fail-loud, 조용한 0 cost-basis 금지**) + CcldSummary/parse_ccld_summary(output2 집계, "-nan" avg→None). _to_float/_to_int 통합(client/feed 공유). **실측 발견: 모의투자 daily-ccld output1 주문별 row 부재(output2 집계만)·정정취소가능 미제공 → paper 권위 체결신호=잔고**. 외부의존0 | 2026-05-29 |
| v3_trader/execution/kis_order_client.py | KisOrderClient — 게이트된 submit_buy/sell·cancel·replace(5D-2a, 유일한 KIS 상태변경 경로). **게이트: 생성+매호출 env==paper AND enable_trading→OrderGateError, prod 이중차단**. order-cash(ORD_DVSN 00/01·시장가 UNPR 0)/order-rvsecncl(취소 RVSE 02 qty0 ALL Y·정정 01). OrderAck(ODNO/org_no/ord_time), **ODNO·org_no 둘 다 부재→fail-closed raise**(추적·취소불가 방지). 주문은 transport-error 무재시도(이중주문 방지). replace는 LIMIT-only(MARKET 거부, MAJOR-1). 계약: submit 예외≠미체결→reconcile 강제(MAJOR-2). 필드명 라이브 실측 확정(5D-2b-1) | 2026-05-29 |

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
□ 섹션 1 "현재 단계" 갱신 (요약 + 다음 우선순위 3가지)
□ 섹션 3 "모듈 현황" 갱신 (신규 모듈)
□ pytest baseline 업데이트
□ memory/MEMORY.md 인덱스 갱신
□ Phase 완결 시 git 커밋 + `git status` clean 확인 (미커밋 누적 금지)
□ 커밋된 상태에서 pytest 재실행 = baseline 일치 확인 (working tree만 통과 ≠ 커밋된 실제)
```

상세 → `.claude/rules/workflow.md`
