//! The tone of a news headline — 호재 · 악재 · 중립 — read by a fixed word list, the same rule in
//! every market (정민님 2026-10-18 저녁 ②: "뉴스는 건수가 아니라 내용으로 — 악재 뉴스가 많으면 악재, 호재
//! 뉴스가 많으면 호재"). Code, not a model: the Naver Search API terms bar any AI input of an item
//! (K1, `docs/research/2026-10-18-source-terms-addendum.md`), and a code rule is reproducible at
//! any cutoff. Only the headline is read (never the body), and nothing of a KR item is kept past
//! its 21 days — not its text, not its tone counts (K1 2.3: derived works too; G2-T4 2026-10-19):
//! every run reads the tones of the items it holds.
//!
//! # The rule ([`RULE`])
//!
//! 1. The headline is cleaned ([`clean_title`]: tags dropped, character references decoded, white
//!    space collapsed — the retired `news_analysis_loaders._clean_title`); a Korean headline is
//!    then read without its white space (`공급계약 체결` = `공급계약체결`, as DART spells its titles),
//!    an English one lower-cased with words matched on `[a-z0-9]` boundaries.
//! 2. The terms of the language are found **longest first**, never overlapping: a longer term
//!    hides the shorter ones inside it (`적자축소` 호재 hides `적자` 악재; `불기소` hides `기소`).
//!    Korean reads two tables: the disclosure kernel's title table
//!    (`stock_strategy::disclosure::CATEGORIES` — the A11 block, the ⑤ exit, the catalyst; a
//!    negative severity is 악재, a positive one 호재, so a headline naming a filing reads as the
//!    runner reads the filing) and this module's news table ([`KO_TERMS`]: earnings, prices,
//!    ratings, legal, product and demand words a filing title never uses). English reads
//!    [`EN_TERMS`] — the same categories, English words. A masking term ([`KO_MASKS`] ·
//!    [`EN_MASKS`]) hides a phrase that would read wrong (`감자칩`, `고소득`), counting nothing.
//! 3. A reversal word outside every matched term neutralises the hits it reverses — the disclosure
//!    kernel's rule extended to news words: [`KO_NEGATIVE_REVERSALS`] (the kernel's
//!    `REVERSAL_TERMS` and 부인 · 사실무근 · 탈출 …) the 악재 hits, except the kernel's
//!    `NON_REVERSIBLE` categories (감사의견 거절, 횡령·배임, 상장폐지, 부도); [`KO_POSITIVE_REVERSALS`] (the
//!    kernel's `POSITIVE_REVERSAL_TERMS` and 무산 · 불발 …) the 호재 hits. English the same with
//!    [`EN_NEGATIVE_REVERSALS`] / [`EN_POSITIVE_REVERSALS`].
//! 4. The tone: more 호재 hits than 악재 → [`Tone::Good`], more 악재 → [`Tone::Bad`], else
//!    [`Tone::Neutral`] (no hit, or as many of each — a headline of both is not decided).
//!
//! The word lists are a first edition **[U]**: their precision on a labelled sample of stored
//! headlines is not measured yet; a change of any list or rule is a new [`RULE`] (the stored daily
//! counts carry the rule that made them, [`RULE_CODE`]).

use std::sync::LazyLock;

use regex::Regex;
use stock_strategy::disclosure::{
    CATEGORIES, NON_REVERSIBLE, POSITIVE_REVERSAL_TERMS, REVERSAL_TERMS,
};

use crate::py_compat::is_py_space;

/// The rule (word lists and reading) version — and of the counts made with it: `2026-10-19.1`, a
/// KR count holds only the items about the company searched ([`crate::news_relevance`], G2-T4).
pub const RULE: &str = "news-tone.2026-10-19.1";
/// [`RULE`] as a number (`YYYYMMDDnn`), the stored rows' `tone_rule`.
pub const RULE_CODE: i64 = 2_026_101_901;

/// A headline's tone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tone {
    /// 호재: more good hits than bad.
    Good,
    /// 악재: more bad hits than good.
    Bad,
    /// 중립: no hit, or as many of each.
    Neutral,
}

impl Tone {
    /// Its code in documents (`GOOD` · `BAD` · `NEUTRAL`).
    pub const fn code(self) -> &'static str {
        match self {
            Tone::Good => "GOOD",
            Tone::Bad => "BAD",
            Tone::Neutral => "NEUTRAL",
        }
    }

    /// The tone of a filing (정민님 2026-10-19 변경 4: "공시 - 악재/호재/중립"): the runner's disclosure
    /// kernel (`stock_strategy::disclosure::classify` — the DART title table, an SEC 8-K's items, an
    /// offering form) by its primary severity's sign — negative 악재, positive 호재, `0` (no
    /// category, a reversal term, a record category such as 8-K 5.01) 중립. The kernel's own reading,
    /// not this module's word lists: a filing reads as the runner reads it.
    pub const fn of_severity(severity: i16) -> Tone {
        if severity < 0 {
            Tone::Bad
        } else if severity > 0 {
            Tone::Good
        } else {
            Tone::Neutral
        }
    }

    /// The tone of `good` and `bad` counts (rule 4) — of one headline's hits, or of a window's
    /// headlines.
    pub const fn of_counts(good: i64, bad: i64) -> Tone {
        if good > bad {
            Tone::Good
        } else if bad > good {
            Tone::Bad
        } else {
            Tone::Neutral
        }
    }
}

