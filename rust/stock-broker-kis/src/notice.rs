//! The paper execution notice (`H0STCNI9` KR, `H0GSCNI9` US): subscribe,
//! decrypt, parse.
//!
//! Pure. The socket is `net::notice`. The US notice follows every rule below —
//! the same message shapes, the HTS id as its key, the same encryption — with
//! its own 25 columns ([`US_NOTICE_COLUMNS`]); the account's market
//! ([`PaperMarket`]) picks the TR and the layout.
//!
//! **Record width.** Paper (모의) sends shorter records than the official
//! column lists: 23 fields per KR record and 21 per US record
//! ([`PAPER_NOTICE_WIDTH`], [`US_PAPER_NOTICE_WIDTH`]; measured 2026-10-22..24,
//! every paper notice of `C:\stock\logs\stack.20261022-151104.log` and
//! `stack.20261024-000004.log` was refused "23 fields for 1 record(s) of 26" /
//! "21 … of 25"). A record is read the way KIS's own client reads it:
//! positionally against the official names, the names past the record's end
//! empty (`examples_llm/kis_auth.py:684-685` at `main` 2026-10-25,
//! `pd.read_csv(StringIO(d), header=None, sep="^", names=dm["columns"])`). A
//! paper KR record therefore has no `CRDT_LOAN_DATE`, `CNTG_ISNM40` or
//! `ODER_PRC`, a paper US record no `START_TM`, `END_TM`, `TM_DIV_TP` or
//! `CNTG_UNPR12`. No raw paper frame was kept in the logs (only the counts),
//! so the leading-columns reading is KIS's client's, not a captured frame's:
//! the venue binds a fill only when its order number, side **and symbol**
//! agree with the order it names, so a record laid out otherwise is never a
//! fill. A notice is a fast alert only — the broker's balance and order reads
//! are the truth (FIX-1025 A3/A5).
//!
//! Every rule here is read off KIS's official examples (`tr` module doc names
//! the repository and commit):
//!
//! * subscribe message — `kis_auth.py:513-534` (`data_fetch`): `{"header":
//!   {approval_key, custtype "P", tr_type, content-type "utf-8"}, "body":
//!   {"input": {tr_id, tr_key}}}`, the header base `:463-465` and the approval
//!   key `:498`; `tr_type` `"1"` registers (`ccnl_notice.py:34`);
//! * subscription key — the **HTS id** (`chk_ccnl_notice.py:94`:
//!   `kws.subscribe(request=ccnl_notice, data=[trenv.my_htsid])`). The
//!   function's own docstring calls `tr_key` a 종목코드 (`ccnl_notice.py:35`);
//!   the runnable example is taken as the authority;
//! * acknowledgement — JSON with `header.tr_id`, `header.tr_key`,
//!   `header.encrypt`, `body.rt_cd`, `body.msg1` and, on success, the AES
//!   material `body.output.iv` / `body.output.key` (`kis_auth.py:546-559`;
//!   `chk_ccnl_notice.py:66-69`); `PINGPONG` has no body (`:549, :561`);
//! * data frame — `flag|tr_id|count|payload`, flag `1` = encrypted
//!   (`chk_ccnl_notice.py:71-75`, `kis_auth.py:672-686`), the payload's fields
//!   separated by `^`;
//! * decryption — `AES.new(key.encode("utf-8"), AES.MODE_CBC,
//!   iv.encode("utf-8"))` over the base64-decoded payload, PKCS#7 unpadded
//!   (`kis_auth.py:592-597`): the key and IV are the **ASCII bytes** of the
//!   strings (32 → AES-256, 16), not hex or base64 decoded;
//! * columns — the 26 names of `ccnl_notice.py:70-76`, meanings
//!   `chk_ccnl_notice.py:22-49`; `CNTG_YN` (14th) `2` = 체결통보, `1` =
//!   주문·정정·취소·거부 접수 통보 (`ccnl_notice.py:26-27`). No other code is
//!   given a meaning here: they are carried as KIS wrote them.
//!
//! The account fields (`CUST_ID`, `ACNT_NO`, `ACNT_NAME`) are held as secrets
//! and skipped when a notice is serialized.

use std::fmt;

use aes::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
use base64::Engine;
use serde::Serialize;
use serde_json::Value;

use crate::error::KisError;
use crate::market::PaperMarket;
use crate::secret::SecretString;
use crate::value::{KisDecimal, parse_count};

/// `tr_type` that registers a subscription (`ccnl_notice.py:34`).
pub const TR_TYPE_SUBSCRIBE: &str = "1";
/// `tr_id` of KIS's keepalive (`kis_auth.py:549`).
pub const PINGPONG_TR_ID: &str = "PINGPONG";

/// The 26 columns of an `H0STCNI0`/`H0STCNI9` record, in wire order
/// (`ccnl_notice.py:70-76`).
pub const NOTICE_COLUMNS: [&str; 26] = [
    "CUST_ID",
    "ACNT_NO",
    "ODER_NO",
    "OODER_NO",
    "SELN_BYOV_CLS",
    "RCTF_CLS",
    "ODER_KIND",
    "ODER_COND",
    "STCK_SHRN_ISCD",
    "CNTG_QTY",
    "CNTG_UNPR",
    "STCK_CNTG_HOUR",
    "RFUS_YN",
    "CNTG_YN",
    "ACPT_YN",
    "BRNC_NO",
    "ODER_QTY",
    "ACNT_NAME",
    "ORD_COND_PRC",
    "ORD_EXG_GB",
    "POPUP_YN",
    "FILLER",
    "CRDT_CLS",
    "CRDT_LOAN_DATE",
    "CNTG_ISNM40",
    "ODER_PRC",
];

/// The 25 columns of an `H0GSCNI0`/`H0GSCNI9` (US) record, in wire order
/// (`overseas_stock/ccnl_notice/ccnl_notice.py:64-90`; subscribed by the HTS
/// id, `:36`, as the KR notice is). Unlike the KR record it has no
/// `ODER_PRC`/`ORD_EXG_GB`, its order kind is `ODER_KIND2`, its name
/// `CNTG_ISNM`, and it carries the fill price twice: `CNTG_UNPR` and
/// `CNTG_UNPR12` (`[U]` which one paper fills, and in what form —
/// [`ExecutionNotice::filled_price_alt`]).
pub const US_NOTICE_COLUMNS: [&str; 25] = [
    "CUST_ID",
    "ACNT_NO",
    "ODER_NO",
    "OODER_NO",
    "SELN_BYOV_CLS",
    "RCTF_CLS",
    "ODER_KIND2",
    "STCK_SHRN_ISCD",
    "CNTG_QTY",
    "CNTG_UNPR",
    "STCK_CNTG_HOUR",
    "RFUS_YN",
    "CNTG_YN",
    "ACPT_YN",
    "BRNC_NO",
    "ODER_QTY",
    "ACNT_NAME",
    "CNTG_ISNM",
    "ODER_COND",
    "DEBT_GB",
    "DEBT_DATE",
    "START_TM",
    "END_TM",
    "TM_DIV_TP",
    "CNTG_UNPR12",
];

