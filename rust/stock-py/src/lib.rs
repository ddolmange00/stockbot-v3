//! `stockcore` — PyO3 binding for `stock-domain`, `stock-data`, `stock-strategy`.
//!
//! 계산 의미의 정본은 Rust 쪽 crate 다(`ARCHITECTURE.md` §2-b). 이 crate 는 규칙을
//! 다시 구현하지 않고 노출만 한다. 여기서 값을 계산하거나 기본값을 채우면 안 된다 —
//! `DomainError` 는 전부 `ValueError` 로 올린다(UNKNOWN 을 정상값으로 위장 금지).
//!
//! 계약 선언은 crate 마다 자기 `abi::contract_items` 하나이고, 이 crate 는 그것을 합집합으로만
//! 노출한다([`CONTRACT_CRATES`]) — 합치는 규칙이 한 곳에 있어야 중복 선언이 드러난다.

mod kernel;
// `stock-lake` 바인딩. 모듈 이름이 `lake` 가 아닌 이유는 이 파일이 계약 쪽
// `stock_domain::lake`(파티션 규칙)를 같은 이름으로 쓰고 있기 때문이다.
mod lake_io;
// 분석 lake(`stock-analysis`) 바인딩 — 종목분석 심층 문서 저장소.
mod analysis_io;
// 봉 적재 계산(`stock_data::bars_ingest`)·KR 시장 파생(`stock_data::kr_derive`) 바인딩(STR-25 S6).
mod bars_io;
// 일봉 패널(lake D1 → 열)·시장 폭 바인딩 — 일자별 JSON 원장을 대체한 판독기.
mod panel_io;
// 행 병합(events·features·SEC·DART 재무)·일 적재 파티션 판독 바인딩(CLEAN-4).
mod merge_io;
// Canonical rows: read -> merge -> commit in one call (lead 46 2026-10-13 memory inventory #3).
mod rows_commit;
// Kernel-merged rows (events, SEC events, DART fundamentals): read -> merge -> commit in one call (#3).
mod merge_commit;
// The corporate-action ledger: every committed partition of a market -> merge -> commit (#20).
mod actions_commit;
// 분석 lake 참조(instrument_reference) — KR 보드 소속·시총 판독과 스테이징 적재(CLEAN-5).
mod reference_io;
// 분석 lake 의 core 스크린(core_screen.v1 + core_screen_rows.v1) — 일자별 JSON 파일을 대체(CLEAN-5).
mod screen_io;
// features 파티션을 행이 아니라 날짜로(메모리 인벤토리 #18 data_completeness, 리드 2026-10-14).
mod features_days;

use std::collections::BTreeMap;
use std::collections::HashMap;

use arrow::datatypes::{DataType, Schema};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use stock_domain::abi::{ABI_VERSION, SemanticAbiV1, contract_items as domain_contract_items};
use stock_domain::arrow_schema::{
    Timeframe, bars_schema, bars_schema_v2, candidates_schema, decisions_schema, features_schema,
};
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::data_role::{DataAuthority, DataTrigger};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::entry::EntryState;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::family::Family;
use stock_domain::feature::FeatureValueKind;
use stock_domain::fingerprint::compute as domain_fingerprint;
use stock_domain::human::HumanCommandState;
use stock_domain::lake;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, MAX_SCALE, RoundMode};
use stock_domain::package::{
    NORMALIZER_VERSION, normalize_source as domain_normalize, package_hash as domain_hash,
};
use stock_domain::quality::Quality;
use stock_domain::reconcile::ReconcileState;
use stock_domain::reservation::{ReservationClass, ReservationSagaState};
use stock_domain::scenario::ScenarioRevisionKind;
use stock_domain::schema_status::ContractItem;
use stock_domain::time::Clock;
use stock_lake::schema as lake_schema;
use stock_strategy::abi::contract_items as strategy_contract_items;

/// Semantic ABI v1 필드 순서 — `SemanticAbiV1` 선언 순서와 같아야 fingerprint 가 재현된다.
const ABI_FIELDS: [&str; 15] = [
    "schema_version",
    "strategy_id",
    "strategy_version",
    "grammar_version",
    "feature_contract_version",
    "scenario_factory_version",
    "pm_policy_version",
    "capital_policy_compatibility",
    "execution_semantics_version",
    "unknown_policy",
    "numeric_semantics",
    "time_semantics",
    "ordering_key_spec",
    "family_classifier_version",
    "transition_commit_policy_version",
];