/// The language of a headline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    /// Korean (the KR news: Naver).
    Ko,
    /// English (the US news: Finnhub).
    En,
}

impl Lang {
    /// The language of a market's news (`KR` · `US`).
    pub fn of_market(market: &str) -> Option<Lang> {
        match market {
            "KR" => Some(Lang::Ko),
            "US" => Some(Lang::En),
            _ => None,
        }
    }
}

/// What a term says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Polarity {
    /// 호재.
    Good,
    /// 악재.
    Bad,
    /// A masking term: hides a phrase, counts nothing.
    Mask,
}

/// One term of a table: `(term, category, polarity)`.
pub type Term = (&'static str, &'static str, Polarity);

use Polarity::{Bad as B, Good as G, Mask as M};

/// The Korean news table (white space removed, ASCII lower-case; rule 2). The disclosure kernel's
/// title table is read beside it, not copied here.
pub const KO_TERMS: &[Term] = &[
    // earnings
    ("어닝서프라이즈", "earnings_beat", G),
    ("깜짝실적", "earnings_beat", G),
    ("호실적", "earnings_beat", G),
    ("실적호조", "earnings_beat", G),
    ("실적개선", "earnings_beat", G),
    ("실적성장", "earnings_beat", G),
    ("실적회복", "earnings_beat", G),
    ("사상최대", "earnings_beat", G),
    ("역대최대", "earnings_beat", G),
    ("최대실적", "earnings_beat", G),
    ("최고실적", "earnings_beat", G),
    ("최대매출", "earnings_beat", G),
    ("최대이익", "earnings_beat", G),
    ("흑자전환", "earnings_beat", G),
    ("흑자", "earnings_beat", G),
    ("적자축소", "earnings_beat", G),
    ("적자감소", "earnings_beat", G),
    ("적자탈출", "earnings_beat", G),
    ("적자급감", "earnings_beat", G),
    ("손실축소", "earnings_beat", G),
    ("손실급감", "earnings_beat", G),
    ("턴어라운드", "earnings_beat", G),
    ("매출증가", "earnings_beat", G),
    ("매출급증", "earnings_beat", G),
    ("이익증가", "earnings_beat", G),
    ("이익급증", "earnings_beat", G),
    ("수출증가", "earnings_beat", G),
    ("판매증가", "earnings_beat", G),
    ("증익", "earnings_beat", G),
    ("고성장", "earnings_beat", G),
    ("컨센서스상회", "earnings_beat", G),
    ("기대치상회", "earnings_beat", G),
    ("예상치상회", "earnings_beat", G),
    ("흑자축소", "earnings_miss", B),
    ("흑자감소", "earnings_miss", B),
    ("어닝쇼크", "earnings_miss", B),
    ("실적쇼크", "earnings_miss", B),
    ("실적부진", "earnings_miss", B),
    ("실적악화", "earnings_miss", B),
    ("실적둔화", "earnings_miss", B),
    ("적자전환", "earnings_miss", B),
    ("적자확대", "earnings_miss", B),
    ("적자지속", "earnings_miss", B),
    ("적자급증", "earnings_miss", B),
    ("적자", "earnings_miss", B),
    ("영업손실", "earnings_miss", B),
    ("순손실", "earnings_miss", B),
    ("손실확대", "earnings_miss", B),
    ("손실급증", "earnings_miss", B),
    ("손실", "earnings_miss", B),
    ("감익", "earnings_miss", B),
    ("역성장", "earnings_miss", B),
    ("매출감소", "earnings_miss", B),
    ("매출급감", "earnings_miss", B),
    ("이익감소", "earnings_miss", B),
    ("이익급감", "earnings_miss", B),
    ("수출감소", "earnings_miss", B),
    ("판매감소", "earnings_miss", B),
    ("수주감소", "earnings_miss", B),
    ("급감", "earnings_miss", B),
    ("컨센서스하회", "earnings_miss", B),
    ("기대치하회", "earnings_miss", B),
    ("예상치하회", "earnings_miss", B),
    ("부진", "earnings_miss", B),
    // contracts and approvals
    ("수주", "contract_win", G),
    ("공급계약", "contract_win", G),
    ("납품계약", "contract_win", G),
    ("독점계약", "contract_win", G),
    ("장기계약", "contract_win", G),
    ("계약체결", "contract_win", G),
    ("업무협약", "contract_win", G),
    ("mou", "contract_win", G),
    ("파트너십", "contract_win", G),
    ("공급계약해지", "contract_loss", B),
    ("계약해지", "contract_loss", B),
    ("계약취소", "contract_loss", B),
    ("계약파기", "contract_loss", B),
    ("수주취소", "contract_loss", B),
    ("승인획득", "approval", G),
    ("허가획득", "approval", G),
    ("품목허가", "approval", G),
    ("시판허가", "approval", G),
    ("판매허가", "approval", G),
    ("fda승인", "approval", G),
    ("임상성공", "approval", G),
    ("임상통과", "approval", G),
    ("특허취득", "approval", G),
    ("특허등록", "approval", G),
    ("인증획득", "approval", G),
    ("기술이전", "approval", G),
    ("기술수출", "approval", G),
    ("라이선스아웃", "approval", G),
    ("임상실패", "approval_fail", B),
    ("임상중단", "approval_fail", B),
    ("허가거절", "approval_fail", B),
    ("승인거절", "approval_fail", B),
    ("반려", "approval_fail", B),
    // capital return and raising
    ("자사주매입", "capital_return", G),
    ("자사주소각", "capital_return", G),
    ("주식소각", "capital_return", G),
    ("배당확대", "capital_return", G),
    ("배당증가", "capital_return", G),
    ("배당상향", "capital_return", G),
    ("고배당", "capital_return", G),
    ("특별배당", "capital_return", G),
    ("주주환원", "capital_return", G),
    ("투자유치", "funding", G),
    ("증설", "funding", G),
    ("신공장", "funding", G),
    ("자금난", "financial_distress", B),
    ("유동성위기", "financial_distress", B),
    ("채무불이행", "financial_distress", B),
    ("디폴트", "financial_distress", B),
    ("워크아웃", "financial_distress", B),
    ("법정관리", "financial_distress", B),
    ("오버행", "supply_overhang", B),
    ("블록딜", "supply_overhang", B),
    ("대주주매도", "supply_overhang", B),
    ("전환사채", "supply_overhang", B),
    ("무상감자", "capital_reduction", B),
    ("유상감자", "capital_reduction", B),
    // ratings
    ("목표가상향", "rating_up", G),
    ("목표주가상향", "rating_up", G),
    ("투자의견상향", "rating_up", G),
    ("매수의견", "rating_up", G),
    ("신용등급상향", "rating_up", G),
    ("등급상향", "rating_up", G),
    ("목표가하향", "rating_down", B),
    ("목표주가하향", "rating_down", B),
    ("투자의견하향", "rating_down", B),
    ("매도의견", "rating_down", B),
    ("신용등급하향", "rating_down", B),
    ("등급하향", "rating_down", B),
    ("등급강등", "rating_down", B),
    // prices
    ("급등", "price_up", G),
    ("급반등", "price_up", G),
    ("상한가", "price_up", G),
    ("신고가", "price_up", G),
    ("최고가", "price_up", G),
    ("강세", "price_up", G),
    ("상승세", "price_up", G),
    ("주가상승", "price_up", G),
    ("반등", "price_up", G),
    ("랠리", "price_up", G),
    ("껑충", "price_up", G),
    ("훨훨", "price_up", G),
    ("치솟", "price_up", G),
    ("급락", "price_down", B),
    ("하한가", "price_down", B),
    ("신저가", "price_down", B),
    ("최저가", "price_down", B),
    ("약세", "price_down", B),
    ("하락세", "price_down", B),
    ("주가하락", "price_down", B),
    ("폭락", "price_down", B),
    ("추락", "price_down", B),
    ("곤두박질", "price_down", B),
    ("털썩", "price_down", B),
    ("반토막", "price_down", B),
    // legal
    ("무혐의처분", "legal_clear", G),
    ("불기소처분", "legal_clear", G),
    ("무혐의", "legal_clear", G),
    ("불기소", "legal_clear", G),
    ("승소", "legal_clear", G),
    ("압수수색", "legal", B),
    ("검찰", "legal", B),
    ("기소", "legal", B),
    ("구속", "legal", B),
    ("고발", "legal", B),
    ("피소", "legal", B),
    ("패소", "legal", B),
    ("소송", "legal", B),
    ("제재", "legal", B),
    ("과징금", "legal", B),
    ("벌금", "legal", B),
    ("영업정지", "legal", B),
    ("수사", "legal", B),
    ("혐의", "legal", B),
    ("징계", "legal", B),
    ("분식회계", "legal", B),
    ("회계부정", "legal", B),
    ("주가조작", "legal", B),
    ("시세조종", "legal", B),
    ("불공정거래", "legal", B),
    ("내부자거래", "legal", B),
    // operations
    ("리콜", "operations", B),
    ("결함", "operations", B),
    ("화재", "operations", B),
    ("폭발", "operations", B),
    ("유출", "operations", B),
    ("해킹", "operations", B),
    ("생산중단", "operations", B),
    ("가동중단", "operations", B),
    ("공급중단", "operations", B),
    ("판매중단", "operations", B),
    ("납품중단", "operations", B),
    ("파업", "operations", B),
    ("감원", "operations", B),
    ("구조조정", "operations", B),
    ("희망퇴직", "operations", B),
    ("폐업", "operations", B),
    ("사업철수", "operations", B),
    ("시장철수", "operations", B),
    // demand and sentiment
    ("호황", "demand_up", G),
    ("수혜", "demand_up", G),
    ("기대감", "demand_up", G),
    ("호재", "demand_up", G),
    ("품귀", "demand_up", G),
    ("완판", "demand_up", G),
    ("회복세", "demand_up", G),
    ("성장세", "demand_up", G),
    ("청신호", "demand_up", G),
    ("우려", "demand_down", B),
    ("악재", "demand_down", B),
    ("위기", "demand_down", B),
    ("경고", "demand_down", B),
    ("쇼크", "demand_down", B),
    ("타격", "demand_down", B),
    ("둔화", "demand_down", B),
    ("침체", "demand_down", B),
    ("불황", "demand_down", B),
    ("적신호", "demand_down", B),
    ("먹구름", "demand_down", B),
];

