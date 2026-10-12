//! Golden: boot guard, endpoint consistency and secret masking (S8 E-4a §5).
//!
//! Everything here is offline and file-free: the env text is a string literal,
//! so no test can pick up a real `env/trade.env`.

use stock_domain::market::MarketId;
use stock_stream::config::{
    CredentialNamespace, EnvFile, KIS_PAPER_REST, KIS_PAPER_WS, KIS_PROD_REST, KIS_PROD_WS, KisEnv,
    SecretString, SessionSpec, StreamCredentials,
};
use stock_stream::error::StreamError;

const APP_KEY: &str = "PSxxxxxxxxxxAPPKEYxxxxxxxxxx";
const APP_SECRET: &str = "SEcRETxxxxxxxxxxxxxxxxxxxxxxxxxxSECRET";

fn env_text(extra: &str) -> String {
    format!(
        "# stock-stream test env\n\
         KIS_ENV=paper\n\
         KIS_APP_KEY={APP_KEY}\n\
         KIS_APP_SECRET={APP_SECRET}\n\
         {extra}"
    )
}

fn parse(extra: &str) -> Result<StreamCredentials, StreamError> {
    let file = EnvFile::parse("<test>", &env_text(extra)).expect("env text parses");
    StreamCredentials::from_env_file(&file)
}

#[test]
fn clean_paper_env_boots() {
    let credentials = parse("").expect("clean paper env boots");
    assert_eq!(credentials.namespace(), CredentialNamespace::Main);
    assert_eq!(credentials.env(), KisEnv::Paper);
    assert_eq!(credentials.rest_base(), KIS_PAPER_REST);
    assert_eq!(credentials.ws_url(), KIS_PAPER_WS);
    assert_eq!(credentials.app_key().expose(), APP_KEY);
    assert_eq!(credentials.app_secret().expose(), APP_SECRET);
}

#[test]
fn account_variable_refuses_boot() {
    // The process has no order path; an account variable means the operator
    // pointed it at an order-capable env file.
    for key in [
        "KIS_ACCOUNT_NO=12345678-01",
        "KIS_QUOTE_ACCOUNT_NO=12345678-01",
        "ACCOUNT_PRODUCT_CODE=01",
    ] {
        let error = parse(&format!("{key}\n")).expect_err("account variable must refuse boot");
        assert_eq!(error.code(), "BOOT_REFUSED", "{key}");
        assert!(
            error.to_string().contains("order-incapable"),
            "{key}: {error}"
        );
    }
}

#[test]
fn order_capable_flags_refuse_boot() {
    for key in [
        "ENABLE_TRADING=true",
        // Case and prefix variants must trip the same guard.
        "enable_trading=YES",
        "V3_ENABLE_TRADING=on",
        "CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND",
    ] {
        let error = parse(&format!("{key}\n")).expect_err("order flag must refuse boot");
        assert_eq!(error.code(), "BOOT_REFUSED", "{key}");
    }
}

/// A false flag is a fact about the runner, not an order capability.
#[test]
fn a_false_trading_flag_is_not_a_refusal() {
    for key in [
        "ENABLE_TRADING=false",
        "ENABLE_TRADING=0",
        "ENABLE_TRADING=",
    ] {
        parse(&format!("{key}\n")).unwrap_or_else(|err| panic!("{key} must boot: {err}"));
    }
}

// --- the KIS_QUOTE_* quote-split namespace (security.md P2-6) --------------

fn quote_env(extra: &str) -> String {
    format!(
        "KIS_QUOTE_APP_KEY={APP_KEY}\n\
         KIS_QUOTE_APP_SECRET={APP_SECRET}\n\
         KIS_QUOTE_ENV=paper\n\
         KIS_QUOTE_BASE_URL={KIS_PAPER_REST}\n\
         {extra}"
    )
}

fn parse_quote(extra: &str) -> Result<StreamCredentials, StreamError> {
    let file = EnvFile::parse("<test>", &quote_env(extra)).expect("env text parses");
    StreamCredentials::from_env_file(&file)
}

