//! `stockbot/analysis/financial_comparison.py` `build_financial_comparison(analysis)` — the fiscal
//! quarters, TTM and same-period cash conversion of the stored financial periods, per statement
//! scope and currency, each number traced to the original period amounts it adds (research only;
//! the stored facts are not changed).
//!
//! A quarter's amount is the declared 3-month value, a Q1 year-to-date identity, a year-to-date
//! difference against the compatible previous quarter, or Q4 = annual − Q3 YTD / − the first three
//! quarters; amounts are scaled by the period's declared unit and added with `math.fsum`
//! ([`stock_data::quant::numeric::fsum`]), so every computed value is a float while the input
//! receipts keep the stored numbers as they are (`int` or `float`).

use std::collections::{BTreeMap, HashMap};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use stock_data::quant::numeric::fsum;

use super::{PyNum, field, items, num, object, py_str, raw, text, truthy};
use crate::error::{Result, invalid};
use crate::py_compat::{Dumps, Layout, PyValue};

/// `RULE_VERSION` — no period carries a flow receipt.
pub const RULE_VERSION: &str = "financial-comparison.v1.fiscal_flow_receipts";
/// `FIELD_RULE_VERSION` — some period carries a flow receipt.
pub const FIELD_RULE_VERSION: &str = "financial-comparison.v2.exact_flow_duration";

const INCOME_FIELDS: [&str; 3] = ["revenue", "operating_profit", "net_income"];
const FLOW_FIELDS: [&str; 6] = [
    "revenue",
    "operating_profit",
    "net_income",
    "operating_cash_flow",
    "free_cash_flow",
    "interest_paid",
];
const BASIS_ANNUAL: &str = "ANNUAL";
const BASIS_QUARTER_3M: &str = "QUARTER_3M";
const BASIS_YTD: &str = "YTD_CUMULATIVE";
const QUARTERLY: &str = "QUARTERLY";
const ANNUAL: &str = "ANNUAL";

/// One signed original amount (`{"period_index", "coefficient"}`).
#[derive(Clone, Copy, Debug)]
struct Term {
    period_index: usize,
    coefficient: i64,
}

fn term(period_index: usize, coefficient: i64) -> Term {
    Term {
        period_index,
        coefficient,
    }
}

impl Term {
    fn json(self) -> Value {
        object([
            ("period_index", Value::from(self.period_index)),
            ("coefficient", Value::from(self.coefficient)),
        ])
    }
}

/// One metric cell (`combined` / `failed`).
#[derive(Clone, Debug)]
struct Metric {
    value: Option<f64>,
    status: &'static str,
    reason: Option<String>,
    method: Option<&'static str>,
    inputs: Vec<Term>,
}

impl Metric {
    /// `failed(reason, inputs=inputs)`.
    fn failed(reason: &str, inputs: Vec<Term>) -> Metric {
        Metric {
            value: None,
            status: "NOT_READY",
            reason: Some(reason.to_string()),
            method: None,
            inputs,
        }
    }

    /// The cell as JSON; a TTM cell drops its `inputs` (they stay in each quarter's cell).
    fn json(&self, with_inputs: bool) -> Value {
        let mut map = Map::new();
        map.insert("value".into(), self.value.map_or(Value::Null, Value::from));
        map.insert("status".into(), Value::from(self.status));
        map.insert(
            "reason".into(),
            self.reason.clone().map_or(Value::Null, Value::String),
        );
        map.insert(
            "method".into(),
            self.method.map_or(Value::Null, Value::from),
        );
        if with_inputs {
            map.insert(
                "inputs".into(),
                Value::Array(self.inputs.iter().map(|t| t.json()).collect()),
            );
        }
        Value::Object(map)
    }
}

/// `value or ""` of a stored basis.
fn basis_text(value: Option<&Value>) -> String {
    if truthy(value) {
        py_str(value)
    } else {
        String::new()
    }
}

/// The analysis's periods and their flow receipts.
struct Periods<'a> {
    periods: &'a [Value],
    flows: Vec<Option<&'a Value>>,
}