/// Korean phrases that would read wrong: hidden, counted as nothing.
pub const KO_MASKS: &[Term] = &[
    ("감자칩", "mask", M),
    ("고소득", "mask", M),
    ("급등락", "mask", M),
    ("디폴트옵션", "mask", M),
];

/// Korean words that neutralise the 악재 hits (rule 3): the kernel's `REVERSAL_TERMS` and these.
pub const KO_NEGATIVE_REVERSALS: &[&str] =
    &["부인", "사실무근", "일축", "탈출", "벗어나", "벗어난"];
/// Korean words that neutralise the 호재 hits (rule 3): the kernel's `POSITIVE_REVERSAL_TERMS` and
/// these.
pub const KO_POSITIVE_REVERSALS: &[&str] = &["무산", "불발", "보류", "중단"];

/// The English table (lower-case; words matched on `[a-z0-9]` boundaries — rule 1).
pub const EN_TERMS: &[Term] = &[
    // earnings
    ("beats", "earnings_beat", G),
    ("beat estimates", "earnings_beat", G),
    ("tops estimates", "earnings_beat", G),
    ("tops forecasts", "earnings_beat", G),
    ("tops expectations", "earnings_beat", G),
    ("beats expectations", "earnings_beat", G),
    ("exceeds expectations", "earnings_beat", G),
    ("record revenue", "earnings_beat", G),
    ("record sales", "earnings_beat", G),
    ("record profit", "earnings_beat", G),
    ("record earnings", "earnings_beat", G),
    ("record quarter", "earnings_beat", G),
    ("raises guidance", "earnings_beat", G),
    ("raises outlook", "earnings_beat", G),
    ("raises forecast", "earnings_beat", G),
    ("lifts guidance", "earnings_beat", G),
    ("boosts guidance", "earnings_beat", G),
    ("hikes guidance", "earnings_beat", G),
    ("turns profitable", "earnings_beat", G),
    ("swings to profit", "earnings_beat", G),
    ("returns to profit", "earnings_beat", G),
    ("narrower loss", "earnings_beat", G),
    ("profit jumps", "earnings_beat", G),
    ("profit rises", "earnings_beat", G),
    ("revenue jumps", "earnings_beat", G),
    ("revenue rises", "earnings_beat", G),
    ("strong demand", "earnings_beat", G),
    ("strong results", "earnings_beat", G),
    ("misses", "earnings_miss", B),
    ("misses estimates", "earnings_miss", B),
    ("falls short", "earnings_miss", B),
    ("below estimates", "earnings_miss", B),
    ("cuts guidance", "earnings_miss", B),
    ("lowers guidance", "earnings_miss", B),
    ("slashes guidance", "earnings_miss", B),
    ("cuts outlook", "earnings_miss", B),
    ("lowers outlook", "earnings_miss", B),
    ("cuts forecast", "earnings_miss", B),
    ("withdraws guidance", "earnings_miss", B),
    ("profit warning", "earnings_miss", B),
    ("warns", "earnings_miss", B),
    ("net loss", "earnings_miss", B),
    ("wider loss", "earnings_miss", B),
    ("widens loss", "earnings_miss", B),
    ("swings to loss", "earnings_miss", B),
    ("posts loss", "earnings_miss", B),
    ("revenue falls", "earnings_miss", B),
    ("profit falls", "earnings_miss", B),
    ("weak demand", "earnings_miss", B),
    ("weak results", "earnings_miss", B),
    ("disappointing", "earnings_miss", B),
    ("disappoints", "earnings_miss", B),
    ("slowdown", "earnings_miss", B),
    // contracts and approvals
    ("wins contract", "contract_win", G),
    ("contract win", "contract_win", G),
    ("awarded", "contract_win", G),
    ("secures", "contract_win", G),
    ("partnership", "contract_win", G),
    ("partners with", "contract_win", G),
    ("strategic alliance", "contract_win", G),
    ("selected by", "contract_win", G),
    ("contract terminated", "contract_loss", B),
    ("terminates contract", "contract_loss", B),
    ("loses contract", "contract_loss", B),
    ("fda approval", "approval", G),
    ("fda approves", "approval", G),
    ("wins approval", "approval", G),
    ("approval", "approval", G),
    ("approved", "approval", G),
    ("approves", "approval", G),
    ("clearance", "approval", G),
    ("breakthrough", "approval", G),
    ("positive results", "approval", G),
    ("met primary endpoint", "approval", G),
    ("meets primary endpoint", "approval", G),
    ("successful trial", "approval", G),
    ("patent granted", "approval", G),
    ("clinical hold", "approval_fail", B),
    ("complete response letter", "approval_fail", B),
    ("fails", "approval_fail", B),
    ("failed", "approval_fail", B),
    ("failure", "approval_fail", B),
    ("rejects", "approval_fail", B),
    ("rejected", "approval_fail", B),
    ("rejection", "approval_fail", B),
    ("halts trial", "approval_fail", B),
    ("discontinues", "approval_fail", B),
    // capital return and raising
    ("buyback", "capital_return", G),
    ("share repurchase", "capital_return", G),
    ("stock repurchase", "capital_return", G),
    ("repurchase program", "capital_return", G),
    ("dividend increase", "capital_return", G),
    ("raises dividend", "capital_return", G),
    ("hikes dividend", "capital_return", G),
    ("boosts dividend", "capital_return", G),
    ("special dividend", "capital_return", G),
    ("cuts dividend", "capital_return_cut", B),
    ("dividend cut", "capital_return_cut", B),
    ("suspends dividend", "capital_return_cut", B),
    ("stock offering", "rights_issue", B),
    ("share offering", "rights_issue", B),
    ("public offering", "rights_issue", B),
    ("secondary offering", "rights_issue", B),
    ("at-the-market offering", "rights_issue", B),
    ("convertible offering", "dilutive_bond", B),
    ("dilution", "rights_issue", B),
    ("dilutive", "rights_issue", B),
    ("reverse split", "capital_reduction", B),
    ("reverse stock split", "capital_reduction", B),
    // distress (the disclosure kernel's categories, English words)
    ("bankruptcy", "bankruptcy", B),
    ("chapter 11", "bankruptcy", B),
    ("insolvency", "bankruptcy", B),
    ("insolvent", "bankruptcy", B),
    ("default", "financial_distress", B),
    ("defaults", "financial_distress", B),
    ("going concern", "financial_distress", B),
    ("restatement", "audit_rejection", B),
    ("material weakness", "audit_rejection", B),
    ("delisting", "delisting", B),
    ("delisted", "delisting", B),
    ("delist", "delisting", B),
    ("noncompliance", "delisting", B),
    ("non-compliance", "delisting", B),
    ("trading halt", "trading_halt", B),
    ("halted", "trading_halt", B),
    ("halts trading", "trading_halt", B),
    ("short seller", "supply_overhang", B),
    ("short report", "supply_overhang", B),
    ("emerges from bankruptcy", "distress_clear", G),
    ("exits bankruptcy", "distress_clear", G),
    ("regains compliance", "distress_clear", G),
    ("resumes trading", "distress_clear", G),
    ("trading resumes", "distress_clear", G),
    // ratings
    ("upgrade", "rating_up", G),
    ("upgrades", "rating_up", G),
    ("upgraded", "rating_up", G),
    ("outperform", "rating_up", G),
    ("overweight", "rating_up", G),
    ("buy rating", "rating_up", G),
    ("raises price target", "rating_up", G),
    ("price target raised", "rating_up", G),
    ("downgrade", "rating_down", B),
    ("downgrades", "rating_down", B),
    ("downgraded", "rating_down", B),
    ("underperform", "rating_down", B),
    ("underweight", "rating_down", B),
    ("sell rating", "rating_down", B),
    ("cuts price target", "rating_down", B),
    ("lowers price target", "rating_down", B),
    ("price target cut", "rating_down", B),
    // prices
    ("surges", "price_up", G),
    ("surge", "price_up", G),
    ("soars", "price_up", G),
    ("soar", "price_up", G),
    ("jumps", "price_up", G),
    ("rallies", "price_up", G),
    ("rally", "price_up", G),
    ("climbs", "price_up", G),
    ("spikes", "price_up", G),
    ("skyrockets", "price_up", G),
    ("rebounds", "price_up", G),
    ("record high", "price_up", G),
    ("all-time high", "price_up", G),
    ("52-week high", "price_up", G),
    ("plunges", "price_down", B),
    ("plunge", "price_down", B),
    ("plummets", "price_down", B),
    ("tumbles", "price_down", B),
    ("sinks", "price_down", B),
    ("slumps", "price_down", B),
    ("slides", "price_down", B),
    ("falls", "price_down", B),
    ("drops", "price_down", B),
    ("crashes", "price_down", B),
    ("tanks", "price_down", B),
    ("sell-off", "price_down", B),
    ("selloff", "price_down", B),
    ("record low", "price_down", B),
    ("52-week low", "price_down", B),
    // legal
    ("lawsuit dismissed", "legal_clear", G),
    ("dismisses lawsuit", "legal_clear", G),
    ("wins lawsuit", "legal_clear", G),
    ("cleared of", "legal_clear", G),
    ("lawsuit", "legal", B),
    ("sued", "legal", B),
    ("class action", "legal", B),
    ("probe", "legal", B),
    ("investigation", "legal", B),
    ("subpoena", "legal", B),
    ("indicted", "legal", B),
    ("indictment", "legal", B),
    ("fraud", "legal", B),
    ("fined", "legal", B),
    ("penalty", "legal", B),
    ("antitrust", "legal", B),
    // operations
    ("recall", "operations", B),
    ("recalls", "operations", B),
    ("recalled", "operations", B),
    ("defect", "operations", B),
    ("outage", "operations", B),
    ("data breach", "operations", B),
    ("breach", "operations", B),
    ("hacked", "operations", B),
    ("cyberattack", "operations", B),
    ("explosion", "operations", B),
    ("layoffs", "operations", B),
    ("lays off", "operations", B),
    ("job cuts", "operations", B),
    ("cuts jobs", "operations", B),
    ("restructuring", "operations", B),
    ("strike", "operations", B),
    // sentiment
    ("bullish", "demand_up", G),
    ("upside", "demand_up", G),
    ("bearish", "demand_down", B),
    ("concerns", "demand_down", B),
    ("fears", "demand_down", B),
    ("worries", "demand_down", B),
    ("crisis", "demand_down", B),
    ("headwinds", "demand_down", B),
];

