//! The company report's public-data bundle (`company_report_bundle.v1`,
//! `plan/impl/COMPANY-REPORT.md` §2): one instrument's code-built evidence and tables as of one
//! instant, read from the lake and dropped after the request (the worker keeps no lane or cache).
//!
//! # What goes in
//!
//! Public company data only (AGENTS §4): the stored deep analysis (`analysis_deep.v1`) laid over
//! stage 1 (`stock_analysis::read::merge_deep`), the filed periods, the D1 lanes of the
//! instrument, its market index and its sector index, investor flows, dividends, the risk-free
//! series and the valuation computed from them ([`sections`]). Nothing of the runner — no holding,
//! plan, candidate, rank, lot, order, account or NAV — is read here; [`FORBIDDEN_KEYS`] is checked
//! over the finished bundle.
//!
//! # Point in time
//!
//! `as_of` is the build instant. An item whose `available_at` is after it is not in the bundle.
//! `bundle_id` is the sha256 of the bundle's content (inputs, evidence, tables, context — not
//! `as_of`), so the same data builds the same id and the worker reuses its report.
//!
//! # Layout
//!
//! The finished bundle is in the report's layout (`stock_analysis::report::layout`): every table
//! of its market in order, a table or a fixed row the sections could not make present and blank
//! with its cause ([`layout::shape`]). A bundle that departs from the layout is refused
//! ([`layout::conform`]) — the desk renders the layout and nothing else.

pub mod chart;
pub mod format;
pub mod kept;
pub mod sections;
pub mod sources;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::ExitCode;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_analysis::report::contract::{
    BUNDLE_SCHEMA, Bundle, Cause, Cell, Column, Context, DisclosureDigest, Evidence, EvidenceValue,
    Grade, InputState, Row, Table, Unit,
};
use stock_analysis::report::layout;

use crate::surface_http::runtime::RuntimeConfig;

/// The builder's rule revision.
pub const BUILDER_REVISION: &str = "report-bundle.2026-10-14.3";

/// Keys no bundle may carry (runner state, accounts, keys — AGENTS §4).
pub const FORBIDDEN_KEYS: [&str; 14] = [
    "account",
    "account_no",
    "holding",
    "position",
    "lot",
    "order",
    "nav",
    "candidate",
    "plan",
    "rank",
    "entry_state",
    "api_key",
    "token",
    "secret",
];

/// The bundle under construction.
pub struct Builder {
    market: String,
    symbol: String,
    as_of_ns: i64,
    name: String,
    evidence: Vec<Evidence>,
    ids: BTreeSet<String>,
    inputs: BTreeMap<String, InputState>,
    tables: Vec<Table>,
    context: Vec<Context>,
    disclosure_digest: Option<DisclosureDigest>,
}

fn rfc3339_ns(ns: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns)
        .to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}

/// A cause.
pub fn cause(code: &str, detail: impl Into<String>) -> Cause {
    Cause {
        code: code.to_owned(),
        detail: detail.into(),
    }
}

/// A numeric item for [`Builder::number`].
pub struct Num<'a> {
    /// Its id.
    pub id: String,
    /// Its input.
    pub input: &'a str,
    /// Its label.
    pub label: String,
    /// Its value.
    pub value: f64,
    /// Its unit.
    pub unit: Unit,
    /// Decimals of its display (ratios).
    pub decimals: u32,
    /// Its grade.
    pub grade: Grade,
    /// Its source.
    pub source: String,
    /// When it became available, UTC ns.
    pub available_ns: i64,
}

impl Builder {
    /// A bundle of `market:symbol` as of `as_of_ns`.
    pub fn new(market: &str, symbol: &str, as_of_ns: i64) -> Builder {
        Builder {
            market: market.to_owned(),
            symbol: symbol.to_owned(),
            as_of_ns,
            name: symbol.to_owned(),
            evidence: Vec::new(),
            ids: BTreeSet::new(),
            inputs: BTreeMap::new(),
            tables: Vec::new(),
            context: Vec::new(),
            disclosure_digest: None,
        }
    }

