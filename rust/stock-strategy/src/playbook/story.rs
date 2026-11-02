//! The story score `S` (`plan/impl/FLOW-1018.md` §1-3, T1.3; rule [`STORY_RULE`]): the
//! information that is not the price — earnings, filings, the news' tone, flows, theme membership,
//! quality — normalized per item to `f ∈ [0, 1]` and weighed per context by the playbook score's
//! own arithmetic ([`super::score`]'s one scorer: `Σ w·f / Σ w` over the known items, coverage =
//! the known weight). The chart, the relative strength and the sector heat stay the playbook
//! score's — nothing is weighed twice.
//!
//! # Items (the measured inputs: `stock-analysis` `story_inputs`, features set `scrin_story`)
//!
//! [`readings`] turns one run's columns into the items (the t1.md table "T1.3 스토리 항목 ×
//! scrin_story 열 대응"); every anchor is FLOW §1-3's, the ones it does not state [U]:
//!
//! | item | raw → `f` | a known 0 |
//! |---|---|---|
//! | [`EARN_GROWTH`] | operating-profit YoY 0 → +50 % linear; a loss turned profit = 1 (`TURNAROUND`); revenue YoY under 0 caps `f` at 0.5 (`REVENUE_DOWN`) | — |
//! | [`EARN_SURPRISE`] | EPS surprise 0 → +20 % | — |
//! | [`CATALYST_FILING`] | the strongest positive filing's severity × (5 − its age in sessions) / 5, 0 → 30 [U] | no positive filing in a covering feed |
//! | [`NEWS_TONE`] | the last 3 days' good headlines less the bad ones ([`news_tone_net`]), −2 → +2 [U]: more good than bad is f over 0.5, more bad under it, as many of each — or none — 0.5 (G2 strategy audit M9: no 60-day base; the sign is the producer's verdict on the same counts, `stock-analysis` `news_tone::Tone::of_counts` — `news_activity`'s `tone`); a count's surge alone decides nothing (정민님 10-18 ②) | no headline in 3 days (0.5) |
//! | [`THEME_LEAD`] | the share of themes above its best theme, 0.5 → 0.1 (top 10 % = 1, bottom half = 0) | held by no theme (`NOT_IN_THEME`) |
//! | [`SMART_MONEY_UD`] · [`SMART_MONEY_NET`] (one group, halves [U]) | up/down volume over 50 bars 1.0 → 1.5 · KR foreign + institution net buying over 20 sessions ÷ ADV (US the 13F holding change) 0 → +20 % | — |
//! | [`QUALITY`] | cash quality: 0.6 + 0.4 × the earnings-yield percentile; none = 0 | no cash quality |
//! | [`INSIDER_TREASURY`] | a treasury-share purchase in 60 days or insiders' net buying = 1 | every known part not |
//! | [`ADVERSE_CLEAR`] | no filing at or under the warn severity in 90 days = 1 | a warn filing |
//!
//! An item a run does not know is unknown — out of both sums, never 0 — with the producer's cause.
//!
//! # Contexts (FLOW §1-3 table, rows sum to 1, [U] until the Shadow forward n ≥ 100)
//!
//! The candidate's playbook family: breakout and momentum (PB-BRK, PB-BRK-PB, PB-RET, PB-MOM),
//! trend pullback (PB-PULL), reversal and value (PB-REV), event (PB-EVT). Each has its items'
//! weights and its story weight `w` in `C = w·S + (1 − w)·P` ([`StoryContext::w_story_ppm`]).
//! The story is in force only with coverage ≥ 0.5 ([`STORY_IN_FORCE_PPM`]) — else `C = P`.
//!
//! # The stock grade's own table ([`StoryContext::Grade`], [`grade_story`])
//!
//! G2 strategy audit M5 (lead 10-18): the stock grade (`super::profile`, S · A · B · C) is cut
//! from its own table, the same for every setup — never the candidate's context (a pullback
//! context weighs no filing and no news: its grade would read a different stock). The table is
//! versioned by `super::profile::STOCK_GRADE_RULE`, not [`STORY_RULE`] (that rule is a token of
//! the V1 packages' fingerprints, and the grade weighs no candidate). Since
//! `stock-grade.2026-10-29.2` (lead 2026-10-29) it has no up/down-volume item: earnings growth
//! 2/9, the surprise · the filings · the theme's lead · the news' tone 1/6 each, the large
//! holders' net buying 1/9 — 10-18's 0.20 · 0.15 · 0.15 · 0.15 · 0.15 · 0.10 with the up/down
//! volume's 0.10 left out, the rest in the same ratios [U] (`super::profile::STOCK_GRADE_RULE`
//! states the measurement). The V2 / V3 stock stories keep their up/down volume.
//!
//! Since `stock-grade.2026-11-03.1` (정민님 2026-11-03 "뉴스 비중 미장 줄이고") each market has its
//! table ([`StoryContext::grade`]): KR keeps the one above ([`StoryContext::Grade`]); the US
//! ([`StoryContext::GradeUs`]) halves the news' tone — 2/9 · 1/6 · 1/6 · 1/6 · 1/9 · 1/12, i.e.
//! 8 : 6 : 6 : 6 : 4 : 3 over 33: 242,424 · 181,818 · 181,818 · 181,818 · 121,212 · 90,910 ppm.
//! A US grade knows four items at most (the theme and the 13F are `SOURCE_NOT_ACTIVE`), so the
//! news' share of the known weight falls from 3/13 (23.1 %) to 3/23 (13.0 %) [U].
//!
//! # The stock's own story under the V2 tables ([`StoryContext::Stock`], [`stock_story`])
//!
//! FIX-1025 C6(a) (정민님 2026-10-25 "등급은 그 셋업이 중요하게 보는 지표 + 종목 자체 등급"): a package
//! scored on `super::score::ScoreTables::V2` reads `S` from the stock's own items — the same for
//! every setup, the story axes the owner named and nothing else: earnings growth and quality,
//! the surprise, the smart money (the up/down volume and the large holders' net buying), the
//! catalyst and the adverse filings — four at equal weight [U], each one's weight split equally
//! over its items. Its `w` is the playbook table's column (`super::score::TableV2::w_story_ppm`),
//! carried on the card ([`StoryCard::w_ppm`]). Rule [`STORY_RULE_V2`]; the V1 contexts are frozen
//! at [`STORY_RULE`].
//!
//! # The stock's own story under the V3 tables ([`stock_story_v3`], 2026-10-26)
//!
//! Rule [`STORY_RULE_V3`], per market ([`StoryContext::StockKrV3`], [`StoryContext::StockUsV3`]):
//! V2's items less what the measurement or the source rules out (`super::score` module doc, "The
//! V3 set") — the large holders' net buying in neither market (KR: SM20 −0.013 t −3.4 against
//! same-day random names; the US 13F change was never read, SOURCE_NOT_ACTIVE), the EPS surprise
//! not in KR (no FY estimate history before the FY2026 results). The groups keep equal weights
//! over what is left [U]: KR earnings growth and quality 1/3 · the up/down volume 1/3 · the
//! catalyst and the adverse filings 1/3; US earnings growth and quality · the surprise · the
//! up/down volume · the catalyst and the adverse filings 1/4 each. An unknown item counts at
//! 0.5 (`super::score::UnknownRule::Neutral`), and the story is in force whenever it has a score.
//!
//! # The stock's own story under the V4 tables ([`stock_story_v4`], 2026-10-29)
//!
//! Rule [`STORY_RULE_V4`], per market ([`StoryContext::StockKrV4`], [`StoryContext::StockUsV4`]):
//! V3's items less the up/down volume (lead 2026-10-29, the grade diagnosis: its IC over the next
//! five sessions KR −0.118 / −0.057, US −0.035 / −0.024, fit / holdout), the groups at equal
//! weight over what is left [U]: KR earnings growth and quality 1/2 · the catalyst and the
//! adverse filings 1/2; US earnings growth and quality 1/3 · the surprise 1/3 · the catalyst and
//! the adverse filings 1/3 — each group split equally over its items; an unknown item at 0.5 as
//! under V3 (the US catalyst reads no 8-K 1.01 since `story-inputs.2026-10-29.1`). Measured on
//! `S` alone, the top tercile less the bottom over five sessions (the researcher's pre-specified
//! G2, `scratchpad gradecheck\us\g23_out.txt`): US fit −0.31 → +0.00 %p (t 0.03), holdout
//! +0.22 → +1.22 %p (t 3.93); KR fit −0.47 → +1.22 %p (t 4.14), holdout +0.50 → +0.81 %p
//! (t 1.91). Not a clean holdout: the item ICs had been looked at before the variant was
//! chosen; the live records re-check it weekly.
//!
//! # The company grade — 꿀종목 ([`honey_card`], 2026-10-26)
//!
//! 정민님 2026-10-26: "후보 중에 A·B 에 못 들었지만 탄탄하고 이익 계속 늘고 현금흐름 좋고 주가 저평가돼
//! 있거나 뉴스 좋고 공시 좋은 애들 … 좋은 셋업 생길 때까지 계속 관찰 — 굳이 일 두 번 하지 말고",
//! "꿀종목이랑 회사순위 같은 개념". One judgement of the company alone, on the story's own rows (the
//! same [`row`] definitions the stock story `S` reads — not a second scoring), for every name the
//! story run reads: rule [`HONEY_RULE`], per market ([`StoryContext::HoneyKr`],
//! [`StoryContext::HoneyUs`]) — the company items only, no price or flow item (the up/down volume,
//! the net buying and the theme are the tape's, not the company's). Equal groups [U]: the earnings
//! (KR: the growth; US: the growth and the surprise, split) 1/3 · the cash quality with the
//! earnings-yield percentile (현금흐름 · 저평가, [`QUALITY`]) 1/3 · the filings (the catalyst, the
//! treasury buying, no adverse filing — 공시) 1/3, split. An unknown item counts at 0.5 as under
//! the V3 tables; a card with no known item has no score. The grade is the stock grade's ladder
//! (`super::profile::StockGrade::of_score_ppm`); a 꿀종목 is a company graded S. No news item:
//! the story run carries no tone for the whole market.
//!
//! ## The evidence gate ([`HONEY_RULE`] `honey.2026-10-27.2`)
//!
//! 정민님 2026-10-26 17:58 (agreed before the first run, the 10-27 KR distribution measured
//! first): a company is graded only when both its earnings growth ([`EARN_GROWTH`]) and its cash
//! quality ([`QUALITY`]) are known ([`HONEY_EVIDENCE`]) — either unknown is 근거 부족, no grade
//! ([`honey_evidence_short`]); the score is still computed (unknown at 0.5) and kept. Measured on
//! the 10-27 KR run (`honey.2026-10-26.1`, 2,763 scored): S 106 → 106 · A 557 → 474 · B 1,058 →
//! 822 · C 1,042 → 357, 1,004 short. A 꿀종목 (S) needed both already. The grade stays display
//! only — never a candidate's context, never combined.