/// English phrases that would read wrong: hidden, counted as nothing.
pub const EN_MASKS: &[Term] = &[
    ("capital gains", "mask", M),
    ("free fall", "mask", M),
    ("approval rating", "mask", M),
];

/// English words that neutralise the 악재 hits (rule 3).
pub const EN_NEGATIVE_REVERSALS: &[&str] = &[
    "denies", "denied", "deny", "refutes", "refuted", "averts", "averted", "avoids", "avoided",
    "resolves", "resolved", "lifted", "lifts", "ends",
];
/// English words that neutralise the 호재 hits (rule 3).
pub const EN_POSITIVE_REVERSALS: &[&str] = &[
    "cancels",
    "canceled",
    "cancelled",
    "terminates",
    "scraps",
    "scrapped",
    "withdraws",
    "withdrawn",
    "suspends",
    "suspended",
    "pauses",
    "paused",
    "delays",
    "delayed",
];

/// One matched term.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// The term as the table spells it.
    pub term: &'static str,
    /// Its category (a disclosure kernel category for the kernel's terms).
    pub category: &'static str,
    /// 호재 (`true`) or 악재.
    pub good: bool,
    /// A reversal word neutralised it (rule 3).
    pub reversed: bool,
}

/// A headline's reading: its tone and the terms that decided it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// The tone (rule 4).
    pub tone: Tone,
    /// The matched terms, in headline order (masks left out).
    pub hits: Vec<Hit>,
}