fn to_py_err<E: std::fmt::Display>(err: E) -> PyErr {
    PyValueError::new_err(err.to_string())
}

fn take(abi: &HashMap<String, String>, key: &str) -> PyResult<String> {
    abi.get(key)
        .cloned()
        .ok_or_else(|| PyValueError::new_err(format!("semantic ABI 필드 누락: {key}")))
}

#[pyfunction]
fn abi_version() -> &'static str {
    ABI_VERSION
}

#[pyfunction]
fn families() -> Vec<String> {
    Family::ALL.iter().map(|f| f.to_string()).collect()
}

#[pyfunction]
fn qualities() -> Vec<String> {
    Quality::ALL.iter().map(|q| q.to_string()).collect()
}

/// `enum_values` 가 아는 계약 항목 id 전부(선언 순서).
///
/// 단방향 대조로는 스키마에만 있고 런타임에 없는 enum 만 잡힌다 — 런타임이 노출하는데 스키마에
/// 등재되지 않은 enum 은 계약 SSOT 누락이므로 목록 자체를 내보내 양방향으로 대조한다.
const ENUM_ITEM_IDS: [&str; 19] = [
    "family.enum",
    "quality.enum",
    "discovery_axis.enum",
    "data_authority.enum",
    "data_trigger.enum",
    "candidate.fsm",
    "entry.fsm",
    "execution.fsm",
    "reconcile.fsm",
    "exec_mode",
    "clock.enum",
    "market.enum",
    "timeframe.enum",
    "human_command.fsm",
    "candidate.terminal_reason.enum",
    "feature.value_kind.enum",
    "scenario.revision_kind.enum",
    "capital.reservation_class",
    "capital.reservation_saga",
];

/// [`ENUM_ITEM_IDS`] 그대로. conformance 가 schema ↔ runtime 을 양방향으로 대조한다.
#[pyfunction]
fn enum_item_ids() -> Vec<String> {
    ENUM_ITEM_IDS.iter().map(|id| (*id).to_string()).collect()
}

/// 계약 enum 의 `code()` 목록을 schema item id 로 조회한다. 미지의 id 는 오류(빈 목록 폴백 금지).
#[pyfunction]
fn enum_values(item_id: &str) -> PyResult<Vec<String>> {
    fn codes<T: std::fmt::Display + Copy>(all: &[T]) -> Vec<String> {
        all.iter().map(|v| v.to_string()).collect()
    }
    let values = match item_id {
        "family.enum" => codes(&Family::ALL),
        "quality.enum" => codes(&Quality::ALL),
        "discovery_axis.enum" => codes(&DiscoveryAxis::ALL),
        "data_authority.enum" => codes(&DataAuthority::ALL),
        "data_trigger.enum" => codes(&DataTrigger::ALL),
        "candidate.fsm" => codes(&CandidateState::ALL),
        "entry.fsm" => codes(&EntryState::ALL),
        "execution.fsm" => codes(&OrderState::ALL),
        "reconcile.fsm" => codes(&ReconcileState::ALL),
        "exec_mode" => codes(&ExecutionMode::ALL),
        "clock.enum" => codes(&Clock::ALL),
        "market.enum" => codes(&MarketId::ALL),
        "timeframe.enum" => codes(&Timeframe::ALL),
        "human_command.fsm" => codes(&HumanCommandState::ALL),
        "candidate.terminal_reason.enum" => codes(&CandidateTerminalReason::ALL),
        "feature.value_kind.enum" => codes(&FeatureValueKind::ALL),
        "scenario.revision_kind.enum" => codes(&ScenarioRevisionKind::ALL),
        "capital.reservation_class" => codes(&ReservationClass::ALL),
        "capital.reservation_saga" => codes(&ReservationSagaState::ALL),
        other => {
            return Err(PyValueError::new_err(format!(
                "enum 계약 항목이 아님: {other}"
            )));
        }
    };
    Ok(values)
}