    /// The bundle's instant.
    pub fn as_of_ns(&self) -> i64 {
        self.as_of_ns
    }

    /// The market.
    pub fn market(&self) -> &str {
        &self.market
    }

    /// The ticker.
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// Names the company.
    pub fn set_name(&mut self, name: &str) {
        if !name.trim().is_empty() {
            self.name = name.trim().to_owned();
        }
    }

    /// The input is present (unless an earlier step said why not).
    pub fn ok(&mut self, input: &str) {
        self.inputs.entry(input.to_owned()).or_insert(InputState {
            id: input.to_owned(),
            status: "OK".to_owned(),
            cause: None,
        });
    }

    /// The input is missing, with its cause (the first cause stands).
    pub fn missing(&mut self, input: &str, code: &str, detail: impl Into<String>) {
        let entry = self.inputs.entry(input.to_owned()).or_insert(InputState {
            id: input.to_owned(),
            status: "MISSING".to_owned(),
            cause: None,
        });
        if entry.cause.is_none() {
            entry.status = "MISSING".to_owned();
            entry.cause = Some(cause(code, detail));
        }
    }

    /// A numeric item; `None` (no item) when the value is not finite, it became available after
    /// the bundle's instant, or the id is taken.
    pub fn number(&mut self, item: Num<'_>) -> Option<String> {
        if !item.value.is_finite()
            || item.available_ns > self.as_of_ns
            || self.ids.contains(&item.id)
        {
            return None;
        }
        let display = format::display(item.value, item.unit, item.decimals);
        self.ids.insert(item.id.clone());
        self.evidence.push(Evidence {
            id: item.id.clone(),
            input: item.input.to_owned(),
            label: item.label,
            value: EvidenceValue::Number(item.value),
            unit: item.unit,
            decimals: Some(item.decimals),
            display,
            grade: item.grade,
            source: item.source,
            source_url: None,
            finding_category: None,
            available_at: rfc3339_ns(item.available_ns),
        });
        Some(item.id)
    }

    /// A text item (a filing title, a setup, a date); `None` as [`Builder::number`].
    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &mut self,
        id: String,
        input: &str,
        label: String,
        text: &str,
        unit: Unit,
        grade: Grade,
        source: String,
        url: Option<String>,
        available_ns: i64,
    ) -> Option<String> {
        if text.trim().is_empty() || available_ns > self.as_of_ns || self.ids.contains(&id) {
            return None;
        }
        self.ids.insert(id.clone());
        self.evidence.push(Evidence {
            id: id.clone(),
            input: input.to_owned(),
            label,
            value: EvidenceValue::Text(text.trim().to_owned()),
            unit,
            decimals: None,
            display: text.trim().to_owned(),
            grade,
            source,
            source_url: url,
            available_at: rfc3339_ns(available_ns),
            finding_category: None,
        });
        Some(id)
    }

    /// Marks text evidence `id` as a filing finding of `category` (`Evidence::finding_category`).
    pub fn mark_finding(&mut self, id: &str, category: &str) {
        let category = category.trim();
        if category.is_empty() {
            return;
        }
        if let Some(evidence) = self.evidence.iter_mut().find(|e| e.id == id) {
            evidence.finding_category = Some(category.to_owned());
        }
    }

    /// A readable, never citable context item (grade L).
    pub fn context(&mut self, id: String, of: String, kind: &str, text: &str) {
        if !text.trim().is_empty() {
            self.context.push(Context {
                id,
                of,
                kind: kind.to_owned(),
                grade: "L".to_owned(),
                text: text.trim().to_owned(),
            });
        }
    }

    /// Adds a table.
    pub fn table(&mut self, table: Table) {
        self.tables.push(table);
    }

    /// States the risks section's digest state (G11).
    pub fn set_disclosure_digest(&mut self, digest: DisclosureDigest) {
        self.disclosure_digest = Some(digest);
    }

    /// The finished bundle: in the report's layout (module doc, "Layout"), content-addressed;
    /// refused if it departs from the layout or a forbidden key slipped in.
    pub fn finish(self) -> Result<Bundle, String> {
        let mut bundle = Bundle {
            schema: BUNDLE_SCHEMA.to_owned(),
            builder_revision: BUILDER_REVISION.to_owned(),
            market: self.market,
            symbol: self.symbol,
            name: self.name,
            as_of: rfc3339_ns(self.as_of_ns),
            bundle_id: String::new(),
            inputs: self.inputs.into_values().collect(),
            evidence: self.evidence,
            tables: self.tables,
            context: self.context,
            disclosure_digest: self.disclosure_digest,
        };
        layout::shape(&mut bundle);
        let violations = layout::conform(&bundle);
        if !violations.is_empty() {
            let named: Vec<String> = violations
                .iter()
                .map(|v| format!("{} — {}", v.table, v.detail))
                .collect();
            return Err(format!(
                "묶음이 리포트 배치({})와 다름 {}건: {}",
                layout::LAYOUT_REVISION,
                named.len(),
                named.join(" · ")
            ));
        }
        bundle.bundle_id = content_id(&bundle)?;
        if let Some(key) = forbidden_key(&serde_json::to_value(&bundle).unwrap_or_default()) {
            return Err(format!(
                "묶음에 금지 키 {key:?} — 러너·계좌 상태는 보내지 않음"
            ));
        }
        Ok(bundle)
    }
}