impl Verdict {
    /// The terms that counted (not reversed), in headline order, each once.
    pub fn terms(&self) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = Vec::new();
        for hit in self.hits.iter().filter(|h| !h.reversed) {
            if !out.contains(&hit.term) {
                out.push(hit.term);
            }
        }
        out
    }
}

/// Counts of headlines by tone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ToneCounts {
    /// 호재 headlines.
    pub good: i64,
    /// 악재 headlines.
    pub bad: i64,
    /// 중립 headlines.
    pub neutral: i64,
}

impl ToneCounts {
    /// Every headline counted.
    pub const fn total(&self) -> i64 {
        self.good + self.bad + self.neutral
    }

    /// One more headline of `tone`.
    pub fn add(&mut self, tone: Tone) {
        match tone {
            Tone::Good => self.good += 1,
            Tone::Bad => self.bad += 1,
            Tone::Neutral => self.neutral += 1,
        }
    }

    /// The sum of two counts.
    pub const fn plus(self, other: ToneCounts) -> ToneCounts {
        ToneCounts {
            good: self.good + other.good,
            bad: self.bad + other.bad,
            neutral: self.neutral + other.neutral,
        }
    }

    /// The tone of the counted headlines (rule 4 over headlines: more 호재 than 악재 → 호재).
    pub const fn tone(&self) -> Tone {
        Tone::of_counts(self.good, self.bad)
    }
}