/// The fields of one paper `H0STCNI9` record: the leading 23 of
/// [`NOTICE_COLUMNS`] (module doc, "Record width").
pub const PAPER_NOTICE_WIDTH: usize = 23;

/// The fields of one paper `H0GSCNI9` record: the leading 21 of
/// [`US_NOTICE_COLUMNS`] (module doc, "Record width").
pub const US_PAPER_NOTICE_WIDTH: usize = 21;

/// Implied places of a US `CNTG_UNPR` written without a point
/// ([`ExecutionNotice::us_fill_price`]).
pub const US_CNTG_UNPR_PLACES: u8 = 4;

/// Index of a KR column by name; a misspelt name fails the build.
const fn col(name: &str) -> usize {
    col_in(&NOTICE_COLUMNS, name)
}

/// Index of a US column by name; a misspelt name fails the build.
const fn us_col(name: &str) -> usize {
    col_in(&US_NOTICE_COLUMNS, name)
}

/// Index of `name` in `columns`; a misspelt name fails the build.
const fn col_in(columns: &[&str], name: &str) -> usize {
    let mut index = 0;
    while index < columns.len() {
        let candidate = columns[index].as_bytes();
        let wanted = name.as_bytes();
        if candidate.len() == wanted.len() {
            let mut i = 0;
            let mut same = true;
            while i < wanted.len() {
                if candidate[i] != wanted[i] {
                    same = false;
                }
                i += 1;
            }
            if same {
                return index;
            }
        }
        index += 1;
    }
    panic!("unknown notice column");
}

const C_CUST_ID: usize = col("CUST_ID");
const C_ACNT_NO: usize = col("ACNT_NO");
const C_ODER_NO: usize = col("ODER_NO");
const C_OODER_NO: usize = col("OODER_NO");
const C_SELN_BYOV_CLS: usize = col("SELN_BYOV_CLS");
const C_RCTF_CLS: usize = col("RCTF_CLS");
const C_ODER_KIND: usize = col("ODER_KIND");
const C_ODER_COND: usize = col("ODER_COND");
const C_STCK_SHRN_ISCD: usize = col("STCK_SHRN_ISCD");
const C_CNTG_QTY: usize = col("CNTG_QTY");
const C_CNTG_UNPR: usize = col("CNTG_UNPR");
const C_STCK_CNTG_HOUR: usize = col("STCK_CNTG_HOUR");
const C_RFUS_YN: usize = col("RFUS_YN");
const C_CNTG_YN: usize = col("CNTG_YN");
const C_ACPT_YN: usize = col("ACPT_YN");
const C_BRNC_NO: usize = col("BRNC_NO");
const C_ODER_QTY: usize = col("ODER_QTY");
const C_ACNT_NAME: usize = col("ACNT_NAME");
const C_ORD_EXG_GB: usize = col("ORD_EXG_GB");
const C_CNTG_ISNM40: usize = col("CNTG_ISNM40");
const C_ODER_PRC: usize = col("ODER_PRC");

const U_CUST_ID: usize = us_col("CUST_ID");
const U_ACNT_NO: usize = us_col("ACNT_NO");
const U_ODER_NO: usize = us_col("ODER_NO");
const U_OODER_NO: usize = us_col("OODER_NO");
const U_SELN_BYOV_CLS: usize = us_col("SELN_BYOV_CLS");
const U_RCTF_CLS: usize = us_col("RCTF_CLS");
const U_ODER_KIND2: usize = us_col("ODER_KIND2");
const U_STCK_SHRN_ISCD: usize = us_col("STCK_SHRN_ISCD");
const U_CNTG_QTY: usize = us_col("CNTG_QTY");
const U_CNTG_UNPR: usize = us_col("CNTG_UNPR");
const U_STCK_CNTG_HOUR: usize = us_col("STCK_CNTG_HOUR");
const U_RFUS_YN: usize = us_col("RFUS_YN");
const U_CNTG_YN: usize = us_col("CNTG_YN");
const U_ACPT_YN: usize = us_col("ACPT_YN");
const U_BRNC_NO: usize = us_col("BRNC_NO");
const U_ODER_QTY: usize = us_col("ODER_QTY");
const U_ACNT_NAME: usize = us_col("ACNT_NAME");
const U_CNTG_ISNM: usize = us_col("CNTG_ISNM");
const U_ODER_COND: usize = us_col("ODER_COND");
const U_CNTG_UNPR12: usize = us_col("CNTG_UNPR12");

/// The websocket approval key: a distinct type so an app secret cannot be
/// handed where an approval key is wanted.
#[derive(Clone, Debug)]
pub struct ApprovalKey(SecretString);

impl ApprovalKey {
    /// Wraps a key; `None` for a blank one.
    pub fn new(value: impl Into<String>) -> Option<ApprovalKey> {
        SecretString::new(value).map(ApprovalKey)
    }

    /// The key, for the subscribe message only.
    pub fn expose(&self) -> &str {
        self.0.expose()
    }
}

/// Reads the `/oauth2/Approval` reply (`kis_auth.py:490-491`).
///
/// # Errors
///
/// [`KisError::Approval`] for a non-200 or a reply without `approval_key`.
pub fn parse_approval_response(http_status: u16, body: &[u8]) -> Result<ApprovalKey, KisError> {
    let key = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("approval_key")?.as_str().map(str::to_string))
        .and_then(ApprovalKey::new);
    match (http_status, key) {
        (200, Some(key)) => Ok(key),
        (status, _) => Err(KisError::Approval {
            reason: format!("refused or empty: HTTP {status}"),
        }),
    }
}