/// The id of `bundle`'s content: its instrument, inputs, evidence, tables and context under this
/// builder (never its instant — the same content, the same id).
fn content_id(bundle: &Bundle) -> Result<String, String> {
    let content = json!({
        "market": bundle.market, "symbol": bundle.symbol, "name": bundle.name,
        "inputs": bundle.inputs, "evidence": bundle.evidence, "tables": bundle.tables,
        "context": bundle.context, "builder_revision": BUILDER_REVISION,
    });
    let text = serde_json::to_string(&content).map_err(|e| e.to_string())?;
    Ok(hex::encode(Sha256::digest(text.as_bytes())))
}

/// The first object key of `value` that names runner or account state ([`FORBIDDEN_KEYS`], as a
/// whole key or a `_`-separated part of one).
pub fn forbidden_key(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map.iter().find_map(|(key, inner)| {
            let lowered = key.to_ascii_lowercase();
            let hit = lowered
                .split('_')
                .any(|part| FORBIDDEN_KEYS.contains(&part))
                || FORBIDDEN_KEYS.contains(&lowered.as_str());
            if hit {
                Some(key.clone())
            } else {
                forbidden_key(inner)
            }
        }),
        Value::Array(items) => items.iter().find_map(forbidden_key),
        _ => None,
    }
}

/// A table of `rows` × `columns`.
pub fn table(
    id: &str,
    section: &str,
    title: &str,
    inputs: &[&str],
    columns: Vec<(String, String)>,
    rows: Vec<Row>,
    note: Option<String>,
) -> Table {
    Table {
        id: id.to_owned(),
        section: section.to_owned(),
        title: title.to_owned(),
        inputs: inputs.iter().map(|s| (*s).to_owned()).collect(),
        columns: columns
            .into_iter()
            .map(|(id, label)| Column { id, label })
            .collect(),
        rows,
        note,
        blank: None,
    }
}

/// A row of cells: an evidence id or a blank with its cause.
pub fn row(id: &str, label: &str, cells: Vec<Result<String, Cause>>) -> Row {
    Row {
        id: id.to_owned(),
        label: label.to_owned(),
        cells: cells
            .into_iter()
            .map(|cell| match cell {
                Ok(evidence_id) => Cell::Evidence { evidence_id },
                Err(blank) => Cell::Blank { blank },
            })
            .collect(),
    }
}

/// `market:symbol`'s bundle as of `now_us`; `runtime` = the deployment the chart facts read
/// (`None`: the `chart` input is `DESK_PATTERN_NOT_CONFIGURED`).
pub fn build(
    root: &Path,
    market: &str,
    symbol: &str,
    now_us: i64,
    runtime: Option<&RuntimeConfig>,
) -> Result<Bundle, String> {
    assemble(root, market, symbol, now_us, runtime, sources::Needs::ALL)
}

