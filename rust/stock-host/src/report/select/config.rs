//! `config/ai_selection.v1.json` and its prompt files (`config/ai_selection/*.md`).
//!
//! The prompts are read whole and their revision is the sha256 of their texts (`ai-selection.<12
//! hex>`): an edited prompt is a new revision, so a stored review of an older prompt is never
//! reused for a new one.
//!
//! The desk's manual insight ([`INSIGHT_KIND`], `report::insight`) has its own prompt and its own
//! revision (`ai-insight.<12 hex>` of its prompt and answer schema): an edit of the insight prompt
//! does not invalidate the batch's stored reviews, nor a batch prompt edit the stored insights.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use stock_data::calendar::market_tz;
use stock_domain::market::MarketId;

/// The file below the repository root.
pub const CONFIG_FILE: &str = "config/ai_selection.v1.json";
/// Its schema.
pub const CONFIG_SCHEMA: &str = "ai_selection_config.v1";

/// One market's deadline: local time and zone.
#[derive(Clone, Debug, Deserialize)]
pub struct Deadline {
    /// `HH:MM`.
    pub local: String,
    /// IANA zone.
    pub zone: String,
}

/// The budget.
#[derive(Clone, Debug, Deserialize)]
pub struct Budget {
    /// The KST day's selection calls together, USD (KR and US).
    pub daily_usd: f64,
    /// The KST month's calls of every kind together (the report queue's ledger), USD.
    pub monthly_usd: f64,
    /// A named KST day's own day cap (`YYYY-MM-DD` → USD; 정민님 2026-11-01: 11-02 $20 for the first
    /// US backlog day) — the next day is back at `daily_usd` with no hand revert.
    #[serde(default)]
    pub daily_overrides: std::collections::BTreeMap<String, f64>,
}

impl Budget {
    /// The day cap of KST day `day` (`YYYY-MM-DD`): its override, else `daily_usd`.
    #[must_use]
    pub fn daily_cap(&self, day: &str) -> f64 {
        self.daily_overrides
            .get(day)
            .copied()
            .unwrap_or(self.daily_usd)
    }
}

/// The reuse rule.
#[derive(Clone, Debug, Deserialize)]
pub struct Reuse {
    /// Whether a material disclosure re-asks (정민님 2026-11-01: off unless turned on). No
    /// disclosure trigger reads it yet: on, the batch says `AI_REUSE_DISCLOSURE_RERUN_NOT_WIRED`
    /// and keeps the key rule.
    #[serde(default)]
    pub rerun_on_material_disclosure: bool,
}

#[derive(Clone, Debug, Deserialize)]
struct Wire {
    schema: String,
    model: String,
    effort: BTreeMap<String, String>,
    budget: Budget,
    prompts: BTreeMap<String, String>,
    deadline: BTreeMap<String, Deadline>,
    parallel_calls: usize,
    call_timeout_s: u64,
    reuse: Reuse,
    #[serde(default)]
    max_tokens: BTreeMap<String, u32>,
    #[serde(default = "default_bundles_at_once")]
    bundles_at_once: usize,
    #[serde(default = "default_pm_reserve_s")]
    pm_reserve_s: u64,
}

/// Facts built at once when the file does not say (OVERHAUL-1103 O-19: 3 before, when each US
/// name decoded the whole stage-1 snapshot for itself — 11-03 US 48 s a name, 3.6 reviews a
/// minute, 32 names past the deadline). Also held to the memory gate (`mod.rs` `BundleGate`).
pub const DEFAULT_BUNDLES_AT_ONCE: usize = 6;

/// The PM pass's own time before the deadline when the file does not say (O-19): from the
/// deadline less this no candidate's first call starts, and the PM pass starts with the verdicts
/// in by then. Its calls took 13–26 s (11-02 · 11-03, 53 finals the longest).
pub const DEFAULT_PM_RESERVE_S: u64 = 90;

const fn default_bundles_at_once() -> usize {
    DEFAULT_BUNDLES_AT_ONCE
}

const fn default_pm_reserve_s() -> u64 {
    DEFAULT_PM_RESERVE_S
}

