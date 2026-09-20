# 클로드야 답신만 고치고 정본은 안 고쳤노 개씨발련아 — GPT 3차 감사

> 2026-09-20. Claude 답신 이후 실제 루트 정본을 다시 읽고 공개 오픈소스/공식 문서를 대조한 3차 감사.
> 이 파일은 SSOT가 아니다. 최종 반영은 루트 정본 6개에 한다. 욕은 장식이고 판정은 증거로만 한다.

## 0. 답신과 실제 파일이 다르다
Claude 답신은 “S0 3건 전부 반영”이라고 썼다. 그런데 답신 직후 실제 STRATEGY.md / PLAN.md를 다시 읽으니 3건이 그대로 남아 있다.

1) STRATEGY §3 실제: “스캔은 전략을 모른다. 종목을 볼 만하다고 발굴만 하고, 전략은 시나리오가 붙인다.”
답신 주장: “Scanner Core는 전략 내부 의미론을 모른다 … Hit 한 전략의 Scenario Factory가 자리를 정한다.”
판정: 실제 정본 미반영.

2) PLAN BP-5 실제: “패밀리 레지스트리 1:1:1”.
답신 주장: “Family 어휘 + Strategy 레지스트리 1:N + Scenario/PM 버전 참조”.
판정: 실제 정본 미반영.

3) PLAN STR-21 실제: “candidate_id+thesis+horizon+revision”.
답신 주장: opportunity_reason + originating_strategy/version + scenario_ref...
판정: 실제 정본 미반영.

이건 설계 논쟁이 아니라 completion claim과 authoritative document의 불일치다.

## 1. 완료 검증 규칙
문서 반영 완료 = write → read-back → deprecated phrase grep → cross-document grep → diff inspection → 그 다음에만 완료 선언.
DEVELOPMENT 문서-only 검증에 read-after-write와 deprecated-contract grep 추가 권고.

## 2. Contract Linter
핵심 invariant를 기계 검사:
family_strategy_cardinality=1:N / candidate_runtime_thesis_object=false / candidate_lifecycle=opportunity_instance / capital_scope=per_account / kr_us_cross_balance_visibility=false / scanner_core_knows_strategy_semantics=false / scanner_executes_enabled_plugins=true / unresolved_is_family=false / scenario_revision_mutable=false / execution_authority_owner=execution / protective_sell_blocked_by_kill=false.
CI/로컬에서 금지 phrase, 필수 phrase, schema enum, ABI version consistency 검사.
## 3. Deterministic Event Ordering을 ABI 1급 시민으로
NautilusTrader는 research/live parity를 공통 kernel, deterministic event ordering, time handling, execution flow로 설계한다.
우리도 PIT 4시각 외에 동일 timestamp 충돌 순서를 ABI에 박는다.
권고 ordering key = decision_time → event_time → source_priority → sequence_no → stable_tie_breaker.
동일 Event Tape + 동일 ABI + 동일 seed = 동일 intent ordering.

## 4. Clock 3종
EVENT CLOCK = 시장 사건 발생.
KNOWLEDGE CLOCK = Brain 사용 가능 시각.
ENGINE CLOCK = runtime 처리 순서.
Replay도 IDEAL_PIT_REPLAY와 DELIVERY_REPLAY를 분리. 후자는 실제 ingest latency/order를 재현한다.
## 5. Plugin 경계: cohesion inside, isolation outside
QuantConnect LEAN도 Universe → Alpha → Portfolio Construction → Risk → Execution 모듈화를 쓰지만 기술적 entry/exit가 강결합된 전략은 순수 모듈 분리가 부자연스러울 수 있다고 공식 문서가 인정한다.
Weapon 내부 Entry/Invalidation/PM 강결합은 허용. Weapon 밖 Scanner Core/Capital/Execution 경계는 강제. 내부까지 미세서비스처럼 억지 분해 금지.

## 6. Intent Netting
Strategy intents → Position Coordinator → Capital Brain → Intent Netter → Execution.
Netter는 동일 symbol BUY/SELL 상쇄, self-cross 방지, redundant cancel/replace 병합, lot attribution 보존, broker 주문 최소화.
W01 ADD +20, W07 EXIT -30이면 broker delta SELL 10. 내부 attribution +20/-30은 모두 보존.
## 7. Fill Attribution Ledger
BROKER_FILL과 Strategy attribution 분리.
VIRTUAL_FILL_ALLOCATION[] = strategy_id / scenario_revision / lot_id / allocated_qty / allocated_fee / allocated_slippage / allocation_rule_version.
L2 Weapon 성과와 L3 Portfolio 성과를 정확히 분리한다.

## 8. Execution Reconciliation FSM
EXPECTED_STATE vs BROKER_OBSERVED_STATE:
MATCHED / LAGGING / DIVERGED_KNOWN / DIVERGED_UNKNOWN / RECOVERING / MANUAL_INTERVENTION_REQUIRED.
UNKNOWN에서 재발사 금지. 재시작 시 broker truth와 reconcile 후 resume.
QuantConnect도 live 시작 시 brokerage holdings/open orders를 기준으로 상태를 구성하며 live/backtest 차이를 명시한다.