/// 한 crate 의 계약 선언 = (crate 이름, 그 crate 의 `abi::contract_items`).
type ContractSource = (&'static str, fn() -> Vec<ContractItem>);

/// 합집합의 한 행 = (선언한 crate 이름, 항목).
type OwnedContractItem = (&'static str, ContractItem);

/// 계약 id 를 선언하는 crate 목록. 한 crate 가 자기 계약만 선언하고 합집합은 여기서만 만든다 —
/// 새 crate(`stock-lake`·`stock-feed` …)는 자기 `abi::contract_items` 를 두고 이 배열에 한 줄을 더한다.
const CONTRACT_CRATES: [ContractSource; 2] = [
    ("stock-domain", domain_contract_items),
    ("stock-strategy", strategy_contract_items),
];

/// crate 별 선언을 id 순 합집합으로 모은다(중복 없음, 정렬됨).
///
/// 같은 id 를 두 crate 가 선언하면 계약 SSOT 가 갈라진 것이다. 빌드 오류로 막을 수 없는
/// 조건이므로 `ValueError` 로 올려 conformance 테스트가 잡게 한다 — 조용히 하나를 이기게 두면
/// 어느 crate 가 그 계약의 주인인지 런타임이 거짓을 말하게 된다.
fn merged_contract_items() -> PyResult<BTreeMap<&'static str, OwnedContractItem>> {
    let mut merged: BTreeMap<&'static str, OwnedContractItem> = BTreeMap::new();
    for (crate_name, items) in CONTRACT_CRATES {
        for item in items() {
            if let Some((owner, _)) = merged.get(item.id) {
                return Err(PyValueError::new_err(format!(
                    "계약 id 를 두 crate 가 동시에 선언: {} ({owner} · {crate_name})",
                    item.id
                )));
            }
            merged.insert(item.id, (crate_name, item));
        }
    }
    Ok(merged)
}

#[pyfunction]
fn contract_items() -> PyResult<Vec<BTreeMap<String, String>>> {
    Ok(merged_contract_items()?
        .into_values()
        .map(|(_, item)| {
            BTreeMap::from([
                ("id".to_string(), item.id.to_string()),
                ("status".to_string(), item.status.to_string()),
            ])
        })
        .collect())
}

/// `contract_items()` 와 같은 합집합에 선언 crate 를 붙인 것. 행 순서·id·status 는 동일하다.
///
/// 어느 계약을 어느 crate 가 구현했는지는 추적행렬(`contract_trace.v1.json` 의 `crate` 필드)이
/// 심볼을 찾는 경로이기도 해서, 런타임이 같은 사실을 말할 수 있어야 대조가 성립한다.
#[pyfunction]
fn contract_items_by_crate() -> PyResult<Vec<BTreeMap<String, String>>> {
    Ok(merged_contract_items()?
        .into_values()
        .map(|(crate_name, item)| {
            BTreeMap::from([
                ("id".to_string(), item.id.to_string()),
                ("status".to_string(), item.status.to_string()),
                ("crate".to_string(), crate_name.to_string()),
            ])
        })
        .collect())
}

#[pyfunction]
fn fingerprint(abi: HashMap<String, String>, data_revision: &str) -> PyResult<String> {
    for key in abi.keys() {
        if !ABI_FIELDS.contains(&key.as_str()) {
            return Err(PyValueError::new_err(format!(
                "semantic ABI 에 없는 필드: {key}"
            )));
        }
    }
    let value = SemanticAbiV1 {
        schema_version: take(&abi, "schema_version")?,
        strategy_id: take(&abi, "strategy_id")?,
        strategy_version: take(&abi, "strategy_version")?,
        grammar_version: take(&abi, "grammar_version")?,
        feature_contract_version: take(&abi, "feature_contract_version")?,
        scenario_factory_version: take(&abi, "scenario_factory_version")?,
        pm_policy_version: take(&abi, "pm_policy_version")?,
        capital_policy_compatibility: take(&abi, "capital_policy_compatibility")?,
        execution_semantics_version: take(&abi, "execution_semantics_version")?,
        unknown_policy: take(&abi, "unknown_policy")?,
        numeric_semantics: take(&abi, "numeric_semantics")?,
        time_semantics: take(&abi, "time_semantics")?,
        ordering_key_spec: take(&abi, "ordering_key_spec")?,
        family_classifier_version: take(&abi, "family_classifier_version")?,
        transition_commit_policy_version: take(&abi, "transition_commit_policy_version")?,
    };
    Ok(domain_fingerprint(&value, data_revision))
}

#[pyfunction]
fn normalize_source(toml_text: &str) -> PyResult<String> {
    domain_normalize(toml_text).map_err(to_py_err)
}

#[pyfunction]
fn package_hash(
    normalized_source: &str,
    deps: Vec<(String, String)>,
    compiler_version: &str,
) -> String {
    domain_hash(normalized_source, &deps, compiler_version)
}

/// `package_hash` 입력에 섞여 들어가는 정규화기 판본. 정규화 규칙이 바뀌면 이 값이 바뀌어
/// 예전 해시와 새 해시가 구분된다(같은 source 가 조용히 다른 정규화로 같은 해시를 갖는 사고 방지).
#[pyfunction]
fn normalizer_version() -> &'static str {
    NORMALIZER_VERSION
}