/// The configuration with its prompts read.
#[derive(Clone, Debug)]
pub struct SelectConfig {
    /// The model of every selection call.
    pub model: String,
    /// `output_config.effort` per kind (`market_read` · `candidate_review` · `pm_pass`).
    pub effort: BTreeMap<String, String>,
    /// Output tokens at most per kind (thinking included).
    pub max_tokens: BTreeMap<String, u32>,
    /// The budget.
    pub budget: Budget,
    /// The system text per kind.
    pub prompts: BTreeMap<String, String>,
    /// Per market (`KR` · `US`).
    pub deadline: BTreeMap<String, Deadline>,
    /// Calls in flight at most.
    pub parallel_calls: usize,
    /// One call's limit.
    pub call_timeout_s: u64,
    /// Candidate facts built at once ([`DEFAULT_BUNDLES_AT_ONCE`]).
    pub bundles_at_once: usize,
    /// The PM pass's reserve before the deadline, seconds ([`DEFAULT_PM_RESERVE_S`]).
    pub pm_reserve_s: u64,
    /// The reuse rule.
    pub reuse: Reuse,
    /// `ai-selection.<12 hex>` of the prompt texts.
    pub prompt_revision: String,
    /// `ai-insight.<12 hex>` of the insight prompt and its answer schema.
    pub insight_revision: String,
}

/// The kinds a batch asks.
pub const KINDS: [&str; 3] = ["market_read", "candidate_review", "pm_pass"];

/// The desk's manual insight (`prompts.insight`, `effort.insight`, `max_tokens.insight`).
pub const INSIGHT_KIND: &str = "insight";

/// Output bound of a kind the file does not set.
pub const DEFAULT_MAX_TOKENS: u32 = 16_000;

