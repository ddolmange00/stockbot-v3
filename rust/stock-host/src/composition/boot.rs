use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use stock_data::calendar::{MarketCalendar, SessionHours, TradingDaySet, UsRuleCalendar};
use stock_domain::market::MarketId;
use stock_provider::orchestrator::{fault_profile::FaultProfile, registry::ProviderRegistry};
use stock_runtime::config::{RuntimeConfigSnapshot, digest};
use stock_strategy::registry::capability::{CapabilityId, CapabilityRegistry, builtin};

use super::{CompositionError, Result};

/// Revision covers the canonical kernels AND locked timezone/dependency data.
///
/// It is a revision of their **content**: the bytes are read from the working
/// tree the binary was built in, and a Windows checkout writes them with CRLF
/// (`core.autocrlf`) where another holds LF — 521799c5 built in a mixed tree
/// pinned `247755fe…` while an all-CRLF checkout of the same commit made
/// `b8b08b67…`, and the boot refused the deployed pin. Each part's line ends
/// are therefore read as LF ([`content_revision`]): the same commit makes the
/// same revision in any checkout. (This changed the value once; a deploy
/// writes `boot.json` with the release's own revision, so a new install pins
/// the new value.)
pub fn session_revision() -> String {
    content_revision(&[
        include_bytes!("../../../stock-data/src/calendar/mod.rs").as_slice(),
        include_bytes!("../../../stock-data/src/calendar/session.rs").as_slice(),
        include_bytes!("../../../stock-data/src/calendar/trading_days.rs").as_slice(),
        include_bytes!("../../../stock-data/src/calendar/us_rules.rs").as_slice(),
        include_bytes!("../../../Cargo.lock").as_slice(),
    ])
}

/// The digest of `parts` concatenated, each with every CRLF read as LF (byte
/// for byte; a lone CR is kept) — a revision that does not depend on the line
/// ends a checkout wrote.
pub fn content_revision(parts: &[&[u8]]) -> String {
    let mut bytes = Vec::with_capacity(parts.iter().map(|part| part.len()).sum());
    for part in parts {
        let mut index = 0;
        while index < part.len() {
            if part[index] == b'\r' && part.get(index + 1) == Some(&b'\n') {
                index += 1; // the LF is pushed next
                continue;
            }
            bytes.push(part[index]);
            index += 1;
        }
    }
    digest(&bytes)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KrCalendarInput {
    pub revision: String,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub open_days: BTreeSet<NaiveDate>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub session_hours: BTreeMap<NaiveDate, SessionHours>,
    /// Days of `session_hours` whose table is provisional — `[U]`, no
    /// exchange announcement yet, the pattern of cited days (the calendar
    /// export's `kr_provisional_days`). The runtime runs the hours as stated;
    /// the marker is for readers that show them (the desk session chip).
    /// Absent (every document before it) = none.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub provisional_days: BTreeSet<NaiveDate>,
}

/// The US session table an operator states, as the KR one is stated: the
/// open days of `start..=end` (both inclusive). Early closes are not stated —
/// they are the NYSE rule's (`us_early_close_days`) on the stated open days.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsCalendarInput {
    pub revision: String,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub open_days: BTreeSet<NaiveDate>,
}

/// The boot calendar. `us` absent (the key omitted, as every document before
/// it) is the NYSE rule calendar under `us_revision`; present, it is the
/// operator's table, which may only close days the rule opens — a stated
/// open day the rule calls a weekend or a holiday is refused — and must name
/// `us_revision` as its own revision.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalendarInput {
    pub kr: KrCalendarInput,
    pub us_revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub us: Option<UsCalendarInput>,
}

/// The US calendar a boot runs: the rule's, or the operator's table.
#[derive(Clone, Debug)]
enum UsCalendar {
    Rules(UsRuleCalendar),
    Table(TradingDaySet),
}