use stock_domain::market::MarketId;

use super::Playbook;
use super::score::{
    Indicator, IndicatorReading, Norm, UnknownRule, Weighed, ppm_fraction, row, weigh, weigh_with,
};
use crate::policy_params::PPM;

/// Rule version of this module (bump on any change of an item, anchor, weight or context) — the
/// grade's own table excepted: [`StoryContext::Grade`] is versioned by
/// `super::profile::STOCK_GRADE_RULE` (module doc).
pub const STORY_RULE: &str = "story.2026-10-18.3";

/// Rule version of the stock's own story ([`StoryContext::Stock`], the V2 table set's `S`).
pub const STORY_RULE_V2: &str = "story.2026-10-25.4";

/// Rule version of the stock's own story per market under the V3 tables (module doc, "The
/// stock's own story under the V3 tables").
pub const STORY_RULE_V3: &str = "story.2026-10-26.5";

/// Rule version of the stock's own story per market under the V4 tables (module doc, "The
/// stock's own story under the V4 tables").
pub const STORY_RULE_V4: &str = "story.2026-10-29.6";

/// Rule version of the company grade (module doc, "The company grade — 꿀종목" and "The evidence
/// gate").
pub const HONEY_RULE: &str = "honey.2026-10-27.2";

/// The company grade's first rule, before the evidence gate — a run written under it stays read as
/// written (its grade without the gate).
pub const HONEY_RULE_V1: &str = "honey.2026-10-26.1";

