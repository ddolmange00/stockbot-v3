# IMP-10-CONTRACT — CONTRACT FREEZE 구현 사양

## 목적

사다리 10은 잘못된 상태를 애초에 생성하기 어렵게 만드는 단계다.
이 단계에서 API 이름·타입·schema·wire/storage 계약을 잠그고, 이후 B~H는 이 계약 위에만 구현한다.

## 1. 권장 crate 구조

    rust/stock-domain/
      src/
        lib.rs
        error.rs
        ids.rs
        numeric.rs
        time.rs
        market.rs
        family.rs
        quality.rs
        candidate.rs
        scenario.rs
        capital.rs
        execution.rs
        package.rs
        ipc_domain.rs
        arrow_schema.rs
        sqlite.rs
        lake.rs
      proto/
        stock_ipc.v1.proto
      migrations/
        lease.sql
        runtime.sql
        execution.sql
        human.sql
      tests/
        golden_*.rs

stock-domain은 network/filesystem/provider 호출을 하지 않는다.

## 2. typed ID 예시

    macro_rules! id_type {
        ($name:ident) => {
            #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
            #[serde(try_from = "String")]
            pub struct $name(String);

            impl TryFrom<String> for $name {
                type Error = DomainError;
                fn try_from(value: String) -> Result<Self, Self::Error> {
                    let v = value.trim();
                    if v.is_empty() || v.len() > 128 {
                        return Err(DomainError::InvalidId(stringify!($name)));
                    }
                    Ok(Self(v.to_owned()))
                }
            }
        }
    }

    id_type!(InstrumentId);
    id_type!(CandidateId);
    id_type!(ScenarioId);
    id_type!(IntentId);
    id_type!(OrderId);
    id_type!(PositionId);

문자열 ID를 raw String으로 execution path에 넘기지 않는다.

