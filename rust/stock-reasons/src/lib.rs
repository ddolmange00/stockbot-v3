//! `stock-reasons` — one reason-code registry for the whole system.
//!
//! # The question this crate owns
//!
//! **What does a reason code mean, who owns it, and how bad is it?** Before this crate the
//! answer lived in about 3,500 scattered strings (const definitions, enum renames, literals,
//! a desk glossary with 2,000 keys) — the same meaning spelled seven ways, the same spelling
//! meaning different things in thirteen places. Here every code is one row of
//! `registry/<owner>.toml`:
//!
//! ```text
//!   registry/*.toml ──build.rs──▶ Owner · Reason(u16) · <owner>::CODE · closed enums
//!          │                             │
//!          │                             └─▶ registry_document() ──▶ ui/desk/src/lib/generated/reasons.v1.json
//!          └─ checks (fail the build): (owner, code) unique · Korean present · kind/severity/measure
//!             vocabulary · family/input known · placeholders = args · same_as/distinct for shared strings
//! ```
//!
//! Identity is **(owner, code)** and today's spellings are registered as they are (tapes and
//! measurements keep reading them); synonyms are grouped by [`Entry::family`], never renamed.
//! A spelling that does change keeps the old one as an alias (read-only). Design:
//! `docs/research/2026-10-14-reason-code-registry.md` (84, agreed with de and 8f).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

use serde::Serialize;

/// What a reason code is — where the desk draws it (registry design §2-3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The reason of an action a table row chose.
    Decision,
    /// A condition not met yet — the normal waiting state.
    Wait,
    /// A gate, safety or capital refusal.
    Refuse,
    /// Judging stopped because an input was unknown (`UNJUDGED`).
    Unjudged,
    /// An input's state (missing, stale, unreadable, …).
    DataGap,
    /// A contract violation, a mismatch, an error.
    Fault,
    /// Recorded only (no action).
    Record,
}

impl Kind {
    /// The registry word.
    pub const fn id(self) -> &'static str {
        match self {
            Kind::Decision => "decision",
            Kind::Wait => "wait",
            Kind::Refuse => "refuse",
            Kind::Unjudged => "unjudged",
            Kind::DataGap => "data_gap",
            Kind::Fault => "fault",
            Kind::Record => "record",
        }
    }
}

/// How much attention a reason asks for — how the desk draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// Dim text.
    Info,
    /// Plain text.
    Notice,
    /// The warn mark and its cause.
    Warn,
    /// The critical mark, an icon and words; a caution-band candidate.
    Critical,
}

impl Severity {
    /// The registry word.
    pub const fn id(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Notice => "notice",
            Severity::Warn => "warn",
            Severity::Critical => "critical",
        }
    }
}

/// The measurement bundles a reason is counted in (measurement code reads this, it keeps no list of its own).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Measure {
    /// No-trade attribution (`NoTradeReason` order contract).
    NoTrade,
    /// The entry funnel.
    EntryFunnel,
    /// Exit attribution.
    ExitAttribution,
    /// Position-management events.
    PmEvents,
    /// Data health.
    DataHealth,
    /// Operations alerts.
    OpsAlert,
}

impl Measure {
    /// The registry word.
    pub const fn id(self) -> &'static str {
        match self {
            Measure::NoTrade => "no_trade",
            Measure::EntryFunnel => "entry_funnel",
            Measure::ExitAttribution => "exit_attribution",
            Measure::PmEvents => "pm_events",
            Measure::DataHealth => "data_health",
            Measure::OpsAlert => "ops_alert",
        }
    }
}

/// The state of an input (family `input_state`, registry design §2-6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputState {
    /// The producer ran; the row or value is absent.
    Missing,
    /// The producer has not run, or does not make this input.
    NotProduced,
    /// Reading or parsing failed.
    Unreadable,
    /// Present but older than its reference time.
    Stale,
    /// Only part of it.
    Partial,
    /// Sources disagree.
    Conflict,
    /// The market or instrument has no such source (institutional or source limit).
    Unsupported,
}

