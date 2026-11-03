//! The Shadow deployment's one config file (`shadow_config.v1`): what the
//! runtime and execd processes must agree on, loaded and validated before
//! either opens a database, and the process-side composition built from it —
//! the runtime's account openings and its [`RunnerConfig`], execd's venues,
//! lake-fed tapes and [`ExecdDriver`], one venue per market and trading
//! session. Shadow only: nothing here holds a credential, reaches a broker or
//! changes a mode, a kill switch or an environment — except the optional
//! `paper` list ("Paper venues" below), whose broker I/O execd alone opens.
//!
//! # Why one file
//!
//! Three things have a reader in each process, and books that start apart
//! never agree:
//!
//! | value | runtime reads it as | execd reads it as |
//! |---|---|---|
//! | an account's opening cash | `HostService::initialize_execution_account` | `ShadowAccountConfig`: its market's venue's book |
//! | `quote_max_age_ns` | `RunnerConfig::quote_max_age_ns` (the planner sizes, management calls a quote usable) | `StaleThresholds::quote_ns` (preflight check 13) |
//! | the boot document | common truth, the bar store, the runner's sessions | the tapes' sessions and the venues' session ends |
//!
//! Both services are started with the same `--shadow-config <path>
//! --shadow-config-sha256 <digest>`: each refuses a file whose bytes are not
//! the digest, so the two cannot read two versions of it.
//!
//! # The document
//!
//! Every key is required — `daily_history` and `bar_lanes` take an explicit
//! `null` — and an unknown key is refused; a `venue_symbol` is `VenueSymbol`'s
//! own wire shape. The one key a market adds is an instrument's `exchange`:
//! a US instrument names the exchange its overseas order is routed to
//! (`NASD`, `NYSE`, `AMEX`), a KR one names none. Paths are absolute: a
//! relative one would depend on the directory the supervisor happens to start
//! in.
//!
//! One deployment trades every market it has an account of — KR and US
//! together — with one account, one venue and at most one daily history per
//! market: `venue` and `daily_history` take one object (one market) or an
//! array of them (one per market).
//!
//! ```json
//! {
//!   "schema": "shadow_config.v1",
//!   "boot": { "path": "C:/stock/deploy/boot.json", "sha256": "<64 hex>" },
//!   "lake_root": "C:/stock/data/lake/canonical",
//!   "quote_max_age_ns": 30000000000,
//!   "accounts": [
//!     { "market": "KR", "account_id": "KR-SHADOW-1",
//!       "opening_cash": { "raw": 20000000, "scale": 0 },
//!       "fee_schedule": "KR-CASH-2026-01" },
//!     { "market": "US", "account_id": "US-SHADOW-1",
//!       "opening_cash": { "raw": 150000000, "scale": 4 },
//!       "fee_schedule": "US-CASH-2026-04" }
//!   ],
//!   "instruments": [
//!     { "instrument_id": "KRX:005930",
//!       "venue_symbol": { "market": "KR", "symbol": "005930",
//!                         "valid_from_ns": 0, "valid_to_ns": null } },
//!     { "instrument_id": "US:AAPL",
//!       "venue_symbol": { "market": "US", "symbol": "AAPL",
//!                         "valid_from_ns": 0, "valid_to_ns": null },
//!       "exchange": "NASD" }
//!   ],
//!   "runner": {
//!     "feeds": [ { "kind": "TAIL", "market": "KR", "route": "kr-s1",
//!                  "provider": "KIS_WS" },
//!                { "kind": "TAIL", "market": "US", "route": "us-s1",
//!                  "provider": "KIS_WS" } ],
//!     "daily_feeds": [ { "market": "KR", "route": "kr-d1", "provider": "KIS_WS",
//!                        "ingest": "GENERATION_COMMIT" },
//!                      { "market": "US", "route": "us-d1", "provider": "KIS_WS",
//!                        "ingest": "GENERATION_COMMIT" } ],
//!     "history": [],
//!     "daily_history": [
//!       { "market": "KR", "route": "kr-d1", "provider": "KIS_WS",
//!         "ingest": "GENERATION_COMMIT", "from": "2022-01-03" },
//!       { "market": "US", "route": "us-d1", "provider": "KIS_WS",
//!         "ingest": "GENERATION_COMMIT", "from": "2022-01-03" } ],
//!     "bar_lanes": { "timeframes": ["M15", "M30", "H1"],
//!                    "session_policy": "REGULAR_ONLY" },
//!     "derivations": { "weekly_from_daily": true,
//!                      "facts": ["SESSION.ACTIVITY"], "tape_from_ns": 0 },
//!     "trial": { "universe_snapshot": "...", "corporate_action_revision": "...",
//!                "preregistered_change_axis": "NONE" },
//!     "quotes": { "source": "LAKE", "lake_root": "C:/stock/data/lake/canonical",
//!                 "buckets": 16 }
//!   },
//!   "venue": [
//!     { "market": "KR", "lot_size": 1,
//!       "decision_latency_ns": 0, "submit_latency_ns": 0,
//!       "stress": { "spread_mult_ppm": 2000000, "liquidity_div_ppm": 2000000,
//!                   "latency_mult_ppm": 2000000, "adverse_move_ppm": 1000 },
//!       "routing": { "cano": "SHADOW-BOOK", "account_product_code": "01" },
//!       "s1_buckets": 16 },
//!     { "market": "US", "lot_size": 1,
//!       "decision_latency_ns": 0, "submit_latency_ns": 0,
//!       "stress": { "spread_mult_ppm": 2000000, "liquidity_div_ppm": 2000000,
//!                   "latency_mult_ppm": 2000000, "adverse_move_ppm": 1000 },
//!       "routing": { "cano": "SHADOW-BOOK", "account_product_code": "01" },
//!       "s1_buckets": 16 }
//!   ]
//! }
//! ```
//!
//! The opening cash is stated, never defaulted, per account: the KR and US
//! accounts are independent books (`STRATEGY.md` §1) and neither sees the
//! other's cash. The legacy Python Shadow's KR capital is 20,000,000 KRW —
//! `DEFAULT_SHADOW_RISK_BUDGET_KRW` 100,000 as 0.5 % risk per trade
//! (`stockbot/app/runtime/shadow_lifecycle.py:271-302`) — and a KR deployment
//! that continues it states that figure. An account's money is stated at the
//! scale its market's prices are at (the planner sizes only a scenario whose
//! prices share the account's money scale). The stress profile, the latencies
//! and the lot size are `[U]` declared inputs (`STRATEGY.md` §15), as
//! `ShadowVenue` requires, and so is `quote_max_age_ns`: a book reaches the
//! runner 1–8 s after its event (the second's close plus the collector's 5 s
//! commit) and a book that did not change is not written again, so the
//! tolerance must sit well above that — 30 s, six commit intervals, is the
//! stated prior.
//!
//! `runner.feeds` names the day's prints, each feed by its `kind`: `TAIL`
//! follows the market's `S1` partitions of the session's date as the
//! collector commits them (`lake_tail.rs` `LakeTailSource`, every bucket
//! present, the rows' own receipt clock) — what a runtime started before the
//! open trades on — and `REPLAY` replays one dated partition's generation as
//! committed when the runner boots (`partition`, `ingest`), for a drill or a
//! replay of a past day. One tail per market, and never a `REPLAY` on a
//! tail's route: every bar would arrive twice.
//!
//! `runner.quotes` names the book: `LAKE` is [`LakeQuotes`] over the
//! `quotes` dataset `stock-stream --quotes` commits (normally below the same
//! lake root; `buckets` is the collector's bucket count, 16 by default), and
//! `NONE` is [`NoQuotes`] — no book, so no Shadow entry is ever planned; it is
//! a statement, never a fallback. Execd's venues read the same book onto their
//! tapes (`ShadowMarketFeed::with_book`, held to `quote_max_age_ns`), so the
//! planner and the venues' preflight and fills see one book; under `NONE` the
//! tapes are bars-only. The book is read per market: a market whose collector
//! commits no book has none, and none of its entries is planned.
//!
//! # The gate preview
//!
//! `runner.gate_preview_every_s` (optional, an integer; lead 97 2026-10-11) is
//! the gate preview's interval (`composition::gate_preview`): absent = every
//! [`PREVIEW_EVERY_NS`] (15 s), `0` = off — no preview runs and no second
//! reader of the book is opened ([`ShadowConfig::gate_preview`]) — anything
//! outside `0..=`[`GATE_PREVIEW_MAX_S`] is refused. The preview runs on the
//! tick's thread after the commit, so its time delays the next tick: the
//! switch turns it off without a rebuild while its cost on live data is
//! measured. `deploy init` writes the key only when the operator file names it.
//!
//! # The planning pass
//!
//! `runner.entry_grades` (optional, `["A", "B"]`; FIX-1025 C1, 정민님 2026-10-25 "매매 등급도
//! A,B등급만") is the one set of card grades every entry is admitted at
//! (`composition::plan::EntryGrades`): the planning pass's seats, the planner's gate (a trigger, a
//! starter, the standing rank's hold) and the runner's grade floor. Absent = A and B; a grade
//! outside `A`–`D`, or none, is refused.
//!
//! `runner.resting` (optional, `{ "plan_per_sector": 5, "resting_per_sector": 3 }`; FIX-1021 A3,
//! 정민님 2026-10-21) is the planning pass's selection (`composition::runner::RestingPolicy`): per
//! sector the best-ranked candidates that keep a planned scenario and the best of those that rest
//! a limit. Absent = those defaults; more resting than planned is refused. `deploy init` writes the key only when the operator file names it: one setting widens
//! the pass without a rebuild.
//!
//! `runner.earnings` (optional, `{ "window_sessions": 2, "us_gate": true, "kr_gate": false,
//! "ai_exception": false }`; OVERHAUL-1103 O-17, 정민님 2026-11-03 SHOP) is the earnings gate
//! (`stock_strategy::playbook::earnings::EarningsPolicy`): a new entry of a gated market whose
//! next announced event reacts within the window is refused `GATE_EARNINGS_AHEAD` (an AI view may
//! admit it only with `ai_exception`). Absent = those defaults; a key absent = its default.
//!
//! `runner.pre_open` (optional, `{ "enabled": true, "nxt_min_minutes": 3, "nxt_min_volume": 1000 }`;
//! OVERHAUL-1103 D10, 정민님 2026-11-03 "켜") is the pass's pre-open read
//! (`composition::runner::PreOpenPolicy`): whether the morning batch reads each seated candidate's
//! open estimate (`false` = the gap check alone, FIX-1025 D6), and how much NXT's pre-market must
//! have traded — minutes with a trade, shares — before its last minute is a KR estimate. Absent =
//! on with those floors; a key absent from the object = its default. `deploy init` writes the key
//! only when the operator file names it.
//!
//! # The universe's session
//!
//! `runner.universe_as_of` (optional, `{"KR": "YYYY-MM-DD", …}`; C1-4, lead 46
//! 2026-10-13) is the session `deploy init` read the lake and the universe
//! file through for each market: a ranked name outside the universe is
//! `NOT_IN_DEPLOYED_UNIVERSE:<that session>` (`composition::ranks`), and the
//! morning refresh re-resolves it before the restart. A market other than KR
//! or US is refused.
//!
//! # Benchmarks
//!
//! `runner.derivations.benchmarks` — `[{ "market": "KR", "instrument_id":
//! "<id>" }]`, the one key a document may omit (it then names none) — names
//! each market's benchmark: the instrument whose completed `D1` bars the KR
//! §5-3 `regime_mult` / `vol_mult` and exit regime
//! (`composition/forecast_inputs.rs`), the S04 grade's residual momentum
//! (`composition/derive_grade.rs`) and, where it is derived,
//! `BENCHMARK.MA50_MA200` (the ACCUMULATE market-direction gate,
//! `composition/derive_acc.rs`) read. A market names at most one, of a market
//! an account trades; every market whose derived facts include the gate must
//! name one, and a market that derives no gate may name one all the same
//! (`stockctl deploy init` names the benchmarks file's for every market it
//! deploys). The daily backfill reads a benchmark's history with its market's
//! universe; a benchmark is context, not universe — it is not an
//! `instruments` entry, and the host derives nothing tradable from it.
//!
//! `runner.derivations.board_benchmarks` — `[{ "market": "KR", "board": "KOSDAQ",
//! "instrument_id": "<id>" }]`, a key a document may omit (SB-56) — names the index each
//! listing board's names read their relative strength against (KOSPI names the KOSPI,
//! KOSDAQ names the KOSDAQ; `composition/runner.rs` `rs_index`). Each is of a market an
//! account trades, one per board, never an `instruments` entry, and its daily lane is read
//! like the market benchmark's.
//!
//! # ACCUMULATE inputs
//!
//! `runner.derivations.acc_inputs` — an absolute directory, required when the
//! derived facts include `HIDDEN_GEM.GRADE` or `THESIS.INVALIDATION` (and a
//! key a document may omit otherwise) — is where the `acc_inputs.v1` snapshots
//! the grade and the thesis are read from
//! live (`composition/acc_inputs.rs`), and the DART disclosure list of the
//! A11 entry gate and the §7-1 ⑤ exit (`composition/disclosure.rs`), which
//! read it whatever is derived: without it KR new risk is refused
//! `DISCLOSURE_UNKNOWN`. It need not exist yet: no snapshot is no grade, and
//! the package waits `DATA_NOT_READY`.
//!
//! # S04 grade references
//!
//! `runner.derivations.analysis_lake` — an absolute directory, a key a
//! document may omit — is the analysis lake (`data/lake/analysis`) whose
//! `instrument_reference` rows give the S04 grade its sector membership and
//! market caps (`composition/derive_reference.rs`). Without it the KR liquid
//! pool's market-cap floor has no input (the KR RS and factor maps are not
//! built), the `MCAP_CAP` gate and the sector RS axis stay undecided. It need
//! not exist yet: no row is no reading. `stockctl deploy init` writes the key
//! only when the operator names `paths.analysis_lake`, so a document without
//! it is the document an earlier build reads.
//!
//! # Runner inputs
//!
//! `runner.derivations.features_lake` — an absolute directory, a key a
//! document may omit — is the features lake (`data/lake/features`) whose
//! DAT-24 instrument-scope sets the runner reads
//! (`composition/runner_inputs.rs`): `kr_status`, the KR designation of the
//! §5-1 A16 entry gate and the §2 universe gate, and the §3-3 screeners'
//! input tags. Without it every KR designation is unknown — KR new risk is
//! refused `DESIGNATION_UNKNOWN` and KR discoveries are left out `NOT_READY`
//! — and the tags stay undecided. The events the runner reads (the §7-1 ⑤
//! poll, the §9 macro schedule) are the canonical lake's (`lake_root`).
//! `stockctl deploy init` writes the key only when the operator names
//! `paths.features_lake`.
//!
//! # Regime basis
//!
//! `runner.derivations.regime_basis` — `{ "path", "sha256", "table" }`, a key
//! a document may omit — is the KR basis (the KR benchmark), the US sector →
//! `SPY`/`QQQ` table and the per-basis vol targets the §5-3 `regime_mult` and
//! `vol_mult` read (`composition/regime_basis.rs`, 대표님 2026-10-06): `table`
//! the `stockbot_regime_basis.v1` file's content as `deploy init` read it,
//! `path` and `sha256` that file's (provenance — the runner reads the table
//! here, never the file, and this document's digest pins it). Checked at load
//! as the file is. Without it no basis is read: every `vol_mult` stays 1.0
//! `NOT_READY` (there is no default target), and every US `regime_mult` too.
//! `stockctl deploy init` writes it whenever the table file exists.
//!
//! # Setup priority
//!
//! `runner.derivations.setup_priority` — `{ "path", "sha256", "table" }`, a
//! key a document may omit — is the capital priority of the setup packages
//! (`composition/setup_priority.rs`, `plan/impl/STR-31-setups.md` §5, 정민님
//! 2026-10-11): `table` the `stockbot_setup_priority.v1` file's content as
//! `deploy init` read it, `path` and `sha256` that file's (provenance — the
//! runner reads the table here, never the file, and this document's digest
//! pins it). Checked at load as the file is. Without it no pair has a row:
//! the setup pairs rank in catalog order, each `priority_row_missing`.
//! `stockctl deploy init` writes it whenever a setup package is deployed, and
//! refuses such a deployment without the table.
//!
//! # Validated at load
//!
//! Before any database or transport opens: the file's digest; the boot
//! document under its own pin, and that it is a `SHADOW` composition; the lake
//! root is a directory; `quote_max_age_ns` is positive; every venue — at least
//! one, one per market — its lot size, latencies, stress profile, routing and
//! `s1_buckets`; at least one account, one per market, each of a market a
//! venue trades and every venue's market an account's, cash not negative, its
//! `fee_schedule` a schedule this build carries for that market (named by its
//! version tag, so no rate is restated here); at least one instrument, none
//! twice, each venue symbol of a venue's market, a US one with its exchange
//! and a KR one with none; every feed route bound by the boot document to the
//! capability it carries (`OHLCV.S1` for the lake feeds, the tails and the
//! history, `OHLCV.D1` of the feed's market for the daily ones); a tail, a
//! daily feed and a daily history on a market with an account, one tail, one
//! daily feed and one daily history per market, no `REPLAY` feed on a tail's
//! route; every derived fact one the host derives, none twice; every trial
//! axis stated; a `LAKE` book's root a directory and its bucket count within
//! `1..=MAX_BUCKETS`. Common truth is then assembled once with the declared
//! bar lanes, weekly roll-up and derived facts, so a combination it cannot
//! run is refused here too.
//!
//! # Derived, not stated
//!
//! * The release identity is the deployment's `ReleaseBundle`
//!   (`Deployment::compatibility`), handed to [`ShadowConfig::runner_config`].
//! * The trial's `execution_model_version` is `REALISTIC_FILL_RULE_ID`, and
//!   each market's venue stamps its results with it and its account's fee
//!   schedule version ([`ModelVersions`]) — the cost model the runner states
//!   for that market's trials (`TrialProvenance`) — so a trial and the
//!   results it is judged on cannot name two models.
//! * The venues' stale tiers are `STRATEGY.md` §17's
//!   ([`StaleThresholds::lifecycle_17`]) with `quote_max_age_ns`.
//! * Each daily backfill (`LakeDailyBackfill`) reads the universe's
//!   instruments of its market from `from` through the last trading day
//!   before the boot's market-local date: that day's bar is received after
//!   its close, so no later one can be knowable at the replay's start, and its
//!   month is the newest the provider can have committed.
//! * Each daily feed (`DailyFeed`) reads the same instruments of its market —
//!   the universe's and the benchmark's — from the month's generation;
//!   whatever else the partition holds (another job's backfill of the
//!   market, a listing the universe does not name) is left out and counted in
//!   the feed's provenance, logged as `SHADOW_DAILY_FEED` ([`daily_feed_log`]).
//! * The runner's decision inputs are the package-selected
//!   [`DiscoveryPlanner`] and it has no named source.
//!
//! # One venue per market and session
//!
//! A venue works `DAY` orders to one session end (`FillContext`). Each
//! market's venue therefore answers for one trading session of its market at
//! a time: the session of the market-local date it is built on — the next
//! trading day's when that date has none — or, when execd still holds an order
//! of that market working at the venue, the session that order was submitted
//! in, so a restarted venue expires it on its own deadline rather than working
//! it into another day. At the first tick of a later market-local date
//! ([`ShadowExecd::roll`]) a new venue takes over for that market's session of
//! that date — unless an order of that market submitted in the old session
//! still works at the venue: the old venue then stays until that order ends,
//! judged again every [`RECONCILE_INTERVAL_NS`]. The markets roll apart, each
//! on its own calendar; a rollover rebuilds the driver with every venue — the
//! other markets' for the sessions they already answer for, with the same
//! accounts, symbols and watched pairs — which seats execd's book back on its
//! first tick exactly as a restart does.
//!
//! # Paper venues
//!
//! `paper` — a key a document may omit, and the deployments that trade
//! Shadow only do: without it nothing below exists — lists the KIS 모의투자
//! accounts execd sends `PAPER` orders to ([`PaperVenueDecl`],
//! `plan/LIVE.md` LIVE-13):
//!
//! ```json
//! "paper": [
//!   { "account_id": "KR-PAPER-1", "venue": "KIS_PAPER", "market": "KR",
//!     "env_file": "C:/stock/env/kis-paper.env",
//!     "token_cache_dir": "C:/stock/data/state/kis-paper",
//!     "approved_by": "owner", "contest": "hantoo_mtb_2026",
//!     "contest_lake_root": "C:/stock/data/lake/canonical",
//!     "cost_schedule": "KR-KIS-PAPER-CONTEST-2026",
//!     "cost_effective_from": "2026-10-12",
//!     "submit_wait_ms": 5000, "refresh_every_ms": 5000,
//!     "cash_max_age_ms": 30000, "cash_validity_ms": 60000,
//!     "unknown_escalate_after_ms": 600000, "notice_backoff_ms": 5000,
//!     "buying_power_probe": ["005930", 70000] }
//! ]
//! ```
//!
//! Every key of an entry is required — `token_cache_dir` and
//! `buying_power_probe` take an explicit `null` (no cache: a token per boot;
//! no probe: the account's cash stays `MISSING` and paper new risk never
//! passes) — and an unknown key is refused. Validated at load, in every
//! process that loads the file, from the document alone (nothing is read):
//! the account a label of its own (no Shadow account's, none twice), the
//! venue `KIS_PAPER`, the market `KR` and a market with a Shadow venue (its
//! tape prices the paper preflight), every path absolute, one env file per
//! account, an approver named, the contest one this build defines
//! ([`HANTOO_MTB_2026`]), the cost schedule the version that contest's
//! schedule carries from a valid `cost_effective_from`, every period
//! positive, and a probe a KRX code at a positive price. The broker's lot and
//! the account's money scale are not stated: they are the market's Shadow
//! venue lot and its Shadow account's scale.
//!
//! Only execd opens a paper account's broker I/O ([`ShadowExecd::open`] with
//! a [`PaperBrokerOpener`]; [`KisPaperOpener`] reads the named env file with
//! `PaperCredentials::load` — that path and nothing else, no process
//! environment — and starts `PaperService`). The contest list is read once,
//! at execd's boot, from `contest_lake_root`; a list that does not read holds
//! paper new risk `NOT_READY` with its reason. A paper venue is not
//! session-bound: a Shadow rollover replaces the rolled market's Shadow venue
//! alone and leaves every paper venue — its broker service included, never
//! started twice — in its slot, seated (`ExecdDriver::replace_venue`,
//! OVERHAUL-1103 R3). The paper accounts take the runner's
//! HOT demand of their market like the Shadow account does.
//!
//! A declared venue execd cannot open is **disabled**, never the composition:
//! Shadow runs, and the venue's status ([`ShadowExecd::paper_status`],
//! `PAPER_VENUE_STATUS`, [`PAPER_STATUS_FILE`]) is `DISABLED` with a code —
//! [`PAPER_ORDER_FEATURE_ABSENT`] (an execd built without `kis-paper-order`),
//! [`PAPER_ISOLATION_REQUIRED`] (a deployment with neither the isolated service
//! identity nor the paper identity exemption), [`PAPER_ENV_MISSING`], [`PAPER_ENV_FORBIDDEN_KEY`],
//! [`PAPER_ENV_INVALID`] (the env file), [`PAPER_ENV_EXPOSED`] (an isolated
//! execd's env file another principal may read), [`PAPER_DUPLICATE_ACCOUNT`] (one
//! broker account under two labels: both), [`PAPER_SERVICE_START_FAILED`],
//! [`PAPER_VENUE_REFUSED`], [`PAPER_SUBMIT_OFF_WITH_HOLDINGS`] (sends off while
//! execd's book holds orders or shares of the account — `SUBMIT=0` is the
//! first boot's alone; a holding account stops by its kill). The first two
//! refuse before the env file is read;
//! a disabled venue keeps no credential. An execd that did open a paper venue
//! holds broker credentials and is judged so from then on
//! (`Deployment::with_paper_venues`): it opens one only where the deployment
//! has the isolated service identity or 대표님's paper identity exemption
//! (`safety::PaperIdentityExemption`, the paper venues' keys alone). A document error is not a venue's: the
//! file is refused at load, as for every other key.
//!
//! The runtime plans the same entries ([`ShadowConfig::runner_paper`],
//! [`RunnerPaper`], `plan/LIVE.md` LIVE-13 U5c) — the labels and markets are
//! execd's by construction — with the contest's fee schedule and the contest
//! list over the market's declared instruments. A paper account has no
//! stated opening cash: its ledger opens on the broker's deposit of the first
//! usable cash observation whose fresh balance holds nothing, recorded with
//! its sources ([`PAPER_ACCOUNT_OPENINGS_FILE`]). Until then the runner boots
//! and runs Shadow without it, the account `PAPER_ACCOUNT_NOT_OPENED` or
//! `PAPER_ACCOUNT_HOLDINGS_PRESENT` on [`PAPER_ACCOUNT_STATUS_FILE`] under the
//! runtime's state directory.
//!
//! # Live accounts
//!
//! `live` — optional like `paper`, absent in every deployment until 정민님
//! confirms one — lists the Toss live accounts (`crate::live_config`,
//! `plan/impl/STAGE-BOUNDARIES.md` §9-1), validated at load from the document
//! alone (a label no Shadow or paper account's, a fee schedule this build
//! carries). Only an execd of the live role opens them
//! ([`ShadowExecd::open_live`]: no Shadow account booked, no paper venue, the
//! Shadow venues for their tapes alone); [`ShadowExecd::open`] and
//! [`ShadowExecd::new`] ignore the list, so a Shadow or paper execd never
//! reads a live env file. A live venue the opener refuses is `DISABLED` with
//! its `LIVE_*` code ([`ShadowExecd::live_status`]); one that opens sends
//! nothing until its account is ON (`execution::live_approval`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::NaiveDate;
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::cost::{KrCostModel, UsCostModel};
use stock_data::resample::{SessionPolicy, session_interval};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::instrument::{InstrumentId, VenueSymbol};
use stock_domain::lake::MAX_BUCKETS;
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_domain::quality::Quality;

use stock_execution::{
    AccountKey, FeeSchedule, ModelVersions, Ppm, REALISTIC_FILL_RULE_ID, StaleThresholds,
    StressProfile,
};
use stock_provider::orchestrator::registry::ProviderId;
use stock_runtime::alert::EvidenceRef;
use stock_runtime::config::{CapabilityBinding, digest};
use stock_runtime::lifecycle::{ConditionStatement, ConditionStatus, ReadyCondition};
use stock_stream::hot_demand::{
    DemandReason, HOT_DEMAND_STALE_NS, HotDemandDocument, PRIORITY_SCENARIO_READY,
};

use crate::composition::derive::DERIVED_CAPABILITIES;
use crate::composition::derive_acc::{self, BenchmarkGate};
use crate::composition::discovery::DiscoveryPlanner;
use crate::composition::gate_preview::PREVIEW_EVERY_NS;
use crate::composition::lake_daily::{DailyHistory, LakeDailyBackfill};
use crate::composition::quotes::LakeQuotes;
use crate::composition::regime_basis::RegimeBasisTable;
use crate::composition::runner::{
    DailyBackfill, DailyFeed, DailyWarmup, Derivations, LakeFeed, LaneDeclaration, NoQuotes,
    PinnedBoot, QuoteSource, RestingPolicy, Runner, RunnerAccount, RunnerConfig, RunnerLiveAccount,
    RunnerPaperAccount, TailFeed, TickBudget, TickReport, TrialProvenance, contest_tradable,
};
use crate::composition::setup_priority::SetupPriorityTable;
use crate::composition::{BarStore, BootInputs, IngestClock, RuntimeComposition, SourceProvenance};
use crate::execution::driver::{
    BookedOrder, DriverError, DriverReport, ExecdDriver, PaperTickReport, RECONCILE_INTERVAL_NS,
    RECONCILE_VALIDITY_NS, ReconcileTier, ShadowAccountConfig,
};
use crate::execution::kis_venue::{
    ContestUniverse, HANTOO_MTB_2026, KisPaperVenue, KisPaperVenueConfig, PaperBrokerIo,
    PaperCostSchedule, PaperVenueStatus, load_contest_universe,
};
use crate::execution::market_feed::{LakeDailyHints, ShadowMarketFeed};
use crate::execution::{
    BookReconcile, BrokerBalanceFacts, BrokerCashObservation, KillSource, KrOrderRouting,
    NoKillSource, OrderRouting, ShadowExecutionAdapter, ShadowVenue, UsExchange, UsOrderRouting,
};
use crate::service::{HostError, HostService, Result, Time};

/// Schema id of the document.
pub const SHADOW_CONFIG_SCHEMA: &str = "shadow_config.v1";

/// How far ahead a session is looked for, and how far back the daily
/// backfill's last day, in calendar days — the runner's own bound: a calendar
/// with no trading day within two weeks has no session to run.
const SESSION_SEARCH_DAYS: u64 = 14;

/// `HostService::capital_view`'s refusal for an account the runtime never
/// opened (`service/durable/runner.rs`): the one case in which
/// [`ShadowConfig::initialize_accounts`] opens it.
const ACCOUNT_NOT_INITIALIZED: &str = "capital account is not initialized";

const PRINTS: &str = "OHLCV.S1";
/// A minute tape's completed bars (a `TAIL` of `timeframe` `M1`).
const MINUTES: &str = "OHLCV.M1";
const DAILY: &str = "OHLCV.D1";

// ── the document ─────────────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    schema: String,
    boot: BootRef,
    lake_root: PathBuf,
    quote_max_age_ns: i64,
    accounts: Vec<AccountDecl>,
    instruments: Vec<InstrumentDecl>,
    runner: RunnerDecl,
    venue: OneOrMany<VenueDecl>,
    /// The paper venues (module doc, "Paper venues"); absent = none.
    #[serde(default)]
    paper: Vec<PaperVenueDecl>,
    /// The live accounts (`crate::live_config`, `[[live]]`); absent = none.
    /// Opened only by a live-role execd.
    #[serde(default)]
    live: Vec<crate::live_config::LiveVenueDecl>,
}

/// One object, or an array of them — one per market. The object's own
/// refusals (a missing or unknown key) are reported as they are.
enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

impl<T> OneOrMany<T> {
    fn into_vec(self) -> Vec<T> {
        match self {
            OneOrMany::One(one) => vec![one],
            OneOrMany::Many(many) => many,
        }
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for OneOrMany<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::Array(items) => items
                .into_iter()
                .map(serde_json::from_value)
                .collect::<std::result::Result<Vec<T>, _>>()
                .map(OneOrMany::Many)
                .map_err(D::Error::custom),
            other => serde_json::from_value(other)
                .map(OneOrMany::One)
                .map_err(D::Error::custom),
        }
    }
}