static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("a valid pattern"));

/// `_clean_title`: tags → a space, character references decoded, white space collapsed.
pub fn clean_title(raw: &str) -> String {
    let untagged = TAG.replace_all(raw, " ");
    let decoded = crate::business_us::unescape(&untagged);
    decoded
        .split(is_py_space)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A term of a table, with what it says.
#[derive(Clone, Copy, Debug)]
struct Entry {
    term: &'static str,
    category: &'static str,
    polarity: Polarity,
    reversible: bool,
}

/// The kernel's title table as terms: its spellings without white space (a spaced one —
/// `감사의견 거절` — has its unspaced twin in the table, which the headline's unspaced text reads).
fn kernel_terms() -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for (category, severity, keywords) in CATEGORIES {
        for &keyword in keywords {
            if keyword.chars().any(is_py_space) || out.iter().any(|e| e.term == keyword) {
                continue;
            }
            out.push(Entry {
                term: keyword,
                category,
                polarity: if severity < 0 { B } else { G },
                reversible: !NON_REVERSIBLE.contains(&category),
            });
        }
    }
    out
}

fn entries(terms: &[Term], masks: &[Term]) -> Vec<Entry> {
    terms
        .iter()
        .chain(masks)
        .map(|&(term, category, polarity)| Entry {
            term,
            category,
            polarity,
            reversible: true,
        })
        .collect()
}

/// The terms of a language, longest first (rule 2), and its two reversal lists.
struct Table {
    entries: Vec<Entry>,
    negative_reversals: Vec<&'static str>,
    positive_reversals: Vec<&'static str>,
    words: bool,
}