impl InputState {
    /// The registry word.
    pub const fn id(self) -> &'static str {
        match self {
            InputState::Missing => "MISSING",
            InputState::NotProduced => "NOT_PRODUCED",
            InputState::Unreadable => "UNREADABLE",
            InputState::Stale => "STALE",
            InputState::Partial => "PARTIAL",
            InputState::Conflict => "CONFLICT",
            InputState::Unsupported => "UNSUPPORTED",
        }
    }
}

/// A retired code — read in old records only, never emitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetiredRow {
    /// Since when (date).
    pub since: &'static str,
    /// The code that replaces it (`owner:CODE`), if any.
    pub by: Option<&'static str>,
    /// Why (whose decision).
    pub why: &'static str,
}

/// A family — one concept with several spellings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FamilyRow {
    /// Family id.
    pub id: &'static str,
    /// Korean name.
    pub ko: &'static str,
    /// What the spellings share.
    pub detail: Option<&'static str>,
}

/// An input name (also the source-name dictionary).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputRow {
    /// Input id.
    pub id: &'static str,
    /// Korean name.
    pub ko: &'static str,
    /// Source ids that feed it (read models' `source` values).
    pub source: &'static [&'static str],
}

/// A source id and its screen name (G8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceRow {
    /// Source id (a read model's `source` value).
    pub id: &'static str,
    /// Screen name.
    pub ko: &'static str,
}

/// One registry row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Owning machine or stage.
    pub owner: Owner,
    /// The code as it is written.
    pub code: &'static str,
    /// One-line Korean (with `{arg}` places).
    pub ko: &'static str,
    /// The tooltip sentence.
    pub detail: Option<&'static str>,
    /// What it is.
    pub kind: Kind,
    /// How much attention it asks for.
    pub severity: Severity,
    /// The family grouping its other spellings.
    pub family: Option<&'static str>,
    /// For family `input_state`: the state.
    pub input_state: Option<InputState>,
    /// For family `input_state`: the fixed input (else an `input` argument).
    pub input: Option<&'static str>,
    /// Measurement bundles.
    pub measure: &'static [Measure],
    /// The predicate, feature or input names that produce it.
    pub evidence: &'static [&'static str],
    /// Argument names and types (`u64` … `row`, `[t]` lists, `?` optional).
    pub args: &'static [(&'static str, &'static str)],
    /// Old spellings read as this code.
    pub aliases: &'static [&'static str],
    /// The same meaning under another owner (`owner:CODE`).
    pub same_as: Option<&'static str>,
    /// Why the same string means something else under another owner.
    pub distinct: Option<&'static str>,
    /// One market only (empty = both).
    pub markets: &'static [&'static str],
    /// Why one market only.
    pub market_note: Option<&'static str>,
    /// Retired (read only).
    pub retired: Option<RetiredRow>,
    /// Today's spelling, exempt from the new-name rule.
    pub legacy: bool,
}

include!(concat!(env!("OUT_DIR"), "/generated.rs"));

/// A reason code — an index into the one generated table (`Copy`, two bytes). Build it from an
/// owner module's constant (`stock_reasons::zone::PM_ZONE_BREAKOUT`), a closed enum, or
/// [`Reason::parse`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Reason(u16);

impl Reason {
    /// Its registry row.
    pub fn entry(self) -> &'static Entry {
        &ENTRIES[usize::from(self.0)]
    }

    /// Owner.
    pub fn owner(self) -> Owner {
        self.entry().owner
    }

    /// The code as written.
    pub fn code(self) -> &'static str {
        self.entry().code
    }

    /// One-line Korean.
    pub fn ko(self) -> &'static str {
        self.entry().ko
    }

    /// Kind.
    pub fn kind(self) -> Kind {
        self.entry().kind
    }

    /// Severity.
    pub fn severity(self) -> Severity {
        self.entry().severity
    }

    /// Family.
    pub fn family(self) -> Option<&'static str> {
        self.entry().family
    }

    /// Measurement bundles.
    pub fn measure(self) -> &'static [Measure] {
        self.entry().measure
    }

    /// The reason `owner` writes as `code` (a code or an alias); `None` = not registered —
    /// a table that names it is refused at load.
    pub fn parse(owner: Owner, code: &str) -> Option<Reason> {
        owner_from_code(owner, code)
    }

    /// Every reason, in registry order.
    pub fn all() -> impl Iterator<Item = Reason> {
        (0..ENTRIES.len()).map(|i| Reason(u16::try_from(i).unwrap_or(u16::MAX)))
    }
}