/// The boot document, and the digest it is pinned to.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BootRef {
    path: PathBuf,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountDecl {
    market: MarketId,
    account_id: String,
    opening_cash: Money,
    fee_schedule: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstrumentDecl {
    instrument_id: String,
    venue_symbol: VenueSymbol,
    /// A US instrument's overseas-order exchange; a KR one has none.
    #[serde(default)]
    exchange: Option<UsExchange>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunnerDecl {
    feeds: Vec<FeedDecl>,
    daily_feeds: Vec<DailyFeedDecl>,
    history: Vec<LakeFeedDecl>,
    #[serde(deserialize_with = "stated")]
    daily_history: Option<OneOrMany<DailyHistoryDecl>>,
    #[serde(deserialize_with = "stated")]
    bar_lanes: Option<LanesDecl>,
    derivations: DerivationsDecl,
    trial: TrialDecl,
    quotes: QuotesDecl,
    /// The gate preview's interval in seconds (module doc, "The gate
    /// preview"): absent = 15, `0` = off.
    #[serde(default)]
    gate_preview_every_s: Option<i64>,
    /// Per market code, the session the deploy resolved the universe through (module doc,
    /// "The universe's session"); absent = not stated.
    #[serde(default)]
    universe_as_of: BTreeMap<String, NaiveDate>,
    /// The grades every entry is admitted at (module doc, "The planning pass"); absent = A and
    /// B.
    #[serde(default)]
    entry_grades: Option<Vec<String>>,
    /// The planning pass's selection (module doc, "The planning pass"); absent = the defaults.
    #[serde(default)]
    resting: Option<RestingDecl>,
    /// The planning pass's pre-open read (module doc, "The planning pass"); absent = on, the
    /// default floors.
    #[serde(default)]
    pre_open: Option<PreOpenDecl>,
    /// The earnings gate (module doc, "The planning pass"; OVERHAUL-1103 O-17); absent = the
    /// defaults.
    #[serde(default)]
    earnings: Option<EarningsDecl>,
    /// The daily loss limit, percent of an account's last close (owner 2026-10-21: 10); absent =
    /// 10, `0` = off (`Runner::daily_loss_hold`).
    #[serde(default)]
    daily_loss_limit_pct: Option<u32>,
}

/// `runner.resting` (module doc, "The planning pass").
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RestingDecl {
    /// Per sector, the candidates that keep a planned scenario.
    pub plan_per_sector: usize,
    /// Per sector, the candidates that rest a limit.
    pub resting_per_sector: usize,
}

/// `runner.earnings` (module doc, "The planning pass"; OVERHAUL-1103 O-17): each key absent = its
/// default (`stock_strategy::playbook::earnings::EarningsPolicy::default`).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EarningsDecl {
    /// The window in sessions after the decision's (default 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_sessions: Option<u32>,
    /// Whether a US event in the window refuses a new entry (default on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub us_gate: Option<bool>,
    /// Whether a KR event in the window refuses a new entry (default off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kr_gate: Option<bool>,
    /// Whether the AI's final earnings view may admit an entry ahead of its event (default off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_exception: Option<bool>,
}

impl EarningsDecl {
    /// The policy it states, each absent key at its default.
    ///
    /// # Errors
    ///
    /// A window outside 0..=10 sessions.
    pub fn policy(
        &self,
    ) -> std::result::Result<stock_strategy::playbook::earnings::EarningsPolicy, String> {
        let defaults = stock_strategy::playbook::earnings::EarningsPolicy::default();
        let window_sessions = self.window_sessions.unwrap_or(defaults.window_sessions);
        if window_sessions > 10 {
            return Err(format!(
                "runner.earnings: window_sessions {window_sessions} is over 10"
            ));
        }
        Ok(stock_strategy::playbook::earnings::EarningsPolicy {
            window_sessions,
            us_gate: self.us_gate.unwrap_or(defaults.us_gate),
            kr_gate: self.kr_gate.unwrap_or(defaults.kr_gate),
            ai_exception: self.ai_exception.unwrap_or(defaults.ai_exception),
        })
    }
}

/// `runner.pre_open` (module doc, "The planning pass"; OVERHAUL-1103 D10): each key absent = its
/// default.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PreOpenDecl {
    /// Whether the morning batch reads the open estimate (default on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// NXT pre-market minutes with a trade before its last minute is a KR estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nxt_min_minutes: Option<u32>,
    /// NXT pre-market shares traded before its last minute is a KR estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nxt_min_volume: Option<i64>,
}

impl PreOpenDecl {
    /// The policy it states, each absent key at its default.
    ///
    /// # Errors
    ///
    /// A negative share floor.
    pub fn policy(&self) -> std::result::Result<crate::composition::runner::PreOpenPolicy, String> {
        let defaults = crate::composition::runner::PreOpenPolicy::default();
        let min_volume = self.nxt_min_volume.unwrap_or(defaults.nxt_floor.min_volume);
        if min_volume < 0 {
            return Err(format!(
                "runner.pre_open: nxt_min_volume {min_volume} is under zero"
            ));
        }
        Ok(crate::composition::runner::PreOpenPolicy {
            enabled: self.enabled.unwrap_or(defaults.enabled),
            nxt_floor: crate::composition::extended_tape::NxtFloor {
                min_minutes: self
                    .nxt_min_minutes
                    .unwrap_or(defaults.nxt_floor.min_minutes),
                min_volume,
            },
        })
    }
}

/// The longest gate preview interval a file may state, seconds (module doc,
/// "The gate preview").
pub const GATE_PREVIEW_MAX_S: i64 = 3_600;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LakeFeedDecl {
    partition: String,
    route: String,
    provider: String,
    ingest: IngestDecl,
}