/// The items a company grade needs known (module doc, "The evidence gate"): the earnings growth and
/// the cash quality.
pub const HONEY_EVIDENCE: [&str; 2] = [EARN_GROWTH, QUALITY];

/// The first item of [`HONEY_EVIDENCE`] `card` does not know — `Some` = 근거 부족, the card is not
/// graded (module doc, "The evidence gate").
pub fn honey_evidence_short(card: &StoryCard) -> Option<&'static str> {
    HONEY_EVIDENCE.into_iter().find(|item| !card.known(item))
}

/// The story is in force from this coverage (FLOW §1-3: under half, `C = P`, recorded
/// `STORY_COVERAGE_LOW`).
pub const STORY_IN_FORCE_PPM: u32 = 500_000;

/// Item: earnings growth.
pub const EARN_GROWTH: &str = "earn_growth";
/// Item: earnings surprise.
pub const EARN_SURPRISE: &str = "earn_surprise";
/// Item: positive filings of the last five sessions.
pub const CATALYST_FILING: &str = "catalyst_filing";
/// Item: the news' tone — good against bad headlines of the last three days (FLOW-1018 §1-3;
/// 정민님 10-18 ②: "건수 급증 단독 판단 없음 — 호재가 많으면 호재, 악재가 많으면 악재"; G2 strategy
/// audit M9: no 60-day base).
pub const NEWS_TONE: &str = "news_tone";

/// The producer's tone rule the item is weighed for (`stock-analysis` `news_tone::RULE_CODE`,
/// `news-tone.2026-10-19.1`): another rule's counts are not read (`NEWS_TONE_RULE_OTHER`).
pub const NEWS_TONE_RULE_CODE: i64 = 2_026_101_901;

/// The net good headlines ([`news_tone_net`]) at which the tone is all good (f 1) — and its
/// negative all bad (f 0) [U]: two more good than bad headlines in three days.
const NEWS_TONE_FULL: f64 = 2.0;
/// Item: membership of a leading theme.
pub const THEME_LEAD: &str = "theme_lead";
/// Item (smart money, half): the up/down volume ratio.
pub const SMART_MONEY_UD: &str = "smart_money_ud_ratio";
/// Item (smart money, half): the net buying of the large holders.
pub const SMART_MONEY_NET: &str = "smart_money_net_buy";
/// Item: cash quality and the earnings yield.
pub const QUALITY: &str = "quality";
/// Item: treasury-share purchases and insiders' buying.
pub const INSIDER_TREASURY: &str = "insider_treasury";
/// Item: no warn filing in 90 days (`no_news_window`'s place in the story, [`super::score::MOVED_ROWS`]).
pub const ADVERSE_CLEAR: &str = "adverse_clear";

/// The smart-money group.
const SMART_MONEY: &str = "smart_money_flow";

/// The sessions a catalyst decays over (the producer's `CATALYST_SESSIONS`).
const CATALYST_DECAY_SESSIONS: f64 = 5.0;

/// The earnings-growth norm (every context's): operating-profit YoY 0 → +50 %.
const EARN_GROWTH_NORM: Norm = Norm::Linear {
    zero_at: 0.0,
    one_at: 50.0,
};

/// The cap of earnings growth's `f` when revenue fell (FLOW §1-3: "0.5 상한").
const REVENUE_DOWN_CAP_PPM: u32 = 500_000;

