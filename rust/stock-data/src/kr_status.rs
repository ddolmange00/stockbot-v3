//! KRX administrative designation of one instrument (`STRATEGY.md` §2 종목 상태 ·
//! §5-1 A16): 관리종목 · 투자경고/위험 · 정리매매 · 거래정지 are HARD exclusions,
//! 투자주의 · 단기과열 are not. A port of
//! `stockbot/markets/kr/gates/stock_status.py` `classify_status` (the V2-verified
//! code tables, the dedicated Y/N flags added 2026-06-01) over the KIS
//! `inquire-price` (`FHKST01010100`) answer, with one deliberate difference.
//!
//! # Fields (the 2026-06-01 paper probe; `tests/unit/test_stock_status.py`)
//!
//! | field | normal | meaning |
//! |---|---|---|
//! | `iscd_stat_cls_code` | `00`/`55`/`57`… | one code: 51 관리 · 52 투자위험 · 53 투자경고 · 54 투자주의 · 55 신용가능 · 57 증거금100% · 58 거래정지 · 59 단기과열 — a credit code (55/57) can **mask** 관리/정지 |
//! | `mrkt_warn_cls_code` | `00` | 01 투자주의 · 02 투자경고 · 03 투자위험 |
//! | `sltr_yn` | `N` | 정리매매 |
//! | `temp_stop_yn` | `N` | 거래정지 (the live stand-in for the absent `trht_yn`) |
//! | `mang_issu_cls_code` | `N` | 관리종목 (a Y/N flag despite its name) |
//!
//! Only normal answers were ever observed live; the blocking values (`Y`, 51,
//! 58, …) come from the V2 table and the KIS naming — `[U]` until the first
//! real designation is recorded.
//!
//! # The difference: an absent field is not "normal"
//!
//! The legacy defaulted a missing or blank field to `00`/`N` (fail-open, high
//! recall for a scanner). This kernel is a gate input, and `STRATEGY.md` §5-1
//! says NA is never PASS: a missing or blank required field makes the verdict
//! [`Designation::Unknown`], whatever the other fields say — unless another
//! field already blocks (a block the answer states is a block). An
//! unrecognised code is not a block either way: it is reported (`unknown_codes`)
//! and makes the verdict `Unknown`, never `Clear`.

/// The five required fields, in table order.
pub const REQUIRED_FIELDS: [&str; 5] = [
    "iscd_stat_cls_code",
    "mrkt_warn_cls_code",
    "sltr_yn",
    "temp_stop_yn",
    "mang_issu_cls_code",
];

/// One blocking category (`STRATEGY.md` §2 HARD exclusions).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Block {
    /// 관리종목 (`iscd` 51 or `mang_issu_cls_code = Y`).
    Management,
    /// 투자위험 (`iscd` 52 or `mrkt_warn` 03).
    InvestRisk,
    /// 투자경고 (`iscd` 53 or `mrkt_warn` 02).
    InvestWarning,
    /// 거래정지 (`iscd` 58 or `temp_stop_yn = Y`).
    TradingHalt,
    /// 정리매매 (`sltr_yn = Y`).
    Liquidation,
}

impl Block {
    /// Stable code.
    pub const fn code(self) -> &'static str {
        match self {
            Block::Management => "MANAGEMENT",
            Block::InvestRisk => "INVEST_RISK",
            Block::InvestWarning => "INVEST_WARNING",
            Block::TradingHalt => "TRADING_HALT",
            Block::Liquidation => "LIQUIDATION",
        }
    }
}

/// Non-blocking notices (the legacy kept them as reference).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Notice {
    /// 투자주의 (`iscd` 54 or `mrkt_warn` 01).
    InvestCaution,
    /// 단기과열 (`iscd` 59).
    Overheat,
}

/// The verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Designation {
    /// At least one HARD category, sorted, deduplicated.
    Blocked {
        /// The categories.
        blocks: Vec<Block>,
        /// Non-blocking notices alongside.
        notices: Vec<Notice>,
    },
    /// Every required field present and recognised, none blocking.
    Clear {
        /// Non-blocking notices.
        notices: Vec<Notice>,
    },
    /// Not decidable: a required field is missing or blank, or a code is
    /// outside the table.
    Unknown {
        /// Required fields missing or blank.
        missing: Vec<&'static str>,
        /// `field=value` of every unrecognised code.
        unknown_codes: Vec<String>,
    },
}

/// The raw answer fields, verbatim (`None` = absent from the answer).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatusFields<'a> {
    /// `iscd_stat_cls_code`.
    pub iscd_stat_cls_code: Option<&'a str>,
    /// `mrkt_warn_cls_code`.
    pub mrkt_warn_cls_code: Option<&'a str>,
    /// `sltr_yn`.
    pub sltr_yn: Option<&'a str>,
    /// `temp_stop_yn`.
    pub temp_stop_yn: Option<&'a str>,
    /// `mang_issu_cls_code`.
    pub mang_issu_cls_code: Option<&'a str>,
}

enum Code<T> {
    Known(T),
    Missing,
    Unrecognised(String),
}

