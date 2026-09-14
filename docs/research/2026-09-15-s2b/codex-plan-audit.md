---
type: research
status: final
date: 2026-09-14
owner_id: STRATEGY §16
source: codex exec plan audit (findings only; full log not archived)
---

[S0] §5-3·§6 — `rr/band/dd/streak` 배수가 실제 `context_multipliers()` 체인에 반영되지 않는다 — 저등급·약세장·연속손실·밴드 이탈 거래가 문서보다 크게 진입한다 — 모든 진입 경로를 단일 최종배수 함수로 통합한다.
[S0] §5-2·§7-1 — 사다리 잔여 리스크와 피라미딩 리스크가 동시에 커밋될 수 있다 — leg1 체결 후 하단 rung이 남은 상태에서 MFE 1R 피라미딩이 제출되어 총 리스크가 1R을 초과한다 — 피라미딩 시 잔여 사다리를 취소하거나 전체 계획 리스크를 하나의 원장으로 예약한다.
[S1] §5-2 — 문서는 leg2/leg3를 resting LIMIT로 정의하지만 런타임은 leg2를 가격 터치 후 MARKET BUY로 제출한다(`position_store.py:389-393`, `order_loop.py:6840-6844`) — 갭 하락 시 계획가보다 불리한 체결로 stop 거리와 cost/R이 변한다 — 주문 유형과 갭 체결·무효화 규칙을 명시하고 코드와 일치시킨다.
[S1] §5-1·§7-2 — ACCUMULATE는 stop 없음인데 공통 진입 게이트는 missing stop을 hard block한다(`risk_engine.py:235-242,317-327`) — 동일 ACCUMULATE가 공통 RiskEngine 경로에서는 거절되고 별도 core 경로에서는 우회된다 — ACCUMULATE의 명시적 예외와 리스크 모델을 하나로 정의한다.
[S1] §8 — 누적 DD 8%는 문서상 경고+0.5×인데 `RiskEngine`은 8% 도달 시 신규 진입을 hard block한다(`risk_engine.py:524-543`) — DD throttle을 기대한 운용이 전면 정지로 달라진다 — 경고·축소·차단 중 하나를 단일 상태기계로 확정한다.
[S1] §8 — 문서는 다음 거래일 kill 자동 해제를 말하지만 `KillSwitch.deactivate()`는 수동 해제만 제공한다(`kill_switch.py:3-4,47-55`) — 운영자가 리셋하지 않으면 다음 날에도 신규 진입이 계속 정지된다 — 자동 해제 조건 또는 수동 해제 정책을 문서와 코드에서 통일한다.
[S0] §8 — kill switch가 신규 주문만 막고 이미 ACK된 resting LIMIT BUY를 취소하지 않는다(`order_loop.py:1217-1221`) — 일손실·DD 초과 직후 대기 매수가 체결되어 노출이 증가한다 — kill 발동 시 모든 미체결 BUY를 취소하고 취소 확인 전 신규 상태 전이를 금지한다.
[S1] §7-1·§8 — 데이터 outage 시 기존 포지션은 HOLD되지만 synthetic stop을 대체할 broker-native 보호 규칙이 없다(`position_manager.py:31-40`) — 피라미딩 포지션의 시세 공급이 끊기면 가격이 stop 아래로 가도 청산 신호가 발생하지 않는다 — stale 지속시간별 강제 축소·보호주문·운영자 정지 규칙을 추가한다.
[S1] §7-1 — SWING 60거래일 강제 종료가 관리 코드에 구현되어 있지 않고 time-stop은 dead-money 조건에만 적용된다(`time_stop.py:98-102,161-170`) — 수익 중인 runner가 60거래일을 넘어도 계속 보유된다 — 진입 거래일과 거래일 캘린더를 영속화해 60일 hard exit를 추가한다.
[S2] §4·§7-1 — SWING TTL 120시간은 달력시간인데 보유 상한은 거래일이며 TTL이 체결 후에도 적용되는지 정의되지 않았다(`scenario_queue.py:1259-1261`) — 금요일 생성 시 수요일 만료가 5거래일인지 120시간인지 구현자마다 달라진다 — 큐 TTL과 포지션 보유 상한을 거래일 기준으로 분리 명시한다.
[S1] §7-2 — 90일 재평가와 12개월 강제 review가 저장 필드·target event 외 실행 스케줄로 정의되지 않았다(`portfolio_ledger.py:536-596`, `core_rebalance.py:1407-1417`) — thesis가 변하지 않는 포지션은 90일·12개월을 지나도 review event가 없으면 남는다 — `next_review_at`과 12개월 강제 이벤트를 영속 상태에 넣는다.
[S0] §1·§6 — KR은 KRW equity/heat, US는 별도 USD equity와 2% risk cap으로 계산되어 단일 NAV·6% global heat가 아니다(`order_loop.py:4938-4940`, `us_order_runner.py:623-632`) — KR 6%와 US 2%가 동시에 열려 FX 변동을 제외해도 전체 리스크가 6%를 초과한다 — FX 환산 통합 NAV와 단일 global heat allocator를 사용한다.
[S0] §1 — `CAPITAL_DEPOSIT` 감지·원장은 계획에 남아 있지만 STR-1이 미완료이고 코드도 예수금만 관측하며 입금·출금을 HWM에서 차감하지 않는다(`PLAN.md:24`, `order_loop.py:4938-4940,5766-5767`) — 월 적립금이 수익으로 잡혀 DD가 낮아지고 추가 진입 여력이 과대 계산된다 — 현금흐름 이벤트 탐지와 flow-adjusted P&L/HWM을 구현한다.
[S0] §9·§11 — DART provider는 `rcept_dt` 날짜만 저장하고 이를 당일 00:00으로 `filed_at`에 stamp한다(`dart_client.py:175-205,256-268`, `dart_analysis_loaders.py:334-336`) — 장중 오후 접수 공시가 오전 의사결정에 포함될 수 있다 — `available_at <= decision_at` 필터를 도입하고 시각 없는 당일 기록은 다음 세션으로 지연한다.
[S1] §12 — 문서의 08:30 catch-up 슬롯과 실제 runner 슬롯이 다르며 runner에는 06:30·08:00만 있고 08:30 슬롯이 없다(`runner.py:138-156`) — 구현자는 08:00 증분 실행과 08:30 별도 실행 중 서로 다르게 운영한다 — 문서와 `_SCAN_SLOTS`를 하나의 시간표로 통일한다.
[S0] §10 — 문서의 KR 왕복비용 0.24%는 코드의 명시 요율과 맞지 않으며 MARKET 양측 기준 `0.03%+0.20%+0.10%=0.33%`이다(`STRATEGY.md:234-238`, `cost_model.py:37-93`) — 손익분기와 net R이 매 거래마다 9bp 이상 과대평가된다 — 체결 유형별 비용을 코드에서 직접 산출해 문서와 리플레이에 사용한다.
[S2] §10 — US 왕복 0.60% [코드]는 MARKET 진입까지 가정한 값이지만 US 계획 기본값은 limit 진입이고 TAF도 가격·수량 의존적이다(`us_cost_model.py:60-90`) — 같은 거래를 한 엔지니어는 0.60%, 다른 엔지니어는 limit-entry 비용으로 계산한다 — 가격·주문유형·분할매도별 실현 비용을 명시한다.
[S3] §7-1 — “현재 `pyramid_add_unwired`”라는 [코드] 표기는 정상 order-loop 경로와 불일치한다(`position_manager.py:738-821`, `order_loop.py:1947-1961,4773-4790`) — 런타임은 intent를 캡처해 ADD BUY를 제출하고 `unwired`는 legacy 호출에서만 기록된다 — 현재 배선 상태와 legacy 예외를 분리해 표기한다.
[S2] §5-1 — max positions는 hard gate로 적혔지만 `RiskParams.max_positions` 기본값은 `None`이고 문서에 실제 cap 값이 없다(`risk_engine.py:77-83`) — 설정 파일에 따라 동일 전략이 무제한 또는 제한된 포지션 수로 실행된다 — 명시적 숫자를 고정하거나 선택적 게이트임을 문서화한다.
[S2] §3-4·§7-2 — regime multiplier와 ACCUMULATE market-direction hard gate의 우선순위와 unknown 상태가 정의되지 않았다(`conviction.py:262-309`) — sideways에서는 0.9×로 진행할지 ACCUMULATE를 hard reject할지 구현자마다 달라진다 — gate 평가 후 multiplier를 적용하는 tri-state truth table을 추가한다.
[S2] §5-2·§7-1 — 부분 체결·재시작 시 starter/ladder 잔여 리스크의 예약과 balance delta 귀속 규칙이 전략 문서에 없다 — 주문 제출 후 재시작하면 position-level 잔고만으로 어느 rung의 체결인지 결정할 수 없다(`position_store.py:309-318`, `order_loop.py:2691-2700`) — order ID·누적 체결량·잔여 예약량을 포함한 복구 상태기계를 명시한다.
[S2] §11 — N-trials가 parameter vector·weekly proposal·시장·기간 중 무엇을 세는지와 월간 변경의 frozen cutoff/effective_at 경계가 없다 — 같은 실험을 1개 trial 또는 여러 trial로 기록해 MinBTL/DSR 통과 여부를 바꿀 수 있다 — 불변 trial registry와 중복·창구·적용시각 규칙을 정의한다.
[S1] §16 — 전략이 요구하는 두 건의 Codex 계획 감사 기록이 비어 있다 — 감사 없이 규칙 변경·백테스트 결과가 채택될 수 있다 — CLI·명령·핵심 지적·채택/기각 근거를 채우고 기록 없이는 채택을 차단한다.
TOTAL: S0=7 S1=9 S2=6 S3=1
[S0] §5-3·§6 — `rr/band/dd/streak` 배수가 실제 `context_multipliers()` 체인에 반영되지 않는다 — 저등급·약세장·연속손실·밴드 이탈 거래가 문서보다 크게 진입한다 — 모든 진입 경로를 단일 최종배수 함수로 통합한다.
[S0] §5-2·§7-1 — 사다리 잔여 리스크와 피라미딩 리스크가 동시에 커밋될 수 있다 — leg1 체결 후 하단 rung이 남은 상태에서 MFE 1R 피라미딩이 제출되어 총 리스크가 1R을 초과한다 — 피라미딩 시 잔여 사다리를 취소하거나 전체 계획 리스크를 하나의 원장으로 예약한다.
[S1] §5-2 — 문서는 leg2/leg3를 resting LIMIT로 정의하지만 런타임은 leg2를 가격 터치 후 MARKET BUY로 제출한다(`position_store.py:389-393`, `order_loop.py:6840-6844`) — 갭 하락 시 계획가보다 불리한 체결로 stop 거리와 cost/R이 변한다 — 주문 유형과 갭 체결·무효화 규칙을 명시하고 코드와 일치시킨다.
[S1] §5-1·§7-2 — ACCUMULATE는 stop 없음인데 공통 진입 게이트는 missing stop을 hard block한다(`risk_engine.py:235-242,317-327`) — 동일 ACCUMULATE가 공통 RiskEngine 경로에서는 거절되고 별도 core 경로에서는 우회된다 — ACCUMULATE의 명시적 예외와 리스크 모델을 하나로 정의한다.
[S1] §8 — 누적 DD 8%는 문서상 경고+0.5×인데 `RiskEngine`은 8% 도달 시 신규 진입을 hard block한다(`risk_engine.py:524-543`) — DD throttle을 기대한 운용이 전면 정지로 달라진다 — 경고·축소·차단 중 하나를 단일 상태기계로 확정한다.
[S1] §8 — 문서는 다음 거래일 kill 자동 해제를 말하지만 `KillSwitch.deactivate()`는 수동 해제만 제공한다(`kill_switch.py:3-4,47-55`) — 운영자가 리셋하지 않으면 다음 날에도 신규 진입이 계속 정지된다 — 자동 해제 조건 또는 수동 해제 정책을 문서와 코드에서 통일한다.
[S0] §8 — kill switch가 신규 주문만 막고 이미 ACK된 resting LIMIT BUY를 취소하지 않는다(`order_loop.py:1217-1221`) — 일손실·DD 초과 직후 대기 매수가 체결되어 노출이 증가한다 — kill 발동 시 모든 미체결 BUY를 취소하고 취소 확인 전 신규 상태 전이를 금지한다.
[S1] §7-1·§8 — 데이터 outage 시 기존 포지션은 HOLD되지만 synthetic stop을 대체할 broker-native 보호 규칙이 없다(`position_manager.py:31-40`) — 피라미딩 포지션의 시세 공급이 끊기면 가격이 stop 아래로 가도 청산 신호가 발생하지 않는다 — stale 지속시간별 강제 축소·보호주문·운영자 정지 규칙을 추가한다.
[S1] §7-1 — SWING 60거래일 강제 종료가 관리 코드에 구현되어 있지 않고 time-stop은 dead-money 조건에만 적용된다(`time_stop.py:98-102,161-170`) — 수익 중인 runner가 60거래일을 넘어도 계속 보유된다 — 진입 거래일과 거래일 캘린더를 영속화해 60일 hard exit를 추가한다.
[S2] §4·§7-1 — SWING TTL 120시간은 달력시간인데 보유 상한은 거래일이며 TTL이 체결 후에도 적용되는지 정의되지 않았다(`scenario_queue.py:1259-1261`) — 금요일 생성 시 수요일 만료가 5거래일인지 120시간인지 구현자마다 달라진다 — 큐 TTL과 포지션 보유 상한을 거래일 기준으로 분리 명시한다.
[S1] §7-2 — 90일 재평가와 12개월 강제 review가 저장 필드·target event 외 실행 스케줄로 정의되지 않았다(`portfolio_ledger.py:536-596`, `core_rebalance.py:1407-1417`) — thesis가 변하지 않는 포지션은 90일·12개월을 지나도 review event가 없으면 남는다 — `next_review_at`과 12개월 강제 이벤트를 영속 상태에 넣는다.
[S0] §1·§6 — KR은 KRW equity/heat, US는 별도 USD equity와 2% risk cap으로 계산되어 단일 NAV·6% global heat가 아니다(`order_loop.py:4938-4940`, `us_order_runner.py:623-632`) — KR 6%와 US 2%가 동시에 열려 FX 변동을 제외해도 전체 리스크가 6%를 초과한다 — FX 환산 통합 NAV와 단일 global heat allocator를 사용한다.
[S0] §1 — `CAPITAL_DEPOSIT` 감지·원장은 계획에 남아 있지만 STR-1이 미완료이고 코드도 예수금만 관측하며 입금·출금을 HWM에서 차감하지 않는다(`PLAN.md:24`, `order_loop.py:4938-4940,5766-5767`) — 월 적립금이 수익으로 잡혀 DD가 낮아지고 추가 진입 여력이 과대 계산된다 — 현금흐름 이벤트 탐지와 flow-adjusted P&L/HWM을 구현한다.
[S0] §9·§11 — DART provider는 `rcept_dt` 날짜만 저장하고 이를 당일 00:00으로 `filed_at`에 stamp한다(`dart_client.py:175-205,256-268`, `dart_analysis_loaders.py:334-336`) — 장중 오후 접수 공시가 오전 의사결정에 포함될 수 있다 — `available_at <= decision_at` 필터를 도입하고 시각 없는 당일 기록은 다음 세션으로 지연한다.
[S1] §12 — 문서의 08:30 catch-up 슬롯과 실제 runner 슬롯이 다르며 runner에는 06:30·08:00만 있고 08:30 슬롯이 없다(`runner.py:138-156`) — 구현자는 08:00 증분 실행과 08:30 별도 실행 중 서로 다르게 운영한다 — 문서와 `_SCAN_SLOTS`를 하나의 시간표로 통일한다.
[S0] §10 — 문서의 KR 왕복비용 0.24%는 코드의 명시 요율과 맞지 않으며 MARKET 양측 기준 `0.03%+0.20%+0.10%=0.33%`이다(`STRATEGY.md:234-238`, `cost_model.py:37-93`) — 손익분기와 net R이 매 거래마다 9bp 이상 과대평가된다 — 체결 유형별 비용을 코드에서 직접 산출해 문서와 리플레이에 사용한다.
[S2] §10 — US 왕복 0.60% [코드]는 MARKET 진입까지 가정한 값이지만 US 계획 기본값은 limit 진입이고 TAF도 가격·수량 의존적이다(`us_cost_model.py:60-90`) — 같은 거래를 한 엔지니어는 0.60%, 다른 엔지니어는 limit-entry 비용으로 계산한다 — 가격·주문유형·분할매도별 실현 비용을 명시한다.
[S3] §7-1 — “현재 `pyramid_add_unwired`”라는 [코드] 표기는 정상 order-loop 경로와 불일치한다(`position_manager.py:738-821`, `order_loop.py:1947-1961,4773-4790`) — 런타임은 intent를 캡처해 ADD BUY를 제출하고 `unwired`는 legacy 호출에서만 기록된다 — 현재 배선 상태와 legacy 예외를 분리해 표기한다.
[S2] §5-1 — max positions는 hard gate로 적혔지만 `RiskParams.max_positions` 기본값은 `None`이고 문서에 실제 cap 값이 없다(`risk_engine.py:77-83`) — 설정 파일에 따라 동일 전략이 무제한 또는 제한된 포지션 수로 실행된다 — 명시적 숫자를 고정하거나 선택적 게이트임을 문서화한다.
[S2] §3-4·§7-2 — regime multiplier와 ACCUMULATE market-direction hard gate의 우선순위와 unknown 상태가 정의되지 않았다(`conviction.py:262-309`) — sideways에서는 0.9×로 진행할지 ACCUMULATE를 hard reject할지 구현자마다 달라진다 — gate 평가 후 multiplier를 적용하는 tri-state truth table을 추가한다.
[S2] §5-2·§7-1 — 부분 체결·재시작 시 starter/ladder 잔여 리스크의 예약과 balance delta 귀속 규칙이 전략 문서에 없다 — 주문 제출 후 재시작하면 position-level 잔고만으로 어느 rung의 체결인지 결정할 수 없다(`position_store.py:309-318`, `order_loop.py:2691-2700`) — order ID·누적 체결량·잔여 예약량을 포함한 복구 상태기계를 명시한다.
[S2] §11 — N-trials가 parameter vector·weekly proposal·시장·기간 중 무엇을 세는지와 월간 변경의 frozen cutoff/effective_at 경계가 없다 — 같은 실험을 1개 trial 또는 여러 trial로 기록해 MinBTL/DSR 통과 여부를 바꿀 수 있다 — 불변 trial registry와 중복·창구·적용시각 규칙을 정의한다.
[S1] §16 — 전략이 요구하는 두 건의 Codex 계획 감사 기록이 비어 있다 — 감사 없이 규칙 변경·백테스트 결과가 채택될 수 있다 — CLI·명령·핵심 지적·채택/기각 근거를 채우고 기록 없이는 채택을 차단한다.
TOTAL: S0=7 S1=9 S2=6 S3=1