impl UsCalendar {
    fn from_input(revision: &str, table: Option<UsCalendarInput>) -> Result<UsCalendar> {
        let rules = UsRuleCalendar::nyse(revision)?;
        let Some(table) = table else {
            return Ok(UsCalendar::Rules(rules));
        };
        if table.revision != revision {
            return Err(CompositionError::Contract(
                "calendar.us.revision is not calendar.us_revision".into(),
            ));
        }
        let mut early = BTreeSet::new();
        for day in &table.open_days {
            if !rules.is_trading_day(*day)? {
                return Err(CompositionError::Contract(format!(
                    "calendar.us states {day} open; the NYSE rule has no session on it"
                )));
            }
            if rules.is_early_close_day(*day)? {
                early.insert(*day);
            }
        }
        Ok(UsCalendar::Table(TradingDaySet::new(
            MarketId::Us,
            table.open_days,
            early,
            BTreeSet::new(),
            (table.start, table.end),
            &table.revision,
        )?))
    }
}

/// One immutable boot artifact; its bytes are pinned by the process launcher.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BootDocument {
    pub runtime: RuntimeConfigSnapshot,
    pub provider_registry: serde_json::Value,
    pub fault_profile: serde_json::Value,
    pub calendar: CalendarInput,
}

pub struct BootInputs {
    pub(super) config: RuntimeConfigSnapshot,
    pub(super) registry: ProviderRegistry,
    pub(super) profile: FaultProfile,
    pub(super) capabilities: CapabilityRegistry,
    pub(super) kr: TradingDaySet,
    kr_provisional: BTreeSet<NaiveDate>,
    us: UsCalendar,
}

impl BootInputs {
    pub fn load(bytes: &[u8], expected_sha256: &str) -> Result<Self> {
        if digest(bytes) != expected_sha256 {
            return Err(CompositionError::Contract("boot digest mismatch".into()));
        }
        let doc: BootDocument = serde_json::from_slice(bytes)?;
        doc.runtime.validate()?;
        let registry =
            ProviderRegistry::from_json(&serde_json::to_string(&doc.provider_registry)?)?;
        let profile_bytes = serde_json::to_vec(&doc.fault_profile)?;
        let calendar_bytes = serde_json::to_vec(&doc.calendar)?;
        // Each pin named with both values (lead 46 2026-10-13: a tool built at
        // another commit than the deployed release met this as one opaque
        // line). The session revision is the build's own (calendar sources and
        // Cargo.lock compiled in), so a binary from another commit meets it.
        let built = session_revision();
        let pins = [
            (
                "provider registry hash",
                registry.config_hash()?,
                &doc.runtime.provider_registry_hash,
            ),
            (
                "fault profile hash",
                digest(&profile_bytes),
                &doc.runtime.fault_profile_hash,
            ),
            (
                "calendar hash",
                digest(&calendar_bytes),
                &doc.runtime.calendar_hash,
            ),
        ];
        for (name, actual, pinned) in pins {
            if &actual != pinned {
                return Err(CompositionError::Contract(format!(
                    "input pin mismatch: the boot document's {name} is {actual}, its pin {pinned}"
                )));
            }
        }
        if built != doc.runtime.session_revision {
            return Err(CompositionError::Contract(format!(
                "session revision pin mismatch: this binary's session_revision {built} (its build \
                 commit's calendar sources and Cargo.lock) is not the deployed pin {} - run a \
                 binary built from the deployed release commit",
                doc.runtime.session_revision
            )));
        }
        let profile = FaultProfile::from_json(&serde_json::to_string(&doc.fault_profile)?)?;
        let capabilities = builtin();
        for binding in &doc.runtime.bindings {
            registry.route(&binding.route)?;
            let id = CapabilityId(binding.capability.clone());
            if capabilities.get(&id).is_none() || CapabilityRegistry::is_platform_forbidden(&id) {
                return Err(CompositionError::Contract(format!(
                    "unknown strategy capability: {id}"
                )));
            }
        }
        if registry.routes().count() != doc.runtime.bindings.len()
            || registry.budgets().keys().ne(profile.providers())
        {
            return Err(CompositionError::Contract(
                "unbound route or fault profile provider".into(),
            ));
        }
        for provider in profile.providers() {
            if profile.row(provider)?.hysteresis_n() < 2 {
                return Err(CompositionError::Contract(
                    "runtime recovery requires at least two clean facts".into(),
                ));
            }
        }
        if doc.calendar.kr.revision.trim().is_empty() || doc.calendar.us_revision.trim().is_empty()
        {
            return Err(CompositionError::Contract(
                "missing calendar revision".into(),
            ));
        }
        let unstated: Vec<String> = doc
            .calendar
            .kr
            .provisional_days
            .iter()
            .filter(|day| !doc.calendar.kr.session_hours.contains_key(day))
            .map(ToString::to_string)
            .collect();
        if !unstated.is_empty() {
            return Err(CompositionError::Contract(format!(
                "calendar.kr.provisional_days {} have no dated session_hours",
                unstated.join(", ")
            )));
        }
        let kr_provisional = doc.calendar.kr.provisional_days;
        let kr = TradingDaySet::kr(
            doc.calendar.kr.open_days,
            (doc.calendar.kr.start, doc.calendar.kr.end),
            &doc.calendar.kr.revision,
        )?
        .with_session_hours(doc.calendar.kr.session_hours)?;
        let us = UsCalendar::from_input(&doc.calendar.us_revision, doc.calendar.us)?;
        Ok(Self {
            config: doc.runtime,
            registry,
            profile,
            capabilities,
            kr,
            kr_provisional,
            us,
        })
    }