/// One of the runner's `S1` feeds (`runner.feeds`), named by its `kind`.
#[derive(Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
enum FeedDecl {
    /// [`LakeFeed`]: one dated partition's committed generation, replayed.
    #[serde(rename = "REPLAY")]
    Replay {
        partition: String,
        route: String,
        provider: String,
        ingest: IngestDecl,
    },
    /// [`TailFeed`]: the market's partitions of the session's date, read as
    /// the collector commits them, under the rows' own receipt clock.
    #[serde(rename = "TAIL")]
    Tail {
        market: MarketId,
        route: String,
        provider: String,
        /// `S1` (absent: the socket's prints) or `M1` (the collector's REST
        /// minute tape, `bars_rest`).
        #[serde(default)]
        timeframe: Option<Timeframe>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DailyFeedDecl {
    market: MarketId,
    route: String,
    provider: String,
    ingest: IngestDecl,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DailyHistoryDecl {
    market: MarketId,
    route: String,
    provider: String,
    ingest: IngestDecl,
    from: NaiveDate,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum IngestDecl {
    Row,
    GenerationCommit,
}

impl IngestDecl {
    const fn clock(self) -> IngestClock {
        match self {
            IngestDecl::Row => IngestClock::Row,
            IngestDecl::GenerationCommit => IngestClock::GenerationCommit,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LanesDecl {
    timeframes: Vec<Timeframe>,
    session_policy: SessionPolicyDecl,
    /// The tape each market's lanes take: absent = `S1` everywhere, a
    /// timeframe = that tape everywhere, `{"KR": "M1"}` = per market (a
    /// market not named takes `S1`).
    #[serde(default)]
    source: Option<LaneSourceDecl>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LaneSourceDecl {
    All(Timeframe),
    ByMarket(BTreeMap<String, Timeframe>),
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum SessionPolicyDecl {
    RegularOnly,
    RegularWithAuctions,
    Extended,
}

impl SessionPolicyDecl {
    const fn policy(self) -> SessionPolicy {
        match self {
            SessionPolicyDecl::RegularOnly => SessionPolicy::RegularOnly,
            SessionPolicyDecl::RegularWithAuctions => SessionPolicy::RegularWithAuctions,
            SessionPolicyDecl::Extended => SessionPolicy::Extended,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DerivationsDecl {
    weekly_from_daily: bool,
    facts: Vec<String>,
    tape_from_ns: i64,
    /// The one key a document may leave out: it then names no benchmark
    /// (module doc, "Benchmarks").
    #[serde(default)]
    benchmarks: Vec<BenchmarkDecl>,
    /// Each listing board's benchmark (module doc, "Benchmarks"); a key a document may
    /// omit.
    #[serde(default)]
    board_benchmarks: Vec<BoardBenchmarkDecl>,
    /// Required when `HIDDEN_GEM.GRADE` or `THESIS.INVALIDATION` is derived;
    /// the A11 disclosure gate reads it whatever is derived (module doc,
    /// "ACCUMULATE inputs").
    #[serde(default)]
    acc_inputs: Option<PathBuf>,
    /// The analysis lake the S04 grade's sector membership and market caps
    /// are read from (module doc, "S04 grade references"); a key a document
    /// may omit — it then names none.
    #[serde(default)]
    analysis_lake: Option<PathBuf>,
    /// The features lake the runner's DAT-24 inputs are read from (module
    /// doc, "Runner inputs"); a key a document may omit — it then names none.
    #[serde(default)]
    features_lake: Option<PathBuf>,
    /// The regime basis table (module doc, "Regime basis"); a key a
    /// document may omit — it then names none.
    #[serde(default)]
    regime_basis: Option<RegimeBasisDecl>,
    /// The setup packages' capital priority table (module doc, "Setup
    /// priority"); a key a document may omit — it then names none.
    #[serde(default)]
    setup_priority: Option<PinnedTableDecl>,
}

/// `runner.derivations.regime_basis`: the table file `deploy init` read,
/// by path and sha256 (provenance), and its content.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegimeBasisDecl {
    #[serde(rename = "path")]
    _path: PathBuf,
    sha256: String,
    table: serde_json::Value,
}

/// `runner.derivations.setup_priority`: as [`RegimeBasisDecl`] — the file
/// `deploy init` read, by path and sha256 (provenance), and its content.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinnedTableDecl {
    #[serde(rename = "path")]
    _path: PathBuf,
    sha256: String,
    table: serde_json::Value,
}

/// The instrument whose completed `D1` bars a market's
/// `BENCHMARK.MA50_MA200` is read from (`derive_acc.rs`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BenchmarkDecl {
    market: MarketId,
    instrument_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BoardBenchmarkDecl {
    market: MarketId,
    board: String,
    instrument_id: String,
}

/// The trial axes the runtime cannot prove; the model versions are derived
/// (module doc, "Derived, not stated").
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrialDecl {
    universe_snapshot: String,
    corporate_action_revision: String,
    preregistered_change_axis: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VenueDecl {
    market: MarketId,
    /// The market's fee schedule when no Shadow account of the market declares one (owner
    /// 2026-10-21: Shadow removed — the venue is the market's tape and preflight pricer, booking
    /// no account); absent = its Shadow account's.
    #[serde(default)]
    fee_schedule: Option<String>,
    lot_size: i64,
    decision_latency_ns: i64,
    submit_latency_ns: i64,
    stress: StressDecl,
    routing: RoutingDecl,
    s1_buckets: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StressDecl {
    spread_mult_ppm: i64,
    liquidity_div_ppm: i64,
    latency_mult_ppm: i64,
    adverse_move_ppm: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoutingDecl {
    cano: String,
    account_product_code: String,
}

/// A key that must be present, `null` included: serde otherwise reads an
/// omitted `Option` key as `None`, and an omission would pass for a statement.
fn stated<'de, D, T>(deserializer: D) -> std::result::Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

/// The book the runner sizes entries on (`runner.quotes`), named by its
/// `source`.
#[derive(Deserialize)]
#[serde(tag = "source", deny_unknown_fields)]
enum QuotesDecl {
    /// [`LakeQuotes`] over the `quotes` dataset below `lake_root`, in the
    /// collector's layout of `buckets` hash buckets per partition.
    #[serde(rename = "LAKE")]
    Lake { lake_root: PathBuf, buckets: u16 },
    /// [`NoQuotes`]: no book, so no Shadow entry is ever planned.
    #[serde(rename = "NONE")]
    Absent {},
}

/// One paper venue execd sends `PAPER` orders to
/// (`crate::execution::kis_venue::KisPaperVenue`), as a deployment declares
/// it in `shadow_config.v1` `paper` (module doc, "Paper venues") — and, the
/// same shape, in the operator file's `[[paper]]` (`crate::deploy`). Execd
/// loads the explicitly named env file into
/// `stock_broker_kis::config::PaperCredentials`, makes the
/// `PaperVenueAuthority`, starts the broker service and hands the venue to
/// the driver (`ExecdDriver::with_paper_venue`) — [`ShadowExecd::open`].
///
/// Accounts are declared one by one, apart from the Shadow `accounts` list:
/// the Shadow book keeps one account per market, and a paper account of the
/// same market is a second, separate account (`ExecdDriver` routes by
/// account, never by market). Every figure is declared; nothing defaults —
/// the two optional values are required keys that may be `null`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperVenueDecl {
    /// The internal account label (never the broker account number).
    pub account_id: String,
    /// `KIS_PAPER` — the one paper venue there is.
    pub venue: String,
    /// The account's market (`KR`, `US`).
    pub market: MarketId,
    /// The scale of the account's money: its market's price scale (KR 0, US 4).
    pub money_scale: u8,
    /// The paper credential env file, named explicitly (absolute; no `.env`
    /// search). Holds the account number; read by execd only.
    pub env_file: PathBuf,
    /// Where the access token is cached between restarts (absolute), or
    /// `null` for none.
    #[serde(deserialize_with = "stated")]
    pub token_cache_dir: Option<PathBuf>,
    /// Who approved paper submission for this account.
    pub approved_by: String,
    /// The contest whose tradable list gates new risk (`hantoo_mtb_2026`), or absent — an
    /// account in no contest trades every declared instrument of its market (US paper).
    #[serde(default)]
    pub contest: Option<String>,
    /// The canonical lake root (absolute) the contest list is read from
    /// (`kis_venue::load_contest_universe`: its `relations` partition); with the contest only.
    #[serde(default)]
    pub contest_lake_root: Option<PathBuf>,
    /// The version tag of the account's cost schedule ([`paper_costs`]):
    /// `KR-KIS-PAPER-CONTEST-2026` for the KR contest account, `US-KIS-PAPER-2026` for a US one.
    pub cost_schedule: String,
    /// `effective_from` of the cost schedule (ISO date).
    pub cost_effective_from: String,
    /// How long a send waits for its answer, ms.
    pub submit_wait_ms: u64,
    /// The account cache's refresh period, ms (paper REST: one call a second).
    pub refresh_every_ms: u64,
    /// Past this age a cached account answer is `STALE`, ms.
    pub cash_max_age_ms: u64,
    /// How long the runner may use a cash observation after the broker's
    /// answer, ms.
    pub cash_validity_ms: u64,
    /// How long an unmatched ambiguous send waits before an operator is
    /// asked, ms.
    pub unknown_escalate_after_ms: u64,
    /// Pause before a notice reconnect, ms.
    pub notice_backoff_ms: u64,
    /// The symbol and price the buying-power query is asked with — KR: the KRX code at whole
    /// won; US: `<NASD|NYSE|AMEX>:<symbol>` at the account's money scale — or `null`: then no
    /// buying power is asked and the account's cash stays `MISSING`.
    #[serde(deserialize_with = "stated")]
    pub buying_power_probe: Option<(String, u64)>,
    /// Whether this account's orders may leave execd (SB-38, owner decision
    /// 2026-10-13: paper order submission from 10-14). The one declared value
    /// with a default — `false`, sends off — so a file written before the key
    /// keeps its meaning; the env file's `KIS_PAPER_SUBMIT` is ignored with a
    /// warning. Turned on and off by this line and a runner restart.
    #[serde(default)]
    pub submit: bool,
}

/// A whole number of milliseconds as nanoseconds, when it is positive and
/// fits.
fn positive_ms_ns(ms: u64) -> Option<i64> {
    i64::try_from(ms)
        .ok()
        .and_then(|ms| ms.checked_mul(1_000_000))
        .filter(|ns| *ns > 0)
}

/// Validates the `paper` list against the Shadow accounts and venue markets
/// (module doc, "Paper venues"). Reads nothing.
fn validated_paper(
    declared: Vec<PaperVenueDecl>,
    shadow_accounts: &[Account],
    venue_markets: &BTreeSet<&'static str>,
) -> Result<Vec<PaperVenueDecl>> {
    let mut ids = BTreeSet::new();
    let mut env_files = BTreeSet::new();
    for paper in &declared {
        if paper.account_id.trim().is_empty() || paper.account_id.trim() != paper.account_id {
            return Err(refuse(
                "shadow config: a paper account_id is blank or padded",
            ));
        }
        if shadow_accounts
            .iter()
            .any(|account| account.key.account_id() == paper.account_id)
            || !ids.insert(paper.account_id.as_str())
        {
            return Err(refuse(
                "shadow config: a paper account_id is another account's or declared twice",
            ));
        }
        if paper.venue != stock_execution::PaperVenue::KisPaper.code() {
            return Err(refuse("shadow config: a paper venue is not KIS_PAPER"));
        }
        if !venue_markets.contains(paper.market.code()) {
            return Err(refuse(
                "shadow config: a paper account's market has no venue to price its preflight",
            ));
        }
        if paper.money_scale != paper_money_scale(paper.market) {
            return Err(refuse(
                "shadow config: a paper account's money_scale is not its market's price scale",
            ));
        }
        if !paper.env_file.is_absolute()
            || paper
                .contest_lake_root
                .as_ref()
                .is_some_and(|root| !root.is_absolute())
            || paper
                .token_cache_dir
                .as_ref()
                .is_some_and(|dir| !dir.is_absolute())
        {
            return Err(refuse(
                "shadow config: a paper account's env_file, token_cache_dir and contest_lake_root must be absolute",
            ));
        }
        if !env_files.insert(paper.env_file.clone()) {
            return Err(refuse(
                "shadow config: two paper accounts name one env file",
            ));
        }
        if paper.approved_by.trim().is_empty() {
            return Err(refuse("shadow config: a paper account names no approver"));
        }
        match (&paper.contest, &paper.contest_lake_root, paper.market) {
            (Some(contest), Some(_), MarketId::Kr) if contest == HANTOO_MTB_2026.contest_id => {}
            (None, None, _) => {}
            (Some(_), _, MarketId::Kr) => {
                return Err(refuse(
                    "shadow config: a paper account names a contest this build does not define, or no contest_lake_root",
                ));
            }
            _ => {
                return Err(refuse(
                    "shadow config: a paper contest is KR's, with its contest_lake_root",
                ));
            }
        }
        let schedule = paper_costs(paper)?;
        if fee_version(schedule.schedule()) != paper.cost_schedule {
            return Err(refuse(
                "shadow config: a paper cost_schedule is not the version of the account's schedule",
            ));
        }
        if [
            paper.submit_wait_ms,
            paper.refresh_every_ms,
            paper.cash_max_age_ms,
            paper.cash_validity_ms,
            paper.unknown_escalate_after_ms,
            paper.notice_backoff_ms,
        ]
        .into_iter()
        .any(|ms| positive_ms_ns(ms).is_none())
        {
            return Err(refuse(
                "shadow config: every paper period must be a positive number of milliseconds",
            ));
        }
        if let Some((code, price)) = &paper.buying_power_probe {
            let named = match paper.market {
                MarketId::Kr => stock_broker_kis::order::Pdno::new(code).is_ok(),
                MarketId::Us => code.split_once(':').is_some_and(|(exchange, symbol)| {
                    ["NASD", "NYSE", "AMEX"].contains(&exchange) && !symbol.trim().is_empty()
                }),
            };
            if !named || *price == 0 {
                return Err(refuse(
                    "shadow config: a paper buying_power_probe is a KRX code, or <NASD|NYSE|AMEX>:<symbol>, at a positive price",
                ));
            }
        }
    }
    Ok(declared)
}

/// A paper account's money scale: its market's price scale (KR whole won; US four places, the
/// scale every US price of the deployment is at).
const fn paper_money_scale(market: MarketId) -> u8 {
    match market {
        MarketId::Kr => 0,
        MarketId::Us => 4,
    }
}

/// A paper account's cost schedule: the KR contest's, or KIS 모의 US's.
fn paper_costs(paper: &PaperVenueDecl) -> Result<PaperCostSchedule> {
    match paper.market {
        MarketId::Kr => PaperCostSchedule::kis_contest_2026(&paper.cost_effective_from),
        MarketId::Us => PaperCostSchedule::kis_paper_us_2026(&paper.cost_effective_from),
    }
    .map_err(|_| refuse("shadow config: a paper cost_effective_from is not an ISO date"))
}

/// The tradable list a paper account's new risk is held to: the contest's, read from its lake
/// (an `Err` holds new risk `NOT_READY`), or `None` — no contest, every declared instrument of
/// the market.
fn paper_universe(paper: &PaperVenueDecl) -> Option<std::result::Result<ContestUniverse, String>> {
    paper
        .contest_lake_root
        .as_ref()
        .map(|root| load_contest_universe(root, &HANTOO_MTB_2026))
}

/// A declared paper account's broker I/O, opened (execd only).
pub struct PaperIo {
    /// The broker's I/O the venue talks to.
    pub io: Box<dyn PaperBrokerIo + Send>,
    /// `[[paper]] submit` (SB-38): whether an order may leave the process at all.
    pub submit_enabled: bool,
}

/// A declared paper venue's code when this execd was built without the
/// `kis-paper-order` feature (no order sender linked): not opened, its env
/// file not read.
pub const PAPER_ORDER_FEATURE_ABSENT: &str = "PAPER_ORDER_FEATURE_ABSENT";
/// The deployment lacks the isolated service identity a credential-holding
/// execd needs, and 대표님's paper identity exemption (`CredentialOwnership`):
/// not opened, its env file not read.
pub const PAPER_ISOLATION_REQUIRED: &str = "PAPER_ISOLATION_REQUIRED";
/// The deployment declares the isolated service identity and this execd does
/// not run as its own declared principal (`--execd-sid`, `identities.execd_sid`)
/// — or runs as the runtime's, or its command line and the principals
/// `host_deployment.json` pins (`paper_identity`) are apart, or that cannot be
/// read: not opened, its env file not read. Declared is not held (item A, lead
/// 6e 2026-10-14; the live execd's `live_config::LIVE_IDENTITY_MISMATCH`). An
/// isolated deployment's execd is started by its scheduled task as that
/// principal and adopted by stockctl (owner decision 7, 2026-10-15,
/// `supervisor::adopt`); one started as anybody else has every paper venue
/// `DISABLED` with this code.
pub const PAPER_IDENTITY_MISMATCH: &str = "PAPER_IDENTITY_MISMATCH";
/// An input that decides what an isolated paper execd does — its own image and
/// the image's directory, the `stockctl.toml` its task names, the shadow
/// config, the deployment manifest, the runtime's `runtime.sqlite` (the kill
/// rows) and the runtime's state directory — may be written by, or is owned by,
/// a principal outside `SYSTEM`, `Administrators`, `TrustedInstaller` and the
/// runtime principal `host_deployment.json` pins, or its security cannot be
/// read: not opened, its env file not read. The live execd's rule and check
/// (`live_config::LIVE_INPUT_WRITABLE`, `live_inputs_unwritable`), held where
/// the deployment declares the isolated service identity only.
pub const PAPER_INPUT_WRITABLE: &str = "PAPER_INPUT_WRITABLE";
/// A paper account's env file may be read or written (or its access
/// re-granted) by a principal other than the isolated paper execd's own,
/// `SYSTEM` and `Administrators`, or is owned by one, or its security cannot be
/// read: not read (safety audit 4 LOW-3). The live execd's rule and check
/// (`live_config::LIVE_ENV_EXPOSED`, `env_file_private`), held at every open
/// where the deployment declares the isolated service identity — not only by
/// the install's step p — so a copy whose ACL was widened later is refused.
pub const PAPER_ENV_EXPOSED: &str = "PAPER_ENV_EXPOSED";

/// The principal this execd runs as, when the isolated service identity the
/// deployment declares is held ([`PAPER_IDENTITY_MISMATCH`]): its command line
/// names its own principal (`execd_sid`, the pipe's `--execd-sid`, rendered
/// from `identities.execd_sid`) and the runtime's (`runtime_sid`,
/// `--runtime-sid`) as `host_deployment.json` pins them (`pinned`, the live
/// execd's re-audit 1c rule), the two differ, and the process token is the
/// former — OS evidence, never the declaration. Why not, otherwise.
///
/// # Errors
///
/// No principal declared or pinned, the command line and the pin apart, the
/// two the same, the token unreadable, another principal, or a platform
/// without one.
pub fn paper_identity(
    execd_sid: Option<&str>,
    runtime_sid: Option<&str>,
    pinned: Option<&crate::cutover::PaperIdentityPin>,
) -> std::result::Result<String, String> {
    let (Some(execd_sid), Some(runtime_sid)) = (execd_sid, runtime_sid) else {
        return Err(
            "execd's own principal is not declared (--pipe, --runtime-sid, --execd-sid): the \
             isolated service identity cannot be held"
                .to_string(),
        );
    };
    if execd_sid == runtime_sid {
        return Err(format!(
            "--execd-sid is the runtime's principal ({runtime_sid}): nothing is isolated"
        ));
    }
    let pinned = pinned.ok_or_else(|| {
        "host_deployment.json pins no paper_identity: an isolated paper execd is held to the \
         deployment's pin (deploy init writes it while isolated_service_identity = true)"
            .to_string()
    })?;
    if execd_sid != pinned.execd_sid {
        return Err(format!(
            "--execd-sid ({execd_sid}) is not the execd_sid host_deployment.json pins ({})",
            pinned.execd_sid
        ));
    }
    if runtime_sid != pinned.runtime_sid {
        return Err(format!(
            "--runtime-sid ({runtime_sid}) is not the runtime_sid host_deployment.json pins \
             ({}): the control pipe would admit another principal",
            pinned.runtime_sid
        ));
    }
    #[cfg(windows)]
    {
        let running = stock_ipc::windows::process_user_sid(None)
            .map_err(|error| format!("this process's principal cannot be read: {error}"))?;
        if running == execd_sid {
            Ok(running)
        } else {
            Err(format!(
                "this process runs as {running}, not as execd's pinned principal \
                 ({execd_sid}): the isolated service identity is declared, not held - start it \
                 by its scheduled task, as that account"
            ))
        }
    }
    #[cfg(not(windows))]
    {
        Err("execd's principal is verified on Windows only".to_string())
    }
}
/// The env file could not be read (absent, unreadable).
pub const PAPER_ENV_MISSING: &str = "PAPER_ENV_MISSING";
/// The env file holds a key this process must not load (another KIS
/// namespace, a live-trading lock, an unknown `KIS_*` key, a repeated key,
/// `KIS_PAPER_ENV` other than `paper`): `stock_broker_kis::config`'s guard.
pub const PAPER_ENV_FORBIDDEN_KEY: &str = "PAPER_ENV_FORBIDDEN_KEY";
/// The env file is malformed, or a required key is blank or out of shape.
pub const PAPER_ENV_INVALID: &str = "PAPER_ENV_INVALID";
/// Two declared labels are one broker account (`CANO` and product code):
/// every label of it is disabled.
pub const PAPER_DUPLICATE_ACCOUNT: &str = "PAPER_DUPLICATE_ACCOUNT";
/// The broker service did not start.
pub const PAPER_SERVICE_START_FAILED: &str = "PAPER_SERVICE_START_FAILED";
/// The venue refused its configuration (`KisPaperVenue::new`, a symbol, the
/// calendar).
pub const PAPER_VENUE_REFUSED: &str = "PAPER_VENUE_REFUSED";
/// `[[paper]] submit = false` with something held (lead decision 2026-10-11:
/// sends off is the first boot's alone, the stop for a holding account is its
/// kill). Sends off stop protective exits too (check 5), so an account whose
/// own execd book holds anything is not opened with them off — the venue is
/// `DISABLED` with this code, Shadow opens; an opened venue whose broker
/// balance holds anything while sends are off states it among its degraded
/// reasons for an operator.
pub const PAPER_SUBMIT_OFF_WITH_HOLDINGS: &str = "PAPER_SUBMIT_OFF_WITH_HOLDINGS";

/// Why a declared paper venue was not opened: a `PAPER_*` code and a detail
/// naming paths and keys at most — never a value, never the account number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaperOpenRefused {
    /// The code (`PAPER_ENV_MISSING`, …).
    pub code: &'static str,
    /// What was refused, without a value.
    pub detail: String,
}

impl PaperOpenRefused {
    /// A refusal for `code`.
    pub fn new(code: &'static str, detail: impl Into<String>) -> PaperOpenRefused {
        PaperOpenRefused {
            code,
            detail: detail.into(),
        }
    }

    /// The env-file refusal `error` is (`PaperCredentials::load`): its
    /// variant, never its text, picks the code.
    pub fn of_env(error: &stock_broker_kis::error::KisError) -> PaperOpenRefused {
        use stock_broker_kis::error::KisError;
        let code = match error {
            KisError::EnvIo { .. } => PAPER_ENV_MISSING,
            KisError::BootRefused { .. } => PAPER_ENV_FORBIDDEN_KEY,
            _ => PAPER_ENV_INVALID,
        };
        PaperOpenRefused::new(code, error.to_string())
    }
}

impl std::fmt::Display for PaperOpenRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}

/// What opens a declared paper account's broker I/O: [`KisPaperOpener`] in
/// execd, a scripted broker in the goldens. [`ShadowExecd::open`] asks every
/// declared account's [`identify`](PaperBrokerOpener::identify) before it
/// opens any: one broker account declared under two labels disables both
/// before a broker service starts (each label's receipts would be the
/// other's candidates when an ambiguous send is matched).
pub trait PaperBrokerOpener {
    /// The broker account `declared` trades, as a fingerprint
    /// ([`paper_account_fingerprint`]) — never the account number itself.
    ///
    /// # Errors
    ///
    /// Why the venue cannot be opened, named without a value.
    fn identify(
        &mut self,
        declared: &PaperVenueDecl,
    ) -> std::result::Result<String, PaperOpenRefused>;

    /// Opens `declared`'s I/O.
    ///
    /// # Errors
    ///
    /// Why the venue cannot be opened, named without a value.
    fn open(&mut self, declared: &PaperVenueDecl)
    -> std::result::Result<PaperIo, PaperOpenRefused>;

    /// Drops whatever `identify` read for `declared`, which will not be
    /// opened.
    fn release(&mut self, _declared: &PaperVenueDecl) {}
}

/// An opener that refuses every declared venue with one code before
/// anything is read: execd's when the build or the deployment cannot hold
/// paper credentials ([`PAPER_ORDER_FEATURE_ABSENT`],
/// [`PAPER_ISOLATION_REQUIRED`]).
#[derive(Clone, Debug)]
pub struct RefusingPaperOpener(pub PaperOpenRefused);

impl PaperBrokerOpener for RefusingPaperOpener {
    fn identify(&mut self, _: &PaperVenueDecl) -> std::result::Result<String, PaperOpenRefused> {
        Err(self.0.clone())
    }

    fn open(&mut self, _: &PaperVenueDecl) -> std::result::Result<PaperIo, PaperOpenRefused> {
        Err(self.0.clone())
    }
}

/// Whether this build links the KIS paper order sender (stock-host feature
/// `kis-paper-order`).
pub const PAPER_ORDER_LINKED: bool = cfg!(feature = "kis-paper-order");

/// One declared paper account with the figures of the document execd's venue
/// takes beside it ([`ShadowConfig::paper_frame`]).
#[cfg(feature = "kis-paper-order")]
pub struct PaperFrame {
    /// The declaration.
    pub declared: PaperVenueDecl,
    /// The market's Shadow venue lot.
    pub lot_size: i64,
    /// The money scale of the market's Shadow account.
    pub money_scale: u8,
    /// The staleness tiers (`quote_max_age_ns` as the quote tolerance).
    pub stale: StaleThresholds,
    /// The market's calendar from the boot document.
    pub calendar: Arc<dyn MarketCalendar + Send + Sync>,
}

/// A broker account's fingerprint: the SHA-256 of `CANO` and the product
/// code under a fixed domain label, hex. Compared, never shown with its
/// inputs; nothing logs or stores the account number.
pub fn paper_account_fingerprint(cano: &str, product_code: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"stock-host.kis-paper-account.v1\0");
    hash.update(cano.as_bytes());
    hash.update(b"\0");
    hash.update(product_code.as_bytes());
    hex::encode(hash.finalize())
}

/// Execd's [`PaperBrokerOpener`]: the declared env file through
/// `PaperCredentials::load` (that path only — no process environment, no
/// `.env` search), then `PaperService::start` with the declared token cache,
/// refresh period, buying-power probe and notice backoff. A blank
/// `KIS_PAPER_HTS_ID` starts no notice session: the venue then reports its
/// notices as not connected and its account truth degraded. A build without
/// `kis-paper-order` ([`PAPER_ORDER_LINKED`]) refuses every venue with
/// [`PAPER_ORDER_FEATURE_ABSENT`] before reading anything. The isolated paper
/// execd's opener ([`KisPaperOpener::private_to`]) reads an env file only when
/// it is private to that execd's principal ([`PAPER_ENV_EXPOSED`]).
#[derive(Default)]
pub struct KisPaperOpener {
    /// Credentials read by `identify`, by account label, until `open`.
    read: BTreeMap<String, stock_broker_kis::config::PaperCredentials>,
    /// The principal an env file must be private to before it is read — the
    /// isolated paper execd's own, held ([`paper_identity`]); `None` where the
    /// deployment does not declare the isolation (the paper identity
    /// exemption: the env file is the runtime account's own).
    private_to: Option<String>,
}

impl KisPaperOpener {
    /// An opener that has read nothing yet.
    pub fn new() -> KisPaperOpener {
        KisPaperOpener::default()
    }

    /// The isolated paper execd's opener (safety audit 4 LOW-3): an env file
    /// that exists is read only when no principal but `execd_sid` — this
    /// process's own, held ([`paper_identity`]) — `SYSTEM` and
    /// `Administrators` may read it, write it or re-grant itself access, and
    /// its owner is one of them (`live_config::env_file_private`, the live
    /// execd's rule); otherwise its venue is `DISABLED` with
    /// [`PAPER_ENV_EXPOSED`]. A missing file stays [`PAPER_ENV_MISSING`].
    pub fn private_to(execd_sid: String) -> KisPaperOpener {
        KisPaperOpener {
            read: BTreeMap::new(),
            private_to: Some(execd_sid),
        }
    }

    fn credentials(
        &self,
        declared: &PaperVenueDecl,
    ) -> std::result::Result<stock_broker_kis::config::PaperCredentials, PaperOpenRefused> {
        if !PAPER_ORDER_LINKED {
            return Err(PaperOpenRefused::new(
                PAPER_ORDER_FEATURE_ABSENT,
                "this stock-execd was built without the kis-paper-order feature",
            ));
        }
        // A missing file is the loader's to name (PAPER_ENV_MISSING); one that
        // exists is read only when it is private to this principal.
        if let Some(execd_sid) = &self.private_to
            && declared.env_file.exists()
        {
            crate::live_config::env_file_private(&declared.env_file, execd_sid)
                .map_err(|why| PaperOpenRefused::new(PAPER_ENV_EXPOSED, why))?;
        }
        stock_broker_kis::config::PaperCredentials::load(&declared.env_file)
            .map_err(|error| PaperOpenRefused::of_env(&error))
    }
}

impl PaperBrokerOpener for KisPaperOpener {
    fn identify(
        &mut self,
        declared: &PaperVenueDecl,
    ) -> std::result::Result<String, PaperOpenRefused> {
        let credentials = self.credentials(declared)?;
        let account = credentials.account();
        let fingerprint =
            paper_account_fingerprint(account.cano().expose(), account.product_code());
        self.read.insert(declared.account_id.clone(), credentials);
        Ok(fingerprint)
    }

    fn open(
        &mut self,
        declared: &PaperVenueDecl,
    ) -> std::result::Result<PaperIo, PaperOpenRefused> {
        use stock_broker_kis::config::SubmitMode;
        use stock_broker_kis::net::service::{PaperService, ServiceConfig};

        let credentials = match self.read.remove(&declared.account_id) {
            Some(credentials) => credentials,
            None => self.credentials(declared)?,
        };
        let credentials = deployment_credentials(credentials, declared);
        let market = match declared.market {
            MarketId::Kr => stock_broker_kis::market::PaperMarket::Kr,
            MarketId::Us => stock_broker_kis::market::PaperMarket::Us,
        };
        let buying_power_probe = match &declared.buying_power_probe {
            Some((code, price)) => Some(
                stock_broker_kis::net::service::BuyingPowerProbe::parse(
                    market,
                    code,
                    *price,
                    declared.market.price_scale(),
                )
                .map_err(|error| PaperOpenRefused::new(PAPER_VENUE_REFUSED, error.to_string()))?,
            ),
            None => None,
        };
        let config = ServiceConfig {
            market,
            refresh_every: std::time::Duration::from_millis(declared.refresh_every_ms),
            buying_power_probe,
            notice_backoff: std::time::Duration::from_millis(declared.notice_backoff_ms),
        };
        let service =
            PaperService::start(&credentials, declared.token_cache_dir.as_deref(), config)
                .map_err(|error| {
                    PaperOpenRefused::new(PAPER_SERVICE_START_FAILED, error.to_string())
                })?;
        Ok(PaperIo {
            io: Box::new(service),
            submit_enabled: credentials.submit() == SubmitMode::Submit,
        })
    }

    fn release(&mut self, declared: &PaperVenueDecl) {
        self.read.remove(&declared.account_id);
    }
}

/// The credentials under the declaration's `[[paper]] submit` (SB-38): the
/// deployment decides whether orders leave; an env file that still states
/// `KIS_PAPER_SUBMIT` is warned about on execd's log and not read.
pub fn deployment_credentials(
    credentials: stock_broker_kis::config::PaperCredentials,
    declared: &PaperVenueDecl,
) -> stock_broker_kis::config::PaperCredentials {
    if credentials.env_submit_key_stated() {
        eprintln!(
            "paper venue {}: KIS_PAPER_SUBMIT in {} is ignored; deploy.toml [[paper]] submit = {} decides (SB-38)",
            declared.account_id,
            declared.env_file.display(),
            declared.submit
        );
    }
    credentials.with_deployment_submit(declared.submit)
}

const NO_PAPER_OPENER: &str =
    "shadow config declares paper venues: execd opens them with ShadowExecd::open";

/// The runner's book, validated.
#[derive(Clone, Debug)]
enum Quotes {
    Lake { root: PathBuf, buckets: u16 },
    Absent,
}

impl Quotes {
    /// The collector's book the file names; `None` for `NONE`.
    fn lake(&self) -> Result<Option<LakeQuotes>> {
        match self {
            Quotes::Lake { root, buckets } => {
                Ok(Some(LakeQuotes::with_buckets(root.clone(), *buckets)?))
            }
            Quotes::Absent => Ok(None),
        }
    }

    /// The source the runner reads.
    fn source(&self) -> Result<Box<dyn QuoteSource>> {
        Ok(match self.lake()? {
            Some(book) => Box::new(book),
            None => Box::new(NoQuotes),
        })
    }
}

// ── the validated config ─────────────────────────────────────────────────────

/// One account, as both processes open it.
#[derive(Clone, Debug)]
struct Account {
    key: AccountKey,
    opening: Money,
    fees: FeeSchedule,
}

/// One instrument of the universe.
#[derive(Clone, Debug)]
struct Instrument {
    id: InstrumentId,
    symbol: VenueSymbol,
    /// A US instrument's exchange.
    exchange: Option<UsExchange>,
}

/// A daily backfill, less its last day (module doc, "Derived, not stated").
#[derive(Clone, Debug)]
struct DailyHistoryConfig {
    market: MarketId,
    route: String,
    provider: ProviderId,
    ingest: IngestClock,
    from: NaiveDate,
}

/// Everything a market's venue is declared with, less its session end.
#[derive(Clone, Debug)]
struct VenueConfig {
    market: MarketId,
    fees: FeeSchedule,
    stress: StressProfile,
    versions: ModelVersions,
    routing: OrderRouting,
    decision_latency_ns: i64,
    submit_latency_ns: i64,
    lot_size: i64,
    s1_buckets: u16,
}

/// [`ShadowConfig::daily_history_reader`]: the backfill and the calendar it
/// reads the days on.
pub struct DailyHistoryReader {
    /// The backfill, for the caller's instruments.
    pub backfill: LakeDailyBackfill,
    /// The boot calendar of the market.
    pub calendar: Arc<dyn MarketCalendar + Send + Sync>,
    /// The first trading date the deployment's history reads.
    pub from: NaiveDate,
}

/// A loaded, validated `shadow_config.v1` (module doc).
#[derive(Clone)]
pub struct ShadowConfig {
    sha256: String,
    /// The boot document's bytes and the digest they are pinned to.
    boot_bytes: Vec<u8>,
    boot_sha256: String,
    queue_capacity: usize,
    /// The boot document's calendar of every account's market.
    calendars: BTreeMap<&'static str, Arc<dyn MarketCalendar + Send + Sync>>,
    /// The boot calendar's provisional KR days (`calendar.kr.provisional_days`).
    kr_provisional: BTreeSet<NaiveDate>,
    lake_root: PathBuf,
    quote_max_age_ns: i64,
    stale: StaleThresholds,
    accounts: Vec<Account>,
    instruments: Vec<Instrument>,
    feeds: Vec<LakeFeed>,
    tails: Vec<TailFeed>,
    daily_feeds: Vec<DailyFeed>,
    history: Vec<LakeFeed>,
    daily_history: Vec<DailyHistoryConfig>,
    bar_lanes: Option<LaneDeclaration>,
    derivations: Derivations,
    trial: TrialProvenance,
    quotes: Quotes,
    /// The gate preview's interval, ns; `None` = off (module doc, "The gate
    /// preview").
    gate_preview_every_ns: Option<i64>,
    /// Per market, the session the deploy resolved the universe through (module doc, "The
    /// universe's session").
    /// Keyed by market code (`MarketId` is not `Ord`).
    universe_as_of: BTreeMap<&'static str, NaiveDate>,
    /// The planning pass's selection (module doc, "The planning pass").
    resting: RestingPolicy,
    /// The daily loss limit, ppm (`runner.daily_loss_limit_pct`).
    daily_loss_ppm: i64,
    /// One per market, in market order.
    venues: Vec<VenueConfig>,
    /// The paper venues (module doc, "Paper venues"), as declared.
    paper: Vec<PaperVenueDecl>,
    /// The live accounts (`crate::live_config`), as declared.
    live: Vec<crate::live_config::LiveVenueDecl>,
}

impl core::fmt::Debug for ShadowConfig {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ShadowConfig")
            .field("sha256", &self.sha256)
            .field("accounts", &self.accounts)
            .field("instruments", &self.instruments)
            .field("quote_max_age_ns", &self.quote_max_age_ns)
            .finish_non_exhaustive()
    }
}

fn refuse(reason: &'static str) -> HostError {
    HostError::Contract(reason)
}

/// The instruments a market's daily feed and daily backfill read: the
/// market's `instruments[]` — the universe `deploy init` fixed — and its
/// benchmark, which the gate reads like any daily lane ("Benchmarks": context,
/// not universe). Nothing else the lake holds for the market is read
/// (`lake_daily.rs`, "The universe").
fn daily_universe(
    instruments: &[Instrument],
    benchmarks: &[(MarketId, String)],
    boards: &[(MarketId, String, String)],
    market: MarketId,
) -> BTreeSet<String> {
    instruments
        .iter()
        .filter(|instrument| instrument.symbol.market() == market)
        .map(|instrument| instrument.id.as_str().to_owned())
        .chain(
            benchmarks
                .iter()
                .filter(|(held, _)| *held == market)
                .map(|(_, id)| id.clone()),
        )
        // SB-56: each board's benchmark, read like the market's.
        .chain(
            boards
                .iter()
                .filter(|(held, _, _)| *held == market)
                .map(|(_, _, id)| id.clone()),
        )
        .collect()
}

fn composition(error: impl core::fmt::Display) -> HostError {
    HostError::Composition(error.to_string())
}

fn local_date(market: MarketId, at_ns: i64) -> NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

/// The schedule `version` names for `market`, when this build carries it.
fn fee_schedule(market: MarketId, version: &str) -> Result<FeeSchedule> {
    let schedule = match market {
        MarketId::Kr => KrCostModel::default_2026().map(FeeSchedule::Kr),
        MarketId::Us => UsCostModel::default_2026().map(FeeSchedule::Us),
    }
    .map_err(composition)?;
    if fee_version(&schedule) != version {
        return Err(refuse(
            "shadow config: fee_schedule names no schedule this build carries for the account's market",
        ));
    }
    Ok(schedule)
}

fn fee_version(schedule: &FeeSchedule) -> &str {
    match schedule {
        FeeSchedule::Kr(model) => model.version().as_str(),
        FeeSchedule::Us(model) => model.version().as_str(),
    }
}

fn provider(id: String) -> Result<ProviderId> {
    ProviderId::new(id).map_err(|_| refuse("shadow config: a provider id is blank"))
}

/// The venue's stress profile, when every figure is one.
fn stress_profile(declared: &StressDecl) -> Option<StressProfile> {
    StressProfile::new(
        Ppm::new(declared.spread_mult_ppm).ok()?,
        Ppm::new(declared.liquidity_div_ppm).ok()?,
        Ppm::new(declared.latency_mult_ppm).ok()?,
        Ppm::new(declared.adverse_move_ppm).ok()?,
    )
    .ok()
}

/// Whether the boot binds `route` to `capability` on a market of `markets`.
fn binds(
    bindings: &[CapabilityBinding],
    route: &str,
    capability: &str,
    markets: &BTreeSet<&'static str>,
) -> bool {
    bindings.iter().any(|binding| {
        binding.route == route
            && binding.capability == capability
            && markets.contains(binding.market.code())
    })
}

/// A venue as declared, less its fee schedule (its account's) and session end.
struct DeclaredVenue {
    market: MarketId,
    fee_schedule: Option<String>,
    stress: StressProfile,
    routing: OrderRouting,
    decision_latency_ns: i64,
    submit_latency_ns: i64,
    lot_size: i64,
    s1_buckets: u16,
}

/// Validates one venue declaration (module doc, "Validated at load").
fn declared_venue(venue: VenueDecl) -> Result<DeclaredVenue> {
    if venue.lot_size < 1 {
        return Err(refuse(
            "shadow config: venue.lot_size must be at least one share",
        ));
    }
    if venue.decision_latency_ns < 0 || venue.submit_latency_ns < 0 {
        return Err(refuse(
            "shadow config: venue latencies must not be negative",
        ));
    }
    let stress = stress_profile(&venue.stress).ok_or_else(|| {
        refuse(
            "shadow config: venue.stress is not a stress profile (multipliers at least 1,000,000 ppm, nothing negative)",
        )
    })?;
    let book = || refuse("shadow config: venue.routing must name the shadow book");
    let routing = match venue.market {
        MarketId::Kr => OrderRouting::Kr(
            KrOrderRouting::new(venue.routing.cano, venue.routing.account_product_code)
                .map_err(|_| book())?,
        ),
        MarketId::Us => OrderRouting::Us(
            UsOrderRouting::new(venue.routing.cano, venue.routing.account_product_code)
                .map_err(|_| book())?,
        ),
    };
    if venue.s1_buckets == 0 || venue.s1_buckets > MAX_BUCKETS {
        return Err(refuse(
            "shadow config: venue.s1_buckets is outside 1..=MAX_BUCKETS",
        ));
    }
    Ok(DeclaredVenue {
        market: venue.market,
        fee_schedule: venue.fee_schedule,
        stress,
        routing,
        decision_latency_ns: venue.decision_latency_ns,
        submit_latency_ns: venue.submit_latency_ns,
        lot_size: venue.lot_size,
        s1_buckets: venue.s1_buckets,
    })
}

/// Every market's daily backfill, one after another: one store, each
/// instrument of one market.
struct DailyBackfills(Vec<LakeDailyBackfill>);

impl DailyBackfill for DailyBackfills {
    fn read_as_of_generations(&mut self, reads: crate::composition::lake_daily::AsOfReads) -> bool {
        for backfill in &mut self.0 {
            backfill.read_as_of_generations(reads.clone());
        }
        !self.0.is_empty()
    }

    fn backfill(&mut self, bars: &mut BarStore, until_ns: i64) -> Result<usize> {
        let mut admitted = 0;
        for backfill in &mut self.0 {
            admitted += backfill.backfill(bars, until_ns)?;
        }
        Ok(admitted)
    }

    /// Each market's warmup, each restated on its own — the markets at once when they can be
    /// (`lake_daily::warm_markets`, DESK-1101 P3-4).
    fn warm(&mut self, bars: &mut BarStore, until_ns: i64, now_ns: i64) -> Result<DailyWarmup> {
        crate::composition::lake_daily::warm_markets(&mut self.0, bars, until_ns, now_ns)
    }
}

impl ShadowConfig {
    /// Reads the document at `path`, refuses it unless its bytes hash to
    /// `sha256`, and validates it (module doc, "Validated at load"). Nothing
    /// is opened but the document, the boot document and the lake root's
    /// metadata.
    pub fn load(path: &Path, sha256: &str) -> Result<ShadowConfig> {
        Self::load_with(path, sha256, &|boot: &Path| std::fs::read(boot))
    }

    /// [`ShadowConfig::load`] of a staged deployment (`deploy init --stage`): the document at
    /// `path` names the boot document where it will be promoted to, which is not written yet;
    /// `boot_bytes` are the staged boot document's, held to the pin all the same.
    pub fn load_staged(path: &Path, sha256: &str, boot_bytes: &[u8]) -> Result<ShadowConfig> {
        Self::load_with(path, sha256, &|_: &Path| Ok(boot_bytes.to_vec()))
    }

    fn load_with(
        path: &Path,
        sha256: &str,
        read_boot: &dyn Fn(&Path) -> std::io::Result<Vec<u8>>,
    ) -> Result<ShadowConfig> {
        let bytes = std::fs::read(path)?;
        if digest(&bytes) != sha256 {
            return Err(refuse("shadow config digest mismatch"));
        }
        let document: Document = serde_json::from_slice(&bytes)?;
        if document.schema != SHADOW_CONFIG_SCHEMA {
            return Err(refuse("shadow config: schema is not shadow_config.v1"));
        }

        // The boot document, under its own pin.
        if !document.boot.path.is_absolute() {
            return Err(refuse("shadow config: boot.path must be absolute"));
        }
        let boot_bytes = read_boot(&document.boot.path)?;
        let boot = BootInputs::load(&boot_bytes, &document.boot.sha256).map_err(composition)?;
        if boot.config().mode != ExecutionMode::Shadow {
            return Err(refuse(
                "shadow config: the boot document is not a SHADOW composition",
            ));
        }
        let queue_capacity = boot.config().queue_capacity;
        let bindings = boot.config().bindings.clone();
        let kr_provisional = boot.kr_provisional_days().clone();

        if !document.lake_root.is_absolute() || !document.lake_root.is_dir() {
            return Err(refuse(
                "shadow config: lake_root must be an absolute path to a directory",
            ));
        }
        let stale = StaleThresholds::lifecycle_17(document.quote_max_age_ns)
            .map_err(|_| refuse("shadow config: quote_max_age_ns must be positive"))?;

        // The venues, less their fee schedules (their accounts') and
        // session ends.
        let mut declared_venues: Vec<DeclaredVenue> = Vec::new();
        for venue in document.venue.into_vec() {
            let venue = declared_venue(venue)?;
            if declared_venues
                .iter()
                .any(|held| held.market == venue.market)
            {
                return Err(refuse("shadow config: one venue per market"));
            }
            declared_venues.push(venue);
        }
        if declared_venues.is_empty() {
            return Err(refuse("shadow config: venue must name at least one venue"));
        }
        declared_venues.sort_by_key(|venue| venue.market.code());
        let venue_markets: BTreeSet<&'static str> = declared_venues
            .iter()
            .map(|venue| venue.market.code())
            .collect();

        // The Shadow accounts: none in a deployment that trades its broker accounts alone
        // (owner 2026-10-21); research and replay rigs still declare them.
        let mut accounts = Vec::with_capacity(document.accounts.len());
        let mut markets = BTreeSet::new();
        for declared in document.accounts {
            let key = AccountKey::new(declared.account_id, declared.market)
                .map_err(|_| refuse("shadow config: an account id is blank"))?;
            if !venue_markets.contains(declared.market.code()) {
                return Err(refuse(
                    "shadow config: every account trades the market of a venue",
                ));
            }
            if !markets.insert(declared.market.code()) {
                return Err(refuse("shadow config: one account per market"));
            }
            ShadowAccountConfig::new()
                .with_account(key.account_id(), declared.opening_cash)
                .map_err(|_| refuse("shadow config: an account opens with negative cash"))?;
            accounts.push(Account {
                fees: fee_schedule(declared.market, &declared.fee_schedule)?,
                key,
                opening: declared.opening_cash,
            });
        }
        if accounts
            .iter()
            .map(|account| account.key.account_id())
            .collect::<BTreeSet<_>>()
            .len()
            != accounts.len()
        {
            return Err(refuse("shadow config: an account id is declared twice"));
        }
        let paper = validated_paper(document.paper, &accounts, &venue_markets)?;
        // The live accounts (`crate::live_config`): their labels no Shadow or
        // paper account's, their fee schedules ones this build carries.
        let taken: BTreeSet<String> = accounts
            .iter()
            .map(|account| account.key.account_id().to_owned())
            .chain(paper.iter().map(|paper| paper.account_id.clone()))
            .collect();
        let live = crate::live_config::validated_live(document.live, &taken, &venue_markets)?;
        for declared in &live {
            fee_schedule(declared.market, &declared.fee_schedule)?;
        }
        // The markets traded are every account's — paper and live too (owner 2026-10-21, Shadow
        // removed): a feed, a tail, a daily feed or a benchmark is of one of them.
        for declared in &paper {
            markets.insert(declared.market.code());
        }
        for declared in &live {
            markets.insert(declared.market.code());
        }
        let mut venues = Vec::with_capacity(declared_venues.len());
        for venue in declared_venues {
            let fees = match accounts
                .iter()
                .find(|account| account.key.market() == venue.market)
            {
                Some(account) => account.fees.clone(),
                None => fee_schedule(
                    venue.market,
                    venue.fee_schedule.as_deref().ok_or_else(|| {
                        refuse(
                            "shadow config: a venue whose market has no Shadow account names its fee_schedule",
                        )
                    })?,
                )?,
            };
            let versions = ModelVersions::new(REALISTIC_FILL_RULE_ID, fee_version(&fees))
                .map_err(composition)?;
            venues.push(VenueConfig {
                market: venue.market,
                fees,
                stress: venue.stress,
                versions,
                routing: venue.routing,
                decision_latency_ns: venue.decision_latency_ns,
                submit_latency_ns: venue.submit_latency_ns,
                lot_size: venue.lot_size,
                s1_buckets: venue.s1_buckets,
            });
        }

        // The universe the venues trade.
        if document.instruments.is_empty() {
            return Err(refuse(
                "shadow config: instruments must name the universe the venues trade",
            ));
        }
        let mut instruments = Vec::with_capacity(document.instruments.len());
        let mut seen = BTreeSet::new();
        for declared in document.instruments {
            let id = InstrumentId::new(declared.instrument_id)
                .map_err(|_| refuse("shadow config: an instrument id is blank"))?;
            if !seen.insert(id.as_str().to_owned()) {
                return Err(refuse("shadow config: an instrument is declared twice"));
            }
            let market = declared.venue_symbol.market();
            if !venue_markets.contains(market.code()) {
                return Err(refuse(
                    "shadow config: every venue symbol is of a venue's market",
                ));
            }
            match (market, declared.exchange) {
                (MarketId::Us, None) => {
                    return Err(refuse(
                        "shadow config: a US instrument names the exchange its orders route to",
                    ));
                }
                (MarketId::Kr, Some(_)) => {
                    return Err(refuse(
                        "shadow config: only a US instrument names an exchange (KR orders route to KRX)",
                    ));
                }
                _ => {}
            }
            instruments.push(Instrument {
                id,
                symbol: declared.venue_symbol,
                exchange: declared.exchange,
            });
        }

        // The runner's sources.
        let runner = document.runner;
        let lake_feed = |declared: LakeFeedDecl| -> Result<LakeFeed> {
            if declared.partition.trim().is_empty() {
                return Err(refuse("shadow config: a lake feed names no partition"));
            }
            if !binds(&bindings, &declared.route, PRINTS, &markets) {
                return Err(refuse(
                    "shadow config: a lake feed's route binds no OHLCV.S1 of an account's market",
                ));
            }
            Ok(LakeFeed {
                partition: declared.partition,
                route: declared.route,
                provider: provider(declared.provider)?,
                ingest: declared.ingest.clock(),
            })
        };
        let mut feeds = Vec::new();
        let mut tails: Vec<TailFeed> = Vec::new();
        for declared in runner.feeds {
            match declared {
                FeedDecl::Replay {
                    partition,
                    route,
                    provider,
                    ingest,
                } => feeds.push(lake_feed(LakeFeedDecl {
                    partition,
                    route,
                    provider,
                    ingest,
                })?),
                FeedDecl::Tail {
                    market,
                    route,
                    provider: id,
                    timeframe,
                } => {
                    let timeframe = timeframe.unwrap_or(Timeframe::S1);
                    if !markets.contains(market.code()) {
                        return Err(refuse("shadow config: a tail's market has no account"));
                    }
                    let capability = match timeframe {
                        Timeframe::S1 => PRINTS,
                        Timeframe::M1 => MINUTES,
                        _ => {
                            return Err(refuse(
                                "shadow config: a tail follows an S1 or an M1 tape",
                            ));
                        }
                    };
                    if tails
                        .iter()
                        .any(|tail| tail.market == market && tail.timeframe == timeframe)
                    {
                        return Err(refuse("shadow config: one tail per market and tape"));
                    }
                    if !binds(
                        &bindings,
                        &route,
                        capability,
                        &BTreeSet::from([market.code()]),
                    ) {
                        return Err(refuse(match timeframe {
                            Timeframe::M1 => {
                                "shadow config: a tail's route binds no OHLCV.M1 of its market"
                            }
                            _ => "shadow config: a tail's route binds no OHLCV.S1 of its market",
                        }));
                    }
                    tails.push(TailFeed {
                        market,
                        route,
                        provider: provider(id)?,
                        timeframe,
                    });
                }
            }
        }
        if feeds
            .iter()
            .any(|feed| tails.iter().any(|tail| tail.route == feed.route))
        {
            return Err(refuse(
                "shadow config: a REPLAY feed replays the route a TAIL follows",
            ));
        }
        let history = runner
            .history
            .into_iter()
            .map(lake_feed)
            .collect::<Result<Vec<_>>>()?;
        let mut daily_feeds = Vec::with_capacity(runner.daily_feeds.len());
        let mut daily_markets = BTreeSet::new();
        for declared in runner.daily_feeds {
            if !markets.contains(declared.market.code()) {
                return Err(refuse(
                    "shadow config: a daily feed's market has no account",
                ));
            }
            if !daily_markets.insert(declared.market.code()) {
                return Err(refuse("shadow config: one daily feed per market"));
            }
            if !binds(
                &bindings,
                &declared.route,
                DAILY,
                &BTreeSet::from([declared.market.code()]),
            ) {
                return Err(refuse(
                    "shadow config: a daily feed's route binds no OHLCV.D1 of its market",
                ));
            }
            // The instruments are the market's universe and its benchmark,
            // stated once the benchmarks are read (below).
            daily_feeds.push(DailyFeed {
                market: declared.market,
                route: declared.route,
                provider: provider(declared.provider)?,
                ingest: declared.ingest.clock(),
                instruments: BTreeSet::new(),
            });
        }
        let mut daily_history: Vec<DailyHistoryConfig> = Vec::new();
        for declared in runner
            .daily_history
            .map(OneOrMany::into_vec)
            .unwrap_or_default()
        {
            if !markets.contains(declared.market.code()) {
                return Err(refuse(
                    "shadow config: daily_history's market has no account",
                ));
            }
            if daily_history
                .iter()
                .any(|held| held.market == declared.market)
            {
                return Err(refuse("shadow config: one daily_history per market"));
            }
            if !binds(
                &bindings,
                &declared.route,
                DAILY,
                &BTreeSet::from([declared.market.code()]),
            ) {
                return Err(refuse(
                    "shadow config: daily_history's route binds no OHLCV.D1 of its market",
                ));
            }
            daily_history.push(DailyHistoryConfig {
                market: declared.market,
                route: declared.route,
                provider: provider(declared.provider)?,
                ingest: declared.ingest.clock(),
                from: declared.from,
            });
        }
        let bar_lanes = match runner.bar_lanes {
            None => None,
            Some(lanes) => {
                let sources = match lanes.source {
                    None => Vec::new(),
                    Some(LaneSourceDecl::All(tape)) => MarketId::ALL
                        .into_iter()
                        .map(|market| (market, tape))
                        .collect(),
                    Some(LaneSourceDecl::ByMarket(sources)) => {
                        let mut named = Vec::with_capacity(sources.len());
                        for (code, tape) in sources {
                            let market = MarketId::from_code(&code).map_err(|_| {
                                refuse(
                                    "shadow config: bar_lanes.source names a market that is \
                                     not KR or US",
                                )
                            })?;
                            named.push((market, tape));
                        }
                        named
                    }
                };
                Some(LaneDeclaration {
                    timeframes: lanes.timeframes,
                    policy: lanes.session_policy.policy(),
                    sources,
                })
            }
        };
        let mut facts: Vec<&'static str> = Vec::with_capacity(runner.derivations.facts.len());
        for name in &runner.derivations.facts {
            let known = DERIVED_CAPABILITIES
                .iter()
                .chain(derive_acc::DERIVED_CAPABILITIES.iter())
                .chain(crate::composition::derive_regime::DERIVED_CAPABILITIES.iter())
                .copied()
                .find(|capability| *capability == name.as_str())
                .ok_or_else(|| {
                    refuse(
                        "shadow config: derivations.facts names a capability the host does not derive",
                    )
                })?;
            if facts.contains(&known) {
                return Err(refuse(
                    "shadow config: derivations.facts names a capability twice",
                ));
            }
            facts.push(known);
        }
        if runner.derivations.tape_from_ns < 0 {
            return Err(refuse(
                "shadow config: derivations.tape_from_ns is not an instant",
            ));
        }
        let grades = derive_acc::ACC_INPUT_CAPABILITIES
            .iter()
            .any(|capability| facts.contains(capability));
        match &runner.derivations.acc_inputs {
            None if grades => {
                return Err(refuse(
                    "shadow config: derivations.acc_inputs is required when HIDDEN_GEM.GRADE or \
                     THESIS.INVALIDATION is derived",
                ));
            }
            Some(dir) if !dir.is_absolute() => {
                return Err(refuse(
                    "shadow config: derivations.acc_inputs must be an absolute path",
                ));
            }
            _ => {}
        }
        if runner
            .derivations
            .analysis_lake
            .as_ref()
            .is_some_and(|dir| !dir.is_absolute())
        {
            return Err(refuse(
                "shadow config: derivations.analysis_lake must be an absolute path",
            ));
        }
        if runner
            .derivations
            .features_lake
            .as_ref()
            .is_some_and(|dir| !dir.is_absolute())
        {
            return Err(refuse(
                "shadow config: derivations.features_lake must be an absolute path",
            ));
        }
        let regime_basis = match runner.derivations.regime_basis {
            None => None,
            Some(decl) => Some(
                RegimeBasisTable::from_value(&decl.table, &decl.sha256).map_err(|error| {
                    composition(format!("shadow config: derivations.regime_basis: {error}"))
                })?,
            ),
        };
        let setup_priority = match runner.derivations.setup_priority {
            None => None,
            Some(decl) => Some(
                SetupPriorityTable::from_value(&decl.table, &decl.sha256).map_err(|error| {
                    composition(format!(
                        "shadow config: derivations.setup_priority: {error}"
                    ))
                })?,
            ),
        };
        let derivations = Derivations {
            weekly_from_daily: runner.derivations.weekly_from_daily,
            facts,
            tape_from_ns: runner.derivations.tape_from_ns,
            benchmarks: runner
                .derivations
                .benchmarks
                .into_iter()
                .map(|benchmark| (benchmark.market, benchmark.instrument_id))
                .collect(),
            board_benchmarks: runner
                .derivations
                .board_benchmarks
                .into_iter()
                .map(|board| (board.market, board.board, board.instrument_id))
                .collect(),
            acc_inputs: runner.derivations.acc_inputs,
            analysis_lake: runner.derivations.analysis_lake,
            features_lake: runner.derivations.features_lake,
            regime_basis,
            setup_priority,
            // The runtime names its state directory (`local.rs`).
            regular_cache: None,
        };
        for feed in &mut daily_feeds {
            feed.instruments = daily_universe(
                &instruments,
                &derivations.benchmarks,
                &derivations.board_benchmarks,
                feed.market,
            );
        }
        let axes = runner.trial;
        if [
            &axes.universe_snapshot,
            &axes.corporate_action_revision,
            &axes.preregistered_change_axis,
        ]
        .iter()
        .any(|axis| axis.trim().is_empty())
        {
            return Err(refuse("shadow config: every runner.trial axis is stated"));
        }
        let trial = TrialProvenance {
            universe_snapshot: axes.universe_snapshot,
            corporate_action_revision: axes.corporate_action_revision,
            execution_model_version: REALISTIC_FILL_RULE_ID.to_owned(),
            preregistered_change_axis: axes.preregistered_change_axis,
        };
        let quotes = match runner.quotes {
            QuotesDecl::Lake { lake_root, buckets } => {
                if !lake_root.is_absolute() || !lake_root.is_dir() {
                    return Err(refuse(
                        "shadow config: runner.quotes.lake_root must be an absolute path to a directory",
                    ));
                }
                if buckets == 0 || buckets > MAX_BUCKETS {
                    return Err(refuse(
                        "shadow config: runner.quotes.buckets is outside 1..=MAX_BUCKETS",
                    ));
                }
                Quotes::Lake {
                    root: lake_root,
                    buckets,
                }
            }
            QuotesDecl::Absent {} => Quotes::Absent,
        };
        let mut universe_as_of = BTreeMap::new();
        for (code, day) in &runner.universe_as_of {
            let market = match code.as_str() {
                "KR" => MarketId::Kr,
                "US" => MarketId::Us,
                _ => {
                    return Err(refuse(
                        "shadow config: runner.universe_as_of names a market other than KR or US",
                    ));
                }
            };
            universe_as_of.insert(market.code(), *day);
        }
        let grades: Vec<String> = match &runner.entry_grades {
            None => crate::composition::plan::ENTRY_GRADES
                .iter()
                .map(|grade| (*grade).to_owned())
                .collect(),
            Some(grades) => grades.clone(),
        };
        let defaults = RestingPolicy::default();
        let (plan_per_sector, resting_per_sector) = runner.resting.as_ref().map_or(
            (defaults.plan_per_sector, defaults.resting_per_sector),
            |decl| (decl.plan_per_sector, decl.resting_per_sector),
        );
        let pre_open = match &runner.pre_open {
            None => crate::composition::runner::PreOpenPolicy::default(),
            Some(decl) => decl
                .policy()
                .map_err(|why| composition(format!("shadow config: {why}")))?,
        };
        let earnings = match &runner.earnings {
            None => stock_strategy::playbook::earnings::EarningsPolicy::default(),
            Some(decl) => decl
                .policy()
                .map_err(|why| composition(format!("shadow config: {why}")))?,
        };
        let resting = RestingPolicy::new(grades, plan_per_sector, resting_per_sector)
            .map_err(|why| composition(format!("shadow config: {why}")))?
            .with_pre_open(pre_open)
            .with_earnings(earnings);
        let daily_loss_ppm = match runner.daily_loss_limit_pct {
            None => crate::composition::runner::DAILY_LOSS_LIMIT_PPM,
            Some(pct) if pct <= 100 => i64::from(pct) * 10_000,
            Some(_) => {
                return Err(refuse(
                    "shadow config: runner.daily_loss_limit_pct is a percent, 0..=100",
                ));
            }
        };
        let gate_preview_every_ns = match runner.gate_preview_every_s {
            None => Some(PREVIEW_EVERY_NS),
            Some(0) => None,
            Some(seconds) if (1..=GATE_PREVIEW_MAX_S).contains(&seconds) => {
                Some(seconds * 1_000_000_000)
            }
            Some(_) => {
                return Err(refuse(
                    "shadow config: runner.gate_preview_every_s is outside 0..=3600 (0 = off)",
                ));
            }
        };

        // Common truth, assembled once as the runner assembles it: a lane,
        // roll-up or derivation it cannot run is refused before a database
        // opens. Its calendars are the boot table both processes read.
        let mut truth = RuntimeComposition::new(
            boot,
            Time {
                monotonic_ns: 0,
                unix_ns: 0,
            },
        )
        .map_err(composition)?;
        if let Some(lanes) = &bar_lanes {
            truth = truth
                .with_bar_lanes_by_market(&lanes.timeframes, lanes.policy, &lanes.sources)
                .map_err(composition)?;
        }
        if derivations.weekly_from_daily {
            truth = truth.with_weekly_from_daily().map_err(composition)?;
        }
        if !derivations.facts.is_empty() {
            truth = truth
                .with_derived_facts(&derivations.facts)
                .map_err(composition)?;
        }
        // A benchmark is of a market an account trades; every market deriving
        // the gate names one (module doc, "Benchmarks").
        if derivations
            .benchmarks
            .iter()
            .any(|(market, _)| !markets.contains(market.code()))
        {
            return Err(refuse(
                "shadow config: a benchmark names a market no account trades",
            ));
        }
        // SB-56: a board benchmark is of a traded market, one per board, and context — never
        // an `instruments` entry (module doc, "Benchmarks").
        for (index, (market, board, id)) in derivations.board_benchmarks.iter().enumerate() {
            if !markets.contains(market.code()) {
                return Err(refuse(
                    "shadow config: a board benchmark names a market no account trades",
                ));
            }
            if derivations.board_benchmarks[..index]
                .iter()
                .any(|(held, named, _)| held == market && named == board)
            {
                return Err(refuse("shadow config: a board names two benchmarks"));
            }
            if instruments
                .iter()
                .any(|instrument| instrument.id.as_str() == id.as_str())
            {
                return Err(refuse(
                    "shadow config: a board benchmark is an instruments entry",
                ));
            }
        }
        let routed = truth
            .derived_routes()
            .into_iter()
            .filter(|route| route.capability.as_str() == derive_acc::BENCHMARK_GATE)
            .map(|route| route.market.code())
            .collect();
        BenchmarkGate::new(&routed, &derivations.benchmarks).map_err(composition)?;
        // A calendar for every account's market — paper and live too (Shadow removed).
        let calendars = accounts
            .iter()
            .map(|account| account.key.market())
            .chain(paper.iter().map(|declared| declared.market))
            .chain(live.iter().map(|declared| declared.market))
            .map(|market| (market.code(), truth.calendar_handle(market)))
            .collect();

        Ok(ShadowConfig {
            sha256: sha256.to_owned(),
            boot_bytes,
            boot_sha256: document.boot.sha256,
            queue_capacity,
            calendars,
            kr_provisional,
            lake_root: document.lake_root,
            quote_max_age_ns: document.quote_max_age_ns,
            stale,
            accounts,
            instruments,
            feeds,
            tails,
            daily_feeds,
            history,
            daily_history,
            bar_lanes,
            derivations,
            trial,
            quotes,
            gate_preview_every_ns,
            universe_as_of,
            resting,
            daily_loss_ppm,
            venues,
            paper,
            live,
        })
    }

    /// The paper venues the deployment declares (module doc, "Paper
    /// venues"); empty for a Shadow-only deployment.
    pub fn paper_venues(&self) -> &[PaperVenueDecl] {
        &self.paper
    }

    /// The live accounts the deployment declares (`crate::live_config`);
    /// empty without `[[live]]`.
    pub fn live_venues(&self) -> &[crate::live_config::LiveVenueDecl] {
        &self.live
    }

    /// The deployment's quote tolerance, ns: the age past which the runner's
    /// gates call a book unusable and preflight check 13 refuses it
    /// (`RunnerConfig::quote_max_age_ns`) — the desk's order preview holds a
    /// market buy's reservation quote to the same (§9-3).
    pub fn quote_max_age_ns(&self) -> i64 {
        self.quote_max_age_ns
    }

    /// The fee schedule an order of `account_id` is charged at — the one each
    /// venue books its fills with: a Shadow account's declared schedule, a
    /// paper account's contest cost schedule
    /// (`execution::kis_venue::PaperCostSchedule`), a live account's declared
    /// schedule. `None` = the deployment declares no such account, or a
    /// schedule this build does not carry (the desk's order preview, §9-6).
    pub fn order_fees(&self, account_id: &str) -> Option<FeeSchedule> {
        if let Some(account) = self
            .accounts
            .iter()
            .find(|a| a.key.account_id() == account_id)
        {
            return Some(account.fees.clone());
        }
        if let Some(paper) = self.paper.iter().find(|p| p.account_id == account_id) {
            return paper_costs(paper)
                .ok()
                .map(|schedule| schedule.schedule().clone());
        }
        self.live
            .iter()
            .find(|l| l.account_id == account_id)
            .and_then(|l| fee_schedule(l.market, &l.fee_schedule).ok())
    }

    /// What a live execd builds `declared`'s venue over: its fee schedule, its
    /// market's Shadow venue lot and the market's instruments with their
    /// symbols (`crate::live_config::open_live_venues`).
    ///
    /// # Errors
    ///
    /// A fee schedule this build does not carry, a market without a Shadow
    /// venue.
    pub fn live_inputs(
        &self,
        declared: &crate::live_config::LiveVenueDecl,
    ) -> Result<crate::live_config::LiveVenueInputs> {
        let lot_size = self
            .venues
            .iter()
            .find(|venue| venue.market == declared.market)
            .map(|venue| venue.lot_size)
            .ok_or_else(|| refuse("shadow config: a live account's market has no Shadow venue"))?;
        Ok(crate::live_config::LiveVenueInputs {
            fees: fee_schedule(declared.market, &declared.fee_schedule)?,
            lot_size,
            symbols: self
                .instruments
                .iter()
                .filter(|instrument| instrument.symbol.market() == declared.market)
                .map(|instrument| (instrument.id.clone(), instrument.symbol.clone()))
                .collect(),
        })
    }

    /// What execd's `ShadowConfig::paper_venue` takes from this document
    /// for the declared paper account `account_id`, beside the declaration
    /// itself: the market's Shadow venue lot, the money scale of the market's
    /// Shadow account, the staleness tiers every venue's preflight is held to
    /// and the market's calendar. Read by the one-name paper test
    /// (`execution::paper_one_name`), so its preflight stands on the same
    /// figures.
    #[cfg(feature = "kis-paper-order")]
    pub fn paper_frame(&self, account_id: &str) -> Result<PaperFrame> {
        let declared = self
            .paper
            .iter()
            .find(|paper| paper.account_id == account_id)
            .cloned()
            .ok_or_else(|| refuse("shadow config: no paper account of that id is declared"))?;
        let lot_size = self
            .venues
            .iter()
            .find(|venue| venue.market == declared.market)
            .map(|venue| venue.lot_size)
            .ok_or_else(|| refuse("shadow config: a paper account's market has no venue"))?;
        let money_scale = declared.money_scale;
        let calendar = self.calendar(declared.market)?;
        Ok(PaperFrame {
            declared,
            lot_size,
            money_scale,
            stale: self.stale,
            calendar,
        })
    }

    /// The digest the document was loaded under.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// One runner tick's bound: the boot's queue capacity, the most a
    /// drained queue holds of one route.
    pub const fn budget(&self) -> TickBudget {
        TickBudget {
            inputs: self.queue_capacity,
        }
    }

    /// The venues' stale tiers: §17's, with `quote_max_age_ns` — the
    /// tolerance [`ShadowConfig::runner_config`] hands the planner too.
    pub const fn stale_thresholds(&self) -> StaleThresholds {
        self.stale
    }

    /// The markets the deployment trades — one account and one venue each —
    /// in market order.
    pub fn markets(&self) -> Vec<MarketId> {
        self.venues.iter().map(|venue| venue.market).collect()
    }

    /// The calendar of `market` from the boot document.
    /// A backfill of `market`'s committed daily history for `instruments`,
    /// from the deployment's `daily_history.from` through `to`, on the boot
    /// calendar — the reader [`ShadowConfig::runner_config`] gives the runner,
    /// for instruments of the caller's choosing, and that calendar. `None`
    /// when the deployment reads no daily history for `market`.
    ///
    /// For the surface's read-only request-time scenario (`plan/UI.md`
    /// §17.1): the backfill fills a bar store the caller owns and writes
    /// nothing else.
    pub fn daily_history_reader(
        &self,
        market: MarketId,
        instruments: BTreeSet<String>,
        to: NaiveDate,
    ) -> Result<Option<DailyHistoryReader>> {
        let Some(history) = self
            .daily_history
            .iter()
            .find(|history| history.market == market)
        else {
            return Ok(None);
        };
        let calendar = self.calendar(market)?;
        let boot = BootInputs::load(&self.boot_bytes, &self.boot_sha256).map_err(composition)?;
        let backfill = LakeDailyBackfill::new(
            &boot,
            DailyHistory {
                root: self.lake_root.clone(),
                market,
                route: history.route.clone(),
                provider: history.provider.clone(),
                ingest: history.ingest,
                instruments,
                from: history.from,
                to,
            },
        )
        .map_err(composition)?
        // The desk's reader of one instrument and its benchmark: decode only their rows.
        .reading_only_its_instruments();
        Ok(Some(DailyHistoryReader {
            backfill,
            calendar,
            from: history.from,
        }))
    }

    /// `market`'s boot calendar, when an account trades it.
    pub fn market_calendar(
        &self,
        market: MarketId,
    ) -> Option<Arc<dyn MarketCalendar + Send + Sync>> {
        self.calendars.get(market.code()).cloned()
    }

    /// The days of `market`'s boot calendar whose dated hours are provisional
    /// (`[U]`, no exchange announcement yet — KR only; the US table states none).
    pub fn provisional_session_days(&self, market: MarketId) -> &BTreeSet<NaiveDate> {
        static NONE: BTreeSet<NaiveDate> = BTreeSet::new();
        match market {
            MarketId::Kr => &self.kr_provisional,
            MarketId::Us => &NONE,
        }
    }

    /// The setup packages' capital priority table the deployment pinned
    /// (`runner.derivations.setup_priority`, checked at load): what the
    /// planner orders and caps the setup pairs by, and what a surface reads a
    /// pair's rank through (`composition::plan::rank_of`). `None` = none
    /// pinned (no setup package was deployed).
    pub fn setup_priority(&self) -> Option<&SetupPriorityTable> {
        self.derivations.setup_priority.as_ref()
    }

    /// The instrument `market`'s `BENCHMARK.MA50_MA200` is read from, when the
    /// deployment names one (`runner.derivations.benchmarks`).
    pub fn benchmark(&self, market: MarketId) -> Option<&str> {
        self.derivations
            .benchmarks
            .iter()
            .find(|(held, _)| *held == market)
            .map(|(_, id)| id.as_str())
    }

    /// The `acc_inputs.v1` snapshot directory the runner's `HIDDEN_GEM.GRADE`
    /// reads, when named (`runner.derivations.acc_inputs`).
    pub fn acc_inputs_dir(&self) -> Option<&Path> {
        self.derivations.acc_inputs.as_deref()
    }

    /// The lake root the runner's feeds and backfills read.
    pub fn lake_root(&self) -> &Path {
        &self.lake_root
    }

    fn calendar(&self, market: MarketId) -> Result<Arc<dyn MarketCalendar + Send + Sync>> {
        self.calendars
            .get(market.code())
            .cloned()
            .ok_or_else(|| refuse("shadow config: no account trades that market"))
    }

    /// Runtime, before `Runner::boot`: opens every account the runtime has
    /// not opened yet with its stated cash, and refuses — writing nothing,
    /// fencing nothing — an account the runtime opened with other cash: the
    /// runtime's opening is immutable, and a venue booked from this file
    /// would disagree with it forever.
    pub fn initialize_accounts(&self, host: &mut HostService, now: Time) -> Result<()> {
        for account in &self.accounts {
            match host.capital_view(&account.key, now) {
                Ok(view) => {
                    if (view.opening.raw(), view.opening.scale())
                        != (account.opening.raw(), account.opening.scale())
                    {
                        return Err(refuse(
                            "shadow config: an account's opening cash is not the one the runtime opened it with",
                        ));
                    }
                }
                Err(HostError::Contract(reason)) if reason == ACCOUNT_NOT_INITIALIZED => {
                    host.initialize_execution_account(&account.key, account.opening, now)?;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Runtime, after the runner's boot and only with the live link open
    /// (`STAGE-BOUNDARIES.md` §9-1, §9-5): each declared live account
    /// (`[[live]]`) as the runner plans it ([`Runner::admit_live`]) — its ledger
    /// opened with its declared opening cash, or refused when the runtime
    /// opened it with other cash (a Shadow account's rule,
    /// [`ShadowConfig::initialize_accounts`]), its fee schedule the one its venue
    /// books fills with ([`ShadowConfig::order_fees`]). Each account answers
    /// alone: one that cannot be planned is its own refusal, never the boot's
    /// nor another account's.
    pub fn runner_live(
        &self,
        host: &mut HostService,
        now: Time,
    ) -> Vec<(String, Result<RunnerLiveAccount>)> {
        self.live
            .iter()
            .map(|live| (live.account_id.clone(), self.live_account(host, live, now)))
            .collect()
    }

    /// [`ShadowConfig::runner_live`] for one declared account.
    fn live_account(
        &self,
        host: &mut HostService,
        live: &crate::live_config::LiveVenueDecl,
        now: Time,
    ) -> Result<RunnerLiveAccount> {
        let key = AccountKey::new(live.account_id.clone(), live.market)
            .map_err(|_| refuse("shadow config: a live account_id is blank"))?;
        let fees = self.order_fees(&live.account_id).ok_or_else(|| {
            refuse("shadow config: a live account's fee schedule is not one this build carries")
        })?;
        match host.capital_view(&key, now) {
            Ok(view) => {
                if (view.opening.raw(), view.opening.scale())
                    != (live.opening_cash.raw(), live.opening_cash.scale())
                {
                    return Err(refuse(
                        "shadow config: a live account's opening cash is not the one the runtime opened it with",
                    ));
                }
            }
            Err(HostError::Contract(reason)) if reason == ACCOUNT_NOT_INITIALIZED => {
                host.initialize_execution_account(&key, live.opening_cash, now)?;
            }
            Err(error) => return Err(error),
        }
        let venue = stock_execution::BrokerVenue::ALL
            .into_iter()
            .find(|venue| venue.is_live() && venue.code() == live.venue)
            .ok_or_else(|| refuse("shadow config: a live account's venue is not a live venue"))?;
        let (order_notional_cap, daily_new_risk_cap) = live
            .cap_rules()
            .ok_or_else(|| refuse("shadow config: a live account's caps are not in one form"))?;
        Ok(RunnerLiveAccount {
            key,
            fees,
            order_notional_cap,
            daily_new_risk_cap,
            venue,
        })
    }

    /// Runtime, after [`ShadowConfig::initialize_accounts`] and before the
    /// runner boots: the declared paper accounts as the runner plans them
    /// ([`RunnerPaper`], `plan/LIVE.md` LIVE-13 U5c) — the same `paper`
    /// entries execd opens its venues from, so the labels and markets are
    /// execd's. Each account's fee schedule is its contest's
    /// (`PaperCostSchedule::kis_contest_2026` from `cost_effective_from`), its
    /// tradable list the contest list read from `contest_lake_root` over the
    /// market's declared instruments and their KRX codes (a list that does
    /// not read holds its new risk `NOT_READY`, never the boot), its money
    /// scale its market's Shadow account's. Status and opening records live
    /// under `state_dir`. Shadow-only: no account, and nothing is read.
    pub fn runner_paper(
        &self,
        host: &HostService,
        state_dir: &Path,
        now: Time,
    ) -> Result<RunnerPaper> {
        let mut declared = Vec::with_capacity(self.paper.len());
        for paper in &self.paper {
            let key = AccountKey::new(paper.account_id.clone(), paper.market)
                .map_err(|_| refuse("shadow config: a paper account_id is blank"))?;
            let fees = paper_costs(paper)?.schedule().clone();
            let scale = paper.money_scale;
            let of_market = self
                .instruments
                .iter()
                .filter(|instrument| instrument.symbol.market() == paper.market)
                .map(|instrument| (instrument.id.as_str(), instrument.symbol.symbol()));
            let tradable = match paper_universe(paper) {
                Some(universe) => contest_tradable(&universe, of_market),
                None => Ok(of_market.map(|(id, _)| id.to_owned()).collect()),
            };
            declared.push((
                RunnerPaperAccount {
                    key,
                    fees,
                    tradable,
                },
                scale,
            ));
        }
        RunnerPaper::new(host, declared, state_dir, &self.sha256, now)
    }

    /// The declared universe: every `instruments[]` id and the market its
    /// venue symbol names. The runner uses it for its display valuation only
    /// (`composition::valuation`), where an instrument no view has shown yet
    /// still needs a market to be valued in.
    pub fn instrument_markets(&self) -> BTreeMap<String, MarketId> {
        self.instruments
            .iter()
            .map(|instrument| {
                (
                    instrument.id.as_str().to_owned(),
                    instrument.symbol.market(),
                )
            })
            .collect()
    }

    /// The gate preview the file states (module doc, "The gate preview"):
    /// its interval and a second reader of the runner's stated book — its
    /// caches its own, never the decisions' — or `None` when the file turns
    /// it off, no reader opened.
    pub fn gate_preview(&self) -> Result<Option<(i64, Box<dyn QuoteSource>)>> {
        self.gate_preview_every_ns
            .map(|every_ns| Ok((every_ns, self.quotes.source()?)))
            .transpose()
    }

    /// The gate preview's interval, ns; `None` = off (module doc, "The gate
    /// preview").
    pub const fn gate_preview_every_ns(&self) -> Option<i64> {
        self.gate_preview_every_ns
    }

    /// Per market, the session the deploy resolved the universe through (module doc, "The
    /// universe's session"); empty when the file states none.
    pub fn universe_as_of(&self) -> &BTreeMap<&'static str, NaiveDate> {
        &self.universe_as_of
    }

    /// The planning pass's selection (module doc, "The planning pass").
    pub fn resting_policy(&self) -> &RestingPolicy {
        &self.resting
    }

    /// The daily loss limit, ppm of an account's last close (`runner.daily_loss_limit_pct`).
    pub const fn daily_loss_ppm(&self) -> i64 {
        self.daily_loss_ppm
    }

    /// The collector's lake root and bucket count the runner's book is read
    /// from — where `stream_coverage` is too (SB-47 part 2); `None` under
    /// `runner.quotes = NONE`.
    pub fn quotes_lake(&self) -> Option<(PathBuf, u16)> {
        match &self.quotes {
            Quotes::Lake { root, buckets } => Some((root.clone(), *buckets)),
            Quotes::Absent => None,
        }
    }

    /// The markets whose bar lanes take the REST minute tape (`bar_lanes.source` `M1`): where
    /// a missing lane is the tape's to explain (`composition::lane_cause`).
    pub fn tape_lane_markets(&self) -> Vec<MarketId> {
        self.bar_lanes.as_ref().map_or_else(Vec::new, |lanes| {
            lanes
                .sources
                .iter()
                .filter(|(_, tape)| *tape == Timeframe::M1)
                .map(|(market, _)| *market)
                .collect()
        })
    }

    /// The runtime's [`RunnerConfig`] at `now`, under the deployment's
    /// `release_identity`: the pinned boot, the accounts and their fee
    /// schedules, the quote tolerance, the lake feeds, tails, daily feeds,
    /// history, bar lanes and derivations as stated, the [`DiscoveryPlanner`],
    /// the stated book and each market's daily backfill through the last
    /// trading day before `now`'s market-local date.
    pub fn runner_config(&self, release_identity: &str, now: Time) -> Result<RunnerConfig> {
        let mut backfills = Vec::with_capacity(self.daily_history.len());
        for history in &self.daily_history {
            let calendar = self.calendar(history.market)?;
            let to = last_session_before(calendar.as_ref(), now.unix_ns)?;
            let boot =
                BootInputs::load(&self.boot_bytes, &self.boot_sha256).map_err(composition)?;
            let instruments = daily_universe(
                &self.instruments,
                &self.derivations.benchmarks,
                &self.derivations.board_benchmarks,
                history.market,
            );
            backfills.push(
                LakeDailyBackfill::new(
                    &boot,
                    DailyHistory {
                        root: self.lake_root.clone(),
                        market: history.market,
                        route: history.route.clone(),
                        provider: history.provider.clone(),
                        ingest: history.ingest,
                        instruments,
                        from: history.from,
                        to,
                    },
                )
                .map_err(composition)?,
            );
        }
        let daily: Option<Box<dyn DailyBackfill>> = match backfills.len() {
            0 => None,
            1 => backfills
                .pop()
                .map(|backfill| Box::new(backfill) as Box<dyn DailyBackfill>),
            _ => Some(Box::new(DailyBackfills(backfills))),
        };
        Ok(RunnerConfig {
            boot: PinnedBoot {
                bytes: self.boot_bytes.clone(),
                sha256: self.boot_sha256.clone(),
            },
            accounts: self
                .accounts
                .iter()
                .map(|account| RunnerAccount {
                    key: account.key.clone(),
                    fees: account.fees.clone(),
                })
                .collect(),
            quote_max_age_ns: self.quote_max_age_ns,
            lake_root: Some(self.lake_root.clone()),
            feeds: self.feeds.clone(),
            tails: self.tails.clone(),
            daily_feeds: self.daily_feeds.clone(),
            history: self.history.clone(),
            sources: Vec::new(),
            bar_lanes: self.bar_lanes.clone(),
            derivations: self.derivations.clone(),
            release_identity: release_identity.to_owned(),
            mode: ExecutionMode::Shadow,
            trial: self.trial.clone(),
            inputs: Box::new(DiscoveryPlanner),
            quotes: self.quotes.source()?,
            daily,
        })
    }

    /// One market's venue for `session`, its tape and the accounts it books:
    /// the venue declared here, the market's symbols (and a US instrument's
    /// exchange), the lake-fed tape with daily impact hints on the boot
    /// calendar and the runner's book on its points (`runner.quotes`: both
    /// processes read one book, held to one tolerance), and the market's
    /// account opened with its stated cash.
    fn venue(
        &self,
        venue: &VenueConfig,
        session: VenueSession,
    ) -> Result<(
        ShadowExecutionAdapter,
        ShadowMarketFeed,
        ShadowAccountConfig,
    )> {
        let calendar = self.calendar(venue.market)?;
        let declared = ShadowVenue::new(
            venue.fees.clone(),
            venue.stress,
            venue.versions.clone(),
            self.stale,
            venue.routing.clone(),
            venue.decision_latency_ns,
            venue.submit_latency_ns,
            session.end_ns,
            venue.lot_size,
        )
        .map_err(composition)?;
        let mut adapter = ShadowExecutionAdapter::new(declared);
        for instrument in &self.instruments {
            if instrument.symbol.market() != venue.market {
                continue;
            }
            adapter
                .declare_symbol(&instrument.id, instrument.symbol.clone())
                .map_err(composition)?;
            if let Some(exchange) = instrument.exchange {
                adapter
                    .declare_exchange(&instrument.id, exchange)
                    .map_err(composition)?;
            }
        }
        let mut feed = ShadowMarketFeed::with_buckets(
            &self.lake_root,
            venue.market,
            calendar,
            Box::new(LakeDailyHints::new(&self.lake_root, venue.market)),
            venue.s1_buckets,
        )
        .map_err(composition)?;
        if let (Some(book), Some(live)) = (self.quotes.lake()?, self.quotes.lake()?) {
            feed = feed
                .with_book(Box::new(book), Box::new(live), self.quote_max_age_ns)
                .map_err(composition)?;
        }
        let mut accounts = ShadowAccountConfig::new();
        for account in &self.accounts {
            if account.key.market() == venue.market {
                accounts = accounts
                    .with_account(account.key.account_id(), account.opening)
                    .map_err(composition)?;
            }
        }
        Ok((adapter, feed, accounts))
    }

    /// Execd's driver for the venues of `sessions` (one per market, in
    /// market order), every (account, instrument) of a market registered —
    /// fed and drivable; its truth is reconciled while it is in the driver's
    /// reconcile scope (`ExecdDriver::reconcile_scope`).
    fn driver(&self, sessions: &[VenueSession]) -> Result<ExecdDriver> {
        let mut driver: Option<ExecdDriver> = None;
        for venue in &self.venues {
            let session = sessions
                .iter()
                .find(|session| session.market == venue.market)
                .copied()
                .ok_or_else(|| refuse("shadow venue: a market has no session"))?;
            let (adapter, feed, accounts) = self.venue(venue, session)?;
            driver = Some(match driver {
                None => ExecdDriver::new(adapter, feed, &accounts).map_err(host_error)?,
                Some(driver) => driver
                    .with_venue(adapter, feed, &accounts)
                    .map_err(host_error)?,
            });
        }
        let mut driver = driver.ok_or_else(|| refuse("shadow config: no venue"))?;
        for account in &self.accounts {
            for instrument in &self.instruments {
                if instrument.symbol.market() == account.key.market() {
                    driver.register(account.key.account_id(), instrument.id.clone());
                }
            }
        }
        Ok(driver)
    }

    /// `market`'s Shadow venue for `session` alone — its adapter, tape and accounts, as
    /// [`ShadowConfig::driver`] (`tape_only` = false) or [`ShadowConfig::tape_driver`]
    /// (`tape_only`: no account booked) builds it — what a market's next session puts in its
    /// old venue's place (`ExecdDriver::replace_venue`, OVERHAUL-1103 R3).
    fn market_venue(
        &self,
        market: MarketId,
        session: VenueSession,
        tape_only: bool,
    ) -> Result<(
        ShadowExecutionAdapter,
        ShadowMarketFeed,
        ShadowAccountConfig,
    )> {
        let venue = self
            .venues
            .iter()
            .find(|venue| venue.market == market)
            .ok_or_else(|| refuse("shadow venue: the rolled market has no venue"))?;
        let (adapter, feed, accounts) = self.venue(venue, session)?;
        Ok((
            adapter,
            feed,
            if tape_only {
                ShadowAccountConfig::new()
            } else {
                accounts
            },
        ))
    }

    /// A live execd's driver for `sessions` (`crate::live_config`, "The live
    /// execd"): every market's Shadow venue for its tape alone — no Shadow
    /// account booked, no Shadow pair registered.
    fn tape_driver(&self, sessions: &[VenueSession]) -> Result<ExecdDriver> {
        let mut driver: Option<ExecdDriver> = None;
        for venue in &self.venues {
            let session = sessions
                .iter()
                .find(|session| session.market == venue.market)
                .copied()
                .ok_or_else(|| refuse("shadow venue: a market has no session"))?;
            let (adapter, feed, _) = self.venue(venue, session)?;
            let none = ShadowAccountConfig::new();
            driver = Some(match driver {
                None => ExecdDriver::new(adapter, feed, &none).map_err(host_error)?,
                Some(driver) => driver
                    .with_venue(adapter, feed, &none)
                    .map_err(host_error)?,
            });
        }
        driver.ok_or_else(|| refuse("shadow config: no venue"))
    }

    /// `driver` with the live venues `lives`, every (live account, instrument)
    /// of its market registered ([`ShadowConfig::with_papers`]'s rule).
    fn with_lives(
        &self,
        mut driver: ExecdDriver,
        lives: Vec<crate::execution::toss_venue::TossLiveVenue>,
    ) -> Result<ExecdDriver> {
        let mut accounts = Vec::with_capacity(lives.len());
        for venue in lives {
            accounts.push((venue.account_id().to_owned(), venue.market()));
            driver = driver.with_live_venue(venue).map_err(|error| {
                HostError::Domain(stock_domain::error::DomainError::InvalidField {
                    field: "live_venue".to_owned(),
                    reason: error.to_string(),
                })
            })?;
        }
        for (account, market) in &accounts {
            for instrument in &self.instruments {
                if instrument.symbol.market() == *market {
                    driver.register(account, instrument.id.clone());
                }
            }
        }
        Ok(driver)
    }

    /// One declared paper account's venue over `opened`: the authority
    /// (`KIS_PAPER`, the account's label, `[[paper]] submit`, the approver),
    /// the market's Shadow venue lot and Shadow account money scale, the
    /// declared periods, the contest's cost schedule, the contest list read
    /// from `contest_lake_root` (an `Err` holds paper new risk `NOT_READY`),
    /// and every instrument of the market declared with its KRX code.
    fn paper_venue(&self, declared: &PaperVenueDecl, opened: PaperIo) -> Result<KisPaperVenue> {
        let ns = |ms: u64| {
            positive_ms_ns(ms)
                .ok_or_else(|| refuse("shadow config: a paper period is out of range"))
        };
        let lot_size = self
            .venues
            .iter()
            .find(|venue| venue.market == declared.market)
            .map(|venue| venue.lot_size)
            .ok_or_else(|| refuse("shadow config: a paper account's market has no venue"))?;
        let money_scale = declared.money_scale;
        let config = KisPaperVenueConfig {
            account_id: declared.account_id.clone(),
            authority: stock_execution::PaperVenueAuthority::new(
                stock_execution::PaperVenue::KisPaper,
                &declared.account_id,
                opened.submit_enabled,
                Some(&declared.approved_by),
            ),
            market: declared.market,
            exchanges: self
                .instruments
                .iter()
                .filter(|instrument| instrument.symbol.market() == declared.market)
                .filter_map(|instrument| {
                    instrument.exchange.map(|exchange| {
                        (
                            instrument.id.as_str().to_owned(),
                            exchange.code().to_owned(),
                        )
                    })
                })
                .collect(),
            lot_size,
            money_scale,
            submit_wait: std::time::Duration::from_millis(declared.submit_wait_ms),
            cash_max_age_ns: ns(declared.cash_max_age_ms)?,
            cash_validity_ns: ns(declared.cash_validity_ms)?,
            unknown_escalate_after_ns: ns(declared.unknown_escalate_after_ms)?,
            costs: paper_costs(declared)?,
        };
        let universe = paper_universe(declared);
        // A DAY order's end is judged by the market's session, not the date's.
        let calendar = self.calendar(declared.market)?;
        let mut venue = KisPaperVenue::new(config, opened.io, universe)
            .and_then(|venue| venue.with_calendar(calendar))
            .map_err(composition)?;
        for instrument in &self.instruments {
            if instrument.symbol.market() == declared.market {
                venue
                    .declare_symbol(&instrument.id, instrument.symbol.clone())
                    .map_err(composition)?;
            }
        }
        Ok(venue)
    }

    /// `driver` with the paper venues `papers` (each in a market `driver`
    /// has a Shadow venue of, which validation guarantees), every
    /// (paper account, instrument) of its market registered as the Shadow
    /// accounts' are ([`ShadowConfig::driver`]). A refusal here has dropped
    /// the venues it was handed — their broker services with them — so it is
    /// a durable-class failure ([`HostError::Domain`]): the process stops
    /// and its next boot opens them again, rather than trading on without
    /// them.
    fn with_papers(
        &self,
        mut driver: ExecdDriver,
        papers: Vec<KisPaperVenue>,
    ) -> Result<ExecdDriver> {
        let mut accounts = Vec::with_capacity(papers.len());
        for venue in papers {
            accounts.push((venue.account_id().to_owned(), venue.market()));
            driver = driver.with_paper_venue(venue).map_err(|error| {
                HostError::Domain(stock_domain::error::DomainError::InvalidField {
                    field: "paper_venue".to_owned(),
                    reason: error.to_string(),
                })
            })?;
        }
        for (account, market) in &accounts {
            for instrument in &self.instruments {
                if instrument.symbol.market() == *market {
                    driver.register(account, instrument.id.clone());
                }
            }
        }
        Ok(driver)
    }

    /// The runner's HOT demand as execd's pairs: every account of the
    /// market an entry names, on that entry's instrument when the universe
    /// holds it there; an unplaced entry on the market the universe holds
    /// its instrument in. An instrument outside the universe has no venue
    /// symbol and is left out — an intent on it is refused by the venue.
    fn demand_pairs(
        &self,
        document: &HotDemandDocument,
    ) -> Vec<(String, InstrumentId, ReconcileTier)> {
        let placed = document.entries.iter().map(|entry| {
            (
                Some(entry.market),
                entry.instrument_id.as_str(),
                demand_tier(entry.reason, entry.priority),
            )
        });
        let unplaced = document.unplaced.iter().map(|entry| {
            (
                None,
                entry.instrument_id.as_str(),
                demand_tier(entry.reason, None),
            )
        });
        let mut pairs = Vec::new();
        for (market, instrument_id, tier) in placed.chain(unplaced) {
            let Some(instrument) = self.instruments.iter().find(|instrument| {
                instrument.id.as_str() == instrument_id
                    && market.is_none_or(|market| instrument.symbol.market() == market)
            }) else {
                continue;
            };
            for account in &self.accounts {
                if account.key.market() == instrument.symbol.market() {
                    pairs.push((
                        account.key.account_id().to_owned(),
                        instrument.id.clone(),
                        tier,
                    ));
                }
            }
            // A paper account of the market follows the same demand: its
            // truth is answered from the broker's cached balance, never a
            // call per pair (`kis_venue`, "Cadence").
            for paper in &self.paper {
                if paper.market == instrument.symbol.market() {
                    pairs.push((paper.account_id.clone(), instrument.id.clone(), tier));
                }
            }
            // A live account too (its holdings answer, `toss_venue`); an execd
            // whose role books no live account leaves the pair out (no route).
            for live in &self.live {
                if live.market == instrument.symbol.market() {
                    pairs.push((live.account_id.clone(), instrument.id.clone(), tier));
                }
            }
        }
        pairs
    }

    /// The market of `account_id`, when the config declares it.
    fn market_of(&self, account_id: &str) -> Option<MarketId> {
        self.accounts
            .iter()
            .find(|account| account.key.account_id() == account_id)
            .map(|account| account.key.market())
            .or_else(|| {
                self.paper
                    .iter()
                    .find(|paper| paper.account_id == account_id)
                    .map(|paper| paper.market)
            })
            .or_else(|| {
                self.live
                    .iter()
                    .find(|live| live.account_id == account_id)
                    .map(|live| live.market)
            })
    }
}

/// The last trading day before `at_ns`'s market-local date on `calendar`.
fn last_session_before(calendar: &dyn MarketCalendar, at_ns: i64) -> Result<NaiveDate> {
    let mut date = local_date(calendar.market(), at_ns);
    for _ in 0..SESSION_SEARCH_DAYS {
        date = date
            .pred_opt()
            .ok_or_else(|| refuse("shadow config: no day before the boot's date"))?;
        if session_interval(Timeframe::D1, calendar, date)
            .map_err(composition)?
            .is_some()
        {
            return Ok(date);
        }
    }
    Err(refuse(
        "shadow config: no trading day within two weeks before the boot's date",
    ))
}

/// A driver's failure as the host's: its own host error unchanged (a fence
/// and a durable failure stay what they are), the tape's and the venue's as
/// composition refusals.
fn host_error(error: DriverError) -> HostError {
    match error {
        DriverError::Host(error) => error,
        other => composition(other),
    }
}

// ── execd: one venue per market and session ─────────────────────────────────

/// The trading session a market's venue answers for (module doc, "One venue
/// per market and session").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct VenueSession {
    /// The market.
    pub market: MarketId,
    /// The session's market-local date.
    pub date: NaiveDate,
    /// Its completion on the boot calendar (`session_interval(D1)`, an early
    /// close included): the deadline of every `DAY` order the venue works.
    pub end_ns: i64,
}

/// The session of `at_ns`'s market-local date on `calendar`, or of the next
/// trading day when that date has none.
fn venue_session(calendar: &dyn MarketCalendar, at_ns: i64) -> Result<VenueSession> {
    let market = calendar.market();
    let mut date = local_date(market, at_ns);
    for _ in 0..=SESSION_SEARCH_DAYS {
        if let Some(interval) =
            session_interval(Timeframe::D1, calendar, date).map_err(composition)?
        {
            return Ok(VenueSession {
                market,
                date,
                end_ns: interval.end_ns,
            });
        }
        date = date
            .succ_opt()
            .ok_or_else(|| refuse("shadow venue: no day after the last one searched"))?;
    }
    Err(refuse("shadow venue: no trading day within two weeks"))
}

/// `session`'s regular open and close on `calendar`, Unix ns
/// (`session_interval(D1)`): the window its market's candidate pairs are
/// reconciled in (`ExecdDriver::set_session`).
fn session_window(calendar: &dyn MarketCalendar, session: &VenueSession) -> Result<(i64, i64)> {
    let interval = session_interval(Timeframe::D1, calendar, session.date)
        .map_err(composition)?
        .ok_or_else(|| refuse("shadow venue: the session's date has no session"))?;
    Ok((interval.start_ns, interval.end_ns))
}

/// The execd reconcile tier of a HOT demand (lead 46 2026-10-13 B (1)):
/// positions, then working orders (a person's order about to be placed among
/// them), then ready candidates, then the rest.
fn demand_tier(reason: DemandReason, priority: Option<u8>) -> ReconcileTier {
    match reason {
        DemandReason::OpenPosition => ReconcileTier::Held,
        DemandReason::PendingOrder => ReconcileTier::PendingOrder,
        DemandReason::EntryNearCandidate if priority == Some(PRIORITY_SCENARIO_READY) => {
            ReconcileTier::Ready
        }
        _ => ReconcileTier::Rest,
    }
}

/// The submission instant of the oldest order of `market` execd holds that
/// still works at the venue — submitted and not terminal — if any. An order
/// is of the market of its account.
fn working_since(config: &ShadowConfig, book: &[BookedOrder], market: MarketId) -> Option<i64> {
    book.iter()
        .filter(|order| !order.record.state().is_terminal())
        .filter(|order| config.market_of(order.handoff.order.account_id()) == Some(market))
        .filter_map(|order| order.submitted_at_ns)
        .min()
}

/// One order of execd's book as [`book_holds`] reads it.
#[derive(Clone, Copy, Debug)]
struct BookLine<'a> {
    account_id: &'a str,
    instrument: &'a str,
    buy: bool,
    terminal: bool,
    /// Shares filled, raw.
    filled: i128,
}

impl<'a> BookLine<'a> {
    fn of(order: &'a BookedOrder) -> BookLine<'a> {
        let intent = &order.handoff.order;
        BookLine {
            account_id: intent.account_id(),
            instrument: intent.instrument_id().as_str(),
            buy: intent.side() == stock_position::Side::Buy,
            terminal: order.record.state().is_terminal(),
            filled: i128::from(order.record.cumulative_filled().raw()),
        }
    }
}

/// Whether execd's own book holds anything of `account_id`: an order that is
/// not terminal, or an instrument it bought more shares of than it sold over
/// its fills ([`PAPER_SUBMIT_OFF_WITH_HOLDINGS`]).
fn book_holds<'a>(book: impl IntoIterator<Item = BookLine<'a>>, account_id: &str) -> bool {
    let mut net: BTreeMap<&str, i128> = BTreeMap::new();
    for line in book
        .into_iter()
        .filter(|line| line.account_id == account_id)
    {
        if !line.terminal {
            return true;
        }
        let held = net.entry(line.instrument).or_default();
        if line.buy {
            *held += line.filled;
        } else {
            *held -= line.filled;
        }
    }
    net.values().any(|held| *held > 0)
}

/// T2.3: what execd's own book holds of `account_id`, one line per instrument
/// it bought more shares of than it sold over its fills —
/// `<instrument> <shares> share(s) in execd's book` — in instrument order.
fn book_held<'a>(book: impl IntoIterator<Item = BookLine<'a>>, account_id: &str) -> Vec<String> {
    let mut net: BTreeMap<&str, i128> = BTreeMap::new();
    for line in book
        .into_iter()
        .filter(|line| line.account_id == account_id)
    {
        let held = net.entry(line.instrument).or_default();
        if line.buy {
            *held += line.filled;
        } else {
            *held -= line.filled;
        }
    }
    net.into_iter()
        .filter(|(_, held)| *held > 0)
        .map(|(instrument, held)| format!("{instrument} {held} share(s) in execd's book"))
        .collect()
}

/// T2.3: hands the driver every disabled paper venue's code and reason
/// (`ExecdDriver::note_paper_disabled`), so its new orders are refused by
/// that name.
fn note_disabled(driver: &mut ExecdDriver, disabled: &[PaperVenueStatus]) {
    for status in disabled {
        if let Some(code) = status.reason_code {
            // `degraded[0]` is `<code>: <detail>` (`PaperVenueStatus::disabled`).
            let line = status.degraded.first().map_or("", String::as_str);
            let detail = line
                .strip_prefix(code)
                .and_then(|rest| rest.strip_prefix(": "))
                .unwrap_or(line);
            driver.note_paper_disabled(&status.account_id, code, detail);
        }
    }
}

/// What [`ShadowExecd::roll`] did, for one market.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Rollover {
    /// The venue of `to` took over from the venue of `from`.
    Rolled {
        /// The session that ended.
        from: VenueSession,
        /// The session the new venue answers for.
        to: VenueSession,
    },
    /// `session` is over, but an order submitted at `working_since_ns` still
    /// works at its venue: the venue stays until it ends.
    Held {
        /// The session the venue still answers for.
        session: VenueSession,
        /// Submission instant of the oldest order still working.
        working_since_ns: i64,
    },
}

/// One market's place in [`ShadowExecd`].
struct MarketSession {
    calendar: Arc<dyn MarketCalendar + Send + Sync>,
    session: VenueSession,
    /// The session's regular open and close, Unix ns — the window the
    /// driver keeps candidate pairs of this market in scope
    /// (`ExecdDriver::set_session`).
    window: (i64, i64),
    /// Engine instant a rollover was last held at: it is judged again only
    /// [`RECONCILE_INTERVAL_NS`] later.
    held_at_mono: Option<i64>,
    /// The refused builds of the next session's venue in a row and the engine instant the next
    /// is tried at (OVERHAUL-1103 R3 safety audit: the venue seating's backoff,
    /// `driver::seat_retry_ns`); `None` while none was refused.
    build_failed: Option<(u32, i64)>,
}

/// How often execd reads the runner's HOT demand: the runner builds it at
/// most once a second (`composition::hot_set::BUILD_INTERVAL_NS`).
pub const DEMAND_READ_INTERVAL_NS: i64 = 1_000_000_000;

/// Execd's reading of the runner's HOT demand (`hot_demand.v1`, the file the
/// collector follows): which pairs the driver keeps in its reconcile scope
/// besides the ones its book trades (`crate::execution::driver`, "The
/// reconcile scope").
///
/// The file is the runner's one statement of what is near entry, held or
/// ordered. A missing file is an empty demand (the runner has stated
/// nothing); an unreadable one, or one older than [`HOT_DEMAND_STALE_NS`], is
/// a fault the step reports while the last demand read is followed — the
/// reader rule the collector keeps. Nothing here admits risk: a pair left out
/// only lets its truth lapse, which refuses new risk on it.
struct DemandReader {
    state_dir: PathBuf,
    read_at_mono: Option<i64>,
    fault: Option<String>,
}

/// Execd's Shadow composition (module doc, "One venue per market and
/// session").
pub struct ShadowExecd {
    config: ShadowConfig,
    /// One per market, in market order.
    markets: Vec<MarketSession>,
    driver: ExecdDriver,
    demand: Option<DemandReader>,
    /// The declared paper venues not opened, with why (module doc, "Paper
    /// venues"), in declaration order.
    disabled: Vec<PaperVenueStatus>,
    /// T2.3: what execd's own book held of each disabled paper account when it
    /// opened (`book_held`) — joined with the runtime's open lots of it in the
    /// venue's `PAPER_HOLDINGS_UNPROTECTED` entries.
    disabled_book_held: BTreeMap<String, Vec<String>>,
    /// Which accounts this execd owns (`crate::live_config::ExecdRole`).
    role: crate::live_config::ExecdRole,
    /// The declared live venues a live execd did not open, with why.
    disabled_live: Vec<crate::execution::toss_venue::LiveVenueStatus>,
    /// Where a live execd reads each account's ON — for its disabled venues'
    /// status too (safety audit LOW (b)); `None` in the Shadow role.
    live_approval: Option<Arc<dyn crate::execution::live_approval::LiveApprovalSource>>,
    /// Where every venue's check 1 reads each account's kill switch
    /// ([`ShadowExecd::reading_kills`]); none until execd's composition names
    /// the runtime's database.
    kills: Arc<dyn KillSource>,
}

impl ShadowExecd {
    /// Execd's driver at `now`: each market's venue of `now`'s session — or
    /// of the session the oldest order of that market execd still works was
    /// submitted in — over `config`. A config that declares paper venues is
    /// refused here: it is opened with [`ShadowExecd::open`].
    pub fn new(config: ShadowConfig, host: &HostService, now: Time) -> Result<ShadowExecd> {
        if !config.paper.is_empty() {
            return Err(refuse(NO_PAPER_OPENER));
        }
        ShadowExecd::open(
            config,
            host,
            now,
            &mut RefusingPaperOpener(PaperOpenRefused::new(PAPER_VENUE_REFUSED, NO_PAPER_OPENER)),
        )
    }

    /// [`ShadowExecd::new`] with every declared paper venue (module doc,
    /// "Paper venues"): each account's broker I/O opened by `opener`, in
    /// declaration order, its venue built and handed to the driver. A venue
    /// the opener or the venue itself refuses is left out **with its status**
    /// (`DISABLED` and the code, [`ShadowExecd::paper_status`]) — never
    /// silently, and never the composition: Shadow opens either way.
    pub fn open(
        config: ShadowConfig,
        host: &HostService,
        now: Time,
        opener: &mut dyn PaperBrokerOpener,
    ) -> Result<ShadowExecd> {
        let book = host.execution_book()?;
        let mut markets = Vec::with_capacity(config.venues.len());
        for market in config.markets() {
            let calendar = config.calendar(market)?;
            let at = working_since(&config, &book, market).unwrap_or(now.unix_ns);
            let session = venue_session(calendar.as_ref(), at)?;
            let window = session_window(calendar.as_ref(), &session)?;
            markets.push(MarketSession {
                calendar,
                session,
                window,
                held_at_mono: None,
                build_failed: None,
            });
        }
        let sessions: Vec<VenueSession> = markets.iter().map(|market| market.session).collect();
        let driver = config.driver(&sessions)?;
        // One broker account per label: every account identified before any
        // broker service starts (`PaperBrokerOpener`); the labels of one
        // account are all disabled.
        let mut refused: BTreeMap<String, PaperOpenRefused> = BTreeMap::new();
        let mut labels: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for declared in &config.paper {
            match opener.identify(declared) {
                Ok(fingerprint) => labels
                    .entry(fingerprint)
                    .or_default()
                    .push(&declared.account_id),
                Err(why) => {
                    refused.insert(declared.account_id.clone(), why);
                }
            }
        }
        for shared in labels.values().filter(|labels| labels.len() > 1) {
            for label in shared {
                refused.insert(
                    (*label).to_string(),
                    PaperOpenRefused::new(
                        PAPER_DUPLICATE_ACCOUNT,
                        format!(
                            "paper accounts {} are one broker account (CANO and product code)",
                            shared.join(", ")
                        ),
                    ),
                );
            }
        }
        let mut papers = Vec::with_capacity(config.paper.len());
        for declared in &config.paper {
            if refused.contains_key(&declared.account_id) {
                opener.release(declared);
                continue;
            }
            let venue = opener.open(declared).and_then(|opened| {
                // Sends off is the first boot's alone: with anything held,
                // nothing could protect it ([`PAPER_SUBMIT_OFF_WITH_HOLDINGS`]).
                // The broker I/O just opened is dropped, and stops, with it.
                if !opened.submit_enabled
                    && book_holds(book.iter().map(BookLine::of), &declared.account_id)
                {
                    return Err(PaperOpenRefused::new(
                        PAPER_SUBMIT_OFF_WITH_HOLDINGS,
                        "execd's book holds orders or shares of this account while \
                         [[paper]] submit = false: sends off would stop its protective exits \
                         too — stop a holding account with its kill (stockctl kill), not by \
                         turning submission off",
                    ));
                }
                config
                    .paper_venue(declared, opened)
                    .map_err(|error| PaperOpenRefused::new(PAPER_VENUE_REFUSED, error.to_string()))
            });
            match venue {
                Ok(venue) => papers.push(venue),
                Err(why) => {
                    refused.insert(declared.account_id.clone(), why);
                }
            }
        }
        // T2.3: a disabled venue whose account execd's book still holds states
        // it unprotected; the runtime's open lots join at each read
        // (`ShadowExecd::note_disabled_paper_lots`).
        let disabled_book_held: BTreeMap<String, Vec<String>> = config
            .paper
            .iter()
            .filter(|declared| refused.contains_key(&declared.account_id))
            .map(|declared| {
                (
                    declared.account_id.clone(),
                    book_held(book.iter().map(BookLine::of), &declared.account_id),
                )
            })
            .collect();
        let disabled: Vec<PaperVenueStatus> = config
            .paper
            .iter()
            .filter_map(|declared| {
                refused.get(&declared.account_id).map(|why| {
                    let held = disabled_book_held
                        .get(&declared.account_id)
                        .cloned()
                        .unwrap_or_default();
                    PaperVenueStatus::disabled(&declared.account_id, why.code, &why.detail)
                        .unprotected(&held)
                })
            })
            .collect();
        let mut driver = config.with_papers(driver, papers)?;
        note_disabled(&mut driver, &disabled);
        Ok(ShadowExecd {
            config,
            markets,
            driver,
            demand: None,
            disabled,
            disabled_book_held,
            role: crate::live_config::ExecdRole::Shadow,
            disabled_live: Vec::new(),
            live_approval: None,
            kills: Arc::new(NoKillSource),
        })
    }

    /// A live execd's composition (`crate::live_config`, "The live execd"):
    /// each market's Shadow venue for its tape alone (no Shadow account, no
    /// paper venue — no paper key in this process), and every declared live
    /// account's venue opened through `opener`, its ON read from `approval`.
    /// A venue the opener or the venue refuses is left out with its status
    /// (`DISABLED` and the code, [`ShadowExecd::live_status`]); the
    /// composition opens either way. `ownership_ok` is the deployment's
    /// measured credential-ownership verdict for this process.
    pub fn open_live(
        config: ShadowConfig,
        host: &HostService,
        now: Time,
        opener: &mut dyn crate::live_config::LiveBrokerOpener,
        approval: &Arc<dyn crate::execution::live_approval::LiveApprovalSource>,
        ownership_ok: bool,
    ) -> Result<ShadowExecd> {
        let book = host.execution_book()?;
        let mut markets = Vec::with_capacity(config.venues.len());
        for market in config.markets() {
            let calendar = config.calendar(market)?;
            let at = working_since(&config, &book, market).unwrap_or(now.unix_ns);
            let session = venue_session(calendar.as_ref(), at)?;
            let window = session_window(calendar.as_ref(), &session)?;
            markets.push(MarketSession {
                calendar,
                session,
                window,
                held_at_mono: None,
                build_failed: None,
            });
        }
        let sessions: Vec<VenueSession> = markets.iter().map(|market| market.session).collect();
        let driver = config.tape_driver(&sessions)?;
        let (lives, disabled_live) = crate::live_config::open_live_venues(
            &config.live,
            opener,
            approval,
            ownership_ok,
            &|declared| config.live_inputs(declared),
        );
        let driver = config.with_lives(driver, lives)?;
        Ok(ShadowExecd {
            config,
            markets,
            driver,
            demand: None,
            disabled: Vec::new(),
            disabled_book_held: BTreeMap::new(),
            role: crate::live_config::ExecdRole::Live,
            disabled_live,
            live_approval: Some(Arc::clone(approval)),
            kills: Arc::new(NoKillSource),
        })
    }

    /// Which accounts this execd owns.
    pub const fn role(&self) -> crate::live_config::ExecdRole {
        self.role
    }

    /// Whether a live venue was opened — its Toss credentials read and kept.
    pub fn live_opened(&self) -> bool {
        self.driver.has_live_venues()
    }

    /// Every declared live venue's readiness at `now` (an opened one's from
    /// its venue, a disabled one's `DISABLED` with its code), in account order.
    /// Empty for an execd of the Shadow role.
    pub fn live_status(&self, now: Time) -> Vec<crate::execution::toss_venue::LiveVenueStatus> {
        let mut statuses = self.driver.live_status(now);
        // A disabled venue states the ledger's ON as read now, not `OFF`.
        statuses.extend(
            self.disabled_live
                .iter()
                .map(|status| match &self.live_approval {
                    Some(approval) => status.clone().with_approval(
                        &approval.approval(&status.account_id, stock_execution::BrokerVenue::Toss),
                    ),
                    None => status.clone(),
                }),
        );
        statuses.sort_by(|a, b| a.account_id.cmp(&b.account_id));
        statuses
    }

    /// Hands a live account's open lots to its backup stops
    /// (`ExecdDriver::set_live_protection`): the runtime's `position_state`
    /// rows of the account, parsed (`toss_venue::live_protection_from_rows`).
    pub fn set_live_protection(
        &mut self,
        account_id: &str,
        lots: Vec<crate::execution::toss_venue::LiveLotProtection>,
    ) -> bool {
        self.driver.set_live_protection(account_id, lots)
    }

    /// The live execd drains (re-audit 4): its live venues cancel their
    /// working `BUY`s first (`ExecdDriver::begin_live_drain`).
    pub fn begin_live_drain(&mut self) {
        self.driver.begin_live_drain();
    }

    /// The composition re-checking each account's kill switch before a send
    /// (check 1) against `kills` — in execd, the runtime's own rows read
    /// through ([`crate::execution::RuntimeKillReader`] over `runtime.sqlite` of the directory
    /// both processes are started with): `ARCHITECTURE.md` §5-2 keeps one kill
    /// row per account, written by the runtime alone, and an order the runtime
    /// admitted before a kill is still refused new risk here once the kill is
    /// on. A switch that does not read holds a new-risk order unsent instead
    /// (`execution/kill_source.rs`, the tick's `KILL_SOURCE_UNREADABLE`
    /// fault). Every venue reads it under the order's own account, the
    /// rollover's new ones included.
    #[must_use]
    pub fn reading_kills(mut self, kills: Arc<dyn KillSource>) -> ShadowExecd {
        self.driver.set_kill_source(&kills);
        self.kills = kills;
        self
    }

    /// Every opened paper venue keeps its US trade dates' cash in `dir` — execd's state directory
    /// (`KisPaperVenue::keep_day_cash`): an execd restart keeps the date's opening 주문가능현금 and
    /// an unsettled session's flows (정민님 2026-11-04).
    #[must_use]
    pub fn keeping_paper_day_cash(mut self, dir: &Path) -> ShadowExecd {
        for declared in &self.config.paper {
            if let Some(venue) = self.driver.paper_venue_mut(&declared.account_id) {
                venue.keep_day_cash(dir);
            }
        }
        self
    }

    /// Whether a paper venue was opened — its credentials read and kept for
    /// its broker service. What execd's credential ownership is judged on
    /// from then on (`Deployment::with_paper_venues`).
    pub fn paper_opened(&self) -> bool {
        self.driver.has_paper_venues()
    }

    /// The composition following the runner's HOT demand under `state_dir`
    /// (the directory both processes are started with), read at most every
    /// [`DEMAND_READ_INTERVAL_NS`] (type doc of `DemandReader`).
    #[must_use]
    pub fn following_demand(mut self, state_dir: impl Into<PathBuf>) -> ShadowExecd {
        self.demand = Some(DemandReader {
            state_dir: state_dir.into(),
            read_at_mono: None,
            fault: None,
        });
        self
    }

    /// Reads the runner's HOT demand when it is due and hands it to the
    /// driver. Returns the fault in force, if any.
    fn follow_demand(&mut self, now: Time) -> Option<String> {
        let reader = self.demand.as_mut()?;
        if reader
            .read_at_mono
            .is_some_and(|at| now.monotonic_ns.saturating_sub(at) < DEMAND_READ_INTERVAL_NS)
        {
            return reader.fault.clone();
        }
        reader.read_at_mono = Some(now.monotonic_ns);
        match HotDemandDocument::read(&reader.state_dir) {
            Ok(document) => {
                let pairs = document
                    .as_ref()
                    .map(|document| self.config.demand_pairs(document))
                    .unwrap_or_default();
                let stale = document.as_ref().and_then(|document| {
                    (now.unix_ns.saturating_sub(document.produced_at_ns) > HOT_DEMAND_STALE_NS)
                        .then(|| {
                            format!(
                                "hot demand stale: produced at {} by {}",
                                document.produced_at_ns, document.producer
                            )
                        })
                });
                self.driver.set_demand_tiered(pairs);
                reader.fault = stale;
            }
            Err(error) => reader.fault = Some(format!("hot demand unreadable: {error}")),
        }
        reader.fault.clone()
    }

    /// The session each market's venue answers for, in market order.
    pub fn session(&self) -> Vec<VenueSession> {
        self.markets.iter().map(|market| market.session).collect()
    }

    /// The driver.
    pub const fn driver(&self) -> &ExecdDriver {
        &self.driver
    }

    /// Every declared paper venue's own readiness at `now`, in account order
    /// — an opened one's from its venue, a disabled one's `DISABLED` with its
    /// code — apart from the Shadow venues' (`VenueReadiness`), which a paper
    /// fault never takes down.
    pub fn paper_status(&self, now: Time) -> Vec<PaperVenueStatus> {
        let mut statuses = self.driver.paper_status(now);
        statuses.extend(self.disabled.iter().cloned());
        statuses.sort_by(|a, b| a.account_id.cmp(&b.account_id));
        statuses
    }

    /// T2.3: the declared paper accounts whose venue execd did not open — the
    /// accounts whose runtime lots execd's composition reads
    /// ([`ShadowExecd::note_disabled_paper_lots`]).
    pub fn disabled_paper_accounts(&self) -> Vec<String> {
        self.disabled
            .iter()
            .map(|status| status.account_id.clone())
            .collect()
    }

    /// T2.3: the runtime's open lots of the disabled paper account `account`
    /// as last read (`live_config::HeldLotsReader` over its `position_state`
    /// rows — every lot holding shares, a stop or none: an `ACCUMULATE` lot
    /// counts): with what execd's book held of it, its venue's
    /// status states every one unprotected (`PAPER_HOLDINGS_UNPROTECTED`,
    /// `PaperVenueStatus::unprotected`) — none held, the list is empty again.
    /// An account that is not a disabled paper one is left as it is.
    pub fn note_disabled_paper_lots(
        &mut self,
        account: &str,
        lots: &[crate::execution::toss_venue::HeldLot],
    ) {
        let mut held = self
            .disabled_book_held
            .get(account)
            .cloned()
            .unwrap_or_default();
        held.extend(lots.iter().filter(|lot| lot.qty.raw() > 0).map(|lot| {
            format!(
                "{} lot {} {} share(s) held by the runtime",
                lot.instrument.as_str(),
                lot.lot_key,
                lot.qty.raw()
            )
        }));
        if let Some(status) = self
            .disabled
            .iter_mut()
            .find(|status| status.account_id == account)
        {
            *status = status.clone().unprotected(&held);
        }
    }

    /// At the first call on a later market-local date than a market's venue
    /// session, replaces that venue with one for the session of `now` — that
    /// market's venue alone (`ExecdDriver::replace_venue`, OVERHAUL-1103 R3): the same
    /// accounts, symbols and pairs, its orders seated back at the next tick; every other
    /// market's venue keeps its book, tape and seating, every paper and live venue its slot —
    /// unless an order of that market submitted in the old session still works at
    /// the venue ([`Rollover::Held`], judged again every
    /// [`RECONCILE_INTERVAL_NS`]). One market is judged per call, in market
    /// order; `None` when nothing was due or judged.
    ///
    /// 2026-11-03 14:00 KST the US roll rebuilt the whole driver: the KR venue, its book emptied,
    /// replayed the KR day's tape and was seated again in one step — `SHADOW_SLOW_STEP
    /// execd_venue` 119.3 s (paper execd) and 126.7 s (live execd) inside the KR regular session,
    /// no order, protective sells included, going out meanwhile.
    pub fn roll(&mut self, host: &HostService, now: Time) -> Result<Option<Rollover>> {
        for index in 0..self.markets.len() {
            let market = &self.markets[index];
            let code = market.session.market;
            if local_date(code, now.unix_ns) <= market.session.date {
                continue;
            }
            if market
                .held_at_mono
                .is_some_and(|at| now.monotonic_ns.saturating_sub(at) < RECONCILE_INTERVAL_NS)
            {
                continue;
            }
            // A next session whose venue could not be built is tried again only after its wait
            // (the old venue works meanwhile).
            if market
                .build_failed
                .is_some_and(|(_, retry_at)| now.monotonic_ns < retry_at)
            {
                continue;
            }
            if let Some(working_since_ns) =
                working_since(&self.config, &host.execution_book()?, code)
            {
                self.markets[index].held_at_mono = Some(now.monotonic_ns);
                return Ok(Some(Rollover::Held {
                    session: self.markets[index].session,
                    working_since_ns,
                }));
            }
            // The rolled market's venue alone, built before anything moves: a rollover that fails
            // here leaves the old venue working, and is tried again after a wait that doubles
            // per refusal (5 s to 5 min). The kill source, the pairs' instruments and the
            // account set are the driver's (`ExecdDriver::replace_venue`).
            let tape_only = matches!(self.role, crate::live_config::ExecdRole::Live);
            let calendar = Arc::clone(&self.markets[index].calendar);
            let built = venue_session(calendar.as_ref(), now.unix_ns).and_then(|session| {
                let window = session_window(calendar.as_ref(), &session)?;
                let (adapter, feed, accounts) =
                    self.config.market_venue(code, session, tape_only)?;
                self.driver
                    .replace_venue(adapter, feed, &accounts)
                    .map_err(host_error)?;
                Ok((session, window))
            });
            let (session, window) = match built {
                Ok(built) => built,
                Err(error) => {
                    let attempts = self.markets[index]
                        .build_failed
                        .map_or(0, |(attempts, _)| attempts)
                        .saturating_add(1);
                    let wait_ns = crate::execution::driver::seat_retry_ns(attempts);
                    self.markets[index].build_failed =
                        Some((attempts, now.monotonic_ns.saturating_add(wait_ns)));
                    return Err(error);
                }
            };
            let from = std::mem::replace(&mut self.markets[index].session, session);
            self.markets[index].window = window;
            self.markets[index].held_at_mono = None;
            self.markets[index].build_failed = None;
            return Ok(Some(Rollover::Rolled { from, to: session }));
        }
        Ok(None)
    }

    /// Whether every market of execd's venues is `CLOSED` at `now` by its calendar — no regular,
    /// pre-, after-market or NXT session in which an order works or a fill comes — what the
    /// service loop paces the venue step on while nothing is in flight (`local.rs` `IdlePacer`,
    /// DESK-1101 P3-1). A paper or live account trades its market's Shadow venue's market. A
    /// calendar with no verdict is open; so is an execd of no market.
    pub fn sessions_closed(&self, now: Time) -> bool {
        !self.markets.is_empty()
            && self.markets.iter().all(|market| {
                matches!(
                    market.calendar.session_state(now.unix_ns),
                    Ok(stock_data::calendar::SessionState::Closed)
                )
            })
    }

    /// One driver step at `now` (`ExecdDriver::tick`), after the runner's
    /// HOT demand is read when it is due ([`ShadowExecd::following_demand`]).
    pub fn tick(&mut self, host: &mut HostService, now: Time) -> Result<DriverReport> {
        let fault = self.follow_demand(now);
        for market in &self.markets {
            let (open, close) = market.window;
            self.driver.set_session(market.session.market, open, close);
        }
        let mut report = self.driver.tick(host, now).map_err(host_error)?;
        report.demand_fault = fault;
        Ok(report)
    }

    /// Execd's whole durable book against every venue's
    /// (`ExecdDriver::reconcile_book`) — read-only on both sides.
    pub fn reconcile_book(&self, host: &HostService) -> Result<BookReconcile> {
        let book = host.execution_book()?;
        self.driver.reconcile_book(&book).map_err(host_error)
    }
}

// ── log lines ────────────────────────────────────────────────────────────────

#[derive(Serialize)]
struct RunnerLine<'a> {
    event: &'static str,
    at_ns: i64,
    tick_seq: Option<u64>,
    refused: Option<&'static str>,
    refusals: &'a [String],
    escalations: Vec<EscalationLine<'a>>,
    candidates_closed: Vec<ClosedLine<'a>>,
    /// The triggers the tick's planning left unplanned, sent back to `WATCH`
    /// (`TickReport::triggers_unplanned`, `CANDIDATE_TRIGGER_UNPLANNED`).
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    triggers_unplanned: &'a [String],
    /// The broker accounts whose new risk the tick held `NOT_READY`, with why
    /// (`TickReport::account_not_ready`) — on a line another field logs: 11-02 the paper
    /// account's few seconds of `BROKER_READ_STALE` stranded triggers and no line said so.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    account_not_ready: &'a BTreeMap<String, String>,
    /// What step ④¾ could not take from a broker account's answer this tick, each
    /// when new or changed (`BROKER_RESTATE_REFUSED`, `BROKER_FEES_NOT_STATED`,
    /// `BROKER_TOTAL_NOT_STATED`): account, code and detail.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    broker_notes: &'a [crate::composition::runner::BrokerNote],
    /// The KR §2 universe floors computed this tick (`universe_gate.rs`):
    /// empty on every tick but the first of an anchor's.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    liquidity_floors: &'a [crate::composition::liquidity_floor::KrFloorReading],
    /// The KR and US discoveries the §2 gates left out this tick
    /// (`universe_gate.rs`) — through [`RunnerLogMemo`], once per verdict.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    universe_excluded: Vec<&'a crate::composition::universe_gate::UniverseExclusion>,
    /// The HOT watch claims the same gates refused this tick (`WATCH_UNIVERSE_EXCLUDED`,
    /// `runner.rs` `judge_watch`): once per instrument and session.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    watch_excluded: &'a [crate::composition::universe_gate::UniverseExclusion],
    /// The KRX ranking lists, when their snapshot moved (`ranks.rs`).
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    ranks: &'a [crate::composition::runner::RankReading],
    /// The KR and US discoveries the §2 gates admitted, with `TURNOVER_MEAN_N:<n>`
    /// — through [`RunnerLogMemo`], once per verdict.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    universe_admitted: Vec<&'a crate::composition::universe_gate::UniverseExclusion>,
    /// The KR sessions' X-1 floors computed this tick (`regular_sessions.rs`).
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    x1_floors: &'a [crate::composition::regular_sessions::KrX1Reading],
    /// The session inputs set this tick (`derive.rs` "Session activity").
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    session_inputs: &'a [crate::composition::runner::SessionInputsRecord],
    /// What the regular-session book read this tick, per market.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    regular_sessions: &'a [(
        stock_domain::market::MarketId,
        crate::composition::regular_sessions::RegularReadReport,
    )],
    /// The lane faults common truth applied (SB-40 (c)).
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    lane_faults: &'a [crate::composition::runner::LaneFaultNote],
    /// What the discovery planner could not use, once per scope, code and
    /// session.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    discovery_faults: &'a [crate::composition::discovery::PlanFault],
    #[serde(skip_serializing_if = "is_zero")]
    lane_faults_dropped: usize,
    /// The planning pass per market, when it changed (`RestingLine`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    resting: Vec<RestingLine>,
    /// The held lots whose missing entry ATR the tick could not freeze, with why
    /// (`TickReport::entry_atr_unfilled`, OVERHAUL-1103 item 1).
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    entry_atr_unfilled: &'a [String],
    /// OVERHAUL-1103 O-17: the lots' earnings notes, each once a lot and event
    /// (`TickReport::lot_earnings`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    lot_earnings: Vec<&'a crate::composition::runner::LotEarnings>,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

#[derive(Serialize)]
struct EscalationLine<'a> {
    position_id: &'a str,
    cause: &'static str,
    reason: &'static str,
    detail: &'a str,
}

#[derive(Serialize)]
struct ClosedLine<'a> {
    candidate_id: &'a str,
    why: &'static str,
    evidence_refs: &'a [String],
}

/// One daily feed's generation as a structured log line
/// (`SHADOW_DAILY_FEED`), at boot and whenever the feed is reopened: the
/// partition and generation, the rows it hands common truth and what its
/// universe left out (`universe.outside_rows`, `outside_statements`,
/// `outside_instruments` — zero stated as zero, never omitted).
pub fn daily_feed_log(name: &str, provenance: &SourceProvenance) -> serde_json::Result<String> {
    serde_json::to_string(&serde_json::json!({
        "event": "SHADOW_DAILY_FEED",
        "source": name,
        "partition": provenance.partition,
        "generation": provenance.generation,
        "rows": provenance.rows,
        "universe": provenance.universe,
    }))
}

/// One runner tick as a structured log line (`SHADOW_RUNNER_TICK`) when it
/// carries what an operator acts on: a refused commit, a producer refusal, a
/// management escalation, a closed candidate, a KR session floor set, a KR
/// discovery the universe gate left out or a broker note of step ④¾
/// (`TickReport::broker_notes`, FIX-1025 A10). `None` for a tick that carries
/// none of them. Every gate verdict of the tick is in the line; the runner's
/// loop logs through [`RunnerLogMemo`] instead.
pub fn runner_log(report: &TickReport) -> serde_json::Result<Option<String>> {
    runner_line(
        report,
        report.universe_excluded.iter().collect(),
        report.universe_admitted.iter().collect(),
        (Vec::new(), report.lot_earnings.iter().collect()),
    )
}

/// One market's planning pass on the tick line (`TickReport::resting`, `runner/resting.rs`),
/// through [`RunnerLogMemo`] when it differs from the last one logged: the seats, the drafts,
/// and why the others were not drafted — each skip code with how many and up to three of them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct RestingLine {
    market: &'static str,
    resting: usize,
    planned: usize,
    drafted: usize,
    no_preview: usize,
    unseated: usize,
    stock_graded_out: usize,
    ai_graded_out: usize,
    /// OVERHAUL-1103 O-17: candidates held for an earnings event in the window, with the reading.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    earnings_held: Vec<(String, String)>,
    /// OVERHAUL-1103 O-18: D3 candidates the D3 filter left without a seat.
    d3_filtered_out: usize,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    skipped: BTreeMap<String, (usize, Vec<String>)>,
    /// OVERHAUL-1103 O-20: the candidates with no list preview by why — how many and up to three.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    no_preview_why: BTreeMap<String, (usize, Vec<String>)>,
    /// OVERHAUL-1103 D10: every seated candidate's pre-open read and verdict, whole — the record
    /// the measurement reads back (`runner/resting/pre_open.rs`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pre_open: Vec<crate::composition::runner::PreOpenDecision>,
}

impl RestingLine {
    fn of(pass: &crate::composition::runner::RestingPass) -> RestingLine {
        let by_code = |pairs: &[(String, String)]| {
            let mut by: BTreeMap<String, (usize, Vec<String>)> = BTreeMap::new();
            for (candidate, why) in pairs {
                let code = why.split(':').next().unwrap_or(why).trim().to_owned();
                let entry = by.entry(code).or_default();
                entry.0 += 1;
                if entry.1.len() < 3 {
                    entry.1.push(candidate.clone());
                }
            }
            by
        };
        let skipped = by_code(&pass.skipped);
        let no_preview_why = by_code(&pass.no_preview_why);
        RestingLine {
            market: pass.market,
            resting: pass.resting.len(),
            planned: pass.planned.len(),
            drafted: pass.drafted,
            no_preview: pass.no_preview,
            unseated: pass.unseated.len(),
            stock_graded_out: pass.stock_graded_out.len(),
            ai_graded_out: pass.ai_graded_out.len(),
            earnings_held: pass.earnings_held.clone(),
            d3_filtered_out: pass.d3_filtered_out.len(),
            skipped,
            no_preview_why,
            pre_open: pass.pre_open.clone(),
        }
    }
}

/// The §2 gates' verdicts already logged, so each reaches the log once
/// (10-27: the producers signal the same discoveries every tick and the gates
/// judge them again, so `universe_excluded` alone made a `SHADOW_RUNNER_TICK`
/// line of ~43 KB a tick, `stack.log` rotated every 20–60 minutes and the
/// rotation pruned the 07:57 death's words before anyone read them). A verdict
/// is its instrument, strategy, session and code: one that changes (a
/// `NOT_READY` that becomes `BELOW_LIQUIDITY`, an exclusion that is admitted
/// later) is logged again. The day's records (`candidate_day_gate`) still take
/// every verdict from the tick report itself.
#[derive(Debug, Default)]
pub struct RunnerLogMemo {
    seen: BTreeSet<(bool, String, String, NaiveDate, &'static str)>,
    /// The planning pass's last summary logged per market (2026-11-03, O-15: the pass refused
    /// every pre-open draft for two weeks and no line said so).
    resting: BTreeMap<&'static str, RestingLine>,
    /// OVERHAUL-1103 O-17: the lots' earnings notes logged, by lot and event day.
    lot_earnings: BTreeSet<(String, NaiveDate)>,
}

/// How many sessions behind the newest verdict the memo keeps.
const RUNNER_LOG_MEMO_DAYS: i64 = 7;

impl RunnerLogMemo {
    /// [`runner_log`] with the verdicts this memo has logged before left out.
    pub fn line(&mut self, report: &TickReport) -> serde_json::Result<Option<String>> {
        let excluded = self.fresh(false, &report.universe_excluded);
        let admitted = self.fresh(true, &report.universe_admitted);
        self.prune();
        let mut resting = Vec::new();
        for pass in &report.resting {
            let line = RestingLine::of(pass);
            if self.resting.get(pass.market) != Some(&line) {
                self.resting.insert(pass.market, line.clone());
                resting.push(line);
            }
        }
        // OVERHAUL-1103 O-17: each lot's earnings note once a lot and event.
        let lot_earnings: Vec<&crate::composition::runner::LotEarnings> = report
            .lot_earnings
            .iter()
            .filter(|note| self.lot_earnings.insert((note.lot_id.clone(), note.date)))
            .collect();
        runner_line(report, excluded, admitted, (resting, lot_earnings))
    }

    /// Forgets the verdicts of sessions more than [`RUNNER_LOG_MEMO_DAYS`]
    /// behind the newest one it holds.
    fn prune(&mut self) {
        if let Some(newest) = self.seen.iter().map(|key| key.3).max() {
            let floor = newest - chrono::Duration::days(RUNNER_LOG_MEMO_DAYS);
            self.seen.retain(|key| key.3 >= floor);
        }
    }

    fn fresh<'a>(
        &mut self,
        admitted: bool,
        verdicts: &'a [crate::composition::universe_gate::UniverseExclusion],
    ) -> Vec<&'a crate::composition::universe_gate::UniverseExclusion> {
        verdicts
            .iter()
            .filter(|verdict| {
                self.seen.insert((
                    admitted,
                    verdict.instrument.clone(),
                    verdict.strategy.clone(),
                    verdict.session,
                    verdict.code,
                ))
            })
            .collect()
    }
}

fn runner_line<'a>(
    report: &'a TickReport,
    universe_excluded: Vec<&'a crate::composition::universe_gate::UniverseExclusion>,
    universe_admitted: Vec<&'a crate::composition::universe_gate::UniverseExclusion>,
    (resting, lot_earnings): (
        Vec<RestingLine>,
        Vec<&'a crate::composition::runner::LotEarnings>,
    ),
) -> serde_json::Result<Option<String>> {
    if report.refused.is_none()
        && resting.is_empty()
        && lot_earnings.is_empty()
        && report.refusals.is_empty()
        && report.escalations.is_empty()
        && report.broker_notes.is_empty()
        && report.candidates_closed.is_empty()
        && report.triggers_unplanned.is_empty()
        && report.liquidity_floors.is_empty()
        && universe_excluded.is_empty()
        && report.watch_excluded.is_empty()
        && report.ranks.is_empty()
        && universe_admitted.is_empty()
        && report.x1_floors.is_empty()
        && report.session_inputs.is_empty()
        && report.regular_sessions.is_empty()
        && report.lane_faults.is_empty()
        && report.discovery_faults.is_empty()
        && report.lane_faults_dropped == 0
        && report.entry_atr_unfilled.is_empty()
    {
        return Ok(None);
    }
    serde_json::to_string(&RunnerLine {
        event: "SHADOW_RUNNER_TICK",
        at_ns: report.now.unix_ns,
        tick_seq: report.tick_seq,
        refused: report.refused,
        refusals: &report.refusals,
        escalations: report
            .escalations
            .iter()
            .map(|escalation| EscalationLine {
                position_id: &escalation.position_id,
                cause: escalation.cause.code(),
                reason: escalation.reason.code(),
                detail: &escalation.detail,
            })
            .collect(),
        candidates_closed: report
            .candidates_closed
            .iter()
            .map(|closed| ClosedLine {
                candidate_id: closed.candidate_id.as_str(),
                why: closed.why.code(),
                evidence_refs: &closed.evidence_refs,
            })
            .collect(),
        triggers_unplanned: &report.triggers_unplanned,
        account_not_ready: &report.account_not_ready,
        broker_notes: &report.broker_notes,
        liquidity_floors: &report.liquidity_floors,
        universe_excluded,
        watch_excluded: &report.watch_excluded,
        ranks: &report.ranks,
        universe_admitted,
        x1_floors: &report.x1_floors,
        session_inputs: &report.session_inputs,
        regular_sessions: &report.regular_sessions,
        lane_faults: &report.lane_faults,
        discovery_faults: &report.discovery_faults,
        lane_faults_dropped: report.lane_faults_dropped,
        resting,
        entry_atr_unfilled: &report.entry_atr_unfilled,
        lot_earnings,
    })
    .map(Some)
}