/// 고정소수점 `scale` 의 계약 상한. 스키마 `numeric.fixed.max_scale` 와 같은 값이어야 한다.
#[pyfunction]
fn max_scale() -> u8 {
    MAX_SCALE
}

#[pyfunction]
fn round_to_tick(raw: i64, scale: i64, tick_raw: i64, mode: &str) -> PyResult<i64> {
    let scale = u8::try_from(scale)
        .map_err(|_| PyValueError::new_err(format!("scale 범위 밖(0..={MAX_SCALE}): {scale}")))?;
    let mode = match mode {
        "DOWN" => RoundMode::Down,
        "UP" => RoundMode::Up,
        "NEAREST" => RoundMode::Nearest,
        other => {
            return Err(PyValueError::new_err(format!(
                "알 수 없는 RoundMode: {other} (DOWN|UP|NEAREST)"
            )));
        }
    };
    // 구조체 리터럴이 아니라 검증 생성자로만 만든다 — scale 상한을 우회할 수 없어야 한다.
    let rounded = Fixed::new(raw, scale)
        .map_err(to_py_err)?
        .round_to_tick(tick_raw, mode)
        .map_err(to_py_err)?;
    Ok(rounded.raw())
}

/// Arrow `DataType` → 계약 문자열. 계약이 허용한 8종만 통과시킨다 — `Debug` 출력을 쓰면
/// arrow 가 표현을 바꿀 때 계약 문자열이 조용히 따라 바뀌고, 새 타입이 검증 없이 스며든다.
fn data_type_code(data_type: &DataType) -> PyResult<&'static str> {
    Ok(match data_type {
        DataType::Utf8 => "Utf8",
        DataType::Int64 => "Int64",
        DataType::Int32 => "Int32",
        DataType::UInt8 => "UInt8",
        DataType::UInt32 => "UInt32",
        DataType::UInt64 => "UInt64",
        DataType::Float64 => "Float64",
        DataType::Boolean => "Boolean",
        other => {
            return Err(PyValueError::new_err(format!(
                "계약에 없는 Arrow DataType: {other:?}"
            )));
        }
    })
}

/// arrow `Schema` 를 그대로 직렬화하지 않고 이름·타입·nullable 만 내보낸다.
/// pyarrow 로의 직접 변환은 S8 B 의 C Data Interface 몫이다(`ARCHITECTURE.md` §2-b).
fn schema_json(schema: &Schema, head_key: &str, head_value: &str) -> PyResult<String> {
    let mut fields = Vec::with_capacity(schema.fields().len());
    for field in schema.fields() {
        fields.push(serde_json::json!({
            "name": field.name(),
            "data_type": data_type_code(field.data_type())?,
            "nullable": field.is_nullable(),
        }));
    }
    // metadata 는 HashMap 이라 순서가 실행마다 달라진다 — 정렬해서 내보내야 출력이 결정론적이다.
    let metadata: BTreeMap<&str, &str> = schema
        .metadata()
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let mut payload = serde_json::Map::new();
    payload.insert(head_key.to_string(), serde_json::Value::from(head_value));
    payload.insert("fields".to_string(), serde_json::Value::Array(fields));
    payload.insert(
        "metadata".to_string(),
        serde_json::to_value(metadata).map_err(to_py_err)?,
    );
    serde_json::to_string(&serde_json::Value::Object(payload)).map_err(to_py_err)
}

/// 계약 항목 id 로 Arrow schema 를 조회한다(`arrow.bars` 는 D1 대표 판본).
#[pyfunction]
fn arrow_schema_json(item_id: &str) -> PyResult<String> {
    let schema = match item_id {
        "arrow.bars" => bars_schema(Timeframe::D1),
        "arrow.features" => features_schema(),
        "arrow.candidates" => candidates_schema(),
        "arrow.decisions" => decisions_schema(),
        other => {
            return Err(PyValueError::new_err(format!(
                "arrow schema 계약 항목이 아님: {other}"
            )));
        }
    };
    schema_json(&schema, "item_id", item_id)
}

