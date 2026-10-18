# US D1 history rebuild from a terms-clean source (T4.11, 2026-10-18)

Lead assignment b77e8b834: 72 % of the live US `D1` keys exist only as the one-time Yahoo migration (`yfinance_adjusted_history`), and Yahoo's Terms of Service §4 item 9 forbid automated collection (lead read the original 10-18). The stored rows stay read until a verified replacement exists. Deleting them is the owner's decision. This note fixes the design. The code is `scripts/ops/rebuild_us_d1.py` with its parity rule in `python/stockbot_io/d1_rebuild_parity.py`. Nothing here changes what readers read until the gated `commit` phase runs at install.

## 0. Decisions

| Question | Decision |
|---|---|
| Source | KIS `HHDFS76240000` overseas daily (`/uapi/overseas-price/v1/quotations/dailyprice`), `MODP=0`, 100 rows a call, walking back by `BYMD`. It is the TR, source id and price basis the daily US ingest already writes (`kis_overseas_dailyprice`). |
| Stored basis | Raw prints only. Nothing adjusted is stored. |
| Adjustment | At read time, through the existing kernel (`stock_data::adjust::adjust_series` via `price_basis::view` / `view_lane`). It treats the rebuilt rows exactly as it treats today's `kis_overseas_dailyprice` rows. The job's "adjustment step" is the parity tool reading both lanes through that kernel. It is not a writer. |
| Corporate actions | No change to the ledger in this unit. Splits before 2024-10 are missing for most of the 4,801 instruments (§3). The parity tool finds them (`LEDGER_GAP`) and keeps those lanes on Yahoo. The `confirm` phase checks each gap against KIS's own adjusted series (`MODP=1`, one call per gap). It writes a candidate CSV in the `commit_fact_check_actions` format for the lead to review. |
| Lake entry | The job stages rows in a private lake (`data/state/us_d1_rebuild/stage/<digest>/canonical`), never the live one. The gated `commit` writes each live month partition once with `ingest_bars.commit_snapshot`. Each row has the same key as the Yahoo row and the same source as the daily ingest. The existing C0 merge rule makes it revision `r1` over the Yahoo `r0`, which stays byte for byte. |
| Precedence | No merge or reader rule changes. C0 (`bars_ingest/merge.rs` rule 4) plus `d1_session` rules 3, 6 and 7 already make the raw print canonical. Committing is the switch, so committing is the gate. |
| Parity | `us-d1-rebuild-parity.2026-10-18.2`. Compares day-over-day close returns of the two kernel views on the shared sessions. Every disagreement is attributed to a cause class (§6). Verdicts are per instrument. |
| Switch | Per instrument. Only `PASS` lanes are committed. `FAIL` lanes stay exactly as read today and are listed. The commit refuses to run unless the stage digest, the ledger generations and the parity rule all match the report. |

## 1. Measured state (read-only, live lake, 10-18)

This unit's census, using the Rust scan `bars_bar_sources` one month at a time with free memory at least 9 GB, matches f1:

- **Yahoo-top keys**: 8,230,590, the keys whose highest revision is `yfinance_adjusted_history`. They cover 5,417 instruments from 2016-09-06 to 2026-10-02.
- **Keys by year**: 2016 261,064 · 2017 821,596 · 2018 869,177 · 2019 920,046 · 2020 974,679 · 2021 1,084,059 · 2022 1,157,937 · 2023 1,172,465 · 2024 842,748 · 2025 92,063 · 2026 34,756.
- **Against the current roster** (`data/state/us_universe_master.json`, the one every US daily job reads):

| Group | Instruments | Keys | Rebuildable here? |
|---|---:|---:|---|
| In the roster with a KIS exchange (NAS 2,797 · NYS 1,799 · AMS 205) | 4,801 | 7,360,630 (89.4 %) | yes |
| In the roster, exchange not verified (ARCA, BATS …) | 18 | 40,574 | no, the exchange is never guessed (`kis_daily.py`) |
| Not in the roster: preferreds, notes, closed-end funds (ACGLN, ADX, AGNCL …) and delisted names | 598 | 829,386 | no, and KIS serves listed names only. A few (ACGLN) have KIS raw rows from an older roster, so finding their exchange in the symbol master is a follow-up. |