/// The whole point of the split: one env file can carry the runner's
/// order-capable credential and the account-less quote key side by side, and
/// the collector reads the second without ever touching the first.
#[test]
fn the_quote_namespace_wins_and_ignores_the_runners_account() {
    let credentials =
        parse_quote("KIS_ACCOUNT_NO=12345678-01\nKIS_APP_KEY=other\nENABLE_TRADING=true\n")
            .expect("the quote split boots beside an order-capable runner");
    assert_eq!(credentials.namespace(), CredentialNamespace::Quote);
    assert_eq!(credentials.env(), KisEnv::Paper);
    assert_eq!(credentials.app_key().expose(), APP_KEY);
    assert_eq!(credentials.rest_base(), KIS_PAPER_REST);
}

#[test]
fn a_half_configured_quote_split_refuses_boot() {
    for missing in [
        "KIS_QUOTE_APP_SECRET",
        "KIS_QUOTE_ENV",
        "KIS_QUOTE_BASE_URL",
    ] {
        let text = quote_env("")
            .lines()
            .filter(|line| !line.trim_start().starts_with(missing))
            .collect::<Vec<_>>()
            .join("\n");
        let file = EnvFile::parse("<test>", &text).expect("env text parses");
        let error = StreamCredentials::from_env_file(&file)
            .expect_err("a half-configured split is an operator error");
        assert!(
            matches!(error.code(), "ENV_MISSING" | "BOOT_REFUSED"),
            "{missing}: {error}"
        );
    }
}

#[test]
fn an_account_inside_the_quote_namespace_refuses_boot() {
    for key in [
        "KIS_QUOTE_ACCOUNT_NO=12345678-01",
        "KIS_QUOTE_CANO=12345678",
        "KIS_QUOTE_ENABLE_TRADING=true",
        "KIS_QUOTE_ACNT_PRDT_CD=01",
    ] {
        let error =
            parse_quote(&format!("{key}\n")).expect_err("the quote namespace is quote-only");
        assert_eq!(error.code(), "BOOT_REFUSED", "{key}");
    }
}

#[test]
fn the_quote_base_url_must_match_the_quote_env() {
    let text = quote_env("").replace(KIS_PAPER_REST, KIS_PROD_REST);
    let file = EnvFile::parse("<test>", &text).expect("env text parses");
    let error =
        StreamCredentials::from_env_file(&file).expect_err("paper quote env with a prod url");
    assert_eq!(error.code(), "BOOT_REFUSED");
}

#[test]
fn kis_env_must_be_paper_or_prod() {
    let file = EnvFile::parse(
        "<test>",
        &format!("KIS_ENV=staging\nKIS_APP_KEY={APP_KEY}\nKIS_APP_SECRET={APP_SECRET}\n"),
    )
    .expect("env text parses");
    let error = StreamCredentials::from_env_file(&file).expect_err("unknown env refuses boot");
    assert_eq!(error.code(), "BOOT_REFUSED");
    assert!(error.to_string().contains("paper"), "{error}");
}

#[test]
fn missing_credential_refuses_boot() {
    let file = EnvFile::parse("<test>", "KIS_ENV=paper\nKIS_APP_KEY=\n").expect("env text parses");
    let error = StreamCredentials::from_env_file(&file).expect_err("blank key refuses boot");
    assert_eq!(error.code(), "ENV_MISSING");
    assert!(error.to_string().contains("KIS_APP_KEY"), "{error}");
}