/// The body of `POST /oauth2/Approval`: `grant_type`, `appkey`, and the app
/// secret under the key **`secretkey`** (`kis_auth.py:476, :484-485`), not
/// `appsecret` as tokenP has it.
pub fn approval_request_body(app_key: &SecretString, app_secret: &SecretString) -> String {
    serde_json::json!({
        "grant_type": "client_credentials",
        "appkey": app_key.expose(),
        "secretkey": app_secret.expose(),
    })
    .to_string()
}

#[derive(Serialize)]
struct SubscribeHeader<'a> {
    approval_key: &'a str,
    custtype: &'a str,
    tr_type: &'a str,
    #[serde(rename = "content-type")]
    content_type: &'a str,
}

#[derive(Serialize)]
struct SubscribeInput<'a> {
    tr_id: &'a str,
    tr_key: &'a str,
}

#[derive(Serialize)]
struct SubscribeBody<'a> {
    input: SubscribeInput<'a>,
}

#[derive(Serialize)]
struct SubscribeMessage<'a> {
    header: SubscribeHeader<'a>,
    body: SubscribeBody<'a>,
}

/// The subscribe message of `market`'s notice TR (`H0STCNI9` KR, `H0GSCNI9`
/// US) for `hts_id` (module doc). Holds the approval key and the HTS id: send
/// it, never log it.
pub fn subscribe_message(
    approval: &ApprovalKey,
    hts_id: &SecretString,
    market: PaperMarket,
) -> String {
    let message = SubscribeMessage {
        header: SubscribeHeader {
            approval_key: approval.expose(),
            custtype: "P",
            tr_type: TR_TYPE_SUBSCRIBE,
            content_type: "utf-8",
        },
        body: SubscribeBody {
            input: SubscribeInput {
                tr_id: market.notice_tr(),
                tr_key: hts_id.expose(),
            },
        },
    };
    // A struct of &str always serializes.
    serde_json::to_string(&message).unwrap_or_default()
}

/// AES material from a subscribe acknowledgement.
#[derive(Clone)]
pub struct NoticeCipher {
    key: SecretString,
    iv: SecretString,
}

impl fmt::Debug for NoticeCipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NoticeCipher(<redacted>)")
    }
}

impl NoticeCipher {
    /// Checks the lengths: a 32-byte key (AES-256) and a 16-byte IV.
    ///
    /// # Errors
    ///
    /// [`KisError::Notice`] naming the lengths only.
    pub fn new(key: &str, iv: &str) -> Result<NoticeCipher, KisError> {
        if key.len() != 32 || iv.len() != 16 {
            return Err(KisError::Notice {
                reason: format!(
                    "AES material must be a 32-byte key and a 16-byte iv, got {} and {}",
                    key.len(),
                    iv.len()
                ),
            });
        }
        let missing = || KisError::Notice {
            reason: "blank AES material".to_string(),
        };
        Ok(NoticeCipher {
            key: SecretString::new(key).ok_or_else(missing)?,
            iv: SecretString::new(iv).ok_or_else(missing)?,
        })
    }

    /// Decrypts one base64 payload (module doc).
    ///
    /// # Errors
    ///
    /// [`KisError::Notice`] for bad base64, bad padding or non-UTF-8 plaintext.
    pub fn decrypt(&self, payload_b64: &str) -> Result<String, KisError> {
        type Decryptor = cbc::Decryptor<aes::Aes256>;
        let fail = |reason: &str| KisError::Notice {
            reason: reason.to_string(),
        };
        let mut buffer = base64::engine::general_purpose::STANDARD
            .decode(payload_b64.trim())
            .map_err(|_| fail("payload is not base64"))?;
        let decryptor =
            Decryptor::new_from_slices(self.key.expose().as_bytes(), self.iv.expose().as_bytes())
                .map_err(|_| fail("AES key/iv rejected"))?;
        let plain = decryptor
            .decrypt_padded::<Pkcs7>(&mut buffer)
            .map_err(|_| fail("AES-CBC padding is invalid (wrong key or corrupt frame)"))?;
        String::from_utf8(plain.to_vec()).map_err(|_| fail("plaintext is not UTF-8"))
    }
}

/// A subscribe acknowledgement.
#[derive(Clone, Debug)]
pub struct NoticeAck {
    /// `header.tr_id`.
    pub tr_id: String,
    /// `body.rt_cd == "0"`.
    pub accepted: bool,
    /// `body.msg_cd`.
    pub msg_cd: Option<String>,
    /// `body.msg1` (`SUBSCRIBE SUCCESS` on success, `chk_ccnl_notice.py:67`).
    pub msg: Option<String>,
    /// `header.encrypt`.
    pub encrypt: Option<String>,
    /// `body.output.key`/`iv`, when sent.
    pub cipher: Option<NoticeCipher>,
}

/// A text frame that is not a data line.
#[derive(Clone, Debug)]
pub enum ControlFrame {
    /// KIS keepalive; answer with a pong carrying the same bytes.
    PingPong,
    /// A subscribe/unsubscribe answer.
    Ack(NoticeAck),
    /// JSON this crate does not read.
    Other,
}

/// Whether a text frame is a data line (`0|…` / `1|…`, `kis_auth.py:672`).
pub fn is_data_frame(raw: &str) -> bool {
    matches!(raw.as_bytes().first(), Some(b'0' | b'1'))
}

/// Reads a JSON control frame.
///
/// # Errors
///
/// [`KisError::Notice`] when the frame is not JSON, or the acknowledgement's
/// AES material has the wrong length.
pub fn parse_control_frame(raw: &str) -> Result<ControlFrame, KisError> {
    let value: Value = serde_json::from_str(raw).map_err(|_| KisError::Notice {
        reason: "control frame is not JSON".to_string(),
    })?;
    let text = |parent: &str, key: &str| -> Option<String> {
        value.get(parent)?.get(key)?.as_str().map(str::to_string)
    };
    let Some(tr_id) = text("header", "tr_id") else {
        return Ok(ControlFrame::Other);
    };
    if tr_id == PINGPONG_TR_ID {
        return Ok(ControlFrame::PingPong);
    }
    let Some(body) = value.get("body") else {
        return Ok(ControlFrame::Other);
    };
    let output = body.get("output");
    let material = |key: &str| output?.get(key)?.as_str().map(str::to_string);
    let cipher = match (material("key"), material("iv")) {
        (Some(key), Some(iv)) => Some(NoticeCipher::new(&key, &iv)?),
        _ => None,
    };
    Ok(ControlFrame::Ack(NoticeAck {
        tr_id,
        accepted: body.get("rt_cd").and_then(Value::as_str) == Some("0"),
        msg_cd: body
            .get("msg_cd")
            .and_then(Value::as_str)
            .map(str::to_string),
        msg: body
            .get("msg1")
            .and_then(Value::as_str)
            .map(|m| m.trim().to_string()),
        encrypt: text("header", "encrypt"),
        cipher,
    }))
}