#[derive(Serialize)]
struct ExecdLine<'a> {
    event: &'static str,
    report: &'a DriverReport,
}

/// How often [`ExecdLog`] summarizes execd's steps: `[U]` one minute.
pub const EXECD_SUMMARY_INTERVAL_NS: i64 = 60_000_000_000;

/// The conditions an execd step can be in for many steps running — each is
/// logged when it sets in, not on every step it lasts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ExecdLevels {
    /// Due reconciles were left for a later step (per-step bound, outbox
    /// budget, a queued intent on the pair).
    pub reconcile_backlog: bool,
    /// Listed intents were left for a later step.
    pub drive_backlog: bool,
    /// Bars knowable at the step were held back by the per-advance bound.
    pub tape_backlog: bool,
    /// The feed could not read or state something.
    pub feed_degraded: bool,
    /// The host refused a reconcile.
    pub reconcile_refused: bool,
    /// A reconcile was skipped because the wall clock stood behind the pair's
    /// last answer.
    pub clock_behind: bool,
    /// The runner's HOT demand could not be followed (unreadable or stale):
    /// the last demand read is followed meanwhile.
    pub demand_fault: bool,
    /// An account no venue books is isolated (`DriverReport::isolated`): its
    /// orders are not driven, an operator decides.
    pub isolated: bool,
}