fn trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// `_ISCD_STAT`: `(block, notice)`.
/// What one code means: the block it imposes and the notice it carries.
type Effect = (Option<Block>, Option<Notice>);

fn iscd(code: &str) -> Option<Effect> {
    Some(match code {
        "00" | "55" | "57" => (None, None),
        "51" => (Some(Block::Management), None),
        "52" => (Some(Block::InvestRisk), None),
        "53" => (Some(Block::InvestWarning), None),
        "54" => (None, Some(Notice::InvestCaution)),
        "58" => (Some(Block::TradingHalt), None),
        "59" => (None, Some(Notice::Overheat)),
        _ => return None,
    })
}

/// `_MRKT_WARN`.
fn mrkt_warn(code: &str) -> Option<Effect> {
    Some(match code {
        "00" => (None, None),
        "01" => (None, Some(Notice::InvestCaution)),
        "02" => (Some(Block::InvestWarning), None),
        "03" => (Some(Block::InvestRisk), None),
        _ => return None,
    })
}

fn yes_no(value: Option<&str>) -> Code<bool> {
    match trimmed(value) {
        None => Code::Missing,
        Some(v) => match v.to_ascii_uppercase().as_str() {
            "Y" => Code::Known(true),
            "N" => Code::Known(false),
            _ => Code::Unrecognised(v),
        },
    }
}

fn table(value: Option<&str>, lookup: fn(&str) -> Option<Effect>) -> Code<Effect> {
    match trimmed(value) {
        None => Code::Missing,
        Some(v) => lookup(&v).map_or(Code::Unrecognised(v), Code::Known),
    }
}

/// Classifies the lake form of an answer: the `kr_status` feature set
/// (`kr_status__<field>`, `stockbot_io` `kis_symbol_observe`) stores the two codes
/// as their numbers (`"00"` → 0, `"55"` → 55) and the three flags as 1 (`Y`) / 0
/// (`N`); a field without a value (`MISSING` row, or no row) is `None`. Values in
/// [`REQUIRED_FIELDS`] order.
pub fn classify_features(values: [Option<f64>; 5]) -> Designation {
    let code = |v: Option<f64>| -> Option<String> {
        v.filter(|x| x.is_finite() && x.fract() == 0.0 && (0.0..100.0).contains(x))
            .map(|x| format!("{:02}", x as i64))
            .or_else(|| v.map(|x| format!("{x}")))
    };
    let flag = |v: Option<f64>| -> Option<String> {
        v.map(|x| {
            if x == 1.0 {
                "Y".to_string()
            } else if x == 0.0 {
                "N".to_string()
            } else {
                format!("{x}")
            }
        })
    };
    let texts = [
        code(values[0]),
        code(values[1]),
        flag(values[2]),
        flag(values[3]),
        flag(values[4]),
    ];
    classify(&StatusFields {
        iscd_stat_cls_code: texts[0].as_deref(),
        mrkt_warn_cls_code: texts[1].as_deref(),
        sltr_yn: texts[2].as_deref(),
        temp_stop_yn: texts[3].as_deref(),
        mang_issu_cls_code: texts[4].as_deref(),
    })
}

/// Classifies one answer (module doc).
pub fn classify(fields: &StatusFields<'_>) -> Designation {
    let mut blocks: Vec<Block> = Vec::new();
    let mut notices: Vec<Notice> = Vec::new();
    let mut missing: Vec<&'static str> = Vec::new();
    let mut unknown_codes: Vec<String> = Vec::new();

    let coded = [
        (REQUIRED_FIELDS[0], table(fields.iscd_stat_cls_code, iscd)),
        (
            REQUIRED_FIELDS[1],
            table(fields.mrkt_warn_cls_code, mrkt_warn),
        ),
    ];
    for (name, code) in coded {
        match code {
            Code::Known((block, notice)) => {
                blocks.extend(block);
                notices.extend(notice);
            }
            Code::Missing => missing.push(name),
            Code::Unrecognised(v) => unknown_codes.push(format!("{name}={v}")),
        }
    }
    let flags = [
        (REQUIRED_FIELDS[2], fields.sltr_yn, Block::Liquidation),
        (REQUIRED_FIELDS[3], fields.temp_stop_yn, Block::TradingHalt),
        (
            REQUIRED_FIELDS[4],
            fields.mang_issu_cls_code,
            Block::Management,
        ),
    ];
    for (name, value, block) in flags {
        match yes_no(value) {
            Code::Known(true) => blocks.push(block),
            Code::Known(false) => {}
            Code::Missing => missing.push(name),
            Code::Unrecognised(v) => unknown_codes.push(format!("{name}={v}")),
        }
    }
    blocks.sort_unstable();
    blocks.dedup();
    notices.sort_unstable();
    notices.dedup();
    if !blocks.is_empty() {
        return Designation::Blocked { blocks, notices };
    }
    if !missing.is_empty() || !unknown_codes.is_empty() {
        return Designation::Unknown {
            missing,
            unknown_codes,
        };
    }
    Designation::Clear { notices }
}