/// What a notice reports (`CNTG_YN`, `ccnl_notice.py:27`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    /// `2` — a fill.
    Fill,
    /// `1` — an order/revise/cancel/refusal receipt.
    Receipt,
    /// Any other code, verbatim.
    Other(String),
}

/// One execution-notice record.
#[derive(Clone, Debug, Serialize)]
pub struct ExecutionNotice {
    /// `CUST_ID` (the HTS id). Secret; not serialized.
    #[serde(skip)]
    pub cust_id: Option<SecretString>,
    /// `ACNT_NO`. Secret; not serialized.
    #[serde(skip)]
    pub acnt_no: Option<SecretString>,
    /// `ACNT_NAME`. Secret; not serialized.
    #[serde(skip)]
    pub acnt_name: Option<SecretString>,
    /// `CNTG_YN`, interpreted.
    pub kind: NoticeKind,
    /// `ODER_NO` 주문번호.
    pub order_no: String,
    /// `OODER_NO` 원주문번호.
    pub orig_order_no: String,
    /// `SELN_BYOV_CLS` 매도매수구분, verbatim.
    pub side_code: String,
    /// `RCTF_CLS` 접수구분, verbatim.
    pub receipt_code: String,
    /// `ODER_KIND` 주문종류, verbatim.
    pub order_kind: String,
    /// `ODER_COND` 주문조건, verbatim.
    pub order_cond: String,
    /// `STCK_SHRN_ISCD` 종목코드.
    pub symbol: String,
    /// `CNTG_QTY` 체결수량.
    pub filled_qty: Option<u64>,
    /// `CNTG_UNPR` 체결단가.
    pub filled_price: Option<KisDecimal>,
    /// `STCK_CNTG_HOUR` 주식체결시간, verbatim (`HHMMSS`).
    pub fill_time: String,
    /// `RFUS_YN` 거부여부, verbatim.
    pub refused_code: String,
    /// `ACPT_YN` 접수여부, verbatim.
    pub accept_code: String,
    /// `BRNC_NO` 지점번호.
    pub branch_no: String,
    /// `ODER_QTY` 주문수량.
    pub order_qty: Option<u64>,
    /// `ODER_PRC` 주문가격.
    pub order_price: Option<KisDecimal>,
    /// `ORD_EXG_GB` 주문거래소 구분, verbatim.
    pub exchange_code: String,
    /// `CNTG_ISNM40`, verbatim. `chk_ccnl_notice.py:47` labels it 체결일자;
    /// the name reads as a 40-byte 종목명. Which one paper sends is `[U]`.
    /// A US record's `CNTG_ISNM`.
    pub cntg_isnm40: String,
    /// A US record's second fill price, `CNTG_UNPR12` (`None` on a KR record).
    /// Which of it and `CNTG_UNPR` ([`ExecutionNotice::filled_price`]) paper
    /// fills, and in what form, is `[U]`: the venue reads both and takes the
    /// one that is exact at the account's money scale
    /// ([`ExecutionNotice::us_fill_price`]).
    pub filled_price_alt: Option<KisDecimal>,
}

impl ExecutionNotice {
    fn from_fields(fields: &[&str]) -> ExecutionNotice {
        // A column past a short record's end is empty (module doc, "Record width").
        let field = |index: usize| fields.get(index).copied().unwrap_or("");
        let raw = |index: usize| field(index).trim().to_string();
        let secret = |index: usize| SecretString::new(field(index).trim());
        ExecutionNotice {
            cust_id: secret(C_CUST_ID),
            acnt_no: secret(C_ACNT_NO),
            acnt_name: secret(C_ACNT_NAME),
            kind: match field(C_CNTG_YN).trim() {
                "2" => NoticeKind::Fill,
                "1" => NoticeKind::Receipt,
                other => NoticeKind::Other(other.to_string()),
            },
            order_no: raw(C_ODER_NO),
            orig_order_no: raw(C_OODER_NO),
            side_code: raw(C_SELN_BYOV_CLS),
            receipt_code: raw(C_RCTF_CLS),
            order_kind: raw(C_ODER_KIND),
            order_cond: raw(C_ODER_COND),
            symbol: raw(C_STCK_SHRN_ISCD),
            filled_qty: parse_count(field(C_CNTG_QTY)),
            filled_price: KisDecimal::parse(field(C_CNTG_UNPR)),
            fill_time: raw(C_STCK_CNTG_HOUR),
            refused_code: raw(C_RFUS_YN),
            accept_code: raw(C_ACPT_YN),
            branch_no: raw(C_BRNC_NO),
            order_qty: parse_count(field(C_ODER_QTY)),
            order_price: KisDecimal::parse(field(C_ODER_PRC)),
            exchange_code: raw(C_ORD_EXG_GB),
            cntg_isnm40: raw(C_CNTG_ISNM40),
            filled_price_alt: None,
        }
    }

    /// A US (`H0GSCNI9`) record: the columns it shares with the KR record
    /// keep their meaning; `order_price` and `exchange_code` have no column
    /// and stay empty.
    fn from_us_fields(fields: &[&str]) -> ExecutionNotice {
        // A column past a short record's end is empty (module doc, "Record width").
        let field = |index: usize| fields.get(index).copied().unwrap_or("");
        let raw = |index: usize| field(index).trim().to_string();
        let secret = |index: usize| SecretString::new(field(index).trim());
        ExecutionNotice {
            cust_id: secret(U_CUST_ID),
            acnt_no: secret(U_ACNT_NO),
            acnt_name: secret(U_ACNT_NAME),
            kind: match field(U_CNTG_YN).trim() {
                "2" => NoticeKind::Fill,
                "1" => NoticeKind::Receipt,
                other => NoticeKind::Other(other.to_string()),
            },
            order_no: raw(U_ODER_NO),
            orig_order_no: raw(U_OODER_NO),
            side_code: raw(U_SELN_BYOV_CLS),
            receipt_code: raw(U_RCTF_CLS),
            order_kind: raw(U_ODER_KIND2),
            order_cond: raw(U_ODER_COND),
            symbol: raw(U_STCK_SHRN_ISCD),
            filled_qty: parse_count(field(U_CNTG_QTY)),
            filled_price: KisDecimal::parse(field(U_CNTG_UNPR)),
            fill_time: raw(U_STCK_CNTG_HOUR),
            refused_code: raw(U_RFUS_YN),
            accept_code: raw(U_ACPT_YN),
            branch_no: raw(U_BRNC_NO),
            order_qty: parse_count(field(U_ODER_QTY)),
            order_price: None,
            exchange_code: String::new(),
            cntg_isnm40: raw(U_CNTG_ISNM),
            filled_price_alt: KisDecimal::parse(field(U_CNTG_UNPR12)),
        }
    }