impl Periods<'_> {
    /// `combined(field, terms, method)`: the unit-scaled signed amounts, `math.fsum`-added.
    fn combined(&self, name: &str, terms: Vec<Term>, method: &'static str) -> Metric {
        let mut values: Vec<f64> = Vec::with_capacity(terms.len());
        let mut proxy = false;
        let mut refused: Option<&str> = None;
        for t in &terms {
            let period = &self.periods[t.period_index];
            let Some(value) = num(period, name) else {
                refused = Some("INPUT_FIELD_MISSING");
                break;
            };
            proxy |= items(period, "proxy_fields")
                .iter()
                .any(|item| item.as_str() == Some(name));
            let unit = num(period, "unit").unwrap_or(PyNum::Int(1));
            let scaled = value
                .times(unit)
                .times(PyNum::Int(i128::from(t.coefficient)));
            if !scaled.is_finite() {
                refused = Some("NONFINITE_ARITHMETIC");
                break;
            }
            values.push(scaled.f());
        }
        if let Some(reason) = refused {
            return Metric::failed(reason, terms);
        }
        let total = fsum(&values);
        if !total.is_finite() {
            return Metric::failed("NONFINITE_ARITHMETIC", terms);
        }
        Metric {
            value: Some(total),
            status: if proxy { "PROXY_INPUT" } else { "READY" },
            reason: None,
            method: Some(method),
            inputs: terms,
        }
    }

    /// `basis(period, field)`: the flow receipt's duration basis when there is one (free cash flow:
    /// operating cash flow's, when capex has the same basis and duration), else the declared one.
    fn basis(&self, index: usize, name: &str) -> String {
        let period = &self.periods[index];
        if let Some(flow) = self.flows[index] {
            let fields = &flow["fields"];
            if name == "free_cash_flow" {
                let (left, right) = (
                    &fields["operating_cash_flow"],
                    &fields["capital_expenditure"],
                );
                return if ["basis", "start", "end"]
                    .iter()
                    .all(|key| left.get(key) == right.get(key))
                {
                    basis_text(left.get("basis"))
                } else {
                    String::new()
                };
            }
            return basis_text(fields[name].get("basis"));
        }
        if INCOME_FIELDS.contains(&name) {
            basis_text(period.get("income_basis"))
        } else {
            basis_text(period.get("cash_flow_basis"))
        }
    }

    /// `prefix_compatible(current, previous, field)`: two legacy periods, or two receipts whose
    /// year-to-date durations share a start and the previous one ends first.
    fn prefix_compatible(&self, current: usize, previous: usize, name: &str) -> bool {
        match (self.flows[current], self.flows[previous]) {
            (None, None) => true,
            (Some(current), Some(previous)) => {
                let name = if name == "free_cash_flow" {
                    "operating_cash_flow"
                } else {
                    name
                };
                let (left, right) = (&current["fields"][name], &previous["fields"][name]);
                field(left, "start").is_some()
                    && left.get("start") == right.get("start")
                    && matches!(
                        (text(right, "end"), text(left, "end")),
                        (Some(right_end), Some(left_end)) if right_end < left_end
                    )
            }
            _ => false,
        }
    }

    /// A flow receipt field's exclusion reason (`fields[name].reason`), when it has one.
    fn field_reason(&self, index: usize, section: &str, name: &str) -> Option<String> {
        let reason = self.flows[index]?.get(section)?.get(name)?.get("reason");
        truthy(reason).then(|| py_str(reason))
    }
}