const fn earn_growth(w: u32) -> Indicator {
    row(EARN_GROWTH, EARN_GROWTH, w, 0.0, 50.0)
}
const fn earn_surprise(w: u32) -> Indicator {
    row(EARN_SURPRISE, EARN_SURPRISE, w, 0.0, 20.0)
}
const fn catalyst(w: u32) -> Indicator {
    row(CATALYST_FILING, CATALYST_FILING, w, 0.0, 30.0)
}
const fn news(w: u32) -> Indicator {
    row(NEWS_TONE, NEWS_TONE, w, -NEWS_TONE_FULL, NEWS_TONE_FULL)
}

/// The news tone's raw value (G2 strategy audit M9, lead 10-18): the good headlines of the last
/// three days less the bad ones, `g₃ − b₃` — its sign is the producer's verdict on the same counts
/// (`stock-analysis` `news_tone::Tone::of_counts`, `news_activity`'s `tone`: GOOD over 0, BAD
/// under, NEUTRAL at 0); neutral headlines move neither side; no headline is 0 (f 0.5).
pub fn news_tone_net(good_3d: f64, bad_3d: f64) -> f64 {
    good_3d - bad_3d
}
const fn theme(w: u32) -> Indicator {
    row(THEME_LEAD, THEME_LEAD, w, 0.5, 0.1)
}
const fn ud(w: u32) -> Indicator {
    row(SMART_MONEY, SMART_MONEY_UD, w, 1.0, 1.5)
}
const fn net(w: u32) -> Indicator {
    row(SMART_MONEY, SMART_MONEY_NET, w, 0.0, 20.0)
}
const fn quality(w: u32) -> Indicator {
    row(QUALITY, QUALITY, w, 0.0, 1.0)
}
const fn insider(w: u32) -> Indicator {
    row(INSIDER_TREASURY, INSIDER_TREASURY, w, 0.0, 1.0)
}
const fn adverse(w: u32) -> Indicator {
    row(ADVERSE_CLEAR, ADVERSE_CLEAR, w, 0.0, 1.0)
}

/// Breakout and momentum: the breakout's fuel — accelerating earnings (CAN SLIM C·A), a leading
/// theme, large holders accumulating; a catalyst and good news bring the volume.
const BREAKOUT: [Indicator; 7] = [
    earn_growth(200_000),
    earn_surprise(100_000),
    catalyst(150_000),
    news(150_000),
    theme(200_000),
    ud(100_000),
    net(100_000),
];

/// Trend pullback: what makes a pullback healthy — earnings beneath it, large holders buying into
/// the dip, no adverse filing. The chart owns a pullback: the lowest story weight.
const PULLBACK: [Indicator; 7] = [
    earn_growth(250_000),
    earn_surprise(100_000),
    theme(150_000),
    ud(125_000),
    net(125_000),
    quality(100_000),
    adverse(150_000),
];

/// Reversal and value: a bottom is bought on the company's quality and the insiders' and the
/// company's own conviction (§3-2a: the financials paid as a filter).
const REVERSAL: [Indicator; 6] = [
    earn_growth(150_000),
    ud(100_000),
    net(100_000),
    quality(300_000),
    insider(200_000),
    adverse(150_000),
];

/// Event: the story is the entry's reason.
const EVENT: [Indicator; 6] = [
    earn_surprise(150_000),
    catalyst(350_000),
    news(200_000),
    theme(150_000),
    ud(75_000),
    net(75_000),
];

/// The stock's own story under the V2 tables (module doc, "The stock's own story"): earnings
/// growth and quality 0.25 · the surprise 0.25 · the smart money 0.25 · the catalyst and the
/// adverse filings 0.25 [U].
const STOCK: [Indicator; 7] = [
    earn_growth(125_000),
    quality(125_000),
    earn_surprise(250_000),
    ud(125_000),
    net(125_000),
    catalyst(125_000),
    adverse(125_000),
];

/// KR's own story under the V3 tables (module doc, "The stock's own story under the V3 tables"):
/// earnings growth and quality 1/3 · the up/down volume 1/3 · the catalyst and the adverse
/// filings 1/3 [U].
const STOCK_KR_V3: [Indicator; 5] = [
    earn_growth(166_667),
    quality(166_667),
    ud(333_333),
    catalyst(166_667),
    adverse(166_666),
];

/// The US's own story under the V3 tables: earnings growth and quality 1/4 · the surprise 1/4 ·
/// the up/down volume 1/4 · the catalyst and the adverse filings 1/4 [U].
const STOCK_US_V3: [Indicator; 6] = [
    earn_growth(125_000),
    quality(125_000),
    earn_surprise(250_000),
    ud(250_000),
    catalyst(125_000),
    adverse(125_000),
];

/// KR's own story under the V4 tables (module doc, "The stock's own story under the V4 tables"):
/// earnings growth and quality 1/2 · the catalyst and the adverse filings 1/2 [U].
const STOCK_KR_V4: [Indicator; 4] = [
    earn_growth(250_000),
    quality(250_000),
    catalyst(250_000),
    adverse(250_000),
];

/// The US's own story under the V4 tables: earnings growth and quality 1/3 · the surprise 1/3 ·
/// the catalyst and the adverse filings 1/3 [U].
const STOCK_US_V4: [Indicator; 5] = [
    earn_growth(166_667),
    quality(166_667),
    earn_surprise(333_333),
    catalyst(166_667),
    adverse(166_666),
];

