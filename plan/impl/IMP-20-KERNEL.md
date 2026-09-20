# IMP-20-KERNEL — PURE KERNEL 구현 사양

## 목적

기존 Python의 순수 계산을 Rust로 옮기되 의미를 바꾸지 않는다.
이 단계는 전략 판단·broker·provider I/O를 만들지 않는다.

## 1. stock-data 구조

    rust/stock-data/src/
      bar.rs
      resample.rs
      quality.rs
      indicators/
      structure/
      calendar/
      session/
      cost/
      feature_registry.rs

각 module은 가능한 한 input slice → output 값의 pure function.

## 2. pure 함수 예시

    pub fn true_range(prev_close: Price, bar: &Bar) -> Result<PriceDelta, MathError> {
        // checked fixed-point arithmetic only
    }

    pub fn rolling_atr(
        bars: &[Bar],
        window: usize,
    ) -> Result<Option<PriceDelta>, FeatureError> {
        if bars.len() < window + 1 {
            return Ok(None); // quality = MISSING_WARMUP at caller
        }
        ...
    }

None을 0으로 바꾸지 않는다.

## 3. feature output

    pub enum FeatureValue {
        Ratio(f64),
        Stat(f64),
        Probability(Prob),
        Price(Price),
        Money(Money),
        Qty(Qty),
    }

    pub struct FeatureDatum {
        pub feature_id: FeatureId,
        pub feature_version: SemVer,
        pub value: Option<FeatureValue>,
        pub quality: Quality,
        pub available_at_ns: i64,
        pub sample_n: Option<u32>,
        pub source_revision: RevisionId,
    }

## 4. FeatureRegistry

    pub struct FeatureSpec {
        pub id: FeatureId,
        pub version: SemVer,
        pub kind: FeatureValueKind,
        pub unit: Unit,
        pub timeframe: Timeframe,
        pub min_observations: u32,
        pub min_sessions: u32,
        pub producer_version: SemVer,
        pub max_staleness_ms: u64,
    }

compile/runtime은 registry를 SSOT로 사용.
문서에만 있는 feature 금지.

## 5. warmup

잘못된 예:

    value = sma(&bars).unwrap_or(0.0)

정상:

    match sma(&bars, 60)? {
        Some(v) => FeatureDatum::healthy(v),
        None => FeatureDatum::missing(Quality::MissingWarmup),
    }

## 6. resample

ResampleSpec:

    pub struct ResampleSpec {
        pub source_tf: Timeframe,
        pub target_tf: Timeframe,
        pub session_policy: SessionPolicy,
        pub interval_closed: IntervalClosed,
        pub label: BarLabel,
        pub late_tick_grace_ms: u64,
    }

규칙:
- no trade와 missing feed 구분
- finalized bar revision 가능 여부 명시
- auction/after-hours 포함 여부 명시
- native vs resampled source 하나만 SSOT

## 7. calendar/session

session 로직에 하드코딩 "09:00" 금지.

    pub trait MarketCalendar {
        fn session_state(&self, at: UtcInstant) -> SessionState;
        fn trading_day(&self, at: UtcInstant) -> Option<TradingDay>;
        fn revision(&self) -> CalendarRevision;
    }

SessionState:
- PreOpen
- OpenAuction
- Regular
- CloseAuction
- AfterHours
- Closed
- Halted

US DST/early-close fixture 필수.

## 8. cost kernel

    pub struct CostModel {
        pub version: CostModelVersion,
        pub commission: FeeSchedule,
        pub tax: TaxSchedule,
        pub exchange_fee: FeeSchedule,
        pub slippage: SlippageModelRef,
        pub effective_from: Date,
    }

현재 수수료를 과거 거래에 덮어쓰지 않는다.

## 9. 구조 계산

structure kernel은 network/time-now 사용 금지.

예:

    pub fn swing_points(bars: &[Bar], spec: SwingSpec) -> Vec<SwingPoint>
    pub fn support_zones(swings: &[SwingPoint], spec: ZoneSpec) -> Vec<Zone>

결과에:
- input_revision
- feature_version
- timeframe
를 연결.

## 10. PyO3

Python은 Rust 계산을 호출한다.

    #[pyfunction]
    fn compute_atr_py(
        py_bars: Bound<'_, PyAny>,
        window: usize,
    ) -> PyResult<PyObject> {
        let bars = arrow_from_pyarrow(py_bars)?;
        let out = compute_atr(&bars, window).map_err(to_py_err)?;
        to_pyarrow(out)
    }

대형 frame은 Python object row loop로 변환하지 않는다.

## 11. parity fixture

fixture는 Python 구현 출력만 gold로 삼지 않는다.

3중:
1. 손계산 작은 fixture
2. 현 Python parity
3. Rust property/adversarial

예:
- 5개 bar ATR 손계산
- split-adjusted bar
- session boundary
- missing volume
- NaN provider raw reject

## 12. performance fixture

대표:
- 8,500 symbols × D1 1년
- 500 WARM candidates
- 50 HOT symbols

측정:
- wall time
- p95
- peak RSS
- allocation bytes

## Acceptance

- 정수/틱 결과 exact match
- f64 통계 explicit tolerance
- look-ahead fixture PASS
- warmup quality 정확
- Python 신규 계산 로직 0
- PyO3 parity PASS
- benchmark evidence 저장

## 금지

- provider 호출
- strategy family 판단
- capital sizing
- filesystem path 하드코딩
- pandas core 계산
- f64 가격