impl ExecdLevels {
    const NAMES: [&'static str; 8] = [
        "reconcile_backlog",
        "drive_backlog",
        "tape_backlog",
        "feed_degraded",
        "reconcile_refused",
        "clock_behind",
        "demand_fault",
        "isolated",
    ];

    fn of(report: &DriverReport) -> ExecdLevels {
        ExecdLevels {
            reconcile_backlog: report.reconcile_deferred > 0,
            drive_backlog: report.deferred > 0,
            tape_backlog: report.feed.backlog > 0,
            feed_degraded: !report.feed.degraded.is_empty(),
            reconcile_refused: !report.reconcile_refused.is_empty(),
            clock_behind: report.reconcile_clock_skipped > 0,
            demand_fault: report.demand_fault.is_some(),
            isolated: !report.isolated.is_empty(),
        }
    }

    const fn flags(self) -> [bool; 8] {
        [
            self.reconcile_backlog,
            self.drive_backlog,
            self.tape_backlog,
            self.feed_degraded,
            self.reconcile_refused,
            self.clock_behind,
            self.demand_fault,
            self.isolated,
        ]
    }

    fn from_flags(flags: [bool; 8]) -> ExecdLevels {
        ExecdLevels {
            reconcile_backlog: flags[0],
            drive_backlog: flags[1],
            tape_backlog: flags[2],
            feed_degraded: flags[3],
            reconcile_refused: flags[4],
            clock_behind: flags[5],
            demand_fault: flags[6],
            isolated: flags[7],
        }
    }