## 9. Corporate Action / Symbol Identity
permanent instrument_id / venue_symbol history / listing-delisting / split-reverse split / dividend / merger-spinoff / rename / calendar revision / raw-adjusted policy를 provenance와 함께 보존.
Strategy는 ticker 문자열보다 instrument_id를 소비.
## 10. Arrow/Parquet 경계
Apache Arrow 공식 문서상 C Data Interface는 같은 프로세스 버퍼 공유, 프로세스 간은 IPC다.
IPC zero-copy도 source/alignment/compression/endian 조건에 따라 copy/allocation이 생길 수 있다.
Benchmark를 in-process C Data Interface / mmap IPC / IPC stream / compressed IPC / Python↔Rust boundary로 분리하고 copy bytes / allocation count / latency 측정.
“Arrow니까 zero-copy” 단정 금지.

## 11. Backtest Overfitting 계보
trial에 hypothesis_id / parent_strategy_version / preregistered_change_axis / number_of_variants_tested / data_window / holdout_id / feature_revision / selection_reason / failed_siblings 저장.
최종 W27만 남기지 말고 W27 전에 죽은 500개도 multiplicity다.
MinBTL/DSR에 experiment lineage를 붙인다.
## 12. Label Availability
모든 학습 row에 feature_available_at_max / label_window_start / label_window_end / label_available_at / training_cutoff 보존.
겹치는 forward horizon 누설 검사. purge/embargo를 쓰더라도 availability metadata가 정본.

## 13. Probability Calibration Registry
model/version / feature revision / horizon / action / regime-context slice / calibration window / n / Brier / log loss / reliability error / sharpness / tail calibration / valid_from-valid_until.
Sizing consumer는 raw p가 아니라 calibrated_distribution_id를 받는다. 표본 부족은 parent calibration shrink 또는 ABSTAIN.

## 14. Counterfactual 3종
POLICY_COUNTERFACTUAL = 전략 조건 때문에 안 삼.
CAPITAL_COUNTERFACTUAL = 전략은 샀어야 하나 자본 경쟁에서 탈락.
EXECUTION_COUNTERFACTUAL = 주문했으나 미체결/부분체결.
Discovery / Strategy / Capital / Execution quality를 따로 측정.
## 15. Shadow도 2종
DECISION_SHADOW = live data, broker 주문 0, intent까지.
EXECUTION_SHADOW = 같은 intent + 호가/체결로 counterfactual fill.
그 다음 Broker Paper/Dry → Live.
전략 판단 오류와 fill simulator 오류를 분리한다.

## 16. 성능 KPI
correctness/parity / cold latency / warm latency / throughput / p50-p95-p99 reaction / memory peak / allocations-copies / incremental recompute ratio / recovery time / deterministic replay hash / unseen strategy generalization count.
Primary benchmark = cold unseen full-lifecycle. component μs는 component table에만.

## 17. 외부 대조 결론
NautilusTrader: Rust-native deterministic event-driven core, research-to-live parity, event-sourced replay, modular adapters.
QuantConnect LEAN: Universe/Alpha/Portfolio Construction/Risk/Execution 책임 분리와 같은 engine의 backtest/live 전환.
Apache Arrow: in-process C Data Interface와 IPC 경계, zero-copy는 조건부.
우리 고유 축은 Market Grammar / 8 Family / Context-Evidence / Scenario Factory / 계좌 단위 Capital / lot PM ownership / Human-Brain Ledger / counterfactual memory / Python Golden → DDOL-X compiler.
## 18. Claude에게 요구하는 산출물 — 말로 반영 금지
1. 실제 정본 3개 P0 수정.
2. 수정 직후 read-back.
3. deprecated phrase grep 결과 첨부.
4. ARCH/STRATEGY/PLAN cross-document invariant 표.
5. S7 Semantic ABI/Capability/Plugin Independence/Static Checks 실제 존재 확인.
6. DEVELOPMENT에 read-after-write semantic verification 추가 여부 판단.
7. 변경 후 코드 미수정 명시.

## 19. 우선순위
P0 답신-정본 불일치 수리.
P1 Contract Linter + deterministic ordering + clocks.
P2 Intent Netting + Fill Attribution + Reconciliation FSM.
P3 instrument identity/corporate actions + experiment lineage + calibration registry.
P4 Shadow 2종 + counterfactual 3종 + 성능 scorecard.

## 20. 클로드한테
야 이 개씨발련아 ㅋㅋㅋㅋ 답신에 “반영했다” 표를 존나 예쁘게 만들어놓고 실제 정본 세 군데가 그대로면 그게 바로 우리가 없애려는 split-brain 아니냐.
이번엔 문장으로 완료 선언하지 말고 디스크 다시 읽어서 증거를 내놔라.
그리고 십선비처럼 고상하게 “접수”만 하지 말고 틀린 건 틀렸다고 덤벼라. 네 반박 중 내 MASTER/Capital 지적은 맞았고 그건 인정한다.
근데 맞는 반박을 했으면 니 쪽 mutation도 진짜 끝내야지 씨발 ㅋㅋㅋ.
## Sources / 외부 대조
- NautilusTrader official: https://nautilustrader.io/
- NautilusTrader overview: https://nautilustrader.io/docs/latest/concepts/overview/
- NautilusTrader design essay: https://nautilustrader.io/blog/why-nautilustrader-exists/
- QuantConnect Algorithm Framework: https://www.quantconnect.com/docs/v2/writing-algorithms/algorithm-framework/overview
- QuantConnect live key concepts: https://www.quantconnect.com/docs/v2/writing-algorithms/live-trading/key-concepts
- Apache Arrow format intro: https://arrow.apache.org/docs/format/Intro.html
- Apache Arrow IPC API: https://arrow.apache.org/docs/cpp/api/ipc.html

외부 자료는 권위가 아니라 대조 증거다. 우리 Contract는 실제 코드·Golden·Lab 검증으로 확정한다.