/// KR's company grade (module doc, "The company grade — 꿀종목"): the earnings growth 1/3 · the
/// cash quality and the earnings yield 1/3 · the catalyst, the treasury buying and no adverse
/// filing 1/9 each [U].
const HONEY_KR: [Indicator; 5] = [
    earn_growth(333_333),
    quality(333_334),
    catalyst(111_111),
    insider(111_111),
    adverse(111_111),
];

/// The US company grade: the earnings growth and the surprise 1/6 each · the cash quality and
/// the earnings yield 1/3 · the catalyst, the insiders and the treasury and no adverse filing
/// 1/9 each [U].
const HONEY_US: [Indicator; 6] = [
    earn_growth(166_667),
    earn_surprise(166_666),
    quality(333_334),
    catalyst(111_111),
    insider(111_111),
    adverse(111_111),
];

/// The stock grade's own table (module doc, G2 strategy audit M5): the same for every setup; no
/// up/down volume since `stock-grade.2026-10-29.2` (`super::profile::STOCK_GRADE_RULE`) — 10-18's
/// weights with it left out, rescaled to 10⁶ in the same ratios (2/9 · 1/6 · 1/6 · 1/6 · 1/9 ·
/// 1/6; the ppm remainder on the news).
const GRADE: [Indicator; 6] = [
    earn_growth(222_222),
    earn_surprise(166_667),
    catalyst(166_667),
    theme(166_667),
    net(111_111),
    news(166_666),
];

/// The US stock grade's table since `stock-grade.2026-11-03.1` (정민님 2026-11-03 "뉴스 비중 미장
/// 줄이고"): [`GRADE`] with the news' weight halved, the rest unchanged — 2/9 · 1/6 · 1/6 · 1/6 ·
/// 1/9 · 1/12 = 8 : 6 : 6 : 6 : 4 : 3 over 33, rescaled to 10⁶ (the ppm remainder on the news).
const GRADE_US: [Indicator; 6] = [
    earn_growth(242_424),
    earn_surprise(181_818),
    catalyst(181_818),
    theme(181_818),
    net(121_212),
    news(90_910),
];

/// A candidate's story context: its playbook's family — or the stock grade's own table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StoryContext {
    /// PB-BRK, PB-BRK-PB, PB-RET, PB-MOM.
    Breakout,
    /// PB-PULL.
    Pullback,
    /// PB-REV.
    Reversal,
    /// PB-EVT.
    Event,
    /// The stock grade's own table ([`grade_story`]; G2 strategy audit M5) — KR's, and the US's
    /// before `stock-grade.2026-11-03.1`; never a candidate's context ([`StoryContext::of`] does
    /// not answer it), never combined.
    Grade,
    /// The US stock grade's table since `stock-grade.2026-11-03.1` ([`grade_story`]): the news'
    /// weight halved. Never a candidate's context, never combined.
    GradeUs,
    /// The stock's own story under the V2 tables ([`stock_story`], FIX-1025 C6(a)) — every
    /// setup's `S`, combined at the playbook table's `w`.
    Stock,
    /// KR's own story under the V3 tables ([`stock_story_v3`]).
    StockKrV3,
    /// The US's own story under the V3 tables ([`stock_story_v3`]).
    StockUsV3,
    /// KR's own story under the V4 tables ([`stock_story_v4`]).
    StockKrV4,
    /// The US's own story under the V4 tables ([`stock_story_v4`]).
    StockUsV4,
    /// KR's company grade ([`honey_card`]) — never a candidate's context, never combined.
    HoneyKr,
    /// The US company grade ([`honey_card`]).
    HoneyUs,
}

impl StoryContext {
    /// Every candidate context ([`StoryContext::Grade`] is the grade's, not a candidate's).
    pub const ALL: [StoryContext; 4] = [
        StoryContext::Breakout,
        StoryContext::Pullback,
        StoryContext::Reversal,
        StoryContext::Event,
    ];

    /// The stock grade's table of `market` (`super::profile::STOCK_GRADE_RULE`): KR
    /// [`StoryContext::Grade`], the US [`StoryContext::GradeUs`].
    pub const fn grade(market: MarketId) -> StoryContext {
        match market {
            MarketId::Kr => StoryContext::Grade,
            MarketId::Us => StoryContext::GradeUs,
        }
    }

    /// The context of `playbook`.
    pub const fn of(playbook: Playbook) -> StoryContext {
        match playbook {
            Playbook::Brk | Playbook::BrkPb | Playbook::Ret | Playbook::Mom => {
                StoryContext::Breakout
            }
            Playbook::Pull => StoryContext::Pullback,
            Playbook::Rev => StoryContext::Reversal,
            Playbook::Evt => StoryContext::Event,
        }
    }