    /// The fill price of a US record at `scale` (the account's money scale),
    /// as an exact mantissa: of `CNTG_UNPR` and `CNTG_UNPR12`, the positive
    /// ones exact at `scale` ([`KisDecimal::units_at`]). One such value — or
    /// both stating the same one — is the price; none, or two that disagree,
    /// is an error naming which: the price is never guessed.
    ///
    /// A `CNTG_UNPR` written without a point carries [`US_CNTG_UNPR_PLACES`]
    /// implied places: the paper record (no `CNTG_UNPR12`) of US-PAPER-1's PAX
    /// SELL 288 at the 2026-10-26 open stated `100000`, the session's open was
    /// 10.0000, and read as dollars it booked a 100,000 fill (ledger cash
    /// $28.77M). One written with a point is read as written.
    ///
    /// # Errors
    ///
    /// The reason no single price can be read.
    pub fn us_fill_price(&self, scale: u8) -> Result<i64, String> {
        let exact = |value: Option<KisDecimal>| {
            value
                .filter(|value| value.units() > 0)
                .and_then(|value| value.units_at(scale))
        };
        let unpr = self.filled_price.and_then(|value| {
            if value.scale() == 0 {
                KisDecimal::from_units(value.units(), US_CNTG_UNPR_PLACES)
            } else {
                Some(value)
            }
        });
        match (exact(unpr), exact(self.filled_price_alt)) {
            (Some(one), Some(two)) if one != two => Err(format!(
                "CNTG_UNPR {} and CNTG_UNPR12 {} state two prices",
                unpr.map(|v| v.to_string()).unwrap_or_default(),
                self.filled_price_alt
                    .map(|v| v.to_string())
                    .unwrap_or_default()
            )),
            (Some(price), _) | (None, Some(price)) => Ok(price),
            (None, None) => Err(format!(
                "neither CNTG_UNPR nor CNTG_UNPR12 is a positive price exact at scale {scale}"
            )),
        }
    }
}

/// How one record's fields become a notice ([`ExecutionNotice::from_fields`] KR,
/// [`ExecutionNotice::from_us_fields`] US).
type RecordReader = fn(&[&str]) -> ExecutionNotice;