#[test]
fn base_url_must_match_the_environment() {
    let paper_with_prod_url = parse(&format!("KIS_BASE_URL={KIS_PROD_REST}\n"))
        .expect_err("paper env with a prod url refuses boot");
    assert_eq!(paper_with_prod_url.code(), "BOOT_REFUSED");
    assert!(
        paper_with_prod_url.to_string().contains("looks like prod"),
        "{paper_with_prod_url}"
    );

    parse(&format!("KIS_BASE_URL={KIS_PAPER_REST}\n")).expect("paper env with a paper url boots");

    let prod_env = EnvFile::parse(
        "<test>",
        &format!(
            "KIS_ENV=prod\nKIS_APP_KEY={APP_KEY}\nKIS_APP_SECRET={APP_SECRET}\n\
             KIS_BASE_URL={KIS_PAPER_REST}\n"
        ),
    )
    .expect("env text parses");
    let error = StreamCredentials::from_env_file(&prod_env)
        .expect_err("prod env with a paper url refuses boot");
    assert!(error.to_string().contains("looks like paper"), "{error}");
}

#[test]
fn unknown_base_url_is_refused_not_accepted() {
    let error = parse("KIS_BASE_URL=https://example.invalid\n")
        .expect_err("an unrecognised host must not pass");
    assert_eq!(error.code(), "BOOT_REFUSED");
}

#[test]
fn websocket_endpoint_follows_the_environment() {
    assert_eq!(KisEnv::Prod.ws_url(), KIS_PROD_WS);
    assert_eq!(KisEnv::Paper.ws_url(), KIS_PAPER_WS);
    assert!(KIS_PROD_WS.ends_with(":21000"));
    assert!(KIS_PAPER_WS.ends_with(":31000"));
}

#[test]
fn secrets_never_appear_in_debug_output() {
    let secret = SecretString::new(APP_SECRET).expect("non-blank secret");
    let rendered = format!("{secret:?}");
    assert_eq!(rendered, "SecretString(<redacted>)");
    assert!(!rendered.contains(APP_SECRET));

    let credentials = parse("").expect("clean env boots");
    let rendered = format!("{credentials:?}");
    assert!(!rendered.contains(APP_KEY), "{rendered}");
    assert!(!rendered.contains(APP_SECRET), "{rendered}");

    let approval = stock_stream::auth::ApprovalKey::new("approval-key-value").expect("non-blank");
    let rendered = format!("{approval:?}");
    assert!(!rendered.contains("approval-key-value"), "{rendered}");
}

/// An env file holds app secrets, so its own `Debug` must show keys only.
#[test]
fn env_file_debug_shows_keys_but_no_values() {
    let file = EnvFile::parse("<test>", &env_text("")).expect("env text parses");
    let rendered = format!("{file:?}");
    assert!(rendered.contains("KIS_APP_SECRET"), "{rendered}");
    assert!(!rendered.contains(APP_SECRET), "{rendered}");
    assert!(!rendered.contains(APP_KEY), "{rendered}");
    assert!(rendered.contains("<redacted>"), "{rendered}");
}

#[test]
fn blank_secret_and_blank_approval_are_refused() {
    assert!(SecretString::new("   ").is_err());
    let error = stock_stream::auth::ApprovalKey::new("")
        .expect_err("a blank approval key cannot be constructed");
    assert_eq!(error.code(), "APPROVAL_MISSING_KEY");
}

#[test]
fn env_parser_handles_quotes_and_inline_comments() {
    let file = EnvFile::parse(
        "<test>",
        "PLAIN=value  # trailing comment\n\
         QUOTED=\"value with # hash\"\n\
         HASHY=abc#def\n\
         export EXPORTED=exported-value\n",
    )
    .expect("env text parses");
    assert_eq!(file.get("PLAIN"), Some("value"));
    assert_eq!(file.get("QUOTED"), Some("value with # hash"));
    assert_eq!(file.get("HASHY"), Some("abc#def"));
    assert_eq!(file.get("EXPORTED"), Some("exported-value"));
}

#[test]
fn env_parser_reports_the_line_not_the_value() {
    let error = EnvFile::parse("<test>", "KIS_ENV=paper\nBROKEN\n")
        .expect_err("a line without '=' is refused");
    assert_eq!(error.code(), "ENV_FILE");
    assert!(error.to_string().contains("line 2"), "{error}");

    let error = EnvFile::parse("<test>", "SECRETISH=\"unterminated\n")
        .expect_err("an unmatched quote is refused");
    assert!(
        !error.to_string().contains("unterminated"),
        "the value must not be echoed: {error}"
    );
}

