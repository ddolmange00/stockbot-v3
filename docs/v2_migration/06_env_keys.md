# 06 — Env / API-key Migration Audit (V2·V2_1·CRYPTO·aibrain → V3)

> **SECURITY**: This document contains **ZERO secret values** — key NAMES, service, and
> presence/realness only. Realness judged by length / placeholder-token / sha256-fingerprint
> comparison; no value was ever printed. Value-transfer itself is a later main-agent step.
>
> Audited: 2026-06-07. Read-only audit (no env file modified).

---

## 0. Sources scanned

| Source | Path | Result |
|---|---|---|
| STOCKBOT_V2 | `/Users/ljm/STOCKBOT_V2/.env` (+ `.env.example`, `.env.backup.2026-05-26_R55_R56`) | Full credential set (real) |
| STOCKBOT_V2_1 | `/Users/ljm/STOCKBOT_V2_1/.env` | **Config-only** — paths/profiles, **no credentials** |
| CRYPTO_PROJECT | `/Users/ljm/CRYPTO_PROJECT/.env` (+ 3 `.bak` files) | Crypto-bot credentials (separate track) |
| aibrain | `/Users/ljm/aibrain/` | **No env, no credentials** — Obsidian vault + engine/templates only |

- **V2_1**: keys are `STOCKBOT_KIS_BASE_URL`, `STOCKBOT_KIS_PROFILE`, `STOCKBOT_KIS_TOKEN_CACHE`, `STOCKBOT_DATA_DIR`, profile/universe paths — **nothing to migrate**.
- **aibrain**: `grep` for `os.getenv/environ` over `engine/` + `tools/` returned 0 credential keys — **nothing to migrate**.
- The bulk of V2 `.env` (≈140 `STOCKBOT_*` keys) are **strategy/tuning parameters, not secrets** (e.g. `STOCKBOT_MICRO_TP1_PCT`, `STOCKBOT_SEQ_*`, `STOCKBOT_CB_LEVEL1_PCT`). These are intentionally excluded from the credential inventory below — they are V2 logic config, not migration-relevant secrets, and V3 re-derives its own tuning via `env/*.env` + measure-then-weight.

---

## 1. Credential / channel KEY-NAME inventory (secrets only)

`R`=real value present · `PH`=placeholder · `—`=absent · `cfg`=config-only.
"V3 has?" = present (real) in a V3 live env file.

### 1a. KIS (broker)

| Key | V2 .env | V2_1 | V3 has? (which file) | Service | Notes |
|---|---|---|---|---|---|
| `KIS_APP_KEY` (real/prod) | R | — | **No real-prod anywhere in V3** | KIS prod app key | ⛔ Prod read/quote key. NEVER auto-migrate to discord. V3 is paper-only (Phase 6 not reached). |
| `KIS_APP_SECRET` (real/prod) | R | — | No (prod) | KIS prod secret | ⛔ same |
| `KIS_ACCOUNT_NO` (real/prod) | R | — | No (prod) | KIS prod account (CANO) | ⛔ Account no → trader/prod ONLY, never discord |
| `KIS_ACCOUNT_PD` (real/prod) | R | — | No (prod) | KIS prod product code | ⛔ |
| `KIS_MOCK_APP_KEY` | R | — | **Yes** → `trader.paper.env` `KIS_APP_KEY` **and** `discord.env` `KIS_APP_KEY` (fingerprint match) | KIS paper app key | ✅ Already in V3. Both V3 files carry the **paper/mock** key (safer than allowed). |
| `KIS_MOCK_APP_SECRET` | R | — | Yes → trader.paper.env `KIS_APP_SECRET` (+ discord) | KIS paper secret | ✅ |
| `KIS_MOCK_CANO` | R | — | Yes → trader.paper.env `KIS_ACCOUNT_NO` (fingerprint match) | KIS paper account | ✅ trader only (correct — discord hard-blocks account no) |
| `KIS_MOCK_ACNT_PRDT_CD` | R | — | Yes → trader.paper.env `KIS_ACCOUNT_PD` | KIS paper product code | ✅ |
| `KIS_INTEGRATED_MARGIN_*` | R | — | — | KIS margin config | Tuning, not a secret; skip |

