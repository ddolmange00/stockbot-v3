//! `governance` — the four axes of the Python's OpenDART governance load (`load_governance_events`,
//! `dart_governance_events.py`; `governance_loader`, KRP:1600-1655) from what the lakes keep
//! instead of seven DART calls an analysis:
//!
//! * insiders (`elestock`) and 5 % holders (`majorstock`): the whole-history answers
//!   `stock-filings dart-ownership` keeps in the provider cache (`source=dart`, `elestock_<corp>` /
//!   `majorstock_<corp>`, `{"request", "payload"}` — the same answers `ownership.v1` is made of),
//!   each filing available from its receipt day's next 00:00 UTC
//!   ([`crate::ownership::day_after_ns`]); newest [`INSIDER_LIMIT`] / [`HOLDER_LIMIT`];
//! * treasury and dilution decisions (`tsstkAqDecsn` · `tsstkDpDecsn` · `cvbdIsDecsn` ·
//!   `bdwtIsDecsn` · `piicDecsn`): the canonical `events.v1` DS005 rows (`source=dart_ds005`, the
//!   DART detail rows verbatim in `payload.detail`), ingested by the cutoff, receipts within
//!   [`WINDOW_DAYS`] of the cutoff's Seoul day, a receipt's highest revision; corrections left out
//!   (the typed APIs index the original decision);
//! * each row parsed as the Python parsers (`parse_insider_trades` … `parse_rights_offerings`);
//!   an empty axis says why — no rows in the window, not collected, or the source unreadable
//!   (the Python's "조회 실패" becomes the source's state: this assembler calls nothing).

use std::collections::{BTreeMap, HashMap};

use arrow::array::{Date32Array, Int64Array, StringArray, UInt32Array};
use serde_json::Value;

use crate::ingest::read_committed;
use crate::ownership::{dart::receipt_day, day_after_ns};
use crate::py_compat::{PyDict, PyValue};
use crate::table::{column, opt_date, opt_str};
use crate::time::{date_label, date_of};

use super::issuer::Filer;
use super::{Evidence, Fail, Loaded, Outcome, Request, kst_day, revision};

/// The evidence source when nothing answered.
pub const SOURCE: &str = "opendart_governance";
/// Newest insider reports kept (`DEFAULT_INSIDER_LIMIT`).
pub const INSIDER_LIMIT: usize = 30;
/// Newest 5 % reports kept (`DEFAULT_MAJOR_HOLDER_LIMIT`).
pub const HOLDER_LIMIT: usize = 20;
/// The decisions' window, days (`DEFAULT_GOVERNANCE_LOOKBACK_DAYS`).
pub const WINDOW_DAYS: i32 = 1095;
/// The events source.
pub const DS005: &str = "dart_ds005";

/// DART's "no value" (`_text`): `-`, empty, null.
fn text(v: &Value) -> Option<String> {
    let t = match v {
        Value::Null => return None,
        Value::String(s) => s.trim().to_string(),
        other => other.to_string(),
    };
    (!t.is_empty() && t != "-").then_some(t)
}

/// `_number`: `(123)` negative, `,` and `%` dropped; not a number = none.
pub fn number(v: &Value) -> Option<f64> {
    let t = text(v)?;
    let negative = t.starts_with('(') && t.ends_with(')');
    let body = if negative {
        &t[1..t.len() - 1]
    } else {
        t.as_str()
    };
    let normalized = body.replace([',', '%'], "");
    let n = normalized
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())?;
    Some(if negative { -n } else { n })
}

/// `_iso_date`: `YYYY-MM-DD` · `YYYYMMDD` · `YYYY년 MM월 DD일`; another spelling = none.
pub fn iso_date(v: &Value) -> Option<String> {
    // A spelling that is no civil date (`2026-02-30`) is none: the contract refuses it.
    spelled_date(v).filter(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok())
}