#[test]
fn session_date_resolves_to_exchange_local_midnight() {
    let kr =
        SessionSpec::resolve(MarketId::Kr, "2026-09-21", true, false).expect("KR session resolves");
    assert_eq!(kr.date_iso(), "2026-09-21");
    // KST is UTC+09:00 all year: local midnight is 15:00 UTC the previous day.
    assert_eq!(kr.midnight_ns() % 1_000_000_000, 0);
    assert_eq!(
        (kr.midnight_ns() / 1_000_000_000) % 86_400,
        15 * 3_600,
        "KR midnight must land on 15:00 UTC"
    );

    let us =
        SessionSpec::resolve(MarketId::Us, "2026-09-21", true, false).expect("US session resolves");
    // 2026-09-21 is inside US daylight saving: midnight ET is 04:00 UTC.
    assert_eq!(
        (us.midnight_ns() / 1_000_000_000) % 86_400,
        4 * 3_600,
        "US midnight must land on 04:00 UTC during EDT"
    );

    let winter = SessionSpec::resolve(MarketId::Us, "2026-01-15", true, false)
        .expect("US winter session resolves");
    assert_eq!(
        (winter.midnight_ns() / 1_000_000_000) % 86_400,
        5 * 3_600,
        "US midnight must land on 05:00 UTC during EST"
    );
}

#[test]
fn malformed_session_date_is_refused() {
    let error = SessionSpec::resolve(MarketId::Kr, "20260921", true, false)
        .expect_err("a compact date is not ISO");
    assert_eq!(error.code(), "CONFIG");
}

// --- the second quote key, KIS_QUOTE_2_* (SB-42) ------------------------------

const APP_KEY_2: &str = "PSyyyyyyyyyySECONDKEYyyyyyyyyy";
const APP_SECRET_2: &str = "SEcRETyyyyyyyyyyyyyySECONDyyyyyyyySECRET";

fn second_lines(env: &str, base: &str) -> String {
    format!(
        "KIS_QUOTE_2_APP_KEY={APP_KEY_2}\n\
         KIS_QUOTE_2_APP_SECRET={APP_SECRET_2}\n\
         KIS_QUOTE_2_ENV={env}\n\
         KIS_QUOTE_2_BASE_URL={base}\n"
    )
}

fn parse_all(text: &str) -> Result<Vec<StreamCredentials>, StreamError> {
    let file = EnvFile::parse("<test>", text).expect("env text parses");
    StreamCredentials::all_from_env_file(&file)
}

/// Without the namespace the collector holds one key, exactly as before.
#[test]
fn without_a_second_key_the_collector_holds_one() {
    let keys = parse_all(&quote_env("")).expect("one key boots");
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].namespace(), CredentialNamespace::Quote);
}

/// Beside the first quote key (and the runner's order-capable lines, which neither reads), the
/// second is a key of its own: its namespace, its app key, the same environment.
#[test]
fn the_second_quote_key_is_read_beside_the_first() {
    let text = quote_env(&format!(
        "KIS_ACCOUNT_NO=12345678-01\nENABLE_TRADING=true\n{}",
        second_lines("paper", KIS_PAPER_REST)
    ));
    let keys = parse_all(&text).expect("two quote keys boot");
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0].namespace(), CredentialNamespace::Quote);
    assert_eq!(keys[0].app_key().expose(), APP_KEY);
    assert_eq!(keys[1].namespace(), CredentialNamespace::Quote2);
    assert_eq!(keys[1].app_key().expose(), APP_KEY_2);
    assert_eq!(keys[1].app_secret().expose(), APP_SECRET_2);
    assert_eq!(keys[1].rest_base(), KIS_PAPER_REST);
    assert_eq!(keys[1].ws_url(), KIS_PAPER_WS);
    assert_eq!(CredentialNamespace::Quote2.code(), "KIS_QUOTE_2_*");
    // Masked like the first.
    assert!(!format!("{:?}", keys[1]).contains(APP_SECRET_2));
}