## 3. Fixed / Money target shape

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
    pub struct Fixed {
        raw: i64,
        scale: u8,
    }

    impl Fixed {
        pub fn new(raw: i64, scale: u8) -> Result<Self, DomainError> {
            if scale > 18 {
                return Err(DomainError::ScaleOutOfRange(scale));
            }
            Ok(Self { raw, scale })
        }
        pub fn raw(self) -> i64 { self.raw }
        pub fn scale(self) -> u8 { self.scale }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum Currency { KRW, USD }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Money {
        amount: Fixed,
        currency: Currency,
    }

    impl Money {
        pub fn checked_add(self, other: Self) -> Result<Self, DomainError> {
            if self.currency != other.currency {
                return Err(DomainError::CurrencyMismatch);
            }
            // scale normalization then checked arithmetic
            todo!("implementation only; no silent truncation")
        }
    }

실제 구현에서 todo!를 남기지 않는다. 위 todo는 예시 위치 표시다.

## 4. Pit4와 clock

    pub struct Pit4 {
        occurred_at_ns: i64,
        available_at_ns: i64,
        ingested_at_ns: i64,
        decision_at_ns: i64,
    }

생성 invariant:

    occurred <= available <= ingested <= decision

위반은 clamp가 아니라 error.

deadline/retry duration은 monotonic Instant.
PIT event timestamp는 wall clock이며 clock health와 별개로 기록한다.

## 5. OrderingKey

    pub struct OrderingKey {
        pub engine_delivery_seq: u64,
        pub priority_class: u8,
        pub source_seq: u64,
        pub stable_id: String,
    }

정렬:

    engine_delivery_seq
      -> priority_class
      -> source_seq
      -> stable_id

event timestamp로 causal order를 정렬하지 않는다.

## 6. Protobuf → Domain 변환

wire:

    message OrderIntent {
      string intent_id = 1;
      string account_id = 2;
      string market = 3;
      string instrument_id = 4;
      Side side = 5;
      Fixed qty = 6;
      optional Fixed limit_price = 7;
      Pit4 pit = 8;
      OrderingKey ordering = 9;
    }

consumer는 generated OrderIntent를 직접 쓰지 않고:

    impl TryFrom<ipc::OrderIntent> for ValidatedOrderIntent {
        type Error = DomainError;

        fn try_from(w: ipc::OrderIntent) -> Result<Self, Self::Error> {
            let side = Side::try_from(w.side)
                .map_err(|_| DomainError::UnknownEnum("Side"))?;
            if matches!(side, Side::Unspecified) {
                return Err(DomainError::UnknownEnum("Side"));
            }
            let qty = Qty::try_from(required(w.qty, "qty")?)?;
            if qty.is_zero_or_negative() {
                return Err(DomainError::InvalidQty);
            }
            Ok(Self {
                intent_id: IntentId::try_from(w.intent_id)?,
                account_id: AccountId::try_from(w.account_id)?,
                instrument_id: InstrumentId::try_from(w.instrument_id)?,
                side,
                qty,
                limit_price: w.limit_price.map(Price::try_from).transpose()?,
                pit: Pit4::try_from(required(w.pit, "pit")?)?,
                ordering: OrderingKey::try_from(required(w.ordering, "ordering")?)?,
            })
        }
    }

negative fixture 필수:
- empty id
- UNSPECIFIED enum
- missing nested
- invalid scale
- negative/zero qty
- malformed package hash
- invalid PIT ordering

## 7. SQLite single writer

외부에 Connection 공개 금지.

    pub struct WriterConnection {
        conn: rusqlite::Connection,
        token: u64,
        writer: WriterId,
    }

    impl WriterConnection {
        pub fn write_transaction<T>(
            &mut self,
            f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, DomainError>,
        ) -> Result<T, DomainError> {
            let tx = self.conn.transaction_with_behavior(
                rusqlite::TransactionBehavior::Immediate
            )?;
            assert_current_lease(&tx, self.writer, self.token)?;
            let out = f(&tx)?;
            tx.commit()?;
            Ok(out)
        }
    }

lease row:
- lease_id
- writer
- pid
- lease_token
- acquired_at_unix_s
- heartbeat_unix_s

stale writer가 raw SQL write를 할 API를 제공하지 않는다.

## 8. SQLite durability

권장:
- runtime.sqlite: WAL + synchronous=NORMAL
- human.sqlite: WAL + NORMAL
- execution.sqlite: WAL + FULL 기본, 실제 benchmark 후 변경 가능

단 실행 DB에서 FULL→NORMAL 변경은 acceptance/evidence 없이 금지.

## 9. Arrow schema

bars:
- instrument_id UTF8 non-null
- market enum/code non-null
- ts_ns i64
- OHLC raw i64
- price_scale u8
- volume i64
- turnover nullable
- available_at_ns
- quality
- source_id
- revision

feature:
단일 Float64 하나로 모든 의미를 표현하지 않는다.
FeatureRegistry의 value_kind에 맞춰:
- ratio/stat/prob -> f64
- price/money/qty -> raw + scale
를 사용한다.

## 10. Lake path

directory partition은 고카디널리티 symbol을 피한다.

권장 broad D1:

    data/lake/canonical/bars/
      market=KR/
        tf=D1/
          date=2026-09-20/
            part-0000.parquet

intraday:

    market=KR/tf=M1/date=2026-09-20/bucket=03/part-...

instrument_id는 column/predicate pushdown 대상으로 둔다.

## 11. Schema conformance

machine-readable registry와 Rust enum을 3방향 대조:

    assert_eq!(abi_timeframes(), Timeframe::ALL);
    assert_eq!(package_schema_timeframes(), abi_timeframes());

같은 검사를 family, quality, authority, trigger, execution_mode에도 적용.

## 12. Acceptance

반드시 실행:
- cargo build --workspace
- cargo test --workspace
- cargo clippy --workspace --all-targets -- -D warnings
- cargo fmt --all --check
- maturin develop --release
- test_stockcore_conformance
- schema meta validation
- DDL ↔ ABI column conformance

## 금지

- raw prost struct를 state machine에 전달
- pub Connection
- price/qty/money f64
- schema에 enum을 중복 선언하고 cross-check 안 함
- unknown field silently ignore
- unsupported timeframe을 string으로 통과
