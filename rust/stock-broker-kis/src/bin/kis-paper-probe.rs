//! `kis-paper-probe` — one read-only pass over the KIS paper API.
//!
//! ```text
//! kis-paper-probe --env-file <path> --token-cache <dir> [--ws-seconds 30] [--psbl-price 0]
//! ```
//!
//! Steps: access token (cache first; a new issuance sends the account holder
//! a KIS 알림톡) → 잔고 (`VTTC8434R`, every page) → 매수가능 for 삼성전자
//! `005930` (`VTTC8908R`, market division at `--psbl-price` 원) → today's
//! (KST) 일별주문체결 (`VTTC0081R`, every page) → when `KIS_PAPER_HTS_ID` is set,
//! the `H0STCNI9` notice socket for `--ws-seconds`. One JSON summary goes to
//! stdout; secrets (keys, token, account number, HTS id, AES material, the
//! notice's account fields) are never in it.
//!
//! **No order is sent.** This binary is built with the `net` feature only;
//! the order sender exists under `order`, which it does not name.
//!
//! Exit: `0` the pass ran (individual steps may report errors), `1` no token,
//! `2` usage or credential refusal.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use serde_json::{Value, json};
use stock_broker_kis::config::{PaperCredentials, SubmitMode};
use stock_broker_kis::net::KisPaperClient;
use stock_broker_kis::net::notice::watch_notices;
use stock_broker_kis::order::Pdno;
use stock_broker_kis::{KisError, host, tr, wall_clock_ns};

const USAGE: &str = "usage: kis-paper-probe --env-file <path> --token-cache <dir> \
                     [--ws-seconds 30] [--psbl-price 0]";
const PROBE_PDNO: &str = "005930";

struct Args {
    env_file: PathBuf,
    token_cache: PathBuf,
    ws_seconds: u64,
    psbl_price: u64,
}

fn parse_args() -> Result<Args, String> {
    let mut env_file = None;
    let mut token_cache = None;
    let mut ws_seconds = 30_u64;
    let mut psbl_price = 0_u64;
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--env-file" => env_file = Some(PathBuf::from(value()?)),
            "--token-cache" => token_cache = Some(PathBuf::from(value()?)),
            "--ws-seconds" => {
                ws_seconds = value()?
                    .parse()
                    .map_err(|_| "--ws-seconds must be a whole number".to_string())?;
            }
            "--psbl-price" => {
                psbl_price = value()?
                    .parse()
                    .map_err(|_| "--psbl-price must be a whole number of 원".to_string())?;
            }
            "-h" | "--help" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(Args {
        env_file: env_file.ok_or("--env-file is required")?,
        token_cache: token_cache.ok_or("--token-cache is required")?,
        ws_seconds,
        psbl_price,
    })
}

fn error_json(error: &KisError) -> Value {
    json!({ "ok": false, "error": error.to_string() })
}

fn iso(ns: i64) -> Option<String> {
    chrono::DateTime::from_timestamp(ns.div_euclid(1_000_000_000), 0)
        .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// Today's KST trading-calendar date, `YYYYMMDD` (calendar date only; a
/// non-trading day simply returns no rows).
fn kst_today() -> Result<String, KisError> {
    let now = wall_clock_ns()?;
    let at = chrono::DateTime::from_timestamp(now.div_euclid(1_000_000_000), 0)
        .ok_or(KisError::Clock)?;
    Ok(at
        .with_timezone(&chrono_tz::Asia::Seoul)
        .format("%Y%m%d")
        .to_string())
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
    let credentials = match PaperCredentials::load(&args.env_file) {
        Ok(credentials) => credentials,
        Err(error) => {
            eprintln!("kis-paper-probe: {error}");
            return ExitCode::from(2);
        }
    };
    let mut client = match KisPaperClient::new(&credentials, Some(&args.token_cache)) {
        Ok(client) => client,
        Err(error) => {
            eprintln!("kis-paper-probe: {error}");
            return ExitCode::from(2);
        }
    };
    let mut report = json!({
        "probe": "kis-paper-probe",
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

    report["balance"] = match client.inquire_balance().await {
        Ok(balance) => json!({ "ok": true, "tr_id": tr::TR_INQUIRE_BALANCE, "result": balance }),
        Err(error) => error_json(&error),
    };

    report["buying_power"] = match Pdno::new(PROBE_PDNO) {
        Ok(pdno) => match client.inquire_buying_power(&pdno, args.psbl_price).await {
            Ok(power) => json!({
                "ok": true,
                "tr_id": tr::TR_INQUIRE_PSBL_ORDER,
                "pdno": PROBE_PDNO,
                "ord_dvsn": "01",
                "ord_unpr": args.psbl_price,
                "result": power,
            }),
            Err(error) => error_json(&error),
        },
        Err(error) => error_json(&error),
    };

    report["daily_ccld"] = match kst_today() {
        Ok(today) => match client.inquire_daily_ccld(&today, &today).await {
            Ok(ccld) => json!({
                "ok": true,
                "tr_id": tr::TR_INQUIRE_DAILY_CCLD_INNER,
                "date": today,
                "output1_rows": ccld.rows.len(),
                "output1_empty": ccld.rows.is_empty(),
                "result": ccld,
            }),
            Err(error) => error_json(&error),
        },
        Err(error) => error_json(&error),
    };

    report["notice"] = match credentials.hts_id() {
        None => json!({ "skipped": "KIS_PAPER_HTS_ID is not set" }),
        Some(hts_id) => {
            match watch_notices(&mut client, hts_id, Duration::from_secs(args.ws_seconds)).await {
                // A receive failure keeps what the watch saw before it (ack,
                // frames, the last frame's kind and time) next to its category.
                Ok(watch) => match watch.receive_error.clone() {
                    None => json!({ "ok": true, "tr_id": tr::TR_NOTICE_PAPER, "result": watch }),
                    Some(kind) => json!({
                        "ok": false,
                        "error": format!("websocket: receiving ({kind})"),
                        "tr_id": tr::TR_NOTICE_PAPER,
                        "result": watch,
                    }),
                },
                Err(error) => error_json(&error),
            }
        }
    };

    report["stats"] = json!(client.stats());
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    ExitCode::SUCCESS
}