    fn union(self, other: ExecdLevels) -> ExecdLevels {
        let (a, b) = (self.flags(), other.flags());
        ExecdLevels::from_flags(std::array::from_fn(|i| a[i] || b[i]))
    }

    fn intersection(self, other: ExecdLevels) -> ExecdLevels {
        let (a, b) = (self.flags(), other.flags());
        ExecdLevels::from_flags(std::array::from_fn(|i| a[i] && b[i]))
    }

    /// The names of the conditions set in `self` and not in `other`.
    fn beyond(self, other: ExecdLevels) -> Vec<&'static str> {
        let (a, b) = (self.flags(), other.flags());
        ExecdLevels::NAMES
            .iter()
            .enumerate()
            .filter(|(i, _)| a[*i] && !b[*i])
            .map(|(_, name)| *name)
            .collect()
    }
}

/// What a summary window of execd's steps added up to.
#[derive(Clone, Debug, Default, Serialize)]
struct ExecdWindow {
    steps: u64,
    reconciled: u64,
    /// Of those, made on a new intent's request.
    reconcile_requested: u64,
    /// The largest reconcile scope a step of the window had.
    reconcile_scope_max: usize,
    reconcile_deferred_max: usize,
    /// Due reconciles the window left for lack of outbox room (the runtime's
    /// acknowledgements), summed over its steps.
    reconcile_deferred_outbox: u64,
    /// The most demand-only pairs a step left out of scope as out of session.
    reconcile_out_of_session_max: usize,
    /// Per market, how long a pair waited between two accepted answers
    /// (lead 46 2026-10-13): count, p50, p95 and max.
    #[serde(serialize_with = "revisit_summary")]
    revisit: BTreeMap<&'static str, RevisitHistogram>,
    reconcile_refused: u64,
    reconcile_clock_skipped: u64,
    queued_max: usize,
    deferred_max: usize,
    drives: u64,
    polls: u64,
    fills: u64,
    filled_qty: i64,
    refused: u64,
    markers: u64,
    bars_released: u64,
    points_admitted: u64,
    tape_backlog_max: usize,
    revisions_ignored: u64,
    late_bars: u64,
    points_behind_tape: u64,
    bars_unclassified: u64,
    bars_malformed: u64,
    degraded: u64,
    /// The first distinct feed degradations and reconcile refusals of the
    /// window, [`ExecdLog::SAMPLES`] of each at most.
    degraded_samples: Vec<String>,
    refusal_samples: Vec<String>,
    /// The first distinct isolated accounts of the window, `account: why`.
    isolated_samples: Vec<String>,
}

impl ExecdWindow {
    fn add(&mut self, report: &DriverReport) {
        let feed = &report.feed;
        let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
        self.steps += 1;
        self.reconciled += count(report.reconciled.len());
        self.reconcile_requested += count(report.reconcile_requested);
        self.reconcile_scope_max = self.reconcile_scope_max.max(report.reconcile_scope);
        self.reconcile_deferred_max = self.reconcile_deferred_max.max(report.reconcile_deferred);
        self.reconcile_deferred_outbox += count(report.reconcile_deferred_outbox);
        self.reconcile_out_of_session_max = self
            .reconcile_out_of_session_max
            .max(report.reconcile_out_of_session);
        for (market, interval_ns) in &report.revisits {
            self.revisit
                .entry(market.code())
                .or_default()
                .add(*interval_ns);
        }
        self.reconcile_refused += count(report.reconcile_refused.len());
        self.reconcile_clock_skipped += count(report.reconcile_clock_skipped);
        self.queued_max = self.queued_max.max(report.queued);
        self.deferred_max = self.deferred_max.max(report.deferred);
        self.drives += count(report.drives);
        self.polls += count(report.polls);
        self.fills += count(report.fills);
        self.filled_qty = self.filled_qty.saturating_add(report.filled_qty);
        self.refused += count(report.refused.len());
        self.markers += count(feed.markers);
        self.bars_released += count(feed.bars_released);
        self.points_admitted += count(feed.points_admitted);
        self.tape_backlog_max = self.tape_backlog_max.max(feed.backlog);
        self.revisions_ignored += count(feed.revisions_ignored);
        self.late_bars += count(feed.late_bars);
        self.points_behind_tape += count(feed.points_behind_tape);
        self.bars_unclassified += count(feed.bars_unclassified);
        self.bars_malformed += count(feed.bars_malformed);
        self.degraded += count(feed.degraded.len());
        sample(&mut self.degraded_samples, feed.degraded.iter().cloned());
        sample(
            &mut self.degraded_samples,
            report.demand_fault.iter().cloned(),
        );
        // The driver's own faults (an unreadable kill switch).
        sample(&mut self.degraded_samples, report.faults.iter().cloned());
        sample(&mut self.isolated_samples, report.isolated.iter().cloned());
        sample(
            &mut self.refusal_samples,
            report.reconcile_refused.iter().map(|refusal| {
                format!(
                    "{}/{}: {}",
                    refusal.account_id, refusal.instrument_id, refusal.reason
                )
            }),
        );
    }
}

