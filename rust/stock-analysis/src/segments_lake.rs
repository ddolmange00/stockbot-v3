//! The one write path of `segments.v1` (RPT-N8): every producer (KR `crate::segments_kr`, US
//! `crate::segments_us`) hands its figures here as [`SegmentDraft`]s.
//!
//! * Partition `segments/source=<source>/period=<fiscal_end year>` (`segments_partition_segment`).
//! * Lineage: the contract's logical key (source, instrument, fiscal period, scope, axis, member,
//!   metric). Every kept filing is offered each run, so one figure can come from several filings
//!   (this year's report restates last year's figure): a key's drafts are taken oldest statement
//!   first (availability, then filing). One with the latest's value, currency and name adds
//!   nothing; a changed one available later than the latest is the next revision (`supersedes` =
//!   the latest's id); a changed one available no later than the latest is an older statement a
//!   later filing replaced, and adds nothing. Runs are idempotent. Committed rows never change.
//! * A row's id: `<source>:<sha256(logical key)[:24]>:<revision>`.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::RecordBatch;
use sha2::{Digest, Sha256};
use stock_domain::canonical::{
    SEGMENTS_DATASET, SegmentRow, date32_year, segments_batch, validate_partition,
    validate_segments_batches, visit_segment_rows,
};
use stock_domain::lake::segments_partition_segment;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::schema::SEGMENTS_V1;

use crate::error::{Result, invalid};
use crate::ingest::read_committed;

/// The `metric_id`s a segment's revenue is written as, preferred first (KR: the 영업부문 note's
/// IFRS concepts; US: the 10-K's US-GAAP ones) — a reader picks one per table.
pub const REVENUE: [&str; 4] = [
    "ifrs-full:Revenue",
    "ifrs-full:RevenueFromContractsWithCustomers",
    "us-gaap:Revenues",
    "us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax",
];

/// The `metric_id`s a segment's operating profit is written as, preferred first.
pub const OPERATING_PROFIT: [&str; 3] = [
    "dart:OperatingIncomeLoss",
    "ifrs-full:ProfitLossFromOperatingActivities",
    "us-gaap:OperatingIncomeLoss",
];

/// One figure before its revision is known (the columns of `segments.v1` it states).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegmentDraft {
    /// The source (the partition's `source=`).
    pub source_id: &'static str,
    /// The filer's symbol-master id.
    pub instrument_id: String,
    /// The filing (DART `rcept_no`, SEC accession).
    pub filing_id: String,
    /// The document's lineage.
    pub source_revision: String,
    /// The form as written.
    pub form: String,
    /// `FY` · `H` · `Q`.
    pub fiscal_kind: &'static str,
    /// Fiscal period start (Date32; an instant's start is its end).
    pub fiscal_start: i32,
    /// Fiscal period end (Date32).
    pub fiscal_end: i32,
    /// `CONSOLIDATED` · `SEPARATE`.
    pub scope: &'static str,
    /// `XBRL_DIMENSION` · `DISCLOSED_TABLE` · `OPERATING_SEGMENT_NOTE`.
    pub basis: &'static str,
    /// The axis QName.
    pub axis: String,
    /// The member QName.
    pub member_raw: String,
    /// The member's display name.
    pub segment_name: String,
    /// The metric QName (`ifrs-full:Revenue`).
    pub metric_id: String,
    /// The amount, exact (raw, scale).
    pub value: (i64, u8),
    /// ISO-4217.
    pub currency: String,
    /// The exact availability (`EXACT`).
    pub available_at_ns: Option<i64>,
    /// The date-only availability (`NEXT_SESSION`).
    pub available_date: Option<i32>,
    /// `EXACT` · `NEXT_SESSION`.
    pub availability_policy: &'static str,
    /// When the document was received.
    pub ingested_at_ns: i64,
    /// The canonical attrs JSON.
    pub attrs_json: String,
}

impl SegmentDraft {
    /// When it became knowable: `EXACT` its instant, `NEXT_SESSION` the UTC midnight after its
    /// date.
    fn available_ns(&self) -> i64 {
        available_ns(self.available_at_ns, self.available_date)
    }