fn longest_first(mut entries: Vec<Entry>) -> Vec<Entry> {
    // Longest first; among equals the table's order (a stable sort).
    entries.sort_by_key(|e| std::cmp::Reverse(e.term.chars().count()));
    entries
}

static KO: LazyLock<Table> = LazyLock::new(|| {
    let mut all = kernel_terms();
    for entry in entries(KO_TERMS, KO_MASKS) {
        if !all.iter().any(|e| e.term == entry.term) {
            all.push(entry);
        }
    }
    Table {
        entries: longest_first(all),
        negative_reversals: REVERSAL_TERMS
            .iter()
            .copied()
            .chain(KO_NEGATIVE_REVERSALS.iter().copied())
            .collect(),
        positive_reversals: POSITIVE_REVERSAL_TERMS
            .iter()
            .copied()
            .chain(KO_POSITIVE_REVERSALS.iter().copied())
            .collect(),
        words: false,
    }
});

static EN: LazyLock<Table> = LazyLock::new(|| Table {
    entries: longest_first(entries(EN_TERMS, EN_MASKS)),
    negative_reversals: EN_NEGATIVE_REVERSALS.to_vec(),
    positive_reversals: EN_POSITIVE_REVERSALS.to_vec(),
    words: true,
});

fn ascii_word(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit()
}

/// The byte spans of `term` in `text` (on `[a-z0-9]` boundaries when `words`).
fn spans(text: &str, term: &str, words: bool) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find(term) {
        let at = from + found;
        let end = at + term.len();
        let fits = !words
            || ((at == 0 || !ascii_word(bytes[at - 1]))
                && (end >= bytes.len() || !ascii_word(bytes[end])));
        if fits {
            out.push((at, end));
        }
        from = at + text[at..].chars().next().map_or(1, char::len_utf8);
    }
    out
}

/// The text a headline is read in (rule 1).
fn normalized(lang: Lang, title: &str) -> String {
    let clean = clean_title(title);
    match lang {
        Lang::Ko => clean
            .chars()
            .filter(|c| !is_py_space(*c))
            .flat_map(char::to_lowercase)
            .collect(),
        Lang::En => clean.to_lowercase(),
    }
}

/// The tone of `title` in `lang` and the terms that decided it (module doc, rules 1–4).
pub fn classify(lang: Lang, title: &str) -> Verdict {
    let table: &Table = match lang {
        Lang::Ko => &KO,
        Lang::En => &EN,
    };
    let text = normalized(lang, title);
    let mut taken: Vec<(usize, usize, Entry)> = Vec::new();
    for entry in &table.entries {
        for (at, end) in spans(&text, entry.term, table.words) {
            if taken.iter().all(|(a, e, _)| end <= *a || at >= *e) {
                taken.push((at, end, *entry));
            }
        }
    }
    taken.sort_by_key(|(at, _, _)| *at);
    // The rest of the headline: every matched span blanked out.
    let mut rest = String::with_capacity(text.len());
    let mut last = 0;
    for (at, end, _) in &taken {
        rest.push_str(&text[last..*at]);
        rest.push('\u{1}');
        last = *end;
    }
    rest.push_str(&text[last..]);
    let any_in_rest = |words: &[&str]| {
        words
            .iter()
            .any(|w| !spans(&rest, w, table.words).is_empty())
    };
    let undo_bad = any_in_rest(&table.negative_reversals);
    let undo_good = any_in_rest(&table.positive_reversals);
    let hits: Vec<Hit> = taken
        .iter()
        .filter(|(_, _, e)| e.polarity != M)
        .map(|(_, _, e)| {
            let good = e.polarity == G;
            Hit {
                term: e.term,
                category: e.category,
                good,
                reversed: if good {
                    undo_good
                } else {
                    undo_bad && e.reversible
                },
            }
        })
        .collect();
    let count = |want: bool| {
        hits.iter()
            .filter(|h| h.good == want && !h.reversed)
            .count() as i64
    };
    Verdict {
        tone: Tone::of_counts(count(true), count(false)),
        hits,
    }
}

