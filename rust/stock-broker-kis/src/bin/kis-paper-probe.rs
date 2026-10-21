//! `kis-paper-probe` — one pass over a KIS paper account, read-only unless
//! told otherwise.
//!
//! ```text
//! kis-paper-probe --env-file <path> --token-cache <dir> [--market KR|US]
//!                 [--ws-seconds 30] [--psbl-price <price>] [--symbol NASD:AAPL]
//!                 [--order-limit-far --last-price <dollars>]      (US, feature `order`)
//! ```
//!
//! **KR** (default): access token (cache first; a new issuance sends the
//! account holder a KIS 알림톡) → 잔고 (`VTTC8434R`, every page) → 매수가능 for
//! 삼성전자 `005930` (`VTTC8908R`, market division at `--psbl-price` 원) →
//! today's (KST) 일별주문체결 (`VTTC0081R`, every page) → when
//! `KIS_PAPER_HTS_ID` is set, the `H0STCNI9` notice socket for `--ws-seconds`.
//!
//! **US** (`--market US`, the US account's own env file): token → 해외주식 잔고
//! (`VTTS3012R`) of NASD, NYSE and AMEX one by one and merged → 체결기준현재잔고
//! (`VTRP6504R`, USD) → 매수가능금액 (`VTTS3007R`) for `--symbol` at
//! `--psbl-price` dollars → today's (New York date) 주문체결내역 (`VTTS3035R`)
//! → the `H0GSCNI9` notice socket. Every response field the US parsers name is
//! `[U]` until this probe prints a real answer.
//!
//! One JSON summary goes to stdout; secrets (keys, token, account number, HTS
//! id, AES material, the notice's account fields) are never in it.
//!
//! **No order is sent** unless `--order-limit-far` is given — US only, and only
//! in a build with feature `order` (a `net`-only build refuses the flag): one
//! share of `--symbol`, a limit 30 % below `--last-price` (floored onto the US
//! tick grid: $0.01 from $1, $0.0001 below), sent once, then cancelled once,
//! the order rows asked again after each. The account must be the paper one
//! (the host is a code constant); the flag is the operator's authority for
//! this one order.
//!
//! Exit: `0` the pass ran (individual steps may report errors), `1` no token,
//! `2` usage or credential refusal.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use serde_json::{Value, json};
use stock_broker_kis::config::{PaperCredentials, SubmitMode};
use stock_broker_kis::market::{OverseasExchange, PaperMarket};
use stock_broker_kis::net::KisPaperClient;
use stock_broker_kis::net::notice::watch_notices;
use stock_broker_kis::order::{Pdno, UsSymbol};
use stock_broker_kis::value::KisDecimal;
use stock_broker_kis::{KisError, host, tr, wall_clock_ns};

const USAGE: &str = "usage: kis-paper-probe --env-file <path> --token-cache <dir> \
                     [--market KR|US] [--ws-seconds 30] [--psbl-price <price>] \
                     [--symbol NASD:AAPL] [--order-limit-far --last-price <dollars>]";
const PROBE_PDNO: &str = "005930";
const PROBE_US_SYMBOL: &str = "NASD:AAPL";

struct Args {
    env_file: PathBuf,
    token_cache: PathBuf,
    market: PaperMarket,
    ws_seconds: u64,
    psbl_price: Option<String>,
    symbol: String,
    order_limit_far: bool,
    // Read by the order pass only (a build with `order`).
    #[cfg_attr(not(feature = "order"), allow(dead_code))]
    last_price: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut env_file = None;
    let mut token_cache = None;
    let mut market = PaperMarket::Kr;
    let mut ws_seconds = 30_u64;
    let mut psbl_price = None;
    let mut symbol = PROBE_US_SYMBOL.to_string();
    let mut order_limit_far = false;
    let mut last_price = None;
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--env-file" => env_file = Some(PathBuf::from(value()?)),
            "--token-cache" => token_cache = Some(PathBuf::from(value()?)),
            "--market" => {
                market = match value()?.as_str() {
                    "KR" => PaperMarket::Kr,
                    "US" => PaperMarket::Us,
                    _ => return Err("--market is KR or US".to_string()),
                };
            }
            "--ws-seconds" => {
                ws_seconds = value()?
                    .parse()
                    .map_err(|_| "--ws-seconds must be a whole number".to_string())?;
            }
            "--psbl-price" => psbl_price = Some(value()?),
            "--symbol" => symbol = value()?,
            "--order-limit-far" => order_limit_far = true,
            "--last-price" => last_price = Some(value()?),
            "-h" | "--help" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if order_limit_far && market != PaperMarket::Us {
        return Err("--order-limit-far is a US probe step (--market US)".to_string());
    }
    if order_limit_far && last_price.is_none() {
        return Err("--order-limit-far needs --last-price <dollars>".to_string());
    }
    Ok(Args {
        env_file: env_file.ok_or("--env-file is required")?,
        token_cache: token_cache.ok_or("--token-cache is required")?,
        market,
        ws_seconds,
        psbl_price,
        symbol,
        order_limit_far,
        last_price,
    })
}