- **Row shape**: Yahoo rows are labelled 09:30 ET, the same label KIS rows use, so a rebuilt row has the **same key** `(instrument_id, ts_ns)` as the Yahoo row. Yahoo rows were all received 2026-09-05, at scale 4, `DEGRADED`, with no turnover. KIS rows carry `tamt` and are `HEALTHY`.
- **US ledger** (`corporate_actions` US, current generations):

| Source | Kinds (instruments) | Years | Terms |
|---|---|---|---|
| `tiingo_actions` | REVERSE_SPLIT 159 · SPLIT 36 · DIVIDEND 97, with **no amount** | 2010 → | under review by f1. Free tier is 500 unique symbols a month, so it cannot reach 4,801 names. |
| `massive_ca` | REVERSE_SPLIT 660 · SPLIT 56 · BONUS_ISSUE 63 · DIVIDEND 4,003, with amounts | 2024-10 → | **not judged** (absent from `2026-10-18-free-source-terms.md`) |
| `kis_us_rights` (`HHDFS78330900`) | 현금배당 11 · 주식병합 1 · 상장폐지 3 — **dates only**: no amount, no ratio | 2026 | allowed (own broker API) |
| `fact_check` | 25 rows | 2024 → | ours |

- **Daily US panel read through the view** (installed wheel, 4 symbols × 122 months): 12 s for the view panel, 5 s for the stored panel. Almost all of that is partition reads.

## 2. Source and depth

- The pager is `KisBenchmarkDailyProvider`. The new `fetch_range(start, end)` keeps walking back past the 1,000-session cap of `fetch_history` until a page reaches `start` or comes back short. Normalization is the existing one: rows dated after the end are dropped, bar geometry is checked, and a page that repeats a date with another value is refused. A US row with volume 0 (KIS fills halted or untraded sessions with the previous close) is kept as a flat row only where a Yahoo row holds that session (§4).
- **Depth is unverified.** No repository code has asked KIS for 2016. The first step of the install task is **one call**: AAPL on NAS with `BYMD = 2016-09-06`.
  - `DEPTH_OK` = the page holds a row dated on or before that day, and the newest row is within 10 days of it.
  - Otherwise the task stops with exit 6 and nothing is fetched.
  - The next decision is the lead's: rerun `probe --depth-from <later date>`. The runner floor is 756 XNYS sessions before install, about 2023-10. If only that floor holds, the rebuild covers the runner window and older Yahoo keys stay as they are.
  - The probe also records the call's latency, which sets the budget (§8).

## 3. Basis, adjustment, and what each reader needs

- **Readers read capital-adjusted prices only.** `PRICE_POLICY_RULE` is `price-policy.2026-10-11.9` (owner 2026-10-11, option A). No `PricePolicy` applies a cash dividend to a raw bar.
  - `TOTAL_RETURN_SOURCES` (`adjust/view.rs:179`) exists only to **undo** Yahoo's `auto_adjust` dividend factors on stored Yahoo bars, using the ledger's dividends, so those bars land on the capital basis.
  - So the rebuilt raw lane needs **splits and other capital actions**. It does not need dividends.
  - A total-return series cannot be built from allowed sources before 2024-10, because no allowed source in the repo holds dividend **amounts** before then. No reader asks for one.
- **What the adjustment can be.**
  - Raw prints back-adjusted by the ledger's capital factors, PIT: a factor counts from its `available_at`.
  - Where the ledger lacks a pre-2024-10 split, the raw lane shows the split as a price step. US views do not cut on the ratio alone; they flag it `PENDING_VERIFICATION` and stay continuous. Readers would read a 2:1 split as a −50 % day. That is why such lanes must not switch (§6 `LEDGER_GAP`).
- **What it cannot be.** It cannot be an adjustment for actions no allowed source names, or a dividend-adjusted series.
  - The stored Yahoo view is not clean either: where the ledger lacks a dividend, the view stays low by that dividend's factor (`AdjustedSeries::dividends_not_undone`).
  - After the switch, those lanes read the policy-correct basis. That is a change in trading inputs, measured per lane (§6 metrics).