/// A reason with its arguments — on the wire `{"owner","code","args"}` where a field mixes owners.
#[derive(Clone, Debug, PartialEq)]
pub struct ReasonRef {
    /// The reason.
    pub reason: Reason,
    /// Its arguments by name (types per [`Entry::args`]).
    pub args: serde_json::Map<String, serde_json::Value>,
}

impl Serialize for ReasonRef {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("ReasonRef", 3)?;
        s.serialize_field("owner", self.reason.owner().id())?;
        s.serialize_field("code", self.reason.code())?;
        s.serialize_field("args", &self.args)?;
        s.end()
    }
}

/// The text form of a reason in a string-only field (the feature layer's causes, 8f
/// 2026-10-14): `CODE`, or `CODE{name=value,…}` with the arguments in the row's `args` order
/// (any other name after, in map order). A number is written as its digits, text as is; a value
/// holds none of `{` `}` `,` `=` ([`ReasonRef::parse_text`] reads it back).
impl std::fmt::Display for ReasonRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.reason.code())?;
        if self.args.is_empty() {
            return Ok(());
        }
        let declared = self.reason.entry().args;
        let names = declared
            .iter()
            .map(|(name, _)| *name)
            .filter(|name| self.args.contains_key(*name))
            .chain(
                self.args
                    .keys()
                    .map(String::as_str)
                    .filter(|key| !declared.iter().any(|(name, _)| name == key)),
            );
        f.write_str("{")?;
        for (i, name) in names.enumerate() {
            if i > 0 {
                f.write_str(",")?;
            }
            match &self.args[name] {
                serde_json::Value::String(text) => write!(f, "{name}={text}")?,
                other => write!(f, "{name}={other}")?,
            }
        }
        f.write_str("}")
    }
}

impl ReasonRef {
    /// Reads the text form (`CODE` or `CODE{name=value,…}`, [`ReasonRef`]'s `Display`) of
    /// `owner`. Every name must be one of the row's arguments, once, and every required argument
    /// present; a `u64` / `i64` argument is read as an integer, a `ts` as integer nanoseconds when
    /// it is digits (else RFC 3339 text), any other as text. `None` = not registered, or not this
    /// form.
    pub fn parse_text(owner: Owner, text: &str) -> Option<ReasonRef> {
        let (code, body) = match text.split_once('{') {
            None => (text, None),
            Some((code, rest)) => (code, Some(rest.strip_suffix('}')?)),
        };
        let reason = Reason::parse(owner, code)?;
        let declared = reason.entry().args;
        let mut args = serde_json::Map::new();
        for pair in body
            .unwrap_or("")
            .split(',')
            .filter(|pair| !pair.is_empty())
        {
            let (name, value) = pair.split_once('=')?;
            let ty = declared.iter().find(|(n, _)| *n == name)?.1;
            if value.contains(['{', '}', '=']) || args.contains_key(name) {
                return None;
            }
            let value = match ty.trim_end_matches('?') {
                "u64" => serde_json::Value::from(value.parse::<u64>().ok()?),
                "i64" => serde_json::Value::from(value.parse::<i64>().ok()?),
                "ts" => value
                    .parse::<i64>()
                    .map_or_else(|_| serde_json::Value::from(value), serde_json::Value::from),
                _ => serde_json::Value::from(value),
            };
            args.insert(name.to_owned(), value);
        }
        if declared
            .iter()
            .any(|(name, ty)| !ty.ends_with('?') && !args.contains_key(*name))
        {
            return None;
        }
        Some(ReasonRef { reason, args })
    }
}

/// Reads a string-only field: `CODE` or `CODE:tail` (the old composed form, also `CODE: tail`)
/// of `owner` — the reason and the tail. `None` = not registered.
pub fn parse_legacy(owner: Owner, text: &str) -> Option<(Reason, Option<&str>)> {
    match text.split_once(':') {
        Some((head, tail)) => Reason::parse(owner, head).map(|r| (r, Some(tail.trim_start()))),
        None => Reason::parse(owner, text).map(|r| (r, None)),
    }
}