/// Upper bounds, in seconds, of the revisit histogram's buckets; a last
/// bucket holds everything longer.
const REVISIT_BUCKETS_S: [i64; 16] = [
    1, 2, 3, 5, 7, 10, 15, 20, 30, 45, 60, 90, 120, 180, 300, 600,
];

/// The revisit intervals of one market in one summary window, in fixed
/// buckets: bounded whatever the scope, and a quantile is read as the bucket
/// it falls in ("at most N s").
#[derive(Clone, Debug, Default)]
struct RevisitHistogram {
    counts: [u64; REVISIT_BUCKETS_S.len() + 1],
    max_ns: i64,
}

impl RevisitHistogram {
    fn add(&mut self, interval_ns: i64) {
        let bucket = REVISIT_BUCKETS_S
            .iter()
            .position(|&bound| interval_ns <= bound * 1_000_000_000)
            .unwrap_or(REVISIT_BUCKETS_S.len());
        self.counts[bucket] = self.counts[bucket].saturating_add(1);
        self.max_ns = self.max_ns.max(interval_ns);
    }

    /// The upper bound, in seconds, of the bucket holding the `q`-th quantile
    /// (nearest rank); `None` past the last bound or when empty.
    fn quantile_le_s(&self, q: f64) -> Option<i64> {
        let total: u64 = self.counts.iter().sum();
        if total == 0 {
            return None;
        }
        // Nearest rank: the smallest count whose cumulative share reaches q.
        let rank = ((q * total as f64).ceil() as u64).clamp(1, total);
        let mut seen = 0;
        for (index, count) in self.counts.iter().enumerate() {
            seen += count;
            if seen >= rank {
                return REVISIT_BUCKETS_S.get(index).copied();
            }
        }
        None
    }
}

/// The window's revisit histograms as `{market: {n, p50_le_s, p95_le_s,
/// max_s}}` — a quantile past the last bucket is `null` and `max_s` says how
/// far.
fn revisit_summary<S: serde::Serializer>(
    revisit: &BTreeMap<&'static str, RevisitHistogram>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut map = serializer.serialize_map(Some(revisit.len()))?;
    for (market, histogram) in revisit {
        map.serialize_entry(
            market,
            &serde_json::json!({
                "n": histogram.counts.iter().sum::<u64>(),
                "p50_le_s": histogram.quantile_le_s(0.5),
                "p95_le_s": histogram.quantile_le_s(0.95),
                "max_s": histogram.max_ns as f64 / 1e9,
            }),
        )?;
    }
    map.end()
}

/// Keeps the first [`ExecdLog::SAMPLES`] distinct `items` in `samples`.
fn sample(samples: &mut Vec<String>, items: impl Iterator<Item = String>) {
    for item in items {
        if samples.len() >= ExecdLog::SAMPLES {
            return;
        }
        if !samples.contains(&item) {
            samples.push(item);
        }
    }
}

#[derive(Serialize)]
struct ExecdStateLine<'a> {
    event: &'static str,
    at_ns: i64,
    /// The conditions that set in at this step.
    set: Vec<&'static str>,
    levels: ExecdLevels,
    /// What the step said about them.
    reconcile_deferred: usize,
    deferred: usize,
    tape_backlog: usize,
    degraded: &'a [String],
    reconcile_refused: &'a [crate::execution::driver::ReconcileRefusal],
    reconcile_clock_skipped: usize,
    reconcile_scope: usize,
    demand_fault: Option<&'a str>,
    isolated: &'a [String],
}

#[derive(Serialize)]
struct ExecdSummaryLine<'a> {
    event: &'static str,
    from_ns: i64,
    to_ns: i64,
    /// The conditions in force at the end of the window.
    levels: ExecdLevels,
    /// The conditions that did not recur during the window and are over.
    cleared: Vec<&'static str>,
    window: &'a ExecdWindow,
}

/// Execd's structured log lines, rate-bounded (module doc: `rust/stock-host`
/// README, "Structured stderr lines").
///
/// Per step, at most:
///
/// * `SHADOW_EXECD_TICK` — the whole [`DriverReport`] — when the step acted:
///   a drive other than a poll the venue answered with nothing, a fill, a
///   refused drive, a restore, a session-close marker, or a paper venue that
///   acted ([`PaperTickReport::acted`]: an event taken or refused, a notice
///   it could not use, a row restatement).
/// * `SHADOW_EXECD_STATE` when one of [`ExecdLevels`] sets in, naming it and
///   what the step said about it.
///
/// And once a window ([`EXECD_SUMMARY_INTERVAL_NS`]): `SHADOW_EXECD_SUMMARY`,
/// the window's counts, the conditions still in force and the ones that did
/// not recur during it (`cleared`), and the first distinct degradations and
/// refusals. A condition is cleared only at a window's end, so one that comes
/// and goes costs a line when it sets in and nothing more within a window.
#[derive(Debug, Default)]
pub struct ExecdLog {
    levels: ExecdLevels,
    seen: ExecdLevels,
    window: ExecdWindow,
    from: Option<Time>,
}

impl ExecdLog {
    /// Distinct degradations and refusals a summary carries.
    pub const SAMPLES: usize = 5;

    /// A log with nothing seen yet.
    pub fn new() -> ExecdLog {
        ExecdLog::default()
    }

    /// The lines for one step at `now`, in order.
    ///
    /// # Errors
    ///
    /// A line that does not serialize.
    pub fn step(&mut self, report: &DriverReport, now: Time) -> serde_json::Result<Vec<String>> {
        let mut lines = Vec::new();
        let from = *self.from.get_or_insert(now);
        let acted = report.drives > report.polls.saturating_sub(report.polls_answered)
            || report.fills > 0
            || !report.refused.is_empty()
            || report.restored_orders > 0
            || report.feed.markers > 0
            || report.paper.iter().any(PaperTickReport::acted);
        if acted {
            lines.push(serde_json::to_string(&ExecdLine {
                event: "SHADOW_EXECD_TICK",
                report,
            })?);
        }
        let levels = ExecdLevels::of(report);
        let set = levels.beyond(self.levels);
        if !set.is_empty() {
            self.levels = self.levels.union(levels);
            lines.push(serde_json::to_string(&ExecdStateLine {
                event: "SHADOW_EXECD_STATE",
                at_ns: now.unix_ns,
                set,
                levels: self.levels,
                reconcile_deferred: report.reconcile_deferred,
                deferred: report.deferred,
                tape_backlog: report.feed.backlog,
                degraded: &report.feed.degraded,
                reconcile_refused: &report.reconcile_refused,
                reconcile_clock_skipped: report.reconcile_clock_skipped,
                reconcile_scope: report.reconcile_scope,
                demand_fault: report.demand_fault.as_deref(),
                isolated: &report.isolated,
            })?);
        }
        self.seen = self.seen.union(levels);
        self.window.add(report);
        if now.monotonic_ns.saturating_sub(from.monotonic_ns) >= EXECD_SUMMARY_INTERVAL_NS {
            let cleared = self.levels.beyond(self.seen);
            self.levels = self.levels.intersection(self.seen);
            lines.push(serde_json::to_string(&ExecdSummaryLine {
                event: "SHADOW_EXECD_SUMMARY",
                from_ns: from.unix_ns,
                to_ns: now.unix_ns,
                levels: self.levels,
                cleared,
                window: &self.window,
            })?);
            self.window = ExecdWindow::default();
            self.seen = ExecdLevels::default();
            self.from = Some(now);
        }
        Ok(lines)
    }
}

/// Execd's broker conditions in Shadow, from the venues' own books
/// (`crate::execution::driver`, "The whole-book reconcile, and draining").
///
/// In Shadow the venue is the broker, so what `IMP-60` §8 asks of execd —
/// `CREDENTIAL_HEALTH`, `BROKER_READ`, `RECONCILE` — is stated from the venue:
///
/// * `CREDENTIAL_HEALTH` is met: the Shadow venue is the broker and uses no
///   broker credential. Whether the process holds one it must not is the
///   host's to judge (credential ownership in the host sample), and the host's
///   refusal overrides this statement.
/// * `BROKER_READ` is met while the last whole-book reconcile read the venues'
///   books and is younger than [`RECONCILE_VALIDITY_NS`].
/// * `RECONCILE` is met while that reconcile found execd's book and the
///   venues' in agreement; otherwise it is not met, and the statement names
///   the divergences — which is what a held §10 `RECONCILE_PENDING_BROKER`
///   then reports (`Snapshot::shutdown_hold`).
///
/// `EXECUTION_MODE_LOADED` is met once the Shadow venue has opened with its
/// execution modes — the Shadow books and every declared paper venue's
/// authority ([`VenueReadiness::mode_loaded`], `local.rs` after
/// `ShadowExecd::open`; SB-48 D-6) — and not met before: execd becomes `READY`
/// when all four hold, and a condition lost after that is `DEGRADED`.
///
/// A reconcile is due at the first step, every [`RECONCILE_INTERVAL_NS`], and
/// at every step while execd drains — the shutdown's reconcile is made at the
/// instant it is judged.
#[derive(Debug, Default)]
pub struct VenueReadiness {
    last: Option<(Time, std::result::Result<BookReconcile, String>)>,
    /// What the opened venue loaded (`EXECUTION_MODE_LOADED`'s evidence);
    /// `None` until it opened.
    mode: Option<String>,
}

#[derive(Serialize)]
struct BookReconcileLine<'a> {
    event: &'static str,
    at_ns: i64,
    matched: Option<bool>,
    reconcile: Option<&'a BookReconcile>,
    refused: Option<&'a str>,
}

impl VenueReadiness {
    /// Nothing reconciled yet.
    pub fn new() -> VenueReadiness {
        VenueReadiness::default()
    }

    /// The venue opened with its execution modes, `evidence` naming them
    /// (SB-48 D-6): `EXECUTION_MODE_LOADED` is met from now on.
    pub fn mode_loaded(&mut self, evidence: impl Into<String>) {
        self.mode = Some(evidence.into());
    }

    /// Whether a whole-book reconcile is due at `now`.
    pub fn due(&self, now: Time, draining: bool) -> bool {
        draining
            || self.last.as_ref().is_none_or(|(at, _)| {
                now.monotonic_ns.saturating_sub(at.monotonic_ns) >= RECONCILE_INTERVAL_NS
            })
    }

    /// Records the reconcile made at `now`. Returns a `SHADOW_BOOK_RECONCILE`
    /// line when its verdict differs from the last one's: agreement turned to
    /// divergence or back, other divergences, a refusal.
    ///
    /// # Errors
    ///
    /// A line that does not serialize.
    pub fn note(
        &mut self,
        now: Time,
        result: Result<BookReconcile>,
    ) -> serde_json::Result<Option<String>> {
        let result = result.map_err(|error| error.to_string());
        let verdict = |result: &std::result::Result<BookReconcile, String>| match result {
            Ok(reconcile) => Ok(reconcile.divergences.clone()),
            Err(error) => Err(error.clone()),
        };
        let changed = self
            .last
            .as_ref()
            .is_none_or(|(_, last)| verdict(last) != verdict(&result));
        let line = if changed {
            Some(serde_json::to_string(&BookReconcileLine {
                event: "SHADOW_BOOK_RECONCILE",
                at_ns: now.unix_ns,
                matched: result.as_ref().ok().map(BookReconcile::matched),
                reconcile: result.as_ref().ok(),
                refused: result.as_ref().err().map(String::as_str),
            })?)
        } else {
            None
        };
        self.last = Some((now, result));
        Ok(line)
    }

    /// The three statements, as of `now`.
    ///
    /// # Errors
    ///
    /// A statement the lifecycle kernel refuses (a negative instant).
    pub fn statements(&self, now: Time) -> Result<Vec<ConditionStatement>> {
        let state = |condition, met: bool, evidence: String| -> Result<ConditionStatement> {
            ConditionStatement::new(
                condition,
                if met {
                    ConditionStatus::Met
                } else {
                    ConditionStatus::NotMet
                },
                EvidenceRef::new(evidence).map_err(composition)?,
                now.unix_ns,
            )
            .map_err(composition)
        };
        let mut statements = vec![state(
            ReadyCondition::CredentialHealth,
            true,
            "SHADOW_VENUE: the Shadow book is the broker; no broker credential is used".into(),
        )?];
        let (read, reconciled) = match &self.last {
            None => (
                (
                    false,
                    "SHADOW_BOOK_NOT_READ: no whole-book reconcile yet".to_string(),
                ),
                (
                    false,
                    "SHADOW_BOOK_NOT_READ: no whole-book reconcile yet".to_string(),
                ),
            ),
            Some((at, Err(error))) => {
                let why = format!("SHADOW_BOOK_REFUSED at {}: {error}", at.unix_ns);
                ((false, why.clone()), (false, why))
            }
            Some((at, Ok(_)))
                if now.monotonic_ns.saturating_sub(at.monotonic_ns) > RECONCILE_VALIDITY_NS =>
            {
                let why = format!(
                    "SHADOW_BOOK_STALE: the last whole-book reconcile ({}) is older than {} ms",
                    at.unix_ns,
                    RECONCILE_VALIDITY_NS / 1_000_000
                );
                ((false, why.clone()), (false, why))
            }
            Some((at, Ok(reconcile))) => {
                let read = format!(
                    "shadow venue books read at {}: {} accounts, {} broker orders",
                    at.unix_ns, reconcile.accounts, reconcile.orders
                );
                let reconciled = if reconcile.matched() {
                    (
                        true,
                        format!(
                            "shadow book reconcile at {}: execd and the venues agree on {} orders \
                             ({} working), {} positions and {} cash balances",
                            at.unix_ns,
                            reconcile.orders,
                            reconcile.working,
                            reconcile.positions,
                            reconcile.accounts
                        ),
                    )
                } else {
                    let shown: Vec<&str> = reconcile
                        .divergences
                        .iter()
                        .take(ExecdLog::SAMPLES)
                        .map(String::as_str)
                        .collect();
                    (
                        false,
                        format!(
                            "SHADOW_BOOK_DIVERGED at {}: {} divergences: {}{}",
                            at.unix_ns,
                            reconcile.divergences.len(),
                            shown.join("; "),
                            if reconcile.divergences.len() > shown.len() {
                                "; …"
                            } else {
                                ""
                            }
                        ),
                    )
                };
                ((true, read), reconciled)
            }
        };
        statements.push(state(ReadyCondition::BrokerRead, read.0, read.1)?);
        statements.push(match &self.mode {
            Some(evidence) => state(ReadyCondition::ExecutionModeLoaded, true, evidence.clone())?,
            None => state(
                ReadyCondition::ExecutionModeLoaded,
                false,
                "EXECUTION_MODE_NOT_LOADED: the Shadow venue has not opened".into(),
            )?,
        });
        statements.push(state(
            ReadyCondition::Reconcile,
            reconciled.0,
            reconciled.1,
        )?);
        Ok(statements)
    }
}

#[derive(Serialize)]
struct RolloverLine<'a> {
    event: &'static str,
    rollover: &'a Rollover,
}

/// A venue rollover as a structured log line (`SHADOW_VENUE_ROLLOVER`).
pub fn rollover_log(rollover: &Rollover) -> serde_json::Result<String> {
    serde_json::to_string(&RolloverLine {
        event: "SHADOW_VENUE_ROLLOVER",
        rollover,
    })
}

#[derive(Serialize)]
struct PaperVenueLine<'a> {
    event: &'static str,
    at_ns: i64,
    #[serde(flatten)]
    status: &'a PaperVenueStatus,
    /// The holdings the account's last line stated, unchanged (shares and average): this line
    /// leaves them out (`broker_cash.balance.holdings` empty) and names how many there are
    /// ([`PaperVenueLog`]). Absent when the line states them.
    #[serde(skip_serializing_if = "Option::is_none")]
    holdings_as_before: Option<usize>,
}

/// The file under execd's state directory that states every declared paper
/// venue's status ([`PaperStatusFile`]) for a reader without execd's log —
/// the desk's read model reads it whole and closes it.
pub const PAPER_STATUS_FILE: &str = "paper_venue_status.json";

/// [`PAPER_STATUS_FILE`]'s schema.
pub const PAPER_STATUS_SCHEMA: &str = "paper_venue_status.v1";

#[derive(Serialize)]
struct PaperStatusDocument<'a> {
    schema: &'static str,
    produced_at_ns: i64,
    producer: String,
    venues: &'a [PaperVenueStatus],
}

/// Execd's [`PAPER_STATUS_FILE`]: `{schema, produced_at_ns, producer,
/// venues}` with `venues` the [`PaperVenueStatus`] list in account order
/// (`state` `ENABLED`/`DISABLED`, `reason_code`, `degraded`, …), written
/// whole — a staging file renamed over it — at boot and whenever a status
/// differs in anything from the one last written, its instants included: every
/// broker read restates the cash observation (`broker_cash`), so the file is
/// rewritten at every read and its figures are never older than the read
/// (FIX-1025 B1(a): the desk's account readout reads it). The log line is a
/// separate rule ([`PaperVenueLog`]): it is written only when what the status
/// says changes, never for a new instant alone. A deployment declaring no
/// paper venue writes nothing, unless a file of an earlier one is there: it
/// is then restated with no venue, so it never speaks for venues that are
/// gone. A write that fails is tried again at the next step.
#[derive(Debug)]
pub struct PaperStatusFile {
    state_dir: PathBuf,
    producer: String,
    due: bool,
    last_error: Option<String>,
    /// The statuses last written; `Some(empty)` for a deployment with nothing
    /// to state, so its empty steps write nothing.
    written: Option<Vec<PaperVenueStatus>>,
}

impl PaperStatusFile {
    /// The file under `state_dir`, due at the first [`PaperStatusFile::step`]
    /// when `declared` or when a file is already there.
    pub fn new(state_dir: impl Into<PathBuf>, declared: bool) -> PaperStatusFile {
        let state_dir = state_dir.into();
        let due = declared || state_dir.join(PAPER_STATUS_FILE).exists();
        PaperStatusFile {
            state_dir,
            producer: format!("stock-execd:{}", std::process::id()),
            due,
            last_error: None,
            written: (!due).then(Vec::new),
        }
    }

    /// Writes `statuses` when they differ from the ones last written (an
    /// instant counts) or a write is still due. Returns a line the first time
    /// a write fails (once per distinct failure).
    pub fn step(&mut self, statuses: &[PaperVenueStatus], now: Time) -> Option<String> {
        if !self.due && self.written.as_deref() == Some(statuses) {
            return None;
        }
        self.due = true;
        match self.write(statuses, now) {
            Ok(()) => {
                self.due = false;
                self.last_error = None;
                self.written = Some(statuses.to_vec());
                None
            }
            Err(error) => {
                let reason = format!("paper venue status file not written: {}", error.kind());
                let first = self.last_error.as_deref() != Some(reason.as_str());
                self.last_error = Some(reason.clone());
                first.then_some(reason)
            }
        }
    }

    fn write(&self, statuses: &[PaperVenueStatus], now: Time) -> std::io::Result<()> {
        use std::io::Write;
        let path = self.state_dir.join(PAPER_STATUS_FILE);
        let staging = self
            .state_dir
            .join(format!(".{PAPER_STATUS_FILE}.tmp-{}", std::process::id()));
        let bytes = serde_json::to_vec_pretty(&PaperStatusDocument {
            schema: PAPER_STATUS_SCHEMA,
            produced_at_ns: now.unix_ns,
            producer: self.producer.clone(),
            venues: statuses,
        })
        .map_err(std::io::Error::other)?;
        {
            let mut file = std::fs::File::create(&staging)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        // A reader holding the file open for a moment makes the rename fail
        // on Windows; the next step writes again, so a short retry is enough.
        let mut last = None;
        for attempt in 0..3_u64 {
            match std::fs::rename(&staging, &path) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    last = Some(error);
                    std::thread::sleep(std::time::Duration::from_millis(20 * (attempt + 1)));
                }
            }
        }
        let _ = std::fs::remove_file(&staging);
        Err(last.unwrap_or_else(|| std::io::Error::other("rename failed")))
    }
}

/// Each paper venue's readiness ([`ShadowExecd::paper_status`]) as execd's
/// `PAPER_VENUE_STATUS` lines: one per account when its status first is and
/// whenever what it says changes ([`log_identity`]) — order capability,
/// new-risk readiness, every reason it is not ready, the contest list's
/// generation, the orders handed to an operator, the cash figures and their
/// quality, the shares held. The reasons are fixed sentences, so an unchanged
/// venue costs no line. An instant alone (the cash observation's, the
/// balance's, the two reads' and the orders read's) or a holding's price moving
/// with the market is no change: those moved at every broker read and made the
/// line 60 MB a day (FIX-1025 B1(a)), and the reads' instants alone still made
/// 3,421 of 3,454 lines in 4.3 h with every market closed (DESK-1101 P3-5,
/// 2026-11-01 `stack.log`); the status file ([`PaperStatusFile`]) still restates
/// them at every read.
///
/// OVERHAUL-1103 item 5 (P3-5, 11-03 16:50–17:50 `stack.log` 22 MB/h, 2,096 of its lines this
/// one at 9.7 KB): a reason's age in milliseconds (`BROKER_READ_STALE: balance read 25010 ms
/// ago, …`) is no change either — it moved at every step (1,616 KR lines in the hour, 88 once
/// the ages are left out); and a line whose holdings — shares and average — are the ones the
/// account's last line stated leaves them out (`holdings_as_before`: how many), so a readiness
/// that flips with each broker read cycle costs about a kilobyte, not the whole balance.
#[derive(Debug, Default)]
pub struct PaperVenueLog {
    last: BTreeMap<String, PaperVenueStatus>,
    /// The holdings each account's last line stated, prices cleared ([`log_identity`]).
    holdings: BTreeMap<String, Vec<crate::execution::BrokerHoldingFacts>>,
}

/// `text` with every millisecond count (`<digits> ms`, a sign included) read as one: the age a
/// reason states moves at every step and is no change of what it says ([`PaperVenueLog`]).
fn without_ms_counts(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut digits = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c.is_ascii_digit() || (c == '-' && digits.is_empty()) {
            digits.push(c);
        } else {
            if !digits.is_empty() {
                let counted = digits.chars().any(|d| d.is_ascii_digit());
                if counted && rest.starts_with(" ms") {
                    out.push('#');
                } else {
                    out.push_str(&digits);
                }
                digits.clear();
            }
            out.push(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    out.push_str(&digits);
    out
}

/// What of `status` a `PAPER_VENUE_STATUS` line is written again for
/// ([`PaperVenueLog`]): the status with its instants and its market-moving
/// figures cleared — the cash observation's `as_of_ns` / `observed_at_ns` /
/// `valid_until_ns`, the balance's `as_of_ns` and total value, each holding's
/// price, value and P&L, the orders read's `as_of_ns`, and the two reads'
/// instants (`balance_at_ns` / `orders_at_ns` / `fresh_until_ns`, each kept as
/// read or not read). Its cash figures, quality, the shares held and their
/// average, the orders read's fills and whether the reads answered (`ok`) stay:
/// they move with a fill, a deposit or a fault.
fn log_identity(status: &PaperVenueStatus) -> PaperVenueStatus {
    let mut identity = status.clone();
    identity.degraded = identity
        .degraded
        .iter()
        .map(|reason| without_ms_counts(reason))
        .collect();
    if let Some(cash) = identity.broker_cash.as_mut() {
        cash.as_of_ns = None;
        cash.observed_at_ns = 0;
        cash.valid_until_ns = 0;
        if let Some(balance) = cash.balance.as_mut() {
            balance.as_of_ns = 0;
            balance.total_eval = None;
            for holding in &mut balance.holdings {
                holding.price = None;
                holding.eval_amount = None;
                holding.pnl = None;
                holding.pnl_rate_pct = None;
            }
            if let Some(orders) = balance.orders_read.as_mut() {
                orders.as_of_ns = 0;
            }
        }
        if let Some(reads) = cash.reads.as_mut() {
            reads.balance_at_ns = reads.balance_at_ns.map(|_| 0);
            reads.orders_at_ns = reads.orders_at_ns.map(|_| 0);
            reads.fresh_until_ns = reads.fresh_until_ns.map(|_| 0);
        }
    }
    identity
}

impl PaperVenueLog {
    /// A log with nothing seen yet.
    pub fn new() -> PaperVenueLog {
        PaperVenueLog::default()
    }

    /// The lines for `statuses` at `now`, in account order.
    ///
    /// # Errors
    ///
    /// A line that does not serialize.
    pub fn step(
        &mut self,
        statuses: &[PaperVenueStatus],
        now: Time,
    ) -> serde_json::Result<Vec<String>> {
        let mut lines = Vec::new();
        for status in statuses {
            let identity = log_identity(status);
            if self.last.get(&status.account_id) == Some(&identity) {
                continue;
            }
            let held = identity
                .broker_cash
                .as_ref()
                .and_then(|cash| cash.balance.as_ref())
                .map(|balance| &balance.holdings);
            let as_before = held.filter(|held| {
                !held.is_empty() && self.holdings.get(&status.account_id) == Some(*held)
            });
            let line = match as_before {
                Some(held) => {
                    let mut lean = status.clone();
                    if let Some(balance) = lean
                        .broker_cash
                        .as_mut()
                        .and_then(|cash| cash.balance.as_mut())
                    {
                        balance.holdings.clear();
                    }
                    serde_json::to_string(&PaperVenueLine {
                        event: "PAPER_VENUE_STATUS",
                        at_ns: now.unix_ns,
                        status: &lean,
                        holdings_as_before: Some(held.len()),
                    })?
                }
                None => serde_json::to_string(&PaperVenueLine {
                    event: "PAPER_VENUE_STATUS",
                    at_ns: now.unix_ns,
                    status,
                    holdings_as_before: None,
                })?,
            };
            lines.push(line);
            if let Some(held) = held {
                self.holdings
                    .insert(status.account_id.clone(), held.clone());
            }
            self.last.insert(status.account_id.clone(), identity);
        }
        Ok(lines)
    }
}

// ── the runner's paper accounts ──────────────────────────────────────────────

/// A declared paper account the runner does not plan (yet): its ledger is
/// not open — the broker has not given the first usable cash observation
/// with a fresh balance that holds nothing, or gave none at all (execd's
/// venue not opened, `DISABLED`, or not reporting yet) — so Shadow runs
/// without it ([`RunnerPaper`]).
pub const PAPER_ACCOUNT_NOT_OPENED: &str = "PAPER_ACCOUNT_NOT_OPENED";
/// A declared paper account whose ledger is not opened because the broker's
/// balance holds an instrument: a contest account starts holding nothing,
/// and nothing held is ever adopted into the ledger by itself — the owner
/// decides ([`RunnerPaper`]).
pub const PAPER_ACCOUNT_HOLDINGS_PRESENT: &str = "PAPER_ACCOUNT_HOLDINGS_PRESENT";
/// [`PaperAccountStatus::state`] of an account the runner plans.
pub const PAPER_ACCOUNT_OPEN: &str = "OPEN";
/// [`PaperAccountStatus::state`] of an account the runner leaves out.
pub const PAPER_ACCOUNT_EXCLUDED: &str = "EXCLUDED";
/// The file under the runtime's state directory that states every declared
/// paper account's place in the runner ([`RunnerPaper`]).
pub const PAPER_ACCOUNT_STATUS_FILE: &str = "paper_account_status.json";
/// [`PAPER_ACCOUNT_STATUS_FILE`]'s schema.
pub const PAPER_ACCOUNT_STATUS_SCHEMA: &str = "paper_account_status.v1";
/// The append-only file under the runtime's state directory each paper
/// ledger's opening is recorded in before the ledger is opened
/// ([`PaperOpeningRecord`], one JSON document per line).
pub const PAPER_ACCOUNT_OPENINGS_FILE: &str = "paper_account_openings.jsonl";
/// [`PaperOpeningRecord::schema`].
pub const PAPER_ACCOUNT_OPENING_SCHEMA: &str = "paper_account_opening.v1";

/// What a paper account's ledger was opened on (`plan/LIVE.md` LIVE-13 U5c):
/// the broker's deposit (예수금) of the first usable cash observation whose
/// fresh balance held nothing, with where each figure came from. Written to
/// [`PAPER_ACCOUNT_OPENINGS_FILE`] — synced — before the ledger is opened, so
/// no ledger opens without its record; a record whose ledger did not open
/// (the process stopped between the two) is superseded by the next.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperOpeningRecord {
    /// [`PAPER_ACCOUNT_OPENING_SCHEMA`].
    pub schema: String,
    /// The account label.
    pub account_id: String,
    /// The account's market.
    pub market: MarketId,
    /// `PAPER`.
    pub execution_mode: String,
    /// The venue that answered (`KIS_PAPER`).
    pub venue: String,
    /// The ledger's opening cash: the broker's deposit, at the market's
    /// Shadow account money scale.
    pub opening_cash: Money,
    /// The TR the deposit and the holdings came from (`VTTC8434R`).
    pub deposit_source_tr: String,
    /// When that balance answer was received (wall ns).
    pub deposit_as_of_ns: i64,
    /// What that balance held: zero instruments, or no ledger opens.
    pub held_instruments: u32,
    /// The observation's TR (the orderable cash's, `VTTC8908R`).
    pub cash_source_tr: String,
    /// When the orderable-cash answer was received (wall ns).
    pub cash_as_of_ns: i64,
    /// When execd stated the observation (wall ns).
    pub observed_at_ns: i64,
    /// When the runtime opened the ledger (wall ns).
    pub opened_at_ns: i64,
    /// The shadow config the runtime ran under.
    pub config_sha256: String,
}

/// One declared paper account's place in the runner
/// ([`PAPER_ACCOUNT_STATUS_FILE`], the `PAPER_ACCOUNT_STATUS` line).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PaperAccountStatus {
    /// The account label.
    pub account_id: String,
    /// The account's market.
    pub market: &'static str,
    /// `PAPER`: the mode its plans are handed off under.
    pub execution_mode: &'static str,
    /// [`PAPER_ACCOUNT_OPEN`] or [`PAPER_ACCOUNT_EXCLUDED`].
    pub state: &'static str,
    /// Why it is excluded ([`PAPER_ACCOUNT_NOT_OPENED`],
    /// [`PAPER_ACCOUNT_HOLDINGS_PRESENT`]); `None` while it is planned.
    pub reason_code: Option<&'static str>,
    /// What was found, in a fixed sentence (no instant, no figure that moves
    /// every tick); for a planned account, only a missing opening record.
    pub detail: Option<String>,
    /// The record its ledger was opened on, when the runtime holds it.
    pub opening: Option<PaperOpeningRecord>,
    /// How many of the deployment's instruments are on its contest list,
    /// when the list read.
    pub tradable_instruments: Option<usize>,
    /// Why the contest list did not read (its new risk is then `NOT_READY`).
    pub tradable_not_ready: Option<String>,
}

