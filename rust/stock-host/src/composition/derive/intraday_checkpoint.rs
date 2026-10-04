//! Session accumulation and publication projection for the derivation owner.
//! Daily caches/publications and ACC owners are separate recovery components;
//! this API alone does not restore the whole derivation or the Runner.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use stock_data::calendar::SessionHours;
use stock_data::intraday::SessionAccumulatorCheckpoint;

use super::*;

/// Schema of [`IntradayDerivationCheckpoint`]; v3 carries each instrument's
/// session inputs (the regular-session RVOL baseline and X-1 floor, 2026-10-05)
/// where v2 carried the KR session floors — a v2 checkpoint is not restored.
const SCHEMA: &str = "intraday_derivation.v3";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntradayDerivationCheckpoint {
    schema: String,
    configuration_hash: String,
    captured_at_ns: i64,
    tape_from_ns: i64,
    instruments: Vec<InstrumentCheckpoint>,
    boundaries: Vec<BoundaryCheckpoint>,
    /// What each instrument's session was measured against
    /// (`Derivation::set_session_inputs`), by instrument and session.
    inputs: Vec<InputsCheckpoint>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InputsCheckpoint {
    instrument: String,
    session: chrono::NaiveDate,
    /// The RVOL baseline; `None` = not ready.
    baseline: Option<Fixed>,
    /// The X-1 floor at the market money scale and its basis code; `None` =
    /// not ready.
    floor: Option<(i64, String)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InstrumentCheckpoint {
    instrument: String,
    market: MarketId,
    track: Option<TrackCheckpoint>,
    last_print: Option<(i64, u32)>,
    published: Option<NormalizedFact>,
    published_hours: Option<SessionHours>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TrackCheckpoint {
    base: SessionAccumulatorCheckpoint,
    base_worst: Quality,
    base_available: Option<i64>,
    tail: Option<HeldBar>,
    tail_hours: Option<SessionHours>,
    hole: Option<i64>,
    hole_hours: Option<SessionHours>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BoundaryCheckpoint {
    market: MarketId,
    boundary_ns: i64,
    hours: SessionHours,
}

impl IntradayDerivationCheckpoint {
    /// Original capture boundary, not a new feed receipt.
    pub const fn captured_at_ns(&self) -> i64 {
        self.captured_at_ns
    }

    /// Original tape coverage start required when constructing a recovery owner.
    pub const fn tape_from_ns(&self) -> i64 {
        self.tape_from_ns
    }
}

fn observed(quality: Quality) -> bool {
    matches!(quality, Quality::Healthy | Quality::Degraded)
}

fn hours_at(calendar: &dyn MarketCalendar, at: i64) -> Result<SessionHours> {
    Ok(calendar.session_hours(local_date(calendar.market(), at))?)
}

impl TrackCheckpoint {
    fn capture(track: &SessionTrack, capture: i64, calendar: &dyn MarketCalendar) -> Result<Self> {
        Ok(Self {
            base: track.base.checkpoint(capture, calendar)?,
            base_worst: track.base_worst,
            base_available: track.base_available,
            tail: track.tail,
            tail_hours: track
                .tail
                .map(|tail| hours_at(calendar, tail.bar.ts_ns()))
                .transpose()?,
            hole: track.hole,
            hole_hours: track.hole.map(|at| hours_at(calendar, at)).transpose()?,
        })
    }

    fn restore(
        &self,
        market: MarketId,
        tape: Timeframe,
        calendar: &dyn MarketCalendar,
        capture: i64,
        now: i64,
    ) -> Result<SessionTrack> {
        if self.base.captured_at_ns() != capture || !observed(self.base_worst) {
            return Err(contract("intraday base capture or quality is inconsistent"));
        }
        let base = SessionAccumulator::restore_checkpoint(&self.base, market, tape, calendar, now)?;
        if (base.admitted() == 0
            && (self.base_worst != Quality::Healthy || self.base_available.is_some()))
            || (base.admitted() > 0 && self.base_available.is_none())
            || self.base_available.is_some_and(|at| at < 0 || at > capture)
        {
            return Err(contract(
                "intraday admitted quality/availability witness is inconsistent",
            ));
        }
        if self.tail.is_some() != self.tail_hours.is_some()
            || (self.tail.is_none() && self.base.last_ts_ns().is_some())
        {
            return Err(contract(
                "intraday correctable tail or its phase proof is missing",
            ));
        }
        if let Some(tail) = self.tail {
            let p = tail.provenance;
            let width = match tape {
                Timeframe::S1 => 1_000_000_000,
                Timeframe::M1 => 60_000_000_000,
                _ => return Err(contract("intraday tape is neither S1 nor M1")),
            };
            if tail.bar.ts_ns() < 0
                || tail.bar.ts_ns().checked_add(width) != Some(p.occurred_at_ns)
                || !observed(p.quality)
                || p.session_truncated
                || p.available_at_ns < p.occurred_at_ns
                || p.ingested_at_ns < p.available_at_ns
                || p.ingested_at_ns > capture
                || self.tail_hours != Some(hours_at(calendar, tail.bar.ts_ns())?)
            {
                return Err(contract(
                    "intraday tail has invalid interval, quality or PIT clocks",
                ));
            }
        }
        match (self.hole, self.hole_hours) {
            (Some(open), Some(hours)) => {
                let end = open
                    .checked_add(1_000_000_000)
                    .ok_or_else(|| contract("intraday hole clock overflows"))?;
                if open < 0
                    || open > capture
                    || session_holding(calendar, end)? != Some(open)
                    || hours_at(calendar, open)? != hours
                {
                    return Err(contract(
                        "intraday hole is not pinned to an observed session",
                    ));
                }
            }
            (None, None) => {}
            _ => return Err(contract("intraday hole and phase proof are incomplete")),
        }
        let track = SessionTrack {
            base,
            base_worst: self.base_worst,
            base_available: self.base_available,
            tail: self.tail,
            hole: self.hole,
        };
        // Validate the retained correctable tail against the base. No synthetic
        // observation is committed and the tail stays outside the base.
        track.totals(calendar)?;
        Ok(track)
    }
}

impl Derivation {
    fn intraday_configuration_hash(&self) -> Result<String> {
        let routes: Vec<_> = self
            .routes
            .iter()
            .map(|((market, capability), (route, provider))| {
                (*market, *capability, route, provider)
            })
            .collect();
        let calendars: Vec<_> = self
            .calendars
            .iter()
            .map(|(code, calendar)| (*code, calendar.revision().as_str().to_owned()))
            .collect();
        // The money scales and the rules the session inputs follow (their
        // values are state: `inputs`).
        let scales: Vec<_> = MarketId::ALL
            .into_iter()
            .map(|market| (market, money_scale(market)))
            .collect();
        let terms = (
            scales,
            stock_strategy::x1_floor::X1_FLOOR_RULE,
            super::super::regular_sessions::BASELINE_SESSIONS,
            super::super::regular_sessions::BASELINE_LOOKBACK_SESSIONS,
            REGULAR_SESSION_BASELINE,
        );
        let encoded = serde_json::to_vec(&(
            "intraday_derivation_config.v1",
            routes,
            &self.tapes,
            calendars,
            self.tape_from_ns,
            VOLUME_WINDOW,
            M15_NS,
            terms,
            (
                stock_data::intraday::ELAPSED_FRACTION_FLOOR_BP,
                stock_data::intraday::RVOL_SCALE,
                RVOL_BANDS_COLD_START.high(),
                RVOL_BANDS_COLD_START.low(),
            ),
        ))
        .map_err(|error| contract(format!("intraday config cannot be encoded: {error}")))?;
        Ok(hex::encode(Sha256::digest(encoded)))
    }

    /// Captures session base/tail/quality/hole, print dedup keys, quiet-market
    /// remeasurement boundaries and original SESSION.ACTIVITY publications.
    /// This fixed-size-per-instrument projection is one component of full
    /// recovery, not a replacement for daily/ACC history or journal capture.
    pub fn intraday_checkpoint(&self, captured_at_ns: i64) -> Result<IntradayDerivationCheckpoint> {
        let instruments = self
            .instruments
            .iter()
            .map(|(id, state)| {
                let calendar = self.calendar(state.market)?;
                Ok(InstrumentCheckpoint {
                    instrument: id.clone(),
                    market: state.market,
                    track: state
                        .session
                        .as_ref()
                        .map(|track| TrackCheckpoint::capture(track, captured_at_ns, calendar))
                        .transpose()?,
                    last_print: state.last_print,
                    published: state.published.get(SESSION_ACTIVITY).cloned(),
                    published_hours: state
                        .published
                        .get(SESSION_ACTIVITY)
                        .map(|fact| hours_at(calendar, fact.occurred_at_ns))
                        .transpose()?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let boundaries = self
            .boundaries
            .iter()
            .map(|(code, boundary)| {
                let market = MarketId::from_code(code).map_err(|e| contract(e.to_string()))?;
                Ok(BoundaryCheckpoint {
                    market,
                    boundary_ns: *boundary,
                    hours: hours_at(self.calendar(market)?, *boundary)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let inputs = self
            .inputs
            .iter()
            .map(|((instrument, session), inputs)| InputsCheckpoint {
                instrument: instrument.clone(),
                session: *session,
                baseline: match inputs.baseline {
                    BaselineTerms::Ready(mean) => Some(mean),
                    BaselineTerms::NotReady => None,
                },
                floor: match inputs.floor {
                    FloorTerms::Ready { floor_raw, basis } => Some((floor_raw, basis.to_owned())),
                    FloorTerms::NotReady => None,
                },
            })
            .collect();
        let saved = IntradayDerivationCheckpoint {
            schema: SCHEMA.into(),
            configuration_hash: self.intraday_configuration_hash()?,
            captured_at_ns,
            tape_from_ns: self.tape_from_ns,
            instruments,
            boundaries,
            inputs,
        };
        self.stage_intraday_checkpoint(&saved, captured_at_ns)?;
        Ok(saved)
    }

    /// Restores only the intraday component into an owner whose intraday
    /// state is empty. Daily/ACC recovery components may already be staged;
    /// their state is preserved. Every row is checked before any assignment.
    pub fn restore_intraday_checkpoint(
        &mut self,
        saved: &IntradayDerivationCheckpoint,
        now_ns: i64,
    ) -> Result<()> {
        if !self.boundaries.is_empty()
            || self.instruments.values().any(|state| {
                state.session.is_some()
                    || state.last_print.is_some()
                    || state.published.contains_key(SESSION_ACTIVITY)
            })
        {
            return Err(contract(
                "intraday restore would overwrite an observed owner",
            ));
        }
        let (instruments, boundaries, inputs) = self.stage_intraday_checkpoint(saved, now_ns)?;
        for (id, state) in instruments {
            self.instruments.insert(id, state);
        }
        self.boundaries = boundaries;
        self.inputs.extend(inputs);
        Ok(())
    }

    fn stage_intraday_checkpoint(
        &self,
        saved: &IntradayDerivationCheckpoint,
        now: i64,
    ) -> Result<IntradayStage> {
        if saved.schema != SCHEMA
            || saved.configuration_hash != self.intraday_configuration_hash()?
            || saved.tape_from_ns != self.tape_from_ns
            || saved.captured_at_ns < 0
            || saved.captured_at_ns > now
        {
            return Err(contract("intraday schema, config or capture mismatch"));
        }
        let capture = saved.captured_at_ns;
        let mut inputs: BTreeMap<(String, chrono::NaiveDate), SessionInputs> = BTreeMap::new();
        for row in &saved.inputs {
            let baseline = match row.baseline {
                Some(mean) if mean.raw() > 0 => Some(BaselineTerms::Ready(mean)),
                Some(_) => None,
                None => Some(BaselineTerms::NotReady),
            };
            let floor = match &row.floor {
                Some((floor_raw, code)) => {
                    x1_basis(code)
                        .filter(|_| *floor_raw > 0)
                        .map(|basis| FloorTerms::Ready {
                            floor_raw: *floor_raw,
                            basis,
                        })
                }
                None => Some(FloorTerms::NotReady),
            };
            let key = (row.instrument.clone(), row.session);
            let (Some(baseline), Some(floor)) = (baseline, floor) else {
                return Err(contract(format!(
                    "intraday session inputs of {} {} are not a baseline and an X-1 floor",
                    row.instrument, row.session
                )));
            };
            let terms = SessionInputs { baseline, floor };
            if row.instrument.trim().is_empty()
                || inputs.keys().next_back().is_some_and(|last| *last >= key)
                || self.inputs.get(&key).is_some_and(|held| *held != terms)
            {
                return Err(contract(
                    "intraday session inputs are blank, unordered or not the ones this owner holds",
                ));
            }
            inputs.insert(key, terms);
        }
        let mut instruments = BTreeMap::new();
        let mut previous: Option<&str> = None;
        for row in &saved.instruments {
            let id = row.instrument.as_str();
            if id.trim().is_empty() || previous.is_some_and(|last| last >= id) {
                return Err(contract(
                    "intraday instrument identities are blank, duplicate or unordered",
                ));
            }
            previous = Some(id);
            let calendar = self.calendar(row.market)?;
            let tape = self.tapes[row.market.code()];
            let session = row
                .track
                .as_ref()
                .map(|track| track.restore(row.market, tape, calendar, capture, now))
                .transpose()?;
            if session.is_some() != row.last_print.is_some()
                || row.last_print.is_some_and(|(at, _)| at < 0 || at > capture)
                || row.published.is_some() && session.is_none()
                || row.published.is_some() != row.published_hours.is_some()
            {
                return Err(contract(
                    "intraday session, print key or publication is inconsistent",
                ));
            }
            if session
                .as_ref()
                .and_then(|track| track.hole)
                .is_some_and(|open| row.last_print.is_none_or(|(last, _)| open > last))
            {
                return Err(contract(
                    "intraday hole is newer than its last offered print",
                ));
            }
            if let Some(tail) = session.as_ref().and_then(|track| track.tail)
                && row.last_print.is_none_or(|last| {
                    last < (tail.provenance.occurred_at_ns, tail.provenance.revision)
                })
            {
                return Err(contract("intraday tail is newer than the last print key"));
            }
            let mut state = match self.instruments.get(id) {
                Some(state) if state.market == row.market => state.clone(),
                Some(_) => return Err(contract("intraday instrument changes market")),
                None => Instrument::new(row.market),
            };
            if let Some(fact) = &row.published {
                let (route, provider) = self
                    .route(row.market, SESSION_ACTIVITY)
                    .ok_or_else(|| contract("intraday publication has no active route"))?;
                if fact.instrument != id
                    || fact.market != row.market
                    || fact.route != *route
                    || fact.provider != *provider
                    || !observed(fact.quality)
                    || fact.occurred_at_ns < 0
                    || fact.available_at_ns < fact.occurred_at_ns
                    || fact.ingested_at_ns < fact.available_at_ns
                    || fact.ingested_at_ns > capture
                    || row.published_hours != Some(hours_at(calendar, fact.occurred_at_ns)?)
                {
                    return Err(contract(
                        "intraday publication identity, quality or PIT mismatch",
                    ));
                }
                // A regular session lies within one local date: the inputs of
                // the publication's session are keyed by its date.
                let key = (id.to_owned(), local_date(fact.market, fact.occurred_at_ns));
                let terms = inputs
                    .get(&key)
                    .or_else(|| self.inputs.get(&key))
                    .copied()
                    .unwrap_or(SessionInputs::NOT_READY);
                validate_publication(fact, calendar, terms)?;
                state.published.insert(SESSION_ACTIVITY, fact.clone());
            }
            state.session = session;
            state.last_print = row.last_print;
            instruments.insert(row.instrument.clone(), state);
        }
        let mut boundaries = BTreeMap::new();
        let mut previous: Option<&str> = None;
        for row in &saved.boundaries {
            let code = row.market.code();
            let calendar = self.calendar(row.market)?;
            if previous.is_some_and(|last| last >= code)
                || self.route(row.market, SESSION_ACTIVITY).is_none()
                || row.boundary_ns > capture
                || latest_boundary(calendar, row.market, row.boundary_ns) != Some(row.boundary_ns)
                || hours_at(calendar, row.boundary_ns)? != row.hours
            {
                return Err(contract("intraday remeasurement boundary is inconsistent"));
            }
            previous = Some(code);
            boundaries.insert(code, row.boundary_ns);
        }
        Ok((instruments, boundaries, inputs))
    }
}

type IntradayStage = (
    BTreeMap<String, Instrument>,
    BTreeMap<&'static str, i64>,
    BTreeMap<(String, chrono::NaiveDate), SessionInputs>,
);

fn validate_publication(
    fact: &NormalizedFact,
    calendar: &dyn MarketCalendar,
    inputs: SessionInputs,
) -> Result<()> {
    let session = session_interval(
        Timeframe::D1,
        calendar,
        local_date(fact.market, fact.occurred_at_ns),
    )?
    .ok_or_else(|| contract("intraday publication is on a closed date"))?;
    let scale = money_scale(fact.market);
    let valid_qty = fact
        .values
        .get(SESSION_VOLUME)
        .is_some_and(|value| value.scale() == 0 && value.raw() >= 0);
    let expected_band = fact
        .values
        .get(TICK_RVOL)
        .and_then(|value| rvol_band(*value, &RVOL_BANDS_COLD_START))
        .map(|band| band.code());
    let floor_ok = match inputs.floor {
        FloorTerms::Ready { floor_raw, basis } => {
            fact.values.get(TURNOVER_FLOOR) == Some(&fixed(floor_raw, scale)?)
                && fact.codes.get(TURNOVER_FLOOR_BASIS).map(String::as_str) == Some(basis)
        }
        FloorTerms::NotReady => {
            !fact.values.contains_key(TURNOVER_FLOOR)
                && fact.codes.get(TURNOVER_FLOOR_BASIS).map(String::as_str)
                    == Some(REGULAR_BASIS_NOT_READY)
        }
    };
    let baseline_ok = match inputs.baseline {
        BaselineTerms::Ready(_) => {
            fact.codes.get(RVOL_BASELINE_BASIS).map(String::as_str)
                == Some(REGULAR_SESSION_BASELINE)
        }
        BaselineTerms::NotReady => {
            !fact.values.contains_key(TICK_RVOL)
                && fact.codes.get(RVOL_BASELINE_BASIS).map(String::as_str)
                    == Some(REGULAR_BASIS_NOT_READY)
        }
    };
    if !valid_qty
        || !floor_ok
        || !baseline_ok
        || fact.values.get(SESSION_START_NS) != Some(&fixed(session.start_ns, 0)?)
        || session.start_ns > fact.occurred_at_ns
        || fact.codes.get(RVOL_BAND).map(String::as_str) != expected_band
        || fact.values.get(TICK_RVOL).is_some_and(|value| {
            value.raw() < 0 || value.scale() != stock_data::intraday::RVOL_SCALE
        })
        || fact
            .values
            .get(SESSION_TURNOVER)
            .is_some_and(|value| value.raw() < 0 || value.scale() != scale)
    {
        return Err(contract(
            "intraday publication has invalid session, units, inputs or RVOL band",
        ));
    }
    Ok(())
}