> **Fingerprint check (sha256, first 12 chars, no values shown):**
> V3 trader `KIS_APP_KEY` == V2 `KIS_MOCK_APP_KEY` (`329bd1eb7fcd`), NOT V2 real (`9d8bd774b076`).
> V3 trader `KIS_ACCOUNT_NO` == V2 `KIS_MOCK_CANO` (`620dc2d3a14c`), NOT V2 real account (`aed1ddadcd99`).
> V3 discord `KIS_APP_KEY` also == mock (`329bd1eb7fcd`). **Conclusion: V3 carries paper keys only. Correct & safe.**

### 1b. KR analysis data keys (KR-useful)

| Key | V2 .env | CRYPTO | V3 has? | Service | Notes |
|---|---|---|---|---|---|
| `DART_API_KEY` | R | — | **Yes** → discord.env | DART (KR 전자공시 재무/공시) | ✅ KR-useful. Already present. |
| `BOK_API_KEY` | R | — | **Yes** → discord.env | BOK/ECOS (KR 거시경제) | ✅ KR-useful. Already present. |
| `NAVER_CLIENT_ID` | — | — | **Yes** → discord.env + naver.env | Naver News API (KR 뉴스 velocity) | ✅ Not from V2 (V2 has no Naver). Source = naver.env. KR-useful. |
| `NAVER_CLIENT_SECRET` | — | — | **Yes** → discord.env + naver.env | Naver News API | ✅ same |
| `KRX_ID` / `KRX_PW` | — | — | **Yes** → discord.env | KRX MDC login (수급/공매도/시총) | ✅ V3-native (KRX free account). KR-essential. |

### 1c. Discord (bot token + channels/guild)

| Key | V2 .env | V3 has? | Service | Notes |
|---|---|---|---|---|
| `DISCORD_TOKEN` | R | **Yes** → discord.env | Discord bot token | ✅ V2 analysis bot token already migrated (per CLAUDE.md). |
| `DISCORD_TOKEN_ANALYSIS` | R | (V3 uses single `DISCORD_TOKEN`) | Discord analysis bot | V2 had 3 bot tokens; V3 consolidates to one analysis bot. No action unless multi-bot wanted. |
| `DISCORD_TOKEN_TRADING` | R | — | Discord trading bot | ⚠️ V2 trading-bot token. V3 trader uses Telegram, not Discord. Leave in V2. |
| `GUILD_ID` | R | **— ABSENT** (example declares `DISCORD_GUILD_ID`) | Discord guild | **GAP** — see §3 |
| `*_CHANNEL_ID` (15 channels) | R ×15 | **— ABSENT** (example declares 2: scan/alert) | Discord channels | **GAP** — V3 needs at minimum scan + alert channel IDs. See §3. |
| `OWNER_ID` | R | — | Discord owner id | Optional (admin gating). Low priority. |

V2 channel IDs present (all real, len-19 snowflakes): `ANALYSIS_CHANNEL_ID`, `BRIEFING_CHANNEL_ID`, `DANGER_CHANNEL_ID`, `DASHBOARD_CHANNEL_ID`, `DISCORD_CHANNEL_ID`, `GUIDE_CHANNEL_ID`, `KR_CHANNEL_ID`, `US_CHANNEL_ID`, `NEWS_CHANNEL_ID`, `PNL_CHANNEL_ID`, `SCAN_DAY_CHANNEL_ID`, `SCAN_LONG_CHANNEL_ID`, `SCAN_SWING_CHANNEL_ID`, `TEST_CHANNEL_ID`, `WATCHLIST_CHANNEL_ID`.

### 1d. Telegram (trader alerts)

| Key | V2 .env | CRYPTO | V3 has? | Notes |
|---|---|---|---|---|
| `TELEGRAM_BOT_TOKEN` | R (len 46) | R (len 46) | **Yes** → trader.paper.env (len **23** — DIFFERENT bot) | ⚠️ V3 trader's token is a **different/shorter** Telegram bot than V2's. Likely V3's own paper notifier. Do NOT overwrite with V2's without confirmation. |
| `TELEGRAM_CHAT_ID` | R | R | **Yes** → trader.paper.env | ✅ present |