/// [`classify`]'s tone only.
pub fn tone(lang: Lang, title: &str) -> Tone {
    classify(lang, title).tone
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ko(title: &str) -> Tone {
        tone(Lang::Ko, title)
    }

    fn en(title: &str) -> Tone {
        tone(Lang::En, title)
    }

    /// A filing's tone is the kernel's severity sign: DART titles, 8-K items and a reversal.
    #[test]
    fn a_filing_reads_as_the_kernel_reads_it() {
        use stock_strategy::disclosure::classify;
        let of = |text: &str| Tone::of_severity(classify(text).severity);
        assert_eq!(of("유상증자결정"), Tone::Bad);
        assert_eq!(of("단일판매ㆍ공급계약체결"), Tone::Good);
        assert_eq!(of("거래정지 해제"), Tone::Neutral);
        assert_eq!(of("기업설명회(IR)개최"), Tone::Neutral);
        assert_eq!(of("8-K:1.03,9.01"), Tone::Bad);
        assert_eq!(of("8-K:1.01"), Tone::Neutral);
        assert_eq!(of("8-K:5.01"), Tone::Neutral);
        assert_eq!(of("8-K:2.02,9.01"), Tone::Neutral);
    }

    /// Korean headlines: the kernel's filing words and the news words, the longest first.
    #[test]
    fn korean_headlines() {
        assert_eq!(
            ko("삼성전자, 3분기 <b>영업이익</b> 사상 최대…어닝 서프라이즈"),
            Tone::Good
        );
        assert_eq!(ko("에코프로 급락…2차전지 투심 위축"), Tone::Bad);
        assert_eq!(ko("○○바이오, 1천억 규모 유상증자 결정"), Tone::Bad);
        assert_eq!(ko("○○전자, 500억 규모 단일판매ㆍ공급계약 체결"), Tone::Good);
        assert_eq!(ko("○○중공업 공급계약 체결"), Tone::Good);
        // A longer term hides the shorter one inside it.
        assert_eq!(ko("○○제약, 적자 축소 성공"), Tone::Good);
        assert_eq!(ko("○○건설 대표 불기소 처분"), Tone::Good);
        assert_eq!(ko("○○식품 감자칩 신제품 출시"), Tone::Neutral);
        // A reversal word outside the terms neutralises what it reverses.
        assert_eq!(ko("○○화학 거래정지 해제"), Tone::Neutral);
        assert_eq!(ko("○○, 자사주 매입 계획 철회"), Tone::Neutral);
        assert_eq!(ko("○○, 매각설 부인…악재 해소"), Tone::Neutral);
        // The kernel's NON_REVERSIBLE categories stay.
        assert_eq!(ko("○○테크 횡령 의혹 해소 안 돼"), Tone::Bad);
        // A contract termination is 악재 (the longer term, not 공급계약 + 해지).
        assert_eq!(ko("○○, 공급계약 해지 공시"), Tone::Bad);
        // As many of each: not decided.
        assert_eq!(ko("○○ 실적 부진에도 주가 강세"), Tone::Neutral);
        assert_eq!(ko("○○, 신제품 공개"), Tone::Neutral);
        let v = classify(Lang::Ko, "○○ 신고가…목표가 상향");
        assert_eq!(v.tone, Tone::Good);
        assert_eq!(v.terms(), vec!["신고가", "목표가상향"]);
    }

    /// English headlines: the same categories, words on boundaries.
    #[test]
    fn english_headlines() {
        assert_eq!(en("Apple beats estimates, raises guidance"), Tone::Good);
        assert_eq!(
            en("XYZ shares plunge after FDA issues complete response letter"),
            Tone::Bad
        );
        assert_eq!(en("XYZ files for Chapter 11 bankruptcy"), Tone::Bad);
        assert_eq!(en("XYZ emerges from bankruptcy"), Tone::Good);
        assert_eq!(en("XYZ announces $500 million public offering"), Tone::Bad);
        assert_eq!(en("XYZ denies fraud allegations"), Tone::Neutral);
        assert_eq!(en("XYZ suspends buyback"), Tone::Neutral);
        assert_eq!(en("XYZ to present at investor conference"), Tone::Neutral);
        // Word boundaries: "probes" is not "probe", "defaulted" not "default".
        assert_eq!(en("Microscope probes reveal new chip"), Tone::Neutral);
        // Capital gains is hidden.
        assert_eq!(en("Capital gains tax change"), Tone::Neutral);
        assert_eq!(en("Market tumbles as XYZ jumps"), Tone::Neutral);
    }

    /// The kernel's spaced spellings all have an unspaced twin (`kernel_terms` reads only those).
    #[test]
    fn the_kernel_table_is_read_whole() {
        for (_, _, keywords) in CATEGORIES {
            for keyword in keywords.iter().filter(|k| k.chars().any(is_py_space)) {
                let compact: String = keyword.chars().filter(|c| !is_py_space(*c)).collect();
                assert!(keywords.contains(&compact.as_str()), "{keyword}");
            }
        }
        assert_eq!(ko("○○ 감사의견 거절"), Tone::Bad);
    }

    #[test]
    fn counts_and_cleaning() {
        let mut counts = ToneCounts::default();
        for t in [Tone::Good, Tone::Bad, Tone::Bad, Tone::Neutral] {
            counts.add(t);
        }
        assert_eq!(counts.total(), 4);
        assert_eq!(counts.tone(), Tone::Bad);
        assert_eq!(ToneCounts::default().tone(), Tone::Neutral);
        assert_eq!(
            clean_title(" <b>삼성</b>&amp;전자\n 급등 "),
            "삼성 &전자 급등"
        );
        assert_eq!(Lang::of_market("KR"), Some(Lang::Ko));
        assert_eq!(Tone::Bad.code(), "BAD");
        // Every table term is lower-case and has no white space where it should not.
        for (term, _, _) in KO_TERMS.iter().chain(KO_MASKS) {
            assert!(!term.chars().any(is_py_space), "{term}");
            assert_eq!(term.to_lowercase(), *term, "{term}");
        }
        for (term, _, _) in EN_TERMS.iter().chain(EN_MASKS) {
            assert_eq!(term.to_lowercase(), *term, "{term}");
        }
    }
}