/// `group_view(scope, currency, indices)`'s state: the fiscal slots and the quarter cache.
struct Group<'p, 'a> {
    periods: &'p Periods<'a>,
    scope: &'p str,
    slots: HashMap<(i64, i64, &'static str), Vec<usize>>,
    cache: HashMap<(i64, i64, &'static str), Metric>,
}

impl Group<'_, '_> {
    fn slot_len(&self, year: i64, quarter: i64, kind: &'static str) -> usize {
        self.slots.get(&(year, quarter, kind)).map_or(0, Vec::len)
    }

    /// `unique(year, quarter, kind)`: the only period of that slot.
    fn unique(&self, year: i64, quarter: i64, kind: &'static str) -> Option<usize> {
        match self.slots.get(&(year, quarter, kind)) {
            Some(rows) if rows.len() == 1 => Some(rows[0]),
            _ => None,
        }
    }

    /// `quarter_value(year, quarter, field)` (cached).
    fn quarter_value(&mut self, year: i64, quarter: i64, name: &'static str) -> Metric {
        let key = (year, quarter, name);
        if let Some(hit) = self.cache.get(&key) {
            return hit.clone();
        }
        let periods = self.periods;
        let result = if self.scope == "UNKNOWN" {
            Metric::failed("STATEMENT_SCOPE_UNKNOWN", Vec::new())
        } else if self.slot_len(year, quarter, QUARTERLY) > 1 {
            Metric::failed("DUPLICATE_FISCAL_PERIOD", Vec::new())
        } else if let Some(index) = self.unique(year, quarter, QUARTERLY) {
            let declared = periods.basis(index, name);
            if declared == BASIS_QUARTER_3M {
                periods.combined(name, vec![term(index, 1)], "DECLARED_QUARTER")
            } else if declared == BASIS_YTD && quarter == 1 {
                periods.combined(name, vec![term(index, 1)], "Q1_YTD_IDENTITY")
            } else if declared == BASIS_YTD {
                let previous = self.unique(year, quarter - 1, QUARTERLY);
                let source_reason = if name == "free_cash_flow" {
                    None
                } else {
                    periods.field_reason(index, "fields", name)
                };
                match previous {
                    Some(previous)
                        if periods.basis(previous, name) == BASIS_YTD
                            && periods.prefix_compatible(index, previous, name) =>
                    {
                        periods.combined(
                            name,
                            vec![term(index, 1), term(previous, -1)],
                            "YTD_DIFFERENCE",
                        )
                    }
                    _ => Metric::failed(
                        source_reason
                            .as_deref()
                            .unwrap_or("COMPATIBLE_PREDECESSOR_YTD_MISSING"),
                        Vec::new(),
                    ),
                }
            } else {
                let reason = if name == "free_cash_flow" {
                    periods.field_reason(index, "derived_fields", "free_cash_flow")
                } else {
                    None
                };
                Metric::failed(
                    reason.as_deref().unwrap_or("QUARTER_BASIS_UNVERIFIED"),
                    Vec::new(),
                )
            }
        } else if quarter == 4 {
            let annual = self.unique(year, 4, ANNUAL);
            if self.slot_len(year, 4, ANNUAL) > 1 {
                Metric::failed("DUPLICATE_FISCAL_PERIOD", Vec::new())
            } else if let Some(annual) =
                annual.filter(|annual| periods.basis(*annual, name) == BASIS_ANNUAL)
            {
                match self.unique(year, 3, QUARTERLY) {
                    Some(third)
                        if periods.basis(third, name) == BASIS_YTD
                            && periods.prefix_compatible(annual, third, name) =>
                    {
                        periods.combined(
                            name,
                            vec![term(annual, 1), term(third, -1)],
                            "ANNUAL_MINUS_Q3_YTD",
                        )
                    }
                    _ => {
                        let mut earlier: Vec<Metric> = Vec::with_capacity(3);
                        for q in 1..=3 {
                            earlier.push(self.quarter_value(year, q, name));
                        }
                        if earlier.iter().any(|row| row.value.is_none()) {
                            Metric::failed("Q4_QUARTER_INPUTS_MISSING", Vec::new())
                        } else {
                            let mut terms = vec![term(annual, 1)];
                            terms.extend(earlier.iter().flat_map(|row| {
                                row.inputs
                                    .iter()
                                    .map(|t| term(t.period_index, -t.coefficient))
                            }));
                            periods.combined(name, terms, "ANNUAL_MINUS_FIRST_THREE_QUARTERS")
                        }
                    }
                }
            } else {
                Metric::failed("DECLARED_ANNUAL_MISSING", Vec::new())
            }
        } else {
            Metric::failed("FISCAL_QUARTER_MISSING", Vec::new())
        };
        self.cache.insert(key, result.clone());
        result
    }
}

/// `(fiscal_year, fiscal_quarter or 4)` of a period.
fn fiscal_slot(period: &Value) -> (i64, i64) {
    let year = period
        .get("fiscal_year")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let quarter = period
        .get("fiscal_quarter")
        .and_then(Value::as_i64)
        .filter(|q| *q != 0)
        .unwrap_or(4);
    (year, quarter)
}

/// `ratio(numerator, denominator, scale)` over the TTM cells.
fn ratio(
    ttm: &HashMap<&str, Metric>,
    numerator: &'static str,
    denominator: &'static str,
    scale: i64,
) -> Value {
    let (Some(top), Some(bottom)) = (ttm.get(numerator), ttm.get(denominator)) else {
        return Metric::failed("COMPARABLE_TTM_INPUTS_MISSING", Vec::new()).json(true);
    };
    let (Some(top_value), Some(bottom_value)) = (top.value, bottom.value) else {
        return Metric::failed("COMPARABLE_TTM_INPUTS_MISSING", Vec::new()).json(true);
    };
    if bottom_value <= 0.0 {
        return Metric::failed("NON_POSITIVE_DENOMINATOR", Vec::new()).json(true);
    }
    let result = top_value / bottom_value * scale as f64;
    if !result.is_finite() {
        return Metric::failed("NONFINITE_ARITHMETIC", Vec::new()).json(true);
    }
    let proxy = top.status == "PROXY_INPUT" || bottom.status == "PROXY_INPUT";
    object([
        ("value", Value::from(result)),
        (
            "status",
            Value::from(if proxy { "PROXY_INPUT" } else { "READY" }),
        ),
        ("reason", Value::Null),
        ("numerator", Value::from(numerator)),
        ("denominator", Value::from(denominator)),
        ("scale", Value::from(scale)),
        ("basis", Value::from("SAME_FISCAL_TTM")),
    ])
}

/// `group_view(scope, currency, indices)`: the four fiscal quarters ending at the group's latest
/// slot, their TTM and the three ratios. Also returns the TTM statuses (in field order).
fn group_view(
    periods: &Periods<'_>,
    scope: &str,
    currency: &Value,
    indices: &[usize],
) -> (Value, Vec<&'static str>) {
    let mut slots: HashMap<(i64, i64, &'static str), Vec<usize>> = HashMap::new();
    for &index in indices {
        let period = &periods.periods[index];
        let kind = match text(period, "period_type") {
            Some(QUARTERLY) => QUARTERLY,
            Some(ANNUAL) => ANNUAL,
            _ => "",
        };
        let (year, quarter) = fiscal_slot(period);
        slots.entry((year, quarter, kind)).or_default().push(index);
    }
    let (year, q) = indices
        .iter()
        .map(|index| fiscal_slot(&periods.periods[*index]))
        .max()
        .unwrap_or((0, 4));
    let mut group = Group {
        periods,
        scope,
        slots,
        cache: HashMap::new(),
    };
    let ordinal = year * 4 + q - 1;
    let mut quarters: Vec<Value> = Vec::with_capacity(4);
    let mut quarter_metrics: Vec<HashMap<&str, Metric>> = Vec::with_capacity(4);
    for position in (ordinal - 3)..=ordinal {
        let (y, q0) = (position.div_euclid(4), position.rem_euclid(4));
        let mut metrics: HashMap<&str, Metric> = HashMap::new();
        let mut metrics_json = Map::new();
        for name in FLOW_FIELDS {
            let metric = group.quarter_value(y, q0 + 1, name);
            metrics_json.insert(name.to_string(), metric.json(true));
            metrics.insert(name, metric);
        }
        quarters.push(object([
            ("fiscal_year", Value::from(y)),
            ("fiscal_quarter", Value::from(q0 + 1)),
            ("metrics", Value::Object(metrics_json)),
        ]));
        quarter_metrics.push(metrics);
    }
    let mut ttm: HashMap<&str, Metric> = HashMap::new();
    let mut ttm_json = Map::new();
    let mut states: Vec<&'static str> = Vec::new();
    for name in FLOW_FIELDS {
        let rows: Vec<&Metric> = quarter_metrics.iter().filter_map(|m| m.get(name)).collect();
        let metric = if scope == "UNKNOWN" {
            Metric::failed("STATEMENT_SCOPE_UNKNOWN", Vec::new())
        } else if rows.len() != 4 || rows.iter().any(|row| row.value.is_none()) {
            Metric::failed("FOUR_CONSECUTIVE_FISCAL_QUARTERS_REQUIRED", Vec::new())
        } else {
            let terms: Vec<Term> = rows
                .iter()
                .flat_map(|row| row.inputs.iter().copied())
                .collect();
            periods.combined(name, terms, "FOUR_CONSECUTIVE_FISCAL_QUARTERS")
        };
        // The exact terms remain in each quarter's same-named metric.
        ttm_json.insert(name.to_string(), metric.json(false));
        states.push(metric.status);
        ttm.insert(name, metric);
    }
    let view = object([
        ("statement_scope", Value::from(scope)),
        ("currency", currency.clone()),
        ("output_unit", Value::from(1)),
        (
            "anchor",
            object([
                ("fiscal_year", Value::from(year)),
                ("fiscal_quarter", Value::from(q)),
            ]),
        ),
        ("quarters", Value::Array(quarters)),
        ("ttm", Value::Object(ttm_json)),
        (
            "ttm_input_basis",
            Value::from("SAME_NAMED_METRIC_IN_ALL_FOUR_QUARTERS"),
        ),
        (
            "ratios",
            object([
                (
                    "cash_conversion",
                    ratio(&ttm, "operating_cash_flow", "net_income", 1),
                ),
                (
                    "free_cash_flow_margin_pct",
                    ratio(&ttm, "free_cash_flow", "revenue", 100),
                ),
                (
                    "operating_margin_pct",
                    ratio(&ttm, "operating_profit", "revenue", 100),
                ),
            ]),
        ),
    ]);
    (view, states)
}

/// `json.dumps(raw, sort_keys=True, ensure_ascii=False, separators=(",", ":"))` — the canonical
/// text a `FinancialFlowReceipt` holds — and its sha256.
fn receipt_sha256(receipt: &Value) -> String {
    let canonical = Dumps {
        layout: Layout::Compact,
        sort_keys: true,
        non_finite_null: false,
    }
    .text(&PyValue::from(receipt));
    hex::encode(Sha256::digest(canonical.as_bytes()))
}

/// `flow_receipt_projection(period, index)`: the receipt's identity and durations, not its source
/// facts.
fn flow_receipt_projection(receipt: &Value, index: usize, into: &mut Map<String, Value>) {
    into.insert(
        "flow_receipt_source".into(),
        object([
            (
                "path",
                Value::from(format!("/financial_periods/{index}/flow_receipt")),
            ),
            ("sha256", Value::from(receipt_sha256(receipt))),
            ("rule_version", raw(receipt, "rule_version")),
            ("publication_clock", raw(receipt, "publication_clock")),
        ]),
    );
    let mut flow_periods = Map::new();
    if let Some(fields) = receipt.get("fields").and_then(Value::as_object) {
        for (name, row) in fields {
            let projected: Map<String, Value> = row
                .as_object()
                .map(|row| {
                    row.iter()
                        .filter(|(key, _)| {
                            !matches!(key.as_str(), "inputs" | "excluded_predecessor")
                        })
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                })
                .unwrap_or_default();
            flow_periods.insert(name.clone(), Value::Object(projected));
        }
    }
    into.insert("flow_periods".into(), Value::Object(flow_periods));
    into.insert("flow_derivations".into(), raw(receipt, "derived_fields"));
}

/// `build_financial_comparison(analysis)`.
///
/// # Errors
///
/// A document whose `financial_periods` is not a list.
pub fn build_financial_comparison(analysis: &Value) -> Result<Value> {
    let periods = analysis
        .get("financial_periods")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("company analysis financial_periods must be an array"))?;
    let flows: Vec<Option<&Value>> = periods
        .iter()
        .map(|period| field(period, "flow_receipt"))
        .collect();
    let mut grouped: BTreeMap<(String, String), (Value, Vec<usize>)> = BTreeMap::new();
    for (index, period) in periods.iter().enumerate() {
        let scope = text(period, "statement_scope")
            .unwrap_or_default()
            .to_string();
        let currency = raw(period, "currency");
        let key = (scope, py_str(Some(&currency)));
        grouped
            .entry(key)
            .or_insert_with(|| (currency, Vec::new()))
            .1
            .push(index);
    }
    let view = Periods {
        periods,
        flows: flows.clone(),
    };
    let mut groups: Vec<Value> = Vec::with_capacity(grouped.len());
    let mut metric_states: Vec<&'static str> = Vec::new();
    for ((scope, _), (currency, indices)) in &grouped {
        let (group, states) = group_view(&view, scope, currency, indices);
        groups.push(group);
        metric_states.extend(states);
    }
    let status = if !metric_states.is_empty() && metric_states.iter().all(|s| *s == "READY") {
        "READY"
    } else if metric_states
        .iter()
        .any(|s| matches!(*s, "READY" | "PROXY_INPUT"))
    {
        "PARTIAL"
    } else {
        "NOT_READY"
    };
    let evidence = field(analysis, "evidence");
    let source_evidence: Vec<Value> = evidence
        .map(|evidence| items(evidence, "sections"))
        .unwrap_or_default()
        .iter()
        .filter(|source| text(source, "section") == Some("fundamentals"))
        .map(|source| {
            object([
                ("revision", raw(source, "revision")),
                (
                    "member_revisions",
                    Value::Array(items(source, "member_revisions").to_vec()),
                ),
                ("as_of", raw(source, "as_of")),
                ("health", raw(source, "health")),
            ])
        })
        .collect();
    let input_receipts: Vec<Value> = periods
        .iter()
        .enumerate()
        .map(|(index, period)| {
            let mut row = Map::new();
            row.insert("period_index".into(), Value::from(index));
            row.insert(
                "path".into(),
                Value::from(format!("/financial_periods/{index}")),
            );
            for key in [
                "source_revision",
                "period",
                "fiscal_year",
                "fiscal_quarter",
                "statement_scope",
                "currency",
                "unit",
            ] {
                row.insert(key.into(), raw(period, key));
            }
            row.insert(
                "income_basis".into(),
                Value::from(basis_text(period.get("income_basis"))),
            );
            row.insert(
                "cash_flow_basis".into(),
                Value::from(basis_text(period.get("cash_flow_basis"))),
            );
            row.insert(
                "proxy_fields".into(),
                Value::Array(items(period, "proxy_fields").to_vec()),
            );
            let mut values = Map::new();
            for name in FLOW_FIELDS {
                values.insert(name.into(), raw(period, name));
            }
            row.insert("values".into(), Value::Object(values));
            if let Some(derivation) = field(period, "cash_flow_derivation") {
                row.insert("cash_flow_derivation".into(), derivation.clone());
            }
            if let Some(receipt) = flows[index] {
                flow_receipt_projection(receipt, index, &mut row);
            }
            Value::Object(row)
        })
        .collect();
    Ok(object([
        ("schema", Value::from("financial_comparison.v1")),
        (
            "rule_version",
            Value::from(if flows.iter().any(|flow| truthy(*flow)) {
                FIELD_RULE_VERSION
            } else {
                RULE_VERSION
            }),
        ),
        ("authority", Value::from("RESEARCH_ONLY_NOT_EXECUTION")),
        ("analysis_id", raw(analysis, "analysis_id")),
        (
            "evidence_set_id",
            evidence.map_or(Value::Null, |evidence| raw(evidence, "evidence_set_id")),
        ),
        ("pit_cutoff", raw(analysis, "pit_cutoff")),
        ("status", Value::from(status)),
        (
            "status_basis",
            Value::from("TTM_ARITHMETIC_COMPLETENESS_ONLY"),
        ),
        ("groups", Value::Array(groups)),
        ("source_evidence", Value::Array(source_evidence)),
        ("input_receipts", Value::Array(input_receipts)),
        (
            "limits",
            Value::Array(
                [
                    "INPUT_PUBLICATION_CLOCKS_NOT_RECONSTRUCTED",
                    "NO_FX_CONVERSION",
                    "SCOPES_AND_CURRENCIES_NOT_MERGED",
                    "NO_EPS_BALANCE_OR_RATIO_SUM",
                    "NO_VALUATION_OR_STRATEGY_WEIGHT_CHANGE",
                ]
                .into_iter()
                .map(Value::from)
                .collect(),
            ),
        ),
    ]))
}