/// Whether `code` is registered for `owner` (an owner id): under that owner (a code or an
/// old spelling), or as the same meaning (`same_as`, either direction) under another owner.
/// This is the judgment layer's code catalogue — a table naming a code this refuses is
/// refused at load (`stock_judge::CodeCatalogue::knows`; the trait lives in stock-judge, which
/// depends on this crate, so `impl CodeCatalogue for stock_reasons::Registry` sits there).
pub fn knows(owner: &str, code: &str) -> bool {
    let Some(o) = Owner::from_id(owner) else {
        return false;
    };
    if Reason::parse(o, code).is_some() {
        return true;
    }
    // `same_as` is `owner:CODE`; the build checks the target exists.
    let link = |e: &Entry| e.same_as.and_then(|s| s.split_once(':'));
    ENTRIES
        .iter()
        .filter(|other| other.owner != o && (other.code == code || other.aliases.contains(&code)))
        .any(|other| {
            // The other owner's row says it means one of ours …
            link(other).is_some_and(|(lo, _)| lo == owner)
                // … or one of ours says it means that row.
                || ENTRIES.iter().any(|mine| mine.owner == o && link(mine).is_some_and(|(lo, lc)| lo == other.owner.id() && lc == other.code))
        })
}

/// The registry as a value — for interfaces that take a catalogue object
/// (`stock_judge::CodeCatalogue`). Every method reads the one generated table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Registry;

impl Registry {
    /// [`knows`].
    pub fn knows(&self, owner: &str, code: &str) -> bool {
        knows(owner, code)
    }

    /// The reason `owner` (an owner id) writes as `code`; `None` = unknown owner or code.
    pub fn lookup(&self, owner: &str, code: &str) -> Option<Reason> {
        Owner::from_id(owner).and_then(|o| Reason::parse(o, code))
    }
}

/// Strings the inventory holds that are not reasons (states, tags, modes) — `(string, why)`,
/// `registry/_out_of_scope.toml` (design §6: every inventory string is a code, an alias or here).
pub fn out_of_scope() -> &'static [(&'static str, &'static str)] {
    &OUT_OF_SCOPE
}

/// The owner that resolves an owner-less code string in a read-model field
/// (`registry/_fields.toml`, design §2-9) — `None` for a field not listed.
pub fn field_owner(path: &str) -> Option<Owner> {
    FIELDS.iter().find(|(p, _)| *p == path).map(|(_, o)| *o)
}

/// The screen name of a source id (`None` for an id the registry does not name).
pub fn source_name(id: &str) -> Option<&'static str> {
    SOURCES.iter().find(|s| s.id == id).map(|s| s.ko)
}

/// Schema of [`registry_document`].
pub const DOCUMENT_SCHEMA: &str = "reasons.v1";

/// The desk dictionary — every owner, family, input and reason, in registry order.
#[derive(Clone, Debug, Serialize)]
pub struct RegistryDocument {
    /// [`DOCUMENT_SCHEMA`].
    pub schema: &'static str,
    /// Owners.
    pub owners: Vec<OwnerDoc>,
    /// Families.
    pub families: Vec<FamilyDoc>,
    /// Inputs.
    pub inputs: Vec<InputDoc>,
    /// Source ids and their screen names.
    pub sources: Vec<SourceDoc>,
    /// Read-model fields and the owner that resolves their code strings.
    pub fields: Vec<FieldDoc>,
    /// Reasons.
    pub reasons: Vec<ReasonDoc>,
}

/// One read-model field in the document.
#[derive(Clone, Debug, Serialize)]
pub struct FieldDoc {
    /// `<schema>/<path>`.
    pub path: &'static str,
    /// Owner id.
    pub owner: &'static str,
}

/// One owner in the document.
#[derive(Clone, Debug, Serialize)]
pub struct OwnerDoc {
    /// Id.
    pub id: &'static str,
    /// Korean name.
    pub ko: &'static str,
}

/// One family in the document.
#[derive(Clone, Debug, Serialize)]
pub struct FamilyDoc {
    /// Id.
    pub id: &'static str,
    /// Korean name.
    pub ko: &'static str,
    /// What the spellings share.
    pub detail: Option<&'static str>,
}

/// One source in the document.
#[derive(Clone, Debug, Serialize)]
pub struct SourceDoc {
    /// Id.
    pub id: &'static str,
    /// Screen name.
    pub ko: &'static str,
}