fn spelled_date(v: &Value) -> Option<String> {
    let t = text(v)?;
    let b = t.as_bytes();
    if b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && t.replace('-', "").bytes().all(|c| c.is_ascii_digit())
    {
        return Some(t);
    }
    if b.len() == 8 && b.iter().all(u8::is_ascii_digit) {
        return Some(format!("{}-{}-{}", &t[..4], &t[4..6], &t[6..]));
    }
    let parts: Vec<&str> = t
        .split(['년', '월', '일'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() == 3 && t.contains('년') && t.contains('월') && t.trim_end().ends_with('일') {
        let (y, m, d) = (
            parts[0],
            parts[1].parse::<u32>().ok()?,
            parts[2].parse::<u32>().ok()?,
        );
        if y.len() == 4 && y.bytes().all(|c| c.is_ascii_digit()) {
            return Some(format!("{y}-{m:02}-{d:02}"));
        }
    }
    None
}

fn receipt_date(receipt: &str) -> Option<String> {
    receipt_day(receipt).map(date_label)
}

fn s(v: Option<String>) -> PyValue {
    v.map_or(PyValue::Null, PyValue::Str)
}

fn f(v: Option<f64>) -> PyValue {
    v.map_or(PyValue::Null, PyValue::Float)
}

fn nn(v: Option<f64>) -> Option<f64> {
    v.filter(|x| *x >= 0.0)
}

/// One parsed row: its filed day, receipt and `to_dict()`.
pub type Row = (String, String, PyValue);

/// `parse_insider_trades` of one `elestock` row.
pub fn insider(row: &Value) -> Option<Row> {
    let filed = iso_date(&row["rcept_dt"])?;
    let receipt = text(&row["rcept_no"])?;
    let mut d = PyDict::new();
    d.set("filed_date", filed.as_str());
    d.set("receipt_no", receipt.as_str());
    d.set(
        "reporter",
        text(&row["repror"]).unwrap_or_else(|| "미상".to_string()),
    );
    d.set("officer_role", s(text(&row["isu_exctv_ofcps"])));
    d.set("registration", s(text(&row["isu_exctv_rgist_at"])));
    d.set("major_shareholder", s(text(&row["isu_main_shrholdr"])));
    d.set("shares_after", f(number(&row["sp_stock_lmp_cnt"])));
    d.set("shares_change", f(number(&row["sp_stock_lmp_irds_cnt"])));
    d.set("ownership_pct", f(number(&row["sp_stock_lmp_rate"])));
    d.set(
        "ownership_change_pct",
        f(number(&row["sp_stock_lmp_irds_rate"])),
    );
    for name in [
        "transaction_date",
        "transaction_code",
        "transaction_price",
        "security_title",
        "ownership_nature",
        "derivative",
    ] {
        d.set(name, PyValue::Null);
    }
    Some((filed, receipt, PyValue::Dict(d)))
}

/// `parse_major_holder_changes` of one `majorstock` row.
pub fn holder(row: &Value) -> Option<Row> {
    let filed = iso_date(&row["rcept_dt"])?;
    let receipt = text(&row["rcept_no"])?;
    let mut d = PyDict::new();
    d.set("filed_date", filed.as_str());
    d.set("receipt_no", receipt.as_str());
    d.set(
        "reporter",
        text(&row["repror"]).unwrap_or_else(|| "미상".to_string()),
    );
    d.set("report_type", s(text(&row["report_tp"])));
    d.set("shares", f(number(&row["stkqy"])));
    d.set("shares_change", f(number(&row["stkqy_irds"])));
    d.set("holding_pct", f(number(&row["stkrt"])));
    d.set("holding_pct_change", f(number(&row["stkrt_irds"])));
    d.set("contract_shares", f(number(&row["ctr_stkqy"])));
    d.set("contract_pct", f(number(&row["ctr_stkrt"])));
    d.set("reason", s(text(&row["report_resn"])));
    for name in [
        "event_date",
        "issuer_cik",
        "cusip",
        "security_title",
        "previous_accession",
        "rule",
        "sole_voting_power",
        "shared_voting_power",
        "sole_dispositive_power",
        "shared_dispositive_power",
    ] {
        d.set(name, PyValue::Null);
    }
    Some((filed, receipt, PyValue::Dict(d)))
}

fn sum(row: &Value, keys: &[&str]) -> Option<f64> {
    let values: Vec<f64> = keys.iter().filter_map(|k| number(&row[*k])).collect();
    (!values.is_empty()).then(|| crate::py_compat::py_sum(&values))
}

/// `parse_treasury_acquisitions` / `parse_treasury_disposals` of one detail row.
pub fn treasury(endpoint: &str, receipt: &str, row: &Value) -> Option<Row> {
    let filed = receipt_date(receipt)?;
    let acquire = endpoint == "tsstkAqDecsn";
    let (p, kind) = if acquire {
        ("aq", "ACQUISITION")
    } else {
        ("dp", "DISPOSAL")
    };
    let mut d = PyDict::new();
    d.set("kind", kind);
    d.set("filed_date", filed.as_str());
    d.set("receipt_no", receipt);
    d.set(
        "common_shares",
        f(nn(number(&row[format!("{p}pln_stk_ostk").as_str()]))),
    );
    d.set(
        "preferred_shares",
        f(nn(number(&row[format!("{p}pln_stk_estk").as_str()]))),
    );
    let (common_price, preferred_price) = (format!("{p}pln_prc_ostk"), format!("{p}pln_prc_estk"));
    d.set(
        "amount_krw",
        f(nn(sum(
            row,
            &[common_price.as_str(), preferred_price.as_str()],
        ))),
    );
    d.set(
        "decided_date",
        s(iso_date(&row[format!("{p}_dd").as_str()])),
    );
    let (start, end) = if acquire {
        ("aqexpd_bgd", "aqexpd_edd")
    } else {
        ("dpprpd_bgd", "dpprpd_edd")
    };
    d.set("period_start", s(iso_date(&row[start])));
    d.set("period_end", s(iso_date(&row[end])));
    d.set("purpose", s(text(&row[format!("{p}_pp").as_str()])));
    let method = if acquire {
        text(&row["aq_mth"])
    } else {
        let channels: Vec<&str> = [
            ("dp_m_mkt", "장내처분"),
            ("dp_m_ovtm", "시간외대량"),
            ("dp_m_otc", "장외처분"),
            ("dp_m_etc", "기타처분"),
        ]
        .iter()
        .filter(|(k, _)| text(&row[*k]).is_some())
        .map(|(_, label)| *label)
        .collect();
        (!channels.is_empty()).then(|| channels.join(" · "))
    };
    d.set("method", s(method));
    Some((filed, receipt.to_string(), PyValue::Dict(d)))
}

fn funding_purpose(row: &Value) -> Option<String> {
    let parts: Vec<String> = [
        ("fdpp_fclt", "시설자금"),
        ("fdpp_bsninh", "영업양수자금"),
        ("fdpp_op", "운영자금"),
        ("fdpp_dtrp", "채무상환자금"),
        ("fdpp_ocsa", "타법인증권취득자금"),
        ("fdpp_etc", "기타자금"),
    ]
    .iter()
    .filter_map(|(k, label)| text(&row[*k]).map(|v| format!("{label} {v}")))
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// `parse_convertible_bonds` / `parse_warrant_bonds` / `parse_rights_offerings` of one detail row.
pub fn dilution(endpoint: &str, receipt: &str, row: &Value) -> Option<Row> {
    let filed = receipt_date(receipt)?;
    let mut d = PyDict::new();
    match endpoint {
        "cvbdIsDecsn" | "bdwtIsDecsn" => {
            let cb = endpoint == "cvbdIsDecsn";
            let (kind, price, shares, ratio) = if cb {
                (
                    "CONVERTIBLE_BOND",
                    "cv_prc",
                    "cvisstk_cnt",
                    "cvisstk_tisstk_vs",
                )
            } else {
                (
                    "WARRANT_BOND",
                    "ex_prc",
                    "nstk_isstk_cnt",
                    "nstk_isstk_tisstk_vs",
                )
            };
            let floor = nn(number(&row["act_mktprcfl_cvprc_lwtrsprc"]));
            let mut security = text(&row["bd_knd"]);
            if !cb && let Some(separable) = text(&row["bdwt_div_atn"]) {
                security = Some(match security {
                    Some(k) => format!("{k} ({separable})"),
                    None => separable,
                });
            }
            d.set("kind", kind);
            d.set("filed_date", filed.as_str());
            d.set("receipt_no", receipt);
            d.set("new_shares", f(nn(number(&row[shares]))));
            d.set("shares_vs_total_pct", f(nn(number(&row[ratio]))));
            d.set("conversion_price", f(nn(number(&row[price]))));
            d.set("refix", floor.is_some());
            d.set("refix_floor_price", f(floor));
            d.set("face_amount_krw", f(nn(number(&row["bd_fta"]))));
            d.set("decided_date", s(iso_date(&row["bddd"])));
            d.set("issue_method", s(text(&row["bdis_mthn"])));
            d.set("security_kind", s(security));
            d.set("funding_purpose", s(funding_purpose(row)));
        }
        "piicDecsn" => {
            let new_total = sum(row, &["nstk_ostk_cnt", "nstk_estk_cnt"]);
            let before = sum(row, &["bfic_tisstk_ostk", "bfic_tisstk_estk"]);
            let pct = match (new_total, before) {
                (Some(n), Some(b)) if b != 0.0 => Some(n / b * 100.0),
                _ => None,
            };
            d.set("kind", "RIGHTS_OFFERING");
            d.set("filed_date", filed.as_str());
            d.set("receipt_no", receipt);
            d.set("new_shares", f(nn(new_total)));
            d.set("shares_vs_total_pct", f(nn(pct)));
            d.set("conversion_price", PyValue::Null);
            d.set("refix", false);
            d.set("refix_floor_price", PyValue::Null);
            d.set("face_amount_krw", PyValue::Null);
            d.set("decided_date", PyValue::Null);
            d.set("issue_method", s(text(&row["ic_mthn"])));
            d.set("security_kind", PyValue::Null);
            d.set("funding_purpose", s(funding_purpose(row)));
        }
        _ => return None,
    }
    Some((filed, receipt.to_string(), PyValue::Dict(d)))
}

/// The newest `limit` rows, newest first (`(filed, receipt)` descending).
fn newest(mut rows: Vec<Row>, limit: usize) -> Vec<Row> {
    rows.sort_by(|a, b| (&b.0, &b.1).cmp(&(&a.0, &a.1)));
    rows.truncate(limit);
    rows
}

/// What one whole-history cache entry gave: its rows by the cutoff, or why none.
fn history(
    lakes: super::Lakes<'_>,
    request: &Request,
    key: &str,
    parse: fn(&Value) -> Option<Row>,
) -> std::result::Result<Vec<Row>, String> {
    let found = crate::provider_cache::get(lakes.analysis, "dart", &[key.to_string()])
        .map_err(|_| format!("provider_cache dart {key} 읽기 실패(LakeReadError)"))?;
    let Some(entry) = found.get(key) else {
        return Err(format!(
            "미수집(provider_cache dart {key} 없음 — stock-filings dart-ownership 범위 밖)"
        ));
    };
    let record: Value = serde_json::from_str(&entry.record)
        .map_err(|_| format!("provider_cache dart {key} JSON 아님"))?;
    let payload = &record["payload"];
    match payload["status"].as_str() {
        Some("000") | Some("013") | None => {}
        Some(other) => return Err(format!("{key}: DART status={other}")),
    }
    Ok(payload["list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| {
            text(&row["rcept_no"])
                .and_then(|r| receipt_day(&r))
                .is_some_and(|day| day_after_ns(day) <= request.cutoff_ns)
        })
        .filter_map(parse)
        .collect())
}

/// One DS005 decision as the events lake holds it.
#[derive(Clone, Debug)]
pub struct Decision {
    /// The DS005 endpoint (`tsstkAqDecsn` …).
    pub endpoint: String,
    /// The receipt (`rcept_no`).
    pub receipt: String,
    /// The event row's revision.
    pub revision: u32,
    /// The DART detail rows verbatim.
    pub detail: Vec<Value>,
}

fn is_correction(title: &str) -> bool {
    title.contains("정정]")
}

/// The instrument's DS005 decisions of `endpoints` ingested by the cutoff, filed in `[from, to]`
/// (`Date32`), each receipt's highest revision.
fn decisions(
    canonical: &std::path::Path,
    id: &str,
    request: &Request,
    from: i32,
    to: i32,
) -> crate::error::Result<Vec<Decision>> {
    let year = |day: i32| date_of(day).map_or(1970, |d| chrono::Datelike::year(&d));
    let mut held: HashMap<String, Decision> = HashMap::new();
    for y in year(from)..=year(to) + 1 {
        let partition = format!("market=KR/source={DS005}/period={y:04}");
        let Some((_, batches)) = read_committed(
            canonical,
            stock_domain::canonical::EVENTS_DATASET,
            &partition,
        )?
        else {
            continue;
        };
        for batch in &batches {
            let instruments = column::<StringArray>(batch, "instrument_id")?;
            let ids = column::<StringArray>(batch, "source_event_id")?;
            let kinds = column::<StringArray>(batch, "source_event_kind")?;
            let days = column::<Date32Array>(batch, "available_date")?;
            let ingested = column::<Int64Array>(batch, "ingested_at_ns")?;
            let revisions = column::<UInt32Array>(batch, "revision")?;
            let payloads = column::<StringArray>(batch, "payload_json")?;
            for i in 0..batch.num_rows() {
                if opt_str(instruments, i) != Some(id)
                    || ingested.value(i) > request.cutoff_ns
                    || opt_date(days, i).is_none_or(|d| d > to)
                {
                    continue;
                }
                let Some(endpoint) = opt_str(kinds, i).and_then(|k| k.strip_prefix("DS005:"))
                else {
                    continue;
                };
                let receipt = ids.value(i);
                let Some(filed) = receipt_day(receipt) else {
                    continue;
                };
                if filed < from || filed > to {
                    continue;
                }
                let revision = revisions.value(i);
                if held.get(receipt).is_some_and(|d| d.revision >= revision) {
                    continue;
                }
                let payload: Value = serde_json::from_str(payloads.value(i)).map_err(|e| {
                    crate::error::invalid(format!("events/{partition}: payload: {e}"))
                })?;
                let title = payload["report"]["report_nm"].as_str().unwrap_or_default();
                if payload["correction"].as_bool().unwrap_or(false) || is_correction(title) {
                    held.remove(receipt);
                    continue;
                }
                held.insert(
                    receipt.to_string(),
                    Decision {
                        endpoint: endpoint.to_string(),
                        receipt: receipt.to_string(),
                        revision,
                        detail: payload["detail"].as_array().cloned().unwrap_or_default(),
                    },
                );
            }
        }
    }
    let mut out: Vec<Decision> = held.into_values().collect();
    out.sort_by(|a, b| a.receipt.cmp(&b.receipt));
    Ok(out)
}

/// `governance` of `request` read for the filer `filer` (module doc).
pub fn load(lakes: super::Lakes<'_>, request: &Request, filer: &Filer) -> Outcome {
    let corp = &filer.corp_code;
    let end = kst_day(request);
    let start = end - WINDOW_DAYS;
    let insiders = history(lakes, request, &format!("elestock_{corp}"), insider);
    let holders = history(lakes, request, &format!("majorstock_{corp}"), holder);
    let id = super::lake::instrument_id(lakes.canonical, &filer.code, request.cutoff_ns);
    let found = match id {
        Ok(Some(id)) => decisions(lakes.canonical, &id, request, start, end)
            .map_err(|_| "events dart_ds005 읽기 실패(LakeReadError)".to_string()),
        Ok(None) => Err(format!(
            "KR 심볼 마스터에 {} 시점의 {} 없음 — events dart_ds005 를 연결할 수 없음",
            request.pit_cutoff, filer.code
        )),
        Err(_) => Err("KR 심볼 마스터를 읽지 못함".to_string()),
    };
    from_parts(request, filer, insiders, holders, found)
}

/// `governance` of `request` from the filer's insider and 5 % rows read by the cutoff (or why
/// none were read) and its DS005 decisions of the window (or why none) — no I/O.
pub fn from_parts(
    request: &Request,
    filer: &Filer,
    insiders: std::result::Result<Vec<Row>, String>,
    holders: std::result::Result<Vec<Row>, String>,
    found: std::result::Result<Vec<Decision>, String>,
) -> Outcome {
    let corp = &filer.corp_code;
    let end = kst_day(request);
    let start = end - WINDOW_DAYS;
    let (start_text, end_text) = (
        date_label(start).replace('-', ""),
        date_label(end).replace('-', ""),
    );
    let mut sources: Vec<&str> = Vec::new();
    let mut blank: Vec<(&str, String)> = Vec::new();
    let mut failed_axes = 0_usize;

    let insiders = match insiders {
        Ok(rows) => {
            sources.push("elestock");
            if rows.is_empty() {
                blank.push((
                    "insider_trades",
                    "보고 없음(elestock 전체 이력 — 컷오프 전 접수 0건)".to_string(),
                ));
            }
            newest(rows, INSIDER_LIMIT)
        }
        Err(why) => {
            failed_axes += 1;
            blank.push(("insider_trades", why));
            Vec::new()
        }
    };
    let holders = match holders {
        Ok(rows) => {
            sources.push("majorstock");
            if rows.is_empty() {
                blank.push((
                    "major_holders",
                    "보고 없음(majorstock 전체 이력 — 컷오프 전 접수 0건)".to_string(),
                ));
            }
            newest(rows, HOLDER_LIMIT)
        }
        Err(why) => {
            failed_axes += 1;
            blank.push(("major_holders", why));
            Vec::new()
        }
    };
    let (mut treasury_rows, mut dilution_rows) = (Vec::new(), Vec::new());
    match &found {
        Ok(list) => {
            for decision in list {
                for row in &decision.detail {
                    match decision.endpoint.as_str() {
                        "tsstkAqDecsn" | "tsstkDpDecsn" => {
                            treasury_rows.extend(treasury(
                                &decision.endpoint,
                                &decision.receipt,
                                row,
                            ));
                        }
                        "cvbdIsDecsn" | "bdwtIsDecsn" | "piicDecsn" => {
                            dilution_rows.extend(dilution(
                                &decision.endpoint,
                                &decision.receipt,
                                row,
                            ));
                        }
                        _ => {}
                    }
                }
                let endpoint = decision.endpoint.as_str();
                if let Some(name) = [
                    "tsstkAqDecsn",
                    "tsstkDpDecsn",
                    "cvbdIsDecsn",
                    "bdwtIsDecsn",
                    "piicDecsn",
                ]
                .into_iter()
                .find(|e| *e == endpoint)
                    && !sources.contains(&name)
                {
                    sources.push(name);
                }
            }
            let none =
                format!("조회창({start_text}~{end_text})에 해당 공시 없음(events dart_ds005)");
            if treasury_rows.is_empty() {
                blank.push(("treasury_events", none.clone()));
            }
            if dilution_rows.is_empty() {
                blank.push(("dilution_events", none));
            }
        }
        Err(why) => {
            failed_axes += 2;
            blank.push(("treasury_events", why.clone()));
            blank.push(("dilution_events", why.clone()));
        }
    }
    if failed_axes == 4 {
        return Err(Fail::Unavailable(format!(
            "지배구조 네 축 원천을 모두 읽지 못함: {}",
            blank
                .iter()
                .map(|(axis, why)| format!("{axis}: {why}"))
                .collect::<Vec<_>>()
                .join("; ")
        )));
    }
    let treasury_rows = newest(treasury_rows, usize::MAX);
    let dilution_rows = newest(dilution_rows, usize::MAX);
    let first = |rows: &[Row]| rows.first().map(|r| r.1.clone()).unwrap_or_default();
    let rev = revision(
        "dart_governance_",
        &format!(
            "{}|{corp}|{start_text}|{end_text}|{}|{}|{}|{}|{}|{}|{}|{}",
            request.symbol,
            insiders.len(),
            holders.len(),
            treasury_rows.len(),
            dilution_rows.len(),
            first(insiders.as_slice()),
            first(holders.as_slice()),
            first(treasury_rows.as_slice()),
            first(dilution_rows.as_slice())
        ),
    );
    // Axis order as the contract lists them.
    let order = [
        "insider_trades",
        "major_holders",
        "treasury_events",
        "dilution_events",
    ];
    let mut by_axis: BTreeMap<usize, (&str, String)> = BTreeMap::new();
    for (axis, why) in blank {
        if let Some(i) = order.iter().position(|a| *a == axis) {
            by_axis.insert(i, (axis, why));
        }
    }
    let reasons: Vec<(&str, String)> = by_axis.into_values().collect();
    let evidence = Evidence::usable(
        "governance",
        &if sources.is_empty() {
            SOURCE.to_string()
        } else {
            sources.join("+")
        },
        rev.clone(),
        vec![rev.clone()],
        &request.pit_cutoff,
        false,
        Some(1.0),
        (!reasons.is_empty()).then(|| {
            reasons
                .iter()
                .map(|(axis, why)| format!("{axis}: {why}"))
                .collect::<Vec<_>>()
                .join("; ")
        }),
    );
    let list = |rows: Vec<Row>| PyValue::List(rows.into_iter().map(|r| r.2).collect());
    let mut d = PyDict::new();
    d.set("as_of", request.pit_cutoff.as_str());
    d.set("source_revision", rev.as_str());
    d.set("insider_trades", list(insiders));
    d.set("major_holders", list(holders));
    d.set("treasury_events", list(treasury_rows));
    d.set("dilution_events", list(dilution_rows));
    d.set("repurchase_periods", PyValue::List(Vec::new()));
    d.set("dilution_proxies", PyValue::List(Vec::new()));
    d.set("window_start", date_label(start));
    d.set("window_end", date_label(end));
    d.set("sources", PyValue::str_list(&sources));
    d.set(
        "blank_reasons",
        PyValue::List(
            reasons
                .iter()
                .map(|(axis, why)| {
                    PyValue::List(vec![PyValue::from(*axis), PyValue::from(why.as_str())])
                })
                .collect(),
        ),
    );
    Ok(Loaded {
        evidence,
        payload: PyValue::Dict(d),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dart_numbers_and_dates_read_as_the_python_parsers() {
        assert_eq!(number(&json!("(1,234)")), Some(-1234.0));
        assert_eq!(number(&json!("12.5%")), Some(12.5));
        assert_eq!(number(&json!("-")), None);
        assert_eq!(number(&json!("주주총회 결의")), None);
        assert_eq!(
            iso_date(&json!("2026년 01월 28일")).as_deref(),
            Some("2026-01-28")
        );
        assert_eq!(iso_date(&json!("20260128")).as_deref(), Some("2026-01-28"));
        assert_eq!(
            iso_date(&json!("2026-01-28")).as_deref(),
            Some("2026-01-28")
        );
        assert_eq!(iso_date(&json!("1월")), None);
    }

    #[test]
    fn decisions_parse_into_the_contract_rows() {
        let row = json!({"aqpln_stk_ostk": "1,000", "aqpln_prc_ostk": "5,000,000", "aqpln_prc_estk": "-",
            "aq_dd": "2026년 01월 28일", "aqexpd_bgd": "2026년 01월 29일", "aqexpd_edd": "2026년 04월 28일",
            "aq_pp": "주가안정", "aq_mth": "장내매수"});
        let (filed, _, d) = treasury("tsstkAqDecsn", "20260128000123", &row).expect("treasury");
        assert_eq!(filed, "2026-01-28");
        let d = d.as_dict().expect("dict");
        assert_eq!(d.get("amount_krw"), Some(&PyValue::Float(5_000_000.0)));
        assert_eq!(
            d.get("decided_date").and_then(PyValue::as_str),
            Some("2026-01-28")
        );
        let cb = json!({"cv_prc": "10,000", "cvisstk_cnt": "100", "cvisstk_tisstk_vs": "1.5",
            "act_mktprcfl_cvprc_lwtrsprc": "7,000", "bd_fta": "1,000,000", "fdpp_op": "500"});
        let (_, _, d) = dilution("cvbdIsDecsn", "20260201000001", &cb).expect("cb");
        let d = d.as_dict().expect("dict");
        assert_eq!(d.get("refix"), Some(&PyValue::Bool(true)));
        assert_eq!(
            d.get("funding_purpose").and_then(PyValue::as_str),
            Some("운영자금 500")
        );
        let piic =
            json!({"nstk_ostk_cnt": "100", "bfic_tisstk_ostk": "1,000", "ic_mthn": "주주배정"});
        let (_, _, d) = dilution("piicDecsn", "20260301000001", &piic).expect("piic");
        assert_eq!(
            d.as_dict().and_then(|d| d.get("shares_vs_total_pct")),
            Some(&PyValue::Float(10.0))
        );
    }
}