    /// The logical key (`segment_logical_key`'s parts).
    fn logical(&self) -> String {
        logical(
            self.source_id,
            &self.instrument_id,
            self.fiscal_start,
            self.fiscal_end,
            self.scope,
            &self.axis,
            &self.member_raw,
            &self.metric_id,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn logical(
    source: &str,
    instrument: &str,
    start: i32,
    end: i32,
    scope: &str,
    axis: &str,
    member: &str,
    metric: &str,
) -> String {
    format!("{source}|{instrument}|{start}|{end}|{scope}|{axis}|{member}|{metric}")
}

/// A row's availability instant (`i64::MIN` when it states none — the contract refuses those).
fn available_ns(at: Option<i64>, date: Option<i32>) -> i64 {
    at.or_else(|| date.map(crate::ownership::day_after_ns))
        .unwrap_or(i64::MIN)
}

/// The id of a figure's revision.
fn row_id(source: &str, logical: &str, revision: u32) -> String {
    let digest = hex::encode(Sha256::digest(logical.as_bytes()));
    format!("{source}:{}:{revision}", &digest[..24])
}

/// One partition's write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FigureWrite {
    /// The partition below `segments/`.
    pub partition: String,
    /// Figures offered.
    pub offered: usize,
    /// First revisions written.
    pub added: usize,
    /// Changed figures written as their next revision.
    pub revised: usize,
    /// Figures held unchanged.
    pub held: usize,
    /// Changed figures an earlier filing stated than the one held (a later filing replaced them).
    pub older: usize,
    /// The committed generation (0 on a dry run or with nothing written).
    pub generation: u64,
}

/// What makes a figure's revision differ from the last.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Content {
    value_raw: Option<i64>,
    value_scale: Option<u8>,
    currency: Option<String>,
    segment_name: String,
}

/// A logical figure's latest revision.
struct Held {
    revision: u32,
    id: String,
    content: Content,
    available_ns: i64,
}

/// Commits `drafts` onto their partitions of the canonical lake `root` (module doc) as
/// `writer_id`, the run's `source_revisions` on each generation; `dry_run` counts only.
///
/// # Errors
///
/// A partition that cannot be read, a figure the contract refuses, or a commit the lake refused.
pub fn commit(
    root: &Path,
    drafts: &[SegmentDraft],
    writer_id: &str,
    source_revisions: &[String],
    dry_run: bool,
) -> Result<Vec<FigureWrite>> {
    let mut groups: BTreeMap<String, Vec<&SegmentDraft>> = BTreeMap::new();
    for draft in drafts {
        let year = date32_year(draft.fiscal_end).map_err(|e| invalid(e.to_string()))?;
        let segment = segments_partition_segment(draft.source_id, year)
            .map_err(|e| invalid(e.to_string()))?;
        groups.entry(segment).or_default().push(draft);
    }
    let mut out = Vec::new();
    for (segment, incoming) in groups {
        let committed = read_committed(root, SEGMENTS_DATASET, &segment)?;
        let (prev, batches): (u64, Vec<RecordBatch>) = committed.unwrap_or((0, Vec::new()));
        // The latest revision of each logical figure.
        let mut latest: HashMap<String, Held> = HashMap::new();
        for batch in &batches {
            visit_segment_rows(batch, |row| {
                let key = logical(
                    row.source_id,
                    row.instrument_id,
                    row.fiscal_start,
                    row.fiscal_end,
                    row.scope,
                    row.axis,
                    row.member_raw,
                    row.metric_id,
                );
                if latest
                    .get(&key)
                    .is_none_or(|held| row.revision > held.revision)
                {
                    latest.insert(
                        key,
                        Held {
                            revision: row.revision,
                            id: row.segment_row_id.to_owned(),
                            content: Content {
                                value_raw: row.value_raw,
                                value_scale: row.value_scale,
                                currency: row.currency.map(str::to_owned),
                                segment_name: row.segment_name.to_owned(),
                            },
                            available_ns: available_ns(row.available_at_ns, row.available_date),
                        },
                    );
                }
                Ok(())
            })
            .map_err(|e| invalid(format!("{segment}: {e}")))?;
        }
        let mut write = FigureWrite {
            partition: segment.clone(),
            offered: incoming.len(),
            ..FigureWrite::default()
        };
        // Each logical figure's drafts, oldest statement first (module doc).
        let mut by_key: BTreeMap<String, Vec<&SegmentDraft>> = BTreeMap::new();
        for draft in incoming {
            by_key.entry(draft.logical()).or_default().push(draft);
        }
        // (draft, revision, row id, supersedes, attrs digest)
        type Row<'d> = (&'d SegmentDraft, u32, String, Option<String>, [u8; 32]);
        let mut rows: Vec<Row<'_>> = Vec::new();
        for (key, mut drafts) in by_key {
            drafts.sort_by(|a, b| {
                (a.available_ns(), &a.filing_id).cmp(&(b.available_ns(), &b.filing_id))
            });
            for draft in drafts {
                let content = Content {
                    value_raw: Some(draft.value.0),
                    value_scale: Some(draft.value.1),
                    currency: Some(draft.currency.clone()),
                    segment_name: draft.segment_name.clone(),
                };
                let at = draft.available_ns();
                let (revision, supersedes) = match latest.get(&key) {
                    Some(held) if held.content == content => {
                        write.held += 1;
                        continue;
                    }
                    Some(held) if at <= held.available_ns => {
                        write.older += 1;
                        continue;
                    }
                    Some(held) => {
                        write.revised += 1;
                        (held.revision + 1, Some(held.id.clone()))
                    }
                    None => {
                        write.added += 1;
                        (0, None)
                    }
                };
                let id = row_id(draft.source_id, &key, revision);
                let digest: [u8; 32] = Sha256::digest(draft.attrs_json.as_bytes()).into();
                latest.insert(
                    key.clone(),
                    Held {
                        revision,
                        id: id.clone(),
                        content,
                        available_ns: at,
                    },
                );
                rows.push((draft, revision, id, supersedes, digest));
            }
        }
        if rows.is_empty() || dry_run {
            out.push(write);
            continue;
        }
        let segment_rows: Vec<SegmentRow<'_>> = rows
            .iter()
            .map(|(draft, revision, id, supersedes, digest)| SegmentRow {
                segment_row_id: id,
                source_id: draft.source_id,
                source_revision: &draft.source_revision,
                instrument_id: &draft.instrument_id,
                filing_id: &draft.filing_id,
                form: &draft.form,
                fiscal_kind: draft.fiscal_kind,
                fiscal_start: draft.fiscal_start,
                fiscal_end: draft.fiscal_end,
                scope: draft.scope,
                basis: draft.basis,
                axis: &draft.axis,
                member_raw: &draft.member_raw,
                segment_name: &draft.segment_name,
                metric_id: &draft.metric_id,
                value_raw: Some(draft.value.0),
                value_scale: Some(draft.value.1),
                currency: Some(draft.currency.as_str()),
                share_raw: None,
                share_scale: None,
                available_at_ns: draft.available_at_ns,
                available_date: draft.available_date,
                availability_policy: draft.availability_policy,
                ingested_at_ns: draft.ingested_at_ns,
                revision: *revision,
                supersedes: supersedes.as_deref(),
                attrs_json: &draft.attrs_json,
                attrs_sha256: digest,
                quality: "HEALTHY",
            })
            .collect();
        let batch =
            segments_batch(&segment_rows).map_err(|e| invalid(format!("{segment}: {e}")))?;
        let mut next = batches;
        next.push(batch);
        validate_segments_batches(&next).map_err(|e| invalid(format!("{segment}: {e}")))?;
        validate_partition(SEGMENTS_DATASET, &segment, &next)
            .map_err(|e| invalid(format!("{segment}: {e}")))?;
        let manifest = commit_partition(&CommitRequest {
            root,
            dataset: SEGMENTS_DATASET,
            partition: &segment,
            batches: &next,
            schema_version: SEGMENTS_V1,
            key_columns: &["segment_row_id"],
            expected_prev: prev,
            writer_id,
            source_revisions,
            heartbeat_rows: None,
        })
        .map_err(|e| invalid(format!("{segment}: {e}")))?;
        write.generation = manifest.generation();
        out.push(write);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{OPERATING_PROFIT, REVENUE, SegmentDraft, commit};
    use crate::ingest::read_committed;
    use stock_domain::canonical::{SEGMENTS_DATASET, visit_segment_rows};

    /// Every revenue and operating-profit id is one a producer writes.
    #[test]
    fn the_reader_metrics_are_the_producers() {
        let written: Vec<String> = crate::segments_kr::METRICS
            .iter()
            .map(|concept| crate::segments_kr::metric_id(concept))
            .chain(crate::segments_us::METRICS.iter().map(|m| (*m).to_owned()))
            .collect();
        for id in REVENUE.iter().chain(&OPERATING_PROFIT) {
            assert!(written.iter().any(|w| w == id), "{id}");
        }
    }

    struct TempDir(std::path::PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A US figure of FY2024 as the filing `filing` available at `at` states it.
    fn draft(filing: &str, at: i64, value: i64) -> SegmentDraft {
        SegmentDraft {
            source_id: "sec_xbrl_segments",
            instrument_id: "US-000000001".to_owned(),
            filing_id: filing.to_owned(),
            source_revision: format!("sec:10k:{filing}"),
            form: "10-K".to_owned(),
            fiscal_kind: "FY",
            fiscal_start: 19_631,
            fiscal_end: 19_995,
            scope: "CONSOLIDATED",
            basis: "XBRL_DIMENSION",
            axis: "us-gaap:StatementBusinessSegmentsAxis".to_owned(),
            member_raw: "x:AmericasSegmentMember".to_owned(),
            segment_name: "Americas".to_owned(),
            metric_id: "us-gaap:Revenues".to_owned(),
            value: (value, 0),
            currency: "USD".to_owned(),
            available_at_ns: Some(at),
            available_date: None,
            availability_policy: "EXACT",
            ingested_at_ns: at,
            attrs_json: "{}".to_owned(),
        }
    }

    /// (revision, value, supersedes) of the committed rows, by revision.
    fn committed(root: &std::path::Path) -> Vec<(u32, Option<i64>, Option<String>)> {
        let (_, batches) = read_committed(
            root,
            SEGMENTS_DATASET,
            "source=sec_xbrl_segments/period=2024",
        )
        .expect("read")
        .expect("committed");
        let mut out = Vec::new();
        for batch in &batches {
            visit_segment_rows(batch, |row| {
                out.push((
                    row.revision,
                    row.value_raw,
                    row.supersedes.map(str::to_owned),
                ));
                Ok(())
            })
            .expect("rows");
        }
        out.sort();
        out
    }

    /// Two filings stating one figure in one run: the older statement first, the later
    /// restatement its next revision; offering both again adds nothing, and the older one alone
    /// never supersedes the restatement.
    #[test]
    fn a_restated_figure_is_the_next_revision_once() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let tmp = TempDir(
            std::env::temp_dir().join(format!("sa-segments-{}-{nanos}", std::process::id())),
        );
        std::fs::create_dir_all(&tmp.0).expect("temp dir");
        let old = draft("0000000001-25-000001", 1_000, 100);
        let new = draft("0000000001-26-000001", 2_000, 120);
        let revisions = ["test".to_owned()];
        let first = commit(
            &tmp.0,
            &[new.clone(), old.clone()],
            "test",
            &revisions,
            false,
        )
        .expect("commit");
        assert_eq!((first[0].added, first[0].revised), (1, 1));
        let rows = committed(&tmp.0);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[0].0, rows[0].1, rows[0].2.is_none()),
            (0, Some(100), true)
        );
        assert_eq!(
            (rows[1].0, rows[1].1, rows[1].2.is_some()),
            (1, Some(120), true)
        );
        let again = commit(&tmp.0, &[old.clone(), new], "test", &revisions, false).expect("again");
        assert_eq!(
            (again[0].held, again[0].older, again[0].generation),
            (1, 1, 0)
        );
        let stale = commit(&tmp.0, &[old], "test", &revisions, false).expect("stale");
        assert_eq!((stale[0].older, stale[0].generation), (1, 0));
        assert_eq!(committed(&tmp.0).len(), 2);
    }
}