fn error_json(error: &KisError) -> Value {
    json!({ "ok": false, "error": error.to_string() })
}

fn iso(ns: i64) -> Option<String> {
    chrono::DateTime::from_timestamp(ns.div_euclid(1_000_000_000), 0)
        .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// Today's calendar date in `tz`, `YYYYMMDD` (a non-trading day simply returns
/// no rows).
fn today_in(tz: chrono_tz::Tz) -> Result<String, KisError> {
    let now = wall_clock_ns()?;
    let at = chrono::DateTime::from_timestamp(now.div_euclid(1_000_000_000), 0)
        .ok_or(KisError::Clock)?;
    Ok(at.with_timezone(&tz).format("%Y%m%d").to_string())
}

/// `EXCHANGE:SYMBOL` (`NASD:AAPL`).
fn us_symbol(code: &str) -> Result<(OverseasExchange, UsSymbol), String> {
    let (exchange, symbol) = code
        .split_once(':')
        .ok_or("--symbol is EXCHANGE:SYMBOL (NASD:AAPL)")?;
    let exchange =
        OverseasExchange::parse(exchange).ok_or("the exchange must be NASD, NYSE or AMEX")?;
    Ok((
        exchange,
        UsSymbol::new(symbol).map_err(|error| error.to_string())?,
    ))
}

/// 30 % below `last` dollars, floored onto the US tick grid ($0.01 from $1,
/// $0.0001 below). `None` for a last price that is not a positive decimal
/// with at most four places, or a limit that would be zero.
#[cfg_attr(not(feature = "order"), allow(dead_code))]
fn far_limit(last: &str) -> Option<KisDecimal> {
    let last = KisDecimal::parse(last)?.units_at(4)?;
    if last <= 0 {
        return None;
    }
    let below = last.checked_mul(7)? / 10;
    if below >= 10_000 {
        KisDecimal::from_units(below / 100, 2)
    } else if below > 0 {
        KisDecimal::from_units(below, 4)
    } else {
        None
    }
}

async fn notice_step(
    client: &mut KisPaperClient,
    credentials: &PaperCredentials,
    seconds: u64,
) -> Value {
    let tr_id = client.market().notice_tr();
    match credentials.hts_id() {
        None => json!({ "skipped": "KIS_PAPER_HTS_ID is not set" }),
        Some(hts_id) => match watch_notices(client, hts_id, Duration::from_secs(seconds)).await {
            // A receive failure keeps what the watch saw before it (ack,
            // frames, the last frame's kind and time) next to its category.
            Ok(watch) => match watch.receive_error.clone() {
                None => json!({ "ok": true, "tr_id": tr_id, "result": watch }),
                Some(kind) => json!({
                    "ok": false,
                    "error": format!("websocket: receiving ({kind})"),
                    "tr_id": tr_id,
                    "result": watch,
                }),
            },
            Err(error) => error_json(&error),
        },
    }
}

async fn kr_pass(
    client: &mut KisPaperClient,
    credentials: &PaperCredentials,
    args: &Args,
    report: &mut Value,
) -> Result<(), String> {
    let psbl_price: u64 = match &args.psbl_price {
        None => 0,
        Some(price) => price
            .parse()
            .map_err(|_| "--psbl-price must be a whole number of 원".to_string())?,
    };
    report["balance"] = match client.inquire_balance().await {
        Ok(balance) => json!({ "ok": true, "tr_id": tr::TR_INQUIRE_BALANCE, "result": balance }),
        Err(error) => error_json(&error),
    };
    report["buying_power"] = match Pdno::new(PROBE_PDNO) {
        Ok(pdno) => match client.inquire_buying_power(&pdno, psbl_price).await {
            Ok(power) => json!({
                "ok": true,
                "tr_id": tr::TR_INQUIRE_PSBL_ORDER,
                "pdno": PROBE_PDNO,
                "ord_dvsn": "01",
                "ord_unpr": psbl_price,
                "result": power,
            }),
            Err(error) => error_json(&error),
        },
        Err(error) => error_json(&error),
    };
    report["daily_ccld"] = order_rows(client, chrono_tz::Asia::Seoul).await;
    report["notice"] = notice_step(client, credentials, args.ws_seconds).await;
    Ok(())
}

async fn order_rows(client: &mut KisPaperClient, tz: chrono_tz::Tz) -> Value {
    let tr_id = client.market().order_rows_tr();
    match today_in(tz) {
        Ok(today) => match client.inquire_daily_ccld(&today, &today).await {
            Ok(rows) => json!({
                "ok": true,
                "tr_id": tr_id,
                "date": today,
                "output1_rows": rows.rows.len(),
                "output1_empty": rows.rows.is_empty(),
                "result": rows,
            }),
            Err(error) => error_json(&error),
        },
        Err(error) => error_json(&error),
    }
}

async fn us_pass(
    client: &mut KisPaperClient,
    credentials: &PaperCredentials,
    args: &Args,
    report: &mut Value,
) -> Result<(), String> {
    let (exchange, symbol) = us_symbol(&args.symbol)?;
    let psbl_price = match &args.psbl_price {
        None => KisDecimal::from_units(1, 2).ok_or("price")?,
        Some(price) => KisDecimal::parse(price)
            .filter(|price| price.units() > 0)
            .ok_or("--psbl-price must be a positive dollar price")?,
    };
    let mut per_exchange = serde_json::Map::new();
    for exchange in OverseasExchange::ALL {
        per_exchange.insert(
            exchange.code().to_string(),
            match client.inquire_us_balance_of(exchange).await {
                Ok(balance) => json!({ "ok": true, "result": balance }),
                Err(error) => error_json(&error),
            },
        );
    }
    report["balance"] = json!({ "tr_id": tr::TR_US_INQUIRE_BALANCE, "by_exchange": per_exchange });
    report["balance_merged"] = match client.inquire_us_balance().await {
        Ok(balance) => json!({ "ok": true, "result": balance }),
        Err(error) => error_json(&error),
    };
    report["present_balance"] = match client.inquire_us_present_balance().await {
        Ok(present) => json!({
            "ok": true,
            "tr_id": tr::TR_US_INQUIRE_PRESENT_BALANCE,
            "usd_deposit": present.usd_deposit(),
            "result": present,
        }),
        Err(error) => error_json(&error),
    };
    report["buying_power"] = match client
        .inquire_us_buying_power(exchange, &symbol, psbl_price)
        .await
    {
        Ok(power) => json!({
            "ok": true,
            "tr_id": tr::TR_US_INQUIRE_PSAMOUNT,
            "exchange": exchange.code(),
            "symbol": symbol.as_str(),
            "ovrs_ord_unpr": psbl_price,
            "result": power,
        }),
        Err(error) => error_json(&error),
    };
    report["order_rows"] = order_rows(client, chrono_tz::America::New_York).await;
    if args.order_limit_far {
        report["order_limit_far"] = order_limit_far(client, credentials, args, exchange, &symbol)
            .await
            .unwrap_or_else(|reason| json!({ "ok": false, "error": reason }));
        report["order_rows_after"] = order_rows(client, chrono_tz::America::New_York).await;
    }
    report["notice"] = notice_step(client, credentials, args.ws_seconds).await;
    Ok(())
}

/// One far limit buy of one share and its cancel (module doc). The client is
/// rebuilt on the same token cache with sending allowed, so the read-only
/// steps above ran on credentials that could not send.
#[cfg(feature = "order")]
async fn order_limit_far(
    client: &mut KisPaperClient,
    credentials: &PaperCredentials,
    args: &Args,
    exchange: OverseasExchange,
    symbol: &UsSymbol,
) -> Result<Value, String> {
    use stock_broker_kis::net::order::KisPaperOrderSender;
    use stock_broker_kis::order::{OrderOutcome, OrderSide, UsCancelOrder, UsOrder};

    let last = args
        .last_price
        .as_deref()
        .ok_or("--last-price is required")?;
    let limit = far_limit(last)
        .ok_or("--last-price must be a positive dollar price with at most four places")?;
    let sending = credentials.clone().with_deployment_submit(true);
    let mut sender_client = KisPaperClient::new(&sending, Some(&args.token_cache))
        .map_err(|error| error.to_string())?
        .with_market(client.market());
    let mut sender =
        KisPaperOrderSender::new(&mut sender_client).map_err(|error| error.to_string())?;
    let order = UsOrder {
        exchange,
        symbol: symbol.clone(),
        side: OrderSide::Buy,
        qty: 1,
        limit,
    };
    let placed = sender
        .submit_us_order(&order)
        .await
        .map_err(|error| error.to_string())?;
    let mut out = json!({
        "ok": true,
        "tr_id": tr::TR_US_ORDER_BUY,
        "exchange": exchange.code(),
        "symbol": symbol.as_str(),
        "qty": 1,
        "limit": limit,
        "order": placed,
    });
    if let OrderOutcome::Accepted { odno, .. } = &placed {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let cancel = UsCancelOrder {
            exchange,
            symbol: symbol.clone(),
            orig_odno: odno.clone(),
            qty: 1,
        };
        out["cancel"] = match sender.submit_us_cancel(&cancel).await {
            Ok(outcome) => json!({ "tr_id": tr::TR_US_ORDER_RVSECNCL, "outcome": outcome }),
            Err(error) => json!({ "ok": false, "error": error.to_string() }),
        };
    } else {
        out["cancel"] = json!({ "skipped": "the order was not accepted" });
    }
    out["orders_sent"] = json!(sender_client.stats().order_posts);
    Ok(out)
}

/// A `net`-only build has no order sender: the flag is refused.
#[cfg(not(feature = "order"))]
async fn order_limit_far(
    _client: &mut KisPaperClient,
    _credentials: &PaperCredentials,
    _args: &Args,
    _exchange: OverseasExchange,
    _symbol: &UsSymbol,
) -> Result<Value, String> {
    Err("this build has no order sender: build kis-paper-probe with --features order".to_string())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if args.order_limit_far && !cfg!(feature = "order") {
        eprintln!("kis-paper-probe: this build has no order sender (--features order)");
        return ExitCode::from(2);
    }
    let credentials = match PaperCredentials::load(&args.env_file) {
        Ok(credentials) => credentials,
        Err(error) => {
            eprintln!("kis-paper-probe: {error}");
            return ExitCode::from(2);
        }
    };
    let mut client = match KisPaperClient::new(&credentials, Some(&args.token_cache)) {
        Ok(client) => client.with_market(args.market),
        Err(error) => {
            eprintln!("kis-paper-probe: {error}");
            return ExitCode::from(2);
        }
    };
    let mut report = json!({
        "probe": "kis-paper-probe",
        "market": args.market.code(),
        "orders_sent": 0,
        "rest_base": host::PAPER_REST_BASE,
        "submit_mode": match credentials.submit() {
            SubmitMode::WouldSubmitOnly => "would_submit_only",
            SubmitMode::Submit => "submit",
        },
        "hts_id_configured": credentials.hts_id().is_some(),
        "account_product_code": credentials.account().product_code(),
        "token_cache_file": client.token_cache_path().map(|p| p.display().to_string()),
    });

    match client.access_token().await {
        Ok((_, source)) => {
            report["token"] = json!({
                "ok": true,
                "source": source,
                "expires_at": client.token_expires_at_ns().and_then(iso),
            });
        }
        Err(error) => {
            report["token"] = error_json(&error);
            report["stats"] = json!(client.stats());
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            return ExitCode::from(1);
        }
    }

    let pass = match args.market {
        PaperMarket::Kr => kr_pass(&mut client, &credentials, &args, &mut report).await,
        PaperMarket::Us => us_pass(&mut client, &credentials, &args, &mut report).await,
    };
    if let Err(message) = pass {
        eprintln!("{message}\n{USAGE}");
        return ExitCode::from(2);
    }
    if let Some(sent) = report
        .get("order_limit_far")
        .and_then(|step| step.get("orders_sent"))
        .cloned()
    {
        report["orders_sent"] = sent;
    }

    report["stats"] = json!(client.stats());
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_far_limit_is_thirty_percent_below_on_the_tick_grid() {
        assert_eq!(
            far_limit("150.25").map(|p| p.to_string()),
            Some("105.17".to_string())
        );
        assert_eq!(
            far_limit("1.00").map(|p| p.to_string()),
            Some("0.7000".to_string())
        );
        assert_eq!(
            far_limit("0.5123").map(|p| p.to_string()),
            Some("0.3586".to_string())
        );
        assert_eq!(
            far_limit("1.50").map(|p| p.to_string()),
            Some("1.05".to_string())
        );
        assert_eq!(far_limit("0"), None);
        assert_eq!(far_limit("0.0001"), None);
        assert_eq!(far_limit("1.23456"), None);
        assert_eq!(far_limit("abc"), None);
    }

    #[test]
    fn a_us_symbol_names_its_exchange() {
        let (exchange, symbol) = us_symbol("NYSE:BRK/B").expect("symbol");
        assert_eq!(exchange, OverseasExchange::Nyse);
        assert_eq!(symbol.as_str(), "BRK/B");
        assert!(us_symbol("AAPL").is_err());
        assert!(us_symbol("NAS:AAPL").is_err());
    }
}