/// bars Arrow schema 를 주기별로 낸다. `schema_version` 기본값 = `bars.v1`.
///
/// `bars.v2` 는 v1 + `ingested_at_ns`(Int64 NOT NULL, 행이 우리에게 도달한 시각) 이고
/// 두 판본은 공존한다 — 이미 커밋된 파티션은 자기 판본을 유지한다(`DELIVERY_REPLAY`,
/// `STRATEGY.md` §3-6). 기본값을 v2 로 올리지 않는 이유: `lake_commit_bars` 의 행 dict 계약이
/// v1 14 열이고, 판본은 쓰는 쪽이 명시해야 조용히 열이 바뀌지 않는다.
#[pyfunction]
#[pyo3(signature = (tf, *, schema_version=None))]
fn bars_schema_json(tf: &str, schema_version: Option<&str>) -> PyResult<String> {
    let timeframe = Timeframe::from_code(tf).map_err(to_py_err)?;
    let version = schema_version.unwrap_or(lake_schema::BARS_V1);
    let schema = match version {
        lake_schema::BARS_V1 => bars_schema(timeframe),
        lake_schema::BARS_V2 => bars_schema_v2(timeframe),
        other => {
            return Err(PyValueError::new_err(format!(
                "bars schema 판본이 아님: {other}"
            )));
        }
    };
    schema_json(&schema, "timeframe", tf)
}

/// lake 파티션 경로(`lake.layout` 계약). symbol 디렉터리는 없다 — 규칙은 stock-domain 이 소유한다.
#[pyfunction]
fn bars_partition(market: &str, tf: &str, date_iso: &str) -> PyResult<String> {
    let market = MarketId::from_code(market).map_err(to_py_err)?;
    let tf = Timeframe::from_code(tf).map_err(to_py_err)?;
    lake::bars_partition(market, tf, date_iso).map_err(to_py_err)
}

/// `serde_json` 의 compact 직렬화 — lake 가 payload 열을 대조하는 정본 형태
/// (`stock_lake::schema`: 파싱한 값을 다시 쓴 문자열과 같아야 한다). Python `json.dumps` 는 일부
/// 실수를 다르게 쓴다(`3.125e-05` ↔ `0.00003125`, 1e-5 ≤ |x| < 1e-4 등) — 정본 JSON 을 쓰는
/// Python 쪽(`stockbot_io.normalize.events.canonical_json`)은 이 함수를 거쳐 두 구현이 갈리지 않는다.
#[pyfunction]
fn canonical_json(text: &str) -> PyResult<String> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| PyValueError::new_err(format!("canonical_json: not JSON: {error}")))?;
    serde_json::to_string(&value)
        .map_err(|error| PyValueError::new_err(format!("canonical_json: {error}")))
}

/// 연장 시간(장전·장후) 분봉의 lake 파티션 경로(`stock_domain::lake::bars_ext_partition`) —
/// `bars` 와 다른 dataset(`bars_ext`)이다. intraday timeframe 만.
#[pyfunction]
fn bars_ext_partition(market: &str, tf: &str, date_iso: &str) -> PyResult<String> {
    let market = MarketId::from_code(market).map_err(to_py_err)?;
    let tf = Timeframe::from_code(tf).map_err(to_py_err)?;
    lake::bars_ext_partition(market, tf, date_iso).map_err(to_py_err)
}