- **Filling the split gap with allowed sources**, in order:
  1. **KIS `MODP=1`, same response, used as evidence and never stored.** At one fetch instant, `raw(d) / adjusted(d)` is the product of the factors KIS applies after `d`. Its step from one session to the next is the factor of an action at that session. The KR problem (`kis-minute-history-adjusted-basis`) came from storing adjusted prices, fixed at fetch time, beside raw ones. A ratio inside one page does not drift.
     - `confirm` asks one `MODP=1` page per `LEDGER_GAP` and confirms the gap when the KIS step equals the gap's factor within 1 %.
     - Before that it checks one known case: NVDA 10:1 on 2024-06-10. If KIS does not show that split, `confirm` stops with exit 7.
     - Whether `MODP=1` also folds in dividends is unknown. It does not matter at a split session.
     - The output is `confirm/split_candidates.csv`, in the `stockbot_io.jobs.commit_fact_check_actions` format. Quality is `DEGRADED`, the evidence is the KIS page lineage, and the lead runs it dry-run first, then `--apply`.
  2. SEC EDGAR filings (public domain) for manual checks of what `confirm` cannot settle.
  3. KIS documents a "해외주식 기간별권리조회" (period rights) query. It is not in this repository, and its shape and depth are unverified, so probing it is a separate unit.
- Massive's and Tiingo's terms are not judged yet. If either is judged forbidden, its ledger rows have to leave the ledger first. That is an owner decision, like the Yahoo rows. The parity must then run again, because it reads the whole ledger the readers read.

## 4. How rebuilt rows enter the lake

The constraints come from three places:
- **Snapshot generations** (`stock-lake`): a generation is a full partition snapshot, and an incremental writer deletes earlier rows.
- **The merge**: `bars_ingest/merge.rs` rule 4, C0.
- **The read rules**: `stock_lake::d1_session` rules 3, 6 and 7.

1. **`fetch`** writes immutable Parquet chunk files under `data/state/us_d1_rebuild/fetch/` (`bars` columns plus the page lineage line). Each file is listed in `chunks.json` with its sha256. Progress is per instrument, so a rerun resumes. Nothing touches either lake.
2. **`stage`** builds a private lake from the chunks, one generation per month (`stockcore.lake_commit_bars`, `expected_prev = 0`).
   - It keeps only rows whose live key is Yahoo-top, inside the instrument's Yahoo span.
   - If a key is fetched twice, the newest fetch wins.
   - The stage directory is named by the chunk digest and rebuilt when the chunks change.
3. **`commit`** (gated, §7) runs newest month first, so at any moment a lane has at most one seam, as it does today.
   - Each live month gets one `ingest_bars.commit_snapshot`: a cumulative snapshot holding the ingest lock.
   - **Rows**: a stage row of a `PASS` lane whose live key is still Yahoo-top. C0 turns it into `r1` over the Yahoo `r0`, and the receipt check holds (KIS fetch is after 2026-09-05). An instant before that receipt still reads the Yahoo row.
   - **No trade**: a KIS no-trade session on a Yahoo-top key goes in as KIS's own flat row with volume 0. Rule 6 then reads it as no trade instead of a Yahoo price.
   - **MISSING markers**: `bar-status:D1:<day>:MISSING:<id>` for every Yahoo-top session inside the lane's rebuilt span that KIS did not return. Rule 7 drops those Yahoo rows from the view (an unknown gap, not a guessed bar). Without the markers they would sit between raw prints on another basis, the 166-step problem rule 7 was written for. Sessions before the first KIS row get no marker and stay Yahoo.
   - **Lineage**: `coverage:D1:<day>:kis_overseas_dailyprice:LISTED:<n>:<sha16>` per day for the lanes whose span covers it, plus one digest line `kis_overseas_dailyprice:<end>:dailyprice-rebuild-digest:<pages>:<sha256>`. The page lines go into the partition's job manifest (`backfill_us_daily` style). The manifest stores the count of corrections and the first 20, not the full list.
   - GC is the same as every bars job: pins are required, otherwise GC is a no-op.
   - The writer is `stockbot_io.us_d1_rebuild`.