### 1e. US / low-value-for-KR data keys (NOTE, do not prioritize)

| Key | V2 .env | CRYPTO | V3 has? | Service | KR value |
|---|---|---|---|---|---|
| `FRED_API_KEY` | R | R | Yes → discord.env | FRED (US macro) | Low (US macro; mild KR-context). Already present. |
| `NEWS_API_KEY` | R | R | Yes → discord.env | NewsAPI (English) | Low (English news; KR bot uses Naver). Already present. |
| `FINNHUB_API_KEY` | R | R | — (example only) | Finnhub (US equities) | **US-only, skip** |
| `POLYGON_API_KEY` | R | — | — (example only) | Polygon (US equities) | **US-only, skip** |
| `TIINGO_API_KEY` | R | — | — | Tiingo (US) | **US-only, skip** |
| `ALPHA_VANTAGE_API_KEY` | R | — | — | AlphaVantage (US) | **US-only, skip** |
| `TWELVE_DATA_API_KEY` | R | — | — | TwelveData (US/global) | **US-only, skip** |
| `SIM_FIN_API_KEY` / `SIMFIN_API_KEY` | R | — | — | SimFin (fundamentals) | US-leaning, skip |
| `STOOQ_API_KEY` | (example) | — | — | Stooq | skip |

### 1f. CRYPTO_PROJECT credentials (SEPARATE BOT — do NOT migrate into V3 stock processes)

| Key | CRYPTO | Service | Disposition |
|---|---|---|---|
| `GEMINI_API_KEY` (+ `_2`.. `_5`) | R ×5 | Google Gemini LLM (crypto bot advisor) | **Out of scope** — crypto-bot LLM rotation. V3 uses Ollama (`OLLAMA_*`). Not for stock processes. |
| `BINANCE_TESTNET_API_KEY` / `_SECRET_KEY` | R | Binance testnet (crypto exchange) | **Out of scope** — crypto exchange. |
| `COINGECKO_API` | R | CoinGecko (crypto data) | **Out of scope.** |
| `UNSPLASH_ACCESS_KEY` / `_APPLICATION_ID` / `_SECRET_KEY` | R | Unsplash (images) | Cosmetic (chart imagery). Also in V2. Not migration-relevant. |

> CRYPTO_PROJECT shares `TELEGRAM_*`, `FINNHUB`, `FRED`, `NEWS_API` key NAMES with V2/V3 but is a
> distinct bot. It now self-hosts its own dashboard (in CRYPTO_PROJECT); V3 no longer reads it, and
> `CRYPTO_DASHBOARD_STATE` is no longer used by V3 (the crypto reader + `/api/crypto*` routes were removed).
> No crypto credential belongs in any V3 stock-bot env file.

---

## 2. What V3 ALREADY has (live env files, real values)

- **`env/discord.env`**: `DISCORD_TOKEN`, `KIS_APP_KEY`, `KIS_APP_SECRET` (paper), `KIS_BASE_URL`, `KIS_ENV=paper`, `DART_API_KEY`, `BOK_API_KEY`, `FRED_API_KEY`, `NEWS_API_KEY`, `NAVER_CLIENT_ID`, `NAVER_CLIENT_SECRET`, `KRX_ID`, `KRX_PW`.  ✅ All KR-useful analysis keys present.
- **`env/trader.paper.env`**: `KIS_APP_KEY`/`SECRET`/`ACCOUNT_NO`/`ACCOUNT_PD` (all **paper/mock**), `KIS_ENV=paper`, `TELEGRAM_BOT_TOKEN`, `TELEGRAM_CHAT_ID`, plus trader tuning (`MAX_POSITIONS`, `DAILY_LOSS_LIMIT_PCT`, sizing, paper-cost rates, `OLLAMA_*`).
- **`env/naver.env`**: `NAVER_CLIENT_ID`, `NAVER_CLIENT_SECRET`.