/// 분봉 **시작** 라벨(현지 `HHMMSS`)이 속한 장(`stock_data::volume_basis::minute_session`):
/// `"PRE"` · `"REGULAR"` · `"AFTER"`, 어느 장도 아니면 `None`. `close_hhmmss` = 그날 정규장 마감
/// (달력의 것 — US `160000`/조기 `130000`, KR `153000`). 마감 분은 정규장이다(KR 15:30 종가 단일가,
/// US 16:00:00 종가 크로스).
#[pyfunction]
fn minute_session(market: &str, hhmmss: &str, close_hhmmss: &str) -> PyResult<Option<String>> {
    let market = MarketId::from_code(market).map_err(to_py_err)?;
    let seconds = |label: &str, name: &str| -> PyResult<u32> {
        let ok = label.len() == 6 && label.bytes().all(|b| b.is_ascii_digit());
        let value = |range: std::ops::Range<usize>| label[range].parse::<u32>().unwrap_or(99);
        if !ok || value(0..2) > 23 || value(2..4) > 59 || value(4..6) > 59 {
            return Err(PyValueError::new_err(format!(
                "{name} {label:?} 는 HHMMSS 가 아니다"
            )));
        }
        Ok(value(0..2) * 3600 + value(2..4) * 60 + value(4..6))
    };
    let start = seconds(hhmmss, "hhmmss")?;
    let close = seconds(close_hhmmss, "close_hhmmss")?;
    if close % 60 != 0 {
        return Err(PyValueError::new_err(format!(
            "close_hhmmss {close_hhmmss:?} 는 분 경계가 아니다"
        )));
    }
    let close = stock_data::calendar::session::LocalMinute::new(
        u8::try_from(close / 3600).unwrap_or(u8::MAX),
        u8::try_from(close % 3600 / 60).unwrap_or(u8::MAX),
    )
    .map_err(to_py_err)?;
    Ok(
        stock_data::volume_basis::minute_session(market, start, close)
            .map(|session| session.code().to_string()),
    )
}

/// `(market, source_id)` 행의 거래량이 무엇을 세는가(`stock_data::volume_basis::volume_basis`):
/// `"EXCHANGE_PRINTS_ONLY"`(거래소 체결만, 장외 TRF 없음) · `"CONSOLIDATED"`(통합 테이프),
/// 명시되지 않았으면 `None`(가정하지 않는다).
#[pyfunction]
fn volume_basis(market: &str, source_id: &str) -> PyResult<Option<&'static str>> {
    let market = MarketId::from_code(market).map_err(to_py_err)?;
    Ok(stock_data::volume_basis::volume_basis(market, source_id).map(|basis| basis.code()))
}

/// reader 가 bar 행을 받아들일 품질(`stock_data::volume_basis::effective_bar_quality`): US
/// `kis-rest`·`kis_overseas_minute` 행은 라벨이 아니라 값으로(거래대금이 봉 안 = `HEALTHY`, 아니면
/// `DEGRADED`) — 2026-10-05 전의 일괄 `DEGRADED` 행과 새 행을 같게 읽는다. 다른 행은 라벨 그대로.
/// 가격·거래대금 = 행의 `price_scale` 틱.
#[pyfunction]
#[pyo3(signature = (market, source_id, label, low, high, volume, turnover))]
fn effective_bar_quality(
    market: &str,
    source_id: &str,
    label: &str,
    low: i64,
    high: i64,
    volume: i64,
    turnover: Option<i64>,
) -> PyResult<&'static str> {
    let market = MarketId::from_code(market).map_err(to_py_err)?;
    let label = stock_domain::quality::Quality::from_code(label).map_err(to_py_err)?;
    Ok(stock_data::volume_basis::effective_bar_quality(
        market, source_id, label, low, high, volume, turnover,
    )
    .code())
}

/// tf 별 파티션 기간(`lake.layout` 계약) = `{grain, label, segment}`.
///
/// 입력은 언제나 거래일(`YYYY-MM-DD`)이고 절삭은 stock-domain 이 한다 — Python 이 문자열을
/// 자르면 같은 규칙이 두 곳에 생긴다. intraday = `DAY`/`date=…` · D1 = `MONTH`/`period=YYYY-MM` ·
/// W1 = `YEAR`/`period=YYYY`.
#[pyfunction]
fn bars_period(tf: &str, date_iso: &str) -> PyResult<BTreeMap<String, String>> {
    let tf = Timeframe::from_code(tf).map_err(to_py_err)?;
    let period = lake::bars_period(tf, date_iso).map_err(to_py_err)?;
    Ok(BTreeMap::from([
        ("grain".to_string(), period.grain.code().to_string()),
        ("label".to_string(), period.label.clone()),
        ("segment".to_string(), period.segment()),
    ]))
}

/// intraday 기본 버킷 파티션(`bucket = fnv1a64(instrument_id) % buckets`).
///
/// 저빈도 tf(D1·W1)는 이미 기간 파티션 하나라 버킷 요청이 `ValueError` 다.
#[pyfunction]
fn bars_partition_bucketed(
    market: &str,
    tf: &str,
    date_iso: &str,
    instrument_id: &str,
    buckets: u16,
) -> PyResult<String> {
    let market = MarketId::from_code(market).map_err(to_py_err)?;
    let tf = Timeframe::from_code(tf).map_err(to_py_err)?;
    lake::bars_partition_bucketed(market, tf, date_iso, instrument_id, buckets).map_err(to_py_err)
}