/// [`build`] for the AI's facts (`report::select::facts`): a US name the analysis lake stores no
/// deep document of has one assembled from the lakes at the instant
/// ([`sources::Sources::read_assembling`] — its short interest, its filings, its news …), never
/// written, within `budget`; with what the assembly did ([`sources::Assembly`]).
///
/// # Errors
///
/// As [`build`].
pub fn build_assembling(
    root: &Path,
    market: &str,
    symbol: &str,
    now_us: i64,
    runtime: Option<&RuntimeConfig>,
    budget: &sources::AssembleBudget,
) -> Result<(Bundle, sources::Assembly), String> {
    let as_of_ns = now_us.saturating_mul(1_000);
    let read = sources::Sources::read_assembling(
        root,
        market,
        symbol,
        as_of_ns,
        runtime,
        sources::Needs::ALL,
        budget,
    )?;
    let bundle = filled(root, market, symbol, as_of_ns, &read)?;
    Ok((bundle, read.assembly))
}

/// `market:symbol`'s report data for `sections` as of `now_us` (`ui.company_report_data.v1`, G15 —
/// the desk's '지금 값' of a section): the report's builder, reading only the sources those
/// sections use, narrowed to their tables, the evidence those tables cite (and the facts under
/// it) and the inputs they read — the same numbers the report's bundle states, without the LLM.
pub fn build_sections(
    root: &Path,
    market: &str,
    symbol: &str,
    now_us: i64,
    runtime: Option<&RuntimeConfig>,
    sections: &[&str],
) -> Result<Bundle, String> {
    if sections.is_empty() {
        return Err("절을 하나 이상 고를 것".to_owned());
    }
    if let Some(unknown) = sections
        .iter()
        .find(|id| stock_analysis::report::contract::section_title(id).is_none())
    {
        return Err(format!("모르는 절 {unknown:?}"));
    }
    let bundle = assemble(
        root,
        market,
        symbol,
        now_us,
        runtime,
        sources::Needs::of(sections),
    )?;
    select(bundle, sections)
}

/// [`build_sections`] for the desk (`ui.company_report_data.v1`): the sources come from the
/// desk's kept read of the instrument when one serves ([`kept`]: one read instant, invalidated by
/// a new generation, bounded), else are read once — with the stage-1 snapshot the overview holds
/// ([`sources::Sources::read_shared`]) — and kept. A bundle built from a kept read is as of that
/// read's instant (`as_of`), never the ask's.
///
/// # Errors
///
/// As [`build_sections`].
pub fn build_sections_kept(
    root: &Path,
    market: &str,
    symbol: &str,
    now_us: i64,
    runtime: Option<&RuntimeConfig>,
    sections: &[&str],
) -> Result<Bundle, String> {
    if sections.is_empty() {
        return Err("절을 하나 이상 고를 것".to_owned());
    }
    if let Some(unknown) = sections
        .iter()
        .find(|id| stock_analysis::report::contract::section_title(id).is_none())
    {
        return Err(format!("모르는 절 {unknown:?}"));
    }
    let as_of_ns = now_us.saturating_mul(1_000);
    let needs = sources::Needs::of(sections);
    let cache = kept::global();
    let print = kept::fingerprint(root, market, symbol, as_of_ns);
    let read = match &print {
        Some(print) => match cache.get(root, market, symbol, needs, print) {
            kept::Lookup::Hit(read) => read,
            kept::Lookup::Read(wider) => {
                let read_at = std::time::Instant::now();
                let read = std::sync::Arc::new(sources::Sources::read_shared(
                    root, market, symbol, as_of_ns, runtime, wider,
                )?);
                cache.put(
                    root,
                    market,
                    symbol,
                    wider,
                    print.clone(),
                    read_at,
                    std::sync::Arc::clone(&read),
                );
                read
            }
        },
        None => std::sync::Arc::new(sources::Sources::read_shared(
            root, market, symbol, as_of_ns, runtime, needs,
        )?),
    };
    let mut builder = Builder::new(market, symbol, read.as_of_ns);
    sections::fill(&mut builder, &read, root);
    select(builder.finish()?, sections)
}