    /// Stable code, the decision rows' spelling (`story_context_<code lower-cased>`).
    pub const fn code(self) -> &'static str {
        match self {
            StoryContext::Breakout => "BREAKOUT",
            StoryContext::Pullback => "PULLBACK",
            StoryContext::Reversal => "REVERSAL",
            StoryContext::Event => "EVENT",
            StoryContext::Grade => "GRADE",
            StoryContext::GradeUs => "GRADE_US",
            StoryContext::Stock => "STOCK",
            StoryContext::StockKrV3 => "STOCK_KR_V3",
            StoryContext::StockUsV3 => "STOCK_US_V3",
            StoryContext::StockKrV4 => "STOCK_KR_V4",
            StoryContext::StockUsV4 => "STOCK_US_V4",
            StoryContext::HoneyKr => "HONEY_KR",
            StoryContext::HoneyUs => "HONEY_US",
        }
    }

    /// The story's weight `w` in `C = w·S + (1 − w)·P`, ppm [U] (V1).
    pub const fn w_story_ppm(self) -> u32 {
        match self {
            StoryContext::Breakout => 350_000,
            StoryContext::Pullback => 300_000,
            StoryContext::Reversal => 450_000,
            StoryContext::Event => 500_000,
            // The grade's table weighs no candidate; the stock's own story is weighed at its
            // playbook table's `w` (`StoryCard::w_ppm`), not the context's.
            StoryContext::Grade
            | StoryContext::GradeUs
            | StoryContext::Stock
            | StoryContext::StockKrV3
            | StoryContext::StockUsV3
            | StoryContext::StockKrV4
            | StoryContext::StockUsV4
            | StoryContext::HoneyKr
            | StoryContext::HoneyUs => 0,
        }
    }

    /// The context's items, summing to 10⁶.
    pub fn table(self) -> &'static [Indicator] {
        match self {
            StoryContext::Breakout => &BREAKOUT,
            StoryContext::Pullback => &PULLBACK,
            StoryContext::Reversal => &REVERSAL,
            StoryContext::Event => &EVENT,
            StoryContext::Grade => &GRADE,
            StoryContext::GradeUs => &GRADE_US,
            StoryContext::Stock => &STOCK,
            StoryContext::StockKrV3 => &STOCK_KR_V3,
            StoryContext::StockUsV3 => &STOCK_US_V3,
            StoryContext::StockKrV4 => &STOCK_KR_V4,
            StoryContext::StockUsV4 => &STOCK_US_V4,
            StoryContext::HoneyKr => &HONEY_KR,
            StoryContext::HoneyUs => &HONEY_US,
        }
    }
}

/// A candidate's story score, with every item behind it (the decision row records all of it).
#[derive(Clone, Debug, PartialEq)]
pub struct StoryCard {
    /// [`STORY_RULE`] (or [`STORY_RULE_V2`] for the stock's own story) that produced it.
    pub rule: &'static str,
    /// The context it was weighed in.
    pub context: StoryContext,
    /// Its weight `w` in `C` when combined, ppm: the context's ([`StoryContext::w_story_ppm`]),
    /// or the V2 playbook table's for the stock's own story.
    pub w_ppm: u32,
    /// One reading per item of the context, in table order.
    pub per_item: Vec<IndicatorReading>,
    /// `⌊Σ w·f / Σ w⌋` over the known items, ppm; `None` when none is known.
    pub score_ppm: Option<u32>,
    /// `score_ppm / 10⁶`, the readable view.
    pub score: Option<f64>,
    /// Known weight ÷ all weight, ppm.
    pub coverage_ppm: u32,
}

impl StoryCard {
    /// The story is in force: it has a score and its coverage is at least
    /// [`STORY_IN_FORCE_PPM`] — else `C = P` (`STORY_COVERAGE_LOW`). A [`STORY_RULE_V3`] card
    /// is in force whenever it has a score: its unknown items count at 0.5 already (module doc,
    /// "The stock's own story under the V3 tables") — a [`HONEY_RULE`] card the same.
    pub fn in_force(&self) -> bool {
        self.score_ppm.is_some()
            && (self.rule == STORY_RULE_V3
                || self.rule == STORY_RULE_V4
                || self.rule == HONEY_RULE
                || self.rule == HONEY_RULE_V1
                || self.coverage_ppm >= STORY_IN_FORCE_PPM)
    }

    /// Whether `item` is known on this card.
    pub fn known(&self, item: &str) -> bool {
        self.per_item
            .iter()
            .any(|reading| reading.id == item && reading.f_ppm.is_some())
    }

    /// `C = ⌊(w·S + (10⁶ − w)·P) / 10⁶⌋`, ppm, `w` the card's story weight ([`StoryCard::w_ppm`])
    /// — never over 10⁶ (both scores are).
    pub fn combine(&self, story_ppm: u32, playbook_ppm: u32) -> u32 {
        let w = u64::from(self.w_ppm.min(PPM));
        let sum = w * u64::from(story_ppm.min(PPM))
            + (u64::from(PPM) - w) * u64::from(playbook_ppm.min(PPM));
        u32::try_from(sum / u64::from(PPM)).unwrap_or(PPM)
    }
}