- **Same source id on purpose.** A second raw source on the same session would be a two-raw conflict with the daily ingest (merge rule 4). A later daily correction of a rebuilt bar is then a same-source correction.
- **Not changed**:
  - `MIGRATED_SOURCES`, `TOTAL_RETURN_SOURCES`, `volume_basis` `TURNOVER_ABSENT_DAILY`, and the `d1_session` rules all still describe the stored Yahoo rows. Those rows stay stored, are still read by unswitched lanes, and are read by any as-of view before the KIS receipt.
  - `backfill_us_daily`'s "other source last" guard still sees the `r0` rows. It is satisfied, because the sessions it protects are now covered by `r1` rows.

## 5. When readers switch

- **A lane switches when its month partitions are committed.** From then on, a reader that resolves a session through `d1_session` and the highest known revision reads the raw `r1`. That is checked here for `stock_analysis::daily_view::read_daily_panel`, behind `bars_view_panel` and `bars_daily_panel`. Other D1 readers are assumed to follow the same rule and were not traced in this unit.
- **"Fully covered"** = the lane has no Yahoo-top session inside the KIS span. Two counts are reported per lane:
  - `outside_span`: Yahoo sessions before KIS's first row for that name.
  - `missing`: Yahoo sessions KIS lacks, which become rule 7 gaps.
- **What stays Yahoo-read after a clean run**:
  - the 598 names not in the roster and the 18 unverified exchanges;
  - `FAIL` lanes until their ledger gaps are filled and parity reruns;
  - sessions older than KIS's depth.
  - Deleting stored Yahoo rows stays the owner's decision. Retiring the code that names the source waits for that decision.

## 6. Parity rule `us-d1-rebuild-parity.2026-10-18.2`

**Inputs**, all read at one instant `T` with `known_at_ns = T`:
- `A` = `stockcore.bars_view_panel(live)`: what readers read now.
- `B` = `bars_view_panel(stage)`: the rebuilt raw lane on the same ledger. The current US `corporate_actions`, `break_verdicts` and `symbol_master` generations are copied byte for byte into the stage root first, and their generations are recorded.
- `A*`, `B*` = `bars_daily_panel`: the stored closes behind each view.

Read in symbol chunks (`--parity-chunk`, default 200: four panels of 200 lanes × ~2,545 sessions held as Python lists at once), stopping if free memory falls below 2.5 GB. `A` is read over the whole lane to `T`, because readers see the whole lane and the seam metric needs the bar after the rebuilt span. `B` is read over its own span. A chunk the binding refuses is retried one symbol at a time, and the refused symbol becomes `VIEW_REFUSED`.

**Shared sessions** `S` = sessions where `A`'s bar source is `yfinance_adjusted_history` and `B` has a bar. A session KIS states as no trade has no bar in either view (rule 6 drops volume-0 rows), so the panel's `d1_sessions.no_trade` list of the stage read is used instead: those sessions count as covered and are reported as `no_trade_covered`. For consecutive `d[k-1]`, `d[k]` in `S`:

```
rA = A(k)/A(k-1)    rB = B(k)/B(k-1)    s = rB / rA
mA = (A(k)/A*(k)) / (A(k-1)/A*(k-1))     # the view's own multiplier step on A (a ledger action there)
mB = (B(k)/B*(k)) / (B(k-1)/B*(k-1))     # the same on B (a capital factor applied to the raw lane)
tol = 0.002 + 1e-4 * (1/A*(k-1) + 1/A*(k)) + 0.005 * (1/B*(k-1) + 1/B*(k))   # 0.2 % + A's scale-4 tick + Yahoo's half cent on the raw price
```