fn assemble(
    root: &Path,
    market: &str,
    symbol: &str,
    now_us: i64,
    runtime: Option<&RuntimeConfig>,
    needs: sources::Needs,
) -> Result<Bundle, String> {
    let as_of_ns = now_us.saturating_mul(1_000);
    let read = sources::Sources::read(root, market, symbol, as_of_ns, runtime, needs)?;
    filled(root, market, symbol, as_of_ns, &read)
}

/// The bundle of one read.
fn filled(
    root: &Path,
    market: &str,
    symbol: &str,
    as_of_ns: i64,
    read: &sources::Sources,
) -> Result<Bundle, String> {
    let mut builder = Builder::new(market, symbol, as_of_ns);
    sections::fill(&mut builder, read, root);
    builder.finish()
}

/// `bundle` narrowed to `sections`: their tables, the evidence they cite and the facts under it
/// (`DISC-<receipt>-TITLE-F0` under `DISC-<receipt>-TITLE`), the context of that evidence, the
/// inputs the tables read; its id over that content.
fn select(mut bundle: Bundle, sections: &[&str]) -> Result<Bundle, String> {
    bundle
        .tables
        .retain(|table| sections.contains(&table.section.as_str()));
    let cited: BTreeSet<String> = bundle
        .tables
        .iter()
        .flat_map(|table| &table.rows)
        .flat_map(|row| &row.cells)
        .filter_map(|cell| match cell {
            Cell::Evidence { evidence_id } => Some(evidence_id.clone()),
            Cell::Blank { .. } => None,
        })
        .collect();
    let under_cited = |id: &str| {
        cited.contains(id)
            || id
                .rsplit_once('-')
                .is_some_and(|(head, _)| cited.contains(head))
    };
    bundle.evidence.retain(|item| under_cited(&item.id));
    let kept: BTreeSet<String> = bundle.evidence.iter().map(|item| item.id.clone()).collect();
    bundle.context.retain(|item| kept.contains(&item.of));
    let read: BTreeSet<String> = bundle
        .tables
        .iter()
        .flat_map(|table| table.inputs.iter().cloned())
        .collect();
    bundle.inputs.retain(|input| read.contains(&input.id));
    if !sections.contains(&"risks") {
        bundle.disclosure_digest = None;
    }
    bundle.bundle_id = content_id(&bundle)?;
    Ok(bundle)
}

/// Why a report as of `as_of` (RFC 3339) can be refreshed: the instrument's filings after it in
/// its stored analysis. Empty when none (or nothing readable).
pub fn refresh_reasons(root: &Path, market: &str, symbol: &str, as_of: &str) -> Vec<Value> {
    let Ok(as_of_ns) = chrono::DateTime::parse_from_rfc3339(as_of)
        .map(|t| t.timestamp_nanos_opt().unwrap_or(i64::MAX))
    else {
        return Vec::new();
    };
    sources::filings_after(root, market, symbol, as_of_ns)
}

const BUNDLE_USAGE: &str = "stock-surface report-bundle --repo-root <repo> --market KR|US --symbol S \
                            [--runtime-state <dir>]... [--shadow-config <file>]...";