    pub fn config(&self) -> &RuntimeConfigSnapshot {
        &self.config
    }

    /// The KR days whose dated hours are provisional (`[U]`, no exchange
    /// announcement yet) — [`KrCalendarInput::provisional_days`].
    pub fn kr_provisional_days(&self) -> &BTreeSet<NaiveDate> {
        &self.kr_provisional
    }

    pub(super) fn calendar(&self, market: MarketId) -> &dyn MarketCalendar {
        match market {
            MarketId::Kr => &self.kr,
            MarketId::Us => match &self.us {
                UsCalendar::Rules(rules) => rules,
                UsCalendar::Table(table) => table,
            },
        }
    }

    /// The same calendar, owned and shareable — for a bar store that must read
    /// its `D1`/`W1` lanes against the boot table and no other (the runner's,
    /// and the surface's read-only request-time scenario, which must count
    /// trading days on the table the runner counts them on).
    pub fn calendar_handle(&self, market: MarketId) -> Arc<dyn MarketCalendar + Send + Sync> {
        match market {
            MarketId::Kr => Arc::new(self.kr.clone()),
            MarketId::Us => match &self.us {
                UsCalendar::Rules(rules) => Arc::new(rules.clone()),
                UsCalendar::Table(table) => Arc::new(table.clone()),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{content_revision, digest};

    /// Golden: LF, CRLF and a mix of both are one content, one revision — the
    /// line ends a checkout wrote never move the boot pin; a lone CR and other
    /// bytes still do.
    #[test]
    fn a_revision_is_the_same_whatever_line_ends_the_checkout_wrote() {
        let lf: [&[u8]; 2] = [b"fn a() {}\nfn b() {}\n", b"[[package]]\nname = \"x\"\n"];
        let crlf: [&[u8]; 2] = [
            b"fn a() {}\r\nfn b() {}\r\n",
            b"[[package]]\r\nname = \"x\"\r\n",
        ];
        let mixed: [&[u8]; 2] = [
            b"fn a() {}\r\nfn b() {}\n",
            b"[[package]]\nname = \"x\"\r\n",
        ];
        let want = content_revision(&lf);
        assert_eq!(content_revision(&crlf), want);
        assert_eq!(content_revision(&mixed), want);
        // The LF content's own digest: normalizing LF bytes changes nothing.
        assert_eq!(
            want,
            digest(b"fn a() {}\nfn b() {}\n[[package]]\nname = \"x\"\n")
        );
        // A lone CR is content, not a line end.
        assert_ne!(
            content_revision(&[b"fn a() {}\rfn b() {}\n".as_slice()]),
            content_revision(&[b"fn a() {}\nfn b() {}\n".as_slice()])
        );
        assert_ne!(content_revision(&[b"fn a() {}\n".as_slice()]), want);
    }
}