/// The first key may also be the main one (no `KIS_QUOTE_*`): the second still reads.
#[test]
fn the_second_key_reads_beside_a_main_first_key() {
    let text = env_text(&second_lines("paper", KIS_PAPER_REST));
    let keys = parse_all(&text).expect("main + second boots");
    assert_eq!(keys[0].namespace(), CredentialNamespace::Main);
    assert_eq!(keys[1].namespace(), CredentialNamespace::Quote2);
}

#[test]
fn an_account_or_trading_variable_in_the_second_namespace_refuses_boot() {
    for line in [
        "KIS_QUOTE_2_ACCOUNT_NO=12345678-01",
        "KIS_QUOTE_2_ACCOUNT_PD=01",
        "KIS_QUOTE_2_CANO=12345678",
        "KIS_QUOTE_2_ACNT_PRDT_CD=01",
        "KIS_QUOTE_2_ENABLE_TRADING=false",
        "KIS_QUOTE_2_ACCOUNT_RENAMED=1",
        "KIS_QUOTE_2_CONFIRM_LIVE_TRADING=x",
    ] {
        let text = quote_env(&format!(
            "{}{line}\n",
            second_lines("paper", KIS_PAPER_REST)
        ));
        let error = parse_all(&text).expect_err("the second namespace is quote-only");
        assert_eq!(error.code(), "BOOT_REFUSED", "{line}: {error}");
        assert!(
            !error.to_string().contains(APP_SECRET_2),
            "{line}: no secret in the error"
        );
    }
}

/// Any variable of the namespace makes it a configured key: a half one never runs on one key.
#[test]
fn a_half_configured_second_key_refuses_boot() {
    for missing in [
        "KIS_QUOTE_2_APP_KEY",
        "KIS_QUOTE_2_APP_SECRET",
        "KIS_QUOTE_2_ENV",
        "KIS_QUOTE_2_BASE_URL",
    ] {
        let lines: String = second_lines("paper", KIS_PAPER_REST)
            .lines()
            .filter(|line| !line.starts_with(missing))
            .map(|line| format!("{line}\n"))
            .collect();
        let error = parse_all(&quote_env(&lines)).expect_err("a half second key refuses");
        assert!(
            matches!(error.code(), "ENV_MISSING" | "BOOT_REFUSED"),
            "{missing}: {error}"
        );
    }
}

/// Two sockets on one key would share one subscription allowance: the same key twice refuses.
#[test]
fn the_first_key_again_refuses_boot() {
    let text = quote_env(&format!(
        "KIS_QUOTE_2_APP_KEY={APP_KEY}\nKIS_QUOTE_2_APP_SECRET={APP_SECRET}\n\
         KIS_QUOTE_2_ENV=paper\nKIS_QUOTE_2_BASE_URL={KIS_PAPER_REST}\n"
    ));
    let error = parse_all(&text).expect_err("the same key twice refuses");
    assert_eq!(error.code(), "BOOT_REFUSED");
    assert!(error.to_string().contains("another app key"), "{error}");
    assert!(!error.to_string().contains(APP_KEY), "no key in the error");
}

/// One collector, one environment; and the second key's URL must be its own environment's.
#[test]
fn the_second_key_must_share_the_first_keys_environment() {
    let error = parse_all(&quote_env(&second_lines("prod", KIS_PROD_REST)))
        .expect_err("paper first key, prod second key");
    assert_eq!(error.code(), "BOOT_REFUSED");
    let error = parse_all(&quote_env(&second_lines("paper", KIS_PROD_REST)))
        .expect_err("a paper second key with a prod url");
    assert_eq!(error.code(), "BOOT_REFUSED");
}