> Boot-guard compliance: discord.env holds **no** `KIS_ACCOUNT_NO` and **no** `ENABLE_TRADING=true` ✅.
> trader.paper.env holds account no but `KIS_ENV=paper` ✅. Isolation intact.

---

## 3. GAP — keys present in V2 but MISSING in V3 (by recommended target process)

### → `discord.env` (v3_discord, analysis process)

| Missing key | V3 target name | Source | Priority | Why |
|---|---|---|---|---|
| Guild id | `DISCORD_GUILD_ID` | V2 `GUILD_ID` | **Medium** | discord.env.example declares it; needed for slash-command guild sync / scoping. Currently ABSENT in live discord.env. |
| Scan channel | `DISCORD_SCAN_CHANNEL_ID` | V2 `SCAN_DAY_CHANNEL_ID` (or `KR_CHANNEL_ID`) | **Medium** | example declares it; needed to post scan candidates. ⚠️ pick the KR-scan channel, not US. |
| Alert channel | `DISCORD_ALERT_CHANNEL_ID` | V2 `DANGER_CHANNEL_ID` (or `PNL_CHANNEL_ID`) | **Medium** | example declares it; needed for alerts/risk pushes. |

> All three are **non-secret snowflake IDs** but still belong in discord.env (analysis process). They are declared in `discord.env.example` yet absent from the live file → the bot likely falls back to defaults / DM. Choose the KR-oriented V2 channels. Other 12 V2 channel IDs (US/long/swing/briefing/etc.) are **not needed** by V3's single-channel scan model — migrate only if multi-channel routing is wanted later.

### → `trader.paper.env` (v3_trader)

- **No missing credentials.** Paper KIS + Telegram already present. (V2's `DISCORD_TOKEN_TRADING` is intentionally NOT migrated — V3 trader uses Telegram, not Discord.)
- ⚠️ `TELEGRAM_BOT_TOKEN` differs from V2's (V3 uses its own paper bot, len 23 vs V2 len 46). **Leave as-is unless the operator wants V2's trading-bot Telegram.** Do not silently overwrite.

### → NOT to be migrated to V3 stock processes (hard exclusions)

| Key | Reason |
|---|---|
| `KIS_APP_KEY`/`SECRET` **(real/prod)**, `KIS_ACCOUNT_NO`/`PD` **(real)** | ⛔ Prod order-capable. Phase 6 only. NEVER into discord.env. trader stays paper until Phase 6. |
| `DISCORD_TOKEN_TRADING` | V3 trader has no Discord bot (architecture: trader = Telegram). |
| All CRYPTO_PROJECT keys (Gemini ×5, Binance testnet, CoinGecko) | Separate crypto bot. |
| Finnhub / Polygon / Tiingo / AlphaVantage / TwelveData / SimFin / Stooq | US-only data; low value for KR bot. Skip (FRED/NEWS already optionally present). |

### New env files needed?

- **No new env file required.** DART/BOK already fold into `discord.env` (per architecture — discord process holds analysis keys). A separate `dart.env`/`bok.env` would add process-management overhead with no isolation benefit (same process, same analysis scope). Keep consolidated in `discord.env`. `naver.env` already exists as a redundant copy of the Naver keys (also in discord.env) — harmless; consider it the canonical Naver source.

---

## 4. Net summary

- **Already migrated & correct**: all KR-useful analysis keys (DART, BOK, Naver, KRX, FRED, NEWS), paper KIS (both processes), Discord token, Telegram.
- **Actual gaps (all → discord.env, all non-secret IDs)**: `DISCORD_GUILD_ID`, `DISCORD_SCAN_CHANNEL_ID`, `DISCORD_ALERT_CHANNEL_ID` — map from V2 `GUILD_ID` + a KR scan channel + an alert channel.
- **Deliberately excluded**: V2 prod KIS (real key/account), V2 trading Discord bot, all crypto/US-only keys.
- **Watch item**: V3 trader Telegram bot ≠ V2 Telegram bot (different bot). Confirm before any change.
- **No new env files needed.**