| Class | When | Counts against the lane |
|---|---|---|
| agree | `abs(log s) <= log(1 + tol)` | — |
| `BAR_VALUE` | a run of up to 3 disagreeing steps whose product agrees, so one or two bars differ and the level returns | yes, when there are more than `max(3, 0.2 % of shared)` such sessions |
| `YAHOO_DIVIDEND` | no multiplier step on either side (`mA`, `mB` within 1e-5), `0.955 <= s < 1 - tol` (a quarterly dividend up to 4.5 %). Yahoo carries a dividend factor the ledger cannot undo. | no (listed): `B` is the policy basis |
| `DIVIDEND_UNDO_RESIDUE` | `mA` steps, `mB` does not, `abs(s - 1) <= 0.06`. The view undid a ledger dividend from Yahoo that Yahoo stated differently, or never applied (JBIO 10-11). | no (listed) |
| `LEDGER_GAP` | no multiplier step, `abs(log s) >= -log 0.955`, and `1/s` within 1 % of a simple ratio other than 1 (p:1 or 1:q up to 1,000, or p:q both up to 25; 21:20 is a 5 % stock dividend). Yahoo adjusted a capital action the ledger does not hold. | **FAIL**. `1/s` = the split factor hint, goes to `confirm` |
| `CAPITAL_FACTOR_MISMATCH` | `mB` steps (a ledger capital factor on the raw lane) and the returns still disagree | **FAIL** |
| `DISAGREE` | anything else: a small step up with no ledger action, a non-simple large step, or a dividend undo over 6 % | **FAIL** |
| `A_BREAK_REMOVED` | a step that would fail, where `A`'s view already cuts or flags pending inside the step and `B`'s does not. The switch removes a break the kernel marks in today's lane. | no (listed) |

Yahoo's half cent: the migrated history rounded the **unadjusted** price to the cent before multiplying by its factors. On the live lake (10-18), TNXP 2020-02-12 raw is 0.468 (Tiingo) and Yahoo holds 300800 = 0.47 × 640000, the later reverse-split factors. So every Yahoo bar carries ±0.005 relative to the raw price: ±1.06 % at $0.47 and ±0.025 % at $20. The stored adjusted value's own tick cannot show it.

A capital action inside the shared range moves only `mB`: on `A` the view undoes it from the Yahoo bars and applies it again, so the two cancel. A ledger dividend moves only `mA`, because no dividend is applied to a raw bar. That split is what lets the rule name a cause without re-implementing the factors in Python.

- **Verdict** per lane:
  - `FAIL`: any failing class, the bar-value budget exceeded, or coverage `shared / Yahoo sessions in B's span < 0.98`.
  - `INSUFFICIENT`: fewer than 20 shared sessions.
  - `NOT_FETCHED`: no KIS rows.
  - `VIEW_REFUSED`: the binding refused the lane.
  - `PASS`: otherwise.
  - Only `PASS` lanes are ever committed.
  - The summary is `CLEAN` when no lane is `FAIL` or `VIEW_REFUSED`. `INSUFFICIENT` and `NOT_FETCHED` lanes are not failures of the rebuild: they are listed and stay as they are.
- **Trading-input change** per lane, reported, not a gate:
  - `level_change_window`: the largest `abs(q(d) * k - 1)` over shared sessions inside the runner window (the last 756 XNYS sessions before `T`), with `q = B/A` and `k` = the view multiplier of `A`'s first bar after the rebuilt span when that bar is raw (exact when no action falls on that session; `k = 1` when nothing follows). This is how far readers' back-adjusted prices move. When the next bar is another migrated source (`kis_us_daily_history`), actions inside that stretch are unknown to this comparison and the metric is not given.
  - `level_change_all`: the same over every shared session.
  - `turnover_gained`: sessions that gain a traded value (`DEGRADED` to `HEALTHY` rows, which `healthy_fact` gates read).
  - `volume_ratio_median` of `B` over `A`.
  - `gained_bars`: sessions in `B`'s span where `B` has a bar and today's view has none. These are mostly Yahoo rows whose split-adjusted volume rounded to 0, which rule 6 reads as no trade (2,618 such rows in 2016-09 alone). The commit replaces those keys too, so readers gain those bars.
  - `tol_median`: the median step tolerance. A lane of a few-cent prices gets a tolerance of 10 % or more from Yahoo's half cent, so its `PASS` says little. Read the two together.
  - Cuts and pending flags added or removed in `B`'s span.
  - `seam_now` vs `seam_raw`: the view return across the lane's current Yahoo-to-raw seam, against the stored raw-to-raw return the switched lane will have there (before any factor at the seam session). The 2026-10-11 seam audit found breaks the view introduces at Yahoo seams; the switch removes them.
- **Outputs** under `data/state/us_d1_rebuild/parity/<T>/`:
  - `lanes.parquet`, one row per planned instrument;
  - `steps.parquet`, one row per disagreeing step, with the stored closes `confirm` needs;
  - `summary.json`: the rule, `T`, the stage digest, the ledger generations, the live partitions with the generations read, counts by verdict and class, examples, and the distribution of the input-change metrics over `PASS` lanes.

