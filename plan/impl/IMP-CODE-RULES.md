# IMP-CODE-RULES — 공통 코드 규칙과 예시

## 1. Rust 타입 규칙

원시 String/f64/i64를 도메인 경계까지 끌고 가지 않는다.

나쁜 예:

    fn submit(side: String, market: String, price: f64, qty: f64)

좋은 예:

    pub struct InstrumentId(String);
    pub enum Side { Buy, Sell }
    pub struct Qty(Fixed);
    pub struct Price(Fixed);

    pub struct ValidatedOrderIntent {
        pub intent_id: IntentId,
        pub account_id: AccountId,
        pub instrument_id: InstrumentId,
        pub side: Side,
        pub qty: Qty,
        pub limit_price: Option<Price>,
        pub package: PackagePin,
        pub pit: Pit4,
        pub ordering: OrderingKey,
    }

raw Protobuf는 transport type일 뿐 execution code에서 직접 사용 금지.

## 2. 생성자에서 invariant 강제

나쁜 예:

    pub struct Money { pub raw: i64, pub scale: u8 }

좋은 예:

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Fixed {
        raw: i64,
        scale: u8,
    }

    impl Fixed {
        pub fn new(raw: i64, scale: u8) -> Result<Self, DomainError> {
            if scale > 18 { return Err(DomainError::ScaleOutOfRange); }
            Ok(Self { raw, scale })
        }
    }

Price/Qty/Money는 필요한 추가 invariant를 wrapper에서 더 강제한다.

## 3. float 사용 규칙

허용:
- 통계량
- 확률
- 연구 출력

금지:
- 주문 가격
- 주문 수량
- 현금
- realized fee
- broker reconciliation 금액

확률도 NaN/Inf/범위 밖을 생성자에서 거부.

## 4. pure transition 모양

상태기계는 I/O를 호출하지 않는다.

    pub fn reduce_position(
        state: &PositionState,
        event: &PositionEvent,
        policy: &PositionPolicy,
    ) -> Result<Transition<PositionState, PositionIntent>, DomainError> {
        // no network, no filesystem, no clock-now()
    }

현재 시각이 필요하면 Clock abstraction이 timestamp event를 입력으로 준다.

## 5. I/O adapter 규칙

adapter는 raw provider/broker를 canonical event로 바꾸는 역할만 한다.

    #[async_trait]
    pub trait QuoteProvider {
        async fn snapshot(&self, req: QuoteRequest) -> Result<RawQuote, ProviderError>;
    }

    pub fn normalize_quote(raw: RawQuote, meta: ProviderMeta)
        -> Result<CanonicalQuote, NormalizeError>;

normalize 단계에서 strategy score 계산 금지.

## 6. SQL write 규칙

authoritative DB는 raw Connection 공개 금지.

    writer.write_transaction(|tx| {
        tx.insert_order(&order)?;
        tx.reserve_capital(&reservation)?;
        Ok(())
    })?;

write_transaction은 lease/fencing token을 내부에서 확인한다.

## 7. idempotency 규칙

모든 side effect는 stable key를 가진다.

    idempotency_key =
        sha256(account_id || instrument_id || intent_id || intent_revision)

같은 key 재호출:
- 이미 성공 → 기존 결과 반환
- 진행 중/불명 → reconcile
- 실패 terminal → 정책에 따라 명시 새 revision 필요

무조건 재전송 금지.

## 8. bounded queue 규칙

    let (safety_tx, safety_rx) = tokio::sync::mpsc::channel::<SafetyEvent>(256);
    let (scan_tx, scan_rx) = tokio::sync::mpsc::channel::<ScanEvent>(2048);

P0/P1/P2 queue full:
- drop 금지
- producer backpressure 또는 fail-safe new-risk block

P4/P5:
- symbol별 coalesce/defer 가능

unbounded_channel 금지.

## 9. logging 규칙

로그에 금지:
- API token
- broker secret
- raw account number
- full payload with credentials

필수 공통 field:
- release_bundle_id
- config_hash
- trace_id
- decision_id/order_id where relevant
- engine_delivery_seq
- reason_code

## 10. 에러 규칙

panic/unwrap은 테스트·프로세스 시작 직후 불변상수 외 금지.
외부 입력에서 unwrap 금지.

    match normalize(raw) {
        Ok(v) => v,
        Err(e) => return Event::CapabilityDegraded { reason: e.code() },
    }

다만 malformed REQUIRED broker/account truth는 "중립값"으로 계속하지 않고 fail-close.

## 11. 테스트 규칙

각 핵심 기능마다 최소 4종:

- happy path
- boundary
- malformed/missing
- restart/duplicate/race

예:

    #[test]
    fn duplicate_fill_is_idempotent() { ... }

    #[test]
    fn partial_then_cancel_preserves_capital() { ... }

    #[test]
    fn lost_ack_never_resubmits_before_reconcile() { ... }

    #[test]
    fn restart_replay_equals_continuous_run() { ... }

## 12. 금지 패턴 grep 후보

- unbounded_channel
- std::process::exit in domain code
- SystemTime::now inside deterministic core
- fs::read / reqwest inside stock-strategy pure modules
- f64 fields named price/qty/money/notional
- raw broker client import in stock-runtime
- TODO in accepted [100] path
- catch-all Err(_) => default_value
- missing data => 0.0