impl SelectConfig {
    /// Reads the file and its prompts below `root`.
    ///
    /// # Errors
    ///
    /// The file or a prompt missing or malformed, a kind without a prompt or an effort.
    pub fn load(root: &Path) -> Result<SelectConfig, String> {
        let path = root.join(CONFIG_FILE);
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("{}: 읽지 못함 — {e}", path.display()))?;
        Self::parse(&text, |file| {
            std::fs::read_to_string(root.join(file)).map_err(|e| format!("{file}: 읽지 못함 — {e}"))
        })
    }

    /// [`SelectConfig::load`] over `text`, prompts read by `read`.
    ///
    /// # Errors
    ///
    /// As [`SelectConfig::load`].
    pub fn parse(
        text: &str,
        read: impl Fn(&str) -> Result<String, String>,
    ) -> Result<SelectConfig, String> {
        let wire: Wire =
            serde_json::from_str(text).map_err(|e| format!("{CONFIG_FILE}: 형식 오류 — {e}"))?;
        if wire.schema != CONFIG_SCHEMA {
            return Err(format!("schema {:?} ≠ {CONFIG_SCHEMA}", wire.schema));
        }
        if wire.parallel_calls == 0 || wire.call_timeout_s == 0 || wire.bundles_at_once == 0 {
            return Err("parallel_calls · call_timeout_s · bundles_at_once 는 1 이상".to_owned());
        }
        let caps_ok = |cap: f64| cap > 0.0 && wire.budget.monthly_usd >= cap;
        if !(caps_ok(wire.budget.daily_usd)
            && wire
                .budget
                .daily_overrides
                .values()
                .all(|cap| caps_ok(*cap)))
        {
            return Err(
                "budget: daily_usd and each daily_overrides > 0, monthly_usd ≥ each".to_owned(),
            );
        }
        let mut prompts = BTreeMap::new();
        let mut hasher = Sha256::new();
        for kind in KINDS {
            let file = wire
                .prompts
                .get(kind)
                .ok_or_else(|| format!("prompts.{kind} 없음"))?;
            if !wire.effort.contains_key(kind) {
                return Err(format!("effort.{kind} 없음"));
            }
            let body = read(file)?;
            if body.trim().is_empty() {
                return Err(format!("{file}: 비어 있음"));
            }
            hasher.update(kind.as_bytes());
            hasher.update([0]);
            hasher.update(body.as_bytes());
            hasher.update([0]);
            prompts.insert(kind.to_owned(), body);
        }
        let insight_file = wire
            .prompts
            .get(INSIGHT_KIND)
            .ok_or_else(|| format!("prompts.{INSIGHT_KIND} 없음"))?;
        if !wire.effort.contains_key(INSIGHT_KIND) {
            return Err(format!("effort.{INSIGHT_KIND} 없음"));
        }
        let insight = read(insight_file)?;
        if insight.trim().is_empty() {
            return Err(format!("{insight_file}: 비어 있음"));
        }
        let mut insight_hasher = Sha256::new();
        insight_hasher.update(super::answer::INSIGHT_SCHEMA.as_bytes());
        insight_hasher.update([0]);
        insight_hasher.update(insight.as_bytes());
        let insight_revision = format!(
            "ai-insight.{}",
            &hex::encode(insight_hasher.finalize())[..12]
        );
        prompts.insert(INSIGHT_KIND.to_owned(), insight);
        for market in [MarketId::Kr, MarketId::Us] {
            let deadline = wire
                .deadline
                .get(market.code())
                .ok_or_else(|| format!("deadline.{} 없음", market.code()))?;
            parse_hhmm(&deadline.local)?;
            // The exchange's own zone (`stock_data::calendar::market_tz`), the one place it is named.
            if deadline.zone != market_tz(market).to_string() {
                return Err(format!(
                    "deadline.{}.zone {:?} 는 거래소 시간대 {} 가 아님",
                    market.code(),
                    deadline.zone,
                    market_tz(market)
                ));
            }
        }
        let digest = hex::encode(hasher.finalize());
        Ok(SelectConfig {
            model: wire.model,
            effort: wire.effort,
            max_tokens: wire.max_tokens,
            budget: wire.budget,
            prompts,
            deadline: wire.deadline,
            parallel_calls: wire.parallel_calls,
            call_timeout_s: wire.call_timeout_s,
            bundles_at_once: wire.bundles_at_once,
            pm_reserve_s: wire.pm_reserve_s,
            reuse: wire.reuse,
            prompt_revision: format!("ai-selection.{}", &digest[..12]),
            insight_revision,
        })
    }

    /// The output bound of `kind`.
    #[must_use]
    pub fn max_tokens_of(&self, kind: &str) -> u32 {
        self.max_tokens
            .get(kind)
            .copied()
            .unwrap_or(DEFAULT_MAX_TOKENS)
    }

    /// The effort of `kind` (`high` when the file does not say).
    #[must_use]
    pub fn effort_of(&self, kind: &str) -> &str {
        self.effort.get(kind).map_or("high", String::as_str)
    }

    /// The deadline of `market`'s `session` (UTC µs).
    ///
    /// # Errors
    ///
    /// The market has no deadline, or the local time does not exist that day.
    pub fn deadline_us(&self, market: MarketId, session: chrono::NaiveDate) -> Result<i64, String> {
        use chrono::TimeZone;
        let deadline = self
            .deadline
            .get(market.code())
            .ok_or_else(|| format!("deadline.{} 없음", market.code()))?;
        let (hour, minute) = parse_hhmm(&deadline.local)?;
        let zone = market_tz(market);
        let local = session
            .and_hms_opt(hour, minute, 0)
            .ok_or_else(|| format!("deadline {hour}:{minute}"))?;
        let at = zone.from_local_datetime(&local).earliest().ok_or_else(|| {
            format!(
                "{session} {hour:02}:{minute:02} {} 가 없는 시각",
                deadline.zone
            )
        })?;
        Ok(at.timestamp_micros())
    }
}