/// Parses one data line of `market`'s notice TR (`H0STCNI9` KR, 26 columns
/// or paper's 23; `H0GSCNI9` US, 25 or paper's 21 — module doc, "Record
/// width").
///
/// # Errors
///
/// [`KisError::Notice`] for a frame of another TR, a malformed header, an
/// encrypted frame without a cipher, a decryption failure, or a field count
/// that is not `count ×` one of the TR's widths — naming counts, never
/// content.
pub fn parse_data_frame(
    raw: &str,
    cipher: Option<&NoticeCipher>,
    market: PaperMarket,
) -> Result<Vec<ExecutionNotice>, KisError> {
    let fail = |reason: String| KisError::Notice { reason };
    let mut parts = raw.splitn(4, '|');
    let (Some(flag), Some(tr_id), Some(count), Some(payload)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(fail("data frame has fewer than four '|' parts".to_string()));
    };
    let expected = market.notice_tr();
    if tr_id != expected {
        return Err(fail(format!("data frame for {tr_id}, expected {expected}")));
    }
    let count: usize = count
        .trim()
        .parse()
        .map_err(|_| fail("record count is not a number".to_string()))?;
    let plain = match flag {
        "1" => cipher
            .ok_or_else(|| fail("encrypted frame before the AES material arrived".to_string()))?
            .decrypt(payload)?,
        "0" => payload.to_string(),
        _ => return Err(fail("unknown encryption flag".to_string())),
    };
    let fields: Vec<&str> = plain.split('^').collect();
    let (widths, record): ([usize; 2], RecordReader) = match market {
        PaperMarket::Kr => (
            [NOTICE_COLUMNS.len(), PAPER_NOTICE_WIDTH],
            ExecutionNotice::from_fields,
        ),
        PaperMarket::Us => (
            [US_NOTICE_COLUMNS.len(), US_PAPER_NOTICE_WIDTH],
            ExecutionNotice::from_us_fields,
        ),
    };
    let Some(width) = widths
        .into_iter()
        .find(|width| count != 0 && fields.len() == count * width)
    else {
        return Err(fail(format!(
            "{} fields for {count} record(s) of {} or {}",
            fields.len(),
            widths[0],
            widths[1]
        )));
    };
    Ok(fields.chunks_exact(width).map(record).collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // Fixtures produced independently of this crate with OpenSSL 3.5.7:
    //   openssl enc -aes-256-cbc -K <hex of KEY> -iv <hex of IV> -nosalt -base64 -A
    // over synthetic records laid out in the official column order
    // (`ccnl_notice.py:70-76`). The values are made up; no real account.
    pub(crate) const KEY: &str = "kQ3vT8mZp1Lw6Rx0Yc4Nb7Hd2Fs9Ga5J";
    pub(crate) const IV: &str = "Ve8Tn1Kq4Wz7Mb0P";
    pub(crate) const R1: &str = "testhts01^5012345601^0000032811^0000000000^02^0^00^0^005930^1^72600^151950^0^2^2^00950^1^홍길동^0^1^Y^^10^^삼성전자^72600";
    pub(crate) const C1: &str = "uM5CzHpi7Ii61ongpmBh0/fV9NkaBL/I+KjdOgjeVo9CGcY6FcNgyeqjRV5+MacBmsdRZH5oU/vLbkS4vry/Fn/ChHJcbW8P8J2zJuiAxCKTPxOOMbShXbMjn07uAsh9MfWENQyFdHVYJqBT9082Jdc/SFQUii3Zbqb6tu2QEd5Tmh9EcKh5LY4Co8z69el/";
    /// R1 then a receipt record for 0000032812 (CNTG_YN 1, ODER_QTY 3).
    const C2: &str = "uM5CzHpi7Ii61ongpmBh0/fV9NkaBL/I+KjdOgjeVo9CGcY6FcNgyeqjRV5+MacBmsdRZH5oU/vLbkS4vry/Fn/ChHJcbW8P8J2zJuiAxCKTPxOOMbShXbMjn07uAsh9MfWENQyFdHVYJqBT9082Jdc/SFQUii3Zbqb6tu2QEd6dPPRsWntHRFZUaP9Gl8G+9fuQBsRhauLG+wMLTNrfdne8/PUrqL93rm0gHvV11bxcvnvaj0+zUUaWg8Ddhx0hdQ0hPmdFxxOrI5UuafqzO/JaWVzNz33Y5hp43UKxy92NXnV8skf+kT8N15tza6PnapIuZNu1Lt8gyUHgWf9Wyw==";

    fn cipher() -> NoticeCipher {
        NoticeCipher::new(KEY, IV).expect("cipher")
    }

    #[test]
    fn decrypts_an_openssl_ciphertext_exactly() {
        assert_eq!(cipher().decrypt(C1).expect("decrypts"), R1);
    }

    #[test]
    fn a_wrong_key_or_corrupt_payload_is_an_error_not_garbage() {
        let wrong = NoticeCipher::new("kQ3vT8mZp1Lw6Rx0Yc4Nb7Hd2Fs9Ga5X", IV).expect("cipher");
        assert!(wrong.decrypt(C1).is_err());
        assert!(cipher().decrypt("not base64 !!").is_err());
        assert!(cipher().decrypt(&C1[..C1.len() - 4]).is_err());
        assert!(NoticeCipher::new("short", IV).is_err());
        assert!(NoticeCipher::new(KEY, "short").is_err());
        assert_eq!(format!("{:?}", cipher()), "NoticeCipher(<redacted>)");
    }

    #[test]
    fn an_encrypted_fill_frame_parses_by_column_name() {
        let frame = format!("1|H0STCNI9|001|{C1}");
        let notices = parse_data_frame(&frame, Some(&cipher()), PaperMarket::Kr).expect("parses");
        assert_eq!(notices.len(), 1);
        let n = &notices[0];
        assert_eq!(n.kind, NoticeKind::Fill);
        assert_eq!(n.order_no, "0000032811");
        assert_eq!(n.orig_order_no, "0000000000");
        assert_eq!(n.side_code, "02");
        assert_eq!(n.symbol, "005930");
        assert_eq!(n.filled_qty, Some(1));
        assert_eq!(n.filled_price.and_then(KisDecimal::whole), Some(72600));
        assert_eq!(n.fill_time, "151950");
        assert_eq!(n.branch_no, "00950");
        assert_eq!(n.order_qty, Some(1));
        assert_eq!(n.order_price.and_then(KisDecimal::whole), Some(72600));
        assert_eq!(n.cntg_isnm40, "삼성전자");
        assert_eq!(
            n.acnt_no.as_ref().map(SecretString::expose),
            Some("5012345601")
        );
        let rendered = format!("{n:?} {}", serde_json::to_string(n).expect("json"));
        for secret in ["5012345601", "testhts01", "홍길동"] {
            assert!(!rendered.contains(secret), "{secret} leaked: {rendered}");
        }
    }

    #[test]
    fn a_two_record_frame_and_a_plain_frame() {
        let frame = format!("1|H0STCNI9|002|{C2}");
        let notices = parse_data_frame(&frame, Some(&cipher()), PaperMarket::Kr).expect("parses");
        assert_eq!(notices.len(), 2);
        assert_eq!(notices[1].kind, NoticeKind::Receipt);
        assert_eq!(notices[1].order_no, "0000032812");
        assert_eq!(notices[1].filled_qty, Some(0));
        assert_eq!(notices[1].order_qty, Some(3));

        let plain = format!("0|H0STCNI9|001|{R1}");
        assert_eq!(
            parse_data_frame(&plain, None, PaperMarket::Kr).expect("plain")[0].order_no,
            "0000032811"
        );
    }

    #[test]
    fn malformed_frames_are_errors() {
        let c = cipher();
        assert!(parse_data_frame(&format!("1|H0STCNI9|001|{C1}"), None, PaperMarket::Kr).is_err());
        assert!(
            parse_data_frame(&format!("1|H0STCNI0|001|{C1}"), Some(&c), PaperMarket::Kr).is_err()
        );
        assert!(
            parse_data_frame(&format!("1|H0STCNI9|002|{C1}"), Some(&c), PaperMarket::Kr).is_err()
        );
        assert!(
            parse_data_frame(&format!("1|H0STCNI9|x|{C1}"), Some(&c), PaperMarket::Kr).is_err()
        );
        assert!(parse_data_frame("1|H0STCNI9|001", Some(&c), PaperMarket::Kr).is_err());
        assert!(
            parse_data_frame(&format!("2|H0STCNI9|001|{R1}"), Some(&c), PaperMarket::Kr).is_err()
        );
        let err = parse_data_frame(&format!("0|H0STCNI9|001|{R1}^extra"), None, PaperMarket::Kr)
            .expect_err("27");
        assert!(!err.to_string().contains("5012345601"));
    }

    #[test]
    fn control_frames() {
        let ack = format!(
            r#"{{"header":{{"tr_id":"H0STCNI9","tr_key":"testhts01","encrypt":"N"}},"body":{{"rt_cd":"0","msg_cd":"TEST0000","msg1":"SUBSCRIBE SUCCESS","output":{{"iv":"{IV}","key":"{KEY}"}}}}}}"#
        );
        match parse_control_frame(&ack).expect("ack") {
            ControlFrame::Ack(ack) => {
                assert!(ack.accepted);
                assert_eq!(ack.tr_id, "H0STCNI9");
                assert_eq!(ack.msg.as_deref(), Some("SUBSCRIBE SUCCESS"));
                let cipher = ack.cipher.expect("cipher");
                assert_eq!(cipher.decrypt(C1).expect("decrypt"), R1);
            }
            other => panic!("{other:?}"),
        }
        let ping = r#"{"header":{"tr_id":"PINGPONG","datetime":"20261005090000"}}"#;
        assert!(matches!(
            parse_control_frame(ping).expect("ping"),
            ControlFrame::PingPong
        ));
        let refused = r#"{"header":{"tr_id":"H0STCNI9","tr_key":"x","encrypt":"N"},"body":{"rt_cd":"1","msg_cd":"TEST0011","msg1":"invalid tr_key"}}"#;
        match parse_control_frame(refused).expect("refused") {
            ControlFrame::Ack(ack) => {
                assert!(!ack.accepted);
                assert!(ack.cipher.is_none());
            }
            other => panic!("{other:?}"),
        }
        assert!(parse_control_frame("1|H0STCNI9|001|x").is_err());
        assert!(is_data_frame("1|H0STCNI9|001|x"));
        assert!(is_data_frame("0|H0STCNI9|001|x"));
        assert!(!is_data_frame(ping));
    }

    /// A US fill record (25 columns, `ccnl_notice.py:64-90`), encrypted with
    /// [`KEY`]/[`IV`] by OpenSSL 3.5.7 as above. Made-up values.
    const R_US: &str = "testhts01^7012345601^0030135009^0000000000^02^0^00^AAPL^1^145.2500^093105^0^2^2^01234^2^홍길동^APPLE INC^0^^^^^^145.250000000000";
    const C_US: &str = "hO6zYXEZ3+OcpMN7QFenLozt/+6rI9g+J3wMA6lwVeWW1I6WWSEgjTOJXc2mIfThuXRxETfHv5cn5t5kBLWEeUCh/fPDNBA1RYeMXvLxRYl/06g6IBy/uh7J2Hku9oFAtfYanMYvz2ICxwTZGS+JEAYRw7+EdnJMVe5e2qKjt+pLOuBSvHqbMwddkuwoCqou";

    #[test]
    fn a_us_fill_frame_parses_by_its_own_columns() {
        assert_eq!(cipher().decrypt(C_US).expect("decrypts"), R_US);
        let frame = format!("1|H0GSCNI9|001|{C_US}");
        let notices = parse_data_frame(&frame, Some(&cipher()), PaperMarket::Us).expect("parses");
        let n = &notices[0];
        assert_eq!(n.kind, NoticeKind::Fill);
        assert_eq!(n.order_no, "0030135009");
        assert_eq!(n.side_code, "02");
        assert_eq!(n.symbol, "AAPL");
        assert_eq!(n.filled_qty, Some(1));
        assert_eq!(n.fill_time, "093105");
        assert_eq!(n.branch_no, "01234");
        assert_eq!(n.order_qty, Some(2));
        assert_eq!(n.cntg_isnm40, "APPLE INC");
        assert_eq!(n.order_price, None);
        assert_eq!(n.us_fill_price(4), Ok(1_452_500));
        assert_eq!(
            n.acnt_no.as_ref().map(SecretString::expose),
            Some("7012345601")
        );
        let rendered = format!("{n:?} {}", serde_json::to_string(n).expect("json"));
        for secret in ["7012345601", "testhts01", "홍길동"] {
            assert!(!rendered.contains(secret), "{secret} leaked");
        }
        // A KR frame is not a US one, and the other way round.
        assert!(parse_data_frame(&frame, Some(&cipher()), PaperMarket::Kr).is_err());
        let kr = format!("1|H0STCNI9|001|{C1}");
        assert!(parse_data_frame(&kr, Some(&cipher()), PaperMarket::Us).is_err());
        // 25 columns, not 26.
        let wide = format!("0|H0GSCNI9|001|{R_US}^extra");
        assert!(parse_data_frame(&wide, None, PaperMarket::Us).is_err());
    }

    #[test]
    fn the_us_fill_price_is_the_one_exact_at_the_money_scale() {
        let plain = |unpr: &str, unpr12: &str| {
            let record = R_US
                .replace("^145.2500^", &format!("^{unpr}^"))
                .replace("^145.250000000000", &format!("^{unpr12}"));
            parse_data_frame(&format!("0|H0GSCNI9|001|{record}"), None, PaperMarket::Us)
                .expect("parses")
                .remove(0)
        };
        // Only CNTG_UNPR12 is exact at 4 (CNTG_UNPR blank).
        assert_eq!(
            plain("", "145.250000000000").us_fill_price(4),
            Ok(1_452_500)
        );
        // Only CNTG_UNPR is exact at 4 (CNTG_UNPR12 carries more digits).
        assert_eq!(
            plain("0.5123", "0.512345678901").us_fill_price(4),
            Ok(5_123)
        );
        // Two exact readings that disagree: refused, never guessed.
        assert!(plain("14525", "145.250000000000").us_fill_price(4).is_err());
        // A CNTG_UNPR without a point has four implied places (US-PAPER-1 PAX, the
        // 2026-10-26 open at 10.0000 stated `100000`), alone or beside CNTG_UNPR12.
        assert_eq!(plain("100000", "").us_fill_price(4), Ok(100_000));
        assert_eq!(
            plain("1452500", "145.250000000000").us_fill_price(4),
            Ok(1_452_500)
        );
        // Neither: refused.
        assert!(plain("", "").us_fill_price(4).is_err());
        assert!(plain("0", "-1").us_fill_price(4).is_err());
    }

    /// Paper-width records (FIX-1025 A3): the leading 23 KR / 21 US columns,
    /// read by name as KIS's client reads them, the columns past the end
    /// empty. Made-up values in the account fields (`testhts01`, `5012345601`,
    /// `홍길동`), as every fixture here.
    const R_KR_PAPER_FILL: &str = "testhts01^5012345601^0000032811^0000000000^02^0^00^0^005930^1^72600^151950^0^2^2^00950^1^홍길동^0^1^Y^^10";
    const R_KR_PAPER_RECEIPT: &str = "testhts01^5012345601^0000032812^0000000000^02^0^00^0^005930^0^0^151951^0^1^Y^00950^3^홍길동^0^1^Y^^10";
    const R_KR_PAPER_REFUSAL: &str = "testhts01^5012345601^0000032813^0000000000^01^0^00^0^005930^0^0^151952^1^1^N^00950^5^홍길동^0^1^Y^^10";
    const R_US_PAPER_FILL: &str = "testhts01^7012345601^0030135009^0000000000^02^0^00^AAPL^1^145.2500^093105^0^2^2^01234^2^홍길동^APPLE INC^0^^";
    const R_US_PAPER_RECEIPT: &str = "testhts01^7012345601^0030135010^0000000000^02^0^00^AAPL^0^0^093106^0^1^Y^01234^4^홍길동^APPLE INC^0^^";
    const R_US_PAPER_REFUSAL: &str = "testhts01^7012345601^0030135011^0000000000^01^0^00^AAPL^0^0^093107^1^1^N^01234^6^홍길동^APPLE INC^0^^";

    fn one(frame: &str, market: PaperMarket) -> ExecutionNotice {
        let mut notices = parse_data_frame(frame, None, market).expect("parses");
        assert_eq!(notices.len(), 1);
        notices.remove(0)
    }

    #[test]
    fn paper_width_kr_records_parse_fill_receipt_and_refusal() {
        assert_eq!(R_KR_PAPER_FILL.split('^').count(), PAPER_NOTICE_WIDTH);
        let fill = one(
            &format!("0|H0STCNI9|001|{R_KR_PAPER_FILL}"),
            PaperMarket::Kr,
        );
        assert_eq!(fill.kind, NoticeKind::Fill);
        assert_eq!(fill.order_no, "0000032811");
        assert_eq!(fill.side_code, "02");
        assert_eq!(fill.symbol, "005930");
        assert_eq!(fill.filled_qty, Some(1));
        assert_eq!(fill.filled_price.and_then(KisDecimal::whole), Some(72600));
        assert_eq!(fill.fill_time, "151950");
        assert_eq!(fill.branch_no, "00950");
        assert_eq!(fill.order_qty, Some(1));
        assert_eq!(
            fill.order_price, None,
            "ODER_PRC is past a paper record's end"
        );
        assert_eq!(fill.cntg_isnm40, "");
        let rendered = format!("{fill:?} {}", serde_json::to_string(&fill).expect("json"));
        for secret in ["5012345601", "testhts01", "홍길동"] {
            assert!(!rendered.contains(secret), "{secret} leaked: {rendered}");
        }

        let receipt = one(
            &format!("0|H0STCNI9|001|{R_KR_PAPER_RECEIPT}"),
            PaperMarket::Kr,
        );
        assert_eq!(receipt.kind, NoticeKind::Receipt);
        assert_eq!(receipt.order_no, "0000032812");
        assert_eq!(receipt.refused_code, "0");
        assert_eq!(receipt.accept_code, "Y");
        assert_eq!(receipt.order_qty, Some(3));

        let refusal = one(
            &format!("0|H0STCNI9|001|{R_KR_PAPER_REFUSAL}"),
            PaperMarket::Kr,
        );
        assert_eq!(refusal.kind, NoticeKind::Receipt);
        assert_eq!(refusal.side_code, "01");
        assert_eq!(refusal.refused_code, "1");
        assert_eq!(refusal.order_qty, Some(5));

        // Two paper records in one frame; a width that is neither is refused.
        let two = format!("0|H0STCNI9|002|{R_KR_PAPER_FILL}^{R_KR_PAPER_RECEIPT}");
        assert_eq!(
            parse_data_frame(&two, None, PaperMarket::Kr)
                .expect("two")
                .len(),
            2
        );
        let odd = format!("0|H0STCNI9|001|{R_KR_PAPER_FILL}^x");
        let error = parse_data_frame(&odd, None, PaperMarket::Kr).expect_err("24 fields");
        assert!(
            error
                .to_string()
                .contains("24 fields for 1 record(s) of 26 or 23")
        );
        assert!(!error.to_string().contains("5012345601"));
    }

    #[test]
    fn paper_width_us_records_parse_fill_receipt_and_refusal() {
        assert_eq!(R_US_PAPER_FILL.split('^').count(), US_PAPER_NOTICE_WIDTH);
        let fill = one(
            &format!("0|H0GSCNI9|001|{R_US_PAPER_FILL}"),
            PaperMarket::Us,
        );
        assert_eq!(fill.kind, NoticeKind::Fill);
        assert_eq!(fill.order_no, "0030135009");
        assert_eq!(fill.side_code, "02");
        assert_eq!(fill.symbol, "AAPL");
        assert_eq!(fill.filled_qty, Some(1));
        assert_eq!(fill.fill_time, "093105");
        assert_eq!(fill.order_qty, Some(2));
        assert_eq!(fill.cntg_isnm40, "APPLE INC");
        assert_eq!(
            fill.filled_price_alt, None,
            "CNTG_UNPR12 is past a paper record's end"
        );
        assert_eq!(
            fill.us_fill_price(4),
            Ok(1_452_500),
            "CNTG_UNPR alone is the price"
        );

        let receipt = one(
            &format!("0|H0GSCNI9|001|{R_US_PAPER_RECEIPT}"),
            PaperMarket::Us,
        );
        assert_eq!(receipt.kind, NoticeKind::Receipt);
        assert_eq!(receipt.order_no, "0030135010");
        assert_eq!(receipt.accept_code, "Y");
        assert_eq!(receipt.order_qty, Some(4));

        let refusal = one(
            &format!("0|H0GSCNI9|001|{R_US_PAPER_REFUSAL}"),
            PaperMarket::Us,
        );
        assert_eq!(refusal.kind, NoticeKind::Receipt);
        assert_eq!(refusal.side_code, "01");
        assert_eq!(refusal.refused_code, "1");
        assert_eq!(refusal.order_qty, Some(6));

        // A KR paper record is not a US one.
        assert!(
            parse_data_frame(
                &format!("0|H0GSCNI9|001|{R_KR_PAPER_FILL}"),
                None,
                PaperMarket::Us
            )
            .is_err()
        );
    }

    #[test]
    fn subscribe_and_approval_messages() {
        let approval = ApprovalKey::new("approval-xyz").expect("key");
        let hts = SecretString::new("testhts01").expect("hts");
        assert_eq!(
            subscribe_message(&approval, &hts, PaperMarket::Kr),
            r#"{"header":{"approval_key":"approval-xyz","custtype":"P","tr_type":"1","content-type":"utf-8"},"body":{"input":{"tr_id":"H0STCNI9","tr_key":"testhts01"}}}"#
        );
        let body: Value = serde_json::from_str(&approval_request_body(
            &SecretString::new("k").expect("k"),
            &SecretString::new("s").expect("s"),
        ))
        .expect("json");
        assert_eq!(body["secretkey"], "s");
        assert!(body.get("appsecret").is_none());
        assert!(
            subscribe_message(&approval, &hts, PaperMarket::Us)
                .contains(r#""tr_id":"H0GSCNI9","tr_key":"testhts01""#)
        );
        assert!(parse_approval_response(200, br#"{"approval_key":"a-b-c"}"#).is_ok());
        assert!(parse_approval_response(200, br#"{"approval_key":""}"#).is_err());
        assert!(parse_approval_response(500, br#"{"approval_key":"a"}"#).is_err());
        assert!(!format!("{approval:?}").contains("approval-xyz"));
    }
}