## 7. The gated switch

`commit` (newest parity directory, or `--parity-dir`) refuses, exit 1 with nothing written, unless:
- `summary.json` names the current rule version and the stage digest of the stage lake it will read;
- the live `corporate_actions`, `break_verdicts` and `symbol_master` US generations equal the ones parity read. A ledger commit in between means parity runs again (about half an hour);
- the summary is `CLEAN`, or `--only-passed` is given. Either way only `PASS` lanes are written, and every other lane stays as read today.

Every row is rechecked against the live Yahoo-top set at commit time. A key that changed since parity is skipped and counted. The commit is not part of the fetch task: it is a separate install step that runs after the lead has read the summary. `--dry-run` plans each partition through the same Rust call with `write=False` and records corrections, carried rows, MISSING markers, coverage days and changed keys per month, without writing.

Two consequences:
- **Carried keys.** Merge rule 2 compares `open`…`close`, `volume`, `turnover` and `quality`. Where KIS gives no `tamt` on an old row (so `DEGRADED`, no turnover, like Yahoo) and prices and volume match, the row is a re-observation, not a correction. The key keeps Yahoo `r0` as its value, with source `yfinance_adjusted_history`, while equal in value. Each partition reports `carried`, and such keys stay Yahoo-top by source.
- **Rule 7 is per partition.** A MISSING marker removes a Yahoo row only where the same partition holds a raw correction of that lane. A month in which KIS returns no row at all for a lane leaves its Yahoo rows read; the commit counts those.

## 8. Call budget

- **Pages**: at least 77,236, which is Σ⌈keys/100⌉ over the 4,801 rebuildable lanes. A lane's last page often overlaps, so the total is ≤ ~82,000 calls, plus 1 probe and about one `confirm` call per `LEDGER_GAP`.
- **Pacing**: `KisQuoteClient` keeps at least 0.07 s between calls per key, and the job pauses 0.1 s between instruments. Per-second refusals (`EGW00201`) back off and are counted.
- **Latency is unmeasured.** The probe measures it. At 0.10–0.25 s a call, one key takes about 2.3–5.7 h.
- **Two keys**: `--key-slot 1 --key-slot 2` runs one thread per key on a shared queue. Slot 1 is `KIS_QUOTE_*`, slot 2 `KIS_QUOTE_2_*` (owner decision e 10-12: both real-account keys are quote/data only, with the account names forbidden). That halves the time.
- **When**: outside US regular hours, because the runner's REST quotes share key 1's per-second limit. The fetch takes no lake lock. Only `commit` takes `ingest_daily.US.lock`, per partition.
- **Credentials**: read by name from the file `py-module.cmd` passes (`env\trade.env`), through `ingest_daily.read_env_file`. Values never reach the log, the manifest or the chunk files.

## 9. Install steps

1. The release wheel must hold `bars_snapshot_commit`. The parity also needs `bars_view_panel` and `bars_daily_panel`, which the installed wheel already has.
2. One-off task A, `scripts\ops\bin\oneoff-rebuild-us-d1.cmd`, in this order: `probe` (exit 6 stops) → `plan` → `fetch` (two keys) → `stage` → `parity` → `confirm`. Every step stops the task on a failure exit. Remove the task when it ends.
3. The lead reads `parity/<T>/summary.json`. If `confirm` wrote candidates: `python -m stockbot_io.jobs.commit_fact_check_actions --market US --csv <confirm csv> --lake-root data\lake\canonical`, dry-run first, then `--apply` after review. Then rerun `stage`, `parity` and `confirm`. `fetch` resumes and calls nothing new.
4. One-off task B, `scripts\ops\bin\oneoff-rebuild-us-d1-switch.cmd`, runs `commit --only-passed` against the newest parity directory, needs no keys, and runs outside the US session: first with no argument (`--dry-run`, read the per-month counts in the log), then with `write`.
5. Check: rerun `plan` and `parity`. Committed lanes should have no Yahoo-top keys left except the `carried` ones. A desk chart of one switched dividend payer and one split name should show the series continuous across the old seam.
6. Clean up: `fetch/` and `stage/` once the owner has seen the switch. The lake holds the rows, and the lineage holds the page digests.