/// The story card of `context` on `inputs` and `states` (`(id, raw)` — `None` = the producer does
/// not know — and `(id, code, f_ppm)` for an item known as a state).
pub fn story(
    context: StoryContext,
    inputs: &[(&str, Option<f64>)],
    states: &[(&str, &'static str, u32)],
) -> StoryCard {
    let Weighed {
        per_indicator,
        score_ppm,
        coverage_ppm,
    } = weigh(context.table(), inputs, states, &[]);
    StoryCard {
        rule: STORY_RULE,
        context,
        w_ppm: context.w_story_ppm(),
        per_item: per_indicator,
        score_ppm,
        score: score_ppm.map(ppm_fraction),
        coverage_ppm,
    }
}

/// The stock grade's story card in `market` (module doc, G2 strategy audit M5): [`story`] on the
/// market's grade table ([`StoryContext::grade`]) — the same readings, whatever the candidate's
/// setup. Every grade reader (the runner, the grade fill) calls this one function.
pub fn grade_story(
    market: MarketId,
    inputs: &[(&str, Option<f64>)],
    states: &[(&str, &'static str, u32)],
) -> StoryCard {
    story(StoryContext::grade(market), inputs, states)
}

/// The stock's own story card under the V2 tables (module doc, "The stock's own story"):
/// [`StoryContext::Stock`]'s items on `inputs` and `states`, weighed in `C` at `w_ppm` (the
/// playbook table's column), rule [`STORY_RULE_V2`].
pub fn stock_story(
    w_ppm: u32,
    inputs: &[(&str, Option<f64>)],
    states: &[(&str, &'static str, u32)],
) -> StoryCard {
    StoryCard {
        rule: STORY_RULE_V2,
        w_ppm,
        ..story(StoryContext::Stock, inputs, states)
    }
}

/// The stock's own story card under the V3 tables (module doc, "The stock's own story under the
/// V3 tables"): `market`'s items ([`StoryContext::StockKrV3`] / [`StoryContext::StockUsV3`]) on
/// `inputs` and `states`, every unknown item at 0.5, weighed in `C` at `w_ppm` (the playbook
/// table's column), rule [`STORY_RULE_V3`].
pub fn stock_story_v3(
    market: MarketId,
    w_ppm: u32,
    inputs: &[(&str, Option<f64>)],
    states: &[(&str, &'static str, u32)],
) -> StoryCard {
    let context = match market {
        MarketId::Kr => StoryContext::StockKrV3,
        MarketId::Us => StoryContext::StockUsV3,
    };
    neutral_story((STORY_RULE_V3, context), w_ppm, inputs, states)
}

/// The stock's own story card under the V4 tables (module doc, "The stock's own story under the
/// V4 tables"): `market`'s items ([`StoryContext::StockKrV4`] / [`StoryContext::StockUsV4`]) on
/// `inputs` and `states`, every unknown item at 0.5, weighed in `C` at `w_ppm` (the playbook
/// table's column), rule [`STORY_RULE_V4`].
pub fn stock_story_v4(
    market: MarketId,
    w_ppm: u32,
    inputs: &[(&str, Option<f64>)],
    states: &[(&str, &'static str, u32)],
) -> StoryCard {
    let context = match market {
        MarketId::Kr => StoryContext::StockKrV4,
        MarketId::Us => StoryContext::StockUsV4,
    };
    neutral_story((STORY_RULE_V4, context), w_ppm, inputs, states)
}

/// `context`'s card under `rule`, every unknown item at 0.5 (the V3 and V4 stock stories).
fn neutral_story(
    (rule, context): (&'static str, StoryContext),
    w_ppm: u32,
    inputs: &[(&str, Option<f64>)],
    states: &[(&str, &'static str, u32)],
) -> StoryCard {
    let Weighed {
        per_indicator,
        score_ppm,
        coverage_ppm,
    } = weigh_with(context.table(), inputs, states, &[], UnknownRule::Neutral);
    StoryCard {
        rule,
        context,
        w_ppm,
        per_item: per_indicator,
        score_ppm,
        score: score_ppm.map(ppm_fraction),
        coverage_ppm,
    }
}

/// The company grade's card (module doc, "The company grade — 꿀종목"): `market`'s company items
/// ([`StoryContext::HoneyKr`] / [`StoryContext::HoneyUs`]) on one story run's `inputs` and
/// `states` ([`readings`]), every unknown item at 0.5, rule [`HONEY_RULE`], weighing nothing
/// (`w` 0). Its score cut on `super::profile::StockGrade::of_score_ppm` is the company grade; S is
/// a 꿀종목.
pub fn honey_card(
    market: MarketId,
    inputs: &[(&str, Option<f64>)],
    states: &[(&str, &'static str, u32)],
) -> StoryCard {
    let context = match market {
        MarketId::Kr => StoryContext::HoneyKr,
        MarketId::Us => StoryContext::HoneyUs,
    };
    let Weighed {
        per_indicator,
        score_ppm,
        coverage_ppm,
    } = weigh_with(context.table(), inputs, states, &[], UnknownRule::Neutral);
    StoryCard {
        rule: HONEY_RULE,
        context,
        w_ppm: 0,
        per_item: per_indicator,
        score_ppm,
        score: score_ppm.map(ppm_fraction),
        coverage_ppm,
    }
}

/// One run's story items ([`readings`]): `(id, raw)` inputs, `(id, code, f_ppm)` states, and each
/// unknown item's cause (the producer's `<component>_cause` name, or the reader's).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoryReadings {
    /// Items with a raw value, or `None` when unknown.
    pub inputs: Vec<(&'static str, Option<f64>)>,
    /// Items known as a state.
    pub states: Vec<(&'static str, &'static str, u32)>,
    /// `(item, cause)` of every unknown item.
    pub causes: Vec<(&'static str, String)>,
    /// The session the run these items were read from judged (its as-of) — `None` when no run
    /// was read (2026-10-28: a grade made before the session's run is readable states the older
    /// run it was cut from).
    pub session: Option<chrono::NaiveDate>,
}

impl StoryReadings {
    /// Every item unknown for `cause` (a run that cannot be read, or a stale one).
    pub fn unknown(cause: &str) -> StoryReadings {
        let mut readings = StoryReadings::default();
        for item in ITEMS {
            readings.inputs.push((item, None));
            readings.causes.push((item, cause.to_owned()));
        }
        readings
    }

    fn value(&mut self, item: &'static str, raw: Result<f64, String>) {
        match raw {
            Ok(raw) => self.inputs.push((item, Some(raw))),
            Err(cause) => {
                self.inputs.push((item, None));
                self.causes.push((item, cause));
            }
        }
    }
}

/// Every item id, each once.
pub const ITEMS: [&str; 10] = [
    EARN_GROWTH,
    EARN_SURPRISE,
    CATALYST_FILING,
    NEWS_TONE,
    THEME_LEAD,
    SMART_MONEY_UD,
    SMART_MONEY_NET,
    QUALITY,
    INSIDER_TREASURY,
    ADVERSE_CLEAR,
];

/// One run's items in `market` from its columns — `column(field)`: the run's value of
/// `scrin_story__<field>`, or why it has none (the module doc's table; t1.md's).
pub fn readings(market: MarketId, column: impl Fn(&str) -> Result<f64, String>) -> StoryReadings {
    let mut out = StoryReadings::default();

    // Earnings growth: a turnaround is f = 1; a fall in revenue caps f at 0.5.
    match (column("eg_turnaround"), column("eg_oi_yoy_pct")) {
        (Ok(1.0), _) => out.states.push((EARN_GROWTH, "TURNAROUND", PPM)),
        (_, Ok(oi)) => match column("eg_rev_yoy_pct") {
            Ok(revenue) if revenue < 0.0 => match EARN_GROWTH_NORM.f_ppm(oi) {
                Some(f) => {
                    out.states
                        .push((EARN_GROWTH, "REVENUE_DOWN", f.min(REVENUE_DOWN_CAP_PPM)))
                }
                None => out.value(EARN_GROWTH, Err("NON_FINITE".to_owned())),
            },
            _ => out.value(EARN_GROWTH, Ok(oi)),
        },
        (_, Err(cause)) => out.value(EARN_GROWTH, Err(cause)),
    }

    out.value(EARN_SURPRISE, column("es_surprise_pct"));

    // A positive filing decays over its sessions; none in a covering feed is a known 0.
    let catalyst = match column("cf_count") {
        Ok(0.0) => Ok(0.0),
        Ok(_) => column("cf_severity").and_then(|severity| {
            column("cf_age").map(|age| {
                severity * (CATALYST_DECAY_SESSIONS - age).max(0.0) / CATALYST_DECAY_SESSIONS
            })
        }),
        Err(cause) => Err(cause),
    };
    out.value(CATALYST_FILING, catalyst);

    // The news' tone: the last three days' good less bad headlines, under the tone rule the item
    // is weighed for (FLOW-1018 §1-3, 정민님 10-18 ②; G2 strategy audit M9: no 60-day base — a
    // count missing is unknown, no headline a known 0).
    let tone = match column("ns_tone_rule") {
        Ok(rule) if rule == NEWS_TONE_RULE_CODE as f64 => column("ns_good_3d")
            .and_then(|good| column("ns_bad_3d").map(|bad| news_tone_net(good, bad))),
        Ok(_) => Err("NEWS_TONE_RULE_OTHER".to_owned()),
        Err(cause) => Err(cause),
    };
    out.value(NEWS_TONE, tone);

    // Held by no theme is a known 0.
    match column("tl_themes") {
        Ok(0.0) => out.states.push((THEME_LEAD, "NOT_IN_THEME", 0)),
        _ => out.value(THEME_LEAD, column("tl_top_pct")),
    }

    out.value(SMART_MONEY_UD, column("sm_ud_ratio50"));
    let net = match market {
        MarketId::Kr => column("sm_net20_adv_pct"),
        MarketId::Us => column("sm_13f_change_pct"),
    };
    out.value(SMART_MONEY_NET, net);

    // Cash quality: 0.6 + 0.4 × the earnings-yield percentile; none is a known 0.
    let quality = match column("q_cash_quality") {
        Ok(0.0) => Ok(0.0),
        Ok(_) => column("q_ey_pctile").map(|percentile| 0.6 + 0.4 * percentile),
        Err(cause) => Err(cause),
    };
    out.value(QUALITY, quality);

    // Treasury or insiders: one known positive part is 1; every known part negative is 0.
    let (treasury, insiders) = (column("it_treasury_60d"), column("it_insider_net"));
    let insider = match (&treasury, &insiders) {
        (Ok(bought), _) if *bought == 1.0 => Ok(1.0),
        (_, Ok(net)) if *net > 0.0 => Ok(1.0),
        (Ok(_), _) | (_, Ok(_)) => Ok(0.0),
        (Err(cause), Err(_)) => Err(cause.clone()),
    };
    out.value(INSIDER_TREASURY, insider);

    out.value(ADVERSE_CLEAR, column("ac_clear"));
    out
}