/// `candidate_id` 를 identity 6요소로 분해한다(`candidate.identity` 계약).
///
/// 분해 규칙은 stock-domain 이 소유한다 — 여기서 문자열을 자르면 두 곳이 갈라진다.
/// 정규 표기가 아닌 id 는 오류다(부분 파싱해서 넘기지 않는다).
#[pyfunction]
fn candidate_id_parts(candidate_id: &str) -> PyResult<BTreeMap<String, String>> {
    let parsed = CandidateId::parse(candidate_id).map_err(to_py_err)?;
    Ok(BTreeMap::from([
        (
            "instrument_id".to_string(),
            parsed.instrument_id().to_string(),
        ),
        ("strategy_id".to_string(), parsed.strategy_id().to_string()),
        (
            "strategy_version".to_string(),
            parsed.strategy_version().to_string(),
        ),
        (
            "structural_scope".to_string(),
            parsed.structural_scope().to_string(),
        ),
        ("horizon".to_string(), parsed.horizon().to_string()),
        (
            "discovery_epoch".to_string(),
            parsed.discovery_epoch().to_string(),
        ),
    ]))
}

#[pyfunction]
fn lake_constants() -> BTreeMap<String, u64> {
    BTreeMap::from([
        (
            "intraday_default_buckets".to_string(),
            u64::from(lake::INTRADAY_DEFAULT_BUCKETS),
        ),
        ("max_buckets".to_string(), u64::from(lake::MAX_BUCKETS)),
        (
            "target_row_group_rows".to_string(),
            lake::TARGET_ROW_GROUP_ROWS as u64,
        ),
        ("min_file_bytes".to_string(), lake::MIN_FILE_BYTES),
    ])
}

#[pymodule]
fn stockcore(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(abi_version, m)?)?;
    m.add_function(wrap_pyfunction!(families, m)?)?;
    m.add_function(wrap_pyfunction!(qualities, m)?)?;
    m.add_function(wrap_pyfunction!(enum_values, m)?)?;
    m.add_function(wrap_pyfunction!(enum_item_ids, m)?)?;
    m.add_function(wrap_pyfunction!(contract_items, m)?)?;
    m.add_function(wrap_pyfunction!(contract_items_by_crate, m)?)?;
    m.add_function(wrap_pyfunction!(candidate_id_parts, m)?)?;
    m.add_function(wrap_pyfunction!(bars_partition, m)?)?;
    m.add_function(wrap_pyfunction!(bars_ext_partition, m)?)?;
    m.add_function(wrap_pyfunction!(canonical_json, m)?)?;
    m.add_function(wrap_pyfunction!(minute_session, m)?)?;
    m.add_function(wrap_pyfunction!(volume_basis, m)?)?;
    m.add_function(wrap_pyfunction!(effective_bar_quality, m)?)?;
    m.add_function(wrap_pyfunction!(bars_period, m)?)?;
    m.add_function(wrap_pyfunction!(bars_partition_bucketed, m)?)?;
    m.add_function(wrap_pyfunction!(lake_constants, m)?)?;
    m.add_function(wrap_pyfunction!(fingerprint, m)?)?;
    m.add_function(wrap_pyfunction!(normalize_source, m)?)?;
    m.add_function(wrap_pyfunction!(package_hash, m)?)?;
    m.add_function(wrap_pyfunction!(normalizer_version, m)?)?;
    m.add_function(wrap_pyfunction!(max_scale, m)?)?;
    m.add_function(wrap_pyfunction!(round_to_tick, m)?)?;
    m.add_function(wrap_pyfunction!(arrow_schema_json, m)?)?;
    m.add_function(wrap_pyfunction!(bars_schema_json, m)?)?;
    kernel::register(m)?;
    lake_io::register(m)?;
    analysis_io::register(m)?;
    bars_io::register(m)?;
    panel_io::register(m)?;
    merge_io::register(m)?;
    rows_commit::register(m)?;
    merge_commit::register(m)?;
    actions_commit::register(m)?;
    reference_io::register(m)?;
    screen_io::register(m)?;
    features_days::register(m)?;
    Ok(())
}