## 10. Unknown until the key run

- KIS depth for 2016 and per name (`outside_span`), and its answer for a `BYMD` before the listing.
- The latency, and so the hours.
- How often KIS and Yahoo closes agree session to session (`BAR_VALUE` rate).
- KIS `tamt` on old rows; a missing traded value makes the row `DEGRADED`.
- Whether `tvol` is consolidated volume.
- What `MODP=1` adjusts (splits only, or dividends too).
- KIS history across ticker changes (the history of a reused ticker). `IDENTITY_CHANGE` verdicts apply to both lanes alike.
- The share of lanes the ledger gap fails. It is expected to be large among small caps (massive_ca alone shows 660 reverse-split names in two years).
- Whether a second key file exists. `KIS_QUOTE_2_*` is the SB-42 namespace. When the names are absent, `fetch` uses slot 1 alone and says so in the log.
- Tickers reused across securities can resolve to different ledger ids for `A` (lane end 2026-10) and `B` (stage lane end). That shows as a FAIL: the right direction, but its cause is identity, not KIS.

## 11. Verification in this unit

**Real lanes, read-only, scratch only** (`C:\tmp\t4d1\real_parity.py`, deleted afterwards).
- **Setup**: live keys where `tiingo_eod` r1 sits over a Yahoo r0 are a real raw-against-Yahoo pair. At T = 2026-10-02 12:00Z, before the Tiingo receipts of 10-03 to 10-11, `A` is the Yahoo lane. Twenty lanes, alphabetically spread over the names Tiingo repaired (reverse-split microcaps), were staged as if they were KIS rows, 37,438 rows from 2016-09 to 2024-07, with the live ledger copied (33,728 rows on both sides). Panels took 16 s.
- **Rule `.1`** (scale-4 ticks only): BAR_VALUE 591, DISAGREE 278, YAHOO_DIVIDEND 282 on names that pay no dividend. That is Yahoo's cent rounding read as disagreement.
- **Rule `.2`**: BAR_VALUE 4 (PPCB 2021-02-18 Yahoo −16 % against flat raw; CELZ sub-dime), DISAGREE 2, LEDGER_GAP 1.
  - **DISAGREE PSHG 2020-11-02**: Yahoo itself never applied the 1:10, but the view undoes the ledger factor from it, giving ×100. At this T the factor is not yet knowable, so `B` is pending too and the step stays failing. At a run instant where it is knowable, it is `A_BREAK_REMOVED`.
  - **DISAGREE SUNE 2021-10-18**: raw −39 % against Yahoo +3.6 %. Needs review, probably identity.
  - **LEDGER_GAP ENVB 2021-01-04**: 1:4, with the action rows received after T. Correct as of T.
- **Failures not counted**: the remaining FAILs are COVERAGE, which here measures Tiingo's own missing sessions in this proxy, not KIS.
- **Not covered**: no PASS lane had a level-change value, because the next bar after these spans is migrated `kis_us_daily_history`. That case reports none, by design.

- No Rust changed, so there are no cargo lines.
- Windows, `C:\stock\venv-dev`, offline:
  - `tests/unit/test_d1_rebuild_parity.py`: the rule on synthetic lanes.
  - `tests/unit/test_rebuild_us_d1.py`: probe → plan → fetch (two keys, and slot 1 alone) → stage → parity through the installed `bars_view_panel` → gate refusals → commit → reader view and PIT → confirm, plus `plan_month`, `copy_current` and `fetch_range`.
  - Without `bars_snapshot_commit` in the installed wheel, the commit test runs through `bars_snapshot` + `lake_commit_bars` (the same Rust merge). On the release wheel it runs the real call.
  - `tests/unit/test_pykrx_containment.py`.
- Regression on the provider's other users (`test_backfill_us_daily`, `test_backfill_us_values`, `test_d1_session_key_writers`, `test_lake_key_reads`, `test_stockbot_io_benchmarks`, `test_stockbot_io_benchmark_backfill`): 24 failed / 17 passed / 2 skipped with this unit's provider, and the same with HEAD's. All 24 failures are bindings missing from the installed wheel (`bars_benchmark_view`, `bars_snapshot_commit`, `lake_rows_key_set`, `rows_snapshot_commit`).