/// The least time between two rewrites of [`PAPER_ACCOUNT_STATUS_FILE`] that only a plan
/// reservation's figures moved ([`RunnerPaper`]): a cash answer or a leg's reach that flaps
/// writes the file at most this often. A status change is written at once.
pub const PLAN_RESERVE_REWRITE_NS: i64 = 5_000_000_000;
/// [`PaperPlanReserveBlank::code`] of an account the runner does not plan (`EXCLUDED`): it
/// reserves nothing.
pub const PLAN_RESERVE_NOT_PLANNED: &str = "PLAN_RESERVE_NOT_PLANNED";
/// [`PaperPlanReserveBlank::code`] of a planned account the runner has not read since it
/// booted (no tick yet).
pub const PLAN_RESERVE_NOT_READ: &str = "PLAN_RESERVE_NOT_READ";
/// [`PaperPlanReserve::cash_basis`]: the cash judged is the broker's orderable cash less the
/// buys the account sent after that answer (`runner::paper_cash`).
pub const PLAN_CASH_BROKER: &str = "BROKER_ORDERABLE";
/// [`PaperPlanReserve::cash_basis`]: the broker's cash was not usable that tick — the cash
/// judged is the ledger's and the account's new risk is `NOT_READY`.
pub const PLAN_CASH_LEDGER: &str = "LEDGER";

/// A planned paper account's plan reservation as the runner last stated it (owner 2026-10-28
/// "추매위해 남겨둔 금액은 얼마고 여유 금액은 얼마인지"; `runner::plan_reserve`): the cash judged,
/// what the funded lots' planned main entries and ladder legs hold (`reserved`, moved from the
/// free cash), what the unfunded ones would need (`unfunded`), the free cash new entries may still
/// use (`available_for_new_entries` = cash − reserved, never negative), and each lot's line — at
/// the account's money scale. For a reader (the desk); never read back by a decision.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PaperPlanReserve {
    /// The account's money scale.
    pub scale: u8,
    /// `runner::plan_reserve_figures`: `cash`, `reserved`, `unfunded`,
    /// `available_for_new_entries`, `lots[]`.
    #[serde(flatten)]
    pub figures: serde_json::Map<String, serde_json::Value>,
    /// [`PLAN_CASH_BROKER`] or [`PLAN_CASH_LEDGER`].
    pub cash_basis: &'static str,
    /// With [`PLAN_CASH_LEDGER`]: the code `paper_cash` refused the broker's cash with
    /// (`BROKER_CASH_EXPIRED`, `BROKER_READ_STALE`, …).
    pub ledger_cash_code: Option<String>,
    /// The tick that stated these figures (wall ns): the file is rewritten when they move, so
    /// they stand from this instant while the writer runs.
    pub stated_at_ns: i64,
}

impl PaperPlanReserve {
    /// The same figures on the same cash, whenever stated.
    fn same(&self, other: &PaperPlanReserve) -> bool {
        self.scale == other.scale
            && self.figures == other.figures
            && self.cash_basis == other.cash_basis
            && self.ledger_cash_code == other.ledger_cash_code
    }
}

/// Why an account's [`PAPER_ACCOUNT_STATUS_FILE`] entry carries no `plan_reserve`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PaperPlanReserveBlank {
    /// [`PLAN_RESERVE_NOT_PLANNED`] or [`PLAN_RESERVE_NOT_READ`].
    pub code: &'static str,
    /// A fixed sentence.
    pub detail: &'static str,
}

/// One account's entry of [`PAPER_ACCOUNT_STATUS_FILE`]: its status, and its plan reservation
/// or why there is none.
#[derive(Serialize)]
struct PaperAccountEntry<'a> {
    #[serde(flatten)]
    status: &'a PaperAccountStatus,
    plan_reserve: Option<&'a PaperPlanReserve>,
    plan_reserve_blank: Option<PaperPlanReserveBlank>,
}

#[derive(Serialize)]
struct PaperAccountStatusDocument<'a> {
    schema: &'static str,
    produced_at_ns: i64,
    producer: String,
    accounts: &'a [PaperAccountEntry<'a>],
}

#[derive(Serialize)]
struct PaperAccountLine<'a> {
    event: &'static str,
    at_ns: i64,
    #[serde(flatten)]
    status: &'a PaperAccountStatus,
}

/// One declared paper account, as the runtime holds it.
struct PaperSeat {
    account: RunnerPaperAccount,
    /// The market's Shadow account money scale: the deposit's.
    scale: u8,
    /// The ledger is open (at the boot, or by this process).
    ledger: bool,
    /// The runner plans it.
    admitted: bool,
    record: Option<PaperOpeningRecord>,
    /// Why it is excluded, while it is.
    excluded: Option<(&'static str, String)>,
}

/// The runtime's declared paper accounts (`plan/LIVE.md` LIVE-13 U5c): the
/// ones whose ledger is open are planned from the boot
/// ([`RunnerPaper::boot_accounts`], `Runner::boot_with_paper`); the others
/// are left out of the runner — Shadow boots and runs either way — with
/// their reason, until [`RunnerPaper::step`] opens their ledger:
///
/// * The opening cash is the broker's deposit (예수금) of the first cash
///   observation execd sends (`Wire::BrokerCash`) that is usable now
///   (`HEALTHY`, in its validity), of the account's market, with a positive
///   deposit at the Shadow account's money scale, and whose fresh balance
///   answer states that **nothing** is held. A `STALE`, `MISSING` or expired
///   observation, none at all, a balance not fresh or with an unreadable
///   quantity keep it [`PAPER_ACCOUNT_NOT_OPENED`]; a balance holding any
///   instrument keeps it [`PAPER_ACCOUNT_HOLDINGS_PRESENT`] — nothing held is
///   adopted into a ledger by itself.
/// * The opening is recorded first ([`PaperOpeningRecord`], synced), then
///   the ledger opened (`HostService::initialize_execution_account`), then the
///   account admitted (`Runner::admit_paper`): its new risk is planned from
///   the next tick's decisions on, sized as every paper account's is.
/// * The runner cannot tell a venue execd `DISABLED` from one not reporting
///   yet: neither sends a usable observation, so neither opens. An account
///   whose ledger is open stays planned whatever its venue says — its lots'
///   exits are planned — and its new risk is `NOT_READY` while the cash is
///   not usable (`runner::paper_cash`).
///
/// Every account's status is a `PAPER_ACCOUNT_STATUS` line when it first is
/// and whenever it changes, and [`PAPER_ACCOUNT_STATUS_FILE`] is written whole
/// on change (a staging file renamed over it). A deployment declaring no
/// paper account writes and logs nothing, unless a file of an earlier one is
/// there: it is then restated with no account.
///
/// Each planned account's entry also carries its plan reservation as the last
/// tick stated it ([`PaperPlanReserve`], owner 2026-10-28), for the desk: the
/// file is rewritten when an account's first is stated and when those figures
/// move — no line is logged for them — a move at most every
/// [`PLAN_RESERVE_REWRITE_NS`] when nothing else changed.
pub struct RunnerPaper {
    seats: Vec<PaperSeat>,
    state_dir: PathBuf,
    config_sha256: String,
    producer: String,
    file_due: bool,
    last_error: Option<String>,
    logged: BTreeMap<String, PaperAccountStatus>,
    /// Each planned account's plan reservation as last stated, by account id.
    reserves: BTreeMap<String, PaperPlanReserve>,
    /// A plan reservation moved since the file was last written.
    reserve_due: bool,
    /// When the file was last written (wall ns).
    written_ns: Option<i64>,
}

/// Whether `observation` opens a ledger at `now_ns` (see [`RunnerPaper`]),
/// and on what deposit and balance; else the code and a fixed sentence why
/// not.
fn paper_opening(
    observation: Option<&BrokerCashObservation>,
    market: MarketId,
    scale: u8,
    now_ns: i64,
) -> std::result::Result<(Money, BrokerBalanceFacts), (&'static str, String)> {
    let not_opened = |why: String| Err((PAPER_ACCOUNT_NOT_OPENED, why));
    let Some(cash) = observation else {
        return not_opened(
            "execd has sent no broker cash for the account (its venue not opened, DISABLED, or \
             not reporting yet)"
                .to_owned(),
        );
    };
    if cash.market != market {
        return not_opened(format!(
            "the broker cash is {}'s, the account trades {}",
            cash.market.code(),
            market.code()
        ));
    }
    if !cash.usable_at(now_ns) {
        return not_opened(if cash.quality == Quality::Healthy {
            "the broker cash is past its validity".to_owned()
        } else {
            format!(
                "the broker cash is {}: {}",
                cash.quality.code(),
                cash.reason.as_deref().unwrap_or("not usable")
            )
        });
    }
    let Some(balance) = cash.balance.clone() else {
        return not_opened("holdings unconfirmed: no fresh balance answer".to_owned());
    };
    match balance.held_instruments {
        None => {
            return not_opened(
                "holdings unconfirmed: a balance row's quantity is unreadable".to_owned(),
            );
        }
        Some(0) => {}
        Some(held) => {
            return Err((
                PAPER_ACCOUNT_HOLDINGS_PRESENT,
                format!(
                    "the broker balance holds {held} instrument(s): the ledger opens only on an \
                     account holding nothing (owner decision)"
                ),
            ));
        }
    }
    let Some(deposit) = cash.deposit else {
        return not_opened("the broker states no deposit".to_owned());
    };
    if deposit.scale() != scale {
        return not_opened(format!(
            "the deposit is at scale {}, the account's money at {scale}",
            deposit.scale()
        ));
    }
    if deposit.raw() <= 0 {
        return not_opened("the deposit is zero: the account is not funded".to_owned());
    }
    Ok((deposit, balance))
}

impl RunnerPaper {
    /// The runtime's paper accounts `declared` — each with its market's
    /// Shadow account money scale — at `now`: an account the runtime opened a
    /// ledger for is planned from the boot (its opening record looked up in
    /// `state_dir`), any other is left out [`PAPER_ACCOUNT_NOT_OPENED`]
    /// until [`RunnerPaper::step`] opens it.
    ///
    /// # Errors
    ///
    /// A ledger read that fails for any reason but the account's not being
    /// opened.
    pub fn new(
        host: &HostService,
        declared: Vec<(RunnerPaperAccount, u8)>,
        state_dir: impl Into<PathBuf>,
        config_sha256: &str,
        now: Time,
    ) -> Result<RunnerPaper> {
        let state_dir = state_dir.into();
        let file_due = !declared.is_empty() || state_dir.join(PAPER_ACCOUNT_STATUS_FILE).exists();
        let records = if declared.is_empty() {
            Vec::new()
        } else {
            opening_records(&state_dir)
        };
        let mut seats = Vec::with_capacity(declared.len());
        for (account, scale) in declared {
            let mut seat = PaperSeat {
                account,
                scale,
                ledger: false,
                admitted: false,
                record: None,
                excluded: None,
            };
            match host.capital_view(&seat.account.key, now) {
                Ok(view) => {
                    seat.ledger = true;
                    seat.admitted = true;
                    seat.record = records
                        .iter()
                        .rev()
                        .find(|record| {
                            record.account_id == seat.account.key.account_id()
                                && record.opening_cash == view.opening
                        })
                        .cloned();
                }
                Err(HostError::Contract(reason)) if reason == ACCOUNT_NOT_INITIALIZED => {
                    seat.excluded = Some((
                        PAPER_ACCOUNT_NOT_OPENED,
                        "no ledger yet: it opens on the broker's first usable cash with a \
                         balance holding nothing"
                            .to_owned(),
                    ));
                }
                Err(error) => return Err(error),
            }
            seats.push(seat);
        }
        Ok(RunnerPaper {
            seats,
            state_dir,
            config_sha256: config_sha256.to_owned(),
            producer: format!("stock-runtime:{}", std::process::id()),
            file_due,
            last_error: None,
            logged: BTreeMap::new(),
            reserves: BTreeMap::new(),
            reserve_due: false,
            written_ns: None,
        })
    }

    /// Whether the deployment declares a paper account.
    pub fn declared(&self) -> bool {
        !self.seats.is_empty()
    }

    /// Whether a step has anything to do: an account declared, or the
    /// status file of an earlier deployment to restate with none.
    pub fn active(&self) -> bool {
        self.declared() || self.file_due
    }

    /// The accounts the runner boots with: those whose ledger is open.
    pub fn boot_accounts(&self) -> Vec<RunnerPaperAccount> {
        self.seats
            .iter()
            .filter(|seat| seat.admitted)
            .map(|seat| seat.account.clone())
            .collect()
    }

    /// Every declared account's status, in declaration order.
    pub fn statuses(&self) -> Vec<PaperAccountStatus> {
        self.seats
            .iter()
            .map(|seat| {
                let (state, reason_code, detail) = match (&seat.excluded, seat.admitted) {
                    (_, true) => (
                        PAPER_ACCOUNT_OPEN,
                        None,
                        seat.record
                            .is_none()
                            .then(|| "the ledger's opening record is not on file".to_owned()),
                    ),
                    (Some((code, detail)), false) => {
                        (PAPER_ACCOUNT_EXCLUDED, Some(*code), Some(detail.clone()))
                    }
                    (None, false) => (
                        PAPER_ACCOUNT_EXCLUDED,
                        Some(PAPER_ACCOUNT_NOT_OPENED),
                        Some("the ledger is open; the runner has not admitted it yet".to_owned()),
                    ),
                };
                PaperAccountStatus {
                    account_id: seat.account.key.account_id().to_owned(),
                    market: seat.account.key.market().code(),
                    execution_mode: ExecutionMode::Paper.code(),
                    state,
                    reason_code,
                    detail,
                    opening: seat.record.clone(),
                    tradable_instruments: seat.account.tradable.as_ref().ok().map(BTreeSet::len),
                    tradable_not_ready: seat.account.tradable.as_ref().err().cloned(),
                }
            })
            .collect()
    }

    /// One step at `now`, before the runner's tick: every account left out
    /// is judged again on the newest broker cash (`HostService::broker_cash`)
    /// and, when it opens, recorded, its ledger opened and admitted to
    /// `runner`; then the status lines of what changed are returned and the
    /// status file written when due (a failed write is a line once and is
    /// tried again next step).
    ///
    /// # Errors
    ///
    /// The ledger's opening or the admission refused: the account stays
    /// out (a ledger opened stays open, and the next step admits it). Such a
    /// step publishes nothing; the next step that succeeds states every
    /// status that changed since the last one published.
    pub fn step(
        &mut self,
        host: &mut HostService,
        runner: &mut Runner,
        now: Time,
    ) -> Result<Vec<String>> {
        for index in 0..self.seats.len() {
            if self.seats[index].admitted {
                continue;
            }
            // Nothing is published for a step that failed: the next one that
            // does not states what changed.
            self.open_seat(index, host, runner, now)?;
        }
        self.restate_reserves(runner);
        Ok(self.publish(now))
    }

    /// Takes each planned account's plan reservation as the runner's last tick stated it
    /// ([`Runner::plan_funding_stated`]): one first stated is due in the file at once, one whose
    /// figures moved after the rewrite interval.
    fn restate_reserves(&mut self, runner: &Runner) {
        for seat in self.seats.iter().filter(|seat| seat.admitted) {
            let account_id = seat.account.key.account_id();
            let Some((funding, stated)) = runner.plan_funding_stated(account_id) else {
                continue;
            };
            let serde_json::Value::Object(figures) =
                crate::composition::runner::plan_reserve_figures(funding, seat.scale)
            else {
                continue;
            };
            let ledger_cash_code = stated.ledger_cash.as_deref().map(|why| {
                why.split_once(':')
                    .map_or(why, |(code, _)| code)
                    .trim()
                    .to_owned()
            });
            let reserve = PaperPlanReserve {
                scale: seat.scale,
                figures,
                cash_basis: if ledger_cash_code.is_some() {
                    PLAN_CASH_LEDGER
                } else {
                    PLAN_CASH_BROKER
                },
                ledger_cash_code,
                stated_at_ns: stated.at_ns,
            };
            match self.reserves.get(account_id) {
                // First stated: written at once.
                None => self.file_due = true,
                Some(last) if last.same(&reserve) => continue,
                Some(_) => self.reserve_due = true,
            }
            self.reserves.insert(account_id.to_owned(), reserve);
        }
    }

    /// Each account's file entry: its status beside its plan reservation, or why none.
    fn entries<'a>(&'a self, statuses: &'a [PaperAccountStatus]) -> Vec<PaperAccountEntry<'a>> {
        statuses
            .iter()
            .map(|status| {
                let reserve = self.reserves.get(&status.account_id);
                let blank = match (reserve, status.state) {
                    (Some(_), _) => None,
                    (None, PAPER_ACCOUNT_OPEN) => Some(PaperPlanReserveBlank {
                        code: PLAN_RESERVE_NOT_READ,
                        detail: "the runner has not read the account since it booted",
                    }),
                    (None, _) => Some(PaperPlanReserveBlank {
                        code: PLAN_RESERVE_NOT_PLANNED,
                        detail: "the runner does not plan the account (EXCLUDED): it reserves \
                                 nothing",
                    }),
                };
                PaperAccountEntry {
                    status,
                    plan_reserve: reserve,
                    plan_reserve_blank: blank,
                }
            })
            .collect()
    }

    fn open_seat(
        &mut self,
        index: usize,
        host: &mut HostService,
        runner: &mut Runner,
        now: Time,
    ) -> Result<()> {
        let seat = &mut self.seats[index];
        if !seat.ledger {
            let key = seat.account.key.clone();
            let observation = host.broker_cash(key.account_id()).cloned();
            let (deposit, balance) =
                match paper_opening(observation.as_ref(), key.market(), seat.scale, now.unix_ns) {
                    Ok(opening) => opening,
                    Err(excluded) => {
                        seat.excluded = Some(excluded);
                        return Ok(());
                    }
                };
            let Some(cash) = observation else {
                return Ok(());
            };
            let record = PaperOpeningRecord {
                schema: PAPER_ACCOUNT_OPENING_SCHEMA.to_owned(),
                account_id: key.account_id().to_owned(),
                market: key.market(),
                execution_mode: ExecutionMode::Paper.code().to_owned(),
                venue: cash.venue,
                opening_cash: deposit,
                deposit_source_tr: balance.source_tr,
                deposit_as_of_ns: balance.as_of_ns,
                held_instruments: 0,
                cash_source_tr: cash.source_tr,
                cash_as_of_ns: cash.as_of_ns.unwrap_or(cash.observed_at_ns),
                observed_at_ns: cash.observed_at_ns,
                opened_at_ns: now.unix_ns,
                config_sha256: self.config_sha256.clone(),
            };
            if let Err(error) = append_opening(&self.state_dir, &record) {
                seat.excluded = Some((
                    PAPER_ACCOUNT_NOT_OPENED,
                    format!("the opening record was not written: {}", error.kind()),
                ));
                return Ok(());
            }
            host.initialize_execution_account(&key, deposit, now)?;
            seat.ledger = true;
            seat.record = Some(record);
            seat.excluded = None;
        }
        runner.admit_paper(host, seat.account.clone(), now)?;
        seat.admitted = true;
        seat.excluded = None;
        Ok(())
    }

    /// The status lines of what changed since the last step, and the file
    /// when due.
    fn publish(&mut self, now: Time) -> Vec<String> {
        let statuses = self.statuses();
        let mut lines = Vec::new();
        for status in &statuses {
            if self.logged.get(&status.account_id) == Some(status) {
                continue;
            }
            match serde_json::to_string(&PaperAccountLine {
                event: "PAPER_ACCOUNT_STATUS",
                at_ns: now.unix_ns,
                status,
            }) {
                Ok(line) => lines.push(line),
                Err(_) => lines.push("paper account status line refused".to_owned()),
            }
            self.logged
                .insert(status.account_id.clone(), status.clone());
        }
        // A plan reservation that moved alone waits out the rewrite interval.
        let reserve_now = self.reserve_due
            && self
                .written_ns
                .is_none_or(|at| now.unix_ns.saturating_sub(at) >= PLAN_RESERVE_REWRITE_NS);
        if !lines.is_empty() || self.file_due || reserve_now {
            self.file_due = true;
            let written = {
                let entries = self.entries(&statuses);
                write_account_status(&self.state_dir, &self.producer, &entries, now)
            };
            match written {
                Ok(()) => {
                    self.file_due = false;
                    self.reserve_due = false;
                    self.written_ns = Some(now.unix_ns);
                    self.last_error = None;
                }
                Err(error) => {
                    let reason = format!("paper account status file not written: {}", error.kind());
                    if self.last_error.as_deref() != Some(reason.as_str()) {
                        lines.push(reason.clone());
                    }
                    self.last_error = Some(reason);
                }
            }
        }
        lines
    }
}

/// Every [`PaperOpeningRecord`] on file under `state_dir`, in the order
/// written; a line that does not read is not a record.
pub(crate) fn opening_records(state_dir: &Path) -> Vec<PaperOpeningRecord> {
    std::fs::read_to_string(state_dir.join(PAPER_ACCOUNT_OPENINGS_FILE))
        .map(|text| {
            text.lines()
                .filter_map(|line| serde_json::from_str::<PaperOpeningRecord>(line).ok())
                .filter(|record| record.schema == PAPER_ACCOUNT_OPENING_SCHEMA)
                .collect()
        })
        .unwrap_or_default()
}

/// Appends `record` to [`PAPER_ACCOUNT_OPENINGS_FILE`] and syncs it.
fn append_opening(state_dir: &Path, record: &PaperOpeningRecord) -> std::io::Result<()> {
    use std::io::Write;
    let mut line = serde_json::to_vec(record).map_err(std::io::Error::other)?;
    line.push(b'\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(state_dir.join(PAPER_ACCOUNT_OPENINGS_FILE))?;
    file.write_all(&line)?;
    file.sync_all()
}

/// Writes [`PAPER_ACCOUNT_STATUS_FILE`] whole: a staging file renamed over it.
fn write_account_status(
    state_dir: &Path,
    producer: &str,
    statuses: &[PaperAccountEntry<'_>],
    now: Time,
) -> std::io::Result<()> {
    use std::io::Write;
    let path = state_dir.join(PAPER_ACCOUNT_STATUS_FILE);
    let staging = state_dir.join(format!(
        ".{PAPER_ACCOUNT_STATUS_FILE}.tmp-{}",
        std::process::id()
    ));
    let bytes = serde_json::to_vec_pretty(&PaperAccountStatusDocument {
        schema: PAPER_ACCOUNT_STATUS_SCHEMA,
        produced_at_ns: now.unix_ns,
        producer: producer.to_owned(),
        accounts: statuses,
    })
    .map_err(std::io::Error::other)?;
    {
        let mut file = std::fs::File::create(&staging)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    // A reader holding the file open for a moment makes the rename fail on
    // Windows; the next step writes again, so a short retry is enough.
    let mut last = None;
    for attempt in 0..3_u64 {
        match std::fs::rename(&staging, &path) {
            Ok(()) => return Ok(()),
            Err(error) => {
                last = Some(error);
                std::thread::sleep(std::time::Duration::from_millis(20 * (attempt + 1)));
            }
        }
    }
    let _ = std::fs::remove_file(&staging);
    Err(last.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

#[cfg(test)]
mod tests {
    use super::{BookLine, RestingLine, RunnerLogMemo, book_holds, daily_universe};
    use crate::composition::universe_gate::UniverseExclusion;
    use chrono::NaiveDate;
    use stock_domain::market::MarketId;

    /// OVERHAUL-1103 O-20: the planning pass's line names why its candidates had no preview — each
    /// code (the text before its first `:`) with how many and up to three of them — beside the
    /// count it always carried; a pass with none leaves the key out.
    #[test]
    fn the_resting_line_names_why_a_candidate_had_no_preview() {
        let mut pass = crate::composition::runner::RestingPass {
            market: "US",
            no_preview: 5,
            ..Default::default()
        };
        let why = |id: &str, code: &str| (id.to_owned(), code.to_owned());
        pass.no_preview_why = vec![
            why("A:S1", "LISTS_PACKAGE_VERSION_NOT_ACTIVE"),
            why("B:S1", "LISTS_PREVIEW_VIEW_UNREADABLE: no lane"),
            why("C:S1", "LISTS_PREVIEW_VIEW_UNREADABLE: x"),
            why("D:S1", "LISTS_PREVIEW_VIEW_UNREADABLE: y"),
            why("E:S1", "LISTS_PREVIEW_VIEW_UNREADABLE: z"),
        ];
        let line = serde_json::to_value(RestingLine::of(&pass)).expect("json");
        assert_eq!(line["no_preview"], 5);
        assert_eq!(
            line["no_preview_why"],
            serde_json::json!({
                "LISTS_PACKAGE_VERSION_NOT_ACTIVE": [1, ["A:S1"]],
                "LISTS_PREVIEW_VIEW_UNREADABLE": [4, ["B:S1", "C:S1", "D:S1"]],
            })
        );
        let quiet = serde_json::to_value(RestingLine::of(
            &crate::composition::runner::RestingPass::default(),
        ))
        .expect("json");
        assert!(quiet.get("no_preview_why").is_none(), "{quiet}");
    }

    fn verdict(instrument: &str, month: u32, day: u32, code: &'static str) -> UniverseExclusion {
        UniverseExclusion {
            instrument: instrument.to_owned(),
            strategy: "S1".to_owned(),
            session: NaiveDate::from_ymd_opt(2026, month, day).expect("a date"),
            code,
            detail: format!("read on {month}-{day}"),
        }
    }

    /// 10-27: a verdict the gates repeat every tick reaches the log once; a
    /// changed one, or the same instrument admitted after it was excluded, again;
    /// sessions a week behind the newest are forgotten.
    #[test]
    fn a_gate_verdict_reaches_the_runner_log_once() {
        let mut memo = RunnerLogMemo::default();
        let tick = [
            verdict("005930", 10, 26, "NOT_READY"),
            verdict("000660", 10, 26, "BELOW_LIQUIDITY"),
        ];
        assert_eq!(memo.fresh(false, &tick).len(), 2);
        assert!(memo.fresh(false, &tick).is_empty());
        let changed = [verdict("005930", 10, 26, "BELOW_LIQUIDITY")];
        assert_eq!(memo.fresh(false, &changed).len(), 1);
        let admitted = [verdict("005930", 10, 26, "TURNOVER_MEAN_N")];
        assert_eq!(memo.fresh(true, &admitted).len(), 1);
        assert!(memo.fresh(true, &admitted).is_empty());
        let next_session = [verdict("005930", 10, 27, "BELOW_LIQUIDITY")];
        assert_eq!(memo.fresh(false, &next_session).len(), 1);
        memo.prune();
        assert!(
            memo.fresh(false, &tick).is_empty(),
            "a week's verdicts are kept"
        );
        memo.fresh(false, &[verdict("035420", 11, 4, "NOT_READY")]);
        memo.prune();
        assert_eq!(
            memo.fresh(false, &tick).len(),
            2,
            "the 10-26 verdicts were forgotten"
        );
    }

    /// SB-56: a market's daily lanes read its board benchmarks beside its market benchmark
    /// (one id once), and none of another market's.
    #[test]
    fn the_daily_universe_reads_the_board_benchmarks() {
        let benchmarks = [(MarketId::Kr, "KOSPI".to_owned())];
        let boards = [
            (MarketId::Kr, "KOSPI".to_owned(), "KOSPI".to_owned()),
            (MarketId::Kr, "KOSDAQ".to_owned(), "KOSDAQ".to_owned()),
            (MarketId::Us, "NASDAQ".to_owned(), "QQQ".to_owned()),
        ];
        let universe = daily_universe(&[], &benchmarks, &boards, MarketId::Kr);
        assert_eq!(
            universe.into_iter().collect::<Vec<_>>(),
            ["KOSDAQ".to_owned(), "KOSPI".to_owned()]
        );
    }

    const PAPER: &str = "KR-PAPER-1";

    fn line(
        account_id: &'static str,
        buy: bool,
        terminal: bool,
        filled: i128,
    ) -> BookLine<'static> {
        BookLine {
            account_id,
            instrument: "KR:005930",
            buy,
            terminal,
            filled,
        }
    }

    /// `PAPER_SUBMIT_OFF_WITH_HOLDINGS`'s rule (safety-auditor 2026-10-11):
    /// a working order, or shares bought and not sold, is holding; an empty
    /// book, a refused order, a position sold back to zero and another
    /// account's shares are not.
    #[test]
    fn the_book_holds_working_orders_and_net_shares_of_its_own_account() {
        assert!(!book_holds(Vec::new(), PAPER), "an empty book");
        assert!(
            book_holds([line(PAPER, true, false, 0)], PAPER),
            "a working order"
        );
        assert!(
            book_holds([line(PAPER, false, false, 0)], PAPER),
            "a working sell is working too"
        );
        assert!(
            !book_holds([line(PAPER, true, true, 0)], PAPER),
            "a refused or expired buy"
        );
        assert!(
            book_holds([line(PAPER, true, true, 10)], PAPER),
            "filled shares held"
        );
        assert!(
            !book_holds(
                [line(PAPER, true, true, 10), line(PAPER, false, true, 10)],
                PAPER
            ),
            "sold back to zero"
        );
        assert!(
            book_holds(
                [line(PAPER, true, true, 10), line(PAPER, false, true, 4)],
                PAPER
            ),
            "some still held"
        );
        assert!(
            !book_holds([line("KR-SHADOW-1", true, true, 10)], PAPER),
            "another account's shares"
        );
        let mut other = line(PAPER, true, true, 10);
        other.instrument = "KR:000660";
        assert!(
            book_holds([other, line(PAPER, false, true, 10)], PAPER),
            "a sale of one instrument does not offset another"
        );
    }
}