/// `stock-surface report-bundle --repo-root <repo> --market KR|US --symbol S [--runtime-state
/// <dir>]... [--shadow-config <file>]...`: the bundle as of now on stdout (diagnosis; no engine, no
/// store).
pub fn main(args: impl IntoIterator<Item = String>) -> ExitCode {
    let (mut root, mut market, mut symbol) = (None, None, None);
    let mut runtime = RuntimeConfig::default();
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        let value = args.next();
        match (flag.as_str(), value) {
            ("--repo-root", value) => root = value,
            ("--market", value) => market = value,
            ("--symbol", value) => symbol = value,
            ("--runtime-state", Some(dir)) => runtime.state_dirs.push(dir.into()),
            ("--shadow-config", Some(file)) => runtime.shadow_configs.push(file.into()),
            _ => {
                eprintln!("{BUNDLE_USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(root), Some(market), Some(symbol)) = (root, market, symbol) else {
        eprintln!("{BUNDLE_USAGE}");
        return ExitCode::from(2);
    };
    match build(
        Path::new(&root),
        &market,
        &symbol,
        super::worker::now_us(),
        Some(&runtime),
    ) {
        Ok(bundle) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&bundle).unwrap_or_default()
            );
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("{why}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forbidden_key_anywhere_is_found() {
        assert_eq!(forbidden_key(&json!({"a": [{"b": 1}]})), None);
        assert_eq!(
            forbidden_key(&json!({"a": [{"lot_id": 1}]})),
            Some("lot_id".to_owned())
        );
        assert_eq!(
            forbidden_key(&json!({"evidence": {"account_no": "x"}})),
            Some("account_no".to_owned())
        );
        // A word that merely contains a forbidden one is not it.
        assert_eq!(
            forbidden_key(&json!({"planned_capex": 1, "explanation": 2})),
            None
        );
    }

    #[test]
    fn every_source_is_read_by_some_section() {
        let all: Vec<&str> = stock_analysis::report::contract::SECTIONS
            .iter()
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(sources::Needs::of(&all), sources::Needs::ALL);
        let earnings = sources::Needs::of(&["earnings"]);
        assert!(!earnings.series && !earnings.peers && !earnings.pattern);
        let cover = sources::Needs::of(&["cover"]);
        assert!(cover.series && cover.dividends && !cover.peers && !cover.pattern);
    }

    #[test]
    fn report_data_keeps_its_sections_tables_and_what_they_cite() {
        let mut b = Builder::new("KR", "000001", 100_000);
        for id in ["Q-CLOSE", "Q-CLOSE-AT", "Q-OTHER"] {
            b.number(Num {
                id: id.to_owned(),
                input: "quote",
                label: "종가".to_owned(),
                value: 71_300.0,
                unit: Unit::Krw,
                decimals: 0,
                grade: Grade::A,
                source: "lake D1".to_owned(),
                available_ns: 10,
            });
        }
        b.ok("quote");
        b.table(table(
            "cover_snapshot",
            "cover",
            "주가 정보",
            &["quote", "valuation", "dividends", "shorting"],
            vec![("value".into(), "값".into())],
            vec![row("price", "현재가", vec![Ok("Q-CLOSE".into())])],
            None,
        ));
        let bundle = b.finish().expect("bundle");
        let whole = bundle.bundle_id.clone();
        let data = select(bundle, &["cover"]).expect("data");
        assert_eq!(
            data.tables
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            [
                "cover_snapshot",
                "cover_fair_value",
                "valuation_assumptions"
            ]
        );
        // The cited fact and the facts under it; nothing else.
        assert_eq!(
            data.evidence
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["Q-CLOSE", "Q-CLOSE-AT"]
        );
        assert_eq!(
            data.inputs
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            ["quote"]
        );
        assert_ne!(data.bundle_id, whole, "the id is the narrowed content's");
    }

    #[test]
    fn items_after_the_instant_and_duplicates_are_left_out_and_the_id_is_content() {
        let make = |as_of: i64| {
            let mut b = Builder::new("KR", "000001", as_of);
            let num = |id: &str, at: i64| Num {
                id: id.to_owned(),
                input: "quote",
                label: "종가".to_owned(),
                value: 71_300.0,
                unit: Unit::Krw,
                decimals: 0,
                grade: Grade::A,
                source: "lake D1".to_owned(),
                available_ns: at,
            };
            assert!(b.number(num("Q-CLOSE", 10)).is_some());
            assert!(b.number(num("Q-CLOSE", 10)).is_none(), "an id once");
            assert!(
                b.number(num("Q-LATE", as_of + 1)).is_none(),
                "after the instant"
            );
            b.ok("quote");
            b.finish().unwrap()
        };
        // Instants a microsecond apart or more: `as_of` is written at microsecond precision.
        let (a, b) = (make(100_000), make(200_000));
        assert_eq!(a.evidence.len(), 1);
        assert_eq!(a.evidence[0].display, "71,300원");
        assert_ne!(a.as_of, b.as_of);
        assert_eq!(a.bundle_id, b.bundle_id, "the same content, the same id");
    }
}