/// One input in the document.
#[derive(Clone, Debug, Serialize)]
pub struct InputDoc {
    /// Id.
    pub id: &'static str,
    /// Korean name.
    pub ko: &'static str,
    /// Source ids.
    pub source: Vec<&'static str>,
}

/// One argument of a reason.
#[derive(Clone, Debug, Serialize)]
pub struct ArgDoc {
    /// Name.
    pub name: &'static str,
    /// Type word.
    #[serde(rename = "type")]
    pub ty: &'static str,
}

/// A retired code in the document.
#[derive(Clone, Debug, Serialize)]
pub struct RetiredDoc {
    /// Since.
    pub since: &'static str,
    /// Replaced by.
    pub by: Option<&'static str>,
    /// Why.
    pub why: &'static str,
}

/// One reason in the document.
#[derive(Clone, Debug, Serialize)]
pub struct ReasonDoc {
    /// Owner id.
    pub owner: &'static str,
    /// Code.
    pub code: &'static str,
    /// Korean.
    pub ko: &'static str,
    /// Tooltip.
    pub detail: Option<&'static str>,
    /// Kind word.
    pub kind: &'static str,
    /// Severity word.
    pub severity: &'static str,
    /// Family id.
    pub family: Option<&'static str>,
    /// Input state word.
    pub input_state: Option<&'static str>,
    /// Fixed input id.
    pub input: Option<&'static str>,
    /// Measure words.
    pub measure: Vec<&'static str>,
    /// Evidence names.
    pub evidence: Vec<&'static str>,
    /// Arguments.
    pub args: Vec<ArgDoc>,
    /// Old spellings.
    pub aliases: Vec<&'static str>,
    /// Same meaning elsewhere.
    pub same_as: Option<&'static str>,
    /// Different meaning elsewhere — why.
    pub distinct: Option<&'static str>,
    /// One market only.
    pub markets: Vec<&'static str>,
    /// Why one market.
    pub market_note: Option<&'static str>,
    /// Retired.
    pub retired: Option<RetiredDoc>,
    /// Today's spelling.
    pub legacy: bool,
}

/// The desk dictionary (`ui/desk/src/lib/generated/reasons.v1.json` — a test keeps the
/// committed file equal to this; `STOCK_REASONS_UPDATE=1` rewrites it).
pub fn registry_document() -> RegistryDocument {
    RegistryDocument {
        schema: DOCUMENT_SCHEMA,
        owners: Owner::ALL
            .iter()
            .map(|o| OwnerDoc {
                id: o.id(),
                ko: o.ko(),
            })
            .collect(),
        families: FAMILIES
            .iter()
            .map(|f| FamilyDoc {
                id: f.id,
                ko: f.ko,
                detail: f.detail,
            })
            .collect(),
        inputs: INPUTS
            .iter()
            .map(|i| InputDoc {
                id: i.id,
                ko: i.ko,
                source: i.source.to_vec(),
            })
            .collect(),
        sources: SOURCES
            .iter()
            .map(|s| SourceDoc { id: s.id, ko: s.ko })
            .collect(),
        fields: FIELDS
            .iter()
            .map(|(path, owner)| FieldDoc {
                path,
                owner: owner.id(),
            })
            .collect(),
        reasons: ENTRIES
            .iter()
            .map(|e| ReasonDoc {
                owner: e.owner.id(),
                code: e.code,
                ko: e.ko,
                detail: e.detail,
                kind: e.kind.id(),
                severity: e.severity.id(),
                family: e.family,
                input_state: e.input_state.map(InputState::id),
                input: e.input,
                measure: e.measure.iter().map(|m| m.id()).collect(),
                evidence: e.evidence.to_vec(),
                args: e
                    .args
                    .iter()
                    .map(|(name, ty)| ArgDoc { name, ty })
                    .collect(),
                aliases: e.aliases.to_vec(),
                same_as: e.same_as,
                distinct: e.distinct,
                markets: e.markets.to_vec(),
                market_note: e.market_note,
                retired: e.retired.map(|r| RetiredDoc {
                    since: r.since,
                    by: r.by,
                    why: r.why,
                }),
                legacy: e.legacy,
            })
            .collect(),
    }
}