fn parse_hhmm(text: &str) -> Result<(u32, u32), String> {
    let (hour, minute) = text
        .split_once(':')
        .ok_or_else(|| format!("시각 {text:?} 은 HH:MM"))?;
    let hour: u32 = hour.parse().map_err(|_| format!("시각 {text:?}"))?;
    let minute: u32 = minute.parse().map_err(|_| format!("시각 {text:?}"))?;
    if hour > 23 || minute > 59 {
        return Err(format!("시각 {text:?}"));
    }
    Ok((hour, minute))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(file: &str) -> Result<String, String> {
        Ok(format!("prompt of {file}"))
    }

    #[test]
    fn the_repository_file_loads() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let config = SelectConfig::load(&root).expect("config/ai_selection.v1.json");
        // 정민님 2026-11-03 06:0x: Sonnet high (same verdicts as Opus medium at about half the cost).
        assert_eq!(config.model, "claude-sonnet-5-5");
        // 정민님 2026-11-01: $10 a day, the first US backlog day (11-02) $20 — within the month's;
        // 11-03 $22 (the day every candidate of both markets is reviewed again under the new
        // model and prompt: KR measured $7.10 at 08:14, the US about $14).
        assert!((config.budget.daily_usd - 10.0).abs() < 1e-9);
        assert!((config.budget.daily_cap("2026-11-02") - 20.0).abs() < 1e-9);
        assert!((config.budget.daily_cap("2026-11-03") - 22.0).abs() < 1e-9);
        assert!((config.budget.daily_cap("2026-11-04") - 10.0).abs() < 1e-9);
        assert!((config.budget.monthly_usd - 200.0).abs() < 1e-9);
        assert!(config.prompt_revision.starts_with("ai-selection."));
        assert!(!config.reuse.rerun_on_material_disclosure);
        for kind in KINDS {
            assert!(config.prompts[kind].len() > 200, "{kind}");
        }
        assert!(config.prompts[INSIGHT_KIND].contains("ai_insight.v1"));
        assert!(config.insight_revision.starts_with("ai-insight."));
        assert_eq!(config.effort_of(INSIGHT_KIND), "high");
        // 정민님 2026-11-03 06:0x: the selection's three kinds on high (Sonnet), the insight high.
        for kind in KINDS {
            assert_eq!(config.effort_of(kind), "high", "{kind}");
        }
        assert_eq!(config.max_tokens_of(INSIGHT_KIND), 16_000);
        // OVERHAUL-1103 O-19: six facts at once (each under the memory gate), the PM pass's own
        // 90 s before the deadline.
        assert_eq!(config.bundles_at_once, 6);
        assert_eq!(config.pm_reserve_s, 90);
    }

    /// O-19: a file without the scheduling keys (the installed binary's, or an older file) reads
    /// the defaults; no facts at once is refused.
    #[test]
    fn the_scheduling_keys_default_when_absent() {
        let text = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/ai_selection.v1.json"),
        )
        .expect("file");
        let mut wire: serde_json::Value = serde_json::from_str(&text).expect("json");
        let object = wire.as_object_mut().expect("object");
        object.remove("bundles_at_once");
        object.remove("pm_reserve_s");
        let config = SelectConfig::parse(&wire.to_string(), read).expect("defaults");
        assert_eq!(config.bundles_at_once, DEFAULT_BUNDLES_AT_ONCE);
        assert_eq!(config.pm_reserve_s, DEFAULT_PM_RESERVE_S);
        wire["bundles_at_once"] = serde_json::json!(0);
        assert!(SelectConfig::parse(&wire.to_string(), read).is_err());
    }

    #[test]
    fn a_changed_prompt_is_a_new_revision_and_the_deadline_is_local() {
        let text = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/ai_selection.v1.json"),
        )
        .expect("file");
        let a = SelectConfig::parse(&text, read).expect("a");
        let b = SelectConfig::parse(&text, |f| read(f).map(|p| format!("{p}!"))).expect("b");
        assert_ne!(a.prompt_revision, b.prompt_revision);
        assert_ne!(a.insight_revision, b.insight_revision);
        // An edit of the insight prompt alone keeps the batch's revision (its stored reviews).
        let c = SelectConfig::parse(&text, |f| {
            read(f).map(|p| {
                if f.ends_with("insight.md") {
                    format!("{p}?")
                } else {
                    p
                }
            })
        })
        .expect("c");
        assert_eq!(a.prompt_revision, c.prompt_revision);
        assert_ne!(a.insight_revision, c.insight_revision);
        let session = chrono::NaiveDate::from_ymd_opt(2026, 11, 2).expect("date");
        // 08:44 KST = 23:44 UTC the day before (OVERHAUL-1103 O-6: after the 08:15 D1 and the
        // main scan, before the 08:45 order batch).
        let kr = a.deadline_us(MarketId::Kr, session).expect("kr");
        assert_eq!(
            chrono::DateTime::from_timestamp_micros(kr)
                .expect("t")
                .to_rfc3339(),
            "2026-11-01T23:44:00+00:00"
        );
        // 08:20 ET on 2026-11-02 (EST, after the DST end of 11-01) = 13:20 UTC — the last call
        // ends by then and the runner reads the file before its US batch at 08:25 ET.
        let us = a.deadline_us(MarketId::Us, session).expect("us");
        assert_eq!(
            chrono::DateTime::from_timestamp_micros(us)
                .expect("t")
                .to_rfc3339(),
            "2026-11-02T13:20:00+00:00"
        );
        assert!(SelectConfig::parse(&text.replace("ai_selection_config.v1", "x"), read).is_err());
    }
}
